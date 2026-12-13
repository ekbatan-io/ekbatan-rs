//! Opening Diesel connections and pooling them, and the migrator's connections: one code, from the
//! same `DataSourceConfig` (and `dataSourceProperties`), TLS included.
//!
//! - PostgreSQL through tokio-postgres; `sslmode`: `disable`; `allow` and `prefer` (the
//!   default) try TLS and fall back to plain, without checking the certificate; `require`
//!   encrypts without checking it, or checks the chain when `sslrootcert` is given (as libpq);
//!   `verify-ca` checks the chain; `verify-full` the chain and the host name. An `sslmode` in
//!   the URL (`disable`, `prefer` or `require`, the ones tokio-postgres reads there) counts too;
//!   a property wins over it.
//! - MySQL and MariaDB through mysql_async; `sslmode`: `DISABLED`; `PREFERRED` (the default) uses
//!   TLS if the server offers it, without checking the certificate, else plain; `REQUIRED`
//!   encrypts without checking it; `VERIFY_CA` checks the chain; `VERIFY_IDENTITY` the chain and
//!   the host name.
//!
//! TLS is rustls with the `ring` backend; roots are `webpki-roots` unless `sslrootcert` /
//! `sslca` names a file.
//!
//! What a PostgreSQL config leaves out comes from libpq's environment (`PGUSER`, `PGPASSWORD`,
//! `PGSSLMODE` ...) and `~/.pgpass`, as psql reads them. With no username, every driver logs in as the operating-system user (or
//! `PGUSER`). No message of ours repeats a property's value or the password; the database's own
//! errors are passed on (it never repeats a password).

use std::backtrace::Backtrace;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use diesel::ConnectionError;
use diesel::connection::CacheSize;
use diesel_async::pooled_connection::{
    AsyncDieselConnectionManager, ManagerConfig, PoolError, PoolableConnection, RecyclingMethod,
};
use diesel_async::{
    AsyncConnection, AsyncMariadbConnection, AsyncMysqlConnection, AsyncPgConnection, RunQueryDsl,
};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};

use crate::config::os_user;
use crate::persistence::any_connection::AnyConnection;
use crate::{DataSourceConfig, Dialect, Error};

/// One database's pool of `AnyConnection`s, and the connect errors it has seen. Clones share the
/// pool; `close` closes it for all of them.
#[derive(Clone)]
pub(crate) struct DieselPool {
    pool: Arc<RwLock<Option<Bb8Pool>>>,
    errors: ConnectErrors,
    /// `leakDetectionThreshold`, when on.
    leak_threshold: Option<Duration>,
}

type Bb8Pool = bb8::Pool<ConnectionManager>;

/// A connection lent by a pool; dropping it gives it back.
pub(crate) type PooledAnyConnection = bb8::PooledConnection<'static, ConnectionManager>;

/// How long after a connection was given back the pool lends it again without asking the
/// database `SELECT 1`: HikariCP's `aliveBypassWindowMs`, 500 ms. One that sat unused longer is
/// asked first, as the server may have closed it meanwhile.
const CHECK_AFTER_IDLE: Duration = Duration::from_millis(500);

/// A pooled connection, and when it was last given back (or opened).
pub(crate) struct TrackedConnection {
    connection: AnyConnection,
    returned_at: Instant,
    /// While lent with leak detection on: the watch that reports it if it is held too long.
    leak: Option<LeakWatch>,
}

/// Hikari's leak detection for one lent connection: a timer that, when the connection is still
/// out after the threshold, logs a warning with where it was taken; given back after that, an
/// INFO line says so. The backtrace is taken when the connection is lent, only while this is on.
struct LeakWatch {
    timer: tokio::task::JoinHandle<()>,
    reported: Arc<AtomicBool>,
    lent_at: Instant,
}

impl LeakWatch {
    fn start(threshold: Duration) -> LeakWatch {
        let reported = Arc::new(AtomicBool::new(false));
        let taken_at = Backtrace::force_capture();
        let flag = reported.clone();
        let timer = tokio::spawn(async move {
            tokio::time::sleep(threshold).await;
            flag.store(true, Ordering::SeqCst);
            tracing::warn!(
                "Connection leak detection triggered: a connection taken {threshold:?} ago \
                 (leakDetectionThreshold) has not been given back to the pool. It was taken \
                 here:\n{taken_at}"
            );
        });
        LeakWatch {
            timer,
            reported,
            lent_at: Instant::now(),
        }
    }

    /// The connection came back.
    fn stop(self) {
        self.timer.abort();
        if self.reported.load(Ordering::SeqCst) {
            tracing::info!(
                "A connection reported as leaked was given back to the pool after {:.1?} \
                 (unleaked)",
                self.lent_at.elapsed()
            );
        }
    }
}

impl Drop for LeakWatch {
    fn drop(&mut self) {
        self.timer.abort();
    }
}

impl Deref for TrackedConnection {
    type Target = AnyConnection;

    fn deref(&self) -> &AnyConnection {
        &self.connection
    }
}

impl DerefMut for TrackedConnection {
    fn deref_mut(&mut self) -> &mut AnyConnection {
        &mut self.connection
    }
}

/// bb8's manager: diesel-async's (which opens connections and asks `SELECT 1`), plus Java's
/// half-second rule and each driver's own check of a connection's health.
pub(crate) struct ConnectionManager {
    diesel: AsyncDieselConnectionManager<AnyConnection>,
}

impl bb8::ManageConnection for ConnectionManager {
    type Connection = TrackedConnection;
    type Error = PoolError;

    async fn connect(&self) -> Result<TrackedConnection, PoolError> {
        let connection = bb8::ManageConnection::connect(&self.diesel).await?;
        Ok(TrackedConnection {
            connection,
            returned_at: Instant::now(),
            leak: None,
        })
    }

    /// Before lending: a connection its driver knows is broken is thrown away (no round trip);
    /// one given back within the last half second is lent as it is; any other is asked
    /// `SELECT 1` first. A failed check makes bb8 throw the connection away and lend another.
    async fn is_valid(&self, conn: &mut TrackedConnection) -> Result<(), PoolError> {
        if is_broken(&mut conn.connection) {
            return Err(PoolError::QueryError(
                diesel::result::Error::BrokenTransactionManager,
            ));
        }
        if conn.returned_at.elapsed() < CHECK_AFTER_IDLE {
            return Ok(());
        }
        bb8::ManageConnection::is_valid(&self.diesel, &mut conn.connection).await
    }

    /// When a connection comes back (bb8 asks on every return): note the time, and keep it
    /// only if it isn't broken.
    fn has_broken(&self, conn: &mut TrackedConnection) -> bool {
        conn.returned_at = Instant::now();
        if let Some(watch) = conn.leak.take() {
            watch.stop();
        }
        std::thread::panicking() || is_broken(&mut conn.connection)
    }
}

/// Whether a connection must not be lent again, from checks that need no round trip: its
/// transaction state (a failed rollback, an `evict`), and its driver's own view: PostgreSQL's
/// client closed, or MySQL's / MariaDB's connection left mid-command (a query cut off halfway, a
/// connection the server closed). `AnyConnection`'s own check, as Diesel derives it, looks only at
/// the transaction state, so the driver's is asked here.
pub(crate) fn is_broken(connection: &mut AnyConnection) -> bool {
    PoolableConnection::is_broken(connection)
        || match connection {
            AnyConnection::Postgresql(c) => PoolableConnection::is_broken(c),
            AnyConnection::Mysql(c) => PoolableConnection::is_broken(c),
            AnyConnection::Mariadb(c) => PoolableConnection::is_broken(c),
            AnyConnection::Sqlite(c) => PoolableConnection::is_broken(c),
        }
}

impl DieselPool {
    fn handle(&self) -> Option<Bb8Pool> {
        self.pool.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A connection: an idle one, or a new one. A failed connect fails the call at once with
    /// the database's reason (a refused certificate, a wrong password); bb8 itself
    /// would only report a timeout, since it connects in the background and hands connect
    /// errors to its error sink, never to the caller.
    pub(crate) async fn get(&self) -> Result<PooledAnyConnection, Error> {
        let pool = self
            .handle()
            .ok_or_else(|| Error::Pool("the pool is closed".to_owned()))?;
        let mut failures = self.errors.0.count.subscribe();
        let mut connection = tokio::select! {
            connection = pool.get_owned() => connection.map_err(|error| match error {
                bb8::RunError::User(error) => Error::Pool(error.to_string()),
                bb8::RunError::TimedOut => Error::Pool(match self.errors.latest() {
                    Some(latest) => format!(
                        "timed out waiting for a connection from the pool (the last connect \
                         failed: {latest})"
                    ),
                    None => "timed out waiting for a connection from the pool".to_owned(),
                }),
            }),
            _ = failures.changed() => Err(Error::Pool(
                self.errors.latest().unwrap_or_else(|| "connecting failed".to_owned()),
            )),
        }?;
        if let Some(threshold) = self.leak_threshold {
            connection.leak = Some(LeakWatch::start(threshold));
        }
        Ok(connection)
    }

    /// How many connections are open, and how many of those are idle.
    pub(crate) fn state(&self) -> (u32, u32) {
        match self.handle() {
            Some(pool) => {
                let state = pool.state();
                (state.connections, state.idle_connections)
            }
            None => (0, 0),
        }
    }

    /// No connection is lent after this; the pool closes its connections once the last lent
    /// one comes back.
    pub(crate) fn close(&self) {
        self.pool.write().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// bb8's error sink: keeps the latest connect error (its message carries no login detail) and
/// wakes whoever is waiting for a connection. A connection that fails its check before being lent
/// is not one: bb8 drops it and lends another, so the caller never sees it.
#[derive(Clone, Debug)]
struct ConnectErrors(Arc<ConnectErrorsInner>);

#[derive(Debug)]
struct ConnectErrorsInner {
    latest: std::sync::Mutex<Option<String>>,
    count: tokio::sync::watch::Sender<u64>,
}

impl ConnectErrors {
    fn new() -> Self {
        ConnectErrors(Arc::new(ConnectErrorsInner {
            latest: std::sync::Mutex::new(None),
            count: tokio::sync::watch::Sender::new(0),
        }))
    }

    fn latest(&self) -> Option<String> {
        self.0
            .latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl bb8::ErrorSink<diesel_async::pooled_connection::PoolError> for ConnectErrors {
    fn sink(&self, error: diesel_async::pooled_connection::PoolError) {
        if let diesel_async::pooled_connection::PoolError::QueryError(_) = error {
            return;
        }
        *self.0.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(error.to_string());
        self.0.count.send_modify(|count| *count += 1);
    }

    fn boxed_clone(&self) -> Box<dyn bb8::ErrorSink<diesel_async::pooled_connection::PoolError>> {
        Box::new(self.clone())
    }
}

/// A connection of the drivers themselves, for the migrator: Flyway runs a file's statements as
/// they are written, and logs the notices and warnings the database sends, which Diesel's
/// connections keep to themselves. Opened by the same code from the same `DataSourceConfig` as
/// the app's connections, and set up as diesel-async sets up each of them.
pub(crate) enum DriverConnection {
    Postgres {
        client: tokio_postgres::Client,
        /// The notices the server sends (`RAISE NOTICE`, "already exists, skipping").
        notices: tokio::sync::mpsc::UnboundedReceiver<tokio_postgres::error::DbError>,
    },
    MySql(mysql_async::Conn),
    /// Diesel's SQLite connection, as the app's are opened (the migrator runs its statements
    /// through SQLite's own calls, on blocking threads).
    Sqlite(crate::persistence::sqlite::SqliteConnection),
}

/// What diesel-async runs on each new PostgreSQL connection (`set_config_options`): the app's
/// connections are in this state, so the migrator's are too.
const POSTGRES_SETUP: [&str; 2] = ["SET TIME ZONE 'UTC'", "SET CLIENT_ENCODING TO 'UTF8'"];

/// What diesel-async runs on each new MySQL / MariaDB connection (`CONNECTION_SETUP_QUERIES`),
/// before the session settings ours add.
const MYSQL_SETUP: [&str; 4] = [
    "SET time_zone = '+00:00';",
    "SET character_set_client = 'utf8mb4'",
    "SET character_set_connection = 'utf8mb4'",
    "SET character_set_results = 'utf8mb4'",
];

/// One `DriverConnection` for `config`. A connect that fails is `Error::Pool`, with no login
/// detail in its message.
pub(crate) async fn driver_connection(
    config: &DataSourceConfig,
) -> Result<DriverConnection, Error> {
    let setup = Setup::from_config(config)?;
    config.warn_without_username();
    let connect = setup.connect_driver();
    let connected = match setup.connect_timeout {
        None => connect.await,
        Some(limit) => tokio::time::timeout(limit, connect)
            .await
            .unwrap_or_else(|_| {
                Err(format!(
                    "connecting timed out after {}s (connect_timeout)",
                    limit.as_secs()
                ))
            }),
    };
    connected.map_err(Error::Pool)
}

/// Runs a tokio-postgres connection, handing its notices over; it ends when the client is
/// dropped or the connection fails (the client then sees the failure).
fn drive_postgres<S, T>(
    mut connection: tokio_postgres::Connection<S, T>,
) -> tokio::sync::mpsc::UnboundedReceiver<tokio_postgres::error::DbError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (sender, notices) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            match std::future::poll_fn(|cx| connection.poll_message(cx)).await {
                Some(Ok(tokio_postgres::AsyncMessage::Notice(notice))) => {
                    let _ = sender.send(notice);
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break,
            }
        }
    });
    notices
}

/// The pool for `config`. Opens no connection yet; the first use does (as Java's Hikari with
/// `initializationFailTimeout = -1`).
pub(crate) fn diesel_pool(config: &DataSourceConfig) -> Result<DieselPool, Error> {
    let setup = Arc::new(Setup::from_config(config)?);
    config.warn_without_username();
    let mut manager_config = ManagerConfig::default();
    // What "check" means when a connection that sat unused is lent (see `ConnectionManager`):
    // `SELECT 1`, so one the server closed meanwhile is replaced, not lent.
    manager_config.recycling_method = RecyclingMethod::Verified;
    manager_config.custom_setup = Box::new(move |_url| {
        let setup = setup.clone();
        Box::pin(async move { setup.connect().await })
    });
    // The manager keeps a URL for its own use only; ours is never handed to it.
    let manager = ConnectionManager {
        diesel: AsyncDieselConnectionManager::<AnyConnection>::new_with_config(
            "set-up-by-ekbatan",
            manager_config,
        ),
    };
    let errors = ConnectErrors::new();
    // A failed connect is reported (see `get`), not retried until the timeout.
    let mut builder = bb8::Pool::builder()
        .retry_connection(false)
        .error_sink(Box::new(errors.clone()))
        .max_size(config.maximum_pool_size)
        .min_idle(config.minimum_idle);
    // Unset keeps bb8's 10 minutes (`idle_timeout(None)` would keep idle connections forever).
    if let Some(idle) = config.idle_timeout {
        builder = builder.idle_timeout(Some(idle));
    }
    if let Some(wait) = config.connection_timeout {
        builder = builder.connection_timeout(wait);
    }
    // bb8 starts its housekeeping task on a runtime; blocking code has none of its own.
    let pool = crate::blocking::in_some_runtime(|| builder.build_unchecked(manager));
    Ok(DieselPool {
        pool: Arc::new(RwLock::new(Some(pool))),
        errors,
        leak_threshold: config.leak_detection_threshold.filter(|t| !t.is_zero()),
    })
}

/// How to open one connection, worked out once from the config.
struct Setup {
    target: Target,
    cache: Option<CacheSize>,
    /// `connect_timeout`: the most one connect (TCP, TLS, login) may take.
    connect_timeout: Option<Duration>,
}

// Made once per pool and never moved around, so the size gap between the variants costs nothing.
#[allow(clippy::large_enum_variant)]
enum Target {
    Postgres {
        config: tokio_postgres::Config,
        /// `None`: no TLS (`sslmode=disable`).
        tls: Option<ClientConfig>,
    },
    MySql {
        options: mysql_async::Opts,
        /// For `PREFERRED`: the same options without TLS, for a server that has none.
        plain: Option<mysql_async::Opts>,
        mariadb: bool,
        /// The session settings, run after diesel-async's own (which set `time_zone` to UTC and
        /// the character sets to `utf8mb4`), so a configured `timezone`, `charset` or
        /// `collation` is what the session ends with.
        session: String,
        /// `init_command`, run last.
        init: Option<String>,
    },
    Sqlite {
        /// The file.
        path: String,
        settings: crate::persistence::sqlite::SqliteSettings,
    },
}

impl Setup {
    fn from_config(config: &DataSourceConfig) -> Result<Self, Error> {
        config.validate()?;
        let mut cache = None;
        for (name, value) in &config.data_source_properties {
            if name == "statement-cache-capacity" {
                cache = Some(match parse::<usize>(name, value)? {
                    0 => CacheSize::Disabled,
                    _ => CacheSize::Unbounded,
                });
            }
        }
        let target = match config.dialect {
            Dialect::Postgres => postgres(config)?,
            Dialect::MySql | Dialect::MariaDb => mysql(config)?,
            Dialect::Sqlite => Target::Sqlite {
                path: config
                    .sqlite_path()
                    .expect("validate checked the URL")
                    .to_owned(),
                settings: config.sqlite_settings()?,
            },
        };
        Ok(Setup {
            target,
            cache,
            connect_timeout: config.connect_timeout()?,
        })
    }

    async fn connect(&self) -> Result<AnyConnection, ConnectionError> {
        match self.connect_timeout {
            None => self.connect_now().await,
            Some(limit) => tokio::time::timeout(limit, self.connect_now())
                .await
                .unwrap_or_else(|_| {
                    Err(ConnectionError::BadConnection(format!(
                        "connecting timed out after {}s (connect_timeout)",
                        limit.as_secs()
                    )))
                }),
        }
    }

    /// A `DriverConnection`: the steps of `connect_now`, without Diesel's wrapper and with
    /// diesel-async's own set-up run here.
    async fn connect_driver(&self) -> Result<DriverConnection, String> {
        let chain = |error: &dyn std::error::Error| {
            let mut message = error.to_string();
            let mut source = error.source();
            while let Some(cause) = source {
                let text = cause.to_string();
                if !message.contains(&text) {
                    message.push_str(": ");
                    message.push_str(&text);
                }
                source = cause.source();
            }
            message
        };
        match &self.target {
            Target::Postgres { config, tls } => {
                let (client, notices) = match tls {
                    None => {
                        let (client, connection) = config
                            .connect(tokio_postgres::NoTls)
                            .await
                            .map_err(|e| chain(&e))?;
                        (client, drive_postgres(connection))
                    }
                    Some(tls) => {
                        let connector = tokio_postgres_rustls::MakeRustlsConnect::new(tls.clone());
                        let (client, connection) =
                            config.connect(connector).await.map_err(|e| chain(&e))?;
                        (client, drive_postgres(connection))
                    }
                };
                for statement in POSTGRES_SETUP {
                    client
                        .batch_execute(statement)
                        .await
                        .map_err(|e| chain(&e))?;
                }
                Ok(DriverConnection::Postgres { client, notices })
            }
            Target::MySql {
                options,
                plain,
                session,
                init,
                ..
            } => {
                use mysql_async::prelude::Queryable;
                let mut conn = match mysql_async::Conn::new(options.clone()).await {
                    Err(mysql_async::Error::Driver(
                        mysql_async::DriverError::NoClientSslFlagFromServer,
                    )) if plain.is_some() => {
                        let plain = plain.clone().expect("checked above");
                        mysql_async::Conn::new(plain).await.map_err(|e| chain(&e))?
                    }
                    other => other.map_err(|e| chain(&e))?,
                };
                for statement in MYSQL_SETUP.iter().copied().chain([session.as_str()]) {
                    conn.query_drop(statement).await.map_err(|e| chain(&e))?;
                }
                if let Some(init) = init {
                    conn.query_drop(init.as_str())
                        .await
                        .map_err(|e| chain(&e))?;
                }
                Ok(DriverConnection::MySql(conn))
            }
            Target::Sqlite { path, settings } => {
                let (path, settings) = (path.clone(), settings.clone());
                let connection = tokio::task::spawn_blocking(move || {
                    crate::persistence::sqlite::open(&path, &settings)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| chain(&e))?;
                Ok(DriverConnection::Sqlite(connection))
            }
        }
    }

    async fn connect_now(&self) -> Result<AnyConnection, ConnectionError> {
        // The whole chain: tokio-postgres says only \"error performing TLS handshake\" and keeps
        // the reason (\"invalid peer certificate: UnknownIssuer\") as its source. None of these
        // messages carry a login detail.
        let bad = |error: &dyn std::error::Error| {
            let mut message = error.to_string();
            let mut source = error.source();
            while let Some(cause) = source {
                let text = cause.to_string();
                if !message.contains(&text) {
                    message.push_str(": ");
                    message.push_str(&text);
                }
                source = cause.source();
            }
            ConnectionError::BadConnection(message)
        };
        let mut connection = match &self.target {
            Target::Postgres { config, tls } => {
                let connection = match tls {
                    None => {
                        let (client, connection) = config
                            .connect(tokio_postgres::NoTls)
                            .await
                            .map_err(|e| bad(&e))?;
                        AsyncPgConnection::try_from_client_and_connection(client, connection)
                            .await?
                    }
                    Some(tls) => {
                        let connector = tokio_postgres_rustls::MakeRustlsConnect::new(tls.clone());
                        let (client, connection) =
                            config.connect(connector).await.map_err(|e| bad(&e))?;
                        AsyncPgConnection::try_from_client_and_connection(client, connection)
                            .await?
                    }
                };
                AnyConnection::Postgresql(connection)
            }
            Target::MySql {
                options,
                plain,
                mariadb,
                session,
                init,
            } => {
                let conn = match mysql_async::Conn::new(options.clone()).await {
                    Err(mysql_async::Error::Driver(
                        mysql_async::DriverError::NoClientSslFlagFromServer,
                    )) if plain.is_some() => {
                        let plain = plain.clone().expect("checked above");
                        mysql_async::Conn::new(plain).await.map_err(|e| bad(&e))?
                    }
                    other => other.map_err(|e| bad(&e))?,
                };
                let mut connection = if *mariadb {
                    AnyConnection::Mariadb(AsyncMariadbConnection::try_from(conn).await?)
                } else {
                    AnyConnection::Mysql(AsyncMysqlConnection::try_from(conn).await?)
                };
                diesel::sql_query(session.clone())
                    .execute(&mut connection)
                    .await
                    .map_err(ConnectionError::CouldntSetupConfiguration)?;
                if let Some(init) = init {
                    diesel::sql_query(init.clone())
                        .execute(&mut connection)
                        .await
                        .map_err(ConnectionError::CouldntSetupConfiguration)?;
                }
                connection
            }
            Target::Sqlite { path, settings } => {
                let (path, settings) = (path.clone(), settings.clone());
                let connection = tokio::task::spawn_blocking(move || {
                    crate::persistence::sqlite::open(&path, &settings)
                })
                .await
                .map_err(|e| ConnectionError::BadConnection(e.to_string()))??;
                AnyConnection::Sqlite(
                    diesel_async::sync_connection_wrapper::SyncConnectionWrapper::with_runtime(
                        connection,
                        crate::persistence::sqlite::BlockingThreads,
                    ),
                )
            }
        };
        if let Some(cache) = self.cache {
            connection.set_prepared_statement_cache_size(cache);
        }
        Ok(connection)
    }
}

/// The properties Ekbatan hands to the driver: every one it does not read itself, in the order
/// written (`validate` has asked the driver about each).
fn passed<'a>(config: &'a DataSourceConfig, own: &[&str]) -> Vec<(&'a str, &'a str)> {
    config
        .data_source_properties
        .iter()
        .filter(|(name, _)| !own.contains(&name.as_str()))
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// `url` with `settings` added after its own query, each `%XX`-escaped, so a property wins over
/// the URL's setting of the same name (the driver reads the later one).
fn with_query(url: &str, settings: &[(&str, &str)]) -> String {
    let (url, fragment) = url
        .split_once('#')
        .map_or((url, None), |(u, f)| (u, Some(f)));
    let mut out = url.to_owned();
    for (name, value) in settings {
        let separator = match out.split_once('?') {
            None => Some('?'),
            Some((_, query)) if query.is_empty() || query.ends_with('&') => None,
            Some(_) => Some('&'),
        };
        out.extend(separator);
        out.push_str(&crate::config::url_encoded(name));
        out.push('=');
        out.push_str(&crate::config::url_encoded(value));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// `url` without the settings of its query named in `names`, and those settings, decoded, in the
/// order written.
fn take_from_query(url: &str, names: &[&str]) -> (String, Vec<(String, String)>) {
    let (rest, fragment) = url
        .split_once('#')
        .map_or((url, None), |(u, f)| (u, Some(f)));
    let Some((base, query)) = rest.split_once('?') else {
        return (url.to_owned(), Vec::new());
    };
    let (mut kept, mut taken) = (Vec::new(), Vec::new());
    for piece in query.split('&').filter(|piece| !piece.is_empty()) {
        let (name, value) = piece.split_once('=').unwrap_or((piece, ""));
        let name = crate::config::decoded(name);
        if names.contains(&name.as_str()) {
            taken.push((name, crate::config::decoded(value)));
        } else {
            kept.push(piece);
        }
    }
    let mut out = base.to_owned();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    (out, taken)
}

fn postgres(config: &DataSourceConfig) -> Result<Target, Error> {
    let is_url = config.url.starts_with("postgres://") || config.url.starts_with("postgresql://");
    // Ekbatan's TLS settings in the URL's query: libpq reads them there, so Ekbatan does (a
    // property wins). tokio-postgres reads three of `sslmode`'s six values and none of the
    // files, so it is given the URL without them.
    let (url, url_tls) = if is_url {
        take_from_query(
            &config.url,
            &["sslmode", "sslrootcert", "sslcert", "sslkey"],
        )
    } else {
        (config.url.clone(), Vec::new())
    };
    let from_url = |name: &str| {
        url_tls
            .iter()
            .rfind(|(n, _)| n == name)
            .map(|(_, value)| value.clone())
    };
    // tokio-postgres reads the driver's settings as it reads the URL's: added to the URL, or to
    // a `key=value` connection string as libpq writes one.
    let passed = passed(config, crate::config::POSTGRES_PROPERTIES);
    let url = if is_url {
        with_query(&url, &passed)
    } else {
        let mut conninfo = config.url.clone();
        for (name, value) in &passed {
            let value = value.replace('\\', "\\\\").replace('\'', "\\'");
            conninfo.push_str(&format!(" {name}='{value}'"));
        }
        conninfo
    };
    let mut pg: tokio_postgres::Config = url.parse().map_err(|_| {
        Error::Config("jdbcUrl is not a PostgreSQL URL tokio-postgres can read".to_owned())
    })?;
    // What neither the config nor the URL says comes from libpq's environment, as psql fills it
    // in.
    let env = |name: &str| std::env::var(name).ok();
    if pg.get_hosts().is_empty() {
        pg.host(env("PGHOST").as_deref().unwrap_or("localhost"));
    }
    if pg.get_ports().is_empty() {
        pg.port(env("PGPORT").and_then(|p| p.parse().ok()).unwrap_or(5432));
    }
    if pg.get_hostaddrs().is_empty()
        && let Some(address) = env("PGHOSTADDR").and_then(|a| a.parse().ok())
    {
        pg.hostaddr(address);
    }
    if pg.get_dbname().is_none()
        && let Some(database) = env("PGDATABASE")
    {
        pg.dbname(database);
    }
    match &config.username {
        Some(username) => {
            pg.user(username);
        }
        None => {
            if pg.get_user().is_none()
                && let Some(username) = env("PGUSER")
            {
                pg.user(username);
            }
        }
    }
    match &config.password {
        Some(password) => {
            pg.password(password);
        }
        None => {
            if pg.get_password().is_none()
                && let Some(password) = env("PGPASSWORD").or_else(|| pgpass(&pg))
            {
                pg.password(password);
            }
        }
    }
    use tokio_postgres::config::SslMode;
    // `sslmode`: a property, else the URL's (as with libpq and Java's driver), else
    // PGSSLMODE, else `prefer`. The files likewise: a property, else the URL's, else libpq's
    // variable.
    let mut mode = from_url("sslmode")
        .or_else(|| {
            env("PGSSLMODE").filter(|m| {
                crate::config::POSTGRES_SSL_MODES.contains(&m.to_ascii_lowercase().as_str())
            })
        })
        .unwrap_or_else(|| "prefer".to_owned())
        .to_ascii_lowercase();
    let mut root = from_url("sslrootcert")
        .or_else(|| env("PGSSLROOTCERT"))
        .map(PathBuf::from);
    let mut cert = from_url("sslcert")
        .or_else(|| env("PGSSLCERT"))
        .map(PathBuf::from);
    let mut key = from_url("sslkey")
        .or_else(|| env("PGSSLKEY"))
        .map(PathBuf::from);
    let mut application_name = None;
    let mut startup = None;
    for (name, value) in &config.data_source_properties {
        match name.as_str() {
            "sslmode" => mode = value.to_ascii_lowercase(),
            "sslrootcert" => root = Some(PathBuf::from(value)),
            "sslcert" => cert = Some(PathBuf::from(value)),
            "sslkey" => key = Some(PathBuf::from(value)),
            "application_name" => application_name = Some(value.clone()),
            "options" => startup = Some(value.clone()),
            _ => {}
        }
    }
    if let Some(name) = application_name.or_else(|| {
        pg.get_application_name()
            .is_none()
            .then(|| env("PGAPPNAME"))
            .flatten()
    }) {
        pg.application_name(name);
    }
    // All sent, as the releases before sent them: PGOPTIONS, then the URL's, then the property's
    // (a later `-c` wins).
    let startup: Vec<String> = [
        env("PGOPTIONS"),
        pg.get_options().map(str::to_owned),
        startup,
    ]
    .into_iter()
    .flatten()
    .collect();
    if !startup.is_empty() {
        pg.options(startup.join(" "));
    }
    let client_auth = client_identity(cert, key)?;
    let tls = match mode.as_str() {
        "disable" => {
            pg.ssl_mode(SslMode::Disable);
            None
        }
        "allow" | "prefer" => {
            pg.ssl_mode(SslMode::Prefer);
            Some(tls_config(Verify::Nothing, None, client_auth)?)
        }
        "require" => {
            pg.ssl_mode(SslMode::Require);
            match root {
                Some(root) => Some(tls_config(Verify::Chain, Some(root), client_auth)?),
                None => Some(tls_config(Verify::Nothing, None, client_auth)?),
            }
        }
        "verify-ca" => {
            pg.ssl_mode(SslMode::Require);
            Some(tls_config(Verify::Chain, root, client_auth)?)
        }
        "verify-full" => {
            pg.ssl_mode(SslMode::Require);
            Some(tls_config(Verify::ChainAndName, root, client_auth)?)
        }
        _ => {
            return Err(Error::Config(
                "dataSourceProperties 'sslmode' must be disable, allow, prefer, require, \
                 verify-ca or verify-full"
                    .to_owned(),
            ));
        }
    };
    // ALPN "postgresql", as libpq 17 sends it: a PostgreSQL 17 server takes TLS straight away
    // (`sslnegotiation=direct`) only from a client that names the protocol, and ignores the name
    // otherwise.
    let tls = tls.map(|mut tls| {
        tls.alpn_protocols = vec![b"postgresql".to_vec()];
        tls
    });
    Ok(Target::Postgres { config: pg, tls })
}

fn mysql(config: &DataSourceConfig) -> Result<Target, Error> {
    // mysql_async reads the driver's settings as URL parameters, added to the URL.
    let passed = passed(config, crate::config::MYSQL_PROPERTIES);
    let base = mysql_async::Opts::from_url(&with_query(&config.url, &passed))
        .map_err(|_| Error::Config("jdbcUrl is not a MySQL URL mysql_async can read".to_owned()))?;
    // `stmt_cache_size(0)`: mysql_async's own statement cache off, as diesel-async's own
    // connections have it. Diesel keeps the statements it prepares in its own cache; mysql_async's,
    // full at 32, closed the oldest on the server while Diesel still held it, and running it
    // again failed ("Unknown prepared statement handler").
    let mut builder = mysql_async::OptsBuilder::from_opts(base)
        .user(Some(config.username.clone().unwrap_or_else(os_user)))
        .pass(config.password.clone())
        .stmt_cache_size(0);
    // `client_found_rows`: an UPDATE reports the rows it matched, not only those it changed, as
    // PostgreSQL does, as Java's MySQL and MariaDB drivers do by default, and as diesel-async's
    // own connections do. The scheduler's heartbeat relies on it (it can write the time already
    // there), and every count then means the same on all three databases. A
    // `client_found_rows` the config gives wins, as Python's `client_flag` does.
    let found_rows_given = passed.iter().any(|(name, _)| *name == "client_found_rows")
        || url_setting(&config.url, "client_found_rows").is_some();
    if !found_rows_given {
        builder = builder.client_found_rows(true);
    }
    let (mut mode, mut ca, mut cert, mut key) = ("preferred".to_owned(), None, None, None);
    let (mut charset, mut collation) = (None, None);
    let mut timezone = "+00:00".to_owned();
    let mut init = None;
    for (name, value) in &config.data_source_properties {
        match name.as_str() {
            "init_command" => init = Some(value.clone()),
            "sslmode" => mode = value.to_ascii_lowercase(),
            "sslca" => ca = Some(PathBuf::from(value)),
            "sslcert" => cert = Some(PathBuf::from(value)),
            "sslkey" => key = Some(PathBuf::from(value)),
            "charset" => charset = Some(identifier(name, value)?),
            "collation" => collation = Some(identifier(name, value)?),
            "socket" => builder = builder.socket(Some(value.clone())).prefer_socket(true),
            "timezone" => {
                if value.contains(['\'', '\\']) {
                    return Err(Error::Config(
                        "dataSourceProperties 'timezone' can't contain quotes or backslashes"
                            .to_owned(),
                    ));
                }
                timezone = value.clone();
            }
            _ => {}
        }
    }
    // What every MySQL / MariaDB session has had since the first release, whose migrations ran
    // on sqlx, which set it, so queries and migrations written for it keep their meaning:
    // `PIPES_AS_CONCAT` and `NO_ENGINE_SUBSTITUTION` added to `sql_mode`, the session in UTC
    // unless `timezone` says otherwise (a `TIMESTAMP` converts through it), and `utf8mb4`.
    let names = match collation {
        Some(collation) => format!(
            "NAMES {} COLLATE {collation}",
            charset.unwrap_or_else(|| "utf8mb4".to_owned())
        ),
        None => format!("NAMES {}", charset.unwrap_or_else(|| "utf8mb4".to_owned())),
    };
    let session = format!(
        "SET sql_mode=(SELECT CONCAT(@@sql_mode, ',PIPES_AS_CONCAT,NO_ENGINE_SUBSTITUTION')), \
         time_zone='{timezone}', {names}"
    );
    let identity = match (cert, key) {
        (Some(cert), Some(key)) => Some(mysql_async::ClientIdentity::new(cert.into(), key.into())),
        (None, None) => None,
        _ => {
            return Err(Error::Config(
                "dataSourceProperties 'sslcert' and 'sslkey' go together".to_owned(),
            ));
        }
    };
    let ssl = |verify: Verify| {
        let mut ssl = mysql_async::SslOpts::default().with_client_identity(identity.clone());
        if let Some(ca) = &ca {
            ssl = ssl.with_root_certs(vec![ca.clone().into()]);
        }
        match verify {
            Verify::Nothing => ssl.with_danger_accept_invalid_certs(true),
            Verify::Chain => ssl.with_danger_skip_domain_validation(true),
            Verify::ChainAndName => ssl,
        }
    };
    let (options, plain) = match mode.as_str() {
        "disabled" => (builder, None),
        "preferred" => (
            builder.clone().ssl_opts(Some(ssl(Verify::Nothing))),
            Some(builder),
        ),
        "required" => (builder.ssl_opts(Some(ssl(Verify::Nothing))), None),
        "verify_ca" => (builder.ssl_opts(Some(ssl(Verify::Chain))), None),
        "verify_identity" => (builder.ssl_opts(Some(ssl(Verify::ChainAndName))), None),
        _ => {
            return Err(Error::Config(
                "dataSourceProperties 'sslmode' must be DISABLED, PREFERRED, REQUIRED, VERIFY_CA \
                 or VERIFY_IDENTITY"
                    .to_owned(),
            ));
        }
    };
    Ok(Target::MySql {
        options: options.into(),
        plain: plain.map(Into::into),
        mariadb: config.dialect == Dialect::MariaDb,
        session,
        init,
    })
}

/// A setting written in the URL's query: what tokio-postgres reads there too.
fn url_setting(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split_once('#').map_or(query, |(query, _)| query);
    query
        .split('&')
        .filter_map(|piece| piece.split_once('='))
        .rfind(|(n, _)| *n == name)
        .map(|(_, value)| value.to_owned())
}

/// The password `.pgpass` holds for this connection, found as libpq finds it for psql: in
/// `PGPASSFILE`, else `~/.pgpass`, the first line whose host, port,
/// database and user match, `*` matching anything.
fn pgpass(pg: &tokio_postgres::Config) -> Option<String> {
    use tokio_postgres::config::Host;
    let host = match pg.get_hosts().first()? {
        Host::Tcp(host) => host.clone(),
        Host::Unix(path) => path.to_string_lossy().into_owned(),
    };
    let port = pg.get_ports().first().copied().unwrap_or(5432).to_string();
    let user = pg.get_user().map_or_else(os_user, str::to_owned);
    let database = pg.get_dbname().unwrap_or("");
    [
        std::env::var_os("PGPASSFILE").map(PathBuf::from),
        std::env::home_dir().map(|home| home.join(".pgpass")),
    ]
    .into_iter()
    .flatten()
    .find_map(|file| pgpass_in(&file, [&host, &port, database, &user]))
}

fn pgpass_in(file: &Path, wanted: [&str; 4]) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    // As libpq: a file others can read is ignored.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file).ok()?.permissions().mode();
        if mode & 0o77 != 0 {
            tracing::warn!(
                "Ignoring {}: others can read it (permissions {mode:o}; 600 is needed)",
                file.display()
            );
            return None;
        }
    }
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim_end().is_empty())
        .filter_map(pgpass_line)
        .find(|[host, port, database, user, _]| {
            [host, port, database, user]
                .iter()
                .zip(wanted)
                .all(|(field, value)| *field == "*" || *field == value)
        })
        .map(|[.., password]| password)
}

/// `host:port:database:user:password`, with `\:` and `\\` escapes; `None` for a line without
/// the five fields.
fn pgpass_line(line: &str) -> Option<[String; 5]> {
    let mut fields = Vec::with_capacity(5);
    let mut field = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => field.extend(chars.next()),
            ':' if fields.len() < 4 => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields.try_into().ok()
}

/// A charset or collation name: letters, digits and underscores only, so it can go in `SET NAMES`.
fn identifier(name: &str, value: &str) -> Result<String, Error> {
    if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(value.to_owned())
    } else {
        Err(Error::Config(format!(
            "dataSourceProperties '{name}' must be letters, digits and underscores"
        )))
    }
}

fn parse<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, Error> {
    value.parse().map_err(|_| {
        Error::Config(format!(
            "dataSourceProperties '{name}' has a value that can't be read"
        ))
    })
}

#[derive(Clone, Copy)]
enum Verify {
    /// Encrypt, check nothing.
    Nothing,
    /// Check the certificate chain, not the host name.
    Chain,
    /// Check the chain and the host name.
    ChainAndName,
}

type ClientAuth = Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>;

fn client_identity(cert: Option<PathBuf>, key: Option<PathBuf>) -> Result<ClientAuth, Error> {
    match (cert, key) {
        (None, None) => Ok(None),
        (Some(cert), Some(key)) => {
            let certs = CertificateDer::pem_file_iter(&cert)
                .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
                .map_err(|_| {
                    Error::Config("dataSourceProperties 'sslcert' can't be read as PEM".to_owned())
                })?;
            let key = PrivateKeyDer::from_pem_file(&key).map_err(|_| {
                Error::Config("dataSourceProperties 'sslkey' can't be read as PEM".to_owned())
            })?;
            Ok(Some((certs, key)))
        }
        _ => Err(Error::Config(
            "dataSourceProperties 'sslcert' and 'sslkey' go together".to_owned(),
        )),
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn tls_config(
    verify: Verify,
    root: Option<PathBuf>,
    client_auth: ClientAuth,
) -> Result<ClientConfig, Error> {
    let provider = provider();
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Config(format!("TLS setup failed: {e}")))?;
    let builder = match verify {
        Verify::Nothing => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerification(provider))),
        Verify::Chain | Verify::ChainAndName => {
            let mut roots = RootCertStore::empty();
            match root {
                Some(root) => {
                    let certs = CertificateDer::pem_file_iter(&root)
                        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
                        .map_err(|_| {
                            Error::Config(
                                "dataSourceProperties 'sslrootcert' can't be read as PEM"
                                    .to_owned(),
                            )
                        })?;
                    for cert in certs {
                        roots.add(cert).map_err(|e| {
                            Error::Config(format!("TLS root certificate refused: {e}"))
                        })?;
                    }
                }
                None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
            }
            let chain = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|e| Error::Config(format!("TLS setup failed: {e}")))?;
            match verify {
                Verify::ChainAndName => builder.with_webpki_verifier(chain),
                _ => builder
                    .dangerous()
                    .with_custom_certificate_verifier(Arc::new(ChainOnly(chain))),
            }
        }
    };
    match client_auth {
        None => Ok(builder.with_no_client_auth()),
        Some((certs, key)) => builder
            .with_client_auth_cert(certs, key)
            .map_err(|e| Error::Config(format!("TLS client certificate refused: {e}"))),
    }
}

/// `prefer` / `require` / `PREFERRED` / `REQUIRED`: encrypt, check nothing.
#[derive(Debug)]
struct NoVerification(Arc<CryptoProvider>);

impl ServerCertVerifier for NoVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// `verify-ca` / `VERIFY_CA`: the chain must check out; the host name may differ.
#[derive(Debug)]
struct ChainOnly(Arc<WebPkiServerVerifier>);

impl ServerCertVerifier for ChainOnly {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self
            .0
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
        {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The driver's settings go after the URL's own (the later wins in both drivers), each
    /// escaped, before any `#`.
    #[test]
    fn settings_are_added_after_the_urls_own() {
        let settings = [("compression", "true"), ("init", "a b&c")];
        for (url, expected) in [
            (
                "mysql://db/app",
                "mysql://db/app?compression=true&init=a%20b%26c",
            ),
            (
                "mysql://db/app?tcp_nodelay=false",
                "mysql://db/app?tcp_nodelay=false&compression=true&init=a%20b%26c",
            ),
            (
                "mysql://db/app?",
                "mysql://db/app?compression=true&init=a%20b%26c",
            ),
            (
                "mysql://db/app?x=1&",
                "mysql://db/app?x=1&compression=true&init=a%20b%26c",
            ),
            (
                "postgres://db/app#part",
                "postgres://db/app?compression=true&init=a%20b%26c#part",
            ),
        ] {
            assert_eq!(with_query(url, &settings), expected);
        }
        assert_eq!(with_query("mysql://db/app", &[]), "mysql://db/app");
    }

    /// What the PostgreSQL driver is given: a URL's settings or a connection string's, with the
    /// property after the URL's own.
    #[test]
    fn postgres_reads_the_drivers_settings_from_the_url_and_from_a_connection_string() {
        use tokio_postgres::config::TargetSessionAttrs;
        for url in [
            "postgres://db:5432/app?target_session_attrs=read-only",
            "host=db port=5432 dbname=app target_session_attrs=read-only",
        ] {
            let mut config = DataSourceConfig::new(Dialect::Postgres, url, 1);
            config.data_source_properties = vec![
                ("target_session_attrs".to_owned(), "read-write".to_owned()),
                ("keepalives_idle".to_owned(), "45".to_owned()),
                ("sslmode".to_owned(), "disable".to_owned()),
            ];
            let Target::Postgres { config: pg, tls } = postgres(&config).unwrap() else {
                panic!("a PostgreSQL target");
            };
            assert_eq!(pg.get_target_session_attrs(), TargetSessionAttrs::ReadWrite);
            assert_eq!(pg.get_keepalives_idle(), Duration::from_secs(45));
            assert_eq!(pg.get_dbname(), Some("app"));
            assert!(tls.is_none());
        }
    }

    /// A URL's TLS settings count, as libpq reads them there: each of Ekbatan's six `sslmode`s
    /// and the files, a property winning. tokio-postgres reads three of the modes and no file:
    /// a URL saying `sslmode=verify-full` was "not a PostgreSQL URL tokio-postgres can read".
    #[test]
    fn a_urls_tls_settings_count_for_every_mode() {
        for mode in crate::config::POSTGRES_SSL_MODES {
            let config = DataSourceConfig::new(
                Dialect::Postgres,
                format!("postgres://db/app?sslmode={mode}&application_name=x"),
                1,
            );
            let Target::Postgres { config: pg, tls } = postgres(&config).unwrap() else {
                panic!("a PostgreSQL target");
            };
            assert_eq!(tls.is_none(), *mode == "disable", "{mode}");
            assert_eq!(pg.get_application_name(), Some("x"));
        }
        // A file the URL names is read: one that isn't there is refused by name.
        let config = DataSourceConfig::new(
            Dialect::Postgres,
            "postgres://db/app?sslmode=verify-ca&sslrootcert=%2Fno%2Fsuch%2Fca.pem",
            1,
        );
        let refused = postgres(&config).err().expect("refused").to_string();
        assert!(
            refused.contains("'sslrootcert' can't be read as PEM"),
            "{refused}"
        );
        // A property wins over the URL's.
        let mut config = DataSourceConfig::new(
            Dialect::Postgres,
            "postgres://db/app?sslmode=verify-full",
            1,
        );
        config.data_source_properties = vec![("sslmode".to_owned(), "disable".to_owned())];
        let Target::Postgres { tls, .. } = postgres(&config).unwrap() else {
            panic!("a PostgreSQL target");
        };
        assert!(tls.is_none());
    }
}
