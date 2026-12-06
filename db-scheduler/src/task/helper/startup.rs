//! Scheduling a task's instance when the scheduler starts: Java's `OnStartup`,
//! `ScheduleOnStartup`, `ScheduleOnceOnStartup` and `ScheduleRecurringOnStartup`.
//!
//! Every instance in a cluster runs this when it starts, beside schedulers already polling, so
//! the row being there already is the normal case. A recurring task does more than "add if
//! missing": the schedule in the code can change between deploys while the row does not, and
//! [`ScheduleRecurringOnStartup`] moves the row to match (see its rules).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::Serialize;

use crate::client::{ScheduledExecution, SchedulerClient};
use crate::clock::Clock;
use crate::task::schedule::{IntoSchedule, Schedule};
use crate::task::{ExecutionComplete, NextExecutionTime, Task, TaskInstance};
use crate::{Error, Instant, java_fmt};

/// An execution due sooner than this is left alone at startup: a scheduler is about to pick it.
const TOO_NEAR_NOW: Duration = Duration::from_secs(10);

/// A deterministic schedule whose next time moved by more than this was changed (less is the
/// database's precision).
const SCHEDULE_CHANGE_DELTA: Duration = Duration::from_secs(1);

/// A task that does something when the scheduler starts: Java's `OnStartup`. The recurring and
/// custom tasks schedule their instance through it.
pub trait OnStartup: Send + Sync {
    fn on_startup<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

impl<K: OnStartup + ?Sized> OnStartup for Arc<K> {
    fn on_startup<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
    ) -> BoxFuture<'a, Result<(), Error>> {
        (**self).on_startup(scheduler, clock)
    }
}

/// How a task puts its instance in the table when the scheduler starts: Java's
/// `ScheduleOnStartup`.
pub trait ScheduleOnStartup<T>: Send + Sync {
    fn apply<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
        task: &'a dyn Task<T>,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

/// The instance `id` of `task`, at the task's default priority, with `data` (none is stored as
/// NULL, as Java stores null): Java's `task.instance(id[, data])`.
fn instance_of<'d, T>(
    task: &dyn Task<T>,
    id: &str,
    data: Option<&'d T>,
) -> TaskInstance<Option<&'d T>> {
    TaskInstance::with_priority(task.task_name(), id, data, task.default_priority())
}

/// Schedules one execution when the scheduler starts, unless the instance is already there:
/// Java's `ScheduleOnceOnStartup`.
pub struct ScheduleOnceOnStartup<T> {
    instance: String,
    data: Option<T>,
    first_execution_time: NextExecutionTime,
}

impl<T> ScheduleOnceOnStartup<T> {
    /// The instance `instance`, without data, at the time the scheduler starts.
    pub fn new(instance: impl Into<String>) -> Self {
        Self::with_first_execution_time(instance, None, NextExecutionTime::from_fn(Ok))
    }

    /// The instance `instance` with `data`, at the time the scheduler starts.
    pub fn with_data(instance: impl Into<String>, data: T) -> Self {
        Self::with_first_execution_time(instance, Some(data), NextExecutionTime::from_fn(Ok))
    }

    /// The instance `instance` (with `data`, if any), at `first_execution_time` of the time the
    /// scheduler starts.
    pub fn with_first_execution_time(
        instance: impl Into<String>,
        data: Option<T>,
        first_execution_time: NextExecutionTime,
    ) -> Self {
        ScheduleOnceOnStartup {
            instance: instance.into(),
            data,
            first_execution_time,
        }
    }
}

impl<T: Serialize + Send + Sync> ScheduleOnStartup<T> for ScheduleOnceOnStartup<T> {
    fn apply<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
        task: &'a dyn Task<T>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let execution_time = self.first_execution_time.next_execution_time(clock.now())?;
            let instance = instance_of(task, &self.instance, self.data.as_ref());
            scheduler
                .schedule_if_not_exists(&instance, execution_time)
                .await?;
            Ok(())
        })
    }
}

impl<T> fmt::Debug for ScheduleOnceOnStartup<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScheduleOnceOnStartup")
            .field("instance", &self.instance)
            .field("data", &self.data.is_some())
            .finish_non_exhaustive()
    }
}

/// Keeps a recurring task's one row in step with the schedule in the code: Java's
/// `ScheduleRecurringOnStartup`. When the scheduler starts:
///
/// - with no row, it adds one at the schedule's first time (with the initial data, if any);
/// - a disabled schedule removes the row (a failure to, because another instance got there first
///   or the row is running, is logged), or adds none;
/// - a row due within ten seconds is left alone, so as not to race the scheduler picking it;
/// - a deterministic schedule (cron, daily) whose next time differs from the row's by more than
///   a second was changed, and the row moves to it;
/// - a non-deterministic one (fixed delay) only moves the row earlier: moving it later at every
///   start would never run a task whose service restarts more often than its delay.
///
/// A moved row keeps its data: the running task may have been keeping state in it.
pub struct ScheduleRecurringOnStartup<T> {
    instance: String,
    data: Option<T>,
    schedule: Arc<dyn Schedule>,
}

impl<T> ScheduleRecurringOnStartup<T> {
    pub fn new(instance: impl Into<String>, data: Option<T>, schedule: impl IntoSchedule) -> Self {
        ScheduleRecurringOnStartup {
            instance: instance.into(),
            data,
            schedule: schedule.into_schedule(),
        }
    }

    pub fn schedule(&self) -> &dyn Schedule {
        &*self.schedule
    }

    /// The time the existing row should move to, if any: Java's `checkForNewExecutionTime`.
    /// `instance_without_data` is for the log lines.
    pub fn check_for_new_execution_time(
        &self,
        clock: &dyn Clock,
        instance_without_data: &TaskInstance<()>,
        preexisting_execution: &ScheduledExecution,
    ) -> Result<Option<Instant>, Error> {
        let preexisting_execution_time = preexisting_execution.execution_time();
        let now = clock.now();
        if preexisting_execution_time < now + TOO_NEAR_NOW {
            // Only touch future executions as a precaution to avoid warnings/noise related to
            // execution being run by the scheduler.
            tracing::debug!(
                "Not checking if task-instance '{instance_without_data}' needs rescheduling as \
                 its execution-time is too near now()."
            );
            return Ok(None);
        }
        let next_execution_time_relative_to_now = self
            .schedule
            .next_execution_time(&ExecutionComplete::simulated_success(now))?;
        if self.schedule.is_deterministic() {
            // Cron, daily.
            if difference_greater_than(
                preexisting_execution_time,
                next_execution_time_relative_to_now,
                SCHEDULE_CHANGE_DELTA,
            ) {
                tracing::info!(
                    "Rescheduling task-instance '{}' because deterministic Schedule seem to have \
                     been updated. Previous execution-time: {}, new execution-time: {}",
                    instance_without_data,
                    java_fmt::instant(preexisting_execution_time),
                    java_fmt::instant(next_execution_time_relative_to_now)
                );
                return Ok(Some(next_execution_time_relative_to_now));
            }
        } else if preexisting_execution_time > next_execution_time_relative_to_now {
            // Fixed delay: the schedule has likely been made more frequent. Never later, or a
            // service restarting more often than the delay would never run the task.
            tracing::info!(
                "Rescheduling task-instance '{}' because non-deterministic Schedule seem to have \
                 been updated to a more frequent one. Previous execution-time: {}, new \
                 execution-time: {}",
                instance_without_data,
                java_fmt::instant(preexisting_execution_time),
                java_fmt::instant(next_execution_time_relative_to_now)
            );
            return Ok(Some(next_execution_time_relative_to_now));
        }
        tracing::debug!(
            "Task-instance '{instance_without_data}' is already scheduled, skipping \
             schedule-on-startup."
        );
        Ok(None)
    }

    async fn try_cancel(
        &self,
        scheduler: &SchedulerClient,
        instance_without_data: &TaskInstance<()>,
    ) {
        if let Err(error) = scheduler.cancel(instance_without_data).await {
            tracing::warn!(
                "Failed to cancel existing execution for a Task with a Scheduled marked as \
                 disabled. May happen if another instance already did it, or if it is currently \
                 executing. ({error})"
            );
        }
    }
}

impl<T: Serialize + Send + Sync> ScheduleOnStartup<T> for ScheduleRecurringOnStartup<T> {
    fn apply<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
        task: &'a dyn Task<T>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let instance_without_data = TaskInstance::with_priority(
                task.task_name(),
                self.instance.as_str(),
                (),
                task.default_priority(),
            );
            let preexisting_execution = scheduler
                .get_scheduled_execution(&instance_without_data)
                .await?;

            if self.schedule.is_disabled() {
                match preexisting_execution {
                    Some(preexisting_execution) => {
                        tracing::info!(
                            "Task-instance '{}' has a Schedule that has been marked as disabled. \
                             Removing existing execution with execution-time '{}'.",
                            instance_without_data,
                            java_fmt::instant(preexisting_execution.execution_time())
                        );
                        self.try_cancel(scheduler, &instance_without_data).await;
                    }
                    None => tracing::info!(
                        "Task-instance '{instance_without_data}' has a Schedule that has been \
                         marked as disabled. Will not schedule a new execution"
                    ),
                }
                return Ok(());
            }

            match preexisting_execution {
                Some(preexisting_execution) => {
                    let new_next_execution_time = self.check_for_new_execution_time(
                        clock,
                        &instance_without_data,
                        &preexisting_execution,
                    )?;
                    if let Some(new_next_execution_time) = new_next_execution_time {
                        // Without data: an updated schedule must not overwrite what the task
                        // has been keeping in the row.
                        scheduler
                            .reschedule(&instance_without_data, new_next_execution_time)
                            .await?;
                    }
                }
                None => {
                    let initial_execution_time =
                        self.schedule.initial_execution_time(clock.now())?;
                    tracing::info!(
                        "Creating initial execution for task-instance '{}'. Next execution-time: \
                         {}",
                        instance_without_data,
                        java_fmt::instant(initial_execution_time)
                    );
                    let instance = instance_of(task, &self.instance, self.data.as_ref());
                    scheduler
                        .schedule_if_not_exists(&instance, initial_execution_time)
                        .await?;
                }
            }
            Ok(())
        })
    }
}

impl<T> fmt::Debug for ScheduleRecurringOnStartup<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScheduleRecurringOnStartup")
            .field("instance", &self.instance)
            .field("data", &self.data.is_some())
            .field("schedule", &self.schedule)
            .finish()
    }
}

/// Whether two times are more than `delta` apart, counted in whole milliseconds as Java counts
/// (`Duration.between(a, b).abs().toMillis() > delta.toMillis()`): Java's
/// `differenceGreaterThan`.
fn difference_greater_than(
    preexisting_execution_time: Instant,
    potentially_new_execution_time: Instant,
    delta: Duration,
) -> bool {
    let difference = (potentially_new_execution_time - preexisting_execution_time).abs();
    i128::from(difference.num_milliseconds()) > delta.as_millis() as i128
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveTime, TimeDelta};

    use super::*;
    use crate::SettableClock;
    use crate::serializer::JsonSerializer;
    use crate::task::schedule::{Daily, FixedDelay};
    use crate::task::{Execution, TaskData};
    use crate::zone::ZoneId;

    // Java's ScheduleRecurringOnStartupTest: 2018-03-01, an upcoming 08:00, now an hour before.
    const INSTANCE: &str = "instance";

    fn time_a() -> NaiveTime {
        NaiveTime::from_hms_opt(8, 0, 0).unwrap()
    }

    fn upcoming_instant_a() -> Instant {
        NaiveDate::from_ymd_opt(2018, 3, 1)
            .unwrap()
            .and_time(time_a())
            .and_utc()
    }

    fn now() -> Instant {
        upcoming_instant_a() - TimeDelta::hours(1)
    }

    fn instance_without_data() -> TaskInstance<()> {
        TaskInstance::new("recurring-a", INSTANCE, ())
    }

    fn scheduled(execution_time: Instant) -> ScheduledExecution {
        let task_instance: TaskInstance<TaskData> =
            TaskInstance::new("recurring-a", INSTANCE, None);
        ScheduledExecution::new(
            Execution::new(execution_time, task_instance),
            Arc::new(JsonSerializer),
        )
    }

    fn daily(time: NaiveTime) -> Daily {
        Daily::with_zone(ZoneId::utc(), [time]).unwrap()
    }

    fn new_time(scheduled_at: Instant, schedule: impl IntoSchedule) -> Option<Instant> {
        let unit = ScheduleRecurringOnStartup::<()>::new(INSTANCE, None, schedule);
        let clock = SettableClock::at(now());
        unit.check_for_new_execution_time(
            &clock,
            &instance_without_data(),
            &scheduled(scheduled_at),
        )
        .unwrap()
    }

    #[test]
    fn check_for_new_execution_time_no_new_execution_time_if_execution_imminent() {
        let later_daily = daily(time_a() + TimeDelta::minutes(1));
        assert_eq!(
            new_time(now() + TimeDelta::seconds(1), later_daily.clone()),
            None
        );
        assert!(new_time(now() + TimeDelta::seconds(11), later_daily).is_some());
    }

    #[test]
    fn check_for_new_execution_time_updated_if_deterministic_schedule_change() {
        assert_eq!(new_time(upcoming_instant_a(), daily(time_a())), None);
        // a second of difference is needed
        assert_eq!(
            new_time(
                upcoming_instant_a(),
                daily(time_a() + TimeDelta::milliseconds(20))
            ),
            None
        );
        assert_eq!(
            new_time(
                upcoming_instant_a(),
                daily(time_a() + TimeDelta::seconds(20))
            ),
            Some(upcoming_instant_a() + TimeDelta::seconds(20))
        );
        assert_eq!(
            new_time(
                upcoming_instant_a(),
                daily(time_a() - TimeDelta::seconds(20))
            ),
            Some(upcoming_instant_a() - TimeDelta::seconds(20))
        );
    }

    #[test]
    fn check_for_new_execution_time_updated_if_non_deterministic_schedule_change_to_sooner() {
        assert_eq!(
            new_time(upcoming_instant_a(), FixedDelay::of_hours(24).unwrap()),
            None
        );
        assert_eq!(
            new_time(upcoming_instant_a(), FixedDelay::of_minutes(1).unwrap()),
            Some(now() + TimeDelta::minutes(1))
        );
    }

    #[test]
    fn test_difference_greater_than() {
        let now = now();
        let second = Duration::from_secs(1);
        let eleven = Duration::from_secs(11);
        assert!(difference_greater_than(
            now,
            now - TimeDelta::seconds(10),
            second
        ));
        assert!(difference_greater_than(
            now,
            now + TimeDelta::seconds(10),
            second
        ));
        assert!(!difference_greater_than(
            now,
            now - TimeDelta::seconds(10),
            eleven
        ));
        assert!(!difference_greater_than(
            now,
            now + TimeDelta::seconds(10),
            eleven
        ));
    }

    // ekbatan-py's test_it_is_absolute, and Java's whole milliseconds.
    #[test]
    fn the_difference_is_absolute_and_in_whole_milliseconds() {
        let now = now();
        let second = Duration::from_secs(1);
        assert!(difference_greater_than(
            now,
            now + TimeDelta::seconds(2),
            second
        ));
        assert!(!difference_greater_than(
            now,
            now + TimeDelta::seconds(1),
            second
        ));
        assert!(!difference_greater_than(
            now,
            now + TimeDelta::milliseconds(500),
            second
        ));
        assert!(difference_greater_than(
            now,
            now - TimeDelta::seconds(2),
            second
        ));
        // 1000.9 ms is 1000 whole milliseconds: not more than a second
        assert!(!difference_greater_than(
            now,
            now + TimeDelta::microseconds(1_000_900),
            second
        ));
        assert!(difference_greater_than(
            now,
            now + TimeDelta::milliseconds(1001),
            second
        ));
    }

    #[test]
    fn a_schedule_that_fails_to_answer_is_an_error() {
        let unit = ScheduleRecurringOnStartup::<()>::new(
            INSTANCE,
            None,
            crate::task::schedule::DisabledSchedule,
        );
        let clock = SettableClock::at(now());
        let result = unit.check_for_new_execution_time(
            &clock,
            &instance_without_data(),
            &scheduled(upcoming_instant_a()),
        );
        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn the_debug_forms_name_the_instance() {
        let once = ScheduleOnceOnStartup::with_data("one", 5);
        assert_eq!(
            format!("{once:?}"),
            "ScheduleOnceOnStartup { instance: \"one\", data: true, .. }"
        );
        let recurring = ScheduleRecurringOnStartup::<()>::new(
            "recurring",
            None,
            FixedDelay::of_hours(1).unwrap(),
        );
        assert!(format!("{recurring:?}").starts_with(
            "ScheduleRecurringOnStartup { instance: \"recurring\", data: false, schedule: "
        ));
    }
}
