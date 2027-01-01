//! Java's JSON converter tests (ekbatan-core's `persistence/jooq/converter`):
//! `TextObjectNodeConverterTest`, `JSONObjectNodeConverterTest`, `JSONBObjectNodeConverterTest`,
//! `JSONArrayNodeConverterTest` and `JSONBArrayNodeConverterTest`, ported case by case.
//!
//! Java's converters turn a column's JSON (jOOQ's `JSON`, `JSONB` or plain text) into a Jackson
//! node and back. In Rust a JSON column of any of those types is a `DbJson`, its text, and the
//! record ekbatan-schemagen generates turns it into a `serde_json::Value` and back with the two
//! calls in `from` and `to` below (ekbatan-schemagen/src/lib.rs, the built-in JSON forced type).
//! The cases run through them. A converter runs no SQL, so neither do these cases; the column's
//! round trip on the four databases, NULL included, is `schemagen-roundtrip`.
//!
//! Java's `null` cases and its `fromType()` / `toType()` cases have no Rust counterpart here
//! (docs/JAVA-TESTS-LEDGER.md says where each went).

use ekbatan::DbJson;
use ekbatan::serde_json::{self, Map, Value, json};
use rust_decimal::Decimal;

/// A JSON column read into a record's field, as the generated code reads it.
fn from(column: &DbJson) -> Result<Value, serde_json::Error> {
    serde_json::from_str::<Value>(&column.0)
}

/// A record's JSON field written to its column, as the generated code writes it.
fn to(value: &Value) -> DbJson {
    DbJson(value.to_string())
}

fn column(text: &str) -> DbJson {
    DbJson(text.to_owned())
}

/// A number as a `BigDecimal` holds it, digits and scale: Java's `decimalValue()` compared
/// with `isEqualTo`, where 120.50 is not 120.5.
fn decimal(value: &Value) -> (i128, u32) {
    assert!(value.is_number(), "{value} is not a number");
    let text = value.to_string();
    let number = if text.contains(['e', 'E']) {
        Decimal::from_scientific(&text)
    } else {
        Decimal::from_str_exact(&text)
    }
    .unwrap_or_else(|e| panic!("{text}: {e}"));
    (number.mantissa(), number.scale())
}

fn big_decimal(text: &str) -> (i128, u32) {
    decimal(&serde_json::from_str(text).unwrap())
}

const DECIMALS_OBJECT: &str = r#"{"amount":120.50,"rate":0.123456789012345678,"tiny":1E-7}"#;
const DECIMALS_ARRAY: &str = "[120.50,0.123456789012345678,1E-7]";

// The checks Java's JSON and JSONB converters share: one function per case, called by each
// class's module.

fn reads_an_object(text: &str) {
    let result = from(&column(text)).unwrap();
    assert!(result.is_object(), "{result}");
    assert_eq!(result["name"], "test");
    assert_eq!(result["count"], 42);
}

fn writes_an_object() {
    let mut node = Map::new();
    node.insert("key".to_owned(), json!("value"));
    let result = to(&Value::Object(node));
    let back: Value = serde_json::from_str(&result.0).unwrap();
    assert!(back.is_object(), "{}", result.0);
    assert_eq!(back["key"], "value");
}

fn round_trips_an_object() {
    let mut node = Map::new();
    node.insert("a".to_owned(), json!(1));
    node.insert("b".to_owned(), json!("two"));
    let node = Value::Object(node);
    assert_eq!(from(&to(&node)).unwrap(), node);
}

fn reads_the_decimals_of_an_object_as_written() {
    let result = from(&column(DECIMALS_OBJECT)).unwrap();
    assert_eq!(decimal(&result["amount"]), big_decimal("120.50"));
    assert_eq!(
        decimal(&result["rate"]),
        big_decimal("0.123456789012345678")
    );
    assert_eq!(decimal(&result["tiny"]), big_decimal("1E-7"));
}

/// Differs: every number keeps its digits, but an exponent comes back with a small `e`: Java's
/// `1E-7` is written back as `1e-7`, the same number.
fn writes_the_decimals_of_an_object_back_as_written() {
    let result = to(&from(&column(DECIMALS_OBJECT)).unwrap());
    assert_eq!(
        result.0,
        r#"{"amount":120.50,"rate":0.123456789012345678,"tiny":1e-7}"#
    );
}

fn reads_an_array() {
    let result = from(&column(r#"["a","b","c"]"#)).unwrap();
    assert_eq!(result, json!(["a", "b", "c"]));
}

fn writes_an_array() {
    let node = Value::Array(vec![json!(1), json!(2), json!(3)]);
    let result = to(&node);
    let back: Value = serde_json::from_str(&result.0).unwrap();
    assert_eq!(back, json!([1, 2, 3]), "{}", result.0);
}

fn round_trips_an_array() {
    let node = Value::Array(vec![json!("x"), json!("y")]);
    assert_eq!(from(&to(&node)).unwrap(), node);
}

fn reads_the_decimals_of_an_array_as_written() {
    let result = from(&column(DECIMALS_ARRAY)).unwrap();
    assert_eq!(decimal(&result[0]), big_decimal("120.50"));
    assert_eq!(decimal(&result[1]), big_decimal("0.123456789012345678"));
    assert_eq!(decimal(&result[2]), big_decimal("1E-7"));
}

/// Differs, as for an object: `1E-7` is written back as `1e-7`.
fn writes_the_decimals_of_an_array_back_as_written() {
    let result = to(&from(&column(DECIMALS_ARRAY)).unwrap());
    assert_eq!(result.0, "[120.50,0.123456789012345678,1e-7]");
}

mod text_object_node_converter_test {
    use super::*;

    #[test]
    fn from_converts_text_to_object_node() {
        let result = from(&column(r#"{"name":"test","count":42}"#)).unwrap();
        assert_eq!(result["name"].as_str(), Some("test"));
        assert_eq!(result["count"].as_i64(), Some(42));
    }

    #[test]
    fn from_reads_a_decimal_as_written() {
        let result = from(&column(
            r#"{"newBalance":120.50,"big":12345678901234567.89}"#,
        ))
        .unwrap();
        // 120.50 with its two decimal places, not 120.5
        assert_eq!(decimal(&result["newBalance"]), big_decimal("120.50"));
        assert_eq!(decimal(&result["newBalance"]).1, 2);
        assert_eq!(decimal(&result["big"]), big_decimal("12345678901234567.89"));
    }

    /// Differs: the numbers come back as written, but the keys come back sorted, not in their
    /// own order. ekbatan's `serde_json::Value` keeps an object's keys in a sorted map (the
    /// `preserve_order` feature is off).
    #[test]
    fn a_copy_writes_the_text_back_unchanged() {
        let text = r#"{"modelId":"w-1","modelName":"Wallet","amount":19.99,"newBalance":120.50,"big":12345678901234567.89,"large":12345678.91}"#;
        let result = to(&from(&column(text)).unwrap());
        assert_eq!(
            result.0,
            r#"{"amount":19.99,"big":12345678901234567.89,"large":12345678.91,"modelId":"w-1","modelName":"Wallet","newBalance":120.50}"#
        );
    }

    /// Differs: compact, the number as written, but the keys sorted: Java writes them in the
    /// order they were put, `{"b":"two","a":120.50}`.
    #[test]
    fn to_converts_object_node_to_compact_text() {
        let mut node = Map::new();
        node.insert("b".to_owned(), json!("two"));
        node.insert("a".to_owned(), serde_json::from_str("120.50").unwrap());
        let result = to(&Value::Object(node));
        assert_eq!(result.0, r#"{"a":120.50,"b":"two"}"#);
    }

    /// Differs: refused in both, with serde_json's own words, where Java says "Failed to convert
    /// JSON text to ObjectNode". The text is not repeated in either.
    #[test]
    fn from_refuses_text_that_is_not_json() {
        let error = from(&column("not json")).unwrap_err();
        assert_eq!(error.to_string(), "expected ident at line 1 column 2");
    }
}

mod json_object_node_converter_test {
    use super::*;

    #[test]
    fn from_converts_json_to_object_node() {
        reads_an_object(r#"{"name":"test","count":42}"#);
    }

    #[test]
    fn to_converts_object_node_to_json() {
        writes_an_object();
    }

    #[test]
    fn round_trip_preserves_value() {
        round_trips_an_object();
    }

    #[test]
    fn from_reads_a_decimal_as_written() {
        reads_the_decimals_of_an_object_as_written();
    }

    #[test]
    fn a_copy_writes_the_numbers_back_as_written() {
        writes_the_decimals_of_an_object_back_as_written();
    }
}

mod jsonb_object_node_converter_test {
    use super::*;

    #[test]
    fn from_converts_jsonb_to_object_node() {
        reads_an_object(r#"{"name":"test","count":42}"#);
    }

    #[test]
    fn to_converts_object_node_to_jsonb() {
        writes_an_object();
    }

    #[test]
    fn round_trip_preserves_value() {
        round_trips_an_object();
    }

    #[test]
    fn from_reads_a_decimal_as_written() {
        reads_the_decimals_of_an_object_as_written();
    }

    #[test]
    fn a_copy_writes_the_numbers_back_as_written() {
        writes_the_decimals_of_an_object_back_as_written();
    }
}

mod json_array_node_converter_test {
    use super::*;

    #[test]
    fn from_converts_json_to_array_node() {
        reads_an_array();
    }

    #[test]
    fn to_converts_array_node_to_json() {
        writes_an_array();
    }

    #[test]
    fn round_trip_preserves_value() {
        round_trips_an_array();
    }

    #[test]
    fn from_reads_a_decimal_as_written() {
        reads_the_decimals_of_an_array_as_written();
    }

    #[test]
    fn a_copy_writes_the_numbers_back_as_written() {
        writes_the_decimals_of_an_array_back_as_written();
    }
}

mod jsonb_array_node_converter_test {
    use super::*;

    #[test]
    fn from_converts_jsonb_to_array_node() {
        reads_an_array();
    }

    #[test]
    fn to_converts_array_node_to_jsonb() {
        writes_an_array();
    }

    #[test]
    fn round_trip_preserves_value() {
        round_trips_an_array();
    }

    #[test]
    fn from_reads_a_decimal_as_written() {
        reads_the_decimals_of_an_array_as_written();
    }

    #[test]
    fn a_copy_writes_the_numbers_back_as_written() {
        writes_the_decimals_of_an_array_back_as_written();
    }
}
