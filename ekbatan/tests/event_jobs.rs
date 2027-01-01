//! The event jobs' settings given in code. Zero is refused, as Java refuses it when the job is
//! built: here when a job registry takes the job (it asks the job's schedule) and when a round
//! runs. A config file refuses zero when it is read (tests/config.rs). Nothing here opens a
//! connection: the refusal comes first.

use std::time::Duration;

use ekbatan::distributed_jobs::JobRegistry;
use ekbatan::local_event_handler::{EventFanoutJob, EventHandlerRegistry, EventHandlingJob};
use ekbatan::{
    ConnectionProvider, DataSourceConfig, DatabaseRegistry, Dialect, Error, ShardIdentifier,
    TransactionManager,
};

/// A SQLite file that is never created: no test here gets as far as a connection.
fn provider() -> ConnectionProvider {
    let url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!("ekbatan-event-jobs-{}.db", std::process::id()))
            .display()
    );
    ConnectionProvider::from_config(&DataSourceConfig::new(Dialect::Sqlite, url, 1)).unwrap()
}

fn databases() -> DatabaseRegistry {
    DatabaseRegistry::builder()
        .with_default_database(TransactionManager::new(
            ShardIdentifier::DEFAULT,
            provider(),
            None,
        ))
        .build()
        .unwrap()
}

fn handlers() -> EventHandlerRegistry {
    EventHandlerRegistry::builder().build().unwrap()
}

fn fanout() -> EventFanoutJob {
    EventFanoutJob::new(databases(), handlers())
}

fn handling() -> EventHandlingJob {
    EventHandlingJob::new(databases(), handlers())
}

/// What a job registry says when it is given `job`.
async fn registry_refusal(job: impl ekbatan::aio::AsyncDistributedJob) -> String {
    match JobRegistry::builder()
        .connection_provider(provider())
        .with_job(job)
        .build()
        .await
    {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a registry took a job with a zero setting"),
    }
}

fn refusal(result: Result<bool, Error>) -> String {
    match result {
        Err(Error::Invalid(message)) => message,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn a_fanout_job_refuses_a_zero_setting_as_java_does() {
    let cases = [
        (
            fanout().poll_delay(Duration::ZERO),
            "poll_delay must be positive",
        ),
        (fanout().batch_size(0), "batch_size must be positive"),
    ];
    for (job, expected) in cases {
        assert_eq!(refusal(job.drain_one_round().await), expected);
        let said = registry_refusal(job).await;
        assert_eq!(
            said,
            format!(
                "invalid configuration: DistributedJob 'ekbatan-event-fanout' could not give \
                 its schedule(): {expected}"
            )
        );
    }
}

#[tokio::test]
async fn a_handling_job_refuses_a_zero_setting_as_java_does() {
    let cases = [
        (
            handling().poll_delay(Duration::ZERO),
            "poll_delay must be positive",
        ),
        (handling().batch_size(0), "batch_size must be positive"),
        (
            handling().max_backoff_cap(Duration::ZERO),
            "max_backoff_cap must be positive",
        ),
        (
            handling().retention_window(Duration::ZERO),
            "retention_window must be positive",
        ),
    ];
    for (job, expected) in cases {
        assert_eq!(refusal(job.drain_one_round().await), expected);
        let said = registry_refusal(job).await;
        assert_eq!(
            said,
            format!(
                "invalid configuration: DistributedJob 'ekbatan-event-handling' could not give \
                 its schedule(): {expected}"
            )
        );
    }
}

/// A value just above zero is kept as given, not raised: a millisecond and one row.
#[tokio::test]
async fn the_smallest_settings_are_taken() {
    let fanout = fanout().poll_delay(Duration::from_millis(1)).batch_size(1);
    let handling = handling()
        .poll_delay(Duration::from_millis(1))
        .batch_size(1)
        .max_backoff_cap(Duration::from_millis(1))
        .retention_window(Duration::from_millis(1));
    for said in [
        registry_refusal_or_none(fanout).await,
        registry_refusal_or_none(handling).await,
    ] {
        assert_eq!(said, None);
    }
}

/// `None` when the registry takes the job; it may still fail later, at its first connection.
async fn registry_refusal_or_none(job: impl ekbatan::aio::AsyncDistributedJob) -> Option<String> {
    JobRegistry::builder()
        .connection_provider(provider())
        .with_job(job)
        .build()
        .await
        .err()
        .map(|e| e.to_string())
        .filter(|said| said.contains("must be positive"))
}
