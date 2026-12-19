//! `Currency`: the app's own type for a currency code. schemagen puts it in the record in place of
//! the column's plain text: a forced type with a converter, as Java's jOOQ build and Python's
//! examples have. Every `CHAR(3)` column becomes one; the rule is in `build.rs`.

/// An ISO 4217 code, such as `USD`, as a `CHAR(3)` column stores it. The generated code reads it
/// from the column's text with `From<String>` and writes it back with `From<Currency> for
/// String`: no Diesel code of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Currency(pub String);

impl From<String> for Currency {
    fn from(code: String) -> Currency {
        Currency(code)
    }
}

impl From<Currency> for String {
    fn from(currency: Currency) -> String {
        currency.0
    }
}
