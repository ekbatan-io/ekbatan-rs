//! `dataSourceProperties` go to the driver, as Java's and Python's do: each database's driver
//! reads the names it knows (tokio-postgres for PostgreSQL, mysql_async for MySQL and MariaDB,
//! SQLite's own PRAGMAs) and Ekbatan refuses the few that would do nothing or work against it.

mod common;

use diesel::IntoSql;
use diesel::sql_types::Integer;
use ekbatan::{ConnectionProvider, Dialect};

use common::{GLOBAL, start};

/// Runs `SELECT 1`, `SELECT 1 + 1`, ... one statement per token given: each is a query type of
/// its own, which Diesel prepares once and keeps in its statement cache.
macro_rules! statements {
    ($db:expr, $expression:expr; ) => {};
    ($db:expr, $expression:expr; $head:tt $($tail:tt)*) => {
        let _: i32 = $db
            .get_result(diesel::select($expression))
            .await
            .expect("each statement runs");
        statements!($db, $expression + 1.into_sql::<Integer>(); $($tail)*);
    };
}

/// One connection running more statements than mysql_async's own cache holds (32): Diesel keeps
/// every statement it prepared, so the first one must still run. With mysql_async's cache on (as
/// before), its 33rd statement closed the first on the server while Diesel still held it: "Unknown
/// prepared statement handler".
async fn more_statements_than_mysql_async_caches(dialect: Dialect) {
    let cluster = start(dialect).await;
    let mut config = cluster.config(GLOBAL);
    config.maximum_pool_size = 1;
    let provider = ConnectionProvider::from_config(&config).unwrap();
    statements!(provider.db(), 1.into_sql::<Integer>();
        x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x);
    let first: i32 = provider
        .db()
        .get_result(diesel::select(1.into_sql::<Integer>()))
        .await
        .expect("the first statement still runs after 40 others on its connection");
    assert_eq!(first, 1);
    provider.close().await;
    println!("[{dialect:?}] 40 statements on one connection, then the first again: it ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_runs_more_statements_than_mysql_async_caches() {
    more_statements_than_mysql_async_caches(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_runs_more_statements_than_mysql_async_caches() {
    more_statements_than_mysql_async_caches(Dialect::MariaDb).await;
}
