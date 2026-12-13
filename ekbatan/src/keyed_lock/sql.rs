//! `SqlKeyedLockProvider`: keyed locks across instances, through the database
//! (`pg_advisory_lock` on PostgreSQL, `GET_LOCK` on MySQL and MariaDB).

use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::time::Instant;
use tracing::{error, warn};

use super::aio::Held;
use super::{check_arguments, lock_key_hash, mysql_name};
use crate::aio::{AsyncKeyedLockProvider, AsyncLease};
use crate::{Connection, ConnectionProvider, Dialect, Error};

/// How long one SQL wait lasts before it is asked again: Java's five-second segments.
const SEGMENT: Duration = Duration::from_secs(5);

/// Across instances, through the database: each held lock keeps one connection of `provider`
/// (Java's `lockConfig` pool), so size it for the locks held at once.
pub struct SqlKeyedLockProvider {
    provider: ConnectionProvider,
}

/// Java's `PostgresKeyedLockProvider`: `pg_advisory_lock`.
pub type PostgresKeyedLockProvider = SqlKeyedLockProvider;
/// Java's `MySQLKeyedLockProvider`: `GET_LOCK`.
pub type MySqlKeyedLockProvider = SqlKeyedLockProvider;
/// Java's `MariaDBKeyedLockProvider`: `GET_LOCK`.
pub type MariaDbKeyedLockProvider = SqlKeyedLockProvider;

/// A lock's connection, while it waits and while it holds. It goes back to the pool only
/// through `back_to_pool`, once nothing is held on it. Dropped any other way (an acquire or a
/// release cancelled part way, a lease dropped where no runtime can run its release, a runtime
/// shutting down) it is closed, and the database frees the lock with the session: a pooled
/// connection never holds a lock.
pub(crate) struct LockConnection(Option<Connection>);

impl LockConnection {
    fn new(connection: Connection) -> Self {
        LockConnection(Some(connection))
    }

    fn get(&mut self) -> &mut Connection {
        self.0
            .as_mut()
            .expect("present until dropped or given back")
    }

    /// Nothing is held on it (and its session is as it was lent): back to the pool.
    fn back_to_pool(mut self) {
        drop(self.0.take());
    }
}

impl Drop for LockConnection {
    fn drop(&mut self) {
        if let Some(connection) = self.0.take() {
            // The pool may open a replacement in the background, which needs a runtime.
            crate::blocking::in_some_runtime(|| connection.evict());
        }
    }
}

/// What a held SQL lock keeps: its connection, and what unlocks it.
pub(crate) struct SqlHold {
    connection: LockConnection,
    dialect: Dialect,
    hashed: i64,
    /// PostgreSQL's `lock_timeout` couldn't be set back to 0: the connection is closed, not
    /// reused, when the lock is released.
    dirty: bool,
}

impl SqlHold {
    /// Unlocks; the connection goes back to the pool only if the database confirmed it.
    /// Otherwise it is closed, which frees whatever the session still holds.
    pub(crate) async fn release(mut self, key: &str) {
        let sql = match self.dialect {
            Dialect::Postgres => format!(
                "SELECT pg_advisory_unlock({})::int::int8 AS value",
                self.hashed
            ),
            Dialect::MySql | Dialect::MariaDb => format!(
                "SELECT CAST(RELEASE_LOCK('{}') AS SIGNED) AS value",
                mysql_name(self.hashed)
            ),
            Dialect::Sqlite => unreachable!("attempt refuses SQLite"),
        };
        match self.connection.get().scalar_generated(sql).await {
            Ok(Some(1)) if !self.dirty => self.connection.back_to_pool(),
            // Warned about when it happened; closed as `self.connection` drops.
            Ok(Some(1)) => {}
            Ok(answer) => warn!(
                "Lock '{key}' was no longer held by its connection when released (the database \
                 answered {}); closing the connection",
                answer.map_or_else(|| "NULL".to_owned(), |n| n.to_string())
            ),
            Err(e) => error!(
                "Lock '{key}' could not be released ({e}); closing its connection, so the \
                 database frees it"
            ),
        }
    }
}

enum Attempt {
    Acquired { dirty: bool },
    TimedOut { dirty: bool },
}

impl SqlKeyedLockProvider {
    pub fn new(provider: ConnectionProvider) -> Self {
        SqlKeyedLockProvider { provider }
    }

    async fn attempt(
        connection: &mut Connection,
        key: &str,
        hashed: i64,
        wait: Duration,
    ) -> Result<Attempt, Error> {
        match connection.dialect() {
            Dialect::Postgres => {
                if wait.is_zero() {
                    let got = connection
                        .scalar_generated(format!(
                            "SELECT pg_try_advisory_lock({hashed})::int::int8 AS value"
                        ))
                        .await?;
                    return Ok(if got == Some(1) {
                        Attempt::Acquired { dirty: false }
                    } else {
                        Attempt::TimedOut { dirty: false }
                    });
                }
                let millis = wait.as_millis().max(1);
                connection
                    .run_generated(format!("SET lock_timeout = {millis}"))
                    .await?;
                let outcome = connection
                    .run_generated(format!("SELECT pg_advisory_lock({hashed})"))
                    .await;
                let dirty = match connection
                    .run_generated("SET lock_timeout = 0".to_owned())
                    .await
                {
                    Ok(()) => false,
                    Err(e) => {
                        warn!(
                            "Lock '{key}': lock_timeout could not be set back to 0 ({e}); its \
                             connection will be closed instead of reused"
                        );
                        true
                    }
                };
                match outcome {
                    Ok(()) => Ok(Attempt::Acquired { dirty }),
                    // The wait ran out: PostgreSQL's lock_not_available, read by its code as Java
                    // and Python read it (the message is in the server's language).
                    Err(Error::Database(diesel::result::Error::DatabaseError(_, info)))
                        if info.sqlstate() == Some(diesel::pg::sql_state::LOCK_NOT_AVAILABLE) =>
                    {
                        Ok(Attempt::TimedOut { dirty })
                    }
                    Err(e) => Err(e),
                }
            }
            Dialect::MySql | Dialect::MariaDb => {
                // In seconds. MySQL rounds them to whole ones (0.3 waits nothing, 0.7 a second);
                // MariaDB keeps the fraction.
                let seconds = if wait.is_zero() {
                    0.0
                } else {
                    wait.as_millis().max(1) as f64 / 1000.0
                };
                let got = connection
                    .scalar_generated(format!(
                        "SELECT CAST(GET_LOCK('{}', {seconds}) AS SIGNED) AS value",
                        mysql_name(hashed)
                    ))
                    .await?;
                match got {
                    Some(1) => Ok(Attempt::Acquired { dirty: false }),
                    Some(_) => Ok(Attempt::TimedOut { dirty: false }),
                    None => Err(Error::Unexpected(
                        "GET_LOCK returned NULL (server-side error)".to_owned(),
                    )),
                }
            }
            Dialect::Sqlite => Err(Error::Invalid(
                "keyed locks don't run on SQLite yet".to_owned(),
            )),
        }
    }

    async fn lock(
        &self,
        key: &str,
        max_wait: Option<Duration>,
        max_hold: Duration,
    ) -> Result<Option<AsyncLease>, Error> {
        check_arguments(key, max_hold)?;
        let failed = |e: Error| Error::Lock {
            key: key.to_owned(),
            source: Box::new(e),
        };
        let mut connection = LockConnection::new(self.provider.acquire().await.map_err(failed)?);
        let hashed = lock_key_hash(key);
        // A wait too long to count (`Duration::MAX`) has no limit, like `acquire`'s.
        let deadline = max_wait.and_then(|wait| Instant::now().checked_add(wait));
        loop {
            // The round given all the time left is the last: when it times out, the wait is
            // over. Asking again would only repeat MySQL's rounding of it until the clock ran out.
            let (wait, last) = match deadline {
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    (left.min(SEGMENT), left <= SEGMENT)
                }
                None => (SEGMENT, false),
            };
            match Self::attempt(connection.get(), key, hashed, wait)
                .await
                .map_err(failed)?
            {
                Attempt::Acquired { dirty } => {
                    let dialect = connection.get().dialect();
                    let held = Held::Sql(Box::new(SqlHold {
                        connection,
                        dialect,
                        hashed,
                        dirty,
                    }));
                    return Ok(Some(AsyncLease::new(key, held, max_hold)));
                }
                Attempt::TimedOut { dirty } if last => {
                    // Nothing held: back to the pool, unless lock_timeout is still set on it.
                    if !dirty {
                        connection.back_to_pool();
                    }
                    return Ok(None);
                }
                Attempt::TimedOut { .. } => {}
            }
        }
    }
}

impl AsyncKeyedLockProvider for SqlKeyedLockProvider {
    fn acquire<'a>(
        &'a self,
        key: &'a str,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<AsyncLease, Error>> {
        Box::pin(async move {
            Ok(self
                .lock(key, None, max_hold)
                .await?
                .expect("an unbounded wait ends acquired"))
        })
    }

    fn try_acquire<'a>(
        &'a self,
        key: &'a str,
        max_wait: Duration,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<Option<AsyncLease>, Error>> {
        Box::pin(self.lock(key, Some(max_wait), max_hold))
    }
}
