//! Ekbatan for Rust: models with history, actions that write them with their events in one
//! transaction per shard, on PostgreSQL, MySQL and MariaDB (Diesel for typed SQL, diesel-async
//! and bb8 for connections; migrations run on the same drivers, by Flyway's rules). Modules
//! follow Java's packages:
//!
//! - `domain`: `Model`, `Entity`, `ModelEvent`, `Id`.
//! - `shard`: `ShardIdentifier`, `ShardedId`, `ShardingStrategy`.
//! - `config`: `DataSourceConfig`, `ShardingConfig`, `EkbatanConfig`.
//! - `persistence`: `ConnectionProvider`, `TransactionManager`, `DatabaseRegistry`, `Db`.
//! - `repository`: `AbstractRepository`, `RepositoryRegistry`, the ready-made methods.
//! - `action`: `ActionPlan`, `ActionRegistry`, the executor, the event log.
//! - `migration`, `keyed_lock`, `distributed_jobs`, `local_event_handler`, `json`.
//!
//! Two APIs over one engine: `blocking` (plain names, for code that is not async, as
//! `reqwest::blocking`) and `aio` (`Async*` names, Python's `ekbatan.aio`). What both share is in
//! the topic modules. The async code is the engine; the blocking API waits on
//! it (`block_on`), on a tokio runtime of its own.

pub mod action;
pub mod aio;
pub mod blocking;
mod clock;
pub mod config;
pub mod distributed_jobs;
pub mod domain;
mod error;
pub mod json;
pub mod keyed_lock;
pub mod local_event_handler;
pub mod migration;
pub mod persistence;
pub mod repository;
pub mod shard;
pub mod telemetry;

pub use clock::{Clock, Instant, SystemClock, truncate_to_micros};
pub use config::{
    DataSourceConfig, EkbatanConfig, MYSQL_PROPERTIES, POSTGRES_PROPERTIES, SQLITE_PROPERTIES,
    ShardGroupConfig, ShardMemberConfig, ShardingConfig, canonical_key,
};
/// The port of db-scheduler the distributed jobs run on, for what `distributed_jobs` does not
/// re-export (its client, listeners, other task kinds).
pub use db_scheduler;
pub use domain::{
    AnyModelEvent, Entity, EntityBase, EntityBuilderBase, GenericState, Id, Model, ModelBase,
    ModelBuilderBase, ModelEvent, ModelId, Persistable, event_type_name,
};
pub use error::Error;
pub use persistence::{
    AnyConnection, Connection, ConnectionProvider, DatabaseRegistry, DbDecimal, DbDecimalSql,
    DbInstant, DbInstantSql, DbJson, DbJsonSql, DbUuid, DbUuidSql, Dialect, MultiBackend,
    TransactionManager, UnknownShardPolicy,
};
/// The Redis client crate the Redis keyed lock provider runs on (the `redis` feature), so an app
/// builds its `redis::Client` with the same version: `ekbatan::redis::Client::open(url)`.
#[cfg(feature = "redis")]
pub use redis;
pub use repository::{AbstractRepository, Condition, RepositoryDatabases, TableRecord};
/// The JSON crate ekbatan runs on, which a generated schema's JSON columns are read with
/// (`ekbatan::serde_json::Value`), so an app needs no version of its own to match.
pub use serde_json;
pub use shard::{DefaultShard, ShardIdentifier, ShardKey, ShardedId, ShardingStrategy};

/// The async twins, by their short path inside the crate.
pub(crate) use aio::{AsyncDb, AsyncDbs, AsyncTransaction};

/// `#[model]`, `#[entity]`, `#[model_event]`, `#[action_params]`, `#[action]`, `#[repository]`:
/// see `ekbatan-macros`. `#[action]` shares its name with the `action` module: a macro and a
/// module live apart, as serde's `Serialize` trait and derive do.
pub use ekbatan_macros::{
    action, action_params, embed_migrations, entity, model, model_event, repository,
};

/// What the macros' output refers to, so an app needs no serde dependency of its own.
#[doc(hidden)]
pub mod __private {
    pub use serde;

    /// What makes `AnyModelEvent` the macro's alone: `#[model_event]` implements it, and nothing
    /// else should. An event written by hand could name itself otherwise than its type, and the
    /// handlers, which subscribe by the type's name, would never be given it.
    pub trait ModelEventSeal {}
}

/// The module `ekbatan-schemagen` wrote in `build.rs` (`$OUT_DIR/schema.rs`): put it in the
/// app's `schema.rs`.
#[macro_export]
macro_rules! include_schema {
    () => {
        include!(concat!(env!("OUT_DIR"), "/schema.rs"));
    };
}
