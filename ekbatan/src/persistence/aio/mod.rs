//! The async kind: `AsyncDb`, `AsyncDbs`, `AsyncTransaction`, and the `.as_async()` views
//! `AsyncTransactionManager` and `AsyncDatabaseRegistry`.

mod db;
mod diesel_db;
mod diesel_transaction;
mod registry;
mod transaction;

pub use db::{AsyncDb, AsyncDbs};
pub use diesel_db::{DieselDb, DieselDbs};
pub use diesel_transaction::DieselTransaction;
pub use registry::AsyncDatabaseRegistry;
pub use transaction::{AsyncTransaction, AsyncTransactionManager};
