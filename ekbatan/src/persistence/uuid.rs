use std::io::Write;

use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{HasSqlType, Text};
use diesel::sqlite::{Sqlite, SqliteValue};
use uuid::Uuid;

use crate::persistence::any_connection::MultiBackend;

/// A UUID column, read the way each database keeps it: Java's `UuidStringConverter`.
/// PostgreSQL has a `uuid` type; MySQL keeps `CHAR(36)` text; MariaDB's own `UUID` type arrives
/// as text. Writing needs no type of its own: `AsyncDb` sends UUIDs to MySQL and MariaDB as text.
///
/// For Diesel, its column type is `DbUuidSql` (schemagen writes it in the `table!`s).
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    diesel::expression::AsExpression,
    diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = DbUuidSql)]
pub struct DbUuid(pub Uuid);

/// The Diesel column type of a UUID: PostgreSQL's `uuid` (OID 2950, sent as 16 bytes), text on
/// MySQL (`CHAR(36)`), MariaDB (`UUID`) and SQLite (36 characters, as on MySQL).
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 2950, array_oid = 2951))]
#[diesel(mysql_type(name = "String"))]
#[diesel(mariadb_type(name = "String"))]
#[diesel(sqlite_type(name = "Text"))]
pub struct DbUuidSql;

impl ToSql<DbUuidSql, Pg> for DbUuid {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        out.write_all(self.0.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbUuidSql, Pg> for DbUuid {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(DbUuid(Uuid::from_slice(value.as_bytes())?))
    }
}

impl ToSql<DbUuidSql, Mysql> for DbUuid {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        write!(out, "{}", self.0.hyphenated())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbUuidSql, Mysql> for DbUuid {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        Ok(DbUuid(Uuid::try_parse_ascii(value.as_bytes())?))
    }
}

impl ToSql<DbUuidSql, Mariadb> for DbUuid {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        write!(out, "{}", self.0.hyphenated())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbUuidSql, Mariadb> for DbUuid {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(DbUuid(Uuid::try_parse_ascii(value.as_bytes())?))
    }
}

impl ToSql<DbUuidSql, Sqlite> for DbUuid {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.0.hyphenated().to_string());
        Ok(IsNull::No)
    }
}

impl FromSql<DbUuidSql, Sqlite> for DbUuid {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        let text = <String as FromSql<Text, Sqlite>>::from_sql(value)?;
        Ok(DbUuid(Uuid::try_parse(text.trim())?))
    }
}

impl HasSqlType<DbUuidSql> for MultiBackend {
    fn metadata(lookup: &mut Self::MetadataLookup) -> Self::TypeMetadata {
        MultiBackend::lookup_sql_type::<DbUuidSql>(lookup)
    }
}

impl FromSql<DbUuidSql, MultiBackend> for DbUuid {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<DbUuid, DbUuidSql>()
    }
}

impl ToSql<DbUuidSql, MultiBackend> for DbUuid {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbUuidSql, self));
        Ok(IsNull::No)
    }
}
