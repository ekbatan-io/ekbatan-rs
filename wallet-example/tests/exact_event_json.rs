//! The event log keeps an event's JSON as Ekbatan wrote it, on every database: a decimal keeps its
//! digits and its trailing zeros (`120.50`, where MySQL's `JSON` type gives back `120.5`), in the
//! event's row, in each handler's copy of the row, and in the event the handler is given. On
//! MySQL the event log's JSON columns are text with a `JSON_VALID` check, which still refuses text
//! that is not JSON, as PostgreSQL's `jsonb` and MariaDB's `JSON` do.

mod common;

use std::sync::{Arc, Mutex};

use ekbatan::action::{ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncEventHandler};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Dialect, Error, Persistable, SystemClock};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;
use wallet_example::action::{
    WalletCreateAction, WalletDepositMoneyAction, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::{Wallet, WalletCreatedEvent, WalletMoneyDepositedEvent};
use wallet_example::repository::WalletRepository;

use common::{MEXICO, Session, eventlog_table, start};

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

type Seen = Arc<Mutex<Vec<String>>>;

/// Writes down each new wallet's opening balance, as its handler was given it.
struct OpeningBalances {
    seen: Seen,
}

impl AsyncEventHandler for OpeningBalances {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "opening-balances".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let balance = envelope.event.initial_balance;
        self.seen
            .lock()
            .unwrap()
            .push(format!("opened with {balance}"));
        Ok(())
    }
}

/// Writes down each deposit and the balance after it, as its handler was given them.
struct Deposits {
    seen: Seen,
}

impl AsyncEventHandler for Deposits {
    type Event = WalletMoneyDepositedEvent;

    fn name(&self) -> String {
        "deposits".to_owned()
    }

    async fn handle(
        &self,
        envelope: EventEnvelope<WalletMoneyDepositedEvent>,
    ) -> Result<(), Error> {
        let event = envelope.event;
        self.seen.lock().unwrap().push(format!(
            "deposited {}, balance {}",
            event.amount, event.new_balance
        ));
        Ok(())
    }
}

async fn run(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    // Parsed JSON keeps a number's text here (serde_json's `arbitrary_precision`, which
    // rust_decimal turns on), so comparing parsed JSON compares the digits too.
    assert_eq!(
        serde_json::from_str::<Value>("120.50").unwrap().to_string(),
        "120.50"
    );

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
                .with_action(WalletDepositMoneyAction {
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

    let owner = Uuid::new_v4();
    let opened: Wallet = executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: Some("MX".to_owned()),
                owner_id: owner,
                currency: "MXN".to_owned(),
                initial_balance: Decimal::new(12050, 2),
            },
        )
        .await
        .unwrap();
    let deposited: Wallet = executor
        .execute::<WalletDepositMoneyAction>(
            None,
            wallet_deposit_money_action::Params {
                wallet_id: *opened.id(),
                amount: Decimal::new(1999, 2),
                recipient: None,
            },
        )
        .await
        .unwrap();

    // The JSON Ekbatan writes: its key order, no spaces, and each decimal's own digits. The
    // balance after the deposit has the places the wallet's table kept: 4 in its
    // `DECIMAL(19, 4)` (`140.4900`), 2 in SQLite's text (`140.49`).
    let balance = *deposited.balance();
    assert!(balance.scale() >= 2, "{balance}");
    let id = opened.id().to_string();
    let wrote_opened = format!(
        r#"{{"modelId":"{id}","modelName":"Wallet","ownerId":"{owner}","currency":"MXN","initialBalance":120.50}}"#
    );
    let wrote_deposit = format!(
        r#"{{"modelId":"{id}","modelName":"Wallet","amount":19.99,"newBalance":{balance}}}"#
    );

    let mut db = registry.primary(MEXICO).unwrap();
    let rows: Vec<_> = EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.model_id.as_deref() == Some(id.as_str()))
        .collect();
    let row = |event_type: &str| {
        rows.iter()
            .find(|row| row.event_type.as_deref() == Some(event_type))
            .unwrap_or_else(|| panic!("a {event_type} row"))
    };
    for (event_type, wrote) in [
        ("WalletCreatedEvent", &wrote_opened),
        ("WalletMoneyDepositedEvent", &wrote_deposit),
    ] {
        let kept = row(event_type).payload.as_deref().unwrap();
        if dialect == Dialect::Postgres {
            // jsonb keeps the digits, and orders the keys and spaces them its own way.
            assert_eq!(
                serde_json::from_str::<Value>(kept).unwrap(),
                serde_json::from_str::<Value>(wrote).unwrap(),
                "{event_type}: {kept}"
            );
        } else {
            assert_eq!(kept, wrote.as_str(), "{event_type}");
        }
    }
    let params: Value =
        serde_json::from_str(&row("WalletMoneyDepositedEvent").action_params).unwrap();
    assert_eq!(params["amount"].to_string(), "19.99", "{params}");
    say(&format!(
        "an event's row keeps its JSON as Ekbatan wrote it: 120.50, 19.99, {balance}"
    ));

    // Each handler's copy of the row is the row, byte for byte, and the handler is given the
    // decimals with their digits.
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(OpeningBalances { seen: seen.clone() })
            .with_handler(Deposits { seen: seen.clone() })
            .build()
            .unwrap()
    };
    assert!(
        EventFanoutJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    let copies: Vec<_> = EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|copy| copy.model_id.as_deref() == Some(id.as_str()))
        .collect();
    assert_eq!(copies.len(), 2, "{copies:?}");
    for copy in &copies {
        let original = row(&copy.event_type);
        assert_eq!(copy.payload, original.payload, "{}", copy.event_type);
        assert_eq!(
            copy.action_params, original.action_params,
            "{}",
            copy.event_type
        );
    }
    assert!(
        EventHandlingJob::new(registry.clone(), handlers())
            .drain_one_round()
            .await
            .unwrap()
    );
    let mut given = seen.lock().unwrap().clone();
    given.sort_unstable();
    assert_eq!(
        given,
        [
            format!("deposited 19.99, balance {balance}"),
            "opened with 120.50".to_owned()
        ]
    );
    say("each handler's copy is the row, byte for byte, and the handler is given 120.50");

    // Text that is not JSON is refused, on MySQL by the text column's check.
    if dialect == Dialect::Sqlite {
        say("SQLite's TEXT column has no check: Ekbatan writes only JSON there");
        return;
    }
    let shard = cluster.shard(MEXICO);
    let session = shard.server.session(&shard.database).await;
    let not_json = format!(
        "INSERT INTO {} (id, namespace, action_id, action_name, action_params, started_date, \
         completion_date, model_id, model_type, event_type, payload, event_date, delivered) \
         VALUES ('{}', 'io.example.wallet', '{}', 'Hand', '{{}}', '2026-12-21 10:00:00', \
         '2026-12-21 10:00:00', NULL, NULL, 'HandEvent', 'not json', '2026-12-21 10:00:00', \
         FALSE)",
        eventlog_table(dialect, "events"),
        Uuid::new_v4(),
        Uuid::new_v4()
    );
    let refused = match &session {
        Session::Postgres(client) => client.batch_execute(&not_json).await.err().map(|e| {
            e.as_db_error()
                .map_or_else(|| e.to_string(), |db| db.message().to_owned())
        }),
        Session::MySql(conn) => {
            use mysql_async::prelude::Queryable;
            conn.lock()
                .await
                .query_drop(&not_json)
                .await
                .err()
                .map(|e| e.to_string())
        }
        Session::Sqlite(_) => unreachable!("returned above"),
    };
    let refused = refused.expect("a payload that is not JSON is refused");
    say(&format!("a payload that is not JSON is refused: {refused}"));
}
