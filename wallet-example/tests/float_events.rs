//! An event with NaN and the infinities goes through the outbox on every database as Java's text:
//! the row holds `"NaN"`, `"Infinity"` and `"-Infinity"` where serde would write `null` (and the
//! values would be lost), each handler's copy holds the row, and an async and a blocking handler
//! are given the numbers the app wrote; the action's params too.

mod common;

use std::sync::{Arc, Mutex};

use ekbatan::action::{ActionPlan, ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncEventHandler, AsyncRepository};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Dialect, Error, Model, Persistable, ShardedId, SystemClock, action, action_params};
use rust_decimal::Decimal;
use serde_json::Value;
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

#[ekbatan::model_event(Wallet)]
pub struct Measured {
    pub ratio: f64,
    pub peak: f32,
    pub low: f64,
    pub maybe: Option<f64>,
    pub missing: Option<f32>,
    pub plain: f64,
}

fn measured() -> Measured {
    Measured {
        ratio: f64::NAN,
        peak: f32::INFINITY,
        low: f64::NEG_INFINITY,
        maybe: Some(f64::NAN),
        missing: None,
        plain: 0.1,
    }
}

/// The event's numbers as Java writes them.
const MEASURED: &str =
    r#""ratio":"NaN","peak":"Infinity","low":"-Infinity","maybe":"NaN","missing":null,"plain":0.1"#;

#[action_params]
pub struct MeasureParams {
    pub wallet_id: ShardedId<Wallet>,
    pub threshold: f64,
}

/// Puts a `Measured` on a wallet.
struct MeasureAction {
    wallet_repository: Arc<WalletRepository>,
}

#[action]
impl MeasureAction {
    async fn perform(
        &self,
        plan: &mut ActionPlan,
        params: &MeasureParams,
    ) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        plan.update(wallet.copy().with_event(measured()).build()?)
    }
}

type Seen = Arc<Mutex<Vec<(&'static str, String, String)>>>;

/// What a handler was given: the numbers, by their Debug form (`NaN`, `inf`).
fn shown(event: &Measured) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        event.ratio, event.peak, event.low, event.maybe, event.missing, event.plain
    )
}

struct AsyncRecorder {
    seen: Seen,
}

impl AsyncEventHandler for AsyncRecorder {
    type Event = Measured;

    fn name(&self) -> String {
        "measured-async".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<Measured>) -> Result<(), Error> {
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
    type Event = Measured;

    fn name(&self) -> String {
        "measured-blocking".to_owned()
    }

    fn handle(&self, envelope: EventEnvelope<Measured>) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            "blocking",
            shown(&envelope.event),
            envelope.action_params,
        ));
        Ok(())
    }
}

async fn run(dialect: Dialect) {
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
                .with_action(MeasureAction {
                    wallet_repository: wallets.clone(),
                })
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
        .execute::<MeasureAction>(
            None,
            MeasureParams {
                wallet_id: *wallet.id(),
                threshold: f64::NEG_INFINITY,
            },
        )
        .await
        .unwrap();

    // The rows: Java's text.
    let payload = format!(
        r#"{{"modelId":"{}","modelName":"Wallet",{MEASURED}}}"#,
        wallet.id()
    );
    let params = format!(
        r#"{{"walletId":{},"threshold":"-Infinity"}}"#,
        ekbatan::json::to_string(wallet.id()).unwrap()
    );
    let mut db = registry.primary(MEXICO).unwrap();
    let rows = EventEntityRepository::find_all(&mut db).await.unwrap();
    let row = rows
        .iter()
        .find(|row| row.event_type.as_deref() == Some("Measured"))
        .unwrap();
    let stored = row.payload.clone().unwrap();
    if dialect == Dialect::Postgres {
        // jsonb: the same values, in its own layout.
        let as_value = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(as_value(&stored), as_value(&payload));
        assert_eq!(as_value(&row.action_params), as_value(&params));
        assert!(stored.contains(r#""ratio": "NaN""#), "{stored}");
        say("jsonb keeps the text, in its own layout");
    } else {
        assert_eq!(stored, payload);
        assert_eq!(row.action_params, params);
        say("the row keeps Java's text byte for byte");
    }

    // Each handler's copy, and what each handler is given.
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(AsyncRecorder { seen: seen.clone() })
            .with_handler(BlockingRecorder { seen: seen.clone() })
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
    let measured_copies: Vec<_> = copies
        .iter()
        .filter(|n| n.event_type == "Measured")
        .collect();
    assert_eq!(measured_copies.len(), 2);
    for copy in &measured_copies {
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
        assert_eq!(event, "NaN inf -inf Some(NaN) None 0.1", "{kind}");
        assert_eq!(event, &shown(&measured()), "{kind}");
        let typed: MeasureParams = serde_json::from_str(action_params).unwrap();
        assert_eq!(typed.threshold, f64::NEG_INFINITY, "{kind}");
    }
    say("the async and the blocking handler are given NaN and the infinities as written");
}
