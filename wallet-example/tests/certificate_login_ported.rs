//! Java's `DataSourcePropertiesCertificateLoginIntegrationTest` (ekbatan-integration-tests,
//! postgres-sharded), case by case: a TLS client-certificate login on a real PostgreSQL that
//! accepts no other kind of login (`pg_hba.conf`: `hostssl ... cert` only).
//!
//! Java's login uses an encrypted client key, opened by the driver's `sslpassword` from
//! `data-source-properties`. Rust reads no encrypted key (rustls doesn't; docs/DB-CONFIG-LEDGER.md
//! C29: it needs a new crate, which needs the user), and refuses `sslpassword`. So the cases that
//! need the encrypted key pin what Rust does with it, and the login itself is shown with the same
//! certificate and the key unencrypted: migrations and the app's pool log in as the
//! certificate's user, over TLS, with no password anywhere.
//!
//! The certificates are made fresh in the server's container for each run; nothing secret is
//! committed. Every `tracing` line, from every crate at every level, is searched for the key
//! password. A test binary of its own: it installs the process's global `tracing` subscriber.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use diesel::sql_types::Text;
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::core::ExecCommand;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const USER: &str = "orders_app";
const KEY_PASSWORD: &str = "K3y-Zq7-cert-rust-pw";
const WRONG: &str = "Wr0ng-Zq7-cert-rust-pw";

// ------------------------------------------------------------------ the log

/// Every field of every line logged, as text.
static LOG: Mutex<String> = Mutex::new(String::new());

struct Capture {
    next_span: AtomicU64,
}

struct Written(String);

impl Visit for Written {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0 += &format!(" {}={value:?}", field.name());
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut text = Written(String::new());
        attributes.record(&mut text);
        *LOG.lock().unwrap() += &format!("span{}\n", text.0);
        Id::from_u64(self.next_span.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn record(&self, _: &Id, values: &Record<'_>) {
        let mut text = Written(String::new());
        values.record(&mut text);
        *LOG.lock().unwrap() += &format!("span{}\n", text.0);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut text = Written(String::new());
        event.record(&mut text);
        *LOG.lock().unwrap() += &format!(
            "{} {}:{}\n",
            event.metadata().level(),
            event.metadata().target(),
            text.0
        );
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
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

// ------------------------------------------------------------------ the server

/// A PostgreSQL that takes only client-certificate logins over TLS, and the files a client needs.
struct Server {
    port: u16,
    ca: PathBuf,
    client_certificate: PathBuf,
    client_key: PathBuf,
    encrypted_client_key: PathBuf,
    migrations: PathBuf,
    _container: ContainerAsync<Postgres>,
}

impl Server {
    async fn start() -> Server {
        // A certificate authority, the server's certificate (for 127.0.0.1), the client's
        // (for orders_app) and its key twice, plain and encrypted; `pg_hba.conf` allowing only
        // certificate logins over TLS (the local socket stays open for initdb); the role and its
        // database, made by the image's initdb step.
        let script = format!(
            "set -e; mkdir -p /tls && cd /tls \
             && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem \
                -subj /CN=test-authority \
             && openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
                -subj /CN=test-server \
             && echo subjectAltName=IP:127.0.0.1 > server.ext \
             && openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
                -days 2 -extfile server.ext -out server.pem \
             && openssl req -newkey rsa:2048 -nodes -keyout client.key -out client.csr \
                -subj /CN={USER} \
             && openssl x509 -req -in client.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
                -days 2 -out client.pem \
             && openssl pkcs8 -topk8 -v2 aes-256-cbc -in client.key -out client-encrypted.key \
                -passout pass:{KEY_PASSWORD} \
             && printf 'local all all trust\\nhostssl all all all cert\\n' > pg_hba.conf \
             && printf 'CREATE ROLE {USER} LOGIN;\\nCREATE DATABASE orders OWNER {USER};\\n' \
                > /docker-entrypoint-initdb.d/init.sql \
             && chown postgres:postgres server.key server.pem ca.pem pg_hba.conf \
             && chmod 600 server.key \
             && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tls/server.pem \
                -c ssl_key_file=/tls/server.key -c ssl_ca_file=/tls/ca.pem \
                -c hba_file=/tls/pg_hba.conf"
        );
        let container = Postgres::default()
            .with_tag("17")
            .with_cmd(["sh".to_owned(), "-c".to_owned(), script])
            .start()
            .await
            .expect("PostgreSQL starts");
        let port = container.get_host_port_ipv4(5432).await.unwrap();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("certificate-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = async |name: &str| {
            let mut cat = container
                .exec(ExecCommand::new(["cat".to_owned(), format!("/tls/{name}")]))
                .await
                .unwrap();
            let path = dir.join(name);
            std::fs::write(&path, cat.stdout_to_vec().await.unwrap()).unwrap();
            path
        };
        let ca = copy("ca.pem").await;
        let client_certificate = copy("client.pem").await;
        let client_key = copy("client.key").await;
        let encrypted_client_key = copy("client-encrypted.key").await;
        let migrations = dir.join("migrations");
        std::fs::create_dir_all(&migrations).unwrap();
        std::fs::write(
            migrations.join("V1__seen.sql"),
            "CREATE TABLE seen AS SELECT current_user::text AS who, \
             (SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()) AS tls, \
             (SELECT client_dn FROM pg_stat_ssl WHERE pid = pg_backend_pid()) AS client_dn;",
        )
        .unwrap();
        Server {
            port,
            ca,
            client_certificate,
            client_key,
            encrypted_client_key,
            migrations,
            _container: container,
        }
    }

    /// The URL a certificate login needs: verify the server, present the client certificate.
    fn url(&self, key: &Path) -> String {
        format!(
            "postgres://127.0.0.1:{}/orders?sslmode=verify-full&sslrootcert={}&sslcert={}&sslkey={}",
            self.port,
            self.ca.display(),
            self.client_certificate.display(),
            key.display()
        )
    }

    fn config(&self, key: &Path, settings: &[(&str, &str)]) -> DataSourceConfig {
        DataSourceConfig {
            username: Some(USER.to_owned()),
            data_source_properties: settings
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            ..DataSourceConfig::new(Dialect::Postgres, self.url(key), 2)
        }
    }
}

fn chain_of(error: &(dyn std::error::Error + 'static)) -> String {
    let mut chain = format!("{error}\n{error:?}\n");
    let mut cause = error.source();
    while let Some(inner) = cause {
        chain += &format!("{inner}\n{inner:?}\n");
        cause = inner.source();
    }
    chain
}

// ------------------------------------------------------------------ the cases

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    observe();
    let server = Server::start().await;

    a_certificate_login_with_an_encrypted_key_works_for_migrations_and_the_application_pool(
        &server,
    )
    .await;
    without_the_key_password_the_login_fails(&server).await;
    a_wrong_key_password_fails_and_is_never_repeated(&server).await;
    the_key_password_in_the_url_is_refused_before_anything_connects(&server).await;
    this_server_accepts_no_login_but_a_certificate(&server).await;

    let log = LOG.lock().unwrap().clone();
    assert!(!log.is_empty());
    assert!(!log.contains(KEY_PASSWORD), "the key password was logged");
    assert!(!log.contains(WRONG), "the wrong key password was logged");
}

/// Differs: Java logs in with the encrypted key, opened by `sslpassword` from
/// data-source-properties. Rust refuses `sslpassword` (C29); the same certificate with its key
/// unencrypted logs in, for migrations and the app's pool alike.
async fn a_certificate_login_with_an_encrypted_key_works_for_migrations_and_the_application_pool(
    server: &Server,
) {
    println!(
        "case: a_certificate_login_with_an_encrypted_key_works_for_migrations_and_the_application_pool"
    );
    let encrypted = server.config(
        &server.encrypted_client_key,
        &[("sslpassword", KEY_PASSWORD)],
    );
    assert!(encrypted.password.is_none());
    let refused = Migrator::migrate(&encrypted, [&server.migrations])
        .await
        .unwrap_err();
    println!("  Rust, the encrypted key with sslpassword: {refused}");
    assert!(matches!(refused, Error::Config(_)), "{refused:?}");
    assert!(
        refused
            .to_string()
            .contains("data_source_properties 'sslpassword' is not a setting read for PostgreSQL"),
        "{refused}"
    );
    assert!(!chain_of(&refused).contains(KEY_PASSWORD));

    // The certificate is the login: no password anywhere.
    let config = server.config(&server.client_key, &[]);
    assert!(config.password.is_none());
    let migrated = Migrator::migrate(&config, [&server.migrations])
        .await
        .unwrap();
    assert_eq!(migrated.migrations_executed, 1);
    let pool = ConnectionProvider::from_config(&config).unwrap();
    let seen = pool
        .db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(
            "(SELECT who || ' | ' || tls::text || ' | ' || client_dn || ' | ' || current_user \
             || ' | ' || (SELECT ssl::text FROM pg_stat_ssl WHERE pid = pg_backend_pid()) \
             FROM seen)",
        )))
        .await
        .unwrap();
    pool.close().await;
    println!(
        "  Rust, the key unencrypted: migration's login | TLS | client DN | pool's login | TLS: {seen}"
    );
    let parts: Vec<&str> = seen.split(" | ").collect();
    assert_eq!(parts[0], USER);
    assert_eq!(parts[1], "true");
    assert!(parts[2].contains(&format!("CN={USER}")), "{seen}");
    assert_eq!(parts[3], USER);
    assert_eq!(parts[4], "true");
}

/// Differs: Java's driver says "Could not read password for SSL key file"; Rust can't read the
/// encrypted key at all, with or without a password, and says so.
async fn without_the_key_password_the_login_fails(server: &Server) {
    println!("case: without_the_key_password_the_login_fails");
    let config = server.config(&server.encrypted_client_key, &[]);
    let refused = Migrator::migrate(&config, [&server.migrations])
        .await
        .unwrap_err();
    println!("  Rust: {refused}");
    assert_eq!(
        refused.to_string(),
        "invalid configuration: data_source_properties 'sslkey' is an encrypted key, which \
         Ekbatan can't read: decrypt it into a file of its own (openssl pkey -in <key> -out \
         <new key>) and name that one"
    );
    assert!(!chain_of(&refused).contains(KEY_PASSWORD));
}

/// Differs: Java's driver says "Could not decrypt SSL key file"; Rust refuses `sslpassword`
/// before connecting, as above. Neither repeats the password.
async fn a_wrong_key_password_fails_and_is_never_repeated(server: &Server) {
    println!("case: a_wrong_key_password_fails_and_is_never_repeated");
    let config = server.config(&server.encrypted_client_key, &[("sslpassword", WRONG)]);
    let refused = Migrator::migrate(&config, [&server.migrations])
        .await
        .unwrap_err();
    println!("  Rust: {refused}");
    assert!(matches!(refused, Error::Config(_)), "{refused:?}");
    assert!(!chain_of(&refused).contains(WRONG));
}

/// Differs in the pointer only: Java points to data-source-properties; Rust, which reads no
/// encrypted key, says to remove it. Neither repeats the password or the key's path.
async fn the_key_password_in_the_url_is_refused_before_anything_connects(server: &Server) {
    println!("case: the_key_password_in_the_url_is_refused_before_anything_connects");
    let config = DataSourceConfig {
        url: format!(
            "{}&sslpassword={KEY_PASSWORD}",
            server.url(&server.encrypted_client_key)
        ),
        ..server.config(&server.encrypted_client_key, &[])
    };
    let Err(refused) = ConnectionProvider::from_config(&config) else {
        panic!("a URL carrying sslpassword is refused");
    };
    let shown = chain_of(&refused);
    println!("  Rust: {refused}");
    assert!(shown.contains("'sslpassword' setting"), "{shown}");
    assert!(!shown.contains(KEY_PASSWORD));
    assert!(!shown.contains(&server.encrypted_client_key.display().to_string()));
    let migrator = Migrator::migrate(&config, [&server.migrations])
        .await
        .unwrap_err();
    assert!(matches!(migrator, Error::Config(_)), "{migrator:?}");
    assert!(!chain_of(&migrator).contains(KEY_PASSWORD));
}

async fn this_server_accepts_no_login_but_a_certificate(server: &Server) {
    println!("case: this_server_accepts_no_login_but_a_certificate");
    let config = DataSourceConfig {
        username: Some(USER.to_owned()),
        password: Some("anything".to_owned()),
        ..DataSourceConfig::new(
            Dialect::Postgres,
            format!(
                "postgres://127.0.0.1:{}/orders?sslmode=disable",
                server.port
            ),
            2,
        )
    };
    let refused = Migrator::migrate(&config, [&server.migrations])
        .await
        .unwrap_err();
    println!("  Rust: {refused}");
    assert!(
        chain_of(&refused).contains("no pg_hba.conf entry"),
        "{refused}"
    );
}
