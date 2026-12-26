//! `ekbatan::json::duration` against Java's Jackson, from runs of Java Ekbatan and ekbatan-py
//! (`scripts/durations-twins/run.sh`, recorded in `tests/fixtures/`):
//!
//! - this port writes the text Jackson wrote for 2,000 and more durations, and reads it back;
//! - it reads what Jackson read from 90-odd inputs, valid and invalid, and refuses what Jackson
//!   refused, but for the one difference listed in [`KNOWN_DIFFERENCES`];
//! - Java reads the text this port wrote as the same durations, and ekbatan-py as the same
//!   durations to the microsecond, its `timedelta`'s precision.
//!
//! `DURATIONS_TWINS_OUT` makes `rust_text_for_the_twins` write that text for the run;
//! `DURATIONS_TWINS_DIR` checks a fresh run's files instead of the recorded ones.

use std::time::Duration;

use chrono::TimeDelta;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Delta {
    #[serde(with = "ekbatan::json::duration")]
    value: TimeDelta,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct MaybeDelta {
    #[serde(with = "ekbatan::json::duration", default)]
    value: Option<TimeDelta>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Std {
    #[serde(with = "ekbatan::json::duration")]
    value: Duration,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct MaybeStd {
    #[serde(with = "ekbatan::json::duration", default)]
    value: Option<Duration>,
}

const NANOS: i128 = 1_000_000_000;

/// Inputs this port reads otherwise than Jackson, for one of its types: the input, the type
/// (`std` or `delta`), and what this port gives (nanoseconds, or `None` for refused).
const KNOWN_DIFFERENCES: &[(&str, &str, Option<i128>)] = &[
    // A number past Java's 2^63 seconds: Jackson wraps it round to 5076944270305263616 seconds,
    // which a std::time::Duration could hold; this port refuses it, as a TimeDelta can't hold
    // either.
    ("1e30", "std", None),
];

fn dir() -> String {
    match std::env::var("DURATIONS_TWINS_DIR") {
        Ok(dir) if !dir.is_empty() => dir,
        _ => format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR")),
    }
}

fn java_lines(kind: &str) -> Vec<Vec<String>> {
    let path = format!("{}/java.durations.txt", dir());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|line| line.split('\t').next() == Some(kind))
        .map(|line| line.split('\t').skip(1).map(str::to_owned).collect())
        .collect()
}

/// `seconds,nanos` as nanoseconds.
fn nanos_of(parts: &str) -> i128 {
    let (seconds, nanos) = parts.split_once(',').unwrap();
    seconds.parse::<i128>().unwrap() * NANOS + nanos.parse::<i128>().unwrap()
}

fn delta(nanos: i128) -> Option<TimeDelta> {
    TimeDelta::new(
        i64::try_from(nanos.div_euclid(NANOS)).ok()?,
        nanos.rem_euclid(NANOS) as u32,
    )
}

fn std_duration(nanos: i128) -> Option<Duration> {
    Some(Duration::new(
        u64::try_from(nanos.div_euclid(NANOS)).ok()?,
        nanos.rem_euclid(NANOS) as u32,
    ))
}

fn delta_nanos(value: TimeDelta) -> i128 {
    i128::from(value.num_seconds()) * NANOS + i128::from(value.subsec_nanos())
}

fn std_nanos(value: Duration) -> i128 {
    i128::from(value.as_secs()) * NANOS + i128::from(value.subsec_nanos())
}

fn json(text: &str) -> String {
    format!("{{\"value\":{text}}}")
}

#[test]
fn writes_what_jackson_wrote_and_reads_it_back() {
    let lines = java_lines("write");
    assert!(lines.len() > 2000, "{}", lines.len());
    let (mut deltas, mut stds) = (0, 0);
    for line in &lines {
        let (nanos, text) = (nanos_of(&line[0]), &line[1]);
        if let Some(value) = delta(nanos) {
            assert_eq!(
                ekbatan::json::to_string(&Delta { value }).unwrap(),
                json(text),
                "{line:?}"
            );
            let back: Delta = serde_json::from_str(&json(text)).unwrap();
            assert_eq!(back.value, value, "{line:?}");
            deltas += 1;
        }
        if let Some(value) = std_duration(nanos) {
            assert_eq!(
                ekbatan::json::to_string(&Std { value }).unwrap(),
                json(text),
                "{line:?}"
            );
            let back: Std = serde_json::from_str(&json(text)).unwrap();
            assert_eq!(back.value, value, "{line:?}");
            stds += 1;
        }
    }
    // Some of Java's values fit neither: past TimeDelta's range, or negative.
    assert!(deltas > 1500 && stds > 1000, "{deltas} {stds}");
}

/// What this port reads from `input` into each of its four field types: nanoseconds, `None` for
/// null, or `Err` for refused.
fn rust_reads(input: &str) -> [Result<Option<i128>, String>; 4] {
    let text = json(input);
    [
        serde_json::from_str::<Delta>(&text)
            .map(|d| Some(delta_nanos(d.value)))
            .map_err(|e| e.to_string()),
        serde_json::from_str::<MaybeDelta>(&text)
            .map(|d| d.value.map(delta_nanos))
            .map_err(|e| e.to_string()),
        serde_json::from_str::<Std>(&text)
            .map(|d| Some(std_nanos(d.value)))
            .map_err(|e| e.to_string()),
        serde_json::from_str::<MaybeStd>(&text)
            .map(|d| d.value.map(std_nanos))
            .map_err(|e| e.to_string()),
    ]
}

#[test]
fn reads_what_jackson_reads_and_refuses_what_it_refuses() {
    let lines = java_lines("read");
    assert!(lines.len() > 90, "{}", lines.len());
    let mut differences = 0;
    let mut mismatches = Vec::new();
    for line in &lines {
        let (input, by_default, by_handler) = (&line[0], &line[1], &line[2]);
        // Java's mapper and its handler's way agree.
        assert_eq!(by_default, by_handler, "{input}");
        // What Java read, as this port's type can hold it: Ok(Some) a value, Ok(None) null,
        // Err refused.
        let java: Result<Option<i128>, ()> = match by_handler.as_str() {
            "NULL" => Ok(None),
            refused if refused.starts_with("REFUSED") => Err(()),
            value => Ok(Some(nanos_of(value))),
        };
        let expected = |kind: &str, optional: bool| -> Result<Option<i128>, ()> {
            if let Some((_, _, known)) = KNOWN_DIFFERENCES
                .iter()
                .find(|(i, k, _)| i == input && *k == kind)
            {
                return known.map(Some).ok_or(());
            }
            match java {
                Ok(Some(nanos)) => {
                    let fits = match kind {
                        "delta" => delta(nanos).is_some(),
                        _ => std_duration(nanos).is_some(),
                    };
                    if fits { Ok(Some(nanos)) } else { Err(()) }
                }
                Ok(None) if optional => Ok(None),
                _ => Err(()),
            }
        };
        let rust = rust_reads(input);
        for ((kind, optional), got) in [
            ("delta", false),
            ("delta", true),
            ("std", false),
            ("std", true),
        ]
        .into_iter()
        .zip(rust)
        {
            if got.clone().map_err(|_| ()) != expected(kind, optional) {
                mismatches.push(format!(
                    "{input} into {kind}{}: Java {by_handler}, this port {got:?}",
                    if optional { " (optional)" } else { "" }
                ));
            }
        }
        differences += KNOWN_DIFFERENCES
            .iter()
            .filter(|(i, ..)| i == input)
            .count();
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    assert_eq!(
        differences,
        KNOWN_DIFFERENCES.len(),
        "each known difference is in the inputs"
    );
}

/// The durations this port writes for the twins, with the type it writes each with.
fn rust_cases() -> Vec<(i128, &'static str)> {
    let mut cases: Vec<(i128, &str)> = [
        0,
        1_500_000_000,
        -1_500_000_000,
        -500_000_000,
        -3_600_500_000_000,
        93_784_000_005_000,
        1,
        1_000,
        -1,
        -1_000,
        31_536_000 * NANOS,
        -86_400 * NANOS + 1,
    ]
    .into_iter()
    .map(|n| (n, "delta"))
    .collect();
    cases.push((delta_nanos(TimeDelta::MAX), "delta"));
    cases.push((delta_nanos(TimeDelta::MIN), "delta"));
    // Past TimeDelta, up to Java's 2^63 seconds.
    cases.push((i128::from(i64::MAX) * NANOS + 999_999_999, "std"));
    cases.push((i128::from(i64::MAX) * NANOS, "std"));
    // And 500 more, by a fixed xorshift.
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..500 {
        let seconds = match i % 4 {
            0 => (next() % 200) as i128 - 100,
            1 => (next() % 20_000_000) as i128 - 10_000_000,
            2 => (next() % 18_000_000_000_000_000) as i128 - 9_000_000_000_000_000,
            _ => (next() % 100_000) as i128 * 60 - 3_000_000,
        };
        let nanos = match i % 3 {
            0 => 0,
            1 => (next() % 1_000_000) as i128 * 1_000,
            _ => (next() % 1_000_000_000) as i128,
        };
        cases.push((seconds * NANOS + nanos, "delta"));
    }
    cases
}

/// This port's text for a case.
fn rust_text(nanos: i128, kind: &str) -> String {
    let json = match kind {
        "delta" => ekbatan::json::to_string(&Delta {
            value: delta(nanos).unwrap(),
        }),
        _ => ekbatan::json::to_string(&Std {
            value: std_duration(nanos).unwrap(),
        }),
    }
    .unwrap();
    json["{\"value\":".len()..json.len() - 1].to_owned()
}

fn parts(nanos: i128) -> String {
    format!("{},{}", nanos.div_euclid(NANOS), nanos.rem_euclid(NANOS))
}

#[test]
fn rust_text_for_the_twins() {
    let lines: Vec<String> = rust_cases()
        .into_iter()
        .map(|(nanos, kind)| format!("{}\t{}", parts(nanos), rust_text(nanos, kind)))
        .collect();
    if let Ok(dir) = std::env::var("DURATIONS_TWINS_OUT")
        && !dir.is_empty()
    {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/rust.durations.txt"), lines.join("\n") + "\n").unwrap();
    }
    // What Java was given is what this port writes today.
    let given: Vec<String> = java_lines("rust")
        .into_iter()
        .map(|line| format!("{}\t{}", line[0], line[1]))
        .collect();
    assert_eq!(
        given, lines,
        "this port's text changed: run scripts/durations-twins/run.sh --record"
    );
}

#[test]
fn java_reads_this_port_s_text_as_the_same_durations() {
    let lines = java_lines("rust");
    assert_eq!(lines.len(), rust_cases().len());
    for line in &lines {
        assert_eq!(nanos_of(&line[2]), nanos_of(&line[0]), "{line:?}");
    }
}

#[test]
fn python_reads_this_port_s_text_to_the_microsecond() {
    let path = format!("{}/python.durations.txt", dir());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(lines.len(), rust_cases().len());
    // Python's timedelta holds 999,999,999 days either way.
    let most = 999_999_999 * 86_400 * NANOS;
    let mut cut = 0;
    for line in &lines {
        let nanos = nanos_of(line[0]);
        assert_eq!(line[1], rust_text_of(line[0]), "{line:?}");
        if nanos.abs() > most {
            assert!(line[2].starts_with("REFUSED"), "{line:?}");
            continue;
        }
        // Each part keeps its microseconds, the nanoseconds past them dropped: toward zero.
        let micros = nanos / 1_000;
        assert_eq!(line[2].parse::<i128>().unwrap(), micros, "{line:?}");
        if micros * 1_000 != nanos {
            cut += 1;
        }
    }
    assert!(cut > 100, "{cut}");
    // 1 ns is 0 there.
    assert!(lines.iter().any(|l| l[0] == "0,1" && l[2] == "0"));
}

fn rust_text_of(parts: &str) -> String {
    let nanos = nanos_of(parts);
    let kind = rust_cases()
        .into_iter()
        .find(|(n, _)| *n == nanos)
        .unwrap()
        .1;
    rust_text(nanos, kind)
}
