//! An event written by hand, without `#[model_event]`: written to the event log under its
//! struct's name, and given to the handler that subscribes to it, on every database. An event
//! that writes a name of its own doesn't compile (the doc tests on `AnyModelEvent` and
//! `EventTypeInfo`).

mod common;

use std::sync::{Arc, Mutex};

use ekbatan::action::{ActionPlan, ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncEventHandler, AsyncRepository};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    AnyModelEvent, Dialect, Error, Model, ModelEvent, Persistable, ShardedId, SystemClock, action,
    action_params, event_type_name,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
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

/// What `#[model_event(Wallet)]` would write, written by hand: serde's derives with Java's
/// camelCase keys, the JSON, and the model it belongs to. No name: that comes from the type.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletNoteAddedEvent {
    pub note_text: String,
}

impl AnyModelEvent for WalletNoteAddedEvent {
    fn to_json(&self) -> Result<String, Error> {
        ekbatan::json::to_string(self)
    }
}

impl ModelEvent<Wallet> for WalletNoteAddedEvent {}

#[action_params]
pub struct NoteParams {
    pub wallet_id: ShardedId<Wallet>,
    pub note_text: String,
}

/// Puts a note on a wallet: the wallet as it was, with the event written by hand.
struct WalletAddNoteAction {
    wallet_repository: Arc<WalletRepository>,
}

#[action]
impl WalletAddNoteAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &NoteParams) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let noted = wallet
            .copy()
            .with_event(WalletNoteAddedEvent {
                note_text: params.note_text.clone(),
            })
            .build()?;
        plan.update(noted)
    }
}

type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Records each note it is given, with the id of the wallet it is on.
struct NoteRecorder {
    seen: Seen,
}

impl AsyncEventHandler for NoteRecorder {
    type Event = WalletNoteAddedEvent;

    fn name(&self) -> String {
        "note-recorder".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletNoteAddedEvent>) -> Result<(), Error> {
        self.seen
            .lock()
            .unwrap()
            .push((envelope.event.note_text, envelope.model_id));
        Ok(())
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(WalletAddNoteAction {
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
        .execute::<WalletAddNoteAction>(
            None,
            NoteParams {
                wallet_id: *wallet.id(),
                note_text: "for the rent".to_owned(),
            },
        )
        .await
        .unwrap();

    // Written under its struct's name, the one its handler subscribes by, with Java's key.
    let mut db = registry.primary(MEXICO).unwrap();
    let rows: Vec<_> = EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.model_id.as_deref() == Some(&*wallet.id().to_string()))
        .collect();
    // In no particular order: the rows come back as each database keeps them.
    let mut types: Vec<_> = rows
        .iter()
        .filter_map(|row| row.event_type.as_deref())
        .collect();
    types.sort_unstable();
    assert_eq!(types, ["WalletCreatedEvent", "WalletNoteAddedEvent"]);
    assert_eq!(
        event_type_name::<WalletNoteAddedEvent>(),
        "WalletNoteAddedEvent"
    );
    let note = rows
        .iter()
        .find(|row| row.event_type.as_deref() == Some("WalletNoteAddedEvent"))
        .unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(note.payload.as_deref().unwrap()).unwrap();
    assert_eq!(payload["noteText"], "for the rent", "{payload}");
    say("an event written by hand is written under its struct's name, with Java's key");

    // Fanned out to its handler, and given to it, typed.
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(NoteRecorder { seen: seen.clone() })
            .build()
            .unwrap()
    };
    assert!(
        EventFanoutJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    assert!(
        EventHandlingJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [("for the rent".to_owned(), Some(wallet.id().to_string()))]
    );
    say("its handler, which subscribes by the type, is given it");
}
