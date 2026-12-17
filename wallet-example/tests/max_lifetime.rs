//! `max_lifetime`, a connection's age limit (Java's `maxLifetime`, HikariCP's), on each database,
//! as bb8 0.9.1, the pool, keeps it:
//!
//! 1. A connection held past its lifetime and given back is closed then: never lent again.
//! 2. One that passes its lifetime while unused is lent once more, as it is: bb8 closes unused
//!    ones only at its check every 30 seconds, and Ekbatan's own check before lending asks the
//!    database `SELECT 1`, not the connection's age. Given back, it is closed.
//! 3. Left out, it is 30 minutes: a connection held as long is kept.
//!
//! Each scenario uses a pool of one connection, so "lent again" can't hide behind a second one.
//! A connection is told apart by the server's id for its session; SQLite has no server, so a
//! connection's own temporary table holds one.

mod common;

use std::time::Duration;

use common::{Cluster, GLOBAL, start};
use diesel::sql_types::BigInt;
use ekbatan::{Connection, ConnectionProvider, DataSourceConfig, Dialect};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    scenarios(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    scenarios(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    scenarios(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    scenarios(Dialect::Sqlite).await;
}

const LIFETIME: Duration = Duration::from_secs(1);

/// Longer than `LIFETIME`, with room for a slow machine.
const PAST_IT: Duration = Duration::from_millis(1_300);

/// A pool of exactly one connection to the cluster's default shard.
fn one_connection(cluster: &Cluster, max_lifetime: Option<Duration>) -> ConnectionProvider {
    ConnectionProvider::from_config(&DataSourceConfig {
        maximum_pool_size: 1,
        max_lifetime,
        ..cluster.config(GLOBAL)
    })
    .unwrap()
}

/// The id of the session `connection` runs on: the server's, or, for SQLite, the one its own
/// temporary table holds (made on first use, so a new connection makes a new id).
async fn id_of(connection: &mut Connection) -> i64 {
    let dialect = connection.dialect();
    if dialect == Dialect::Sqlite {
        connection
            .db()
            .execute(diesel::sql_query(
                "CREATE TEMP TABLE IF NOT EXISTS connection_id AS SELECT abs(random()) AS id",
            ))
            .await
            .unwrap();
    }
    connection
        .db()
        .get_result(diesel::select(diesel::dsl::sql::<BigInt>(match dialect {
            Dialect::Postgres => "CAST(pg_backend_pid() AS BIGINT)",
            Dialect::MySql | Dialect::MariaDb => "CAST(CONNECTION_ID() AS SIGNED)",
            Dialect::Sqlite => "(SELECT id FROM temp.connection_id)",
        })))
        .await
        .unwrap()
}

/// The id of the connection the pool lends next, given back at once.
async fn next_id(pool: &ConnectionProvider) -> i64 {
    let mut connection = pool.acquire().await.unwrap();
    id_of(&mut connection).await
}

async fn scenarios(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");

    // 1. Held past its lifetime, then given back: closed, never lent again.
    let pool = one_connection(&cluster, Some(LIFETIME));
    let mut held = pool.acquire().await.unwrap();
    let first = id_of(&mut held).await;
    tokio::time::sleep(PAST_IT).await;
    drop(held);
    let next = next_id(&pool).await;
    assert_ne!(
        first, next,
        "a connection held past its lifetime was lent again"
    );
    say("a connection held 1.3s past a 1s max_lifetime was closed when given back");

    // 2. Unused past its lifetime: lent once more (bb8 closes unused ones every 30 seconds),
    //    then closed when given back.
    let young = next_id(&pool).await;
    tokio::time::sleep(PAST_IT).await;
    let once_more = next_id(&pool).await;
    assert_eq!(
        young, once_more,
        "bb8 now closes an unused connection past its lifetime before lending it: say so in the \
         docs (connecting, config files) and in max_lifetime's own"
    );
    let after = next_id(&pool).await;
    assert_ne!(once_more, after, "lent once more, it was kept");
    say("one unused past it was lent once more, as it was, and closed when given back");
    pool.close().await;

    // 3. Left out, it is 30 minutes: held as long, the connection is kept.
    let pool = one_connection(&cluster, None);
    let mut held = pool.acquire().await.unwrap();
    let first = id_of(&mut held).await;
    tokio::time::sleep(PAST_IT).await;
    drop(held);
    assert_eq!(next_id(&pool).await, first);
    say("with max_lifetime left out (30 minutes), the same connection held 1.3s was kept");
    pool.close().await;
}
