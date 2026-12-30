//! Numbers past what `i128` and `Decimal` hold: `BigInt`, `BigUint` and `BigDecimal` take
//! `ekbatan::json::big_number`, which `#[model_event]` and `#[action_params]` put on them, and
//! are written as Java's Jackson writes a `BigInteger` and a `BigDecimal`: a JSON number holding
//! every digit. A `Decimal` refuses a number it can't hold exactly, where rust_decimal's own
//! `from_str` rounds it.

use std::str::FromStr;

use bigdecimal::BigDecimal;
use ekbatan::AnyModelEvent;
use ekbatan::json::to_string;
use num_bigint::{BigInt, BigUint};
use rust_decimal::Decimal;

struct Ledger;

#[ekbatan::model_event(Ledger)]
pub struct BigEvent {
    pub count: BigInt,
    pub supply: BigUint,
    pub amount: BigDecimal,
    pub fee: Option<BigDecimal>,
    pub maybe_count: Option<BigInt>,
}

#[ekbatan::action_params]
pub struct BigParams {
    pub amount: BigDecimal,
    pub limit: Option<BigInt>,
}

/// 60 digits: past `i128`'s 38.
const SIXTY: &str = "123456789012345678901234567890123456789012345678901234567890";
/// 2^256 - 1, past `u128`.
const U256_MAX: &str =
    "115792089237316195423570985008687907853269984665640564039457584007913129639935";
/// A trailing zero, 297 decimals and a 306-digit number: past `Decimal`'s 28 digits.
const AMOUNT: &str = "120.50";

fn many_decimals() -> String {
    format!("0.{}", "1234567890".repeat(30).get(..297).unwrap())
}

fn event() -> BigEvent {
    BigEvent {
        count: BigInt::from_str(&format!("-{SIXTY}")).unwrap(),
        supply: BigUint::from_str(U256_MAX).unwrap(),
        amount: BigDecimal::from_str(AMOUNT).unwrap(),
        fee: Some(BigDecimal::from_str(&many_decimals()).unwrap()),
        maybe_count: None,
    }
}

#[test]
fn an_event_writes_big_numbers_as_json_numbers_with_every_digit() {
    let json = event().to_json().unwrap();
    assert_eq!(
        json,
        format!(
            r#"{{"count":-{SIXTY},"supply":{U256_MAX},"amount":120.50,"fee":{},"maybeCount":null}}"#,
            many_decimals()
        )
    );
    // Without the module, num-bigint writes `[-1,[..]]` and bigdecimal writes text.
    let read: BigEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(read.count, event().count);
    assert_eq!(read.supply, event().supply);
    assert_eq!(read.amount.to_string(), AMOUNT, "the trailing zero is kept");
    assert_eq!(read.fee.unwrap().to_string(), many_decimals());
    assert_eq!(read.maybe_count, None);
}

#[test]
fn action_params_take_big_numbers_too() {
    let params = BigParams {
        amount: BigDecimal::from_str("0.000000123").unwrap(),
        limit: Some(BigInt::from_str(SIXTY).unwrap()),
    };
    // Java's `BigDecimal.toString()`: an exponent below -6.
    let json = to_string(&params).unwrap();
    assert_eq!(json, format!(r#"{{"amount":1.23E-7,"limit":{SIXTY}}}"#));
    let read: BigParams = serde_json::from_str(&json).unwrap();
    assert_eq!(read.amount, params.amount);
    assert_eq!(read.limit, params.limit);
}

#[test]
fn big_numbers_read_text_and_no_value_as_jackson_reads_them() {
    let read: BigEvent = serde_json::from_str(&format!(
        r#"{{"count":" {SIXTY} ","supply":"{U256_MAX}","amount":"120.50","fee":"","maybeCount":"null"}}"#
    ))
    .unwrap();
    assert_eq!(read.count.to_string(), SIXTY);
    assert_eq!(read.amount.to_string(), AMOUNT);
    assert_eq!(read.fee, None);
    assert_eq!(read.maybe_count, None);

    // A missing key in an `Option` is `None`, as for every other field the macros mark.
    let read: BigEvent = serde_json::from_str(r#"{"count":1,"supply":2,"amount":3}"#).unwrap();
    assert_eq!((read.fee, read.maybe_count), (None, None));
}

#[test]
fn big_numbers_refuse_what_their_type_can_t_read_and_never_repeat_it() {
    let refused = |json: &str| {
        serde_json::from_str::<BigEvent>(json)
            .err()
            .unwrap_or_else(|| panic!("{json} was read"))
            .to_string()
    };
    // A fraction or an exponent in a whole number: refused, where Jackson's BigInteger cuts it.
    let error = refused(r#"{"count":1.5,"supply":2,"amount":3}"#);
    assert!(error.starts_with("a number a BigInt can't read"), "{error}");
    let error = refused(r#"{"count":1E+3,"supply":2,"amount":3}"#);
    assert!(error.starts_with("a number a BigInt can't read"), "{error}");
    // A negative number in a `BigUint`.
    let error = refused(r#"{"count":1,"supply":-2,"amount":3}"#);
    assert!(
        error.starts_with("a number a BigUint can't read"),
        "{error}"
    );
    // No value where one is needed; text that is no number; what is no number at all.
    let error = refused(r#"{"count":null,"supply":2,"amount":3}"#);
    assert!(error.starts_with("null or empty text"), "{error}");
    let error = refused(r#"{"count":"12abc","supply":2,"amount":3}"#);
    assert!(error.starts_with("text that is not a number"), "{error}");
    assert!(!error.contains("12abc"));
    for other in ["true", "[1]", r#"{"a":1}"#] {
        let error = refused(&format!(r#"{{"count":{other},"supply":2,"amount":3}}"#));
        assert!(
            error.contains("where a number was expected"),
            "{other}: {error}"
        );
    }
}

/// A number type of the app's own whose text is no JSON number.
#[derive(Debug)]
struct Roman(&'static str);

impl std::fmt::Display for Roman {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl FromStr for Roman {
    type Err = ();
    fn from_str(_: &str) -> Result<Self, ()> {
        Err(())
    }
}

#[derive(serde::Serialize)]
struct Numeral {
    #[serde(with = "ekbatan::json::big_number")]
    value: Roman,
}

#[test]
fn a_type_whose_text_is_no_json_number_is_refused_when_written() {
    let error = to_string(&Numeral {
        value: Roman("XIV"),
    })
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("a Roman whose text is not a JSON number"),
        "{error}"
    );
    assert!(!error.contains("XIV"));
}

#[derive(serde::Deserialize, Debug)]
struct Money {
    #[serde(with = "ekbatan::json::number")]
    amount: Decimal,
}

#[test]
fn a_decimal_refuses_a_number_it_can_t_hold_exactly_rather_than_round_it() {
    let read = |number: &str| {
        serde_json::from_str::<Money>(&format!(r#"{{"amount":{number}}}"#))
            .map(|money| money.amount.to_string())
            .map_err(|error| error.to_string())
    };
    // rust_decimal's own `from_str` rounds these without a word.
    let rounded = Decimal::from_str("0.12345678901234567890123456789").unwrap();
    assert_eq!(rounded.to_string(), "0.1234567890123456789012345679");
    for number in [
        "0.12345678901234567890123456789",
        // 11 whole digits and 18 decimals, 29 digits past the largest a Decimal holds: an amount
        // of ether to wei's places.
        "98765432109.123456789012345678",
        "0.00000000000000000000000000001",
        "1E-29",
        "79228162514264337593543950336",
        &many_decimals(),
    ] {
        let error = read(number).unwrap_err();
        assert!(
            error.starts_with("a number a Decimal can't hold"),
            "{number}: {error}"
        );
    }
    // What it holds is kept, every digit and the trailing zeros up to its 28th place.
    for (number, kept) in [
        ("120.50", "120.50"),
        (
            "12345678901.123456789012345678",
            "12345678901.123456789012345678",
        ),
        (
            "0.1234567890123456789012345678",
            "0.1234567890123456789012345678",
        ),
        (
            "79228162514264337593543950335",
            "79228162514264337593543950335",
        ),
        (
            "7.9228162514264337593543950335",
            "7.9228162514264337593543950335",
        ),
        ("1E+3", "1000"),
        ("-0.0", "0.0"),
    ] {
        assert_eq!(read(number).unwrap(), kept, "{number}");
    }
    // Zeros at the end past the 28th place change no number: dropped, not refused.
    let ones = format!("1.{}", "0".repeat(35));
    assert_eq!(read(&ones).unwrap(), format!("1.{}", "0".repeat(28)));
}
