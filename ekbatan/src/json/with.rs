//! serde `with` modules for the values serde writes otherwise than Java's Jackson: bytes, local
//! date-times, local times and date-times with an offset. `#[model_event]` and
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

use std::fmt;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::de::{self, Deserializer, SeqAccess, Visitor};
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
}
