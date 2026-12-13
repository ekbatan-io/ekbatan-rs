//! Flyway's `MigrationInfoService`, `MigrationInfoImpl` and `ValidatePattern`: the files and the
//! history's rows matched up, each with its state, in Flyway's order, and what validation says
//! of each, in Flyway's words.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::history::{AppliedMigration, NO_DESCRIPTION_MARKER, abbreviate_description};
use super::names::java_compare;
use super::resolver::{MigrationType, ResolvedMigration};
use super::version::MigrationVersion;

/// Flyway's help links, as Flyway 13.10.3 writes them.
macro_rules! help_link {
    ($slug:literal) => {
        concat!(
            "https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=",
            $slug
        )
    };
}
#[allow(unused_imports)]
pub(crate) use help_link;

/// What state a migration is in: Flyway's `MigrationState`, with its names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MigrationState {
    /// Not applied yet.
    Pending,
    /// Not applied, and above the `target`.
    AboveTarget,
    /// Not applied, and at or below the baseline: it won't be.
    BelowBaseline,
    /// The baseline migration skipped because the history already has a baseline or migrations
    /// at its version.
    BaselineIgnored,
    /// The baseline row, or a baseline migration that was applied.
    Baseline,
    /// Not applied, and below the newest applied version: it won't be unless `out_of_order`.
    Ignored,
    /// Applied, and its file is gone.
    MissingSuccess,
    /// Failed, and its file is gone.
    MissingFailed,
    /// Applied.
    Success,
    /// Undone (Flyway Teams' `undo`): never seen here.
    Undone,
    /// Flyway Teams' state for an undo migration: never seen here.
    Available,
    /// Applied, and failed.
    Failed,
    /// Applied after a newer version was.
    OutOfOrder,
    /// Applied by a newer release: no file here has its version, and it is newer than all of
    /// them.
    FutureSuccess,
    /// The same, and failed.
    FutureFailed,
    /// A repeatable migration whose file changed since it last ran: it runs again.
    Outdated,
    /// A repeatable migration's earlier run.
    Superseded,
    /// Marked deleted by `repair`.
    Deleted,
}

impl MigrationState {
    /// Flyway's display name: what `info()` shows and `ignoreMigrationPatterns` matches.
    pub fn display_name(self) -> &'static str {
        match self {
            MigrationState::Pending => "Pending",
            MigrationState::AboveTarget => "Above Target",
            MigrationState::BelowBaseline => "Below Baseline",
            MigrationState::BaselineIgnored => "Ignored (Baseline)",
            MigrationState::Baseline => "Baseline",
            MigrationState::Ignored => "Ignored",
            MigrationState::MissingSuccess => "Missing",
            MigrationState::MissingFailed => "Failed (Missing)",
            MigrationState::Success => "Success",
            MigrationState::Undone => "Undone",
            MigrationState::Available => "Available",
            MigrationState::Failed => "Failed",
            MigrationState::OutOfOrder => "Out of Order",
            MigrationState::FutureSuccess => "Future",
            MigrationState::FutureFailed => "Failed (Future)",
            MigrationState::Outdated => "Outdated",
            MigrationState::Superseded => "Superseded",
            MigrationState::Deleted => "Deleted",
        }
    }

    /// Whether a file stands behind it.
    pub fn is_resolved(self) -> bool {
        !matches!(
            self,
            MigrationState::MissingSuccess
                | MigrationState::MissingFailed
                | MigrationState::FutureSuccess
                | MigrationState::FutureFailed
                | MigrationState::Deleted
        )
    }

    /// Whether the history has a row for it.
    pub fn is_applied(self) -> bool {
        !matches!(
            self,
            MigrationState::Pending
                | MigrationState::AboveTarget
                | MigrationState::BelowBaseline
                | MigrationState::BaselineIgnored
                | MigrationState::Ignored
                | MigrationState::Available
        )
    }

    pub fn is_failed(self) -> bool {
        matches!(
            self,
            MigrationState::MissingFailed | MigrationState::Failed | MigrationState::FutureFailed
        )
    }
}

impl std::fmt::Display for MigrationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.display_name())
    }
}

/// One of `ignoreMigrationPatterns` (Flyway's `ValidatePattern`): `type:state`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatePattern {
    kind: String,
    state: String,
}

const VALID_TYPES: &str = "[*, repeatable, versioned]";
const VALID_STATES: &str = "[*, missing, pending, ignored, future]";

impl ValidatePattern {
    /// Flyway's `fromPattern`, with its words.
    pub(crate) fn parse(pattern: &str) -> Result<ValidatePattern, String> {
        // Java's `split(":")`: trailing empty parts are dropped.
        let mut parts: Vec<&str> = pattern.split(':').collect();
        while parts.len() > 1 && parts.last().is_some_and(|p| p.is_empty()) {
            parts.pop();
        }
        if parts.len() != 2 {
            return Err(format!(
                "Invalid pattern '{pattern}'. Pattern must be of the form \
                 <migration_type>:<migration_state> See {} for full details",
                help_link!(
                    "reference/configuration/flyway-namespace/flyway-ignore-migration-patterns-setting"
                )
            ));
        }
        let kind = parts[0].trim().to_lowercase();
        let state = parts[1].trim().to_lowercase();
        if !["*", "repeatable", "versioned"].contains(&kind.as_str()) {
            return Err(format!(
                "Invalid migration type '{}'. Valid types are: {VALID_TYPES}",
                parts[0]
            ));
        }
        if !["*", "missing", "pending", "ignored", "future"].contains(&state.as_str()) {
            return Err(format!(
                "Invalid migration state '{}'. Valid states are: {VALID_STATES}",
                parts[1]
            ));
        }
        Ok(ValidatePattern { kind, state })
    }

    fn of(kind: &str, state: &str) -> ValidatePattern {
        ValidatePattern {
            kind: kind.to_owned(),
            state: state.to_owned(),
        }
    }

    /// Flyway's `matchesMigration`: by the state's display name.
    pub(crate) fn matches(&self, versioned: bool, state: MigrationState) -> bool {
        if !state.display_name().eq_ignore_ascii_case(&self.state) && self.state != "*" {
            return false;
        }
        match self.kind.as_str() {
            "*" => true,
            "versioned" => versioned,
            _ => !versioned,
        }
    }
}

/// Flyway's `ValidatePatternUtils`: whether the patterns ignore a state for both kinds.
fn ignores(patterns: &[ValidatePattern], word: &str, state: MigrationState) -> bool {
    patterns.contains(&ValidatePattern::of("*", word))
        || (patterns.iter().any(|p| p.matches(true, state))
            && patterns.iter().any(|p| p.matches(false, state)))
}

pub(crate) fn is_pending_ignored(patterns: &[ValidatePattern]) -> bool {
    ignores(patterns, "pending", MigrationState::Pending)
}

pub(crate) fn is_ignored_ignored(patterns: &[ValidatePattern]) -> bool {
    ignores(patterns, "ignored", MigrationState::Ignored)
}

pub(crate) fn is_missing_ignored(patterns: &[ValidatePattern]) -> bool {
    ignores(patterns, "missing", MigrationState::MissingSuccess)
}

pub(crate) fn is_future_ignored(patterns: &[ValidatePattern]) -> bool {
    ignores(patterns, "future", MigrationState::FutureSuccess)
}

/// Flyway's `getIgnoreAllPattern`: what `migrate` reads the history with.
pub(crate) fn ignore_all() -> Vec<ValidatePattern> {
    vec![ValidatePattern::of("*", "*")]
}

/// Flyway's `MigrationInfoContext`.
#[derive(Clone, Debug)]
pub(crate) struct Context {
    out_of_order: bool,
    ignore_patterns: Vec<ValidatePattern>,
    target: Option<MigrationVersion>,
    schema: Option<MigrationVersion>,
    pending_baseline: Option<MigrationVersion>,
    applied_baseline: Option<MigrationVersion>,
    last_resolved: MigrationVersion,
    last_applied: MigrationVersion,
    latest_repeatable_runs: HashMap<String, i32>,
}

impl Context {
    fn pending_ignored(&self) -> bool {
        is_pending_ignored(&self.ignore_patterns)
    }

    fn ignored_ignored(&self) -> bool {
        is_ignored_ignored(&self.ignore_patterns)
    }

    fn missing_ignored(&self) -> bool {
        is_missing_ignored(&self.ignore_patterns)
    }

    fn future_ignored(&self) -> bool {
        is_future_ignored(&self.ignore_patterns)
    }

    /// The baseline a not-yet-applied version is compared with: the baseline migration about to
    /// run on an empty history, else the applied baseline.
    fn baseline_for_pending(&self) -> Option<&MigrationVersion> {
        if self.last_applied.is_empty() {
            self.pending_baseline.as_ref()
        } else {
            self.applied_baseline.as_ref()
        }
    }
}

/// `version.compareTo(other)` where `other` may be `null`: a version is above nothing.
fn compare_to(version: &MigrationVersion, other: Option<&MigrationVersion>) -> Ordering {
    other.map_or(Ordering::Greater, |other| version.compare(other))
}

/// A migration with its file, its history row, or both (Flyway's `MigrationInfoImpl`).
#[derive(Clone, Debug)]
pub(crate) struct Info<'a> {
    pub resolved: Option<&'a ResolvedMigration>,
    pub applied: Option<&'a AppliedMigration>,
    out_of_order: bool,
    deleted: bool,
}

impl<'a> Info<'a> {
    pub(crate) fn version(&self) -> Option<&'a MigrationVersion> {
        match (self.applied, self.resolved) {
            (Some(applied), _) => applied.version.as_ref(),
            (None, Some(resolved)) => resolved.version.as_ref(),
            (None, None) => None,
        }
    }

    pub(crate) fn description(&self) -> &'a str {
        match (self.applied, self.resolved) {
            (Some(applied), _) => &applied.description,
            (None, Some(resolved)) => &resolved.description,
            (None, None) => "",
        }
    }

    pub(crate) fn kind(&self) -> MigrationType {
        match (self.applied, self.resolved) {
            (Some(applied), _) => applied.kind,
            (None, Some(resolved)) => resolved.kind,
            (None, None) => MigrationType::Sql,
        }
    }

    pub(crate) fn script(&self) -> &'a str {
        match (self.applied, self.resolved) {
            (Some(applied), _) => &applied.script,
            (None, Some(resolved)) => &resolved.script,
            (None, None) => "",
        }
    }

    pub(crate) fn checksum(&self) -> Option<i32> {
        match (self.applied, self.resolved) {
            (Some(applied), _) => applied.checksum,
            (None, Some(resolved)) => Some(resolved.checksum),
            (None, None) => None,
        }
    }

    pub(crate) fn installed_rank(&self) -> Option<i32> {
        self.applied.map(|applied| applied.installed_rank)
    }

    fn is_versioned(&self) -> bool {
        self.version().is_some()
    }
}

/// Flyway's `ResolvedMigration.getState` (with `BaselineResolvedMigration`'s for a baseline
/// migration): the state of a file with no history row.
fn resolved_state(resolved: &ResolvedMigration, context: &Context) -> MigrationState {
    let mut state = MigrationState::Pending;
    if let Some(version) = &resolved.version {
        let baseline = context.baseline_for_pending();
        state = if compare_to(version, baseline) == Ordering::Less {
            MigrationState::BelowBaseline
        } else if compare_to(version, baseline) == Ordering::Equal {
            MigrationState::BaselineIgnored
        } else if context
            .target
            .as_ref()
            .is_some_and(|target| !target.is_next() && version.compare(target).is_gt())
        {
            MigrationState::AboveTarget
        } else if version.compare(&context.last_applied).is_lt() && !context.out_of_order {
            MigrationState::Ignored
        } else {
            MigrationState::Pending
        };
    }
    if resolved.kind.is_baseline_migration() {
        let applied_or_baseline =
            context.applied_baseline.is_some() || !context.last_applied.is_empty();
        if state == MigrationState::Pending && applied_or_baseline {
            return MigrationState::Ignored;
        }
        if state == MigrationState::BaselineIgnored
            && resolved.version.as_ref() == context.pending_baseline.as_ref()
        {
            return if applied_or_baseline {
                MigrationState::BaselineIgnored
            } else {
                MigrationState::Pending
            };
        }
    }
    state
}

/// Flyway's `BaseAppliedMigration.getMissingState`.
fn missing_state(
    applied: &AppliedMigration,
    resolved: Option<&ResolvedMigration>,
    context: &Context,
) -> Option<MigrationState> {
    let latest = match &applied.version {
        Some(_) => true,
        None => context
            .latest_repeatable_runs
            .get(&applied.description)
            .is_none_or(|rank| *rank == applied.installed_rank),
    };
    if resolved.is_some() || !latest {
        return None;
    }
    if applied.kind == MigrationType::Schema {
        return Some(MigrationState::Success);
    }
    let below_files = applied
        .version
        .as_ref()
        .is_none_or(|version| version.compare(&context.last_resolved).is_lt());
    Some(match (below_files, applied.success) {
        (true, true) => MigrationState::MissingSuccess,
        (true, false) => MigrationState::MissingFailed,
        (false, true) => MigrationState::FutureSuccess,
        (false, false) => MigrationState::FutureFailed,
    })
}

/// Flyway's `BaseAppliedMigration.getState` (with `BaselineAppliedMigration`'s for a baseline
/// migration's row): the state of a history row.
fn applied_state(
    applied: &AppliedMigration,
    resolved: Option<&ResolvedMigration>,
    context: &Context,
    out_of_order: bool,
) -> MigrationState {
    if applied.kind == MigrationType::Delete {
        return MigrationState::Success;
    }
    if applied.kind.is_baseline() {
        if applied.kind.is_baseline_migration() {
            if !applied.success {
                return MigrationState::Failed;
            }
            if let Some(missing) = missing_state(applied, resolved, context) {
                return missing;
            }
        }
        return MigrationState::Baseline;
    }
    if let Some(missing) = missing_state(applied, resolved, context) {
        return missing;
    }
    if !applied.success {
        return MigrationState::Failed;
    }
    if applied.kind == MigrationType::Schema {
        return MigrationState::Success;
    }
    if applied.version.is_none() {
        let latest = context.latest_repeatable_runs.get(&applied.description);
        if latest == Some(&applied.installed_rank) {
            return match resolved {
                Some(resolved) if resolved.checksum_matches(applied.checksum) => {
                    MigrationState::Success
                }
                _ => MigrationState::Outdated,
            };
        }
        return MigrationState::Superseded;
    }
    if out_of_order {
        return MigrationState::OutOfOrder;
    }
    MigrationState::Success
}

/// Flyway's `MigrationInfoServiceImpl` after `refresh()`.
#[derive(Debug)]
pub(crate) struct InfoService<'a> {
    context: Context,
    infos: Vec<Info<'a>>,
}

/// What `refresh` reads the history with.
pub(crate) struct Refresh<'s> {
    pub target: &'s MigrationVersion,
    pub out_of_order: bool,
    pub ignore_patterns: &'s [ValidatePattern],
    /// `failOnMissingTarget`: true unless the target ends in `?`.
    pub fail_on_missing_target: bool,
}

impl<'a> InfoService<'a> {
    /// Flyway's `refresh()`.
    pub(crate) fn refresh(
        resolved: &'a [ResolvedMigration],
        applied: &'a [AppliedMigration],
        settings: &Refresh<'_>,
    ) -> Result<InfoService<'a>, String> {
        let mut context = Context {
            out_of_order: settings.out_of_order,
            ignore_patterns: settings.ignore_patterns.to_vec(),
            target: Some(settings.target.clone()),
            schema: None,
            pending_baseline: None,
            applied_baseline: None,
            last_resolved: MigrationVersion::empty(),
            last_applied: MigrationVersion::empty(),
            latest_repeatable_runs: HashMap::new(),
        };

        // The files, keyed by version and type, and by description.
        let mut resolved_versioned: Vec<&'a ResolvedMigration> = Vec::new();
        let mut resolved_repeatable: HashMap<&'a str, &'a ResolvedMigration> = HashMap::new();
        for migration in resolved {
            match &migration.version {
                Some(version) => {
                    if version.compare(&context.last_resolved).is_gt() {
                        context.last_resolved = version.clone();
                    }
                    resolved_versioned.retain(|kept| {
                        !(kept.version.as_ref() == Some(version) && kept.kind == migration.kind)
                    });
                    resolved_versioned.push(migration);
                }
                None => {
                    resolved_repeatable.insert(&migration.description, migration);
                }
            }
        }
        let find_versioned = |version: &MigrationVersion, kind: MigrationType| {
            resolved_versioned
                .iter()
                .copied()
                .find(|m| m.version.as_ref() == Some(version) && m.kind == kind)
        };

        // The rows: versioned ones, with `DELETE` rows marking what they delete.
        struct Row<'r> {
            applied: &'r AppliedMigration,
            out_of_order: bool,
            deleted: bool,
        }
        let mut applied_versioned: Vec<Row<'a>> = Vec::new();
        for row in applied {
            let Some(version) = &row.version else {
                continue;
            };
            if row.kind == MigrationType::Schema {
                context.schema = Some(version.clone());
            }
            if row.kind.is_baseline()
                && context
                    .applied_baseline
                    .as_ref()
                    .is_none_or(|baseline| version.compare(baseline).is_gt())
            {
                context.applied_baseline = Some(version.clone());
            }
            if row.kind == MigrationType::Delete && row.success {
                // Flyway's `markAsDeleted`: the last real row with this version.
                if let Some(target) = applied_versioned.iter_mut().rev().find(|r| {
                    !r.applied.kind.is_synthetic() && r.applied.version.as_ref() == Some(version)
                }) {
                    if target.deleted {
                        return Err(format!(
                            "Corrupted schema history: multiple delete entries for version {version}"
                        ));
                    }
                    target.deleted = true;
                }
                continue;
            }
            applied_versioned.push(Row {
                applied: row,
                out_of_order: false,
                deleted: false,
            });
        }
        let mut applied_repeatable: Vec<Row<'a>> = Vec::new();
        for row in applied.iter().filter(|row| row.version.is_none()) {
            applied_repeatable.push(Row {
                applied: row,
                out_of_order: false,
                deleted: false,
            });
            if row.kind == MigrationType::Delete && row.success {
                // Flyway's `markRepeatableAsDeleted`: the last real run of this description.
                if let Some(target) = applied_repeatable.iter_mut().rev().find(|r| {
                    !r.applied.kind.is_synthetic() && r.applied.description == row.description
                }) && !target.deleted
                {
                    target.deleted = true;
                }
            }
        }

        // Flyway's `updateContextFromAppliedVersionedMigrations`.
        for row in &mut applied_versioned {
            let version = row.applied.version.as_ref().expect("versioned rows only");
            if version.compare(&context.last_applied).is_gt() {
                if row.applied.kind != MigrationType::Delete && !row.deleted {
                    context.last_applied = version.clone();
                }
            } else {
                row.out_of_order = true;
            }
        }
        if settings.target.is_current() {
            context.target = Some(context.last_applied.clone());
        }

        let mut infos: Vec<Info<'a>> = Vec::new();
        for row in &applied_versioned {
            let version = row.applied.version.as_ref().expect("versioned rows only");
            infos.push(Info {
                resolved: find_versioned(version, row.applied.kind),
                applied: Some(row.applied),
                out_of_order: row.out_of_order,
                deleted: row.deleted,
            });
        }
        // The files no live row stands for.
        let mut pending_versioned: Vec<&'a ResolvedMigration> = resolved_versioned.clone();
        for row in &applied_versioned {
            let version = row.applied.version.as_ref().expect("versioned rows only");
            if let Some(found) = find_versioned(version, row.applied.kind)
                && !row.deleted
                && row.applied.kind != MigrationType::Delete
            {
                pending_versioned.retain(|m| !std::ptr::eq(*m, found));
            }
        }
        for migration in &pending_versioned {
            if migration.kind.is_baseline()
                && context.pending_baseline.as_ref().is_none_or(|baseline| {
                    migration
                        .version
                        .as_ref()
                        .is_some_and(|v| v.compare(baseline).is_gt())
                })
            {
                context.pending_baseline = migration.version.clone();
            }
        }
        for migration in pending_versioned {
            infos.push(Info {
                resolved: Some(migration),
                applied: None,
                out_of_order: false,
                deleted: false,
            });
        }
        let target = settings.target;
        if settings.fail_on_missing_target
            && !target.is_current()
            && !target.is_latest()
            && !target.is_next()
            && !infos
                .iter()
                .any(|info| info.version().is_some_and(|v| target.compare(v).is_eq()))
        {
            return Err(format!(
                "No migration with a target version {target} could be found. Ensure target is \
                 specified correctly and the migration exists."
            ));
        }

        // Flyway's `getLatestRepeatableRuns`.
        for row in &applied_repeatable {
            if row.deleted && row.applied.kind == MigrationType::Delete {
                continue;
            }
            let rank = context
                .latest_repeatable_runs
                .entry(row.applied.description.clone())
                .or_insert(row.applied.installed_rank);
            if row.applied.installed_rank > *rank {
                *rank = row.applied.installed_rank;
            }
        }
        for row in &applied_repeatable {
            infos.push(Info {
                resolved: resolved_repeatable
                    .get(row.applied.description.as_str())
                    .copied(),
                applied: Some(row.applied),
                out_of_order: false,
                deleted: row.deleted,
            });
        }
        let mut pending_repeatable: Vec<&'a ResolvedMigration> =
            resolved_repeatable.values().copied().collect();
        for row in &applied_repeatable {
            let description = row.applied.description.as_str();
            let latest = context.latest_repeatable_runs.get(description).copied();
            if let Some(found) = resolved_repeatable.get(description)
                && !row.deleted
                && row.applied.kind != MigrationType::Delete
                && Some(row.applied.installed_rank) == latest
                && found.checksum_matches(row.applied.checksum)
            {
                pending_repeatable.retain(|m| !std::ptr::eq(*m, *found));
            }
        }
        for migration in pending_repeatable {
            infos.push(Info {
                resolved: Some(migration),
                applied: None,
                out_of_order: false,
                deleted: false,
            });
        }

        let mut service = InfoService { context, infos };
        let mut infos = std::mem::take(&mut service.infos);
        merge_sort(&mut infos, &|a, b| service.compare(a, b));
        service.infos = infos;
        if service
            .context
            .target
            .as_ref()
            .is_some_and(MigrationVersion::is_next)
        {
            service.context.target = service
                .pending()
                .first()
                .and_then(|info| info.version().cloned());
        }
        Ok(service)
    }

    /// Flyway's `MigrationInfoImpl.getState`.
    pub(crate) fn state(&self, info: &Info<'a>) -> MigrationState {
        if info.deleted {
            return MigrationState::Deleted;
        }
        match (info.applied, info.resolved) {
            (None, Some(resolved)) => resolved_state(resolved, &self.context),
            (Some(applied), resolved) => {
                applied_state(applied, resolved, &self.context, info.out_of_order)
            }
            (None, None) => MigrationState::Pending,
        }
    }

    /// Every migration, in Flyway's order.
    pub(crate) fn all(&self) -> &[Info<'a>] {
        &self.infos
    }

    /// Flyway's `current()`: the newest applied version, else the last applied repeatable.
    pub(crate) fn current(&self) -> Option<&Info<'a>> {
        let live = |info: &&Info<'a>| {
            let state = self.state(info);
            state.is_applied()
                && state != MigrationState::Deleted
                && info.kind() != MigrationType::Delete
                && state != MigrationState::Undone
        };
        let mut current: Option<&Info<'a>> = None;
        for info in self.infos.iter().filter(live).filter(|i| i.is_versioned()) {
            if current.is_none_or(|c| {
                info.version()
                    .expect("versioned")
                    .compare(c.version().expect("versioned"))
                    .is_gt()
            }) {
                current = Some(info);
            }
        }
        if current.is_some() {
            return current;
        }
        self.infos
            .iter()
            .rev()
            .filter(live)
            .find(|info| info.version().is_none())
    }

    pub(crate) fn pending(&self) -> Vec<&Info<'a>> {
        self.with_state(|state| state == MigrationState::Pending)
    }

    pub(crate) fn resolved(&self) -> Vec<&Info<'a>> {
        self.with_state(MigrationState::is_resolved)
    }

    pub(crate) fn failed(&self) -> Vec<&Info<'a>> {
        self.with_state(MigrationState::is_failed)
    }

    pub(crate) fn future(&self) -> Vec<&Info<'a>> {
        self.infos
            .iter()
            .filter(|info| {
                matches!(
                    self.state(info),
                    MigrationState::FutureSuccess | MigrationState::FutureFailed
                ) && info.is_versioned()
            })
            .collect()
    }

    fn with_state(&self, wanted: impl Fn(MigrationState) -> bool) -> Vec<&Info<'a>> {
        self.infos
            .iter()
            .filter(|info| wanted(self.state(info)))
            .collect()
    }

    /// Flyway's `validate()`: each migration's problem, in order.
    pub(crate) fn validate(&self) -> Vec<String> {
        self.infos
            .iter()
            .filter_map(|info| self.validate_one(info))
            .collect()
    }

    /// Flyway's `MigrationInfoImpl.validate`, word for word.
    pub(crate) fn validate_one(&self, info: &Info<'a>) -> Option<String> {
        let context = &self.context;
        let state = self.state(info);
        if matches!(
            state,
            MigrationState::Undone | MigrationState::AboveTarget | MigrationState::Deleted
        ) {
            return None;
        }
        if context
            .ignore_patterns
            .iter()
            .any(|p| p.matches(info.is_versioned(), state))
        {
            return None;
        }
        if state.is_failed() && (!context.future_ignored() || state != MigrationState::FutureFailed)
        {
            return Some(match info.version() {
                None => format!(
                    "Detected failed repeatable migration: {}.\nPlease remove any half-completed \
                     changes then run repair to fix the schema history.",
                    info.description()
                ),
                Some(version) => format!(
                    "Detected failed migration to version {version} ({}).\nPlease remove any \
                     half-completed changes then run repair to fix the schema history.",
                    info.description()
                ),
            });
        }
        if let Some(applied) = info.applied
            && info.resolved.is_none()
            && !applied.kind.is_synthetic()
            && !applied.kind.is_undo()
            && state != MigrationState::Superseded
            && (!context.missing_ignored()
                || !matches!(
                    state,
                    MigrationState::MissingSuccess | MigrationState::MissingFailed
                ))
            && (!context.future_ignored()
                || !matches!(
                    state,
                    MigrationState::FutureSuccess | MigrationState::FutureFailed
                ))
        {
            let name = match &applied.version {
                Some(version) => version.to_string(),
                None => info.description().to_owned(),
            };
            return Some(format!(
                "Detected applied migration not resolved locally: {name}.\nIf you removed this \
                 migration intentionally, run repair to mark the migration as deleted."
            ));
        }
        if !context.ignored_ignored()
            && state == MigrationState::Ignored
            && let Some(resolved) = info.resolved
            && !resolved.kind.is_baseline()
            && !resolved.kind.is_undo()
        {
            return Some(match info.version() {
                Some(version) => format!(
                    "Detected resolved migration not applied to database: {version}.\nTo ignore \
                     this migration, set 'ignore_migration_patterns' to '*:ignored'. To allow \
                     executing this migration, set 'out_of_order' to true."
                ),
                None => format!(
                    "Detected resolved repeatable migration not applied to database: {}.\nTo \
                     ignore this migration, set 'ignore_migration_patterns' to '*:ignored'.",
                    info.description()
                ),
            });
        }
        if !context.pending_ignored() && state == MigrationState::Pending {
            return Some(match info.version() {
                Some(version) => format!(
                    "Detected resolved migration not applied to database: {version}.\nTo fix this \
                     error, either run migrate, or set 'ignore_migration_patterns' to '*:pending'."
                ),
                None => format!(
                    "Detected resolved repeatable migration not applied to database: {}.\nTo fix \
                     this error, either run migrate, or set 'ignore_migration_patterns' to \
                     '*:pending'.",
                    info.description()
                ),
            });
        }
        if !context.pending_ignored() && state == MigrationState::Outdated {
            return Some(format!(
                "Detected outdated resolved repeatable migration that should be re-applied to \
                 database: {}.\nRun migrate to execute this migration.",
                info.description()
            ));
        }
        if let (Some(resolved), Some(applied)) = (info.resolved, info.applied)
            && info.kind() != MigrationType::Delete
            && !info.kind().is_undo()
        {
            let identifier = match &applied.version {
                None => applied.script.clone(),
                Some(version) => format!("version {version}"),
            };
            let above_baseline = info
                .version()
                .is_none_or(|v| compare_to(v, context.applied_baseline.as_ref()).is_gt());
            if above_baseline {
                if resolved.kind != applied.kind {
                    return Some(mismatch(
                        "type",
                        &identifier,
                        applied.kind.as_str(),
                        resolved.kind.as_str(),
                    ));
                }
                let compare_checksums = resolved.version.is_some()
                    || (context.pending_ignored()
                        && state != MigrationState::Outdated
                        && state != MigrationState::Superseded);
                // Flyway's `isChecksumMatching`: a row without a checksum matches.
                if compare_checksums
                    && applied
                        .checksum
                        .is_some_and(|checksum| checksum != resolved.checksum)
                {
                    return Some(mismatch(
                        "checksum",
                        &identifier,
                        &java_integer(applied.checksum),
                        &resolved.checksum.to_string(),
                    ));
                }
                let description_differs = if applied.description == NO_DESCRIPTION_MARKER {
                    !resolved.description.is_empty()
                } else {
                    abbreviate_description(&resolved.description) != applied.description
                };
                if description_differs {
                    return Some(mismatch(
                        "description",
                        &identifier,
                        &applied.description,
                        &resolved.description,
                    ));
                }
            }
        }
        None
    }

    /// Flyway's `MigrationInfoImpl.compareTo`.
    fn compare(&self, a: &Info<'a>, b: &Info<'a>) -> Ordering {
        if let (Some(x), Some(y)) = (a.installed_rank(), b.installed_rank()) {
            return x.cmp(&y);
        }
        let (state_a, state_b) = (self.state(a), self.state(b));
        let below = |s: MigrationState| {
            matches!(
                s,
                MigrationState::BelowBaseline | MigrationState::BaselineIgnored
            )
        };
        if below(state_a) && state_b.is_applied() {
            return Ordering::Less;
        }
        if state_a.is_applied() && below(state_b) {
            return Ordering::Greater;
        }
        if a.installed_rank().is_some() {
            return Ordering::Less;
        }
        if b.installed_rank().is_some() {
            return Ordering::Greater;
        }
        compare_version(a, b)
    }
}

/// Flyway's `MigrationInfoImpl.compareVersion`.
fn compare_version(a: &Info<'_>, b: &Info<'_>) -> Ordering {
    match (a.version(), b.version()) {
        (Some(x), Some(y)) => {
            let by_version = x.compare(y);
            if by_version.is_ne() {
                return by_version;
            }
            let (ka, kb) = (a.kind(), b.kind());
            for (flag_a, flag_b) in [
                (ka.is_undo(), kb.is_undo()),
                (ka.is_baseline(), kb.is_baseline()),
            ] {
                match (flag_a, flag_b) {
                    (true, true) => return Ordering::Equal,
                    (true, false) => return Ordering::Greater,
                    (false, true) => return Ordering::Less,
                    (false, false) => {}
                }
            }
            Ordering::Equal
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => java_compare(a.description(), b.description()),
    }
}

/// Flyway's `createMismatchMessage`.
fn mismatch(what: &str, identifier: &str, applied: &str, resolved: &str) -> String {
    format!(
        "Migration {what} mismatch for migration {identifier}\n-> Applied to database : \
         {applied}\n-> Resolved locally    : {resolved}\nEither revert the changes to the \
         migration, or run repair to update the schema history."
    )
}

/// An `Integer` as Java's `String.format("%s")` writes it.
fn java_integer(value: Option<i32>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

/// A stable merge sort that never fails, whatever the comparison: Java's `Collections.sort`
/// orders Flyway's migrations, and Rust's own sorts may stop on a comparison that isn't a total
/// order (Flyway's isn't, in corners).
fn merge_sort<T: Clone>(items: &mut [T], compare: &dyn Fn(&T, &T) -> Ordering) {
    if items.len() < 2 {
        return;
    }
    let middle = items.len() / 2;
    merge_sort(&mut items[..middle], compare);
    merge_sort(&mut items[middle..], compare);
    let (left, right) = (items[..middle].to_vec(), items[middle..].to_vec());
    let (mut i, mut j) = (0, 0);
    for slot in items.iter_mut() {
        let take_left =
            j >= right.len() || (i < left.len() && compare(&left[i], &right[j]).is_le());
        if take_left {
            *slot = left[i].clone();
            i += 1;
        } else {
            *slot = right[j].clone();
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests;
