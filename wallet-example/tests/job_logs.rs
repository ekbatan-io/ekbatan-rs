//! A job's runs are logged as Java's and ekbatan-py's are: "Job '<name>' execution started" and
//! "... finished" at INFO, a failure at ERROR, under the registry's target.
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ekbatan::aio::AsyncDistributedJob;
use ekbatan::distributed_jobs::{
    ExecutionContext, FixedDelay, IntoSchedule, JobRegistry, SettableClock,
};
use ekbatan::{ConnectionProvider, Dialect, Error};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use common::{GLOBAL, start};

const TARGET: &str = "ekbatan::distributed_jobs::registry";

/// (level, target, message) of each line the registry logged.
static LINES: Mutex<Vec<(Level, String, String)>> = Mutex::new(Vec::new());

/// Keeps the registry's lines; drops everything else.
struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == TARGET
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(self.next_span.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        struct Message(String);

        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        let mut message = Message(String::new());
        event.record(&mut message);
        let metadata = event.metadata();
        LINES
            .lock()
            .unwrap()
            .push((*metadata.level(), metadata.target().to_owned(), message.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// Does nothing, or fails.
struct Quiet {
    name: &'static str,
    fail: bool,
}

impl AsyncDistributedJob for Quiet {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_seconds(3600).unwrap())
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        if self.fail {
            return Err(Error::Unexpected("this run fails".to_owned()));
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jobs_runs_are_logged_at_info_and_its_failures_at_error() {
    tracing::subscriber::set_global_default(Capture {
        next_span: AtomicU64::new(0),
    })
    .unwrap();
    let cluster = start(Dialect::Postgres).await;
    let _migrated = cluster.registry().await;
    let jobs = JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap())
        .with_job(Quiet {
            name: "logged",
            fail: false,
        })
        .with_job(Quiet {
            name: "logged-failing",
            fail: true,
        })
        .build_manual(Arc::new(SettableClock::new()))
        .await
        .unwrap();
    jobs.start().await.unwrap();
    jobs.scheduler().run_any_due_executions().await.unwrap();
    jobs.stop().await;

    let lines = LINES.lock().unwrap().clone();
    for expected in [
        "Job 'logged' execution started",
        "Job 'logged' execution finished",
        "Job 'logged-failing' execution started",
    ] {
        assert!(
            lines.contains(&(Level::INFO, TARGET.to_owned(), expected.to_owned())),
            "{expected} at INFO: {lines:#?}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|(level, _, message)| *level == Level::ERROR
                && message.starts_with("Job 'logged-failing' execution failed: ")),
        "{lines:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|(_, _, message)| message == "Job 'logged-failing' execution finished"),
        "{lines:#?}"
    );
    println!("each run logged at INFO, the failure at ERROR, in Java's words");
}
