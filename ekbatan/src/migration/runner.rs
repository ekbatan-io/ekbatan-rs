//! Flyway 13.10.3's commands on one database (`Flyway.migrate`, `DbMigrate`, `DbValidate`,
//! `DbRepair`, `DbBaseline`, `DbInfo`, `DbSchemas`) and its schema history
//! (`JdbcTableSchemaHistory`): the same steps, in the same order, with the same log lines and
//! messages. Each database's SQL is in `database`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, error, info, warn};

use super::convert::{self, Changed, EKBATAN_TABLE, Moved, SQLX_TABLE};
use super::database::mysql::MySql;
use super::database::postgres::Postgres;
use super::database::sqlite::Sqlite;
use super::database::{
    Conn, Database, HistoryRow, SqlError, StatementResult, Warning, log_sql_error,
};
use super::history::{
    AppliedMigration, NewRow, abbreviate_description, abbreviate_script, baseline_marker,
    has_non_synthetic, has_schemas_marker, next_rank,
};
use super::info::{
    InfoService, MigrationState, Refresh, ValidatePattern, help_link, ignore_all,
    is_future_ignored, is_pending_ignored,
};
use super::names::{NameRules, java_length};
use super::placeholders::Placeholders;
use super::resolver::{self, MigrationType, ResolveSettings, ResolvedMigration, Resource};
use super::statements::Script;
use super::time_format;
use super::version::MigrationVersion;
use super::{MigrationError, MigrationInfo, MigrationLocation, MigrationOutput};
use crate::{DataSourceConfig, Dialect, Error};

/// Flyway's settings, as the builder sets them.
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub locations: Vec<MigrationLocation>,
    pub table: String,
    pub names: NameRules,
    pub validate_migration_naming: bool,
    pub placeholder_replacement: bool,
    pub placeholders: Vec<(String, String)>,
    pub placeholder_prefix: String,
    pub placeholder_suffix: String,
    pub placeholder_separator: String,
    pub target: String,
    pub out_of_order: bool,
    pub ignore_migration_patterns: Vec<String>,
    pub validate_on_migrate: bool,
    pub baseline_on_migrate: bool,
    pub baseline_version: String,
    pub baseline_description: String,
    pub execute_in_transaction: bool,
    pub mixed: bool,
    pub installed_by: Option<String>,
    pub lock_retry_count: i32,
    pub postgresql_transactional_lock: bool,
    pub fail_on_missing_locations: bool,
    pub create_schemas: bool,
    pub output_query_results: bool,
}

impl Settings {
    /// Flyway's `getTarget`: the target version. Flyway 13.10.3 reads it, and refuses a value it
    /// can't read, only where a command needs it (`info`, `validate`, `migrate`), once
    /// connected; so does this.
    fn target(&self) -> Result<MigrationVersion> {
        let target = self.target.strip_suffix('?').unwrap_or(&self.target);
        MigrationVersion::from_setting(target).map_err(other)
    }

    /// A trailing `?` on the target means a missing target version is no error.
    fn fail_on_missing_target(&self) -> bool {
        !self.target.ends_with('?')
    }

    /// Flyway's `getIgnoreMigrationPatterns`, read where Flyway reads it (`validate`, `migrate`
    /// before it validates, `repair` for each migration it looks at).
    fn ignore_patterns(&self) -> Result<Vec<ValidatePattern>> {
        self.ignore_migration_patterns
            .iter()
            .map(|pattern| ValidatePattern::parse(pattern).map_err(other))
            .collect()
    }

    /// Flyway's `getBaselineVersion`, read where Flyway reads it (`baseline`, and `migrate`
    /// when it baselines).
    fn baseline_version(&self) -> Result<MigrationVersion> {
        MigrationVersion::from_setting(&self.baseline_version).map_err(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Migrate,
    Validate,
    Repair,
    Baseline,
    Info,
}

/// What a command did on one target.
pub(crate) enum Outcome {
    Migrate {
        initial: Option<String>,
        target: Option<String>,
        migrations: Vec<MigrationOutput>,
    },
    Validate {
        count: usize,
        warnings: Vec<String>,
    },
    Repair {
        removed: Vec<MigrationOutput>,
        deleted: Vec<MigrationOutput>,
        aligned: Vec<MigrationOutput>,
        actions: Vec<String>,
    },
    Baseline {
        baselined: bool,
        version: Option<String>,
    },
    Info {
        current: Option<String>,
        migrations: Vec<MigrationInfo>,
    },
}

/// Why a command failed on one target.
pub(crate) enum Failure {
    /// The connection couldn't be opened: the app's own connection error.
    Connect(Error),
    Migration(MigrationError),
}

impl From<MigrationError> for Failure {
    fn from(error: MigrationError) -> Self {
        Failure::Migration(error)
    }
}

type Result<T, E = MigrationError> = std::result::Result<T, E>;

fn other(message: impl Into<String>) -> MigrationError {
    MigrationError::Other(message.into())
}

/// Runs `command` on the database `config` points at.
pub(crate) async fn run(
    command: Command,
    config: &DataSourceConfig,
    settings: &Settings,
) -> std::result::Result<Outcome, Failure> {
    match config.dialect {
        Dialect::Postgres => {
            let db = Postgres::open(config, settings.postgresql_transactional_lock)
                .await
                .map_err(Failure::Connect)?;
            Runner::start(db, settings, command).await
        }
        Dialect::MySql | Dialect::MariaDb => {
            let db = MySql::open(config).await.map_err(Failure::Connect)?;
            Runner::start(db, settings, command).await
        }
        Dialect::Sqlite => {
            let db = Sqlite::open(config).await.map_err(Failure::Connect)?;
            Runner::start(db, settings, command).await
        }
    }
}

/// One command on one database: Flyway's `FlywayExecutor` with its schema history.
struct Runner<'s, D: Database> {
    db: D,
    settings: &'s Settings,
    /// The history table's name, unquoted.
    table: String,
    /// `"schema"."table"`, as Flyway writes it.
    quoted_table: String,
    /// `"schema"`.
    quoted_schema: String,
    installed_by: String,
    placeholders: Placeholders,
    resolved: Arc<Vec<ResolvedMigration>>,
    /// The rows read so far (Flyway's cache), by rank.
    cache: Vec<AppliedMigration>,
    /// `validate` and `info` are looking at a history the releases before this one kept, as it
    /// will be moved: the cache holds it, and nothing is read from the table.
    shown_old: bool,
    /// What `repair` recorded as it is now while it moved such a history.
    moved_aligned: Vec<MigrationOutput>,
}

impl<'s, D: Database> Runner<'s, D> {
    async fn start(
        db: D,
        settings: &'s Settings,
        command: Command,
    ) -> std::result::Result<Outcome, Failure> {
        // Where Flyway's `FlywayExecutor.init` logs its database line once connected: the URL's
        // scheme, taken from the dialect and never from the URL, then the server. Flyway's
        // `Environment: default` line before it is left out: ekbatan-rs has no environments.
        info!("Database: {}******** ({})", db.url_scheme(), db.product());
        if let Some(problem) = db.schema_problem() {
            let problem = other(problem);
            db.close().await;
            return Err(Failure::Migration(problem));
        }
        let schema = db.schema().to_owned();
        let quoted_table = db.quote(&[&schema, &settings.table]);
        let quoted_schema = db.quote(&[&schema]);
        let installed_by = settings
            .installed_by
            .clone()
            .unwrap_or_else(|| db.current_user().to_owned());
        let mut placeholders = Placeholders::new(
            &settings.placeholder_prefix,
            &settings.placeholder_suffix,
            &settings.placeholder_separator,
        );
        for (name, value) in &settings.placeholders {
            placeholders.insert(name, value);
        }
        // Flyway's `ParsingContext.populate`.
        placeholders.insert_builtin("defaultSchema", &schema);
        // Flyway leaves `${flyway:database}` without a value when the driver gives no catalog
        // (SQLite's).
        if let Some(catalog) = db.catalog() {
            placeholders.insert_builtin("database", catalog);
        }
        placeholders.insert_builtin("user", db.current_user());
        placeholders.insert_builtin(
            "timestamp",
            &chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        );
        placeholders.insert_builtin(
            "workingDirectory",
            &std::env::current_dir()
                .map(|dir| dir.display().to_string())
                .unwrap_or_default(),
        );
        placeholders.insert_builtin("table", &settings.table);
        placeholders.insert_builtin("environment", "default");
        let mut runner = Runner {
            db,
            settings,
            table: settings.table.clone(),
            quoted_table,
            quoted_schema,
            installed_by,
            placeholders,
            resolved: Arc::new(Vec::new()),
            cache: Vec::new(),
            shown_old: false,
            moved_aligned: Vec::new(),
        };
        let outcome = runner.command(command).await;
        runner.db.close().await;
        Ok(outcome?)
    }

    async fn command(&mut self, command: Command) -> Result<Outcome> {
        let old = self.old_history_waiting().await?;
        // Baseline reads no files, as Flyway's doesn't, unless a history the releases before
        // this one kept is moved first: the move finds each row's file.
        if command != Command::Baseline || old {
            self.read_files()?;
        }
        if old {
            match command {
                Command::Validate | Command::Info => {
                    self.show_old_history(command == Command::Validate).await?;
                }
                Command::Migrate | Command::Repair | Command::Baseline => {
                    self.move_old_history(command == Command::Repair).await?;
                }
            }
        }
        match command {
            Command::Migrate => self.migrate().await,
            Command::Validate => self.validate_command().await,
            Command::Repair => self.repair().await,
            Command::Baseline => self.baseline_command().await,
            Command::Info => self.info().await,
        }
    }

    /// The locations scanned, the file names checked (Flyway's `ResourceNameValidator`) and the
    /// migrations resolved.
    fn read_files(&mut self) -> Result<()> {
        let settings = self.settings;
        let resources = resolver::scan(
            &settings.locations,
            &settings.names,
            settings.fail_on_missing_locations,
        )
        .map_err(other)?;
        self.check_names(&resources)?;
        let resolved = resolver::resolve(
            &resources,
            &ResolveSettings {
                names: &settings.names,
                placeholders: &self.placeholders,
                placeholder_replacement: settings.placeholder_replacement,
            },
        )
        .map_err(other)?;
        self.resolved = Arc::new(resolved);
        Ok(())
    }

    fn check_names(&self, resources: &[Resource]) -> Result<()> {
        for resource in resources {
            debug!("Validating {}", resource.file_name);
        }
        let errors = self
            .settings
            .names
            .invalid_names(resources.iter().map(|r| r.file_name.as_str()));
        if errors.is_empty() {
            return Ok(());
        }
        if self.settings.validate_migration_naming {
            return Err(other(format!(
                "Invalid SQL filenames found:\r\n{}",
                errors.join("\r\n")
            )));
        }
        info!(
            "{} SQL migrations were detected but not run because they did not follow the \
             filename convention.",
            errors.len()
        );
        info!(
            "Set 'validate_migration_naming' to true to fail fast and see a list of the invalid \
             file names."
        );
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // The schema history (Flyway's `JdbcTableSchemaHistory`)

    async fn restore(&mut self, conn: Conn) -> Result<()> {
        self.db
            .restore_original_state(conn)
            .await
            .map_err(|e| other(e.titled("Unable to restore connection to its original state")))
    }

    async fn exists(&mut self) -> Result<bool> {
        if self.shown_old {
            return Ok(true);
        }
        self.restore(Conn::Main).await?;
        let title = format!("Unable to check whether table {} exists", self.quoted_table);
        let table = self.table.clone();
        self.db
            .table_exists(&table)
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    async fn schema_exists(&mut self) -> Result<bool> {
        let title = format!(
            "Unable to check whether schema {} exists",
            self.quoted_schema
        );
        self.db
            .schema_exists()
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    async fn schema_empty(&mut self) -> Result<bool> {
        let title = format!(
            "Unable to check whether schema {} is empty",
            self.quoted_schema
        );
        self.db
            .schema_empty()
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// Flyway's `allAppliedMigrations`: the cache, with the rows added since it was read.
    async fn all_applied(&mut self) -> Result<Vec<AppliedMigration>> {
        if self.shown_old {
            return Ok(self.cache.clone());
        }
        if !self.exists().await? {
            info!(
                "Schema history table {} does not exist yet",
                self.quoted_table
            );
            return Ok(Vec::new());
        }
        let after = self.cache.last().map_or(-1, |row| row.installed_rank);
        let table = self.table.clone();
        let title = format!(
            "Error while retrieving the list of applied migrations from Schema History table {}",
            self.quoted_table
        );
        let rows = self
            .db
            .select_history(&table, after)
            .await
            .map_err(|e| other(e.titled(&title)))?;
        for row in rows {
            self.cache.push(applied_from(row)?);
        }
        Ok(self.cache.clone())
    }

    /// Takes the migration lock, as `schemaHistory.lock(...)` does.
    async fn lock(&mut self) -> Result<()> {
        self.restore(Conn::Main).await?;
        let table = self.table.clone();
        self.db
            .lock(&table, self.settings.lock_retry_count)
            .await
            .map_err(other)
    }

    /// Gives the lock back after `outcome`, keeping the first failure.
    async fn release<T>(&mut self, outcome: Result<T>) -> Result<T> {
        match self.db.unlock(outcome.is_err()).await {
            Ok(()) => outcome,
            Err(problem) => match outcome {
                Ok(_) => Err(other(problem)),
                Err(first) => Err(first),
            },
        }
    }

    /// Opens a transaction on the main connection for history work, unless the lock already
    /// holds one there (PostgreSQL's transactional lock), as Flyway's templates do.
    async fn begin_main(&mut self) -> Result<bool> {
        if self.db.lock_holds_transaction() {
            return Ok(false);
        }
        self.db
            .begin(Conn::Main)
            .await
            .map_err(|e| other(e.titled("Unable to begin transaction")))?;
        Ok(true)
    }

    async fn end_main<T>(&mut self, opened: bool, outcome: Result<T>) -> Result<T> {
        if !opened {
            return outcome;
        }
        match outcome {
            Ok(value) => match self.db.commit(Conn::Main).await {
                Ok(()) => Ok(value),
                Err(e) => {
                    let _ = self.db.rollback(Conn::Main).await;
                    Err(other(e.titled("Unable to commit transaction")))
                }
            },
            Err(failure) => {
                debug!("Rolling back transaction...");
                if let Err(e) = self.db.rollback(Conn::Main).await {
                    log_sql_error!("Unable to rollback transaction", e);
                } else {
                    debug!("Transaction rolled back");
                }
                Err(failure)
            }
        }
    }

    /// Flyway's `create(baseline)`: the table, under the lock, tried up to 10 times.
    async fn create(&mut self, baseline: bool) -> Result<()> {
        let mut retries = 0;
        loop {
            self.lock().await?;
            let attempt = self.create_locked(baseline, retries == 0).await;
            match self.release(attempt).await {
                Ok(()) => return Ok(()),
                Err(failure) => {
                    retries += 1;
                    if retries >= 10 {
                        return Err(failure);
                    }
                    debug!("Schema History table creation failed. Retrying in 1 sec ...");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn create_locked(&mut self, baseline: bool, first: bool) -> Result<()> {
        if self.exists().await? {
            return Ok(());
        }
        if first {
            info!(
                "Creating Schema History table {}{} ...",
                self.quoted_table,
                if baseline { " with baseline" } else { "" }
            );
        }
        let opened = self.begin_main().await?;
        let created = self.create_table(baseline).await;
        self.end_main(opened, created).await?;
        debug!(
            "Created Schema History table {}{}",
            self.quoted_table,
            if baseline { " with baseline" } else { "" }
        );
        Ok(())
    }

    /// The table's statements, and the baseline row when `baseline`.
    async fn create_table(&mut self, baseline: bool) -> Result<()> {
        let statements = self.db.create_script(&self.table);
        // Each statement's line in Flyway's script, where each ends with `;` and a new line.
        let mut line = 1;
        for (index, sql) in statements.iter().enumerate() {
            debug!("Executing SQL: {sql}");
            if let Err(error) = self.db.execute(Conn::Main, sql).await {
                return Err(other(script_error("", "", "", line, sql, &error)));
            }
            line += sql.matches('\n').count() + 1;
            // Flyway's script inserts the baseline row after `CREATE TABLE`.
            if index == 0 && baseline {
                self.insert_baseline_row().await?;
            }
        }
        Ok(())
    }

    async fn insert_baseline_row(&mut self) -> Result<()> {
        let description = &self.settings.baseline_description;
        let version = self.settings.baseline_version()?;
        let row = NewRow {
            version: Some(version.clone()),
            description: abbreviate_description(description),
            kind: MigrationType::Baseline,
            script: abbreviate_script(description),
            checksum: None,
            execution_time: 0,
            success: true,
        };
        let table = self.table.clone();
        let installed_by = self.installed_by.clone();
        let title = format!(
            "Unable to insert row for version '{version}' in Schema History table {}",
            self.quoted_table
        );
        self.db
            .insert_history(&table, 1, &row, &installed_by)
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    /// Flyway's `addAppliedMigration`.
    async fn add_applied(&mut self, row: NewRow) -> Result<()> {
        let rank = next_rank(&self.all_applied().await?, row.kind);
        let row = NewRow {
            description: abbreviate_description(&row.description),
            script: abbreviate_script(&row.script),
            ..row
        };
        self.restore(Conn::Main).await?;
        let table = self.table.clone();
        // Where DDL commits on its own, the table is locked again before the row is written.
        if !self.db.supports_ddl_transactions() {
            let check = format!("Unable to check whether table {} exists", self.quoted_table);
            let exists = self
                .db
                .table_exists(&table)
                .await
                .map_err(|e| other(e.titled(&check)))?;
            if exists {
                let title = format!("Unable to lock table {}", self.quoted_table);
                self.db
                    .lock_table(&table)
                    .await
                    .map_err(|e| other(e.titled(&title)))?;
            }
        }
        let version = row
            .version
            .as_ref()
            .map_or("null".to_owned(), |v| v.to_string());
        let title = format!(
            "Unable to insert row for version '{version}' in Schema History table {}",
            self.quoted_table
        );
        let installed_by = self.installed_by.clone();
        self.db
            .insert_history(&table, rank, &row, &installed_by)
            .await
            .map_err(|e| other(e.titled(&title)))?;
        debug!(
            "Schema History table {} successfully updated to reflect changes",
            self.quoted_table
        );
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // The history the releases before this one kept (`convert`)

    /// What the move leaves in `_sqlx_migrations`, as a migration's description.
    fn moved_description(&self) -> String {
        format!(
            "moved to {} by a newer release: migrations are recorded there now",
            self.table
        )
    }

    /// A query's rows on the main connection, as text.
    async fn query_text(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, SqlError> {
        let executed = self.db.execute(Conn::Main, sql).await?;
        Ok(executed
            .results
            .into_iter()
            .find_map(|result| match result {
                StatementResult::Rows { rows, .. } => Some(rows),
                StatementResult::Count(_) => None,
            })
            .unwrap_or_default())
    }

    /// Whether the releases before this one kept a history here that isn't moved yet:
    /// `_sqlx_migrations`, without the row the move leaves.
    async fn old_history_waiting(&mut self) -> Result<bool> {
        if !self.db.kept_old_history() {
            return Ok(false);
        }
        let title = format!("Unable to check whether table {SQLX_TABLE} exists");
        let found = self
            .db
            .table_exists(SQLX_TABLE)
            .await
            .map_err(|e| other(e.titled(&title)))?;
        if !found {
            return Ok(false);
        }
        let sql = self.db.old_sql(&self.moved_description());
        let rows = self
            .query_text(&sql.count_moved)
            .await
            .map_err(|e| other(e.titled(&format!("Unable to read table {SQLX_TABLE}"))))?;
        let marks = rows
            .first()
            .and_then(|row| row.first())
            .and_then(|cell| cell.as_deref())
            .and_then(|count| count.trim().parse::<i64>().ok());
        Ok(marks == Some(0))
    }

    /// The rows Flyway would have written for the history the releases before kept;
    /// `repairing`, with changed files recorded as they are now.
    async fn read_old_history(&mut self, repairing: bool) -> Result<Moved> {
        let sql = self.db.old_sql(&self.moved_description());
        let read = |table: &str| {
            let title = format!("Unable to read table {table}");
            move |e: SqlError| other(e.titled(&title))
        };
        let rows = self
            .query_text(&sql.select_sqlx)
            .await
            .map_err(read(SQLX_TABLE))?;
        let sqlx = convert::sqlx_rows(&rows).map_err(other)?;
        let title = format!("Unable to check whether table {EKBATAN_TABLE} exists");
        let ekbatan = if self
            .db
            .table_exists(EKBATAN_TABLE)
            .await
            .map_err(|e| other(e.titled(&title)))?
        {
            let rows = self
                .query_text(&sql.select_ekbatan)
                .await
                .map_err(read(EKBATAN_TABLE))?;
            convert::ekbatan_rows(&rows).map_err(other)?
        } else {
            Vec::new()
        };
        convert::convert(
            &sqlx,
            &ekbatan,
            &self.resolved,
            &self.installed_by,
            repairing,
        )
        .map_err(other)
    }

    /// Numbered migrations changed after they were applied stop the move, as they stopped the
    /// releases before; `repair` moves it, recording them as they are now.
    fn refuse_changed(&self, changed: &[Changed]) -> Result<()> {
        if changed.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = changed
            .iter()
            .map(|c| format!("-> version {} ({})", c.version, c.script))
            .collect();
        Err(other(format!(
            "Unable to move the migration history kept by the releases before this one to \
             Schema History table {}: these migrations changed after they were applied\n{}\n\
             Either revert the changes to the migrations, or run repair to move the history and \
             record them as they are now.",
            self.quoted_table,
            list.join("\n")
        )))
    }

    /// Refuses when Flyway's table holds rows too: which history is right can't be told.
    async fn refuse_two_histories(&mut self) -> Result<()> {
        if self.exists().await? && !self.all_applied().await?.is_empty() {
            return Err(other(format!(
                "Found a migration history both in {SQLX_TABLE}, kept by the releases before \
                 this one, and in Schema History table {table}: only one of them can be right. \
                 If {table} is, drop {SQLX_TABLE} and {EKBATAN_TABLE}; if they are, drop {table}.",
                table = self.quoted_table
            )));
        }
        Ok(())
    }

    /// For `validate` and `info`: the history the releases before kept, as it will be moved.
    /// `validate` refuses what would stop the move.
    async fn show_old_history(&mut self, validating: bool) -> Result<()> {
        self.refuse_two_histories().await?;
        let moved = self.read_old_history(false).await?;
        if validating {
            self.refuse_changed(&moved.changed)?;
        }
        info!(
            "The migration history is still in {SQLX_TABLE}, kept by the releases before this \
             one: shown as the next migrate or repair moves it to Schema History table {}",
            self.quoted_table
        );
        self.clear_cache();
        for row in moved.rows {
            self.cache.push(applied_from(row)?);
        }
        self.shown_old = true;
        Ok(())
    }

    /// Moves the history the releases before kept to Flyway's table, under this release's
    /// lock and theirs, so neither migrates while it moves.
    async fn move_old_history(&mut self, repairing: bool) -> Result<()> {
        self.lock().await?;
        let sql = self.db.old_sql(&self.moved_description());
        let locked = self.old_lock(&sql.lock).await;
        let moved = match &locked {
            Ok(()) => self.move_old_history_locked(repairing).await,
            Err(failure) => Err(other(failure.to_string())),
        };
        // Committed (PostgreSQL's transactional lock commits as it is given back) before the
        // releases before may go on.
        let moved = self.release(moved).await;
        if locked.is_ok()
            && let Err(e) = self.db.execute(Conn::Main, &sql.unlock).await
        {
            error!(
                "{}",
                e.titled("Unable to release the migration lock of the releases before this one")
            );
        }
        moved
    }

    /// sqlx's lock, which the releases before took to migrate: PostgreSQL's waits until it is
    /// taken; MySQL's and MariaDB's is asked for again every 10 seconds.
    async fn old_lock(&mut self, lock: &str) -> Result<()> {
        let title = "Unable to take the migration lock of the releases before this one";
        loop {
            let rows = self
                .query_text(lock)
                .await
                .map_err(|e| other(e.titled(title)))?;
            match rows.first().and_then(|row| row.first()) {
                Some(Some(taken)) if taken.trim() == "0" => {
                    debug!("Waiting for the migration lock of the releases before this one ...");
                }
                Some(Some(_)) => return Ok(()),
                _ => return Err(other(format!("{title}: the database refused it"))),
            }
        }
    }

    async fn move_old_history_locked(&mut self, repairing: bool) -> Result<()> {
        // Another instance may have moved it while this one waited for the locks.
        if !self.old_history_waiting().await? {
            return Ok(());
        }
        self.refuse_two_histories().await?;
        let moved = self.read_old_history(repairing).await?;
        if !repairing {
            self.refuse_changed(&moved.changed)?;
        }
        info!(
            "Moving the migration history in {SQLX_TABLE} and {EKBATAN_TABLE}, kept by the \
             releases before this one, to Schema History table {} ...",
            self.quoted_table
        );
        // What Flyway's repair logs for a checksum it aligns.
        for changed in &moved.changed {
            info!(
                "Repairing Schema History table for version {} (Description: {}, Type: SQL, \
                 Checksum: {})  ...",
                changed.version, changed.description, changed.checksum
            );
        }
        let exists = self.exists().await?;
        let opened = self.begin_main().await?;
        let wrote = self.write_moved(exists, &moved).await;
        self.end_main(opened, wrote).await?;
        self.clear_cache();
        self.moved_aligned = moved
            .changed
            .iter()
            .map(|c| MigrationOutput {
                version: c.version.clone(),
                description: c.description.clone(),
                script: c.script.clone(),
                execution_time: 0,
            })
            .collect();
        info!(
            "Moved {} rows to Schema History table {}. {SQLX_TABLE} and {EKBATAN_TABLE} are \
             kept; a row added to {SQLX_TABLE} stops the releases before this one from applying \
             migrations to this database.",
            moved.rows.len(),
            self.quoted_table
        );
        Ok(())
    }

    async fn write_moved(&mut self, exists: bool, moved: &Moved) -> Result<()> {
        if !exists {
            info!("Creating Schema History table {} ...", self.quoted_table);
            self.create_table(false).await?;
        }
        let table = self.table.clone();
        for row in &moved.rows {
            let title = format!(
                "Unable to insert row for version '{}' in Schema History table {}",
                row.version.as_deref().unwrap_or("null"),
                self.quoted_table
            );
            self.db
                .insert_row(&table, row)
                .await
                .map_err(|e| other(e.titled(&title)))?;
        }
        let sql = self.db.old_sql(&self.moved_description());
        self.db
            .execute(Conn::Main, &sql.mark)
            .await
            .map_err(|e| other(e.titled(&format!("Unable to insert a row in {SQLX_TABLE}"))))?;
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // Schemas (Flyway's `DbSchemas`)

    /// Creates the history's schema when it is missing, with the table and Flyway's marker row,
    /// tried up to 10 times.
    async fn create_schemas(&mut self, baseline: bool) -> Result<()> {
        let mut retries = 0;
        loop {
            match self.create_schemas_once(baseline).await {
                Ok(()) => return Ok(()),
                Err(failure) => {
                    retries += 1;
                    if retries >= 10 {
                        return Err(failure);
                    }
                    debug!("Schema creation failed. Retrying in 1 sec ...");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn create_schemas_once(&mut self, baseline: bool) -> Result<()> {
        if self.schema_exists().await? {
            debug!(
                "Skipping creation of existing schema: {}",
                self.quoted_schema
            );
            return Ok(());
        }
        self.lock().await?;
        let opened = match self.begin_main().await {
            Ok(opened) => opened,
            Err(failure) => return self.release(Err(failure)).await,
        };
        let created = self.create_schema_locked(baseline).await;
        let created = self.end_main(opened, created).await;
        self.release(created).await
    }

    async fn create_schema_locked(&mut self, baseline: bool) -> Result<()> {
        debug!("Creating schema: {}", self.quoted_schema);
        info!("Creating schema {} ...", self.quoted_schema);
        let title = format!("Unable to create schema {}", self.quoted_schema);
        self.db
            .create_schema()
            .await
            .map_err(|e| other(e.titled(&title)))?;
        if !self.exists().await? {
            info!(
                "Creating Schema History table {}{} ...",
                self.quoted_table,
                if baseline { " with baseline" } else { "" }
            );
            self.create_table(baseline).await?;
        }
        // Flyway's `addSchemasMarker`.
        self.add_applied(NewRow {
            version: None,
            description: "<< Flyway Schema Creation >>".to_owned(),
            kind: MigrationType::Schema,
            script: self.quoted_schema.clone(),
            checksum: None,
            execution_time: 0,
            success: true,
        })
        .await
    }

    // ---------------------------------------------------------------------------------------
    // migrate (Flyway's `Flyway.migrate` and `DbMigrate`)

    async fn migrate(&mut self) -> Result<Outcome> {
        if self.settings.validate_on_migrate {
            let mut patterns = self.settings.ignore_patterns()?;
            patterns.push(ValidatePattern::parse("*:pending").map_err(other)?);
            let validated = self.validate(&patterns).await?;
            if let Some(error) = validated.error {
                return Err(MigrationError::Validate {
                    error,
                    problems: validated.problems,
                });
            }
        }
        if self.settings.create_schemas {
            self.create_schemas(false).await?;
        } else if !self.schema_exists().await? {
            warn!(
                "The configuration option 'create_schemas' is false.\nHowever, the schema history \
                 table still needs a schema to reside in.\nYou must manually create a schema for \
                 the schema history table to reside in.\nSee {}",
                help_link!("flyway-concepts/migrations")
            );
        }
        if !self.exists().await? {
            let non_empty = self.schema_exists().await? && !self.schema_empty().await?;
            if !non_empty && self.settings.baseline_on_migrate {
                info!(
                    "Schema {} is empty; a baseline marker will not be added to Flyway's schema \
                     history table. A baseline or migration script with a lower version than the \
                     baseline version may execute if available. Check the connection's schema if \
                     this is not intended. See {} for more info",
                    self.quoted_schema,
                    help_link!("baseline-on-migrate")
                );
            }
            if non_empty {
                if self.settings.baseline_on_migrate {
                    self.baseline().await?;
                } else if !self.exists().await? {
                    return Err(other(format!(
                        "Found non-empty schema(s) {} but no schema history table. Use \
                         baseline() or set 'baseline_on_migrate' to true to initialize the schema \
                         history table.",
                        self.quoted_schema
                    )));
                }
            }
            self.create(false).await?;
        }
        self.migrate_all().await
    }

    /// `DbMigrate.migrateAll`: one migration per lock, until none is left.
    async fn migrate_all(&mut self) -> Result<Outcome> {
        let mut run = MigrateRun::default();
        loop {
            let first = run.migrations.is_empty() && !run.started;
            self.lock().await?;
            let group = self.migrate_group(first, &mut run).await;
            let count = self.release(group).await?;
            run.started = true;
            if count == 0 || self.settings.target()?.is_next() {
                break;
            }
        }
        let target = run
            .migrations
            .iter()
            .rev()
            .map(|m| m.version.clone())
            .find(|v| !v.is_empty());
        let count = run.migrations.len();
        if count == 0 {
            info!(
                "Schema {} is up to date. No migration necessary.",
                self.quoted_schema
            );
        } else {
            let total: u128 = run
                .migrations
                .iter()
                .map(|m| u128::try_from(m.execution_time.max(0)).unwrap_or(0))
                .sum();
            info!(
                "Successfully applied {count} migration{} to schema {}{} (execution time {})",
                if count == 1 { "" } else { "s" },
                self.quoted_schema,
                target
                    .as_ref()
                    .map(|v| format!(", now at version v{v}"))
                    .unwrap_or_default(),
                time_format::format(total)
            );
        }
        Ok(Outcome::Migrate {
            initial: run.initial,
            target,
            migrations: run.migrations,
        })
    }

    /// `DbMigrate.migrateGroup`: the next pending migration, applied; 0 when none is left.
    async fn migrate_group(&mut self, first: bool, run: &mut MigrateRun) -> Result<usize> {
        let target = self.settings.target()?;
        let applied = self.all_applied().await?;
        let resolved = Arc::clone(&self.resolved);
        let info = InfoService::refresh(
            &resolved,
            &applied,
            &Refresh {
                target: &target,
                out_of_order: self.settings.out_of_order,
                ignore_patterns: &ignore_all(),
                fail_on_missing_target: self.settings.fail_on_missing_target(),
            },
        )
        .map_err(other)?;
        let current = info.current();
        let current_version: Option<MigrationVersion> = match current {
            None => Some(MigrationVersion::empty()),
            Some(current) => current.version().cloned(),
        };
        let schema = self.quoted_schema.clone();
        if first {
            info!(
                "Current version of schema {schema}: {}",
                current_version
                    .as_ref()
                    .map_or("null".to_owned(), |v| v.to_string())
            );
            run.initial = current_version
                .as_ref()
                .filter(|v| !v.is_empty())
                .map(|v| v.to_string());
            if self.settings.out_of_order {
                info!(
                    "'out_of_order' mode is active. Migration of schema {schema} may not be \
                     reproducible."
                );
            }
            if !info
                .all()
                .iter()
                .any(|i| i.resolved.is_some_and(|r| !r.physical_location.is_empty()))
            {
                self.print_settings();
            }
        }
        let shown_version = current_version
            .as_ref()
            .map_or("null".to_owned(), |v| v.to_string());
        if !info.future().is_empty() {
            let resolved_infos = info.resolved();
            if resolved_infos.is_empty() {
                error!(
                    "Schema {schema} has version {shown_version}, but no migration could be \
                     resolved in the configured locations !"
                );
            } else if let Some(latest) = resolved_infos.iter().rev().find_map(|i| i.version()) {
                warn!(
                    "Schema {schema} has a version ({shown_version}) that is newer than the \
                     latest available migration ({latest}) !"
                );
            }
        }
        let failed = info.failed();
        if let Some(first_failed) = failed.first() {
            if failed.len() == 1
                && info.state(first_failed) == MigrationState::FutureFailed
                && is_future_ignored(&self.settings.ignore_patterns()?)
            {
                warn!(
                    "Schema {schema} contains a failed future migration to version {} !",
                    first_failed
                        .version()
                        .map_or("null".to_owned(), |v| v.to_string())
                );
            } else {
                return Err(match first_failed.version() {
                    None => other(format!(
                        "Schema {schema} contains a failed repeatable migration (\"{}\") !",
                        first_failed.description()
                    )),
                    Some(version) => other(format!(
                        "Schema {schema} contains a failed migration to version {version} !"
                    )),
                });
            }
        }
        // The first pending migration not applied by this run already.
        let next = info.pending().into_iter().find_map(|pending| {
            let resolved = pending.resolved?;
            let index = self
                .resolved
                .iter()
                .position(|r| std::ptr::eq(r, resolved))?;
            (!run.applied.contains(&index)).then_some((index, pending))
        });
        let Some((index, pending)) = next else {
            return Ok(0);
        };
        let out_of_order = match (pending.version(), current_version.as_ref()) {
            (Some(version), Some(current)) => version.compare(current).is_lt(),
            (Some(_), None) => false,
            (None, _) => false,
        };
        let checksum = pending.checksum();
        drop(info);
        let output = self.apply(index, out_of_order, checksum).await?;
        run.applied.push(index);
        run.migrations.push(output);
        Ok(1)
    }

    /// `MigrationConfigPrinter.printIfNoOnDiskMigrations`, with the builder's names: the
    /// locations as given (Flyway writes `filesystem:` before a folder), the working directory
    /// a relative folder is read from (Flyway's `workingDirectory` setting; ekbatan-rs has the
    /// process's), and no `callbackLocations` (ekbatan-rs runs no callbacks).
    fn print_settings(&self) {
        let settings = self.settings;
        let locations: Vec<String> = settings
            .locations
            .iter()
            .map(|location| match location {
                MigrationLocation::Dir(dir) => dir.display().to_string(),
                MigrationLocation::Embedded(_) => "embedded".to_owned(),
            })
            .collect();
        let working_directory = std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        let rows: Vec<Vec<Option<String>>> = [
            ("locations", locations.join(", ")),
            ("working directory", working_directory),
            (
                "repeatable_sql_migration_prefix",
                settings.names.repeatable_prefix.clone(),
            ),
            (
                "sql_migration_prefix",
                settings.names.versioned_prefix.clone(),
            ),
            (
                "baseline_migration_prefix",
                settings.names.baseline_prefix.clone(),
            ),
            ("sql_migration_separator", settings.names.separator.clone()),
            ("sql_migration_suffixes", settings.names.suffixes.join(", ")),
        ]
        .into_iter()
        .map(|(name, value)| vec![Some(name.to_owned()), Some(value)])
        .collect();
        info!("No migrations found on disk.\nHere are some relevant configuration settings.");
        info!(
            "\n{}",
            ascii_table(
                &["Setting".to_owned(), "Value".to_owned()],
                &rows,
                "No settings found"
            )
        );
    }

    /// `DbMigrate.applyMigrations` and `doMigrateGroup`, for one migration.
    async fn apply(
        &mut self,
        index: usize,
        out_of_order: bool,
        info_checksum: Option<i32>,
    ) -> Result<MigrationOutput> {
        let resolved = Arc::clone(&self.resolved);
        let migration = &resolved[index];
        // The file read (placeholders, statements) before anything runs: a file that can't be
        // read fails here, with no history row.
        let script = self.script(migration)?;
        let in_transaction = script.execute_in_transaction;
        let text = migration_text(
            &self.quoted_schema,
            migration.version.as_ref(),
            &migration.description,
            out_of_order,
            in_transaction,
        );
        let started = Instant::now();
        if in_transaction {
            self.db
                .begin(Conn::Migration)
                .await
                .map_err(|e| other(e.titled("Unable to begin transaction")))?;
        }
        let ran = self.run_migration(migration, &script, &text, started).await;
        match ran {
            Ok(execution_time) => {
                if in_transaction && let Err(e) = self.db.commit(Conn::Migration).await {
                    let _ = self.db.rollback(Conn::Migration).await;
                    return Err(other(e.titled("Unable to commit transaction")));
                }
                Ok(MigrationOutput {
                    version: version_text(migration.version.as_ref()),
                    description: migration.description.clone(),
                    script: migration.script.clone(),
                    execution_time,
                })
            }
            Err(Ran::Other(failure)) => {
                if in_transaction {
                    let _ = self.db.rollback(Conn::Migration).await;
                }
                Err(failure)
            }
            Err(Ran::Statement(message)) => {
                let mut rollback_failed = false;
                if in_transaction {
                    debug!("Rolling back transaction...");
                    match self.db.rollback(Conn::Migration).await {
                        Ok(()) => debug!("Transaction rolled back"),
                        Err(e) => {
                            log_sql_error!("Unable to rollback transaction", e);
                            rollback_failed = true;
                        }
                    }
                }
                let execution_time = elapsed(started);
                let failed = format!("Migration of {text} failed!");
                let rolled_back = self.db.supports_ddl_transactions() && in_transaction;
                if rolled_back {
                    if rollback_failed {
                        error!("{failed}");
                    } else {
                        error!("{failed} Changes successfully rolled back.");
                    }
                } else {
                    error!("{failed} Please restore backups and roll back database and code!");
                    self.add_applied(NewRow {
                        version: migration.version.clone(),
                        description: migration.description.clone(),
                        kind: migration.kind,
                        script: migration.script.clone(),
                        checksum: info_checksum,
                        execution_time,
                        success: false,
                    })
                    .await?;
                }
                Err(MigrationError::Failed {
                    version: migration.version.as_ref().map(|v| v.to_string()),
                    description: migration.description.clone(),
                    rolled_back: rolled_back && !rollback_failed,
                    message,
                })
            }
        }
    }

    /// The file's text with its placeholders filled in, cut into statements.
    fn script(&self, migration: &ResolvedMigration) -> Result<Script> {
        let replace = migration
            .conf
            .placeholder_replacement
            .unwrap_or(self.settings.placeholder_replacement);
        let text = if replace {
            let mut placeholders = self.placeholders.clone();
            placeholders.insert_builtin("filename", &migration.file_name);
            placeholders.replace(&migration.text).map_err(|e| {
                let (line, col) = line_and_col(&migration.text, e.at);
                // Flyway's line also points at its parser's known limitations; ekbatan-rs
                // doesn't run Flyway's parser.
                other(format!(
                    "Unable to parse statement in {} at line {line} col {col}. {}",
                    migration.absolute_path, e.message
                ))
            })?
        } else {
            migration.text.clone()
        };
        self.db
            .script(
                &text,
                self.settings.mixed,
                migration
                    .conf
                    .execute_in_transaction
                    .or(no_transaction_marker(&migration.text).then_some(false)),
                self.settings.execute_in_transaction,
            )
            .map_err(other)
    }

    /// The migration's statements on the migration connection, then its success row: what
    /// runs inside its transaction when it has one.
    async fn run_migration(
        &mut self,
        migration: &ResolvedMigration,
        script: &Script,
        text: &str,
        started: Instant,
    ) -> std::result::Result<i32, Ran> {
        debug!("Starting migration of {text} ...");
        self.restore(Conn::Migration).await.map_err(Ran::Other)?;
        let title = format!("Error setting current schema to {}", self.quoted_schema);
        self.db
            .change_current_schema()
            .await
            .map_err(|e| Ran::Other(other(e.titled(&title))))?;
        info!("Migrating {text}");
        // Flyway's `DbMigrate.doMigrateGroup`: with one connection, a migration that runs
        // outside a transaction runs in auto-commit mode, the lock's transaction committed
        // first, and auto-commit is put back after it (not after a failure).
        let outside = !script.execute_in_transaction;
        if outside {
            self.db
                .autocommit(true)
                .await
                .map_err(|e| Ran::Other(other(e.titled("Unable to commit transaction"))))?;
        }
        for statement in &script.statements {
            debug!("Executing SQL: {}", statement.sql);
            let executed = match &statement.copy_data {
                Some(data) => self.db.copy_in(Conn::Migration, &statement.sql, data).await,
                None => self.db.execute(Conn::Migration, &statement.sql).await,
            };
            match executed {
                Ok(executed) => {
                    print_warnings(&executed.warnings);
                    for result in &executed.results {
                        match result {
                            StatementResult::Count(count) => {
                                debug!("{count} row{} affected", if *count == 1 { "" } else { "s" })
                            }
                            StatementResult::Rows { columns, rows } => {
                                if self.settings.output_query_results && !columns.is_empty() {
                                    info!("{}", ascii_table(columns, rows, "No rows returned"));
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    return Err(Ran::Statement(script_error(
                        &migration.file_name,
                        &migration.absolute_path,
                        &migration.physical_location,
                        statement.line,
                        &statement.sql,
                        &error,
                    )));
                }
            }
        }
        if outside {
            self.db
                .autocommit(false)
                .await
                .map_err(|e| Ran::Other(other(e.titled("Unable to begin transaction"))))?;
        }
        debug!("Successfully completed migration of {text}");
        let execution_time = elapsed(started);
        self.add_applied(NewRow {
            version: migration.version.clone(),
            description: migration.description.clone(),
            kind: migration.kind,
            script: migration.script.clone(),
            checksum: Some(migration.checksum),
            execution_time,
            success: true,
        })
        .await
        .map_err(Ran::Other)?;
        Ok(execution_time)
    }

    // ---------------------------------------------------------------------------------------
    // validate (Flyway's `DbValidate`)

    async fn validate(&mut self, patterns: &[ValidatePattern]) -> Result<Validated> {
        // `DbValidate` reads the target as it is made, before anything else.
        let target = self.settings.target()?;
        if !self.schema_exists().await? {
            if !self.resolved.is_empty() && !is_pending_ignored(patterns) {
                return Ok(Validated {
                    error: Some(format!("Schema {} doesn't exist yet", self.quoted_schema)),
                    ..Validated::default()
                });
            }
            return Ok(Validated::default());
        }
        debug!("Validating migrations ...");
        let started = Instant::now();
        let applied = self.all_applied().await?;
        let resolved = Arc::clone(&self.resolved);
        let info = InfoService::refresh(
            &resolved,
            &applied,
            &Refresh {
                target: &target,
                out_of_order: self.settings.out_of_order,
                ignore_patterns: patterns,
                fail_on_missing_target: self.settings.fail_on_missing_target(),
            },
        )
        .map_err(other)?;
        let all = info.all().len();
        let has_resolved = !info.resolved().is_empty();
        let problems = info.validate();
        let took = time_format::format(started.elapsed().as_millis());
        if !problems.is_empty() {
            return Ok(Validated {
                error: Some("Migrations have failed validation".to_owned()),
                problems,
                ..Validated::default()
            });
        }
        let mut warnings = Vec::new();
        if all == 1 {
            info!("Successfully validated 1 migration (execution time {took})");
        } else {
            info!("Successfully validated {all} migrations (execution time {took})");
            if all == 0 {
                let warning = "No migrations found. Are your locations set up correctly?";
                warn!("{warning}");
                warnings.push(warning.to_owned());
            }
        }
        if all > 0 && !has_resolved {
            let warning = format!(
                "No migrations could be resolved from the configured locations, but {all} \
                 applied migration(s) were found in the schema history. Are your locations set \
                 up correctly?"
            );
            warn!("{warning}");
            warnings.push(warning);
        }
        Ok(Validated {
            error: None,
            problems: Vec::new(),
            count: all,
            warnings,
        })
    }

    async fn validate_command(&mut self) -> Result<Outcome> {
        let patterns = self.settings.ignore_patterns()?;
        let validated = self.validate(&patterns).await?;
        match validated.error {
            Some(error) => Err(MigrationError::Validate {
                error,
                problems: validated.problems,
            }),
            None => Ok(Outcome::Validate {
                count: validated.count,
                warnings: validated.warnings,
            }),
        }
    }

    // ---------------------------------------------------------------------------------------
    // repair (Flyway's `DbRepair`)

    async fn repair(&mut self) -> Result<Outcome> {
        // Unlike Flyway, under the migration lock: a repair racing a migration could remove the
        // row the migration is writing.
        self.lock().await?;
        let opened = match self.begin_main().await {
            Ok(opened) => opened,
            Err(failure) => return self.release(Err(failure)).await,
        };
        let started = Instant::now();
        let repaired = self.repair_locked().await;
        let repaired = self.end_main(opened, repaired).await;
        let repaired = self.release(repaired).await?;
        info!(
            "Successfully repaired schema history table {} (execution time {}).",
            self.quoted_table,
            time_format::format(started.elapsed().as_millis())
        );
        let (removed, deleted, mut aligned) = repaired;
        // Checksums the move recorded as the files are now come first, as they were aligned
        // first.
        aligned.splice(0..0, std::mem::take(&mut self.moved_aligned));
        if !deleted.is_empty() {
            info!(
                "Please ensure the previous contents of the deleted migrations are removed from \
                 the database, or moved into an existing migration."
            );
        }
        if !removed.is_empty() && !self.db.supports_ddl_transactions() {
            info!(
                "Manual cleanup of the remaining effects of the failed migration may still be required."
            );
        }
        let mut actions = Vec::new();
        if !removed.is_empty() {
            actions.push("Removed failed migrations".to_owned());
        }
        if !deleted.is_empty() {
            actions.push("Marked missing migrations as deleted".to_owned());
        }
        if !aligned.is_empty() {
            actions.push("Aligned applied migration checksums".to_owned());
        }
        Ok(Outcome::Repair {
            removed,
            deleted,
            aligned,
            actions,
        })
    }

    #[allow(clippy::type_complexity)]
    async fn repair_locked(
        &mut self,
    ) -> Result<(
        Vec<MigrationOutput>,
        Vec<MigrationOutput>,
        Vec<MigrationOutput>,
    )> {
        let removed = self.remove_failed_migrations().await?;
        let applied = self.all_applied().await?;
        let resolved = Arc::clone(&self.resolved);
        let latest = MigrationVersion::latest();
        let info = InfoService::refresh(
            &resolved,
            &applied,
            &Refresh {
                target: &latest,
                out_of_order: true,
                ignore_patterns: &ignore_all(),
                fail_on_missing_target: self.settings.fail_on_missing_target(),
            },
        )
        .map_err(other)?;
        // What to mark deleted and what to align, read before the history changes.
        let mut to_delete: Vec<AppliedMigration> = Vec::new();
        let mut to_align: Vec<(AppliedMigration, ResolvedMigration)> = Vec::new();
        for item in info.all() {
            let state = info.state(item);
            let kind = item.kind();
            if !kind.is_synthetic() && !kind.is_undo() {
                let missing = matches!(
                    state,
                    MigrationState::MissingSuccess
                        | MigrationState::MissingFailed
                        | MigrationState::FutureSuccess
                        | MigrationState::FutureFailed
                );
                // Read for each migration looked at, as `DbRepair.deleteMissingMigrations` reads
                // it: with none, a pattern Flyway can't read is never refused.
                let ignored = self
                    .settings
                    .ignore_patterns()?
                    .iter()
                    .any(|p| p.matches(item.version().is_some(), state));
                if missing
                    && !ignored
                    && let Some(applied) = item.applied
                {
                    to_delete.push(applied.clone());
                }
            }
            let (Some(resolved), Some(applied)) = (item.resolved, item.applied) else {
                continue;
            };
            if applied.kind.is_synthetic()
                || state == MigrationState::Undone
                || state == MigrationState::Ignored
            {
                continue;
            }
            let needed = if resolved.version.is_some() {
                !resolved.checksum_matches(applied.checksum)
                    || resolved.description != applied.description
                    || resolved.kind != applied.kind
            } else {
                resolved.checksum_matches_without_being_identical(applied.checksum)
            };
            if needed {
                to_align.push((applied.clone(), resolved.clone()));
            }
        }
        drop(info);
        let mut deleted = Vec::new();
        for applied in to_delete {
            self.mark_deleted(&applied).await?;
            deleted.push(MigrationOutput {
                version: version_text(applied.version.as_ref()),
                description: applied.description.clone(),
                script: applied.script.clone(),
                execution_time: 0,
            });
        }
        let mut aligned = Vec::new();
        for (applied, resolved) in to_align {
            self.update(&applied, &resolved).await?;
            aligned.push(MigrationOutput {
                version: version_text(applied.version.as_ref()),
                description: applied.description.clone(),
                script: resolved.script.clone(),
                execution_time: 0,
            });
        }
        Ok((removed, deleted, aligned))
    }

    /// Flyway's `removeFailedMigrations`.
    async fn remove_failed_migrations(&mut self) -> Result<Vec<MigrationOutput>> {
        if !self.exists().await? {
            info!(
                "Repair of failed migration in Schema History table {} not necessary as table \
                 doesn't exist.",
                self.quoted_table
            );
            return Ok(Vec::new());
        }
        let failed: Vec<AppliedMigration> = self
            .all_applied()
            .await?
            .into_iter()
            .filter(|row| !row.success)
            .collect();
        if failed.is_empty() {
            info!(
                "Repair of failed migration in Schema History table {} not necessary. No failed \
                 migration detected.",
                self.quoted_table
            );
            return Ok(Vec::new());
        }
        let table = self.table.clone();
        let title = format!(
            "Unable to repair Schema History table {}",
            self.quoted_table
        );
        for row in &failed {
            let (by_version, filter) = match &row.version {
                Some(version) => (true, version.to_string()),
                None => (false, row.description.clone()),
            };
            self.db
                .delete_failed(&table, by_version, &filter)
                .await
                .map_err(|e| other(e.titled(&title)))?;
        }
        self.clear_cache();
        Ok(failed
            .iter()
            .map(|row| MigrationOutput {
                version: version_text(row.version.as_ref()),
                description: row.description.clone(),
                script: String::new(),
                execution_time: 0,
            })
            .collect())
    }

    /// Flyway's `delete`: a `DELETE` row for an applied migration whose file is gone.
    async fn mark_deleted(&mut self, applied: &AppliedMigration) -> Result<()> {
        self.restore(Conn::Main).await?;
        self.clear_cache();
        match &applied.version {
            None => info!(
                "Repairing Schema History table for description \"{}\" (Marking as DELETED)  ...",
                applied.description
            ),
            Some(version) => info!(
                "Repairing Schema History table for version \"{version}\" (Marking as DELETED)  \
                 ..."
            ),
        }
        let rank = next_rank(&self.all_applied().await?, applied.kind);
        let row = NewRow {
            version: applied.version.clone(),
            description: applied.description.clone(),
            kind: MigrationType::Delete,
            script: applied.script.clone(),
            checksum: applied.checksum,
            execution_time: 0,
            success: applied.success,
        };
        let table = self.table.clone();
        let installed_by = self.installed_by.clone();
        let title = format!(
            "Unable to repair Schema History table {} for version {}",
            self.quoted_table,
            applied
                .version
                .as_ref()
                .map_or("null".to_owned(), |v| v.to_string())
        );
        self.db
            .insert_history(&table, rank, &row, &installed_by)
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    /// Flyway's `update`: the row recorded as its file is now.
    async fn update(
        &mut self,
        applied: &AppliedMigration,
        resolved: &ResolvedMigration,
    ) -> Result<()> {
        self.restore(Conn::Main).await?;
        self.clear_cache();
        let version = applied
            .version
            .as_ref()
            .map_or("null".to_owned(), |v| v.to_string());
        let kind = if applied.kind.is_synthetic() {
            applied.kind
        } else {
            resolved.kind
        };
        info!(
            "Repairing Schema History table for version {version} (Description: {}, Type: {}, \
             Checksum: {})  ...",
            resolved.description,
            kind.as_str(),
            resolved.checksum
        );
        let table = self.table.clone();
        let title = format!(
            "Unable to repair Schema History table {} for version {version}",
            self.quoted_table
        );
        self.db
            .update_history(
                &table,
                applied.installed_rank,
                &resolved.description,
                kind.as_str(),
                Some(resolved.checksum),
            )
            .await
            .map_err(|e| other(e.titled(&title)))
    }

    // ---------------------------------------------------------------------------------------
    // baseline (Flyway's `Flyway.baseline` and `DbBaseline`)

    async fn baseline_command(&mut self) -> Result<Outcome> {
        if self.settings.create_schemas {
            self.create_schemas(true).await?;
        } else if !self.schema_exists().await? {
            // Flyway warns whenever `createSchemas` is false, which is its exception; here it is
            // the default, so only a missing schema is worth the warning, as on migrate.
            warn!(
                "The configuration option 'create_schemas' is false.\nEven though the migrator \
                 is configured not to create any schemas, the schema history table still needs a \
                 schema to reside in.\nYou must manually create a schema for the schema history \
                 table to reside in.\nSee {}",
                help_link!("flyway-concepts/migrations")
            );
        }
        self.baseline().await
    }

    async fn baseline(&mut self) -> Result<Outcome> {
        let version = self.settings.baseline_version()?;
        let description = self.settings.baseline_description.clone();
        if !self.exists().await? {
            self.create(true).await?;
            info!("Successfully baselined schema with version: {version}");
            return Ok(Outcome::Baseline {
                baselined: true,
                version: Some(version.to_string()),
            });
        }
        let rows = self.all_applied().await?;
        let table = self.quoted_table.clone();
        let rebaselining = help_link!("rebaselining");
        if let Some(marker) = baseline_marker(&rows) {
            if marker.version.as_ref() == Some(&version) && marker.description == description {
                info!(
                    "Schema history table {table} already initialized with \
                     ({version},{description}). Skipping."
                );
                return Ok(Outcome::Baseline {
                    baselined: true,
                    version: Some(version.to_string()),
                });
            }
            return Err(other(format!(
                "Unable to baseline schema history table {table} with ({version},{description}) \
                 as it has already been baselined with ({},{})\nNeed to reset your baseline? \
                 Learn more: {rebaselining}",
                marker
                    .version
                    .as_ref()
                    .map_or("null".to_owned(), |v| v.to_string()),
                marker.description
            )));
        }
        if has_schemas_marker(&rows) && version == MigrationVersion::parse("0").map_err(other)? {
            return Err(other(format!(
                "Unable to baseline schema history table {table} with version 0 as this version \
                 was used for schema creation"
            )));
        }
        if has_non_synthetic(&rows) {
            return Err(other(format!(
                "Unable to baseline schema history table {table} as it already contains \
                 migrations\nNeed to reset your baseline? Learn more: {rebaselining}"
            )));
        }
        if rows.is_empty() {
            return Err(other(format!(
                "Unable to baseline schema history table {table} as it already exists, and is \
                 empty.\nDelete the schema history table, and run baseline again."
            )));
        }
        Err(other(format!(
            "Unable to baseline schema history table {table} as it already contains \
             migrations.\nDelete the schema history table, and run baseline again.\nNeed to \
             reset your baseline? Learn more: {rebaselining}"
        )))
    }

    // ---------------------------------------------------------------------------------------
    // info (Flyway's `DbInfo`)

    async fn info(&mut self) -> Result<Outcome> {
        // `MigrationInfoServiceImpl` is made with the target, before the history is read.
        let target = self.settings.target()?;
        let applied = self.all_applied().await?;
        let resolved = Arc::clone(&self.resolved);
        let info = InfoService::refresh(
            &resolved,
            &applied,
            &Refresh {
                target: &target,
                out_of_order: self.settings.out_of_order,
                ignore_patterns: &ignore_all(),
                fail_on_missing_target: self.settings.fail_on_missing_target(),
            },
        )
        .map_err(other)?;
        let current = info
            .current()
            .and_then(|c| c.version())
            .map(|v| v.to_string());
        let migrations = info
            .all()
            .iter()
            .map(|item| MigrationInfo {
                version: item.version().map(|v| v.to_string()),
                description: item.description().to_owned(),
                kind: item.kind().as_str().to_owned(),
                script: item.script().to_owned(),
                checksum: item.checksum(),
                installed_rank: item.installed_rank(),
                installed_on: item.applied.and_then(|a| a.installed_on),
                installed_by: item.applied.map(|a| a.installed_by.clone()),
                execution_time: item.applied.map(|a| a.execution_time),
                state: info.state(item),
            })
            .collect();
        Ok(Outcome::Info {
            current,
            migrations,
        })
    }
}

/// What `migrate` gathered across its groups.
#[derive(Default)]
struct MigrateRun {
    started: bool,
    initial: Option<String>,
    migrations: Vec<MigrationOutput>,
    /// The resolved migrations this run applied (Flyway's `appliedResolvedMigrations`).
    applied: Vec<usize>,
}

/// What validation found.
#[derive(Default)]
struct Validated {
    error: Option<String>,
    problems: Vec<String>,
    count: usize,
    warnings: Vec<String>,
}

/// Why a migration stopped: one of its statements failed (Flyway's `FlywayMigrateException`),
/// or a step around it did.
enum Ran {
    Statement(String),
    Other(MigrationError),
}

/// A history row read back (Flyway's `refreshCache`).
fn applied_from(row: HistoryRow) -> Result<AppliedMigration> {
    Ok(AppliedMigration {
        installed_rank: row.installed_rank,
        version: row
            .version
            .as_deref()
            .map(MigrationVersion::parse)
            .transpose()
            .map_err(other)?,
        description: row.description,
        kind: MigrationType::from_column(&row.kind).map_err(other)?,
        script: row.script,
        checksum: row.checksum,
        installed_by: row.installed_by,
        installed_on: row.installed_on,
        execution_time: row.execution_time,
        success: row.success,
    })
}

fn version_text(version: Option<&MigrationVersion>) -> String {
    version.map(|v| v.to_string()).unwrap_or_default()
}

fn elapsed(started: Instant) -> i32 {
    i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX)
}

/// `DbMigrate.toMigrationText`.
fn migration_text(
    schema: &str,
    version: Option<&MigrationVersion>,
    description: &str,
    out_of_order: bool,
    in_transaction: bool,
) -> String {
    let non_transactional = if in_transaction {
        ""
    } else {
        " [non-transactional]"
    };
    match version {
        Some(version) => format!(
            "schema {schema} to version \"{version}{}\"{}{non_transactional}",
            if description.is_empty() {
                String::new()
            } else {
                format!(" - {description}")
            },
            if out_of_order { " [out of order]" } else { "" }
        ),
        None => {
            format!(
                "schema {schema} with repeatable migration \"{description}\"{non_transactional}"
            )
        }
    }
}

/// Flyway's `printWarning`: a notice with state `00000` at INFO, anything else at WARN.
fn print_warnings(warnings: &[Warning]) {
    for warning in warnings {
        if warning.state == "00000" {
            info!("DB: {}", warning.message);
        } else {
            warn!(
                "DB: {} (SQL State: {} - Error Code: {})",
                warning.message, warning.state, warning.code
            );
        }
    }
}

/// Flyway's `FlywaySqlScriptException` message. The statement is shown only when DEBUG is on
/// for the migrator, as Flyway shows it only with `-X`.
fn script_error(
    file_name: &str,
    absolute_path: &str,
    on_disk: &str,
    line: usize,
    sql: &str,
    error: &SqlError,
) -> String {
    let title = if file_name.is_empty() {
        "Failed to execute script ".to_owned()
    } else {
        format!("Failed to execute script {file_name}")
    };
    let statement = if tracing::enabled!(tracing::Level::DEBUG) {
        sql.to_owned()
    } else {
        STATEMENT_HINT.to_owned()
    };
    format!(
        "{}Location   : {absolute_path} ({on_disk})\nLine       : {line}\nStatement  : \
         {statement}\n",
        error.titled(&title)
    )
}

/// Whether a file starts with sqlx's `-- no-transaction` line, which the releases before
/// Flyway's rules read as `executeInTransaction=false`. Kept so files written for them run as
/// they did; Flyway itself reads the line as a comment. A `.sql.conf` setting wins.
fn no_transaction_marker(text: &str) -> bool {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .starts_with("-- no-transaction")
}

/// Flyway's `STATEMENT_MESSAGE`, for this crate's logging.
pub(crate) const STATEMENT_HINT: &str =
    "Enable DEBUG logging for ekbatan::migration to see the actual statement causing the problem";

/// The line and column of the character at `at` (counted in characters), from 1.
fn line_and_col(text: &str, at: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for c in text.chars().take(at) {
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Flyway's `AsciiTable.render`, with its header, `""` for NULL, and `empty` when there are no
/// rows. Widths are counted as Java counts them.
pub(crate) fn ascii_table(columns: &[String], rows: &[Vec<Option<String>>], empty: &str) -> String {
    let value = |row: &Vec<Option<String>>, i: usize| -> String {
        row.get(i).cloned().flatten().unwrap_or_default()
    };
    let mut widths: Vec<usize> = columns.iter().map(|c| java_length(c)).collect();
    for row in rows {
        for (i, width) in widths.iter_mut().enumerate().take(row.len()) {
            *width = (*width).max(java_length(&value(row, i)));
        }
    }
    let mut ruler = String::from("+");
    for width in &widths {
        ruler.push('-');
        ruler.push_str(&"-".repeat(*width));
        ruler.push_str("-+");
    }
    ruler.push('\n');
    let mut out = String::new();
    let mut header = String::from("|");
    for (column, width) in columns.iter().zip(&widths) {
        header.push(' ');
        header.push_str(&trim_or_pad(column, *width));
        header.push_str(" |");
    }
    header.push('\n');
    out.push_str(&ruler);
    out.push_str(&header);
    out.push_str(&ruler);
    if rows.is_empty() {
        let ruler_length = java_length(&ruler);
        out.push_str("| ");
        out.push_str(&trim_or_pad(empty, ruler_length - ruler_length.min(5)));
        out.push_str(" |\n");
    } else {
        for row in rows {
            out.push('|');
            for (i, width) in widths.iter().enumerate() {
                out.push(' ');
                out.push_str(&trim_or_pad(&value(row, i), *width));
                out.push_str(" |");
            }
            out.push('\n');
        }
    }
    out.push_str(&ruler);
    out
}

/// Java's `StringUtils.trimOrPad`: cut or padded with spaces to exactly `length` UTF-16 units.
fn trim_or_pad(text: &str, length: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        if used + c.len_utf16() > length {
            break;
        }
        out.push(c);
        used += c.len_utf16();
    }
    while used < length {
        out.push(' ');
        used += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> MigrationVersion {
        MigrationVersion::parse(text).unwrap()
    }

    #[test]
    fn migration_texts_read_as_flywys() {
        let schema = "\"public\"";
        assert_eq!(
            migration_text(schema, Some(&v("1.1")), "add wallets", false, true),
            "schema \"public\" to version \"1.1 - add wallets\""
        );
        assert_eq!(
            migration_text(schema, Some(&v("2")), "", true, false),
            "schema \"public\" to version \"2\" [out of order] [non-transactional]"
        );
        assert_eq!(
            migration_text(schema, None, "view", false, true),
            "schema \"public\" with repeatable migration \"view\""
        );
    }

    /// Flyway's `AsciiTable` output, as `MigrationConfigPrinter` and query results print it.
    #[test]
    fn an_ascii_table_is_flyways() {
        let columns = vec!["id".to_owned(), "name".to_owned()];
        let rows = vec![
            vec![Some("1".to_owned()), Some("wallet".to_owned())],
            vec![Some("22".to_owned()), None],
        ];
        assert_eq!(
            ascii_table(&columns, &rows, "No rows returned"),
            "+----+--------+\n\
             | id | name   |\n\
             +----+--------+\n\
             | 1  | wallet |\n\
             | 22 |        |\n\
             +----+--------+\n"
        );
        // No rows: the empty text, cut to the ruler's width less 5, as Java's code does it.
        assert_eq!(
            ascii_table(&["x".to_owned()], &[], "No rows returned"),
            "+---+\n| x |\n+---+\n| N |\n+---+\n"
        );
    }

    #[test]
    fn a_script_error_reads_as_flyways() {
        let error = SqlError {
            state: Some("42P01".to_owned()),
            code: 0,
            message: "ERROR: relation \"nope\" does not exist\n  Position: 15".to_owned(),
        };
        let message = script_error(
            "V2__bad.sql",
            "migrations/V2__bad.sql",
            "/app/migrations/V2__bad.sql",
            3,
            "SELECT * FROM nope",
            &error,
        );
        assert_eq!(
            message,
            format!(
                "Failed to execute script V2__bad.sql\n\
                 ------------------------------------\n\
                 SQL State  : 42P01\n\
                 Error Code : 0\n\
                 Message    : ERROR: relation \"nope\" does not exist\n  Position: 15\n\
                 Location   : migrations/V2__bad.sql (/app/migrations/V2__bad.sql)\n\
                 Line       : 3\n\
                 Statement  : {STATEMENT_HINT}\n"
            )
        );
    }

    #[test]
    fn sqlxs_no_transaction_line_still_counts() {
        assert!(no_transaction_marker("-- no-transaction\nVACUUM;"));
        assert!(no_transaction_marker(
            "\u{feff}-- no-transaction\nSELECT 1;"
        ));
        assert!(!no_transaction_marker("SELECT 1;\n-- no-transaction\n"));
        assert!(!no_transaction_marker(" -- no-transaction\nSELECT 1;"));
    }

    #[test]
    fn the_target_and_patterns_are_read_as_flyway_reads_them() {
        let mut settings = Settings {
            target: "5?".to_owned(),
            ..Settings::default()
        };
        assert!(!settings.fail_on_missing_target());
        assert_eq!(settings.target().unwrap(), v("5"));
        settings.target = "latest".to_owned();
        assert!(settings.fail_on_missing_target());
        settings.ignore_migration_patterns = vec!["*:nothing".to_owned()];
        assert_eq!(
            settings.ignore_patterns().unwrap_err(),
            MigrationError::Other(
                "Invalid migration state 'nothing'. Valid states are: [*, missing, pending, \
                 ignored, future]"
                    .to_owned()
            )
        );
        settings.baseline_version = "abc".to_owned();
        assert_eq!(
            settings.baseline_version().unwrap_err(),
            MigrationError::Other(
                "Version may only contain 0..9 and . (dot). Invalid version: abc".to_owned()
            )
        );
    }

    #[test]
    fn a_placeholder_error_is_placed_by_line_and_column() {
        assert_eq!(line_and_col("a\nbc${x}", 4), (2, 3));
        assert_eq!(line_and_col("${x}", 0), (1, 1));
    }
}
