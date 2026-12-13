//! JSON columns on Diesel: `DbJsonSql`, a column type of `jsonb` on PostgreSQL and text (`JSON`)
//! on MySQL, MariaDB and SQLite, and `DbJson`, the JSON text it reads and writes (as ekbatan did before it
//! moved to Diesel: read as text, written with a `jsonb` cast).

use std::io::Write;

use diesel::deserialize::{self, FromSql};
use diesel::mariadb::{Mariadb, MariadbValue};
use diesel::mysql::{Mysql, MysqlValue};
use diesel::pg::{Pg, PgValue};
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::sql_types::{HasSqlType, Text};
use diesel::sqlite::{Sqlite, SqliteValue};

use crate::persistence::any_connection::MultiBackend;

/// The Diesel column type of a JSON column: PostgreSQL's `jsonb` (OID 3802), text on MySQL and
/// MariaDB. Its Rust value is `DbJson`.
#[derive(
    Clone, Copy, Debug, Default, diesel::sql_types::SqlType, diesel::query_builder::QueryId,
)]
#[diesel(postgres_type(oid = 3802, array_oid = 3807))]
#[diesel(mysql_type(name = "String"))]
#[diesel(mariadb_type(name = "String"))]
#[diesel(sqlite_type(name = "Text"))]
pub struct DbJsonSql;

/// `jsonb`'s binary form: a version byte (1), then the text.
const JSONB_VERSION: u8 = 1;

/// A JSON column's value: its text, as given (`jsonb` normalizes it; MySQL and MariaDB keep it).
#[derive(
    Clone, Debug, PartialEq, Eq, diesel::expression::AsExpression, diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = DbJsonSql)]
pub struct DbJson(pub String);
const JSON_OID: u32 = 114;

impl ToSql<DbJsonSql, Pg> for DbJson {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        out.write_all(&[JSONB_VERSION])?;
        out.write_all(self.0.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbJsonSql, Pg> for DbJson {
    fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
        let bytes = value.as_bytes();
        // A `json` column (not `jsonb`) sends plain text.
        let text = if value.get_oid().get() == JSON_OID {
            bytes
        } else {
            match bytes.split_first() {
                Some((&JSONB_VERSION, text)) => text,
                _ => return Err("unsupported jsonb version".into()),
            }
        };
        Ok(DbJson(String::from_utf8(text.to_vec())?))
    }
}

impl ToSql<DbJsonSql, Mysql> for DbJson {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mysql>) -> serialize::Result {
        out.write_all(self.0.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbJsonSql, Mysql> for DbJson {
    fn from_sql(value: MysqlValue<'_>) -> deserialize::Result<Self> {
        Ok(DbJson(String::from_utf8(value.as_bytes().to_vec())?))
    }
}

impl ToSql<DbJsonSql, Mariadb> for DbJson {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Mariadb>) -> serialize::Result {
        out.write_all(self.0.as_bytes())?;
        Ok(IsNull::No)
    }
}

impl FromSql<DbJsonSql, Mariadb> for DbJson {
    fn from_sql(value: MariadbValue<'_>) -> deserialize::Result<Self> {
        Ok(DbJson(String::from_utf8(value.as_bytes().to_vec())?))
    }
}

/// SQLite keeps JSON as text.
impl ToSql<DbJsonSql, Sqlite> for DbJson {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        out.set_value(self.0.as_str());
        Ok(IsNull::No)
    }
}

impl FromSql<DbJsonSql, Sqlite> for DbJson {
    fn from_sql(value: SqliteValue<'_, '_, '_>) -> deserialize::Result<Self> {
        Ok(DbJson(<String as FromSql<Text, Sqlite>>::from_sql(value)?))
    }
}

impl HasSqlType<DbJsonSql> for MultiBackend {
    fn metadata(lookup: &mut Self::MetadataLookup) -> Self::TypeMetadata {
        MultiBackend::lookup_sql_type::<DbJsonSql>(lookup)
    }
}

impl FromSql<DbJsonSql, MultiBackend> for DbJson {
    fn from_sql(
        value: <MultiBackend as diesel::backend::Backend>::RawValue<'_>,
    ) -> deserialize::Result<Self> {
        value.from_sql::<DbJson, DbJsonSql>()
    }
}

impl ToSql<DbJsonSql, MultiBackend> for DbJson {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, MultiBackend>) -> serialize::Result {
        out.set_value((DbJsonSql, self));
        Ok(IsNull::No)
    }
}
