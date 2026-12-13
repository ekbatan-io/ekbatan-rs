//! SQLite under the framework, below the repositories: how a file is opened and set up, every
//! column type the framework writes, money and times as SQLite keeps them, the one writer at a
//! time (transactions, busy waits, many writers), the event log in the app's file, a dropped
//! call, and a process killed in the middle of a write. Each test has a file of its own.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Integer, Text};
use ekbatan::aio::AsyncTransactionManager;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, DbInstant, DbJson, DbUuid, Dialect, ShardIdentifier,
};
use rust_decimal::Decimal;
use uuid::Uuid;

/// A database file of the test's own, deleted (with SQLite's side files) when dropped.
struct TempDb(std::path::PathBuf);

impl TempDb {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDb(std::env::temp_dir().join(format!(
            "ekbatan-sqlite-{name}-{}-{nanos}.db",
            std::process::id()
        )))
    }

    /// `sqlite://` and the file's full path: `sqlite:///var/...`.
    fn url(&self) -> String {
        format!("sqlite://{}", self.0.display())
    }

    fn config(&self, pool: u32, properties: &[(&str, &str)]) -> DataSourceConfig {
        let mut config = DataSourceConfig::new(Dialect::Sqlite, self.url(), pool);
        config.data_source_properties = properties
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect();
        config
    }

    fn provider(&self, pool: u32, properties: &[(&str, &str)]) -> ConnectionProvider {
        ConnectionProvider::from_config(&self.config(pool, properties)).unwrap()
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// An error with its causes, as a log line shows them.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

async fn run(provider: &ConnectionProvider, sql: &str) {
    provider
        .db()
        .execute(diesel::sql_query(sql.to_owned()))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

#[derive(QueryableByName, Debug)]
struct Number {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName, Debug)]
struct Word {
    #[diesel(sql_type = Text)]
    value: String,
}

async fn number(provider: &ConnectionProvider, sql: &str) -> i64 {
    provider
        .db()
        .get_result::<Number, _>(diesel::sql_query(sql.to_owned()))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .value
}

async fn word(provider: &ConnectionProvider, sql: &str) -> String {
    provider
        .db()
        .get_result::<Word, _>(diesel::sql_query(sql.to_owned()))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .value
}

// ---------------------------------------------------------------- opening a file

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_opened_in_wal_with_a_busy_timeout_and_foreign_keys() {
    let db = TempDb::new("defaults");
    let provider = db.provider(2, &[]);
    assert_eq!(
        word(
            &provider,
            "SELECT journal_mode AS value FROM pragma_journal_mode"
        )
        .await,
        "wal"
    );
    assert_eq!(
        number(
            &provider,
            "SELECT timeout AS value FROM pragma_busy_timeout"
        )
        .await,
        5000
    );
    assert_eq!(
        number(
            &provider,
            "SELECT foreign_keys AS value FROM pragma_foreign_keys"
        )
        .await,
        1
    );
    // SQLite's own default, FULL (2), when the config doesn't say
    assert_eq!(
        number(
            &provider,
            "SELECT synchronous AS value FROM pragma_synchronous"
        )
        .await,
        2
    );
    assert!(db.0.exists(), "the file is created when missing");
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn data_source_properties_set_the_connection_up() {
    let db = TempDb::new("properties");
    let provider = db.provider(
        1,
        &[
            ("busy_timeout", "250"),
            ("journal_mode", "delete"),
            ("synchronous", "normal"),
            ("foreign_keys", "off"),
            ("cache_size", "-4000"),
        ],
    );
    assert_eq!(
        word(
            &provider,
            "SELECT journal_mode AS value FROM pragma_journal_mode"
        )
        .await,
        "delete"
    );
    assert_eq!(
        number(
            &provider,
            "SELECT timeout AS value FROM pragma_busy_timeout"
        )
        .await,
        250
    );
    assert_eq!(
        number(
            &provider,
            "SELECT foreign_keys AS value FROM pragma_foreign_keys"
        )
        .await,
        0
    );
    assert_eq!(
        number(
            &provider,
            "SELECT synchronous AS value FROM pragma_synchronous"
        )
        .await,
        1
    );
    assert_eq!(
        number(
            &provider,
            "SELECT cache_size AS value FROM pragma_cache_size"
        )
        .await,
        -4000
    );
    provider.close().await;
}

diesel::table! {
    /// The probe's table: its name marks its statements in what the cache reports.
    statement_cache_probe (value) {
        value -> BigInt,
    }
}

/// Statements Diesel put in a connection's statement cache whose SQL carries the probe's mark.
static CACHED_PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct CountCachedProbes;

impl diesel::connection::Instrumentation for CountCachedProbes {
    fn on_connection_event(&mut self, event: diesel::connection::InstrumentationEvent<'_>) {
        if let diesel::connection::InstrumentationEvent::CacheQuery { sql, .. } = event
            && sql.contains("statement_cache_probe")
        {
            CACHED_PROBES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn statement_cache_capacity_0_turns_the_statement_cache_off() {
    use std::sync::atomic::Ordering::SeqCst;
    // Every connection opened from here on reports to the counter (the other tests' too, whose
    // SQL never carries the mark).
    diesel::connection::set_default_instrumentation(|| Some(Box::new(CountCachedProbes))).unwrap();
    // A query built from a table: Diesel never caches raw SQL (`sql_query`).
    async fn probe(provider: &ConnectionProvider) {
        run(
            provider,
            "CREATE TABLE statement_cache_probe (value INTEGER NOT NULL)",
        )
        .await;
        run(
            provider,
            "INSERT INTO statement_cache_probe (value) VALUES (7)",
        )
        .await;
        for _ in 0..3 {
            let got: i64 = provider
                .db()
                .get_result(statement_cache_probe::table.select(statement_cache_probe::value))
                .await
                .unwrap();
            assert_eq!(got, 7);
        }
    }
    let cached = TempDb::new("cache-on");
    let on = cached.provider(1, &[]);
    probe(&on).await;
    let after_default = CACHED_PROBES.load(SeqCst);
    assert_eq!(
        after_default, 1,
        "by default the statement is cached once, then reused"
    );
    let uncached = TempDb::new("cache-off");
    let off = uncached.provider(1, &[("statement-cache-capacity", "0")]);
    probe(&off).await;
    assert_eq!(
        CACHED_PROBES.load(SeqCst),
        after_default,
        "0 caches nothing"
    );
    on.close().await;
    off.close().await;
}

/// A folder of the test's own, deleted with all it holds when dropped.
struct TempFolder(std::path::PathBuf);

impl TempFolder {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = std::env::temp_dir().join(format!(
            "ekbatan-sqlite-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir(&folder).unwrap();
        TempFolder(folder)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PATHS_CHILD: &str = "EKBATAN_SQLITE_PATHS_CHILD";

/// Run as a child process by the test below, in the folder it is given: writes a row, its URL,
/// through each URL it is given, one per line.
#[tokio::test(flavor = "multi_thread")]
async fn paths_child() {
    let Ok(urls) = std::env::var(PATHS_CHILD) else {
        return;
    };
    for url in urls.lines() {
        let config = DataSourceConfig::from_url(url, 1).unwrap();
        let provider = ConnectionProvider::from_config(&config).unwrap();
        run(&provider, "CREATE TABLE paths (url TEXT NOT NULL)").await;
        run(
            &provider,
            &format!("INSERT INTO paths (url) VALUES ('{url}')"),
        )
        .await;
        provider.close().await;
    }
}

/// `sqlite://relative.db` is the file `relative.db` in the working directory, and
/// `sqlite:///<folder>/absolute.db` the file at that full path, whatever the working directory:
/// a child process run in a folder of its own writes through both, and each row is in the file
/// meant.
#[tokio::test(flavor = "multi_thread")]
async fn sqlite_relative_is_the_working_directory_s_file_and_three_slashes_a_full_path() {
    let folder = TempFolder::new("paths");
    let work = folder.0.join("work");
    let elsewhere = folder.0.join("elsewhere");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&elsewhere).unwrap();
    let absolute = elsewhere.join("absolute.db");
    let full = format!("sqlite://{}", absolute.display());
    assert!(full.starts_with("sqlite:///"), "{full}");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "paths_child", "--nocapture", "--test-threads=1"])
        .env(PATHS_CHILD, format!("sqlite://relative.db\n{full}"))
        .current_dir(&work)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    for (file, url) in [
        (work.join("relative.db"), "sqlite://relative.db"),
        (absolute, full.as_str()),
    ] {
        assert!(file.exists(), "{}", file.display());
        let config =
            DataSourceConfig::new(Dialect::Sqlite, format!("sqlite://{}", file.display()), 1);
        let provider = ConnectionProvider::from_config(&config).unwrap();
        assert_eq!(word(&provider, "SELECT url AS value FROM paths").await, url);
        provider.close().await;
    }
    let mut written: Vec<String> = std::fs::read_dir(&work)
        .unwrap()
        .chain(std::fs::read_dir(&elsewhere).unwrap())
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".db"))
        .collect();
    written.sort();
    assert_eq!(written, ["absolute.db", "relative.db"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_isn_t_there_fails_the_connection_with_sqlite_s_reason() {
    let config = DataSourceConfig::new(Dialect::Sqlite, "sqlite:///no/such/folder/ekbatan.db", 1);
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let error = provider
        .acquire()
        .await
        .err()
        .expect("no file can be made there");
    assert!(
        error.to_string().contains("unable to open database file"),
        "{error}"
    );
}

// ---------------------------------------------------------------- the column types

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::{DbUuidSql, DbJsonSql, DbInstantSql};

    everything (id) {
        id -> DbUuidSql,
        flag -> Bool,
        small -> SmallInt,
        whole -> Integer,
        big -> BigInt,
        real -> Double,
        money -> Numeric,
        maybe_money -> Nullable<Numeric>,
        happened -> Timestamp,
        instant -> DbInstantSql,
        day -> Date,
        document -> DbJsonSql,
        bytes -> Binary,
        note -> Nullable<Text>,
    }
}

const EVERYTHING: &str = "CREATE TABLE everything (
    id UUID NOT NULL PRIMARY KEY,
    flag BOOLEAN NOT NULL,
    small SMALLINT NOT NULL,
    whole INTEGER NOT NULL,
    big BIGINT NOT NULL,
    real DOUBLE NOT NULL,
    money DECIMAL_TEXT(38,10) NOT NULL COLLATE decimal,
    maybe_money DECIMAL_TEXT(38,10) COLLATE decimal,
    happened TIMESTAMP NOT NULL,
    instant TIMESTAMP NOT NULL,
    day DATE NOT NULL,
    document JSON NOT NULL,
    bytes BLOB NOT NULL,
    note TEXT
)";

#[derive(Clone, Debug, PartialEq, Queryable, Selectable)]
#[diesel(table_name = everything)]
struct Everything {
    id: DbUuid,
    flag: bool,
    small: i16,
    whole: i32,
    big: i64,
    real: f64,
    money: Decimal,
    maybe_money: Option<Decimal>,
    happened: NaiveDateTime,
    instant: DbInstant,
    day: NaiveDate,
    document: DbJson,
    bytes: Vec<u8>,
    note: Option<String>,
}

fn row(money: &str, happened: &str) -> Everything {
    Everything {
        id: DbUuid(Uuid::new_v4()),
        flag: true,
        small: i16::MIN,
        whole: i32::MAX,
        big: i64::MIN,
        real: 0.1 + 0.2,
        money: money.parse().unwrap(),
        maybe_money: None,
        happened: NaiveDateTime::parse_from_str(happened, "%Y-%m-%d %H:%M:%S%.f").unwrap(),
        instant: DbInstant(
            DateTime::parse_from_rfc3339("2026-12-13T10:15:30.123456789+00:00")
                .unwrap()
                .with_timezone(&Utc),
        ),
        day: NaiveDate::from_ymd_opt(2500, 2, 28).unwrap(),
        document: DbJson(r#"{"b": 1, "a": [true, null, 1.50]}"#.to_owned()),
        bytes: vec![0, 159, 255, 1],
        note: Some("\u{fc}n\u{ef}code \u{2713}".to_owned()),
    }
}

async fn insert(provider: &ConnectionProvider, row: &Everything) {
    provider
        .db()
        .execute(diesel::insert_into(everything::table).values((
            everything::id.eq(row.id),
            everything::flag.eq(row.flag),
            everything::small.eq(row.small),
            everything::whole.eq(row.whole),
            everything::big.eq(row.big),
            everything::real.eq(row.real),
            everything::money.eq(row.money),
            everything::maybe_money.eq(row.maybe_money),
            everything::happened.eq(row.happened),
            everything::instant.eq(row.instant),
            everything::day.eq(row.day),
            everything::document.eq(row.document.clone()),
            everything::bytes.eq(row.bytes.clone()),
            everything::note.eq(row.note.clone()),
        )))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn every_column_type_comes_back_as_written() {
    let db = TempDb::new("types");
    let provider = db.provider(2, &[]);
    run(&provider, EVERYTHING).await;
    // 28 significant digits, all a Decimal holds
    let mut first = row(
        "1234567890123456789.012345678",
        "2026-12-13 10:15:30.123456789",
    );
    first.maybe_money = Some("-0.0000000001".parse().unwrap());
    let second = row("0", "1970-01-01 00:00:00");
    insert(&provider, &first).await;
    insert(&provider, &second).await;
    let back: Vec<Everything> = provider
        .db()
        .load(
            everything::table
                .order(everything::happened.desc())
                .select(Everything::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(back, vec![first.clone(), second]);
    // as SQLite holds them: text in the time, money, UUID and JSON columns, exactly as written
    let held = word(
        &provider,
        &format!(
            "SELECT money || '|' || maybe_money || '|' || happened || '|' || instant || '|' || \
             id || '|' || document || '|' || typeof(money) || '|' || typeof(flag) AS value \
             FROM everything WHERE id = '{}'",
            first.id.0
        ),
    )
    .await;
    assert_eq!(
        held,
        format!(
            "1234567890123456789.012345678|-0.0000000001|2026-12-13 10:15:30.123456789|\
             2026-12-13 10:15:30.123456789|{}|{{\"b\": 1, \"a\": [true, null, 1.50]}}|text|integer",
            first.id.0
        )
    );
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn money_keeps_every_digit_and_compares_by_value() {
    let db = TempDb::new("money");
    let provider = db.provider(2, &[]);
    run(&provider, EVERYTHING).await;
    // 28 significant digits: a float keeps 15 or 16
    for money in [
        "9.5",
        "10",
        "10.50",
        "1234567890123456789.012345678",
        "-0.01",
        "0.1",
    ] {
        insert(&provider, &row(money, "2026-01-01 00:00:00")).await;
    }
    let by_value: Vec<Decimal> = provider
        .db()
        .load(
            everything::table
                .order(everything::money.asc())
                .select(everything::money),
        )
        .await
        .unwrap();
    let as_text: Vec<String> = by_value.iter().map(Decimal::to_string).collect();
    assert_eq!(
        as_text,
        [
            "-0.01",
            "0.1",
            "9.5",
            "10",
            "10.50",
            "1234567890123456789.012345678"
        ]
    );
    // a plain Decimal in a filter, compared by value (as text '9.5' > '10')
    let under_ten: i64 = provider
        .db()
        .get_result(
            everything::table
                .filter(everything::money.lt(Decimal::new(10, 0)))
                .count(),
        )
        .await
        .unwrap();
    assert_eq!(under_ten, 3);
    let ten_and_a_half: i64 = provider
        .db()
        .get_result(
            everything::table
                .filter(everything::money.eq("10.5".parse::<Decimal>().unwrap()))
                .count(),
        )
        .await
        .unwrap();
    assert_eq!(ten_and_a_half, 1, "10.5 = 10.50, by value");
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_float_where_money_belongs_is_refused_not_rounded() {
    let db = TempDb::new("float-money");
    let provider = db.provider(1, &[]);
    // A DECIMAL_TEXT column holds text whatever is written to it (a float written there is
    // turned to its text at once). The mistake is a column declared DECIMAL: SQLite turns the
    // digits it is given into a float.
    run(
        &provider,
        &EVERYTHING.replace(
            "maybe_money DECIMAL_TEXT(38,10)",
            "maybe_money DECIMAL(38,10)",
        ),
    )
    .await;
    let mut written = row("1", "2026-01-01 00:00:00");
    written.maybe_money = Some("0.1".parse().unwrap());
    insert(&provider, &written).await;
    assert_eq!(
        word(
            &provider,
            "SELECT typeof(maybe_money) AS value FROM everything"
        )
        .await,
        "real"
    );
    let error = provider
        .db()
        .load::<Option<Decimal>, _>(everything::table.select(everything::maybe_money))
        .await
        .unwrap_err();
    assert!(
        chain(&error).contains("SQLite gave a float for a decimal"),
        "{}",
        chain(&error)
    );
    run(&provider, "DELETE FROM everything").await;
    // and SQLite's own SUM is worked out in floats: refused too
    insert(&provider, &row("0.1", "2026-01-01 00:00:00")).await;
    insert(&provider, &row("0.2", "2026-01-01 00:00:00")).await;
    let error = provider
        .db()
        .get_result::<Option<Decimal>, _>(
            everything::table.select(diesel::dsl::sum(everything::money)),
        )
        .await
        .unwrap_err();
    assert!(
        chain(&error).contains("SQLite gave a float for a decimal"),
        "{}",
        chain(&error)
    );
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn times_sort_and_compare_as_times_whatever_their_fraction() {
    let db = TempDb::new("times");
    let provider = db.provider(1, &[]);
    run(&provider, EVERYTHING).await;
    let written = [
        "2026-12-13 10:15:30.5",
        "2026-12-13 10:15:30",
        "2026-12-13 10:15:30.123456789",
        "2026-12-13 10:15:30.123",
        "2026-12-13 10:15:29.999999",
        "1999-01-01 00:00:00.000001",
        "2500-06-30 23:59:59",
    ];
    for time in written {
        insert(&provider, &row("1", time)).await;
    }
    let ordered: Vec<NaiveDateTime> = provider
        .db()
        .load(
            everything::table
                .order(everything::happened.asc())
                .select(everything::happened),
        )
        .await
        .unwrap();
    let mut expected: Vec<NaiveDateTime> = written
        .iter()
        .map(|t| NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f").unwrap())
        .collect();
    expected.sort();
    assert_eq!(ordered, expected);
    let cut =
        NaiveDateTime::parse_from_str("2026-12-13 10:15:30.123", "%Y-%m-%d %H:%M:%S%.f").unwrap();
    let before: i64 = provider
        .db()
        .get_result(
            everything::table
                .filter(everything::happened.lt(cut))
                .count(),
        )
        .await
        .unwrap();
    assert_eq!(before, 3);
    provider.close().await;
}

// ---------------------------------------------------------------- one writer at a time

diesel::table! {
    counters (id) {
        id -> Integer,
        value -> BigInt,
    }
}

async fn counter_table(provider: &ConnectionProvider) {
    run(
        provider,
        "CREATE TABLE counters (id INTEGER NOT NULL PRIMARY KEY, value BIGINT NOT NULL)",
    )
    .await;
    run(provider, "INSERT INTO counters (id, value) VALUES (1, 0)").await;
}

/// Reads the counter, waits, writes it back one higher: a lost update or a failed upgrade from
/// reader to writer would show.
async fn read_then_write(
    manager: &AsyncTransactionManager,
    pause: Duration,
) -> Result<(), ekbatan::Error> {
    manager
        .in_transaction(async |tx| {
            let value: i64 = tx
                .db()
                .get_result(counters::table.find(1).select(counters::value))
                .await?;
            tokio::time::sleep(pause).await;
            tx.db()
                .execute(diesel::update(counters::table.find(1)).set(counters::value.eq(value + 1)))
                .await?;
            Ok(())
        })
        .await
}

fn manager(provider: &ConnectionProvider) -> AsyncTransactionManager {
    AsyncTransactionManager::new(ShardIdentifier::DEFAULT, provider.clone(), None)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_takes_the_write_lock_first_so_readers_turned_writers_don_t_fail() {
    let db = TempDb::new("immediate");
    let provider = db.provider(4, &[]);
    counter_table(&provider).await;
    let manager = manager(&provider);
    // Two at once, each reading before it writes. With SQLite's plain BEGIN, the second to write
    // fails at once ("database is locked": its snapshot is older than the first's commit);
    // BEGIN IMMEDIATE makes it wait for the first instead.
    let (a, b) = tokio::join!(
        read_then_write(&manager, Duration::from_millis(300)),
        read_then_write(&manager, Duration::from_millis(300)),
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(
        number(&provider, "SELECT value FROM counters WHERE id = 1").await,
        2
    );
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn many_writers_at_once_all_get_through() {
    let db = TempDb::new("writers");
    let provider = db.provider(8, &[]);
    counter_table(&provider).await;
    let manager = Arc::new(manager(&provider));
    let mut writers = Vec::new();
    for _ in 0..8 {
        let manager = manager.clone();
        writers.push(tokio::spawn(async move {
            for _ in 0..40 {
                read_then_write(&manager, Duration::ZERO).await.unwrap();
            }
        }));
    }
    for writer in writers {
        writer.await.unwrap();
    }
    assert_eq!(
        number(&provider, "SELECT value FROM counters WHERE id = 1").await,
        320
    );
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_writer_waits_busy_timeout_then_fails_with_database_is_locked() {
    let db = TempDb::new("busy");
    let holder_pool = db.provider(1, &[]);
    counter_table(&holder_pool).await;
    let impatient = db.provider(1, &[("busy_timeout", "200")]);
    let patient = db.provider(1, &[("busy_timeout", "5000")]);

    let holder = manager(&holder_pool);
    let holding = tokio::spawn(async move {
        holder
            .in_transaction(async |tx| {
                tx.db()
                    .execute(diesel::update(counters::table.find(1)).set(counters::value.eq(100)))
                    .await?;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                Ok(())
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let began = Instant::now();
    let error = impatient
        .db()
        .execute(diesel::update(counters::table.find(1)).set(counters::value.eq(-1)))
        .await
        .unwrap_err();
    let waited = began.elapsed();
    assert!(error.to_string().contains("database is locked"), "{error}");
    assert!(
        waited >= Duration::from_millis(150) && waited < Duration::from_millis(1100),
        "waited {waited:?}"
    );

    // the patient one waits for the holder's commit, then writes
    patient
        .db()
        .execute(
            diesel::update(counters::table.find(1)).set(counters::value.eq(counters::value + 1)),
        )
        .await
        .unwrap();
    holding.await.unwrap().unwrap();
    assert_eq!(
        number(&patient, "SELECT value FROM counters WHERE id = 1").await,
        101
    );
    for provider in [holder_pool, impatient, patient] {
        provider.close().await;
    }
}

/// A file another program made in rollback-journal mode (SQLite's default), while it writes:
/// a connection can't switch it to WAL then. SQLite refuses the switch at once, without the
/// `busy_timeout` wait, so the connection tries again for that long: the other program still
/// writing then, it fails with "database is locked"; done by then, the switch goes through, and
/// WAL stays set in the file for every connection after. The other program waits for its own
/// commit (its busy_timeout), as one writing beside others must: the connection trying the switch
/// reads the file every 10 ms, and a commit that waits for nothing fails when it lands on one of
/// those reads (one run in 100 did, before it waited).
#[tokio::test(flavor = "multi_thread")]
async fn a_file_another_program_is_writing_can_t_be_switched_to_wal_until_it_s_done() {
    let db = TempDb::new("not-wal-yet");
    let mut other = diesel::SqliteConnection::establish(&db.0.display().to_string()).unwrap();
    diesel::connection::SimpleConnection::batch_execute(
        &mut other,
        "PRAGMA busy_timeout = 5000; CREATE TABLE theirs (a INT); BEGIN IMMEDIATE; \
         INSERT INTO theirs VALUES (1);",
    )
    .unwrap();
    let ours = db.provider(1, &[("busy_timeout", "1000")]);

    // Still writing once busy_timeout has passed: refused, after that wait.
    let began = Instant::now();
    let error = ours
        .db()
        .execute(diesel::sql_query("SELECT 1"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("database is locked"), "{error}");
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_millis(1000) && waited < Duration::from_secs(5),
        "{waited:?}"
    );

    // Done within busy_timeout: the switch goes through.
    let done = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        diesel::connection::SimpleConnection::batch_execute(&mut other, "COMMIT").unwrap();
    });
    let began = Instant::now();
    ours.db()
        .execute(diesel::sql_query("SELECT 1"))
        .await
        .unwrap();
    assert!(
        began.elapsed() >= Duration::from_millis(250),
        "{:?}",
        began.elapsed()
    );
    done.join().unwrap();
    assert_eq!(
        word(
            &ours,
            "SELECT journal_mode AS value FROM pragma_journal_mode"
        )
        .await,
        "wal"
    );
    ours.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn readers_read_while_a_writer_writes() {
    let db = TempDb::new("readers");
    let provider = db.provider(3, &[]);
    counter_table(&provider).await;
    let writer = manager(&provider);
    let (tx_open, opened) = tokio::sync::oneshot::channel();
    let writing = tokio::spawn(async move {
        writer
            .in_transaction(async |tx| {
                tx.db()
                    .execute(diesel::update(counters::table.find(1)).set(counters::value.eq(7)))
                    .await?;
                let _ = tx_open.send(());
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(())
            })
            .await
    });
    opened.await.unwrap();
    // WAL: a reader sees the last commit at once, without waiting for the writer
    let began = Instant::now();
    assert_eq!(
        number(&provider, "SELECT value FROM counters WHERE id = 1").await,
        0
    );
    assert!(began.elapsed() < Duration::from_millis(300));
    writing.await.unwrap().unwrap();
    assert_eq!(
        number(&provider, "SELECT value FROM counters WHERE id = 1").await,
        7
    );
    provider.close().await;
}

// ---------------------------------------------------------------- the event log's tables

diesel::table! {
    eventlog.events (id) {
        id -> Integer,
        namespace -> Text,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_event_log_s_tables_are_the_app_file_s_own() {
    let db = TempDb::new("eventlog");
    let provider = db.provider(1, &[]);
    run(
        &provider,
        "CREATE TABLE events (id INTEGER NOT NULL PRIMARY KEY, namespace TEXT NOT NULL)",
    )
    .await;
    // the framework's SQL names "eventlog"."events", as on the other databases
    provider
        .db()
        .execute(
            diesel::insert_into(events::table)
                .values((events::id.eq(1), events::namespace.eq("wallets"))),
        )
        .await
        .unwrap();
    let names: Vec<String> = provider
        .db()
        .load(events::table.select(events::namespace))
        .await
        .unwrap();
    assert_eq!(names, ["wallets"]);
    assert_eq!(
        number(&provider, "SELECT count(*) AS value FROM main.events").await,
        1
    );
    provider.close().await;
}

// ---------------------------------------------------------------- a call dropped part way

/// A query long enough to be dropped while it runs.
const SLOW: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < \
                    3000000) SELECT count(*) AS value FROM n";

#[tokio::test(flavor = "current_thread")]
async fn a_dropped_call_on_a_current_thread_runtime_waits_for_sqlite_and_does_not_panic() {
    let db = TempDb::new("dropped-current");
    let provider = db.provider(1, &[]);
    let dropped = tokio::time::timeout(
        Duration::from_millis(5),
        provider
            .db()
            .get_result::<Number, _>(diesel::sql_query(SLOW)),
    )
    .await;
    assert!(dropped.is_err(), "the query outlived the time-out");
    // the connection is usable again: the dropped call finished before it was given back
    assert_eq!(number(&provider, "SELECT 41 + 1 AS value").await, 42);
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_call_on_a_multi_thread_runtime_waits_for_sqlite_too() {
    let db = TempDb::new("dropped-multi");
    let provider = db.provider(1, &[]);
    let dropped = tokio::time::timeout(
        Duration::from_millis(5),
        provider
            .db()
            .get_result::<Number, _>(diesel::sql_query(SLOW)),
    )
    .await;
    assert!(dropped.is_err(), "the query outlived the time-out");
    assert_eq!(number(&provider, "SELECT 41 + 1 AS value").await, 42);
    provider.close().await;
}

// ---------------------------------------------------------------- a process killed mid-write

const CHILD: &str = "EKBATAN_SQLITE_KILLED_CHILD";

/// Run as a child process by the test below: commits one row, then dies inside the transaction
/// that writes the second.
#[tokio::test(flavor = "multi_thread")]
async fn killed_child() {
    let Ok(path) = std::env::var(CHILD) else {
        return;
    };
    let config = DataSourceConfig::new(Dialect::Sqlite, format!("sqlite://{path}"), 1);
    let provider = ConnectionProvider::from_config(&config).unwrap();
    run(&provider, "INSERT INTO counters (id, value) VALUES (2, 2)").await;
    let mut tx = manager(&provider).begin().await.unwrap();
    for id in 3..1000 {
        tx.db()
            .execute(
                diesel::insert_into(counters::table)
                    .values((counters::id.eq(id), counters::value.eq(i64::from(id)))),
            )
            .await
            .unwrap();
    }
    // killed before the commit, as `kill -9` would
    std::process::abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_killed_mid_write_leaves_only_what_it_committed() {
    let db = TempDb::new("killed");
    let provider = db.provider(1, &[]);
    counter_table(&provider).await;
    provider.close().await;
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_child", "--nocapture", "--test-threads=1"])
        .env(CHILD, &db.0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "the child died");
    let provider = db.provider(1, &[]);
    assert_eq!(
        number(&provider, "SELECT count(*) AS value FROM counters").await,
        2,
        "row 1 and the child's committed row 2; none of its unfinished transaction"
    );
    assert_eq!(
        word(
            &provider,
            "SELECT integrity_check AS value FROM pragma_integrity_check"
        )
        .await,
        "ok"
    );
    let ids: Vec<i32> = provider
        .db()
        .load(counters::table.order(counters::id).select(counters::id))
        .await
        .unwrap();
    assert_eq!(ids, [1, 2]);
    provider.close().await;
}

#[derive(QueryableByName)]
struct Whole {
    #[diesel(sql_type = Integer)]
    #[allow(dead_code)]
    value: i32,
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_s_bundled_version_is_the_one_the_docs_name() {
    let db = TempDb::new("version");
    let provider = db.provider(1, &[]);
    assert_eq!(
        word(&provider, "SELECT sqlite_version() AS value").await,
        "3.54.1"
    );
    let _: Vec<Whole> = provider
        .db()
        .load(diesel::sql_query("SELECT 1 AS value"))
        .await
        .unwrap();
    provider.close().await;
}
