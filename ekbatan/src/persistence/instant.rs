//! Instants on Diesel: `DbInstantSql`, a column type of `timestamp with time zone` on PostgreSQL
//! and `TIMESTAMP` on MySQL and MariaDB (the `scheduled_tasks` columns), and `DbInstant`, the
//! `DateTime<Utc>` it reads and writes.
//! MySQL and MariaDB keep a `TIMESTAMP` in UTC and convert through the session's time zone, which
//! every connection sets to `+00:00` (unless the config's `timezone` says otherwise), so the value
//! goes in and comes out unshifted.
//!
//! SQLite has no date-time type: an instant is its UTC time as text, `YYYY-MM-DD HH:MM:SS` and
//! the fraction of a second as Diesel writes a `NaiveDateTime` there (3, 6 or 9 digits, as many
//! as the value needs, none for a whole second). The fraction starts at the same place in every
//! value, so the text sorts and compares as time, and a `Timestamp` column Diesel writes has the
//! same shape. Never shifted: what goes in comes out.

use chrono::{DateTime, NaiveDateTime, Utc};
use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{HasSqlType, Timestamp, Timestamptz};
use diesel::sqlite::{Sqlite, SqliteValue};

use crate::persistence::any_connection::MultiBackend;

/// The Diesel column type of an instant: PostgreSQL's `timestamptz` (OID 1184), `TIMESTAMP` on
/// MySQL and MariaDB, text on SQLite. Its Rust value is `DbInstant`.
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 1184, array_oid = 1185))]
#[diesel(mysql_type(name = "Timestamp"))]
#[diesel(mariadb_type(name = "Timestamp"))]
#[diesel(sqlite_type(name = "Text"))]
pub struct DbInstantSql;

/// An instant column's value.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    diesel::expression::AsExpression,
    diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = DbInstantSql)]
pub struct DbInstant(pub DateTime<Utc>);

impl ToSql<DbInstantSql, Pg> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        <DateTime<Utc> as ToSql<Timestamptz, Pg>>::to_sql(&self.0, out)
    }
}

impl FromSql<DbInstantSql, Pg> for DbInstant {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <DateTime<Utc> as FromSql<Timestamptz, Pg>>::from_sql(value)?,
        ))
    }
}

impl ToSql<DbInstantSql, Mysql> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        <NaiveDateTime as ToSql<Timestamp, Mysql>>::to_sql(
            &self.0.naive_utc(),
            &mut out.reborrow(),
        )?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbInstantSql, Mysql> for DbInstant {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Mysql>>::from_sql(value)?.and_utc(),
        ))
    }
}

impl ToSql<DbInstantSql, Mariadb> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        <NaiveDateTime as ToSql<Timestamp, Mariadb>>::to_sql(
            &self.0.naive_utc(),
            &mut out.reborrow(),
        )?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbInstantSql, Mariadb> for DbInstant {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Mariadb>>::from_sql(value)?.and_utc(),
        ))
    }
}

impl ToSql<DbInstantSql, Sqlite> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(sqlite_text(&self.0.naive_utc()));
        Ok(IsNull::No)
    }
}

impl FromSql<DbInstantSql, Sqlite> for DbInstant {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        Ok(DbInstant(
            <NaiveDateTime as FromSql<Timestamp, Sqlite>>::from_sql(value)?.and_utc(),
        ))
    }
}

/// A time as SQLite keeps it: Diesel's own text for a `NaiveDateTime` there.
pub(crate) fn sqlite_text(time: &NaiveDateTime) -> String {
    time.format("%F %T%.f").to_string()
}

impl HasSqlType<DbInstantSql> for MultiBackend {
    fn metadata(lookup: &mut Self::MetadataLookup) -> Self::TypeMetadata {
        MultiBackend::lookup_sql_type::<DbInstantSql>(lookup)
    }
}

impl FromSql<DbInstantSql, MultiBackend> for DbInstant {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<DbInstant, DbInstantSql>()
    }
}

impl ToSql<DbInstantSql, MultiBackend> for DbInstant {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbInstantSql, self));
        Ok(IsNull::No)
    }
}
