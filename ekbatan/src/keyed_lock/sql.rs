//! `SqlKeyedLockProvider`: keyed locks across instances, through the database
//! (`pg_advisory_lock` on PostgreSQL, `GET_LOCK` on MySQL and MariaDB, a row of the
//! `keyed_locks` table on SQLite).
//!
//! SQLite has no lock a session holds: a lock there is a row, the key's hash with an owner and a
//! time it runs out (`max_hold` from when it was taken). Taking it inserts the row, or takes over
//! one whose time has run out; releasing deletes it, if it is still the owner's. A process that
//! dies holding one leaves the row until its time runs out, as a Redis lock leaves its key. The
//! app creates the table in its migrations: [`SQLITE_KEYED_LOCKS_TABLE`].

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

/// SQLite's lock table, for the app's migrations: one row per held key (its hash, as
/// PostgreSQL's advisory lock takes it), its holder, and when it runs out (milliseconds since
/// 1970, UTC).
pub const SQLITE_KEYED_LOCKS_TABLE: &str = "CREATE TABLE keyed_locks (\n    \
    lock_key INTEGER NOT NULL PRIMARY KEY,\n    \
    owner INTEGER NOT NULL,\n    \
    locked_until INTEGER NOT NULL\n)";

/// How long SQLite's lock waits before it asks again, at first; the pause doubles each time,
/// up to `SQLITE_POLL_MAX`.
const SQLITE_POLL_FIRST: Duration = Duration::from_millis(5);
const SQLITE_POLL_MAX: Duration = Duration::from_millis(50);

/// Across instances, through the database: each held lock keeps one connection of `provider`
/// (the examples' `lock_config` pool), so size it for the locks held at once.
pub struct SqlKeyedLockProvider {
    provider: ConnectionProvider,
}

/// Java's `PostgresKeyedLockProvider`: `pg_advisory_lock`.
pub type PostgresKeyedLockProvider = SqlKeyedLockProvider;
/// Java's `MySQLKeyedLockProvider`: `GET_LOCK`.
pub type MySqlKeyedLockProvider = SqlKeyedLockProvider;
/// Java's `MariaDBKeyedLockProvider`: `GET_LOCK`.
pub type MariaDbKeyedLockProvider = SqlKeyedLockProvider;
/// A row of `keyed_locks` (Java has no SQLite).
pub type SqliteKeyedLockProvider = SqlKeyedLockProvider;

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
    /// SQLite's: the row's holder.
    owner: i64,
    /// PostgreSQL's `lock_timeout` couldn't be set back to 0: the connection is closed, not
    /// reused, when the lock is released.
    dirty: bool,
}

impl SqlHold {
    /// Whether closing its connection frees the lock: it does where the lock is the session's,
    /// not on SQLite, where only a release (or the row's time running out) frees it.
    pub(crate) fn freed_by_drop(&self) -> bool {
        self.dialect != Dialect::Sqlite
    }

    /// Unlocks; the connection goes back to the pool only if the database confirmed it.
    /// Otherwise it is closed, which frees whatever the session still holds.
    pub(crate) async fn release(mut self, key: &str) {
        let answer = match self.dialect {
            Dialect::Postgres => {
                self.connection
                    .get()
                    .scalar_generated(format!(
                        "SELECT pg_advisory_unlock({})::int::int8 AS value",
                        self.hashed
                    ))
                    .await
            }
            Dialect::MySql | Dialect::MariaDb => {
                self.connection
                    .get()
                    .scalar_generated(format!(
                        "SELECT CAST(RELEASE_LOCK('{}') AS SIGNED) AS value",
                        mysql_name(self.hashed)
                    ))
                    .await
            }
            // Only the owner's row: once its time ran out, the key may be someone else's.
            Dialect::Sqlite => self
                .connection
                .get()
                .count_generated(format!(
                    "DELETE FROM keyed_locks WHERE lock_key = {} AND owner = {}",
                    self.hashed, self.owner
                ))
                .await
                .map(|deleted| Some(deleted as i64)),
        };
        match answer {
            Ok(Some(1)) if !self.dirty => self.connection.back_to_pool(),
            // Warned about when it happened; closed as `self.connection` drops.
            Ok(Some(1)) => {}
            Ok(answer) => warn!(
                "Lock '{key}' was no longer held by its connection when released (the database \
                 answered {}); closing the connection",
                answer.map_or_else(|| "NULL".to_owned(), |n| n.to_string())
            ),
            // No session holds SQLite's lock: closing the connection leaves its row.
            Err(e) if self.dialect == Dialect::Sqlite => error!(
                "Lock '{key}' could not be released ({e}); it stays held until its max_hold runs \
                 out"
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

/// SQLite's lock row while a wait for it is under way: a wait given up part way (its future
/// dropped while an INSERT was running, which may have taken the row) deletes the row in the
/// background, as closing the session frees the lock on the other databases. Otherwise the row
/// would stay until its time ran out.
struct UnclaimedRow(Option<(ConnectionProvider, String, i64, i64)>);

impl UnclaimedRow {
    /// The answer came back: nothing to clean up.
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for UnclaimedRow {
    fn drop(&mut self) {
        let Some((provider, key, hashed, owner)) = self.0.take() else {
            return;
        };
        let delete = async move {
            let deleted = match provider.acquire().await {
                Ok(mut connection) => connection
                    .count_generated(format!(
                        "DELETE FROM keyed_locks WHERE lock_key = {hashed} AND owner = {owner}"
                    ))
                    .await
                    .map(drop),
                Err(e) => Err(e),
            };
            if let Err(e) = deleted {
                warn!(
                    "Lock '{key}': the row of a wait given up could not be deleted ({e}); it \
                     runs out at its max hold"
                );
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn(delete)),
            Err(_) => drop(crate::blocking::runtime().spawn(delete)),
        }
    }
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
        sqlite: (i64, Duration),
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
            Dialect::Sqlite => {
                let (owner, max_hold) = sqlite;
                let until = tokio::time::Instant::now() + wait;
                let mut pause = SQLITE_POLL_FIRST;
                loop {
                    let now = epoch_millis();
                    let runs_out =
                        now.saturating_add(i64::try_from(max_hold.as_millis()).unwrap_or(i64::MAX));
                    // A new row, or one whose time ran out taken over: one row changed. A held
                    // row is left as it is: none.
                    let taken = connection
                        .count_generated(format!(
                            "INSERT INTO keyed_locks (lock_key, owner, locked_until) \
                             VALUES ({hashed}, {owner}, {runs_out}) \
                             ON CONFLICT (lock_key) DO UPDATE SET owner = excluded.owner, \
                             locked_until = excluded.locked_until \
                             WHERE keyed_locks.locked_until <= {now}"
                        ))
                        .await
                        .map_err(no_sqlite_table)?;
                    if taken == 1 {
                        return Ok(Attempt::Acquired { dirty: false });
                    }
                    let left = until.saturating_duration_since(tokio::time::Instant::now());
                    if left.is_zero() {
                        return Ok(Attempt::TimedOut { dirty: false });
                    }
                    tokio::time::sleep(pause.min(left)).await;
                    pause = (pause * 2).min(SQLITE_POLL_MAX);
                }
            }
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
        // SQLite's row holder: this lease, and no other.
        let owner = uuid::Uuid::new_v4().as_u64_pair().0 as i64;
        // A wait too long to count (`Duration::MAX`) has no limit, like `acquire`'s.
        let deadline = max_wait.and_then(|wait| Instant::now().checked_add(wait));
        let mut first = true;
        loop {
            // The round given all the time left is the last: when it times out, the wait is
            // over. Asking again would only repeat MySQL's rounding of it until the clock ran out.
            // The first round asks for the wait as given, as Java sends it: the time left is a
            // little less by then, and MySQL rounds 0.499 s to nothing where 0.5 s is a second.
            let (wait, last) = match (deadline, max_wait) {
                (Some(deadline), Some(max_wait)) => {
                    let left = if first {
                        max_wait
                    } else {
                        deadline.saturating_duration_since(Instant::now())
                    };
                    (left.min(SEGMENT), left <= SEGMENT)
                }
                _ => (SEGMENT, false),
            };
            first = false;
            let unclaimed = UnclaimedRow(
                (connection.get().dialect() == Dialect::Sqlite)
                    .then(|| (self.provider.clone(), key.to_owned(), hashed, owner)),
            );
            let attempt =
                Self::attempt(connection.get(), key, hashed, wait, (owner, max_hold)).await;
            unclaimed.disarm();
            match attempt.map_err(failed)? {
                Attempt::Acquired { dirty } => {
                    let dialect = connection.get().dialect();
                    let held = Held::Sql(Box::new(SqlHold {
                        connection,
                        dialect,
                        hashed,
                        owner,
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

/// Now, in milliseconds since 1970 (UTC): the clock SQLite's lock rows run out by. Every process
/// using the file is on the machine the file is on, so they share this clock.
fn epoch_millis() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// SQLite's lock table is the app's to create: when it is missing, say so, and how.
fn no_sqlite_table(error: Error) -> Error {
    match &error {
        Error::Database(diesel::result::Error::DatabaseError(_, info))
            if info.message().starts_with("no such table: keyed_locks") =>
        {
            Error::Invalid(format!(
                "SQLite's keyed locks are rows of a keyed_locks table, which the app's \
                 migrations create: {SQLITE_KEYED_LOCKS_TABLE}"
            ))
        }
        _ => error,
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
