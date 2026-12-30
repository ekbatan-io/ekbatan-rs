//! A number field of an event or of action params, written and read as Java's Jackson writes and
//! reads the matching Java type. `#[model_event]` and `#[action_params]` put it on fields of every
//! number type below, and on their `Option`s; give it by hand to a field of a nested struct with
//! `#[serde(with = "ekbatan::json::number")]`.
//!
//! | Rust | read as Jackson reads |
//! | --- | --- |
//! | `i8`, `i16`, `i32`, `i64` | `byte`, `short`, `int`, `long` |
//! | `f32`, `f64` | `float`, `double` |
//! | `Decimal` | `BigDecimal` |
//! | `i128`, `u8`, `u16`, `u32`, `u64`, `u128` | `BigInteger`, within the Rust type's range: Java has no twin for them |
//!
//! An `Option` reads as Java's boxed type (`Long`, `Double`); the bare type as Java's primitive,
//! which can't be null either.
//!
//! - **Writing**: as serde writes the type, except NaN and the infinities, which JSON has no number
//!   for: the text `"NaN"`, `"Infinity"` and `"-Infinity"`, as Jackson writes them, where serde
//!   would write `null`.
//! - **A JSON number**: a whole-number field cuts a fraction toward zero (`5.99` is 5, `-5.5` is
//!   -5), as Jackson does; one outside the field's range is refused. A `double` too large for a
//!   double is refused; a `float` is the double, rounded.
//! - **Text**: what Jackson reads from text into the Java type. A whole number takes an optional
//!   sign and digits (`"5"`, `" 5 "`, `"-007"`), any Unicode digit for `byte` to `long` (`"٥"`),
//!   0-9 for `BigInteger`; not `"5.0"`, `"1e3"` or `"1_0"`. A `double` or `BigDecimal` takes a
//!   decimal number (`".5"`, `"5."`, `"1E3"`), and a `double` also exactly `"NaN"`, `"Infinity"`,
//!   `"+Infinity"`, `"-Infinity"`, `"INF"`, `"+INF"` and `"-INF"`. Spaces and control characters
//!   at either end are ignored, as Java's `String.trim()` ignores them.
//! - **Empty text, and the text `"null"`**, are no value: `None` in an `Option`, refused otherwise.
//! - **Refused**: `true`, `false`, an array, an object.
//!
//! Checked against Jackson 3.1.8's answers (`tests/java_numbers.rs`). Where this port differs on
//! purpose: a `byte` takes 128 to 255 as -128 to -1, an `i8` refuses them; a `double` reads the
//! number `-0.0` as `0.0` (a `BigDecimal` has no negative zero), an `f64` keeps the sign; and a
//! `Decimal` holds 28 digits where a `BigDecimal` holds any number of them. A number a `Decimal`
//! can't hold exactly is refused, never rounded; zeros at the end of the decimals past the 28th
//! place are dropped, which changes no number. For more digits, use `BigDecimal` (see
//! [`big_number`](super::big_number)).
//!
//! A refusal never repeats the value: it says what kind of value the field was given, or why the
//! number doesn't fit.

use std::fmt;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Serialize, Serializer};

pub fn serialize<T: NumberField, S: Serializer>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value.number() {
        None => serializer.serialize_none(),
        Some(number) => number.serialize_java(serializer),
    }
}

pub fn deserialize<'de, T: NumberField, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    let number = match deserializer.deserialize_any(InputVisitor)? {
        Input::Null => None,
        Input::Number(text) => Some(T::Kind::from_number(&text).map_err(de::Error::custom)?),
        Input::Text(text) => T::Kind::from_text(&text).map_err(de::Error::custom)?,
    };
    T::from_number(number).map_err(de::Error::custom)
}

/// A field `number` takes: a number type, or an `Option` of one.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a number type Ekbatan reads as Java's Jackson does",
    note = "`ekbatan::json::number` takes i8 to i128, u8 to u128, f32, f64 and rust_decimal's \
            `Decimal`, and their `Option`s"
)]
pub trait NumberField: Sized {
    type Kind: NumberKind;
    fn number(&self) -> Option<Self::Kind>;
    /// From the number read; `None` is null, empty text or `"null"`.
    fn from_number(number: Option<Self::Kind>) -> Result<Self, &'static str>;
}

/// A number type: how Jackson reads the Java type it stands for.
#[doc(hidden)]
pub trait NumberKind: Copy {
    fn serialize_java<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error>;
    /// From a JSON number's text.
    fn from_number(text: &str) -> Result<Self, String>;
    /// From JSON text; `None` for empty text and `"null"`.
    fn from_text(text: &str) -> Result<Option<Self>, String>;
}

macro_rules! number_field {
    ($($kind:ty),*) => {$(
        impl NumberField for $kind {
            type Kind = $kind;

            fn number(&self) -> Option<$kind> {
                Some(*self)
            }

            fn from_number(number: Option<$kind>) -> Result<Self, &'static str> {
                number.ok_or("null or empty text where a number was expected")
            }
        }

        impl NumberField for Option<$kind> {
            type Kind = $kind;

            fn number(&self) -> Option<$kind> {
                *self
            }

            fn from_number(number: Option<$kind>) -> Result<Self, &'static str> {
                Ok(number)
            }
        }
    )*};
}

number_field!(
    i8, i16, i32, i64, i128, u8, u16, u32, u64, u128, f32, f64, Decimal
);

/// The JSON value a number field was given.
pub(super) enum Input {
    Null,
    /// A JSON number, by its text.
    Number(String),
    Text(String),
}

/// serde_json's key for a number it hands over as text (`arbitrary_precision`).
const JSON_NUMBER: &str = "$serde_json::private::Number";

pub(super) struct InputVisitor;

impl<'de> Visitor<'de> for InputVisitor {
    type Value = Input;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a number, or text holding one")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Input, E> {
        Ok(Input::Text(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Input, E> {
        Ok(Input::Text(text))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Input, E> {
        Ok(Input::Number(value.to_string()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Input, E> {
        Ok(Input::Number(value.to_string()))
    }

    fn visit_i128<E: de::Error>(self, value: i128) -> Result<Input, E> {
        Ok(Input::Number(value.to_string()))
    }

    fn visit_u128<E: de::Error>(self, value: u128) -> Result<Input, E> {
        Ok(Input::Number(value.to_string()))
    }

    /// A number a deserializer other than serde_json's gives as an `f64`: its shortest text,
    /// which reads back as the same `f64`.
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Input, E> {
        if value.is_finite() {
            Ok(Input::Number(format!("{value:?}")))
        } else {
            Err(E::custom("NaN or an infinity given as a number"))
        }
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Input, E> {
        Err(E::custom("true or false where a number was expected"))
    }

    fn visit_none<E: de::Error>(self) -> Result<Input, E> {
        Ok(Input::Null)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Input, E> {
        Ok(Input::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Input, D::Error> {
        d.deserialize_any(InputVisitor)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Input, A::Error> {
        Err(de::Error::custom("an array where a number was expected"))
    }

    /// serde_json's number with `arbitrary_precision`: its text, under a key of its own.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Input, A::Error> {
        match map.next_key::<String>()? {
            Some(key) if key == JSON_NUMBER => Ok(Input::Number(map.next_value()?)),
            _ => Err(de::Error::custom("an object where a number was expected")),
        }
    }
}

// ------------------------------------------------------------------------------ whole numbers

/// The Java type a whole-number type reads as, which decides its rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Java {
    /// `byte` and `short`: Jackson takes the number as an `int` first (refused outside an
    /// `int`'s range), then cuts it and checks the narrower range.
    IntFirst,
    /// `int` and `long`: refused when the number itself, fraction and all, is outside the range.
    Exact,
    /// `BigInteger`: any size, cut toward zero; text takes 0-9 only. Rust's range applies.
    BigInteger,
}

/// A whole number, as a sign and a magnitude; `None` for a magnitude past 128 bits.
#[derive(Clone, Copy)]
struct Whole {
    negative: bool,
    magnitude: Option<u128>,
}

impl Whole {
    fn to<T: TryFrom<i128> + TryFrom<u128>>(self) -> Option<T> {
        let magnitude = self.magnitude?;
        if self.negative && magnitude != 0 {
            let value = if magnitude == 1 << 127 {
                i128::MIN
            } else {
                -i128::try_from(magnitude).ok()?
            };
            T::try_from(value).ok()
        } else {
            T::try_from(magnitude).ok()
        }
    }
}

/// A JSON number's text, cut toward zero: the whole part, and whether a fraction was cut.
fn cut(text: &str) -> Option<(Whole, bool)> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], unsigned[at + 1..].parse::<i64>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).collect();
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    // Where the point falls among the digits.
    let point = (whole.len() as i64).saturating_add(exponent);
    let (kept, cut_off): (&[u8], &[u8]) = if point <= 0 {
        (&[], &digits)
    } else if point as usize >= digits.len() {
        (&digits, &[])
    } else {
        digits.split_at(point as usize)
    };
    let zeros = (point - digits.len() as i64).max(0);
    let mut magnitude = Some(0u128);
    for digit in kept
        .iter()
        .map(|d| u128::from(d - b'0'))
        .chain((0..zeros.min(40)).map(|_| 0))
    {
        magnitude = magnitude
            .and_then(|m| m.checked_mul(10))
            .and_then(|m| m.checked_add(digit));
    }
    if zeros > 40 && magnitude != Some(0) {
        magnitude = None;
    }
    let had_fraction = cut_off.iter().any(|d| *d != b'0');
    Some((
        Whole {
            negative,
            magnitude,
        },
        had_fraction,
    ))
}

/// Java's `String.trim()`: every character up to and including the space, at both ends.
pub(super) fn java_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c <= ' ')
}

/// Empty text and `"null"`, which Jackson reads as no value.
pub(super) fn no_value(trimmed: &str) -> bool {
    trimmed.is_empty() || trimmed == "null"
}

/// The first code point of each run of ten Unicode digits, 0 to 9, that Java's
/// `Character.digit(c, 10)` reads (JDK 25; `scripts/numbers-twins` records them).
const DIGIT_ZEROS: [u32; 76] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66,
    0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90,
    0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
    0x104A0, 0x10D30, 0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0,
    0x11650, 0x116C0, 0x116D0, 0x116DA, 0x11730, 0x118E0, 0x11950, 0x11BF0, 0x11C50, 0x11D50,
    0x11DA0, 0x11F50, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE, 0x1D7D8,
    0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950, 0x1FBF0,
];

#[doc(hidden)]
pub fn java_digit_zeros() -> &'static [u32] {
    &DIGIT_ZEROS
}

/// A digit's value, as Java's `Character.digit(c, 10)` reads it; ASCII only when `ascii`.
fn digit(c: char, ascii: bool) -> Option<u128> {
    if ascii {
        return c.to_digit(10).map(u128::from);
    }
    let c = c as u32;
    let at = DIGIT_ZEROS.partition_point(|zero| *zero <= c);
    let zero = DIGIT_ZEROS[at.checked_sub(1)?];
    (c - zero < 10).then(|| u128::from(c - zero))
}

/// Text as a whole number, as Java's `Long.parseLong` (or `new BigInteger`, `ascii`) reads it,
/// after trimming: a sign, then at least one digit.
fn whole_text(text: &str, ascii: bool) -> Option<Whole> {
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() {
        return None;
    }
    let mut magnitude = Some(0u128);
    for c in digits.chars() {
        let digit = digit(c, ascii)?;
        magnitude = magnitude
            .and_then(|m| m.checked_mul(10))
            .and_then(|m| m.checked_add(digit));
    }
    Some(Whole {
        negative,
        magnitude,
    })
}

trait WholeKind: Sized + Copy + TryFrom<i128> + TryFrom<u128> {
    const JAVA: Java;
    /// "an i8 (-128 to 127)": for the refusal.
    const RANGE: &'static str;
}

fn out_of_range<T: WholeKind>() -> String {
    format!("a number outside what {} holds", T::RANGE)
}

fn whole_from_number<T: WholeKind>(text: &str) -> Result<T, String> {
    let (whole, had_fraction) = cut(text).ok_or("not a JSON number")?;
    match T::JAVA {
        Java::Exact => inside::<T>(whole, had_fraction),
        Java::IntFirst => inside::<i32>(whole, had_fraction).and_then(|_| whole.to()),
        Java::BigInteger => whole.to(),
    }
    .ok_or_else(out_of_range::<T>)
}

/// `whole` as a `T` when the number it was cut from is inside `T`'s range: at the range's edge,
/// a fraction cut off puts the number itself outside it.
fn inside<T: TryFrom<i128> + TryFrom<u128>>(whole: Whole, had_fraction: bool) -> Option<T> {
    let value = whole.to::<T>()?;
    if had_fraction {
        let beyond = Whole {
            magnitude: whole.magnitude.and_then(|m| m.checked_add(1)),
            ..whole
        };
        beyond.to::<T>()?;
    }
    Some(value)
}

fn whole_from_text<T: WholeKind>(text: &str) -> Result<Option<T>, String> {
    let trimmed = java_trim(text);
    if no_value(trimmed) {
        return Ok(None);
    }
    let whole = whole_text(trimmed, T::JAVA == Java::BigInteger).ok_or_else(|| {
        "text that is not a whole number: a sign and digits, as Java reads it".to_owned()
    })?;
    whole.to().map(Some).ok_or_else(out_of_range::<T>)
}

macro_rules! whole_kind {
    ($($kind:ty => $java:expr, $range:expr;)*) => {$(
        impl WholeKind for $kind {
            const JAVA: Java = $java;
            const RANGE: &'static str = $range;
        }

        impl NumberKind for $kind {
            fn serialize_java<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
                Serialize::serialize(&self, serializer)
            }

            fn from_number(text: &str) -> Result<Self, String> {
                whole_from_number(text)
            }

            fn from_text(text: &str) -> Result<Option<Self>, String> {
                whole_from_text(text)
            }
        }
    )*};
}

whole_kind! {
    i8 => Java::IntFirst, "an i8 (-128 to 127)";
    i16 => Java::IntFirst, "an i16 (-32768 to 32767)";
    i32 => Java::Exact, "an i32";
    i64 => Java::Exact, "an i64";
    i128 => Java::BigInteger, "an i128";
    u8 => Java::BigInteger, "a u8 (0 to 255)";
    u16 => Java::BigInteger, "a u16 (0 to 65535)";
    u32 => Java::BigInteger, "a u32";
    u64 => Java::BigInteger, "a u64";
    u128 => Java::BigInteger, "a u128";
}

// ------------------------------------------------------------------------- doubles and floats

/// Text Jackson reads as a decimal number into a `double` or a `BigDecimal`: a sign, digits
/// with an optional point (`.5`, `5.`), and an optional exponent; 0-9 only.
pub(super) fn decimal_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = |at: &mut usize| {
        let start = *at;
        while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        *at - start
    };
    let mut mantissa = digits(&mut at);
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        mantissa += digits(&mut at);
    }
    if mantissa == 0 {
        return false;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        if digits(&mut at) == 0 {
            return false;
        }
    }
    at == bytes.len()
}

/// The texts Java's Jackson reads as NaN and the infinities, exactly as written.
fn read_special(text: &str) -> Option<f64> {
    match text {
        "NaN" => Some(f64::NAN),
        "Infinity" | "+Infinity" | "INF" | "+INF" => Some(f64::INFINITY),
        "-Infinity" | "-INF" => Some(f64::NEG_INFINITY),
        _ => None,
    }
}

/// A JSON number's text as an `f64`, correctly rounded; one too large for an `f64` is refused,
/// as Java refuses it, where Rust's parse would give infinity.
fn read_double(text: &str) -> Result<f64, String> {
    let value: f64 = text.parse().map_err(|_| "not a JSON number".to_owned())?;
    if value.is_infinite() {
        return Err("a number too large for a double".to_owned());
    }
    Ok(value)
}

/// Java's text for NaN and the infinities: `Double.toString`'s, quoted by Jackson. Every NaN is
/// `NaN`, whatever its sign or bits.
fn special_text(nan: bool, infinite: bool, negative: bool) -> Option<&'static str> {
    if nan {
        Some("NaN")
    } else if infinite {
        Some(if negative { "-Infinity" } else { "Infinity" })
    } else {
        None
    }
}

fn floating_text<T: FromStr>(text: &str, special: impl Fn(f64) -> T) -> Result<Option<T>, String> {
    if let Some(value) = read_special(text) {
        return Ok(Some(special(value)));
    }
    let trimmed = java_trim(text);
    if no_value(trimmed) {
        return Ok(None);
    }
    if !decimal_text(trimmed) {
        return Err(
            "text that is not a number: a decimal number, or NaN and the infinities as Java \
             writes them (\"NaN\", \"Infinity\", \"-Infinity\")"
                .to_owned(),
        );
    }
    trimmed
        .parse()
        .map(Some)
        .map_err(|_| "text that is not a number".to_owned())
}

impl NumberKind for f64 {
    fn serialize_java<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        match special_text(self.is_nan(), self.is_infinite(), self.is_sign_negative()) {
            Some(text) => serializer.serialize_str(text),
            None => serializer.serialize_f64(self),
        }
    }

    fn from_number(text: &str) -> Result<Self, String> {
        read_double(text)
    }

    /// Text past a double's range is an infinity, as Java's `Double.parseDouble` gives.
    fn from_text(text: &str) -> Result<Option<Self>, String> {
        floating_text(text, |value| value)
    }
}

impl NumberKind for f32 {
    fn serialize_java<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        match special_text(self.is_nan(), self.is_infinite(), self.is_sign_negative()) {
            Some(text) => serializer.serialize_str(text),
            None => serializer.serialize_f32(self),
        }
    }

    /// Java's `(float)` of the double: rounded twice, as Jackson does, and past `f32::MAX`
    /// infinity.
    fn from_number(text: &str) -> Result<Self, String> {
        read_double(text).map(|value| value as f32)
    }

    /// Rounded once, as Java's `Float.parseFloat`.
    fn from_text(text: &str) -> Result<Option<Self>, String> {
        floating_text(text, |value| value as f32)
    }
}

// ----------------------------------------------------------------------------------- Decimal

/// A number's text as a `Decimal`; zero has no sign, as Java's `BigDecimal` has none.
///
/// A number a `Decimal` can't hold exactly, past its 28 digits, is refused. rust_decimal's own
/// `from_str` (and so its own serde) would round it without a word:
/// `0.12345678901234567890123456789` would become `0.1234567890123456789012345679`. Zeros at the
/// end of the decimals, past the 28th place, are dropped: that changes no number.
fn read_decimal(text: &str) -> Result<Decimal, String> {
    const CANT_HOLD: &str = "a number a Decimal can't hold: past 28 digits, or not a number";
    let mut value = Decimal::from_str(text)
        .or_else(|_| Decimal::from_scientific(text))
        .map_err(|_| CANT_HOLD.to_owned())?;
    let written = digits_of(text);
    if written.is_none() || written != digits_of(&value.to_string()) {
        return Err(CANT_HOLD.to_owned());
    }
    if value.is_zero() {
        value.set_sign_positive(true);
    }
    Ok(value)
}

/// A decimal number's text as its value: the sign, the digits without the zeros at either end,
/// and the power of ten of the last digit. `120.50`, `1.205E+2` and `+120.5` are all
/// `(false, "1205", -1)`; zero, with any sign, is `(false, "", 0)`. `None` for an exponent past
/// 64 bits.
fn digits_of(text: &str) -> Option<(bool, String, i64)> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let significant = digits.trim_start_matches('0');
    let core = significant.trim_end_matches('0');
    if core.is_empty() {
        return Some((false, String::new(), 0));
    }
    let zeros_after = i64::try_from(significant.len() - core.len()).ok()?;
    let decimals = i64::try_from(fraction.len()).ok()?;
    let power = exponent.checked_sub(decimals)?.checked_add(zeros_after)?;
    Some((negative, core.to_owned(), power))
}

impl NumberKind for Decimal {
    fn serialize_java<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        Serialize::serialize(&self, serializer)
    }

    fn from_number(text: &str) -> Result<Self, String> {
        read_decimal(text)
    }

    fn from_text(text: &str) -> Result<Option<Self>, String> {
        let trimmed = java_trim(text);
        if no_value(trimmed) {
            return Ok(None);
        }
        if !decimal_text(trimmed) {
            return Err("text that is not a decimal number".to_owned());
        }
        read_decimal(trimmed).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Counts {
        #[serde(with = "super")]
        count: i64,
        #[serde(with = "super")]
        small: u8,
        #[serde(with = "super", default)]
        maybe: Option<i32>,
        #[serde(with = "super", default)]
        amount: Option<Decimal>,
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Floats {
        #[serde(with = "super")]
        double: f64,
        #[serde(with = "super")]
        single: f32,
        #[serde(with = "super", default)]
        maybe: Option<f64>,
    }

    fn floats(json: &str) -> Result<Floats, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    #[test]
    fn nan_and_the_infinities_are_java_s_text() {
        let written = crate::json::to_string(&Floats {
            double: f64::NAN,
            single: f32::INFINITY,
            maybe: Some(f64::NEG_INFINITY),
        })
        .unwrap();
        assert_eq!(
            written,
            r#"{"double":"NaN","single":"Infinity","maybe":"-Infinity"}"#
        );
        // Every NaN is NaN, whatever its sign.
        let negative_nan = f64::from_bits(0xfff8_0000_0000_0000);
        assert!(negative_nan.is_nan() && negative_nan.is_sign_negative());
        let written = crate::json::to_string(&Floats {
            double: negative_nan,
            single: -f32::NAN,
            maybe: None,
        })
        .unwrap();
        assert_eq!(written, r#"{"double":"NaN","single":"NaN","maybe":null}"#);
        // A finite value is Java's number, as without the module.
        let written = crate::json::to_string(&Floats {
            double: 0.1,
            single: -0.0,
            maybe: Some(1e20),
        })
        .unwrap();
        assert_eq!(written, r#"{"double":0.1,"single":-0.0,"maybe":1.0E20}"#);
    }

    #[test]
    fn the_texts_java_reads_read_back() {
        for (text, want) in [
            ("NaN", f64::NAN),
            ("Infinity", f64::INFINITY),
            ("+Infinity", f64::INFINITY),
            ("INF", f64::INFINITY),
            ("+INF", f64::INFINITY),
            ("-Infinity", f64::NEG_INFINITY),
            ("-INF", f64::NEG_INFINITY),
        ] {
            let read = floats(&format!(
                r#"{{"double":"{text}","single":"{text}","maybe":"{text}"}}"#
            ))
            .unwrap();
            for (got, kind) in [
                (read.double, "double"),
                (f64::from(read.single), "single"),
                (read.maybe.unwrap(), "maybe"),
            ] {
                if want.is_nan() {
                    assert!(got.is_nan(), "{text} {kind}");
                } else {
                    assert_eq!(got, want, "{text} {kind}");
                }
            }
        }
    }

    #[test]
    fn other_text_is_refused_without_quoting_it() {
        for text in [
            "nan", "inf", "Inf", "-NaN", " NaN", "NaN ", "1_0", "5d", "hunter2",
        ] {
            let refused = floats(&format!(r#"{{"double":"{text}","single":1}}"#)).unwrap_err();
            assert!(
                refused.starts_with("text that is not a number"),
                "{text}: {refused}"
            );
            assert!(!refused.contains(&format!("\"{text}\"")), "{refused}");
        }
        // A number as text reads as Jackson reads it; empty text is no value.
        let read = floats(r#"{"double":" 1.5 ","single":"1e400","maybe":""}"#).unwrap();
        assert_eq!(
            (read.double, read.single, read.maybe),
            (1.5, f32::INFINITY, None)
        );
        let refused = floats(r#"{"double":"","single":1}"#).unwrap_err();
        assert!(
            refused.starts_with("null or empty text where a number"),
            "{refused}"
        );
    }

    #[test]
    fn numbers_read_as_without_the_module() {
        let read = floats(r#"{"double":-0.0,"single":3.5E38,"maybe":null}"#).unwrap();
        assert!(read.double == 0.0 && read.double.is_sign_negative());
        assert_eq!(read.single, f32::INFINITY);
        assert_eq!(read.maybe, None);
        let read = floats(r#"{"double":123456789012345678901234567890,"single":1E-46}"#).unwrap();
        assert_eq!(read.double, 1.2345678901234568e29);
        assert_eq!(read.single, 0.0);
        assert_eq!(read.maybe, None);
        let too_large = floats(r#"{"double":1e400,"single":1}"#).unwrap_err();
        assert!(
            too_large.starts_with("a number too large for a double"),
            "{too_large}"
        );
        let null = floats(r#"{"double":null,"single":1}"#).unwrap_err();
        assert!(
            null.starts_with("null or empty text where a number was expected"),
            "{null}"
        );
        // From serde's own numbers too, as a Value or another format hands them over.
        use serde::de::value::{F64Deserializer, I64Deserializer, U64Deserializer};
        type E = serde::de::value::Error;
        let double: Result<f64, E> = super::deserialize(F64Deserializer::<E>::new(1.5));
        assert_eq!(double.unwrap(), 1.5);
        let single: Result<f32, E> = super::deserialize(I64Deserializer::<E>::new(-2));
        assert_eq!(single.unwrap(), -2.0);
        let maybe: Result<Option<f64>, E> = super::deserialize(U64Deserializer::<E>::new(3));
        assert_eq!(maybe.unwrap(), Some(3.0));
        let value: serde_json::Value = serde_json::from_str("0.1").unwrap();
        let from_value: f64 = super::deserialize(value).unwrap();
        assert_eq!(from_value, 0.1);
    }

    #[test]
    fn whole_numbers_read_text_and_cut_fractions_as_jackson() {
        let read = |json: &str| serde_json::from_str::<Counts>(json).map_err(|e| e.to_string());
        let counts = read(r#"{"count":" -007 ","small":"\u0665","maybe":5.99,"amount":"1e3"}"#);
        assert!(counts.is_err(), "a u8 reads 0-9 only, as a BigInteger");
        let counts =
            read(r#"{"count":"\u0665","small":255.5,"maybe":-5.5,"amount":" .5 "}"#).unwrap();
        assert_eq!(
            counts,
            Counts {
                count: 5,
                small: 255,
                maybe: Some(-5),
                amount: Some(Decimal::new(5, 1)),
            }
        );
        let counts = read(r#"{"count":1e3,"small":"0","maybe":"","amount":"null"}"#).unwrap();
        assert_eq!(
            (counts.count, counts.maybe, counts.amount),
            (1000, None, None)
        );
    }

    #[test]
    fn a_refusal_never_repeats_the_value() {
        for (json, said) in [
            (
                r#"{"count":"hunter2","small":1}"#,
                "text that is not a whole number",
            ),
            (r#"{"count":1,"small":256}"#, "a number outside what a u8"),
            (
                r#"{"count":true,"small":1}"#,
                "true or false where a number",
            ),
            (
                r#"{"count":"","small":1}"#,
                "null or empty text where a number",
            ),
            (
                r#"{"count":1,"small":1,"amount":"hunter2"}"#,
                "text that is not a decimal number",
            ),
        ] {
            let error = serde_json::from_str::<Counts>(json)
                .unwrap_err()
                .to_string();
            assert!(error.starts_with(said), "{json}: {error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
        let error = serde_json::from_str::<Floats>(r#"{"double":"hunter2","single":1}"#)
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("text that is not a number"), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
    }

    #[test]
    fn numbers_cut_at_every_edge() {
        let cut_to = |text: &str| cut(text).map(|(whole, fraction)| (whole.to::<i128>(), fraction));
        assert_eq!(cut_to("5.99"), Some((Some(5), true)));
        assert_eq!(cut_to("-0.5"), Some((Some(0), true)));
        assert_eq!(cut_to("1e3"), Some((Some(1000), false)));
        assert_eq!(cut_to("1.5E+3"), Some((Some(1500), false)));
        assert_eq!(cut_to("1e-400"), Some((Some(0), true)));
        assert_eq!(cut_to("1e400"), Some((None, false)));
        assert_eq!(cut_to("0e400"), Some((Some(0), false)));
        assert_eq!(cut_to("12.50e1"), Some((Some(125), false)));
    }

    #[test]
    fn decimal_text_is_java_s_grammar() {
        for good in [
            "5", "+5", "-5", ".5", "5.", "5.5", "1e3", "1E+3", "1.0e-3", "007",
        ] {
            assert!(decimal_text(good), "{good}");
        }
        for bad in [
            "", ".", "+", "e3", "1e", "1_0", "5d", "0x10", "1,5", "5 5", "--5", "\u{665}",
        ] {
            assert!(!decimal_text(bad), "{bad}");
        }
    }
}
