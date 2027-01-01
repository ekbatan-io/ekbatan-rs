//! How the pool keeps broken connections away from callers, on each database, with Java's
//! half-second rule (HikariCP's): a connection given back within the last half second is lent
//! as it is; one unused for longer is asked `SELECT 1` first; and one its driver knows is broken
//! (closed, or left mid-command by a query cut off halfway), or whose query failed because the
//! connection is gone (HikariCP's rule: the driver lost it, or the SQLSTATE says so), is never
//! lent again.
//!
//! Each scenario uses a pool of one connection, so "lent again" can't hide behind a second one.
//!
//! SQLite has no server to end a session, and its errors carry no SQLSTATE (as with Java's xerial
//! driver, whose connections HikariCP never throws away for an error): a failed query keeps its
//! connection, and a query cut off halfway leaves it usable, the next query waiting for the cut
//! one to finish.

mod common;

use std::time::Duration;

use common::{Cluster, GLOBAL, start};
use diesel::sql_types::BigInt;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};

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
        // No server, so no id: a connection's own temporary table holds one (see `sqlite_id`).
        Dialect::Sqlite => "(SELECT id FROM temp.connection_id)",
    }))
}

async fn kill(cluster: &Cluster, id: i64) {
    let sql = match cluster.dialect {
        Dialect::Postgres => format!("SELECT pg_terminate_backend({id})"),
        Dialect::MySql | Dialect::MariaDb => format!("KILL {id}"),
        Dialect::Sqlite => unreachable!("no server to end a SQLite connection"),
    };
    cluster.run_sql(GLOBAL, &sql).await;
}

/// The id of the connection a pool of one lends next: a temporary table is the connection's
/// own, so a new connection makes a new id.
async fn sqlite_id(pool: &ConnectionProvider) -> i64 {
    pool.db()
        .execute(diesel::sql_query(
            "CREATE TEMP TABLE IF NOT EXISTS connection_id AS SELECT abs(random()) AS id",
        ))
        .await
        .unwrap();
    pool.db()
        .get_result(session_id(Dialect::Sqlite))
        .await
        .unwrap()
}

async fn sqlite_scenarios(cluster: &Cluster) {
    let say = |what: &str| println!("[Sqlite] {what}");

    // A failed query: the connection stays.
    let pool = one_connection(cluster);
    let before = sqlite_id(&pool).await;
    let failed = pool
        .db()
        .execute(diesel::sql_query("SELECT * FROM no_such_table"))
        .await;
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(sqlite_id(&pool).await, before);
    say("a query that failed kept its connection: SQLite's errors never mean it is gone");

    // A query cut off halfway: the connection is kept; the next query waits for the cut one to
    // finish, then gets its own answer.
    let long = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n \
                WHERE x < 3000000) SELECT count(*) FROM n";
    let cut_off = tokio::time::timeout(
        Duration::from_millis(50),
        pool.db().execute(diesel::sql_query(long)),
    )
    .await;
    assert!(cut_off.is_err(), "the query was meant to be cut off");
    let answer: i64 = pool
        .db()
        .get_result(diesel::select(diesel::dsl::sql::<BigInt>("42")))
        .await
        .unwrap();
    assert_eq!(answer, 42);
    assert_eq!(sqlite_id(&pool).await, before);
    say("after a query cut off halfway, the next one answered 42, on the same connection");
    pool.close().await;
}

async fn scenarios(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    nothing_is_opened_ahead(&cluster).await;
    say("0. a new pool opens nothing until asked (minimum_idle 0); minimum_idle(2) opens two");
    if dialect == Dialect::Sqlite {
        sqlite_scenarios(&cluster).await;
        return;
    }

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
        Dialect::Sqlite => unreachable!(),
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
        _ => "SELECT SLEEP(1)",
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
            _ => "CAST(42 AS SIGNED)",
        })))
        .await
        .unwrap();
    assert_eq!(answer, 42);
    let after: i64 = pool.db().get_result(session_id(dialect)).await.unwrap();
    match dialect {
        Dialect::Postgres => assert_eq!(before, after),
        _ => assert_ne!(before, after),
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

/// A pool opens no connection ahead of use unless `minimum_idle` asks for some, as ekbatan-py's
/// (EKB-0318); Java's HikariCP fills its pool to the maximum (DECISIONS-TO-REVIEW, "The audit's
/// items"). The server's own count of sessions says the same where there is a server.
async fn nothing_is_opened_ahead(cluster: &Cluster) {
    let before = sessions(cluster).await;
    let lazy = ConnectionProvider::from_config(&DataSourceConfig {
        maximum_pool_size: 5,
        ..cluster.config(GLOBAL)
    })
    .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(lazy.size(), 0, "a new pool opened connections on its own");
    assert_eq!(sessions(cluster).await, before);
    let _: String = lazy
        .db()
        .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            "'ok'",
        )))
        .await
        .unwrap();
    assert_eq!(lazy.size(), 1, "one query opens one connection");
    lazy.close().await;

    let eager = ConnectionProvider::from_config(&DataSourceConfig {
        maximum_pool_size: 5,
        minimum_idle: Some(2),
        ..cluster.config(GLOBAL)
    })
    .unwrap();
    let started = std::time::Instant::now();
    while eager.size() < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "minimum_idle(2) opened {}",
            eager.size()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((eager.size(), eager.idle()), (2, 2));
    eager.close().await;
}

/// The server's sessions on the first shard's database, not counting the one asking; 0 on SQLite.
async fn sessions(cluster: &Cluster) -> i64 {
    let shard = cluster.shard(GLOBAL);
    let sql = match cluster.dialect {
        Dialect::Postgres => {
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND pid <> pg_backend_pid()"
        }
        Dialect::Sqlite => return 0,
        _ => {
            "SELECT count(*) FROM information_schema.processlist \
             WHERE db = DATABASE() AND id <> CONNECTION_ID()"
        }
    };
    shard.server.numbers(&shard.database, sql).await[0]
}

/// How many `SELECT 1` checks the server has logged (MySQL, MariaDB).
async fn pings(cluster: &Cluster) -> i64 {
    cluster
        .shard(GLOBAL)
        .server
        .numbers(
            "mysql",
            "SELECT COUNT(*) FROM mysql.general_log \
             WHERE command_type = 'Execute' AND CAST(argument AS CHAR) = 'SELECT 1'",
        )
        .await[0]
}
