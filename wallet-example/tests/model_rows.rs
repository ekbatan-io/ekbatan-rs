//! Models and their rows, as docs/learn/models-and-entities.md, consuming-events.md and
//! outbox.md say:
//!
//! - the builder: a missing field is refused by name, a version below 1 is refused, dates are
//!   cut to whole microseconds and `updated_date` follows `created_date` when not given, and a
//!   `validate` function runs when a method changes a value;
//! - an event derives serde with camelCase names;
//! - on real databases: an update does not move `updated_date`, a wallet read back carries no
//!   events, `validate` runs when a row is read back, the ready-made reads leave out `DELETED`
//!   rows while a query of your own does not, and an action with no event writes one row with
//!   `model_id`, `model_type`, `event_type` and `payload` all null.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use ekbatan::action::{ActionPlan, ActionRegistry, EventEntity, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, DbUuid, Dialect, Entity, Error, Id, Model, Persistable, ShardIdentifier, ShardedId,
    SystemClock, action, action_params,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{
    CreateNotificationAction, WalletCreateAction, WalletDepositMoneyAction,
    create_notification_action, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::{
    Notification, Wallet, WalletBuilder, WalletMoneyDepositedEvent, WalletState,
};
use wallet_example::repository::{NotificationRepository, WalletRepository};
use wallet_example::schema::{WalletsRecord, wallets};

use common::{GLOBAL, start};

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

#[test]
fn the_builder_checks_what_the_page_says() {
    let wallet = open(GLOBAL, Uuid::new_v4());

    // A missing field is refused by name.
    let no_balance = WalletBuilder::new()
        .id(ShardedId::generate(GLOBAL))
        .state(WalletState::Opened)
        .owner_id(Uuid::new_v4())
        .currency("EUR".to_owned())
        .created_date(SystemClock.instant())
        .with_initial_version()
        .build();
    assert!(
        matches!(&no_balance, Err(Error::Invalid(m)) if m == "balance cannot be null"),
        "{no_balance:?}"
    );

    // A version below 1, on a model and on an entity.
    assert!(matches!(
        wallet.copy().version(0).build(),
        Err(Error::Invalid(_))
    ));
    let note = Notification::create_notification(Uuid::new_v4(), "DEPOSIT", "alice", "hi")
        .build()
        .unwrap();
    assert!(matches!(
        note.copy().version(0).build(),
        Err(Error::Invalid(_))
    ));

    // Dates cut to whole microseconds; `updated_date` is `created_date` when not given.
    let precise = DateTime::<Utc>::from_timestamp(1_767_225_600, 123_456_789).unwrap();
    let fresh = WalletBuilder::new()
        .id(ShardedId::generate(GLOBAL))
        .state(WalletState::Opened)
        .owner_id(Uuid::new_v4())
        .currency("EUR".to_owned())
        .balance(Decimal::ONE)
        .created_date(precise)
        .with_initial_version()
        .build()
        .unwrap();
    assert_eq!(fresh.created_date().timestamp_subsec_nanos(), 123_456_000);
    assert_eq!(fresh.updated_date(), fresh.created_date());

    // `validate` runs when a method changes an entity, not only when one is made.
    let blank = note.copy().recipient(" ".to_owned()).build();
    assert!(
        matches!(&blank, Err(Error::Invalid(m)) if m == "recipient cannot be blank"),
        "{blank:?}"
    );

    // The deposit rule, in getting-started and your-first-action.
    for amount in [Decimal::NEGATIVE_ONE, Decimal::ZERO] {
        assert!(matches!(
            wallet.deposit(amount),
            Err(Error::Invalid(m)) if m == "Deposit amount must be positive"
        ));
    }
}

#[test]
fn an_event_is_serde_with_camel_case_names() {
    let event = WalletMoneyDepositedEvent {
        amount: Decimal::new(2550, 2),
        new_balance: Decimal::new(3550, 2),
    };
    let json = ekbatan::serde_json::to_string(&event.clone()).unwrap();
    assert!(json.contains("\"newBalance\""), "{json}");
    let back: WalletMoneyDepositedEvent = ekbatan::serde_json::from_str(&json).unwrap();
    assert_eq!(format!("{back:?}"), format!("{event:?}"));
}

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
struct NoParams {}

#[action_params]
struct WalletParams {
    wallet_id: ShardedId<Wallet>,
}

/// Deposits twice on the model, then stages the result once: two events, one row change.
struct DepositsTwice {
    wallets: Arc<WalletRepository>,
}

#[action]
impl DepositsTwice {
    async fn perform(&self, plan: &mut ActionPlan, params: &WalletParams) -> Result<Wallet, Error> {
        let wallet = self.wallets.get_by_id(&params.wallet_id).await?;
        plan.update(wallet.deposit(Decimal::ONE)?.deposit(Decimal::TWO)?)
    }
}

/// Stages nothing at all.
struct StagesNothing;

#[action]
impl StagesNothing {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        Ok(())
    }
}

async fn rows_of(registry: &AsyncDatabaseRegistry, action: &str) -> Vec<EventEntity> {
    let mut db = registry.primary(GLOBAL).unwrap();
    EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.action_name == action)
        .collect()
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let notifications = Arc::new(NotificationRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(WalletDepositMoneyAction {
                    wallet_repository: wallets.clone(),
                })
                .with_action(CreateNotificationAction)
                .with_action(StagesNothing)
                .with_action(DepositsTwice {
                    wallets: wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .with_repository(notifications.clone())
                .build(),
        )
        .build()
        .unwrap();

    // An update leaves `updated_date` where it was; a wallet read back carries no events.
    let created = executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::TEN,
            },
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    let deposited = executor
        .execute::<WalletDepositMoneyAction>(
            None,
            wallet_deposit_money_action::Params {
                wallet_id: *created.id(),
                amount: Decimal::ONE,
                recipient: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(deposited.events().len(), 1);
    let read = wallets.get_by_id(created.id()).await.unwrap();
    assert_eq!(read.version(), 2);
    assert_eq!(read.updated_date(), created.updated_date());
    assert!(read.events().is_empty());
    // `copy()` keeps the events already attached.
    let twice = read
        .deposit(Decimal::ONE)
        .unwrap()
        .deposit(Decimal::TWO)
        .unwrap();
    assert_eq!(twice.events().len(), 2);
    say("a deposit: version 2, updated_date not moved; read back with no events");

    // Two deposits on the model, staged once: one version further, two event rows, and every
    // row of the action has its action id and its event_date, the time the action finished.
    let twice = executor
        .execute::<DepositsTwice>(
            None,
            WalletParams {
                wallet_id: *created.id(),
            },
        )
        .await
        .unwrap();
    assert_eq!(twice.version(), 3);
    let rows = rows_of(&registry, "DepositsTwice").await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(
        |e| e.event_type.as_deref() == Some("WalletMoneyDepositedEvent")
            && e.action_id == rows[0].action_id
            && e.event_date == e.completion_date
    ));
    say("two deposits staged once: version 3, two event rows with one action id and event_date");

    // `validate` runs when a row is read back.
    let id = Uuid::new_v4();
    cluster
        .run_sql(
            GLOBAL,
            &format!(
                "INSERT INTO notifications VALUES ('{id}', 1, 'PENDING', '{}', 'DEPOSIT', ' ', 'm')",
                Uuid::new_v4()
            ),
        )
        .await;
    let read = notifications.get_by_id(&Id::of(id)).await;
    assert!(
        matches!(&read, Err(Error::Invalid(m)) if m == "recipient cannot be blank"),
        "{read:?}"
    );
    say("a row with a blank recipient: refused when read, recipient cannot be blank");

    // The ready-made reads leave out a DELETED row; a query of your own returns it.
    let owner = Uuid::new_v4();
    let gone = wallets.add(None, &open(GLOBAL, owner)).await.unwrap();
    let all_before = wallets.find_all().await.unwrap().len();
    let count_before = wallets.count().await.unwrap();
    wallets
        .update(
            None,
            &gone.copy().state(WalletState::Deleted).build().unwrap(),
        )
        .await
        .unwrap();
    let of_owner = || wallets::owner_id.eq(DbUuid(owner));
    assert!(wallets.find_by_id(gone.id()).await.unwrap().is_none());
    assert!(matches!(
        wallets.get_by_id(gone.id()).await,
        Err(Error::NotFound { .. })
    ));
    assert!(!wallets.exists_by_id(gone.id()).await.unwrap());
    assert!(
        wallets
            .find_all_by_ids(&[*gone.id()])
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(wallets.find_all().await.unwrap().len(), all_before - 1);
    assert_eq!(wallets.count().await.unwrap(), count_before - 1);
    assert_eq!(wallets.count_where(of_owner()).await.unwrap(), 0);
    assert!(wallets.find_all_where(of_owner()).await.unwrap().is_empty());
    assert!(!wallets.exists_where(of_owner()).await.unwrap());
    assert!(wallets.find_one_where(of_owner()).await.unwrap().is_none());
    let own: Vec<WalletsRecord> = wallets
        .readonly_dbs()
        .load(
            wallets::table
                .filter(wallets::owner_id.eq(DbUuid(owner)))
                .select(WalletsRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].state, "DELETED");
    say("DELETED: left out by every ready-made read, returned by a query of our own");

    // An action with no event: one row, its model and event columns null. Saving an entity is
    // such an action, and so is one that stages nothing.
    executor
        .execute::<CreateNotificationAction>(
            None,
            create_notification_action::Params {
                wallet_id: created.id().uuid(),
                kind: "DEPOSIT".to_owned(),
                recipient: "alice@example.com".to_owned(),
                message: "hello".to_owned(),
            },
        )
        .await
        .unwrap();
    executor
        .execute::<StagesNothing>(None, NoParams {})
        .await
        .unwrap();
    for action in ["CreateNotificationAction", "StagesNothing"] {
        let rows = rows_of(&registry, action).await;
        assert_eq!(rows.len(), 1, "{action}");
        let row = &rows[0];
        assert!(
            row.model_id.is_none()
                && row.model_type.is_none()
                && row.event_type.is_none()
                && row.payload.is_none(),
            "{action}: {row:?}"
        );
    }
    say("an entity saved, and nothing staged: one row each, model and event columns null");

    registry.close().await;
}

#[allow(dead_code)]
fn the_builders_have_the_pages_methods(wallet: &Wallet, note: &Notification) {
    let now = SystemClock.instant();
    let _ = WalletBuilder::new()
        .id(ShardedId::generate(GLOBAL))
        .state(WalletState::Opened)
        .version(2)
        .with_initial_version()
        .increase_version()
        .copy_base(wallet)
        .created_date(now)
        .updated_date(now)
        .with_event(wallet_example::model::WalletClosedEvent {})
        .events(Vec::new());
    let _ = wallet_example::model::NotificationBuilder::new()
        .id(Id::random())
        .state(wallet_example::model::NotificationState::Pending)
        .version(2)
        .with_initial_version()
        .increase_version()
        .copy_base(note);
}
