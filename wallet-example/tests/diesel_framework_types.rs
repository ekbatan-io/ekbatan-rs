//! The framework tables' column types on Diesel (docs/DIESEL-REWRITE.md, step 6), on each
//! database: JSON (`jsonb` / `JSON` / SQLite's text), BOOLEAN, binary data and instants
//! (`timestamptz` / `TIMESTAMP(6)` / SQLite's UTC text) read back equal, and MySQL / MariaDB
//! sessions run in UTC, as they always have.

mod common;

use chrono::{NaiveDateTime, Timelike, Utc};
use common::{GLOBAL, start};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use ekbatan::{ConnectionProvider, DbInstant, DbJson, DbUuid, Dialect};
use uuid::Uuid;

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::{DbJsonSql, DbUuidSql};

    eventlog.events (id) {
        id -> DbUuidSql,
        namespace -> Text,
        action_id -> DbUuidSql,
        action_name -> Text,
        action_params -> DbJsonSql,
        started_date -> Timestamp,
        completion_date -> Timestamp,
        model_id -> Nullable<Text>,
        model_type -> Nullable<Text>,
        event_type -> Nullable<Text>,
        payload -> Nullable<DbJsonSql>,
        event_date -> Timestamp,
        delivered -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::DbInstantSql;

    scheduled_tasks (task_name, task_instance) {
        task_name -> Text,
        task_instance -> Text,
        task_data -> Nullable<Binary>,
        execution_time -> DbInstantSql,
        picked -> Bool,
        picked_by -> Nullable<Text>,
        last_success -> Nullable<DbInstantSql>,
        last_failure -> Nullable<DbInstantSql>,
        consecutive_failures -> Nullable<Integer>,
        last_heartbeat -> Nullable<DbInstantSql>,
        version -> BigInt,
        priority -> Nullable<SmallInt>,
    }
}

#[derive(Clone, Debug, PartialEq, Queryable, Selectable, Insertable)]
#[diesel(table_name = events)]
struct EventRow {
    id: DbUuid,
    namespace: String,
    action_id: DbUuid,
    action_name: String,
    action_params: DbJson,
    started_date: NaiveDateTime,
    completion_date: NaiveDateTime,
    model_id: Option<String>,
    model_type: Option<String>,
    event_type: Option<String>,
    payload: Option<DbJson>,
    event_date: NaiveDateTime,
    delivered: bool,
}

#[derive(Clone, Debug, PartialEq, Queryable, Selectable, Insertable)]
#[diesel(table_name = scheduled_tasks)]
struct TaskRow {
    task_name: String,
    task_instance: String,
    task_data: Option<Vec<u8>>,
    execution_time: DbInstant,
    picked: bool,
    picked_by: Option<String>,
    last_success: Option<DbInstant>,
    last_failure: Option<DbInstant>,
    consecutive_failures: Option<i32>,
    last_heartbeat: Option<DbInstant>,
    version: i64,
    priority: Option<i16>,
}

#[derive(QueryableByName)]
struct Value {
    #[diesel(sql_type = diesel::sql_types::Text)]
    value: String,
}

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    round_trips(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    round_trips(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    round_trips(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    round_trips(Dialect::Sqlite).await;
}

async fn round_trips(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    cluster.migrate().await;
    let provider = ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap();
    let mut conn = provider.acquire().await.unwrap();
    let micros = |t: NaiveDateTime| t.with_nanosecond(t.nanosecond() / 1000 * 1000).unwrap();
    let now = micros(Utc::now().naive_utc());

    // eventlog.events: JSON (and NULL JSON), BOOLEAN; a row with an event and one without.
    let with_event = EventRow {
        id: DbUuid(Uuid::new_v4()),
        namespace: "wallets".to_owned(),
        action_id: DbUuid(Uuid::new_v4()),
        action_name: "WalletDepositMoneyAction".to_owned(),
        action_params: DbJson(r#"{"amount":"25.50","recipient":"alice@example.com"}"#.to_owned()),
        started_date: now,
        completion_date: now,
        model_id: Some(Uuid::new_v4().to_string()),
        model_type: Some("Wallet".to_owned()),
        event_type: Some("WalletMoneyDepositedEvent".to_owned()),
        payload: Some(DbJson(
            r#"{"amount":"25.50","modelName":"Wallet"}"#.to_owned(),
        )),
        event_date: now,
        delivered: false,
    };
    let without_event = EventRow {
        id: DbUuid(Uuid::new_v4()),
        model_id: None,
        model_type: None,
        event_type: None,
        payload: None,
        delivered: true,
        ..with_event.clone()
    };
    diesel::insert_into(events::table)
        .values(&with_event)
        .execute(conn.connection())
        .await
        .unwrap();
    diesel::insert_into(events::table)
        .values(&without_event)
        .execute(conn.connection())
        .await
        .unwrap();
    for expected in [&with_event, &without_event] {
        let read: EventRow = events::table
            .filter(events::id.eq(expected.id))
            .select(EventRow::as_select())
            .first(conn.connection())
            .await
            .unwrap();
        let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(json(&read.action_params.0), json(&expected.action_params.0));
        assert_eq!(
            read.payload.as_ref().map(|p| json(&p.0)),
            expected.payload.as_ref().map(|p| json(&p.0))
        );
        assert_eq!(
            EventRow {
                action_params: DbJson(String::new()),
                payload: None,
                ..read
            },
            EventRow {
                action_params: DbJson(String::new()),
                payload: None,
                ..expected.clone()
            }
        );
    }
    say("eventlog.events: JSON, NULL JSON, BOOLEAN, UUID and timestamps read back equal");

    // scheduled_tasks: instants (timestamptz / TIMESTAMP(6)), binary data, NULLs.
    let instant = |t: NaiveDateTime| DbInstant(t.and_utc());
    let task = TaskRow {
        task_name: "wallet-report".to_owned(),
        task_instance: "recurring".to_owned(),
        task_data: Some(vec![0, 1, 2, 254, 255]),
        execution_time: instant(now),
        picked: true,
        picked_by: Some("worker-1".to_owned()),
        last_success: Some(instant(now)),
        last_failure: None,
        consecutive_failures: Some(0),
        last_heartbeat: Some(instant(now)),
        version: 3,
        priority: Some(5),
    };
    diesel::insert_into(scheduled_tasks::table)
        .values(&task)
        .execute(conn.connection())
        .await
        .unwrap();
    let read: TaskRow = scheduled_tasks::table
        .filter(scheduled_tasks::task_name.eq("wallet-report"))
        .select(TaskRow::as_select())
        .first(conn.connection())
        .await
        .unwrap();
    assert_eq!(read, task);
    say("scheduled_tasks: instants, binary data, BOOLEAN and NULLs read back equal");

    // An UPDATE that matches a row and writes what is already there counts the row, on every
    // database (MySQL and MariaDB count only changed rows unless the connection asks otherwise).
    let matched = diesel::update(scheduled_tasks::table)
        .filter(scheduled_tasks::task_name.eq("wallet-report"))
        .set(scheduled_tasks::version.eq(3_i64))
        .execute(conn.connection())
        .await
        .unwrap();
    assert_eq!(matched, 1, "an unchanged but matched row");
    let none = diesel::update(scheduled_tasks::table)
        .filter(scheduled_tasks::task_name.eq("no-such-task"))
        .set(scheduled_tasks::version.eq(3_i64))
        .execute(conn.connection())
        .await
        .unwrap();
    assert_eq!(none, 0, "no row matched");
    say("an UPDATE counts the rows it matched, changed or not");

    if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        let zone: Value = diesel::sql_query("SELECT @@session.time_zone AS value")
            .get_result(conn.connection())
            .await
            .unwrap();
        assert_eq!(zone.value, "+00:00");
        let names: Value = diesel::sql_query("SELECT @@session.character_set_client AS value")
            .get_result(conn.connection())
            .await
            .unwrap();
        assert_eq!(names.value, "utf8mb4");
        say("the session runs in UTC with utf8mb4, as in the releases before");
    }
}
