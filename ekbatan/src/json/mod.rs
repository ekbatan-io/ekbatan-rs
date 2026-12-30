//! Event payloads and action params as Java's Jackson writes them, so a Java service, a CDC
//! pipeline or a Python port reading the event log sees the same text.
//!
//! serde already writes fields in declaration order, strings with Jackson's escaping, and
//! `Instant` (`DateTime<Utc>`) as Java's `Instant.toString()`. Bytes, local date-times, local
//! times, date-times with an offset and durations take the `with` modules here ([`bytes`],
//! [`local_date_time`], [`local_time`], [`offset_date_time`], [`duration`]), which
//! `#[model_event]` and `#[action_params]` put on such fields themselves. Numbers differ too, so this writer changes
//! those:
//!
//! - a `Decimal` is a JSON number in Java's `BigDecimal.toString()` form: `10.50`, `0.00`, and
//!   `1E-7` once the exponent is below -6; never `-0`;
//! - an `f64` / `f32` is Java's `Double.toString()` / `Float.toString()`: `0.1`, `1.0`,
//!   `1.0E20`, `1.234E-5`; NaN and the infinities, which JSON has no number for, are the text
//!   `"NaN"`, `"Infinity"` and `"-Infinity"`, as Jackson writes them.
//!
//! Every number field, whole, floating or `Decimal`, takes the [`number`] module, which
//! `#[model_event]` and `#[action_params]` put on it themselves: it writes NaN and the infinities
//! as that text, and reads what Jackson reads into the matching Java type, text included
//! (`"5"`, `" 1.5 "`). A number past what those types hold, as Java's `BigInteger` and
//! `BigDecimal` hold it, takes a type of the app's choice (num-bigint's `BigInt`, bigdecimal's
//! `BigDecimal`) and the [`big_number`] module, which the macros put on those two by name.
//!
//! Proven against values Jackson wrote (`tests/fixtures`).

mod ids;
mod with;

pub mod big_number;
pub mod number;

#[doc(hidden)]
pub use number::{NumberField, NumberKind};
#[doc(hidden)]
pub use with::{DurationField, JavaField};
pub use with::{bytes, duration, local_date_time, local_time, offset_date_time};

use std::io;

use serde::Serialize;
use serde_json::ser::Formatter;

use crate::Error;

/// `value` as JSON text, numbers written as Java writes them.
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
    let mut out = Vec::with_capacity(128);
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, JavaFormatter);
    value.serialize(&mut serializer)?;
    Ok(String::from_utf8(out).expect("serde_json writes UTF-8"))
}

struct JavaFormatter;

impl Formatter for JavaFormatter {
    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(java_double(value).as_bytes())
    }

    fn write_f32<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        writer.write_all(java_float(value).as_bytes())
    }

    /// A number serde_json carries as text: here, a `Decimal`.
    fn write_number_str<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        value: &str,
    ) -> io::Result<()> {
        writer.write_all(java_big_decimal(value).as_bytes())
    }
}

/// Java's `Double.toString(value)` for a finite value.
pub fn java_double(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_owned();
    }
    let magnitude = value.abs();
    let digits = java_digits(
        format!("{value:e}"),
        |precision| format!("{value:.precision$e}"),
        |text| text.parse::<f64>() == Ok(value),
    );
    java_floating(&digits, (1e-3..1e7).contains(&magnitude))
}

/// Java's `Float.toString(value)` for a finite value.
pub fn java_float(value: f32) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_owned();
    }
    let magnitude = value.abs();
    let digits = java_digits(
        format!("{value:e}"),
        |precision| format!("{value:.precision$e}"),
        |text| text.parse::<f32>() == Ok(value),
    );
    java_floating(&digits, (1e-3..1e7).contains(&magnitude))
}

/// The digits Java (JDK 19 and later) picks, in `{:e}` form, from Rust's shortest. Both write the
/// fewest digits that read back as the value, but where more than one decimal of that length
/// does, Java takes the one nearest the value, the even one on a tie (`-172042.12` for the
/// float `-172042.125`, where Rust's shortest is `-172042.13`); and Java writes at least two
/// digits, so when one would do it takes the two-digit decimal nearest the value
/// (`Double.MIN_VALUE` is `4.9E-324`, Rust's shortest `5e-324`). `exact(p)` is the value rounded
/// to `p` digits after the first, half to even (`{:.p$e}`); `round_trips` says whether text
/// reads back as the value.
fn java_digits(
    shortest: String,
    exact: impl Fn(usize) -> String,
    round_trips: impl Fn(&str) -> bool,
) -> String {
    let (mantissa, _) = shortest.split_once('e').expect("{:e} has an exponent");
    let length = mantissa.bytes().filter(u8::is_ascii_digit).count();
    let nearest = exact(length.max(2) - 1);
    if !round_trips(&nearest) {
        return shortest;
    }
    if length > 1 {
        return nearest;
    }
    // Two digits where one would do: a trailing zero is dropped, so `2e-3` stays `0.002`.
    let (mantissa, exponent) = nearest.split_once('e').expect("{:e} has an exponent");
    let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
    format!("{mantissa}e{exponent}")
}

/// From Rust's shortest `{:e}` form (`-1.234e-5`): Java's plain form inside [10^-3, 10^7),
/// its `d.dddE±n` form outside it, always with a digit after the point.
fn java_floating(scientific: &str, plain: bool) -> String {
    let (sign, rest) = match scientific.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", scientific),
    };
    let (mantissa, exponent) = rest.split_once('e').expect("{:e} has an exponent");
    let exponent: i32 = exponent.parse().expect("an integer exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if !plain {
        let (first, others) = digits.split_at(1);
        let others = if others.is_empty() { "0" } else { others };
        return format!("{sign}{first}.{others}E{exponent}");
    }
    if exponent >= 0 {
        let point = exponent as usize + 1;
        let (integer, fraction) = if digits.len() > point {
            (digits[..point].to_owned(), digits[point..].to_owned())
        } else {
            (format!("{digits:0<point$}"), "0".to_owned())
        };
        format!("{sign}{integer}.{fraction}")
    } else {
        let zeros = "0".repeat((-exponent - 1) as usize);
        format!("{sign}0.{zeros}{digits}")
    }
}

/// Java's `BigDecimal.toString()` of a JSON number's text: a plain decimal (`-0.000000120`)
/// unchanged, except scientific notation once the adjusted exponent is below -6 (`-1.20E-7`),
/// and no minus sign on zero; one with an exponent (serde_json keeps it as `1.23e-7`), as Java
/// writes it: `1.23E-7`, `1.5E+3`, and plain where Java wouldn't use one (`1.5e-3` is
/// `0.0015`).
pub fn java_big_decimal(text: &str) -> String {
    if text.contains(['e', 'E']) {
        return java_exponent(text);
    }
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (integer, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let all: String = format!("{integer}{fraction}");
    let unscaled = all.trim_start_matches('0');
    let unscaled = if unscaled.is_empty() { "0" } else { unscaled };
    let is_zero = unscaled == "0";
    let sign = if negative && !is_zero { "-" } else { "" };
    let scale = fraction.len() as i64;
    let adjusted = unscaled.len() as i64 - 1 - scale;
    if adjusted >= -6 {
        return format!("{sign}{rest}");
    }
    let (first, others) = unscaled.split_at(1);
    if others.is_empty() {
        format!("{sign}{first}E{adjusted}")
    } else {
        format!("{sign}{first}.{others}E{adjusted}")
    }
}

/// [`java_big_decimal`] of a number with an exponent: its digits and scale, written as Java
/// writes them.
fn java_exponent(text: &str) -> String {
    let Some((mantissa, exponent)) = text.split_once(['e', 'E']) else {
        return text.to_owned();
    };
    let Ok(exponent) = exponent.parse::<i64>() else {
        return text.to_owned();
    };
    let (sign, unsigned) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = format!("{whole}{fraction}");
    let unscaled = match digits.trim_start_matches('0') {
        "" => "0",
        unscaled => unscaled,
    };
    let sign = if unscaled == "0" { "" } else { sign };
    let Some(scale) = i64::try_from(fraction.len())
        .ok()
        .and_then(|decimals| decimals.checked_sub(exponent))
    else {
        return text.to_owned();
    };
    let length = unscaled.len() as i64;
    let adjusted = length - 1 - scale;
    if scale >= 0 && adjusted >= -6 {
        // Plain, as Java writes it: at most six zeros after the point before the digits.
        let scale = scale as usize;
        return if scale == 0 {
            format!("{sign}{unscaled}")
        } else if scale < unscaled.len() {
            let (whole, fraction) = unscaled.split_at(unscaled.len() - scale);
            format!("{sign}{whole}.{fraction}")
        } else {
            format!("{sign}0.{}{unscaled}", "0".repeat(scale - unscaled.len()))
        };
    }
    let (first, others) = unscaled.split_at(1);
    let point = if others.is_empty() { "" } else { "." };
    let plus = if adjusted > 0 { "+" } else { "" };
    format!("{sign}{first}{point}{others}E{plus}{adjusted}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Java's `new BigDecimal(text).toString()` for each, as Java 25 printed them.

    #[test]
    fn exponents_are_written_as_java_s_big_decimal_writes_them() {
        for (text, java) in [
            ("1.23e-7", "1.23E-7"),
            ("1.5e+3", "1.5E+3"),
            ("1.5e-3", "0.0015"),
            ("1e+30", "1E+30"),
            ("-0e5", "0E+5"),
            ("0.0123e2", "1.23"),
            ("1E-7", "1E-7"),
            ("-1.20E-7", "-1.20E-7"),
            ("0E-7", "0E-7"),
            ("5e-6", "0.000005"),
            ("5e-7", "5E-7"),
            ("12.5e1", "125"),
            ("1.0e1", "10"),
            (
                "123456789012345678901234567890e-5",
                "1234567890123456789012345.67890",
            ),
            ("120.50", "120.50"),
        ] {
            assert_eq!(java_big_decimal(text), java, "{text}");
        }
    }

    #[test]
    fn decimals_as_big_decimal_writes_them() {
        assert_eq!(java_big_decimal("10.50"), "10.50");
        assert_eq!(java_big_decimal("0.00"), "0.00");
        assert_eq!(java_big_decimal("-0.00"), "0.00");
        assert_eq!(java_big_decimal("0.000001"), "0.000001");
        assert_eq!(java_big_decimal("0.0000001"), "1E-7");
        assert_eq!(java_big_decimal("-0.000000120"), "-1.20E-7");
        assert_eq!(java_big_decimal("0.0000000"), "0E-7");
        assert_eq!(java_big_decimal("1000"), "1000");
    }

    #[test]
    fn doubles_as_double_to_string_writes_them() {
        assert_eq!(java_double(0.1), "0.1");
        assert_eq!(java_double(1.0), "1.0");
        assert_eq!(java_double(100.0), "100.0");
        assert_eq!(java_double(1e7), "1.0E7");
        assert_eq!(java_double(1e20), "1.0E20");
        assert_eq!(java_double(0.001), "0.001");
        assert_eq!(java_double(0.0001), "1.0E-4");
        assert_eq!(java_double(-1.234e-5), "-1.234E-5");
        assert_eq!(java_double(-0.0), "-0.0");
        // At least two digits, the nearest two: Java's Double.MIN_VALUE and Float.MIN_VALUE.
        assert_eq!(java_double(f64::from_bits(1)), "4.9E-324");
        assert_eq!(java_double(-f64::from_bits(1)), "-4.9E-324");
        assert_eq!(java_double(f64::from_bits(2)), "9.9E-324");
        assert_eq!(java_float(f32::from_bits(1)), "1.4E-45");
        assert_eq!(java_double(1e23), "1.0E23");
        assert_eq!(java_double(0.002), "0.002");
        assert_eq!(java_double(2.0), "2.0");
        assert_eq!(java_double(100.0), "100.0");
        // Of two shortest decimals equally near, the even one.
        // The float -172042.125, by its bits.
        assert_eq!(java_float(f32::from_bits(0xc828_0288)), "-172042.12");
    }
}
