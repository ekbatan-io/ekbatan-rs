//! Flyway's `ResourceNameParser` and `ResourceNameValidator`: what a migration's file name says.

/// What a file name's prefix makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameKind {
    /// `V1__name.sql`
    Versioned,
    /// `R__name.sql`
    Repeatable,
    /// `B1__name.sql`: Flyway's baseline migration, run instead of the versions up to it on an
    /// empty database.
    Baseline,
    /// `beforeMigrate.sql` and the other events: Flyway's SQL callbacks.
    Callback,
}

impl NameKind {
    fn is_versioned(self) -> bool {
        matches!(self, NameKind::Versioned | NameKind::Baseline)
    }
}

/// Flyway's callback events, each a file-name prefix (`Event.getId()`).
pub(crate) const CALLBACK_EVENTS: &[&str] = &[
    "beforeClean",
    "afterClean",
    "afterCleanError",
    "beforeMigrate",
    "beforeEachMigrate",
    "beforeEachMigrateStatement",
    "afterEachMigrateStatement",
    "afterEachMigrateStatementError",
    "afterEachMigrate",
    "afterEachMigrateError",
    "beforeRepeatables",
    "afterVersioned",
    "afterMigrateApplied",
    "afterMigrate",
    "afterMigrateError",
    "beforeUndo",
    "beforeEachUndo",
    "beforeEachUndoStatement",
    "afterEachUndoStatement",
    "afterEachUndoStatementError",
    "afterEachUndo",
    "afterEachUndoError",
    "afterUndo",
    "afterUndoError",
    "beforeValidate",
    "afterValidate",
    "afterValidateError",
    "beforeBaseline",
    "afterBaseline",
    "afterBaselineError",
    "beforeRepair",
    "afterRepair",
    "afterRepairError",
    "beforeInfo",
    "afterInfo",
    "afterInfoError",
    "afterMigrateOperationFinish",
    "afterInfoOperationFinish",
    "afterCleanOperationFinish",
    "afterValidateOperationFinish",
    "afterUndoOperationFinish",
    "afterRepairOperationFinish",
    "afterBaselineOperationFinish",
    "afterReportGenerated",
    "createSchema",
    "beforeCreateSchema",
    "beforeConnect",
    "afterConnect",
];

/// How migrations are named: Flyway's `sqlMigrationPrefix` (`V`),
/// `repeatableSqlMigrationPrefix` (`R`), `baselineMigrationPrefix` (`B`),
/// `sqlMigrationSeparator` (`__`) and `sqlMigrationSuffixes` (`.sql`).
#[derive(Clone, Debug)]
pub(crate) struct NameRules {
    pub versioned_prefix: String,
    pub repeatable_prefix: String,
    pub baseline_prefix: String,
    pub separator: String,
    pub suffixes: Vec<String>,
}

impl Default for NameRules {
    fn default() -> Self {
        NameRules {
            versioned_prefix: "V".to_owned(),
            repeatable_prefix: "R".to_owned(),
            baseline_prefix: "B".to_owned(),
            separator: "__".to_owned(),
            suffixes: vec![".sql".to_owned()],
        }
    }
}

/// A file name read: its prefix, what that makes it, the version as written (`""` for none)
/// and the description (`_` read as a space).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResourceName {
    pub prefix: String,
    pub kind: NameKind,
    pub version: String,
    pub description: String,
    pub suffix: String,
}

impl NameRules {
    /// The prefixes, longest first, as Flyway sorts them (so `afterMigrateError` is found before
    /// `afterMigrate`).
    fn prefixes(&self) -> Vec<(&str, NameKind)> {
        let mut prefixes = vec![
            (self.versioned_prefix.as_str(), NameKind::Versioned),
            (self.repeatable_prefix.as_str(), NameKind::Repeatable),
        ];
        prefixes.extend(
            CALLBACK_EVENTS
                .iter()
                .map(|event| (*event, NameKind::Callback)),
        );
        prefixes.push((self.baseline_prefix.as_str(), NameKind::Baseline));
        prefixes.sort_by_key(|(prefix, _)| std::cmp::Reverse(java_length(prefix)));
        prefixes
    }

    /// Flyway's `ResourceNameParser.parse`: the name read, or Flyway's message for why it isn't
    /// a migration's name.
    pub(crate) fn parse(&self, file_name: &str) -> Result<ResourceName, String> {
        let (name, suffix) = self.strip_suffix(file_name);
        let Some((prefix, kind)) = self
            .prefixes()
            .into_iter()
            .find(|(prefix, _)| name.starts_with(prefix))
        else {
            return Err(format!("Unrecognised migration name format: {file_name}"));
        };
        let rest = &name[prefix.len()..];
        let (version, raw_description) = match rest.find(self.separator.as_str()) {
            Some(index) => (&rest[..index], &rest[index + self.separator.len()..]),
            None => (rest, ""),
        };
        let example = if raw_description.is_empty() {
            "description"
        } else {
            raw_description
        };
        if !kind.is_versioned() {
            if !version.is_empty() {
                return Err(format!(
                    "Invalid repeatable migration / callback name format: {file_name} (It cannot \
                     contain a version and should look like this: {prefix}{}{example}{suffix})",
                    self.separator
                ));
            }
        } else if version.is_empty() {
            return Err(format!(
                "Invalid versioned migration name format: {file_name} (It must contain a version \
                 and should look like this: {prefix}1.2{}{example}{suffix})",
                self.separator
            ));
        } else if super::version::MigrationVersion::parse(version).is_err() {
            // Flyway also takes `latest`, `current` and `next` here, then can't read the
            // history row back; they are refused as any other word is.
            return Err(format!(
                "Invalid versioned migration name format: {file_name} (could not recognise \
                 version number {version})"
            ));
        }
        Ok(ResourceName {
            prefix: prefix.to_owned(),
            kind,
            version: version.to_owned(),
            description: raw_description.replace('_', " "),
            suffix: suffix.to_owned(),
        })
    }

    /// The first suffix the name ends with, in any case.
    fn strip_suffix<'a>(&self, name: &'a str) -> (&'a str, &'a str) {
        for suffix in &self.suffixes {
            if name.to_uppercase().ends_with(&suffix.to_uppercase()) && name.len() >= suffix.len() {
                let at = name.len() - suffix.len();
                if name.is_char_boundary(at) {
                    return (&name[..at], &name[at..]);
                }
            }
        }
        (name, "")
    }

    /// Flyway's `StringUtils.startsAndEndsWith`: the file name starts with `prefix` (when there
    /// is one) and ends with a suffix in any case, with something between.
    pub(crate) fn starts_and_ends_with(&self, file_name: &str, prefix: &str) -> bool {
        if !prefix.is_empty() && !file_name.starts_with(prefix) {
            return false;
        }
        self.suffixes.iter().any(|suffix| {
            file_name.to_uppercase().ends_with(&suffix.to_uppercase())
                && java_length(file_name) > java_length(prefix) + java_length(suffix)
        })
    }

    /// Flyway's `ResourceNameValidator`: the messages for every `.sql` file whose name isn't a
    /// migration's.
    pub(crate) fn invalid_names<'a>(
        &self,
        file_names: impl IntoIterator<Item = &'a str>,
    ) -> Vec<String> {
        file_names
            .into_iter()
            .filter(|name| self.starts_and_ends_with(name, ""))
            .filter_map(|name| self.parse(name).err())
            .collect()
    }
}

/// A string's length as Java counts it (UTF-16 units).
pub(crate) fn java_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Java's `String.compareTo`: by UTF-16 units.
pub(crate) fn java_compare(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `MigrationInfoHelperSmallTest` and `SqlMigrationResolverSmallTest` name
    //! cases, with 13.10.3's `ResourceNameParser` and its messages.
    use super::*;

    fn rules() -> NameRules {
        NameRules::default()
    }

    fn parse(name: &str) -> ResourceName {
        rules().parse(name).unwrap()
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionNoDescription`
    #[test]
    fn extract_schema_version_no_description() {
        let name = parse("V9_4.sql");
        assert_eq!(name.version, "9_4");
        assert_eq!(name.description, "");
        assert_eq!(name.kind, NameKind::Versioned);
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionDefaults`
    #[test]
    fn extract_schema_version_defaults() {
        let name = parse("V9_4__EmailAxel.sql");
        assert_eq!(name.version, "9_4");
        assert_eq!(name.description, "EmailAxel");
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionCustomSeparator`
    #[test]
    fn extract_schema_version_custom_separator() {
        let rules = NameRules {
            separator: "-".to_owned(),
            ..NameRules::default()
        };
        let name = rules.parse("V9_4-EmailAxel.sql").unwrap();
        assert_eq!(name.version, "9_4");
        assert_eq!(name.description, "EmailAxel");
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithDescription`
    #[test]
    fn extract_schema_version_with_description() {
        let name = parse("V9_4__EmailAxel.sql");
        assert_eq!(name.description, "EmailAxel");
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithDescriptionWithSpaces`
    #[test]
    fn extract_schema_version_with_description_with_spaces() {
        let name = parse("V9_4__Big_jump.sql");
        assert_eq!(name.version, "9_4");
        assert_eq!(name.description, "Big jump");
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithLeadingZeroes`
    #[test]
    fn extract_schema_version_with_leading_zeroes() {
        let name = parse("V009_4__EmailAxel.sql");
        assert_eq!(name.version, "009_4");
        assert_eq!(name.description, "EmailAxel");
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithLeadingUnderscore`
    #[test]
    fn extract_schema_version_with_leading_underscore() {
        assert_eq!(
            rules().parse("V_8_0__Description.sql").unwrap_err(),
            "Invalid versioned migration name format: V_8_0__Description.sql (could not \
             recognise version number _8_0)"
        );
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithLeadingUnderscoreAndPrefix`: a
    /// prefix in another case is no prefix.
    #[test]
    fn extract_schema_version_with_leading_underscore_and_prefix() {
        assert_eq!(
            rules().parse("v_8_0__Description.sql").unwrap_err(),
            "Unrecognised migration name format: v_8_0__Description.sql"
        );
    }

    /// `MigrationInfoHelperSmallTest.extractSchemaVersionWithVUnderscorePrefix`
    #[test]
    fn extract_schema_version_with_v_underscore_prefix() {
        let rules = NameRules {
            versioned_prefix: "V_".to_owned(),
            ..NameRules::default()
        };
        let name = rules.parse("V_8_0__Description.sql").unwrap();
        assert_eq!(name.version, "8_0");
        assert_eq!(name.description, "Description");
    }

    /// `MigrationInfoHelperSmallTest.repeatableMigration`
    #[test]
    fn repeatable_migration() {
        let name = parse("R__EmailAxel.sql");
        assert_eq!(name.kind, NameKind::Repeatable);
        assert_eq!(name.version, "");
        assert_eq!(name.description, "EmailAxel");
    }

    /// `MigrationInfoHelperSmallTest.repeatableMigrationVersion`, with 13.10.3's message.
    #[test]
    fn repeatable_migration_version() {
        assert_eq!(
            rules().parse("R1__EmailAxel.sql").unwrap_err(),
            "Invalid repeatable migration / callback name format: R1__EmailAxel.sql (It cannot \
             contain a version and should look like this: R__EmailAxel.sql)"
        );
    }

    /// `MigrationInfoHelperSmallTest.versionedMigrationNoVersion`, with 13.10.3's message.
    #[test]
    fn versioned_migration_no_version() {
        assert_eq!(
            rules().parse("V__EmailAxel.sql").unwrap_err(),
            "Invalid versioned migration name format: V__EmailAxel.sql (It must contain a \
             version and should look like this: V1.2__EmailAxel.sql)"
        );
        assert_eq!(
            rules().parse("V__.sql").unwrap_err(),
            "Invalid versioned migration name format: V__.sql (It must contain a version and \
             should look like this: V1.2__description.sql)"
        );
    }

    /// `SqlMigrationResolverSmallTest.isSqlCallback`: callback names are names, of callbacks.
    #[test]
    fn is_sql_callback() {
        assert_eq!(parse("afterMigrate.sql").kind, NameKind::Callback);
        assert_eq!(parse("afterMigrate__x.sql").kind, NameKind::Callback);
        let longest = parse("afterMigrateError.sql");
        assert_eq!(longest.kind, NameKind::Callback);
        assert_eq!(longest.prefix, "afterMigrateError");
        assert_eq!(parse("beforeMigrate.SQL").suffix, ".SQL");
    }

    #[test]
    fn baseline_migrations() {
        let name = parse("B5__baseline.sql");
        assert_eq!(name.kind, NameKind::Baseline);
        assert_eq!(name.version, "5");
        assert!(rules().parse("B__x.sql").is_err());
    }

    /// Suffixes match in any case; prefixes in their own.
    #[test]
    fn suffix_in_any_case() {
        let name = parse("V1__x.SQL");
        assert_eq!(name.version, "1");
        assert_eq!(name.suffix, ".SQL");
        assert_eq!(
            rules().parse("X1__x.sql").unwrap_err(),
            "Unrecognised migration name format: X1__x.sql"
        );
    }

    #[test]
    fn versions_flyway_cannot_read() {
        for name in ["V1..1__x.sql", "V1.__x.sql", "Vabc__x.sql", "V1-2__x.sql"] {
            assert!(
                rules()
                    .parse(name)
                    .unwrap_err()
                    .contains("could not recognise version number"),
                "{name}"
            );
        }
        // A dotted version is one.
        assert_eq!(parse("V1.2.3__x.sql").version, "1.2.3");
    }

    /// Flyway's `ResourceNameValidator` reads every `.sql` file.
    #[test]
    fn invalid_names() {
        let messages = rules().invalid_names([
            "V1__ok.sql",
            "R__ok.sql",
            "notes.txt",
            "V1__x.sql.conf",
            "bad.sql",
            "R2__x.sql",
        ]);
        assert_eq!(
            messages,
            [
                "Unrecognised migration name format: bad.sql",
                "Invalid repeatable migration / callback name format: R2__x.sql (It cannot \
                 contain a version and should look like this: R__x.sql)"
            ]
        );
    }

    /// Flyway's `startsAndEndsWith`: the name must be longer than prefix and suffix together.
    #[test]
    fn starts_and_ends_with() {
        let rules = rules();
        assert!(rules.starts_and_ends_with("V1__x.sql", "V"));
        assert!(!rules.starts_and_ends_with("V.sql", "V"));
        assert!(rules.starts_and_ends_with("V1.SQL", "V"));
        assert!(!rules.starts_and_ends_with("V1__x.sql.conf", "V"));
        assert!(!rules.starts_and_ends_with("R__x.sql", "V"));
    }

    #[test]
    fn java_string_order() {
        // UTF-16 order puts U+FF5E before U+1F600, unlike UTF-8.
        assert_eq!(
            java_compare("\u{ff5e}", "\u{1f600}"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(java_compare("a", "b"), std::cmp::Ordering::Less);
    }
}
