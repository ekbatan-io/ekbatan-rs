//! Reading the migration files: Flyway's names, the text that runs, and its checksum.

use std::borrow::Cow;
use std::cmp::Ordering;

use sha2::{Digest, Sha384};
use sqlx::migrate::{Migration, MigrationType};

use super::MigrationLocation;
use crate::Error;

/// One migration file, read and checked.
#[derive(Clone, Debug)]
pub(super) struct Script {
    /// The version; `None` for a repeatable migration (`R__<description>.sql`).
    pub version: Option<i64>,
    /// The part of the name after `__`, with `_` read as a space, as Flyway reads it.
    pub description: String,
    /// The file's name (`V0003__wallets.sql`): what the result and the logs name.
    pub script: String,
    /// Where it came from (a path, or the name built into the binary), for errors.
    pub origin: String,
    /// The text that runs: the file, less a leading byte-order mark.
    pub sql: Cow<'static, str>,
    /// What the history records of it; see [`checksum`].
    pub checksum: Vec<u8>,
    /// Every checksum a history row may hold for this file unchanged; see [`accepted_checksums`].
    pub accepted: Vec<Vec<u8>>,
    /// Run outside a transaction: `-- no-transaction` on the first line, or Flyway's
    /// `executeInTransaction=false` in a `.sql.conf` beside it.
    pub no_tx: bool,
}

impl Script {
    /// `version 3 (wallets)`, or `repeatable migration "wallet view"`.
    pub fn label(&self) -> String {
        label(self.version, &self.description)
    }

    /// Whether a history row's checksum is this file's, line endings and a byte-order mark
    /// aside.
    pub fn matches(&self, recorded: &[u8]) -> bool {
        self.accepted.iter().any(|accepted| accepted == recorded)
    }

    /// The migration as sqlx's `Migrate::apply` takes it, with this file's checksum.
    pub fn migration(&self) -> Migration {
        let sql = match &self.sql {
            Cow::Borrowed(text) => sqlx::SqlStr::from_static(text),
            Cow::Owned(text) => sqlx::SqlSafeStr::into_sql_str(sqlx::AssertSqlSafe(text.clone())),
        };
        let mut migration = Migration::new(
            self.version.expect("a versioned migration"),
            Cow::Owned(self.description.clone()),
            MigrationType::Simple,
            sql,
            self.no_tx,
        );
        // sqlx's own checksum is of the text as it is; ours does not count line endings (it is
        // the same for a file with `\n` endings, so a history sqlx wrote before stays valid).
        migration.checksum = Cow::Owned(self.checksum.clone());
        migration
    }
}

/// `version 3 (wallets)`, or `repeatable migration "wallet view"`.
pub(super) fn label(version: Option<i64>, description: &str) -> String {
    match version {
        Some(version) => format!("version {version} ({description})"),
        None => format!("repeatable migration \"{description}\""),
    }
}

/// Every migration in the locations, checked: Flyway's names, one file per version and per
/// repeatable description. Numbered files come first, by version; then the repeatable ones, by
/// description as Java compares strings.
pub(super) fn load(locations: &[MigrationLocation]) -> Result<Vec<Script>, Error> {
    // (file name, text, where it came from, Flyway's executeInTransaction=false)
    let mut files: Vec<(String, Cow<'static, str>, String, bool)> = Vec::new();
    for location in locations {
        match location {
            MigrationLocation::Dir(dir) => {
                let entries = std::fs::read_dir(dir).map_err(|e| {
                    Error::Config(format!(
                        "can't read the migration folder {}: {e}",
                        dir.display()
                    ))
                })?;
                for entry in entries {
                    let path = entry
                        .map_err(|e| Error::Config(format!("{}: {e}", dir.display())))?
                        .path();
                    if path.extension().and_then(|e| e.to_str()) != Some("sql") {
                        continue;
                    }
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or_else(|| {
                            Error::Config(format!("{} is not a UTF-8 file name", path.display()))
                        })?
                        .to_owned();
                    let text = std::fs::read_to_string(&path)
                        .map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;
                    let conf = dir.join(format!("{name}.conf"));
                    let outside_transaction = match std::fs::read_to_string(&conf) {
                        Ok(conf) => conf_says_no_transaction(&conf),
                        Err(_) => false,
                    };
                    files.push((
                        name,
                        Cow::Owned(text),
                        path.display().to_string(),
                        outside_transaction,
                    ));
                }
            }
            MigrationLocation::Embedded(embedded) => {
                for (name, text) in embedded.iter() {
                    if name.ends_with(".sql.conf") {
                        continue;
                    }
                    let outside_transaction = embedded
                        .iter()
                        .find(|(other, _)| *other == format!("{name}.conf"))
                        .is_some_and(|(_, conf)| conf_says_no_transaction(conf));
                    files.push((
                        (*name).to_owned(),
                        Cow::Borrowed(text),
                        (*name).to_owned(),
                        outside_transaction,
                    ));
                }
            }
        }
    }
    let mut scripts: Vec<Script> = Vec::new();
    for (name, text, origin, outside_transaction) in files {
        let (version, description) = parse_name(&name)?;
        if let Some(other) = scripts
            .iter()
            .find(|s| s.version == version && (version.is_some() || s.description == description))
        {
            return Err(Error::Config(match version {
                Some(version) => format!(
                    "Found more than one migration with version {version}: {} and {origin}",
                    other.origin
                ),
                None => format!(
                    "Found more than one repeatable migration with description \"{description}\": \
                     {} and {origin}",
                    other.origin
                ),
            }));
        }
        let accepted = accepted_checksums(&text);
        let sql = match text {
            Cow::Borrowed(text) => Cow::Borrowed(without_bom(text)),
            Cow::Owned(text) => Cow::Owned(without_bom(&text).to_owned()),
        };
        let no_tx = outside_transaction || sql.starts_with("-- no-transaction");
        scripts.push(Script {
            version,
            description,
            script: name,
            origin,
            checksum: accepted[0].clone(),
            accepted,
            sql,
            no_tx,
        });
    }
    scripts.sort_by(|a, b| match (a.version, b.version) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => java_order(&a.description, &b.description),
    });
    Ok(scripts)
}

/// Strings in the order Java's `String.compareTo` puts them (UTF-16 code units): capitals
/// before lower case. Flyway runs repeatable migrations in this order of their descriptions.
pub(super) fn java_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// The file's text less a leading byte-order mark, which is never meant as SQL.
fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// The text with its line endings made `\n`, and no byte-order mark.
fn normalized(text: &str) -> Cow<'_, str> {
    let text = without_bom(text);
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// SHA-384, as sqlx's checksum, of the text with its line endings made `\n`, and no byte-order
/// mark: a file checked out with Windows line endings is the same file, as it is to Flyway and
/// to ekbatan-py. A line joined to the next is still a change. For a file with `\n` endings
/// this is sqlx's own checksum, so a history sqlx wrote stays valid.
pub(super) fn checksum(text: &str) -> Vec<u8> {
    Sha384::digest(normalized(text).as_bytes()).to_vec()
}

/// [`checksum`] first, then what sqlx's checksum - of the text exactly as read - would have
/// been for the same file with `\n` or `\r\n` endings, with or without a byte-order mark: a
/// database migrated before line endings stopped counting may hold any of them.
fn accepted_checksums(text: &str) -> Vec<Vec<u8>> {
    let lf = normalized(text).into_owned();
    let crlf = lf.replace('\n', "\r\n");
    let mut accepted = vec![checksum(text)];
    for variant in [
        text.to_owned(),
        crlf.clone(),
        format!("\u{feff}{lf}"),
        format!("\u{feff}{crlf}"),
    ] {
        let digest = Sha384::digest(variant.as_bytes()).to_vec();
        if !accepted.contains(&digest) {
            accepted.push(digest);
        }
    }
    accepted
}

/// Flyway's per-script config: `executeInTransaction=false` runs the script outside a
/// transaction.
fn conf_says_no_transaction(conf: &str) -> bool {
    conf.lines().any(|line| {
        line.split_once('=').is_some_and(|(key, value)| {
            key.trim() == "executeInTransaction" && value.trim().eq_ignore_ascii_case("false")
        })
    })
}

/// `V0001__create_wallets.sql` -> (Some(1), "create wallets"), `R__wallet_view.sql` ->
/// (None, "wallet view"), as Flyway reads them. Only whole-number versions: sqlx keeps a version
/// as one integer.
pub(super) fn parse_name(name: &str) -> Result<(Option<i64>, String), Error> {
    let invalid = |why: &str| {
        Error::Config(format!(
            "migration file {name:?} {why}: name it V<number>__<description>.sql, as \
             V0001__create_wallets.sql, or R__<description>.sql for a repeatable migration"
        ))
    };
    let stem = name
        .strip_suffix(".sql")
        .ok_or_else(|| invalid("is not a .sql file"))?;
    if let Some(description) = stem.strip_prefix("R__") {
        return Ok((None, description.replace('_', " ")));
    }
    let rest = stem
        .strip_prefix('V')
        .ok_or_else(|| invalid("doesn't start with V or R__ (undo migrations aren't supported)"))?;
    let (version, description) = rest
        .split_once("__")
        .ok_or_else(|| invalid("has no __ between version and description"))?;
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("has a version that isn't a whole number"));
    }
    let version: i64 = version
        .parse()
        .map_err(|_| invalid("has a version too large"))?;
    Ok((Some(version), description.replace('_', " ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flyway_names_are_read_as_flyway_reads_them() {
        assert_eq!(
            parse_name("V0001__eventlog.sql").unwrap(),
            (Some(1), "eventlog".to_owned())
        );
        assert_eq!(
            parse_name("V12__create_wallet_table.sql").unwrap(),
            (Some(12), "create wallet table".to_owned())
        );
        assert_eq!(
            parse_name("R__wallet_view.sql").unwrap(),
            (None, "wallet view".to_owned())
        );
        assert_eq!(parse_name("V2__.sql").unwrap(), (Some(2), String::new()));
        assert_eq!(parse_name("R__.sql").unwrap(), (None, String::new()));
        for bad in [
            "V1_1__x.sql",
            "V1.1__x.sql",
            "R1__view.sql",
            "U1__undo.sql",
            "V1_x.sql",
            "V__x.sql",
            "0001_x.sql",
            "v1__x.sql",
            "afterMigrate.sql",
        ] {
            assert!(parse_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn line_endings_and_a_byte_order_mark_are_not_a_change() {
        let lf = checksum("CREATE TABLE a (x INT);\nCREATE TABLE b (y INT);\n");
        assert_eq!(
            checksum("CREATE TABLE a (x INT);\r\nCREATE TABLE b (y INT);\r\n"),
            lf
        );
        assert_eq!(
            checksum("CREATE TABLE a (x INT);\rCREATE TABLE b (y INT);\r"),
            lf
        );
        assert_eq!(
            checksum("\u{feff}CREATE TABLE a (x INT);\r\nCREATE TABLE b (y INT);\r\n"),
            lf
        );
        // A line joined to the next is a change; so is a comment.
        assert_ne!(
            checksum("CREATE TABLE a (x INT);CREATE TABLE b (y INT);\n"),
            lf
        );
        assert_ne!(
            checksum("CREATE TABLE a (x INT);\nCREATE TABLE b (y INT);\n-- note\n"),
            lf
        );
    }

    #[test]
    fn a_history_sqlx_wrote_from_any_checkout_still_matches() {
        // Before line endings stopped counting, sqlx recorded the text exactly as read.
        let lf = "CREATE TABLE a (x INT);\nCREATE TABLE b (y INT);\n";
        let crlf = lf.replace('\n', "\r\n");
        let sqlx = |text: &str| Sha384::digest(text.as_bytes()).to_vec();
        for file in [lf.to_owned(), crlf.clone(), format!("\u{feff}{lf}")] {
            let script = &load(&[MigrationLocation::Embedded(Box::leak(
                vec![("V1__a.sql", &*Box::leak(file.clone().into_boxed_str()))].into_boxed_slice(),
            ))])
            .unwrap()[0];
            for recorded in [
                lf.to_owned(),
                crlf.clone(),
                format!("\u{feff}{lf}"),
                format!("\u{feff}{crlf}"),
            ] {
                assert!(script.matches(&sqlx(&recorded)), "{file:?} vs {recorded:?}");
            }
            assert_eq!(script.checksum, sqlx(lf));
            assert!(!script.matches(&sqlx("CREATE TABLE a (x INT);\n")));
        }
    }

    #[test]
    fn the_checksum_is_sqlx_own_for_a_file_with_newline_endings() {
        // So a database sqlx migrated before keeps matching its files.
        let text = "CREATE TABLE a (x INT);\n";
        let sqlx = Migration::new(
            1,
            Cow::Borrowed("a"),
            MigrationType::Simple,
            sqlx::SqlStr::from_static(text),
            false,
        );
        assert_eq!(checksum(text), sqlx.checksum.to_vec());
    }

    #[test]
    fn repeatable_migrations_sort_as_java_compares_strings() {
        let mut names = vec!["b", "a", "B", "A", "_x", "a b"];
        names.sort_by(|a, b| java_order(a, b));
        assert_eq!(names, ["A", "B", "_x", "a", "a b", "b"]);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_no_transaction_line() {
        let scripts = load(&[MigrationLocation::Embedded(&[
            (
                "V1__index.sql",
                "\u{feff}-- no-transaction\nCREATE INDEX CONCURRENTLY i ON t (a);",
            ),
            ("V2__plain.sql", "SELECT 1;"),
            ("R__view.sql", "CREATE OR REPLACE VIEW v AS SELECT 1;"),
            ("R__View.sql", "SELECT 1;"),
            ("V3__conf.sql", "SELECT 1;"),
            ("V3__conf.sql.conf", "executeInTransaction=false\n"),
        ])])
        .unwrap();
        let summary: Vec<(Option<i64>, &str, bool)> = scripts
            .iter()
            .map(|s| (s.version, &*s.description, s.no_tx))
            .collect();
        assert_eq!(
            summary,
            [
                (Some(1), "index", true),
                (Some(2), "plain", false),
                (Some(3), "conf", true),
                (None, "View", false),
                (None, "view", false),
            ]
        );
        assert!(scripts[0].sql.starts_with("-- no-transaction"));
    }

    #[test]
    fn one_version_or_one_repeatable_description_twice_is_refused() {
        for files in [
            &[("V1__a.sql", "SELECT 1;"), ("V01__b.sql", "SELECT 1;")][..],
            &[("R__a_b.sql", "SELECT 1;"), ("R__a b.sql", "SELECT 1;")][..],
        ] {
            let refused = load(&[MigrationLocation::Embedded(Box::leak(
                files.to_vec().into_boxed_slice(),
            ))]);
            assert!(
                matches!(&refused, Err(Error::Config(m)) if m.starts_with("Found more than one")),
                "{refused:?}"
            );
        }
    }
}
