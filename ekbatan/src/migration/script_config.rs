//! A migration's own settings: Flyway's `V1__name.sql.conf` beside the file
//! (`SqlScriptMetadata`), read as Flyway reads it.

use super::placeholders::Placeholders;

/// What a `.sql.conf` file says; `None` where it says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScriptConfig {
    pub execute_in_transaction: Option<bool>,
    pub placeholder_replacement: Option<bool>,
}

impl ScriptConfig {
    /// Reads a `.sql.conf` file, its placeholders filled in first as Flyway does. Keys:
    /// `executeInTransaction`, `placeholderReplacement` (`true` or `false`, in any case),
    /// `encoding` (only UTF-8 is read here) and `shouldExecute` (Flyway Teams'); any other key
    /// is refused with Flyway's message.
    pub(crate) fn parse(
        text: &str,
        placeholders: &Placeholders,
        file: &str,
    ) -> Result<ScriptConfig, String> {
        let text = placeholders.replace(text).map_err(|e| e.message)?;
        let mut properties = properties(&text);
        let execute_in_transaction = remove_boolean(&mut properties, "executeInTransaction")?;
        if let Some(encoding) = remove(&mut properties, "encoding") {
            let normalized = encoding.to_ascii_uppercase().replace('-', "");
            if normalized != "UTF8" {
                return Err(format!(
                    "{file} sets encoding={encoding}: migrations are read as UTF-8 only"
                ));
            }
        }
        let placeholder_replacement = remove_boolean(&mut properties, "placeholderReplacement")?;
        if remove(&mut properties, "shouldExecute").is_some() {
            // Flyway's open-source edition: "Upgrade required: shouldExecute is not supported
            // by OSS.". ekbatan-rs has no edition to upgrade to.
            return Err(
                "shouldExecute is not supported: a Flyway Teams feature, not built in ekbatan-rs."
                    .to_owned(),
            );
        }
        if !properties.is_empty() {
            let mut keys: Vec<&str> = properties.iter().map(|(key, _)| key.as_str()).collect();
            keys.sort_unstable();
            let word = if keys.len() == 1 {
                "property"
            } else {
                "properties"
            };
            return Err(format!(
                "Unknown configuration {word}: {}. Please check your script config files",
                keys.join(",")
            ));
        }
        Ok(ScriptConfig {
            execute_in_transaction,
            placeholder_replacement,
        })
    }
}

fn remove(properties: &mut Vec<(String, String)>, key: &str) -> Option<String> {
    let mut found = None;
    properties.retain(|(k, v)| {
        if k == key {
            found = Some(v.clone());
            false
        } else {
            true
        }
    });
    found
}

/// Flyway's `ConfigUtils.removeBoolean`.
fn remove_boolean(
    properties: &mut Vec<(String, String)>,
    key: &str,
) -> Result<Option<bool>, String> {
    match remove(properties, key) {
        None => Ok(None),
        Some(value) if value.eq_ignore_ascii_case("true") => Ok(Some(true)),
        Some(value) if value.eq_ignore_ascii_case("false") => Ok(Some(false)),
        Some(value) => Err(format!(
            "Invalid value for {key} (should be either true or false): {value}"
        )),
    }
}

/// The `key=value` pairs of a Java properties file as Flyway's `loadConfigurationFromString`
/// reads one: each line trimmed; `#` and `!` lines are comments; a key ends at `=`, `:` or a
/// blank; a backslash is kept as written, except one ending a line followed by a line with
/// something on it, which joins the two; a later key wins.
fn properties(text: &str) -> Vec<(String, String)> {
    let text = text.replace("\r\n", "\n");
    let raw: Vec<&str> = text.split('\n').collect();
    let mut lines: Vec<String> = Vec::new();
    let mut joined: Option<String> = None;
    for (index, line) in raw.iter().enumerate() {
        let trimmed = line.trim();
        let continues = trimmed.ends_with('\\')
            && raw
                .get(index + 1)
                .is_some_and(|next| !next.is_empty() && !is_flyway_property(next));
        let part = if continues {
            &trimmed[..trimmed.len() - 1]
        } else {
            trimmed
        };
        let current = match joined.take() {
            Some(mut so_far) => {
                so_far.push_str(part.trim_start());
                so_far
            }
            None => part.to_owned(),
        };
        if continues {
            joined = Some(current);
        } else {
            lines.push(current);
        }
    }
    if let Some(rest) = joined {
        lines.push(rest);
    }
    let mut properties: Vec<(String, String)> = Vec::new();
    for line in lines {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let key_end = line
            .find(['=', ':', ' ', '\t', '\u{c}'])
            .unwrap_or(line.len());
        let key = &line[..key_end];
        let mut rest = line[key_end..].trim_start_matches([' ', '\t', '\u{c}']);
        if let Some(stripped) = rest.strip_prefix(['=', ':']) {
            rest = stripped.trim_start_matches([' ', '\t', '\u{c}']);
        }
        properties.retain(|(k, _)| k != key);
        properties.push((key.to_owned(), rest.to_owned()));
    }
    properties
}

/// Flyway's look-ahead for a line that is a property of its own (`flyway.x=...`), not the rest
/// of the one before.
fn is_flyway_property(line: &str) -> bool {
    let multiline_boolean =
        !line.starts_with("shouldExecute") && (line.contains("==") || line.contains("!="));
    line.trim().starts_with("flyway.") && line.contains('=') && !multiline_boolean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<ScriptConfig, String> {
        ScriptConfig::parse(text, &Placeholders::new("${", "}", ":"), "V1__x.sql.conf")
    }

    #[test]
    fn execute_in_transaction() {
        assert_eq!(
            parse("executeInTransaction=false").unwrap(),
            ScriptConfig {
                execute_in_transaction: Some(false),
                placeholder_replacement: None,
            }
        );
        assert_eq!(
            parse("  executeInTransaction : TRUE  \n")
                .unwrap()
                .execute_in_transaction,
            Some(true)
        );
        assert_eq!(
            parse("executeInTransaction false")
                .unwrap()
                .execute_in_transaction,
            Some(false)
        );
        assert_eq!(parse("").unwrap(), ScriptConfig::default());
        assert_eq!(
            parse("# a comment\n! another\n\nplaceholderReplacement=false\r\n").unwrap(),
            ScriptConfig {
                execute_in_transaction: None,
                placeholder_replacement: Some(false),
            }
        );
    }

    #[test]
    fn flyways_refusals() {
        assert_eq!(
            parse("executeInTransaction=no").unwrap_err(),
            "Invalid value for executeInTransaction (should be either true or false): no"
        );
        assert_eq!(
            parse("executeInTransactions=false").unwrap_err(),
            "Unknown configuration property: executeInTransactions. Please check your script \
             config files"
        );
        assert_eq!(
            parse("b=1\na=2").unwrap_err(),
            "Unknown configuration properties: a,b. Please check your script config files"
        );
        assert_eq!(
            parse("shouldExecute=true").unwrap_err(),
            "shouldExecute is not supported: a Flyway Teams feature, not built in ekbatan-rs."
        );
        assert!(
            parse("encoding=ISO-8859-1")
                .unwrap_err()
                .contains("UTF-8 only")
        );
        assert_eq!(parse("encoding=utf-8").unwrap(), ScriptConfig::default());
        assert_eq!(parse("encoding=UTF8").unwrap(), ScriptConfig::default());
    }

    /// A key appearing twice: the later one wins, as in `java.util.Properties`.
    #[test]
    fn a_later_key_wins() {
        assert_eq!(
            parse("executeInTransaction=true\nexecuteInTransaction=false")
                .unwrap()
                .execute_in_transaction,
            Some(false)
        );
    }

    /// Values get the migration's placeholders, as Flyway reads the file through them.
    #[test]
    fn placeholders_are_filled_in() {
        let mut placeholders = Placeholders::new("${", "}", ":");
        placeholders.insert("tx", "false");
        assert_eq!(
            ScriptConfig::parse("executeInTransaction=${tx}", &placeholders, "f")
                .unwrap()
                .execute_in_transaction,
            Some(false)
        );
    }

    #[test]
    fn a_value_continued_on_the_next_line() {
        assert_eq!(
            properties("a=one \\\n   two\nb=3"),
            vec![
                ("a".to_owned(), "one two".to_owned()),
                ("b".to_owned(), "3".to_owned())
            ]
        );
        // A backslash before an empty line is kept.
        assert_eq!(
            properties("a=x\\\n\nb=1"),
            vec![
                ("a".to_owned(), "x\\".to_owned()),
                ("b".to_owned(), "1".to_owned())
            ]
        );
    }
}
