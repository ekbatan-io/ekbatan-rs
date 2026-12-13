//! Java's `FlywayMigrator`: brings each shard's database up to date when the app starts, from
//! SQL files named as Flyway names them (`V0001__eventlog.sql`, `R__wallet_view.sql`).
//!
//! sqlx's migrator does the work it is made for: it runs each numbered file, keeps its row in
//! the history table (`_sqlx_migrations`) and takes the database lock, so two instances starting
//! together don't both migrate. What runs is decided here, as Flyway and ekbatan-py decide it,
//! before anything runs: a file edited, renamed or deleted after it was applied, a failed
//! migration, and a new file numbered below one already applied are refused, every problem at
//! once; what a newer release applied is left alone, with a warning. Repeatable migrations
//! (`R__<description>.sql`) run after the numbered ones, whenever their text changed, recorded
//! in a table of ekbatan's own (`_ekbatan_migrations`), under the same lock. `repair` puts the
//! history right after a failure, an edit or a deletion that was meant.
//!
//! Each file runs in its own transaction, except one that can't (PostgreSQL's
//! `CREATE INDEX CONCURRENTLY`, ...): mark it with a first line `-- no-transaction` (sqlx's
//! marker), or with Flyway's `V0005__name.sql.conf` beside it holding
//! `executeInTransaction=false`. (MySQL and MariaDB commit each DDL statement on their own
//! anyway, transaction or not.)
//!
//! ```ignore
//! Migrator::builder()
//!     .with_target(Migrator::target(ShardIdentifier::new(0, 0), config))
//!     .locations(["migrations"])
//!     .migrate()
//!     .await?;
//! ```

// Flyway 13.10.3's pieces, ported one by one; the runner moves onto them next.
#[allow(dead_code)]
mod checksum;
#[allow(dead_code)]
mod database;
mod files;
#[allow(dead_code)]
mod names;
#[allow(dead_code)]
mod parser;
#[allow(dead_code)]
mod placeholders;
mod plan;
#[allow(dead_code)]
mod resolver;
#[allow(dead_code)]
mod script_config;
#[allow(dead_code)]
mod time_format;
#[allow(dead_code)]
mod version;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sqlx::migrate::{Migrate, MigrateError};
use sqlx::{AssertSqlSafe, Connection, MySqlConnection, PgConnection};
use tracing::{error, info, warn};

use crate::{DataSourceConfig, Dialect, Error, ShardIdentifier};
use files::{Script, label};
use plan::{AppliedRow, EkbatanRow, RepairPlan, RowType};

/// Where `migrate` reads files when no location is given: Java's `classpath:db/migration`.
pub const DEFAULT_LOCATION: &str = "migrations";

/// sqlx's history table: a row per numbered migration.
const HISTORY: &str = "_sqlx_migrations";
/// ekbatan's own: the runs of repeatable migrations, and what `repair` marked deleted.
const EKBATAN_HISTORY: &str = "_ekbatan_migrations";

/// One database to migrate: Java's `FlywayMigrator.Target`.
#[derive(Clone, Debug)]
pub struct MigrationTarget {
    pub shard: ShardIdentifier,
    pub name: String,
    pub data_source_config: DataSourceConfig,
}

impl MigrationTarget {
    fn label(&self) -> String {
        format!("{} ({}:{})", self.name, self.shard.group, self.shard.member)
    }
}

/// What one target's migration did: Java's `FlywayMigrator.Result`.
#[derive(Clone, Debug)]
pub struct MigrationResult {
    pub target: MigrationTarget,
    /// The newest version in the history before this run, a failed one included, as Flyway
    /// counts it; `None` for a fresh database.
    pub initial_version: Option<i64>,
    /// The newest version after it.
    pub target_version: Option<i64>,
    /// The files this run applied, in the order it applied them: numbered, then repeatable.
    pub migrations: Vec<String>,
    /// How many: `migrations.len()`.
    pub migrations_executed: usize,
    /// What the run went ahead despite, as the log says it: what a newer release applied, ...
    pub warnings: Vec<String>,
}

/// What `repair` did on one target: Flyway's `RepairResult`.
#[derive(Clone, Debug)]
pub struct RepairResult {
    pub target: MigrationTarget,
    /// Failed migrations whose rows were removed, so the next run applies them again.
    pub removed: Vec<String>,
    /// Applied migrations whose files are gone, now marked deleted.
    pub deleted: Vec<String>,
    /// Applied migrations now recorded as their files are: checksum and description.
    pub aligned: Vec<String>,
}

/// Where migration files come from: a folder read at run time, or files built into the binary
/// with `embed_migrations!`.
#[derive(Clone, Debug)]
pub enum MigrationLocation {
    Dir(PathBuf),
    Embedded(&'static [(&'static str, &'static str)]),
}

impl<P: AsRef<Path>> From<P> for MigrationLocation {
    fn from(path: P) -> Self {
        MigrationLocation::Dir(path.as_ref().to_path_buf())
    }
}

/// Why the files and a database's history disagree - each refused before anything runs, as
/// Flyway refuses it. Named after Flyway's error codes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ValidateError {
    /// A numbered migration failed on an earlier run and its row says so (MySQL and MariaDB keep
    /// a failed migration's row: part of it may have been applied).
    FailedVersionedMigration { version: i64, description: String },
    /// A numbered file changed after it was applied.
    ChecksumMismatch { version: i64, description: String },
    /// A numbered file renamed after it was applied.
    DescriptionMismatch {
        version: i64,
        applied: String,
        resolved: String,
    },
    /// An applied numbered migration whose file is gone, below the newest file here (above it,
    /// a newer release applied it, which is left alone).
    AppliedVersionedMigrationNotResolved { version: i64, description: String },
    /// A numbered file that hasn't been applied, below the newest version that has: it would
    /// never run in the place its number says.
    ResolvedVersionedMigrationNotApplied {
        version: i64,
        description: String,
        newest_applied: i64,
    },
    /// A repeatable migration failed on an earlier run and its row says so.
    FailedRepeatableMigration { description: String },
    /// An applied repeatable migration whose file is gone.
    AppliedRepeatableMigrationNotResolved { description: String },
}

/// The guidance for a migration whose row is kept as failed.
const KEPT_AS_FAILED: &str = "MySQL and MariaDB keep each schema change on its own, so part of \
     it may be in the database. Put the database right by hand, finishing what it started or \
     undoing it, then run repair(), which removes the failed row";

impl fmt::Display for ValidateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValidateError::FailedVersionedMigration {
                version,
                description,
            } => write!(
                f,
                "{} failed on an earlier run, and is recorded as failed: {KEPT_AS_FAILED}.",
                label(Some(*version), description)
            ),
            ValidateError::ChecksumMismatch {
                version,
                description,
            } => write!(
                f,
                "{} has changed since it was applied. An applied migration is history: put the \
                 file back as it was, and make the change in a new migration - or, if the change \
                 was meant, run repair() to record the file as it is now.",
                label(Some(*version), description)
            ),
            ValidateError::DescriptionMismatch {
                version,
                applied,
                resolved,
            } => write!(
                f,
                "version {version} was applied as \"{applied}\", and its file now says \
                 \"{resolved}\". An applied migration is history: put the old name back - or, \
                 if only the name changed, run repair() to record the new one."
            ),
            ValidateError::AppliedVersionedMigrationNotResolved {
                version,
                description,
            } => write!(
                f,
                "{} has been applied to this database, but its file is gone. An applied \
                 migration is history: restore the file - or, if it was removed on purpose, run \
                 repair() to record it as deleted.",
                label(Some(*version), description)
            ),
            ValidateError::ResolvedVersionedMigrationNotApplied {
                version,
                description,
                newest_applied,
            } => write!(
                f,
                "{} has not been applied, but version {newest_applied} already has. Migrations \
                 run in version order, so this one would never run in the place its number \
                 says: give it a version after {newest_applied}.",
                label(Some(*version), description)
            ),
            ValidateError::FailedRepeatableMigration { description } => write!(
                f,
                "{} failed on an earlier run, and is recorded as failed: {KEPT_AS_FAILED}.",
                label(None, description)
            ),
            ValidateError::AppliedRepeatableMigrationNotResolved { description } => write!(
                f,
                "{} has been applied to this database, but its file is gone. Restore it - or, \
                 if it was removed on purpose, run repair() to record it as deleted.",
                label(None, description)
            ),
        }
    }
}

/// What went wrong migrating or repairing one target: the `source` of [`Error::Migration`].
#[derive(Debug)]
#[non_exhaustive]
pub enum MigrationError {
    /// The files and the database's history disagree, so nothing was run: every problem found.
    Validate(Vec<ValidateError>),
    /// A migration's SQL failed: `migration` names it (`version 3 (wallets)`). What this run
    /// applied before it stays applied.
    Failed {
        migration: String,
        /// Its row is kept, marked failed (MySQL and MariaDB, when part of it may be in the
        /// database): the next run refuses until `repair` removes it.
        kept_as_failed: bool,
        source: sqlx::Error,
    },
    /// Connecting, the lock, or reading or writing the history failed.
    Database {
        step: &'static str,
        source: sqlx::Error,
    },
}

impl fmt::Display for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrationError::Validate(problems) => {
                write!(
                    f,
                    "the migrations here do not match what this database has applied, so \
                     nothing was run:"
                )?;
                for problem in problems {
                    write!(f, "\n  - {problem}")?;
                }
                Ok(())
            }
            MigrationError::Failed {
                migration,
                kept_as_failed,
                source,
            } => {
                write!(f, "{migration} failed: {source}")?;
                if *kept_as_failed {
                    write!(
                        f,
                        ". It is recorded as failed: {KEPT_AS_FAILED}, so the next run applies \
                         it again."
                    )?;
                }
                Ok(())
            }
            MigrationError::Database { step, source } => write!(f, "{step} failed: {source}"),
        }
    }
}

impl std::error::Error for MigrationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MigrationError::Validate(_) => None,
            MigrationError::Failed { source, .. } | MigrationError::Database { source, .. } => {
                Some(source)
            }
        }
    }
}

/// A database step that failed, for [`MigrationError::Database`].
fn db(step: &'static str) -> impl FnOnce(sqlx::Error) -> MigrationError {
    move |source| MigrationError::Database { step, source }
}

/// sqlx's migrator's own error, for a step that runs no migration SQL.
fn from_migrate(step: &'static str, error: MigrateError) -> MigrationError {
    let source = match error {
        MigrateError::Execute(source) | MigrateError::ExecuteMigration(source, _) => source,
        other => sqlx::Error::Migrate(Box::new(other)),
    };
    MigrationError::Database { step, source }
}

/// Java's `FlywayMigrator`.
pub struct Migrator;

impl Migrator {
    pub fn builder() -> MigratorBuilder {
        MigratorBuilder {
            targets: Vec::new(),
            locations: vec![MigrationLocation::from(DEFAULT_LOCATION)],
        }
    }

    /// Migrates one database, as the default shard.
    pub async fn migrate(
        data_source_config: &DataSourceConfig,
        locations: impl IntoIterator<Item = impl Into<MigrationLocation>>,
    ) -> Result<MigrationResult, Error> {
        let mut results = Migrator::builder()
            .with_data_source(data_source_config.clone())
            .locations(locations)
            .migrate()
            .await?;
        Ok(results.remove(0))
    }

    /// Repairs one database's history, as the default shard: see [`MigratorBuilder::repair`].
    pub async fn repair(
        data_source_config: &DataSourceConfig,
        locations: impl IntoIterator<Item = impl Into<MigrationLocation>>,
    ) -> Result<RepairResult, Error> {
        let mut results = Migrator::builder()
            .with_data_source(data_source_config.clone())
            .locations(locations)
            .repair()
            .await?;
        Ok(results.remove(0))
    }

    /// Each shard's primary database, named `<group name>/<member name>` (or `member-<n>`):
    /// Java's `FlywayMigrator.targets(shardingConfig)`.
    pub fn targets(config: &crate::ShardingConfig) -> Vec<MigrationTarget> {
        config
            .shards()
            .map(|(shard, group, member)| {
                let member_name = member
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("member-{}", member.member));
                Migrator::named_target(
                    shard,
                    &format!("{}/{member_name}", group.name),
                    member.primary_config().clone(),
                )
            })
            .collect()
    }

    /// The default shard's database, named `default`.
    pub fn default_target(data_source_config: DataSourceConfig) -> MigrationTarget {
        Migrator::named_target(ShardIdentifier::DEFAULT, "default", data_source_config)
    }

    /// One shard's database, named `shard-<group>-<member>`.
    pub fn target(shard: ShardIdentifier, data_source_config: DataSourceConfig) -> MigrationTarget {
        let name = format!("shard-{}-{}", shard.group, shard.member);
        Migrator::named_target(shard, &name, data_source_config)
    }

    pub fn named_target(
        shard: ShardIdentifier,
        name: &str,
        data_source_config: DataSourceConfig,
    ) -> MigrationTarget {
        MigrationTarget {
            shard,
            name: name.to_owned(),
            data_source_config,
        }
    }
}

/// Java's `FlywayMigrator.Builder`.
pub struct MigratorBuilder {
    targets: Vec<MigrationTarget>,
    locations: Vec<MigrationLocation>,
}

impl MigratorBuilder {
    pub fn with_data_source(self, data_source_config: DataSourceConfig) -> Self {
        self.with_target(Migrator::default_target(data_source_config))
    }

    pub fn with_target(mut self, target: MigrationTarget) -> Self {
        self.targets.push(target);
        self
    }

    /// Every shard of the config: Java's `withShardingConfig`.
    pub fn with_sharding_config(self, config: &crate::ShardingConfig) -> Self {
        self.with_targets(Migrator::targets(config))
    }

    pub fn with_targets(mut self, targets: impl IntoIterator<Item = MigrationTarget>) -> Self {
        self.targets.extend(targets);
        self
    }

    /// Replaces the locations (default: the `migrations` folder). Files from all of them are
    /// applied together, in version order.
    pub fn locations(
        mut self,
        locations: impl IntoIterator<Item = impl Into<MigrationLocation>>,
    ) -> Self {
        self.locations = locations.into_iter().map(Into::into).collect();
        self
    }

    /// The targets, and the files read and checked once for all of them.
    fn prepare(self) -> Result<(Vec<MigrationTarget>, Vec<Script>), Error> {
        if self.targets.is_empty() {
            return Err(Error::Config(
                "at least one migration target is required".to_owned(),
            ));
        }
        if self.locations.is_empty() {
            return Err(Error::Config(
                "at least one migration location is required".to_owned(),
            ));
        }
        let scripts = files::load(&self.locations)?;
        Ok((self.targets, scripts))
    }

    /// Migrates each target in turn and stops at the first failure, saying which targets were
    /// already migrated: a cluster can be left half-migrated, and the error alone wouldn't say
    /// which half.
    pub async fn migrate(self) -> Result<Vec<MigrationResult>, Error> {
        let (targets, scripts) = self.prepare()?;
        let mut results: Vec<MigrationResult> = Vec::new();
        for target in targets {
            let label = target.label();
            info!("Migrating {label}");
            let migrated = match open_locked(&target, &label).await {
                Ok(mut conn) => {
                    let outcome = migrate_locked(&mut conn, &scripts, &label).await;
                    release(conn, &label, outcome).await
                }
                Err(failure) => Err(failure),
            };
            match migrated {
                Ok(outcome) => results.push(MigrationResult {
                    target,
                    initial_version: outcome.initial_version,
                    target_version: outcome.target_version,
                    migrations_executed: outcome.migrations.len(),
                    migrations: outcome.migrations,
                    warnings: outcome.warnings,
                }),
                Err(failure) => {
                    error!("Migrating {label} failed");
                    let done: Vec<&str> = results.iter().map(|r| &*r.target.name).collect();
                    error!("Stopped at {label}; already migrated: {done:?}");
                    return Err(failure);
                }
            }
        }
        Ok(results)
    }

    /// Flyway's `repair`, on each target in turn, under the migration lock and in one
    /// transaction; it changes the history only, never the schema:
    ///
    /// 1. removes the rows of failed migrations (MySQL and MariaDB keep them), so the next run
    ///    applies them again - after a person has put the schema right;
    /// 2. marks an applied migration whose file is gone as deleted, so the next run goes on
    ///    without it - one a newer release applied is left alone;
    /// 3. records the checksum and description an applied numbered file has now, for an edit or
    ///    a rename that was meant.
    pub async fn repair(self) -> Result<Vec<RepairResult>, Error> {
        let (targets, scripts) = self.prepare()?;
        let mut results: Vec<RepairResult> = Vec::new();
        for target in targets {
            let label = target.label();
            info!("Repairing {label}");
            let repaired = match open_locked(&target, &label).await {
                Ok(mut conn) => {
                    let outcome = repair_locked(&mut conn, &scripts, &label).await;
                    release(conn, &label, outcome).await
                }
                Err(failure) => Err(failure),
            };
            match repaired {
                Ok(outcome) => results.push(RepairResult {
                    target,
                    removed: outcome.removed,
                    deleted: outcome.deleted,
                    aligned: outcome.aligned,
                }),
                Err(failure) => {
                    error!("Repairing {label} failed");
                    let done: Vec<&str> = results.iter().map(|r| &*r.target.name).collect();
                    error!("Stopped at {label}; already repaired: {done:?}");
                    return Err(failure);
                }
            }
        }
        Ok(results)
    }
}

impl fmt::Display for MigrationResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} applied, now at {:?}",
            self.target.label(),
            self.migrations_executed,
            self.target_version
        )
    }
}

impl fmt::Display for RepairResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} removed, {} marked deleted, {} realigned",
            self.target.label(),
            self.removed.len(),
            self.deleted.len(),
            self.aligned.len()
        )
    }
}

/// One connection to a target, holding the migration lock.
async fn open_locked(target: &MigrationTarget, label: &str) -> Result<Conn, Error> {
    let mut conn = Conn::open(&target.data_source_config, label).await?;
    match conn.lock(label).await {
        Ok(()) => Ok(conn),
        Err(source) => {
            conn.close().await;
            Err(Error::Migration {
                target: label.to_owned(),
                source,
            })
        }
    }
}

/// Releases the lock and closes the connection, and says which target `outcome` was on.
async fn release<T>(
    mut conn: Conn,
    label: &str,
    outcome: Result<T, MigrationError>,
) -> Result<T, Error> {
    conn.unlock(label).await;
    conn.close().await;
    outcome.map_err(|source| Error::Migration {
        target: label.to_owned(),
        source,
    })
}

struct Outcome {
    initial_version: Option<i64>,
    target_version: Option<i64>,
    migrations: Vec<String>,
    warnings: Vec<String>,
}

fn version_text(version: Option<i64>) -> String {
    version.map_or_else(|| "<< empty >>".to_owned(), |v| v.to_string())
}

async fn migrate_locked(
    conn: &mut Conn,
    scripts: &[Script],
    label: &str,
) -> Result<Outcome, MigrationError> {
    conn.ensure_history().await?;
    let applied = conn.read_applied().await?;
    let (extras, unknown) = conn.read_extras().await?;
    let plan = plan::plan(scripts, &applied, &extras);
    if !plan.problems.is_empty() {
        return Err(MigrationError::Validate(plan.problems));
    }
    let mut warnings = plan.warnings;
    warnings.extend(unknown);
    for warning in &warnings {
        warn!("{label}: {warning}");
    }
    info!(
        "{label}: current version {}",
        version_text(plan.initial_version)
    );

    let mut migrations: Vec<String> = Vec::new();
    let mut target_version = plan.initial_version;
    let failed = |failure: MigrationError, migrations: &[String]| {
        if !migrations.is_empty() {
            error!("{label}: applied before the failure, and kept: {migrations:?}");
        }
        failure
    };
    for script in &plan.pending {
        info!(
            "{label}: migrating to version {} - {}",
            version_text(script.version),
            script.description
        );
        if let Err(failure) = conn.apply(script).await {
            return Err(failed(failure, &migrations));
        }
        migrations.push(script.script.clone());
        target_version = target_version.max(script.version);
    }
    if !plan.repeatables.is_empty() {
        conn.ensure_extras().await?;
        for script in &plan.repeatables {
            info!(
                "{label}: applying repeatable migration \"{}\"",
                script.description
            );
            if let Err(failure) = conn.apply_repeatable(script, plan.newest_version).await {
                return Err(failed(failure, &migrations));
            }
            migrations.push(script.script.clone());
        }
    }

    match migrations.len() {
        0 => info!("{label}: up to date, nothing to apply"),
        n => info!(
            "{label}: applied {n} migration{}, now at version {}",
            if n == 1 { "" } else { "s" },
            version_text(target_version)
        ),
    }
    Ok(Outcome {
        initial_version: plan.initial_version,
        target_version,
        migrations,
        warnings,
    })
}

#[derive(Default)]
struct RepairOutcome {
    removed: Vec<String>,
    deleted: Vec<String>,
    aligned: Vec<String>,
}

async fn repair_locked(
    conn: &mut Conn,
    scripts: &[Script],
    target_label: &str,
) -> Result<RepairOutcome, MigrationError> {
    if !conn.table_exists(HISTORY).await? {
        info!("{target_label}: nothing to repair");
        return Ok(RepairOutcome::default());
    }
    let applied = conn.read_applied().await?;
    let (extras, _) = conn.read_extras().await?;
    let plan = plan::repair_plan(scripts, &applied, &extras);
    if plan.is_empty() {
        info!("{target_label}: nothing to repair");
        return Ok(RepairOutcome::default());
    }
    if !plan.delete_versions.is_empty() || !plan.delete_repeatables.is_empty() {
        conn.ensure_extras().await?;
    }
    conn.repair(&plan).await?;

    let outcome = RepairOutcome {
        removed: plan
            .remove_versions
            .iter()
            .map(|(v, d)| label(Some(*v), d))
            .chain(plan.remove_repeatables.iter().map(|d| label(None, d)))
            .collect(),
        deleted: plan
            .delete_versions
            .iter()
            .map(|(v, d, _)| label(Some(*v), d))
            .chain(plan.delete_repeatables.iter().map(|(d, _)| label(None, d)))
            .collect(),
        aligned: plan
            .align
            .iter()
            .map(|(v, _, d, _)| label(Some(*v), d))
            .collect(),
    };
    for (kind, found) in [
        ("removed", &outcome.removed),
        ("marked deleted", &outcome.deleted),
        ("realigned", &outcome.aligned),
    ] {
        for one in found {
            info!("{target_label}: repair {kind} {one}");
        }
    }
    if !outcome.removed.is_empty() {
        warn!(
            "{target_label}: failed migrations were removed from the history; whatever they did \
             to the schema before failing is still there, and is for a person to finish or undo"
        );
    }
    Ok(outcome)
}

/// A row to write to `_ekbatan_migrations`.
struct NewRow<'a> {
    rank: i64,
    row_type: RowType,
    version: Option<i64>,
    description: &'a str,
    checksum: Option<&'a [u8]>,
    newest_version: Option<i64>,
    success: bool,
    execution_time: i64,
}

/// A connect, given up after `limit` (`connect_timeout`) with an error saying so.
async fn timed<C>(
    limit: Option<Duration>,
    connect: impl Future<Output = Result<C, sqlx::Error>>,
) -> Result<C, sqlx::Error> {
    match limit {
        None => connect.await,
        Some(limit) => tokio::time::timeout(limit, connect)
            .await
            .unwrap_or_else(|_| {
                Err(sqlx::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!(
                        "connecting timed out after {}s (connect_timeout)",
                        limit.as_secs()
                    ),
                )))
            }),
    }
}

fn nanos(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_nanos()).unwrap_or(i64::MAX)
}

/// One target's connection: sqlx's, made from the same config the app's pool is, TLS included.
enum Conn {
    Postgres(PgConnection),
    MySql(MySqlConnection),
}

impl Conn {
    async fn open(config: &DataSourceConfig, label: &str) -> Result<Conn, Error> {
        let config = DataSourceConfig {
            maximum_pool_size: 1,
            minimum_idle: None,
            ..config.clone()
        };
        config.validate()?;
        config.warn_without_username();
        let failed = |step: &'static str| {
            move |source: sqlx::Error| Error::Migration {
                target: label.to_owned(),
                source: MigrationError::Database { step, source },
            }
        };
        // `connect_timeout` bounds the whole connect (TCP, TLS, login), as for the app's pools.
        let limit = config.connect_timeout()?;
        Ok(match config.dialect {
            Dialect::Postgres => {
                let options = config.postgres_options()?;
                Conn::Postgres(
                    timed(limit, PgConnection::connect_with(&options))
                        .await
                        .map_err(failed("connecting"))?,
                )
            }
            Dialect::MySql | Dialect::MariaDb => {
                let options = config.mysql_options()?;
                let mut connection = timed(limit, MySqlConnection::connect_with(&options))
                    .await
                    .map_err(failed("connecting"))?;
                // Last, as on the app's connections.
                if let Some(init) = config.property("init_command") {
                    sqlx::raw_sql(AssertSqlSafe(init.to_owned()))
                        .execute(&mut connection)
                        .await
                        .map_err(failed("running init_command"))?;
                }
                Conn::MySql(connection)
            }
        })
    }

    /// The migration lock, on a key made from the database's name, waited for without a limit:
    /// sqlx's `pg_advisory_lock` on PostgreSQL; on MySQL and MariaDB `GET_LOCK` on the name
    /// sqlx's lock uses, asked in rounds of 10 seconds - sqlx asks with a timeout of -1, which
    /// MySQL reads as no limit and MariaDB refuses, returning NULL without taking the lock.
    async fn lock(&mut self, label: &str) -> Result<(), MigrationError> {
        const STEP: &str = "taking the migration lock";
        match self {
            Conn::Postgres(c) => Migrate::lock(c).await.map_err(|e| from_migrate(STEP, e)),
            Conn::MySql(c) => {
                let name = mysql_lock_name(c).await.map_err(db(STEP))?;
                let mut said = false;
                loop {
                    let taken = sqlx::query_scalar::<_, Option<i64>>(
                        "SELECT CAST(GET_LOCK(?, 10) AS SIGNED)",
                    )
                    .bind(&name)
                    .fetch_one(&mut *c)
                    .await
                    .map_err(db(STEP))?;
                    match taken {
                        Some(1) => return Ok(()),
                        Some(_) if !said => {
                            info!(
                                "{label}: waiting for the migration lock, which another process \
                                 holds"
                            );
                            said = true;
                        }
                        Some(_) => {}
                        None => {
                            return Err(MigrationError::Database {
                                step: STEP,
                                source: sqlx::Error::Protocol(
                                    "GET_LOCK returned NULL (server-side error)".to_owned(),
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    /// Closing the connection releases the lock too, so a failure here is only logged.
    async fn unlock(&mut self, label: &str) {
        let unlocked = match self {
            Conn::Postgres(c) => Migrate::unlock(c)
                .await
                .map_err(|e| from_migrate("releasing the migration lock", e)),
            Conn::MySql(c) => match mysql_lock_name(c).await {
                Ok(name) => sqlx::query("SELECT RELEASE_LOCK(?)")
                    .bind(name)
                    .execute(&mut *c)
                    .await
                    .map(|_| ())
                    .map_err(db("releasing the migration lock")),
                Err(e) => Err(db("releasing the migration lock")(e)),
            },
        };
        if let Err(e) = unlocked {
            warn!("{label}: {e}; closing the connection releases the lock too");
        }
    }

    async fn close(self) {
        let _ = match self {
            Conn::Postgres(c) => c.close().await,
            Conn::MySql(c) => c.close().await,
        };
    }

    async fn ensure_history(&mut self) -> Result<(), MigrationError> {
        match self {
            Conn::Postgres(c) => Migrate::ensure_migrations_table(c, HISTORY).await,
            Conn::MySql(c) => Migrate::ensure_migrations_table(c, HISTORY).await,
        }
        .map_err(|e| from_migrate("creating the history table", e))
    }

    async fn table_exists(&mut self, table: &str) -> Result<bool, MigrationError> {
        match self {
            Conn::Postgres(c) => {
                sqlx::query_scalar::<_, bool>("SELECT to_regclass($1::text) IS NOT NULL")
                    .bind(table)
                    .fetch_one(&mut *c)
                    .await
            }
            Conn::MySql(c) => sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM information_schema.tables \
                 WHERE table_schema = DATABASE() AND table_name = ?",
            )
            .bind(table)
            .fetch_one(&mut *c)
            .await
            .map(|n| n > 0),
        }
        .map_err(db("reading the history"))
    }

    async fn read_applied(&mut self) -> Result<Vec<AppliedRow>, MigrationError> {
        const SQL: &str =
            "SELECT version, description, success, checksum FROM _sqlx_migrations ORDER BY version";
        let rows = match self {
            Conn::Postgres(c) => {
                sqlx::query_as::<_, (i64, String, bool, Vec<u8>)>(SQL)
                    .fetch_all(&mut *c)
                    .await
            }
            Conn::MySql(c) => {
                sqlx::query_as::<_, (i64, String, bool, Vec<u8>)>(SQL)
                    .fetch_all(&mut *c)
                    .await
            }
        }
        .map_err(db("reading the history"))?;
        Ok(rows
            .into_iter()
            .map(|(version, description, success, checksum)| AppliedRow {
                version,
                description,
                success,
                checksum,
            })
            .collect())
    }

    /// `_ekbatan_migrations`' rows, and a warning for each of a type this release doesn't know
    /// (written by a newer one), which is left out.
    async fn read_extras(&mut self) -> Result<(Vec<EkbatanRow>, Vec<String>), MigrationError> {
        type Row = (
            i64,
            String,
            Option<i64>,
            String,
            Option<Vec<u8>>,
            Option<i64>,
            bool,
        );
        const SQL: &str = "SELECT installed_rank, type, version, description, checksum, \
                           newest_version, success FROM _ekbatan_migrations \
                           ORDER BY installed_rank";
        if !self.table_exists(EKBATAN_HISTORY).await? {
            return Ok((Vec::new(), Vec::new()));
        }
        let rows = match self {
            Conn::Postgres(c) => sqlx::query_as::<_, Row>(SQL).fetch_all(&mut *c).await,
            Conn::MySql(c) => sqlx::query_as::<_, Row>(SQL).fetch_all(&mut *c).await,
        }
        .map_err(db("reading the history"))?;
        let mut extras = Vec::new();
        let mut unknown = Vec::new();
        for (installed_rank, row_type, version, description, checksum, newest_version, success) in
            rows
        {
            match RowType::parse(&row_type) {
                Some(row_type) => extras.push(EkbatanRow {
                    installed_rank,
                    row_type,
                    version,
                    description,
                    checksum,
                    newest_version,
                    success,
                }),
                None => unknown.push(format!(
                    "row {installed_rank} of {EKBATAN_HISTORY} is of type {row_type}, which this \
                     release does not know - a newer release wrote it: left alone."
                )),
            }
        }
        Ok((extras, unknown))
    }

    async fn ensure_extras(&mut self) -> Result<(), MigrationError> {
        match self {
            Conn::Postgres(c) => sqlx::raw_sql(
                "CREATE TABLE IF NOT EXISTS _ekbatan_migrations (
                        installed_rank BIGINT PRIMARY KEY,
                        type VARCHAR(20) NOT NULL,
                        version BIGINT,
                        description TEXT NOT NULL,
                        checksum BYTEA,
                        newest_version BIGINT,
                        installed_on TIMESTAMP NOT NULL,
                        success BOOLEAN NOT NULL,
                        execution_time BIGINT NOT NULL
                    )",
            )
            .execute(&mut *c)
            .await
            .map(|_| ()),
            Conn::MySql(c) => sqlx::raw_sql(
                "CREATE TABLE IF NOT EXISTS _ekbatan_migrations (
                        installed_rank BIGINT PRIMARY KEY,
                        type VARCHAR(20) NOT NULL,
                        version BIGINT,
                        description TEXT NOT NULL,
                        checksum BLOB,
                        newest_version BIGINT,
                        installed_on DATETIME(6) NOT NULL,
                        success BOOLEAN NOT NULL,
                        execution_time BIGINT NOT NULL
                    )",
            )
            .execute(&mut *c)
            .await
            .map(|_| ()),
        }
        .map_err(db("creating the _ekbatan_migrations table"))
    }

    /// Runs a numbered migration through sqlx's migrator, which writes its row.
    async fn apply(&mut self, script: &Script) -> Result<(), MigrationError> {
        let migration = script.migration();
        let applied = match self {
            Conn::Postgres(c) => Migrate::apply(c, HISTORY, &migration).await,
            Conn::MySql(c) => Migrate::apply(c, HISTORY, &migration).await,
        };
        match applied {
            Ok(_) => Ok(()),
            Err(MigrateError::ExecuteMigration(source, version)) => Err(MigrationError::Failed {
                migration: script.label(),
                kept_as_failed: self.kept_as_failed(version).await,
                source,
            }),
            Err(other) => Err(from_migrate("recording the migration", other)),
        }
    }

    /// Whether sqlx left a failed numbered migration's row: MySQL and MariaDB commit what came
    /// before a schema change, the row it writes first included. Best effort: a failure to look
    /// says no.
    async fn kept_as_failed(&mut self, version: i64) -> bool {
        let found = match self {
            Conn::Postgres(c) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM _sqlx_migrations WHERE version = $1 AND NOT success",
                )
                .bind(version)
                .fetch_one(&mut *c)
                .await
            }
            Conn::MySql(c) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM _sqlx_migrations WHERE version = ? AND NOT success",
                )
                .bind(version)
                .fetch_one(&mut *c)
                .await
            }
        };
        found.is_ok_and(|n| n > 0)
    }

    /// Runs a repeatable migration and records it, as sqlx runs and records a numbered one on
    /// the same database: on PostgreSQL the file and its row in one transaction (or the file,
    /// then its row, for one marked to run outside a transaction), so a failure leaves no row;
    /// on MySQL and MariaDB a row marked failed first, then the file, then the mark taken off,
    /// so a failure after a schema change committed part of it leaves the failed row.
    async fn apply_repeatable(
        &mut self,
        script: &Script,
        newest_version: Option<i64>,
    ) -> Result<(), MigrationError> {
        let failed = |source: sqlx::Error, kept_as_failed: bool| MigrationError::Failed {
            migration: script.label(),
            kept_as_failed,
            source,
        };
        let rank = self.next_rank().await?;
        let mut row = NewRow {
            rank,
            row_type: RowType::Repeatable,
            version: None,
            description: &script.description,
            checksum: Some(&script.checksum),
            newest_version,
            success: true,
            execution_time: 0,
        };
        let sql = || sqlx::raw_sql(AssertSqlSafe(script.sql.clone()));
        const RECORDING: &str = "recording the repeatable migration";
        match self {
            Conn::Postgres(c) => {
                let started = Instant::now();
                if script.no_tx {
                    sql().execute(&mut *c).await.map_err(|e| failed(e, false))?;
                    row.execution_time = nanos(started);
                    insert_pg(&mut *c, &row).await.map_err(db(RECORDING))?;
                } else {
                    let mut tx = c.begin().await.map_err(db(RECORDING))?;
                    sql()
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| failed(e, false))?;
                    row.execution_time = nanos(started);
                    insert_pg(&mut tx, &row).await.map_err(db(RECORDING))?;
                    tx.commit().await.map_err(db(RECORDING))?;
                }
                Ok(())
            }
            Conn::MySql(c) => {
                enum Step {
                    Sql(sqlx::Error),
                    Record(sqlx::Error),
                }
                row.success = false;
                row.execution_time = -1;
                let ran: Result<(), Step> = async {
                    let mut tx = c.begin().await.map_err(Step::Record)?;
                    insert_mysql(&mut tx, &row).await.map_err(Step::Record)?;
                    let started = Instant::now();
                    sql().execute(&mut *tx).await.map_err(Step::Sql)?;
                    sqlx::query(
                        "UPDATE _ekbatan_migrations SET success = TRUE, execution_time = ? \
                         WHERE installed_rank = ?",
                    )
                    .bind(nanos(started))
                    .bind(rank)
                    .execute(&mut *tx)
                    .await
                    .map_err(Step::Record)?;
                    tx.commit().await.map_err(Step::Record)
                }
                .await;
                match ran {
                    Ok(()) => Ok(()),
                    Err(Step::Record(source)) => Err(db(RECORDING)(source)),
                    Err(Step::Sql(source)) => {
                        let kept = sqlx::query_scalar::<_, i64>(
                            "SELECT COUNT(*) FROM _ekbatan_migrations \
                             WHERE installed_rank = ? AND NOT success",
                        )
                        .bind(rank)
                        .fetch_one(&mut *c)
                        .await
                        .is_ok_and(|n| n > 0);
                        Err(failed(source, kept))
                    }
                }
            }
        }
    }

    async fn next_rank(&mut self) -> Result<i64, MigrationError> {
        const SQL: &str = "SELECT MAX(installed_rank) FROM _ekbatan_migrations";
        let newest = match self {
            Conn::Postgres(c) => {
                sqlx::query_scalar::<_, Option<i64>>(SQL)
                    .fetch_one(&mut *c)
                    .await
            }
            Conn::MySql(c) => {
                sqlx::query_scalar::<_, Option<i64>>(SQL)
                    .fetch_one(&mut *c)
                    .await
            }
        }
        .map_err(db("reading the history"))?;
        Ok(newest.unwrap_or(0) + 1)
    }

    /// What `repair` decided, in one transaction.
    async fn repair(&mut self, plan: &RepairPlan) -> Result<(), MigrationError> {
        let marks = !plan.delete_versions.is_empty() || !plan.delete_repeatables.is_empty();
        let mut rank = if marks { self.next_rank().await? } else { 0 };
        let mut rows = Vec::new();
        for (version, description, checksum) in &plan.delete_versions {
            rows.push(NewRow {
                rank,
                row_type: RowType::Delete,
                version: Some(*version),
                description,
                checksum: Some(checksum),
                newest_version: plan.newest_version,
                success: true,
                execution_time: 0,
            });
            rank += 1;
        }
        for (description, checksum) in &plan.delete_repeatables {
            rows.push(NewRow {
                rank,
                row_type: RowType::Delete,
                version: None,
                description,
                checksum: checksum.as_deref(),
                newest_version: plan.newest_version,
                success: true,
                execution_time: 0,
            });
            rank += 1;
        }
        const STEP: &str = "repairing the history";
        match self {
            Conn::Postgres(c) => {
                let mut tx = c.begin().await.map_err(db(STEP))?;
                for (version, _) in &plan.remove_versions {
                    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1 AND NOT success")
                        .bind(version)
                        .execute(&mut *tx)
                        .await
                        .map_err(db(STEP))?;
                }
                if !plan.remove_repeatables.is_empty() {
                    sqlx::query(
                        "DELETE FROM _ekbatan_migrations WHERE type = 'REPEATABLE' AND NOT success",
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(db(STEP))?;
                }
                for (version, checksum, description, _) in &plan.align {
                    sqlx::query(
                        "UPDATE _sqlx_migrations SET checksum = $1, description = $2 \
                         WHERE version = $3",
                    )
                    .bind(checksum)
                    .bind(description)
                    .bind(version)
                    .execute(&mut *tx)
                    .await
                    .map_err(db(STEP))?;
                }
                for row in &rows {
                    insert_pg(&mut tx, row).await.map_err(db(STEP))?;
                    if let Some(version) = row.version {
                        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
                            .bind(version)
                            .execute(&mut *tx)
                            .await
                            .map_err(db(STEP))?;
                    }
                }
                tx.commit().await.map_err(db(STEP))
            }
            Conn::MySql(c) => {
                let mut tx = c.begin().await.map_err(db(STEP))?;
                for (version, _) in &plan.remove_versions {
                    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ? AND NOT success")
                        .bind(version)
                        .execute(&mut *tx)
                        .await
                        .map_err(db(STEP))?;
                }
                if !plan.remove_repeatables.is_empty() {
                    sqlx::query(
                        "DELETE FROM _ekbatan_migrations WHERE type = 'REPEATABLE' AND NOT success",
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(db(STEP))?;
                }
                for (version, checksum, description, _) in &plan.align {
                    sqlx::query(
                        "UPDATE _sqlx_migrations SET checksum = ?, description = ? \
                         WHERE version = ?",
                    )
                    .bind(checksum)
                    .bind(description)
                    .bind(version)
                    .execute(&mut *tx)
                    .await
                    .map_err(db(STEP))?;
                }
                for row in &rows {
                    insert_mysql(&mut tx, row).await.map_err(db(STEP))?;
                    if let Some(version) = row.version {
                        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
                            .bind(version)
                            .execute(&mut *tx)
                            .await
                            .map_err(db(STEP))?;
                    }
                }
                tx.commit().await.map_err(db(STEP))
            }
        }
    }
}

/// The name sqlx's migrator locks on MySQL and MariaDB (`generate_lock_id` in sqlx-mysql), so
/// this release and one before it, which took sqlx's lock, wait for each other.
async fn mysql_lock_name(connection: &mut MySqlConnection) -> Result<String, sqlx::Error> {
    let database = sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
        .fetch_one(&mut *connection)
        .await?
        .unwrap_or_default();
    Ok(lock_name(&database))
}

fn lock_name(database: &str) -> String {
    format!(
        "{:x}",
        0x3d32_ad9e_i64 * i64::from(crc32(database.as_bytes()))
    )
}

/// CRC-32 (ISO-HDLC, as zlib's), as sqlx's lock name uses it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

async fn insert_pg(connection: &mut PgConnection, row: &NewRow<'_>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO _ekbatan_migrations (installed_rank, type, version, description, checksum, \
         newest_version, installed_on, success, execution_time) \
         VALUES ($1, $2, $3, $4, $5, $6, now() AT TIME ZONE 'UTC', $7, $8)",
    )
    .bind(row.rank)
    .bind(row.row_type.as_str())
    .bind(row.version)
    .bind(row.description)
    .bind(row.checksum)
    .bind(row.newest_version)
    .bind(row.success)
    .bind(row.execution_time)
    .execute(connection)
    .await
    .map(|_| ())
}

async fn insert_mysql(
    connection: &mut MySqlConnection,
    row: &NewRow<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO _ekbatan_migrations (installed_rank, type, version, description, checksum, \
         newest_version, installed_on, success, execution_time) \
         VALUES (?, ?, ?, ?, ?, ?, UTC_TIMESTAMP(6), ?, ?)",
    )
    .bind(row.rank)
    .bind(row.row_type.as_str())
    .bind(row.version)
    .bind(row.description)
    .bind(row.checksum)
    .bind(row.newest_version)
    .bind(row.success)
    .bind(row.execution_time)
    .execute(connection)
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::{crc32, lock_name};

    #[test]
    fn the_lock_name_is_sqlx_own() {
        // CRC-32's check value.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        // sqlx-mysql's generate_lock_id("test"): 0x3d32ad9e * crc32("test") (0xd87f7e0c), in hex.
        assert_eq!(
            lock_name("test"),
            format!("{:x}", 0x3d32_ad9e_i64 * 0xd87f_7e0c_i64)
        );
    }
}
