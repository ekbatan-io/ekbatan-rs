//! serde `with` modules for the values serde writes otherwise than Java's Jackson: bytes, local
//! date-times, local times, date-times with an offset, durations, and floating-point numbers
//! (NaN and the infinities). `#[model_event]` and
//! `#[action_params]` put them on such fields themselves (and on their `Option`s); a struct
//! nested in an event or params keeps its own serde rules, so its fields take them by hand:
//!
//! ```
//! use chrono::NaiveDateTime;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize)]
//! #[serde(rename_all = "camelCase")]
//! struct Receipt {
//!     #[serde(with = "ekbatan::json::local_date_time")]
//!     printed_at: NaiveDateTime,
//!     #[serde(with = "ekbatan::json::bytes", default)]
//!     signature: Option<Vec<u8>>,
//! }
//! ```
//!
//! Each reads back what it writes, and also what serde writes by default (an array of numbers
//! for bytes, `.600` and `+00:00` for times), so rows written before these modules still read.
//! `duration` reads what Java's Jackson reads for a `Duration`, and nothing else; `float` reads a
//! number and the texts Jackson reads as NaN and the infinities.

use std::fmt;
use std::time::Duration as StdDuration;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Unexpected, Visitor};
use serde::{Deserialize, Serializer};

/// A value one of these modules writes, or an `Option` of one: what lets each module take both.
#[doc(hidden)]
pub trait JavaField<K>: Sized {
    fn value(&self) -> Option<&K>;
    /// `None` when the field can't be null.
    fn from_value(value: Option<K>) -> Option<Self>;
}

macro_rules! java_field {
    ($($kind:ty),*) => {$(
        impl JavaField<$kind> for $kind {
            fn value(&self) -> Option<&$kind> {
                Some(self)
            }

            fn from_value(value: Option<$kind>) -> Option<Self> {
                value
            }
        }

        impl JavaField<$kind> for Option<$kind> {
            fn value(&self) -> Option<&$kind> {
                self.as_ref()
            }

            fn from_value(value: Option<$kind>) -> Option<Self> {
                Some(value)
            }
        }
    )*};
}

java_field!(Vec<u8>, NaiveDateTime, NaiveTime, DateTime<FixedOffset>);

fn null_refused<E: de::Error>(what: &str) -> E {
    E::custom(format!("null where {what} was expected"))
}

/// Text read with `parse`, or null.
fn read_text<'de, D: Deserializer<'de>, K>(
    deserializer: D,
    what: &'static str,
    parse: fn(&str) -> Option<K>,
) -> Result<Option<K>, D::Error> {
    match Option::<String>::deserialize(deserializer)? {
        None => Ok(None),
        Some(text) => parse(&text)
            .map(Some)
            .ok_or_else(|| de::Error::custom(format!("not {what}: {text:?}"))),
    }
}

/// `bytes` as Java's Jackson writes a `byte[]`: base64 (the standard alphabet, padded), read back
/// from base64 or from serde's own array of numbers.
pub mod bytes {
    use super::*;

    pub fn serialize<T: JavaField<Vec<u8>>, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.value() {
            Some(bytes) => serializer.serialize_str(&super::base64_encode(bytes)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: JavaField<Vec<u8>>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let bytes = deserializer.deserialize_any(BytesVisitor)?;
        T::from_value(bytes).ok_or_else(|| null_refused("bytes"))
    }

    struct BytesVisitor;

    impl<'de> Visitor<'de> for BytesVisitor {
        type Value = Option<Vec<u8>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("base64 text, an array of bytes, or null")
        }

        fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
            super::base64_decode(text)
                .map(Some)
                .ok_or_else(|| E::custom(format!("not base64: {text:?}")))
        }

        fn visit_bytes<E: de::Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
            Ok(Some(bytes.to_vec()))
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(byte) = seq.next_element::<u8>()? {
                bytes.push(byte);
            }
            Ok(Some(bytes))
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(BytesVisitor)
        }
    }
}

/// A `NaiveDateTime` as Java's Jackson writes a `LocalDateTime` (`ISO_LOCAL_DATE_TIME`):
/// `2025-01-01T10:00:00`, `2025-01-01T10:00:00.6`, the fraction with no trailing zeros.
pub mod local_date_time {
    use super::*;

    pub fn serialize<T: JavaField<NaiveDateTime>, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.value() {
            Some(at) => serializer.serialize_str(&super::write_local_date_time(at)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: JavaField<NaiveDateTime>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let at = read_text(
            deserializer,
            "a local date-time",
            super::read_local_date_time,
        )?;
        T::from_value(at).ok_or_else(|| null_refused("a local date-time"))
    }
}

/// A `NaiveTime` as Java's Jackson writes a `LocalTime` (`ISO_LOCAL_TIME`): `10:15:30`,
/// `10:15:30.6`.
pub mod local_time {
    use super::*;

    pub fn serialize<T: JavaField<NaiveTime>, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.value() {
            Some(time) => serializer.serialize_str(&super::write_local_time(time)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: JavaField<NaiveTime>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let time = read_text(deserializer, "a local time", super::read_local_time)?;
        T::from_value(time).ok_or_else(|| null_refused("a local time"))
    }
}

/// A `DateTime<FixedOffset>` as Java's Jackson writes an `OffsetDateTime`
/// (`ISO_OFFSET_DATE_TIME`): `2025-01-01T10:00:00.6+02:00`, `Z` for offset zero, the offset's
/// seconds when it has some (`-02:59:45`).
pub mod offset_date_time {
    use super::*;

    pub fn serialize<T: JavaField<DateTime<FixedOffset>>, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.value() {
            Some(at) => serializer.serialize_str(&super::write_offset_date_time(at)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: JavaField<DateTime<FixedOffset>>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let at = read_text(
            deserializer,
            "a date-time with an offset",
            super::read_offset_date_time,
        )?;
        T::from_value(at).ok_or_else(|| null_refused("a date-time with an offset"))
    }
}

/// A duration as Java's Jackson writes a `java.time.Duration`, its `toString()`: `PT0S`, `PT1.5S`,
/// `PT-0.5S`, `PT26H3M4.000005S`, `PT8760H` (no days: hours, minutes and seconds only, the
/// fraction with no trailing zeros, each part with the value's sign). For chrono's `TimeDelta`
/// (`chrono::Duration`) and `std::time::Duration`, and their `Option`s.
///
/// It reads what Jackson reads for a `Duration`, and refuses what Jackson refuses:
///
/// - the text in every form Java's `Duration.parse` takes: days (`P1DT2H`), a sign before the
///   whole (`-PT1S`) or on any part (`PT1H-30M`), lowercase (`pt1.5s`), `,` for `.`, at most nine
///   digits of fraction, spaces, tabs and line breaks around it (not other Unicode spaces);
/// - a JSON number, as seconds (`1.5`), a fraction past nine digits cut off;
/// - empty text, as null.
///
/// A value the field's type can't hold is refused: a negative one for `std::time::Duration`, and
/// one past about 292 million years either way for `TimeDelta`, where Java's `Duration` holds
/// about 292 billion. Writing a `std::time::Duration` past Java's 2^63 seconds fails: Java could
/// not read it.
pub mod duration {
    use super::*;

    pub fn serialize<T: DurationField, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.parts() {
            Some((seconds, nanos)) => {
                let nanos_total = seconds * super::NANOS + i128::from(nanos);
                if !crate::distributed_jobs::JAVA_DURATION_NANOS.contains(&nanos_total) {
                    return Err(serde::ser::Error::custom(super::PAST_JAVA));
                }
                serializer
                    .serialize_str(&crate::distributed_jobs::java_duration_text(seconds, nanos))
            }
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: DurationField, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let nanos = deserializer.deserialize_any(DurationVisitor)?;
        T::from_nanos(nanos).map_err(de::Error::custom)
    }

    struct DurationVisitor;

    impl<'de> Visitor<'de> for DurationVisitor {
        /// The whole duration in nanoseconds; `None` for null.
        type Value = Option<i128>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a duration: ISO-8601 text such as PT1.5S, a number of seconds, or null")
        }

        fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
            super::read_duration(text).map_err(E::custom)
        }

        fn visit_i64<E: de::Error>(self, seconds: i64) -> Result<Self::Value, E> {
            Ok(Some(i128::from(seconds) * super::NANOS))
        }

        fn visit_u64<E: de::Error>(self, seconds: u64) -> Result<Self::Value, E> {
            super::within_java(i128::from(seconds) * super::NANOS)
                .map(Some)
                .map_err(E::custom)
        }

        fn visit_f64<E: de::Error>(self, seconds: f64) -> Result<Self::Value, E> {
            // Its shortest text, the digits it was written with.
            super::read_seconds(&seconds.to_string())
                .map(Some)
                .map_err(E::custom)
        }

        /// serde_json's number with `arbitrary_precision`: its text, under a key of its own.
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            match map.next_key::<String>()? {
                Some(key) if key == super::JSON_NUMBER => {
                    let text: String = map.next_value()?;
                    super::read_seconds(&text)
                        .map(Some)
                        .map_err(de::Error::custom)
                }
                _ => Err(de::Error::invalid_type(Unexpected::Map, &self)),
            }
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(DurationVisitor)
        }
    }
}

/// The key serde_json keeps a number's text under, with `arbitrary_precision`.
const JSON_NUMBER: &str = "$serde_json::private::Number";

const NANOS: i128 = 1_000_000_000;

const NOT_A_DURATION: &str = "not a duration Java's Duration.parse reads: ISO-8601 text such as \
                              PT1.5S or P1DT2H, within what Java's Duration holds, was expected";
const TOO_LONG: &str = "a duration too long to read";
const PAST_JAVA: &str = "a duration past what Java's Duration holds (2^63 seconds either way)";
const PAST_TIME_DELTA: &str =
    "a duration past what chrono's TimeDelta holds (i64::MAX milliseconds either way)";
const NEGATIVE: &str = "a negative duration, which std::time::Duration can't hold: a field that \
                        can be negative takes chrono's TimeDelta";

/// A duration field `duration` takes: chrono's `TimeDelta` or `std::time::Duration`, or an
/// `Option` of one.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a duration Ekbatan writes as Java's `Duration` text",
    note = "`ekbatan::json::duration` takes chrono's `TimeDelta` (`chrono::Duration`) and \
            `std::time::Duration`, and their `Option`s; `#[model_event]` and `#[action_params]` \
            put it on every field whose type is named `Duration` or `TimeDelta`: give this field a \
            `#[serde(with = \"...\")]` of your own"
)]
pub trait DurationField: Sized {
    /// Java's `(seconds, nanos)`: the seconds rounded down, the nanoseconds `0..1_000_000_000`;
    /// `None` for `None`.
    fn parts(&self) -> Option<(i128, u32)>;
    /// From the whole duration in nanoseconds; `None` is null.
    fn from_nanos(nanos: Option<i128>) -> Result<Self, &'static str>;
}

fn time_delta_parts(value: &TimeDelta) -> (i128, u32) {
    let nanos = i128::from(value.num_seconds()) * NANOS + i128::from(value.subsec_nanos());
    (nanos.div_euclid(NANOS), nanos.rem_euclid(NANOS) as u32)
}

fn time_delta_from(nanos: i128) -> Result<TimeDelta, &'static str> {
    let seconds = i64::try_from(nanos.div_euclid(NANOS)).map_err(|_| PAST_TIME_DELTA)?;
    TimeDelta::new(seconds, nanos.rem_euclid(NANOS) as u32).ok_or(PAST_TIME_DELTA)
}

fn std_duration_parts(value: &StdDuration) -> (i128, u32) {
    (i128::from(value.as_secs()), value.subsec_nanos())
}

fn std_duration_from(nanos: i128) -> Result<StdDuration, &'static str> {
    if nanos < 0 {
        return Err(NEGATIVE);
    }
    // Within Java's range, as every duration read is.
    Ok(StdDuration::new(
        (nanos / NANOS) as u64,
        (nanos % NANOS) as u32,
    ))
}

macro_rules! duration_field {
    ($kind:ty, $parts:ident, $from:ident) => {
        impl DurationField for $kind {
            fn parts(&self) -> Option<(i128, u32)> {
                Some($parts(self))
            }

            fn from_nanos(nanos: Option<i128>) -> Result<Self, &'static str> {
                $from(nanos.ok_or("null or empty text where a duration was expected")?)
            }
        }

        impl DurationField for Option<$kind> {
            fn parts(&self) -> Option<(i128, u32)> {
                self.as_ref().map($parts)
            }

            fn from_nanos(nanos: Option<i128>) -> Result<Self, &'static str> {
                nanos.map($from).transpose()
            }
        }
    };
}

duration_field!(TimeDelta, time_delta_parts, time_delta_from);
duration_field!(StdDuration, std_duration_parts, std_duration_from);

/// Jackson's read of a duration's text: trimmed as Java's `String.trim()` trims (characters up to
/// a space), empty as null, else Java's `Duration.parse` (the port the duration settings read
/// with). The whole duration in nanoseconds.
fn read_duration(text: &str) -> Result<Option<i128>, &'static str> {
    let text = text.trim_matches(|c: char| c <= ' ');
    if text.is_empty() {
        return Ok(None);
    }
    crate::distributed_jobs::java_duration_parse(text)
        .map(Some)
        .ok_or(NOT_A_DURATION)
}

/// A JSON number as seconds, as Jackson reads one into a `Duration`: exactly, the fraction past
/// nine digits cut off (toward zero), within what Java's `Duration` holds. The whole duration in
/// nanoseconds.
fn read_seconds(text: &str) -> Result<i128, &'static str> {
    within_java(exact_seconds(text)?)
}

/// `nanos` if Java's `Duration` holds it.
fn within_java(nanos: i128) -> Result<i128, &'static str> {
    if crate::distributed_jobs::JAVA_DURATION_NANOS.contains(&nanos) {
        Ok(nanos)
    } else {
        Err(PAST_JAVA)
    }
}

/// A JSON number as seconds, exactly, in nanoseconds, the fraction past nine digits cut off.
fn exact_seconds(text: &str) -> Result<i128, &'static str> {
    const NOT_A_NUMBER: &str = "not a number of seconds";
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, "0"),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).collect();
    if whole.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(NOT_A_NUMBER);
    }
    let exponent = exponent.strip_prefix('+').unwrap_or(exponent);
    let exponent: i64 = match exponent.parse() {
        Ok(e) => e,
        // Past i64: zero or too long, by its sign.
        Err(_)
            if exponent
                .bytes()
                .skip(usize::from(exponent.starts_with('-')))
                .all(|c| c.is_ascii_digit()) =>
        {
            if exponent.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }
        Err(_) => return Err(NOT_A_NUMBER),
    };
    let digits: Vec<u8> = digits.into_iter().skip_while(|d| *d == b'0').collect();
    if digits.is_empty() {
        return Ok(0);
    }
    // The value is `digits` × 10^`shift` nanoseconds.
    let shift = exponent
        .saturating_sub(fraction.len() as i64)
        .saturating_add(9);
    let kept = if shift >= 0 {
        digits.len()
    } else {
        digits
            .len()
            .saturating_sub(usize::try_from(-shift).unwrap_or(usize::MAX))
    };
    let mut nanos = digits[..kept]
        .iter()
        .try_fold(0i128, |n, d| {
            n.checked_mul(10)?.checked_add(i128::from(d - b'0'))
        })
        .ok_or(TOO_LONG)?;
    if shift > 0 {
        if shift > 38 {
            return Err(TOO_LONG);
        }
        nanos = nanos
            .checked_mul(10i128.pow(shift as u32))
            .ok_or(TOO_LONG)?;
    }
    Ok(if negative { -nanos } else { nanos })
}

/// An `f64` or `f32` as Java's Jackson writes a `double` or `float`: a number, and NaN and the
/// infinities, which JSON has no number for, as the text `"NaN"`, `"Infinity"` and `"-Infinity"`
/// (serde would write `null`, and the value would be lost). For `f64` and `f32`, and their
/// `Option`s.
///
/// It reads a number, `null` into an `Option`, and the texts Java reads as NaN and the
/// infinities: `"NaN"`, `"Infinity"`, `"-Infinity"`, `"+Infinity"`, `"INF"`, `"-INF"` and
/// `"+INF"`, as written (no other case, no spaces around). Any other text is refused, as serde
/// refuses it: Java's Jackson also reads a number written as text (`"1.5"`), and empty text as
/// null; this port doesn't, for any number. A number too large for an `f64` (`1e400`) is refused,
/// as Java refuses it; an `f32` takes the `f64` rounded, so `3.5e38` is infinity, as in Java.
pub mod float {
    use super::*;

    pub fn serialize<T: FloatField, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value.value() {
            None => serializer.serialize_none(),
            Some(value) => match value.special() {
                Some(text) => serializer.serialize_str(text),
                None => value.serialize_finite(serializer),
            },
        }
    }

    pub fn deserialize<'de, T: FloatField, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let value = deserializer.deserialize_any(FloatVisitor)?;
        T::from_f64(value).map_err(de::Error::custom)
    }

    struct FloatVisitor;

    impl<'de> Visitor<'de> for FloatVisitor {
        /// The number as an `f64`; `None` for null.
        type Value = Option<f64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a number, \"NaN\", \"Infinity\" or \"-Infinity\"")
        }

        fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
            super::read_special(text).map(Some).ok_or_else(|| {
                E::custom(
                    "text where a number was expected: only NaN and the infinities are written \
                     as text (\"NaN\", \"Infinity\", \"-Infinity\")",
                )
            })
        }

        fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
            Ok(Some(value))
        }

        fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
            Ok(Some(value as f64))
        }

        fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
            Ok(Some(value as f64))
        }

        fn visit_i128<E: de::Error>(self, value: i128) -> Result<Self::Value, E> {
            Ok(Some(value as f64))
        }

        fn visit_u128<E: de::Error>(self, value: u128) -> Result<Self::Value, E> {
            Ok(Some(value as f64))
        }

        /// serde_json's number with `arbitrary_precision`: its text, under a key of its own.
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            match map.next_key::<String>()? {
                Some(key) if key == super::JSON_NUMBER => {
                    let text: String = map.next_value()?;
                    super::read_number(&text)
                        .map(Some)
                        .map_err(de::Error::custom)
                }
                _ => Err(de::Error::invalid_type(Unexpected::Map, &self)),
            }
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(FloatVisitor)
        }
    }
}

/// A floating-point field `float` takes: `f64` or `f32`, or an `Option` of one.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a number Ekbatan writes as Java's `double` or `float`",
    note = "`ekbatan::json::float` takes `f64` and `f32`, and their `Option`s"
)]
pub trait FloatField: Sized {
    type Kind: FloatKind;
    fn value(&self) -> Option<Self::Kind>;
    /// From the number read; `None` is null.
    fn from_f64(value: Option<f64>) -> Result<Self, &'static str>;
}

/// `f64` or `f32`.
#[doc(hidden)]
pub trait FloatKind: Copy {
    /// Java's text for NaN and the infinities; `None` for a finite value.
    fn special(self) -> Option<&'static str>;
    fn serialize_finite<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error>;
    fn from_f64(value: f64) -> Self;
}

impl FloatKind for f64 {
    fn special(self) -> Option<&'static str> {
        special_text(self.is_nan(), self.is_infinite(), self.is_sign_negative())
    }

    fn serialize_finite<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self)
    }

    fn from_f64(value: f64) -> Self {
        value
    }
}

impl FloatKind for f32 {
    fn special(self) -> Option<&'static str> {
        special_text(self.is_nan(), self.is_infinite(), self.is_sign_negative())
    }

    fn serialize_finite<S: Serializer>(self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self)
    }

    /// Java's `(float)` of the double: rounded, past `f32::MAX` infinity.
    fn from_f64(value: f64) -> Self {
        value as f32
    }
}

macro_rules! float_field {
    ($($kind:ty),*) => {$(
        impl FloatField for $kind {
            type Kind = $kind;

            fn value(&self) -> Option<$kind> {
                Some(*self)
            }

            fn from_f64(value: Option<f64>) -> Result<Self, &'static str> {
                value
                    .map(<$kind as FloatKind>::from_f64)
                    .ok_or("null where a number was expected")
            }
        }

        impl FloatField for Option<$kind> {
            type Kind = $kind;

            fn value(&self) -> Option<$kind> {
                *self
            }

            fn from_f64(value: Option<f64>) -> Result<Self, &'static str> {
                Ok(value.map(<$kind as FloatKind>::from_f64))
            }
        }
    )*};
}

float_field!(f64, f32);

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
fn read_number(text: &str) -> Result<f64, &'static str> {
    let value: f64 = text.parse().map_err(|_| "not a number")?;
    if value.is_infinite() {
        return Err("a number too large for a double");
    }
    Ok(value)
}

/// `.6`, `.123456`: Java's fraction of a second, no trailing zeros; empty for none.
fn fraction(nanos: u32) -> String {
    if nanos == 0 {
        return String::new();
    }
    let digits = format!("{nanos:09}");
    format!(".{}", digits.trim_end_matches('0'))
}

fn write_local_time(time: &NaiveTime) -> String {
    format!(
        "{:02}:{:02}:{:02}{}",
        time.hour(),
        time.minute(),
        time.second(),
        fraction(time.nanosecond() % 1_000_000_000)
    )
}

fn write_local_date(day: &NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

fn write_local_date_time(at: &NaiveDateTime) -> String {
    format!(
        "{}T{}",
        write_local_date(&at.date()),
        write_local_time(&at.time())
    )
}

/// Java's `ZoneOffset.getId()`: `Z`, `+02:00`, `-02:59:45`.
fn offset_id(offset: &FixedOffset) -> String {
    let total = offset.local_minus_utc();
    if total == 0 {
        return "Z".to_owned();
    }
    let sign = if total < 0 { '-' } else { '+' };
    let total = total.unsigned_abs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if seconds == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

fn write_offset_date_time(at: &DateTime<FixedOffset>) -> String {
    format!(
        "{}{}",
        write_local_date_time(&at.naive_local()),
        offset_id(at.offset())
    )
}

fn read_local_time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M:%S%.f")
        .or_else(|_| NaiveTime::parse_from_str(text, "%H:%M"))
        .ok()
}

fn read_local_date_time(text: &str) -> Option<NaiveDateTime> {
    let (day, time) = text.split_once('T')?;
    Some(
        NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .ok()?
            .and_time(read_local_time(time)?),
    )
}

fn read_offset_date_time(text: &str) -> Option<DateTime<FixedOffset>> {
    let (local, offset) = if let Some(local) = text.strip_suffix('Z') {
        (local, 0)
    } else {
        let at = text
            .rfind(['+', '-'])
            .filter(|at| *at > text.find('T').unwrap_or(0))?;
        let (local, offset) = text.split_at(at);
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let mut parts = offset[1..].split(':');
        let hours: i32 = parts.next()?.parse().ok()?;
        let minutes: i32 = parts.next().map_or(Some(0), |m| m.parse().ok())?;
        let seconds: i32 = parts.next().map_or(Some(0), |s| s.parse().ok())?;
        if parts.next().is_some() {
            return None;
        }
        (local, sign * (hours * 3600 + minutes * 60 + seconds))
    };
    read_local_date_time(local)?
        .and_local_timezone(FixedOffset::east_opt(offset)?)
        .single()
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 with the standard alphabet and `=` padding: Jackson's default for `byte[]`.
fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(BASE64[(n >> shift & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Base64 with the standard alphabet, its padding optional, as Jackson reads it; `None` for
/// anything else.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let value = BASE64.iter().position(|b| *b == c)? as u32;
        buffer = buffer << 6 | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    // A last group of one character can't hold a byte.
    (text.len() % 4 != 1).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_every_length() {
        for len in 0..40 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let text = base64_encode(&bytes);
            assert_eq!(text.len() % 4, 0, "{text}");
            assert_eq!(base64_decode(&text), Some(bytes.clone()), "{text}");
            assert_eq!(
                base64_decode(text.trim_end_matches('=')),
                Some(bytes),
                "{text}"
            );
        }
        assert_eq!(base64_encode(&[1, 2, 0xff]), "AQL/");
        assert_eq!(base64_encode(&[1, 2, 0xff, 0x3e]), "AQL/Pg==");
        assert_eq!(base64_decode("A"), None);
        assert_eq!(base64_decode("AQ-_"), None);
    }

    #[test]
    fn offsets_read_back_in_every_form() {
        for (text, offset) in [
            ("2025-01-01T10:00:00Z", 0),
            ("2025-01-01T10:00:00+00:00", 0),
            ("2025-01-01T10:00:00.6+02:00", 7200),
            ("2025-01-01T10:00:00.600-03:30", -12600),
            ("0514-06-02T22:25:53-02:59:45", -10785),
        ] {
            let at = read_offset_date_time(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(at.offset().local_minus_utc(), offset, "{text}");
        }
        assert_eq!(read_offset_date_time("2025-01-01T10:00:00"), None);
    }

    #[derive(serde::Deserialize, Debug)]
    struct Wait {
        #[serde(with = "duration")]
        #[allow(dead_code)]
        value: StdDuration,
    }

    #[test]
    fn a_refused_duration_says_why_without_quoting_the_text() {
        let refused = |json: &str| serde_json::from_str::<Wait>(json).unwrap_err().to_string();
        let negative = refused(r#"{"value":"PT-1.5S"}"#);
        assert!(negative.contains("a negative duration, which std::time::Duration can't hold"));
        let garbage = refused(r#"{"value":"hunter2"}"#);
        assert!(
            garbage.starts_with("not a duration Java's Duration.parse reads"),
            "{garbage}"
        );
        assert!(!garbage.contains("hunter2"), "{garbage}");
        let null = refused(r#"{"value":null}"#);
        assert!(
            null.starts_with("null or empty text where a duration was expected"),
            "{null}"
        );
        let empty = refused(r#"{"value":""}"#);
        assert!(
            empty.starts_with("null or empty text where a duration was expected"),
            "{empty}"
        );
    }

    #[test]
    fn a_std_duration_past_java_s_is_not_written() {
        #[derive(serde::Serialize)]
        struct Forever {
            #[serde(with = "duration")]
            value: StdDuration,
        }
        let refused = serde_json::to_string(&Forever {
            value: StdDuration::MAX,
        })
        .unwrap_err();
        assert!(refused.to_string().starts_with(PAST_JAVA), "{refused}");
        let longest = StdDuration::new(i64::MAX as u64, 999_999_999);
        assert_eq!(
            serde_json::to_string(&Forever { value: longest }).unwrap(),
            r#"{"value":"PT2562047788015215H30M7.999999999S"}"#
        );
    }

    #[test]
    fn a_duration_reads_from_every_deserializer_s_numbers() {
        use serde::de::value::{F64Deserializer, I64Deserializer, U64Deserializer};
        type E = serde::de::value::Error;
        let read = |d: Result<TimeDelta, E>| d.unwrap();
        assert_eq!(
            read(duration::deserialize(F64Deserializer::<E>::new(1.5))),
            TimeDelta::milliseconds(1500)
        );
        assert_eq!(
            read(duration::deserialize(F64Deserializer::<E>::new(1e-10))),
            TimeDelta::zero()
        );
        assert_eq!(
            read(duration::deserialize(I64Deserializer::<E>::new(-2))),
            TimeDelta::seconds(-2)
        );
        assert_eq!(
            read(duration::deserialize(U64Deserializer::<E>::new(3))),
            TimeDelta::seconds(3)
        );
        let past: Result<StdDuration, E> =
            duration::deserialize(U64Deserializer::<E>::new(1 << 63));
        assert!(past.unwrap_err().to_string().starts_with(PAST_JAVA));
        // serde_json's Value keeps a number's text, as its reader does.
        let value: serde_json::Value = serde_json::from_str("123456789.123456789").unwrap();
        let exact: TimeDelta = duration::deserialize(value).unwrap();
        assert_eq!(exact, TimeDelta::new(123_456_789, 123_456_789).unwrap());
    }

    #[test]
    fn seconds_read_exactly_and_cut_toward_zero() {
        for (text, nanos) in [
            ("0", 0),
            ("-0.0", 0),
            ("1.5", 1_500_000_000),
            ("-1.5", -1_500_000_000),
            ("1e3", 1_000_000_000_000),
            ("1E-9", 1),
            ("1e-10", 0),
            ("0.0000000015", 1),
            ("-0.0000000015", -1),
            ("123456789.123456789", 123_456_789_123_456_789),
            ("1e-99999999999999999999", 0),
        ] {
            assert_eq!(read_seconds(text), Ok(nanos), "{text}");
        }
        assert_eq!(exact_seconds("1e99999999999999999999"), Err(TOO_LONG));
        assert_eq!(exact_seconds("1e20"), Ok(10i128.pow(29)));
        assert_eq!(exact_seconds("1e30"), Err(TOO_LONG));
        // Java's Duration holds 2^63 seconds either way.
        assert_eq!(
            read_seconds("9223372036854775807"),
            Ok(i128::from(i64::MAX) * NANOS)
        );
        assert_eq!(
            read_seconds("-9223372036854775808"),
            Ok(i128::from(i64::MIN) * NANOS)
        );
        assert_eq!(read_seconds("9223372036854775808"), Err(PAST_JAVA));
        assert_eq!(read_seconds("1e20"), Err(PAST_JAVA));
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Floats {
        #[serde(with = "float")]
        double: f64,
        #[serde(with = "float")]
        single: f32,
        #[serde(with = "float", default)]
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
            "nan", "inf", "Inf", "-NaN", " NaN", "NaN ", "1.5", "", "hunter2",
        ] {
            let refused = floats(&format!(r#"{{"double":"{text}","single":1}}"#)).unwrap_err();
            assert!(
                refused.starts_with("text where a number was expected"),
                "{text}: {refused}"
            );
            if !text.trim().is_empty() {
                assert!(!refused.contains(&format!("\"{text}\"")), "{refused}");
            }
        }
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
            null.starts_with("null where a number was expected"),
            "{null}"
        );
        // From serde's own numbers too, as a Value or another format hands them over.
        use serde::de::value::{F64Deserializer, I64Deserializer, U64Deserializer};
        type E = serde::de::value::Error;
        let double: Result<f64, E> = float::deserialize(F64Deserializer::<E>::new(1.5));
        assert_eq!(double.unwrap(), 1.5);
        let single: Result<f32, E> = float::deserialize(I64Deserializer::<E>::new(-2));
        assert_eq!(single.unwrap(), -2.0);
        let maybe: Result<Option<f64>, E> = float::deserialize(U64Deserializer::<E>::new(3));
        assert_eq!(maybe.unwrap(), Some(3.0));
        let value: serde_json::Value = serde_json::from_str("0.1").unwrap();
        let from_value: f64 = float::deserialize(value).unwrap();
        assert_eq!(from_value, 0.1);
    }
}
