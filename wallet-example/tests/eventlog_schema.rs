//! The event tables in a schema of the app's choosing (`sharding.eventlog_schema`), on real
//! databases: an action's event is written there in the action's transaction (a rolled-back
//! action leaves none), the fan-out writes its notifications there and the handling job marks
//! them done there, while the app's own `eventlog` schema - holding a table `events` of another
//! shape - is left alone. On MySQL and MariaDB, where `eventlog` is one database for the whole
//! server, two apps on one server each keep their own events. On SQLite the setting changes
//! nothing: the tables stay plain `events` and `event_notifications` in the app's file.
//!
//! The example's migrations keep `eventlog`; these tests make the tables under another name with
//! their own copy of that DDL, as an app does in its own migrations.
//!
//! When `EVENTLOG_SCHEMA_TWINS_OUT` names a folder, each database's PROBE lines
//! (docs/EVENTLOG-SCHEMA-LEDGER.md, "Twin check") are written there as `rust.<db>.txt`.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ekbatan::action::{
    ActionRegistry, EmittedEvent, EventEntityRepository, EventPersister,
    SingleTableJsonEventPersister,
};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler, AsyncTransaction,
};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository, EventNotificationState,
};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Dialect, EkbatanConfig, Error, Instant, Persistable, ShardIdentifier, ShardingConfig,
    SystemClock,
};
use futures_util::future::BoxFuture;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::{Wallet, WalletCreatedEvent};
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, Server, start_one};

const SCHEMA: &str = "orders_eventlog";

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    probe_lines("pg", run(Dialect::Postgres).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    probe_lines("mysql", run(Dialect::MySql).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    probe_lines("mariadb", run(Dialect::MariaDb).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    probe_lines("sqlite", run(Dialect::Sqlite).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_on_one_mysql_server_keep_their_own_events() {
    two_apps_on_one_server(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_on_one_mariadb_server_keep_their_own_events() {
    two_apps_on_one_server(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_an_existing_log_on_postgres() {
    move_an_existing_log(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_an_existing_log_on_mysql() {
    move_an_existing_log(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_an_existing_log_on_mariadb() {
    move_an_existing_log(Dialect::MariaDb).await;
}

/// The database a test's app uses on `server`: its first one.
fn app_database(server: &Server) -> &'static str {
    server.first_database
}

/// A table of the event log as raw SQL names it: `<schema>.<table>`, or `<table>` on SQLite.
fn table(dialect: Dialect, schema: &str, table: &str) -> String {
    if dialect == Dialect::Sqlite {
        table.to_owned()
    } else {
        format!("{schema}.{table}")
    }
}

/// The example's migrations for `dialect`, in a folder of the test's own, with the event tables
/// made in `schema` instead of `eventlog` (the app's own DDL: the example's files keep
/// `eventlog`), and, with `clash`, the app's own `eventlog` schema (a database on MySQL and
/// MariaDB) holding a table `events` of another shape, with one row. SQLite's tables are plain
/// `events` and `event_notifications` whatever the name, so its files are kept as they are.
fn migrations(dialect: Dialect, schema: &str, clash: bool) -> PathBuf {
    static FOLDERS: AtomicU64 = AtomicU64::new(0);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("migrations")
        .join(match dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql => "mysql",
            Dialect::MariaDb => "mariadb",
            Dialect::Sqlite => "sqlite",
        });
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "eventlog-schema-{dialect:?}-{schema}-{}-{}",
        std::process::id(),
        FOLDERS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let mut text = std::fs::read_to_string(&path).unwrap();
        let event_tables = name.starts_with("V0000__") || name.starts_with("V0001__");
        if dialect != Dialect::Sqlite && event_tables {
            text = text.replace("eventlog.", &format!("{schema}.")).replace(
                "IF NOT EXISTS eventlog;",
                &format!("IF NOT EXISTS {schema};"),
            );
        }
        std::fs::write(folder.join(&name), text).unwrap();
    }
    if clash {
        let create = match dialect {
            Dialect::Postgres => "CREATE SCHEMA IF NOT EXISTS eventlog;",
            _ => "CREATE DATABASE IF NOT EXISTS eventlog;",
        };
        std::fs::write(
            folder.join("V0005__the_apps_own_eventlog.sql"),
            format!(
                "{create}\nCREATE TABLE eventlog.events (app_id INT PRIMARY KEY, note VARCHAR(64) \
                 NOT NULL);\nINSERT INTO eventlog.events (app_id, note) VALUES (1, 'the app''s \
                 own row');\n"
            ),
        )
        .unwrap();
    }
    folder
}

async fn migrate(server: &Server, database: &str, folder: &Path) {
    Migrator::builder()
        .with_targets([Migrator::target(GLOBAL, server.config(database))])
        .locations([folder.to_str().unwrap().to_owned()])
        .migrate()
        .await
        .expect("migrations apply");
}

/// The app's config file, as an app writes it: one shard, the event tables in `schema`. Read
/// back with `EkbatanConfig::load`.
fn config_file(server: &Server, database: &str, schema: &str) -> EkbatanConfig {
    let config = server.config(database);
    let url = match server.dialect {
        Dialect::MariaDb => config.url.replacen("mysql://", "mariadb://", 1),
        _ => config.url.clone(),
    };
    let mut login = String::new();
    if let Some(username) = &config.username {
        login += &format!("username = \"{username}\"\n");
    }
    if let Some(password) = &config.password {
        login += &format!("password = \"{password}\"\n");
    }
    let text = format!(
        "[ekbatan]\nnamespace = \"test.eventlog_schema\"\n\n[ekbatan.sharding]\n\
         eventlog_schema = \"{schema}\"\n\n[ekbatan.sharding.default_shard]\ngroup = 0\n\
         member = 0\n\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"global\"\n\n\
         [[ekbatan.sharding.groups.members]]\nmember = 0\n\n\
         [ekbatan.sharding.groups.members.configs.primary_config]\nurl = \"{url}\"\n{login}"
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "eventlog-schema-{:?}-{schema}-{}.toml",
        server.dialect,
        std::process::id()
    ));
    std::fs::write(&path, text).unwrap();
    EkbatanConfig::load(&path).expect("the config file reads")
}

/// Records the wallet of each `WalletCreatedEvent` it is given.
struct Created {
    seen: Arc<Mutex<Vec<String>>>,
}

impl AsyncEventHandler for Created {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "created-recorder".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.seen
            .lock()
            .unwrap()
            .push(envelope.model_id.unwrap_or_default());
        Ok(())
    }
}

fn handlers(seen: &Arc<Mutex<Vec<String>>>) -> EventHandlerRegistry {
    EventHandlerRegistry::builder()
        .with_handler(Created { seen: seen.clone() })
        .build()
        .unwrap()
}

/// Ekbatan's event log, then a failure: the action's events are written, in its transaction,
/// and the action fails after them, so they are rolled back with it.
struct WritesThenFails(SingleTableJsonEventPersister);

impl EventPersister for WritesThenFails {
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
        Box::pin(async move {
            self.0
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
                .await?;
            // Written, and seen inside the transaction.
            let written =
                EventEntityRepository::find_by_action_id(&mut tx.db(), action_event_id).await?;
            assert_eq!(written.len(), 1, "the event is in the transaction");
            Err(Error::Unexpected("fails after its events".to_owned()))
        })
    }
}

fn executor(
    registry: &AsyncDatabaseRegistry,
    event_persister: Option<Arc<dyn EventPersister>>,
) -> AsyncActionExecutor {
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let mut builder = AsyncActionExecutor::builder()
        .namespace("test.eventlog_schema")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets)
                .build(),
        );
    if let Some(event_persister) = event_persister {
        builder = builder.event_persister(event_persister);
    }
    builder.build().unwrap()
}

async fn create_wallet(executor: &AsyncActionExecutor) -> Result<Wallet, Error> {
    executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
}

/// Writes, fans out and handles with the event tables in `orders_eventlog`, read from a config
/// file; returns the PROBE lines.
async fn run(dialect: Dialect) -> Vec<String> {
    let server = start_one(dialect).await;
    let database = app_database(&server);
    let clash = dialect != Dialect::Sqlite;
    migrate(&server, database, &migrations(dialect, SCHEMA, clash)).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");

    let config = config_file(&server, database, SCHEMA);
    let sharding = config.sharding.expect("a sharding section");
    assert_eq!(sharding.eventlog_schema, SCHEMA);
    let registry = AsyncDatabaseRegistry::from_sharding_config(&sharding).unwrap();
    assert_eq!(registry.eventlog_schema(), SCHEMA);
    assert_eq!(registry.primary(GLOBAL).unwrap().eventlog_schema(), SCHEMA);

    // An action: its event goes to the named schema, in the action's transaction.
    let wallet = create_wallet(&executor(&registry, None)).await.unwrap();
    let wallet_id = wallet.id().to_string();
    let events = table(dialect, SCHEMA, "events");
    let notifications = table(dialect, SCHEMA, "event_notifications");
    let count = |sql: String| {
        let server = &server;
        async move { server.numbers(database, &sql).await[0] }
    };
    assert_eq!(count(format!("SELECT COUNT(*) FROM {events}")).await, 1);
    let read_back = EventEntityRepository::find_all(&mut registry.primary(GLOBAL).unwrap())
        .await
        .unwrap();
    assert_eq!(read_back.len(), 1);
    assert_eq!(read_back[0].model_id.as_deref(), Some(wallet_id.as_str()));
    say("an action's event is written in the named schema");

    // A rolled-back action: its event was written in the transaction and is gone with it.
    let failed = create_wallet(&executor(
        &registry,
        Some(Arc::new(WritesThenFails(
            SingleTableJsonEventPersister::new(),
        ))),
    ))
    .await;
    assert!(matches!(failed, Err(Error::Unexpected(_))), "{failed:?}");
    let events_in_custom = count(format!("SELECT COUNT(*) FROM {events}")).await;
    assert_eq!(events_in_custom, 1, "the rolled-back action left no event");
    let rolled_back = events_in_custom - 1;
    say("a rolled-back action leaves no event");

    // Fan-out and handling, in the named schema.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let fanout = EventFanoutJob::new(registry.clone(), handlers(&seen));
    let handling = EventHandlingJob::new(registry.clone(), handlers(&seen));
    assert!(fanout.drain_one_round().await.unwrap());
    assert!(!fanout.drain_one_round().await.unwrap());
    let notifications_in_custom = count(format!("SELECT COUNT(*) FROM {notifications}")).await;
    assert_eq!(notifications_in_custom, 1);
    assert!(handling.drain_one_round().await.unwrap());
    assert_eq!(*seen.lock().unwrap(), std::slice::from_ref(&wallet_id));
    let rows = EventNotificationRepository::find_all(&mut registry.primary(GLOBAL).unwrap())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, EventNotificationState::Succeeded);
    let state = server
        .texts(database, &format!("SELECT state FROM {notifications}"))
        .await;
    assert_eq!(state, ["SUCCEEDED"]);
    let delivered = server
        .texts(
            database,
            &format!("SELECT COUNT(*) FROM {events} WHERE delivered = TRUE"),
        )
        .await;
    assert_eq!(delivered, ["1"]);
    say("fan-out and handling read and write the named schema");

    let mut lines = Vec::new();
    let db = match dialect {
        Dialect::Postgres => "pg",
        Dialect::MySql => "mysql",
        Dialect::MariaDb => "mariadb",
        Dialect::Sqlite => "sqlite",
    };
    if clash {
        // The app's own `eventlog.events`: its one row, as written.
        let own = server
            .rows(database, "SELECT app_id, note FROM eventlog.events")
            .await;
        let untouched = own
            == [vec![
                Some("1".to_owned()),
                Some("the app's own row".to_owned()),
            ]];
        assert!(untouched, "{own:?}");
        say("the app's own eventlog.events is untouched");
        lines.push(format!("PROBE {db}.events_in_custom: {events_in_custom}"));
        lines.push(format!(
            "PROBE {db}.events_in_eventlog_app_table_untouched: {}",
            if untouched { "yes" } else { "no" }
        ));
        lines.push(format!(
            "PROBE {db}.rolled_back_action_events: {rolled_back}"
        ));
        lines.push(format!(
            "PROBE {db}.notifications_in_custom: {notifications_in_custom}"
        ));
    } else {
        // SQLite: one file, no schema attached; the rows are in its plain tables.
        let attached = server
            .texts(database, "SELECT name FROM pragma_database_list")
            .await;
        assert_eq!(attached, ["main"]);
        say("SQLite: the rows are in the app file's plain events tables");
        // The same words as Python's lines.
        lines.push(format!(
            "PROBE {db}.events_in_file_table: {events_in_custom}"
        ));
        lines.push(format!(
            "PROBE {db}.events_in_eventlog_app_table_untouched: n/a (SQLite has no eventlog)"
        ));
        lines.push(format!(
            "PROBE {db}.rolled_back_action_events: {rolled_back}"
        ));
        lines.push(format!(
            "PROBE {db}.notifications_in_file_table: {notifications_in_custom}"
        ));
    }
    lines.push(format!("PROBE {db}.notification_state: {}", state[0]));
    lines
}

/// Two apps on one MySQL or MariaDB server, each in its own database with its own event tables'
/// name: neither's fan-out sees the other's events. With both left at `eventlog` they would
/// share one `eventlog` database, as it belongs to the server, not to an app.
async fn two_apps_on_one_server(dialect: Dialect) {
    let server = start_one(dialect).await;
    let apps = [
        ("wallet_a", "wallet_a_eventlog"),
        ("wallet_b", "wallet_b_eventlog"),
    ];
    let mut registries = Vec::new();
    for (database, schema) in apps {
        server
            .run_sql(
                server.first_database,
                &format!("CREATE DATABASE {database}"),
            )
            .await;
        migrate(&server, database, &migrations(dialect, schema, false)).await;
        // Set in code this time, on the layout.
        let layout = ShardingConfig {
            eventlog_schema: schema.to_owned(),
            ..ShardingConfig::single(server.config(database))
        };
        registries.push(AsyncDatabaseRegistry::from_sharding_config(&layout).unwrap());
    }
    let mut wallets = Vec::new();
    for registry in &registries {
        wallets.push(
            create_wallet(&executor(registry, None))
                .await
                .unwrap()
                .id()
                .to_string(),
        );
    }
    for (index, ((database, schema), registry)) in apps.iter().zip(&registries).enumerate() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        EventFanoutJob::new(registry.clone(), handlers(&seen))
            .drain_one_round()
            .await
            .unwrap();
        EventHandlingJob::new(registry.clone(), handlers(&seen))
            .drain_one_round()
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [wallets[index].clone()],
            "{database}"
        );
        let model_ids = server
            .texts(database, &format!("SELECT model_id FROM {schema}.events"))
            .await;
        assert_eq!(model_ids, [wallets[index].clone()], "{database}");
        let handled = server
            .texts(
                database,
                &format!("SELECT state FROM {schema}.event_notifications"),
            )
            .await;
        assert_eq!(handled, ["SUCCEEDED"], "{database}");
    }
    let shared = server
        .texts(
            server.first_database,
            "SELECT schema_name FROM information_schema.schemata WHERE schema_name = 'eventlog'",
        )
        .await;
    assert!(shared.is_empty(), "{shared:?}");
    println!("[{dialect:?}] two apps on one server keep their own events");
}

/// The indexes of the two event tables in `schema`.
async fn event_table_indexes(server: &Server, database: &str, schema: &str) -> i64 {
    let sql = match server.dialect {
        Dialect::Postgres => format!(
            "SELECT COUNT(*) FROM pg_indexes WHERE schemaname = '{schema}' \
             AND tablename IN ('events', 'event_notifications')"
        ),
        _ => format!(
            "SELECT COUNT(DISTINCT table_name, index_name) FROM information_schema.statistics \
             WHERE table_schema = '{schema}' AND table_name IN ('events', 'event_notifications')"
        ),
    };
    server.numbers(database, &sql).await[0]
}

/// Moving an event log that has rows to a new name, in the docs' words
/// (docs/reference/tables.md, "Another schema name"): the SQL of the app's new migration.
const MOVE_ON_POSTGRES: &str = "CREATE SCHEMA IF NOT EXISTS orders_eventlog;
ALTER TABLE eventlog.events SET SCHEMA orders_eventlog;
ALTER TABLE eventlog.event_notifications SET SCHEMA orders_eventlog;
";

/// The same on MySQL and MariaDB.
const MOVE_ON_MYSQL: &str = "CREATE DATABASE IF NOT EXISTS orders_eventlog;
RENAME TABLE eventlog.events TO orders_eventlog.events,
             eventlog.event_notifications TO orders_eventlog.event_notifications;
";

/// A table of the app's own in `eventlog`, which the move leaves where it is.
const APP_TABLE: &str = "CREATE TABLE eventlog.app_notes (app_id INT PRIMARY KEY, note \
                         VARCHAR(64) NOT NULL);\nINSERT INTO eventlog.app_notes (app_id, note) \
                         VALUES (1, 'stays');\n";

#[test]
fn the_move_runs_the_docs_sql_word_for_word() {
    let docs = include_str!("../../docs/reference/tables.md");
    for sql in [MOVE_ON_POSTGRES, MOVE_ON_MYSQL] {
        // A code block in the steps' list, so indented by three.
        let block: String = sql.lines().map(|line| format!("   {line}\n")).collect();
        assert!(
            docs.contains(&format!("   ```sql\n{block}   ```\n")),
            "docs/reference/tables.md has no block:\n{block}"
        );
    }
}

fn migrator(server: &Server, database: &str, folder: &Path) -> ekbatan::migration::MigratorBuilder {
    Migrator::builder()
        .with_targets([Migrator::target(GLOBAL, server.config(database))])
        .locations([folder.to_str().unwrap().to_owned()])
}

/// A registry on `database` with the event tables in `schema`, set in code.
fn registry_named(server: &Server, database: &str, schema: &str) -> AsyncDatabaseRegistry {
    AsyncDatabaseRegistry::from_sharding_config(&ShardingConfig::single(server.config(database)))
        .unwrap()
        .with_eventlog_schema(schema)
        .unwrap()
}

/// One action, fanned out and handled under `registry`'s name: its wallet's id.
async fn one_handled_action(registry: &AsyncDatabaseRegistry) -> String {
    let wallet = create_wallet(&executor(registry, None))
        .await
        .unwrap()
        .id()
        .to_string();
    let seen = Arc::new(Mutex::new(Vec::new()));
    assert!(
        EventFanoutJob::new(registry.clone(), handlers(&seen))
            .drain_one_round()
            .await
            .unwrap()
    );
    assert!(
        EventHandlingJob::new(registry.clone(), handlers(&seen))
            .drain_one_round()
            .await
            .unwrap()
    );
    assert_eq!(*seen.lock().unwrap(), std::slice::from_ref(&wallet));
    wallet
}

/// The two event tables, with `indexes` indexes, are in `orders_eventlog` and not in `eventlog`,
/// where the app's own table still is.
async fn moved(server: &Server, database: &str, indexes: i64) {
    assert_eq!(event_table_indexes(server, database, SCHEMA).await, indexes);
    assert_eq!(event_table_indexes(server, database, "eventlog").await, 0);
    let tables = |schema: &str| {
        format!(
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = '{schema}' \
             AND table_name IN ('events', 'event_notifications')"
        )
    };
    assert_eq!(server.numbers(database, &tables(SCHEMA)).await, [2]);
    assert_eq!(server.numbers(database, &tables("eventlog")).await, [0]);
    let own = server
        .rows(database, "SELECT app_id, note FROM eventlog.app_notes")
        .await;
    assert_eq!(own, [vec![Some("1".to_owned()), Some("stays".to_owned())]]);
}

/// Moving an event log that has rows to a new name as the docs say: a new migration of the
/// app's own with the docs' SQL, run by the migrator. On the database that has the log, the two
/// tables move with their rows and indexes, the app's own table in `eventlog` stays, and the app
/// runs on under the new name. On MySQL and MariaDB a failed rename is recorded as failed and,
/// after `repair()`, runs again without stopping on the database the first try made. A new
/// database, migrated from the first file through the move, ends the same.
async fn move_an_existing_log(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let server = start_one(dialect).await;
    let database = app_database(&server);

    // An app on the default name, with a table of its own in `eventlog`, and a handled event.
    let folder = migrations(dialect, "eventlog", false);
    std::fs::write(
        folder.join("V0005__the_apps_own_table_in_eventlog.sql"),
        APP_TABLE,
    )
    .unwrap();
    migrate(&server, database, &folder).await;
    let first = one_handled_action(&registry_named(&server, database, "eventlog")).await;
    let indexes = event_table_indexes(&server, database, "eventlog").await;
    assert!(indexes >= 4, "{indexes} indexes");

    // The next release: the move, in a new migration.
    let move_sql = match dialect {
        Dialect::Postgres => MOVE_ON_POSTGRES,
        _ => MOVE_ON_MYSQL,
    };
    let move_file = folder.join("V0006__move_the_event_log.sql");
    if dialect == Dialect::Postgres {
        std::fs::write(&move_file, move_sql).unwrap();
    } else {
        // A rename that fails: a typo in the second table's name. RENAME TABLE moves nothing,
        // but the database the statement before it made stays: MySQL and MariaDB can't roll
        // back DDL.
        let typo = move_sql.replace(
            "eventlog.event_notifications TO",
            "eventlog.event_notificatons TO",
        );
        assert_ne!(typo, move_sql);
        std::fs::write(&move_file, typo).unwrap();
        let failed = migrator(&server, database, &folder)
            .migrate()
            .await
            .unwrap_err()
            .to_string();
        say(&format!("the rename with a typo fails: {failed}"));
        let made = server
            .numbers(
                database,
                &format!(
                    "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = \
                     '{SCHEMA}'"
                ),
            )
            .await;
        assert_eq!(made, [1], "the new database has already been created");
        assert_eq!(
            event_table_indexes(&server, database, "eventlog").await,
            indexes,
            "nothing moved"
        );
        // The cause fixed, migrating again is refused: the run is recorded as failed.
        std::fs::write(&move_file, move_sql).unwrap();
        let refused = migrator(&server, database, &folder)
            .migrate()
            .await
            .unwrap_err()
            .to_string();
        say(&format!("migrating again, before repair(): {refused}"));
        assert!(refused.contains("failed migration"), "{refused}");
        let repaired = migrator(&server, database, &folder).repair().await.unwrap();
        say(&format!("repair(): {:?}", repaired[0].repair_actions));
    }
    migrate(&server, database, &folder).await;
    moved(&server, database, indexes).await;
    let rows = server
        .texts(
            database,
            &format!("SELECT model_id FROM {SCHEMA}.events WHERE delivered = TRUE"),
        )
        .await;
    assert_eq!(rows, std::slice::from_ref(&first));
    let handled = server
        .texts(
            database,
            &format!("SELECT state FROM {SCHEMA}.event_notifications"),
        )
        .await;
    assert_eq!(handled, ["SUCCEEDED"]);
    say(
        "the move's migration: the two tables moved with their rows and indexes; the app's own table stayed",
    );

    // The app, now on the new name, finds the old rows and runs on.
    let after = registry_named(&server, database, SCHEMA);
    let old_rows = EventEntityRepository::find_all(&mut after.primary(GLOBAL).unwrap())
        .await
        .unwrap();
    assert_eq!(old_rows.len(), 1);
    one_handled_action(&after).await;
    let states = server
        .texts(
            database,
            &format!("SELECT state FROM {SCHEMA}.event_notifications"),
        )
        .await;
    assert_eq!(states, ["SUCCEEDED", "SUCCEEDED"]);
    say("the app runs on under the new name");
    drop(after);
    drop(server);

    // A database the migrations build later (a new environment, CI, tests) ends the same.
    let server = start_one(dialect).await;
    let database = app_database(&server);
    migrate(&server, database, &folder).await;
    moved(&server, database, indexes).await;
    one_handled_action(&registry_named(&server, database, SCHEMA)).await;
    say("a new database migrated through the move ends the same");
}

/// Writes `lines` to `$EVENTLOG_SCHEMA_TWINS_OUT/rust.<db>.txt` when the folder is named.
fn probe_lines(db: &str, lines: Vec<String>) {
    for line in &lines {
        println!("{line}");
    }
    if let Some(folder) = std::env::var_os("EVENTLOG_SCHEMA_TWINS_OUT") {
        let path = Path::new(&folder).join(format!("rust.{db}.txt"));
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }
}

/// The lines of the twin check that need no database: the name rule's message, the names it
/// refuses, the name read from a real config file, and the default.
#[test]
fn twin_lines_without_a_database() {
    let refused = ["Orders", "orders-log", "1x", "", &"a".repeat(64)];
    let message = |name: &str| {
        let layout = ShardingConfig {
            eventlog_schema: name.to_owned(),
            ..ShardingConfig::single(ekbatan::DataSourceConfig::new(
                Dialect::Postgres,
                "postgres://localhost:5432/wallet",
                1,
            ))
        };
        match layout.validate() {
            Err(Error::Config(message)) => message,
            other => panic!("{name:?} is refused: {other:?}"),
        }
    };
    let shown: Vec<String> = refused
        .iter()
        .map(|name| match name.len() {
            0 => {
                message(name);
                "<empty>".to_owned()
            }
            64 => {
                message(name);
                "<64 chars>".to_owned()
            }
            _ => {
                message(name);
                (*name).to_owned()
            }
        })
        .collect();
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("eventlog-schema-twin-{}.yaml", std::process::id()));
    std::fs::write(
        &path,
        "ekbatan:\n  sharding:\n    eventlog-schema: orders_eventlog\n    default-shard:\n      \
         group: 0\n      member: 0\n    groups:\n      - group: 0\n        name: global\n        \
         members:\n          - member: 0\n            configs:\n              primary-config:\n\
         \x20               url: \"postgres://localhost:5432/wallet\"\n",
    )
    .unwrap();
    let read = EkbatanConfig::load(&path).unwrap().sharding.unwrap();
    let default = ShardingConfig::single(ekbatan::DataSourceConfig::new(
        Dialect::Postgres,
        "postgres://localhost:5432/wallet",
        1,
    ));
    let lines = vec![
        format!("PROBE validate.message: {}", message("Orders")),
        format!("PROBE validate.refused: {}", shown.join(", ")),
        format!("PROBE config.eventlog_schema: {}", read.eventlog_schema),
        format!("PROBE default.eventlog_schema: {}", default.eventlog_schema),
    ];
    assert_eq!(
        lines[0],
        "PROBE validate.message: eventlog_schema must be 1 to 63 lowercase letters, digits or \
         underscores, not starting with a digit; got 'Orders'"
    );
    assert_eq!(read.eventlog_schema, "orders_eventlog");
    assert_eq!(default.eventlog_schema, "eventlog");
    probe_lines("common", lines);
}
