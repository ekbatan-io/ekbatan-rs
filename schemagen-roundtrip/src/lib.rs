//! The proof that what schemagen's forced types generate compiles and round-trips: a record with
//! the built-in kinds, a kind of the crate's own, converters (one that can refuse a value, one
//! over a decimal, over the built-in Instant, over the built-in JSON value, on nullable columns)
//! and a type with its own Diesel SQL type, written and read back on PostgreSQL, MySQL, MariaDB
//! and SQLite (`tests/round_trip.rs`). `build.rs` generates the schema with the forced types of
//! `forced_types.rs`.

use diesel::backend::Backend;
use diesel::deserialize::{self, FromSql};
use diesel::serialize::{self, Output, ToSql};
use diesel::sql_types::Text;
use ekbatan::Instant;
use ekbatan::serde_json::{self, Value};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// The generated tables.
pub mod schema {
    ekbatan::include_schema!();
}

/// A stock-keeping unit: upper-case letters, digits and dashes. Its converter can refuse a
/// value: a row holding anything else can't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sku(String);

impl Sku {
    pub fn new(code: &str) -> Result<Sku, String> {
        Sku::try_from(code.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Sku {
    type Error = String;

    fn try_from(code: String) -> Result<Sku, String> {
        let fits = !code.is_empty()
            && code
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
        if fits {
            Ok(Sku(code))
        } else {
            Err(format!("{code:?} is not a SKU"))
        }
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> String {
        sku.0
    }
}

/// An amount of money, over the column's `Decimal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Money(pub Decimal);

impl From<Decimal> for Money {
    fn from(amount: Decimal) -> Money {
        Money(amount)
    }
}

impl From<Money> for Decimal {
    fn from(money: Money) -> Decimal {
        money.0
    }
}

/// A deadline, over the `Instant` the built-in forced type gives the column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deadline(pub Instant);

impl From<Instant> for Deadline {
    fn from(at: Instant) -> Deadline {
        Deadline(at)
    }
}

impl From<Deadline> for Instant {
    fn from(deadline: Deadline) -> Instant {
        deadline.0
    }
}

/// A note, on the text columns that allow NULL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note(pub String);

impl From<String> for Note {
    fn from(text: String) -> Note {
        Note(text)
    }
}

impl From<Note> for String {
    fn from(note: Note) -> String {
        note.0
    }
}

/// A typed payload, over the JSON value the built-in forced type gives the column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    pub color: String,
    pub sizes: Vec<u32>,
}

impl TryFrom<Value> for Details {
    type Error = serde_json::Error;

    fn try_from(value: Value) -> Result<Details, serde_json::Error> {
        serde_json::from_value(value)
    }
}

impl From<Details> for Value {
    fn from(details: Details) -> Value {
        serde_json::json!({ "color": details.color, "sizes": details.sizes })
    }
}

/// A label: a type with its own Diesel SQL type, which reads and writes itself.
#[derive(
    Clone, Debug, PartialEq, Eq, diesel::expression::AsExpression, diesel::deserialize::FromSqlRow,
)]
#[diesel(sql_type = Text)]
pub struct Label(pub String);

impl<DB: Backend> ToSql<Text, DB> for Label
where
    str: ToSql<Text, DB>,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, DB>) -> serialize::Result {
        <str as ToSql<Text, DB>>::to_sql(self.0.as_str(), out)
    }
}

impl<DB: Backend> FromSql<Text, DB> for Label
where
    String: FromSql<Text, DB>,
{
    fn from_sql(bytes: DB::RawValue<'_>) -> deserialize::Result<Self> {
        String::from_sql(bytes).map(Label)
    }
}
