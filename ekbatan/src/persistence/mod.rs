//! Where the databases are and how statements reach them: Java's `io.ekbatan.core.persistence`
//! (and its `DatabaseRegistry`).
//!
//! - `ConnectionProvider`: one database's pool. Lends connections (`Connection`).
//! - `TransactionManager`: one shard's primary and replica pools, and its transactions.
//! - `DatabaseRegistry`: every shard's `TransactionManager`.
//! - `Db` (`AsyncDb`): where statements run and which SQL to write, jOOQ's `DSLContext`;
//!   `Transaction` (`AsyncTransaction`): a connection with a transaction open on it. These two
//!   come in a blocking and an async kind (`blocking` and `aio` here).

mod any_connection;
mod connect;
mod connection;
mod db;
mod decimal;
pub(crate) mod eventlog;
mod instant;
mod json;
mod other;
mod registry;
pub mod sqlite;
pub(crate) mod tables;
mod transaction;
mod uuid;

pub(crate) mod aio;
pub(crate) mod blocking;

pub use any_connection::{AnyConnection, MultiBackend};
pub(crate) use connect::PooledAnyConnection;
pub(crate) use connect::{DieselPool, DriverConnection, Role, diesel_pool, driver_connection};
pub use connection::{Connection, ConnectionProvider};
pub use db::Dialect;
pub use decimal::{DbDecimal, DbDecimalSql};
pub(crate) use eventlog::DEFAULT_EVENTLOG_SCHEMA;
pub use instant::{DbInstant, DbInstantSql};
pub use json::{DbJson, DbJsonSql};
pub use other::{DbAsBytes, DbAsText, DbBytes, DbCast, DbOtherSql, SqlCasts};
pub use registry::{DatabaseRegistry, DatabaseRegistryBuilder, UnknownShardPolicy};
pub use transaction::TransactionManager;
pub use uuid::{DbUuid, DbUuidSql};
