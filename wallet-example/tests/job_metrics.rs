//! The jobs' metrics are on by default: once the app installs an OpenTelemetry SDK, each job's
//! finished runs are counted under ekbatan's scope, `io.ekbatan.distributedjobs`, with nothing
//! asked of the registry. An app's own stats registry, set through the customizer, replaces them.
//!
//! A test binary of its own: it installs the process's global meter provider.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ekbatan::aio::AsyncDistributedJob;
use ekbatan::db_scheduler::stats::OpenTelemetryStatsRegistry;
use ekbatan::distributed_jobs::{ExecutionContext, FixedDelay, IntoSchedule, JobRegistry};
use ekbatan::{ConnectionProvider, Dialect, Error};
use opentelemetry::global;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

use common::{GLOBAL, start};

/// Counts its runs and does nothing else; it fails if told to.
struct Counting {
    name: &'static str,
    fail: bool,
    runs: Arc<AtomicU32>,
}

impl AsyncDistributedJob for Counting {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_seconds(3600).unwrap())
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(Error::Unexpected("this run fails".to_owned()));
        }
        Ok(())
    }
}

/// `dbscheduler_task_completions` as exported: (scope, task, result, count).
fn completions(exporter: &InMemoryMetricExporter) -> Vec<(String, String, String, u64)> {
    let mut found = Vec::new();
    for resource in exporter.get_finished_metrics().unwrap() {
        for scope in resource.scope_metrics() {
            for metric in scope
                .metrics()
                .filter(|m| m.name() == "dbscheduler_task_completions")
            {
                let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() else {
                    panic!("dbscheduler_task_completions is not a counter: {metric:?}");
                };
                for point in sum.data_points() {
                    let attribute = |key: &str| {
                        point
                            .attributes()
                            .find(|kv| kv.key.as_str() == key)
                            .map(|kv| kv.value.as_str().into_owned())
                            .unwrap_or_default()
                    };
                    found.push((
                        scope.scope().name().to_owned(),
                        attribute("task"),
                        attribute("result"),
                        point.value(),
                    ));
                }
            }
        }
    }
    found
}

fn provider() -> (InMemoryMetricExporter, SdkMeterProvider) {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    (exporter, provider)
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_run_is_counted_under_ekbatans_scope_unless_the_app_counts_it_itself() {
    let cluster = start(Dialect::Postgres).await;
    let _migrated = cluster.registry().await;
    let pool = || ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap();
    let fast = || {
        JobRegistry::builder()
            .connection_provider(pool())
            .poll_interval(Duration::from_millis(100))
            .heartbeat_interval(Duration::from_millis(200))
            .shutdown_max_wait(Duration::from_secs(5))
    };

    // Built before the app installs its SDK: the metrics are made when the first run finishes,
    // so they still reach the provider installed afterwards.
    let (ok_runs, failed_runs) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let jobs = fast()
        .with_job(Counting {
            name: "counted",
            fail: false,
            runs: ok_runs.clone(),
        })
        .with_job(Counting {
            name: "counted-failing",
            fail: true,
            runs: failed_runs.clone(),
        })
        .build()
        .await
        .unwrap();
    let (global_exporter, global_provider) = provider();
    global::set_meter_provider(global_provider.clone());
    jobs.start().await.unwrap();
    wait_until("both jobs ran", || {
        ok_runs.load(Ordering::SeqCst) == 1 && failed_runs.load(Ordering::SeqCst) == 1
    })
    .await;
    jobs.stop().await;
    global_provider.force_flush().unwrap();
    let mut seen = completions(&global_exporter);
    seen.sort();
    // Each job has both series from its first run, the other one at zero (Java's Micrometer
    // registry makes both counters too).
    let point = |task: &str, result: &str, count: u64| {
        (
            "io.ekbatan.distributedjobs".to_owned(),
            task.to_owned(),
            result.to_owned(),
            count,
        )
    };
    assert_eq!(
        seen,
        [
            point("counted", "failed", 0),
            point("counted", "ok", 1),
            point("counted-failing", "failed", 1),
            point("counted-failing", "ok", 0),
        ]
    );
    println!("by default: each run counted under io.ekbatan.distributedjobs, ok and failed");

    // The app's own stats registry replaces them: its meter counts the run, ekbatan's does not.
    let (app_exporter, app_provider) = provider();
    let stats = Arc::new(OpenTelemetryStatsRegistry::new(
        &app_provider.meter("the-app"),
        &[],
    ));
    let app_runs = Arc::new(AtomicU32::new(0));
    let jobs = fast()
        .with_job(Counting {
            name: "counted-by-the-app",
            fail: false,
            runs: app_runs.clone(),
        })
        .customize_scheduler(move |builder| builder.stats_registry(stats))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the job ran", || app_runs.load(Ordering::SeqCst) == 1).await;
    jobs.stop().await;
    app_provider.force_flush().unwrap();
    global_provider.force_flush().unwrap();
    let mut by_the_app = completions(&app_exporter);
    by_the_app.sort();
    let app_point = |result: &str, count: u64| {
        (
            "the-app".to_owned(),
            "counted-by-the-app".to_owned(),
            result.to_owned(),
            count,
        )
    };
    assert_eq!(by_the_app, [app_point("failed", 0), app_point("ok", 1)]);
    assert!(
        completions(&global_exporter)
            .iter()
            .all(|(_, task, _, _)| task != "counted-by-the-app"),
        "{:?}",
        completions(&global_exporter)
    );
    println!("with the app's own stats registry: counted by the app's meter, not ekbatan's");
}
