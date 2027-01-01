//! Stopping the job scheduler, and its defaults, as docs/learn/wiring-a-service.md and
//! going-to-production.md say. The database is SQLite: what is checked is the scheduler.
//!
//! - `stop()` waits up to `shutdown_max_wait` for running jobs, cancels what still runs, and waits
//!   as long again: an async job is cancelled at the first wait's end, while a blocking one,
//!   which nothing can cancel, is waited for to the second wait's end.
//! - The scheduler stamps a heartbeat every 10 seconds and takes a job as dead after 6 missed
//!   ones, a minute; it polls every 10 seconds.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ekbatan::distributed_jobs::{
    DEFAULT_MISSED_HEARTBEATS_LIMIT, DEFAULT_POLLING_INTERVAL, EKBATAN_HEARTBEAT_INTERVAL,
    ExecutionContext, IntoSchedule, JobRegistry, JobRegistryBuilder, Schedules,
};
use ekbatan::{ConnectionProvider, Dialect, Error, aio, blocking};

use common::{Cluster, GLOBAL, start};

/// An async job that runs for 8 seconds.
struct SleepsAsync {
    started: Arc<AtomicU32>,
}

impl aio::AsyncDistributedJob for SleepsAsync {
    fn name(&self) -> String {
        "job-stop-async".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(60))?)
    }

    async fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        self.started.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(8)).await;
        Ok(())
    }
}

/// A blocking job that runs for 8 seconds.
struct SleepsBlocking {
    started: Arc<AtomicU32>,
}

impl blocking::DistributedJob for SleepsBlocking {
    fn name(&self) -> String {
        "job-stop-blocking".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(60))?)
    }

    fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        self.started.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(8));
        Ok(())
    }
}

fn builder(cluster: &Cluster) -> JobRegistryBuilder {
    JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap())
}

/// How long `stop()` takes with the job running and a `shutdown_max_wait` of 1 second.
async fn stopping(jobs: JobRegistry, started: &AtomicU32) -> Duration {
    jobs.start().await.unwrap();
    while started.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let asked = Instant::now();
    jobs.stop().await;
    asked.elapsed()
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_waits_cancels_and_waits_as_long_again() {
    common::capture_logs();
    let cluster = start(Dialect::Sqlite).await;
    cluster.migrate().await;
    let fast = |b: JobRegistryBuilder| {
        b.poll_interval(Duration::from_millis(100))
            .heartbeat_interval(Duration::from_millis(500))
            .shutdown_max_wait(Duration::from_secs(1))
    };

    let started = Arc::new(AtomicU32::new(0));
    let jobs = fast(builder(&cluster))
        .with_job(SleepsAsync {
            started: started.clone(),
        })
        .build()
        .await
        .unwrap();
    let took = stopping(jobs, &started).await;
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_millis(1900),
        "{took:?}"
    );
    println!("a running async job, shutdown_max_wait PT1S: stop() took {took:?}");

    let started = Arc::new(AtomicU32::new(0));
    let jobs = fast(builder(&cluster))
        .with_job(SleepsBlocking {
            started: started.clone(),
        })
        .build()
        .await
        .unwrap();
    let took = stopping(jobs, &started).await;
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_millis(2900),
        "{took:?}"
    );
    println!("a running blocking job, shutdown_max_wait PT1S: stop() took {took:?}");

    let logged = common::logged();
    assert!(
        logged
            .lines()
            .any(|l| l.contains("Letting running executions finish. Will wait up to 2xPT1S.")),
        "{logged}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_scheduler_defaults() {
    common::capture_logs();
    let cluster = start(Dialect::Sqlite).await;
    cluster.migrate().await;
    let jobs = builder(&cluster)
        .with_job(SleepsAsync {
            started: Arc::default(),
        })
        .build()
        .await
        .unwrap();
    drop(jobs);
    assert_eq!(EKBATAN_HEARTBEAT_INTERVAL, Duration::from_secs(10));
    assert_eq!(DEFAULT_MISSED_HEARTBEATS_LIMIT, 6);
    assert_eq!(DEFAULT_POLLING_INTERVAL, Duration::from_secs(10));
    let logged = common::logged();
    assert!(
        logged.lines().any(|l| l.contains(
            "Creating scheduler with configuration: threads=1, pollInterval=10s, heartbeat=10s,"
        )),
        "{logged}"
    );
}
