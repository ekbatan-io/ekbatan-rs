//! SQLite under Diesel: the connection `AnyConnection::Sqlite` holds, and how Ekbatan opens it.
//!
//! The connection type is db-scheduler's ([`db_scheduler::jdbc::sqlite`]), so a connection of
//! Ekbatan's pools is lent to the distributed jobs as it is: Diesel's `SqliteConnection` on
//! tokio's blocking threads, every transaction started `BEGIN IMMEDIATE`. Ekbatan adds:
//! - its event log in the app's own file (`events`, `event_notifications`), as ekbatan-py keeps
//!   it, so the events commit with the app's rows: the `eventlog.` its SQL names on the other
//!   databases is left out on SQLite (an attached file would commit on its own);
//! - the `decimal` collation, for money kept as text (see `decimal.rs`).

use std::cmp::Ordering;
use std::str::FromStr;
use std::sync::OnceLock;

use rust_decimal::Decimal;

pub use db_scheduler::jdbc::sqlite::{
    AsyncSqliteConnection, BlockingThreads, DEFAULT_BUSY_TIMEOUT, SqliteConnection, SqliteSettings,
};

/// The event log's tables as the framework's queries name them (Diesel quotes a name with
/// backticks on SQLite), and as SQLite's file holds them.
pub(crate) const EVENTLOG_TABLES: &[db_scheduler::jdbc::sqlite::Rename] = &[
    ("`eventlog`.`events`", "`events`"),
    ("`eventlog`.`event_notifications`", "`event_notifications`"),
];

/// The PRAGMAs of the SQLite Ekbatan is built with, as `PRAGMA pragma_list` lists them, and its
/// version.
pub(crate) struct Pragmas {
    pub(crate) version: String,
    pub(crate) names: Vec<String>,
}

/// [`Pragmas`], read once, from a database in memory.
pub(crate) fn pragmas() -> Result<&'static Pragmas, crate::Error> {
    static PRAGMAS: OnceLock<Result<Pragmas, String>> = OnceLock::new();
    PRAGMAS
        .get_or_init(|| {
            use diesel::{Connection, RunQueryDsl};
            #[derive(diesel::QueryableByName)]
            struct Name {
                #[diesel(sql_type = diesel::sql_types::Text)]
                name: String,
            }
            let unread = |e: &dyn std::fmt::Display| format!("SQLite's PRAGMAs can't be read: {e}");
            let mut connection =
                diesel::SqliteConnection::establish(":memory:").map_err(|e| unread(&e))?;
            let names: Vec<Name> =
                diesel::sql_query("SELECT name FROM pragma_pragma_list ORDER BY name")
                    .load(&mut connection)
                    .map_err(|e| unread(&e))?;
            let version: Name = diesel::sql_query("SELECT sqlite_version() AS name")
                .get_result(&mut connection)
                .map_err(|e| unread(&e))?;
            Ok(Pragmas {
                version: version.name,
                names: names.into_iter().map(|n| n.name).collect(),
            })
        })
        .as_ref()
        .map_err(|e| crate::Error::Config(e.clone()))
}

/// Opens a connection of Ekbatan's to the file at `path`.
pub(crate) fn open(
    path: &str,
    settings: &SqliteSettings,
) -> diesel::ConnectionResult<SqliteConnection> {
    let mut connection = SqliteConnection::open(path, settings, EVENTLOG_TABLES)?;
    register_decimal_collation(connection.diesel())
        .map_err(diesel::ConnectionError::CouldntSetupConfiguration)?;
    Ok(connection)
}

/// Adds the `decimal` collation ([`decimal_order`]) to a connection opened outside Ekbatan, so
/// it can read and write tables whose money columns are declared `COLLATE decimal` (SQLite
/// refuses to touch such a column's index on a connection without it).
pub fn register_decimal_collation(
    connection: &mut diesel::SqliteConnection,
) -> diesel::QueryResult<()> {
    // Diesel 2.4.1 hands a collation SQLite's two values the other way round (it calls it with
    // `(rhs, lhs)`), so they are put back in order here. The SQLite tests' money ordering pins
    // it: were Diesel to change, money would sort backwards and they would fail.
    connection.register_collation("decimal", |second, first| decimal_order(first, second))
}

/// The `decimal` collation: text that reads as a decimal number orders by its value, so money
/// kept as text compares as money (`'9.5' < '10'`, `'10.5' = '10.50'`). Text that doesn't read
/// as one sorts after every number, by its bytes. SQLite's own `decimal` extension (in its
/// `sqlite3` shell) has a collation of the same name and order.
pub fn decimal_order(left: &str, right: &str) -> Ordering {
    match (
        Decimal::from_str(left.trim()),
        Decimal::from_str(right.trim()),
    ) {
        (Ok(l), Ok(r)) => l.cmp(&r),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => left.cmp(right),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_order_is_by_value() {
        assert_eq!(decimal_order("9.5", "10"), Ordering::Less);
        assert_eq!(decimal_order("10.5", "10.50"), Ordering::Equal);
        assert_eq!(decimal_order("-1", "0"), Ordering::Less);
        assert_eq!(
            decimal_order("999999999999999.9999", "999999999999999.9998"),
            Ordering::Greater
        );
        assert_eq!(decimal_order("1", "abc"), Ordering::Less);
        assert_eq!(decimal_order("abd", "abc"), Ordering::Greater);
    }
}
