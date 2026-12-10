//! A cross-shard call that stops after its first shard committed, without returning an error: it
//! panics, or the caller drops it (a timeout, a client gone). The committed shard keeps its rows,
//! and Java's CRITICAL "PARTIALLY COMMITTED" line is logged, as for an error.
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber, to see what
//! the executor logs.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use diesel::QueryableByName;
use diesel_async::RunQueryDsl;
use ekbatan::action::{
    ActionPlan, ActionRegistry, EmittedEvent, EventPersister, ExecutionConfiguration,
    SingleTableJsonEventPersister,
};
use ekbatan::aio::{AsyncAction, AsyncActionExecutor, AsyncDatabaseRegistry, AsyncTransaction};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, Dialect, Error, Instant, ShardIdentifier, SystemClock};
use futures_util::future::BoxFuture;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, MEXICO, start};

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

// -- the log -------------------------------------------------------------------------------------

/// (level, message) of each line the executor logged.
static LINES: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("ekbatan::action")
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
        LINES
            .lock()
            .unwrap()
            .push((*event.metadata().level(), message.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn capture_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
}

/// The CRITICAL lines logged for the owner's action.
fn alarms(action: &str) -> Vec<(Level, String)> {
    LINES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, line)| line.starts_with(&format!("CRITICAL: Cross-shard action {action} ")))
        .cloned()
        .collect()
}

// -- the action and the event log that stops on MEXICO --------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerParams {
    owner_id: Uuid,
}

/// A wallet on GLOBAL, then one on MEXICO: GLOBAL's transaction commits first.
macro_rules! open_on_both_shards {
    ($name:ident) => {
        struct $name;

        impl AsyncAction for $name {
            type Params = OwnerParams;
            type Result = ();

            async fn perform(
                &self,
                plan: &mut ActionPlan,
                _: Option<&str>,
                params: &OwnerParams,
            ) -> Result<(), Error> {
                plan.add_all(vec![
                    open(GLOBAL, params.owner_id),
                    open(MEXICO, params.owner_id),
                ])?;
                Ok(())
            }
        }
    };
}

open_on_both_shards!(PanicsOnMexico);
open_on_both_shards!(HangsOnMexico);

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// Java's event log, except on MEXICO, where it panics (for `PanicsOnMexico`) or never finishes
/// (for `HangsOnMexico`).
struct StopsOnMexico(SingleTableJsonEventPersister);

impl EventPersister for StopsOnMexico {
    fn persist_action_events<'a>(
        &'a self,
        tx: &'a mut AsyncTransaction,
        namespace: &'a str,
        action_name: &'a str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &'a str,
        model_events: &'a [EmittedEvent<'a>],
        shard: ShardIdentifier,
        action_event_id: Uuid,
    ) -> BoxFuture<'a, Result<(), Error>> {
        if shard == MEXICO {
            return match action_name {
                "PanicsOnMexico" => Box::pin(async { panic!("the event log broke") }),
                _ => Box::pin(std::future::pending()),
            };
        }
        self.0.persist_action_events(
            tx,
            namespace,
            action_name,
            started_date,
            completion_date,
            action_params,
            model_events,
            shard,
            action_event_id,
        )
    }
}

async fn wallets_of(registry: &AsyncDatabaseRegistry, shard: ShardIdentifier, owner: Uuid) -> i64 {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        n: i64,
    }
    let mut connection = registry
        .transaction_manager(shard)
        .unwrap()
        .primary_connection_provider()
        .acquire()
        .await
        .unwrap();
    diesel::sql_query(format!(
        "SELECT count(*) AS n FROM wallets WHERE owner_id = '{owner}'"
    ))
    .get_result::<Count>(connection.connection())
    .await
    .unwrap()
    .n
}

/// The three databases' runs share the log, so they take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn run(dialect: Dialect) {
    capture_logs();
    let _turn = ONE_AT_A_TIME.lock().await;
    LINES.lock().unwrap().clear();
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = Arc::new(
        AsyncActionExecutor::builder()
            .namespace("partial")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(PanicsOnMexico)
                    .with_action(HangsOnMexico)
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets)
                    .build(),
            )
            .event_persister(Arc::new(StopsOnMexico(
                SingleTableJsonEventPersister::default(),
            )))
            .build()
            .unwrap(),
    );
    let allow = ExecutionConfiguration::builder().allow_cross_shard(true);

    // A panic on MEXICO, after GLOBAL committed.
    let owner = Uuid::new_v4();
    let (run, allowed) = (executor.clone(), allow.clone());
    let panicked = tokio::spawn(async move {
        run.execute_with::<PanicsOnMexico>(None, OwnerParams { owner_id: owner }, &allowed)
            .await
    })
    .await;
    assert!(panicked.unwrap_err().is_panic());
    assert_eq!(wallets_of(&registry, GLOBAL, owner).await, 1);
    assert_eq!(wallets_of(&registry, MEXICO, owner).await, 0);
    let raised = alarms("PanicsOnMexico");
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert_eq!(raised[0].0, Level::ERROR);
    assert!(
        raised[0]
            .1
            .contains("Error: Panic: the call panicked before this shard committed."),
        "{}",
        raised[0].1
    );
    say("a panic on the second shard: the first shard's wallet stays, and the alarm is raised");

    // The call dropped (a timeout) while MEXICO's transaction was open, after GLOBAL committed.
    let owner = Uuid::new_v4();
    let timed_out = tokio::time::timeout(
        Duration::from_secs(1),
        executor.execute_with::<HangsOnMexico>(None, OwnerParams { owner_id: owner }, &allow),
    )
    .await;
    assert!(timed_out.is_err());
    assert_eq!(wallets_of(&registry, GLOBAL, owner).await, 1);
    assert_eq!(wallets_of(&registry, MEXICO, owner).await, 0);
    let raised = alarms("HangsOnMexico");
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert!(
        raised[0]
            .1
            .contains("Error: Cancelled: the call was dropped before this shard committed."),
        "{}",
        raised[0].1
    );
    say(
        "the call dropped on the second shard: the first shard's wallet stays, and the alarm is raised",
    );
}
