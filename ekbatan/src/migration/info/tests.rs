//! Flyway's `MigrationInfoServiceImplSmallTest` and `MigrationInfoImplSmallTest` (from Flyway
//! 4.2.0, the last release whose tests are public), on Flyway 13.10.3's rules, and the rules
//! those tests don't reach.

use super::*;
use crate::migration::script_config::ScriptConfig;

fn version(text: &str) -> MigrationVersion {
    MigrationVersion::parse(text).unwrap()
}

/// A file: `MigrationInfoServiceImplSmallTest.createResolvedMigration`.
fn resolved(v: Option<&str>, description: &str, checksum: i32) -> ResolvedMigration {
    ResolvedMigration {
        version: v.map(version),
        description: description.to_owned(),
        script: "x".to_owned(),
        checksum,
        equivalent_checksum: v.is_none().then_some(checksum),
        kind: MigrationType::Sql,
        absolute_path: "x".to_owned(),
        physical_location: "x".to_owned(),
        file_name: "x".to_owned(),
        text: String::new(),
        conf: ScriptConfig::default(),
    }
}

fn baseline_file(v: &str) -> ResolvedMigration {
    ResolvedMigration {
        kind: MigrationType::SqlBaseline,
        ..resolved(Some(v), "base", 7)
    }
}

/// A history row: `createAppliedMigration`.
fn applied(
    rank: i32,
    v: Option<&str>,
    description: &str,
    kind: MigrationType,
    checksum: Option<i32>,
    success: bool,
) -> AppliedMigration {
    AppliedMigration {
        installed_rank: rank,
        version: v.map(version),
        description: description.to_owned(),
        kind,
        script: "x".to_owned(),
        checksum,
        installed_by: "sa".to_owned(),
        installed_on: None,
        execution_time: 123,
        success,
    }
}

fn sql(rank: i32, v: &str) -> AppliedMigration {
    applied(rank, Some(v), "abc", MigrationType::Sql, None, true)
}

fn patterns(list: &[&str]) -> Vec<ValidatePattern> {
    list.iter()
        .map(|p| ValidatePattern::parse(p).unwrap())
        .collect()
}

/// Flyway 4.2.0's `MigrationInfoServiceImpl(resolver, table, target, outOfOrder, pending,
/// missing, future)`: the last three are now `*:pending`, `*:missing` and `*:future`.
fn service<'a>(
    files: &'a [ResolvedMigration],
    rows: &'a [AppliedMigration],
    target: &MigrationVersion,
    out_of_order: bool,
    ignore: &[ValidatePattern],
) -> InfoService<'a> {
    InfoService::refresh(
        files,
        rows,
        &Refresh {
            target,
            out_of_order,
            ignore_patterns: ignore,
            fail_on_missing_target: true,
        },
    )
    .unwrap()
}

fn lenient() -> Vec<ValidatePattern> {
    patterns(&["*:pending", "*:missing", "*:future"])
}

fn current_version(service: &InfoService<'_>) -> String {
    service
        .current()
        .and_then(|info| info.version())
        .map(ToString::to_string)
        .unwrap()
}

fn states(service: &InfoService<'_>) -> Vec<MigrationState> {
    service.all().iter().map(|i| service.state(i)).collect()
}

/// From `MigrationInfoServiceImplSmallTest.onlyPending`.
#[test]
fn only_pending() {
    let files = [resolved(Some("1"), "abc", 1), resolved(Some("2"), "abc", 2)];
    let s = service(&files, &[], &MigrationVersion::latest(), false, &lenient());
    assert!(s.current().is_none());
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 2);
}

/// From `MigrationInfoServiceImplSmallTest.allApplied`.
#[test]
fn all_applied() {
    let files = [resolved(Some("1"), "abc", 1), resolved(Some("2"), "abc", 2)];
    let rows = [sql(1, "1"), sql(2, "2")];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "2");
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
}

/// From `MigrationInfoServiceImplSmallTest.appliedOverridesAvailable`.
#[test]
fn applied_overrides_available() {
    let files = [resolved(Some("1"), "abc", 1)];
    let rows = [applied(1, Some("1"), "xyz", MigrationType::Sql, None, true)];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "1");
    assert_eq!(s.current().unwrap().description(), "xyz");
    assert_eq!(s.all().len(), 1);
    assert_eq!(s.pending().len(), 0);
}

/// From `MigrationInfoServiceImplSmallTest.onePendingOneApplied`.
#[test]
fn one_pending_one_applied() {
    let files = [resolved(Some("1"), "abc", 1), resolved(Some("2"), "abc", 2)];
    let rows = [sql(1, "1")];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "1");
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 1);
}

/// From `MigrationInfoServiceImplSmallTest.oneAppliedOneSkipped`: even with pending files
/// allowed, an ignored one fails validation.
#[test]
fn one_applied_one_skipped() {
    let files = [resolved(Some("1"), "abc", 1), resolved(Some("2"), "abc", 2)];
    let rows = [sql(1, "2")];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "2");
    // Flyway 4.2.0 sorted an ignored file among the applied rows by version; Flyway 13 puts
    // every applied row first.
    assert_eq!(
        states(&s),
        [MigrationState::Success, MigrationState::Ignored]
    );
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
    assert_eq!(
        s.validate(),
        [
            "Detected resolved migration not applied to database: 1.\nTo ignore this migration, set \
          'ignore_migration_patterns' to '*:ignored'. To allow executing this migration, set \
          'out_of_order' to true."
        ]
    );
}

/// From `MigrationInfoServiceImplSmallTest.oneAppliedOneSkippedCurrent`.
#[test]
fn one_applied_one_skipped_current() {
    let files = [resolved(Some("1"), "abc", 1), resolved(Some("2"), "abc", 2)];
    let rows = [sql(1, "2")];
    let current = MigrationVersion::from_setting("current").unwrap();
    let s = service(&files, &rows, &current, false, &lenient());
    assert_eq!(current_version(&s), "2");
    assert_eq!(
        states(&s),
        [MigrationState::Success, MigrationState::Ignored]
    );
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
    assert!(!s.validate().is_empty());
}

/// From `MigrationInfoServiceImplSmallTest.twoAppliedOnePending` (out of order).
#[test]
fn two_applied_one_pending() {
    let files = [
        resolved(Some("1"), "abc", 1),
        resolved(Some("2"), "abc", 2),
        resolved(Some("3"), "abc", 3),
    ];
    let rows = [sql(1, "1"), sql(2, "3")];
    let s = service(&files, &rows, &MigrationVersion::latest(), true, &lenient());
    assert_eq!(current_version(&s), "3");
    assert_eq!(
        states(&s),
        [
            MigrationState::Success,
            MigrationState::Success,
            MigrationState::Pending
        ]
    );
    assert_eq!(s.pending().len(), 1);
}

/// From `MigrationInfoServiceImplSmallTest.twoAppliedOneFuture`.
#[test]
fn two_applied_one_future() {
    let files = [resolved(Some("1"), "abc", 1)];
    let rows = [sql(1, "1"), sql(2, "2")];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "2");
    assert_eq!(s.state(s.current().unwrap()), MigrationState::FutureSuccess);
    assert_eq!(s.state(s.future()[0]), MigrationState::FutureSuccess);
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
    // Flyway's default `*:future` lets it pass; without it, validation names it.
    assert!(s.validate().is_empty());
    let strict = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        strict.validate(),
        [
            "Detected applied migration not resolved locally: 2.\nIf you removed this migration \
          intentionally, run repair to mark the migration as deleted."
        ]
    );
}

/// From `MigrationInfoServiceImplSmallTest.belowBaseline`.
#[test]
fn below_baseline() {
    let files = [resolved(Some("1"), "abc", 1)];
    let rows = [applied(
        2,
        Some("2"),
        "abc",
        MigrationType::Baseline,
        None,
        true,
    )];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "2");
    assert_eq!(s.state(&s.all()[0]), MigrationState::BelowBaseline);
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
}

/// From `MigrationInfoServiceImplSmallTest.missing`.
#[test]
fn missing() {
    let files = [resolved(Some("2"), "abc", 2)];
    let rows = [sql(1, "1"), sql(2, "2")];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "2");
    assert_eq!(s.state(&s.all()[0]), MigrationState::MissingSuccess);
    assert_eq!(s.all().len(), 2);
    assert_eq!(s.pending().len(), 0);
}

/// From `MigrationInfoServiceImplSmallTest.schemaCreation`.
#[test]
fn schema_creation() {
    let files = [resolved(Some("1"), "abc", 1)];
    let rows = [
        applied(
            0,
            Some("0"),
            "<< Flyway Schema Creation >>",
            MigrationType::Schema,
            None,
            true,
        ),
        sql(1, "1"),
    ];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &lenient(),
    );
    assert_eq!(current_version(&s), "1");
    assert_eq!(
        states(&s),
        [MigrationState::Success, MigrationState::Success]
    );
    assert_eq!(s.pending().len(), 0);
}

/// From `MigrationInfoImplSmallTest.validate`: a checksum mismatch names both checksums.
#[test]
fn validate_checksum_mismatch() {
    let files = [resolved(Some("1"), "test", 456)];
    let rows = [applied(
        1,
        Some("1"),
        "test",
        MigrationType::Sql,
        Some(123),
        true,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        s.validate(),
        [
            "Migration checksum mismatch for migration version 1\n-> Applied to database : \
          123\n-> Resolved locally    : 456\nEither revert the changes to the migration, or run \
          repair to update the schema history."
        ]
    );
}

/// From `MigrationInfoImplSmallTest.validateFuture`: without `*:future`, a row newer than the
/// files is "not resolved".
#[test]
fn validate_future() {
    let rows = [applied(
        1,
        Some("1"),
        "test",
        MigrationType::Sql,
        Some(123),
        true,
    )];
    let s = service(&[], &rows, &MigrationVersion::latest(), false, &[]);
    assert!(s.validate()[0].contains("not resolved"));
}

/// From `MigrationInfoImplSmallTest.validateFailed`.
#[test]
fn validate_failed() {
    let files = [resolved(Some("1"), "test", 123)];
    let rows = [applied(
        1,
        Some("1"),
        "test",
        MigrationType::Sql,
        Some(123),
        false,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        s.validate(),
        [
            "Detected failed migration to version 1 (test).\nPlease remove any half-completed \
          changes then run repair to fix the schema history."
        ]
    );
}

/// From `MigrationInfoImplSmallTest.compareToRepeatable`: applied rows by rank, then versioned
/// files, then repeatable ones.
#[test]
fn compare_to_repeatable() {
    let b = resolved(None, "B", 1);
    let c = resolved(None, "C", 1);
    let a = resolved(None, "A", 1);
    let v1 = resolved(Some("1"), "V1", 1);
    let v6 = resolved(Some("6"), "V2", 1);
    let rows = [
        applied(5, None, "C", MigrationType::Sql, None, true),
        applied(6, Some("1"), "V1", MigrationType::Sql, None, true),
        applied(7, None, "B", MigrationType::Sql, Some(123), true),
        applied(10, None, "A", MigrationType::Sql, None, true),
    ];
    let mut s = service(&[], &[], &MigrationVersion::latest(), false, &[]);
    s.context.latest_repeatable_runs = HashMap::from([
        ("A".to_owned(), 10),
        ("B".to_owned(), 7),
        ("C".to_owned(), 5),
    ]);
    let info = |resolved: &'static ResolvedMigration,
                applied: Option<&'static AppliedMigration>| Info {
        resolved: Some(resolved),
        applied,
        out_of_order: false,
        deleted: false,
    };
    let leak = |m: ResolvedMigration| -> &'static ResolvedMigration { Box::leak(Box::new(m)) };
    let rows: &'static [AppliedMigration] = Box::leak(Box::new(rows));
    let b = leak(b);
    let ordered = [
        info(leak(c), Some(&rows[0])),
        info(leak(v1), Some(&rows[1])),
        info(b, Some(&rows[2])),
        info(leak(a), Some(&rows[3])),
        info(leak(v6), None),
        info(b, None),
    ];
    for (i, x) in ordered.iter().enumerate() {
        for (j, y) in ordered.iter().enumerate() {
            assert_eq!(s.compare(x, y), i.cmp(&j), "{i} against {j}");
        }
    }
}

#[test]
fn validate_patterns_are_read_as_flyway_reads_them() {
    assert_eq!(
        ValidatePattern::parse(" Versioned : MISSING ").unwrap(),
        ValidatePattern::of("versioned", "missing")
    );
    // Java's split drops the empty part at the end.
    assert!(ValidatePattern::parse("*:pending:").is_ok());
    assert_eq!(
        ValidatePattern::parse("*:pending:x").unwrap_err(),
        "Invalid pattern '*:pending:x'. Pattern must be of the form \
         <migration_type>:<migration_state> See https://help.red-gate.com/help/flyway-cli13/\
         help_10.aspx?topic=reference/configuration/flyway-namespace/\
         flyway-ignore-migration-patterns-setting for full details"
    );
    assert_eq!(
        ValidatePattern::parse("Undo:missing").unwrap_err(),
        "Invalid migration type 'Undo'. Valid types are: [*, repeatable, versioned]"
    );
    assert_eq!(
        ValidatePattern::parse("*:Failed").unwrap_err(),
        "Invalid migration state 'Failed'. Valid states are: [*, missing, pending, ignored, \
         future]"
    );
    let missing = ValidatePattern::parse("versioned:missing").unwrap();
    assert!(missing.matches(true, MigrationState::MissingSuccess));
    assert!(!missing.matches(false, MigrationState::MissingSuccess));
    // By display name: a failed missing row is "Failed (Missing)", not "Missing".
    assert!(!missing.matches(true, MigrationState::MissingFailed));
    assert!(is_missing_ignored(&patterns(&[
        "versioned:missing",
        "repeatable:missing"
    ])));
    assert!(!is_missing_ignored(&patterns(&["versioned:missing"])));
    assert!(is_future_ignored(&patterns(&["*:future"])));
    assert!(is_pending_ignored(&ignore_all()));
}

#[test]
fn a_repeatable_runs_again_when_its_file_changes() {
    let files = [resolved(None, "views", 2)];
    let rows = [
        applied(1, None, "views", MigrationType::Sql, Some(1), true),
        applied(2, None, "views", MigrationType::Sql, Some(1), true),
    ];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        states(&s),
        [
            MigrationState::Superseded,
            MigrationState::Outdated,
            MigrationState::Pending
        ]
    );
    assert_eq!(s.pending().len(), 1);
    assert_eq!(
        s.validate(),
        [
            "Detected outdated resolved repeatable migration that should be re-applied to \
             database: views.\nRun migrate to execute this migration.",
            "Detected resolved repeatable migration not applied to database: views.\nTo fix \
             this error, either run migrate, or set 'ignore_migration_patterns' to '*:pending'."
        ]
    );
    let unchanged = [resolved(None, "views", 1)];
    let s = service(&unchanged, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        states(&s),
        [MigrationState::Superseded, MigrationState::Success]
    );
    assert!(s.validate().is_empty());
}

#[test]
fn a_repeatable_is_matched_by_its_checksum_before_placeholders_too() {
    let mut file = resolved(None, "views", 2);
    file.equivalent_checksum = Some(9);
    let rows = [applied(1, None, "views", MigrationType::Sql, Some(9), true)];
    let s = service(
        std::slice::from_ref(&file),
        &rows,
        &MigrationVersion::latest(),
        false,
        &[],
    );
    assert_eq!(states(&s), [MigrationState::Success]);
}

#[test]
fn a_deleted_row_and_its_delete_row() {
    let files = [resolved(Some("2"), "abc", 2)];
    let rows = [
        sql(1, "1"),
        sql(2, "2"),
        applied(3, Some("1"), "abc", MigrationType::Delete, None, true),
    ];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        states(&s),
        [MigrationState::Deleted, MigrationState::Success]
    );
    assert!(s.validate().is_empty());
    let twice = [
        sql(1, "1"),
        applied(2, Some("1"), "abc", MigrationType::Delete, None, true),
        applied(3, Some("1"), "abc", MigrationType::Delete, None, true),
    ];
    let error = InfoService::refresh(
        &[],
        &twice,
        &Refresh {
            target: &MigrationVersion::latest(),
            out_of_order: false,
            ignore_patterns: &[],
            fail_on_missing_target: true,
        },
    )
    .unwrap_err();
    assert_eq!(
        error,
        "Corrupted schema history: multiple delete entries for version 1"
    );
}

#[test]
fn a_failed_repeatable_and_a_failed_future_row() {
    let files = [resolved(None, "views", 1)];
    let rows = [applied(
        1,
        None,
        "views",
        MigrationType::Sql,
        Some(1),
        false,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(s.failed().len(), 1);
    assert_eq!(
        s.validate()[0],
        "Detected failed repeatable migration: views.\nPlease remove any half-completed changes \
         then run repair to fix the schema history."
    );
    let rows = [
        sql(1, "1"),
        applied(2, Some("2"), "x", MigrationType::Sql, None, false),
    ];
    let files = [resolved(Some("1"), "abc", 1)];
    let s = service(
        &files,
        &rows,
        &MigrationVersion::latest(),
        false,
        &patterns(&["*:future"]),
    );
    assert_eq!(s.state(&s.all()[1]), MigrationState::FutureFailed);
    assert!(s.validate().is_empty());
}

#[test]
fn a_type_or_description_mismatch_is_named() {
    let files = [resolved(Some("1"), "new name", 1)];
    let rows = [applied(
        1,
        Some("1"),
        "old name",
        MigrationType::Sql,
        Some(1),
        true,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        s.validate(),
        [
            "Migration description mismatch for migration version 1\n-> Applied to database : old \
          name\n-> Resolved locally    : new name\nEither revert the changes to the migration, \
          or run repair to update the schema history."
        ]
    );
    let rows = [applied(
        1,
        Some("1"),
        "new name",
        MigrationType::Jdbc,
        Some(1),
        true,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    // A row and a file of different types are two migrations: the row is missing its file.
    assert_eq!(s.all().len(), 2);
    // A repeatable is found by its description, so its type can differ.
    let views = [resolved(None, "views", 1)];
    let rows = [applied(
        1,
        None,
        "views",
        MigrationType::Jdbc,
        Some(1),
        true,
    )];
    let s = service(&views, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        s.validate(),
        [
            "Migration type mismatch for migration x\n-> Applied to database : JDBC\n-> Resolved \
          locally    : SQL\nEither revert the changes to the migration, or run repair to update \
          the schema history."
        ]
    );
    // A row without a checksum matches any file (Flyway's `isChecksumMatching`).
    let rows = [applied(
        1,
        Some("1"),
        "new name",
        MigrationType::Sql,
        None,
        true,
    )];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert!(s.validate().is_empty());
}

#[test]
fn target_above_and_missing() {
    let files = [
        resolved(Some("1"), "a", 1),
        resolved(Some("2"), "b", 2),
        resolved(Some("3"), "c", 3),
    ];
    let two = version("2");
    let s = service(&files, &[], &two, false, &[]);
    assert_eq!(
        states(&s),
        [
            MigrationState::Pending,
            MigrationState::Pending,
            MigrationState::AboveTarget
        ]
    );
    let error = InfoService::refresh(
        &files,
        &[],
        &Refresh {
            target: &version("2.5"),
            out_of_order: false,
            ignore_patterns: &[],
            fail_on_missing_target: true,
        },
    )
    .unwrap_err();
    assert_eq!(
        error,
        "No migration with a target version 2.5 could be found. Ensure target is specified \
         correctly and the migration exists."
    );
    let next = MigrationVersion::from_setting("next").unwrap();
    let rows = [sql(1, "1")];
    let s = service(&files, &rows, &next, false, &[]);
    assert_eq!(
        states(&s),
        [
            MigrationState::Success,
            MigrationState::Pending,
            MigrationState::AboveTarget
        ]
    );
}

#[test]
fn a_baseline_migration_runs_on_an_empty_history_instead_of_the_files_below_it() {
    let files = [
        resolved(Some("1"), "a", 1),
        resolved(Some("2"), "b", 2),
        baseline_file("2"),
        resolved(Some("3"), "c", 3),
    ];
    let s = service(&files, &[], &MigrationVersion::latest(), false, &[]);
    let names: Vec<(String, MigrationState)> = s
        .all()
        .iter()
        .map(|i| (format!("{}:{}", i.version().unwrap(), i.kind()), s.state(i)))
        .collect();
    assert_eq!(
        names,
        [
            ("1:SQL".to_owned(), MigrationState::BelowBaseline),
            ("2:SQL".to_owned(), MigrationState::BaselineIgnored),
            ("2:SQL_BASELINE".to_owned(), MigrationState::Pending),
            ("3:SQL".to_owned(), MigrationState::Pending),
        ]
    );
    // Once anything is applied, baseline migrations are skipped, and validation doesn't mind.
    let rows = [sql(1, "1")];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    let b = s
        .all()
        .iter()
        .find(|i| i.kind() == MigrationType::SqlBaseline)
        .unwrap();
    assert_eq!(s.state(b), MigrationState::Ignored);
    assert!(s.validate_one(b).is_none());
    // Applied: the baseline migration's row is "Baseline", and versions at or below it are
    // below the baseline.
    let rows = [AppliedMigration {
        checksum: Some(7),
        ..applied(
            1,
            Some("2"),
            "base",
            MigrationType::SqlBaseline,
            Some(7),
            true,
        )
    }];
    let s = service(&files, &rows, &MigrationVersion::latest(), false, &[]);
    assert_eq!(
        states(&s),
        [
            MigrationState::BelowBaseline,
            MigrationState::BaselineIgnored,
            MigrationState::Baseline,
            MigrationState::Pending
        ]
    );
}

#[test]
fn the_merge_sort_keeps_equal_items_in_order_and_never_fails() {
    let mut items = vec![(2, 'a'), (1, 'b'), (2, 'c'), (1, 'd')];
    merge_sort(&mut items, &|x, y| x.0.cmp(&y.0));
    assert_eq!(items, [(1, 'b'), (1, 'd'), (2, 'a'), (2, 'c')]);
    // A comparison that isn't an order at all still sorts without failing.
    let mut items: Vec<i32> = (0..50).collect();
    merge_sort(&mut items, &|x, y| {
        if (x + y) % 3 == 0 {
            Ordering::Less
        } else {
            Ordering::Greater
        }
    });
    assert_eq!(items.len(), 50);
}
