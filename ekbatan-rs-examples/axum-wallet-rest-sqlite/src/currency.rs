//! `Currency`: the app's own type for a currency code. schemagen puts it in the record in place of
//! the column's plain text: a forced type, as Java's jOOQ build and Python's examples have. Every
//! `CHAR(3)` column becomes one; the rule is in `build.rs`.

use diesel::backend::Backend;
use diesel::deserialize::{self, FromSql};
use diesel::serialize::{self, Output, ToSql};
use diesel::sql_types::Text;

/// An ISO 4217 code, such as `USD`, as a `CHAR(3)` column stores it. Read and written as text by
/// one generic impl, which covers `ekbatan::MultiBackend`, the connection type every query runs on.
#[derive(
    Clone, Debug, PartialEq, Eq, diesel::expression::AsExpression, diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = Text)]
pub struct Currency(pub String);

impl<DB: Backend> ToSql<Text, DB> for Currency
where
    str: ToSql<Text, DB>,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, DB>) -> serialize::Result {
        <str as ToSql<Text, DB>>::to_sql(self.0.as_str(), out)
    }
}

impl<DB: Backend> FromSql<Text, DB> for Currency
where
    String: FromSql<Text, DB>,
{
    fn from_sql(bytes: DB::RawValue<'_>) -> deserialize::Result<Self> {
        String::from_sql(bytes).map(Currency)
    }
}
