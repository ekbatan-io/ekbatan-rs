//! `ekbatan::json::number` reads every JSON value into every number type as Java's Jackson reads
//! it into the matching Java type, text above all (`"5"`, `" 1.5 "`, `""`), from two recordings
//! of Jackson 3.1.8 reading the way Ekbatan's handler reads an event:
//!
//! - `fixtures/python.jackson-numbers.txt`: ekbatan-py's `tests/fixtures/number_text/java.out`
//!   (EKB-0646, commit f1721112), copied unchanged: 54 values into `long`, `Long`, `double`,
//!   `Double` and `BigDecimal`;
//! - `fixtures/java.numbers.txt`: `scripts/numbers-twins/run.sh --record`, Java Ekbatan af8bc16 in
//!   a throwaway clone: those 54 and 103 more (each type's range edges, fractions at the edges,
//!   other digits, `"null"`, ...) into all 14 of Java's number types, and the Unicode digits
//!   Java's `Character.digit` reads.
//!
//! The Rust types are declared with `#[ekbatan::action_params]`, so the macro puts the module on
//! them as it does in an app. Each Rust type is checked against its Java twin: `i8` `byte`,
//! `i16` `short`, `i32` `int`, `i64` `long`, `f32` `float`, `f64` `double`, `Decimal`
//! `BigDecimal`, and `i128` and the unsigned types, which Java has no twin for, `BigInteger`
//! within the Rust type's range; an `Option` against the boxed type (`Long`), the bare type against
//! the primitive. [`ON_PURPOSE`] lists where this port differs, and why.
//!
//! `NUMBERS_TWINS_DIR` checks a fresh run's `java.numbers.txt` instead of the recorded one;
//! `NUMBERS_DEBUG` prints why each refused value was refused.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use ekbatan::json::{java_double, java_float};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;

/// Where this port differs from Jackson on purpose, by the Java type and what Rust gives:
///
/// - **`byte` takes 128 to 255** and wraps them (`255` is `-1`); an `i8` refuses them: it would
///   be another number. `u8` holds 0 to 255.
/// - **The JSON number `-0.0`** is `0.0` in a `double` or `float` (Java reads a number with a
///   fraction as a `BigDecimal` first, which has no negative zero); an `f64` or `f32` keeps the
///   sign, as Python does. Text (`"-0.0"`) is `-0.0` in both.
/// - **No value in a field that must have one**: a `BigInteger` or `BigDecimal` field takes
///   `null` and empty text as null; the bare Rust type can't be empty, so it refuses them, as
///   Java's primitive types do. Its `Option` reads `None`.
/// - **28 digits**: a `Decimal` holds about 28 digits; a number it can't hold exactly is refused,
///   where rust_decimal's own `from_str` would round its decimals. Zeros at the end past the 28th
///   decimal place are dropped, which changes no number. `BigDecimal` with
///   `ekbatan::json::big_number` holds them all.
const ON_PURPOSE: [&str; 4] = ["byte wraps", "-0.0", "no value", "28 digits"];

/// What a field ends up holding: Java's `Type:value` without the type, `null`, or `REFUSED`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Value(String),
    Null,
    Refused,
}

fn answer(text: &str) -> Answer {
    match text {
        "null" => Answer::Null,
        "REFUSED" => Answer::Refused,
        typed => Answer::Value(typed.split_once(':').expect("Type:value").1.to_owned()),
    }
}

fn fixtures() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures"]
        .iter()
        .collect()
}

/// `PROBE <field> <value> <result>` lines: (Java field, input) -> answer, and the inputs in order.
fn probe_lines(text: &str) -> (BTreeMap<(String, String), Answer>, Vec<String>) {
    let mut answers = BTreeMap::new();
    let mut inputs = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("PROBE ") else {
            continue;
        };
        let (field, rest) = rest.split_once(' ').unwrap();
        let (input, result) = rest.rsplit_once(' ').unwrap();
        if !inputs.iter().any(|seen| seen == input) {
            inputs.push(input.to_owned());
        }
        answers.insert((field.to_owned(), input.to_owned()), answer(result));
    }
    (answers, inputs)
}

fn java_run() -> String {
    let dir = std::env::var("NUMBERS_TWINS_DIR").map_or_else(|_| fixtures(), PathBuf::from);
    std::fs::read_to_string(dir.join("java.numbers.txt")).unwrap()
}

fn python_recording() -> String {
    std::fs::read_to_string(fixtures().join("python.jackson-numbers.txt")).unwrap()
}

macro_rules! holders {
    ($($name:ident: $ty:ty;)*) => {$(
        #[ekbatan::action_params]
        pub struct $name {
            pub v: $ty,
        }

        impl Holder for $name {
            fn shown(self) -> Answer {
                Shown::shown(self.v)
            }
        }
    )*};
}

trait Holder: DeserializeOwned {
    fn shown(self) -> Answer;
}

/// A value as Java prints it.
trait Shown {
    fn shown(self) -> Answer;
}

macro_rules! shown_by_display {
    ($($ty:ty),*) => {$(
        impl Shown for $ty {
            fn shown(self) -> Answer {
                Answer::Value(self.to_string())
            }
        }
    )*};
}

shown_by_display!(i8, i16, i32, i64, i128, u8, u16, u32, u64, u128, Decimal);

impl Shown for f64 {
    fn shown(self) -> Answer {
        Answer::Value(match self {
            v if v.is_nan() => "NaN".to_owned(),
            v if v.is_infinite() => (if v > 0.0 { "Infinity" } else { "-Infinity" }).to_owned(),
            v => java_double(v),
        })
    }
}

impl Shown for f32 {
    fn shown(self) -> Answer {
        Answer::Value(match self {
            v if v.is_nan() => "NaN".to_owned(),
            v if v.is_infinite() => (if v > 0.0 { "Infinity" } else { "-Infinity" }).to_owned(),
            v => java_float(v),
        })
    }
}

impl<T: Shown> Shown for Option<T> {
    fn shown(self) -> Answer {
        self.map_or(Answer::Null, T::shown)
    }
}

holders! {
    I8: i8; MaybeI8: Option<i8>;
    I16: i16; MaybeI16: Option<i16>;
    I32: i32; MaybeI32: Option<i32>;
    I64: i64; MaybeI64: Option<i64>;
    I128: i128; MaybeI128: Option<i128>;
    U8: u8; MaybeU8: Option<u8>;
    U16: u16; MaybeU16: Option<u16>;
    U32: u32; MaybeU32: Option<u32>;
    U64: u64; MaybeU64: Option<u64>;
    U128: u128; MaybeU128: Option<u128>;
    F32: f32; MaybeF32: Option<f32>;
    F64: f64; MaybeF64: Option<f64>;
    Dec: Decimal; MaybeDec: Option<Decimal>;
}

fn read<H: Holder>(input: &str) -> Answer {
    match serde_json::from_str::<H>(&format!(r#"{{"v":{input}}}"#)) {
        Ok(holder) => holder.shown(),
        Err(e) => {
            if std::env::var("NUMBERS_DEBUG").is_ok() {
                eprintln!("{input}: {e}");
            }
            Answer::Refused
        }
    }
}

/// One Rust type: its name, how to read an input into it, its Java twin, and whether it is an
/// `Option`.
struct Rust {
    name: &'static str,
    read: fn(&str) -> Answer,
    java: &'static str,
    optional: bool,
    /// For a type checked against `BigInteger`: whether a value is in the Rust type's range.
    fits: Option<fn(&str) -> bool>,
}

fn fits<T: FromStr>(text: &str) -> bool {
    text.parse::<T>().is_ok()
}

fn rust_types() -> Vec<Rust> {
    macro_rules! rust {
        ($name:expr, $holder:ty, $java:expr, $optional:expr) => {
            Rust {
                name: $name,
                read: read::<$holder>,
                java: $java,
                optional: $optional,
                fits: None,
            }
        };
        ($name:expr, $holder:ty, $java:expr, $optional:expr, $ty:ty) => {
            Rust {
                name: $name,
                read: read::<$holder>,
                java: $java,
                optional: $optional,
                fits: Some(fits::<$ty>),
            }
        };
    }
    vec![
        rust!("i8", I8, "byte", false),
        rust!("Option<i8>", MaybeI8, "Byte", true),
        rust!("i16", I16, "short", false),
        rust!("Option<i16>", MaybeI16, "Short", true),
        rust!("i32", I32, "int", false),
        rust!("Option<i32>", MaybeI32, "Integer", true),
        rust!("i64", I64, "long", false),
        rust!("Option<i64>", MaybeI64, "Long", true),
        rust!("i128", I128, "BigInteger", false, i128),
        rust!("Option<i128>", MaybeI128, "BigInteger", true, i128),
        rust!("u8", U8, "BigInteger", false, u8),
        rust!("Option<u8>", MaybeU8, "BigInteger", true, u8),
        rust!("u16", U16, "BigInteger", false, u16),
        rust!("Option<u16>", MaybeU16, "BigInteger", true, u16),
        rust!("u32", U32, "BigInteger", false, u32),
        rust!("Option<u32>", MaybeU32, "BigInteger", true, u32),
        rust!("u64", U64, "BigInteger", false, u64),
        rust!("Option<u64>", MaybeU64, "BigInteger", true, u64),
        rust!("u128", U128, "BigInteger", false, u128),
        rust!("Option<u128>", MaybeU128, "BigInteger", true, u128),
        rust!("f32", F32, "float", false),
        rust!("Option<f32>", MaybeF32, "Float", true),
        rust!("f64", F64, "double", false),
        rust!("Option<f64>", MaybeF64, "Double", true),
        rust!("Decimal", Dec, "BigDecimal", false),
        rust!("Option<Decimal>", MaybeDec, "BigDecimal", true),
    ]
}

/// Whether a `Decimal` holds a decimal's text (`1.50E+3`) exactly, worked out from its digits
/// rather than by asking rust_decimal: the number without the zeros at its end is `digits` times
/// ten to `power`, and a `Decimal` is a whole number below 2^96 divided by ten to 0 to 28.
fn decimal_fits(text: &str) -> bool {
    const LARGEST: &str = "79228162514264337593543950335";
    let unsigned = text.trim_start_matches('-');
    let (mantissa, exponent) = match unsigned.split_once(['E', 'e']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>().unwrap()),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{whole}{fraction}");
    let significant = all.trim_start_matches('0');
    let digits = significant.trim_end_matches('0');
    if digits.is_empty() {
        return true;
    }
    let power = exponent - fraction.len() as i64 + (significant.len() - digits.len()) as i64;
    let at_most_largest = |number: &str| {
        number.len() < LARGEST.len() || number.len() == LARGEST.len() && number <= LARGEST
    };
    if power >= 0 {
        power <= 29 && at_most_largest(&format!("{digits}{}", "0".repeat(power as usize)))
    } else {
        -power <= 28 && at_most_largest(digits)
    }
}

/// What this port should give, from Java's answer for its twin; and, where it differs on
/// purpose, which [`ON_PURPOSE`] entry says why.
fn expected(
    rust: &Rust,
    input: &str,
    java: &Answer,
    java_short: &Answer,
) -> (Answer, Option<&'static str>) {
    match java {
        Answer::Refused => (Answer::Refused, None),
        Answer::Null if rust.optional => (Answer::Null, None),
        Answer::Null => (Answer::Refused, Some("no value")),
        Answer::Value(value) => {
            if let Some(fits) = rust.fits {
                return if fits(value) {
                    (java.clone(), None)
                } else {
                    (Answer::Refused, None)
                };
            }
            match rust.java {
                // `short`'s answer is the number before `byte` wraps it.
                "byte" | "Byte" => match java_short {
                    Answer::Value(short)
                        if (128..=255).contains(&short.parse::<i32>().unwrap()) =>
                    {
                        (Answer::Refused, Some("byte wraps"))
                    }
                    _ => (java.clone(), None),
                },
                "float" | "Float" | "double" | "Double" if input == "-0.0" => {
                    (Answer::Value("-0.0".to_owned()), Some("-0.0"))
                }
                "BigDecimal" => {
                    // Compared as numbers: `1E+3` is `1000`, as a `Decimal` has no negative scale.
                    let java_value = Decimal::from_str(value)
                        .or_else(|_| Decimal::from_scientific(value))
                        .ok();
                    if decimal_fits(value) {
                        (
                            Answer::Value(java_value.expect("fits").normalize().to_string()),
                            None,
                        )
                    } else {
                        (Answer::Refused, Some("28 digits"))
                    }
                }
                _ => (java.clone(), None),
            }
        }
    }
}

/// A `Decimal` answer by its value, without trailing zeros, to compare with Java's.
fn normalized(answer: Answer) -> Answer {
    match answer {
        Answer::Value(text) => {
            Answer::Value(Decimal::from_str(&text).unwrap().normalize().to_string())
        }
        other => other,
    }
}

struct Tally {
    checked: usize,
    on_purpose: BTreeMap<&'static str, usize>,
    wrong: Vec<String>,
}

fn check(
    java: &BTreeMap<(String, String), Answer>,
    inputs: &[String],
    only: Option<&[&str]>,
) -> Tally {
    let mut tally = Tally {
        checked: 0,
        on_purpose: BTreeMap::new(),
        wrong: Vec::new(),
    };
    for rust in rust_types() {
        if only.is_some_and(|only| !only.contains(&rust.java)) {
            continue;
        }
        for input in inputs {
            let Some(java_answer) = java.get(&(rust.java.to_owned(), input.clone())) else {
                continue;
            };
            let java_short = java
                .get(&("short".to_owned(), input.clone()))
                .cloned()
                .unwrap_or(Answer::Refused);
            let (want, why) = expected(&rust, input, java_answer, &java_short);
            let mut got = (rust.read)(input);
            if rust.java == "BigDecimal" {
                got = normalized(got);
            }
            tally.checked += 1;
            if got != want {
                tally.wrong.push(format!(
                    "{} {input}: Java's {} gave {java_answer:?}, so {want:?} was expected; got {got:?}",
                    rust.name, rust.java
                ));
            } else if let Some(why) = why {
                *tally.on_purpose.entry(why).or_default() += 1;
            }
        }
    }
    tally
}

fn assert_all_match(tally: &Tally, what: &str) {
    assert!(
        tally.wrong.is_empty(),
        "{what}: {} of {} differ from Jackson:\n{}",
        tally.wrong.len(),
        tally.checked,
        tally.wrong.join("\n")
    );
    println!(
        "{what}: {} checked, all as Jackson answered; {} of them differ on purpose: {:?}",
        tally.checked,
        tally.on_purpose.values().sum::<usize>(),
        tally.on_purpose
    );
    for why in tally.on_purpose.keys() {
        assert!(ON_PURPOSE.contains(why), "{why}");
    }
}

#[test]
fn reads_what_jackson_read_in_python_s_recording() {
    let (java, inputs) = probe_lines(&python_recording());
    assert_eq!(java.len(), 270);
    assert_eq!(inputs.len(), 54);
    let tally = check(
        &java,
        &inputs,
        Some(&["long", "Long", "double", "Double", "BigDecimal"]),
    );
    // i64, Option<i64>, f64, Option<f64>, Decimal and Option<Decimal>, 54 inputs each.
    assert_eq!(tally.checked, 6 * 54);
    assert_all_match(&tally, "ekbatan-py's recording");
}

#[test]
fn reads_what_jackson_read_into_every_number_type() {
    let (java, inputs) = probe_lines(&java_run());
    assert_eq!(java.len(), 14 * inputs.len());
    let tally = check(&java, &inputs, None);
    assert_eq!(tally.checked, rust_types().len() * inputs.len());
    assert_all_match(&tally, "the numbers twin");
}

#[test]
fn the_two_recordings_agree() {
    let (python, _) = probe_lines(&python_recording());
    let (fresh, _) = probe_lines(&java_run());
    for (key, answer) in &python {
        assert_eq!(fresh.get(key), Some(answer), "{key:?}");
    }
}

#[test]
fn whole_numbers_take_the_unicode_digits_java_takes() {
    let text = java_run();
    let zeros: Vec<u32> = text
        .lines()
        .filter_map(|line| line.strip_prefix("DIGITS "))
        .map(|hex| u32::from_str_radix(hex, 16).unwrap())
        .collect();
    let count: usize = text
        .lines()
        .find_map(|line| line.strip_prefix("DIGITCOUNT "))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        count,
        zeros.len() * 10,
        "every digit Java reads is in a run of ten"
    );
    assert_eq!(ekbatan::json::number::java_digit_zeros(), zeros.as_slice());
    for zero in zeros {
        for (offset, want) in [
            (0, Answer::Value("0".into())),
            (9, Answer::Value("9".into())),
        ] {
            let digit = char::from_u32(zero + offset).unwrap();
            let input = serde_json::to_string(&digit.to_string()).unwrap();
            assert_eq!(read::<I64>(&input), want, "{zero:x}+{offset}");
            // A BigInteger, and so the types read as one, takes 0-9 only.
            if zero != 0x30 {
                assert_eq!(read::<U64>(&input), Answer::Refused, "{zero:x}+{offset}");
            }
        }
    }
}
