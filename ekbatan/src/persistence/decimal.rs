//! `rust_decimal::Decimal` on `AnyConnection`, so records keep plain `Decimal` fields.
//!
//! rust_decimal reads and writes DECIMAL for Diesel's PostgreSQL and MySQL backends, not for its
//! MariaDB one nor for the multi-connection's `MultiBackend`, and Rust's rules let only
//! rust_decimal or Diesel add those for `Decimal`. So `MultiBackend` (ours) gets its impls for
//! `Decimal`, and they hand each database's value to `DbDecimal`, a wrapper with an impl per
//! database: rust_decimal's own for PostgreSQL and MySQL, text for MariaDB (which sends a DECIMAL
//! as its digits).
//!
//! Reading a `Decimal` and comparing with one work through those. Inserting and updating go
//! through each database's own impl, so the code schemagen generates binds decimals as
//! `DbDecimal`; a record's field stays a plain `Decimal`.
//!
//! SQLite has no exact decimal: a `DECIMAL` column keeps a float past 15 digits. So a decimal
//! column's Diesel type is `DbDecimalSql`, Diesel's `Numeric` everywhere but on SQLite, where
//! it is text: the digits as written, in a column whose declared type holds `TEXT`
//! (`DECIMAL_TEXT(19,4)`), which SQLite keeps as text. A float or a bind of Diesel's own
//! `Numeric` there is refused, never rounded.

use std::io::Write;
use std::str::FromStr;

use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{BigInt, HasSqlType, Numeric, Unsigned};
use diesel::sqlite::{Sqlite, SqliteType, SqliteValue};
use rust_decimal::Decimal;

use crate::persistence::any_connection::MultiBackend;

/// A `Decimal` to insert or update on `AnyConnection`: what the generated per-table code binds a
/// DECIMAL column as (records keep plain `Decimal`). Also the per-database impls `MultiBackend`
/// dispatches to.
#[repr(transparent)]
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    diesel::expression::AsExpression,
    diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = Numeric)]
#[diesel(sql_type = DbDecimalSql)]
pub struct DbDecimal(pub Decimal);

/// How a decimal is bound: PostgreSQL's, MySQL's and MariaDB's `NUMERIC` (as Diesel's
/// `Numeric`), text on SQLite (see the module's notes). For a raw query's
/// `.bind::<DbDecimalSql, _>(DbDecimal(amount))`.
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 1700, array_oid = 1231))]
#[diesel(mysql_type(name = "Numeric"))]
#[diesel(mariadb_type(name = "Numeric"))]
#[diesel(sqlite_type(name = "Text"))]
pub struct DbDecimalSql;

impl DbDecimal {
    fn from_ref(value: &Decimal) -> &DbDecimal {
        // SAFETY: `DbDecimal` is `#[repr(transparent)]` over `Decimal`: same layout, same
        // alignment, so a `&Decimal` is a valid `&DbDecimal` for the same lifetime.
        unsafe { &*(value as *const Decimal as *const DbDecimal) }
    }
}

impl ToSql<Numeric, Pg> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        <Decimal as ToSql<Numeric, Pg>>::to_sql(&self.0, out)
    }
}

impl FromSql<Numeric, Pg> for DbDecimal {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(DbDecimal(<Decimal as FromSql<Numeric, Pg>>::from_sql(
            value,
        )?))
    }
}

impl ToSql<Numeric, Mysql> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        <Decimal as ToSql<Numeric, Mysql>>::to_sql(&self.0, out)
    }
}

impl FromSql<Numeric, Mysql> for DbDecimal {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        if let Some(whole) = unsigned_big(&value)? {
            return Ok(whole);
        }
        Ok(DbDecimal(<Decimal as FromSql<Numeric, Mysql>>::from_sql(
            value,
        )?))
    }
}

/// A MySQL or MariaDB `BIGINT UNSIGNED` (which no signed Rust integer holds, so schemagen makes
/// it a decimal): sent as an integer, not as a decimal's text. `None` for any other value.
fn unsigned_big(value: &MysqlValue<'_>) -> deserialize::Result<Option<DbDecimal>> {
    if value.value_type() != diesel::mysql::MysqlType::UnsignedLongLong {
        return Ok(None);
    }
    let whole = <u64 as FromSql<Unsigned<BigInt>, Mysql>>::from_sql(value.clone())?;
    Ok(Some(DbDecimal(Decimal::from(whole))))
}

impl ToSql<Numeric, Mariadb> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        write!(out, "{}", self.0)?;
        Ok(IsNull::No)
    }
}

impl FromSql<Numeric, Mariadb> for DbDecimal {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        if let Some(whole) = unsigned_big(&value)? {
            return Ok(whole);
        }
        Ok(DbDecimal(Decimal::from_str(std::str::from_utf8(
            value.as_bytes(),
        )?)?))
    }
}

/// Bound as `DbDecimalSql`, the same as `Numeric` on PostgreSQL, MySQL and MariaDB, and text on
/// SQLite (where `Numeric` is a float).
impl ToSql<Numeric, MultiBackend> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbDecimalSql, self));
        Ok(IsNull::No)
    }
}

impl FromSql<Numeric, MultiBackend> for DbDecimal {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<DbDecimal, Numeric>()
    }
}

impl FromSql<Numeric, MultiBackend> for Decimal {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value
            .from_sql::<DbDecimal, Numeric>()
            .map(|decimal| decimal.0)
    }
}

/// As `DbDecimal`'s.
impl ToSql<Numeric, MultiBackend> for Decimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbDecimalSql, DbDecimal::from_ref(self)));
        Ok(IsNull::No)
    }
}

impl ToSql<DbDecimalSql, Pg> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        <Decimal as ToSql<Numeric, Pg>>::to_sql(&self.0, out)
    }
}

impl FromSql<DbDecimalSql, Pg> for DbDecimal {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        <DbDecimal as FromSql<Numeric, Pg>>::from_sql(value)
    }
}

impl ToSql<DbDecimalSql, Mysql> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        <Decimal as ToSql<Numeric, Mysql>>::to_sql(&self.0, out)
    }
}

impl FromSql<DbDecimalSql, Mysql> for DbDecimal {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        <DbDecimal as FromSql<Numeric, Mysql>>::from_sql(value)
    }
}

impl ToSql<DbDecimalSql, Mariadb> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        <DbDecimal as ToSql<Numeric, Mariadb>>::to_sql(self, out)
    }
}

impl FromSql<DbDecimalSql, Mariadb> for DbDecimal {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        <DbDecimal as FromSql<Numeric, Mariadb>>::from_sql(value)
    }
}

/// SQLite: the digits as text, as `Decimal` writes them (`10.50` keeps its scale; SQLite doesn't
/// pad to the column's scale as the others do).
impl ToSql<DbDecimalSql, Sqlite> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.0.to_string());
        Ok(IsNull::No)
    }
}

impl FromSql<DbDecimalSql, Sqlite> for DbDecimal {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        sqlite_decimal(value).map(DbDecimal)
    }
}

/// A decimal SQLite gives back: text and whole numbers exactly; a float is refused, since it
/// may already have lost digits.
fn sqlite_decimal(mut value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Decimal> {
    match value.value_type() {
        Some(SqliteType::Long) | Some(SqliteType::Integer) | Some(SqliteType::SmallInt) => {
            Ok(Decimal::from(value.read_long()))
        }
        Some(SqliteType::Double) | Some(SqliteType::Float) => Err(
            "SQLite gave a float for a decimal: it may already have lost digits. Keep decimals \
             in a column declared DECIMAL_TEXT(p,s) (its name holds TEXT, so SQLite keeps the \
             digits as text)"
                .into(),
        ),
        _ => {
            let text = value.read_text();
            Decimal::from_str(text.trim())
                .or_else(|_| Decimal::from_scientific(text.trim()))
                .map_err(|_| "SQLite gave text that is not a decimal for a decimal".into())
        }
    }
}

/// Diesel's own `Numeric` is a float on SQLite's own connection: a decimal bound as one there is
/// refused rather than rounded. Through the connection for all four databases, or bound as
/// `DbDecimalSql`, it is SQLite's decimal text.
impl ToSql<Numeric, Sqlite> for DbDecimal {
    fn to_sql<'b>(&'b self, _out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        Err(
            "a decimal bound as Diesel's Numeric on SQLite's own connection would be a float; \
             bind it as DbDecimalSql (`.bind::<DbDecimalSql, _>(DbDecimal(amount))`), or run the \
             query on the connection for all four databases, which does that itself"
                .into(),
        )
    }
}

impl FromSql<Numeric, Sqlite> for DbDecimal {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        sqlite_decimal(value).map(DbDecimal)
    }
}

impl HasSqlType<DbDecimalSql> for MultiBackend {
    fn metadata(lookup: &mut Self::MetadataLookup) -> Self::TypeMetadata {
        MultiBackend::lookup_sql_type::<DbDecimalSql>(lookup)
    }
}

impl ToSql<DbDecimalSql, MultiBackend> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbDecimalSql, self));
        Ok(IsNull::No)
    }
}

impl FromSql<DbDecimalSql, MultiBackend> for DbDecimal {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<DbDecimal, DbDecimalSql>()
    }
}

impl FromSql<DbDecimalSql, MultiBackend> for Decimal {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value
            .from_sql::<DbDecimal, DbDecimalSql>()
            .map(|decimal| decimal.0)
    }
}

impl ToSql<DbDecimalSql, MultiBackend> for Decimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbDecimalSql, DbDecimal::from_ref(self)));
        Ok(IsNull::No)
    }
}
