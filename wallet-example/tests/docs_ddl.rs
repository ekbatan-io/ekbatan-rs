//! The framework tables' DDL as the docs give it to copy - docs/reference/tables/events.md,
//! event-notifications.md and scheduled-tasks.md, and multi-database.md's `wallets` - runs on its
//! database and makes the same tables as the framework's own migration files
//! (`migrations/<database>`): the same columns, checks and indexes. MariaDB runs MySQL's blocks,
//! which the pages say work there too; its own `JSON` columns (the migrations') are the checked
//! `utf8mb4_bin` text MySQL's blocks spell out. And on MySQL, the events page's change for a
//! database made with `JSON` columns: it runs, copies the table, keeps the rows written before in
//! MySQL's text, and leaves the tables as a new database has them. On MySQL and MariaDB, the
//! event-notifications page's change for a due index on `next_retry_at` alone runs and leaves the
//! index as the migration files make it.

mod common;

use ekbatan::migration::Migrator;
use ekbatan::{Dialect, ShardIdentifier};
use mysql_async::prelude::Queryable;

use common::{Cluster, GLOBAL, MEXICO, Session, start};

const EVENTS: &str = include_str!("../../docs/reference/tables/events.md");
const EVENT_NOTIFICATIONS: &str =
    include_str!("../../docs/reference/tables/event-notifications.md");
const SCHEDULED_TASKS: &str = include_str!("../../docs/reference/tables/scheduled-tasks.md");
const MULTI_DATABASE: &str = include_str!("../../docs/reference/multi-database.md");

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    let (cluster, docs, migrated) = prepare(Dialect::Postgres).await;
    // multi-database.md's `wallets` table, beside the framework's.
    let wallets = block_after(
        MULTI_DATABASE,
        "The example's `wallets` table on PostgreSQL:",
    );
    run_statements(&docs, &wallets).await;
    let columns = "SELECT table_schema || '.' || table_name || '.' || column_name || ' ' || \
                   data_type || coalesce('(' || character_maximum_length || ')', '') || \
                   coalesce(' ' || numeric_precision || ',' || numeric_scale, '') || ' ' || \
                   is_nullable || ' ' || coalesce(column_default, '') \
                   FROM information_schema.columns WHERE table_name IN \
                   ('events', 'event_notifications', 'scheduled_tasks', 'wallets') \
                   ORDER BY table_schema, table_name, ordinal_position";
    let indexes = "SELECT indexdef FROM pg_indexes WHERE tablename IN \
                   ('events', 'event_notifications', 'scheduled_tasks') ORDER BY indexname";
    same(&cluster, &docs, &migrated, &[columns, indexes]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    let (cluster, docs, migrated) = prepare(Dialect::MySql).await;
    same(&cluster, &docs, &migrated, &mysql_queries(false)).await;
    due_index_replaced(&docs, &migrated, false).await;
    json_columns_changed_in_place(&docs, &migrated).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    let (cluster, docs, migrated) = prepare(Dialect::MariaDb).await;
    same(&cluster, &docs, &migrated, &mysql_queries(true)).await;
    due_index_replaced(&docs, &migrated, true).await;
}

/// MySQL and MariaDB: the event-notifications page's change for tables whose due index is on
/// `next_retry_at` alone. It runs, and the index is then the migration files' own.
async fn due_index_replaced(docs: &Session, migrated: &Session, mariadb: bool) {
    let due = "SELECT GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) FROM information_schema.STATISTICS \
               WHERE TABLE_SCHEMA = 'eventlog' AND TABLE_NAME = 'event_notifications' \
               AND INDEX_NAME = 'event_notifications_due'";
    docs.run(
        "ALTER TABLE eventlog.event_notifications DROP INDEX event_notifications_due, \
         ADD INDEX event_notifications_due (next_retry_at)",
    )
    .await;
    assert_eq!(texts(docs, due).await, ["next_retry_at"]);
    let change = block_after(
        EVENT_NOTIFICATIONS,
        "If your MySQL or MariaDB tables have the index on `next_retry_at` alone",
    );
    run_statements(docs, &change).await;
    assert_eq!(texts(docs, due).await, ["state,next_retry_at"]);
    for query in mysql_queries(mariadb) {
        assert_eq!(
            texts(docs, query).await,
            texts(migrated, query).await,
            "{query}"
        );
    }
    println!("the due index's change ran: (next_retry_at) became (state, next_retry_at)");
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    let (cluster, docs, migrated) = prepare(Dialect::Sqlite).await;
    // SQLite keeps each table's and index's DDL as written: compared with the spaces evened out.
    let ddl = "SELECT type || ' ' || name || ': ' || sql FROM sqlite_master \
               WHERE tbl_name IN ('events', 'event_notifications', 'scheduled_tasks') \
               AND sql IS NOT NULL ORDER BY name";
    same(&cluster, &docs, &migrated, &[ddl]).await;
}

/// Starts the two shards: the first gets the docs' blocks for `dialect`, the second the
/// framework's migration files, as an app's migrator runs them.
async fn prepare(dialect: Dialect) -> (Cluster, Session, Session) {
    let cluster = start(dialect).await;
    Migrator::builder()
        .with_target(Migrator::target(MEXICO, cluster.config(MEXICO)))
        .locations([cluster.migrations()])
        .migrate()
        .await
        .expect("the migration files apply");
    let heading = match dialect {
        Dialect::Postgres => "### PostgreSQL",
        // MariaDB runs MySQL's: "CHAR(36) CHARACTER SET ascii, as on MySQL, works there too".
        Dialect::MySql | Dialect::MariaDb => "### MySQL",
        Dialect::Sqlite => "### SQLite",
    };
    let docs = session(&cluster, GLOBAL).await;
    for page in [EVENTS, EVENT_NOTIFICATIONS, SCHEDULED_TASKS] {
        let sql = block_after(page, heading);
        run_statements(&docs, &sql).await;
        println!(
            "[{dialect:?}] ran the block under '{heading}' ({} bytes)",
            sql.len()
        );
    }
    let migrated = session(&cluster, MEXICO).await;
    (cluster, docs, migrated)
}

async fn session(cluster: &Cluster, shard: ShardIdentifier) -> Session {
    let s = cluster.shard(shard);
    s.server.session(&s.database).await
}

/// The first ```sql block after the line that starts with `marker` (a heading such as
/// `### MySQL`, which also finds `### MySQL and MariaDB`).
fn block_after(page: &str, marker: &str) -> String {
    let start = page
        .lines()
        .position(|line| line.starts_with(marker))
        .unwrap_or_else(|| panic!("the page has no '{marker}'"));
    let mut lines = page.lines().skip(start + 1);
    lines
        .by_ref()
        .find(|line| line.trim() == "```sql")
        .unwrap_or_else(|| panic!("no sql block after '{marker}'"));
    let block: Vec<&str> = lines.take_while(|line| line.trim() != "```").collect();
    block.join("\n")
}

/// Runs each statement of `sql` (cut at each `;` that ends a line) on its own.
async fn run_statements(session: &Session, sql: &str) {
    for statement in sql.split(";\n").chain(std::iter::once("")) {
        let statement = statement.trim().trim_end_matches(';');
        let code: Vec<&str> = statement
            .lines()
            .filter(|line| !line.trim_start().starts_with("--"))
            .collect();
        if code.iter().all(|line| line.trim().is_empty()) {
            continue;
        }
        session.run(statement).await;
    }
}

/// What both databases give for each query, with runs of spaces made one.
async fn same(cluster: &Cluster, docs: &Session, migrated: &Session, queries: &[&str]) {
    let dialect = cluster.dialect;
    for query in queries {
        let (from_docs, from_files) = (texts(docs, query).await, texts(migrated, query).await);
        assert!(!from_docs.is_empty(), "{dialect:?}: nothing for {query}");
        assert_eq!(
            from_docs, from_files,
            "{dialect:?}: the docs' DDL and the migration files differ for {query}"
        );
        println!("[{dialect:?}] {} rows the same: {query}", from_docs.len());
    }
}

async fn texts(session: &Session, query: &str) -> Vec<String> {
    session
        .texts(query)
        .await
        .into_iter()
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

/// MySQL's and MariaDB's tables, as `information_schema` describes them. On MariaDB the uuid
/// columns are left out: MySQL's blocks give them `CHAR(36)`, where MariaDB's migrations (and
/// its page) use MariaDB's `UUID`.
fn mysql_queries(mariadb: bool) -> Vec<&'static str> {
    let columns = if mariadb {
        "SELECT CONCAT(TABLE_SCHEMA, '.', TABLE_NAME, '.', COLUMN_NAME, ' ', COLUMN_TYPE, ' ', \
         IFNULL(CHARACTER_SET_NAME, ''), ' ', IFNULL(COLLATION_NAME, ''), ' ', IS_NULLABLE, ' ', \
         IFNULL(COLUMN_DEFAULT, '')) FROM information_schema.COLUMNS \
         WHERE TABLE_NAME IN ('events', 'event_notifications', 'scheduled_tasks') \
         AND TABLE_SCHEMA IN ('eventlog', 'test') \
         AND COLUMN_NAME NOT IN ('id', 'event_id', 'action_id') \
         ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
    } else {
        "SELECT CONCAT(TABLE_SCHEMA, '.', TABLE_NAME, '.', COLUMN_NAME, ' ', COLUMN_TYPE, ' ', \
         IFNULL(CHARACTER_SET_NAME, ''), ' ', IFNULL(COLLATION_NAME, ''), ' ', IS_NULLABLE, ' ', \
         IFNULL(COLUMN_DEFAULT, '')) FROM information_schema.COLUMNS \
         WHERE TABLE_NAME IN ('events', 'event_notifications', 'scheduled_tasks') \
         AND TABLE_SCHEMA IN ('eventlog', 'test') \
         ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
    };
    // MariaDB's CHECK_CONSTRAINTS names the table; MySQL's doesn't, and its constraint names
    // are the schema's own (`events_chk_1`).
    let checks = if mariadb {
        "SELECT CONCAT(TABLE_NAME, ': ', CHECK_CLAUSE) FROM information_schema.CHECK_CONSTRAINTS \
         WHERE CONSTRAINT_SCHEMA = 'eventlog' ORDER BY 1"
    } else {
        "SELECT CONCAT(c.TABLE_NAME, ': ', k.CHECK_CLAUSE) \
         FROM information_schema.CHECK_CONSTRAINTS k \
         JOIN information_schema.TABLE_CONSTRAINTS c \
         ON c.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
         AND c.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
         WHERE k.CONSTRAINT_SCHEMA = 'eventlog' ORDER BY 1"
    };
    let indexes = "SELECT CONCAT(TABLE_SCHEMA, '.', TABLE_NAME, ' ', INDEX_NAME, ' ', NON_UNIQUE, \
                   ' ', SEQ_IN_INDEX, ' ', COLUMN_NAME) FROM information_schema.STATISTICS \
                   WHERE TABLE_NAME IN ('events', 'event_notifications', 'scheduled_tasks') \
                   AND TABLE_SCHEMA IN ('eventlog', 'test') ORDER BY 1";
    vec![columns, checks, indexes]
}

/// MySQL: the events page's "A database made with `JSON` columns". A database made before has
/// the two columns as MySQL's `JSON` (MySQL's block with `JSON` in their place) and a row
/// written then; the page's `ALTER`s run, can't run in place (MySQL copies the table), leave the
/// tables as the migration files make them, keep the old row in MySQL's text and store a new one
/// exactly.
async fn json_columns_changed_in_place(docs: &Session, migrated: &Session) {
    let text_column = |column: &str, null: &str| {
        format!(
            "LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin {null}CHECK (JSON_VALID({column}))"
        )
    };
    docs.run("DROP DATABASE eventlog").await;
    for page in [EVENTS, EVENT_NOTIFICATIONS] {
        let old = block_after(page, "### MySQL")
            .replace(&text_column("action_params", "NOT NULL "), "JSON NOT NULL")
            .replace(&text_column("payload", ""), "JSON");
        assert!(!old.contains("LONGTEXT"), "{old}");
        run_statements(docs, &old).await;
    }
    let row = |id: &str, payload: &str| {
        format!(
            "INSERT INTO eventlog.events VALUES ('{id}', 'example.wallet', \
             '00000000-0000-0000-0000-000000000009', 'WalletDepositMoneyAction', '{{}}', \
             '2026-12-13 10:15:30.123456', '2026-12-13 10:15:30.123456', 'w1', 'Wallet', \
             'WalletMoneyDepositedEvent', '{payload}', '2026-12-13 10:15:30.123456', FALSE)"
        )
    };
    let payload =
        r#"{"modelId": "w1", "modelName": "Wallet", "amount": 19.99, "newBalance": 120.50}"#;
    docs.run(&row("00000000-0000-0000-0000-000000000001", payload))
        .await;

    let change = block_after(EVENTS, "#### A database made with `JSON` columns");
    // Not in place: MySQL copies the table for this change.
    let first = change.split(";\n").next().expect("the first ALTER").trim();
    let Session::MySql(conn) = docs else {
        unreachable!("MySQL")
    };
    let in_place = conn
        .lock()
        .await
        .query_drop(format!("{first}, ALGORITHM=INPLACE"))
        .await;
    let refused = in_place.expect_err("MySQL can't change a JSON column to text in place");
    println!("ALGORITHM=INPLACE: {refused}");
    run_statements(docs, &change).await;

    // The tables are now as the migration files make them.
    let checks_and_columns = mysql_queries(false);
    for query in &checks_and_columns {
        assert_eq!(
            texts(docs, query).await,
            texts(migrated, query).await,
            "{query}"
        );
    }
    // The row written before keeps MySQL's version of its JSON; a row written now is exact.
    let old = docs
        .texts("SELECT payload FROM eventlog.events WHERE model_id = 'w1'")
        .await
        .remove(0);
    assert_eq!(
        old,
        r#"{"amount": 19.99, "modelId": "w1", "modelName": "Wallet", "newBalance": 120.5}"#
    );
    docs.run(&row("00000000-0000-0000-0000-000000000002", payload).replace("'w1'", "'w2'"))
        .await;
    let new = docs
        .texts("SELECT payload FROM eventlog.events WHERE model_id = 'w2'")
        .await
        .remove(0);
    assert_eq!(new, payload);
    println!("[MySql] the JSON-to-text change ran; old row {old}; new row {new}");
}
