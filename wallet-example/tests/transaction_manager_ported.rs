//! Java's `TransactionManagerTest`, ported. Each case keeps Java's name.
//!
//! Java mocks the pool and the JDBC connection, and verifies whether the connection went back to
//! the pool (`release`) or was closed (`evict`). Here each case runs on PostgreSQL, MySQL, MariaDB
//! and SQLite, with a transaction manager of its own over a pool of one connection: a connection
//! given back leaves the pool with one open, idle connection (on a server, the same session), and
//! one thrown away leaves it empty. The failures are real: the database closes the connection (on
//! SQLite, which has no server, the transaction is ended under the framework's feet, as
//! `logs.rs` does), and a COMMIT fails on a deferred constraint in a temporary table (PostgreSQL
//! and SQLite; MySQL and MariaDB have no deferred constraints). Java's `Error` (as opposed to an
//! `Exception`) thrown by the block is a panic here; the panics the cases raise on purpose are
//! printed as they happen.
//!
//! Rust has no auto-commit switch to reset (it sends BEGIN, COMMIT and ROLLBACK), so the
//! auto-commit cases check what the reset protects: the connection goes back with no transaction
//! open, and nothing of a failed transaction is committed. Left out: Java's
//! `evicts_connection_when_autocommit_reset_throws_sqlexception` (no reset to fail) and the two
//! `currentTransactionDbContext` cases (no ambient transaction: the block is handed it).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use diesel::QueryableByName;
use diesel::sql_types::BigInt;
use diesel_async::RunQueryDsl;
use ekbatan::aio::{
    AsyncDatabaseRegistry, AsyncRepository, AsyncTransaction, AsyncTransactionManager,
};
use ekbatan::{Clock, ConnectionProvider, Dialect, Error, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, start};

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

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let t = Test {
        dialect,
        cluster: &cluster,
        wallets: Arc::new(WalletRepository::new(registry.clone())),
    };
    let say = |case: &str| println!("[{dialect:?}] {case}");

    t.releases_connection_when_block_succeeds_and_commit_succeeds()
        .await;
    say("releases_connection_when_block_succeeds_and_commit_succeeds");
    t.releases_connection_when_block_throws_but_rollback_succeeds()
        .await;
    say("releases_connection_when_block_throws_but_rollback_succeeds");
    t.evicts_connection_when_rollback_itself_throws_sqlexception()
        .await;
    say("evicts_connection_when_rollback_itself_throws_sqlexception");
    t.evicts_connection_when_commit_fails_and_rollback_also_fails()
        .await;
    say("evicts_connection_when_commit_fails_and_rollback_also_fails");
    // MySQL and MariaDB have no deferred constraints to fail a COMMIT on a live connection.
    if matches!(dialect, Dialect::Postgres | Dialect::Sqlite) {
        t.releases_connection_when_commit_fails_but_rollback_succeeds()
            .await;
        say("releases_connection_when_commit_fails_but_rollback_succeeds");
    }
    t.does_not_restore_autocommit_when_rollback_fails().await;
    say("does_not_restore_autocommit_when_rollback_fails");
    t.restores_autocommit_after_a_successful_rollback().await;
    say("restores_autocommit_after_a_successful_rollback");
    if matches!(dialect, Dialect::Postgres | Dialect::Sqlite) {
        t.does_not_restore_autocommit_between_a_failed_commit_and_its_rollback()
            .await;
        say("does_not_restore_autocommit_between_a_failed_commit_and_its_rollback");
    }
    t.rolls_back_when_the_block_throws_an_error().await;
    say("rolls_back_when_the_block_throws_an_error");
    t.restores_autocommit_when_the_block_throws_an_error().await;
    say("restores_autocommit_when_the_block_throws_an_error");
    t.evicts_when_the_block_throws_an_error_and_the_rollback_also_fails()
        .await;
    say("evicts_when_the_block_throws_an_error_and_the_rollback_also_fails");
    t.an_error_is_rethrown_unchanged_and_not_wrapped().await;
    say("an_error_is_rethrown_unchanged_and_not_wrapped");
    t.no_release_or_evict_when_acquire_itself_throws().await;
    say("no_release_or_evict_when_acquire_itself_throws");
}

struct Test<'a> {
    dialect: Dialect,
    cluster: &'a Cluster,
    /// The wallets, on the app's own pools: what another connection sees.
    wallets: Arc<WalletRepository>,
}

/// A transaction manager over a pool of its own, of one connection.
struct OneConnection {
    manager: AsyncTransactionManager,
    pool: ConnectionProvider,
}

impl OneConnection {
    /// (open connections, idle ones).
    fn state(&self) -> (u32, usize) {
        (self.pool.size(), self.pool.idle())
    }
}

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

/// An app error the block returns.
#[derive(Debug)]
struct Boom(u32);

impl std::fmt::Display for Boom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "boom {}", self.0)
    }
}

impl std::error::Error for Boom {}

/// A panic's own value, to see it arrive as it was raised.
#[derive(Debug, PartialEq)]
struct Payload(u32);

fn boom() -> Result<(), Error> {
    Err(Error::action(Boom(1)))
}

fn explode() -> Result<(), Error> {
    panic!("boom")
}

/// The database ends the transaction's connection under the framework's feet: a server closes
/// it; SQLite, which has no server, has the transaction rolled back behind the framework's back,
/// so the framework's own ROLLBACK or COMMIT fails after it. The statement's own outcome is not
/// the point.
async fn lose_the_connection(dialect: Dialect, tx: &mut AsyncTransaction) {
    let sql = match dialect {
        Dialect::Postgres => "SELECT pg_terminate_backend(pg_backend_pid())",
        Dialect::MySql | Dialect::MariaDb => "KILL CONNECTION_ID()",
        Dialect::Sqlite => "ROLLBACK",
    };
    let _ = diesel::sql_query(sql).execute(tx.connection()).await;
}

fn open() -> Wallet {
    Wallet::create_wallet(
        GLOBAL,
        Uuid::new_v4(),
        "EUR",
        Decimal::ONE,
        SystemClock.instant(),
    )
    .build()
    .unwrap()
}

impl Test<'_> {
    fn one_connection(&self, pool_timeout: Option<Duration>) -> OneConnection {
        let mut config = self.cluster.config(GLOBAL);
        config.maximum_pool_size = 1;
        config.pool_timeout = pool_timeout;
        let pool = ConnectionProvider::from_config(&config).unwrap();
        OneConnection {
            manager: AsyncTransactionManager::new(GLOBAL, pool.clone(), None),
            pool,
        }
    }

    /// The server's id of the session the pool lends next (`None` on SQLite, which has no server).
    async fn session(&self, one: &OneConnection) -> Option<i64> {
        let sql = match self.dialect {
            Dialect::Postgres => "SELECT pg_backend_pid()::bigint AS value",
            Dialect::MySql | Dialect::MariaDb => "SELECT CAST(CONNECTION_ID() AS SIGNED) AS value",
            Dialect::Sqlite => return None,
        };
        let mut connection = one.pool.acquire().await.unwrap();
        let number: Number = diesel::sql_query(sql)
            .get_result(connection.connection())
            .await
            .unwrap();
        Some(number.value)
    }

    /// Leaves a deferred constraint broken, so the COMMIT fails while the connection stays up:
    /// PostgreSQL's deferred unique key, SQLite's deferred foreign key, in temporary tables.
    async fn break_a_deferred_constraint(&self, tx: &mut AsyncTransaction) {
        let statements: &[&str] = match self.dialect {
            Dialect::Postgres => &[
                "CREATE TEMP TABLE deferred_check \
                 (id INT UNIQUE DEFERRABLE INITIALLY DEFERRED) ON COMMIT DROP",
                "INSERT INTO deferred_check VALUES (1), (1)",
            ],
            Dialect::Sqlite => &[
                "CREATE TEMP TABLE deferred_parent (id INTEGER PRIMARY KEY)",
                "CREATE TEMP TABLE deferred_child (parent INTEGER \
                 REFERENCES deferred_parent (id) DEFERRABLE INITIALLY DEFERRED)",
                "INSERT INTO deferred_child VALUES (1)",
            ],
            _ => unreachable!("no deferred constraints"),
        };
        for sql in statements {
            diesel::sql_query(*sql)
                .execute(tx.connection())
                .await
                .unwrap();
        }
    }

    async fn committed(&self, wallet: &Wallet) -> bool {
        self.wallets.exists_by_id(wallet.id()).await.unwrap()
    }

    async fn releases_connection_when_block_succeeds_and_commit_succeeds(&self) {
        let one = self.one_connection(None);
        let session = self.session(&one).await;
        let wallet = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &wallet).await?;
                Ok("ok")
            })
            .await;

        assert_eq!(result.unwrap(), "ok");
        assert!(self.committed(&wallet).await);
        assert_eq!(one.state(), (1, 1), "given back");
        assert_eq!(self.session(&one).await, session);
    }

    async fn releases_connection_when_block_throws_but_rollback_succeeds(&self) {
        let one = self.one_connection(None);
        let session = self.session(&one).await;
        let wallet = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &wallet).await?;
                boom()
            })
            .await;

        assert_eq!(result.unwrap_err().to_string(), "boom 1");
        assert!(!self.committed(&wallet).await);
        assert_eq!(one.state(), (1, 1), "given back");
        assert_eq!(self.session(&one).await, session);
    }

    async fn evicts_connection_when_rollback_itself_throws_sqlexception(&self) {
        let one = self.one_connection(None);
        let wallet = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &wallet).await?;
                lose_the_connection(self.dialect, tx).await;
                boom()
            })
            .await;

        // The block's error, not the rollback's.
        assert_eq!(result.unwrap_err().to_string(), "boom 1");
        assert!(!self.committed(&wallet).await);
        assert_eq!(one.state(), (0, 0), "thrown away");
    }

    /// On SQLite the rollback can't be made to fail: with the transaction ended under the
    /// framework's feet, the COMMIT fails ("no transaction is active"), and Diesel, seeing that
    /// nothing is left to roll back, sends no ROLLBACK. The connection, healthy and out of any
    /// transaction, goes back to the pool: what the SQLite run pins.
    async fn evicts_connection_when_commit_fails_and_rollback_also_fails(&self) {
        let one = self.one_connection(None);
        let wallet = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &wallet).await?;
                lose_the_connection(self.dialect, tx).await;
                Ok("ok")
            })
            .await;

        assert!(matches!(result, Err(Error::Database(_))), "{result:?}");
        assert!(!self.committed(&wallet).await);
        if self.dialect == Dialect::Sqlite {
            assert_eq!(one.state(), (1, 1), "given back");
        } else {
            assert_eq!(one.state(), (0, 0), "thrown away");
        }
    }

    async fn releases_connection_when_commit_fails_but_rollback_succeeds(&self) {
        let one = self.one_connection(None);
        let session = self.session(&one).await;
        let wallet = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &wallet).await?;
                self.break_a_deferred_constraint(tx).await;
                Ok("ok")
            })
            .await;

        assert!(matches!(result, Err(Error::Database(_))), "{result:?}");
        assert!(!self.committed(&wallet).await);
        assert_eq!(one.state(), (1, 1), "given back");
        assert_eq!(self.session(&one).await, session);
    }

    /// Java's auto-commit reset would commit a transaction a failed rollback left open. What it
    /// protects: nothing of that transaction is committed, the connection is thrown away, and the
    /// pool's next write runs on a new connection and commits on its own.
    async fn does_not_restore_autocommit_when_rollback_fails(&self) {
        let one = self.one_connection(None);
        let failed = open();
        let after = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &failed).await?;
                lose_the_connection(self.dialect, tx).await;
                boom()
            })
            .await;
        assert!(result.is_err());
        assert_eq!(one.state(), (0, 0), "thrown away");
        self.write_outside_a_transaction(&one, &after).await;

        assert!(!self.committed(&failed).await);
        assert!(self.committed(&after).await);
    }

    /// Java's order of JDBC calls keeps a failed COMMIT's data from being committed by the
    /// auto-commit reset. What it protects: nothing of the failed transaction is committed, and
    /// the next write on the pool commits on its own, outside it.
    async fn does_not_restore_autocommit_between_a_failed_commit_and_its_rollback(&self) {
        let one = self.one_connection(None);
        let failed = open();
        let after = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &failed).await?;
                self.break_a_deferred_constraint(tx).await;
                Ok("ok")
            })
            .await;
        assert!(result.is_err());
        self.write_outside_a_transaction(&one, &after).await;

        assert!(!self.committed(&failed).await);
        assert!(self.committed(&after).await);
    }

    /// Writes `wallet` with no transaction, on the one-connection pool.
    async fn write_outside_a_transaction(&self, one: &OneConnection, wallet: &Wallet) {
        let own = AsyncDatabaseRegistry::new(GLOBAL, [one.manager.clone()]).unwrap();
        WalletRepository::new(own)
            .add_no_result(None, wallet)
            .await
            .unwrap();
    }

    /// Java checks the JDBC order: auto-commit off, rollback, auto-commit back on. What it
    /// protects: the connection goes back to the pool with no transaction open, so the next
    /// write on it is committed at once (seen from another connection).
    async fn restores_autocommit_after_a_successful_rollback(&self) {
        let one = self.one_connection(None);
        let rolled_back = open();
        let next = open();

        let result = one
            .manager
            .in_transaction(async |tx| {
                self.wallets.add_no_result(Some(tx), &rolled_back).await?;
                boom()
            })
            .await;
        assert!(result.is_err());
        assert_eq!(one.state(), (1, 1), "given back");
        self.write_outside_a_transaction(&one, &next).await;

        assert!(self.committed(&next).await);
        assert!(!self.committed(&rolled_back).await);
    }

    /// Java rolls back and gives the connection back. A panicking block never reaches the
    /// rollback: the transaction is dropped unended, the pool closes its connection, and the
    /// database discards the transaction. Nothing is committed either way.
    async fn rolls_back_when_the_block_throws_an_error(&self) {
        let one = self.one_connection(None);
        let wallet = open();
        let (manager, wallets, staged) =
            (one.manager.clone(), self.wallets.clone(), wallet.clone());

        let outcome = tokio::spawn(async move {
            manager
                .in_transaction(async |tx| {
                    wallets.add_no_result(Some(tx), &staged).await?;
                    explode()
                })
                .await
        })
        .await;

        assert!(outcome.unwrap_err().is_panic());
        assert!(!self.committed(&wallet).await);
        assert_eq!(one.state(), (0, 0), "thrown away, not given back");
    }

    /// Java resets auto-commit after an `Error` too. What it protects: the pool's next borrower
    /// is not left inside the dead transaction. Here the connection is thrown away, so the next
    /// write runs on a new connection and commits on its own.
    async fn restores_autocommit_when_the_block_throws_an_error(&self) {
        let one = self.one_connection(None);
        let wallet = open();
        let after = open();
        let (manager, wallets, staged) =
            (one.manager.clone(), self.wallets.clone(), wallet.clone());

        let outcome = tokio::spawn(async move {
            manager
                .in_transaction(async |tx| {
                    wallets.add_no_result(Some(tx), &staged).await?;
                    explode()
                })
                .await
        })
        .await;
        assert!(outcome.unwrap_err().is_panic());
        self.write_outside_a_transaction(&one, &after).await;

        assert!(!self.committed(&wallet).await);
        assert!(self.committed(&after).await);
    }

    /// Here the rollback is never tried (see above): the connection is thrown away all the same.
    async fn evicts_when_the_block_throws_an_error_and_the_rollback_also_fails(&self) {
        let one = self.one_connection(None);
        let wallet = open();
        let (manager, wallets, staged) =
            (one.manager.clone(), self.wallets.clone(), wallet.clone());
        let dialect = self.dialect;

        let outcome = tokio::spawn(async move {
            manager
                .in_transaction(async |tx| {
                    wallets.add_no_result(Some(tx), &staged).await?;
                    lose_the_connection(dialect, tx).await;
                    explode()
                })
                .await
        })
        .await;

        assert!(outcome.unwrap_err().is_panic());
        assert!(!self.committed(&wallet).await);
        assert_eq!(one.state(), (0, 0), "thrown away");
    }

    /// The block's error comes back as it was returned, and a panic's value as it was raised.
    async fn an_error_is_rethrown_unchanged_and_not_wrapped(&self) {
        let one = self.one_connection(None);

        let returned = one
            .manager
            .in_transaction(async |_| Err::<(), _>(Error::action(Boom(7))))
            .await
            .unwrap_err();
        let manager = one.manager.clone();
        let raised = tokio::spawn(async move {
            manager
                .in_transaction(async |_| -> Result<(), Error> {
                    std::panic::panic_any(Payload(42))
                })
                .await
        })
        .await
        .unwrap_err();

        assert_eq!(returned.action_error::<Boom>().map(|b| b.0), Some(7));
        assert_eq!(
            raised.into_panic().downcast::<Payload>().ok().map(|p| *p),
            Some(Payload(42))
        );
    }

    /// No connection to be had (the pool's one is held, and the wait runs out): the block never
    /// runs, the pool's error comes back, and the pool is as it was.
    async fn no_release_or_evict_when_acquire_itself_throws(&self) {
        let one = self.one_connection(Some(Duration::from_millis(300)));
        let held = one.pool.acquire().await.unwrap();
        let ran = AtomicBool::new(false);

        let result = one
            .manager
            .in_transaction(async |_| {
                ran.store(true, Ordering::SeqCst);
                Ok(())
            })
            .await;

        assert!(
            matches!(&result, Err(Error::Pool(m)) if m.contains("timed out waiting for a connection")),
            "{result:?}"
        );
        assert!(!ran.load(Ordering::SeqCst));
        assert_eq!(one.state(), (1, 0));
        drop(held);
        assert_eq!(one.state(), (1, 1));
    }
}
