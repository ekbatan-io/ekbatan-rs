//! Flyway's schema history (`flyway_schema_history`): its rows, and its rules for a new row.
//! The SQL that reads and writes the table is each database's (see `database`).

use chrono::NaiveDateTime;

use super::names::java_length;
use super::resolver::MigrationType;
use super::version::MigrationVersion;

/// Flyway's default table name (`table`).
pub(crate) const DEFAULT_TABLE: &str = "flyway_schema_history";

/// Flyway's `SchemaHistory.NO_DESCRIPTION_MARKER`, for a database that can't store an empty
/// description: PostgreSQL, MySQL and MariaDB can, so it is only read.
pub(crate) const NO_DESCRIPTION_MARKER: &str = "<< no description >>";

/// A row of the history table (Flyway's `AppliedMigration`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppliedMigration {
    pub installed_rank: i32,
    /// `None` for a repeatable migration's row.
    pub version: Option<MigrationVersion>,
    pub description: String,
    pub kind: MigrationType,
    pub script: String,
    pub checksum: Option<i32>,
    pub installed_by: String,
    pub installed_on: Option<NaiveDateTime>,
    /// Milliseconds.
    pub execution_time: i32,
    pub success: bool,
}

/// A row to write: what Flyway's `addAppliedMigration` is given.
#[derive(Clone, Debug)]
pub(crate) struct NewRow {
    pub version: Option<MigrationVersion>,
    pub description: String,
    pub kind: MigrationType,
    pub script: String,
    pub checksum: Option<i32>,
    pub execution_time: i32,
    pub success: bool,
}

/// Flyway's `AbbreviationUtils.abbreviateDescription`: at most 200 characters (as Java counts
/// them), the end replaced by `...`.
pub(crate) fn abbreviate_description(description: &str) -> String {
    if java_length(description) <= 200 {
        return description.to_owned();
    }
    format!("{}...", java_prefix(description, 197))
}

/// Flyway's `AbbreviationUtils.abbreviateScript`: at most 1000 characters, the start replaced by
/// `...`.
pub(crate) fn abbreviate_script(script: &str) -> String {
    if java_length(script) <= 1000 {
        return script.to_owned();
    }
    let kept = java_prefix(script, 1000);
    format!("...{}", java_suffix_from(kept, 3))
}

/// The first `units` UTF-16 units of `text` (Java's `substring(0, units)`), never splitting a
/// character Java would split into two halves.
fn java_prefix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (index, c) in text.char_indices() {
        if used + c.len_utf16() > units {
            return &text[..index];
        }
        used += c.len_utf16();
    }
    text
}

/// `text` without its first `units` UTF-16 units.
fn java_suffix_from(text: &str, units: usize) -> &str {
    let skipped = java_prefix(text, units).len();
    &text[skipped..]
}

/// Flyway's `calculateInstalledRank`: one after the last row's; for the first row 1, or 0 for
/// the marker of the schemas Flyway created.
pub(crate) fn next_rank(rows: &[AppliedMigration], kind: MigrationType) -> i32 {
    match rows.last() {
        Some(last) => last.installed_rank + 1,
        None if kind == MigrationType::Schema => 0,
        None => 1,
    }
}

/// Flyway's `getBaselineMarker`: a baseline row among the first two (the second when a schema
/// row comes first).
pub(crate) fn baseline_marker(rows: &[AppliedMigration]) -> Option<&AppliedMigration> {
    rows.iter()
        .take(2)
        .find(|row| row.kind == MigrationType::Baseline)
}

/// Flyway's `hasNonSyntheticAppliedMigrations`: a row that isn't a marker or an undo.
pub(crate) fn has_non_synthetic(rows: &[AppliedMigration]) -> bool {
    rows.iter()
        .any(|row| !row.kind.is_synthetic() && !row.kind.is_undo())
}

/// Flyway's `hasSchemasMarker`: a row records that Flyway created the schemas.
pub(crate) fn has_schemas_marker(rows: &[AppliedMigration]) -> bool {
    rows.iter().any(|row| row.kind == MigrationType::Schema)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_cut_to_200_characters_as_flyway_cuts_it() {
        let short = "a".repeat(200);
        assert_eq!(abbreviate_description(&short), short);
        let long = "b".repeat(201);
        let cut = abbreviate_description(&long);
        assert_eq!(cut.len(), 200);
        assert!(cut.ends_with("bbb..."));
        assert_eq!(&cut[..197], &long[..197]);
    }

    #[test]
    fn a_script_keeps_its_last_997_characters_after_three_dots() {
        let path: String = (0..1200)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let cut = abbreviate_script(&path);
        assert_eq!(cut.len(), 1000);
        assert!(cut.starts_with("..."));
        // Java's "..." + script.substring(3, 1000).
        assert_eq!(&cut[3..], &path[3..1000]);
        assert_eq!(abbreviate_script("V1__a.sql"), "V1__a.sql");
    }

    #[test]
    fn java_counts_a_character_outside_the_basic_plane_as_two() {
        // 199 'a' and one emoji: 201 UTF-16 units, so cut; the emoji is never split.
        let text = format!("{}\u{1F600}", "a".repeat(199));
        assert_eq!(
            abbreviate_description(&text),
            format!("{}...", "a".repeat(197))
        );
    }

    fn row(rank: i32, kind: MigrationType) -> AppliedMigration {
        AppliedMigration {
            installed_rank: rank,
            version: Some(MigrationVersion::parse("1").unwrap()),
            description: "d".to_owned(),
            kind,
            script: "s".to_owned(),
            checksum: None,
            installed_by: "u".to_owned(),
            installed_on: None,
            execution_time: 0,
            success: true,
        }
    }

    #[test]
    fn the_baseline_marker_is_looked_for_in_the_first_two_rows() {
        let rows = [
            row(0, MigrationType::Schema),
            row(1, MigrationType::Baseline),
        ];
        assert!(baseline_marker(&rows).is_some());
        assert!(has_schemas_marker(&rows));
        assert!(!has_non_synthetic(&rows));
        let late = [
            row(1, MigrationType::Sql),
            row(2, MigrationType::Sql),
            row(3, MigrationType::Baseline),
        ];
        assert!(baseline_marker(&late).is_none());
        assert!(has_non_synthetic(&late));
        assert_eq!(next_rank(&late, MigrationType::Sql), 4);
        assert_eq!(next_rank(&[], MigrationType::Sql), 1);
        // The schemas marker comes first, at 0 (Flyway's `calculateInstalledRank`).
        assert_eq!(next_rank(&[], MigrationType::Schema), 0);
        // Flyway looks for the schemas marker in every row.
        assert!(has_schemas_marker(&[
            row(1, MigrationType::Baseline),
            row(2, MigrationType::Schema)
        ]));
    }
}
