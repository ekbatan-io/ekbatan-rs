//! Opening Diesel connections and pooling them, and the migrator's connections: one code, from the
//! same `DataSourceConfig` (and `data_source_properties`), TLS included.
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
//!   the host name. Or, instead of `sslmode`, mysql_async's own `require_ssl`, `verify_ca` and
//!   `verify_identity`, read as mysql_async reads them.
//!
//! TLS is rustls with the `ring` backend; roots are `webpki-roots` unless `sslrootcert` /
//! `sslca` names a file.
//!
//! What a PostgreSQL config leaves out comes from libpq's environment (`PGUSER`, `PGPASSWORD`,
//! `PGSSLMODE` ...) and `~/.pgpass`, as psql reads them. With no username, every driver logs in as the operating-system user (or
//! `PGUSER`). No message of ours repeats a property's value or the password; the database's own
//! errors are passed on (it never repeats a password).
//!
//! A PostgreSQL config may name several hosts (in the URL, a `key=value` string or the `host`
//! setting): each is tried in turn, as libpq tries them, until one connects - with its own port
//! and address, its own name for the certificate check and its own `.pgpass` line. A host name's
//! addresses are tried in turn too, and `connect_timeout` bounds each address's try. As with
//! libpq, the walk passes over a server it can't reach (refused, no answer, no address found);
//! one that is starting up, or is not the kind `target_session_attrs` asks for, sends it to the
//! next host; a server reached where the connection then fails for any other reason (a wrong
//! password, no such database, too many clients, no TLS where TLS is required, a certificate
//! that fails the check) ends it there, the hosts after it untried (`each_host`).
//!
//! A MySQL or MariaDB URL may name several hosts too. mysql_async reads one host from a URL, so
//! Ekbatan splits the list and gives it one host, and one address of a host name, at a time, the
//! name kept for the certificate check; `connect_timeout` bounds each try. The walk goes where
//! Java's drivers go when they fail over (`next_after_mysql`): on past a server it can't reach,
//! one that failed before it answered the login, and one that says "not now" (too many
//! connections, shutting down, offline); any other answer, or the session's set-up failing, ends
//! it. A pool that writes passes over a server that only reads (`only_reads`), unless
//! `target_session_attrs` says otherwise.

use std::backtrace::Backtrace;
use std::net::IpAddr;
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
    /// `leak_detection_threshold`, when on.
    leak_threshold: Option<Duration>,
    /// `pool_timeout`: how long a caller waits for a connection, named when the wait runs out.
    wait: Duration,
}

type Bb8Pool = bb8::Pool<ConnectionManager>;

/// A connection lent by a pool; dropping it gives it back.
pub(crate) type PooledAnyConnection = bb8::PooledConnection<'static, ConnectionManager>;

/// How long a caller waits for a connection when `pool_timeout` is left out: bb8's own default.
const POOL_TIMEOUT: Duration = Duration::from_secs(30);

/// How old a connection may get when `max_lifetime` is left out: bb8's own default, and
/// HikariCP's `maxLifetime` (Java's), given to bb8 all the same so the documented value is the
/// one used whatever bb8's default becomes.
const MAX_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// How long after a connection was given back the pool lends it again without asking the
/// database `SELECT 1`: HikariCP's `aliveBypassWindowMs`, 500 ms. One that sat unused longer is
/// asked first, as the server may have closed it meanwhile.
const CHECK_AFTER_IDLE: Duration = Duration::from_millis(500);

/// A pooled connection, when it was opened, and when it was last given back (or opened).
pub(crate) struct TrackedConnection {
    connection: AnyConnection,
    /// For `max_lifetime`: a connection this old is never lent again.
    opened_at: Instant,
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
                 (leak_detection_threshold) has not been given back to the pool. It was taken \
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

/// bb8's manager: diesel-async's (which opens connections and asks `SELECT 1`), plus HikariCP's
/// rules: the half-second rule, each driver's own check of a connection's health, and no
/// connection lent past `max_lifetime`.
pub(crate) struct ConnectionManager {
    diesel: AsyncDieselConnectionManager<AnyConnection>,
    /// The pool's `max_lifetime`, 30 minutes when left out.
    max_lifetime: Duration,
}

impl bb8::ManageConnection for ConnectionManager {
    type Connection = TrackedConnection;
    type Error = PoolError;

    async fn connect(&self) -> Result<TrackedConnection, PoolError> {
        let connection = bb8::ManageConnection::connect(&self.diesel).await?;
        let now = Instant::now();
        Ok(TrackedConnection {
            connection,
            opened_at: now,
            returned_at: now,
            leak: None,
        })
    }

    /// Before lending: a connection its driver knows is broken is thrown away, and so is one
    /// that has reached `max_lifetime` (neither needs a round trip); one given back within the
    /// last half second is lent as it is; any other is asked `SELECT 1` first. A failed check
    /// makes bb8 throw the connection away and lend another.
    ///
    /// The age is HikariCP's rule: it never lends a connection past its lifetime. bb8 alone
    /// checks the age only when a connection is given back and at its check every 30 seconds,
    /// so it would lend an unused one past it until then.
    async fn is_valid(&self, conn: &mut TrackedConnection) -> Result<(), PoolError> {
        if is_broken(&mut conn.connection) {
            return Err(PoolError::QueryError(
                diesel::result::Error::BrokenTransactionManager,
            ));
        }
        if conn.opened_at.elapsed() >= self.max_lifetime {
            // Never shown: bb8 hands a failed check's error to the sink, which keeps only
            // connect errors.
            return Err(PoolError::QueryError(
                diesel::result::Error::QueryBuilderError(
                    "the connection reached max_lifetime".into(),
                ),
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
                bb8::RunError::TimedOut => {
                    let timed_out = format!(
                        "timed out waiting for a connection from the pool after {:?} \
                         (pool_timeout)",
                        self.wait
                    );
                    Error::Pool(match self.errors.latest() {
                        Some(latest) => format!("{timed_out}; the last connect failed: {latest}"),
                        None => timed_out,
                    })
                }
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
    // The migrator's and the jobs' set-up: they write.
    let setup = Setup::from_config(config, Role::Writes)?;
    config.warn_without_username();
    let connect = setup.connect_driver();
    let connected = match (&setup.target, setup.connect_timeout) {
        // Each try at a host's address is given `connect_timeout` on its own (`each_host`).
        (Target::Postgres { .. } | Target::MySql { .. }, _) | (_, None) => connect.await,
        (_, Some(limit)) => tokio::time::timeout(limit, connect)
            .await
            .unwrap_or_else(|_| Err(timed_out(limit))),
    };
    connected.map_err(Error::Pool)
}

/// What a connect that took longer than `connect_timeout` says.
fn timed_out(limit: Duration) -> String {
    format!(
        "connecting timed out after {}s (connect_timeout)",
        limit.as_secs()
    )
}

/// Where the walk over PostgreSQL's hosts goes after one try failed: where libpq's goes (as
/// measured against libpq 18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The server wasn't reached - the connection refused, no answer, `connect_timeout` run out -
    /// or what answered is no PostgreSQL (measured: an HTTP server, a MySQL greeting and an SSH
    /// banner each led to the next host): the name's next address, then the next host.
    Address,
    /// The server was reached but is no use now: it is starting up (57P03), or is not the kind
    /// `target_session_attrs` asks for. The next host, passing over the name's other addresses.
    Host,
    /// The server was reached and the connection then failed - a wrong password, no such
    /// database, too many clients, no TLS where TLS is required, a certificate that fails the
    /// check: the walk ends there, the hosts after it untried.
    Stop,
}

/// One try at an address that failed: why, and where the walk goes next.
struct Failed {
    reason: String,
    next: Next,
}

impl Failed {
    /// A failure after the login: Ekbatan's own set-up of a session the server took.
    fn after_login(reason: String) -> Self {
        Failed {
            reason,
            next: Next::Stop,
        }
    }
}

/// Where libpq's walk goes after tokio-postgres's connect failed with `error`, told apart by the
/// error itself: a server's own error (its SQLSTATE), else tokio-postgres's words for the step
/// that failed. `tls_required`: `sslmode` is `require` or stricter.
fn next_after(error: &tokio_postgres::Error, tls_required: bool) -> Next {
    if let Some(db) = error.as_db_error() {
        return if *db.code() == tokio_postgres::error::SqlState::CANNOT_CONNECT_NOW {
            Next::Host
        } else {
            Next::Stop
        };
    }
    let text = error.to_string();
    // tokio-postgres's step that reaches the server, which also turns away a server of the wrong
    // kind for `target_session_attrs`, in its own words.
    if text.starts_with("error connecting to server") {
        let wrong_kind = std::error::Error::source(error)
            .and_then(|cause| cause.downcast_ref::<std::io::Error>())
            .is_some_and(|cause| {
                cause.kind() == std::io::ErrorKind::PermissionDenied
                    && matches!(
                        cause.to_string().as_str(),
                        "database does not allow writes" | "database is not read only"
                    )
            });
        return if wrong_kind {
            Next::Host
        } else {
            Next::Address
        };
    }
    // With `prefer`, libpq tries the same server again without TLS; tokio-postgres can't, so the
    // walk goes on to the next address, as it went before.
    if text.starts_with("error performing TLS handshake") && !tls_required {
        return Next::Address;
    }
    Next::Stop
}

/// One failed try, for the message when the walk ends without a connection.
struct Tried {
    /// The host's place as written.
    host: usize,
    /// The address's place among its name's, and their number, when the name has several.
    address: Option<(usize, usize)>,
    reason: String,
}

/// One host of a walk over several (`Setup::each_host`): its place as written, the addresses to
/// try, and its options for one of them.
trait WalkHost {
    /// What one try connects with.
    type Options;
    /// 1 for the first host written, 2 for the second ...
    fn position(&self) -> usize;
    /// The addresses to try: each of a host name's, looked up now; `None` alone for a host tried
    /// as it is written. A failed lookup's reason, in the driver's words.
    fn addresses(&self) -> impl Future<Output = Result<Vec<Option<IpAddr>>, String>> + Send;
    /// The options for one try: at `address`, or as written for `None`.
    fn at(&self, address: Option<IpAddr>) -> Self::Options;
}

impl WalkHost for PostgresHost {
    type Options = tokio_postgres::Config;

    fn position(&self) -> usize {
        self.position
    }

    /// As libpq tries them: each address of a host name; `None` alone for a config
    /// tokio-postgres is given as it is - a socket directory, an address written as `hostaddr`,
    /// or a list that goes to it whole.
    fn addresses(&self) -> impl Future<Output = Result<Vec<Option<IpAddr>>, String>> + Send {
        use tokio_postgres::config::Host;
        let name = match (self.config.get_hosts(), self.config.get_hostaddrs()) {
            ([Host::Tcp(name)], []) => Some(name.clone()),
            _ => None,
        };
        let port = self.config.get_ports().first().copied().unwrap_or(5432);
        // tokio-postgres's own words when its lookup fails.
        look_up(
            name,
            port,
            "error connecting to server",
            "could not resolve any addresses",
        )
    }

    fn at(&self, address: Option<IpAddr>) -> Self::Options {
        let mut config = self.config.clone();
        if let Some(address) = address {
            config.hostaddr(address);
        }
        config
    }
}

/// `name`'s addresses at `port`, looked up now (`None` alone without a name), a failure said as
/// the driver says it: after `words`, and `none_found` for a lookup that finds no address.
async fn look_up(
    name: Option<String>,
    port: u16,
    words: &'static str,
    none_found: &'static str,
) -> Result<Vec<Option<IpAddr>>, String> {
    let Some(name) = name else {
        return Ok(vec![None]);
    };
    let found: Vec<_> = tokio::net::lookup_host((name.as_str(), port))
        .await
        .map_err(|e| format!("{words}: {e}"))?
        .map(|address| Some(address.ip()))
        .collect();
    if found.is_empty() {
        return Err(format!("{words}: {none_found}"));
    }
    Ok(found)
}

/// One MySQL or MariaDB host of the URL, with its own options.
struct MysqlHost {
    /// 1 for the first host written, 2 for the second ... As on PostgreSQL, a message names a
    /// host by its place only.
    position: usize,
    /// The name to look up and its port, for a try at each of its addresses; `None` for an
    /// address written as such, or a socket.
    name: Option<(String, u16)>,
    options: mysql_async::Opts,
    /// For `PREFERRED`: the same options without TLS, for a server that has none.
    plain: Option<mysql_async::Opts>,
}

/// What one try at a MySQL or MariaDB host connects with.
struct MysqlTry {
    options: mysql_async::Opts,
    plain: Option<mysql_async::Opts>,
}

impl WalkHost for MysqlHost {
    type Options = MysqlTry;

    fn position(&self) -> usize {
        self.position
    }

    fn addresses(&self) -> impl Future<Output = Result<Vec<Option<IpAddr>>, String>> + Send {
        let (name, port) = match &self.name {
            Some((name, port)) => (Some(name.clone()), *port),
            None => (None, 0),
        };
        // mysql_async's own words when its lookup (tokio's) fails.
        look_up(
            name,
            port,
            "Input/output error: Input/output error",
            "could not resolve to any address",
        )
    }

    /// The address given to mysql_async as already looked up (`resolved_ips`): the host's name
    /// stays its name for the certificate check.
    fn at(&self, address: Option<IpAddr>) -> Self::Options {
        let at = |options: &mysql_async::Opts| match address {
            None => options.clone(),
            Some(address) => mysql_async::OptsBuilder::from_opts(options.clone())
                .resolved_ips(Some(vec![address]))
                .into(),
        };
        MysqlTry {
            options: at(&self.options),
            plain: self.plain.as_ref().map(at),
        }
    }
}

/// Where the walk over MySQL's or MariaDB's hosts goes after mysql_async's connect failed with
/// `error`: where Java's drivers go when they fail over (MariaDB Connector/J's `sequential:`
/// form, and Connector/J's after the first host, measured: MYSQL-HOSTS-LEDGER.md). A server not
/// reached: the name's next address. A server reached that failed before it answered the login
/// (it hung up, it is not MySQL, TLS failed or is missing where required): the next host. A
/// server's own answer: "not now" (SQLSTATE `08...`, too many connections or shutting down, and
/// MySQL's offline mode, 3032) the next host, any other the end of the walk. An answer that came
/// without its state - as one sent in place of the greeting comes, "Too many connections" when
/// every slot is taken - has the state of its code (`CONNECTION_EXCEPTIONS`), as Connector/J
/// gives it one.
fn next_after_mysql(error: &mysql_async::Error) -> Next {
    match error {
        mysql_async::Error::Server(server) => {
            // mysql_async says HY000 for an answer that came without a state.
            let not_now = server.state.starts_with("08")
                || (server.state == "HY000" && CONNECTION_EXCEPTIONS.contains(&server.code))
                || server.code == ER_SERVER_OFFLINE_MODE;
            if not_now { Next::Host } else { Next::Stop }
        }
        mysql_async::Error::Io(mysql_async::IoError::Io(cause))
            if matches!(
                cause.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkUnreachable
                    | std::io::ErrorKind::AddrNotAvailable
            ) =>
        {
            Next::Address
        }
        _ => Next::Host,
    }
}

/// MySQL's "the server is currently in offline mode": it turns away all but its admins.
const ER_SERVER_OFFLINE_MODE: u16 = 3032;

/// The server errors whose SQLSTATE is in class 08, a connection exception, in MySQL's table of
/// states as Connector/J carries it (`MysqlErrorNumbers`): too many connections (1040), the server
/// shutting down (1053), its network errors ... For an answer that came without its state.
const CONNECTION_EXCEPTIONS: &[u16] = &[
    1040, 1042, 1043, 1047, 1053, 1080, 1081, 1152, 1153, 1154, 1155, 1156, 1157, 1158, 1159, 1160,
    1161, 1184, 1189, 1190, 1218, 1251, 3068, 13130,
];

/// The reason given for a MySQL or MariaDB server passed over because it only reads.
const ONLY_READS: &str = "the server only reads (read_only or innodb_read_only is ON); a pool \
                          that only reads takes it with target_session_attrs=any";

/// Whether the server `connection` reached only reads: `read_only` or `innodb_read_only` on (a
/// replica, a cluster's secondary, an Aurora reader). Read as plain values, 0 or 1 on both
/// databases, `OFF` or `ON` taken too.
async fn only_reads(connection: &mut mysql_async::Conn) -> Result<bool, mysql_async::Error> {
    use mysql_async::prelude::Queryable;
    let row: Option<mysql_async::Row> = connection
        .query_first("SELECT @@global.read_only, @@global.innodb_read_only")
        .await?;
    let on = |value: &mysql_async::Value| match value {
        mysql_async::Value::Int(n) => *n != 0,
        mysql_async::Value::UInt(n) => *n != 0,
        mysql_async::Value::Bytes(text) => {
            !matches!(text.to_ascii_uppercase().as_slice(), b"0" | b"OFF")
        }
        _ => false,
    };
    Ok(row.is_some_and(|row| row.unwrap_raw().iter().flatten().any(on)))
}

/// One try at a MySQL or MariaDB host: a connection with TLS as configured (for `PREFERRED`,
/// without it when the server has none), then, when the pool `writes`, a server that only reads
/// passed over. `said` words an error as its caller does.
async fn mysql_try(
    one: MysqlTry,
    writes: bool,
    said: impl Fn(&mysql_async::Error) -> String,
) -> Result<mysql_async::Conn, Failed> {
    let failed = |e: &mysql_async::Error| Failed {
        reason: said(e),
        next: next_after_mysql(e),
    };
    let mut connection = match mysql_async::Conn::new(one.options).await {
        Err(mysql_async::Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer))
            if one.plain.is_some() =>
        {
            let plain = one.plain.expect("checked above");
            mysql_async::Conn::new(plain)
                .await
                .map_err(|e| failed(&e))?
        }
        other => other.map_err(|e| failed(&e))?,
    };
    if writes {
        match only_reads(&mut connection).await {
            Ok(false) => {}
            Ok(true) => {
                let _ = connection.disconnect().await;
                return Err(Failed {
                    reason: ONLY_READS.to_owned(),
                    next: Next::Host,
                });
            }
            Err(e) => return Err(Failed::after_login(said(&e))),
        }
    }
    Ok(connection)
}

/// Whose rules a walk follows, for the message of one a server ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rules {
    /// PostgreSQL's: libpq's.
    Libpq,
    /// MySQL's and MariaDB's: Java's drivers' when they fail over.
    Java,
}

/// The message of a walk over `hosts` hosts that found no connection: each try's reason, a host
/// named by its place as written (its name can be a setting's value, and no value is ever
/// printed), an address by its place among its name's. `untried`: the hosts not tried because
/// the connection failed at the last try's server. One try alone, with no host untried,
/// keeps the driver's own message.
fn walk_failed(tried: &[Tried], hosts: usize, untried: usize, rules: Rules) -> String {
    let label = |t: &Tried| match (hosts, t.address) {
        (1, Some((address, count))) => format!("address {address} of {count}"),
        (_, Some((address, count))) => format!("host {}, address {address} of {count}", t.host),
        (_, None) => format!("host {}", t.host),
    };
    let reasons = tried
        .iter()
        .map(|t| format!("{} - {}", label(t), t.reason))
        .collect::<Vec<_>>()
        .join("; ");
    if untried > 0 {
        let at = tried.last().map_or(0, |t| t.host);
        let after = match untried {
            1 => "the host after it was not tried".to_owned(),
            n => format!("the {n} hosts after it were not tried"),
        };
        let whose = match rules {
            Rules::Libpq => " (as with libpq)",
            Rules::Java => "",
        };
        return format!(
            "connecting stopped at host {at}: its server was reached but the connection failed, \
             so {after}{whose}: {reasons}"
        );
    }
    match tried {
        [one] => one.reason.clone(),
        _ if hosts == 1 => {
            format!("connecting failed on the host's addresses, tried in turn: {reasons}")
        }
        _ => format!("connecting failed on each of the {hosts} hosts, tried in turn: {reasons}"),
    }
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
pub(crate) fn diesel_pool(config: &DataSourceConfig, role: Role) -> Result<DieselPool, Error> {
    let setup = Arc::new(Setup::from_config(config, role)?);
    config.warn_without_username();
    let mut manager_config = ManagerConfig::default();
    // What "check" means when a connection that sat unused is lent (see `ConnectionManager`):
    // `SELECT 1`, so one the server closed meanwhile is replaced, not lent.
    manager_config.recycling_method = RecyclingMethod::Verified;
    manager_config.custom_setup = Box::new(move |_url| {
        let setup = setup.clone();
        Box::pin(async move { setup.connect().await })
    });
    // Never zero: `validate` refuses it, and bb8 would panic.
    let max_lifetime = config.max_lifetime.unwrap_or(MAX_LIFETIME);
    // The manager keeps a URL for its own use only; ours is never handed to it.
    let manager = ConnectionManager {
        diesel: AsyncDieselConnectionManager::<AnyConnection>::new_with_config(
            "set-up-by-ekbatan",
            manager_config,
        ),
        max_lifetime,
    };
    let errors = ConnectErrors::new();
    let wait = config.pool_timeout.unwrap_or(POOL_TIMEOUT);
    // A failed connect is reported (see `get`), not retried until the timeout.
    let mut builder = bb8::Pool::builder()
        .retry_connection(false)
        .error_sink(Box::new(errors.clone()))
        .max_size(config.maximum_pool_size)
        .min_idle(config.minimum_idle)
        .connection_timeout(wait)
        // bb8 closes a connection past it when it is given back and, unused, at its check every
        // 30 seconds; the manager refuses to lend one past it meanwhile (`is_valid`).
        .max_lifetime(Some(max_lifetime));
    // Unset keeps bb8's 10 minutes (`idle_timeout(None)` would keep idle connections forever).
    if let Some(idle) = config.idle_timeout {
        builder = builder.idle_timeout(Some(idle));
    }
    // bb8 starts its housekeeping task on a runtime; blocking code has none of its own.
    let pool = crate::blocking::in_some_runtime(|| builder.build_unchecked(manager));
    Ok(DieselPool {
        pool: Arc::new(RwLock::new(Some(pool))),
        errors,
        leak_threshold: config.leak_detection_threshold.filter(|t| !t.is_zero()),
        wait,
    })
}

/// How to open one connection, worked out once from the config.
struct Setup {
    target: Target,
    cache: Option<CacheSize>,
    /// `connect_timeout`: the most one connect (TCP, TLS, login) may take; on PostgreSQL, each
    /// address's try (`each_host`).
    connect_timeout: Option<Duration>,
}

/// What a pool is for. One that writes - the app's, the migrator's, the jobs' - passes over a
/// MySQL or MariaDB server that only reads when its URL names several hosts (`only_reads`), so a
/// connection never lands on a replica by mistake; a shard's `secondary_config`, a replica, reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Writes,
    Reads,
}

// Made once per pool and never moved around, so the size gap between the variants costs nothing.
#[allow(clippy::large_enum_variant)]
enum Target {
    Postgres {
        /// One config for each host, in the order written, each naming that host alone: tried
        /// in turn until one connects, as libpq tries them.
        hosts: Vec<PostgresHost>,
        /// `load_balance_hosts=random`: the hosts are tried in a random order.
        random: bool,
        /// `None`: no TLS (`sslmode=disable`).
        tls: Option<ClientConfig>,
        /// `connect_timeout`: the property's, else the URL's own, as libpq reads it there.
        connect_timeout: Option<Duration>,
    },
    MySql {
        /// One for each host of the URL, in the order written, each with its own options: tried
        /// in turn until one connects, as Java's drivers try them when they fail over.
        hosts: Vec<MysqlHost>,
        /// A server that only reads is passed over (`only_reads`): `target_session_attrs`, else
        /// on for a pool that writes over several hosts.
        writes: bool,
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
    fn from_config(config: &DataSourceConfig, role: Role) -> Result<Self, Error> {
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
            Dialect::MySql | Dialect::MariaDb => mysql(config, role)?,
            Dialect::Sqlite => Target::Sqlite {
                path: config
                    .sqlite_path()
                    .expect("validate checked the URL")
                    .to_owned(),
                settings: config.sqlite_settings()?,
            },
        };
        let connect_timeout = match &target {
            // PostgreSQL's may be written in the URL too (`postgres`).
            Target::Postgres {
                connect_timeout, ..
            } => *connect_timeout,
            _ => config.connect_timeout()?,
        };
        Ok(Setup {
            target,
            cache,
            connect_timeout,
        })
    }

    async fn connect(&self) -> Result<AnyConnection, ConnectionError> {
        match (&self.target, self.connect_timeout) {
            // Each try at a host's address is given `connect_timeout` on its own (`each_host`).
            (Target::Postgres { .. } | Target::MySql { .. }, _) | (_, None) => {
                self.connect_now().await
            }
            (_, Some(limit)) => tokio::time::timeout(limit, self.connect_now())
                .await
                .unwrap_or_else(|_| Err(ConnectionError::BadConnection(timed_out(limit)))),
        }
    }

    /// The hosts tried in turn, as libpq tries PostgreSQL's (in a random order with
    /// `load_balance_hosts=random`), and a host name's addresses in turn too, looked up each time
    /// (a name can move) and shuffled with the hosts: `attempt` with each address's own options,
    /// `connect_timeout` bounding each address's try on its own, as libpq bounds each. The first
    /// that connects is kept. After a try fails the walk goes where `attempt`'s `Next` says - on
    /// past a server it didn't reach, to the next host past one that can't serve now, nowhere
    /// past one where the connection failed - by `rules`: libpq's for PostgreSQL, Java's
    /// drivers' for MySQL and MariaDB. The message gives each try's reason.
    async fn each_host<H: WalkHost, T, F>(
        &self,
        hosts: &[H],
        random: bool,
        rules: Rules,
        attempt: impl Fn(H::Options) -> F,
    ) -> Result<T, String>
    where
        F: Future<Output = Result<T, Failed>>,
    {
        let mut order: Vec<&H> = hosts.iter().collect();
        if random {
            shuffle(&mut order);
        }
        let mut tried = Vec::new();
        for (done, host) in order.iter().enumerate() {
            let found = host.addresses();
            let found = match self.connect_timeout {
                None => found.await,
                Some(limit) => tokio::time::timeout(limit, found)
                    .await
                    .unwrap_or_else(|_| Err(timed_out(limit))),
            };
            let mut addresses = match found {
                Ok(addresses) => addresses,
                Err(reason) => {
                    tried.push(Tried {
                        host: host.position(),
                        address: None,
                        reason,
                    });
                    continue;
                }
            };
            if random {
                shuffle(&mut addresses);
            }
            let count = addresses.len();
            for (i, address) in addresses.into_iter().enumerate() {
                let outcome = attempt(host.at(address));
                let outcome = match self.connect_timeout {
                    None => outcome.await,
                    Some(limit) => {
                        tokio::time::timeout(limit, outcome)
                            .await
                            .unwrap_or_else(|_| {
                                Err(Failed {
                                    reason: timed_out(limit),
                                    next: Next::Address,
                                })
                            })
                    }
                };
                let failed = match outcome {
                    Ok(connected) => return Ok(connected),
                    Err(failed) => failed,
                };
                tried.push(Tried {
                    host: host.position(),
                    address: (count > 1).then_some((i + 1, count)),
                    reason: failed.reason,
                });
                match failed.next {
                    Next::Address => {}
                    Next::Host => break,
                    Next::Stop => {
                        let untried = order.len() - done - 1;
                        return Err(walk_failed(&tried, hosts.len(), untried, rules));
                    }
                }
            }
        }
        Err(walk_failed(&tried, hosts.len(), 0, rules))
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
            Target::Postgres {
                hosts, random, tls, ..
            } => {
                let (client, notices) = self
                    .each_host(hosts, *random, Rules::Libpq, |config| async move {
                        let tls_required =
                            config.get_ssl_mode() == tokio_postgres::config::SslMode::Require;
                        let failed = |e: &tokio_postgres::Error| Failed {
                            reason: channel_binding_said(&config, chain(e)),
                            next: next_after(e, tls_required),
                        };
                        let (client, notices) = match tls {
                            None => {
                                let (client, connection) = config
                                    .connect(tokio_postgres::NoTls)
                                    .await
                                    .map_err(|e| failed(&e))?;
                                (client, drive_postgres(connection))
                            }
                            Some(tls) => {
                                let connector =
                                    tokio_postgres_rustls::MakeRustlsConnect::new(tls.clone());
                                let (client, connection) =
                                    config.connect(connector).await.map_err(|e| failed(&e))?;
                                (client, drive_postgres(connection))
                            }
                        };
                        for statement in POSTGRES_SETUP {
                            client
                                .batch_execute(statement)
                                .await
                                .map_err(|e| Failed::after_login(chain(&e)))?;
                        }
                        Ok((client, notices))
                    })
                    .await?;
                Ok(DriverConnection::Postgres { client, notices })
            }
            Target::MySql {
                hosts,
                writes,
                session,
                init,
                ..
            } => {
                use mysql_async::prelude::Queryable;
                // The session's set-up is part of each try, under its `connect_timeout`, as on
                // PostgreSQL.
                let conn = self
                    .each_host(hosts, false, Rules::Java, |one| async move {
                        let mut conn =
                            mysql_try(one, *writes, |e: &mysql_async::Error| chain(e)).await?;
                        let after_login = |e: &mysql_async::Error| Failed::after_login(chain(e));
                        for statement in MYSQL_SETUP.iter().copied().chain([session.as_str()]) {
                            conn.query_drop(statement)
                                .await
                                .map_err(|e| after_login(&e))?;
                        }
                        if let Some(init) = init {
                            conn.query_drop(init.as_str())
                                .await
                                .map_err(|e| after_login(&e))?;
                        }
                        Ok(conn)
                    })
                    .await?;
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
        let message = |error: &dyn std::error::Error| {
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
        let mut connection = match &self.target {
            Target::Postgres {
                hosts, random, tls, ..
            } => {
                let connection = self
                    .each_host(hosts, *random, Rules::Libpq, |config| async move {
                        let tls_required =
                            config.get_ssl_mode() == tokio_postgres::config::SslMode::Require;
                        let failed = |e: &tokio_postgres::Error| Failed {
                            reason: channel_binding_said(&config, message(e)),
                            next: next_after(e, tls_required),
                        };
                        let connected = match tls {
                            None => {
                                let (client, connection) = config
                                    .connect(tokio_postgres::NoTls)
                                    .await
                                    .map_err(|e| failed(&e))?;
                                AsyncPgConnection::try_from_client_and_connection(
                                    client, connection,
                                )
                                .await
                            }
                            Some(tls) => {
                                let connector =
                                    tokio_postgres_rustls::MakeRustlsConnect::new(tls.clone());
                                let (client, connection) =
                                    config.connect(connector).await.map_err(|e| failed(&e))?;
                                AsyncPgConnection::try_from_client_and_connection(
                                    client, connection,
                                )
                                .await
                            }
                        };
                        connected.map_err(|e| Failed::after_login(e.to_string()))
                    })
                    .await
                    .map_err(ConnectionError::BadConnection)?;
                AnyConnection::Postgresql(connection)
            }
            Target::MySql {
                hosts,
                writes,
                mariadb,
                session,
                init,
            } => {
                // Diesel's set-up and the session's are part of each try, under its
                // `connect_timeout`, as on PostgreSQL.
                self.each_host(hosts, false, Rules::Java, |one| async move {
                    let conn = mysql_try(one, *writes, |e: &mysql_async::Error| message(e)).await?;
                    let after_login = |e: &dyn std::error::Error| Failed::after_login(message(e));
                    let mut connection = if *mariadb {
                        AnyConnection::Mariadb(
                            AsyncMariadbConnection::try_from(conn)
                                .await
                                .map_err(|e| after_login(&e))?,
                        )
                    } else {
                        AnyConnection::Mysql(
                            AsyncMysqlConnection::try_from(conn)
                                .await
                                .map_err(|e| after_login(&e))?,
                        )
                    };
                    for statement in [Some(session), init.as_ref()].into_iter().flatten() {
                        diesel::sql_query(statement.clone())
                            .execute(&mut connection)
                            .await
                            .map_err(|e| after_login(&e))?;
                    }
                    Ok(connection)
                })
                .await
                .map_err(ConnectionError::BadConnection)?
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

/// The PostgreSQL URL tokio-postgres is given: the driver's settings after the URL's own, each
/// replacing the URL's setting of the same name, so a property wins. For most names the driver
/// reads the later of two anyway; a second `host`, `hostaddr` or `port` it adds to the URL's own
/// (several hosts, tried in turn), where libpq replaces it. And the URL's address always gives
/// one of each: so where a property gives `host` or `port`, the address is moved into the
/// query first, less what the property replaces.
///
/// Two more things tokio-postgres reads otherwise than libpq and Java's driver: a query's
/// `host=db1,db2` it takes as one host, so each goes in a `host=` of its own; and it ends a
/// login at the first `@` anywhere in the URL, so `?application_name=me@work` would make it log
/// in to a host `work` - an `@` after the host part goes to it as `%40`, which it reads back as
/// `@`.
fn postgres_url(url: &str, settings: &[(&str, &str)]) -> String {
    let given = |name: &str| settings.iter().any(|(given, _)| *given == name);
    let (rest, fragment) = url
        .split_once('#')
        .map_or((url, None), |(u, f)| (u, Some(f)));
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (scheme, after) = address.split_once("://").unwrap_or(("postgres", address));
    let (mut authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
    let at = |text: &str| text.replace('@', "%40");
    let mut kept = Vec::new();
    if given("host") || given("port") {
        // An empty login before an `@` (the only one `validate` lets through) carries nothing.
        let hosts = authority
            .rsplit_once('@')
            .map_or(authority, |(_, hosts)| hosts);
        // Each host of the address with its port, 5432 where none is written, as tokio-postgres
        // reads them.
        let mut ports = Vec::new();
        for chunk in hosts.split(',').filter(|_| !hosts.is_empty()) {
            let (host, port) = host_and_port(chunk);
            if !given("host") {
                kept.push(format!(
                    "host={}",
                    crate::config::url_encoded(&crate::config::decoded(host))
                ));
            }
            ports.push(port.unwrap_or("5432"));
        }
        if !ports.is_empty() && !given("port") {
            kept.push(format!("port={}", ports.join(",")));
        }
        authority = "";
    }
    for piece in query.split('&').filter(|piece| !piece.is_empty()) {
        let (name, value) = piece.split_once('=').unwrap_or((piece, ""));
        let name = crate::config::decoded(name);
        if given(&name) {
            continue;
        }
        if name == "host" {
            for host in crate::config::decoded(value).split(',') {
                kept.push(format!("host={}", crate::config::url_encoded(host)));
            }
        } else {
            kept.push(at(piece));
        }
    }
    let mut out = format!("{scheme}://{authority}{}", at(path));
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(&at(fragment));
    }
    // A `host` setting is a list, `db1,db2`, as libpq reads it and tokio-postgres reads it in a
    // `key=value` string; a URL's `host=` it reads as one host, so each goes in one of its own.
    let settings: Vec<(&str, &str)> = settings
        .iter()
        .flat_map(|&(name, value)| match name {
            "host" => value.split(',').map(|host| ("host", host)).collect(),
            _ => vec![(name, value)],
        })
        .collect();
    crate::config::with_query(&out, &settings)
}

/// A URL's address as tokio-postgres splits it: `host`, `host:port`, `[v6]`, `[v6]:port`.
fn host_and_port(address: &str) -> (&str, Option<&str>) {
    if let Some((host, after)) = address
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        return (host, after.strip_prefix(':'));
    }
    match address.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (address, None),
    }
}

/// A libpq `key=value` connection string with the driver's settings after its own, each
/// replacing its setting of the same name, as in `postgres_url`; values quoted as libpq quotes
/// them.
fn postgres_conninfo(conninfo: &str, settings: &[(&str, &str)]) -> String {
    let given = |name: &str| settings.iter().any(|(given, _)| *given == name);
    let mut out: Vec<String> = match crate::config::conninfo_pieces(conninfo) {
        Some(pieces) => pieces
            .into_iter()
            .filter(|(keyword, _)| !given(keyword))
            .map(|(_, text)| text.to_owned())
            .collect(),
        // One tokio-postgres can't read either: given as it is, for tokio-postgres to say so.
        None => vec![conninfo.to_owned()],
    };
    for (name, value) in settings {
        let value = value.replace('\\', "\\\\").replace('\'', "\\'");
        out.push(format!("{name}='{value}'"));
    }
    out.join(" ")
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
    // a `key=value` connection string as libpq writes one, each replacing the URL's own. So the
    // server, port and database it connects to, and the host name TLS checks, are a property's
    // where one gives them; the pgpass lookup and the migrator's database below follow.
    let passed = passed(config, crate::config::POSTGRES_PROPERTIES);
    let url = if is_url {
        postgres_url(&url, &passed)
    } else {
        postgres_conninfo(&config.url, &passed)
    };
    let unreadable =
        || Error::Config("url is not a PostgreSQL URL tokio-postgres can read".to_owned());
    // The hosts, ports and addresses as tokio-postgres reads them from the whole URL; every other
    // setting from the URL without them. Each host gets a copy of the latter with its own
    // (`per_host`).
    let mut every: tokio_postgres::Config = url.parse().map_err(|_| unreadable())?;
    let mut pg: tokio_postgres::Config = without_hosts(&url, is_url)
        .parse()
        .map_err(|_| unreadable())?;
    // What neither the config nor the URL says comes from libpq's environment, as psql fills it
    // in.
    let env = |name: &str| std::env::var(name).ok();
    if every.get_hosts().is_empty() {
        every.host(env("PGHOST").as_deref().unwrap_or("localhost"));
    }
    if every.get_ports().is_empty() {
        every.port(env("PGPORT").and_then(|p| p.parse().ok()).unwrap_or(5432));
    }
    if every.get_hostaddrs().is_empty()
        && let Some(address) = env("PGHOSTADDR").and_then(|a| a.parse().ok())
    {
        every.hostaddr(address);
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
                && let Some(password) = env("PGPASSWORD")
            {
                pg.password(password);
            }
        }
    }
    // With no password given, each host's own `.pgpass` line, as libpq looks one up for each.
    let from_pgpass = pg.get_password().is_none();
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
                "data_source_properties 'sslmode' must be disable, allow, prefer, require, \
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
    // `connect_timeout`: the property, else the URL's own, which libpq reads there too (tokio-
    // postgres read it as a limit on reaching the server alone, so a server that took the
    // connection and never answered was waited on). Ekbatan's own timer is the one limit, on
    // each address's whole try (`each_host`): the hosts' configs carry none (`without_hosts`).
    let connect_timeout = match config.property("connect_timeout") {
        Some(_) => config.connect_timeout()?,
        None => every.get_connect_timeout().copied(),
    };
    Ok(Target::Postgres {
        hosts: per_host(&every, &pg, from_pgpass),
        random: pg.get_load_balance_hosts() == tokio_postgres::config::LoadBalanceHosts::Random,
        tls,
        connect_timeout,
    })
}

/// One of a PostgreSQL config's hosts: tokio-postgres's config naming it alone, and its place
/// among them as written.
struct PostgresHost {
    config: tokio_postgres::Config,
    /// 1 for the first host written, 2 for the second ... A message names a host by its place
    /// only: its name can be a setting's value, and no value is ever printed.
    position: usize,
}

/// A config for each host `every` names, each a copy of `base` (every setting but the hosts)
/// with that host alone, and its port and address paired as tokio-postgres pairs them: the port
/// written for it, else the first; the address written for it. With `from_pgpass`, each has its
/// own `.pgpass` line's password, as libpq looks one up for each host. Lists tokio-postgres
/// refuses (it takes one port for every host or one for each, and one address for each host) go
/// to it whole, so that it refuses them, with its own message, as before; so does a `key=value`
/// string it reads only up to a word it stops at, whose hosts can't be taken out of `base`.
fn per_host(
    every: &tokio_postgres::Config,
    base: &tokio_postgres::Config,
    from_pgpass: bool,
) -> Vec<PostgresHost> {
    use tokio_postgres::config::Host;
    let (hosts, addresses, ports) = (every.get_hosts(), every.get_hostaddrs(), every.get_ports());
    let add_host = |config: &mut tokio_postgres::Config, host: &Host| match host {
        Host::Tcp(name) => {
            config.host(name);
        }
        Host::Unix(path) => {
            config.host_path(path);
        }
    };
    let with_password = |mut config: tokio_postgres::Config| {
        if from_pgpass && let Some(password) = pgpass(&config) {
            config.password(password);
        }
        config
    };
    let fits = !hosts.is_empty()
        && (addresses.is_empty() || addresses.len() == hosts.len())
        && (ports.len() <= 1 || ports.len() == hosts.len());
    let shared = !base.get_hosts().is_empty()
        || !base.get_hostaddrs().is_empty()
        || !base.get_ports().is_empty();
    if !fits || shared {
        let mut config = base.clone();
        if base.get_hosts().is_empty() {
            for host in hosts {
                add_host(&mut config, host);
            }
        }
        if base.get_hostaddrs().is_empty() {
            for address in addresses {
                config.hostaddr(*address);
            }
        }
        if base.get_ports().is_empty() {
            for port in ports {
                config.port(*port);
            }
        }
        return vec![PostgresHost {
            config: with_password(config),
            position: 1,
        }];
    }
    hosts
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let mut config = base.clone();
            add_host(&mut config, host);
            if let Some(address) = addresses.get(i) {
                config.hostaddr(*address);
            }
            config.port(ports.get(i).or(ports.first()).copied().unwrap_or(5432));
            PostgresHost {
                config: with_password(config),
                position: i + 1,
            }
        })
        .collect()
}

/// The URL or `key=value` string tokio-postgres is given, without its hosts, ports and
/// addresses: what every host's config shares. Without `connect_timeout` too: Ekbatan's own timer
/// bounds each try (`each_host`). An empty login before an `@` stays, as tokio-postgres reads it.
fn without_hosts(url: &str, is_url: bool) -> String {
    const NAMES: [&str; 4] = ["host", "hostaddr", "port", "connect_timeout"];
    if !is_url {
        return match crate::config::conninfo_pieces(url) {
            Some(pieces) => pieces
                .into_iter()
                .filter(|(keyword, _)| !NAMES.contains(keyword))
                .map(|(_, text)| text)
                .collect::<Vec<_>>()
                .join(" "),
            // One tokio-postgres can't read either: refused when the whole is read.
            None => url.to_owned(),
        };
    }
    let (rest, fragment) = url
        .split_once('#')
        .map_or((url, None), |(u, f)| (u, Some(f)));
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (scheme, after) = address.split_once("://").unwrap_or(("postgres", address));
    let (authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
    let login = authority.rfind('@').map_or("", |at| &authority[..=at]);
    let kept: Vec<&str> = query
        .split('&')
        .filter(|piece| !piece.is_empty())
        .filter(|piece| {
            let name = crate::config::decoded(piece.split_once('=').map_or(piece, |(n, _)| n));
            !NAMES.contains(&name.as_str())
        })
        .collect();
    let mut out = format!("{scheme}://{login}{path}");
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// `items` in a random order (Fisher-Yates), for `load_balance_hosts=random`. The randomness is
/// the standard library's hasher keys, random for each process and new for each hasher: enough
/// to spread connections, with no crate of its own.
fn shuffle<T>(items: &mut [T]) {
    use std::hash::{BuildHasher, Hasher};
    for i in (1..items.len()).rev() {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_usize(i);
        let j = (hasher.finish() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

/// The MySQL or MariaDB target: one set of options for each host of the URL, tried in turn
/// (`Setup::each_host`). A pool that writes passes over a server that only reads when the URL
/// names several hosts; `target_session_attrs` (libpq's name, as on PostgreSQL) says otherwise:
/// `read-write` checks, `any` doesn't.
fn mysql(config: &DataSourceConfig, role: Role) -> Result<Target, Error> {
    let mut hosts = Vec::new();
    let mut shared = None;
    for (position, url) in mysql_host_urls(&config.url).iter().enumerate() {
        let one = mysql_one(config, url)?;
        let options = &one.options;
        // A name is looked up by Ekbatan, for a try at each of its addresses; an address written
        // as such, or a socket, is tried as written.
        let host = options.ip_or_hostname();
        let name = (options.socket().is_none()
            && host.trim_matches(['[', ']']).parse::<IpAddr>().is_err())
        .then(|| (host.to_owned(), options.tcp_port()));
        hosts.push(MysqlHost {
            position: position + 1,
            name,
            options: one.options,
            plain: one.plain,
        });
        shared.get_or_insert((one.session, one.init));
    }
    let (session, init) = shared.expect("a URL names a host");
    let writes = match config.property("target_session_attrs") {
        // `any` or `read-write`, the values `validate` lets through.
        Some(value) => value == "read-write",
        None => hosts.len() > 1 && role == Role::Writes,
    };
    Ok(Target::MySql {
        hosts,
        writes,
        mariadb: config.dialect == Dialect::MariaDb,
        session,
        init,
    })
}

/// One host's options, and what every host's session shares.
struct MysqlOne {
    options: mysql_async::Opts,
    plain: Option<mysql_async::Opts>,
    session: String,
    init: Option<String>,
}

/// A MySQL URL's hosts, as Ekbatan's check of the URL reads them (Java's reading), each in a URL
/// of its own with the rest of the URL: `mysql://h1:3306,h2/db?x=1` is `mysql://h1:3306/db?x=1`
/// and `mysql://h2/db?x=1`. mysql_async reads one host from a URL (`h1,h2` as one name). A URL of
/// one host is itself; an empty host goes to mysql_async as such, as one host's URL does.
fn mysql_host_urls(url: &str) -> Vec<String> {
    let hosts = crate::config::url_hosts(url);
    let [first, .., last] = hosts.as_slice() else {
        return vec![url.to_owned()];
    };
    let (before, after) = (&url[..first.start], &url[last.end..]);
    hosts
        .iter()
        .map(|host| format!("{before}{}{after}", &url[host.clone()]))
        .collect()
}

fn mysql_one(config: &DataSourceConfig, url: &str) -> Result<MysqlOne, Error> {
    // mysql_async reads the driver's settings as URL parameters, added to the URL (the later of
    // two of one name wins).
    let passed = passed(config, crate::config::MYSQL_PROPERTIES);
    // mysql_async reads `mysql://` alone; a MariaDB config's `mariadb://` names the same driver.
    let url = match url.strip_prefix("mariadb://") {
        Some(rest) => format!("mysql://{rest}"),
        None => url.to_owned(),
    };
    let base = mysql_async::Opts::from_url(&crate::config::with_query(&url, &passed))
        .map_err(|_| Error::Config("url is not a MySQL URL mysql_async can read".to_owned()))?;
    // What the config says to mysql_async itself, in a property or else in the URL's query.
    // Ekbatan's own choices below give way to it: the property wins, never a later builder call.
    let in_url = crate::config::url_settings(&url);
    let given = |name: &str| -> Option<&str> {
        passed
            .iter()
            .rfind(|(given, _)| *given == name)
            .map(|(_, value)| *value)
            .or_else(|| {
                in_url
                    .iter()
                    .rfind(|(given, _)| given == name)
                    .map(|(_, value)| value.as_str())
            })
    };
    // TLS as mysql_async read its own switches (`require_ssl` ...), before a builder call below
    // can replace it.
    let driver_tls = base.ssl_opts().cloned();
    let mut builder = mysql_async::OptsBuilder::from_opts(base)
        .user(Some(config.username.clone().unwrap_or_else(os_user)))
        .pass(config.password.clone());
    // `stmt_cache_size(0)`: mysql_async's own statement cache off, as diesel-async's own
    // connections have it. Diesel keeps the statements it prepares in its own cache; mysql_async's,
    // full at 32, closed the oldest on the server while Diesel still held it, and running it
    // again failed ("Unknown prepared statement handler"). A `stmt_cache_size` the config gives
    // wins, and brings that failure back once a connection has run more distinct statements than
    // it holds (the docs warn).
    if given("stmt_cache_size").is_none() {
        builder = builder.stmt_cache_size(0);
    }
    // `client_found_rows`: an UPDATE reports the rows it matched, not only those it changed, as
    // PostgreSQL does, as Java's MySQL and MariaDB drivers do by default, and as diesel-async's
    // own connections do. The scheduler's heartbeat relies on it (it can write the time already
    // there), and every count then means the same on all four databases. A
    // `client_found_rows` the config gives wins, as Python's `client_flag` does.
    if given("client_found_rows").is_none() {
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
            // With a socket, mysql_async connects through it and reads no `prefer_socket`, so a
            // `prefer_socket` the config gives is left as it is.
            "socket" => builder = builder.socket(Some(value.clone())),
            "timezone" => {
                if value.contains(['\'', '\\']) {
                    return Err(Error::Config(
                        "data_source_properties 'timezone' can't contain quotes or backslashes"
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
                "data_source_properties 'sslcert' and 'sslkey' go together".to_owned(),
            ));
        }
    };
    // `built_in_roots=false`: only `sslca` is trusted, not the roots built in. mysql_async reads it
    // only beside `require_ssl=true`; with `sslmode`, Ekbatan's TLS carries it too.
    let built_in_roots = given("built_in_roots") != Some("false");
    let ssl = |verify: Verify| {
        let mut ssl = mysql_async::SslOpts::default()
            .with_client_identity(identity.clone())
            .with_disable_built_in_roots(!built_in_roots);
        if let Some(ca) = &ca {
            ssl = ssl.with_root_certs(vec![ca.clone().into()]);
        }
        match verify {
            Verify::Nothing => ssl.with_danger_accept_invalid_certs(true),
            Verify::Chain => ssl.with_danger_skip_domain_validation(true),
            Verify::ChainAndName => ssl,
        }
    };
    let switches = crate::config::MYSQL_TLS_SWITCHES
        .iter()
        .any(|switch| given(switch).is_some());
    let (options, plain) = if switches {
        // TLS by mysql_async's own switches (`validate` refused them beside `sslmode`): as
        // mysql_async read them - TLS only with `require_ssl=true`, then the chain and the host
        // name checked unless `verify_ca` / `verify_identity` say `false` - with `sslca`,
        // `sslcert` and `sslkey` added. Ekbatan's default, `preferred`, is not applied over them.
        let tls = driver_tls.map(|mut tls| {
            if let Some(ca) = &ca {
                tls = tls.with_root_certs(vec![ca.clone().into()]);
            }
            if identity.is_some() {
                tls = tls.with_client_identity(identity.clone());
            }
            tls
        });
        (builder.ssl_opts(tls), None)
    } else {
        match mode.as_str() {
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
                    "data_source_properties 'sslmode' must be DISABLED, PREFERRED, REQUIRED, \
                     VERIFY_CA or VERIFY_IDENTITY"
                        .to_owned(),
                ));
            }
        }
    };
    Ok(MysqlOne {
        options: options.into(),
        plain: plain.map(Into::into),
        session,
        init,
    })
}

/// tokio-postgres's refusal when `channel_binding=require` finds no binding, which here is every
/// login: tokio-postgres-rustls, the TLS Ekbatan gives tokio-postgres, hands it no hash of the
/// server's certificate (measured on PostgreSQL 17 with TLS on, where psql binds), so
/// tokio-postgres never binds, and its message blames the server. Said plainly after it.
fn channel_binding_said(config: &tokio_postgres::Config, mut message: String) -> String {
    if matches!(
        config.get_channel_binding(),
        tokio_postgres::config::ChannelBinding::Require
    ) && message.contains("server did not use channel binding")
    {
        message.push_str(
            " (data_source_properties 'channel_binding': tokio-postgres binds no login, over the \
             TLS Ekbatan gives it (tokio-postgres-rustls) or without TLS, so a login that must be \
             bound is refused)",
        );
    }
    message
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
    // One file, as libpq reads one: PGPASSFILE when set and not empty, `~/.pgpass` only without
    // it, even when PGPASSFILE's file has no line for this server.
    let file = match std::env::var_os("PGPASSFILE").filter(|file| !file.is_empty()) {
        Some(file) => PathBuf::from(file),
        None => std::env::home_dir()?.join(".pgpass"),
    };
    pgpass_in(&file, [&host, &port, database, &user])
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
            "data_source_properties '{name}' must be letters, digits and underscores"
        )))
    }
}

fn parse<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, Error> {
    value.parse().map_err(|_| {
        Error::Config(format!(
            "data_source_properties '{name}' has a value that can't be read"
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
                    Error::Config(
                        "data_source_properties 'sslcert' can't be read as PEM".to_owned(),
                    )
                })?;
            let key = PrivateKeyDer::from_pem_file(&key).map_err(|_| {
                // An encrypted key is PEM too; what can't be read is the encryption (rustls
                // reads no encrypted key), so say that, and how to get a plain one.
                if std::fs::read_to_string(&key).is_ok_and(|text| text.contains("ENCRYPTED")) {
                    Error::Config(
                        "data_source_properties 'sslkey' is an encrypted key, which Ekbatan \
                         can't read: decrypt it into a file of its own (openssl pkey -in \
                         <key> -out <new key>) and name that one"
                            .to_owned(),
                    )
                } else {
                    Error::Config("data_source_properties 'sslkey' can't be read as PEM".to_owned())
                }
            })?;
            Ok(Some((certs, key)))
        }
        _ => Err(Error::Config(
            "data_source_properties 'sslcert' and 'sslkey' go together".to_owned(),
        )),
    }
}

/// rustls's *ring* provider. rustls 0.23.48 marks it deprecated, as it has no post-quantum key
/// exchange; aws-lc-rs, the provider that has one, is a C library to build, so the switch is
/// left to a decision of its own (DECISIONS-TO-REVIEW, "The audit's items"). Until then an app
/// that resolves rustls 0.23.48 or later sees no warning from here.
#[allow(deprecated)]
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
                                "data_source_properties 'sslrootcert' can't be read as PEM"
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
            assert_eq!(crate::config::with_query(url, &settings), expected);
        }
        assert_eq!(
            crate::config::with_query("mysql://db/app", &[]),
            "mysql://db/app"
        );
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
            let Target::Postgres { hosts, tls, .. } = postgres(&config).unwrap() else {
                panic!("a PostgreSQL target");
            };
            let [PostgresHost { config: pg, .. }] = &hosts[..] else {
                panic!("one host");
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
            let Target::Postgres { hosts, tls, .. } = postgres(&config).unwrap() else {
                panic!("a PostgreSQL target");
            };
            assert_eq!(tls.is_none(), *mode == "disable", "{mode}");
            assert_eq!(hosts[0].config.get_application_name(), Some("x"));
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

    /// The configs tokio-postgres is given for `url` and `properties`, one for each host.
    fn pg_targets(url: &str, properties: &[(&str, &str)]) -> Result<Vec<PostgresHost>, String> {
        let mut config = DataSourceConfig::new(Dialect::Postgres, url, 1);
        config.data_source_properties = properties
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect();
        config.validate().map_err(|e| e.to_string())?;
        match postgres(&config).map_err(|e| e.to_string())? {
            Target::Postgres { hosts, .. } => Ok(hosts),
            _ => panic!("a PostgreSQL target"),
        }
    }

    /// The config of the one host `url` and `properties` name.
    fn pg_target(url: &str, properties: &[(&str, &str)]) -> tokio_postgres::Config {
        let mut hosts = pg_targets(url, properties).unwrap();
        assert_eq!(hosts.len(), 1, "one host");
        hosts.remove(0).config
    }

    /// The hosts tried, in order, each from a config naming that host alone: `host:port`, with
    /// the address when one is given, `db1 (10.0.0.5):5432`.
    fn pg_hosts(url: &str, properties: &[(&str, &str)]) -> Vec<String> {
        use tokio_postgres::config::Host;
        pg_targets(url, properties)
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(i, host)| {
                assert_eq!(host.position, i + 1);
                let pg = &host.config;
                let (hosts, ports) = (pg.get_hosts(), pg.get_ports());
                assert_eq!((hosts.len(), ports.len()), (1, 1));
                let name = match &hosts[0] {
                    Host::Tcp(name) if name.contains(':') => format!("[{name}]"),
                    Host::Tcp(name) => name.clone(),
                    Host::Unix(path) => path.display().to_string(),
                };
                match pg.get_hostaddrs() {
                    [] => format!("{name}:{}", ports[0]),
                    [address] => format!("{name} ({address}):{}", ports[0]),
                    more => panic!("{} addresses", more.len()),
                }
            })
            .collect()
    }

    /// A property's `host`, `port` or `hostaddr` replaces the URL's, as libpq reads them and as
    /// every other property wins: tokio-postgres alone would add it as a second host, tried after
    /// the URL's (or, a second port, refuse to connect).
    #[test]
    fn a_propertys_host_port_and_hostaddr_replace_the_urls() {
        use std::net::{IpAddr, Ipv4Addr};
        use tokio_postgres::config::Host;
        let tcp = |host: &str| vec![Host::Tcp(host.to_owned())];
        let pg = pg_target("postgres://db:5433/app", &[("host", "db2")]);
        assert_eq!(
            (pg.get_hosts(), pg.get_ports(), pg.get_dbname()),
            (&tcp("db2")[..], &[5433][..], Some("app"))
        );
        let pg = pg_target("postgres://db/app", &[("port", "6543")]);
        assert_eq!(
            (pg.get_hosts(), pg.get_ports()),
            (&tcp("db")[..], &[6543][..])
        );
        let pg = pg_target(
            "postgres://db:5433/app?application_name=x",
            &[("port", "6543"), ("host", "db2"), ("dbname", "other")],
        );
        assert_eq!(
            (pg.get_hosts(), pg.get_ports(), pg.get_dbname()),
            (&tcp("db2")[..], &[6543][..], Some("other"))
        );
        assert_eq!(pg.get_application_name(), Some("x"));
        let pg = pg_target("postgres://[::1]:5433/app", &[("host", "db2")]);
        assert_eq!(
            (pg.get_hosts(), pg.get_ports()),
            (&tcp("db2")[..], &[5433][..])
        );
        let pg = pg_target("postgres://[::1]:5433/app", &[("port", "1")]);
        assert_eq!(
            (pg.get_hosts(), pg.get_ports()),
            (&tcp("::1")[..], &[1][..])
        );
        // A Unix socket's folder, as libpq names one.
        let pg = pg_target("postgres://db/app", &[("host", "/var/run/postgresql")]);
        assert_eq!(pg.get_hosts(), [Host::Unix("/var/run/postgresql".into())]);
        let pg = pg_target(
            "postgres://db/app?hostaddr=10.0.0.1",
            &[("hostaddr", "127.0.0.1")],
        );
        assert_eq!(pg.get_hostaddrs(), [IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        assert_eq!(pg.get_hosts(), tcp("db"));
        // No `host` or `port` among the properties: the URL as written.
        let pg = pg_target("postgres://db:5433/app", &[("dbname", "other")]);
        assert_eq!(
            (pg.get_hosts(), pg.get_ports(), pg.get_dbname()),
            (&tcp("db")[..], &[5433][..], Some("other"))
        );
        assert_eq!(
            postgres_url("postgres://@db:5433/app?x=1#f", &[("host", "db2")]),
            "postgres:///app?port=5433&x=1&host=db2#f"
        );
        // Several hosts in a property, as libpq lists them: each tried in turn.
        assert_eq!(
            pg_hosts("postgres://db:5433/app", &[("host", "a,b,c")]),
            ["a:5433", "b:5433", "c:5433"]
        );
        assert_eq!(
            pg_hosts("postgres://db/app", &[("host", "a,b"), ("port", "1,2")]),
            ["a:1", "b:2"]
        );
        // An address of several hosts moves whole, each with its port.
        assert_eq!(
            postgres_url("postgres://db:5433,db2/app", &[("host", "a")]),
            "postgres:///app?port=5433,5432&host=a"
        );
        assert_eq!(
            postgres_url("postgres://db:5433,[::1]/app", &[("port", "1")]),
            "postgres:///app?host=db&host=%3A%3A1&port=1"
        );
    }

    /// The same in a libpq `key=value` connection string given as the URL.
    #[test]
    fn a_propertys_host_replaces_a_connection_strings() {
        use tokio_postgres::config::Host;
        let pg = pg_target(
            "host=db port = 5433 dbname='my app' options='-c a=\\'b c\\''",
            &[("host", "db2"), ("target_session_attrs", "read-write")],
        );
        assert_eq!(pg.get_hosts(), [Host::Tcp("db2".to_owned())]);
        assert_eq!(pg.get_ports(), [5433]);
        assert_eq!(pg.get_dbname(), Some("my app"));
        assert_eq!(pg.get_options(), Some("-c a='b c'"));
        assert_eq!(
            crate::config::conninfo_pieces("a=1  b = 'x y'\tc=d\\ e"),
            Some(vec![("a", "a=1"), ("b", "b = 'x y'"), ("c", "c=d\\ e")])
        );
        for unreadable in ["a", "a=", "a='open", "=1"] {
            assert_eq!(
                crate::config::conninfo_pieces(unreadable),
                None,
                "{unreadable}"
            );
        }
    }

    /// Several hosts in a URL, a `key=value` string or a URL's `host=`: each is tried with a
    /// config of its own, naming that host alone with its port (the one written for it, else
    /// the first) and its address, every other setting shared. tokio-postgres's rules for the
    /// lists stay: one port for every host or one for each, one address for each host.
    #[test]
    fn several_hosts_each_get_a_config_of_their_own() {
        use tokio_postgres::config::TargetSessionAttrs;
        for (url, expected) in [
            (
                "postgres://h1:5432,h2:5433/app?application_name=x",
                &["h1:5432", "h2:5433"][..],
            ),
            (
                "postgresql://h1,[::1]:5433/app?application_name=x",
                &["h1:5432", "[::1]:5433"],
            ),
            (
                "host=h1,h2 port=5432,5433 dbname=app application_name=x",
                &["h1:5432", "h2:5433"],
            ),
            (
                "host=h1,h2 port=6000 dbname=app application_name=x",
                &["h1:6000", "h2:6000"],
            ),
            // A URL's `host=` lists hosts as libpq reads it (tokio-postgres alone took one host
            // named `h1,h2`).
            (
                "postgres:///app?host=h1,h2&port=1,2&application_name=x",
                &["h1:1", "h2:2"],
            ),
            (
                "host=a,b hostaddr=10.0.0.1,10.0.0.2 dbname=app application_name=x",
                &["a (10.0.0.1):5432", "b (10.0.0.2):5432"],
            ),
        ] {
            assert_eq!(pg_hosts(url, &[]), expected, "{url}");
            for host in pg_targets(url, &[]).unwrap() {
                assert_eq!(host.config.get_dbname(), Some("app"), "{url}");
                assert_eq!(host.config.get_application_name(), Some("x"), "{url}");
            }
        }
        // A property reaches every host's config.
        for host in pg_targets(
            "postgres://h1,h2/app",
            &[("target_session_attrs", "read-write")],
        )
        .unwrap()
        {
            assert_eq!(
                host.config.get_target_session_attrs(),
                TargetSessionAttrs::ReadWrite
            );
        }
        // `load_balance_hosts=random`: the hosts are tried in a random order.
        let random = |url: &str| {
            let config = DataSourceConfig::new(Dialect::Postgres, url, 1);
            matches!(
                postgres(&config).unwrap(),
                Target::Postgres { random: true, .. }
            )
        };
        assert!(random("postgres://h1,h2/app?load_balance_hosts=random"));
        assert!(!random("postgres://h1,h2/app"));
    }

    /// tokio-postgres ends a login at the first `@` anywhere in a URL: given
    /// `?application_name=me@work` as it is, it read a user `db/app?application_name=me` and
    /// went to a host `work`. libpq and Java's driver read the `@` as part of the value. It goes
    /// to tokio-postgres as `%40`, which it reads back as `@`.
    #[test]
    fn an_at_after_the_host_is_no_login() {
        use tokio_postgres::config::Host;
        let pg = pg_target(
            "postgres://db/my@app?application_name=me@work&options=-c%20a%3D1",
            &[],
        );
        assert_eq!(pg.get_hosts(), [Host::Tcp("db".to_owned())]);
        assert_eq!(pg.get_dbname(), Some("my@app"));
        assert_eq!(pg.get_application_name(), Some("me@work"));
        assert!(
            pg.get_user().is_none_or(|user| !user.contains('/')),
            "{:?}",
            pg.get_user()
        );
    }

    /// Lists tokio-postgres refuses (one port for every host or one for each, one address for
    /// each host) go to it whole: it refuses them when connecting, with its own message, as it
    /// did before each host was tried on its own.
    #[tokio::test]
    async fn lists_the_driver_refuses_reach_it_whole() {
        for (url, expected) in [
            ("host=a,b port=1,2,3", "invalid number of ports"),
            (
                "host=a,b hostaddr=10.0.0.1",
                "number of hosts (2) is different from number of hostaddrs (1)",
            ),
        ] {
            let hosts = pg_targets(url, &[]).unwrap();
            let [PostgresHost { config, .. }] = &hosts[..] else {
                panic!("one config: {url}");
            };
            assert_eq!(config.get_hosts().len(), 2, "{url}");
            let refused = config
                .connect(tokio_postgres::NoTls)
                .await
                .err()
                .expect("refused");
            let cause = std::error::Error::source(&refused).map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(expected), "{refused:?}");
        }
    }

    /// A `key=value` string tokio-postgres stops reading partway (at a word with no name): its
    /// hosts can't be taken out of the other settings, so it goes to tokio-postgres whole, as
    /// before, each host once.
    #[test]
    fn a_string_read_partly_goes_whole() {
        let hosts = pg_targets("host=a,b port=1,2 dbname=app =x", &[]).unwrap();
        let [PostgresHost { config, .. }] = &hosts[..] else {
            panic!("one config");
        };
        assert_eq!(config.get_hosts().len(), 2);
        assert_eq!(config.get_ports(), [1, 2]);
        assert_eq!(config.get_dbname(), Some("app"));
    }

    /// `load_balance_hosts=random`'s order: every order of three hosts comes up.
    #[test]
    fn a_random_order_is_any_order() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..1000 {
            let mut hosts = [1, 2, 3];
            shuffle(&mut hosts);
            seen.insert(hosts);
        }
        assert_eq!(seen.len(), 6, "{seen:?}");
    }

    fn mysql_target(url: &str, properties: &[(&str, &str)]) -> mysql_async::Opts {
        let mut config = DataSourceConfig::new(Dialect::MySql, url, 1);
        config.data_source_properties = properties
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect();
        config.validate().unwrap();
        one_host(mysql(&config, Role::Writes).unwrap()).0
    }

    /// The options of a MySQL target of one host, and its fallback without TLS.
    fn one_host(target: Target) -> (mysql_async::Opts, Option<mysql_async::Opts>) {
        let Target::MySql { mut hosts, .. } = target else {
            panic!("a MySQL target");
        };
        assert_eq!(hosts.len(), 1);
        let host = hosts.remove(0);
        (host.options, host.plain)
    }

    /// A MariaDB config's `mariadb://` URL reaches mysql_async, which reads `mysql://` alone, as
    /// the same address, with the same settings: as the driver's own `mysql://` does.
    #[test]
    fn a_mariadb_url_reaches_mysql_async_as_its_own() {
        for url in [
            "mariadb://db.internal:3307/app?stmt_cache_size=64",
            "mysql://db.internal:3307/app?stmt_cache_size=64",
        ] {
            let config = DataSourceConfig::new(Dialect::MariaDb, url, 1);
            config.validate().unwrap();
            let (options, _) = one_host(mysql(&config, Role::Writes).unwrap());
            assert_eq!(options.ip_or_hostname(), "db.internal", "{url}");
            assert_eq!(options.tcp_port(), 3307, "{url}");
            assert_eq!(options.db_name(), Some("app"), "{url}");
            assert_eq!(options.stmt_cache_size(), 64, "{url}");
        }
    }

    /// Where Ekbatan sets something itself, a setting the config gives mysql_async wins:
    /// `stmt_cache_size`, `client_found_rows`, `prefer_socket` beside a `socket`, and TLS by
    /// mysql_async's own switches, which Ekbatan's default `preferred` does not replace.
    #[test]
    fn mysql_async_settings_win_over_ekbatans_own() {
        let defaults = mysql_target("mysql://db/app", &[]);
        assert_eq!(defaults.stmt_cache_size(), 0);
        assert!(defaults.client_found_rows());
        assert!(defaults.ssl_opts().unwrap().accept_invalid_certs());
        let given = mysql_target(
            "mysql://db/app?client_found_rows=false",
            &[("stmt_cache_size", "64")],
        );
        assert_eq!(given.stmt_cache_size(), 64);
        assert!(!given.client_found_rows());
        let socket = mysql_target(
            "mysql://db/app",
            &[("socket", "/tmp/mysql.sock"), ("prefer_socket", "false")],
        );
        assert_eq!(socket.socket(), Some("/tmp/mysql.sock"));
        assert!(!socket.prefer_socket());

        // mysql_async's switches: TLS as mysql_async reads them, `sslca` added; no fallback to
        // plain.
        let config = |properties: &[(&str, &str)]| {
            let mut config = DataSourceConfig::new(Dialect::MySql, "mysql://db/app", 1);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            mysql(&config, Role::Writes).unwrap()
        };
        let (options, plain) = one_host(config(&[
            ("require_ssl", "true"),
            ("verify_identity", "false"),
            ("sslca", "/ca.pem"),
        ]));
        let tls = options.ssl_opts().unwrap();
        assert!(!tls.accept_invalid_certs() && tls.skip_domain_validation());
        assert_eq!(tls.root_certs().len(), 1);
        assert!(plain.is_none());
        let (options, plain) = one_host(config(&[("require_ssl", "false")]));
        assert!(options.ssl_opts().is_none() && plain.is_none());
        let (options, _) = one_host(config(&[("verify_ca", "false")]));
        assert!(options.ssl_opts().is_none());
        // `built_in_roots` goes with Ekbatan's sslmode too.
        let (options, _) = one_host(config(&[
            ("sslmode", "verify_identity"),
            ("built_in_roots", "false"),
        ]));
        let tls = options.ssl_opts().unwrap();
        assert!(tls.disable_built_in_roots() && !tls.accept_invalid_certs());
    }

    /// A wait for a connection that runs out names the setting and the wait, as a connect that
    /// runs out names `connect_timeout`; less than a second is shown as such. A server that takes
    /// the connection and never answers holds the connect, so the wait runs out.
    #[tokio::test]
    async fn a_wait_that_runs_out_names_pool_timeout() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port();
        let holder = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = silent.accept().await {
                held.push(socket);
            }
        });
        let mut config = DataSourceConfig::new(
            Dialect::Postgres,
            format!("postgres://127.0.0.1:{port}/x"),
            1,
        );
        config.username = Some("app".to_owned());
        config.pool_timeout = Some(Duration::from_millis(300));
        let started = Instant::now();
        let refused = diesel_pool(&config, Role::Writes)
            .unwrap()
            .get()
            .await
            .err()
            .map(|e| e.to_string());
        let took = started.elapsed();
        holder.abort();
        assert_eq!(
            refused.as_deref(),
            Some(
                "no database connection: timed out waiting for a connection from the pool after \
                 300ms (pool_timeout)"
            )
        );
        assert!(took >= Duration::from_millis(300), "{took:?}");
    }

    /// `connect_timeout`: the property's, else the URL's own, which libpq reads there too (tokio-
    /// postgres read the URL's as a limit on reaching the server alone). A property wins, `0` (no
    /// limit) too; zero or less in the URL is no limit, as with libpq. The hosts' configs carry
    /// none for tokio-postgres: Ekbatan's own timer bounds each try.
    #[test]
    fn connect_timeout_is_the_propertys_else_the_urls() {
        for (url, properties, expected) in [
            ("postgres://h1,h2/app?connect_timeout=7", &[][..], Some(7)),
            ("host=h1,h2 dbname=app connect_timeout=7", &[], Some(7)),
            (
                "postgres://h1/app?connect_timeout=7",
                &[("connect_timeout", "3")],
                Some(3),
            ),
            (
                "postgres://h1/app?connect_timeout=7",
                &[("connect_timeout", "0")],
                None,
            ),
            ("postgres://h1/app?connect_timeout=0", &[], None),
            ("postgres://h1/app?connect_timeout=-1", &[], None),
            ("postgres://h1/app", &[("connect_timeout", "4")], Some(4)),
            ("postgres://h1/app", &[], None),
        ] {
            let mut config = DataSourceConfig::new(Dialect::Postgres, url, 1);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            let setup = Setup::from_config(&config, Role::Writes).unwrap();
            assert_eq!(
                setup.connect_timeout,
                expected.map(Duration::from_secs),
                "{url} {properties:?}"
            );
            let Target::Postgres { hosts, .. } = &setup.target else {
                panic!("a PostgreSQL target");
            };
            for host in hosts {
                assert_eq!(host.config.get_connect_timeout(), None, "{url}");
            }
        }
    }

    /// The message of a walk that found no connection: one try alone is the driver's own
    /// message; else each try's reason, a host by its place as written, an address by its place
    /// among its name's. A walk a server ended says so, and how many hosts it left untried.
    #[test]
    fn a_walk_without_a_connection_gives_each_trys_reason() {
        let t = |host, address, reason: &str| Tried {
            host,
            address,
            reason: reason.to_owned(),
        };
        assert_eq!(
            walk_failed(&[t(1, None, "refused")], 1, 0, Rules::Libpq),
            "refused"
        );
        assert_eq!(
            walk_failed(
                &[
                    t(1, None, "refused"),
                    t(2, None, "no address"),
                    t(3, None, "timed out")
                ],
                3,
                0,
                Rules::Libpq
            ),
            "connecting failed on each of the 3 hosts, tried in turn: host 1 - refused; host 2 - \
             no address; host 3 - timed out"
        );
        assert_eq!(
            walk_failed(
                &[
                    t(1, Some((1, 2)), "timed out"),
                    t(1, Some((2, 2)), "refused")
                ],
                1,
                0,
                Rules::Libpq
            ),
            "connecting failed on the host's addresses, tried in turn: address 1 of 2 - timed \
             out; address 2 of 2 - refused"
        );
        assert_eq!(
            walk_failed(
                &[t(1, None, "db error: FATAL: too many")],
                3,
                2,
                Rules::Libpq
            ),
            "connecting stopped at host 1: its server was reached but the connection failed, \
             so the 2 hosts after it were not tried (as with libpq): host 1 - db error: FATAL: \
             too many"
        );
        assert_eq!(
            walk_failed(
                &[
                    t(1, None, "refused"),
                    t(2, Some((1, 2)), "db error: FATAL: no such database")
                ],
                3,
                1,
                Rules::Libpq
            ),
            "connecting stopped at host 2: its server was reached but the connection failed, \
             so the host after it was not tried (as with libpq): host 1 - refused; host 2, \
             address 1 of 2 - db error: FATAL: no such database"
        );
    }

    /// A fake PostgreSQL server at `address` (port 0: any), counting the connections it takes.
    /// With a reply, it says "no" to TLS, reads the startup message and answers a FATAL error
    /// with that SQLSTATE and message; without one it never answers.
    async fn fake_server(
        address: std::net::SocketAddr,
        reply: Option<(&'static str, &'static str)>,
    ) -> std::io::Result<(
        u16,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    )> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(address).await?;
        let port = listener.local_addr()?.port();
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = seen.clone();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let Some((code, message)) = reply else {
                    held.push(socket);
                    continue;
                };
                tokio::spawn(async move {
                    loop {
                        let mut head = [0u8; 8];
                        if socket.read_exact(&mut head).await.is_err() {
                            return;
                        }
                        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
                        let request = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
                        // A request for TLS (80877103) or GSS encryption (80877104): "no".
                        if request == 80877103 || request == 80877104 {
                            if socket.write_all(b"N").await.is_err() {
                                return;
                            }
                            continue;
                        }
                        let mut rest = vec![0u8; (length as usize).saturating_sub(8)];
                        if socket.read_exact(&mut rest).await.is_err() {
                            return;
                        }
                        break;
                    }
                    let body = format!("SFATAL\0VFATAL\0C{code}\0M{message}\0\0");
                    let mut out = vec![b'E'];
                    out.extend((body.len() as u32 + 4).to_be_bytes());
                    out.extend(body.as_bytes());
                    let _ = socket.write_all(&out).await;
                });
            }
        });
        Ok((port, seen, server))
    }

    /// A server reached where the connection then fails ends the walk there, as libpq's does -
    /// a wrong password, no such database, too many clients, no TLS where TLS is required - the
    /// host after it never tried. One starting up (57P03) sends the walk on to the next host,
    /// as libpq's.
    #[tokio::test]
    async fn the_walk_ends_at_a_server_where_the_connection_fails() {
        let any = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let (next, seen, next_server) = fake_server(any, None).await.unwrap();
        for (code, message, tls, stops) in [
            (
                "28P01",
                "password authentication failed for user \"app\"",
                "prefer",
                true,
            ),
            ("3D000", "database \"x\" does not exist", "prefer", true),
            ("53300", "sorry, too many clients already", "disable", true),
            (
                "57P03",
                "the database system is starting up",
                "prefer",
                false,
            ),
            // The server says "no" to TLS, which `require` must have.
            (
                "57P03",
                "the database system is starting up",
                "require",
                true,
            ),
        ] {
            let (first, _, first_server) = fake_server(any, Some((code, message))).await.unwrap();
            let before = seen.load(Ordering::SeqCst);
            let mut config = DataSourceConfig::new(
                Dialect::Postgres,
                format!("postgres://127.0.0.1:{first},127.0.0.1:{next}/x"),
                1,
            );
            config.username = Some("app".to_owned());
            config.data_source_properties = vec![
                ("connect_timeout".to_owned(), "1".to_owned()),
                ("sslmode".to_owned(), tls.to_owned()),
            ];
            let failed = driver_connection(&config).await.err().unwrap().to_string();
            let next_tried = seen.load(Ordering::SeqCst) > before;
            first_server.abort();
            if stops {
                assert!(
                    !next_tried,
                    "{code}, sslmode={tls}: the next host was tried"
                );
                let reason = match tls {
                    "require" => {
                        "error performing TLS handshake: server does not support TLS".to_owned()
                    }
                    _ => format!("db error: FATAL: {message}"),
                };
                assert_eq!(
                    failed,
                    format!(
                        "no database connection: connecting stopped at host 1: its server was \
                         reached but the connection failed, so the host after it was not tried \
                         (as with libpq): host 1 - {reason}"
                    )
                );
            } else {
                assert!(next_tried, "{code}: the next host was not tried");
                assert_eq!(
                    failed,
                    format!(
                        "no database connection: connecting failed on each of the 2 hosts, tried \
                         in turn: host 1 - db error: FATAL: {message}; host 2 - connecting timed \
                         out after 1s (connect_timeout)"
                    )
                );
            }
        }
        next_server.abort();
    }

    /// A host name's addresses are each tried, each with its own `connect_timeout`, as libpq
    /// tries them: `localhost`'s first address takes the connection and never answers, so after
    /// its own second the next address is tried (here a server starting up). A timer for the
    /// whole name ran out on the first address, and the next was never tried.
    #[tokio::test]
    async fn each_address_of_a_name_gets_its_own_try() {
        let addresses: Vec<std::net::IpAddr> = tokio::net::lookup_host(("localhost", 0))
            .await
            .unwrap()
            .map(|address| address.ip())
            .collect();
        assert!(
            addresses.len() >= 2,
            "localhost has one address here ({addresses:?}): this test needs two"
        );
        // The same port on both addresses: a few tries, in case another program holds it.
        let mut servers = None;
        for _ in 0..20 {
            let (port, _, silent) = fake_server((addresses[0], 0).into(), None).await.unwrap();
            match fake_server(
                (addresses[1], port).into(),
                Some(("57P03", "the database system is starting up")),
            )
            .await
            {
                Ok((_, seen, starting)) => {
                    servers = Some((port, silent, seen, starting));
                    break;
                }
                Err(_) => silent.abort(),
            }
        }
        let (port, silent, seen, starting) = servers.expect("one port free on both addresses");
        let mut config = DataSourceConfig::new(
            Dialect::Postgres,
            format!("postgres://localhost:{port}/x"),
            1,
        );
        config.username = Some("app".to_owned());
        config.data_source_properties = vec![("connect_timeout".to_owned(), "1".to_owned())];
        let started = Instant::now();
        let failed = driver_connection(&config).await.err().unwrap().to_string();
        let took = started.elapsed();
        silent.abort();
        starting.abort();
        assert_eq!(seen.load(Ordering::SeqCst), 1, "{failed}");
        let count = addresses.len();
        assert_eq!(
            failed,
            format!(
                "no database connection: connecting failed on the host's addresses, tried in \
                 turn: address 1 of {count} - connecting timed out after 1s (connect_timeout); \
                 address 2 of {count} - db error: FATAL: the database system is starting up"
            )
        );
        assert!(
            took >= Duration::from_millis(900) && took < Duration::from_secs(5),
            "{took:?}"
        );
    }

    /// A MySQL URL's hosts, each in a URL of its own with the rest of the URL, as Ekbatan's check
    /// of the URL reads the host part (Java's reading): a MySQL host setting in parentheses is one
    /// host however many commas it holds; an empty host goes to mysql_async as it is.
    #[test]
    fn a_mysql_url_is_split_into_one_url_for_each_host() {
        for (url, expected) in [
            (
                "mysql://h1:3306,h2/db?x=1",
                &["mysql://h1:3306/db?x=1", "mysql://h2/db?x=1"][..],
            ),
            (
                "mariadb://db1.internal,[::1]:3307/app#end",
                &[
                    "mariadb://db1.internal/app#end",
                    "mariadb://[::1]:3307/app#end",
                ],
            ),
            (
                "mysql://h1,h2,h3",
                &["mysql://h1", "mysql://h2", "mysql://h3"],
            ),
            ("mysql://h1,/db", &["mysql://h1/db", "mysql:///db"]),
            (
                "mysql://db.internal:3306/app",
                &["mysql://db.internal:3306/app"],
            ),
            ("mysql://(host=a,port=1)/x", &["mysql://(host=a,port=1)/x"]),
        ] {
            assert_eq!(mysql_host_urls(url), expected, "{url}");
        }
    }

    /// A MySQL target has a host for each written, in order, each with its own options: a name
    /// is looked up by the walk (its addresses each tried, the name kept for the certificate
    /// check), an address is tried as written. A pool that writes, over several hosts, passes over
    /// a server that only reads; a replica's pool and a pool of one host don't check, and
    /// `target_session_attrs` says otherwise either way.
    #[test]
    fn a_mysql_target_has_each_hosts_own_options() {
        let target = |url: &str, properties: &[(&str, &str)], role: Role| {
            let mut config = DataSourceConfig::new(Dialect::MariaDb, url, 1);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            config.validate()?;
            mysql(&config, role)
        };
        let two = "mariadb://db1.internal:3307,127.0.0.1/app?stmt_cache_size=64";
        let Target::MySql { hosts, writes, .. } =
            target(two, &[("sslmode", "verify_identity")], Role::Writes).unwrap()
        else {
            panic!("a MySQL target");
        };
        assert!(writes);
        assert_eq!(hosts.len(), 2);
        let (first, second) = (&hosts[0], &hosts[1]);
        assert_eq!((first.position, second.position), (1, 2));
        assert_eq!(first.name, Some(("db1.internal".to_owned(), 3307)));
        assert_eq!(second.name, None);
        for (host, address, port) in [(first, "db1.internal", 3307), (second, "127.0.0.1", 3306)] {
            assert_eq!(host.options.ip_or_hostname(), address);
            assert_eq!(host.options.tcp_port(), port);
            assert_eq!(host.options.db_name(), Some("app"));
            assert_eq!(host.options.stmt_cache_size(), 64);
            assert!(!host.options.ssl_opts().unwrap().skip_domain_validation());
        }
        // A try at one of the name's addresses: that address, the name kept for the check.
        let one = first.at(Some([10, 0, 0, 7].into()));
        assert_eq!(one.options.ip_or_hostname(), "db1.internal");
        assert_eq!(
            one.options.resolved_ips(),
            &Some(vec![[10, 0, 0, 7].into()])
        );
        assert_eq!(first.at(None).options.resolved_ips(), &None);

        let writes = |url: &str, properties: &[(&str, &str)], role: Role| match target(
            url, properties, role,
        ) {
            Ok(Target::MySql { writes, .. }) => Ok(writes),
            Ok(_) => panic!("a MySQL target"),
            Err(e) => Err(e.to_string()),
        };
        let one = "mysql://db1.internal/app";
        assert_eq!(writes(two, &[], Role::Reads), Ok(false));
        assert_eq!(writes(one, &[], Role::Writes), Ok(false));
        let any = [("target_session_attrs", "any")];
        let read_write = [("target_session_attrs", "read-write")];
        assert_eq!(writes(two, &any, Role::Writes), Ok(false));
        assert_eq!(writes(one, &read_write, Role::Writes), Ok(true));
        assert_eq!(writes(two, &read_write, Role::Reads), Ok(true));
        let refused = writes(two, &[("target_session_attrs", "read-only")], Role::Writes);
        assert_eq!(
            refused,
            Err(
                "invalid configuration: data_source_properties 'target_session_attrs' must be \
                 any or read-write on MySQL and MariaDB"
                    .to_owned()
            )
        );
    }

    /// Where the walk over MySQL's hosts goes after each kind of failure, as Java's drivers go
    /// when they fail over: a server not reached, the name's next address; reached and failing
    /// before it answered the login, the next host; a server's "not now" (class 08, offline mode),
    /// the next host, its state taken from its code when it came without one; any other answer,
    /// nowhere.
    #[test]
    fn where_the_mysql_walk_goes_after_each_failure() {
        let server = |code: u16, state: &str| {
            mysql_async::Error::Server(mysql_async::ServerError {
                code,
                message: "m".to_owned(),
                state: state.to_owned(),
            })
        };
        let io = |kind: std::io::ErrorKind| {
            mysql_async::Error::Io(mysql_async::IoError::Io(std::io::Error::from(kind)))
        };
        for (error, expected) in [
            // Too many connections: during the login (08004), in place of the greeting (none).
            (server(1040, "08004"), Next::Host),
            (server(1040, "HY000"), Next::Host),
            // Shutting down, unknown to the server's table of states but class 08 here.
            (server(1053, "08S01"), Next::Host),
            (server(1053, "HY000"), Next::Host),
            (server(1251, "08004"), Next::Host),
            (server(3032, "HY000"), Next::Host),
            // The login turned down: a wrong password, no such database, the host not allowed or
            // blocked, the account locked.
            (server(1045, "28000"), Next::Stop),
            (server(1049, "42000"), Next::Stop),
            (server(1130, "HY000"), Next::Stop),
            (server(1129, "HY000"), Next::Stop),
            (server(3118, "HY000"), Next::Stop),
            // A state of its own wins over the code's.
            (server(1040, "42000"), Next::Stop),
            (io(std::io::ErrorKind::ConnectionRefused), Next::Address),
            (io(std::io::ErrorKind::HostUnreachable), Next::Address),
            (io(std::io::ErrorKind::NetworkUnreachable), Next::Address),
            (io(std::io::ErrorKind::AddrNotAvailable), Next::Address),
            (io(std::io::ErrorKind::UnexpectedEof), Next::Host),
            (io(std::io::ErrorKind::ConnectionReset), Next::Host),
            (
                mysql_async::Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer),
                Next::Host,
            ),
        ] {
            assert_eq!(next_after_mysql(&error), expected, "{error}");
        }
    }

    /// What a fake MySQL server answers each connection.
    #[derive(Clone, Copy, Debug)]
    enum MysqlReply {
        /// Never answers.
        Silent,
        /// An error in place of the greeting, without a state, as a real server sends one when
        /// every slot is taken.
        InPlaceOfGreeting(u16, &'static str),
        /// A greeting that offers no TLS, then, after the login, this error and its state.
        AfterLogin(u16, &'static str, &'static str),
    }

    /// A MySQL packet: its length, its sequence number, `payload`.
    fn mysql_packet(sequence: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = (payload.len() as u32).to_le_bytes()[..3].to_vec();
        out.push(sequence);
        out.extend(payload);
        out
    }

    /// A fake MySQL server at `address` (port 0: any) that answers each connection as `reply`
    /// says, counting the connections it takes.
    async fn fake_mysql(
        address: std::net::SocketAddr,
        reply: MysqlReply,
    ) -> std::io::Result<(
        u16,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    )> {
        use std::sync::atomic::Ordering;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(address).await?;
        let port = listener.local_addr()?.port();
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = seen.clone();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                match reply {
                    MysqlReply::Silent => held.push(socket),
                    MysqlReply::InPlaceOfGreeting(code, message) => {
                        let mut error = vec![0xff];
                        error.extend(code.to_le_bytes());
                        error.extend(message.as_bytes());
                        let _ = socket.write_all(&mysql_packet(0, &error)).await;
                    }
                    MysqlReply::AfterLogin(code, state, message) => {
                        tokio::spawn(async move {
                            // Protocol 10, mysql_native_password; no CLIENT_SSL: no TLS offered.
                            let lower: u16 =
                                0x0001 | 0x0002 | 0x0004 | 0x0008 | 0x0200 | 0x2000 | 0x8000;
                            let upper: u16 = 0x003f;
                            let salt = b"abcdefghijklmnopqrst";
                            let mut greeting = b"\x0a8.4.0-fake\0".to_vec();
                            greeting.extend(7u32.to_le_bytes());
                            greeting.extend(&salt[..8]);
                            greeting.push(0);
                            greeting.extend(lower.to_le_bytes());
                            greeting.push(0xff);
                            greeting.extend(0x0002u16.to_le_bytes());
                            greeting.extend(upper.to_le_bytes());
                            greeting.push(21);
                            greeting.extend([0; 10]);
                            greeting.extend(&salt[8..]);
                            greeting.push(0);
                            greeting.extend(b"mysql_native_password\0");
                            if socket.write_all(&mysql_packet(0, &greeting)).await.is_err() {
                                return;
                            }
                            let mut head = [0u8; 4];
                            if socket.read_exact(&mut head).await.is_err() {
                                return;
                            }
                            let length = u32::from_le_bytes([head[0], head[1], head[2], 0]);
                            let mut login = vec![0u8; length as usize];
                            if socket.read_exact(&mut login).await.is_err() {
                                return;
                            }
                            let mut error = vec![0xff];
                            error.extend(code.to_le_bytes());
                            error.push(b'#');
                            error.extend(state.as_bytes());
                            error.extend(message.as_bytes());
                            let _ = socket.write_all(&mysql_packet(head[3] + 1, &error)).await;
                        });
                    }
                }
            }
        });
        Ok((port, seen, server))
    }

    /// The walk over MySQL's hosts goes where Java's drivers go when they fail over: a server's
    /// "not now" - too many connections, during the login or in place of the greeting; offline
    /// mode - sends it on to the next host; a login turned down ends it there, the host after it
    /// never tried, and the message says so. The migrator's connection and the app's pool alike.
    #[tokio::test]
    async fn the_mysql_walk_goes_where_javas_drivers_go() {
        use std::sync::atomic::Ordering;
        let any = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let (next, seen, next_server) = fake_mysql(any, MysqlReply::Silent).await.unwrap();
        for (reply, reason, stops) in [
            (
                MysqlReply::InPlaceOfGreeting(1040, "Too many connections"),
                "Server error: `ERROR 1040 (HY000): Too many connections'",
                false,
            ),
            (
                MysqlReply::AfterLogin(1040, "08004", "Too many connections"),
                "Server error: `ERROR 1040 (08004): Too many connections'",
                false,
            ),
            (
                MysqlReply::AfterLogin(
                    3032,
                    "HY000",
                    "The server is currently in the offline mode",
                ),
                "Server error: `ERROR 3032 (HY000): The server is currently in the offline mode'",
                false,
            ),
            (
                MysqlReply::AfterLogin(1045, "28000", "Access denied for user 'app'"),
                "Server error: `ERROR 1045 (28000): Access denied for user 'app''",
                true,
            ),
            (
                MysqlReply::AfterLogin(1049, "42000", "Unknown database 'x'"),
                "Server error: `ERROR 1049 (42000): Unknown database 'x''",
                true,
            ),
            (
                MysqlReply::InPlaceOfGreeting(
                    1130,
                    "Host '127.0.0.1' is not allowed to connect to this MySQL server",
                ),
                "Server error: `ERROR 1130 (HY000): Host '127.0.0.1' is not allowed to connect \
                 to this MySQL server'",
                true,
            ),
        ] {
            let (first, _, first_server) = fake_mysql(any, reply).await.unwrap();
            let mut config = DataSourceConfig::new(
                Dialect::MySql,
                format!("mysql://127.0.0.1:{first},127.0.0.1:{next}/x"),
                1,
            );
            config.username = Some("app".to_owned());
            config.password = Some("app-pw".to_owned());
            config.pool_timeout = Some(Duration::from_secs(10));
            config.data_source_properties = vec![
                ("connect_timeout".to_owned(), "1".to_owned()),
                ("sslmode".to_owned(), "disabled".to_owned()),
            ];
            let before = seen.load(Ordering::SeqCst);
            let migrator = driver_connection(&config).await.err().unwrap().to_string();
            let pool = diesel_pool(&config, Role::Writes).unwrap();
            let app = match pool.get().await {
                Ok(_) => panic!("{reply:?}: connected"),
                Err(e) => e.to_string(),
            };
            let next_tried = seen.load(Ordering::SeqCst) > before;
            first_server.abort();
            assert_eq!(next_tried, !stops, "{reply:?}: the next host tried");
            let expected = if stops {
                format!(
                    "connecting stopped at host 1: its server was reached but the connection \
                     failed, so the host after it was not tried: host 1 - {reason}"
                )
            } else {
                format!(
                    "connecting failed on each of the 2 hosts, tried in turn: host 1 - {reason}; \
                     host 2 - connecting timed out after 1s (connect_timeout)"
                )
            };
            for failed in [&migrator, &app] {
                assert!(failed.contains(&expected), "{reply:?}: {failed}");
            }
        }
        next_server.abort();
    }
}
