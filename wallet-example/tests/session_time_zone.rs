//! Every session Ekbatan opens is in UTC, whatever the server's or the database's default zone
//! (docs/reference/multi-database.md, "Always UTC"; dialects/mysql.md, "The session is in UTC";
//! connecting.md, the `options` and `timezone` settings): on PostgreSQL even with a `-c
//! TimeZone=...` in the `options` setting, on MySQL and MariaDB unless the `timezone` setting
//! says otherwise. The app's pool and the migrator alike. SQLite has no session zone, and its own
//! clock is UTC.

mod common;

use chrono::{NaiveDateTime, Utc};
use ekbatan::Dialect;

use common::{GLOBAL, MEXICO, app_sees, migrator_saw, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    let cluster = start(Dialect::Postgres).await;
    let shard = cluster.shard(MEXICO);
    // The database's own default is not UTC, and the `options` setting asks for another zone.
    cluster
        .run_sql(
            GLOBAL,
            &format!(
                "ALTER DATABASE {} SET timezone TO 'Asia/Tehran'",
                shard.database
            ),
        )
        .await;
    let plain = shard
        .server
        .texts(&shard.database, "SELECT current_setting('TimeZone')")
        .await;
    assert_eq!(
        plain,
        ["Asia/Tehran"],
        "a session of its own takes the default"
    );
    let mut config = cluster.config(MEXICO);
    config.data_source_properties = vec![(
        "options".to_owned(),
        "-c TimeZone=America/New_York -c application_name=zone-probe".to_owned(),
    )];
    let probe = "current_setting('TimeZone') || ' ' || current_setting('application_name')";
    let app = app_sees(&config, probe).await.unwrap();
    assert_eq!(
        app, "UTC zone-probe",
        "the options reached the server, the zone was set back"
    );
    let migrator = migrator_saw(&config, probe, "pg-zone").await.unwrap();
    assert_eq!(migrator, "UTC zone-probe");
    println!("[Postgres] database default Asia/Tehran, options TimeZone=America/New_York: {app}");
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    mysql_like(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    mysql_like(Dialect::MariaDb).await;
}

async fn mysql_like(dialect: Dialect) {
    let cluster = start(dialect).await;
    cluster
        .run_sql(GLOBAL, "SET GLOBAL time_zone = '+03:30'")
        .await;
    let plain = cluster
        .shard(GLOBAL)
        .server
        .texts("test", "SELECT @@session.time_zone")
        .await;
    assert_eq!(
        plain,
        ["+03:30"],
        "a session of its own takes the server's zone"
    );
    let config = cluster.config(GLOBAL);
    let app = app_sees(&config, "@@session.time_zone").await.unwrap();
    assert_eq!(app, "+00:00");
    let migrator = migrator_saw(&config, "@@session.time_zone", &format!("{dialect:?}-zone"))
        .await
        .unwrap();
    assert_eq!(migrator, "+00:00");
    // Told otherwise, by the `timezone` setting.
    let mut told = cluster.config(MEXICO);
    told.data_source_properties = vec![("timezone".to_owned(), "+02:00".to_owned())];
    assert_eq!(
        app_sees(&told, "@@session.time_zone").await.unwrap(),
        "+02:00"
    );
    println!("[{dialect:?}] server zone +03:30: the app's and the migrator's sessions {app}");
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    let cluster = start(Dialect::Sqlite).await;
    let config = cluster.config(GLOBAL);
    let now = Utc::now().naive_utc();
    for clock in ["CURRENT_TIMESTAMP", "datetime('now')"] {
        let read = app_sees(&config, clock).await.unwrap();
        let read = NaiveDateTime::parse_from_str(&read, "%Y-%m-%d %H:%M:%S").unwrap();
        let off = (read - now).num_seconds().abs();
        assert!(off < 30, "{clock} is {read}, UTC is {now}");
        println!("[Sqlite] {clock} = {read} (UTC now {now})");
    }
}
