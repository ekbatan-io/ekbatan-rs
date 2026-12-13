//! What an action and its transactions log, line by line, as Java's: the words, the level, and
//! shards written as Java writes them (`ShardIdentifier(0, 0)`, `[shard=(0,0)]`).
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use diesel_async::RunQueryDsl;
use ekbatan::action::{
    ActionPlan, ActionRegistry, EmittedEvent, EventPersister, ExecutionConfiguration, RetryConfig,
    RetryOn, SingleTableJsonEventPersister,
};
use ekbatan::aio::{AsyncActionExecutor, AsyncTransaction};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, Dialect, Error, Instant, ShardIdentifier, SystemClock, action, action_params,
};
use futures_util::future::BoxFuture;
use rust_decimal::Decimal;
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

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

// -- the log -------------------------------------------------------------------------------------

/// (level, message) of each line `ekbatan` logged, DEBUG included.
static LINES: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("ekbatan")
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

/// The lines logged since the last call.
fn logged() -> Vec<(Level, String)> {
    std::mem::take(&mut *LINES.lock().unwrap())
}

fn has(lines: &[(Level, String)], level: Level, line: &str) -> bool {
    lines.iter().any(|(l, m)| *l == level && m == line)
}

/// Where the first line at `level` starting with `start` is, if any.
fn starting(lines: &[(Level, String)], level: Level, start: &str) -> Option<usize> {
    lines
        .iter()
        .position(|(l, m)| *l == level && m.starts_with(start))
}

// -- the actions ---------------------------------------------------------------------------------

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// An action that stages what `stage` returns.
macro_rules! staging_action {
    ($name:ident, |$plan:ident, $owner:ident| $stage:expr) => {
        struct $name;

        #[action]
        impl $name {
            async fn perform(
                &self,
                $plan: &mut ActionPlan,
                params: &OwnerParams,
            ) -> Result<(), Error> {
                let $owner = params.owner_id;
                $stage
            }
        }
    };
}

staging_action!(OpenOne, |plan, owner| {
    plan.add(open(GLOBAL, owner))?;
    Ok(())
});

staging_action!(OpenOnBoth, |plan, owner| {
    plan.add_all(vec![open(GLOBAL, owner), open(MEXICO, owner)])?;
    Ok(())
});

staging_action!(FailsOnMexico, |plan, owner| {
    plan.add_all(vec![open(GLOBAL, owner), open(MEXICO, owner)])?;
    Ok(())
});

// Shard 9/0 has no database here: routed to the default shard.
staging_action!(OpenOnUnknown, |plan, owner| {
    plan.add(open(ShardIdentifier::new(9, 0), owner))?;
    Ok(())
});

// A wallet that was never written, updated: no row at its version, so a stale record.
staging_action!(UpdatesAGhost, |plan, owner| {
    plan.update(open(GLOBAL, owner).deposit(Decimal::ONE)?)?;
    Ok(())
});

staging_action!(FailsInPerform, |_plan, _owner| {
    Err(Error::action(Flaky))
});

staging_action!(KillsItsConnection, |plan, owner| {
    plan.add(open(GLOBAL, owner))?;
    Ok(())
});

staging_action!(FailsAtCommit, |plan, owner| {
    plan.add(open(GLOBAL, owner))?;
    Ok(())
});

#[derive(Debug)]
struct Flaky;

impl std::fmt::Display for Flaky {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("flaky")
    }
}

impl std::error::Error for Flaky {}

/// Java's event log, except for three actions: `FailsOnMexico` is refused on MEXICO,
/// `KillsItsConnection` has the database close its own connection (on SQLite, ends the
/// transaction under the framework's feet), so the rollback fails too, and
/// `FailsAtCommit` leaves a deferred unique constraint broken, so the `COMMIT` fails (PostgreSQL).
struct Meddling {
    dialect: Dialect,
    events: SingleTableJsonEventPersister,
}

impl EventPersister for Meddling {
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
        if action_name == "FailsOnMexico" && shard == MEXICO {
            return Box::pin(async { Err(Error::Invalid("the event log refused".to_owned())) });
        }
        if action_name == "KillsItsConnection" && self.dialect == Dialect::Sqlite {
            // SQLite has no server to close the connection: the transaction is ended under the
            // framework's feet instead, so its rollback fails the same way.
            return Box::pin(async move {
                diesel::sql_query("ROLLBACK")
                    .execute(tx.connection())
                    .await?;
                diesel::sql_query("SELECT * FROM the_transaction_is_gone")
                    .execute(tx.connection())
                    .await?;
                Err(Error::Unexpected(
                    "the statement outlived its missing table".to_owned(),
                ))
            });
        }
        if action_name == "KillsItsConnection" {
            let kill = match self.dialect {
                Dialect::Postgres => "SELECT pg_terminate_backend(pg_backend_pid())",
                _ => "KILL CONNECTION_ID()",
            };
            return Box::pin(async move {
                diesel::sql_query(kill).execute(tx.connection()).await?;
                Err(Error::Unexpected(
                    "the connection outlived its own kill".to_owned(),
                ))
            });
        }
        if action_name == "FailsAtCommit" {
            return Box::pin(async move {
                for sql in [
                    "CREATE TEMP TABLE deferred_check \
                     (id INT UNIQUE DEFERRABLE INITIALLY DEFERRED) ON COMMIT DROP",
                    "INSERT INTO deferred_check VALUES (1), (1)",
                ] {
                    diesel::sql_query(sql).execute(tx.connection()).await?;
                }
                self.events
                    .persist_action_events(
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
                    .await
            });
        }
        self.events.persist_action_events(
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

/// The three databases' runs share the log, so they take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn run(dialect: Dialect) {
    capture_logs();
    let _turn = ONE_AT_A_TIME.lock().await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("logs")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(OpenOne)
                .with_action(OpenOnBoth)
                .with_action(FailsOnMexico)
                .with_action(OpenOnUnknown)
                .with_action(UpdatesAGhost)
                .with_action(FailsInPerform)
                .with_action(KillsItsConnection)
                .with_action(FailsAtCommit)
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets)
                .build(),
        )
        .event_persister(Arc::new(Meddling {
            dialect,
            events: SingleTableJsonEventPersister::default(),
        }))
        .build()
        .unwrap();
    let owner = || OwnerParams {
        owner_id: Uuid::new_v4(),
    };
    logged();

    // A plain action: its shards, then its transaction, at DEBUG.
    executor.execute::<OpenOne>(None, owner()).await.unwrap();
    let lines = logged();
    for (level, line) in [
        (Level::INFO, "Executing OpenOne [principal=]"),
        (
            Level::DEBUG,
            "Resolved 1 entity types across 1 shards [shards=[ShardIdentifier(0, 0)]]",
        ),
        (Level::DEBUG, "Transaction started [shard=(0,0)]"),
        (Level::DEBUG, "Persisting 1 additions, 0 updates"),
        (Level::DEBUG, "Transaction committed [shard=(0,0)]"),
    ] {
        assert!(has(&lines, level, line), "{line}: {lines:#?}");
    }
    say("a plain action: shards and transaction at DEBUG, in Java's words");

    // A stale record, retried once: each attempt's rollback names the kind, then the retry and
    // the failure.
    let once = ExecutionConfiguration::builder().with_retry(
        RetryOn::stale_record(),
        RetryConfig::new(1, Duration::from_millis(1)),
    );
    let stale = executor
        .execute_with::<UpdatesAGhost>(None, owner(), &once)
        .await;
    assert!(matches!(stale, Err(Error::StaleRecord { .. })), "{stale:?}");
    let lines = logged();
    let rolled_back = lines
        .iter()
        .filter(|(l, m)| {
            *l == Level::WARN && m == "Transaction rolled back [shard=(0,0)]: StaleRecord"
        })
        .count();
    assert_eq!(rolled_back, 2, "{lines:#?}");
    assert!(
        starting(
            &lines,
            Level::WARN,
            "Retrying UpdatesAGhost (retry 1/1) due to StaleRecord: wallets "
        )
        .is_some(),
        "{lines:#?}"
    );
    assert!(
        starting(
            &lines,
            Level::ERROR,
            "UpdatesAGhost failed: StaleRecord: wallets "
        )
        .is_some(),
        "{lines:#?}"
    );
    say("a stale record: rollbacks name StaleRecord; retry and failure lines name it too");

    // An app error, retried by type: the type's simple name, as Java's simple class name.
    let flaky = ExecutionConfiguration::builder().with_retry(
        RetryOn::error::<Flaky>(),
        RetryConfig::new(1, Duration::from_millis(1)),
    );
    let failed = executor
        .execute_with::<FailsInPerform>(None, owner(), &flaky)
        .await;
    assert!(failed.is_err());
    let lines = logged();
    for (level, line) in [
        (
            Level::WARN,
            "Retrying FailsInPerform (retry 1/1) due to Flaky: flaky",
        ),
        (Level::ERROR, "FailsInPerform failed: Action: flaky"),
    ] {
        assert!(has(&lines, level, line), "{line}: {lines:#?}");
    }
    say("an app error: retried as Flaky, failed as Action");

    // Two shards without allow_cross_shard: refused, both shards named.
    let refused = executor.execute::<OpenOnBoth>(None, owner()).await;
    assert!(
        matches!(refused, Err(Error::CrossShard { .. })),
        "{refused:?}"
    );
    let lines = logged();
    for (level, line) in [
        (
            Level::DEBUG,
            "Resolved 1 entity types across 2 shards [shards=[ShardIdentifier(0, 0), ShardIdentifier(1, 0)]]",
        ),
        (
            Level::ERROR,
            "OpenOnBoth rejected: spans 2 shards [ShardIdentifier(0, 0), ShardIdentifier(1, 0)] but cross-shard is disabled",
        ),
        (
            Level::ERROR,
            "OpenOnBoth failed: CrossShard: one call can't write to shard 0/0 and shard 1/0",
        ),
    ] {
        assert!(has(&lines, level, line), "{line}: {lines:#?}");
    }
    say("two shards refused: Java's lines, shards as ShardIdentifier(g, m)");

    // Allowed, and the second shard fails: the alarm, with the error's kind.
    let allow = ExecutionConfiguration::builder().allow_cross_shard(true);
    let partial = executor
        .execute_with::<FailsOnMexico>(None, owner(), &allow)
        .await;
    assert!(matches!(partial, Err(Error::Invalid(_))), "{partial:?}");
    let lines = logged();
    for (level, line) in [
        (
            Level::WARN,
            "FailsOnMexico spans 2 shards: [ShardIdentifier(0, 0), ShardIdentifier(1, 0)] [allowCrossShard=true]",
        ),
        (Level::DEBUG, "Transaction committed [shard=(0,0)]"),
        (
            Level::WARN,
            "Transaction rolled back [shard=(1,0)]: Invalid",
        ),
        (
            Level::ERROR,
            "CRITICAL: Cross-shard action FailsOnMexico PARTIALLY COMMITTED! Committed shards: \
             [ShardIdentifier(0, 0)], Failed shard: ShardIdentifier(1, 0). Error: Invalid: the \
             event log refused. Data on committed shards remains persisted and will NOT roll back \
             automatically.",
        ),
    ] {
        assert!(has(&lines, level, line), "{line}: {lines:#?}");
    }
    say("a partial commit: the alarm in Java's words, with the error's kind");

    // A shard with no database: routed to the default, with Java's warning.
    executor
        .execute::<OpenOnUnknown>(None, owner())
        .await
        .unwrap();
    let lines = logged();
    let warning = "Shard ShardIdentifier(9, 0) is not registered, routing to default \
                   ShardIdentifier(0, 0) [registered=[ShardIdentifier(0, 0), ShardIdentifier(1, 0)]]";
    assert!(has(&lines, Level::WARN, warning), "{lines:#?}");
    say("an unknown shard: routed to the default, with Java's warning");

    // The database closes the connection mid-transaction: the rollback fails too, and the
    // connection is thrown away; the next action gets a working one.
    let killed = executor
        .execute_with::<KillsItsConnection>(
            None,
            owner(),
            &ExecutionConfiguration::builder().no_retry(),
        )
        .await;
    assert!(matches!(killed, Err(Error::Database(_))), "{killed:?}");
    let lines = logged();
    let rolled_back = starting(
        &lines,
        Level::WARN,
        "Transaction rolled back [shard=(0,0)]: Database",
    )
    .unwrap_or_else(|| panic!("{lines:#?}"));
    let evicting = starting(
        &lines,
        Level::WARN,
        "Evicting connection from pool - rollback failed leaving it in unknown state [shard=(0,0)]: ",
    )
    .unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(rolled_back < evicting, "{lines:#?}");
    for _ in 0..3 {
        executor.execute::<OpenOne>(None, owner()).await.unwrap();
    }
    logged();
    say("a connection killed mid-transaction: the failed rollback is logged; later actions work");

    // A COMMIT that fails (PostgreSQL checks a deferred constraint there): rolled back, named by
    // its kind; the connection is fine, so nothing is evicted.
    if dialect == Dialect::Postgres {
        let refused = executor
            .execute_with::<FailsAtCommit>(
                None,
                owner(),
                &ExecutionConfiguration::builder().no_retry(),
            )
            .await;
        assert!(matches!(refused, Err(Error::Database(_))), "{refused:?}");
        let lines = logged();
        assert!(
            has(
                &lines,
                Level::WARN,
                "Transaction rolled back [shard=(0,0)]: Database"
            ),
            "{lines:#?}"
        );
        assert!(
            starting(
                &lines,
                Level::ERROR,
                "FailsAtCommit failed: Database: database error: "
            )
            .is_some(),
            "{lines:#?}"
        );
        assert!(
            starting(&lines, Level::WARN, "Evicting connection").is_none(),
            "{lines:#?}"
        );
        assert!(
            !has(&lines, Level::DEBUG, "Transaction committed [shard=(0,0)]"),
            "{lines:#?}"
        );
        executor.execute::<OpenOne>(None, owner()).await.unwrap();
        logged();
        say("a failed COMMIT: rolled back, named Database, connection kept");
    }

    // The transaction manager's own transactions, async and blocking.
    let manager = registry.transaction_manager(GLOBAL).unwrap();
    let refused = manager
        .in_transaction(async |_| Err::<(), _>(Error::Invalid("no".to_owned())))
        .await;
    assert!(refused.is_err());
    let blocking = registry.blocking();
    let refused = tokio::task::spawn_blocking(move || {
        blocking
            .transaction_manager(GLOBAL)
            .unwrap()
            .in_transaction(|_| Err::<(), _>(Error::Invalid("no".to_owned())))
    })
    .await
    .unwrap();
    assert!(refused.is_err());
    let lines = logged();
    let rolled_back = lines
        .iter()
        .filter(|(l, m)| *l == Level::WARN && m == "Transaction rolled back [shard=(0,0)]: Invalid")
        .count();
    assert_eq!(rolled_back, 2, "{lines:#?}");
    manager.begin().await.unwrap().rollback().await.unwrap();
    let lines = logged();
    assert!(
        has(&lines, Level::DEBUG, "Transaction started [shard=(0,0)]")
            && has(
                &lines,
                Level::DEBUG,
                "Transaction rolled back [shard=(0,0)]"
            ),
        "{lines:#?}"
    );
    say("in_transaction, async and blocking: the same warning; a rollback on purpose is DEBUG");
}
