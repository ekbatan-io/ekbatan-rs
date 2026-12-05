//! TLS on the Diesel connections (docs/DIESEL-REWRITE.md, step 2): the same servers and
//! `sslmode`s as tls.rs, now through `ConnectionProvider::diesel_connection()`.

use diesel::QueryableByName;
use diesel::sql_types::Text;
use diesel_async::RunQueryDsl;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

#[derive(QueryableByName)]
struct Value {
    #[diesel(sql_type = Text)]
    value: String,
}

/// What the server reports about this session's encryption (`sql` names it `value`).
async fn session_tls(config: &DataSourceConfig, sql: &str) -> Result<String, ekbatan::Error> {
    let provider = ConnectionProvider::from_config(config)?;
    let mut conn = provider.diesel_connection().await?;
    let row: Value = diesel::sql_query(sql).get_result(&mut *conn).await?;
    Ok(row.value)
}

fn config(dialect: Dialect, url: String, properties: &[(&str, &str)]) -> DataSourceConfig {
    let mut config = DataSourceConfig::new(dialect, url, 2);
    config.username = Some("wallet".to_owned());
    config.password = Some("wallet-secret".to_owned());
    config.data_source_properties = properties
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_password_login_over_tls() {
    let container = Mysql::default()
        .with_tag("8.4")
        .with_env_var("MYSQL_USER", "wallet")
        .with_env_var("MYSQL_PASSWORD", "wallet-secret")
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(3306).await.unwrap();
    let url = format!("mysql://127.0.0.1:{port}/test");
    let status = "SELECT COALESCE((SELECT VARIABLE_VALUE FROM performance_schema.session_status \
                  WHERE VARIABLE_NAME = 'Ssl_version'), '') AS value";

    // Before the server has seen this password over TLS, a plain login.
    let disabled = config(Dialect::MySql, url.clone(), &[("sslmode", "disabled")]);
    match session_tls(&disabled, status).await {
        Ok(plain) => {
            assert_eq!(plain, "");
            println!("MySQL 8.4, first login with sslmode=disabled: accepted, unencrypted");
        }
        Err(refused) => {
            let refused = refused.to_string();
            assert!(!refused.contains("wallet-secret"), "{refused}");
            println!("MySQL 8.4, first login with sslmode=disabled: refused ({refused})");
        }
    }

    let version = session_tls(&config(Dialect::MySql, url.clone(), &[]), status)
        .await
        .unwrap();
    assert!(version.starts_with("TLSv1."), "{version:?}");
    let required = session_tls(
        &config(Dialect::MySql, url.clone(), &[("sslmode", "required")]),
        status,
    )
    .await
    .unwrap();
    assert!(required.starts_with("TLSv1."), "{required:?}");
    println!("MySQL 8.4: password login over {version}, by default and with sslmode=required");

    let refused = session_tls(
        &config(
            Dialect::MySql,
            url.clone(),
            &[("sslmode", "verify_identity")],
        ),
        status,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(!refused.contains("wallet-secret"), "{refused}");
    println!(
        "MySQL 8.4 with sslmode=VERIFY_IDENTITY: its self-signed certificate is refused ({refused})"
    );

    let plain = session_tls(&disabled, status).await.unwrap();
    assert_eq!(plain, "");
    println!("MySQL 8.4, after a TLS login: sslmode=disabled gets in unencrypted");
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_password_login_over_tls() {
    let container = Mariadb::default()
        .with_tag("11.8")
        .with_env_var("MARIADB_USER", "wallet")
        .with_env_var("MARIADB_PASSWORD", "wallet-secret")
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(3306).await.unwrap();
    let url = format!("mysql://127.0.0.1:{port}/test");
    let version = session_tls(
        &config(Dialect::MariaDb, url, &[]),
        "SELECT COALESCE((SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
         WHERE VARIABLE_NAME = 'Ssl_version'), '') AS value",
    )
    .await
    .unwrap();
    assert!(version.starts_with("TLSv1."), "{version:?}");
    println!("MariaDB 11.8: password login over {version}");

    // A wrong password: refused, and the error never shows the password tried.
    let mut wrong = config(
        Dialect::MariaDb,
        format!("mysql://127.0.0.1:{port}/test"),
        &[],
    );
    wrong.password = Some("Wr0ng-Pa55-91c2".to_owned());
    let refused = session_tls(&wrong, "SELECT 'x' AS value")
        .await
        .unwrap_err()
        .to_string();
    assert!(!refused.contains("Wr0ng-Pa55-91c2"), "{refused}");
    assert!(refused.contains("Access denied"), "{refused}");
    println!("MariaDB 11.8, wrong password: refused without showing it ({refused})");
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_tls_and_certificate_checks() {
    let container = Postgres::default()
        .with_user("wallet")
        .with_password("wallet-secret")
        .with_db_name("wallet")
        .with_tag("17")
        .with_cmd([
            "postgres",
            "-c",
            "ssl=on",
            "-c",
            "ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem",
            "-c",
            "ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key",
        ])
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let url = format!("postgres://127.0.0.1:{port}/wallet");
    let encrypted =
        "SELECT (SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid()) AS value";

    let required = session_tls(
        &config(Dialect::Postgres, url.clone(), &[("sslmode", "require")]),
        encrypted,
    )
    .await
    .unwrap();
    assert_eq!(required, "true");
    let preferred = session_tls(&config(Dialect::Postgres, url.clone(), &[]), encrypted)
        .await
        .unwrap();
    assert_eq!(preferred, "true");
    let disabled = session_tls(
        &config(Dialect::Postgres, url.clone(), &[("sslmode", "disable")]),
        encrypted,
    )
    .await
    .unwrap();
    assert_eq!(disabled, "false");
    println!(
        "PostgreSQL with ssl=on: encrypted with sslmode=require and by default (prefer); plain with \
         sslmode=disable"
    );

    let refused = session_tls(
        &config(Dialect::Postgres, url, &[("sslmode", "verify-full")]),
        encrypted,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(!refused.contains("wallet-secret"), "{refused}");
    println!(
        "PostgreSQL with sslmode=verify-full: the self-signed certificate is refused ({refused})"
    );
}
