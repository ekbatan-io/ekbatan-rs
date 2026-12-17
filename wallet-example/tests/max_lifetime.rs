//! `max_lifetime`, a connection's age limit (Java's `maxLifetime`, HikariCP's), on each database.
//! As with HikariCP, a connection past it is never lent again:
//!
//! 1. One held past its lifetime is closed when it is given back.
//! 2. One that passes it while unused is not lent again, well before bb8's own check, every 30
//!    seconds: Ekbatan's check before lending refuses it, with no round trip.
//! 3. So is one given back within the last half second, which is otherwise lent without asking
//!    the database: the age is checked first.
//! 4. Left out, it is 30 minutes: a connection held as long is kept.
//!
//! Each scenario uses a pool of one connection, so "lent again" can't hide behind a second one.
//! A connection is told apart by the server's id for its session; SQLite has no server, so a
//! connection's own temporary table holds one.

mod common;

use std::time::{Duration, Instant};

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
    let before_pool = Instant::now();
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

    // 2. Unused past its lifetime: not lent again, though bb8's own check, 30 seconds after the
    //    pool was made, has not run yet.
    let young = next_id(&pool).await;
    tokio::time::sleep(PAST_IT).await;
    let later = next_id(&pool).await;
    assert_ne!(
        young, later,
        "a connection unused past its lifetime was lent again"
    );
    assert!(
        before_pool.elapsed() < Duration::from_secs(30),
        "too slow to test this: bb8's check may have run"
    );
    say("one unused 1.3s past a 1s max_lifetime was not lent again, before bb8's own check");

    pool.close().await;

    // 3. Past its lifetime, but given back within the last half second, when it would be lent
    //    without asking the database: not lent again, the age being checked first.
    let before_open = Instant::now();
    let pool = one_connection(&cluster, Some(LIFETIME));
    let mut held = pool.acquire().await.unwrap();
    let held_id = id_of(&mut held).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let before_giving_back = Instant::now();
    drop(held);
    let given_back = Instant::now();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut lent = pool.acquire().await.unwrap();
    // The case needs a connection kept when given back, so younger than its lifetime then, and
    // asked for again within half a second of that; 0.8s + 0.3s put it past its lifetime.
    assert!(
        given_back - before_open < LIFETIME,
        "too slow to test this: past its lifetime when given back"
    );
    assert!(
        before_giving_back.elapsed() < Duration::from_millis(500),
        "too slow to test this: asked for over half a second after it was given back"
    );
    assert_ne!(
        held_id,
        id_of(&mut lent).await,
        "a connection given back 0.3s before was lent past its lifetime"
    );
    drop(lent);
    say("one past its lifetime, given back 0.3s before, was not lent again");
    pool.close().await;

    // 4. Left out, it is 30 minutes: held as long, the connection is kept.
    let pool = one_connection(&cluster, None);
    let mut held = pool.acquire().await.unwrap();
    let first = id_of(&mut held).await;
    tokio::time::sleep(PAST_IT).await;
    drop(held);
    assert_eq!(next_id(&pool).await, first);
    say("with max_lifetime left out (30 minutes), the same connection held 1.3s was kept");
    pool.close().await;
}
