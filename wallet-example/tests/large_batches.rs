//! Batches with more values than one statement can carry (65535 on PostgreSQL, MySQL and
//! MariaDB, 32766 on SQLite): Java's jOOQ writes them as one statement with the values inlined;
//! here they go in several statements, one after another, and no transaction is opened for them:
//! inside the caller's transaction (an action's always) they are all or nothing with it, and
//! outside one each commits as it runs. A wallet row has 8 columns, so 8191 wallets fill one
//! statement (4095 on SQLite); an event row has 13 (5041 per statement, 2520 on SQLite), a
//! notification row 19 (3449, 1724 on SQLite).

mod common;

use std::sync::Arc;

use diesel::{ExpressionMethods, QueryableByName};
use diesel_async::RunQueryDsl;
use ekbatan::action::{ActionPlan, ActionRegistry, ExecutionConfiguration};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler, AsyncRepository,
};
use ekbatan::local_event_handler::{EventEnvelope, EventFanoutJob, EventHandlerRegistry};
use ekbatan::repository::{RepositoryRegistry, rows_per_statement};
use ekbatan::{Clock, Dialect, Error, Persistable, SystemClock, action, action_params};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Wallet, WalletCreatedEvent};
use wallet_example::repository::WalletRepository;
use wallet_example::schema::wallets;

use common::{GLOBAL, eventlog_table, start};

/// More wallets than one statement can carry: two statements of wallet rows, two of event rows.
const MANY: usize = 9000;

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

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

/// Opens `MANY` wallets for one owner, each with its created event.
struct OpenMany;

#[action]
impl OpenMany {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        plan.add_all((0..MANY).map(|_| open(params.owner_id)).collect())?;
        Ok(())
    }
}

/// Deposits 1 into each of the owner's wallets, in one plan. If `bump` names one, someone else
/// saves that wallet first, so its update goes stale.
struct DepositIntoAll {
    wallets: Arc<WalletRepository>,
    registry: AsyncDatabaseRegistry,
}

#[action_params]
struct DepositParams {
    owner_id: Uuid,
    bump: Option<Uuid>,
}

#[action]
impl DepositIntoAll {
    async fn perform(&self, plan: &mut ActionPlan, params: &DepositParams) -> Result<(), Error> {
        let owner = params.owner_id;
        let wallets = self
            .wallets
            .find_all_where(wallets::owner_id.eq(ekbatan::DbUuid(owner)))
            .await?;
        if let Some(bumped) = params.bump {
            let sql = format!("UPDATE wallets SET version = version + 1 WHERE id = '{bumped}'");
            self.registry
                .primary(GLOBAL)?
                .execute(diesel::sql_query(sql))
                .await?;
        }
        let deposited: Vec<Wallet> = wallets
            .iter()
            .map(|wallet| wallet.deposit(Decimal::ONE))
            .collect::<Result<_, _>>()?;
        plan.update_all(deposited)?;
        Ok(())
    }
}

fn open(owner: Uuid) -> Wallet {
    Wallet::create_wallet(GLOBAL, owner, "EUR", Decimal::TEN, SystemClock.instant())
        .build()
        .unwrap()
}

/// Notes each wallet it is told about; the fan-out writes one notification per event for it.
struct Noter;

impl AsyncEventHandler for Noter {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "noter".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        Ok(())
    }
}

async fn count(registry: &AsyncDatabaseRegistry, sql: String) -> i64 {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        n: i64,
    }
    let mut connection = registry
        .transaction_manager(GLOBAL)
        .unwrap()
        .primary_connection_provider()
        .acquire()
        .await
        .unwrap();
    diesel::sql_query(sql)
        .get_result::<Count>(connection.connection())
        .await
        .unwrap()
        .n
}

async fn run(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    assert!(MANY > rows_per_statement(dialect, 8) && MANY > rows_per_statement(dialect, 13));
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("large")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(OpenMany)
                .with_action(DepositIntoAll {
                    wallets: wallets.clone(),
                    registry: registry.clone(),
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
    let owned =
        |owner: Uuid| format!("SELECT count(*) AS n FROM wallets WHERE owner_id = '{owner}'");

    // An action adding more rows than one statement carries writes them all, and every event.
    let owner = Uuid::new_v4();
    executor
        .execute::<OpenMany>(None, OwnerParams { owner_id: owner })
        .await
        .unwrap();
    assert_eq!(count(&registry, owned(owner)).await, MANY as i64);
    let events = format!(
        "SELECT count(*) AS n FROM {} WHERE namespace = 'large'",
        eventlog_table(dialect, "events")
    );
    assert_eq!(count(&registry, events.clone()).await, MANY as i64);
    say("an action adding 9000 wallets wrote them all, and their 9000 events");

    // So does one updating them all: every wallet at version 2, 10 + 1 each.
    executor
        .execute::<DepositIntoAll>(
            None,
            DepositParams {
                owner_id: owner,
                bump: None,
            },
        )
        .await
        .unwrap();
    let deposited = format!(
        "SELECT count(*) AS n FROM wallets WHERE owner_id = '{owner}' AND version = 2 \
         AND balance = 11"
    );
    assert_eq!(count(&registry, deposited).await, MANY as i64);
    assert_eq!(count(&registry, events.clone()).await, 2 * MANY as i64);
    say("an action updating 9000 wallets updated them all");

    // One stale wallet: the action's transaction undoes the whole update, both statements.
    let one = wallets
        .find_all_where(wallets::owner_id.eq(ekbatan::DbUuid(owner)))
        .await
        .unwrap()[0]
        .id()
        .uuid();
    let failed = executor
        .execute_with::<DepositIntoAll>(
            None,
            DepositParams {
                owner_id: owner,
                bump: Some(one),
            },
            &ExecutionConfiguration::builder().no_retry(),
        )
        .await;
    assert!(
        matches!(failed, Err(Error::StaleRecords { .. })),
        "{failed:?}"
    );
    let untouched =
        format!("SELECT count(*) AS n FROM wallets WHERE owner_id = '{owner}' AND balance = 11");
    assert_eq!(count(&registry, untouched).await, MANY as i64);
    assert_eq!(count(&registry, events.clone()).await, 2 * MANY as i64);
    say("one stale wallet undid the whole update, both statements");

    // Outside any transaction none is opened for the pieces: each statement commits as it runs,
    // so a batch whose last statement fails keeps exactly the rows of the statements before it
    // (one statement's on the three servers, two on SQLite).
    let owner = Uuid::new_v4();
    let mut batch: Vec<Wallet> = (0..MANY).map(|_| open(owner)).collect();
    batch[MANY - 1] = batch[0].clone();
    let failed = wallets.add_all_no_result(None, &batch).await;
    assert!(matches!(failed, Err(Error::Database(_))), "{failed:?}");
    let per_statement = rows_per_statement(dialect, 8);
    assert_eq!(
        count(&registry, owned(owner)).await,
        ((MANY - 1) / per_statement * per_statement) as i64
    );
    say("outside a transaction, a batch insert failing in its last statement kept the others");

    // Inside the caller's transaction the pieces join it, and its rollback undoes all of them.
    let owner = Uuid::new_v4();
    let mut batch: Vec<Wallet> = (0..MANY).map(|_| open(owner)).collect();
    batch[MANY - 1] = batch[0].clone();
    let failed = registry
        .transaction_manager(GLOBAL)
        .unwrap()
        .in_transaction(async |tx| wallets.add_all_no_result(Some(tx), &batch).await)
        .await;
    assert!(matches!(failed, Err(Error::Database(_))), "{failed:?}");
    assert_eq!(count(&registry, owned(owner)).await, 0);
    say("inside a transaction, the same failure left nothing behind");

    // The fan-out writes more notifications than one statement carries in one round.
    let fanout = EventFanoutJob::new(
        registry.clone(),
        EventHandlerRegistry::builder()
            .with_handler(Noter)
            .build()
            .unwrap(),
    )
    .batch_size(2 * MANY as u64);
    assert!(fanout.drain_one_round().await.unwrap());
    let notified = format!(
        "SELECT count(*) AS n FROM {}",
        eventlog_table(dialect, "event_notifications")
    );
    assert_eq!(count(&registry, notified.to_owned()).await, MANY as i64);
    say("one fan-out round wrote 9000 notifications");
}
