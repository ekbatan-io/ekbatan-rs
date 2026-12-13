//! Flyway's placeholders: `${name}` in a migration filled in from the settings, as its
//! `PlaceholderReplacingReader` does it, quirks and all.

use std::collections::HashMap;

/// The placeholders and how they are written: Flyway's `placeholders`, `placeholderPrefix`
/// (`${`), `placeholderSuffix` (`}`) and `placeholderSeparator` (`:`, which joins the built-in
/// `flyway:` ones).
#[derive(Clone, Debug)]
pub(crate) struct Placeholders {
    prefix: Vec<char>,
    suffix: Vec<char>,
    separator: String,
    /// Names lower-cased: a placeholder is found in any case.
    values: HashMap<String, String>,
}

/// A placeholder that can't be filled in: Flyway's message, and where in the text it starts
/// (a character count), for the parser to place the error.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PlaceholderError {
    pub message: String,
    pub at: usize,
}

impl Placeholders {
    pub(crate) fn new(prefix: &str, suffix: &str, separator: &str) -> Placeholders {
        Placeholders {
            prefix: prefix.chars().collect(),
            suffix: suffix.chars().collect(),
            separator: separator.to_owned(),
            values: HashMap::new(),
        }
    }

    /// Adds one; a later value for the same name (in any case) wins.
    pub(crate) fn insert(&mut self, name: &str, value: &str) {
        self.values.insert(name.to_lowercase(), value.to_owned());
    }

    /// Adds one of Flyway's built-in placeholders, `flyway:<name>` with the configured
    /// separator.
    pub(crate) fn insert_builtin(&mut self, name: &str, value: &str) {
        let name = format!("flyway{}{name}", self.separator);
        self.insert(&name, value);
    }

    pub(crate) fn remove_builtin(&mut self, name: &str) {
        let name = format!("flyway{}{name}", self.separator).to_lowercase();
        self.values.remove(&name);
    }

    /// The text with every placeholder filled in, or the first one that has no value.
    ///
    /// As Flyway's reader: the text is read ahead only as far as it matches the prefix, and what
    /// was read ahead without matching it is passed on without being looked at again (so
    /// `$${a}` is left as it is); a placeholder runs to the first suffix after the prefix; a
    /// value is not searched for placeholders itself.
    pub(crate) fn replace(&self, text: &str) -> Result<String, PlaceholderError> {
        let input: Vec<char> = text.chars().collect();
        let prefix = &self.prefix;
        let suffix = &self.suffix;
        let mut out = String::with_capacity(text.len());
        let mut next = 0;
        while next < input.len() {
            // Read ahead while the characters read match the start of the prefix.
            let start = next;
            let mut buffer = 0;
            loop {
                if next >= input.len() {
                    break;
                }
                next += 1;
                buffer += 1;
                let matched = input[start..start + buffer] == prefix[..buffer.min(prefix.len())];
                if !(buffer < prefix.len() && matched) {
                    break;
                }
            }
            if prefix.is_empty() || input[start..start + buffer] != prefix[..] {
                // Not a placeholder: what was read is passed on as it is.
                out.extend(&input[start..start + buffer]);
                continue;
            }
            // The placeholder's name: up to and including the first suffix.
            let name_start = next;
            loop {
                if next >= input.len() {
                    break;
                }
                next += 1;
                if input[name_start..next].ends_with(suffix) {
                    break;
                }
            }
            let name_end = next.saturating_sub(suffix.len()).max(name_start);
            let name: String = input[name_start..name_end].iter().collect();
            match self.values.get(&name.to_lowercase()) {
                Some(value) => out.push_str(value),
                None => {
                    let shown = format!(
                        "{}{name}{}",
                        prefix.iter().collect::<String>(),
                        suffix.iter().collect::<String>()
                    );
                    let message = if name.starts_with(&format!("flyway{}", self.separator)) {
                        format!("Failed to populate value for default placeholder: {shown}")
                    } else {
                        format!(
                            "No value provided for placeholder: {shown}.  Check your configuration!"
                        )
                    };
                    return Err(PlaceholderError { message, at: start });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `PlaceholderReplacerSmallTest`, as 13.10.3's reader answers it (13.10.3
    //! stops at the first placeholder with no value, and words its message so).
    use super::*;

    const TEST_STR: &str = "No ${placeholder} #[left] to ${replace}";

    fn placeholders(prefix: &str, suffix: &str, values: &[(&str, &str)]) -> Placeholders {
        let mut placeholders = Placeholders::new(prefix, suffix, ":");
        for (name, value) in values {
            placeholders.insert(name, value);
        }
        placeholders
    }

    /// `PlaceholderReplacerSmallTest.antStylePlaceholders`
    #[test]
    fn ant_style_placeholders() {
        let placeholders = placeholders(
            "${",
            "}",
            &[
                ("placeholder", "value"),
                ("replace", "be replaced"),
                ("dummy", "shouldNotAppear"),
            ],
        );
        assert_eq!(
            placeholders.replace(TEST_STR).unwrap(),
            "No value #[left] to be replaced"
        );
    }

    /// `PlaceholderReplacerSmallTest.exoticPlaceholders`
    #[test]
    fn exotic_placeholders() {
        let placeholders = placeholders("#[", "]", &[("left", "right")]);
        assert_eq!(
            placeholders.replace(TEST_STR).unwrap(),
            "No ${placeholder} right to ${replace}"
        );
    }

    /// `PlaceholderReplacerSmallTest.issue725RegexNPE`
    #[test]
    fn regex_characters_and_empty_values() {
        let placeholders = placeholders("$[", "]", &[("database", "abc"), ("useLocal", "")]);
        let input = "INSERT INTO `source` VALUES (138, 'Source DN', 'Source DN', now(), NULL);\n\
                     INSERT INTO `source_location` (`id`, `url`, `active`, `type`, `source_id`, \
                     `m_created`, `m_modified`) VALUES \n(386, \
                     'http://someUrl.si/feed/?cat=32,7,10,9,64&amp;feed=rss2&amp;tag__not_in=77', \
                     1, 'news', 138, now(), NULL);";
        assert_eq!(placeholders.replace(input).unwrap(), input);
    }

    /// `PlaceholderReplacerSmallTest.unmatchedPlaceholders`, with 13.10.3's message.
    #[test]
    fn unmatched_placeholders() {
        let placeholders = placeholders("#[", "]", &[]);
        assert_eq!(
            placeholders.replace(TEST_STR).unwrap_err().message,
            "No value provided for placeholder: #[left].  Check your configuration!"
        );
    }

    /// `PlaceholderReplacerSmallTest.unmatchedPlaceholdersWithMultipleOccurences`: 13.10.3
    /// names the first one only.
    #[test]
    fn unmatched_placeholders_with_multiple_occurrences() {
        let placeholders = placeholders("${", "}", &[]);
        let error = placeholders
            .replace(&format!("{TEST_STR}{TEST_STR}"))
            .unwrap_err();
        assert_eq!(
            error.message,
            "No value provided for placeholder: ${placeholder}.  Check your configuration!"
        );
        assert_eq!(error.at, 3);
    }

    /// `PlaceholderReplacerSmallTest.noPlaceholders`: with nothing to fill in, an empty map
    /// leaves text without placeholders alone.
    #[test]
    fn no_placeholders() {
        let placeholders = placeholders("${", "}", &[]);
        assert_eq!(
            placeholders.replace("No #[left] here").unwrap(),
            "No #[left] here"
        );
    }

    #[test]
    fn names_are_found_in_any_case() {
        let placeholders = placeholders("${", "}", &[("TableName", "wallets")]);
        assert_eq!(
            placeholders.replace("SELECT * FROM ${tablename}").unwrap(),
            "SELECT * FROM wallets"
        );
    }

    #[test]
    fn a_built_in_placeholder_without_a_value() {
        let mut placeholders = placeholders("${", "}", &[]);
        placeholders.insert_builtin("user", "postgres");
        assert_eq!(placeholders.replace("${flyway:user}").unwrap(), "postgres");
        assert_eq!(
            placeholders
                .replace("${flyway:nothing}")
                .unwrap_err()
                .message,
            "Failed to populate value for default placeholder: ${flyway:nothing}"
        );
    }

    /// Flyway's reader passes on what it read ahead without looking at it again.
    #[test]
    fn read_ahead_quirks() {
        let placeholders = placeholders("${", "}", &[("a", "X")]);
        assert_eq!(placeholders.replace("$${a}").unwrap(), "$${a}");
        assert_eq!(placeholders.replace("$ ${a}").unwrap(), "$ X");
        assert_eq!(placeholders.replace("${a}${a}").unwrap(), "XX");
        // A value is not searched again.
        let nested = self::placeholders("${", "}", &[("a", "${b}")]);
        assert_eq!(nested.replace("${a}").unwrap(), "${b}");
    }

    #[test]
    fn a_placeholder_left_open_at_the_end() {
        let placeholders = placeholders("${", "}", &[]);
        assert!(placeholders.replace("SELECT '${abc").is_err());
        assert_eq!(placeholders.replace("SELECT $").unwrap(), "SELECT $");
    }
}
