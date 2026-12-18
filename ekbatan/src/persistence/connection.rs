use std::fmt;

use diesel::QueryableByName;
use diesel::sql_types::{BigInt, Nullable};
use diesel_async::{AsyncConnection, RunQueryDsl, TransactionManager};

use crate::persistence::{DieselPool, PooledAnyConnection, Role, diesel_pool};
use crate::{AnyConnection, AsyncDb, DataSourceConfig, Dialect, Error};

/// A pool of connections to one database: Java's `ConnectionProvider` (a HikariCP pool there, a
/// bb8 pool of Diesel connections here). Cloning it is cheap and shares the same pool.
#[derive(Clone)]
pub struct ConnectionProvider {
    pool: DieselPool,
    dialect: Dialect,
    /// The most connections the pool opens (`maximum_pool_size`).
    max_size: u32,
}

impl ConnectionProvider {
    /// Java's `hikariConnectionProvider(config)`. Opens no connection yet, the first use does,
    /// so an app can start while a database is still coming up (Java sets Hikari's
    /// `initializationFailTimeout` to -1 for the same reason).
    /// On MySQL and MariaDB, with several hosts in the URL, a server that only reads is passed
    /// over (`target_session_attrs` says otherwise): this pool writes.
    pub fn from_config(config: &DataSourceConfig) -> Result<Self, Error> {
        Self::for_role(config, Role::Writes)
    }

    /// A pool for a shard's `secondary_config`, a replica: on MySQL and MariaDB it takes a server
    /// that only reads, where `from_config`'s passes over one when the URL names several hosts.
    pub(crate) fn replica_from_config(config: &DataSourceConfig) -> Result<Self, Error> {
        Self::for_role(config, Role::Reads)
    }

    fn for_role(config: &DataSourceConfig, role: Role) -> Result<Self, Error> {
        if config.maximum_pool_size == 0 {
            return Err(Error::Config(
                "maximum_pool_size must be at least 1".to_owned(),
            ));
        }
        if let Some(minimum) = config.minimum_idle
            && minimum > config.maximum_pool_size
        {
            return Err(Error::Config(format!(
                "minimum_idle ({minimum}) can't exceed maximum_pool_size ({})",
                config.maximum_pool_size
            )));
        }
        config.validate()?;
        Ok(ConnectionProvider {
            pool: diesel_pool(config, role)?,
            dialect: config.dialect,
            max_size: config.maximum_pool_size,
        })
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Takes one connection and keeps it until it is dropped, which returns it to the pool, or
    /// evicted: Java's `acquire()` and `release()`. For work that must stay on one connection,
    /// such as a session lock. Single queries use `db()` instead.
    pub async fn acquire(&self) -> Result<Connection, Error> {
        Ok(Connection {
            inner: self.pool.get().await?,
            dialect: self.dialect,
        })
    }

    /// Queries that each borrow a connection only while they run: what Java's `DSLContext`
    /// over the data source does.
    pub fn db(&self) -> AsyncDb<'_> {
        AsyncDb::on_pool(&self.pool, self.dialect)
    }

    /// The most connections the pool opens: the config's `maximum_pool_size`.
    pub fn max_size(&self) -> u32 {
        self.max_size
    }

    /// How many connections are open now.
    pub fn size(&self) -> u32 {
        self.pool.state().0
    }

    /// How many of the open connections are waiting to be lent.
    pub fn idle(&self) -> usize {
        self.pool.state().1 as usize
    }

    /// Closes the pool: nothing can be borrowed after this, and its connections close as they
    /// come back.
    pub async fn close(&self) {
        self.pool.close();
    }
}

/// Shows the pool's state, never its login details.
impl fmt::Debug for ConnectionProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionProvider")
            .field("dialect", &self.dialect)
            .field("size", &self.size())
            .field("idle", &self.idle())
            .finish()
    }
}

/// One connection taken from a pool and held: the JDBC `Connection` Java's
/// `ConnectionProvider.acquire()` returns. Dropping it gives it back to the pool; `evict`
/// closes it instead.
pub struct Connection {
    inner: PooledAnyConnection,
    dialect: Dialect,
}

#[derive(QueryableByName)]
struct Scalar {
    #[diesel(sql_type = Nullable<BigInt>)]
    value: Option<i64>,
}

impl Connection {
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Queries on this one connection.
    pub fn db(&mut self) -> AsyncDb<'_> {
        AsyncDb::on_connection(&mut self.inner, self.dialect)
    }

    /// The connection itself, for a Diesel query run directly on it.
    pub fn connection(&mut self) -> &mut AnyConnection {
        &mut self.inner
    }

    /// Closes the connection instead of returning it to the pool: Java's `evict(connection)`.
    /// For a connection whose session state is in doubt. (Marked broken, the pool discards it
    /// when it comes back.)
    pub fn evict(mut self) {
        mark_broken(&mut self.inner);
    }

    /// Runs SQL the framework wrote itself (no user input in it), as plain text.
    pub(crate) async fn run_generated(&mut self, sql: String) -> Result<(), Error> {
        diesel::sql_query(sql).execute(&mut *self.inner).await?;
        Ok(())
    }

    /// How many rows SQL the framework wrote itself (no user input in it) changed.
    pub(crate) async fn count_generated(&mut self, sql: String) -> Result<usize, Error> {
        Ok(diesel::sql_query(sql).execute(&mut *self.inner).await?)
    }

    /// One whole number (or NULL) from SQL the framework wrote itself, which names its one
    /// column `value`.
    pub(crate) async fn scalar_generated(&mut self, sql: String) -> Result<Option<i64>, Error> {
        let row: Scalar = diesel::sql_query(sql).get_result(&mut *self.inner).await?;
        Ok(row.value)
    }
}

/// The pool lends its connections to the scheduler under the distributed jobs (the db-scheduler
/// port), as Java's `ConnectionProvider` gives db-scheduler its `DataSource`. Each call holds one
/// connection, `acquire()`'s, and gives it back when done.
///
/// What the scheduler needs of a connection, ekbatan's have: MySQL and MariaDB ones count the
/// rows an UPDATE matched, and their sessions are in UTC unless the config's `timezone` says
/// otherwise (which matters for a `scheduled_tasks` table with `TIMESTAMP` columns, shifted by the
/// session's zone; ekbatan's migrations use `DATETIME(6)`, which nothing shifts).
impl db_scheduler::jdbc::DataSource for ConnectionProvider {
    fn connection(
        &self,
    ) -> futures_util::future::BoxFuture<
        '_,
        Result<Box<dyn db_scheduler::jdbc::LentConnection + '_>, db_scheduler::Error>,
    > {
        Box::pin(async move {
            let connection = self
                .acquire()
                .await
                .map_err(|e| db_scheduler::Error::Database {
                    message: format!("could not open a database connection: {e}"),
                    cause: Some(Box::new(e)),
                })?;
            let lent: Box<dyn db_scheduler::jdbc::LentConnection + '_> = Box::new(connection);
            Ok(lent)
        })
    }

    fn max_connections(&self) -> Option<u32> {
        Some(self.max_size)
    }
}

impl db_scheduler::jdbc::LentConnection for Connection {
    fn get(&mut self) -> db_scheduler::jdbc::DbConnection<'_> {
        use db_scheduler::jdbc::DbConnection;
        match self.connection() {
            AnyConnection::Postgresql(connection) => DbConnection::Postgresql(connection),
            AnyConnection::Mysql(connection) => DbConnection::Mysql(connection),
            AnyConnection::Mariadb(connection) => DbConnection::Mariadb(connection),
            AnyConnection::Sqlite(connection) => DbConnection::Sqlite(connection),
        }
    }
}

/// Marks `connection` broken: the pool throws it away when it comes back instead of lending it
/// again (its transaction state is set in error, which the pool's check reads).
pub(crate) fn mark_broken(connection: &mut AnyConnection) {
    <AnyConnection as AsyncConnection>::TransactionManager::transaction_manager_status_mut(
        connection,
    )
    .set_in_error();
}
