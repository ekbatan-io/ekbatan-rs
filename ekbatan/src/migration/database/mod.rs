//! Each database's part of the migrator, one file per database as Flyway has one module per
//! database: how its SQL splits into statements, and (with the runner) its history table, its
//! lock, whether its DDL runs in a transaction, how a failed migration is recorded and how its
//! catalog is read. MySQL and MariaDB share one file, as Flyway's `flyway-mysql` does.

pub(crate) mod mysql;
pub(crate) mod postgres;
