//! Flyway's scanner and SQL migration resolvers: the migrations in the locations, each with its
//! version, description, script path and checksum.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use super::MigrationLocation;
use super::checksum::checksum;
use super::names::{NameKind, NameRules, java_compare};
use super::placeholders::Placeholders;
use super::script_config::ScriptConfig;
use super::version::MigrationVersion;

/// A `.sql` file found in a location.
#[derive(Clone, Debug)]
pub(crate) struct Resource {
    /// The path inside the location, with `/` (Flyway's `getRelativePath`): the history's
    /// `script`.
    pub relative_path: String,
    pub file_name: String,
    /// The file's path as its location gives it (Flyway's `getAbsolutePath`): the folder joined
    /// with the path inside it; for embedded files, the path inside the binary.
    pub absolute_path: String,
    /// Where the file is: its absolute path, or its path inside the binary for embedded files.
    pub physical_location: String,
    pub text: String,
    /// The `.sql.conf` file beside it, if any.
    pub conf: Option<String>,
}

/// The migration types Flyway 13.10.3 knows, as the history's `type` column holds them: its
/// `CoreMigrationType` and the baseline-migration plugin's `BaselineMigrationType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MigrationType {
    Schema,
    Baseline,
    Delete,
    Sql,
    Jdbc,
    Script,
    UndoScript,
    Custom,
    SqlBaseline,
    JdbcBaseline,
}

impl MigrationType {
    /// A history row's type, as Flyway's `handlesType` and `fromString` read it: `SPRING_JDBC`
    /// is `JDBC`; any other name is refused with Flyway's words (it reads none of Flyway
    /// Teams' types).
    pub(crate) fn from_column(text: &str) -> Result<MigrationType, String> {
        Ok(match text {
            "SCHEMA" => MigrationType::Schema,
            "BASELINE" => MigrationType::Baseline,
            "DELETE" => MigrationType::Delete,
            "SQL" => MigrationType::Sql,
            "JDBC" | "SPRING_JDBC" => MigrationType::Jdbc,
            "SCRIPT" => MigrationType::Script,
            "UNDO_SCRIPT" => MigrationType::UndoScript,
            "CUSTOM" => MigrationType::Custom,
            "SQL_BASELINE" => MigrationType::SqlBaseline,
            "JDBC_BASELINE" => MigrationType::JdbcBaseline,
            other => {
                // Flyway goes on "You might be missing a required extension JAR on the
                // classpath.": ekbatan-rs has no extensions to add.
                return Err(format!(
                    "Unknown migration type '{other}' found in schema history."
                ));
            }
        })
    }

    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            MigrationType::Schema => "SCHEMA",
            MigrationType::Baseline => "BASELINE",
            MigrationType::Delete => "DELETE",
            MigrationType::Sql => "SQL",
            MigrationType::Jdbc => "JDBC",
            MigrationType::Script => "SCRIPT",
            MigrationType::UndoScript => "UNDO_SCRIPT",
            MigrationType::Custom => "CUSTOM",
            MigrationType::SqlBaseline => "SQL_BASELINE",
            MigrationType::JdbcBaseline => "JDBC_BASELINE",
        }
    }

    /// Flyway's `isSynthetic`: a row no file stands behind.
    pub(crate) fn is_synthetic(&self) -> bool {
        matches!(
            self,
            MigrationType::Schema | MigrationType::Baseline | MigrationType::Delete
        )
    }

    /// Flyway's `isBaseline`: the baseline marker and the baseline migrations.
    pub(crate) fn is_baseline(&self) -> bool {
        matches!(
            self,
            MigrationType::Baseline | MigrationType::SqlBaseline | MigrationType::JdbcBaseline
        )
    }

    /// A baseline migration's row (Flyway's `BaselineAppliedMigration`), not the marker.
    pub(crate) fn is_baseline_migration(&self) -> bool {
        matches!(
            self,
            MigrationType::SqlBaseline | MigrationType::JdbcBaseline
        )
    }

    pub(crate) fn is_undo(&self) -> bool {
        matches!(self, MigrationType::UndoScript)
    }
}

impl std::fmt::Display for MigrationType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A migration found in the locations (Flyway's `ResolvedMigrationImpl`).
#[derive(Clone, Debug)]
pub(crate) struct ResolvedMigration {
    /// `None` for a repeatable.
    pub version: Option<MigrationVersion>,
    pub description: String,
    pub script: String,
    /// The checksum recorded when it runs: a repeatable's after its placeholders are filled in.
    pub checksum: i32,
    /// A repeatable's checksum as written, also accepted.
    pub equivalent_checksum: Option<i32>,
    pub kind: MigrationType,
    /// Flyway's `getAbsolutePath` of its file, for error messages.
    pub absolute_path: String,
    pub physical_location: String,
    pub file_name: String,
    /// The text as written.
    pub text: String,
    pub conf: ScriptConfig,
}

impl ResolvedMigration {
    /// Flyway's `checksumMatches`.
    pub(crate) fn checksum_matches(&self, applied: Option<i32>) -> bool {
        applied == Some(self.checksum)
            || (self.equivalent_checksum.is_some() && applied == self.equivalent_checksum)
    }

    /// Flyway's `checksumMatchesWithoutBeingIdentical`: the applied checksum is the one before
    /// placeholders were filled in.
    pub(crate) fn checksum_matches_without_being_identical(&self, applied: Option<i32>) -> bool {
        applied == self.equivalent_checksum && applied != Some(self.checksum)
    }

    /// Flyway's `ResolvedMigrationImpl.equals`: the same migration, wherever it was found.
    fn same_as(&self, other: &ResolvedMigration) -> bool {
        self.checksum == other.checksum
            && self.equivalent_checksum == other.equivalent_checksum
            && self.description == other.description
            && self.script == other.script
            && self.kind == other.kind
            && self.version == other.version
    }
}

/// Flyway's `ResolvedMigrationComparator`: versions up, then repeatables by description.
pub(crate) fn compare_resolved(a: &ResolvedMigration, b: &ResolvedMigration) -> Ordering {
    match (&a.version, &b.version) {
        (Some(x), Some(y)) => x.compare(y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => java_compare(&a.description, &b.description),
    }
}

/// Every migration-suffixed file (`.sql`) in the locations, in Flyway's order: location by
/// location, each sorted by its path. A folder that isn't there is skipped with Flyway's ERROR
/// line, or refused when `fail_on_missing_locations`.
pub(crate) fn scan(
    locations: &[MigrationLocation],
    names: &NameRules,
    fail_on_missing_locations: bool,
) -> Result<Vec<Resource>, String> {
    let mut resources = Vec::new();
    for location in locations {
        match location {
            MigrationLocation::Dir(dir) => {
                resources.extend(scan_dir(dir, names, fail_on_missing_locations)?);
            }
            MigrationLocation::Embedded(files) => {
                let mut found: Vec<Resource> = files
                    .iter()
                    .filter(|(path, _)| names.starts_and_ends_with(&file_name(path), ""))
                    .map(|(path, text)| Resource {
                        relative_path: (*path).to_owned(),
                        file_name: file_name(path),
                        absolute_path: (*path).to_owned(),
                        physical_location: (*path).to_owned(),
                        text: (*text).to_owned(),
                        conf: files
                            .iter()
                            .find(|(conf, _)| *conf == format!("{path}.conf"))
                            .map(|(_, text)| (*text).to_owned()),
                    })
                    .collect();
                found.sort_by(|a, b| java_compare(&a.relative_path, &b.relative_path));
                resources.extend(found);
            }
        }
    }
    Ok(resources)
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

/// Flyway's `FileSystemScanner`: the folder and its subfolders, hidden subfolders skipped.
fn scan_dir(
    dir: &Path,
    names: &NameRules,
    fail_on_missing_locations: bool,
) -> Result<Vec<Resource>, String> {
    let problem = if !dir.exists() {
        Some("not found")
    } else if !dir.is_dir() {
        Some("not a directory")
    } else {
        None
    };
    if let Some(problem) = problem {
        let hint = if dir.is_absolute() {
            String::new()
        } else {
            let cwd = std::env::current_dir().unwrap_or_default();
            format!(
                " Resolved to '{}'. If this is not where your migrations are, check that your \
                 working directory is set correctly (working directory: '{}').",
                cwd.join(dir).display(),
                cwd.display()
            )
        };
        if fail_on_missing_locations {
            return Err(format!(
                "Failed to find filesystem location: {} ({problem}){hint}",
                dir.display()
            ));
        }
        tracing::error!(
            "Skipping filesystem location: {} ({problem}){hint}",
            dir.display()
        );
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    collect_files(dir, &mut paths).map_err(|e| {
        format!(
            "Failed to find filesystem location: {} (unable to access folder): {e}",
            dir.display()
        )
    })?;
    let mut resources = Vec::new();
    for path in paths {
        let relative = path
            .strip_prefix(dir)
            .unwrap_or(&path)
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if !names.starts_and_ends_with(&file_name(&relative), "") {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            // Flyway skips a file it can't read.
            Err(_) => continue,
        };
        let text = String::from_utf8(bytes).map_err(|_| {
            format!(
                "Unable to read {}: migrations are read as UTF-8, and this file isn't",
                path.display()
            )
        })?;
        let conf_path = PathBuf::from(format!("{}.conf", path.display()));
        let conf = match std::fs::read(&conf_path) {
            Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
                format!(
                    "Unable to read {}: script configuration is read as UTF-8, and this file isn't",
                    conf_path.display()
                )
            })?),
            Err(_) => None,
        };
        let absolute = std::path::absolute(&path).unwrap_or(path.clone());
        resources.push(Resource {
            absolute_path: path.display().to_string(),
            file_name: file_name(&relative),
            relative_path: relative,
            physical_location: absolute.display().to_string(),
            text,
            conf,
        });
    }
    resources.sort_by(|a, b| java_compare(&a.relative_path, &b.relative_path));
    Ok(resources)
}

fn collect_files(dir: &Path, into: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = std::fs::metadata(&path).map(|m| m.file_type());
        match file_type {
            Ok(kind) if kind.is_dir() => {
                // Flyway skips hidden folders (a name starting with `.` on Unix).
                if entry.file_name().to_string_lossy().starts_with('.') {
                    tracing::debug!("Skipping hidden directory: {}", path.display());
                    continue;
                }
                collect_files(&path, into)?;
            }
            Ok(_) => into.push(path),
            Err(_) => continue,
        }
    }
    Ok(())
}

/// What resolving needs besides the files: the names, the placeholders (with Flyway's
/// built-in ones) and whether they are filled in.
pub(crate) struct ResolveSettings<'a> {
    pub names: &'a NameRules,
    pub placeholders: &'a Placeholders,
    pub placeholder_replacement: bool,
}

/// Flyway's `CompositeMigrationResolver` over its SQL and baseline-migration resolvers: every
/// migration, sorted, the same file found twice counted once, two with one version refused.
pub(crate) fn resolve(
    resources: &[Resource],
    settings: &ResolveSettings<'_>,
) -> Result<Vec<ResolvedMigration>, String> {
    let names = settings.names;
    // SQL callbacks run at Flyway's events; they are not built here, so a file named as one is
    // refused rather than left unrun.
    for resource in resources {
        if names.starts_and_ends_with(&resource.file_name, "")
            && names
                .parse(&resource.file_name)
                .is_ok_and(|name| name.kind == NameKind::Callback)
        {
            return Err(format!(
                "{} is named as a Flyway SQL callback; callbacks are not supported by ekbatan-rs's \
                 migrator (rename it, or move it out of the migration locations)",
                resource.relative_path
            ));
        }
    }
    let mut found: Vec<ResolvedMigration> = Vec::new();
    for (prefix, repeatable, kind) in [
        (&names.versioned_prefix, false, MigrationType::Sql),
        (&names.repeatable_prefix, true, MigrationType::Sql),
        (&names.baseline_prefix, false, MigrationType::SqlBaseline),
    ] {
        for resource in resources {
            if !names.starts_and_ends_with(&resource.file_name, prefix) {
                continue;
            }
            let Ok(name) = names.parse(&resource.file_name) else {
                continue;
            };
            if name.kind == NameKind::Callback || &name.prefix != prefix {
                continue;
            }
            let mut placeholders = settings.placeholders.clone();
            placeholders.insert_builtin("filename", &resource.file_name);
            let conf = match &resource.conf {
                Some(text) => ScriptConfig::parse(
                    text,
                    &placeholders,
                    &format!("{}.conf", resource.relative_path),
                )?,
                None => ScriptConfig::default(),
            };
            let raw = checksum(&resource.text);
            let replacement = conf
                .placeholder_replacement
                .unwrap_or(settings.placeholder_replacement);
            let (checksum_value, equivalent) = if repeatable {
                let filled = if replacement {
                    checksum(
                        &placeholders
                            .replace(&resource.text)
                            .map_err(|e| e.message)?,
                    )
                } else {
                    raw
                };
                (filled, Some(raw))
            } else {
                (raw, None)
            };
            let version = if name.version.is_empty() {
                None
            } else {
                Some(MigrationVersion::parse(&name.version)?)
            };
            found.push(ResolvedMigration {
                version,
                description: name.description,
                script: resource.relative_path.clone(),
                checksum: checksum_value,
                equivalent_checksum: equivalent,
                kind,
                absolute_path: resource.absolute_path.clone(),
                physical_location: resource.physical_location.clone(),
                file_name: resource.file_name.clone(),
                text: resource.text.clone(),
                conf,
            });
        }
    }
    // The same migration found in two locations counts once.
    let mut unique: Vec<ResolvedMigration> = Vec::new();
    for migration in found {
        if !unique.iter().any(|kept| kept.same_as(&migration)) {
            unique.push(migration);
        }
    }
    unique.sort_by(compare_resolved);
    check_for_incompatibilities(&unique)?;
    Ok(unique)
}

/// Flyway's `checkForIncompatibilities`, with its words.
fn check_for_incompatibilities(migrations: &[ResolvedMigration]) -> Result<(), String> {
    for pair in migrations.windows(2) {
        let (current, next) = (&pair[0], &pair[1]);
        // A baseline migration and a versioned one may share a version.
        let comparable = (current.kind == MigrationType::SqlBaseline)
            == (next.kind == MigrationType::SqlBaseline);
        if comparable && compare_resolved(current, next) == Ordering::Equal {
            if let Some(version) = &current.version {
                return Err(format!(
                    "Found more than one migration with version {version}\nOffenders:\n-> {} \
                     ({})\n-> {} ({})",
                    current.physical_location,
                    current.kind.as_str(),
                    next.physical_location,
                    next.kind.as_str()
                ));
            }
            return Err(format!(
                "Found more than one repeatable migration with description {}\nOffenders:\n-> \
                 {} ({})\n-> {} ({})",
                current.description,
                current.physical_location,
                current.kind.as_str(),
                next.physical_location,
                next.kind.as_str()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `SqlMigrationResolverSmallTest` and `CompositeMigrationResolverSmallTest`.
    use super::*;

    fn placeholders() -> Placeholders {
        Placeholders::new("${", "}", ":")
    }

    fn resolve_in(locations: &[MigrationLocation]) -> Result<Vec<ResolvedMigration>, String> {
        let names = NameRules::default();
        let resources = scan(locations, &names, false)?;
        let placeholders = placeholders();
        resolve(
            &resources,
            &ResolveSettings {
                names: &names,
                placeholders: &placeholders,
                placeholder_replacement: true,
            },
        )
    }

    struct Folder(tempdir::Dir);

    mod tempdir {
        use std::path::{Path, PathBuf};
        pub struct Dir(pub PathBuf);
        impl Dir {
            pub fn new(name: &str) -> Dir {
                let path = std::env::temp_dir().join(format!(
                    "ekbatan-resolver-{name}-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Dir(path)
            }
            pub fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    impl Folder {
        fn new(name: &str, files: &[(&str, &str)]) -> Folder {
            let dir = tempdir::Dir::new(name);
            for (path, text) in files {
                let file = dir.path().join(path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            Folder(dir)
        }

        fn location(&self) -> MigrationLocation {
            MigrationLocation::Dir(self.0.path().to_path_buf())
        }
    }

    /// `SqlMigrationResolverSmallTest.resolveMigrations`: subfolders are read, and the script is
    /// the path inside the location.
    #[test]
    fn resolve_migrations() {
        let folder = Folder::new(
            "subdirs",
            &[
                ("dir1/V1__First.sql", "SELECT 1;"),
                ("V1_1__Populate_table.sql", "SELECT 2;"),
                ("dir2/V2_0__Add_foreign_key.sql", "SELECT 3;"),
                (".hidden/V9__hidden.sql", "SELECT 9;"),
                ("README.md", "not a migration"),
            ],
        );
        let migrations = resolve_in(&[folder.location()]).unwrap();
        let scripts: Vec<&str> = migrations.iter().map(|m| m.script.as_str()).collect();
        assert_eq!(
            scripts,
            [
                "dir1/V1__First.sql",
                "V1_1__Populate_table.sql",
                "dir2/V2_0__Add_foreign_key.sql"
            ]
        );
        assert_eq!(migrations[1].version.as_ref().unwrap().text(), "1.1");
        assert_eq!(migrations[1].description, "Populate table");
        assert_eq!(migrations[2].version.as_ref().unwrap().text(), "2.0");
    }

    /// `SqlMigrationResolverSmallTest.resolveMigrationsNonExisting`: a missing folder is skipped.
    #[test]
    fn resolve_migrations_non_existing() {
        let missing = MigrationLocation::Dir(PathBuf::from("/nonexisting/ekbatan/migrations"));
        assert!(
            resolve_in(std::slice::from_ref(&missing))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            scan(&[missing], &NameRules::default(), true).unwrap_err(),
            "Failed to find filesystem location: /nonexisting/ekbatan/migrations (not found)"
        );
    }

    /// `CompositeMigrationResolverSmallTest.resolveMigrationsMultipleLocations`: versions up,
    /// then repeatables by description.
    #[test]
    fn resolve_migrations_multiple_locations() {
        let one = Folder::new(
            "multi1",
            &[("V2__b.sql", "SELECT 2;"), ("R__z.sql", "SELECT 'z';")],
        );
        let two = Folder::new(
            "multi2",
            &[("V1__a.sql", "SELECT 1;"), ("R__a.sql", "SELECT 'a';")],
        );
        let migrations = resolve_in(&[one.location(), two.location()]).unwrap();
        let scripts: Vec<&str> = migrations.iter().map(|m| m.script.as_str()).collect();
        assert_eq!(scripts, ["V1__a.sql", "V2__b.sql", "R__a.sql", "R__z.sql"]);
    }

    /// `CompositeMigrationResolverSmallTest.collectMigrationsExactDuplicatesInDifferentLocations`
    #[test]
    fn exact_duplicates_in_different_locations_count_once() {
        let one = Folder::new("dup1", &[("V1__a.sql", "SELECT 1;")]);
        let two = Folder::new("dup2", &[("V1__a.sql", "SELECT 1;")]);
        assert_eq!(
            resolve_in(&[one.location(), two.location()]).unwrap().len(),
            1
        );
    }

    /// `CompositeMigrationResolverSmallTest.checkForIncompatibilitiesMessage`
    #[test]
    fn check_for_incompatibilities_message() {
        let one = Folder::new("clash1", &[("V1__a.sql", "SELECT 1;")]);
        let two = Folder::new("clash2", &[("V1_0__b.sql", "SELECT 2;")]);
        let error = resolve_in(&[one.location(), two.location()]).unwrap_err();
        let first = std::path::absolute(one.0.path().join("V1__a.sql")).unwrap();
        let second = std::path::absolute(two.0.path().join("V1_0__b.sql")).unwrap();
        assert_eq!(
            error,
            format!(
                "Found more than one migration with version 1\nOffenders:\n-> {} (SQL)\n-> {} (SQL)",
                first.display(),
                second.display()
            )
        );
        let three = Folder::new(
            "clash3",
            &[
                ("R__same.sql", "SELECT 1;"),
                ("sub/R__same.sql", "SELECT 2;"),
            ],
        );
        assert!(resolve_in(&[three.location()]).unwrap_err().starts_with(
            "Found more than one repeatable migration with description same\nOffenders:\n"
        ));
    }

    /// `CompositeMigrationResolverSmallTest.checkForIncompatibilitiesNoConflict`
    #[test]
    fn check_for_incompatibilities_no_conflict() {
        let folder = Folder::new(
            "noclash",
            &[
                ("V1__a.sql", "SELECT 1;"),
                ("V2__b.sql", "SELECT 2;"),
                ("B2__base.sql", "SELECT 0;"),
            ],
        );
        let migrations = resolve_in(&[folder.location()]).unwrap();
        assert_eq!(migrations.len(), 3);
        assert_eq!(migrations[2].kind, MigrationType::SqlBaseline);
    }

    #[test]
    fn repeatable_checksums_fill_in_placeholders() {
        let folder = Folder::new(
            "placeholders",
            &[
                (
                    "R__view.sql",
                    "CREATE VIEW v AS SELECT '${flyway:filename}' AS f;",
                ),
                ("V1__a.sql", "SELECT '${x}';"),
            ],
        );
        let migrations = resolve_in(&[folder.location()]).unwrap();
        let repeatable = &migrations[1];
        assert_eq!(
            repeatable.checksum,
            checksum("CREATE VIEW v AS SELECT 'R__view.sql' AS f;")
        );
        assert_eq!(
            repeatable.equivalent_checksum,
            Some(checksum(
                "CREATE VIEW v AS SELECT '${flyway:filename}' AS f;"
            ))
        );
        // A versioned file's checksum is of the text as written.
        assert_eq!(migrations[0].checksum, checksum("SELECT '${x}';"));
        assert!(repeatable.checksum_matches(repeatable.equivalent_checksum));
        assert!(
            repeatable.checksum_matches_without_being_identical(repeatable.equivalent_checksum)
        );
        assert!(!repeatable.checksum_matches_without_being_identical(Some(repeatable.checksum)));
    }

    #[test]
    fn a_repeatable_with_a_missing_placeholder_is_refused() {
        let folder = Folder::new("missing", &[("R__view.sql", "SELECT '${nothing}';")]);
        assert_eq!(
            resolve_in(&[folder.location()]).unwrap_err(),
            "No value provided for placeholder: ${nothing}.  Check your configuration!"
        );
    }

    #[test]
    fn script_configuration_beside_a_file() {
        let folder = Folder::new(
            "conf",
            &[
                ("V1__a.sql", "SELECT 1;"),
                ("V1__a.sql.conf", "executeInTransaction=false\n"),
            ],
        );
        let migrations = resolve_in(&[folder.location()]).unwrap();
        assert_eq!(migrations.len(), 1);
        assert_eq!(migrations[0].conf.execute_in_transaction, Some(false));
    }

    #[test]
    fn callbacks_are_refused() {
        let folder = Folder::new(
            "callback",
            &[
                ("V1__a.sql", "SELECT 1;"),
                ("sub/afterMigrate.sql", "SELECT 2;"),
            ],
        );
        assert!(
            resolve_in(&[folder.location()])
                .unwrap_err()
                .starts_with("sub/afterMigrate.sql is named as a Flyway SQL callback")
        );
    }

    #[test]
    fn misnamed_files_are_not_migrations() {
        let folder = Folder::new(
            "misnamed",
            &[
                ("V1__a.sql", "SELECT 1;"),
                ("v2__lower.sql", "SELECT 2;"),
                ("R1__x.sql", "SELECT 3;"),
                ("V__x.sql", ""),
            ],
        );
        let migrations = resolve_in(&[folder.location()]).unwrap();
        assert_eq!(migrations.len(), 1);
    }

    #[test]
    fn non_utf8_files_are_refused() {
        let folder = Folder::new("latin1", &[]);
        std::fs::write(folder.0.path().join("V1__a.sql"), b"SELECT '\xe9';").unwrap();
        assert!(
            resolve_in(&[folder.location()])
                .unwrap_err()
                .contains("UTF-8")
        );
    }

    #[test]
    fn embedded_files() {
        static FILES: &[(&str, &str)] = &[
            ("sub/V2__b.sql", "SELECT 2;"),
            ("V1__a.sql", "SELECT 1;"),
            ("V1__a.sql.conf", "executeInTransaction=false"),
        ];
        let migrations = resolve_in(&[MigrationLocation::Embedded(FILES)]).unwrap();
        let scripts: Vec<&str> = migrations.iter().map(|m| m.script.as_str()).collect();
        assert_eq!(scripts, ["V1__a.sql", "sub/V2__b.sql"]);
        assert_eq!(migrations[0].conf.execute_in_transaction, Some(false));
    }
}
