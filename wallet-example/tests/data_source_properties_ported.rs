//! Java's `MysqlDataSourcePropertiesIntegrationTest` and
//! `MariadbDataSourcePropertiesIntegrationTest` (ekbatan-integration-tests, core-repo), case by
//! case, on a real MySQL 8.4 and MariaDB 11.8.
//!
//! Java's settings are Connector/J's and MariaDB Connector/J's names (`sessionVariables`,
//! `connectionAttributes`, `ha.enableJMX`); Rust's MySQL driver is mysql_async, which reads none
//! of them, so Rust refuses each, naming it and what it reads (pinned here). Rust's own setting
//! for a session variable is `init_command`, which these cases show reaching the migrator's
//! connection and the app's pool alike, with a value that holds an `=`. A login plugin
//! (`credentialType`) is a Java driver's; Rust has none.

mod common;

use common::{Cluster, GLOBAL, app_sees, migrator_saw, start};
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    let cluster = start(Dialect::MySql).await;
    every_setting_reaches_the_driver_for_migrations_and_the_application_pool(&cluster).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    let cluster = start(Dialect::MariaDb).await;
    a_setting_reaches_the_driver_for_migrations_and_the_application_pool(&cluster).await;
}

/// A database of its own on the GLOBAL shard's server.
async fn fresh(cluster: &Cluster, name: &str) -> DataSourceConfig {
    let shard = cluster.shard(GLOBAL);
    shard
        .server
        .run_sql(&shard.database, &format!("CREATE DATABASE {name}"))
        .await;
    shard.server.config(name)
}

/// The refusal of one setting, as `name`'s pool is made.
fn refusal(base: &DataSourceConfig, name: &str, value: &str) -> String {
    let config = DataSourceConfig {
        data_source_properties: vec![(name.to_owned(), value.to_owned())],
        ..base.clone()
    };
    match ConnectionProvider::from_config(&config) {
        Err(Error::Config(message)) => {
            assert!(!message.contains(value), "the value is shown: {message}");
            message
        }
        Err(other) => panic!("{name}: not a config error: {other:?}"),
        Ok(_) => panic!("{name} was taken"),
    }
}

/// `init_command`'s `SET SESSION wait_timeout = 1234`, seen by the migrator's connection and the
/// app's pool.
async fn session_variable_reaches_both(cluster: &Cluster, database: &str) {
    let config = DataSourceConfig {
        data_source_properties: vec![(
            "init_command".to_owned(),
            "SET SESSION wait_timeout = 1234".to_owned(),
        )],
        ..fresh(cluster, database).await
    };
    let probe = "CAST(@@session.wait_timeout AS CHAR)";
    let migrator = migrator_saw(&config, probe, database).await.unwrap();
    let app = app_sees(&config, probe).await.unwrap();
    println!("  Rust, init_command: the migrator's session {migrator}, the app's {app}");
    assert_eq!((migrator.as_str(), app.as_str()), ("1234", "1234"));
}

/// Differs: Java's three names reach Connector/J, with their effect read back; Rust refuses each
/// (mysql_async reads none), and its `init_command` sets the session variable for both.
async fn every_setting_reaches_the_driver_for_migrations_and_the_application_pool(
    cluster: &Cluster,
) {
    println!("case: every_setting_reaches_the_driver_for_migrations_and_the_application_pool");
    let base = cluster.config(GLOBAL);
    for (name, value) in [
        ("sessionVariables", "wait_timeout=1234"),
        ("connectionAttributes", "team:orders,env:integration-test"),
        ("ha.enableJMX", "true"),
    ] {
        let refused = refusal(&base, name, value);
        println!("  Rust, {name}: {refused}");
        assert!(
            refused.starts_with(&format!(
                "data_source_properties '{name}' is not a setting read for MySQL and MariaDB: \
                 Ekbatan reads "
            )),
            "{refused}"
        );
    }
    session_variable_reaches_both(cluster, "settings_mysql").await;
}

/// Differs as above: `sessionVariables` is refused; `init_command` does what it did.
async fn a_setting_reaches_the_driver_for_migrations_and_the_application_pool(cluster: &Cluster) {
    println!("case: a_setting_reaches_the_driver_for_migrations_and_the_application_pool");
    let refused = refusal(
        &cluster.config(GLOBAL),
        "sessionVariables",
        "wait_timeout=1234",
    );
    println!("  Rust, sessionVariables: {refused}");
    assert!(
        refused.starts_with(
            "data_source_properties 'sessionVariables' is not a setting read for MySQL and \
             MariaDB: Ekbatan reads "
        ),
        "{refused}"
    );
    // MariaDB Connector/J's login plugin: not a setting Rust reads either.
    let plugin = refusal(&cluster.config(GLOBAL), "credentialType", "EKBATAN_TEST");
    println!("  Rust, credentialType: {plugin}");
    session_variable_reaches_both(cluster, "settings_mariadb").await;
}
