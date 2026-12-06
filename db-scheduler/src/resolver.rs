//! Turning a task name in a row back into a task: Java's `TaskResolver` and `Resolvable`.
//!
//! The table keeps a task's name. A name no task here answers to is not an error (a rolling
//! deploy where half the instances have the new task, a task another service schedules): the
//! resolver remembers it, so the polls leave its executions out instead of fetching them again
//! on every poll, and the scheduler can delete them once they have been unresolved long enough.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use crate::event::{SchedulerEventType, SchedulerListener, SchedulerListeners};
use crate::task::{AnyTask, Execution, HasTaskName};
use crate::{Clock, Error, Instant};

/// Something that names a task and says when it was to run: Java's `Resolvable`. The time is
/// what an unresolved name is remembered from.
pub trait Resolvable: HasTaskName {
    fn execution_time(&self) -> Instant;
}

impl Resolvable for Execution {
    fn execution_time(&self) -> Instant {
        self.execution_time
    }
}

/// A task name and a time: Java's `Resolvable.SimpleResolvable`, made by `Resolvable.of`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SimpleResolvable {
    task_name: String,
    execution_time: Instant,
}

impl SimpleResolvable {
    /// Java's `Resolvable.of(taskName, executionTime)`.
    pub fn of(task_name: impl Into<String>, execution_time: Instant) -> Self {
        SimpleResolvable {
            task_name: task_name.into(),
            execution_time,
        }
    }
}

impl HasTaskName for SimpleResolvable {
    fn task_name(&self) -> &str {
        &self.task_name
    }
}

impl Resolvable for SimpleResolvable {
    fn execution_time(&self) -> Instant {
        self.execution_time
    }
}

/// A task name no task answers to, and since when: Java's `TaskResolver.UnresolvedTask`. The
/// time is the execution time of the first execution found with the name (as in Java), not when
/// it was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedTask {
    task_name: String,
    first_unresolved: Instant,
}

impl UnresolvedTask {
    pub fn task_name(&self) -> &str {
        &self.task_name
    }

    pub fn first_unresolved(&self) -> Instant {
        self.first_unresolved
    }
}

/// The tasks this scheduler knows, by name, and the names it found that no task answers to:
/// Java's `TaskResolver`. Shared by the repository and the scheduler; safe to use from any
/// thread.
pub struct TaskResolver {
    scheduler_listeners: SchedulerListeners,
    clock: Arc<dyn Clock>,
    task_map: RwLock<HashMap<String, AnyTask>>,
    /// By name, so the order is the same on every run.
    unresolved_tasks: Mutex<BTreeMap<String, UnresolvedTask>>,
}

impl TaskResolver {
    /// The resolver of `known_tasks`. Two tasks with one name are refused, as Java's
    /// `Collectors.toMap` refuses them.
    pub fn new(
        scheduler_listeners: SchedulerListeners,
        clock: Arc<dyn Clock>,
        known_tasks: Vec<AnyTask>,
    ) -> Result<Self, Error> {
        let mut task_map = HashMap::with_capacity(known_tasks.len());
        for task in known_tasks {
            let name = task.name().to_owned();
            if task_map.insert(name.clone(), task).is_some() {
                return Err(Error::illegal_state(format!(
                    "Duplicate key {name}: two tasks cannot have the same name"
                )));
            }
        }
        Ok(TaskResolver {
            scheduler_listeners,
            clock,
            task_map: RwLock::new(task_map),
            unresolved_tasks: Mutex::new(BTreeMap::new()),
        })
    }

    /// The task the name belongs to; an unknown name is remembered as unresolved. Java's
    /// `resolve(resolvable)`.
    pub fn resolve(&self, resolvable: &dyn Resolvable) -> Option<AnyTask> {
        self.resolve_with(resolvable, true)
    }

    /// The task the name belongs to. An unknown name is remembered as unresolved (so the polls
    /// leave it out), the listeners are told and it is logged, only if
    /// `add_unresolved_to_exclusion_filter`: a lookup made for someone else (the client's
    /// listings) teaches the polls nothing.
    pub fn resolve_with(
        &self,
        resolvable: &dyn Resolvable,
        add_unresolved_to_exclusion_filter: bool,
    ) -> Option<AnyTask> {
        let task_name = resolvable.task_name();
        let task = read(&self.task_map).get(task_name).cloned();
        if task.is_none() && add_unresolved_to_exclusion_filter {
            self.add_unresolved(task_name, resolvable.execution_time());
            self.scheduler_listeners
                .on_scheduler_event(SchedulerEventType::UnresolvedTask);
            tracing::info!(
                "Found execution with unknown task-name '{}'. Adding it to the list of known \
                 unresolved task-names.",
                task_name
            );
        }
        task
    }

    /// The first sighting counts: a later one does not move the time a name has been
    /// unresolved since.
    fn add_unresolved(&self, task_name: &str, execution_time: Instant) {
        lock(&self.unresolved_tasks)
            .entry(task_name.to_owned())
            .or_insert_with(|| UnresolvedTask {
                task_name: task_name.to_owned(),
                first_unresolved: execution_time,
            });
    }

    /// Adds a task (or replaces the one with its name). It is not taken off the unresolved
    /// names: that is [`clear_unresolved`](Self::clear_unresolved)'s job, as in Java.
    pub fn add_task(&self, task: AnyTask) {
        write(&self.task_map).insert(task.name().to_owned(), task);
    }

    /// Every name found unresolved, by name: Java's `getUnresolved`.
    pub fn unresolved(&self) -> Vec<UnresolvedTask> {
        lock(&self.unresolved_tasks).values().cloned().collect()
    }

    /// The names unresolved for longer than `unresolved_for`, counted in whole milliseconds as
    /// Java counts them: Java's `getUnresolvedTaskNames`.
    pub fn unresolved_task_names(&self, unresolved_for: Duration) -> Vec<String> {
        let now = self.clock.now();
        let limit = i64::try_from(unresolved_for.as_millis()).unwrap_or(i64::MAX);
        lock(&self.unresolved_tasks)
            .values()
            .filter(|unresolved| (now - unresolved.first_unresolved).num_milliseconds() > limit)
            .map(|unresolved| unresolved.task_name.clone())
            .collect()
    }

    pub fn is_unresolved(&self, task_name: &str) -> bool {
        lock(&self.unresolved_tasks).contains_key(task_name)
    }

    /// Forgets that the name was unresolved (a name never seen is fine).
    pub fn clear_unresolved(&self, task_name: &str) {
        lock(&self.unresolved_tasks).remove(task_name);
    }
}

impl std::fmt::Debug for TaskResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut known: Vec<String> = read(&self.task_map).keys().cloned().collect();
        known.sort();
        let unresolved: Vec<String> = lock(&self.unresolved_tasks).keys().cloned().collect();
        f.debug_struct("TaskResolver")
            .field("known", &known)
            .field("unresolved", &unresolved)
            .finish()
    }
}

// A panic while a lock is held leaves the maps whole (each change is one call), so a poisoned
// lock is used as it is.

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::SettableClock;
    use crate::event::tests::RecordingListener;
    use crate::task::helper::Tasks;
    use crate::task::{TaskInstance, TaskResult};
    use crate::test_support::Logs;

    fn noon() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn task(name: &str) -> AnyTask {
        AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Ok(()) }))
    }

    struct Fixture {
        listener: Arc<RecordingListener>,
        clock: Arc<SettableClock>,
        resolver: TaskResolver,
    }

    fn resolver_of(tasks: Vec<AnyTask>) -> Fixture {
        let listener = Arc::new(RecordingListener::default());
        let clock = Arc::new(SettableClock::at(noon()));
        let resolver = TaskResolver::new(
            SchedulerListeners::new(vec![listener.clone()]),
            clock.clone(),
            tasks,
        )
        .unwrap();
        Fixture {
            listener,
            clock,
            resolver,
        }
    }

    fn unresolved_names(resolver: &TaskResolver) -> Vec<String> {
        let unresolved = resolver.unresolved();
        unresolved
            .iter()
            .map(|u| u.task_name().to_owned())
            .collect()
    }

    #[test]
    fn a_known_name_resolves_to_its_task() {
        let f = resolver_of(vec![task("known")]);
        let found = f.resolver.resolve(&SimpleResolvable::of("known", noon()));
        assert_eq!(found.map(|t| t.name().to_owned()).as_deref(), Some("known"));
        assert!(f.resolver.unresolved().is_empty());
        assert_eq!(f.listener.count(SchedulerEventType::UnresolvedTask), 0);
    }

    #[test]
    fn an_unknown_name_resolves_to_nothing_raises_the_event_and_is_logged() {
        // Java's shouldProduceUnresolvedTaskEventWhenTheTaskResolverIsUnableToResolveTheTask
        let (logs, _guard) = Logs::capture();
        let f = resolver_of(vec![]);
        assert!(
            f.resolver
                .resolve(&SimpleResolvable::of("unknown", noon()))
                .is_none()
        );
        assert_eq!(f.listener.count(SchedulerEventType::UnresolvedTask), 1);
        assert!(f.resolver.is_unresolved("unknown"));
        assert!(logs.text().contains(
            "Found execution with unknown task-name 'unknown'. Adding it to the list of known \
             unresolved task-names."
        ));
    }

    #[test]
    fn each_resolve_of_an_unknown_name_raises_the_event_but_it_is_kept_once() {
        let f = resolver_of(vec![]);
        f.resolver.resolve(&SimpleResolvable::of("unknown", noon()));
        f.resolver.resolve(&SimpleResolvable::of("unknown", noon()));
        assert_eq!(f.listener.count(SchedulerEventType::UnresolvedTask), 2);
        assert_eq!(unresolved_names(&f.resolver), ["unknown"]);
    }

    #[test]
    fn it_can_be_asked_not_to_remember() {
        let (logs, _guard) = Logs::capture();
        let f = resolver_of(vec![]);
        let found = f
            .resolver
            .resolve_with(&SimpleResolvable::of("unknown", noon()), false);
        assert!(found.is_none());
        assert!(f.resolver.unresolved().is_empty());
        assert_eq!(f.listener.count(SchedulerEventType::UnresolvedTask), 0);
        assert!(!logs.text().contains("unknown task-name"));
    }

    #[test]
    fn a_task_can_be_added_later() {
        let f = resolver_of(vec![]);
        f.resolver.add_task(task("late"));
        let found = f.resolver.resolve(&SimpleResolvable::of("late", noon()));
        assert_eq!(found.map(|t| t.name().to_owned()).as_deref(), Some("late"));
    }

    #[test]
    fn adding_a_task_does_not_clear_its_name_from_the_unresolved() {
        let f = resolver_of(vec![]);
        f.resolver.resolve(&SimpleResolvable::of("late", noon()));
        f.resolver.add_task(task("late"));
        assert!(f.resolver.is_unresolved("late"));
        assert!(
            f.resolver
                .resolve(&SimpleResolvable::of("late", noon()))
                .is_some()
        );
    }

    #[test]
    fn two_tasks_with_one_name_are_refused() {
        let refused = TaskResolver::new(
            SchedulerListeners::noop(),
            Arc::new(SettableClock::at(noon())),
            vec![task("twice"), task("other"), task("twice")],
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "Duplicate key twice: two tasks cannot have the same name"
        );
    }

    #[test]
    fn it_lists_what_it_could_not_resolve() {
        // Java's shouldReturnUnresolvedTasksWhenRequested
        let f = resolver_of(vec![task("known")]);
        for name in ["b-unknown", "known", "a-unknown"] {
            f.resolver.resolve(&SimpleResolvable::of(name, noon()));
        }
        assert_eq!(unresolved_names(&f.resolver), ["a-unknown", "b-unknown"]);
        assert_eq!(f.resolver.unresolved()[0].first_unresolved(), noon());
    }

    #[test]
    fn only_those_unresolved_for_longer_than_asked() {
        // Java's shouldReturnUnresolvedTasksOlderThanSpecifiedDuration
        let f = resolver_of(vec![]);
        f.resolver
            .resolve(&SimpleResolvable::of("old", noon() - TimeDelta::hours(2)));
        f.resolver.resolve(&SimpleResolvable::of(
            "new",
            noon() - TimeDelta::minutes(10),
        ));
        let hour = Duration::from_secs(3600);
        assert_eq!(f.resolver.unresolved_task_names(hour), ["old"]);
        assert_eq!(
            f.resolver.unresolved_task_names(Duration::from_secs(60)),
            ["new", "old"]
        );
        f.clock.tick(Duration::from_secs(3600));
        assert_eq!(f.resolver.unresolved_task_names(hour), ["new", "old"]);
    }

    #[test]
    fn the_age_is_counted_in_whole_milliseconds_and_must_exceed_the_limit() {
        let f = resolver_of(vec![]);
        let minute = Duration::from_secs(60);
        f.resolver.resolve(&SimpleResolvable::of(
            "exactly",
            noon() - TimeDelta::minutes(1),
        ));
        let just_over = noon() - TimeDelta::minutes(1) - TimeDelta::microseconds(999);
        f.resolver
            .resolve(&SimpleResolvable::of("under-a-milli-over", just_over));
        let a_milli_over = noon() - TimeDelta::minutes(1) - TimeDelta::milliseconds(1);
        f.resolver
            .resolve(&SimpleResolvable::of("a-milli-over", a_milli_over));
        assert_eq!(f.resolver.unresolved_task_names(minute), ["a-milli-over"]);
    }

    #[test]
    fn the_first_sighting_is_the_one_that_counts() {
        let f = resolver_of(vec![]);
        let first = noon() - TimeDelta::days(3);
        f.resolver.resolve(&SimpleResolvable::of("broken", first));
        f.resolver.resolve(&SimpleResolvable::of("broken", noon()));
        assert_eq!(f.resolver.unresolved()[0].first_unresolved(), first);
    }

    #[test]
    fn clearing_one_leaves_the_others() {
        // Java's shouldClearUnresolvedTaskWhenRequested and
        // shouldNotClearOtherUnresolvedTasksWhenClearingOne
        let f = resolver_of(vec![]);
        f.resolver.resolve(&SimpleResolvable::of("one", noon()));
        f.resolver.resolve(&SimpleResolvable::of("two", noon()));
        f.resolver.clear_unresolved("one");
        assert!(!f.resolver.is_unresolved("one"));
        assert!(f.resolver.is_unresolved("two"));
        assert_eq!(unresolved_names(&f.resolver), ["two"]);
        f.resolver.clear_unresolved("never-there");
        assert_eq!(unresolved_names(&f.resolver), ["two"]);
    }

    #[test]
    fn a_simple_resolvable_is_its_name_and_time() {
        let one = SimpleResolvable::of("t", noon());
        assert_eq!((one.task_name(), one.execution_time()), ("t", noon()));
        assert_eq!(one, SimpleResolvable::of("t", noon()));
        assert_ne!(
            one,
            SimpleResolvable::of("t", noon() + TimeDelta::seconds(1))
        );
        assert_ne!(one, SimpleResolvable::of("u", noon()));
    }

    #[test]
    fn an_execution_is_resolvable_by_its_name_and_execution_time() {
        let f = resolver_of(vec![]);
        let execution = Execution::new(noon(), TaskInstance::new("gone", "1", None));
        assert!(f.resolver.resolve(&execution).is_none());
        assert_eq!(f.resolver.unresolved()[0].first_unresolved(), noon());
    }

    #[test]
    fn it_shows_what_it_knows_and_what_it_could_not_resolve() {
        let f = resolver_of(vec![task("b"), task("a")]);
        f.resolver.resolve(&SimpleResolvable::of("x", noon()));
        assert_eq!(
            format!("{:?}", f.resolver),
            "TaskResolver { known: [\"a\", \"b\"], unresolved: [\"x\"] }"
        );
    }
}
