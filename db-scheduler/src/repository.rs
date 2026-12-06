//! Where executions are kept: Java's `TaskRepository`, with the listing filter
//! (`ScheduledExecutionsFilter`, `ExecutionTimeAndId`) and the summary (`TaskSummary`) it takes
//! and returns. The database implementation is [`crate::jdbc::JdbcTaskRepository`].

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;

use crate::task::{Execution, RescheduleUpdate, ScheduledTaskInstance, TaskData, TaskInstanceId};
use crate::{Error, Instant};

/// The `scheduled_tasks` table: Java's `TaskRepository`. Data arrives serialized and leaves as
/// the stored bytes.
pub trait TaskRepository: Send + Sync {
    /// Adds the execution unless one with its task name and id is already there; returns whether
    /// it was added.
    fn create_if_not_exists(
        &self,
        execution: ScheduledTaskInstance<TaskData>,
    ) -> BoxFuture<'_, Result<bool, Error>>;

    /// The due, unpicked executions, earliest first (or by priority, then time), at most
    /// `limit` of them.
    fn get_due(&self, now: Instant, limit: usize) -> BoxFuture<'_, Result<Vec<Execution>, Error>>;

    /// Adds all the executions, or none of them (if one is already there, say).
    fn create_batch(
        &self,
        executions: Vec<ScheduledTaskInstance<TaskData>>,
    ) -> BoxFuture<'_, Result<(), Error>>;

    /// Makes the execution's row the new instance, in one statement, and returns its execution
    /// time.
    fn replace<'a>(
        &'a self,
        to_be_replaced: &'a Execution,
        new_instance: ScheduledTaskInstance<TaskData>,
    ) -> BoxFuture<'a, Result<Instant, Error>>;

    /// The executions the filter lets through, in time order (backwards when paging backwards).
    fn get_scheduled_executions<'a>(
        &'a self,
        filter: &'a ScheduledExecutionsFilter,
    ) -> BoxFuture<'a, Result<Vec<Execution>, Error>>;

    /// The same, for one task.
    fn get_scheduled_executions_for_task<'a>(
        &'a self,
        filter: &'a ScheduledExecutionsFilter,
        task_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Execution>, Error>>;

    /// One summary per task name, by name.
    fn get_scheduled_executions_summary_by_task(
        &self,
    ) -> BoxFuture<'_, Result<Vec<TaskSummary>, Error>>;

    /// Claims due executions with `SELECT ... FOR UPDATE SKIP LOCKED` in a transaction, and
    /// returns them picked.
    fn lock_and_fetch_generic(
        &self,
        now: Instant,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>>;

    /// Claims due executions the way the database does it best, and returns them picked.
    fn lock_and_get_due(
        &self,
        now: Instant,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>>;

    /// Deletes the execution (only at the version given).
    fn remove<'a>(&'a self, execution: &'a Execution) -> BoxFuture<'a, Result<(), Error>>;

    /// Moves the execution to a new time, unpicked, changing the columns the update names.
    /// (Java's two shorter `reschedule` forms build one of these.)
    fn reschedule<'a>(
        &'a self,
        execution: &'a Execution,
        update: RescheduleUpdate<Vec<u8>>,
    ) -> BoxFuture<'a, Result<bool, Error>>;

    /// Claims one execution, if no one else has: returns it picked, or `None`.
    fn pick<'a>(
        &'a self,
        execution: &'a Execution,
        time_picked: Instant,
    ) -> BoxFuture<'a, Result<Option<Execution>, Error>>;

    /// Gives claimed executions back (for tasks this scheduler cannot run).
    fn unpick_picked_batch<'a>(
        &'a self,
        picked_executions: &'a [Execution],
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Picked executions whose heartbeat is no later than `older_than`.
    fn get_dead_executions(
        &self,
        older_than: Instant,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>>;

    /// [`update_heartbeat`](Self::update_heartbeat), tried up to `tries` times while the
    /// statement fails; `false` once no tries are left.
    fn update_heartbeat_with_retry<'a>(
        &'a self,
        execution: &'a Execution,
        new_heartbeat: Instant,
        tries: u32,
    ) -> BoxFuture<'a, bool>;

    /// Writes the heartbeat of the execution (at its version); `false` if the row has moved on.
    fn update_heartbeat<'a>(
        &'a self,
        execution: &'a Execution,
        heartbeat_time: Instant,
    ) -> BoxFuture<'a, Result<bool, Error>>;

    /// Executions failing, with no success for longer than `interval`.
    fn get_executions_failing_longer_than(
        &self,
        interval: Duration,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>>;

    /// The execution of a task name and id, whether or not its task is known here.
    fn get_execution<'a>(
        &'a self,
        task_name: &'a str,
        task_instance_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Execution>, Error>>;

    /// Deletes every execution of a task; returns how many.
    fn remove_executions<'a>(&'a self, task_name: &'a str) -> BoxFuture<'a, Result<usize, Error>>;

    /// An error unless the database can claim executions as it fetches them.
    fn verify_supports_lock_and_fetch(&self) -> Result<(), Error>;
}

/// The execution of a task instance id: Java's default `getExecution(TaskInstanceId)`.
pub async fn get_execution_of(
    repository: &(impl TaskRepository + ?Sized),
    task_instance_id: &(impl TaskInstanceId + ?Sized),
) -> Result<Option<Execution>, Error> {
    repository
        .get_execution(task_instance_id.task_name(), task_instance_id.id())
        .await
}

/// A position in the listing, which runs by execution time, then by instance id: Java's
/// `ExecutionTimeAndId`. A page starts after (or ends before) one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExecutionTimeAndId {
    execution_time: Instant,
    task_instance_id: String,
}

impl ExecutionTimeAndId {
    pub fn new(execution_time: Instant, task_instance_id: impl Into<String>) -> Self {
        ExecutionTimeAndId {
            execution_time,
            task_instance_id: task_instance_id.into(),
        }
    }

    /// Where an execution is in the listing.
    pub fn of(execution: &Execution) -> Self {
        Self::new(execution.execution_time, execution.task_instance.id())
    }

    pub fn execution_time(&self) -> Instant {
        self.execution_time
    }

    pub fn task_instance_id(&self) -> &str {
        &self.task_instance_id
    }

    /// The position as a text to hand out, a page's cursor: Java's `toEncodedString`. Base64 of
    /// `{seconds since 1970},{nanoseconds}:{instance id}`, Java's form.
    pub fn to_encoded_string(&self) -> String {
        BASE64.encode(format!(
            "{},{}:{}",
            self.execution_time.timestamp(),
            self.execution_time.timestamp_subsec_nanos(),
            self.task_instance_id
        ))
    }

    /// The position a cursor holds: Java's `fromEncodedString`. Refuses what
    /// [`to_encoded_string`](Self::to_encoded_string) does not write. Java cannot read back a
    /// time before 1970, nor an id with a line break in it; both are read here.
    pub fn from_encoded_string(encoded: &str) -> Result<Self, Error> {
        let invalid =
            || Error::illegal_argument(format!("Invalid execution time and id: {encoded}"));
        let bytes = BASE64.decode(encoded).map_err(|_| invalid())?;
        let text = String::from_utf8(bytes).map_err(|_| invalid())?;
        let (seconds, rest) = text.split_once(',').ok_or_else(invalid)?;
        let (nanos, task_instance_id) = rest.split_once(':').ok_or_else(invalid)?;
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let unsigned = seconds.strip_prefix('-').unwrap_or(seconds);
        if !digits(unsigned) || !digits(nanos) {
            return Err(invalid());
        }
        let seconds: i64 = seconds.parse().map_err(|_| invalid())?;
        let nanos: u32 = nanos.parse().map_err(|_| invalid())?;
        if nanos >= 1_000_000_000 {
            return Err(invalid());
        }
        let execution_time = Instant::from_timestamp(seconds, nanos).ok_or_else(invalid)?;
        Ok(Self::new(execution_time, task_instance_id))
    }
}

/// Which executions a listing returns: Java's `ScheduledExecutionsFilter`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledExecutionsFilter {
    picked_value: Option<bool>,
    include_unresolved: bool,
    after_execution: Option<ExecutionTimeAndId>,
    before_execution: Option<ExecutionTimeAndId>,
    limit: Option<usize>,
}

impl ScheduledExecutionsFilter {
    /// Every execution, those of unknown tasks included.
    pub fn all() -> Self {
        ScheduledExecutionsFilter {
            picked_value: None,
            include_unresolved: true,
            after_execution: None,
            before_execution: None,
            limit: None,
        }
    }

    /// Only executions of tasks this scheduler knows.
    pub fn only_resolved() -> Self {
        Self::all().with_include_unresolved(false)
    }

    /// Only picked (`true`) or only unpicked (`false`) executions.
    pub fn with_picked(mut self, picked_value: bool) -> Self {
        self.picked_value = Some(picked_value);
        self
    }

    pub fn with_include_unresolved(mut self, include_unresolved: bool) -> Self {
        self.include_unresolved = include_unresolved;
        self
    }

    /// At most `limit` executions; 0 is refused, as Java refuses a limit that is not positive.
    pub fn limit(mut self, limit: usize) -> Result<Self, Error> {
        if limit == 0 {
            return Err(Error::illegal_argument("Limit must be positive, was: 0"));
        }
        self.limit = Some(limit);
        Ok(self)
    }

    /// Only executions after this position in the listing.
    pub fn after(mut self, execution: ExecutionTimeAndId) -> Self {
        self.after_execution = Some(execution);
        self
    }

    /// Only executions before this position; with no `after`, the listing runs backwards from
    /// it.
    pub fn before(mut self, execution: ExecutionTimeAndId) -> Self {
        self.before_execution = Some(execution);
        self
    }

    pub fn picked_value(&self) -> Option<bool> {
        self.picked_value
    }

    pub fn include_unresolved(&self) -> bool {
        self.include_unresolved
    }

    pub fn after_execution(&self) -> Option<&ExecutionTimeAndId> {
        self.after_execution.as_ref()
    }

    pub fn before_execution(&self) -> Option<&ExecutionTimeAndId> {
        self.before_execution.as_ref()
    }

    pub fn limit_value(&self) -> Option<usize> {
        self.limit
    }
}

/// How one task's executions stand: Java's `TaskSummary`. A picked execution is running, failures
/// or not; an unpicked one is failing if it has failures behind it, and scheduled if not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSummary {
    pub task_name: String,
    pub instance_count: u64,
    pub running_count: u64,
    pub failing_count: u64,
    pub scheduled_count: u64,
    pub earliest_execution_time: Instant,
    pub latest_last_success: Option<Instant>,
    pub latest_last_failure: Option<Instant>,
    pub max_consecutive_failures: i32,
}

impl fmt::Display for TaskSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TaskSummary[taskName={}, instanceCount={}, runningCount={}, failingCount={}, \
             scheduledCount={}, earliestExecutionTime={}, latestLastSuccess={}, \
             latestLastFailure={}, maxConsecutiveFailures={}]",
            self.task_name,
            self.instance_count,
            self.running_count,
            self.failing_count,
            self.scheduled_count,
            crate::java_fmt::instant(self.earliest_execution_time),
            self.latest_last_success
                .map_or_else(|| "null".to_owned(), crate::java_fmt::instant),
            self.latest_last_failure
                .map_or_else(|| "null".to_owned(), crate::java_fmt::instant),
            self.max_consecutive_failures
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::task::TaskInstance;

    fn noon() -> Instant {
        Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap()
    }

    #[test]
    fn a_cursor_is_java_s_text_in_base64() {
        let cursor = ExecutionTimeAndId::new(noon(), "an-id");
        // base64 of "1704110400,0:an-id"
        assert_eq!(cursor.to_encoded_string(), "MTcwNDExMDQwMCwwOmFuLWlk");
        let precise = ExecutionTimeAndId::new(
            noon() + TimeDelta::microseconds(123_456),
            "customer:42:retry",
        );
        // base64 of "1704110400,123456000:customer:42:retry"
        assert_eq!(
            precise.to_encoded_string(),
            "MTcwNDExMDQwMCwxMjM0NTYwMDA6Y3VzdG9tZXI6NDI6cmV0cnk="
        );
    }

    #[test]
    fn a_cursor_reads_back_as_the_position_it_was_made_from() {
        let before_1970 = Utc.with_ymd_and_hms(1969, 7, 20, 20, 17, 40).unwrap()
            + TimeDelta::microseconds(250_000);
        for (time, id) in [
            (noon(), "an-id"),
            (noon() + TimeDelta::microseconds(123_456), "an-id"),
            (noon() + TimeDelta::nanoseconds(1), "an-id"),
            (noon(), "customer:42:retry"),
            (noon(), "two,parts"),
            (noon(), "a line\nand another"),
            (noon(), "caf\u{e9}"),
            (noon(), ""),
            (before_1970, "landing"),
        ] {
            let cursor = ExecutionTimeAndId::new(time, id);
            let encoded = cursor.to_encoded_string();
            assert!(encoded.is_ascii());
            assert_eq!(
                ExecutionTimeAndId::from_encoded_string(&encoded).unwrap(),
                cursor,
                "{id:?} at {time}"
            );
        }
    }

    #[test]
    fn a_cursor_that_is_not_one_is_refused() {
        let encode = |text: &str| BASE64.encode(text);
        for bad in [
            // Java's cases, then ekbatan-py's
            "invalid-base64".to_owned(),
            "aW52YWxpZA==".to_owned(),
            "not base64!".to_owned(),
            String::new(),
            "YWJj".to_owned(),
            // Java's form, almost
            encode("1704110400:an-id"),
            encode("1704110400,0"),
            encode("+1704110400,0:an-id"),
            encode("1704110400,-1:an-id"),
            encode(",0:an-id"),
            encode("1704110400,:an-id"),
            encode("1704110400,1000000000:an-id"),
            encode("99999999999999999999,0:an-id"),
            encode("1704110400,0x1:an-id"),
        ] {
            let refused = ExecutionTimeAndId::from_encoded_string(&bad).unwrap_err();
            assert_eq!(
                refused.to_string(),
                format!("Invalid execution time and id: {bad}")
            );
        }
        let not_utf8 = BASE64.encode([0xff, 0xfe, b',', b'0', b':']);
        assert!(ExecutionTimeAndId::from_encoded_string(&not_utf8).is_err());
    }

    #[test]
    fn positions_are_equal_when_their_time_and_id_are() {
        let one = ExecutionTimeAndId::new(noon(), "an-id");
        let same = ExecutionTimeAndId::new(noon(), "an-id");
        let later = ExecutionTimeAndId::new(noon() + TimeDelta::seconds(1), "an-id");
        assert_eq!(one, same);
        assert_ne!(one, later);
        let set: HashSet<_> = [one, same, later].into_iter().collect();
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn all_includes_the_unresolved_and_only_resolved_does_not() {
        let all = ScheduledExecutionsFilter::all();
        assert!(all.include_unresolved());
        assert_eq!(
            (all.picked_value(), all.limit_value(), all.after_execution()),
            (None, None, None)
        );
        assert!(!ScheduledExecutionsFilter::only_resolved().include_unresolved());
    }

    #[test]
    fn a_filter_keeps_what_it_is_given() {
        let time = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let position = ExecutionTimeAndId::new(time, "id-2");
        let filter = ScheduledExecutionsFilter::only_resolved()
            .with_picked(true)
            .after(position.clone())
            .before(ExecutionTimeAndId::new(time, "id-9"))
            .limit(3)
            .unwrap();
        assert_eq!(filter.picked_value(), Some(true));
        assert_eq!(filter.after_execution(), Some(&position));
        assert_eq!(
            filter.before_execution().unwrap().task_instance_id(),
            "id-9"
        );
        assert_eq!(filter.limit_value(), Some(3));
    }

    #[test]
    fn a_limit_of_zero_is_refused() {
        let refused = ScheduledExecutionsFilter::all().limit(0);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "Limit must be positive, was: 0"
        );
    }

    #[test]
    fn an_execution_s_position_is_its_time_and_id() {
        let time = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let execution = Execution::new(time, TaskInstance::new("t", "id-1", None));
        let position = ExecutionTimeAndId::of(&execution);
        assert_eq!(
            (position.execution_time(), position.task_instance_id()),
            (time, "id-1")
        );
    }

    #[test]
    fn a_summary_shows_as_java_s_record() {
        let time = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let summary = TaskSummary {
            task_name: "t".into(),
            instance_count: 4,
            running_count: 2,
            failing_count: 1,
            scheduled_count: 1,
            earliest_execution_time: time,
            latest_last_success: Some(time),
            latest_last_failure: None,
            max_consecutive_failures: 3,
        };
        assert_eq!(
            summary.to_string(),
            "TaskSummary[taskName=t, instanceCount=4, runningCount=2, failingCount=1, \
             scheduledCount=1, earliestExecutionTime=2026-01-01T12:00:00Z, \
             latestLastSuccess=2026-01-01T12:00:00Z, latestLastFailure=null, \
             maxConsecutiveFailures=3]"
        );
    }
}

#[cfg(test)]
pub(crate) mod recording {
    //! A repository that records what it is asked, for testing what calls it. Only the
    //! statements handlers use are recorded; the rest are not called by those tests.

    use std::sync::Mutex;

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum Call {
        Remove(Execution),
        Replace(Execution, ScheduledTaskInstance<TaskData>, TaskData),
        Reschedule(Execution, RescheduleUpdate<Vec<u8>>),
    }

    #[derive(Default)]
    pub(crate) struct RecordingRepository {
        pub(crate) calls: Mutex<Vec<Call>>,
        /// When set, every call fails with an `IllegalState` of this text (and is still recorded).
        pub(crate) failing: Option<String>,
    }

    impl RecordingRepository {
        pub(crate) fn failing(message: &str) -> Self {
            RecordingRepository {
                calls: Mutex::default(),
                failing: Some(message.to_owned()),
            }
        }

        pub(crate) fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        fn record(&self, call: Call) -> Result<(), Error> {
            self.calls.lock().unwrap().push(call);
            match &self.failing {
                Some(message) => Err(Error::illegal_state(message.clone())),
                None => Ok(()),
            }
        }
    }

    fn not_recorded<T>() -> BoxFuture<'static, Result<T, Error>> {
        Box::pin(async { unreachable!("not used by the tests of what calls the repository") })
    }

    impl TaskRepository for RecordingRepository {
        fn create_if_not_exists(
            &self,
            _: ScheduledTaskInstance<TaskData>,
        ) -> BoxFuture<'_, Result<bool, Error>> {
            not_recorded()
        }

        fn get_due(&self, _: Instant, _: usize) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn create_batch(
            &self,
            _: Vec<ScheduledTaskInstance<TaskData>>,
        ) -> BoxFuture<'_, Result<(), Error>> {
            not_recorded()
        }

        fn replace<'a>(
            &'a self,
            to_be_replaced: &'a Execution,
            new_instance: ScheduledTaskInstance<TaskData>,
        ) -> BoxFuture<'a, Result<Instant, Error>> {
            Box::pin(async move {
                let time = new_instance.execution_time();
                // ScheduledTaskInstance's equality ignores the data, so the data is kept apart
                let data = new_instance.task_instance().data().clone();
                self.record(Call::Replace(to_be_replaced.clone(), new_instance, data))?;
                Ok(time)
            })
        }

        fn get_scheduled_executions<'a>(
            &'a self,
            _: &'a ScheduledExecutionsFilter,
        ) -> BoxFuture<'a, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn get_scheduled_executions_for_task<'a>(
            &'a self,
            _: &'a ScheduledExecutionsFilter,
            _: &'a str,
        ) -> BoxFuture<'a, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn get_scheduled_executions_summary_by_task(
            &self,
        ) -> BoxFuture<'_, Result<Vec<TaskSummary>, Error>> {
            not_recorded()
        }

        fn lock_and_fetch_generic(
            &self,
            _: Instant,
            _: usize,
        ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn lock_and_get_due(
            &self,
            _: Instant,
            _: usize,
        ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn remove<'a>(&'a self, execution: &'a Execution) -> BoxFuture<'a, Result<(), Error>> {
            Box::pin(async move { self.record(Call::Remove(execution.clone())) })
        }

        fn reschedule<'a>(
            &'a self,
            execution: &'a Execution,
            update: RescheduleUpdate<Vec<u8>>,
        ) -> BoxFuture<'a, Result<bool, Error>> {
            Box::pin(async move {
                self.record(Call::Reschedule(execution.clone(), update))?;
                Ok(true)
            })
        }

        fn pick<'a>(
            &'a self,
            _: &'a Execution,
            _: Instant,
        ) -> BoxFuture<'a, Result<Option<Execution>, Error>> {
            not_recorded()
        }

        fn unpick_picked_batch<'a>(
            &'a self,
            _: &'a [Execution],
        ) -> BoxFuture<'a, Result<(), Error>> {
            not_recorded()
        }

        fn get_dead_executions(&self, _: Instant) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn update_heartbeat_with_retry<'a>(
            &'a self,
            _: &'a Execution,
            _: Instant,
            _: u32,
        ) -> BoxFuture<'a, bool> {
            Box::pin(async { unreachable!("not used by the tests of what calls the repository") })
        }

        fn update_heartbeat<'a>(
            &'a self,
            _: &'a Execution,
            _: Instant,
        ) -> BoxFuture<'a, Result<bool, Error>> {
            not_recorded()
        }

        fn get_executions_failing_longer_than(
            &self,
            _: Duration,
        ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
            not_recorded()
        }

        fn get_execution<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
        ) -> BoxFuture<'a, Result<Option<Execution>, Error>> {
            not_recorded()
        }

        fn remove_executions<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<usize, Error>> {
            not_recorded()
        }

        fn verify_supports_lock_and_fetch(&self) -> Result<(), Error> {
            Ok(())
        }
    }
}
