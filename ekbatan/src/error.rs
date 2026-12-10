use std::fmt;

use crate::ShardIdentifier;

#[derive(Debug)]
pub enum Error {
    /// A query failed.
    Database(diesel::result::Error),
    /// No connection could be had: the database refused one, or none was free in time.
    Pool(String),
    NotFound {
        table: String,
        id: String,
    },
    /// Someone saved a newer version first: Java's `StaleRecordException`.
    StaleRecord {
        table: String,
        id: String,
        version: i64,
    },
    /// A row on one shard, written with a transaction on another.
    WrongShard {
        transaction: ShardIdentifier,
        row: ShardIdentifier,
    },
    UnknownShard(ShardIdentifier),
    /// A row that doesn't make a valid model.
    Mapping(String),
    /// A value that can't be used: one a model or entity can't have (Java's `Validate` failures),
    /// or an argument such as a blank lock key (Java's `IllegalArgumentException`).
    Invalid(String),
    /// Models on two shards in one call that must stay on one: Java's `CrossShardException`.
    CrossShard {
        first: ShardIdentifier,
        second: ShardIdentifier,
    },
    /// A bulk update matched fewer rows than models: some were saved by someone else first.
    StaleRecords {
        table: String,
        expected: usize,
        updated: usize,
    },
    /// One row was expected and a shard had more: jOOQ's `TooManyRowsException`.
    TooManyRows {
        table: String,
    },
    /// Something that should not happen: Java's `IllegalStateException`.
    Unexpected(String),
    /// A setting that can't work, such as a pool of zero connections.
    Config(String),
    /// Migrating or repairing one target (`name (group:member)`) failed, or was refused because
    /// its files and its history disagree.
    Migration {
        target: String,
        source: crate::migration::MigrationError,
    },
    /// A value that can't be written as JSON, or JSON that can't be read back.
    Json(serde_json::Error),
    /// An action's own failure: what a Java action throws. Carries the app's error, which
    /// `ExecutionConfiguration` can retry by type.
    Action(Box<dyn std::error::Error + Send + Sync>),
    /// What the scheduler under the distributed jobs refused or failed at (the db-scheduler
    /// port's error): a schedule that can't be built, a setting it refuses, a failed poll.
    Scheduler(db_scheduler::Error),
    /// A keyed lock's backend failed: no connection, or the lock's command failed. Java's
    /// `LockAcquisitionException`, with its cause: an ekbatan `Error` from the SQL provider
    /// (`Database`, `Pool`), a `redis::RedisError` from the Redis one. A key that stays taken is
    /// not an error: `try_acquire` answers `None`.
    Lock {
        key: String,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl Error {
    /// The variant's name, `StaleRecord`: what a log line gives where Java gives the exception's
    /// class, as in `Transaction rolled back [shard=(0,0)]: StaleRecord`.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Error::Database(_) => "Database",
            Error::Pool(_) => "Pool",
            Error::NotFound { .. } => "NotFound",
            Error::StaleRecord { .. } => "StaleRecord",
            Error::WrongShard { .. } => "WrongShard",
            Error::UnknownShard(_) => "UnknownShard",
            Error::Mapping(_) => "Mapping",
            Error::Invalid(_) => "Invalid",
            Error::CrossShard { .. } => "CrossShard",
            Error::StaleRecords { .. } => "StaleRecords",
            Error::TooManyRows { .. } => "TooManyRows",
            Error::Unexpected(_) => "Unexpected",
            Error::Config(_) => "Config",
            Error::Migration { .. } => "Migration",
            Error::Json(_) => "Json",
            Error::Action(_) => "Action",
            Error::Scheduler(_) => "Scheduler",
            Error::Lock { .. } => "Lock",
        }
    }

    /// A panic caught at a boundary the framework guards (a job's run, a handler's delivery),
    /// as a failure carrying the panic's message: Java's scheduler catches every `Throwable`.
    pub(crate) fn from_panic(what: &str, panic: Box<dyn std::any::Any + Send>) -> Self {
        let message = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned());
        Error::Unexpected(format!("{what} panicked: {message}"))
    }

    /// Wraps an app's own error as an action failure: `Err(Error::action(InsufficientFunds))`.
    pub fn action(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Error::Action(Box::new(error))
    }

    /// The app's error inside `Error::Action`, if it is an `E`.
    pub fn action_error<E: std::error::Error + 'static>(&self) -> Option<&E> {
        match self {
            Error::Action(error) => error.downcast_ref::<E>(),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error::Json(error)
    }
}

impl From<diesel::result::Error> for Error {
    fn from(error: diesel::result::Error) -> Self {
        Error::Database(error)
    }
}

impl From<db_scheduler::Error> for Error {
    fn from(error: db_scheduler::Error) -> Self {
        Error::Scheduler(error)
    }
}

/// sqlx is left only under the migrator and schemagen's schema reading.
impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Error::Unexpected(format!("database error: {error}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Database(error) => write!(f, "database error: {error}"),
            Error::Pool(message) => write!(f, "no database connection: {message}"),
            Error::NotFound { table, id } => write!(f, "no row {id} in {table}"),
            Error::StaleRecord { table, id, version } => {
                write!(f, "{table} {id} is no longer at version {version}")
            }
            Error::WrongShard { transaction, row } => {
                write!(
                    f,
                    "a transaction on shard {transaction} can't reach a row on shard {row}"
                )
            }
            Error::UnknownShard(shard) => write!(f, "no database for shard {shard}"),
            Error::Mapping(message) => write!(f, "{message}"),
            Error::Invalid(message) => write!(f, "{message}"),
            Error::Config(message) => write!(f, "invalid configuration: {message}"),
            Error::CrossShard { first, second } => {
                write!(
                    f,
                    "one call can't write to shard {first} and shard {second}"
                )
            }
            Error::StaleRecords {
                table,
                expected,
                updated,
            } => {
                write!(
                    f,
                    "expected to update {expected} rows of {table} but updated {updated}"
                )
            }
            Error::TooManyRows { table } => write!(f, "more than one row of {table} matched"),
            Error::Unexpected(message) => write!(f, "{message}"),
            Error::Json(error) => write!(f, "JSON error: {error}"),
            Error::Migration { target, source } => write!(f, "{target}: {source}"),
            Error::Action(error) => write!(f, "{error}"),
            Error::Scheduler(error) => write!(f, "{error}"),
            Error::Lock { key, source } => {
                write!(f, "lock '{key}' could not be acquired: {source}")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Database(error) => Some(error),
            Error::Json(error) => Some(error),
            Error::Migration { source, .. } => Some(source),
            Error::Action(error) => Some(&**error),
            Error::Scheduler(error) => Some(error),
            Error::Lock { source, .. } => Some(&**source),
            _ => None,
        }
    }
}
