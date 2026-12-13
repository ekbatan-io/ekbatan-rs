//! TLS (rustls) and password logins on real databases: each server's own session says the
//! connection is encrypted, and certificates are checked when `sslmode` asks for it.
//!
//! - MySQL 8.4: a password login (its default `caching_sha2_password`) over TLS, by default
//!   and with `sslmode=required`. With TLS turned off, even the first login gets in:
//!   mysql_async encrypts the password with the public key the server sends (what Java's
//!   drivers do only with `allowPublicKeyRetrieval=true`; docs/DECISIONS-TO-REVIEW.md,
//!   Diesel item 9). The session is then unencrypted.
//! - MariaDB 11.8: a password login, over the TLS the server sets up for itself.
//! - PostgreSQL with TLS on (the image's self-signed certificate): `sslmode=require` encrypts;
//!   `verify-full` refuses the self-signed certificate; `require` with an `sslrootcert` checks
//!   the chain; an `sslmode` in the URL counts. Without TLS, a URL asking for it is refused.
//! - Migrations, which run on connections of their own, made by the app's own connection code
//!   from the same config, with each of the above.

mod common;

use std::path::{Path, PathBuf};

use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

/// What the server reports about this session's encryption: the TLS version, or the
/// PostgreSQL `pg_stat_ssl.ssl` flag as text.
async fn session_tls(
    config: &DataSourceConfig,
    sql: &'static str,
) -> Result<String, ekbatan::Error> {
    let provider = ConnectionProvider::from_config(config)?;
    let mut db = provider.db();
    let value = db
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            sql,
        )))
        .await;
    provider.close().await;
    value
}

/// Migrations run on connections of their own, made by the app's connection code from the same
/// config as the app's pool: each run here applies one more migration, whose own session records
/// `sql` in a table, read back over the app's connection.
struct MigrationSessions {
    name: &'static str,
    files: Vec<(String, String)>,
}

impl MigrationSessions {
    fn new(name: &'static str) -> Self {
        MigrationSessions {
            name,
            files: Vec::new(),
        }
    }

    async fn record(
        &mut self,
        config: &DataSourceConfig,
        sql: &str,
    ) -> Result<String, ekbatan::Error> {
        let n = self.files.len() + 1;
        self.files.push((
            format!("V{n}__session_{n}.sql"),
            format!("CREATE TABLE migration_session_{n} AS SELECT {sql} AS seen;"),
        ));
        let dir: PathBuf =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tls-{}-{n}", self.name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in &self.files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        // Only the migrations' own error comes back as an error: once they have run, the value
        // is read back over the app's connection, which must then work.
        Migrator::migrate(config, [dir]).await?;
        let read = session_tls(
            config,
            Box::leak(format!("(SELECT seen FROM migration_session_{n})").into_boxed_str()),
        )
        .await;
        Ok(read.unwrap_or_else(|error| {
            panic!("the migrations ran; reading back over the app's connection failed: {error}")
        }))
    }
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
    let status = "(SELECT VARIABLE_VALUE FROM performance_schema.session_status \
                  WHERE VARIABLE_NAME = 'Ssl_version')";

    // Before the server has seen this password over TLS, a login without TLS gets in: the
    // password goes encrypted with the key the server sends, and the session is unencrypted.
    let disabled = config(Dialect::MySql, url.clone(), &[("sslmode", "disabled")]);
    let first = session_tls(&disabled, status).await.unwrap();
    assert_eq!(first, "");
    println!(
        "MySQL 8.4, first login with sslmode=disabled: gets in unencrypted (the RSA exchange)"
    );

    // A wrong password is refused, and the error doesn't show it.
    let mut wrong = config(Dialect::MySql, url.clone(), &[("sslmode", "disabled")]);
    wrong.password = Some("Not-The-Secret-91".to_owned());
    let refused = session_tls(&wrong, status).await.unwrap_err().to_string();
    assert!(!refused.contains("Not-The-Secret-91"), "{refused}");
    println!("MySQL 8.4, a wrong password without TLS: refused ({refused})");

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

    // And again after the TLS logins, with the password now cached by the server.
    let plain = session_tls(&disabled, status).await.unwrap();
    assert_eq!(plain, "");
    println!("MySQL 8.4, after a TLS login: sslmode=disabled still gets in unencrypted");

    // The migrations' connection, as a user the server hasn't seen log in yet: the same.
    let root = format!("mysql://root@127.0.0.1:{port}/test");
    let mut admin = mysql_async::Conn::from_url(root).await.unwrap();
    mysql_async::prelude::Queryable::query_drop(
        &mut admin,
        "CREATE USER 'migrator'@'%' IDENTIFIED BY 'migrator-secret'; \
         GRANT ALL ON test.* TO 'migrator'@'%'; \
         GRANT SELECT ON performance_schema.session_status TO 'migrator'@'%';",
    )
    .await
    .unwrap();
    let migrator = |properties: &[(&str, &str)]| {
        let mut config = config(Dialect::MySql, url.clone(), properties);
        config.username = Some("migrator".to_owned());
        config.password = Some("migrator-secret".to_owned());
        config
    };
    let mut sessions = MigrationSessions::new("mysql");
    // As the app's: a first login without TLS gets in, the password encrypted with the
    // server's key.
    let first = sessions
        .record(&migrator(&[("sslmode", "disabled")]), status)
        .await
        .unwrap();
    assert_eq!(first, "");
    let mut wrong = migrator(&[("sslmode", "required")]);
    wrong.password = Some("Not-The-Secret-92".to_owned());
    let refused = sessions
        .record(&wrong, status)
        .await
        .unwrap_err()
        .to_string();
    assert!(!refused.contains("Not-The-Secret-92"), "{refused}");
    assert!(refused.contains("Access denied"), "{refused}");
    for properties in [&[][..], &[("sslmode", "required")]] {
        let version = sessions
            .record(&migrator(properties), status)
            .await
            .unwrap();
        assert!(version.starts_with("TLSv1."), "{properties:?}: {version:?}");
    }
    let after_tls = sessions
        .record(&migrator(&[("sslmode", "disabled")]), status)
        .await
        .unwrap();
    assert_eq!(after_tls, "");
    let zone = sessions
        .record(&migrator(&[]), "@@session.time_zone")
        .await
        .unwrap();
    assert_eq!(zone, "+00:00");
    let chosen = sessions
        .record(&migrator(&[("timezone", "+03:30")]), "@@session.time_zone")
        .await
        .unwrap();
    assert_eq!(chosen, "+03:30");
    println!(
        "MySQL 8.4, migrations: as the app's - in without TLS at the first login, TLS by \
         default and with sslmode=required, a wrong password refused unprinted ({refused}), the \
         session's time zone"
    );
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
        &config(Dialect::MariaDb, url.clone(), &[]),
        "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
         WHERE VARIABLE_NAME = 'Ssl_version')",
    )
    .await
    .unwrap();
    assert!(version.starts_with("TLSv1."), "{version:?}");
    println!("MariaDB 11.8: password login over {version}");

    let migrated = MigrationSessions::new("mariadb")
        .record(
            &config(Dialect::MariaDb, url, &[]),
            "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
             WHERE VARIABLE_NAME = 'Ssl_version')",
        )
        .await
        .unwrap();
    assert!(migrated.starts_with("TLSv1."), "{migrated:?}");
    println!("MariaDB 11.8, migrations: over {migrated} too");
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
    let encrypted = "(SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid())";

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
    println!("PostgreSQL with ssl=on: encrypted with sslmode=require, and by default (prefer)");

    let refused = session_tls(
        &config(
            Dialect::Postgres,
            url.clone(),
            &[("sslmode", "verify-full")],
        ),
        encrypted,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(!refused.contains("wallet-secret"), "{refused}");
    println!(
        "PostgreSQL with sslmode=verify-full: the self-signed certificate is refused ({refused})"
    );

    // The migrations' connection: the same.
    let mut sessions = MigrationSessions::new("postgres");
    let required = sessions
        .record(
            &config(Dialect::Postgres, url.clone(), &[("sslmode", "require")]),
            encrypted,
        )
        .await
        .unwrap();
    assert_eq!(required, "true");
    let preferred = sessions
        .record(&config(Dialect::Postgres, url.clone(), &[]), encrypted)
        .await
        .unwrap();
    assert_eq!(preferred, "true");
    let disabled = sessions
        .record(
            &config(Dialect::Postgres, url.clone(), &[("sslmode", "disable")]),
            encrypted,
        )
        .await
        .unwrap();
    assert_eq!(disabled, "false");
    let named = sessions
        .record(
            &config(
                Dialect::Postgres,
                url.clone(),
                &[("application_name", "wallet-migrations")],
            ),
            "current_setting('application_name')",
        )
        .await
        .unwrap();
    assert_eq!(named, "wallet-migrations");
    let refused = sessions
        .record(
            &config(
                Dialect::Postgres,
                url.clone(),
                &[("sslmode", "verify-full")],
            ),
            encrypted,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(!refused.contains("wallet-secret"), "{refused}");
    assert!(refused.contains("UnknownIssuer"), "{refused}");
    println!(
        "PostgreSQL, migrations: encrypted with require and by default, not with disable, \
         application_name set, verify-full refusing the self-signed certificate ({refused})"
    );

    // libpq's meanings, for both: `allow` tries TLS first, and `require` with `sslrootcert`
    // checks the chain - here against a CA that signed nothing, so both refuse.
    let unrelated_ca = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/certs/unrelated-ca.pem");
    let allow = config(Dialect::Postgres, url.clone(), &[("sslmode", "allow")]);
    assert_eq!(session_tls(&allow, encrypted).await.unwrap(), "true");
    assert_eq!(sessions.record(&allow, encrypted).await.unwrap(), "true");
    let checked = config(
        Dialect::Postgres,
        url.clone(),
        &[("sslmode", "require"), ("sslrootcert", unrelated_ca)],
    );
    let app = session_tls(&checked, encrypted)
        .await
        .unwrap_err()
        .to_string();
    assert!(app.contains("UnknownIssuer"), "{app}");
    let migrations = sessions
        .record(&checked, encrypted)
        .await
        .unwrap_err()
        .to_string();
    assert!(migrations.contains("UnknownIssuer"), "{migrations}");
    println!(
        "PostgreSQL, app and migrations: allow encrypts; require with sslrootcert checks the \
         chain ({migrations})"
    );

    // An `sslmode` in the URL counts, for both; a property wins over it.
    let in_url = config(Dialect::Postgres, format!("{url}?sslmode=disable"), &[]);
    assert_eq!(session_tls(&in_url, encrypted).await.unwrap(), "false");
    assert_eq!(sessions.record(&in_url, encrypted).await.unwrap(), "false");
    let overridden = config(
        Dialect::Postgres,
        format!("{url}?sslmode=disable"),
        &[("sslmode", "require")],
    );
    assert_eq!(session_tls(&overridden, encrypted).await.unwrap(), "true");
    assert_eq!(
        sessions.record(&overridden, encrypted).await.unwrap(),
        "true"
    );
    println!("PostgreSQL, app and migrations: sslmode in the URL counts, a property wins");

    // Every sslmode in the URL counts, not only the three tokio-postgres reads itself:
    // verify-full checks the certificate, for both (such a URL was "not a PostgreSQL URL
    // tokio-postgres can read").
    let verified = config(Dialect::Postgres, format!("{url}?sslmode=verify-full"), &[]);
    let app = session_tls(&verified, encrypted)
        .await
        .unwrap_err()
        .to_string();
    let migrations = sessions
        .record(&verified, encrypted)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(refused.contains("UnknownIssuer"), "{refused}");
    }
    println!(
        "PostgreSQL, app and migrations: sslmode=verify-full in the URL checks the certificate \
         ({app})"
    );

    // sslnegotiation=direct, from a YAML file and a TOML file: TLS from the first byte, which
    // PostgreSQL 17 takes from a client that names the protocol (ALPN "postgresql", as libpq 17
    // names it). tokio-postgres reads the setting: with `prefer`, it refuses it, as libpq does.
    let base = config(Dialect::Postgres, url.clone(), &[]);
    for (format, read) in common::read_from_files(
        "tls-direct",
        &base,
        &[("sslmode", "\"require\""), ("sslnegotiation", "\"direct\"")],
    ) {
        let direct = read.unwrap();
        assert_eq!(
            session_tls(&direct, encrypted).await.unwrap(),
            "true",
            "{format}"
        );
        assert_eq!(
            sessions.record(&direct, encrypted).await.unwrap(),
            "true",
            "{format}"
        );
    }
    let weak = config(
        Dialect::Postgres,
        url.clone(),
        &[("sslnegotiation", "direct")],
    );
    let refused = session_tls(&weak, encrypted).await.unwrap_err().to_string();
    assert!(
        refused.contains("may not be used with sslnegotiation=direct"),
        "{refused}"
    );
    println!(
        "PostgreSQL, app and migrations: sslnegotiation=direct from a YAML and a TOML file \
         encrypts; with prefer, tokio-postgres refuses it ({refused})"
    );
}

/// A server without TLS: a URL asking for it is refused by the app's connections and by the
/// migrations' alike. (The app's used to drop the URL's `sslmode` and connect without TLS.)
#[tokio::test(flavor = "multi_thread")]
async fn postgres_without_tls_refuses_a_url_that_asks_for_it() {
    let container = Postgres::default()
        .with_user("wallet")
        .with_password("wallet-secret")
        .with_db_name("wallet")
        .with_tag("17")
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let url = format!("postgres://127.0.0.1:{port}/wallet");
    let encrypted = "(SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid())";
    let mut sessions = MigrationSessions::new("postgres-plain");

    let preferred = config(Dialect::Postgres, url.clone(), &[]);
    assert_eq!(session_tls(&preferred, encrypted).await.unwrap(), "false");
    assert_eq!(
        sessions.record(&preferred, encrypted).await.unwrap(),
        "false"
    );

    for required in [
        config(Dialect::Postgres, format!("{url}?sslmode=require"), &[]),
        config(Dialect::Postgres, url.clone(), &[("sslmode", "require")]),
    ] {
        let app = session_tls(&required, encrypted)
            .await
            .unwrap_err()
            .to_string();
        let migrations = sessions
            .record(&required, encrypted)
            .await
            .unwrap_err()
            .to_string();
        assert!(!app.contains("wallet-secret"), "{app}");
        assert!(!migrations.contains("wallet-secret"), "{migrations}");
        assert!(migrations.contains("does not support TLS"), "{migrations}");
        println!("PostgreSQL without TLS, sslmode=require: refused ({app}) ({migrations})");
    }
}
