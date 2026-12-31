//! Columns of a type schemagen has no Rust type of its own for (a PostgreSQL enum, array,
//! `interval`, `inet`, `money`; MariaDB's `INET6`; a SQLite column with no declared type): the
//! value as the database writes it as text, jOOQ's `SQLDataType.OTHER` and Python's `Any`.
//!
//! - `DbOtherSql`: such a column's Diesel type. Its Rust value is a `String`, the database's
//!   own text of the value (`{1,2,3}`, `1 day 02:00:00`, `192.168.0.1/24`).
//! - Reading: the generated record selects the column cast to text, so PostgreSQL, which sends
//!   every value in its binary form, sends the text instead.
//! - Writing: `DbCast`, the text cast to the column's type on PostgreSQL, which turns text into
//!   another type only when told; MySQL, MariaDB and SQLite turn text into the column's type
//!   themselves.

use std::io::Write;

use diesel::QueryResult;
use diesel::backend::Backend;
use diesel::deserialize::{self, FromSql};
use diesel::expression::{
    AppearsOnTable, Expression, SelectableExpression, ValidGrouping, is_aggregate,
};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::query_builder::{AstPass, QueryFragment, QueryId};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{Binary, HasSqlType, Nullable, Text};
use diesel::sqlite::{Sqlite, SqliteValue};

use crate::persistence::any_connection::MultiBackend;

/// The Diesel column type of a column whose type schemagen has no Rust type for: text on the
/// wire (PostgreSQL's `text`, OID 25), a `String` in Rust. See the module's docs.
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 25, array_oid = 1009))]
#[diesel(mysql_type(name = "String"))]
#[diesel(mariadb_type(name = "String"))]
#[diesel(sqlite_type(name = "Text"))]
pub struct DbOtherSql;

/// PostgreSQL's text types: what a `CAST(... AS TEXT)` sends.
const PG_TEXT_OIDS: [u32; 5] = [
    25,   // text
    1043, // varchar
    1042, // bpchar
    19,   // name
    705,  // unknown
];

impl ToSql<DbOtherSql, Pg> for String {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        out.write_all(self.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbOtherSql, Pg> for String {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        // Without the cast PostgreSQL sends the type's binary form, which is no text: refused
        // rather than read as bytes that happen to decode.
        let oid = value.get_oid().get();
        if !PG_TEXT_OIDS.contains(&oid) {
            return Err(format!(
                "a column of a type schemagen has no Rust type for came in its binary form \
                 (type OID {oid}), not as text: read it through the record's selection \
                 (Record::as_select()), which casts it to text"
            )
            .into());
        }
        Ok(String::from_utf8(value.as_bytes().to_vec())?)
    }
}

impl ToSql<DbOtherSql, Mysql> for String {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        out.write_all(self.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbOtherSql, Mysql> for String {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        Ok(String::from_utf8(value.as_bytes().to_vec())?)
    }
}

impl ToSql<DbOtherSql, Mariadb> for String {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        out.write_all(self.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbOtherSql, Mariadb> for String {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(String::from_utf8(value.as_bytes().to_vec())?)
    }
}

impl ToSql<DbOtherSql, Sqlite> for String {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.as_str());
        Ok(IsNull::No)
    }
}

impl FromSql<DbOtherSql, Sqlite> for String {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        <String as FromSql<Text, Sqlite>>::from_sql(value)
    }
}

impl HasSqlType<DbOtherSql> for MultiBackend {
    fn metadata(lookup: &mut Self::MetadataLookup) -> Self::TypeMetadata {
        MultiBackend::lookup_sql_type::<DbOtherSql>(lookup)
    }
}

impl FromSql<DbOtherSql, MultiBackend> for String {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<String, DbOtherSql>()
    }
}

impl ToSql<DbOtherSql, MultiBackend> for String {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbOtherSql, self));
        Ok(IsNull::No)
    }
}

/// A value for a column of a type schemagen has no Rust type for, in a Diesel statement: its
/// text, cast to the column's type on PostgreSQL (`CAST($1 AS inet)`), as it is elsewhere. The
/// generated code writes such columns with it; a query comparing one with a value takes it too:
///
/// ```ignore
/// devices::table.filter(devices::address.eq(ekbatan::DbCast::new("10.0.0.1".to_owned(), "inet")))
/// ```
///
/// `type_name` is the column's type as PostgreSQL writes it (`wallet_kind`, `integer[]`,
/// `inet`): the generated code takes it from the database the module was generated from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbCast<V> {
    value: V,
    type_name: &'static str,
}

impl<V> DbCast<V> {
    pub fn new(value: V, type_name: &'static str) -> Self {
        DbCast { value, type_name }
    }
}

impl Expression for DbCast<String> {
    type SqlType = DbOtherSql;
}

impl Expression for DbCast<Option<String>> {
    type SqlType = Nullable<DbOtherSql>;
}

/// The casts a database needs where its values don't cross as they are: PostgreSQL turns text
/// into a column's type only when told (`CAST($1 AS inet)`), the others on assignment and
/// comparison; a column read as text is cast to `TEXT` (MySQL's and MariaDB's `CHAR`); MySQL's
/// and MariaDB's spatial values are read cast to `BINARY`, as the connection reads no GEOMETRY.
pub trait SqlCasts: Backend {
    fn casts_text(&self) -> bool;
    fn text_type(&self) -> &'static str;
    fn casts_bytes(&self) -> bool;
}

impl SqlCasts for Pg {
    fn casts_text(&self) -> bool {
        true
    }
    fn text_type(&self) -> &'static str {
        "TEXT"
    }
    fn casts_bytes(&self) -> bool {
        false
    }
}

impl SqlCasts for Mysql {
    fn casts_text(&self) -> bool {
        false
    }
    fn text_type(&self) -> &'static str {
        "CHAR"
    }
    fn casts_bytes(&self) -> bool {
        true
    }
}

impl SqlCasts for Mariadb {
    fn casts_text(&self) -> bool {
        false
    }
    fn text_type(&self) -> &'static str {
        "CHAR"
    }
    fn casts_bytes(&self) -> bool {
        true
    }
}

impl SqlCasts for Sqlite {
    fn casts_text(&self) -> bool {
        false
    }
    fn text_type(&self) -> &'static str {
        "TEXT"
    }
    fn casts_bytes(&self) -> bool {
        false
    }
}

impl SqlCasts for MultiBackend {
    fn casts_text(&self) -> bool {
        matches!(self, MultiBackend::Postgresql(_))
    }
    fn text_type(&self) -> &'static str {
        match self {
            MultiBackend::Mysql(_) | MultiBackend::Mariadb(_) => "CHAR",
            MultiBackend::Postgresql(_) | MultiBackend::Sqlite(_) => "TEXT",
        }
    }
    fn casts_bytes(&self) -> bool {
        matches!(self, MultiBackend::Mysql(_) | MultiBackend::Mariadb(_))
    }
}

impl<V, DB> QueryFragment<DB> for DbCast<V>
where
    DB: SqlCasts + HasSqlType<<Self as Expression>::SqlType>,
    Self: Expression,
    V: ToSql<<Self as Expression>::SqlType, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        let cast = out.backend().casts_text();
        if cast {
            out.push_sql("CAST(");
        }
        out.push_bind_param::<<Self as Expression>::SqlType, V>(&self.value)?;
        if cast {
            out.push_sql(" AS ");
            out.push_sql(self.type_name);
            out.push_sql(")");
        }
        Ok(())
    }
}

impl<V> QueryId for DbCast<V> {
    type QueryId = ();
    // The SQL holds the type's name, which differs between values of one Rust type.
    const HAS_STATIC_QUERY_ID: bool = false;
}

impl<V, GB> ValidGrouping<GB> for DbCast<V> {
    type IsAggregate = is_aggregate::Never;
}

impl<V, QS> AppearsOnTable<QS> for DbCast<V> where Self: Expression {}

impl<V, QS> SelectableExpression<QS> for DbCast<V> where Self: Expression {}

/// A column of a type schemagen has no Rust type for, read as its text: `CAST(t.c AS TEXT)`
/// (`AS CHAR` on MySQL and MariaDB). The generated record selects such a column so; a query
/// selecting one by hand takes it too: `devices::table.select(ekbatan::DbAsText(devices::address))`.
#[derive(Clone, Copy, Debug, Default, diesel::query_builder::QueryId)]
pub struct DbAsText<C>(pub C);

impl<C: Expression> Expression for DbAsText<C> {
    type SqlType = C::SqlType;
}

impl<C, DB> QueryFragment<DB> for DbAsText<C>
where
    DB: SqlCasts,
    C: QueryFragment<DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        let text_type = out.backend().text_type();
        out.push_sql("CAST(");
        self.0.walk_ast(out.reborrow())?;
        out.push_sql(" AS ");
        out.push_sql(text_type);
        out.push_sql(")");
        Ok(())
    }
}

impl<C: ValidGrouping<GB>, GB> ValidGrouping<GB> for DbAsText<C> {
    type IsAggregate = C::IsAggregate;
}

impl<C, QS> AppearsOnTable<QS> for DbAsText<C>
where
    C: AppearsOnTable<QS>,
    Self: Expression,
{
}

impl<C, QS> SelectableExpression<QS> for DbAsText<C>
where
    C: SelectableExpression<QS>,
    Self: AppearsOnTable<QS>,
{
}

/// A MySQL or MariaDB spatial column (GEOMETRY, POINT, ...) read as its bytes (the SRID, then
/// the well-known binary): `CAST(t.c AS BINARY)`, as the connection reads no GEOMETRY value;
/// the column as it is elsewhere. The generated record selects such a column so; a query
/// selecting one by hand takes it too: `places::table.select(ekbatan::DbAsBytes(places::area))`.
#[derive(Clone, Copy, Debug, Default, diesel::query_builder::QueryId)]
pub struct DbAsBytes<C>(pub C);

impl<C: Expression> Expression for DbAsBytes<C> {
    type SqlType = C::SqlType;
}

impl<C, DB> QueryFragment<DB> for DbAsBytes<C>
where
    DB: SqlCasts,
    C: QueryFragment<DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        if !out.backend().casts_bytes() {
            return self.0.walk_ast(out);
        }
        out.push_sql("CAST(");
        self.0.walk_ast(out.reborrow())?;
        out.push_sql(" AS BINARY)");
        Ok(())
    }
}

impl<C: ValidGrouping<GB>, GB> ValidGrouping<GB> for DbAsBytes<C> {
    type IsAggregate = C::IsAggregate;
}

impl<C, QS> AppearsOnTable<QS> for DbAsBytes<C>
where
    C: AppearsOnTable<QS>,
    Self: Expression,
{
}

impl<C, QS> SelectableExpression<QS> for DbAsBytes<C>
where
    C: SelectableExpression<QS>,
    Self: AppearsOnTable<QS>,
{
}

/// A value for a column of bytes, in a Diesel statement: cast to `BINARY` on MySQL and MariaDB,
/// whose connection sends bound bytes as text of the connection's character set (which
/// MariaDB's VECTOR refuses, and MySQL's bulk UPDATE reads as text); as it is elsewhere. The
/// generated code writes columns of bytes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbBytes<V>(pub V);

impl Expression for DbBytes<Vec<u8>> {
    type SqlType = Binary;
}

impl Expression for DbBytes<Option<Vec<u8>>> {
    type SqlType = Nullable<Binary>;
}

impl<V, DB> QueryFragment<DB> for DbBytes<V>
where
    DB: SqlCasts + HasSqlType<<Self as Expression>::SqlType>,
    Self: Expression,
    V: ToSql<<Self as Expression>::SqlType, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        let cast = out.backend().casts_bytes();
        if cast {
            out.push_sql("CAST(");
        }
        out.push_bind_param::<<Self as Expression>::SqlType, V>(&self.0)?;
        if cast {
            out.push_sql(" AS BINARY)");
        }
        Ok(())
    }
}

impl<V> QueryId for DbBytes<V> {
    type QueryId = DbBytes<()>;
    // The SQL depends on the database alone, as a statement cache is a connection's.
    const HAS_STATIC_QUERY_ID: bool = true;
}

impl<V, GB> ValidGrouping<GB> for DbBytes<V> {
    type IsAggregate = is_aggregate::Never;
}

impl<V, QS> AppearsOnTable<QS> for DbBytes<V> where Self: Expression {}

impl<V, QS> SelectableExpression<QS> for DbBytes<V> where Self: Expression {}
