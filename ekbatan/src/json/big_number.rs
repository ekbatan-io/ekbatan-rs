//! A number of any size, as Java's `BigInteger` and `BigDecimal` hold one: num-bigint's `BigInt`
//! and `BigUint`, bigdecimal's `BigDecimal`, or any number type of the app's own that prints
//! itself as a number (`Display`) and reads itself from one (`FromStr`). Ekbatan depends on none
//! of these crates: the app picks one, and pays for its speed only where it needs every digit.
//! rust_decimal's `Decimal` and `i128` take [`number`](super::number).
//!
//! `#[model_event]` and `#[action_params]` put this module on fields of a type named `BigInt`,
//! `BigUint` or `BigDecimal`, and [`option`] on their `Option`s. Give it by hand to a field of
//! a struct nested in an event, or of a type with another name:
//!
//! ```
//! # use std::{fmt, str::FromStr};
//! # #[derive(Debug)]
//! # struct Wei(String);
//! # impl fmt::Display for Wei {
//! #     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
//! # }
//! # impl FromStr for Wei {
//! #     type Err = ();
//! #     fn from_str(text: &str) -> Result<Self, ()> {
//! #         text.bytes().all(|b| b.is_ascii_digit()).then(|| Wei(text.to_owned())).ok_or(())
//! #     }
//! # }
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct Transfer {
//!     #[serde(with = "ekbatan::json::big_number")]
//!     amount: Wei,
//!     #[serde(with = "ekbatan::json::big_number::option", default)]
//!     fee: Option<Wei>,
//! }
//!
//! let digits = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
//! let transfer = Transfer { amount: Wei(digits.to_owned()), fee: None };
//! let json = ekbatan::json::to_string(&transfer).unwrap();
//! assert_eq!(json, format!(r#"{{"amount":{digits},"fee":null}}"#));
//! let read: Transfer = serde_json::from_str(&json).unwrap();
//! assert_eq!(read.amount.0, digits);
//! ```
//!
//! - **Writing**: a JSON number holding every digit, as Jackson writes a `BigInteger` or a
//!   `BigDecimal`: `120.50`, and `1E-7` where Java's `BigDecimal.toString()` uses an exponent.
//! - **Reading**: a JSON number, every digit as written, or text holding one (`"120.50"`; spaces
//!   at either end are ignored, as Jackson ignores them), read by the type's own `FromStr`. A
//!   `BigDecimal` takes them all; a `BigInt` refuses a fraction or an exponent (`1.5`, `1E+3`),
//!   where Jackson's `BigInteger` would cut `1.5` to `1`.
//! - **Empty text, and the text `"null"`**, are no value: `None` in an `Option`, refused otherwise.
//! - **Refused**: `true`, `false`, an array, an object; and, when writing, a value whose text is
//!   not a JSON number.
//!
//! A refusal never repeats the value.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Deserializer};
use serde::ser::{self, Serialize, Serializer};

use super::number::{Input, InputVisitor, decimal_text, java_trim, no_value};

/// A type `big_number` writes and reads: one that prints itself as a number and reads itself from
/// one.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a number type `ekbatan::json::big_number` can write and read",
    note = "`big_number` takes a type that prints itself as a number (`Display`) and reads itself \
            from one (`FromStr`), such as num-bigint's `BigInt` and bigdecimal's `BigDecimal`"
)]
pub trait BigNumber: FromStr + fmt::Display {}

impl<T: FromStr + fmt::Display> BigNumber for T {}

pub fn serialize<T: BigNumber, S: Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
    let text = value.to_string();
    if serde_json::Number::from_str(&text).is_err() {
        return Err(ser::Error::custom(format!(
            "a {} whose text is not a JSON number",
            short_name::<T>()
        )));
    }
    // The writer gives it Java's `BigDecimal.toString()` form (`super::java_big_decimal`).
    let number = serde_json::Number::from_str(&text).expect("checked above");
    number.serialize(serializer)
}

pub fn deserialize<'de, T: BigNumber, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    read(deserializer)?
        .ok_or_else(|| de::Error::custom("null or empty text where a number was expected"))
}

/// [`big_number`](self) for an `Option`: `None` is written as `null`; `null`, empty text and the
/// text `"null"` read as `None`. Give the field `#[serde(default)]` too, so a missing key reads as
/// `None`; `#[model_event]` and `#[action_params]` do.
pub mod option {
    use serde::{Deserializer, Serializer};

    use super::BigNumber;

    pub fn serialize<T: BigNumber, S: Serializer>(
        value: &Option<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            None => serializer.serialize_none(),
            Some(value) => super::serialize(value, serializer),
        }
    }

    pub fn deserialize<'de, T: BigNumber, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error> {
        super::read(deserializer)
    }
}

/// The number given, read by the type's own `FromStr`; `None` for no value.
fn read<'de, T: BigNumber, D: Deserializer<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    let text = match deserializer.deserialize_any(InputVisitor)? {
        Input::Null => return Ok(None),
        Input::Number(text) => text,
        Input::Text(text) => {
            let trimmed = java_trim(&text);
            if no_value(trimmed) {
                return Ok(None);
            }
            if !decimal_text(trimmed) {
                return Err(de::Error::custom("text that is not a number"));
            }
            trimmed.to_owned()
        }
    };
    T::from_str(&text)
        .map(Some)
        .map_err(|_| de::Error::custom(format!("a number a {} can't read", short_name::<T>())))
}

/// A type's name without its path: `BigInt` for `num_bigint::bigint::BigInt`.
fn short_name<T>() -> &'static str {
    let full = std::any::type_name::<T>();
    let plain = full.split('<').next().unwrap_or(full);
    plain.rsplit("::").next().unwrap_or(plain)
}
