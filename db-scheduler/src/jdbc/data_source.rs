//! Where the repository gets its connections: Java's `javax.sql.DataSource`, here something that
//! lends a diesel-async connection to PostgreSQL, MySQL, MariaDB or SQLite.
//!
//! The repository borrows a connection for each call and gives it back when the call ends; it
//! never keeps one between calls, and never joins a transaction of the caller's (scheduling is
//! not transactional here). [`PooledDataSource`] is the crate's own pool, for use without ekbatan;
//! ekbatan lends its pools through the same trait.
//!
//! Every lent connection must do two things, as the connections diesel-async opens do (its
//! `establish` sets both):
//! - count the rows an `UPDATE` matched, not only the ones it changed (MySQL's and MariaDB's
//!   `CLIENT_FOUND_ROWS`): a heartbeat that writes the time already there still finds its row;
//! - on MySQL and MariaDB, keep the session in UTC if the time columns are `TIMESTAMP` (the
//!   shipped schema uses `DATETIME(6)`, which no session zone moves).

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant as StdInstant};

use diesel_async::pooled_connection::{
    AsyncDieselConnectionManager, PoolError, PoolableConnection,
};
use diesel_async::{AsyncMariadbConnection, AsyncMysqlConnection, AsyncPgConnection};

use super::sqlite::AsyncSqliteConnection;
use futures_util::future::BoxFuture;

use crate::Error;

/// Which database a connection is to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Database {
    Postgresql,
    Mysql,
    Mariadb,
    Sqlite,
}

impl fmt::Display for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Database::Postgresql => "PostgreSQL",
            Database::Mysql => "MySQL",
            Database::Mariadb => "MariaDB",
            Database::Sqlite => "SQLite",
        })
    }
}

/// A borrowed connection to one of the three databases.
pub enum DbConnection<'a> {
    Postgresql(&'a mut AsyncPgConnection),
    Mysql(&'a mut AsyncMysqlConnection),
    Mariadb(&'a mut AsyncMariadbConnection),
    Sqlite(&'a mut AsyncSqliteConnection),
}

impl DbConnection<'_> {
    pub fn database(&self) -> Database {
        match self {
            DbConnection::Postgresql(_) => Database::Postgresql,
            DbConnection::Mysql(_) => Database::Mysql,
            DbConnection::Mariadb(_) => Database::Mariadb,
            DbConnection::Sqlite(_) => Database::Sqlite,
        }
    }

    /// The same connection, borrowed again for a shorter time (to run several statements on it).
    pub fn reborrow(&mut self) -> DbConnection<'_> {
        match self {
            DbConnection::Postgresql(c) => DbConnection::Postgresql(c),
            DbConnection::Mysql(c) => DbConnection::Mysql(c),
            DbConnection::Mariadb(c) => DbConnection::Mariadb(c),
            DbConnection::Sqlite(c) => DbConnection::Sqlite(c),
        }
    }
}

/// A connection a [`DataSource`] lent; it goes back when dropped.
pub trait LentConnection: Send {
    fn get(&mut self) -> DbConnection<'_>;
}

/// Where the repository gets its connections: Java's `javax.sql.DataSource`.
pub trait DataSource: Send + Sync {
    /// A connection, lent until the returned value is dropped.
    fn connection(&self) -> BoxFuture<'_, Result<Box<dyn LentConnection + '_>, Error>>;

    /// The most connections this data source lends at once, if it has such a limit (a pool
    /// does). The scheduler's builder warns when it is no more than the scheduler's threads.
    fn max_connections(&self) -> Option<u32> {
        None
    }
}

impl<D: DataSource + ?Sized> DataSource for Arc<D> {
    fn connection(&self) -> BoxFuture<'_, Result<Box<dyn LentConnection + '_>, Error>> {
        (**self).connection()
    }

    fn max_connections(&self) -> Option<u32> {
        (**self).max_connections()
    }
}

/// A connection given back within this long is lent again without asking the database whether
/// it is still there (Java's HikariCP: half a second); one idle for longer is asked `SELECT 1`
/// first, so a connection the server closed is replaced instead of failing a statement.
const CHECK_AFTER_IDLE: Duration = Duration::from_millis(500);

/// The crate's own pool of connections to one database (bb8 over diesel-async).
pub struct PooledDataSource {
    pool: Pool,
    errors: ConnectErrors,
    max_size: u32,
}

enum Pool {
    Postgresql(bb8::Pool<Manager<AsyncPgConnection>>),
    Mysql(bb8::Pool<Manager<AsyncMysqlConnection>>),
    Mariadb(bb8::Pool<Manager<AsyncMariadbConnection>>),
    Sqlite(bb8::Pool<Manager<AsyncSqliteConnection>>),
}

impl PooledDataSource {
    /// A pool of up to `max_size` connections to the database at `url`: `postgres://` or
    /// `postgresql://`, `mysql://`, `mariadb://`, or `sqlite://` and a file's path
    /// (`sqlite://jobs.db`, `sqlite:///var/lib/app/jobs.db`). No connection is opened until one
    /// is asked for; a connection that cannot be opened fails that call at once, with the
    /// database's reason. Neither the URL nor its password appears in any error or in `Debug`.
    pub async fn connect(url: &str, max_size: u32) -> Result<Self, Error> {
        if max_size == 0 {
            return Err(Error::illegal_argument(
                "a pool needs room for at least one connection",
            ));
        }
        let scheme = url.split_once("://").map_or("", |(scheme, _)| scheme);
        let errors = ConnectErrors::default();
        let pool = match scheme {
            "postgres" | "postgresql" => Pool::Postgresql(pool(url, max_size, &errors).await?),
            "mysql" => Pool::Mysql(pool(url, max_size, &errors).await?),
            "mariadb" => Pool::Mariadb(pool(url, max_size, &errors).await?),
            "sqlite" => Pool::Sqlite(pool(url, max_size, &errors).await?),
            _ => {
                return Err(Error::illegal_argument(
                    "a data source URL starts with postgres://, postgresql://, mysql://, \
                     mariadb:// or sqlite://",
                ));
            }
        };
        Ok(PooledDataSource {
            pool,
            errors,
            max_size,
        })
    }

    pub fn database(&self) -> Database {
        match self.pool {
            Pool::Postgresql(_) => Database::Postgresql,
            Pool::Mysql(_) => Database::Mysql,
            Pool::Mariadb(_) => Database::Mariadb,
            Pool::Sqlite(_) => Database::Sqlite,
        }
    }

    /// How many connections are open, and how many of those are idle.
    pub fn connections(&self) -> (u32, u32) {
        let state = match &self.pool {
            Pool::Postgresql(pool) => pool.state(),
            Pool::Mysql(pool) => pool.state(),
            Pool::Mariadb(pool) => pool.state(),
            Pool::Sqlite(pool) => pool.state(),
        };
        (state.connections, state.idle_connections)
    }
}

impl fmt::Debug for PooledDataSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (connections, idle) = self.connections();
        f.debug_struct("PooledDataSource")
            .field("database", &self.database())
            .field("connections", &connections)
            .field("idle", &idle)
            .finish()
    }
}

async fn pool<C>(
    url: &str,
    max_size: u32,
    errors: &ConnectErrors,
) -> Result<bb8::Pool<Manager<C>>, Error>
where
    Manager<C>: bb8::ManageConnection<Error = PoolError>,
    C: diesel_async::AsyncConnection + 'static,
{
    let manager = Manager {
        diesel: AsyncDieselConnectionManager::new(url),
    };
    bb8::Pool::builder()
        .max_size(max_size)
        .retry_connection(false)
        .error_sink(Box::new(errors.clone()))
        .build(manager)
        .await
        .map_err(|e| connection_error(&e.to_string()))
}

/// A connection from the pool: an idle one, or a new one. bb8 opens connections in the
/// background and gives a failed connect only to its error sink, so the caller would see just a
/// time-out after 30 seconds; here the sink wakes the caller at once with the database's reason.
async fn get<'a, C>(
    pool: &'a bb8::Pool<Manager<C>>,
    errors: &ConnectErrors,
) -> Result<bb8::PooledConnection<'a, Manager<C>>, Error>
where
    Manager<C>: bb8::ManageConnection<Error = PoolError>,
    C: 'static,
{
    let mut failures = errors.count.subscribe();
    tokio::select! {
        connection = pool.get() => connection.map_err(|error| match error {
            bb8::RunError::User(error) => connection_error(&error.to_string()),
            bb8::RunError::TimedOut => Error::Database {
                message: match errors.latest() {
                    Some(latest) => format!(
                        "timed out waiting for a database connection (the last connect failed: \
                         {latest})"
                    ),
                    None => "timed out waiting for a database connection".to_owned(),
                },
                cause: None,
            },
        }),
        _ = failures.changed() => Err(connection_error(
            &errors.latest().unwrap_or_else(|| "connecting failed".to_owned()),
        )),
    }
}

impl DataSource for PooledDataSource {
    fn connection(&self) -> BoxFuture<'_, Result<Box<dyn LentConnection + '_>, Error>> {
        Box::pin(async move {
            let errors = &self.errors;
            let lent: Box<dyn LentConnection + '_> = match &self.pool {
                Pool::Postgresql(pool) => Box::new(Lent::Postgresql(get(pool, errors).await?)),
                Pool::Mysql(pool) => Box::new(Lent::Mysql(get(pool, errors).await?)),
                Pool::Mariadb(pool) => Box::new(Lent::Mariadb(get(pool, errors).await?)),
                Pool::Sqlite(pool) => Box::new(Lent::Sqlite(get(pool, errors).await?)),
            };
            Ok(lent)
        })
    }

    fn max_connections(&self) -> Option<u32> {
        Some(self.max_size)
    }
}

/// A connection lent from the pool, back in the pool when dropped. Boxed as soon as it is made,
/// so the variants' different sizes cost nothing.
#[allow(clippy::large_enum_variant)]
enum Lent<'a> {
    Postgresql(bb8::PooledConnection<'a, Manager<AsyncPgConnection>>),
    Mysql(bb8::PooledConnection<'a, Manager<AsyncMysqlConnection>>),
    Mariadb(bb8::PooledConnection<'a, Manager<AsyncMariadbConnection>>),
    Sqlite(bb8::PooledConnection<'a, Manager<AsyncSqliteConnection>>),
}

impl LentConnection for Lent<'_> {
    fn get(&mut self) -> DbConnection<'_> {
        match self {
            Lent::Postgresql(c) => DbConnection::Postgresql(&mut c.connection),
            Lent::Mysql(c) => DbConnection::Mysql(&mut c.connection),
            Lent::Mariadb(c) => DbConnection::Mariadb(&mut c.connection),
            Lent::Sqlite(c) => DbConnection::Sqlite(&mut c.connection),
        }
    }
}

/// The database's reason as the crate's error (the reason carries no login detail).
fn connection_error(reason: &str) -> Error {
    Error::Database {
        message: format!("could not open a database connection: {reason}"),
        cause: None,
    }
}

/// bb8's error sink: keeps the latest connect error and wakes whoever waits for a connection. A
/// connection that fails its check before being lent is not one: bb8 drops it and lends another,
/// so the caller never sees it.
#[derive(Clone, Default)]
struct ConnectErrors {
    latest: Arc<std::sync::Mutex<Option<String>>>,
    count: Arc<tokio::sync::watch::Sender<u64>>,
}

impl ConnectErrors {
    fn latest(&self) -> Option<String> {
        self.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl fmt::Debug for ConnectErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectErrors")
            .field("latest", &self.latest())
            .finish()
    }
}

impl bb8::ErrorSink<PoolError> for ConnectErrors {
    fn sink(&self, error: PoolError) {
        if let PoolError::QueryError(_) = error {
            return;
        }
        *self
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error.to_string());
        self.count.send_modify(|count| *count += 1);
    }

    fn boxed_clone(&self) -> Box<dyn bb8::ErrorSink<PoolError>> {
        Box::new(self.clone())
    }
}

/// A pooled connection, and when it was last given back.
struct Tracked<C> {
    connection: C,
    returned_at: StdInstant,
}

/// bb8's manager: diesel-async's (which opens connections and asks `SELECT 1`), with the
/// half-second rule.
struct Manager<C: 'static> {
    diesel: AsyncDieselConnectionManager<C>,
}

impl<C> bb8::ManageConnection for Manager<C>
where
    C: PoolableConnection + 'static,
    AsyncDieselConnectionManager<C>: bb8::ManageConnection<Connection = C, Error = PoolError>,
{
    type Connection = Tracked<C>;
    type Error = PoolError;

    async fn connect(&self) -> Result<Tracked<C>, PoolError> {
        let connection = bb8::ManageConnection::connect(&self.diesel).await?;
        Ok(Tracked {
            connection,
            returned_at: StdInstant::now(),
        })
    }

    /// Before lending: a connection its driver knows is broken is thrown away (no round trip);
    /// one given back within the last half second is lent as it is; any other is asked
    /// `SELECT 1` first. A failed check makes bb8 throw the connection away and open another.
    async fn is_valid(&self, conn: &mut Tracked<C>) -> Result<(), PoolError> {
        if conn.connection.is_broken() {
            return Err(PoolError::QueryError(
                diesel::result::Error::BrokenTransactionManager,
            ));
        }
        if conn.returned_at.elapsed() < CHECK_AFTER_IDLE {
            return Ok(());
        }
        bb8::ManageConnection::is_valid(&self.diesel, &mut conn.connection).await
    }

    /// When a connection comes back: note the time, and keep it only if it isn't broken (nor
    /// given back by a panicking caller, which may have left it mid-statement).
    fn has_broken(&self, conn: &mut Tracked<C>) -> bool {
        conn.returned_at = StdInstant::now();
        std::thread::panicking() || conn.connection.is_broken()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_url_of_another_database_is_refused_without_showing_it() {
        let refused = PooledDataSource::connect("oracle://user:s3cret@host/db", 2).await;
        let message = refused.unwrap_err().to_string();
        assert_eq!(
            message,
            "a data source URL starts with postgres://, postgresql://, mysql://, mariadb:// or \
             sqlite://"
        );
        assert!(!message.contains("s3cret"));
    }

    #[tokio::test]
    async fn a_pool_with_no_room_is_refused() {
        let refused = PooledDataSource::connect("postgres://localhost/db", 0).await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "a pool needs room for at least one connection"
        );
    }

    #[tokio::test]
    async fn no_connection_is_opened_until_one_is_asked_for() {
        let pool = PooledDataSource::connect("postgres://user:s3cret@127.0.0.1:1/db", 3)
            .await
            .unwrap();
        assert_eq!(pool.database(), Database::Postgresql);
        assert_eq!(pool.connections(), (0, 0));
        let shown = format!("{pool:?}");
        assert_eq!(
            shown,
            "PooledDataSource { database: Postgresql, connections: 0, idle: 0 }"
        );
    }

    #[tokio::test]
    async fn a_connection_that_cannot_be_opened_fails_at_once_without_the_password() {
        // Port 1 refuses connections: the error comes back at once, not after bb8's 30-second
        // time-out, and it names neither the URL nor the password.
        for url in [
            "postgres://user:s3cret@127.0.0.1:1/db",
            "mysql://user:s3cret@127.0.0.1:1/db",
            "mariadb://user:s3cret@127.0.0.1:1/db",
        ] {
            let pool = PooledDataSource::connect(url, 1).await.unwrap();
            let started = StdInstant::now();
            let refused = pool.connection().await;
            let message = refused
                .err()
                .expect("no server listens on port 1")
                .to_string();
            assert!(started.elapsed() < Duration::from_secs(10), "{url}");
            assert!(
                message.starts_with("could not open a database connection: "),
                "{message}"
            );
            assert!(!message.contains("s3cret"), "{message}");
        }
    }

    #[test]
    fn the_databases_show_their_names() {
        let names: Vec<String> = [Database::Postgresql, Database::Mysql, Database::Mariadb]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(names, ["PostgreSQL", "MySQL", "MariaDB"]);
    }
}
