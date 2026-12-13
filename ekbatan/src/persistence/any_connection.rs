//! `AnyConnection`: one Diesel connection type for PostgreSQL, MySQL, MariaDB and SQLite, picked
//! from the config's dialect at runtime, as Java's jOOQ picks its `SQLDialect`.

/// A connection to whichever database the config names. Diesel queries run on it the same way
/// for all four; the database-specific ones (`RETURNING`, `INSERT IGNORE`, the lock functions)
/// match on the variant.
///
/// Diesel's derive also writes `MultiBackend`, the backend these queries are typed for. It knows
/// the common column types; `DbUuid` and `Decimal` add their own (see `uuid.rs`, `decimal.rs`).
// A connection is pooled and lent by reference, never moved around, so the size gap between a
// PostgreSQL connection and a MySQL one costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(diesel::MultiConnection)]
#[diesel_async]
pub enum AnyConnection {
    Postgresql(diesel_async::AsyncPgConnection),
    Mysql(diesel_async::AsyncMysqlConnection),
    Mariadb(diesel_async::AsyncMariadbConnection),
    Sqlite(crate::persistence::sqlite::AsyncSqliteConnection),
}
