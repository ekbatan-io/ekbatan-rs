//! `ekbatan::json::float` against Java's Jackson and ekbatan-py, from runs of both
//! (`scripts/floats-twins/run.sh`, recorded in `tests/fixtures/`):
//!
//! - this port writes the text Java wrote for a `double`, `Double`, `float` and `Float` (NaN and
//!   the infinities as `"NaN"`, `"Infinity"`, `"-Infinity"`), and for 4,000 finite values given by
//!   their bits, and ekbatan-py's for its `float`, and reads it back;
//! - it reads what Java read from 40-odd inputs, valid and invalid, and refuses what Java refused,
//!   but for the differences listed in [`KNOWN_DIFFERENCES`];
//! - Java and ekbatan-py read the text this port wrote as the same numbers.
//!
//! `FLOATS_TWINS_OUT` makes `rust_text_for_the_twins` write that text for the run;
//! `FLOATS_TWINS_DIR` checks a fresh run's files instead of the recorded ones.

use ekbatan::json::{java_double, java_float, to_string};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Double {
    #[serde(with = "ekbatan::json::float")]
    value: f64,
}

#[derive(Serialize, Deserialize)]
struct MaybeDouble {
    #[serde(with = "ekbatan::json::float", default)]
    value: Option<f64>,
}

#[derive(Serialize, Deserialize)]
struct Single {
    #[serde(with = "ekbatan::json::float")]
    value: f32,
}

#[derive(Serialize, Deserialize)]
struct MaybeSingle {
    #[serde(with = "ekbatan::json::float", default)]
    value: Option<f32>,
}

/// Inputs this port reads otherwise than Java: the input, Java's kind, and what this port gives.
/// Java's Jackson also reads a number written as text, and empty text (or the text `null`) as
/// null; this port, like serde, reads neither, for any number type (open item 10 asks the same
/// of Python). And Java reads the JSON number `-0.0` as `0.0` (its JSON columns read a number
/// with a fraction as a `BigDecimal`, which has no negative zero); this port keeps the sign.
const KNOWN_DIFFERENCES: &[(&str, &str, &str)] = &[
    ("\"1.5\"", "*", "REFUSED"),
    ("\" 1.5 \"", "*", "REFUSED"),
    ("\"-0.0\"", "*", "REFUSED"),
    ("\"1e400\"", "*", "REFUSED"),
    ("\"\"", "Double", "REFUSED"),
    ("\"\"", "Float", "REFUSED"),
    ("\" \"", "Double", "REFUSED"),
    ("\" \"", "Float", "REFUSED"),
    ("\"null\"", "Double", "REFUSED"),
    ("\"null\"", "Float", "REFUSED"),
    ("-0.0", "*", "-0.0"),
];

const KINDS: [&str; 4] = ["double", "Double", "float", "Float"];

fn dir() -> String {
    match std::env::var("FLOATS_TWINS_DIR") {
        Ok(dir) if !dir.is_empty() => dir,
        _ => format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR")),
    }
}

fn lines(file: &str, kind: &str) -> Vec<Vec<String>> {
    let path = format!("{}/{file}", dir());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|line| line.split('\t').next() == Some(kind))
        .map(|line| line.split('\t').skip(1).map(str::to_owned).collect())
        .collect()
}

/// A double as Java prints it: `Double.toString`.
fn shown_double(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else {
        java_double(value)
    }
}

/// A float as Java prints it: `Float.toString`.
fn shown_float(value: f32) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else {
        java_float(value)
    }
}

/// What this port reads from `{"value":<input>}` into the kind, shown as Java shows it.
fn rust_reads(input: &str, kind: &str) -> String {
    let json = format!("{{\"value\":{input}}}");
    let shown = match kind {
        "double" => serde_json::from_str::<Double>(&json).map(|h| Some(shown_double(h.value))),
        "Double" => serde_json::from_str::<MaybeDouble>(&json).map(|h| h.value.map(shown_double)),
        "float" => serde_json::from_str::<Single>(&json).map(|h| Some(shown_float(h.value))),
        "Float" => serde_json::from_str::<MaybeSingle>(&json).map(|h| h.value.map(shown_float)),
        _ => panic!("kind {kind}"),
    };
    match shown {
        Ok(Some(text)) => text,
        Ok(None) => "NULL".to_owned(),
        Err(_) => "REFUSED".to_owned(),
    }
}

/// The cases, by the names Java's probe gives them, as `f64` (an `f32` case is its `f64` cast).
fn doubles() -> Vec<(&'static str, f64)> {
    vec![
        ("nan", f64::NAN),
        ("negative-nan", f64::from_bits(0xfff8_0000_0000_0000)),
        ("infinity", f64::INFINITY),
        ("negative-infinity", f64::NEG_INFINITY),
        ("zero", 0.0),
        ("negative-zero", -0.0),
        ("tenth", 0.1),
        ("one", 1.0),
        ("largest", f64::MAX),
        ("smallest", 4.9e-324),
        ("negative-large", -1.0e20),
    ]
}

fn floats() -> Vec<(&'static str, f32)> {
    vec![
        ("nan", f32::NAN),
        ("negative-nan", f32::from_bits(0xffc0_0000)),
        ("infinity", f32::INFINITY),
        ("negative-infinity", f32::NEG_INFINITY),
        ("zero", 0.0),
        ("negative-zero", -0.0),
        ("tenth", 0.1),
        ("one", 1.0),
        ("largest", f32::MAX),
        ("smallest", 1.4e-45),
        ("negative-large", -1.0e20),
    ]
}

/// The value's JSON as this port writes it in a field of the kind: the text after `"value":`.
fn rust_text(kind: &str, case: &str) -> String {
    let json = match kind {
        "double" | "Double" => {
            let value = doubles().into_iter().find(|(name, _)| *name == case);
            match (kind, value) {
                ("double", Some((_, value))) => to_string(&Double { value }),
                ("Double", value) => to_string(&MaybeDouble {
                    value: value.map(|(_, v)| v),
                }),
                _ => panic!("{kind} {case}"),
            }
        }
        _ => {
            let value = floats().into_iter().find(|(name, _)| *name == case);
            match (kind, value) {
                ("float", Some((_, value))) => to_string(&Single { value }),
                ("Float", value) => to_string(&MaybeSingle {
                    value: value.map(|(_, v)| v),
                }),
                _ => panic!("{kind} {case}"),
            }
        }
    }
    .unwrap();
    json.strip_prefix("{\"value\":")
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap()
        .to_owned()
}

/// What this port's value is, shown as Java shows it; `NULL` for the `null` case.
fn rust_shown(kind: &str, case: &str) -> String {
    match kind {
        "double" | "Double" => doubles()
            .into_iter()
            .find(|(name, _)| *name == case)
            .map_or("NULL".to_owned(), |(_, v)| shown_double(v)),
        _ => floats()
            .into_iter()
            .find(|(name, _)| *name == case)
            .map_or("NULL".to_owned(), |(_, v)| shown_float(v)),
    }
}

fn rust_cases() -> Vec<(&'static str, &'static str)> {
    let mut cases = Vec::new();
    for kind in KINDS {
        let names: Vec<&str> = if kind.starts_with(['d', 'D']) {
            doubles().into_iter().map(|(name, _)| name).collect()
        } else {
            floats().into_iter().map(|(name, _)| name).collect()
        };
        for name in names {
            cases.push((kind, name));
        }
        if kind.starts_with(char::is_uppercase) {
            cases.push((kind, "null"));
        }
    }
    cases
}

#[test]
fn writes_what_java_wrote_and_reads_it_back() {
    let java = lines("java.floats.txt", "write");
    assert_eq!(java.len(), rust_cases().len(), "every case, every kind");
    for line in &java {
        let (kind, case, text) = (&line[0], &line[1], &line[2]);
        assert_eq!(&rust_text(kind, case), text, "{kind} {case}");
        assert_eq!(
            rust_reads(text, kind),
            rust_shown(kind, case),
            "{kind} {case}"
        );
    }
    let mut special = java.iter().filter(|line| line[2].starts_with('"'));
    assert!(special.any(|line| line[2] == "\"-Infinity\""));
}

#[test]
fn writes_every_finite_value_as_java_wrote_it() {
    let java = lines("java.floats.txt", "bits");
    assert!(java.len() > 3500, "{}", java.len());
    for line in &java {
        let (kind, hex, text) = (&line[0], &line[1], &line[2]);
        let rust = match kind.as_str() {
            "double" => to_string(&Double {
                value: f64::from_bits(u64::from_str_radix(hex, 16).unwrap()),
            }),
            "float" => to_string(&Single {
                value: f32::from_bits(u32::from_str_radix(hex, 16).unwrap()),
            }),
            _ => panic!("kind {kind}"),
        }
        .unwrap();
        assert_eq!(rust, format!("{{\"value\":{text}}}"), "{kind} {hex}");
    }
}

#[test]
fn writes_what_python_wrote() {
    let python = lines("python.floats.txt", "write");
    assert_eq!(python.len(), doubles().len() + 1, "every double, and null");
    for line in &python {
        let (case, text) = (&line[0], &line[1]);
        assert_eq!(&rust_text("Double", case), text, "{case}");
    }
}

#[test]
fn reads_what_java_reads_and_refuses_what_it_refuses() {
    let java = lines("java.floats.txt", "read");
    assert!(java.len() > 40, "{}", java.len());
    let mut differences = 0;
    for line in &java {
        let input = &line[0];
        for (i, kind) in KINDS.into_iter().enumerate() {
            let java_read = line[i + 1].split(' ').next().unwrap().to_owned();
            let rust = rust_reads(input, kind);
            let known = KNOWN_DIFFERENCES
                .iter()
                .find(|(i, k, _)| i == input && (*k == "*" || *k == kind));
            match known {
                Some((_, _, rust_gives)) => {
                    assert_ne!(rust, java_read, "{input} {kind}: no longer a difference");
                    assert_eq!(&rust, rust_gives, "{input} {kind}");
                    differences += 1;
                }
                None => assert_eq!(rust, java_read, "{input} {kind}"),
            }
        }
    }
    let listed: usize = KNOWN_DIFFERENCES
        .iter()
        .map(|(_, k, _)| if *k == "*" { 4 } else { 1 })
        .sum();
    assert_eq!(differences, listed, "every known difference is still seen");
}

#[test]
fn rust_text_for_the_twins() {
    let text: String = rust_cases()
        .into_iter()
        .map(|(kind, case)| format!("{kind}\t{case}\t{}\n", rust_text(kind, case)))
        .collect();
    if let Ok(out) = std::env::var("FLOATS_TWINS_OUT")
        && !out.is_empty()
    {
        std::fs::write(format!("{out}/rust.floats.txt"), &text).unwrap();
    }
    // The text Java was given in the recorded run is this text.
    let given: String = lines("java.floats.txt", "rust")
        .into_iter()
        .map(|line| format!("{}\t{}\t{}\n", line[0], line[1], line[2]))
        .collect();
    assert_eq!(given, text);
}

#[test]
fn java_reads_this_port_s_text_as_the_same_numbers() {
    let java = lines("java.floats.txt", "rust");
    assert_eq!(java.len(), rust_cases().len());
    for line in &java {
        let (kind, case, read) = (&line[0], &line[1], &line[3]);
        // Java reads every `-0.0` as `0.0`, its own text too: its JSON columns read a number with
        // a fraction as a `BigDecimal`, which has no negative zero.
        if case == "negative-zero" {
            assert_eq!(read, "0.0", "{kind}");
            continue;
        }
        assert_eq!(read, &rust_shown(kind, case), "{kind} {case}");
    }
}

#[test]
fn python_reads_this_port_s_text_as_the_same_numbers() {
    let python = lines("python.floats.txt", "rust");
    assert_eq!(python.len(), rust_cases().len());
    for line in &python {
        let (kind, case, text, read) = (&line[0], &line[1], &line[2], &line[3]);
        // Python's float is a double: an f32 case is the double its text names. Python shows
        // `repr`: `nan`, `inf`, `1e+20`.
        let want = match rust_reads(text, "Double").as_str() {
            "NULL" => None,
            _ => Some(match text.trim_matches('"') {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                number => number.parse::<f64>().unwrap(),
            }),
        };
        let got = match read.as_str() {
            "None" => None,
            "nan" => Some(f64::NAN),
            "inf" => Some(f64::INFINITY),
            "-inf" => Some(f64::NEG_INFINITY),
            number => Some(
                number
                    .parse::<f64>()
                    .unwrap_or_else(|_| panic!("{kind} {case}: Python gave {read}")),
            ),
        };
        let same = match (want, got) {
            (None, None) => true,
            (Some(w), Some(g)) if w.is_nan() => g.is_nan(),
            (Some(w), Some(g)) => w.to_bits() == g.to_bits(),
            _ => false,
        };
        assert!(same, "{kind} {case}: Rust wrote {text}, Python read {read}");
    }
}

/// The deep run (`scripts/floats-twins/run.sh --many`): Java's `Double.toString` and
/// `Float.toString` for a million random values of each, in `FLOATS_TWINS_MANY`; this port's
/// finite numbers must be the same text. Not part of a plain `cargo test`.
#[test]
#[ignore = "needs FLOATS_TWINS_MANY, written by scripts/floats-twins/run.sh --many"]
fn writes_a_million_values_as_java_does() {
    let path = std::env::var("FLOATS_TWINS_MANY").expect("FLOATS_TWINS_MANY");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (kind, hex, java) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        let rust = match kind {
            "double" => java_double(f64::from_bits(u64::from_str_radix(hex, 16).unwrap())),
            _ => java_float(f32::from_bits(u32::from_str_radix(hex, 16).unwrap())),
        };
        assert_eq!(rust, java, "{kind} {hex}");
        checked += 1;
    }
    assert!(checked > 1_000_000, "{checked}");
    println!("{checked} values written as Java writes them");
}
