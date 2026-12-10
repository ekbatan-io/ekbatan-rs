//! Opening Diesel connections and pooling them: the connection settings, TLS included, come from
//! the same `DataSourceConfig` (and `dataSourceProperties`) as sqlx's, with the same meanings.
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
//! `sslca` names a file. No error message repeats a property's value or the password.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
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

use crate::persistence::any_connection::AnyConnection;
use crate::{DataSourceConfig, Dialect, Error};

/// One database's pool of `AnyConnection`s, and the connect errors it has seen. Clones share the
/// pool; `close` closes it for all of them.
#[derive(Clone)]
pub(crate) struct DieselPool {
    pool: Arc<RwLock<Option<Bb8Pool>>>,
    errors: ConnectErrors,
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
        }
}

impl DieselPool {
    fn handle(&self) -> Option<Bb8Pool> {
        self.pool.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A connection: an idle one, or a new one. A failed connect fails the call at once with
    /// the database's reason (a refused certificate, a wrong password), as sqlx did; bb8 itself
    /// would only report a timeout, since it connects in the background and hands connect
    /// errors to its error sink, never to the caller.
    pub(crate) async fn get(&self) -> Result<PooledAnyConnection, Error> {
        let pool = self
            .handle()
            .ok_or_else(|| Error::Pool("the pool is closed".to_owned()))?;
        let mut failures = self.errors.0.count.subscribe();
        tokio::select! {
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
        }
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

/// The pool for `config`. Opens no connection yet; the first use does (as sqlx's
/// `connect_lazy` and Java's Hikari with `initializationFailTimeout = -1`).
pub(crate) fn diesel_pool(config: &DataSourceConfig) -> Result<DieselPool, Error> {
    let setup = Arc::new(Setup::from_config(config)?);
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
    })
}

/// How to open one connection, worked out once from the config.
struct Setup {
    target: Target,
    cache: Option<CacheSize>,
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
        };
        Ok(Setup { target, cache })
    }

    async fn connect(&self) -> Result<AnyConnection, ConnectionError> {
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
                connection
            }
        };
        if let Some(cache) = self.cache {
            connection.set_prepared_statement_cache_size(cache);
        }
        Ok(connection)
    }
}

fn postgres(config: &DataSourceConfig) -> Result<Target, Error> {
    let mut pg: tokio_postgres::Config = config.url.parse().map_err(|_| {
        Error::Config("jdbcUrl is not a PostgreSQL URL tokio-postgres can read".to_owned())
    })?;
    if let Some(username) = &config.username {
        pg.user(username);
    }
    if let Some(password) = &config.password {
        pg.password(password);
    }
    use tokio_postgres::config::SslMode;
    // An `sslmode` written into the URL (`?sslmode=require`) counts, as with sqlx, libpq and
    // Java's driver, and a property wins over it. tokio-postgres has read it already; the mode set
    // below used to replace it with `prefer`, so a URL asking for TLS got a connection that went
    // without it when the server had none.
    let from_url = match pg.get_ssl_mode() {
        SslMode::Disable => "disable",
        SslMode::Require => "require",
        _ => "prefer",
    };
    let (mut mode, mut root, mut cert, mut key) = (from_url.to_owned(), None, None, None);
    for (name, value) in &config.data_source_properties {
        match name.as_str() {
            "sslmode" => mode = value.to_ascii_lowercase(),
            "sslrootcert" => root = Some(PathBuf::from(value)),
            "sslcert" => cert = Some(PathBuf::from(value)),
            "sslkey" => key = Some(PathBuf::from(value)),
            "application_name" => {
                pg.application_name(value);
            }
            _ => {}
        }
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
    Ok(Target::Postgres { config: pg, tls })
}

fn mysql(config: &DataSourceConfig) -> Result<Target, Error> {
    let base = mysql_async::Opts::from_url(&config.url)
        .map_err(|_| Error::Config("jdbcUrl is not a MySQL URL mysql_async can read".to_owned()))?;
    // `client_found_rows`: an UPDATE reports the rows it matched, not only those it changed, as
    // PostgreSQL does, as Java's MySQL and MariaDB drivers do by default, and as diesel-async's
    // own connections do. The scheduler's heartbeat relies on it (it can write the time already
    // there), and every count then means the same on all three databases.
    let mut builder = mysql_async::OptsBuilder::from_opts(base)
        .user(config.username.clone())
        .pass(config.password.clone())
        .client_found_rows(true);
    let (mut mode, mut ca, mut cert, mut key) = ("preferred".to_owned(), None, None, None);
    let (mut charset, mut collation) = (None, None);
    let mut timezone = "+00:00".to_owned();
    for (name, value) in &config.data_source_properties {
        match name.as_str() {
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
    // What sqlx set on every MySQL / MariaDB session, so the two read and write alike:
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
    })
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
