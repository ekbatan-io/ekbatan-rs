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

use std::io::Write;
use std::str::FromStr;

use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::Numeric;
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
pub struct DbDecimal(pub Decimal);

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
        Ok(DbDecimal(<Decimal as FromSql<Numeric, Mysql>>::from_sql(
            value,
        )?))
    }
}

impl ToSql<Numeric, Mariadb> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        write!(out, "{}", self.0)?;
        Ok(IsNull::No)
    }
}

impl FromSql<Numeric, Mariadb> for DbDecimal {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(DbDecimal(Decimal::from_str(std::str::from_utf8(
            value.as_bytes(),
        )?)?))
    }
}

impl ToSql<Numeric, MultiBackend> for DbDecimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((Numeric, self));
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

impl ToSql<Numeric, MultiBackend> for Decimal {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((Numeric, DbDecimal::from_ref(self)));
        Ok(IsNull::No)
    }
}
