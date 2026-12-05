//! `DieselTable`: the Diesel code of the ready-made methods for one table, which schemagen
//! generates on the table's record; and `Condition`, what the `*_where` methods take.
//!
//! Diesel's queries are typed by their table, so code that works for any table needs long
//! generic bounds. Generating each table's operations keeps those out of the library and out of
//! user code: the library's ready-made methods only call these.

use std::future::Future;

use uuid::Uuid;

use crate::aio::DieselDb;
use crate::{Error, MultiBackend};

/// A condition for the ready-made `*_where` methods: a Diesel expression typed against the table
/// `T` (`wallets::balance.ge(amount)`). It is cloned for each shard it runs on, so its values are
/// owned (`String`, not `&str`). It is a plain (non-null) boolean: a comparison with a nullable
/// column becomes one with `.assume_not_null()` or an `IS NOT NULL` beside it.
pub trait Condition<T>:
    diesel::Expression<SqlType = diesel::sql_types::Bool>
    + diesel::AppearsOnTable<T>
    + diesel::query_builder::QueryFragment<MultiBackend>
    + diesel::query_builder::QueryId
    + diesel::expression::NonAggregate
    + Clone
    + Send
    + Sync
    + 'static
{
}

impl<T, E> Condition<T> for E where
    E: diesel::Expression<SqlType = diesel::sql_types::Bool>
        + diesel::AppearsOnTable<T>
        + diesel::query_builder::QueryFragment<MultiBackend>
        + diesel::query_builder::QueryId
        + diesel::expression::NonAggregate
        + Clone
        + Send
        + Sync
        + 'static
{
}

/// One table's ready-made operations, on the record schemagen generates for it (a table with
/// `id`, `version` and `state`). Reads skip soft-deleted rows (`state = 'DELETED'`), as Java's
/// do; writes set every column, and an update raises the version and matches on the current one.
pub trait DieselTable: Sized + Send + Sync + 'static {
    /// The table's name, for errors and spans.
    const TABLE: &'static str;

    /// The `table!` type (`wallets::table`), which conditions are typed against.
    type Table: diesel::Table + Send + Sync + 'static;

    /// One multi-row INSERT. Returns how many rows it wrote.
    fn insert(
        db: &mut DieselDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The INSERT with `RETURNING`, giving back the rows as written: PostgreSQL and MariaDB.
    /// MySQL has none; asking for it there is an error.
    fn insert_returning(
        db: &mut DieselDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    /// `UPDATE ... SET <every column>, version = current_version + 1 WHERE id = ? AND version =
    /// current_version`. Returns how many rows it changed (0: someone saved a newer version).
    fn update(
        db: &mut DieselDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The UPDATE with `RETURNING`: PostgreSQL only (MySQL's and MariaDB's UPDATE have none).
    fn update_returning(
        db: &mut DieselDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> impl Future<Output = Result<Option<Self>, Error>> + Send;

    /// One UPDATE for many rows, each matched on its id and version, as Java's `updateAll`
    /// writes it (`UPDATE ... FROM (VALUES ...)` on PostgreSQL, `UPDATE ... JOIN (SELECT ...
    /// UNION ALL ...)` on MySQL and MariaDB). Returns how many rows it changed.
    fn update_all(
        db: &mut DieselDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The bulk UPDATE with `RETURNING`: PostgreSQL only.
    fn update_all_returning(
        db: &mut DieselDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn find_by_id(
        db: &mut DieselDb<'_>,
        id: Uuid,
    ) -> impl Future<Output = Result<Option<Self>, Error>> + Send;

    /// `id = ANY(?)` on PostgreSQL, `id IN (...)` on MySQL and MariaDB.
    fn find_by_ids(
        db: &mut DieselDb<'_>,
        ids: Vec<Uuid>,
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn exists_by_id(
        db: &mut DieselDb<'_>,
        id: Uuid,
    ) -> impl Future<Output = Result<bool, Error>> + Send;

    fn find_all(db: &mut DieselDb<'_>) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn count_all(db: &mut DieselDb<'_>) -> impl Future<Output = Result<i64, Error>> + Send;

    fn find_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn count_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<i64, Error>> + Send;

    fn exists_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<bool, Error>> + Send;
}

/// The SQL of the bulk UPDATE (`DieselTable::update_all`) for `rows` rows of `columns` (the
/// first two must be `id` and `version`), with a placeholder for every value, row after row, in
/// `columns`' order: Java's `updateAll` for each database. For the code schemagen generates.
///
/// - PostgreSQL: `UPDATE t SET version = v.version + 1, c = v.c, ... FROM (VALUES (...), ...)
///   AS v (id, version, c, ...) WHERE t.id = v.id AND t.version = v.version [RETURNING t.*]`
/// - MySQL and MariaDB: `UPDATE t JOIN (SELECT ? AS id, ? AS version, ... UNION ALL SELECT ...)
///   AS v ON t.id = v.id AND t.version = v.version SET t.version = v.version + 1, t.c = v.c, ...`
#[doc(hidden)]
pub fn update_all_sql(
    dialect: crate::Dialect,
    table: &str,
    columns: &[&str],
    rows: usize,
    returning: bool,
) -> String {
    use crate::Dialect;
    assert!(
        columns.len() >= 2 && columns[0] == "id" && columns[1] == "version",
        "the bulk UPDATE's columns start with id and version"
    );
    let quote = |name: &str| match dialect {
        Dialect::Postgres => format!("\"{name}\""),
        Dialect::MySql | Dialect::MariaDb => format!("`{name}`"),
    };
    let t = quote(table);
    let (id, version) = (quote("id"), quote("version"));
    let others: Vec<String> = columns[2..].iter().map(|c| quote(c)).collect();
    let mut next = 0;
    let mut placeholder = || {
        next += 1;
        match dialect {
            Dialect::Postgres => format!("${next}"),
            Dialect::MySql | Dialect::MariaDb => "?".to_owned(),
        }
    };
    match dialect {
        Dialect::Postgres => {
            let tuples: Vec<String> = (0..rows)
                .map(|_| {
                    let values: Vec<String> = columns.iter().map(|_| placeholder()).collect();
                    format!("({})", values.join(", "))
                })
                .collect();
            let names: Vec<String> = columns.iter().map(|c| quote(c)).collect();
            let sets: Vec<String> = others.iter().map(|c| format!("{c} = \"v\".{c}")).collect();
            let mut sql = format!(
                "UPDATE {t} SET {version} = \"v\".{version} + 1{comma}{sets} FROM (VALUES {tuples}) \
                 AS \"v\" ({names}) WHERE {t}.{id} = \"v\".{id} AND {t}.{version} = \"v\".{version}",
                comma = if sets.is_empty() { "" } else { ", " },
                sets = sets.join(", "),
                tuples = tuples.join(", "),
                names = names.join(", "),
            );
            if returning {
                sql.push_str(&format!(" RETURNING {t}.*"));
            }
            sql
        }
        Dialect::MySql | Dialect::MariaDb => {
            let selects: Vec<String> = (0..rows)
                .map(|_| {
                    let fields: Vec<String> = columns
                        .iter()
                        .map(|c| format!("{} AS {}", placeholder(), quote(c)))
                        .collect();
                    format!("SELECT {}", fields.join(", "))
                })
                .collect();
            let sets: Vec<String> = others
                .iter()
                .map(|c| format!("{t}.{c} = `v`.{c}"))
                .collect();
            format!(
                "UPDATE {t} JOIN ({selects}) AS `v` ON {t}.{id} = `v`.{id} AND {t}.{version} = \
                 `v`.{version} SET {t}.{version} = `v`.{version} + 1{comma}{sets}",
                selects = selects.join(" UNION ALL "),
                comma = if sets.is_empty() { "" } else { ", " },
                sets = sets.join(", "),
            )
        }
    }
}
