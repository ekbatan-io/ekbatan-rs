//! Java's `MicrometerStatsRegistry`, on OpenTelemetry.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter};

use super::StatsRegistry;
use crate::task::{AnyTask, ExecutionComplete, ExecutionResult, HasTaskName};

const RESULT_SUCCESS: &str = "ok";
const RESULT_FAILURE: &str = "failed";

/// Each task's metrics, by task name; the gauges' callbacks read them.
type Holders = Arc<RwLock<HashMap<String, Arc<MetricsHolder>>>>;

/// Each task's finished runs as OpenTelemetry metrics: Java's `MicrometerStatsRegistry`,
/// reporting to the OpenTelemetry meter it is given where Java's reports to a Micrometer
/// registry. Java's four metrics, under Java's names, each with the task's name as its `task`
/// attribute:
///
/// - `dbscheduler_task_completions`, a counter: the runs that ended, by `result`, `ok` or
///   `failed`;
/// - `dbscheduler_task_duration`, a histogram (Java's timer): how long each run took, in seconds,
///   cut to whole milliseconds as Java records it;
/// - `dbscheduler_task_last_run_duration`, a gauge: how long the last run took, in seconds;
/// - `dbscheduler_task_last_run_timestamp_seconds`, a gauge: when the last run ended, in seconds
///   since 1970.
///
/// The tasks given to [`new`](Self::new) are reported from the start, at zero: both counters and
/// both gauges. Their histogram starts with their first run (Java's timer reports a count of zero
/// before it). Any other task is reported from its first run. As in Java, only finished runs are
/// counted; the scheduler's other events are not.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use db_scheduler::jdbc::PooledDataSource;
/// # use db_scheduler::scheduler::Scheduler;
/// # use db_scheduler::stats::OpenTelemetryStatsRegistry;
/// # use db_scheduler::task::{AnyTask, helper::Tasks};
/// # async fn example() -> Result<(), db_scheduler::Error> {
/// let send_receipt = Tasks::one_time_with_data::<String>("send-receipt")
///     .execute(|_instance, _context| async { Ok(()) });
/// let tasks = vec![AnyTask::of(send_receipt)];
/// let stats = OpenTelemetryStatsRegistry::new(&opentelemetry::global::meter("app"), &tasks);
/// let data_source = Arc::new(PooledDataSource::connect("postgres://localhost/app", 13).await?);
/// let scheduler = Scheduler::create(data_source, tasks)
///     .stats_registry(Arc::new(stats))
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
pub struct OpenTelemetryStatsRegistry {
    holders: Holders,
    completions: Counter<u64>,
    durations: Histogram<f64>,
}

impl OpenTelemetryStatsRegistry {
    /// Reports to `meter`, the `expected_tasks` from the start: Java's
    /// `new MicrometerStatsRegistry(meterRegistry, expectedTasks)`.
    pub fn new(meter: &Meter, expected_tasks: &[AnyTask]) -> Self {
        let holders = Holders::default();
        let read = holders.clone();
        meter
            .f64_observable_gauge("dbscheduler_task_last_run_duration")
            .with_description("Duration in seconds for last execution of this task")
            .with_callback(move |observer| {
                for holder in lock(&read).values() {
                    observer.observe(holder.last_duration(), &holder.task);
                }
            })
            .build();
        let read = holders.clone();
        meter
            .i64_observable_gauge("dbscheduler_task_last_run_timestamp_seconds")
            .with_description("Time when last run completed")
            .with_callback(move |observer| {
                for holder in lock(&read).values() {
                    let timestamp = holder.last_run_timestamp.load(Ordering::Relaxed);
                    observer.observe(timestamp, &holder.task);
                }
            })
            .build();
        let registry = OpenTelemetryStatsRegistry {
            holders,
            completions: meter
                .u64_counter("dbscheduler_task_completions")
                .with_description("Successes and failures by task")
                .build(),
            durations: meter
                .f64_histogram("dbscheduler_task_duration")
                .with_description("Duration of executions")
                .with_unit("s")
                .build(),
        };
        for task in expected_tasks {
            registry.get_or_init_metric_holder(task.name());
        }
        registry
    }

    /// The task's metrics, made the first time it is seen: Java's `getOrInitMetricHolder`.
    fn get_or_init_metric_holder(&self, task_name: &str) -> Arc<MetricsHolder> {
        if let Some(holder) = lock(&self.holders).get(task_name) {
            return holder.clone();
        }
        let mut holders = self.holders.write().unwrap_or_else(PoisonError::into_inner);
        holders
            .entry(task_name.to_owned())
            .or_insert_with(|| {
                let holder = MetricsHolder::new(task_name);
                // Java's two counters exist, at zero, from the moment the task is known
                self.completions.add(0, &holder.ok);
                self.completions.add(0, &holder.failed);
                Arc::new(holder)
            })
            .clone()
    }
}

impl StatsRegistry for OpenTelemetryStatsRegistry {
    fn register_single_completed_execution(&self, complete_event: &ExecutionComplete) {
        let task_name = complete_event.execution().task_instance.task_name();
        let metrics = self.get_or_init_metric_holder(task_name);
        let duration = complete_event.duration();
        let seconds = duration.as_nanos() as f64 / 1e9;
        metrics
            .last_duration
            .store(seconds.to_bits(), Ordering::Relaxed);
        metrics
            .last_run_timestamp
            .store(complete_event.time_done().timestamp(), Ordering::Relaxed);
        // whole milliseconds, as Java's `record(duration.toMillis(), MILLISECONDS)`
        let whole_milliseconds = duration.as_millis() as f64 / 1000.0;
        self.durations.record(whole_milliseconds, &metrics.task);
        let result = match complete_event.result() {
            ExecutionResult::Ok => &metrics.ok,
            ExecutionResult::Failed => &metrics.failed,
        };
        self.completions.add(1, result);
    }
}

/// One task's attributes and its gauges' values: Java's `MetricsHolder`.
struct MetricsHolder {
    task: [KeyValue; 1],
    ok: [KeyValue; 2],
    failed: [KeyValue; 2],
    /// The last run's duration in seconds, as an `f64`'s bits (Java's `AtomicReference<Double>`).
    last_duration: AtomicU64,
    last_run_timestamp: AtomicI64,
}

impl MetricsHolder {
    fn new(task_name: &str) -> Self {
        let task = KeyValue::new("task", task_name.to_owned());
        MetricsHolder {
            ok: [task.clone(), KeyValue::new("result", RESULT_SUCCESS)],
            failed: [task.clone(), KeyValue::new("result", RESULT_FAILURE)],
            task: [task],
            last_duration: AtomicU64::new(0f64.to_bits()),
            last_run_timestamp: AtomicI64::new(0),
        }
    }

    fn last_duration(&self) -> f64 {
        f64::from_bits(self.last_duration.load(Ordering::Relaxed))
    }
}

fn lock(holders: &Holders) -> RwLockReadGuard<'_, HashMap<String, Arc<MetricsHolder>>> {
    holders.read().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::Instant;
    use crate::stats::{CandidateStatsEvent, ExecutionStatsEvent, SchedulerStatsEvent};
    use crate::task::helper::Tasks;
    use crate::task::{Execution, TaskInstance, TaskResult};
    use crate::test_support::MetricReadings as Readings;

    fn task(name: &str) -> AnyTask {
        AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Ok(()) }))
    }

    fn noon() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn execution(task_name: &str) -> Execution {
        Execution::new(noon(), TaskInstance::new(task_name, "1", None))
    }

    /// A run of `task_name` that started at `started` and took `took`.
    fn worked(task_name: &str, started: Instant, took: TimeDelta) -> ExecutionComplete {
        ExecutionComplete::success(execution(task_name), started, started + took)
    }

    fn failed(task_name: &str, started: Instant, took: TimeDelta) -> ExecutionComplete {
        ExecutionComplete::failure(execution(task_name), started, started + took, None)
    }

    const AT_ZERO: [&str; 8] = [
        "dbscheduler_task_completions{result=failed,task=a} 0",
        "dbscheduler_task_completions{result=failed,task=b} 0",
        "dbscheduler_task_completions{result=ok,task=a} 0",
        "dbscheduler_task_completions{result=ok,task=b} 0",
        "dbscheduler_task_last_run_duration{task=a} 0",
        "dbscheduler_task_last_run_duration{task=b} 0",
        "dbscheduler_task_last_run_timestamp_seconds{task=a} 0",
        "dbscheduler_task_last_run_timestamp_seconds{task=b} 0",
    ];

    #[test]
    fn the_expected_tasks_are_reported_at_zero_from_the_start() {
        let readings = Readings::new();
        let _stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a"), task("b")]);

        assert_eq!(readings.now(), AT_ZERO);
    }

    #[test]
    fn a_run_that_worked_is_counted_with_how_long_it_took_and_when_it_ended() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);

        // 1.5004 s, ending at 12:00:01.5004, 1767268801 seconds after 1970 began
        let took = TimeDelta::microseconds(1_500_400);
        stats.register_single_completed_execution(&worked("a", noon(), took));

        assert_eq!(
            readings.now(),
            [
                "dbscheduler_task_completions{result=failed,task=a} 0",
                "dbscheduler_task_completions{result=ok,task=a} 1",
                "dbscheduler_task_duration{task=a} count=1 sum=1.5",
                "dbscheduler_task_last_run_duration{task=a} 1.5004",
                "dbscheduler_task_last_run_timestamp_seconds{task=a} 1767268801",
            ]
        );
    }

    #[test]
    fn a_run_that_failed_is_counted_as_failed() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);

        stats.register_single_completed_execution(&failed("a", noon(), TimeDelta::seconds(2)));

        assert_eq!(
            readings.now(),
            [
                "dbscheduler_task_completions{result=failed,task=a} 1",
                "dbscheduler_task_completions{result=ok,task=a} 0",
                "dbscheduler_task_duration{task=a} count=1 sum=2",
                "dbscheduler_task_last_run_duration{task=a} 2",
                "dbscheduler_task_last_run_timestamp_seconds{task=a} 1767268802",
            ]
        );
    }

    #[test]
    fn a_task_not_given_at_the_start_is_reported_from_its_first_run() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);

        stats.register_single_completed_execution(&worked("b", noon(), TimeDelta::seconds(1)));

        assert_eq!(
            readings.now(),
            [
                "dbscheduler_task_completions{result=failed,task=a} 0",
                "dbscheduler_task_completions{result=failed,task=b} 0",
                "dbscheduler_task_completions{result=ok,task=a} 0",
                "dbscheduler_task_completions{result=ok,task=b} 1",
                "dbscheduler_task_duration{task=b} count=1 sum=1",
                "dbscheduler_task_last_run_duration{task=a} 0",
                "dbscheduler_task_last_run_duration{task=b} 1",
                "dbscheduler_task_last_run_timestamp_seconds{task=a} 0",
                "dbscheduler_task_last_run_timestamp_seconds{task=b} 1767268801",
            ]
        );
    }

    #[test]
    fn the_gauges_show_the_last_run_and_the_rest_add_up() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);

        stats.register_single_completed_execution(&worked("a", noon(), TimeDelta::seconds(2)));
        let a_minute_later = noon() + TimeDelta::minutes(1);
        let quick = TimeDelta::milliseconds(250);
        stats.register_single_completed_execution(&failed("a", a_minute_later, quick));

        assert_eq!(
            readings.now(),
            [
                "dbscheduler_task_completions{result=failed,task=a} 1",
                "dbscheduler_task_completions{result=ok,task=a} 1",
                "dbscheduler_task_duration{task=a} count=2 sum=2.25",
                "dbscheduler_task_last_run_duration{task=a} 0.25",
                "dbscheduler_task_last_run_timestamp_seconds{task=a} 1767268860",
            ]
        );
    }

    #[test]
    fn the_histogram_takes_whole_milliseconds_as_java_does() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[]);

        // Java records `toMillis()`: under a millisecond is nothing, 2.0009 s is 2 s; the gauge
        // keeps every nanosecond (`toNanos() / 1E9`)
        let under_a_millisecond = TimeDelta::nanoseconds(999_900);
        stats.register_single_completed_execution(&worked("a", noon(), under_a_millisecond));
        assert!(
            readings
                .now()
                .contains(&"dbscheduler_task_duration{task=a} count=1 sum=0".to_owned())
        );
        assert!(
            readings
                .now()
                .contains(&"dbscheduler_task_last_run_duration{task=a} 0.0009999".to_owned())
        );
        let just_over_two_seconds = TimeDelta::microseconds(2_000_900);
        stats.register_single_completed_execution(&worked("a", noon(), just_over_two_seconds));
        assert!(
            readings
                .now()
                .contains(&"dbscheduler_task_duration{task=a} count=2 sum=2".to_owned())
        );
        assert!(
            readings
                .now()
                .contains(&"dbscheduler_task_last_run_duration{task=a} 2.0009".to_owned())
        );
    }

    #[test]
    fn the_scheduler_s_events_are_not_counted() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a"), task("b")]);

        stats.register_scheduler_event(SchedulerStatsEvent::UnexpectedError);
        stats.register_candidate_event(CandidateStatsEvent::Executed);
        stats.register_execution_event(ExecutionStatsEvent::Completed);
        stats.register_execution_event(ExecutionStatsEvent::Failed);

        // what Java counts comes with the whole run, in `register_single_completed_execution`
        assert_eq!(readings.now(), AT_ZERO);
    }

    #[test]
    fn runs_on_many_threads_are_all_counted() {
        let readings = Readings::new();
        let stats = Arc::new(OpenTelemetryStatsRegistry::new(&readings.meter(), &[]));

        // eight threads at once: each a task of its own, all of them one shared task, every
        // name first seen while the others run
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let stats = stats.clone();
                std::thread::spawn(move || {
                    for _ in 0..250 {
                        let took = TimeDelta::milliseconds(1);
                        stats.register_single_completed_execution(&worked("shared", noon(), took));
                        let own = format!("t{n}");
                        stats.register_single_completed_execution(&worked(&own, noon(), took));
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }

        let now = readings.now();
        let line = |what: &str| now.iter().any(|line| line == what);
        assert!(line(
            "dbscheduler_task_completions{result=ok,task=shared} 2000"
        ));
        // 2000 times 0.001 s, added up in floating point: 2, give or take the rounding
        let sum = now
            .iter()
            .find_map(|line| {
                line.strip_prefix("dbscheduler_task_duration{task=shared} count=2000 sum=")
            })
            .expect("2000 durations of the shared task");
        assert!((sum.parse::<f64>().unwrap() - 2.0).abs() < 1e-9, "{sum}");
        for n in 0..8 {
            assert!(line(&format!(
                "dbscheduler_task_completions{{result=ok,task=t{n}}} 250"
            )));
            assert!(line(&format!(
                "dbscheduler_task_completions{{result=failed,task=t{n}}} 0"
            )));
        }
        // a gauge line for each of the nine tasks, no more
        let gauges = now
            .iter()
            .filter(|line| line.starts_with("dbscheduler_task_last_run_duration"))
            .count();
        assert_eq!(gauges, 9);
    }

    #[test]
    fn the_metrics_are_described_as_java_describes_them() {
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);
        stats.register_single_completed_execution(&worked("a", noon(), TimeDelta::seconds(1)));

        // Java gives Micrometer no unit but the timer's, which it keeps in seconds
        assert_eq!(
            readings.described(),
            [
                "dbscheduler_task_completions | Successes and failures by task | ",
                "dbscheduler_task_duration | Duration of executions | s",
                "dbscheduler_task_last_run_duration | Duration in seconds for last execution of \
                 this task | ",
                "dbscheduler_task_last_run_timestamp_seconds | Time when last run completed | ",
            ]
        );
    }

    #[test]
    fn a_registry_reports_until_its_meter_s_provider_ends() {
        // the gauges' callbacks hold the task list, not the registry: dropping the registry
        // leaves the last values reported, as Java's gauges outlive whoever made them
        let readings = Readings::new();
        let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &[task("a")]);
        stats.register_single_completed_execution(&worked("a", noon(), TimeDelta::seconds(3)));
        drop(stats);

        assert!(
            readings
                .now()
                .contains(&"dbscheduler_task_last_run_duration{task=a} 3".to_owned())
        );
    }
}
