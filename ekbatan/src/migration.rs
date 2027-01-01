//! Java's `FlywayMigrator`, with Flyway 13.10.3's rules: brings each shard's database up to
//! date when the app starts, from SQL files named as Flyway names them (`V1__wallets.sql`,
//! `V1.1__fix.sql`, `R__wallet_view.sql`).
//!
//! It connects as the app does (the same `DataSourceConfig`, driver and settings) and keeps
//! Flyway's history table, `flyway_schema_history`, with the rows Flyway writes: the same
//! versions, descriptions, scripts, CRC-32 checksums and types. It takes Flyway's lock (the same
//! PostgreSQL advisory lock number, the same MySQL named lock), applies what Flyway would apply
//! in the same order, refuses what Flyway refuses with Flyway's messages, and `repair`,
//! `baseline`, `validate` and `info` do what Flyway's commands do.
//!
//! A file runs in a transaction exactly when Flyway would run it in one: unless it holds a
//! statement PostgreSQL can't run in a transaction (`CREATE INDEX CONCURRENTLY`, `VACUUM`, ...),
//! or its `.sql.conf` file says `executeInTransaction=false`. (MySQL and MariaDB commit each DDL
//! statement on their own anyway.)
//!
//! What is Flyway's own machinery is not copied: files are cut into statements by a simple
//! splitter (semicolons outside quotes, comments and `$$` bodies; MySQL's `DELIMITER`), not by
//! Flyway's SQL parser; see `docs/FLYWAY-LEDGER.md` for every rule and what differs by design.
//!
//! ```ignore
//! Migrator::builder()
//!     .with_target(Migrator::target(ShardIdentifier::new(0, 0), config))
//!     .locations(["migrations"])
//!     .migrate()
//!     .await?;
//! ```

mod checksum;
mod convert;
mod database;
mod history;
mod info;
mod names;
mod placeholders;
mod resolver;
mod runner;
mod script_config;
mod statements;
mod time_format;
mod version;

use std::fmt;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use tracing::{Instrument, error, info};

use crate::{DataSourceConfig, Error, ShardIdentifier};
pub use info::MigrationState;
use names::NameRules;
use runner::{Command, Outcome, Settings};

/// Where `migrate` reads files when no location is given: Java's `classpath:db/migration`.
pub const DEFAULT_LOCATION: &str = "migrations";

/// One database to migrate: Java's `FlywayMigrator.Target`.
#[derive(Clone, Debug)]
pub struct MigrationTarget {
    pub shard: ShardIdentifier,
    pub name: String,
    pub data_source_config: DataSourceConfig,
}

impl MigrationTarget {
    /// `name (group:member)`, as Java's `FlywayMigrator` writes a target.
    fn label(&self) -> String {
        format!("{} ({}:{})", self.name, self.shard.group, self.shard.member)
    }
}

/// Where migration files come from: a folder read at run time, or files built into the binary
/// with `embed_migrations!` (each `(path inside the folder, text)`).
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

/// A migration a command applied or changed: Flyway's `MigrateOutput` and `RepairOutput`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationOutput {
    /// The version as written (`1.1`); empty for a repeatable migration, as in Flyway.
    pub version: String,
    pub description: String,
    /// The file's path inside its location (`sub/V1__x.sql`): the history's `script`.
    pub script: String,
    /// Milliseconds; 0 for repair's outputs.
    pub execution_time: i32,
}

/// What one target's migration did: Java's `FlywayMigrator.Result`, with Flyway's
/// `MigrateResult`.
#[derive(Clone, Debug)]
pub struct MigrationResult {
    pub target: MigrationTarget,
    /// The schema's version before the run; `None` for an empty schema.
    pub initial_schema_version: Option<String>,
    /// The last version this run applied; `None` when it applied no versioned migration.
    pub target_schema_version: Option<String>,
    /// What this run applied, in order.
    pub migrations: Vec<MigrationOutput>,
    pub migrations_executed: usize,
}

/// What `repair` did on one target: Flyway's `RepairResult`.
#[derive(Clone, Debug)]
pub struct RepairResult {
    pub target: MigrationTarget,
    /// Failed migrations whose rows were removed.
    pub migrations_removed: Vec<MigrationOutput>,
    /// Applied migrations whose files are gone, now marked deleted.
    pub migrations_deleted: Vec<MigrationOutput>,
    /// Applied migrations now recorded as their files are (checksum, description, type).
    pub migrations_aligned: Vec<MigrationOutput>,
    /// Flyway's `repairActions`: "Removed failed migrations", "Marked missing migrations as
    /// deleted", "Aligned applied migration checksums", for those that happened.
    pub repair_actions: Vec<String>,
}

/// What `validate` found on one target, when it passed: Flyway's `ValidateResult`.
#[derive(Clone, Debug)]
pub struct ValidateResult {
    pub target: MigrationTarget,
    /// How many migrations were validated.
    pub validate_count: usize,
    /// Flyway's warnings ("No migrations found. ...").
    pub warnings: Vec<String>,
}

/// What `baseline` did on one target: Flyway's `BaselineResult`.
#[derive(Clone, Debug)]
pub struct BaselineResult {
    pub target: MigrationTarget,
    pub successfully_baselined: bool,
    pub baseline_version: Option<String>,
}

/// One migration as `info` sees it: Flyway's `MigrationInfo`.
#[derive(Clone, Debug)]
pub struct MigrationInfo {
    pub version: Option<String>,
    pub description: String,
    /// The history's `type`: `SQL`, `BASELINE`, `DELETE`, ...
    pub kind: String,
    pub script: String,
    pub checksum: Option<i32>,
    pub installed_rank: Option<i32>,
    pub installed_on: Option<NaiveDateTime>,
    pub installed_by: Option<String>,
    pub execution_time: Option<i32>,
    pub state: MigrationState,
}

/// What `info` found on one target: Flyway's `MigrationInfoService`.
#[derive(Clone, Debug)]
pub struct InfoResult {
    pub target: MigrationTarget,
    /// The current version (Flyway's `current()`); `None` for an empty schema.
    pub schema_version: Option<String>,
    /// Every migration, files and history rows together, in Flyway's order.
    pub migrations: Vec<MigrationInfo>,
}

/// What went wrong on one target: the `source` of [`Error::Migration`]. Each message is
/// Flyway's.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MigrationError {
    /// Validation failed (`validate`, or `migrate` validating first): Flyway's
    /// `FlywayValidateException`. Nothing was run.
    Validate {
        /// `Migrations have failed validation`, or why there was nothing to validate.
        error: String,
        /// One line per migration that failed validation.
        problems: Vec<String>,
    },
    /// A migration failed: Flyway's `FlywayMigrateException`. What ran before it stays.
    Failed {
        /// The failed migration's version as written; `None` for a repeatable migration.
        version: Option<String>,
        description: String,
        /// Its changes were rolled back with it (PostgreSQL, in a transaction): nothing of it is
        /// left, and no history row records it.
        rolled_back: bool,
        /// Flyway's message: the script, the SQL state, the error code, the database's message,
        /// the file and the line.
        message: String,
    },
    /// Anything else Flyway refuses or fails at, in Flyway's words.
    Other(String),
}

impl fmt::Display for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrationError::Validate { error, problems } => write!(
                f,
                "Validate failed: {error}\n{}\nNeed more flexibility with validation rules? \
                 Learn more: {}",
                problems.join("\n"),
                info::help_link!(
                    "flyway-blog/older-posts/customize-validation-rules-with-ignoremigrationpatterns"
                )
            ),
            MigrationError::Failed { message, .. } | MigrationError::Other(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for MigrationError {}

/// Java's `FlywayMigrator`.
pub struct Migrator;

impl Migrator {
    pub fn builder() -> MigratorBuilder {
        MigratorBuilder {
            targets: Vec::new(),
            settings: Settings::default(),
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

/// Java's `FlywayMigrator.Builder`; the settings are Flyway's (Java's `customize(...)`), each
/// with Flyway's default.
pub struct MigratorBuilder {
    targets: Vec<MigrationTarget>,
    settings: Settings,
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

    /// Replaces the locations (default: the `migrations` folder): Flyway's `locations`. Files
    /// from all of them are applied together, in version order. None given is the default one,
    /// as in Java's `FlywayMigrator`; a blank one is refused when the command runs.
    pub fn locations(
        mut self,
        locations: impl IntoIterator<Item = impl Into<MigrationLocation>>,
    ) -> Self {
        self.settings.locations = locations.into_iter().map(Into::into).collect();
        if self.settings.locations.is_empty() {
            self.settings.locations = vec![MigrationLocation::from(DEFAULT_LOCATION)];
        }
        self
    }

    /// The history table's name: Flyway's `table` (default `flyway_schema_history`).
    pub fn table(mut self, table: impl Into<String>) -> Self {
        self.settings.table = table.into();
        self
    }

    /// Flyway's `sqlMigrationPrefix` (default `V`).
    pub fn sql_migration_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.names.versioned_prefix = prefix.into();
        self
    }

    /// Flyway's `repeatableSqlMigrationPrefix` (default `R`).
    pub fn repeatable_sql_migration_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.names.repeatable_prefix = prefix.into();
        self
    }

    /// Flyway's `baselineMigrationPrefix` (default `B`).
    pub fn baseline_migration_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.names.baseline_prefix = prefix.into();
        self
    }

    /// Flyway's `sqlMigrationSeparator` (default `__`).
    pub fn sql_migration_separator(mut self, separator: impl Into<String>) -> Self {
        self.settings.names.separator = separator.into();
        self
    }

    /// Flyway's `sqlMigrationSuffixes` (default `.sql`).
    pub fn sql_migration_suffixes(
        mut self,
        suffixes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.settings.names.suffixes = suffixes.into_iter().map(Into::into).collect();
        self
    }

    /// Flyway's `validateMigrationNaming` (default false): refuse `.sql` files whose names
    /// aren't a migration's, instead of skipping them with a line in the log.
    pub fn validate_migration_naming(mut self, validate: bool) -> Self {
        self.settings.validate_migration_naming = validate;
        self
    }

    /// Flyway's `placeholderReplacement` (default true).
    pub fn placeholder_replacement(mut self, replace: bool) -> Self {
        self.settings.placeholder_replacement = replace;
        self
    }

    /// One of Flyway's `placeholders`: `${name}` in a file becomes `value`.
    pub fn placeholder(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.settings.placeholders.push((name.into(), value.into()));
        self
    }

    /// Flyway's `placeholderPrefix` (default `${`).
    pub fn placeholder_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.placeholder_prefix = prefix.into();
        self
    }

    /// Flyway's `placeholderSuffix` (default `}`).
    pub fn placeholder_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.settings.placeholder_suffix = suffix.into();
        self
    }

    /// Flyway's `placeholderSeparator` (default `:`), which joins `flyway` and a built-in
    /// placeholder's name.
    pub fn placeholder_separator(mut self, separator: impl Into<String>) -> Self {
        self.settings.placeholder_separator = separator.into();
        self
    }

    /// Flyway's `target` (default `latest`): `latest`, `current`, `next` or a version. A
    /// trailing `?` (`5?`) means a missing version is no error, as in Flyway.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.settings.target = target.into();
        self
    }

    /// Flyway's `outOfOrder` (default false): apply a file whose version is below the newest
    /// applied one.
    pub fn out_of_order(mut self, out_of_order: bool) -> Self {
        self.settings.out_of_order = out_of_order;
        self
    }

    /// Flyway's `ignoreMigrationPatterns` (default `*:future`): `type:state` patterns
    /// validation lets pass.
    pub fn ignore_migration_patterns(
        mut self,
        patterns: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.settings.ignore_migration_patterns = patterns.into_iter().map(Into::into).collect();
        self
    }

    /// Flyway's `validateOnMigrate` (default true).
    pub fn validate_on_migrate(mut self, validate: bool) -> Self {
        self.settings.validate_on_migrate = validate;
        self
    }

    /// Flyway's `baselineOnMigrate` (default false): `migrate` on a schema that has objects
    /// but no history records a baseline first.
    pub fn baseline_on_migrate(mut self, baseline: bool) -> Self {
        self.settings.baseline_on_migrate = baseline;
        self
    }

    /// Flyway's `baselineVersion` (default `1`).
    pub fn baseline_version(mut self, version: impl Into<String>) -> Self {
        self.settings.baseline_version = version.into();
        self
    }

    /// Flyway's `baselineDescription` (default `<< Flyway Baseline >>`).
    pub fn baseline_description(mut self, description: impl Into<String>) -> Self {
        self.settings.baseline_description = description.into();
        self
    }

    /// Flyway's `executeInTransaction` (default true): false runs every file outside a
    /// transaction.
    pub fn execute_in_transaction(mut self, in_transaction: bool) -> Self {
        self.settings.execute_in_transaction = in_transaction;
        self
    }

    /// Flyway's `mixed` (default false): allow a file mixing statements that can run in a
    /// transaction with ones that can't.
    pub fn mixed(mut self, mixed: bool) -> Self {
        self.settings.mixed = mixed;
        self
    }

    /// Flyway's `installedBy` (default: the database user).
    pub fn installed_by(mut self, installed_by: impl Into<String>) -> Self {
        self.settings.installed_by = Some(installed_by.into());
        self
    }

    /// Flyway's `lockRetryCount`: how many more times, a second apart, PostgreSQL's lock is
    /// tried before the run fails; negative tries as long as it takes. The default is -1, not
    /// Flyway's 50: every database waits for another process's migration, however long it runs.
    pub fn lock_retry_count(mut self, count: i32) -> Self {
        self.settings.lock_retry_count = count;
        self
    }

    /// Flyway's `postgresql.transactional.lock` (default true): the lock lasts a transaction on
    /// a connection of its own; false takes a session lock on the one connection.
    pub fn postgresql_transactional_lock(mut self, transactional: bool) -> Self {
        self.settings.postgresql_transactional_lock = transactional;
        self
    }

    /// Flyway's `failOnMissingLocations` (default false).
    pub fn fail_on_missing_locations(mut self, fail: bool) -> Self {
        self.settings.fail_on_missing_locations = fail;
        self
    }

    /// Flyway's `createSchemas`: create the history's schema when it is missing. The default is
    /// false, not Flyway's true: a missing schema stops the run with the database's own error,
    /// after Flyway's warning, and whoever owns the database creates it.
    pub fn create_schemas(mut self, create: bool) -> Self {
        self.settings.create_schemas = create;
        self
    }

    /// Flyway's `outputQueryResults` (default true): a migration's query results are logged as
    /// a table.
    pub fn output_query_results(mut self, output: bool) -> Self {
        self.settings.output_query_results = output;
        self
    }

    /// Flyway's `migrate`, on each target in turn, stopping at the first failure and saying
    /// which targets were already migrated: a cluster can be left half-migrated, and the error
    /// alone wouldn't say which half.
    pub async fn migrate(self) -> Result<Vec<MigrationResult>, Error> {
        let mut results = Vec::new();
        for (target, outcome) in self.run(Command::Migrate, "Migrating", "migrated").await? {
            let Outcome::Migrate {
                initial,
                target: version,
                migrations,
            } = outcome
            else {
                unreachable!("migrate gives a migrate outcome");
            };
            results.push(MigrationResult {
                target,
                initial_schema_version: initial,
                target_schema_version: version,
                migrations_executed: migrations.len(),
                migrations,
            });
        }
        Ok(results)
    }

    /// Flyway's `validate`, on each target in turn: refused with every problem found, or the
    /// count validated.
    pub async fn validate(self) -> Result<Vec<ValidateResult>, Error> {
        let mut results = Vec::new();
        for (target, outcome) in self
            .run(Command::Validate, "Validating", "validated")
            .await?
        {
            let Outcome::Validate { count, warnings } = outcome else {
                unreachable!("validate gives a validate outcome");
            };
            results.push(ValidateResult {
                target,
                validate_count: count,
                warnings,
            });
        }
        Ok(results)
    }

    /// Flyway's `repair`, on each target in turn, in one transaction and under the migration
    /// lock; it changes the history only, never the schema:
    ///
    /// 1. removes the rows of failed migrations (MySQL and MariaDB keep them), so the next run
    ///    applies them again, once the schema is put right;
    /// 2. marks an applied migration whose file is gone as deleted;
    /// 3. records the checksum, description and type an applied file has now.
    pub async fn repair(self) -> Result<Vec<RepairResult>, Error> {
        let mut results = Vec::new();
        for (target, outcome) in self.run(Command::Repair, "Repairing", "repaired").await? {
            let Outcome::Repair {
                removed,
                deleted,
                aligned,
                actions,
            } = outcome
            else {
                unreachable!("repair gives a repair outcome");
            };
            results.push(RepairResult {
                target,
                migrations_removed: removed,
                migrations_deleted: deleted,
                migrations_aligned: aligned,
                repair_actions: actions,
            });
        }
        Ok(results)
    }

    /// Flyway's `baseline`, on each target in turn: starts the history of a database that
    /// already has its schema, at `baseline_version`.
    pub async fn baseline(self) -> Result<Vec<BaselineResult>, Error> {
        let mut results = Vec::new();
        for (target, outcome) in self
            .run(Command::Baseline, "Baselining", "baselined")
            .await?
        {
            let Outcome::Baseline { baselined, version } = outcome else {
                unreachable!("baseline gives a baseline outcome");
            };
            results.push(BaselineResult {
                target,
                successfully_baselined: baselined,
                baseline_version: version,
            });
        }
        Ok(results)
    }

    /// Flyway's `info`, on each target in turn: every migration with its state. Writes nothing.
    pub async fn info(self) -> Result<Vec<InfoResult>, Error> {
        let mut results = Vec::new();
        for (target, outcome) in self.run(Command::Info, "Reading", "read").await? {
            let Outcome::Info {
                current,
                migrations,
            } = outcome
            else {
                unreachable!("info gives an info outcome");
            };
            results.push(InfoResult {
                target,
                schema_version: current,
                migrations,
            });
        }
        Ok(results)
    }

    /// Runs `command` on each target in turn, with Java's `FlywayMigrator` lines and log
    /// fields around each, and stops at the first failure.
    async fn run(
        self,
        command: Command,
        doing: &str,
        done_word: &str,
    ) -> Result<Vec<(MigrationTarget, Outcome)>, Error> {
        if self.targets.is_empty() {
            return Err(Error::Config(
                "at least one migration target is required".to_owned(),
            ));
        }
        let blank = |location: &MigrationLocation| {
            matches!(location, MigrationLocation::Dir(dir)
                if dir.to_string_lossy().trim().is_empty())
        };
        if self.settings.locations.iter().any(blank) {
            return Err(Error::Config(
                "locations cannot contain blank values".to_owned(),
            ));
        }
        // A target, pattern or baseline version Flyway can't read is refused on each target
        // once connected, by the commands that read it: Flyway's own error.
        let mut done: Vec<(MigrationTarget, Outcome)> = Vec::new();
        for target in self.targets {
            let label = target.label();
            let span = tracing::info_span!(
                "migration",
                ekbatanShard = %format!("{}:{}", target.shard.group, target.shard.member),
                ekbatanTarget = %target.name,
            );
            let outcome = async {
                info!("{doing} {label}");
                let outcome =
                    runner::run(command, &target.data_source_config, &self.settings).await;
                match &outcome {
                    Ok(Outcome::Migrate {
                        initial,
                        target: version,
                        migrations,
                    }) => {
                        // Java: the target version, else the initial one, else "<< empty >>".
                        let version = version
                            .as_deref()
                            .or(initial.as_deref())
                            .unwrap_or("<< empty >>");
                        info!(
                            "{label} is at version {version} ({} applied)",
                            migrations.len()
                        );
                    }
                    Ok(_) => {}
                    Err(_) => error!("{doing} {label} failed"),
                }
                outcome
            }
            .instrument(span)
            .await;
            match outcome {
                Ok(outcome) => done.push((target, outcome)),
                Err(failure) => {
                    let names: Vec<&str> = done.iter().map(|(t, _)| t.name.as_str()).collect();
                    error!(
                        "Stopped at {label}; already {done_word}: [{}]",
                        names.join(", ")
                    );
                    return Err(match failure {
                        runner::Failure::Connect(error) => error,
                        runner::Failure::Migration(source) => Error::Migration {
                            target: label,
                            source,
                        },
                    });
                }
            }
        }
        Ok(done)
    }
}

impl fmt::Display for MigrationResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} applied, now at {}",
            self.target.label(),
            self.migrations_executed,
            self.target_schema_version
                .as_deref()
                .or(self.initial_schema_version.as_deref())
                .unwrap_or("<< empty >>")
        )
    }
}

impl fmt::Display for RepairResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} removed, {} marked deleted, {} aligned",
            self.target.label(),
            self.migrations_removed.len(),
            self.migrations_deleted.len(),
            self.migrations_aligned.len()
        )
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            locations: vec![MigrationLocation::from(DEFAULT_LOCATION)],
            table: history::DEFAULT_TABLE.to_owned(),
            names: NameRules::default(),
            validate_migration_naming: false,
            placeholder_replacement: true,
            placeholders: Vec::new(),
            placeholder_prefix: "${".to_owned(),
            placeholder_suffix: "}".to_owned(),
            placeholder_separator: ":".to_owned(),
            target: "latest".to_owned(),
            out_of_order: false,
            ignore_migration_patterns: vec!["*:future".to_owned()],
            validate_on_migrate: true,
            baseline_on_migrate: false,
            baseline_version: "1".to_owned(),
            baseline_description: "<< Flyway Baseline >>".to_owned(),
            execute_in_transaction: true,
            mixed: false,
            installed_by: None,
            // Flyway's 50 gives up on PostgreSQL only (its MySQL lock waits on), and crashes
            // every instance waiting behind a migration longer than that; a dead holder can't
            // block anyone, as the lock is the database session's. So: as long as it takes.
            lock_retry_count: -1,
            postgresql_transactional_lock: true,
            fail_on_missing_locations: false,
            // A schema is made by whoever owns the database, never by the migrator unasked.
            create_schemas: false,
            output_query_results: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dialect;

    #[test]
    fn the_lock_is_waited_for_and_no_schema_is_created_unless_asked() {
        let settings = Migrator::builder().settings;
        assert_eq!(settings.lock_retry_count, -1);
        assert!(!settings.create_schemas);
        let asked = Migrator::builder()
            .lock_retry_count(50)
            .create_schemas(true)
            .settings;
        assert_eq!(asked.lock_retry_count, 50);
        assert!(asked.create_schemas);
    }

    #[test]
    fn no_location_is_the_default_one_as_in_javas_flyway_migrator() {
        // Java's `FlywayMigrator.Builder.locations()` with none: `normalizeLocations` gives
        // `DEFAULT_LOCATION`.
        let builder = Migrator::builder().locations(Vec::<PathBuf>::new());
        assert!(
            matches!(
                &builder.settings.locations[..],
                [MigrationLocation::Dir(dir)] if dir == Path::new(DEFAULT_LOCATION)
            ),
            "{:?}",
            builder.settings.locations
        );
    }

    #[tokio::test]
    async fn a_blank_location_is_refused_as_in_javas_flyway_migrator() {
        // Refused before anything connects: the target's port has no server.
        let config = DataSourceConfig::new(
            Dialect::Postgres,
            "postgres://127.0.0.1:9/none".to_owned(),
            1,
        );
        for blank in ["", "  "] {
            let refused = Migrator::builder()
                .with_target(Migrator::target(ShardIdentifier::new(0, 0), config.clone()))
                .locations(["migrations", blank])
                .migrate()
                .await
                .unwrap_err();
            assert_eq!(
                refused.to_string(),
                "invalid configuration: locations cannot contain blank values"
            );
        }
    }
}
