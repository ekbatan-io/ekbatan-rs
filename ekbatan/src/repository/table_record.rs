//! `TableRecord`: the Diesel code of the ready-made methods for one table, which schemagen
//! generates on the table's record; and `Condition`, what the `*_where` methods take.
//!
//! Diesel's queries are typed by their table, so code that works for any table needs long
//! generic bounds. Generating each table's operations keeps those out of the library and out of
//! user code: the library's ready-made methods only call these.

use std::future::Future;

use uuid::Uuid;

use crate::aio::AsyncDb;
use crate::{Error, MultiBackend};

/// A condition for the ready-made `*_where` methods: a Diesel expression typed against the table
/// `T` (`wallets::balance.ge(amount)`). It is cloned for each shard it runs on, and its values may
/// be lent (`wallets::currency.eq(currency)` with `currency: &str`). It is a plain (non-null)
/// boolean: a comparison with a nullable column becomes one with `.assume_not_null()` or an
/// `IS NOT NULL` beside it.
pub trait Condition<T>:
    diesel::Expression<SqlType = diesel::sql_types::Bool>
    + diesel::AppearsOnTable<T>
    + diesel::query_builder::QueryFragment<MultiBackend>
    + diesel::query_builder::QueryId
    + diesel::expression::NonAggregate
    + Clone
    + Send
    + Sync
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
{
}

/// One table's ready-made operations, on the record schemagen generates for it (a table with
/// `id`, `version` and `state`). Reads skip soft-deleted rows (`state = 'DELETED'`), as Java's
/// do; writes set every column but the ones the database fills (generated and identity
/// columns), and an update raises the version and matches on the current one.
pub trait TableRecord: Sized + Send + Sync + 'static {
    /// The table's name, for errors and spans.
    const TABLE: &'static str;

    /// How many columns a row writes: the values one row carries in `insert` and `update_all`
    /// (a column the database fills is read, never written). A batch with more rows than one
    /// statement can carry is written in several ([`rows_per_statement`]).
    const COLUMNS: usize;

    /// The `table!` type (`wallets::table`), which conditions are typed against.
    type Table: diesel::Table + Send + Sync + 'static;

    /// One multi-row INSERT. Returns how many rows it wrote.
    fn insert(
        db: &mut AsyncDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The INSERT with `RETURNING`, giving back the rows as written: PostgreSQL and MariaDB.
    /// MySQL has none; asking for it there is an error.
    fn insert_returning(
        db: &mut AsyncDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    /// `UPDATE ... SET <every column>, version = current_version + 1 WHERE id = ? AND version =
    /// current_version`. Returns how many rows it changed (0: someone saved a newer version).
    fn update(
        db: &mut AsyncDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The UPDATE with `RETURNING`: PostgreSQL only (MySQL's and MariaDB's UPDATE have none, and
    /// SQLite's row is the model as bound).
    fn update_returning(
        db: &mut AsyncDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> impl Future<Output = Result<Option<Self>, Error>> + Send;

    /// One UPDATE for many rows, each matched on its id and version, as Java's `updateAll`
    /// writes it (`UPDATE ... FROM (VALUES ...)` on PostgreSQL, `UPDATE ... JOIN (SELECT ...
    /// UNION ALL ...)` on MySQL and MariaDB). Returns how many rows it changed.
    fn update_all(
        db: &mut AsyncDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<usize, Error>> + Send;

    /// The bulk UPDATE with `RETURNING`: PostgreSQL only.
    fn update_all_returning(
        db: &mut AsyncDb<'_>,
        records: &[Self],
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn find_by_id(
        db: &mut AsyncDb<'_>,
        id: Uuid,
    ) -> impl Future<Output = Result<Option<Self>, Error>> + Send;

    /// `id = ANY(?)` on PostgreSQL, `id IN (...)` on MySQL and MariaDB.
    fn find_by_ids(
        db: &mut AsyncDb<'_>,
        ids: Vec<Uuid>,
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn exists_by_id(
        db: &mut AsyncDb<'_>,
        id: Uuid,
    ) -> impl Future<Output = Result<bool, Error>> + Send;

    fn find_all(db: &mut AsyncDb<'_>) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn count_all(db: &mut AsyncDb<'_>) -> impl Future<Output = Result<i64, Error>> + Send;

    fn find_where<P: Condition<Self::Table>>(
        db: &mut AsyncDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send;

    fn count_where<P: Condition<Self::Table>>(
        db: &mut AsyncDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<i64, Error>> + Send;

    fn exists_where<P: Condition<Self::Table>>(
        db: &mut AsyncDb<'_>,
        condition: P,
    ) -> impl Future<Output = Result<bool, Error>> + Send;
}

/// The most values one statement can carry on PostgreSQL, MySQL and MariaDB: PostgreSQL's wire
/// protocol counts them in 16 bits, and MySQL and MariaDB refuse more placeholders than that.
pub const MAX_VALUES_PER_STATEMENT: usize = u16::MAX as usize;

/// The most values one statement can carry on SQLite: its `SQLITE_MAX_VARIABLE_NUMBER`, as the
/// SQLite Ekbatan is built with has it (SQLite's default since 3.32).
pub const SQLITE_MAX_VALUES_PER_STATEMENT: usize = 32_766;

/// The most values one statement can carry on `dialect`'s database.
pub fn max_values_per_statement(dialect: crate::Dialect) -> usize {
    match dialect {
        crate::Dialect::Sqlite => SQLITE_MAX_VALUES_PER_STATEMENT,
        crate::Dialect::Postgres | crate::Dialect::MySql | crate::Dialect::MariaDb => {
            MAX_VALUES_PER_STATEMENT
        }
    }
}

/// How many rows of `values_per_row` values one statement can carry on `dialect`'s database (at
/// least one). The ready-made batch writes split a larger batch into statements of this many
/// rows, run one after another on the db they were given: no transaction is opened for them, so
/// outside one a failed statement leaves the ones before it saved. Java's jOOQ writes such a
/// batch as one statement with its values inlined.
pub fn rows_per_statement(dialect: crate::Dialect, values_per_row: usize) -> usize {
    (max_values_per_statement(dialect) / values_per_row.max(1)).max(1)
}

/// `name` as an identifier of `dialect`'s SQL: in double quotes (backticks on MySQL and
/// MariaDB), a quote inside it doubled.
fn quoted(dialect: crate::Dialect, name: &str) -> String {
    use crate::Dialect;
    match dialect {
        Dialect::Postgres | Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
        Dialect::MySql | Dialect::MariaDb => format!("`{}`", name.replace('`', "``")),
    }
}

/// The SQL of a multi-row INSERT of `rows` rows of `columns`, with a placeholder for every value,
/// row after row, in `columns`' order: `INSERT INTO t (c, ...) VALUES (?, ...), ...`. For the
/// code schemagen generates, which writes SQLite's INSERT so (its values bound through the
/// multi-connection, which binds a decimal as SQLite's text).
#[doc(hidden)]
pub fn insert_all_sql(
    dialect: crate::Dialect,
    table: &str,
    columns: &[&str],
    rows: usize,
) -> String {
    use crate::Dialect;
    let quote = |name: &str| quoted(dialect, name);
    let mut next = 0;
    let mut placeholder = || {
        next += 1;
        match dialect {
            Dialect::Postgres => format!("${next}"),
            Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite => "?".to_owned(),
        }
    };
    let names: Vec<String> = columns.iter().map(|c| quote(c)).collect();
    let tuples: Vec<String> = (0..rows)
        .map(|_| {
            let values: Vec<String> = columns.iter().map(|_| placeholder()).collect();
            format!("({})", values.join(", "))
        })
        .collect();
    format!(
        "INSERT INTO {} ({}) VALUES {}",
        quote(table),
        names.join(", "),
        tuples.join(", ")
    )
}

/// The SQL of the bulk UPDATE (`TableRecord::update_all`) for `rows` rows of `columns` (the
/// first two must be `id` and `version`), with a placeholder for every value, row after row, in
/// `columns`' order: Java's `updateAll` for each database. For the code schemagen generates.
///
/// - PostgreSQL: `UPDATE t SET version = v.version + 1, c = v.c, ... FROM (VALUES (...), ...)
///   AS v (id, version, c, ...) WHERE t.id = v.id AND t.version = v.version [RETURNING t.*]`
/// - MySQL and MariaDB: `UPDATE t JOIN (SELECT ? AS id, ? AS version, ... UNION ALL SELECT ...)
///   AS v ON t.id = v.id AND t.version = v.version SET t.version = v.version + 1, t.c = v.c, ...`,
///   the value of each column in `casts` read as its type there (`CAST(? AS DATETIME(6))`):
///   MySQL keeps only the whole seconds of a `DATETIME(6)` or `TIME(6)` value in such a SELECT
///   once another row's value of the column is NULL (measured on MySQL 8.4).
/// - SQLite: `WITH v (id, version, c, ...) AS (VALUES (...), ...) UPDATE t SET version =
///   v.version + 1, c = v.c, ... FROM v WHERE t.id = v.id AND t.version = v.version
///   [RETURNING c, ...]`
///
/// `text_columns` are the columns of a type schemagen has no Rust type for, with their type as
/// the database spells it: their values are text, which PostgreSQL turns into the column's type
/// only when told (`CAST($3 AS inet)`), and which RETURNING sends back as text
/// (`CAST(t.c AS TEXT) AS c`). `returning` lists the columns RETURNING gives back (PostgreSQL's
/// and SQLite's).
#[doc(hidden)]
pub fn update_all_sql(
    dialect: crate::Dialect,
    table: &str,
    columns: &[&str],
    casts: &[(&str, &str)],
    text_columns: &[(&str, &str)],
    rows: usize,
    returning: Option<&[&str]>,
) -> String {
    use crate::Dialect;
    assert!(
        columns.len() >= 2 && columns[0] == "id" && columns[1] == "version",
        "the bulk UPDATE's columns start with id and version"
    );
    let quote = |name: &str| quoted(dialect, name);
    let t = quote(table);
    let (id, version) = (quote("id"), quote("version"));
    let others: Vec<String> = columns[2..].iter().map(|c| quote(c)).collect();
    let text_type = |column: &str| {
        text_columns
            .iter()
            .find(|(name, _)| *name == column)
            .map(|(_, sql_type)| *sql_type)
    };
    // `t.c`, or `CAST(t.c AS TEXT) AS c` for a column kept as text.
    let returned_list = |returned: &[&str], owner: &str| {
        returned
            .iter()
            .map(|c| {
                let column = if owner.is_empty() {
                    quote(c)
                } else {
                    format!("{owner}.{}", quote(c))
                };
                if text_type(c).is_some() {
                    format!("CAST({column} AS TEXT) AS {}", quote(c))
                } else {
                    column
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut next = 0;
    let mut placeholder = || {
        next += 1;
        match dialect {
            Dialect::Postgres => format!("${next}"),
            Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite => "?".to_owned(),
        }
    };
    match dialect {
        Dialect::Postgres => {
            let tuples: Vec<String> = (0..rows)
                .map(|_| {
                    let values: Vec<String> = columns
                        .iter()
                        .map(|c| match text_type(c) {
                            Some(sql_type) => format!("CAST({} AS {sql_type})", placeholder()),
                            None => placeholder(),
                        })
                        .collect();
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
            if let Some(returned) = returning {
                sql.push_str(&format!(" RETURNING {}", returned_list(returned, &t)));
            }
            sql
        }
        Dialect::Sqlite => {
            let tuples: Vec<String> = (0..rows)
                .map(|_| {
                    let values: Vec<String> = columns.iter().map(|_| placeholder()).collect();
                    format!("({})", values.join(", "))
                })
                .collect();
            let names: Vec<String> = columns.iter().map(|c| quote(c)).collect();
            let sets: Vec<String> = others.iter().map(|c| format!("{c} = \"v\".{c}")).collect();
            let mut sql = format!(
                "WITH \"v\" ({names}) AS (VALUES {tuples}) UPDATE {t} SET {version} = \"v\".{version} \
                 + 1{comma}{sets} FROM \"v\" WHERE {t}.{id} = \"v\".{id} AND {t}.{version} = \
                 \"v\".{version}",
                comma = if sets.is_empty() { "" } else { ", " },
                sets = sets.join(", "),
                tuples = tuples.join(", "),
                names = names.join(", "),
            );
            // SQLite's RETURNING takes no `table.`: its columns are the updated table's.
            if let Some(returned) = returning {
                sql.push_str(&format!(" RETURNING {}", returned_list(returned, "")));
            }
            sql
        }
        Dialect::MySql | Dialect::MariaDb => {
            let selects: Vec<String> = (0..rows)
                .map(|_| {
                    let fields: Vec<String> = columns
                        .iter()
                        .map(|c| {
                            let value = match casts.iter().find(|(name, _)| name == c) {
                                Some((_, sql_type)) => {
                                    format!("CAST({} AS {sql_type})", placeholder())
                                }
                                None => placeholder(),
                            };
                            format!("{value} AS {}", quote(c))
                        })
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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::Dialect;

    #[test]
    fn a_statement_holds_as_many_rows_as_its_values_allow_and_at_least_one() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::MariaDb] {
            assert_eq!(rows_per_statement(dialect, 8), 8191);
            assert_eq!(rows_per_statement(dialect, 13), 5041);
            assert_eq!(rows_per_statement(dialect, 19), 3449);
            assert_eq!(rows_per_statement(dialect, 65535), 1);
            assert_eq!(rows_per_statement(dialect, 100_000), 1);
            assert_eq!(rows_per_statement(dialect, 0), 65535);
        }
        assert_eq!(rows_per_statement(Dialect::Sqlite, 8), 4095);
        assert_eq!(rows_per_statement(Dialect::Sqlite, 13), 2520);
        assert_eq!(rows_per_statement(Dialect::Sqlite, 32766), 1);
        assert_eq!(rows_per_statement(Dialect::Sqlite, 100_000), 1);
        assert_eq!(rows_per_statement(Dialect::Sqlite, 0), 32766);
    }

    #[test]
    fn a_multi_row_insert_has_a_placeholder_per_value() {
        assert_eq!(
            insert_all_sql(Dialect::Sqlite, "w", &["id", "version"], 2),
            "INSERT INTO \"w\" (\"id\", \"version\") VALUES (?, ?), (?, ?)"
        );
        assert_eq!(
            insert_all_sql(Dialect::Postgres, "w", &["id"], 2),
            "INSERT INTO \"w\" (\"id\") VALUES ($1), ($2)"
        );
        assert_eq!(
            insert_all_sql(Dialect::MariaDb, "w", &["id"], 1),
            "INSERT INTO `w` (`id`) VALUES (?)"
        );
    }

    #[test]
    fn sqlite_s_bulk_update_names_its_values_in_a_with() {
        assert_eq!(
            update_all_sql(
                Dialect::Sqlite,
                "w",
                &["id", "version", "c"],
                &[],
                &[],
                2,
                Some(&["id", "version", "c"])
            ),
            "WITH \"v\" (\"id\", \"version\", \"c\") AS (VALUES (?, ?, ?), (?, ?, ?)) UPDATE \"w\" \
             SET \"version\" = \"v\".\"version\" + 1, \"c\" = \"v\".\"c\" FROM \"v\" WHERE \
             \"w\".\"id\" = \"v\".\"id\" AND \"w\".\"version\" = \"v\".\"version\" RETURNING \"id\", \
             \"version\", \"c\""
        );
        assert_eq!(
            update_all_sql(Dialect::Sqlite, "w", &["id", "version"], &[], &[], 1, None),
            "WITH \"v\" (\"id\", \"version\") AS (VALUES (?, ?)) UPDATE \"w\" SET \"version\" = \
             \"v\".\"version\" + 1 FROM \"v\" WHERE \"w\".\"id\" = \"v\".\"id\" AND \
             \"w\".\"version\" = \"v\".\"version\""
        );
    }

    #[test]
    fn mysql_s_bulk_update_casts_the_values_it_is_told_to() {
        let casts = [("at", "DATETIME(6)")];
        let expected = "UPDATE `w` JOIN (SELECT ? AS `id`, ? AS `version`, CAST(? AS DATETIME(6)) \
                        AS `at` UNION ALL SELECT ? AS `id`, ? AS `version`, CAST(? AS DATETIME(6)) \
                        AS `at`) AS `v` ON `w`.`id` = `v`.`id` AND `w`.`version` = `v`.`version` \
                        SET `w`.`version` = `v`.`version` + 1, `w`.`at` = `v`.`at`";
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            let sql = update_all_sql(dialect, "w", &["id", "version", "at"], &casts, &[], 2, None);
            assert_eq!(sql, expected);
        }
        // PostgreSQL's and SQLite's values carry their types already
        assert!(
            !update_all_sql(
                Dialect::Postgres,
                "w",
                &["id", "version", "at"],
                &casts,
                &[],
                1,
                None
            )
            .contains("CAST")
        );
    }

    #[test]
    fn a_column_kept_as_text_is_cast_on_postgres_only() {
        let text = [("kind", "wallet_kind")];
        let returned = ["id", "version", "kind", "total"];
        assert_eq!(
            update_all_sql(
                Dialect::Postgres,
                "w",
                &["id", "version", "kind"],
                &[],
                &text,
                2,
                Some(&returned)
            ),
            "UPDATE \"w\" SET \"version\" = \"v\".\"version\" + 1, \"kind\" = \"v\".\"kind\" FROM \
             (VALUES ($1, $2, CAST($3 AS wallet_kind)), ($4, $5, CAST($6 AS wallet_kind))) AS \
             \"v\" (\"id\", \"version\", \"kind\") WHERE \"w\".\"id\" = \"v\".\"id\" AND \
             \"w\".\"version\" = \"v\".\"version\" RETURNING \"w\".\"id\", \"w\".\"version\", \
             CAST(\"w\".\"kind\" AS TEXT) AS \"kind\", \"w\".\"total\""
        );
        // MySQL and MariaDB turn text into the column's type themselves.
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            let sql = update_all_sql(
                dialect,
                "w",
                &["id", "version", "kind"],
                &[],
                &text,
                1,
                None,
            );
            assert!(!sql.contains("CAST"), "{sql}");
        }
    }

    #[test]
    fn a_quote_inside_a_name_is_doubled() {
        assert_eq!(
            insert_all_sql(Dialect::Postgres, "a\"b", &["c\"d"], 1),
            "INSERT INTO \"a\"\"b\" (\"c\"\"d\") VALUES ($1)"
        );
        assert_eq!(
            insert_all_sql(Dialect::MySql, "a`b", &["c`d"], 1),
            "INSERT INTO `a``b` (`c``d`) VALUES (?)"
        );
    }
}
