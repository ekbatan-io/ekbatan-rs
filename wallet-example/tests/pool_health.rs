//! How the pool keeps broken connections away from callers, on each database, with Java's
//! half-second rule (HikariCP's): a connection given back within the last half second is lent
//! as it is; one unused for longer is asked `SELECT 1` first; and one its driver knows is broken
//! (closed, or left mid-command by a query cut off halfway), or whose query failed because the
//! connection is gone (HikariCP's rule: the driver lost it, or the SQLSTATE says so), is never
//! lent again.
//!
//! Each scenario uses a pool of one connection, so "lent again" can't hide behind a second one.

mod common;

use std::time::Duration;

use common::{Cluster, GLOBAL, start};
use diesel::sql_types::BigInt;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};
use sqlx::Connection;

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

/// A pool of exactly one connection to the cluster's default shard.
fn one_connection(cluster: &Cluster) -> ConnectionProvider {
    ConnectionProvider::from_config(&DataSourceConfig {
        maximum_pool_size: 1,
        ..cluster.config(GLOBAL)
    })
    .unwrap()
}

/// The server's id for the session a query runs on.
fn session_id(dialect: Dialect) -> diesel::dsl::select<diesel::expression::SqlLiteral<BigInt>> {
    diesel::select(diesel::dsl::sql::<BigInt>(match dialect {
        Dialect::Postgres => "CAST(pg_backend_pid() AS BIGINT)",
        Dialect::MySql | Dialect::MariaDb => "CAST(CONNECTION_ID() AS SIGNED)",
    }))
}

async fn kill(cluster: &Cluster, id: i64) {
    let sql = match cluster.dialect {
        Dialect::Postgres => format!("SELECT pg_terminate_backend({id})"),
        Dialect::MySql | Dialect::MariaDb => format!("KILL {id}"),
    };
    cluster.run_sql(GLOBAL, &sql).await;
}

async fn scenarios(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");

    // 1. Closed by the server while it sat unused, past the half second: asked `SELECT 1`,
    //    found dead, replaced. The caller never sees it.
    let pool = one_connection(&cluster);
    let first: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    kill(&cluster, first).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let next: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    assert_ne!(first, next);
    say("1. a connection the server closed while it sat unused was replaced before lending");

    // 2. A query failed on a connection the server had closed: given back, it is thrown away at
    //    once, never lent again, even within the half second. Its error says the connection is
    //    gone ("connection closed", or PostgreSQL's 57P01), and PostgreSQL's driver, which hears
    //    of the close on its own task, may not know it yet: without the error rule about one try
    //    in ten lent the dead connection again.
    let pool = one_connection(&cluster);
    let mut held = pool.acquire().await.unwrap();
    let dead: i64 = held.db().get_result(session_id(dialect)).await.unwrap();
    kill(&cluster, dead).await;
    let failed = held.db().get_result::<i64, _>(session_id(dialect)).await;
    assert!(failed.is_err(), "{failed:?}");
    drop(held);
    let next: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    assert_ne!(dead, next);
    say(
        "2. a connection that failed a query was thrown away; the next call, at once, got a new one",
    );

    // 2b. The error alone decides it: a query failing with "connection gone" (raised on purpose,
    //     on a connection that is in fact fine) has its connection thrown away all the same.
    let (gone, code) = match dialect {
        Dialect::Postgres => (
            "DO $$ BEGIN RAISE EXCEPTION 'gone' USING ERRCODE = 'admin_shutdown'; END $$",
            "57P01",
        ),
        Dialect::MySql | Dialect::MariaDb => {
            // MySQL won't run SIGNAL as a prepared statement; a procedure can.
            cluster
                .run_sql(GLOBAL, "DROP PROCEDURE IF EXISTS raise_connection_gone")
                .await;
            cluster
                .run_sql(
                    GLOBAL,
                    "CREATE PROCEDURE raise_connection_gone() \
                     SIGNAL SQLSTATE '08S01' SET MESSAGE_TEXT = 'gone'",
                )
                .await;
            ("CALL raise_connection_gone()", "08S01")
        }
    };
    let pool = one_connection(&cluster);
    let mut held = pool.acquire().await.unwrap();
    let fine: i64 = held.db().get_result(session_id(dialect)).await.unwrap();
    let failed = held.db().execute(diesel::sql_query(gone)).await;
    let raised = match &failed {
        Err(ekbatan::Error::Database(diesel::result::Error::DatabaseError(_, info))) => {
            info.sqlstate().map(|state| state.to_string())
        }
        _ => None,
    };
    assert_eq!(raised.as_deref(), Some(code), "{failed:?}");
    drop(held);
    let next: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    assert_ne!(fine, next);
    say(&format!(
        "2b. a query that failed with {code} had its (healthy) connection thrown away"
    ));

    // 3. A query cut off halfway (a timeout drops it while the server is still working). MySQL's
    //    and MariaDB's connection is left mid-command: thrown away. PostgreSQL's is not (its
    //    driver keeps answers in order): kept, and the next query gets its own answer.
    let pool = one_connection(&cluster);
    let before: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    let sleep = match dialect {
        Dialect::Postgres => "SELECT pg_sleep(1)",
        Dialect::MySql | Dialect::MariaDb => "SELECT SLEEP(1)",
    };
    let cut_off = tokio::time::timeout(
        Duration::from_millis(100),
        pool.db().execute(diesel::sql_query(sleep)),
    )
    .await;
    assert!(cut_off.is_err(), "the query was meant to be cut off");
    let answer: i64 = pool
        .db()
        .get_result(diesel::select(diesel::dsl::sql::<BigInt>(match dialect {
            Dialect::Postgres => "CAST(42 AS BIGINT)",
            Dialect::MySql | Dialect::MariaDb => "CAST(42 AS SIGNED)",
        })))
        .await
        .unwrap();
    assert_eq!(answer, 42);
    let after: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    match dialect {
        Dialect::Postgres => assert_eq!(before, after),
        Dialect::MySql | Dialect::MariaDb => assert_ne!(before, after),
    }
    say(&format!(
        "3. after a query cut off halfway, the next one answered 42, on {} connection",
        if before == after { "the same" } else { "a new" }
    ));

    // 4. Round trips: a busy connection is lent with no `SELECT 1`; one unused for more than half
    //    a second is asked once. Counted in the server's own log (MySQL's and MariaDB's general
    //    log, kept in a table).
    if dialect != Dialect::Postgres {
        let pool = one_connection(&cluster);
        let _: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
        cluster
            .run_sql(GLOBAL, "SET GLOBAL log_output = 'TABLE'")
            .await;
        cluster
            .run_sql(GLOBAL, "SET GLOBAL general_log = 'ON'")
            .await;
        cluster.run_sql(GLOBAL, "TRUNCATE mysql.general_log").await;
        for _ in 0..20 {
            let _: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
        }
        let busy = pings(&cluster).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        let _: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
        let idle = pings(&cluster).await - busy;
        cluster
            .run_sql(GLOBAL, "SET GLOBAL general_log = 'OFF'")
            .await;
        assert_eq!((busy, idle), (0, 1));
        say("4. 20 calls in a row: no SELECT 1; one after 0.7 s unused: one SELECT 1");
    }
}

/// How many `SELECT 1` checks the server has logged (MySQL, MariaDB).
async fn pings(cluster: &Cluster) -> i64 {
    let server = &cluster.shard(GLOBAL).server;
    let login = match server.password {
        Some(password) => format!("{}:{password}@", server.username),
        None => format!("{}@", server.username),
    };
    let url = format!(
        "{}/mysql",
        server.host.replacen("://", &format!("://{login}"), 1)
    );
    let mut connection = sqlx::MySqlConnection::connect(&url).await.unwrap();
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM mysql.general_log \
         WHERE command_type = 'Execute' AND CAST(argument AS CHAR) = 'SELECT 1'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap()
}
