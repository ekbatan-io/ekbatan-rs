//! The one-time move of a history the releases before this one kept into Flyway's table.
//!
//! Those releases kept it in two tables: sqlx's `_sqlx_migrations` (a row per numbered
//! migration, its checksum SHA-384) and ekbatan's `_ekbatan_migrations` (a row per run of a
//! repeatable migration, and the deleted marks `repair` wrote). The first `migrate`, `repair` or
//! `baseline` under this release writes every one of their rows into `flyway_schema_history`, as
//! Flyway would have written it, under both releases' locks; `validate` and `info` show the
//! history as it will be moved, writing nothing.
//!
//! The old tables are kept, with one more row in `_sqlx_migrations`: a successful migration at
//! the highest version there is. A release before this one reads it as applied by a newer
//! release, so it still starts when it has nothing to apply (as an instance of the release
//! before does during a rolling deploy), and refuses to apply a numbered migration, which would
//! go to a table nothing reads any more.
//!
//! A checksum can't be moved as it is: the history kept SHA-384, Flyway keeps CRC-32. When the
//! file is the one that ran (the SHA-384 matches it, line endings and a byte-order mark aside,
//! as the releases before compared them), its CRC-32 is written. A numbered migration whose file
//! changed after it was applied stops the move, as it stopped those releases: `repair` moves
//! the history recording the file as it is now, as Flyway's `repair` aligns a checksum. When the
//! file is gone, or a repeatable migration's text changed since a run, or a failed migration's
//! file was edited, the checksum is left empty: Flyway then reports the missing file, runs the
//! repeatable migration again, and `repair` removes the failed row.

use chrono::NaiveDateTime;
use sha2::{Digest, Sha384};

use super::database::HistoryRow;
use super::history::{abbreviate_description, abbreviate_script};
use super::resolver::{MigrationType, ResolvedMigration};
use super::version::MigrationVersion;

/// sqlx's history table, as the releases before named it.
pub(crate) const SQLX_TABLE: &str = "_sqlx_migrations";
/// ekbatan's own table of the releases before.
pub(crate) const EKBATAN_TABLE: &str = "_ekbatan_migrations";
/// The version of the row the move leaves in `_sqlx_migrations`.
pub(crate) const MOVED_VERSION: i64 = i64::MAX;

/// The number sqlx's lock on PostgreSQL is taken on, and the name of its lock on MySQL and
/// MariaDB is made from (`generate_lock_id` in sqlx-postgres and sqlx-mysql 0.9): the releases
/// before took it to migrate.
pub(crate) fn old_lock_key(database: &str) -> i64 {
    0x3d32_ad9e_i64 * i64::from(super::checksum::crc32(database.as_bytes()))
}

/// The SQL each database's part gives the move (`Database::old_sql`).
pub(crate) struct OldSql {
    /// Whether any row of `_sqlx_migrations` is the moved mark: one row, its count.
    pub count_moved: String,
    /// `_sqlx_migrations`' rows by version, as text: version, description, installed_on (UTC,
    /// `YYYY-MM-DD HH:MM:SS.ffffff`), success (1 or 0), checksum (hex), execution_time.
    pub select_sqlx: String,
    /// `_ekbatan_migrations`' rows by rank, as text: installed_rank, type, version,
    /// description, checksum (hex), installed_on, success, execution_time.
    pub select_ekbatan: String,
    /// Takes the releases' lock: PostgreSQL waits for it; MySQL's and MariaDB's `GET_LOCK`
    /// gives 1 when taken and is asked again until it does.
    pub lock: String,
    pub unlock: String,
    /// Adds the moved mark: `{description}` is replaced by the description, as a literal.
    pub mark: String,
}

/// A row of `_sqlx_migrations`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SqlxRow {
    pub version: i64,
    pub description: String,
    pub installed_on: NaiveDateTime,
    pub success: bool,
    pub checksum: Vec<u8>,
    /// Nanoseconds; -1 while sqlx's row was being written.
    pub execution_time: i64,
}

/// A row of `_ekbatan_migrations`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EkbatanRow {
    pub installed_rank: i64,
    /// `REPEATABLE` (a run of a repeatable migration) or `DELETE` (`repair`'s mark).
    pub kind: String,
    /// A deleted numbered migration's version; `None` for a repeatable migration's rows.
    pub version: Option<i64>,
    pub description: String,
    pub checksum: Option<Vec<u8>>,
    pub installed_on: NaiveDateTime,
    pub success: bool,
    /// Nanoseconds.
    pub execution_time: i64,
}

/// The rows to write, by rank, and the applied migrations whose files changed since.
#[derive(Debug, Default)]
pub(crate) struct Moved {
    pub rows: Vec<HistoryRow>,
    /// Numbered migrations applied successfully whose files changed since: the move is refused,
    /// unless `repair` moves it, writing their files' checksums.
    pub changed: Vec<Changed>,
}

/// A numbered migration whose file changed after it was applied.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Changed {
    pub version: String,
    pub description: String,
    pub script: String,
    /// The file's checksum now.
    pub checksum: i32,
}

/// The rows Flyway would have written for this history: `_sqlx_migrations`' rows in version
/// order, `_ekbatan_migrations`' in rank order, the two merged by when they were written (a
/// numbered migration first when the times are equal: the releases before ran the repeatable
/// ones after them). A deleted mark for a numbered migration stands for two rows, the
/// migration's (which `repair` took out of `_sqlx_migrations`) and Flyway's `DELETE` row.
///
/// `repairing`: a changed file's checksum is written as it is now; otherwise left empty.
pub(crate) fn convert(
    sqlx: &[SqlxRow],
    ekbatan: &[EkbatanRow],
    resolved: &[ResolvedMigration],
    installed_by: &str,
    repairing: bool,
) -> Result<Moved, String> {
    let mut moved = Moved::default();
    let mut numbered: Vec<(NaiveDateTime, HistoryRow)> = Vec::new();
    for row in sqlx.iter().filter(|row| row.version != MOVED_VERSION) {
        let new = numbered_row(
            row.version,
            &row.description,
            Some(&row.checksum),
            row.success,
            resolved,
            repairing,
            Some(&mut moved.changed),
        )?;
        numbered.push((
            row.installed_on,
            HistoryRow {
                installed_on: Some(row.installed_on),
                installed_by: installed_by.to_owned(),
                execution_time: millis(row.execution_time),
                ..new
            },
        ));
    }
    let mut others: Vec<(NaiveDateTime, HistoryRow)> = Vec::new();
    for row in ekbatan {
        let at = Some(row.installed_on);
        match (row.kind.as_str(), row.version) {
            ("REPEATABLE", None) => {
                let new = repeatable_row(&row.description, row.checksum.as_deref(), resolved);
                others.push((
                    row.installed_on,
                    HistoryRow {
                        installed_on: at,
                        installed_by: installed_by.to_owned(),
                        execution_time: millis(row.execution_time),
                        success: row.success,
                        ..new
                    },
                ));
            }
            ("DELETE", Some(version)) => {
                let applied = numbered_row(
                    version,
                    &row.description,
                    row.checksum.as_deref(),
                    true,
                    resolved,
                    false,
                    None,
                )?;
                let applied = HistoryRow {
                    installed_on: at,
                    installed_by: installed_by.to_owned(),
                    ..applied
                };
                let delete = HistoryRow {
                    kind: MigrationType::Delete.as_str().to_owned(),
                    ..applied.clone()
                };
                others.push((row.installed_on, applied));
                others.push((row.installed_on, delete));
            }
            ("DELETE", None) => {
                let new = repeatable_row(&row.description, row.checksum.as_deref(), resolved);
                others.push((
                    row.installed_on,
                    HistoryRow {
                        kind: MigrationType::Delete.as_str().to_owned(),
                        installed_on: at,
                        installed_by: installed_by.to_owned(),
                        ..new
                    },
                ));
            }
            (kind, _) => {
                return Err(format!(
                    "Unable to move row {} of {EKBATAN_TABLE}: its type {kind} is none the \
                     releases before wrote",
                    row.installed_rank
                ));
            }
        }
    }
    let mut numbered = numbered.into_iter().peekable();
    let mut others = others.into_iter().peekable();
    loop {
        let take_numbered = match (numbered.peek(), others.peek()) {
            (Some((a, _)), Some((b, _))) => a <= b,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        let (_, row) = if take_numbered {
            numbered.next()
        } else {
            others.next()
        }
        .expect("peeked");
        moved.rows.push(row);
    }
    for (rank, row) in moved.rows.iter_mut().enumerate() {
        row.installed_rank = i32::try_from(rank + 1).unwrap_or(i32::MAX);
    }
    Ok(moved)
}

/// A numbered migration's row, its file found by version (`V0003__x.sql` is version 3).
/// `changed` takes the migration when it was applied successfully and its file changed since;
/// `repairing`, its file's checksum is written for it.
fn numbered_row(
    version: i64,
    description: &str,
    checksum: Option<&[u8]>,
    success: bool,
    resolved: &[ResolvedMigration],
    repairing: bool,
    changed: Option<&mut Vec<Changed>>,
) -> Result<HistoryRow, String> {
    let parsed = MigrationVersion::parse(&version.to_string())?;
    let file = resolved
        .iter()
        .find(|m| m.version.as_ref() == Some(&parsed));
    let (text, script, checksum) = match file {
        Some(file) => {
            let same = checksum.is_some_and(|c| same_text(c, &file.text));
            let text = file
                .version
                .as_ref()
                .map_or(version.to_string(), |v| v.text().to_owned());
            let was_changed = success && !same;
            if was_changed && let Some(changed) = changed {
                changed.push(Changed {
                    version: text.clone(),
                    description: description.to_owned(),
                    script: file.script.clone(),
                    checksum: file.checksum,
                });
            }
            let kept = same || (was_changed && repairing);
            (text, file.script.clone(), kept.then_some(file.checksum))
        }
        None => (
            version.to_string(),
            format!("V{version}__{}.sql", description.replace(' ', "_")),
            None,
        ),
    };
    Ok(HistoryRow {
        installed_rank: 0,
        version: Some(text),
        description: abbreviate_description(description),
        kind: MigrationType::Sql.as_str().to_owned(),
        script: abbreviate_script(&script),
        checksum,
        installed_on: None,
        installed_by: String::new(),
        execution_time: 0,
        success,
    })
}

/// A repeatable migration's row, its file found by description. Its checksum is the file's
/// as written, placeholders not filled in: the releases before ran it so, and Flyway accepts
/// that checksum as the same file.
fn repeatable_row(
    description: &str,
    checksum: Option<&[u8]>,
    resolved: &[ResolvedMigration],
) -> HistoryRow {
    let file = resolved
        .iter()
        .find(|m| m.version.is_none() && m.description == description);
    let (script, checksum) = match file {
        Some(file) => (
            file.script.clone(),
            checksum
                .filter(|c| same_text(c, &file.text))
                .map(|_| file.equivalent_checksum.unwrap_or(file.checksum)),
        ),
        None => (format!("R__{}.sql", description.replace(' ', "_")), None),
    };
    HistoryRow {
        installed_rank: 0,
        version: None,
        description: abbreviate_description(description),
        kind: MigrationType::Sql.as_str().to_owned(),
        script: abbreviate_script(&script),
        checksum,
        installed_on: None,
        installed_by: String::new(),
        execution_time: 0,
        success: true,
    }
}

/// Nanoseconds as Flyway's milliseconds.
fn millis(nanos: i64) -> i32 {
    i32::try_from(nanos.max(0) / 1_000_000).unwrap_or(i32::MAX)
}

/// Whether a SHA-384 the releases before recorded is of this text, as they compared them: the
/// text with its line endings made `\n` and no byte-order mark, or the text as read, or it with
/// `\r\n` endings, with or without a byte-order mark.
fn same_text(recorded: &[u8], text: &str) -> bool {
    let bare = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lf = bare.replace("\r\n", "\n").replace('\r', "\n");
    let crlf = lf.replace('\n', "\r\n");
    [
        lf.clone(),
        text.to_owned(),
        crlf.clone(),
        format!("\u{feff}{lf}"),
        format!("\u{feff}{crlf}"),
    ]
    .iter()
    .any(|variant| Sha384::digest(variant.as_bytes())[..] == *recorded)
}

/// The text rows of [`OldSql::select_sqlx`].
pub(crate) fn sqlx_rows(rows: &[Vec<Option<String>>]) -> Result<Vec<SqlxRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(SqlxRow {
                version: number(row, 0)?,
                description: text(row, 1)?,
                installed_on: time(row, 2)?,
                success: number(row, 3)? != 0,
                checksum: hex(&text(row, 4)?)?,
                execution_time: number(row, 5)?,
            })
        })
        .collect()
}

/// The text rows of [`OldSql::select_ekbatan`].
pub(crate) fn ekbatan_rows(rows: &[Vec<Option<String>>]) -> Result<Vec<EkbatanRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(EkbatanRow {
                installed_rank: number(row, 0)?,
                kind: text(row, 1)?,
                version: cell(row, 2).map(|_| number(row, 2)).transpose()?,
                description: text(row, 3)?,
                checksum: cell(row, 4).map(hex).transpose()?,
                installed_on: time(row, 5)?,
                success: number(row, 6)? != 0,
                execution_time: number(row, 7)?,
            })
        })
        .collect()
}

fn cell(row: &[Option<String>], index: usize) -> Option<&str> {
    row.get(index).and_then(|c| c.as_deref())
}

fn text(row: &[Option<String>], index: usize) -> Result<String, String> {
    cell(row, index)
        .map(str::to_owned)
        .ok_or_else(|| format!("column {} of the old history is empty", index + 1))
}

fn number(row: &[Option<String>], index: usize) -> Result<i64, String> {
    text(row, index)?
        .trim()
        .parse()
        .map_err(|_| format!("column {} of the old history is not a number", index + 1))
}

fn time(row: &[Option<String>], index: usize) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(text(row, index)?.trim(), "%Y-%m-%d %H:%M:%S%.f")
        .map_err(|_| format!("column {} of the old history is not a time", index + 1))
}

fn hex(text: &str) -> Result<Vec<u8>, String> {
    let digits = text.trim().as_bytes();
    if !digits.len().is_multiple_of(2) {
        return Err("a checksum of the old history is not hex".to_owned());
    }
    digits
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| "a checksum of the old history is not hex".to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::checksum::checksum;
    use super::super::script_config::ScriptConfig;
    use super::*;

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").unwrap()
    }

    fn sha(text: &str) -> Vec<u8> {
        Sha384::digest(text.as_bytes()).to_vec()
    }

    fn file(name: &str, text: &str) -> ResolvedMigration {
        let (version, description) = match name.strip_prefix('R') {
            Some(rest) => (None, rest.trim_start_matches('_')),
            None => {
                let (v, d) = name[1..].split_once("__").unwrap();
                (Some(MigrationVersion::parse(v).unwrap()), d)
            }
        };
        let description = description.trim_end_matches(".sql").replace('_', " ");
        let crc = checksum(text);
        ResolvedMigration {
            equivalent_checksum: version.is_none().then_some(crc),
            version,
            description,
            script: name.to_owned(),
            checksum: crc,
            kind: MigrationType::Sql,
            absolute_path: name.to_owned(),
            physical_location: name.to_owned(),
            file_name: name.to_owned(),
            text: text.to_owned(),
            conf: ScriptConfig::default(),
        }
    }

    fn sqlx(version: i64, description: &str, text: &str, when: &str) -> SqlxRow {
        SqlxRow {
            version,
            description: description.to_owned(),
            installed_on: at(when),
            success: true,
            checksum: sha(text),
            execution_time: 12_345_678,
        }
    }

    fn ran(rank: i64, description: &str, text: &str, when: &str) -> EkbatanRow {
        EkbatanRow {
            installed_rank: rank,
            kind: "REPEATABLE".to_owned(),
            version: None,
            description: description.to_owned(),
            checksum: Some(sha(text)),
            installed_on: at(when),
            success: true,
            execution_time: 2_000_000,
        }
    }

    /// rank, version, description, type, script, checksum, success
    type Shape<'a> = (
        i32,
        Option<&'a str>,
        &'a str,
        &'a str,
        &'a str,
        Option<i32>,
        bool,
    );

    fn shape(rows: &[HistoryRow]) -> Vec<Shape<'_>> {
        rows.iter()
            .map(|r| {
                (
                    r.installed_rank,
                    r.version.as_deref(),
                    r.description.as_str(),
                    r.kind.as_str(),
                    r.script.as_str(),
                    r.checksum,
                    r.success,
                )
            })
            .collect()
    }

    #[test]
    fn rows_move_in_the_order_they_were_written_with_flyways_checksums() {
        let v1 = "CREATE TABLE a (x INT);\n";
        let v2 = "CREATE TABLE b (y INT);\n";
        let view = "CREATE VIEW v AS SELECT 1;\n";
        let files = [
            file("V0001__first.sql", v1),
            file("V0002__second.sql", v2),
            file("R__a_view.sql", view),
        ];
        let moved = convert(
            &[
                sqlx(1, "first", v1, "2026-01-01 10:00:00"),
                sqlx(2, "second", v2, "2026-01-02 10:00:00"),
            ],
            &[ran(1, "a view", view, "2026-01-01 10:00:00.5")],
            &files,
            "me",
            false,
        )
        .unwrap();
        assert_eq!(
            shape(&moved.rows),
            vec![
                (
                    1,
                    Some("0001"),
                    "first",
                    "SQL",
                    "V0001__first.sql",
                    Some(checksum(v1)),
                    true
                ),
                (
                    2,
                    None,
                    "a view",
                    "SQL",
                    "R__a_view.sql",
                    Some(checksum(view)),
                    true
                ),
                (
                    3,
                    Some("0002"),
                    "second",
                    "SQL",
                    "V0002__second.sql",
                    Some(checksum(v2)),
                    true
                ),
            ]
        );
        let first = &moved.rows[0];
        assert_eq!(first.installed_on, Some(at("2026-01-01 10:00:00")));
        assert_eq!(first.installed_by, "me");
        // Nanoseconds as milliseconds.
        assert_eq!(first.execution_time, 12);
        assert_eq!(moved.rows[1].execution_time, 2);
        assert!(moved.changed.is_empty());
    }

    #[test]
    fn a_numbered_and_a_repeatable_row_written_at_the_same_time_keep_their_run_order() {
        // MySQL's _sqlx_migrations keeps whole seconds: the repeatable ran after it.
        let v1 = "SELECT 1;\n";
        let view = "SELECT 2;\n";
        let moved = convert(
            &[sqlx(1, "first", v1, "2026-01-01 10:00:00")],
            &[ran(1, "a view", view, "2026-01-01 10:00:00")],
            &[file("V1__first.sql", v1), file("R__a_view.sql", view)],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(moved.rows[0].version.as_deref(), Some("1"));
        assert_eq!(moved.rows[1].version, None);
    }

    #[test]
    fn line_endings_and_a_byte_order_mark_are_the_same_file_as_before() {
        let lf = "CREATE TABLE a (x INT);\nCREATE TABLE b (y INT);\n";
        let crlf = "\u{feff}CREATE TABLE a (x INT);\r\nCREATE TABLE b (y INT);\r\n";
        // The history recorded the file with \n endings; it is checked out with \r\n and a BOM.
        let moved = convert(
            &[sqlx(1, "a", lf, "2026-01-01 10:00:00")],
            &[],
            &[file("V1__a.sql", crlf)],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(moved.rows[0].checksum, Some(checksum(crlf)));
        // And a history recorded from the \r\n file itself, as sqlx's checksum of the text as
        // read.
        let moved = convert(
            &[sqlx(1, "a", crlf, "2026-01-01 10:00:00")],
            &[],
            &[file("V1__a.sql", lf)],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(moved.rows[0].checksum, Some(checksum(lf)));
    }

    #[test]
    fn a_file_changed_since_it_ran_is_reported_and_a_gone_one_has_no_checksum() {
        let old = [
            sqlx(1, "first", "SELECT 1;\n", "2026-01-01 10:00:00"),
            sqlx(2, "gone file", "SELECT 2;\n", "2026-01-01 10:00:01"),
        ];
        let files = [file("V0001__first.sql", "SELECT 11;\n")];
        let moved = convert(&old, &[], &files, "me", false).unwrap();
        assert_eq!(
            shape(&moved.rows),
            vec![
                (
                    1,
                    Some("0001"),
                    "first",
                    "SQL",
                    "V0001__first.sql",
                    None,
                    true
                ),
                // No file: the name the releases before read it from, without its zeros.
                (
                    2,
                    Some("2"),
                    "gone file",
                    "SQL",
                    "V2__gone_file.sql",
                    None,
                    true
                ),
            ]
        );
        let changed = Changed {
            version: "0001".to_owned(),
            description: "first".to_owned(),
            script: "V0001__first.sql".to_owned(),
            checksum: checksum("SELECT 11;\n"),
        };
        assert_eq!(moved.changed, vec![changed.clone()]);
        // repair moves it as the file is now.
        let repaired = convert(&old, &[], &files, "me", true).unwrap();
        assert_eq!(repaired.rows[0].checksum, Some(checksum("SELECT 11;\n")));
        assert_eq!(repaired.rows[1].checksum, None);
        assert_eq!(repaired.changed, vec![changed]);
    }

    #[test]
    fn failed_rows_move_as_failed_and_their_edits_are_not_reported() {
        let mut failed = sqlx(3, "in the way", "BAD;\n", "2026-01-01 10:00:00");
        failed.success = false;
        failed.execution_time = -1;
        let mut failed_view = ran(1, "a view", "BAD VIEW;\n", "2026-01-01 10:00:01");
        failed_view.success = false;
        let moved = convert(
            &[failed],
            &[failed_view],
            &[
                file("V3__in_the_way.sql", "FIXED;\n"),
                file("R__a_view.sql", "FIXED VIEW;\n"),
            ],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(
            shape(&moved.rows),
            vec![
                (
                    1,
                    Some("3"),
                    "in the way",
                    "SQL",
                    "V3__in_the_way.sql",
                    None,
                    false
                ),
                (2, None, "a view", "SQL", "R__a_view.sql", None, false),
            ]
        );
        assert_eq!(moved.rows[0].execution_time, 0);
        assert!(moved.changed.is_empty());
    }

    #[test]
    fn repairs_deleted_marks_become_flyways_delete_rows() {
        let old = "SELECT 5;\n";
        let view = "SELECT 6;\n";
        let mut deleted = EkbatanRow {
            installed_rank: 2,
            kind: "DELETE".to_owned(),
            version: Some(5),
            description: "dropped".to_owned(),
            checksum: Some(sha(old)),
            installed_on: at("2026-01-03 10:00:00"),
            success: true,
            execution_time: 0,
        };
        let deleted_view = EkbatanRow {
            installed_rank: 3,
            version: None,
            description: "old view".to_owned(),
            checksum: Some(sha(view)),
            ..deleted.clone()
        };
        deleted.installed_rank = 2;
        let moved = convert(
            &[sqlx(4, "kept", "SELECT 4;\n", "2026-01-01 10:00:00")],
            &[
                ran(1, "old view", view, "2026-01-01 10:00:01"),
                deleted,
                deleted_view,
            ],
            &[file("V4__kept.sql", "SELECT 4;\n")],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(
            shape(&moved.rows),
            vec![
                (
                    1,
                    Some("4"),
                    "kept",
                    "SQL",
                    "V4__kept.sql",
                    Some(checksum("SELECT 4;\n")),
                    true
                ),
                (2, None, "old view", "SQL", "R__old_view.sql", None, true),
                // The migration repair took out of _sqlx_migrations, then its DELETE row.
                (
                    3,
                    Some("5"),
                    "dropped",
                    "SQL",
                    "V5__dropped.sql",
                    None,
                    true
                ),
                (
                    4,
                    Some("5"),
                    "dropped",
                    "DELETE",
                    "V5__dropped.sql",
                    None,
                    true
                ),
                (5, None, "old view", "DELETE", "R__old_view.sql", None, true),
            ]
        );
        assert_eq!(moved.rows[2].installed_on, Some(at("2026-01-03 10:00:00")));
    }

    #[test]
    fn a_repeatable_with_placeholders_keeps_the_checksum_of_its_text_as_written() {
        let text = "CREATE VIEW v AS SELECT '${name}';\n";
        let mut view = file("R__v.sql", text);
        view.checksum = 42; // as filled in
        let moved = convert(
            &[],
            &[ran(1, "v", text, "2026-01-01 10:00:00")],
            &[view],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(moved.rows[0].checksum, Some(checksum(text)));
    }

    #[test]
    fn the_moved_mark_is_not_moved_and_unknown_rows_are_refused() {
        let moved = convert(
            &[SqlxRow {
                version: MOVED_VERSION,
                ..sqlx(1, "mark", "", "2026-01-01 10:00:00")
            }],
            &[],
            &[],
            "me",
            false,
        )
        .unwrap();
        assert!(moved.rows.is_empty());
        let mut odd = ran(7, "x", "", "2026-01-01 10:00:00");
        odd.kind = "UNDO".to_owned();
        assert_eq!(
            convert(&[], &[odd], &[], "me", false).unwrap_err(),
            "Unable to move row 7 of _ekbatan_migrations: its type UNDO is none the releases \
             before wrote"
        );
    }

    #[test]
    fn a_long_description_is_cut_as_flyway_cuts_it() {
        let long = "d".repeat(250);
        let moved = convert(
            &[sqlx(1, &long, "SELECT 1;\n", "2026-01-01 10:00:00")],
            &[],
            &[],
            "me",
            false,
        )
        .unwrap();
        assert_eq!(moved.rows[0].description.len(), 200);
    }

    #[test]
    fn the_text_rows_are_read() {
        let row = |cells: &[Option<&str>]| -> Vec<Option<String>> {
            cells.iter().map(|c| c.map(str::to_owned)).collect()
        };
        let rows = sqlx_rows(&[row(&[
            Some("3"),
            Some("wallets"),
            Some("2026-01-01 10:00:00.123456"),
            Some("1"),
            Some("00ff10"),
            Some("-1"),
        ])])
        .unwrap();
        assert_eq!(rows[0].checksum, vec![0x00, 0xff, 0x10]);
        assert_eq!(rows[0].installed_on, at("2026-01-01 10:00:00.123456"));
        assert_eq!(rows[0].execution_time, -1);
        let rows = ekbatan_rows(&[row(&[
            Some("1"),
            Some("REPEATABLE"),
            None,
            Some("a view"),
            Some("AB"),
            Some("2026-01-01 10:00:00"),
            Some("0"),
            Some("5"),
        ])])
        .unwrap();
        assert_eq!(rows[0].version, None);
        assert_eq!(rows[0].checksum, Some(vec![0xab]));
        assert!(!rows[0].success);
        assert!(hex("abc").is_err());
    }

    #[test]
    fn the_old_lock_is_sqlxs() {
        // sqlx's generate_lock_id("test"): 0x3d32ad9e * crc32("test") (0xd87f7e0c).
        assert_eq!(old_lock_key("test"), 0x3d32_ad9e_i64 * 0xd87f_7e0c_i64);
        assert_eq!(format!("{:x}", old_lock_key("test")), "33c13cc34135e768");
    }
}
