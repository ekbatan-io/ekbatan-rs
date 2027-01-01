//! The local event handler's defaults and its handler names, as docs/learn/consuming-events.md
//! and going-to-production.md say. The database is SQLite: the jobs' rules are the same on every
//! database (local_event_handler.rs runs them on all four).
//!
//! - A failed delivery waits 30 seconds, then twice as long each time, up to 5 minutes; the cap
//!   and the retention window are the settings `handling_max_backoff_cap` and
//!   `handling_retention_window`.
//! - An event older than the retention window, 7 days, is not handled: its row is `EXPIRED`,
//!   with a `DISCARDED` line.
//! - With both jobs polling every second, a new event reaches its handler within a second or
//!   two of its commit.
//! - A handler is given the event, its row's id, the namespace, and the action it came from:
//!   its name, its params as JSON text, the model and the dates.
//! - A handler renamed with no alias leaves the old name's rows failing; an alias takes them
//!   over, and a retried delivery carries the same `event_id`.
//! - A delivery that fails until its retention window ends is given up on in its last try, and
//!   counted under `ekbatan.events.handled{outcome="expired_postfailure"}`.
//! - A delivery cut off mid-call, as when the process dies there, is not marked, and runs again.
//! - Handling is off until the config turns it on.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as StdInstant};

use chrono::TimeDelta;
use ekbatan::action::ActionRegistry;
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler};
use ekbatan::distributed_jobs::JobRegistry;
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob, EventNotification,
    EventNotificationRepository, EventNotificationState, LocalEventHandlerConfig,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, ConnectionProvider, Dialect, Error, SystemClock};
use ekbatan_test_support::VirtualClock;
use opentelemetry::global;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporterBuilder, PeriodicReader, SdkMeterProvider, Temporality,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::WalletCreatedEvent;
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, start};

/// Fails every delivery.
struct AlwaysFails;

impl AsyncEventHandler for AlwaysFails {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "always-fails".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        Err(Error::Invalid("no".to_owned()))
    }
}

/// Notes the event id and the moment of each delivery, and fails if told to.
struct Notes {
    name: &'static str,
    aliases: Vec<String>,
    seen: Arc<Mutex<Vec<(Uuid, StdInstant)>>>,
    fail: bool,
}

impl Notes {
    fn new(name: &'static str, seen: &Arc<Mutex<Vec<(Uuid, StdInstant)>>>) -> Notes {
        Notes {
            name,
            aliases: Vec::new(),
            seen: seen.clone(),
            fail: false,
        }
    }
}

impl AsyncEventHandler for Notes {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn aliases(&self) -> Vec<String> {
        self.aliases.clone()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.seen
            .lock()
            .unwrap()
            .push((envelope.event_id, StdInstant::now()));
        if self.fail {
            return Err(Error::Invalid("no".to_owned()));
        }
        Ok(())
    }
}

/// Fails every delivery, under a name of its own, so its metrics are its own.
struct FailsToTheEnd;

impl AsyncEventHandler for FailsToTheEnd {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "fails-to-the-end".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        Err(Error::Invalid("no".to_owned()))
    }
}

/// Keeps what its deliveries were given.
struct KeepsEnvelopes {
    kept: Arc<Mutex<Vec<EventEnvelope<WalletCreatedEvent>>>>,
}

impl AsyncEventHandler for KeepsEnvelopes {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "keeps-envelopes".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.kept.lock().unwrap().push(envelope);
        Ok(())
    }
}

/// Never returns from its first delivery, as a process that dies mid-call; then succeeds.
struct DiesOnce {
    seen: Arc<Mutex<Vec<(Uuid, StdInstant)>>>,
}

impl AsyncEventHandler for DiesOnce {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "dies-once".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let first = {
            let mut seen = self.seen.lock().unwrap();
            seen.push((envelope.event_id, StdInstant::now()));
            seen.len() == 1
        };
        if first {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

struct App {
    cluster: Cluster,
    registry: AsyncDatabaseRegistry,
    executor: AsyncActionExecutor,
}

async fn app() -> App {
    let cluster = start(Dialect::Sqlite).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets)
                .build(),
        )
        .build()
        .unwrap();
    App {
        cluster,
        registry,
        executor,
    }
}

async fn create(app: &App) {
    app.executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();
}

async fn rows_of(registry: &AsyncDatabaseRegistry, handler: &str) -> Vec<EventNotification> {
    let mut db = registry.primary(GLOBAL).unwrap();
    EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.handler_name == handler)
        .collect()
}

fn paused_clock() -> Arc<VirtualClock> {
    let clock = Arc::new(VirtualClock::new());
    clock.pause();
    clock
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_delivery_waits_30_seconds_then_twice_as_long_up_to_5_minutes() {
    let app = app().await;
    create(&app).await;
    let clock = paused_clock();
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(AlwaysFails)
            .build()
            .unwrap()
    };
    EventFanoutJob::new(app.registry.clone(), handlers())
        .clock(clock.clone())
        .drain_one_round()
        .await
        .unwrap();
    let handling = EventHandlingJob::new(app.registry.clone(), handlers()).clock(clock.clone());
    let mut waits = Vec::new();
    for _ in 0..7 {
        let now = clock.instant();
        assert!(handling.drain_one_round().await.unwrap());
        let row = rows_of(&app.registry, "always-fails").await.remove(0);
        assert_eq!(row.state, EventNotificationState::Failed);
        let wait = row.next_retry_at - now;
        waits.push(wait.num_seconds());
        clock.advance(wait + TimeDelta::seconds(1)).unwrap();
    }
    assert_eq!(waits, [30, 60, 120, 240, 300, 300, 300]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_older_than_7_days_is_not_handled() {
    common::capture_logs();
    let app = app().await;
    let clock = paused_clock();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(Notes::new("retention", &seen))
            .build()
            .unwrap()
    };
    let fanout = EventFanoutJob::new(app.registry.clone(), handlers()).clock(clock.clone());
    let handling = EventHandlingJob::new(app.registry.clone(), handlers()).clock(clock.clone());
    create(&app).await;
    fanout.drain_one_round().await.unwrap();
    clock
        .advance(TimeDelta::days(7) - TimeDelta::minutes(5))
        .unwrap();
    assert!(handling.drain_one_round().await.unwrap());
    assert_eq!(seen.lock().unwrap().len(), 1, "6 days 23:55 old: handled");
    create(&app).await;
    fanout.drain_one_round().await.unwrap();
    clock.advance(TimeDelta::minutes(10)).unwrap();
    assert!(handling.drain_one_round().await.unwrap());
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "7 days 00:05 old: not handled"
    );
    let states: Vec<_> = rows_of(&app.registry, "retention")
        .await
        .iter()
        .map(|n| (n.state, n.attempts))
        .collect();
    assert!(states.contains(&(EventNotificationState::Succeeded, 1)));
    assert!(states.contains(&(EventNotificationState::Expired, 0)));
    let logged = common::logged();
    assert!(
        logged
            .lines()
            .any(|l| l.contains("DISCARDED") && l.contains("(PT168H)")),
        "{logged}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_default_poll_delays_an_event_is_handled_within_a_second_or_two() {
    let app = app().await;
    app.cluster.migrate().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(Notes::new("latency", &seen))
            .build()
            .unwrap()
    };
    // The jobs' own poll delays are left at their defaults; the scheduler polls often, so it
    // adds little.
    let jobs = JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&app.cluster.config(GLOBAL)).unwrap())
        .poll_interval(Duration::from_millis(100))
        .heartbeat_interval(Duration::from_millis(500))
        .with_job(EventFanoutJob::new(app.registry.clone(), handlers()))
        .with_job(EventHandlingJob::new(app.registry.clone(), handlers()))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut latencies = Vec::new();
    for i in 0..6 {
        // Commits at different points of the jobs' one-second cycles.
        tokio::time::sleep(Duration::from_millis(230 * i)).await;
        let before = seen.lock().unwrap().len();
        let committed = StdInstant::now();
        create(&app).await;
        let deadline = StdInstant::now() + Duration::from_secs(10);
        while seen.lock().unwrap().len() == before {
            assert!(StdInstant::now() < deadline, "never handled");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        latencies.push(seen.lock().unwrap()[before].1 - committed);
    }
    jobs.stop().await;
    println!("from commit to handler: {latencies:?}");
    assert!(
        latencies.iter().all(|l| *l < Duration::from_secs(3)),
        "{latencies:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_handler_needs_an_alias_and_a_retry_carries_the_same_event_id() {
    common::capture_logs();
    let app = app().await;
    create(&app).await;
    let clock = paused_clock();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let old = EventHandlerRegistry::builder()
        .with_handler(Notes::new("old-name", &seen))
        .build()
        .unwrap();
    EventFanoutJob::new(app.registry.clone(), old)
        .clock(clock.clone())
        .drain_one_round()
        .await
        .unwrap();

    // Renamed, no alias: the row written for the old name fails.
    let renamed = EventHandlerRegistry::builder()
        .with_handler(Notes::new("new-name", &seen))
        .build()
        .unwrap();
    let job = EventHandlingJob::new(app.registry.clone(), renamed).clock(clock.clone());
    assert!(job.drain_one_round().await.unwrap());
    let row = rows_of(&app.registry, "old-name").await.remove(0);
    assert_eq!(
        (row.state, row.attempts),
        (EventNotificationState::Failed, 1)
    );
    assert!(seen.lock().unwrap().is_empty());
    assert!(
        common::logged()
            .lines()
            .any(|l| l.contains("No handler registered with name: old-name")),
        "{}",
        common::logged()
    );

    // With the old name as an alias, the renamed handler takes the row over; it fails, and its
    // retry carries the same event id.
    clock.advance(TimeDelta::minutes(1)).unwrap();
    let aliased = EventHandlerRegistry::builder()
        .with_handler(Notes {
            aliases: vec!["old-name".to_owned()],
            fail: true,
            ..Notes::new("new-name", &seen)
        })
        .build()
        .unwrap();
    let job = EventHandlingJob::new(app.registry.clone(), aliased).clock(clock.clone());
    assert!(job.drain_one_round().await.unwrap());
    clock.advance(TimeDelta::minutes(2)).unwrap();
    assert!(job.drain_one_round().await.unwrap());
    let seen: Vec<Uuid> = seen.lock().unwrap().iter().map(|(id, _)| *id).collect();
    let row = rows_of(&app.registry, "old-name").await.remove(0);
    assert_eq!(seen, [row.event_id, row.event_id]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_failing_until_its_window_ends_is_counted_as_expired_postfailure() {
    let metrics = InMemoryMetricExporterBuilder::new()
        .with_temporality(Temporality::Cumulative)
        .build();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(metrics.clone()).build())
        .build();
    global::set_meter_provider(provider.clone());
    let app = app().await;
    create(&app).await;
    let clock = paused_clock();
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(FailsToTheEnd)
            .build()
            .unwrap()
    };
    EventFanoutJob::new(app.registry.clone(), handlers())
        .clock(clock.clone())
        .drain_one_round()
        .await
        .unwrap();
    // A window of one hour: the same rule as the default 7 days, in fewer rounds.
    let window = TimeDelta::hours(1);
    let handling = EventHandlingJob::new(app.registry.clone(), handlers())
        .clock(clock.clone())
        .retention_window(window.to_std().unwrap());
    let mut failed_rounds = 0;
    let last_round = loop {
        let now = clock.instant();
        assert!(handling.drain_one_round().await.unwrap());
        let row = rows_of(&app.registry, "fails-to-the-end").await.remove(0);
        if row.state == EventNotificationState::Expired {
            break now - row.event_date;
        }
        assert_eq!(row.state, EventNotificationState::Failed);
        failed_rounds += 1;
        clock
            .advance(row.next_retry_at - now + TimeDelta::seconds(1))
            .unwrap();
        assert!(failed_rounds < 100);
    };
    // Given up on only in its last try before the window ends: no later retry would fit.
    assert!(
        last_round > window - TimeDelta::minutes(5) && last_round <= window,
        "{last_round:?}"
    );
    provider.force_flush().unwrap();
    let count = |outcome: &str| -> u64 {
        let mut total = 0;
        for resource in metrics.get_finished_metrics().unwrap() {
            for scope in resource.scope_metrics() {
                for metric in scope
                    .metrics()
                    .filter(|m| m.name() == "ekbatan.events.handled")
                {
                    if let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() {
                        total = sum
                            .data_points()
                            .filter(|p| {
                                let is = |key: &str, value: &str| {
                                    p.attributes().any(|kv| {
                                        kv.key.as_str() == key && kv.value.as_str() == value
                                    })
                                };
                                is("handler", "fails-to-the-end") && is("outcome", outcome)
                            })
                            .map(|p| p.value())
                            .sum();
                    }
                }
            }
        }
        total
    };
    assert_eq!(count("expired_postfailure"), 1);
    assert_eq!(count("failed_retry"), failed_rounds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handler_is_given_the_event_and_the_action_it_came_from() {
    let app = app().await;
    create(&app).await;
    let kept = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(KeepsEnvelopes { kept: kept.clone() })
            .build()
            .unwrap()
    };
    EventFanoutJob::new(app.registry.clone(), handlers())
        .drain_one_round()
        .await
        .unwrap();
    EventHandlingJob::new(app.registry.clone(), handlers())
        .drain_one_round()
        .await
        .unwrap();
    let envelope = kept.lock().unwrap().remove(0);
    let row = rows_of(&app.registry, "keeps-envelopes").await.remove(0);
    assert_eq!(envelope.event_id, row.event_id);
    assert_eq!(envelope.event.currency, "EUR");
    assert_eq!(envelope.namespace, "example.wallet");
    assert_eq!(envelope.action_name, "WalletCreateAction");
    let params: ekbatan::serde_json::Value =
        ekbatan::serde_json::from_str(&envelope.action_params).unwrap();
    assert_eq!(params["currency"], "EUR");
    assert_eq!(envelope.model_type.as_deref(), Some("Wallet"));
    assert!(envelope.model_id.is_some());
    assert!(envelope.started_date <= envelope.completion_date);
    assert_eq!(envelope.event_date, envelope.completion_date);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_cut_off_before_it_is_marked_runs_again() {
    let app = app().await;
    create(&app).await;
    let clock = paused_clock();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(DiesOnce { seen: seen.clone() })
            .build()
            .unwrap()
    };
    EventFanoutJob::new(app.registry.clone(), handlers())
        .clock(clock.clone())
        .drain_one_round()
        .await
        .unwrap();
    // The first round is stopped mid-call, as when the process dies there.
    let first = EventHandlingJob::new(app.registry.clone(), handlers()).clock(clock.clone());
    let round = tokio::spawn(async move { first.drain_one_round().await });
    while seen.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    round.abort();
    let _ = round.await;
    let row = rows_of(&app.registry, "dies-once").await.remove(0);
    assert_eq!(
        (row.state, row.attempts),
        (EventNotificationState::Pending, 0)
    );
    // The next round runs it again, with the same event id.
    let again = EventHandlingJob::new(app.registry.clone(), handlers()).clock(clock.clone());
    assert!(again.drain_one_round().await.unwrap());
    let row = rows_of(&app.registry, "dies-once").await.remove(0);
    assert_eq!(row.state, EventNotificationState::Succeeded);
    let seen: Vec<Uuid> = seen.lock().unwrap().iter().map(|(id, _)| *id).collect();
    assert_eq!(seen, [row.event_id, row.event_id]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_backoff_cap_and_the_retention_window_are_settings() {
    let config = LocalEventHandlerConfig::from_value(&ekbatan::serde_json::json!({
        "handling_max_backoff_cap": "PT1M",
        "handling_retention_window": "PT2H"
    }))
    .unwrap();
    let app = app().await;
    create(&app).await;
    let clock = paused_clock();
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(AlwaysFails)
            .build()
            .unwrap()
    };
    EventFanoutJob::new(app.registry.clone(), handlers())
        .clock(clock.clone())
        .drain_one_round()
        .await
        .unwrap();
    let handling = config
        .handling_job(EventHandlingJob::new(app.registry.clone(), handlers()))
        .clock(clock.clone());
    let mut waits = Vec::new();
    for _ in 0..4 {
        let now = clock.instant();
        assert!(handling.drain_one_round().await.unwrap());
        let row = rows_of(&app.registry, "always-fails").await.remove(0);
        assert_eq!(row.state, EventNotificationState::Failed);
        let wait = row.next_retry_at - now;
        waits.push(wait.num_seconds());
        clock.advance(wait + TimeDelta::seconds(1)).unwrap();
    }
    assert_eq!(waits, [30, 60, 60, 60]);
    // Past the two hours: given up on.
    clock.advance(TimeDelta::hours(2)).unwrap();
    handling.drain_one_round().await.unwrap();
    let row = rows_of(&app.registry, "always-fails").await.remove(0);
    assert_eq!(row.state, EventNotificationState::Expired);
}

#[test]
fn handling_is_off_until_the_config_turns_it_on() {
    let empty = LocalEventHandlerConfig::from_value(&ekbatan::serde_json::json!({})).unwrap();
    assert!(!empty.handling_enabled);
    assert!(!LocalEventHandlerConfig::default().handling_enabled);
    let on = LocalEventHandlerConfig::from_value(
        &ekbatan::serde_json::json!({ "handling": { "enabled": true } }),
    )
    .unwrap();
    assert!(on.handling_enabled);
}
