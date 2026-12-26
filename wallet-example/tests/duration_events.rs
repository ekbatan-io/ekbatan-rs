//! An event with durations goes through the outbox on every database as Java's text: the row holds
//! `PT-1H-0.5S`, each handler's copy holds the row, and an async and a blocking handler are given
//! the durations the app wrote; the action's params too. Among them the longest `TimeDelta`, and
//! the longest duration Java's `Duration` holds, in a `std::time::Duration`. A longer one fails the
//! action: Java could not read it.
//!
//! A handler whose field can't hold what the row says fails, and its log line names the field:
//! here a negative duration, as a Java app may write one, read into a `std::time::Duration`.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use chrono::TimeDelta;
use ekbatan::action::{ActionPlan, ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncEventHandler, AsyncRepository};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Dialect, Error, Model, Persistable, ShardedId, SystemClock, action, action_params};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{MEXICO, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

/// The events as this app writes them.
mod written {
    use super::*;

    #[ekbatan::model_event(Wallet)]
    pub struct Paused {
        pub wait: TimeDelta,
        pub pause: Duration,
        pub maybe_wait: Option<chrono::Duration>,
        pub maybe_pause: Option<Duration>,
        pub longest_delta: TimeDelta,
        pub longest_java: Duration,
    }

    /// A lapse, which can be negative.
    #[ekbatan::model_event(Wallet)]
    pub struct Lapsed {
        pub lapse: TimeDelta,
    }
}

/// `Lapsed` as another app's handler takes it: its lapse a `std::time::Duration`, which can't be
/// negative.
mod read_elsewhere {
    use super::*;

    #[ekbatan::model_event(Wallet)]
    pub struct Lapsed {
        pub lapse: Duration,
    }
}

fn paused() -> written::Paused {
    written::Paused {
        wait: TimeDelta::new(-3601, 500_000_000).unwrap(),
        pause: Duration::new(93_784, 5_000),
        maybe_wait: Some(chrono::Duration::nanoseconds(1)),
        maybe_pause: None,
        longest_delta: TimeDelta::MAX,
        longest_java: Duration::new(i64::MAX as u64, 999_999_999),
    }
}

/// The event's durations as Java writes them.
const PAUSED: &str = r#""wait":"PT-1H-0.5S","pause":"PT26H3M4.000005S","maybeWait":"PT0.000000001S","maybePause":null,"longestDelta":"PT2562047788015H12M55.807S","longestJava":"PT2562047788015215H30M7.999999999S""#;

#[action_params]
pub struct PauseParams {
    pub wallet_id: ShardedId<Wallet>,
    pub timeout: Duration,
    pub grace: Option<chrono::Duration>,
}

#[action_params]
pub struct ForeverParams {
    pub timeout: Duration,
}

/// Does nothing, its params holding a duration past Java's.
struct ForeverAction;

#[action]
impl ForeverAction {
    async fn perform(&self, _: &mut ActionPlan, _: &ForeverParams) -> Result<(), Error> {
        Ok(())
    }
}

/// Puts a `Paused` and a `Lapsed` of -1.5 s on a wallet.
struct PauseAction {
    wallet_repository: Arc<WalletRepository>,
}

#[action]
impl PauseAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &PauseParams) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let noted = wallet
            .copy()
            .with_event(paused())
            .with_event(written::Lapsed {
                lapse: TimeDelta::milliseconds(-1500),
            })
            .build()?;
        plan.update(noted)
    }
}

type Seen = Arc<Mutex<Vec<(&'static str, String, String)>>>;

/// What a handler was given: the durations, by their Debug form.
fn shown(event: &written::Paused) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        event.wait,
        event.pause,
        event.maybe_wait,
        event.maybe_pause,
        event.longest_delta,
        event.longest_java
    )
}

struct AsyncRecorder {
    seen: Seen,
}

impl AsyncEventHandler for AsyncRecorder {
    type Event = written::Paused;

    fn name(&self) -> String {
        "paused-async".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<written::Paused>) -> Result<(), Error> {
        self.seen
            .lock()
            .unwrap()
            .push(("async", shown(&envelope.event), envelope.action_params));
        Ok(())
    }
}

struct BlockingRecorder {
    seen: Seen,
}

impl ekbatan::blocking::EventHandler for BlockingRecorder {
    type Event = written::Paused;

    fn name(&self) -> String {
        "paused-blocking".to_owned()
    }

    fn handle(&self, envelope: EventEnvelope<written::Paused>) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            "blocking",
            shown(&envelope.event),
            envelope.action_params,
        ));
        Ok(())
    }
}

/// Takes `Lapsed` as `read_elsewhere` declares it.
struct LapseReader;

impl AsyncEventHandler for LapseReader {
    type Event = read_elsewhere::Lapsed;

    fn name(&self) -> String {
        "lapse-reader".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<read_elsewhere::Lapsed>) -> Result<(), Error> {
        Ok(())
    }
}

/// The process's log, as text: the handlers' failures land here.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct LogWriter;

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn capture_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing_subscriber::fmt()
            .with_writer(|| LogWriter)
            .with_ansi(false)
            .init();
    });
}

async fn run(dialect: Dialect) {
    capture_logs();
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(PauseAction {
                    wallet_repository: wallets.clone(),
                })
                .with_action(ForeverAction)
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()
        .unwrap();
    let wallet: Wallet = executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: Some("MX".to_owned()),
                owner_id: Uuid::new_v4(),
                currency: "MXN".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();
    executor
        .execute::<PauseAction>(
            None,
            PauseParams {
                wallet_id: *wallet.id(),
                timeout: Duration::from_millis(1500),
                grace: Some(chrono::Duration::minutes(-90)),
            },
        )
        .await
        .unwrap();

    // The rows: Java's text.
    let payload = format!(
        r#"{{"modelId":"{}","modelName":"Wallet",{PAUSED}}}"#,
        wallet.id()
    );
    let params = format!(
        r#"{{"walletId":{},"timeout":"PT1.5S","grace":"PT-1H-30M"}}"#,
        ekbatan::json::to_string(wallet.id()).unwrap()
    );
    let mut db = registry.primary(MEXICO).unwrap();
    let rows = EventEntityRepository::find_all(&mut db).await.unwrap();
    let row = rows
        .iter()
        .find(|row| row.event_type.as_deref() == Some("Paused"))
        .unwrap();
    let stored = row.payload.clone().unwrap();
    if dialect == Dialect::Postgres {
        // jsonb: the same text values, in its own layout.
        let as_value = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(as_value(&stored), as_value(&payload));
        assert_eq!(as_value(&row.action_params), as_value(&params));
        assert!(stored.contains(r#""wait": "PT-1H-0.5S""#), "{stored}");
        say("jsonb keeps the text, in its own layout");
    } else {
        assert_eq!(stored, payload);
        assert_eq!(row.action_params, params);
        say("the row keeps Java's text byte for byte");
    }
    let lapsed = rows
        .iter()
        .find(|row| row.event_type.as_deref() == Some("Lapsed"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(lapsed.payload.as_deref().unwrap()).unwrap()["lapse"],
        json!("PT-1.5S")
    );

    // Each handler's copy, and what each handler is given.
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(AsyncRecorder { seen: seen.clone() })
            .with_handler(BlockingRecorder { seen: seen.clone() })
            .with_handler(LapseReader)
            .build()
            .unwrap()
    };
    assert!(
        EventFanoutJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    let copies = EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap();
    let paused_copies: Vec<_> = copies.iter().filter(|n| n.event_type == "Paused").collect();
    assert_eq!(paused_copies.len(), 2);
    for copy in &paused_copies {
        assert_eq!(copy.payload.as_deref(), Some(&*stored));
        assert_eq!(copy.action_params, row.action_params);
    }
    say("each handler's copy is the row");

    EventHandlingJob::new(registry.clone(), handlers())
        .drain_one_round()
        .await
        .unwrap();
    let mut seen = seen.lock().unwrap().clone();
    seen.sort_by_key(|(kind, ..)| *kind);
    assert_eq!(seen.len(), 2);
    for (kind, event, action_params) in &seen {
        assert_eq!(event, &shown(&paused()), "{kind}");
        let typed: PauseParams = serde_json::from_str(action_params).unwrap();
        assert_eq!(typed.timeout, Duration::from_millis(1500), "{kind}");
        assert_eq!(typed.grace, Some(chrono::Duration::minutes(-90)), "{kind}");
    }
    say("the async and the blocking handler are given the durations as written");

    // The negative lapse, into a `std::time::Duration`: the handler fails, saying which field.
    let lapse_event = lapsed.id.to_string();
    let log = String::from_utf8(LOG.lock().unwrap().clone()).unwrap();
    let line = log
        .lines()
        .find(|line| line.contains(&lapse_event) && line.contains("lapse-reader"))
        .unwrap_or_else(|| panic!("no line about {lapse_event} in:\n{log}"));
    println!("[{dialect:?}] {line}");
    assert!(
        line.contains(
            "lapse: a negative duration, which std::time::Duration can't hold: a field that can be \
             negative takes chrono's TimeDelta"
        ),
        "{line}"
    );
    say("a negative duration into std::time::Duration fails its handler, naming the field");

    // A duration past Java's: the action fails, writing nothing.
    let refused = executor
        .execute::<ForeverAction>(
            None,
            ForeverParams {
                timeout: Duration::MAX,
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("a duration past what Java's Duration holds (2^63 seconds either way)"),
        "{refused}"
    );
    say("a duration past Java's fails the action");
}
