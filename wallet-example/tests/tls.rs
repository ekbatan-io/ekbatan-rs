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
//! - mysql_async's own TLS switches (`require_ssl`, `verify_ca`, `verify_identity`) instead of
//!   `sslmode`, read as mysql_async reads them; both at once refused. PostgreSQL's
//!   `channel_binding` with TLS on. (Both refused until 2026-12-13.)

mod common;

use std::path::{Path, PathBuf};

use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::core::ExecCommand;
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

/// The names of `properties`, never their values, for a message.
fn names(properties: &[(&str, &str)]) -> String {
    properties
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ")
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
        assert!(
            version.starts_with("TLSv1."),
            "{}: {version:?}",
            names(properties)
        );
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

    // The server's own CA (MySQL makes one at its first start), for a chain to check.
    let mut cat = container
        .exec(ExecCommand::new(["cat", "/var/lib/mysql/ca.pem"]))
        .await
        .unwrap();
    let authority = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tls-mysql-server-ca.pem");
    std::fs::write(&authority, cat.stdout_to_vec().await.unwrap()).unwrap();
    mysql_async_tls_switches(Dialect::MySql, port, status, Some(&authority)).await;
}

/// mysql_async's own TLS switches instead of Ekbatan's `sslmode` (refused until 2026-12-13), for
/// the app and the migrations, in a database of their own: TLS only with `require_ssl=true`, the
/// certificate then checked against the roots built in unless `verify_ca=false`, `sslca` added to
/// them. Given beside `sslmode`, refused before connecting.
async fn mysql_async_tls_switches(
    dialect: Dialect,
    port: u16,
    status: &'static str,
    authority: Option<&Path>,
) {
    let mut admin = mysql_async::Conn::from_url(format!("mysql://root@127.0.0.1:{port}/test"))
        .await
        .unwrap();
    mysql_async::prelude::Queryable::query_drop(
        &mut admin,
        "CREATE DATABASE switches; GRANT ALL ON switches.* TO 'wallet'@'%';",
    )
    .await
    .unwrap();
    let url = format!("mysql://127.0.0.1:{port}/switches");
    let mut sessions = MigrationSessions::new(if dialect == Dialect::MySql {
        "mysql-switches"
    } else {
        "mariadb-switches"
    });
    let with = |properties: &[(&str, &str)]| config(dialect, url.clone(), properties);

    // `require_ssl=true` alone: the chain and the host name are checked, and the server's own
    // certificate is no built-in root's.
    let strict = with(&[("require_ssl", "true")]);
    let app = session_tls(&strict, status).await.unwrap_err().to_string();
    let migrations = sessions
        .record(&strict, status)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(refused.contains("UnknownIssuer"), "{refused}");
    }
    // `verify_ca=false` beside it: nothing checked, TLS.
    let unchecked = with(&[("require_ssl", "true"), ("verify_ca", "false")]);
    let app = session_tls(&unchecked, status).await.unwrap();
    let migrations = sessions.record(&unchecked, status).await.unwrap();
    assert!(
        app.starts_with("TLSv1.") && migrations.starts_with("TLSv1."),
        "{app} {migrations}"
    );
    // `require_ssl=false`: no TLS, where Ekbatan's default (`preferred`) uses it; and
    // `verify_ca` without `require_ssl`, which mysql_async reads only beside `require_ssl=true`:
    // no TLS either.
    for properties in [&[("require_ssl", "false")][..], &[("verify_ca", "false")]] {
        let plain = with(properties);
        let app = session_tls(&plain, status).await.unwrap();
        let migrations = sessions.record(&plain, status).await.unwrap();
        assert_eq!(
            (app.as_str(), migrations.as_str()),
            ("", ""),
            "{}",
            names(properties)
        );
    }
    println!(
        "{dialect:?}, mysql_async's switches, app and migrations: require_ssl on alone refuses \
         the server's own certificate (UnknownIssuer); with verify_ca off, {app}; require_ssl \
         off, and verify_ca off without require_ssl, connect without TLS"
    );

    if let Some(authority) = authority {
        // `sslca` is added to the roots: with the server's CA the chain passes, and the host name
        // fails - mysql_async 0.37 skips that check (`verify_identity=false`) only for an error
        // rustls 0.23.46 no longer gives; with a CA that signed nothing, the chain fails. Ekbatan's
        // own `sslmode=VERIFY_CA` goes through the same mysql_async check.
        let unrelated = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/certs/unrelated-ca.pem");
        let server_ca = authority.to_str().unwrap();
        for (properties, expected) in [
            (
                vec![
                    ("require_ssl", "true"),
                    ("verify_identity", "false"),
                    ("sslca", server_ca),
                ],
                "certificate not valid for name",
            ),
            (
                vec![
                    ("require_ssl", "true"),
                    ("verify_identity", "false"),
                    ("sslca", unrelated),
                ],
                "UnknownIssuer",
            ),
            (
                vec![("sslmode", "verify_ca"), ("sslca", server_ca)],
                "certificate not valid for name",
            ),
        ] {
            let checked = with(&properties);
            let app = session_tls(&checked, status).await.unwrap_err().to_string();
            let migrations = sessions
                .record(&checked, status)
                .await
                .unwrap_err()
                .to_string();
            for refused in [&app, &migrations] {
                assert!(
                    refused.contains(expected),
                    "{}: {refused}",
                    names(&properties)
                );
            }
            println!(
                "{dialect:?}, {}: app and migrations refused ({app})",
                names(&properties)
            );
        }
    }

    // Both ways at once: refused before connecting, by the app and the migrations, naming them.
    let both = with(&[("sslmode", "required"), ("require_ssl", "true")]);
    let app = session_tls(&both, status).await.unwrap_err().to_string();
    let migrations = sessions
        .record(&both, status)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(
            refused.contains("give TLS twice: Ekbatan's 'sslmode' and mysql_async's 'require_ssl'"),
            "{refused}"
        );
    }
    println!("{dialect:?}, sslmode and require_ssl: app and migrations refused ({app})");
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
            &config(Dialect::MariaDb, url.clone(), &[]),
            "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
             WHERE VARIABLE_NAME = 'Ssl_version')",
        )
        .await
        .unwrap();
    assert!(migrated.starts_with("TLSv1."), "{migrated:?}");
    println!("MariaDB 11.8, migrations: over {migrated} too");

    mysql_async_tls_switches(
        Dialect::MariaDb,
        port,
        "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
         WHERE VARIABLE_NAME = 'Ssl_version')",
        None,
    )
    .await;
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

    // channel_binding (tokio-postgres's; refused until 2026-12-13) over TLS: `require` is refused
    // on every login, by the app and the migrations - tokio-postgres-rustls hands tokio-postgres
    // no hash of the server's certificate, so it never binds - and Ekbatan says so after
    // tokio-postgres's message, which blames the server. `prefer` and `disable` log in, encrypted.
    for properties in [
        &[("channel_binding", "require")][..],
        &[("channel_binding", "require"), ("sslmode", "require")],
    ] {
        let bound = config(Dialect::Postgres, url.clone(), properties);
        let app = session_tls(&bound, encrypted)
            .await
            .unwrap_err()
            .to_string();
        let migrations = sessions
            .record(&bound, encrypted)
            .await
            .unwrap_err()
            .to_string();
        for refused in [&app, &migrations] {
            assert!(
                refused.contains("server did not use channel binding")
                    && refused.contains("tokio-postgres binds no login"),
                "{refused}"
            );
        }
        println!(
            "PostgreSQL with ssl=on, a binding demanded ({} given): app and migrations refused \
             ({app})",
            names(properties)
        );
    }
    for value in ["prefer", "disable"] {
        let bound = config(
            Dialect::Postgres,
            url.clone(),
            &[("channel_binding", value)],
        );
        assert_eq!(session_tls(&bound, encrypted).await.unwrap(), "true");
        assert_eq!(sessions.record(&bound, encrypted).await.unwrap(), "true");
    }
    println!(
        "PostgreSQL with ssl=on, channel_binding preferring a binding and turning it off: app \
         and migrations encrypted"
    );
}

/// Several hosts with `sslmode=verify-full`: each host's own name is checked against the
/// server's certificate, as libpq checks it. The certificate, signed by a CA made when the
/// container starts, is valid for `127.0.0.1` alone. The hosts `localhost` and `127.0.0.1` reach
/// the same server (`hostaddr` 127.0.0.1 for both): `127.0.0.1` passes the name check;
/// `localhost` fails it, and the walk ends there, as libpq's does (measured: libpq 18 tries no
/// host after one whose certificate fails the check) - for the app's connections and the
/// migrations' alike.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_verify_full_checks_each_hosts_own_name() {
    let container = Postgres::default()
        .with_user("wallet")
        .with_password("wallet-secret")
        .with_db_name("wallet")
        .with_tag("17")
        .with_cmd([
            "sh",
            "-c",
            "mkdir -p /tls && cd /tls \
             && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem \
                -subj /CN=test-authority \
             && openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
                -subj /CN=test-server \
             && echo subjectAltName=IP:127.0.0.1 > server.ext \
             && openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
                -days 2 -extfile server.ext -out server.pem \
             && chown postgres:postgres server.key server.pem && chmod 600 server.key \
             && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tls/server.pem \
                -c ssl_key_file=/tls/server.key",
        ])
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let mut cat = container
        .exec(ExecCommand::new(["cat", "/tls/ca.pem"]))
        .await
        .unwrap();
    let authority = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tls-two-hosts-ca.pem");
    std::fs::write(&authority, cat.stdout_to_vec().await.unwrap()).unwrap();
    let authority = authority.to_str().unwrap();
    let encrypted = "(SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid())";
    let checked = |hosts: &str| {
        config(
            Dialect::Postgres,
            format!("postgres://{hosts}/wallet"),
            &[
                ("sslmode", "verify-full"),
                ("sslrootcert", authority),
                ("hostaddr", "127.0.0.1,127.0.0.1"),
            ],
        )
    };
    let mut sessions = MigrationSessions::new("postgres-two-hosts");

    // One host each: the certificate is valid for 127.0.0.1, not for localhost.
    let one = config(
        Dialect::Postgres,
        format!("postgres://127.0.0.1:{port}/wallet"),
        &[("sslmode", "verify-full"), ("sslrootcert", authority)],
    );
    assert_eq!(session_tls(&one, encrypted).await.unwrap(), "true");
    let localhost = config(
        Dialect::Postgres,
        format!("postgres://localhost:{port}/wallet"),
        &[
            ("sslmode", "verify-full"),
            ("sslrootcert", authority),
            ("hostaddr", "127.0.0.1"),
        ],
    );
    let refused = session_tls(&localhost, encrypted)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not valid for name"), "{refused}");

    // 127.0.0.1 first: it passes.
    let passes = checked(&format!("127.0.0.1:{port},localhost:{port}"));
    assert_eq!(session_tls(&passes, encrypted).await.unwrap(), "true");
    assert_eq!(sessions.record(&passes, encrypted).await.unwrap(), "true");
    // localhost first: refused by its name, and the walk ends there, as libpq's does; 127.0.0.1
    // after it is not tried.
    let stops = checked(&format!("localhost:{port},127.0.0.1:{port}"));
    let app = session_tls(&stops, encrypted)
        .await
        .unwrap_err()
        .to_string();
    let migrations = sessions
        .record(&stops, encrypted)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(!refused.contains("wallet-secret"), "{refused}");
        assert!(
            refused.contains(
                "connecting stopped at host 1: its server was reached but the connection failed, \
                 so the host after it was not tried (as with libpq): host 1 - error performing \
                 TLS handshake"
            ) && refused.contains("not valid for name"),
            "{refused}"
        );
    }
    println!(
        "PostgreSQL, verify-full, one server as 127.0.0.1 and as localhost: 127.0.0.1 first \
         connected encrypted; localhost first refused by the name check ({refused}), the walk \
         ending there as libpq's does ({app}) - app and migrations"
    );

    // A dead first host, then localhost: both fail, each for its own reason.
    let neither = checked(&format!("127.0.0.1:1,localhost:{port}"));
    let app = session_tls(&neither, encrypted)
        .await
        .unwrap_err()
        .to_string();
    let migrations = sessions
        .record(&neither, encrypted)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(!refused.contains("wallet-secret"), "{refused}");
        assert!(
            refused.contains("connecting failed on each of the 2 hosts, tried in turn: ")
                && refused.contains("host 1 - error connecting to server")
                && refused.contains("; host 2 - error performing TLS handshake")
                && refused.contains("not valid for name"),
            "{refused}"
        );
    }
    println!(
        "PostgreSQL, verify-full, a dead host then localhost: app and migrations refused ({app})"
    );
}

/// Several hosts with `sslmode=verify_identity` on MySQL and MariaDB: each host's own name is
/// checked against the server's certificate, the name kept when the walk connects to an address
/// it looked up for it. The certificate, signed by a CA made when the container starts, is valid
/// for `127.0.0.1` alone; the hosts `localhost` and `127.0.0.1` reach the same server.
/// `127.0.0.1` passes the check; `localhost` fails it, and the walk goes on to the next host, as
/// Java's drivers go on past a certificate that fails - for the app's connections and the
/// migrations' alike.
#[tokio::test(flavor = "multi_thread")]
async fn mysql_verify_identity_checks_each_hosts_own_name() {
    verify_identity_checks_each_hosts_own_name(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_verify_identity_checks_each_hosts_own_name() {
    verify_identity_checks_each_hosts_own_name(Dialect::MariaDb).await;
}

async fn verify_identity_checks_each_hosts_own_name(dialect: Dialect) {
    // A CA, and a certificate it signs for 127.0.0.1 alone, made in the container, then the
    // server started with them.
    let script = |server: &str| {
        format!(
            "mkdir -p /tls && cd /tls \
             && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem \
                -subj /CN=test-authority \
             && openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
                -subj /CN=test-server \
             && echo subjectAltName=IP:127.0.0.1 > server.ext \
             && openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
                -days 2 -extfile server.ext -out server.pem \
             && chown -R mysql:mysql /tls \
             && exec docker-entrypoint.sh {server} --ssl-ca=/tls/ca.pem \
                --ssl-cert=/tls/server.pem --ssl-key=/tls/server.key"
        )
    };
    let cat = ExecCommand::new(["cat", "/tls/ca.pem"]);
    let (port, authority, _container): (u16, Vec<u8>, Box<dyn std::any::Any>) = match dialect {
        Dialect::MySql => {
            let container = Mysql::default()
                .with_tag("8.4")
                .with_cmd(["sh".to_owned(), "-c".to_owned(), script("mysqld")])
                .start()
                .await
                .unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let ca = container
                .exec(cat)
                .await
                .unwrap()
                .stdout_to_vec()
                .await
                .unwrap();
            (port, ca, Box::new(container))
        }
        _ => {
            let container = Mariadb::default()
                .with_tag("11.8")
                .with_cmd(["sh".to_owned(), "-c".to_owned(), script("mariadbd")])
                .start()
                .await
                .unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let ca = container
                .exec(cat)
                .await
                .unwrap()
                .stdout_to_vec()
                .await
                .unwrap();
            (port, ca, Box::new(container))
        }
    };
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tls-hosts-{dialect:?}-ca.pem"));
    std::fs::write(&path, authority).unwrap();
    let authority = path.to_str().unwrap();
    let encrypted = match dialect {
        Dialect::MySql => {
            "(SELECT VARIABLE_VALUE FROM performance_schema.session_status \
             WHERE VARIABLE_NAME = 'Ssl_version')"
        }
        _ => {
            "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS \
             WHERE VARIABLE_NAME = 'Ssl_version')"
        }
    };
    let checked = |hosts: &str| {
        let mut config = config(
            dialect,
            format!("mysql://{hosts}/test"),
            &[("sslmode", "verify_identity"), ("sslca", authority)],
        );
        config.username = Some("root".to_owned());
        config.password = None;
        config
    };
    let mut sessions = MigrationSessions::new(if dialect == Dialect::MySql {
        "mysql-two-hosts"
    } else {
        "mariadb-two-hosts"
    });

    // One host each: the certificate is valid for 127.0.0.1, not for localhost.
    let one = session_tls(&checked(&format!("127.0.0.1:{port}")), encrypted)
        .await
        .unwrap();
    assert!(one.starts_with("TLSv1."), "{one:?}");
    let refused = session_tls(&checked(&format!("localhost:{port}")), encrypted)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not valid for name"), "{refused}");

    // Either first: localhost fails its check and the walk goes on; 127.0.0.1 passes.
    for hosts in [
        format!("localhost:{port},127.0.0.1:{port}"),
        format!("127.0.0.1:{port},localhost:{port}"),
    ] {
        let app = session_tls(&checked(&hosts), encrypted).await.unwrap();
        let migrations = sessions.record(&checked(&hosts), encrypted).await.unwrap();
        assert!(
            app.starts_with("TLSv1.") && migrations.starts_with("TLSv1."),
            "{app:?}, {migrations:?}"
        );
    }

    // A dead first host, then localhost: both fail, each for its own reason.
    let neither = checked(&format!("127.0.0.1:1,localhost:{port}"));
    let app = session_tls(&neither, encrypted)
        .await
        .unwrap_err()
        .to_string();
    let migrations = sessions
        .record(&neither, encrypted)
        .await
        .unwrap_err()
        .to_string();
    for refused in [&app, &migrations] {
        assert!(
            refused.contains("connecting failed on each of the 2 hosts, tried in turn: ")
                && refused.contains("host 1 - Input/output error: Input/output error: Connection")
                // localhost: one try per address it has here.
                && refused.contains("; host 2")
                && refused.contains("not valid for name"),
            "{refused}"
        );
    }
    println!(
        "{dialect:?}, verify_identity, one server as 127.0.0.1 and as localhost: localhost alone \
         refused by the name check ({refused}); with 127.0.0.1 after it or before it, the app \
         and the migrations connected encrypted; a dead host then localhost: refused ({app})"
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
