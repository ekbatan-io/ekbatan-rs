//! Java's migrator tests that Rust's own tests did not cover case for case:
//! `FlywayMigratorConnectionIntegrationTest` and `FlywayMigratorLogsIntegrationTest`
//! (ekbatan-integration-tests, postgres-sharded), and the cases of `FlywayMigratorTest` and
//! `FlywayMigratorLogContextTest` (ekbatan-flyway) Rust had no test for.
//!
//! One PostgreSQL 17 of this file's own, with a password of its own: the refused logins are
//! counted in the server's log, which the common helpers don't hand over. Java's two shards are
//! two databases on it, each shard's schema `public`, the case Flyway's own lines cannot tell
//! apart. Java's MDC is the migrator's `tracing` span here: every line logged while a target
//! migrates carries its `ekbatanShard` and `ekbatanTarget`. Every `tracing` line, from every
//! crate at every level (TRACE included), is searched for the password, fields and spans
//! included. Lines a crate writes through the `log` crate instead (tokio-postgres's) are not
//! seen: taking them needs a dependency this crate doesn't have.
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber. Run it with
//! `--test-threads=1`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use ekbatan::migration::Migrator;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error, ShardIdentifier,
};
use serde_json::json;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Instrument, Level, Metadata, Subscriber};

const SECRET: &str = "Zq7-migrator-rust-pw";
const WRONG: &str = "Wr0ng-Zq7-migrator-rust-pw";
const KEY_SECRET: &str = "K3y-Zq7-migrator-rust-pw";

// ------------------------------------------------------------------ the log

/// One line: its level, the module that logged it, its message, every field of it and of the
/// spans it was logged in as text, and the migrator's two fields from the innermost span that
/// has them.
#[derive(Clone, Debug)]
struct Line {
    level: Level,
    module: String,
    message: String,
    everything: String,
    shard: Option<String>,
    target: Option<String>,
}

#[derive(Clone, Default)]
struct SpanFields {
    everything: String,
    shard: Option<String>,
    target: Option<String>,
}

static LINES: Mutex<Vec<Line>> = Mutex::new(Vec::new());
static SPANS: Mutex<Option<HashMap<u64, SpanFields>>> = Mutex::new(None);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct Fields {
    message: String,
    everything: String,
    shard: Option<String>,
    target: Option<String>,
}

impl Fields {
    fn take(&mut self, name: &str, text: String) {
        self.everything += &format!(" {name}={text}");
        match name {
            "message" => self.message = text,
            "ekbatanShard" => self.shard = Some(text),
            "ekbatanTarget" => self.target = Some(text),
            _ => {}
        }
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.take(field.name(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.take(field.name(), value.to_owned());
    }
}

struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = self.next_span.fetch_add(1, Ordering::Relaxed) + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        SPANS
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(
                id,
                SpanFields {
                    everything: fields.everything,
                    shard: fields.shard,
                    target: fields.target,
                },
            );
        Id::from_u64(id)
    }

    fn record(&self, id: &Id, values: &Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(span) = SPANS
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|spans| spans.get_mut(&id.into_u64()))
        {
            span.everything += &fields.everything;
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let entered = ENTERED.with(|entered| entered.borrow().clone());
        let (innermost, spans_text) = {
            let spans = SPANS.lock().unwrap();
            let found: Vec<SpanFields> = entered
                .iter()
                .filter_map(|id| spans.as_ref().and_then(|spans| spans.get(id)).cloned())
                .collect();
            let innermost = found.iter().rev().find(|f| f.target.is_some()).cloned();
            let text: String = found.iter().map(|f| f.everything.clone()).collect();
            (innermost, text)
        };
        LINES.lock().unwrap().push(Line {
            level: *event.metadata().level(),
            module: event.metadata().target().to_owned(),
            message: fields.message,
            everything: fields.everything + &spans_text,
            shard: innermost.as_ref().and_then(|f| f.shard.clone()),
            target: innermost.and_then(|f| f.target),
        });
    }

    fn enter(&self, id: &Id) {
        ENTERED.with(|entered| entered.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, id: &Id) {
        ENTERED.with(|entered| {
            let mut entered = entered.borrow_mut();
            if let Some(at) = entered.iter().rposition(|e| *e == id.into_u64()) {
                entered.remove(at);
            }
        });
    }
}

fn observe() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
}

/// The lines logged since the last call.
fn drain() -> Vec<Line> {
    std::mem::take(&mut *LINES.lock().unwrap())
}

/// No line, in any part, carries any of `secrets`.
fn none_carries(lines: &[Line], secrets: &[&str]) {
    for line in lines {
        for secret in secrets {
            assert!(
                !line.everything.contains(secret) && !line.message.contains(secret),
                "a line shows a secret: {line:?}"
            );
        }
    }
}

// ------------------------------------------------------------------ the server

struct Server {
    port: u16,
    container: ContainerAsync<Postgres>,
}

impl Server {
    async fn start() -> Server {
        let container = Postgres::default()
            .with_user("app")
            .with_password(SECRET)
            .with_db_name("connect_tests")
            .with_tag("17-alpine")
            .with_env_var("TZ", "UTC")
            .start()
            .await
            .expect("PostgreSQL starts");
        let port = container.get_host_port_ipv4(5432).await.unwrap();
        Server { port, container }
    }

    fn url(&self, database: &str) -> String {
        format!("postgres://127.0.0.1:{}/{database}", self.port)
    }

    fn config(&self, database: &str, password: &str) -> DataSourceConfig {
        DataSourceConfig {
            username: Some("app".to_owned()),
            password: Some(password.to_owned()),
            ..DataSourceConfig::new(Dialect::Postgres, self.url(database), 2)
        }
    }

    /// A plain session, outside Ekbatan.
    async fn session(&self, database: &str) -> tokio_postgres::Client {
        let (client, connection) = tokio_postgres::connect(
            &format!(
                "host=127.0.0.1 port={} user=app password={SECRET} dbname={database}",
                self.port
            ),
            tokio_postgres::NoTls,
        )
        .await
        .unwrap();
        tokio::spawn(connection);
        client
    }

    async fn create_database(&self, name: &str) {
        self.session("connect_tests")
            .await
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .await
            .unwrap();
    }

    /// Refused logins PostgreSQL has logged so far.
    async fn refused_logins(&self) -> usize {
        let log = self.container.stderr_to_vec().await.unwrap();
        String::from_utf8_lossy(&log)
            .lines()
            .filter(|line| line.contains("password authentication failed"))
            .count()
    }

    /// Refused logins logged since `before`, waiting for at least `expected` to arrive, and for
    /// any late one past them.
    async fn refused_logins_since(&self, before: usize, expected: usize) -> usize {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.refused_logins().await - before < expected && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.refused_logins().await - before
    }

    /// Client connections other than the asking one, each as its application name and state,
    /// once closed ones have had time to go.
    async fn other_connections(&self) -> Vec<String> {
        let session = self.session("connect_tests").await;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let found: Vec<String> = session
                .query(
                    "SELECT application_name, state FROM pg_stat_activity \
                     WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()",
                    &[],
                )
                .await
                .unwrap()
                .iter()
                .map(|row| {
                    format!(
                        "{} ({})",
                        row.get::<_, Option<String>>(0).unwrap_or_default(),
                        row.get::<_, Option<String>>(1).unwrap_or_default()
                    )
                })
                .collect();
            if found.is_empty() || Instant::now() > deadline {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// A folder of migration files of its own.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("migrator-ported-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

/// Java's `layout(global, mexico)`: group 0 `global`, group 1 `mexico`, one unnamed member each.
fn layout(global: &DataSourceConfig, mexico: &DataSourceConfig) -> ekbatan::ShardingConfig {
    let member = |config: &DataSourceConfig| {
        json!({ "member": 0, "configs": { "primary-config": {
            "url": config.url,
            "username": config.username,
            "password": config.password,
        }}})
    };
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": 0, "member": 0 },
        "groups": [
            { "group": 0, "name": "global", "members": [member(global)] },
            { "group": 1, "name": "mexico", "members": [member(mexico)] },
        ]
    }}});
    EkbatanConfig::from_tree_with_env(&tree, &|_| None)
        .unwrap()
        .sharding
        .unwrap()
}

/// Every error in `error`'s chain, as Display and Debug.
fn chain_of(error: &(dyn std::error::Error + 'static)) -> String {
    let mut chain = format!("{error}\n{error:?}\n");
    let mut cause = error.source();
    while let Some(inner) = cause {
        chain += &format!("{inner}\n{inner:?}\n");
        cause = inner.source();
    }
    chain
}

// ------------------------------------------------------------------ on PostgreSQL

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    observe();
    let server = Server::start().await;

    // FlywayMigratorConnectionIntegrationTest
    the_url_overload_refuses_a_url_that_carries_a_password(&server).await;
    a_migration_leaves_no_connection_open(&server).await;
    a_refused_login_fails_at_the_first_attempt_and_says_why(&server).await;

    // FlywayMigratorLogsIntegrationTest
    every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password(&server).await;
    a_refused_login_neither_logs_nor_throws_the_password_it_tried(&server).await;
    a_missing_username_is_warned_about_without_repeating_the_url(&server).await;
    the_application_pool_logs_neither_the_password_nor_a_driver_secret(&server).await;

    // Everything logged in this run, at every level, from every test above.
    none_carries(&drain(), &[SECRET, WRONG, KEY_SECRET]);
}

/// Rust has no URL overload: the URL goes in the config, which refuses one carrying the
/// password, before anything connects, without repeating the URL.
async fn the_url_overload_refuses_a_url_that_carries_a_password(server: &Server) {
    println!("case: the_url_overload_refuses_a_url_that_carries_a_password");
    let location = folder(
        "url_password",
        &[(
            "V1__runs.sql",
            "CREATE TABLE runs (id BIGSERIAL PRIMARY KEY);",
        )],
    );
    let before = server.refused_logins().await;
    let config = DataSourceConfig {
        url: format!(
            "{}?sslmode=disable&password={SECRET}",
            server.url("connect_tests")
        ),
        ..server.config("connect_tests", SECRET)
    };
    let refused = Migrator::migrate(&config, [location]).await.unwrap_err();
    let shown = format!("{refused}\n{refused:?}");
    println!("  Rust: {refused}");
    assert!(matches!(refused, Error::Config(_)), "{refused:?}");
    assert!(shown.contains("carries the login password"), "{shown}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(!shown.contains(&server.url("connect_tests")), "{shown}");
    assert_eq!(server.refused_logins().await, before);
    assert!(server.other_connections().await.is_empty());
}

async fn a_migration_leaves_no_connection_open(server: &Server) {
    println!("case: a_migration_leaves_no_connection_open");
    server.create_database("left_open").await;
    let location = folder(
        "left_open",
        &[(
            "V1__runs.sql",
            "CREATE TABLE runs (id BIGSERIAL PRIMARY KEY);",
        )],
    );

    let result = Migrator::migrate(&server.config("left_open", SECRET), [location])
        .await
        .unwrap();

    assert_eq!(result.migrations_executed, 1);
    let left = server.other_connections().await;
    println!("  connections left: {left:?}");
    assert!(left.is_empty(), "{left:?}");
}

async fn a_refused_login_fails_at_the_first_attempt_and_says_why(server: &Server) {
    println!("case: a_refused_login_fails_at_the_first_attempt_and_says_why");
    let location = folder(
        "refused",
        &[(
            "V1__runs.sql",
            "CREATE TABLE runs (id BIGSERIAL PRIMARY KEY);",
        )],
    );
    let before = server.refused_logins().await;
    let started = Instant::now();

    let refused = Migrator::migrate(&server.config("connect_tests", WRONG), [location])
        .await
        .unwrap_err();

    // At once.
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    let chain = chain_of(&refused);
    println!("  Rust ({took:?}): {refused}");
    assert!(chain.contains("password authentication failed"), "{chain}");
    // After a single attempt.
    assert_eq!(server.refused_logins_since(before, 1).await, 1);
    // Nothing returned carries the password it tried.
    assert!(!chain.contains(WRONG), "{chain}");
}

async fn every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password(
    server: &Server,
) {
    println!(
        "case: every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password"
    );
    server.create_database("global_logs").await;
    server.create_database("mexico_logs").await;
    let location = folder(
        "logs",
        &[
            (
                "V1__runs.sql",
                "CREATE TABLE runs (id BIGSERIAL PRIMARY KEY);",
            ),
            (
                "V2__more.sql",
                "CREATE TABLE more_runs (id BIGSERIAL PRIMARY KEY);",
            ),
        ],
    );
    let global = server.config("global_logs", SECRET);
    let mexico = server.config("mexico_logs", SECRET);
    drain();

    let results = Migrator::builder()
        .with_sharding_config(&layout(&global, &mexico))
        .locations([location])
        .migrate()
        .await
        .unwrap();
    let lines = drain();

    // Each migration applied was logged with its own shard and target, as Java's MDC.
    let applied = results[0].migrations_executed;
    assert_eq!(applied, 2);
    let seen: Vec<String> = lines
        .iter()
        .filter(|line| {
            line.message
                .starts_with("Migrating schema \"public\" to version")
        })
        .map(|line| {
            format!(
                "{} {}",
                line.shard.as_deref().unwrap_or("-"),
                line.target.as_deref().unwrap_or("-")
            )
        })
        .collect();
    println!("  each migration's line carried: {seen:?}");
    assert_eq!(seen.len(), applied * 2);
    assert!(seen[..applied].iter().all(|s| s == "0:0 global/member-0"));
    assert!(seen[applied..].iter().all(|s| s == "1:0 mexico/member-0"));
    // Every line of the migrator's, from the first to the last, in its target's span.
    for line in lines
        .iter()
        .filter(|l| l.module.starts_with("ekbatan::migration"))
    {
        assert!(line.target.is_some(), "{line:?}");
    }
    // A plain log says where each shard starts and ends.
    let messages: Vec<&str> = lines.iter().map(|l| l.message.as_str()).collect();
    for wanted in [
        "Migrating global/member-0 (0:0)",
        "global/member-0 (0:0) is at version 2 (2 applied)",
        "Migrating mexico/member-0 (1:0)",
        "mexico/member-0 (1:0) is at version 2 (2 applied)",
    ] {
        assert!(messages.contains(&wanted), "{wanted}: {messages:#?}");
    }
    // The spans are left as they were found: a line after carries none.
    tracing::info!("after the migration");
    let after = drain();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].target, None);
    // Differs: Java's "Database: jdbc:postgresql:******** (...)" and Hikari's lines. Rust's
    // database line gives its own URL form's scheme (FLYWAY-LEDGER W2), and there is no Hikari.
    let database = messages
        .iter()
        .find(|m| m.starts_with("Database: "))
        .unwrap();
    println!("  Rust: {database}");
    assert!(database.starts_with("Database: postgres://******** (PostgreSQL "));
    assert!(!lines.iter().any(|l| l.module.contains("hikari")));
    println!(
        "  {} lines logged, at these levels: {:?}",
        lines.len(),
        levels(&lines)
    );
    none_carries(&lines, &[SECRET, KEY_SECRET]);
}

async fn a_refused_login_neither_logs_nor_throws_the_password_it_tried(server: &Server) {
    println!("case: a_refused_login_neither_logs_nor_throws_the_password_it_tried");
    let location = folder(
        "refused_logs",
        &[(
            "V1__runs.sql",
            "CREATE TABLE runs (id BIGSERIAL PRIMARY KEY);",
        )],
    );
    let global = server.config("global_logs", WRONG);
    let mexico = server.config("mexico_logs", WRONG);
    drain();

    let refused = Migrator::builder()
        .with_sharding_config(&layout(&global, &mexico))
        .locations([location])
        .migrate()
        .await
        .unwrap_err();
    let lines = drain();

    let messages: Vec<(Level, &str)> = lines
        .iter()
        .map(|l| (l.level, l.message.as_str()))
        .collect();
    println!("  Rust: {messages:?}");
    assert!(messages.contains(&(Level::ERROR, "Migrating global/member-0 (0:0) failed")));
    assert!(messages.contains(&(
        Level::ERROR,
        "Stopped at global/member-0 (0:0); already migrated: []"
    )));
    none_carries(&lines, &[WRONG, KEY_SECRET]);
    assert!(!chain_of(&refused).contains(WRONG));
}

async fn a_missing_username_is_warned_about_without_repeating_the_url(server: &Server) {
    println!("case: a_missing_username_is_warned_about_without_repeating_the_url");
    let nobody = DataSourceConfig {
        username: None,
        ..server.config("connect_tests", SECRET)
    };
    drain();

    ConnectionProvider::from_config(&nobody)
        .unwrap()
        .close()
        .await;
    let lines = drain();

    let warnings: Vec<&Line> = lines
        .iter()
        .filter(|l| l.level == Level::WARN && l.module.starts_with("ekbatan"))
        .collect();
    println!(
        "  Rust: {:?}",
        warnings.iter().map(|l| &l.message).collect::<Vec<_>>()
    );
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("No username is configured"));
    assert!(
        !warnings[0]
            .everything
            .contains(&server.url("connect_tests"))
    );
    none_carries(&lines, &[SECRET]);
}

/// Differs: Java searches Hikari's DEBUG dump of its whole configuration; Rust's pool writes no
/// dump, and refuses `sslpassword` among a PostgreSQL connection's settings (it reads no
/// encrypted client key), without repeating its value.
async fn the_application_pool_logs_neither_the_password_nor_a_driver_secret(server: &Server) {
    println!("case: the_application_pool_logs_neither_the_password_nor_a_driver_secret");
    let with_key_password = DataSourceConfig {
        data_source_properties: vec![("sslpassword".to_owned(), KEY_SECRET.to_owned())],
        ..server.config("connect_tests", SECRET)
    };
    drain();
    let Err(refused) = ConnectionProvider::from_config(&with_key_password) else {
        panic!("sslpassword is refused");
    };
    println!("  Rust, sslpassword: {refused}");
    assert!(!chain_of(&refused).contains(KEY_SECRET));

    let config = server.config("connect_tests", SECRET);
    let pool = ConnectionProvider::from_config(&config).unwrap();
    let held = pool.acquire().await.unwrap();
    drop(held);
    pool.close().await;
    let lines = drain();

    println!(
        "  {} lines logged, at these levels: {:?}",
        lines.len(),
        levels(&lines)
    );
    none_carries(&lines, &[SECRET, KEY_SECRET]);
}

fn levels(lines: &[Line]) -> Vec<String> {
    let mut levels: Vec<String> = lines.iter().map(|l| l.level.to_string()).collect();
    levels.sort();
    levels.dedup();
    levels
}

// ------------------------------------------------------------------ no database

/// FlywayMigratorTest.
#[test]
fn should_build_targets_from_sharding_config_in_group_member_order() {
    println!("case: should_build_targets_from_sharding_config_in_group_member_order");
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": 0, "member": 0 },
        "groups": [
            { "group": 0, "name": "global", "members": [{ "member": 0, "name": "eu", "configs": {
                "primary-config": { "url": "postgres://global:5432/wallet", "username": "app",
                                    "password": "secret" } } }] },
            { "group": 1, "name": "mexico", "members": [{ "member": 0, "configs": {
                "primary-config": { "url": "postgres://mexico:5432/wallet", "username": "app",
                                    "password": "secret" } } }] },
        ]
    }}});
    let sharding = EkbatanConfig::from_tree_with_env(&tree, &|_| None)
        .unwrap()
        .sharding
        .unwrap();

    let targets = Migrator::targets(&sharding);

    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].shard, ShardIdentifier::new(0, 0));
    assert_eq!(targets[0].name, "global/eu");
    assert_eq!(
        targets[0].data_source_config.url,
        "postgres://global:5432/wallet"
    );
    assert_eq!(targets[1].shard, ShardIdentifier::new(1, 0));
    assert_eq!(targets[1].name, "mexico/member-0");
    assert_eq!(
        targets[1].data_source_config.url,
        "postgres://mexico:5432/wallet"
    );
}

/// FlywayMigratorTest. Java refuses when `migrate()` is called, as Rust does.
#[tokio::test]
async fn should_fail_when_no_targets_are_configured() {
    println!("case: should_fail_when_no_targets_are_configured");
    let refused = Migrator::builder().migrate().await.unwrap_err();
    println!("  Rust: {refused}");
    assert_eq!(
        refused.to_string(),
        "invalid configuration: at least one migration target is required"
    );
}

/// FlywayMigratorLogContextTest. Java's MDC keys are put back by hand; a `tracing` span is left
/// when the migrator's future is done, whether it failed or not, so the caller's span is the one
/// a line after it is logged in.
#[tokio::test]
async fn puts_back_what_the_caller_had_under_the_same_keys_even_when_the_migration_fails() {
    println!(
        "case: puts_back_what_the_caller_had_under_the_same_keys_even_when_the_migration_fails"
    );
    observe();
    drain();
    let nowhere = DataSourceConfig {
        username: Some("app".to_owned()),
        ..DataSourceConfig::new(
            Dialect::Postgres,
            "postgres://127.0.0.1:1/nowhere".to_owned(),
            1,
        )
    };
    let caller = tracing::info_span!(
        "caller",
        ekbatanShard = "caller-shard",
        ekbatanTarget = "caller-target"
    );

    let (refused, inside) = async {
        let refused = Migrator::builder()
            .with_target(Migrator::named_target(
                ShardIdentifier::new(1, 0),
                "mexico/member-0",
                nowhere,
            ))
            .locations([folder("caller", &[])])
            .migrate()
            .await;
        tracing::info!("the caller goes on");
        let inside: Vec<Line> = LINES
            .lock()
            .unwrap()
            .iter()
            .filter(|l| {
                l.message.contains("mexico/member-0 (1:0)") || l.message == "the caller goes on"
            })
            .cloned()
            .collect();
        (refused, inside)
    }
    .instrument(caller)
    .await;

    assert!(refused.is_err());
    let seen: Vec<(String, String, String)> = inside
        .iter()
        .map(|l| {
            (
                l.message.clone(),
                l.shard.clone().unwrap_or_default(),
                l.target.clone().unwrap_or_default(),
            )
        })
        .collect();
    println!("  Rust: {seen:?}");
    let migrator = |message: &str| {
        (
            message.to_owned(),
            "1:0".to_owned(),
            "mexico/member-0".to_owned(),
        )
    };
    assert_eq!(
        seen,
        [
            migrator("Migrating mexico/member-0 (1:0)"),
            migrator("Migrating mexico/member-0 (1:0) failed"),
            (
                "Stopped at mexico/member-0 (1:0); already migrated: []".to_owned(),
                "caller-shard".to_owned(),
                "caller-target".to_owned()
            ),
            (
                "the caller goes on".to_owned(),
                "caller-shard".to_owned(),
                "caller-target".to_owned()
            ),
        ]
    );
}
