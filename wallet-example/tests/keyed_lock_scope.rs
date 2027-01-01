//! Where a SQL keyed lock's key is known (docs/reference/dialects/postgresql.md, "Advisory locks
//! are per database"; dialects/mysql.md, "Lock names are server-wide"): on PostgreSQL a key held
//! on one database does not block the same key on another database of the same server; on MySQL
//! and MariaDB, `GET_LOCK`'s names belong to the server, so two databases on one server share
//! them; on SQLite the lock is a row of the file's own `keyed_locks` table, so each file has its
//! own.

mod common;

use std::time::Duration;

use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::keyed_lock::{SQLITE_KEYED_LOCKS_TABLE, SqlKeyedLockProvider};
use ekbatan::{ConnectionProvider, Dialect};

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

const LONG: Duration = Duration::from_secs(60);

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let server = cluster.shard(GLOBAL).server.clone();
    // Two databases on one server: PostgreSQL's two shards already are; MySQL and MariaDB get a
    // second database on the first shard's server; SQLite's two files sit in one folder.
    let (first, second) = match dialect {
        Dialect::Postgres | Dialect::Sqlite => (
            cluster.shard(GLOBAL).database.clone(),
            cluster.shard(MEXICO).database.clone(),
        ),
        Dialect::MySql | Dialect::MariaDb => {
            server
                .run_sql(server.first_database, "CREATE DATABASE other")
                .await;
            (server.first_database.to_owned(), "other".to_owned())
        }
    };
    if dialect == Dialect::Sqlite {
        for database in [&first, &second] {
            server.run_sql(database, SQLITE_KEYED_LOCKS_TABLE).await;
        }
    }
    let provider = |database: &str| {
        SqlKeyedLockProvider::new(
            ConnectionProvider::from_config(&server.config(database)).expect("a pool"),
        )
    };
    let (on_first, on_second) = (provider(&first), provider(&second));

    let held = on_first.acquire("wallet:1", LONG).await.expect("taken");
    let same_key_elsewhere = on_second
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await
        .expect("asked");
    match dialect {
        Dialect::Postgres | Dialect::Sqlite => assert!(
            same_key_elsewhere.is_some(),
            "{dialect:?}: a key held on one database blocked it on another"
        ),
        Dialect::MySql | Dialect::MariaDb => assert!(
            same_key_elsewhere.is_none(),
            "{dialect:?}: GET_LOCK's name did not reach the other database of the server"
        ),
    }
    if let Some(lease) = same_key_elsewhere {
        lease.release().await;
    }
    // The same database still sees its own holder.
    let same_database = provider(&first)
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await
        .expect("asked");
    assert!(same_database.is_none());
    held.release().await;
    let freed = on_second
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await
        .expect("asked")
        .expect("free once released");
    freed.release().await;
    println!(
        "[{dialect:?}] a key held on one database {} the same key on another database of the server",
        match dialect {
            Dialect::Postgres | Dialect::Sqlite => "does not block",
            _ => "blocks",
        }
    );
}
