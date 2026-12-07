//! What a run does, decided from the files and the history before anything runs: what is
//! refused, what is only warned about, and what is applied - as Flyway decides it, and
//! ekbatan-py after it. No database here, so every rule is unit tested.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::ValidateError;
use super::files::{Script, label};

/// A row of sqlx's history table, `_sqlx_migrations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AppliedRow {
    pub version: i64,
    pub description: String,
    pub success: bool,
    pub checksum: Vec<u8>,
}

/// What a row of ekbatan's own table, `_ekbatan_migrations`, records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowType {
    /// A repeatable migration ran, or failed.
    Repeatable,
    /// `repair` marked an applied migration whose file is gone as deleted. A numbered one's row
    /// moves here from `_sqlx_migrations`, which keeps one row per version.
    Delete,
}

impl RowType {
    pub fn as_str(self) -> &'static str {
        match self {
            RowType::Repeatable => "REPEATABLE",
            RowType::Delete => "DELETE",
        }
    }

    pub fn parse(text: &str) -> Option<RowType> {
        match text {
            "REPEATABLE" => Some(RowType::Repeatable),
            "DELETE" => Some(RowType::Delete),
            _ => None,
        }
    }
}

/// A row of `_ekbatan_migrations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct EkbatanRow {
    pub installed_rank: i64,
    pub row_type: RowType,
    /// A deleted numbered migration's version; `None` for a repeatable migration's rows.
    pub version: Option<i64>,
    pub description: String,
    pub checksum: Option<Vec<u8>>,
    /// The newest numbered migration of the release that wrote the row, which tells a row a
    /// newer release wrote (newer than every file here) from one this release or an older one
    /// wrote. Repeatable migrations have no version of their own to tell it by.
    pub newest_version: Option<i64>,
    pub success: bool,
}

/// What a run applies, warns about and refuses.
#[derive(Debug)]
pub(super) struct Plan<'s> {
    /// Numbered files to apply, by version.
    pub pending: Vec<&'s Script>,
    /// Repeatable files to apply after them, by description.
    pub repeatables: Vec<&'s Script>,
    /// Why the run is refused; empty when it may go ahead.
    pub problems: Vec<ValidateError>,
    pub warnings: Vec<String>,
    /// The newest version in the history, a failed one included, as Flyway counts it: the
    /// database has been touched.
    pub initial_version: Option<i64>,
    /// The newest numbered file here.
    pub newest_version: Option<i64>,
}

/// Written by a newer release: newer than every numbered file here.
fn newer(version: Option<i64>, newest_here: Option<i64>) -> bool {
    match (version, newest_here) {
        (Some(version), Some(newest)) => version > newest,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Where each repeatable migration stands: its newest row, a run (`with_failed`: or a failed
/// one) or `repair`'s deleted mark.
fn repeatable_states(extras: &[EkbatanRow], with_failed: bool) -> BTreeMap<&str, &EkbatanRow> {
    let mut rows: Vec<&EkbatanRow> = extras
        .iter()
        .filter(|r| r.version.is_none() && (with_failed || r.success))
        .collect();
    rows.sort_by_key(|r| r.installed_rank);
    rows.into_iter().map(|r| (&*r.description, r)).collect()
}

/// Decides a run. Every problem is found, not just the first, so one look at the error is
/// enough to put them all right.
pub(super) fn plan<'s>(
    scripts: &'s [Script],
    applied: &[AppliedRow],
    extras: &[EkbatanRow],
) -> Plan<'s> {
    let newest_here = scripts.iter().filter_map(|s| s.version).max();
    let files: HashMap<i64, &Script> = scripts
        .iter()
        .filter_map(|s| s.version.map(|v| (v, s)))
        .collect();
    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    if scripts.is_empty() {
        warnings.push("no migrations found - are the locations right?".to_owned());
    }

    for row in applied {
        let row_label = label(Some(row.version), &row.description);
        match files.get(&row.version) {
            _ if !row.success && newer(Some(row.version), newest_here) => {
                warnings.push(format!(
                    "{row_label} failed when a newer release applied it, and is newer than every \
                     migration here: left alone, as Flyway leaves it. The newer release will not \
                     start until it has been repaired."
                ));
            }
            _ if !row.success => problems.push(ValidateError::FailedVersionedMigration {
                version: row.version,
                description: row.description.clone(),
            }),
            Some(script) if !script.matches(&row.checksum) => {
                problems.push(ValidateError::ChecksumMismatch {
                    version: row.version,
                    description: row.description.clone(),
                });
            }
            Some(script) if script.description != row.description => {
                problems.push(ValidateError::DescriptionMismatch {
                    version: row.version,
                    applied: row.description.clone(),
                    resolved: script.description.clone(),
                });
            }
            Some(_) => {}
            None if newer(Some(row.version), newest_here) => warnings.push(format!(
                "{row_label} has been applied to this database, but is newer than every \
                 migration here - a newer release applied it: left alone, as Flyway leaves it."
            )),
            None => problems.push(ValidateError::AppliedVersionedMigrationNotResolved {
                version: row.version,
                description: row.description.clone(),
            }),
        }
    }

    let recorded: HashSet<i64> = applied.iter().map(|r| r.version).collect();
    let initial_version = applied.iter().map(|r| r.version).max();
    let mut pending = Vec::new();
    for script in scripts {
        let Some(version) = script.version else {
            continue;
        };
        if recorded.contains(&version) {
            continue;
        }
        match initial_version {
            Some(newest) if version < newest => {
                problems.push(ValidateError::ResolvedVersionedMigrationNotApplied {
                    version,
                    description: script.description.clone(),
                    newest_applied: newest,
                });
            }
            _ => pending.push(script),
        }
    }

    let states = repeatable_states(extras, true);
    let mut repeatables = Vec::new();
    for script in scripts.iter().filter(|s| s.version.is_none()) {
        let Some(row) = states.get(&*script.description) else {
            repeatables.push(script);
            continue;
        };
        let up_to_date = row.row_type == RowType::Repeatable
            && row.success
            && row.checksum.as_deref().is_some_and(|c| script.matches(c));
        if up_to_date {
            continue;
        }
        if newer(row.newest_version, newest_here) {
            // What a newer release did is left alone: running this release's file would undo it.
            let what = match (row.row_type, row.success) {
                (RowType::Delete, _) => "was marked deleted by a newer release",
                (_, false) => "failed when a newer release applied it",
                (_, true) => "was last applied by a newer release, as that release has it",
            };
            warnings.push(format!(
                "{} {what}: left alone, and this release's file not applied over it.",
                script.label()
            ));
        } else if !row.success {
            problems.push(ValidateError::FailedRepeatableMigration {
                description: script.description.clone(),
            });
        } else {
            repeatables.push(script);
        }
    }
    let here: HashSet<&str> = scripts
        .iter()
        .filter(|s| s.version.is_none())
        .map(|s| &*s.description)
        .collect();
    for (description, row) in &states {
        if here.contains(description) || row.row_type == RowType::Delete {
            continue;
        }
        if newer(row.newest_version, newest_here) {
            warnings.push(format!(
                "{} was added by a newer release, and has no file here: left alone.",
                label(None, description)
            ));
        } else if !row.success {
            problems.push(ValidateError::FailedRepeatableMigration {
                description: (*description).to_owned(),
            });
        } else {
            problems.push(ValidateError::AppliedRepeatableMigrationNotResolved {
                description: (*description).to_owned(),
            });
        }
    }

    Plan {
        pending,
        repeatables,
        problems,
        warnings,
        initial_version,
        newest_version: newest_here,
    }
}

/// What `repair` changes in the history - Flyway's `repair`, as ekbatan-py's: it never touches
/// the schema itself.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct RepairPlan {
    /// Failed numbered migrations, whose rows are removed so the next run applies them again.
    pub remove_versions: Vec<(i64, String)>,
    /// Repeatable migrations whose failed rows are removed.
    pub remove_repeatables: Vec<String>,
    /// Applied numbered migrations whose files are gone, marked deleted: (version,
    /// description, checksum). One a newer release applied is left alone.
    pub delete_versions: Vec<(i64, String, Vec<u8>)>,
    /// Applied repeatable migrations whose files are gone, marked deleted: (description, the
    /// checksum it last ran with). One a newer release applied is left alone.
    pub delete_repeatables: Vec<(String, Option<Vec<u8>>)>,
    /// Applied numbered migrations recorded as their files are now: (version, checksum,
    /// description, the description recorded before).
    pub align: Vec<(i64, Vec<u8>, String, String)>,
    /// The newest numbered file here, for the deleted marks.
    pub newest_version: Option<i64>,
}

impl RepairPlan {
    pub fn is_empty(&self) -> bool {
        self.remove_versions.is_empty()
            && self.remove_repeatables.is_empty()
            && self.delete_versions.is_empty()
            && self.delete_repeatables.is_empty()
            && self.align.is_empty()
    }
}

/// Decides a repair.
pub(super) fn repair_plan(
    scripts: &[Script],
    applied: &[AppliedRow],
    extras: &[EkbatanRow],
) -> RepairPlan {
    let newest_here = scripts.iter().filter_map(|s| s.version).max();
    let files: HashMap<i64, &Script> = scripts
        .iter()
        .filter_map(|s| s.version.map(|v| (v, s)))
        .collect();
    let mut plan = RepairPlan {
        newest_version: newest_here,
        ..RepairPlan::default()
    };
    for row in applied {
        if !row.success {
            plan.remove_versions
                .push((row.version, row.description.clone()));
            continue;
        }
        match files.get(&row.version) {
            Some(script)
                if !script.matches(&row.checksum) || script.description != row.description =>
            {
                plan.align.push((
                    row.version,
                    script.checksum.clone(),
                    script.description.clone(),
                    row.description.clone(),
                ));
            }
            Some(_) => {}
            None if newer(Some(row.version), newest_here) => {}
            None => plan.delete_versions.push((
                row.version,
                row.description.clone(),
                row.checksum.clone(),
            )),
        }
    }
    let mut failed: Vec<&str> = extras
        .iter()
        .filter(|r| r.row_type == RowType::Repeatable && !r.success)
        .map(|r| &*r.description)
        .collect();
    failed.sort_unstable();
    failed.dedup();
    plan.remove_repeatables = failed.into_iter().map(str::to_owned).collect();
    // Where each repeatable stands once its failed rows are gone.
    let here: HashSet<&str> = scripts
        .iter()
        .filter(|s| s.version.is_none())
        .map(|s| &*s.description)
        .collect();
    for (description, row) in repeatable_states(extras, false) {
        if row.row_type == RowType::Repeatable
            && !here.contains(description)
            && !newer(row.newest_version, newest_here)
        {
            plan.delete_repeatables
                .push((description.to_owned(), row.checksum.clone()));
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::super::files::checksum;
    use super::*;

    fn script(version: Option<i64>, description: &str, sql: &str) -> Script {
        let name = match version {
            Some(version) => format!("V{version}__{}.sql", description.replace(' ', "_")),
            None => format!("R__{}.sql", description.replace(' ', "_")),
        };
        Script {
            version,
            description: description.to_owned(),
            origin: name.clone(),
            script: name,
            sql: Cow::Owned(sql.to_owned()),
            checksum: checksum(sql),
            accepted: vec![checksum(sql)],
            no_tx: false,
        }
    }

    fn v(version: i64, description: &str, sql: &str) -> Script {
        script(Some(version), description, sql)
    }

    fn r(description: &str, sql: &str) -> Script {
        script(None, description, sql)
    }

    fn row(version: i64, description: &str, sql: &str) -> AppliedRow {
        AppliedRow {
            version,
            description: description.to_owned(),
            success: true,
            checksum: checksum(sql),
        }
    }

    fn failed(version: i64, description: &str, sql: &str) -> AppliedRow {
        AppliedRow {
            success: false,
            ..row(version, description, sql)
        }
    }

    fn ran(rank: i64, description: &str, sql: &str, newest: Option<i64>) -> EkbatanRow {
        EkbatanRow {
            installed_rank: rank,
            row_type: RowType::Repeatable,
            version: None,
            description: description.to_owned(),
            checksum: Some(checksum(sql)),
            newest_version: newest,
            success: true,
        }
    }

    fn ran_failed(rank: i64, description: &str, sql: &str, newest: Option<i64>) -> EkbatanRow {
        EkbatanRow {
            success: false,
            ..ran(rank, description, sql, newest)
        }
    }

    fn deleted(
        rank: i64,
        version: Option<i64>,
        description: &str,
        newest: Option<i64>,
    ) -> EkbatanRow {
        EkbatanRow {
            installed_rank: rank,
            row_type: RowType::Delete,
            version,
            description: description.to_owned(),
            checksum: None,
            newest_version: newest,
            success: true,
        }
    }

    fn versions(scripts: &[&Script]) -> Vec<Option<i64>> {
        scripts.iter().map(|s| s.version).collect()
    }

    fn descriptions(scripts: &[&Script]) -> Vec<String> {
        scripts.iter().map(|s| s.description.clone()).collect()
    }

    const A: &str = "CREATE TABLE a (x INT);";
    const B: &str = "CREATE TABLE b (x INT);";
    const C: &str = "CREATE TABLE c (x INT);";
    const VIEW: &str = "CREATE OR REPLACE VIEW w AS SELECT 1;";
    const VIEW_2: &str = "CREATE OR REPLACE VIEW w AS SELECT 2;";

    #[test]
    fn a_fresh_database_gets_every_file_numbered_first() {
        let scripts = [v(1, "a", A), v(2, "b", B), r("w", VIEW)];
        let plan = plan(&scripts, &[], &[]);
        assert_eq!(versions(&plan.pending), [Some(1), Some(2)]);
        assert_eq!(descriptions(&plan.repeatables), ["w"]);
        assert!(plan.problems.is_empty() && plan.warnings.is_empty());
        assert_eq!((plan.initial_version, plan.newest_version), (None, Some(2)));
    }

    #[test]
    fn no_files_at_all_is_a_warning() {
        let plan = plan(&[], &[], &[]);
        assert_eq!(
            plan.warnings,
            ["no migrations found - are the locations right?"]
        );
        assert!(plan.problems.is_empty() && plan.pending.is_empty());
    }

    #[test]
    fn an_applied_file_unchanged_is_up_to_date() {
        let scripts = [v(1, "a", A), v(2, "b", B), v(3, "c", C)];
        let plan = plan(&scripts, &[row(1, "a", A), row(2, "b", B)], &[]);
        assert_eq!(versions(&plan.pending), [Some(3)]);
        assert!(plan.problems.is_empty() && plan.warnings.is_empty());
        assert_eq!(plan.initial_version, Some(2));
    }

    #[test]
    fn a_file_edited_after_it_was_applied_is_refused() {
        let scripts = [v(1, "a", A), v(2, "b", "CREATE TABLE b (y INT);")];
        let plan = plan(&scripts, &[row(1, "a", A), row(2, "b", B)], &[]);
        assert_eq!(
            plan.problems,
            [ValidateError::ChecksumMismatch {
                version: 2,
                description: "b".to_owned()
            }]
        );
        assert!(plan.pending.is_empty());
    }

    #[test]
    fn a_file_renamed_after_it_was_applied_is_refused() {
        let renamed = [v(1, "a renamed", A)];
        let plan_renamed = plan(&renamed, &[row(1, "a", A)], &[]);
        assert_eq!(
            plan_renamed.problems,
            [ValidateError::DescriptionMismatch {
                version: 1,
                applied: "a".to_owned(),
                resolved: "a renamed".to_owned()
            }]
        );
        // Edited and renamed: the edit is the one said.
        let edited_and_renamed = [v(1, "a renamed", B)];
        let both = plan(&edited_and_renamed, &[row(1, "a", A)], &[]);
        assert_eq!(
            both.problems,
            [ValidateError::ChecksumMismatch {
                version: 1,
                description: "a".to_owned()
            }]
        );
    }

    #[test]
    fn an_applied_file_gone_from_below_the_newest_is_refused() {
        let scripts = [v(1, "a", A), v(3, "c", C)];
        let plan = plan(
            &scripts,
            &[row(1, "a", A), row(2, "b", B), row(3, "c", C)],
            &[],
        );
        assert_eq!(
            plan.problems,
            [ValidateError::AppliedVersionedMigrationNotResolved {
                version: 2,
                description: "b".to_owned()
            }]
        );
    }

    #[test]
    fn what_a_newer_release_applied_is_left_alone_with_a_warning() {
        // C2: an older release (files up to 2) on a database a newer one took to 3.
        let scripts = [v(1, "a", A), v(2, "b", B)];
        let plan = plan(
            &scripts,
            &[row(1, "a", A), row(2, "b", B), row(3, "c", C)],
            &[],
        );
        assert!(plan.problems.is_empty() && plan.pending.is_empty());
        assert_eq!(plan.initial_version, Some(3));
        assert_eq!(
            plan.warnings,
            [
                "version 3 (c) has been applied to this database, but is newer than every \
              migration here - a newer release applied it: left alone, as Flyway leaves it."
            ]
        );
    }

    #[test]
    fn a_failure_a_newer_release_left_is_a_warning() {
        // C2a.
        let scripts = [v(1, "a", A), v(2, "b", B)];
        let plan = plan(
            &scripts,
            &[row(1, "a", A), row(2, "b", B), failed(3, "c", C)],
            &[],
        );
        assert!(plan.problems.is_empty() && plan.pending.is_empty());
        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].starts_with("version 3 (c) failed when a newer release"));
        // The database has been touched: version 3 is where it is, as Flyway counts it.
        assert_eq!(plan.initial_version, Some(3));
    }

    #[test]
    fn a_failed_migration_is_refused_until_repair_with_its_file_or_without() {
        for scripts in [
            &[v(1, "a", A), v(2, "b", B), v(3, "c", C)][..],
            &[v(1, "a", A), v(3, "c", C)],
        ] {
            let plan = plan(scripts, &[row(1, "a", A), failed(2, "b", B)], &[]);
            assert_eq!(
                plan.problems,
                [ValidateError::FailedVersionedMigration {
                    version: 2,
                    description: "b".to_owned()
                }]
            );
        }
    }

    #[test]
    fn a_new_file_older_than_the_newest_applied_is_refused() {
        // C1: 2 came in after 3 was applied.
        let scripts = [v(1, "a", A), v(2, "b", B), v(3, "c", C), v(4, "d", "x")];
        let out_of_order = plan(&scripts, &[row(1, "a", A), row(3, "c", C)], &[]);
        assert_eq!(
            out_of_order.problems,
            [ValidateError::ResolvedVersionedMigrationNotApplied {
                version: 2,
                description: "b".to_owned(),
                newest_applied: 3
            }]
        );
        // A failed row counts as applied here too, as Flyway counts it.
        let two = [v(1, "a", A), v(2, "b", B)];
        let after_failed = plan(&two, &[row(1, "a", A), failed(3, "c", C)], &[]);
        assert!(matches!(
            &after_failed.problems[..],
            [ValidateError::ResolvedVersionedMigrationNotApplied { version: 2, .. }]
        ));
    }

    #[test]
    fn a_file_marked_deleted_and_back_is_new_again() {
        // repair moved version 2's row out of _sqlx_migrations; its file is back.
        let marks = [deleted(1, Some(2), "b", Some(3))];
        let two = [v(1, "a", A), v(2, "b", B)];
        let above = plan(&two, &[row(1, "a", A)], &marks);
        assert_eq!(versions(&above.pending), [Some(2)]);
        assert!(above.problems.is_empty() && above.warnings.is_empty());
        let three = [v(1, "a", A), v(2, "b", B), v(3, "c", C)];
        let below = plan(&three, &[row(1, "a", A), row(3, "c", C)], &marks);
        assert!(matches!(
            &below.problems[..],
            [ValidateError::ResolvedVersionedMigrationNotApplied { version: 2, .. }]
        ));
    }

    #[test]
    fn every_problem_is_found_at_once() {
        let scripts = [
            v(1, "a", "edited"),
            v(2, "b", B),
            v(4, "d", "x"),
            r("w", VIEW),
        ];
        let plan = plan(
            &scripts,
            &[row(1, "a", A), row(3, "c", C), row(4, "d", "x")],
            &[
                ran_failed(1, "w", VIEW, Some(4)),
                ran(2, "gone", VIEW, Some(4)),
            ],
        );
        assert_eq!(
            plan.problems,
            [
                ValidateError::ChecksumMismatch {
                    version: 1,
                    description: "a".to_owned()
                },
                ValidateError::AppliedVersionedMigrationNotResolved {
                    version: 3,
                    description: "c".to_owned()
                },
                ValidateError::ResolvedVersionedMigrationNotApplied {
                    version: 2,
                    description: "b".to_owned(),
                    newest_applied: 4
                },
                ValidateError::FailedRepeatableMigration {
                    description: "w".to_owned()
                },
                ValidateError::AppliedRepeatableMigrationNotResolved {
                    description: "gone".to_owned()
                },
            ]
        );
    }

    #[test]
    fn a_repeatable_runs_the_first_time_and_whenever_its_file_changes() {
        let scripts = [v(1, "a", A), r("w", VIEW)];
        let applied = [row(1, "a", A)];
        let unchanged = plan(&scripts, &applied, &[ran(1, "w", VIEW, Some(1))]);
        assert!(unchanged.repeatables.is_empty() && unchanged.problems.is_empty());
        let edited = [v(1, "a", A), r("w", VIEW_2)];
        let changed = plan(&edited, &applied, &[ran(1, "w", VIEW, Some(1))]);
        assert_eq!(descriptions(&changed.repeatables), ["w"]);
        // Changed back: the newest row counts.
        let back = plan(
            &scripts,
            &applied,
            &[ran(1, "w", VIEW, Some(1)), ran(2, "w", VIEW_2, Some(1))],
        );
        assert_eq!(descriptions(&back.repeatables), ["w"]);
    }

    #[test]
    fn a_failed_repeatable_is_refused_until_repair() {
        let scripts = [r("w", VIEW_2)];
        let refused = plan(
            &scripts,
            &[],
            &[ran(1, "w", VIEW, None), ran_failed(2, "w", VIEW_2, None)],
        );
        assert_eq!(
            refused.problems,
            [ValidateError::FailedRepeatableMigration {
                description: "w".to_owned()
            }]
        );
        assert!(refused.repeatables.is_empty());
    }

    #[test]
    fn an_applied_repeatable_whose_file_is_gone_is_refused_unless_marked_deleted() {
        let scripts = [v(1, "a", A)];
        let applied = [row(1, "a", A)];
        let gone = plan(&scripts, &applied, &[ran(1, "w", VIEW, Some(1))]);
        assert_eq!(
            gone.problems,
            [ValidateError::AppliedRepeatableMigrationNotResolved {
                description: "w".to_owned()
            }]
        );
        let marked = plan(
            &scripts,
            &applied,
            &[ran(1, "w", VIEW, Some(1)), deleted(2, None, "w", Some(1))],
        );
        assert!(marked.problems.is_empty() && marked.warnings.is_empty());
        // And when its file comes back, it runs again.
        let with_file = [v(1, "a", A), r("w", VIEW)];
        let back = plan(
            &with_file,
            &applied,
            &[ran(1, "w", VIEW, Some(1)), deleted(2, None, "w", Some(1))],
        );
        assert_eq!(descriptions(&back.repeatables), ["w"]);
    }

    #[test]
    fn what_a_newer_release_did_to_a_repeatable_is_left_alone_with_a_warning() {
        // An older release: its newest file is 1; the rows were written by a release with 2.
        let scripts = [v(1, "a", A), r("w", VIEW)];
        let applied = [row(1, "a", A), row(2, "b", B)];
        // C7a: a repeatable the newer release added, which this release has no file of.
        let no_repeatable = [v(1, "a", A)];
        let added = plan(&no_repeatable, &applied, &[ran(1, "n", VIEW, Some(2))]);
        assert!(added.problems.is_empty(), "{:?}", added.problems);
        assert!(
            added
                .warnings
                .iter()
                .any(|w| w.contains("added by a newer release"))
        );
        // ... changed: this release's older file is not run over it.
        let changed = plan(&scripts, &applied, &[ran(1, "w", VIEW_2, Some(2))]);
        assert!(changed.repeatables.is_empty() && changed.problems.is_empty());
        assert!(
            changed
                .warnings
                .iter()
                .any(|w| w.contains("last applied by a newer release"))
        );
        // ... failed, or added and failed: left alone.
        let failed = plan(&scripts, &applied, &[ran_failed(1, "w", VIEW_2, Some(2))]);
        assert!(failed.repeatables.is_empty() && failed.problems.is_empty());
        let added_failed = plan(
            &no_repeatable,
            &applied,
            &[ran_failed(1, "n", VIEW, Some(2))],
        );
        assert!(added_failed.problems.is_empty());
        // ... marked deleted: not run again.
        let deleted = plan(
            &scripts,
            &applied,
            &[ran(1, "w", VIEW, Some(1)), deleted(2, None, "w", Some(2))],
        );
        assert!(deleted.repeatables.is_empty() && deleted.problems.is_empty());
        assert!(
            deleted
                .warnings
                .iter()
                .any(|w| w.contains("marked deleted by a newer release"))
        );
        // Written by a release with the same newest file: not known to be newer, so as Flyway.
        let same = plan(&scripts, &applied[..1], &[ran(1, "w", VIEW_2, Some(1))]);
        assert_eq!(descriptions(&same.repeatables), ["w"]);
    }

    #[test]
    fn repair_removes_failed_rows_marks_gone_files_deleted_and_records_edited_ones() {
        let scripts = [
            v(1, "a renamed", A),
            v(2, "b", "CREATE TABLE b (y INT);"),
            v(4, "d", "x"),
            r("kept", VIEW),
        ];
        let applied = [
            row(1, "a", A),
            row(2, "b", B),
            row(3, "c", C),
            failed(4, "d", "x"),
            row(9, "newer", "y"),
        ];
        let extras = [
            ran(1, "kept", VIEW, Some(4)),
            ran(2, "gone", VIEW, Some(4)),
            ran(3, "from newer", VIEW, Some(9)),
            ran(4, "broken", VIEW, Some(4)),
            ran_failed(5, "broken", VIEW_2, Some(4)),
        ];
        let plan = repair_plan(&scripts, &applied, &extras);
        assert_eq!(plan.remove_versions, [(4, "d".to_owned())]);
        assert_eq!(plan.remove_repeatables, ["broken"]);
        // 9 is newer than every file here: left alone. 3 is gone: marked deleted.
        assert_eq!(plan.delete_versions, [(3, "c".to_owned(), checksum(C))]);
        // "from newer" was written by a newer release: left alone. "broken" has no file once
        // its failed row is gone: marked deleted too.
        assert_eq!(
            plan.delete_repeatables,
            [
                ("broken".to_owned(), Some(checksum(VIEW))),
                ("gone".to_owned(), Some(checksum(VIEW)))
            ]
        );
        assert_eq!(
            plan.align,
            [
                (1, checksum(A), "a renamed".to_owned(), "a".to_owned()),
                (
                    2,
                    checksum("CREATE TABLE b (y INT);"),
                    "b".to_owned(),
                    "b".to_owned()
                ),
            ]
        );
        assert_eq!(plan.newest_version, Some(4));
    }

    #[test]
    fn repair_with_nothing_to_repair_changes_nothing() {
        let scripts = [v(1, "a", A), r("w", VIEW)];
        let plan = repair_plan(&scripts, &[row(1, "a", A)], &[ran(1, "w", VIEW, Some(1))]);
        assert!(plan.is_empty(), "{plan:?}");
        // A repeatable already marked deleted is not marked again.
        let marked = repair_plan(
            &[v(1, "a", A)],
            &[row(1, "a", A)],
            &[ran(1, "w", VIEW, Some(1)), deleted(2, None, "w", Some(1))],
        );
        assert!(marked.is_empty(), "{marked:?}");
    }

    #[test]
    fn after_repair_the_next_run_goes_ahead() {
        let scripts = [v(1, "a renamed", A), v(3, "c", C), r("kept", VIEW)];
        let applied = [row(1, "a", A), row(2, "b", B), failed(3, "c", C)];
        let extras = [ran(1, "kept", VIEW, Some(3)), ran(2, "gone", VIEW, Some(3))];
        assert_eq!(plan(&scripts, &applied, &extras).problems.len(), 4);
        let repair = repair_plan(&scripts, &applied, &extras);
        assert_eq!(repair.remove_versions, [(3, "c".to_owned())]);
        assert_eq!(repair.delete_versions, [(2, "b".to_owned(), checksum(B))]);
        assert_eq!(
            repair.delete_repeatables,
            [("gone".to_owned(), Some(checksum(VIEW)))]
        );
        assert_eq!(repair.align.len(), 1);
        // The history as the database layer leaves it after that repair.
        let applied_after = [row(1, "a renamed", A)];
        let extras_after = [
            ran(1, "kept", VIEW, Some(3)),
            ran(2, "gone", VIEW, Some(3)),
            deleted(3, Some(2), "b", Some(3)),
            deleted(4, None, "gone", Some(3)),
        ];
        let after = plan(&scripts, &applied_after, &extras_after);
        assert!(after.problems.is_empty(), "{:?}", after.problems);
        assert_eq!(versions(&after.pending), [Some(3)]);
        assert!(after.repeatables.is_empty());
    }
}
