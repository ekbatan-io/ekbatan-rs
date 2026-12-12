//! Config files: YAML, TOML or JSON, the format picked by the file's extension, as Python's
//! `config_files.py` picks it.
//!
//! Each format is turned into the same tree (`serde_json::Value`) that
//! [`EkbatanConfig::from_tree`] reads, so the keys, the `${VAR}` placeholders and every check are
//! the same in all three. A reader's own message can quote the line it stopped at, which may hold
//! a password, so only the line and the column are kept from it.

use std::path::Path;

use serde_json::{Map, Number, Value};

use super::sharding::message;
use crate::{EkbatanConfig, Error};

/// A config file's format, from its extension.
#[derive(Clone, Copy)]
pub(super) enum Format {
    Yaml,
    Toml,
    Json,
}

impl Format {
    fn of(path: &Path) -> Result<Format, Error> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        match extension.as_deref() {
            Some("yaml" | "yml") => Ok(Format::Yaml),
            Some("toml") => Ok(Format::Toml),
            Some("json") => Ok(Format::Json),
            _ => Err(Error::Config(format!(
                "{}: cannot tell the format from the extension; use .yaml, .yml, .toml or .json",
                path.display()
            ))),
        }
    }
}

impl EkbatanConfig {
    /// Reads `ekbatan` from a config file, in the format its extension names: `.yaml` or
    /// `.yml`, `.toml`, or `.json`, in any letter case. Placeholders are filled from the
    /// process environment. Every error names the file, and none shows a value from it.
    pub fn load(path: impl AsRef<Path>) -> Result<EkbatanConfig, Error> {
        EkbatanConfig::load_with_env(path, &|name| std::env::var(name).ok())
    }

    /// As [`EkbatanConfig::load`], with the variables looked up in `env` instead of the process
    /// environment (a test, a secrets store).
    pub fn load_with_env(
        path: impl AsRef<Path>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<EkbatanConfig, Error> {
        let path = path.as_ref();
        read(path, Format::of(path)?, env)
    }
}

/// The file at `path`, read as `format`.
pub(super) fn read(
    path: &Path,
    format: Format,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<EkbatanConfig, Error> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::Config(format!("can't read {}: {e}", path.display())))?;
    let root = match format {
        Format::Yaml => yaml(&text),
        Format::Toml => toml(&text),
        Format::Json => json(&text),
    }
    .map_err(|problem| Error::Config(format!("{} {problem}", path.display())))?;
    EkbatanConfig::from_tree_with_env(&root, env)
        .map_err(|e| Error::Config(format!("{}: {}", path.display(), message(e))))
}

fn json(text: &str) -> Result<Value, String> {
    // serde_json's message gives a line and column, never the text there.
    serde_json::from_str(text).map_err(|e| {
        format!(
            "is not valid JSON (line {}, column {})",
            e.line(),
            e.column()
        )
    })
}

/// YAML 1.2, read by serde-saphyr, with:
/// - no snippet of the file in its messages (it would show the line, perhaps a password);
/// - only `true` and `false` as booleans: `yes`, `no`, `on`, `off` stay text, as do numbers
///   written with a leading zero (`0123`), so a password or a PIN keeps its text;
/// - a key given twice refused, as Spring refuses it;
/// - merge keys (`<<: *defaults`) applied, as Spring applies them;
/// - its limits on alias expansion, so a few lines cannot expand to millions of nodes.
fn yaml(text: &str) -> Result<Value, String> {
    let options = serde_saphyr::options! {
        with_snippet: false,
        strict_booleans: true,
        leading_zero_numbers_as_strings: true,
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
        merge_keys: serde_saphyr::MergeKeyPolicy::Merge,
    };
    let mut documents =
        serde_saphyr::from_multiple_with_options::<Value>(text, options).map_err(|e| {
            match e.location() {
                Some(at) => format!(
                    "is not valid YAML (line {}, column {})",
                    at.line(),
                    at.column()
                ),
                None => "is not valid YAML".to_owned(),
            }
        })?;
    match documents.len() {
        // An empty file, or comments only: no ekbatan section, said as for any other file.
        0 => Ok(Value::Object(Map::new())),
        1 => Ok(documents.remove(0)),
        n => Err(format!(
            "holds {n} YAML documents (split by ---); the ekbatan section is read from a file of one"
        )),
    }
}

/// TOML 1.1. A date or a time becomes its text, and a float with no JSON number (an infinity,
/// NaN) its TOML text, which the key's own check then refuses.
fn toml(text: &str) -> Result<Value, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| match e.span() {
        Some(span) => {
            let (line, column) = line_and_column(text, span.start);
            format!("is not valid TOML (line {line}, column {column})")
        }
        None => "is not valid TOML".to_owned(),
    })?;
    Ok(toml_table(table))
}

fn toml_table(table: toml::Table) -> Value {
    Value::Object(
        table
            .into_iter()
            .map(|(key, value)| (key, toml_value(value)))
            .collect(),
    )
}

fn toml_value(value: toml::Value) -> Value {
    match value {
        toml::Value::String(text) => Value::String(text),
        toml::Value::Integer(number) => Value::Number(number.into()),
        toml::Value::Float(number) => Number::from_f64(number)
            .map_or_else(|| Value::String(number.to_string()), Value::Number),
        toml::Value::Boolean(flag) => Value::Bool(flag),
        toml::Value::Datetime(when) => Value::String(when.to_string()),
        toml::Value::Array(items) => Value::Array(items.into_iter().map(toml_value).collect()),
        toml::Value::Table(table) => toml_table(table),
    }
}

/// The 1-based line and column (in characters) of a byte offset.
fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    (
        before.matches('\n').count() + 1,
        before[line_start..].chars().count() + 1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_offset_becomes_a_line_and_a_column() {
        let text = "a = 1\nb\u{e9} = \"x\n";
        assert_eq!(line_and_column(text, 0), (1, 1));
        assert_eq!(line_and_column(text, 6), (2, 1));
        // After "b\u{e9} = " (6 bytes, 5 characters): column 6.
        assert_eq!(line_and_column(text, 12), (2, 6));
        // Inside the two-byte \u{e9}: counted from its start.
        assert_eq!(line_and_column(text, 8), (2, 2));
        assert_eq!(line_and_column(text, 999), (3, 1));
    }

    #[test]
    fn the_format_comes_from_the_extension_in_any_case() {
        for (name, ok) in [
            ("a.yaml", true),
            ("a.YML", true),
            ("a.Toml", true),
            ("a.json", true),
            ("a.ini", false),
            ("a", false),
            ("a.yaml.bak", false),
        ] {
            assert_eq!(Format::of(Path::new(name)).is_ok(), ok, "{name}");
        }
        let message = Format::of(Path::new("config/app.ini"))
            .err()
            .unwrap()
            .to_string();
        assert!(
            message.contains(
                "config/app.ini: cannot tell the format from the extension; use .yaml, .yml, \
                 .toml or .json"
            ),
            "{message}"
        );
    }
}
