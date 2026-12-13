//! Running the repository's statements: SQL text with a `?` for each value, the values, and the
//! rows read back, on whichever of the four databases the connection is to. Java's `JdbcRunner`
//! and the customizations' `setInstant` / `getInstant`, over Diesel's `sql_query`.
//!
//! The statements are text, as Java's are, so the table name can be chosen at run time (Java's
//! `tableName`); a table name is checked to be a plain (optionally schema-qualified) identifier
//! before it is ever put in one.

use chrono::NaiveDateTime;
use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::query_builder::{BoxedSqlQuery, SqlQuery};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{
    BigInt, Binary, Bool, Integer, Nullable, SmallInt, Text, Timestamp, Timestamptz,
};
use diesel::sqlite::{Sqlite, SqliteValue};
use diesel_async::RunQueryDsl;

use super::data_source::DbConnection;
use crate::{Error, Instant};

/// The column type of an instant: `timestamp with time zone` on PostgreSQL (OID 1184), and
/// `DATETIME` or `TIMESTAMP` on MySQL and MariaDB, read and written as UTC (MySQL's wire type
/// for both is the same). On SQLite, which has no date-time type, the UTC time as text
/// (`YYYY-MM-DD HH:MM:SS` and the fraction Diesel writes for a `NaiveDateTime` there: 3, 6 or 9
/// digits, none for a whole second), which sorts and compares as time.
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 1184, array_oid = 1185))]
#[diesel(mysql_type(name = "Timestamp"))]
#[diesel(mariadb_type(name = "Timestamp"))]
#[diesel(sqlite_type(name = "Text"))]
pub(crate) struct InstantSql;

/// An instant column's value.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    diesel::expression::AsExpression,
    diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = InstantSql)]
pub(crate) struct DbInstant(pub(crate) Instant);

impl ToSql<InstantSql, Pg> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        <Instant as ToSql<Timestamptz, Pg>>::to_sql(&self.0, out)
    }
}

impl FromSql<InstantSql, Pg> for DbInstant {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(<Instant as FromSql<Timestamptz, Pg>>::from_sql(
            value,
        )?))
    }
}

impl ToSql<InstantSql, Mysql> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        <NaiveDateTime as ToSql<Timestamp, Mysql>>::to_sql(
            &self.0.naive_utc(),
            &mut out.reborrow(),
        )?;
        Ok(IsNull::No)
    }
}

impl FromSql<InstantSql, Mysql> for DbInstant {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Mysql>>::from_sql(value)?.and_utc(),
        ))
    }
}

impl ToSql<InstantSql, Mariadb> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        <NaiveDateTime as ToSql<Timestamp, Mariadb>>::to_sql(
            &self.0.naive_utc(),
            &mut out.reborrow(),
        )?;
        Ok(IsNull::No)
    }
}

impl FromSql<InstantSql, Mariadb> for DbInstant {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Mariadb>>::from_sql(value)?.and_utc(),
        ))
    }
}

impl ToSql<InstantSql, Sqlite> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.0.naive_utc().format("%F %T%.f").to_string());
        Ok(IsNull::No)
    }
}

impl FromSql<InstantSql, Sqlite> for DbInstant {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Sqlite>>::from_sql(value)?.and_utc(),
        ))
    }
}

/// A value for one `?` of a statement.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Text(String),
    NullableText(Option<String>),
    Bool(bool),
    NullableInteger(Option<i32>),
    BigInt(i64),
    NullableSmallInt(Option<i16>),
    Instant(Instant),
    NullableInstant(Option<Instant>),
    NullableBytes(Option<Vec<u8>>),
}

/// A statement: SQL with a `?` for each value, and the values in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Statement {
    pub(crate) sql: String,
    pub(crate) values: Vec<Value>,
}

impl Statement {
    pub(crate) fn new(sql: impl Into<String>) -> Self {
        Statement {
            sql: sql.into(),
            values: Vec::new(),
        }
    }

    pub(crate) fn value(mut self, value: Value) -> Self {
        self.values.push(value);
        self
    }

    pub(crate) fn values(mut self, values: impl IntoIterator<Item = Value>) -> Self {
        self.values.extend(values);
        self
    }
}

/// The SQL as PostgreSQL wants it: `$1`, `$2`, ... for the `?`s. No statement here has a `?`
/// anywhere but as a placeholder.
pub(crate) fn numbered(sql: &str) -> String {
    let mut numbered = String::with_capacity(sql.len() + 8);
    let mut next = 1;
    for c in sql.chars() {
        if c == '?' {
            numbered.push('$');
            numbered.push_str(&next.to_string());
            next += 1;
        } else {
            numbered.push(c);
        }
    }
    numbered
}

/// The statement as a boxed Diesel query for one backend, its values bound in order.
macro_rules! boxed {
    ($backend:ty, $statement:expr, $sql:expr) => {{
        let statement: Statement = $statement;
        let mut query: BoxedSqlQuery<'static, $backend, SqlQuery> =
            diesel::sql_query($sql).into_boxed::<$backend>();
        for value in statement.values {
            query = match value {
                Value::Text(v) => query.bind::<Text, _>(v),
                Value::NullableText(v) => query.bind::<Nullable<Text>, _>(v),
                Value::Bool(v) => query.bind::<Bool, _>(v),
                Value::NullableInteger(v) => query.bind::<Nullable<Integer>, _>(v),
                Value::BigInt(v) => query.bind::<BigInt, _>(v),
                Value::NullableSmallInt(v) => query.bind::<Nullable<SmallInt>, _>(v),
                Value::Instant(v) => query.bind::<InstantSql, _>(DbInstant(v)),
                Value::NullableInstant(v) => {
                    query.bind::<Nullable<InstantSql>, _>(v.map(DbInstant))
                }
                Value::NullableBytes(v) => query.bind::<Nullable<Binary>, _>(v),
            };
        }
        query
    }};
}

/// Runs a statement that returns no rows; returns how many rows it changed (matched, for an
/// `UPDATE`).
pub(crate) async fn execute(
    connection: DbConnection<'_>,
    statement: Statement,
) -> Result<usize, diesel::result::Error> {
    tracing::debug!("Executing SQL query [{}]", statement.sql);
    match connection {
        DbConnection::Postgresql(c) => {
            let sql = numbered(&statement.sql);
            boxed!(Pg, statement, sql).execute(c).await
        }
        DbConnection::Mysql(c) => {
            let sql = statement.sql.clone();
            boxed!(Mysql, statement, sql).execute(c).await
        }
        DbConnection::Mariadb(c) => {
            let sql = statement.sql.clone();
            boxed!(Mariadb, statement, sql).execute(c).await
        }
        DbConnection::Sqlite(c) => {
            let sql = statement.sql.clone();
            boxed!(Sqlite, statement, sql).execute(c).await
        }
    }
}

/// Runs a query; returns its rows, read by column name.
pub(crate) async fn load<R>(
    connection: DbConnection<'_>,
    statement: Statement,
) -> Result<Vec<R>, diesel::result::Error>
where
    R: diesel::QueryableByName<Pg>
        + diesel::QueryableByName<Mysql>
        + diesel::QueryableByName<Mariadb>
        + diesel::QueryableByName<Sqlite>
        + Send
        + 'static,
{
    tracing::debug!("Executing SQL query [{}]", statement.sql);
    match connection {
        DbConnection::Postgresql(c) => {
            let sql = numbered(&statement.sql);
            boxed!(Pg, statement, sql).load::<R>(c).await
        }
        DbConnection::Mysql(c) => {
            let sql = statement.sql.clone();
            boxed!(Mysql, statement, sql).load::<R>(c).await
        }
        DbConnection::Mariadb(c) => {
            let sql = statement.sql.clone();
            boxed!(Mariadb, statement, sql).load::<R>(c).await
        }
        DbConnection::Sqlite(c) => {
            let sql = statement.sql.clone();
            boxed!(Sqlite, statement, sql).load::<R>(c).await
        }
    }
}

/// A row of the table, as `select *` returns it.
#[derive(Debug, diesel::QueryableByName)]
pub(crate) struct Row {
    #[diesel(sql_type = Text)]
    pub(crate) task_name: String,
    #[diesel(sql_type = Text)]
    pub(crate) task_instance: String,
    #[diesel(sql_type = Nullable<Binary>)]
    pub(crate) task_data: Option<Vec<u8>>,
    #[diesel(sql_type = InstantSql)]
    pub(crate) execution_time: DbInstant,
    #[diesel(sql_type = Bool)]
    pub(crate) picked: bool,
    #[diesel(sql_type = Nullable<Text>)]
    pub(crate) picked_by: Option<String>,
    #[diesel(sql_type = Nullable<InstantSql>)]
    pub(crate) last_success: Option<DbInstant>,
    #[diesel(sql_type = Nullable<InstantSql>)]
    pub(crate) last_failure: Option<DbInstant>,
    #[diesel(sql_type = Nullable<Integer>)]
    pub(crate) consecutive_failures: Option<i32>,
    #[diesel(sql_type = Nullable<InstantSql>)]
    pub(crate) last_heartbeat: Option<DbInstant>,
    #[diesel(sql_type = BigInt)]
    pub(crate) version: i64,
    #[diesel(sql_type = Nullable<SmallInt>)]
    pub(crate) priority: Option<i16>,
}

/// A row of the summary by task name.
#[derive(Debug, diesel::QueryableByName)]
pub(crate) struct SummaryRow {
    #[diesel(sql_type = Text)]
    pub(crate) task_name: String,
    #[diesel(sql_type = BigInt)]
    pub(crate) instance_count: i64,
    #[diesel(sql_type = BigInt)]
    pub(crate) running_count: i64,
    #[diesel(sql_type = BigInt)]
    pub(crate) failing_count: i64,
    #[diesel(sql_type = BigInt)]
    pub(crate) scheduled_count: i64,
    #[diesel(sql_type = InstantSql)]
    pub(crate) earliest_execution_time: DbInstant,
    #[diesel(sql_type = Nullable<InstantSql>)]
    pub(crate) latest_last_success: Option<DbInstant>,
    #[diesel(sql_type = Nullable<InstantSql>)]
    pub(crate) latest_last_failure: Option<DbInstant>,
    #[diesel(sql_type = Nullable<Integer>)]
    pub(crate) max_consecutive_failures: Option<i32>,
}

/// One text column, for the database's version.
#[derive(Debug, diesel::QueryableByName)]
pub(crate) struct TextRow {
    #[diesel(sql_type = Text)]
    pub(crate) text: String,
}

/// A failed statement as the crate's error: Java's `SQLRuntimeException`. The message is the
/// database's (Diesel's text of it), which carries no login detail.
pub(crate) fn database_error(error: diesel::result::Error) -> Error {
    Error::from(error)
}

/// Whether `name` can go into a statement as a table name: letters, digits and `_`, not
/// starting with a digit, optionally with a schema (`schema.table`).
pub(crate) fn is_table_name(name: &str) -> bool {
    let part = |part: &str| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    match name.split_once('.') {
        None => part(name),
        Some((schema, table)) => part(schema) && part(table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgresql_numbers_the_placeholders() {
        assert_eq!(
            numbered("update t set a = ?, b = ? where c = ? and d in (?, ?)"),
            "update t set a = $1, b = $2 where c = $3 and d in ($4, $5)"
        );
        assert_eq!(numbered("select * from t"), "select * from t");
    }

    #[test]
    fn a_table_name_is_a_plain_identifier_with_perhaps_a_schema() {
        for good in [
            "scheduled_tasks",
            "_t",
            "T2",
            "app.scheduled_tasks",
            "a_1.b_2",
        ] {
            assert!(is_table_name(good), "{good}");
        }
        for bad in [
            "",
            "2t",
            "t;drop table x",
            "t t",
            "a.b.c",
            ".t",
            "t.",
            "\"t\"",
            "t-1",
            "t\u{e4}",
        ] {
            assert!(!is_table_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_statement_keeps_its_values_in_order() {
        let statement = Statement::new("x = ? and y = ?")
            .value(Value::Bool(true))
            .values([Value::BigInt(2), Value::NullableText(None)]);
        assert_eq!(
            statement.values,
            [
                Value::Bool(true),
                Value::BigInt(2),
                Value::NullableText(None)
            ]
        );
    }
}
