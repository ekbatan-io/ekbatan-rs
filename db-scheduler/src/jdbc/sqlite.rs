//! SQLite under Diesel: the async connection this crate's repository runs on, and the one
//! ekbatan lends it (ekbatan's `AnyConnection::Sqlite` holds this same type, so a connection of
//! ekbatan's pools is lent here as it is).
//!
//! SQLite is a library, not a server: a call blocks its thread while SQLite reads or writes the
//! file. Each call runs on tokio's blocking threads (diesel-async's `SyncConnectionWrapper`),
//! never on the async ones.
//!
//! [`SqliteConnection`] is Diesel's with two things on top:
//! - every transaction starts `BEGIN IMMEDIATE` (it takes the write lock first, waiting up to
//!   `busy_timeout`), since SQLite's plain `BEGIN` fails at once when a reader turns writer
//!   after another writer got in;
//! - tables can be renamed in the SQL it runs, for a table other databases keep in a schema and
//!   SQLite in the file itself (ekbatan's event log).

use std::error::Error as StdError;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use diesel::QueryResult;
use diesel::connection::{
    AnsiTransactionManager, CacheSize, Connection, ConnectionSealed, DefaultLoadingMode,
    Instrumentation, LoadConnection, MultiConnectionHelper, SimpleConnection, WithMetadataLookup,
};
use diesel::expression::QueryMetadata;
use diesel::query_builder::{
    CollectedQuery, MoveableBindCollector, Query, QueryBuilder, QueryFragment, QueryId,
};
use diesel::sqlite::{Sqlite, SqliteBindCollector, SqliteQueryBuilder};
use diesel_async::sync_connection_wrapper::SpawnBlocking;
use futures_util::future::BoxFuture;

/// The async SQLite connection: [`SqliteConnection`] on tokio's blocking threads.
pub type AsyncSqliteConnection =
    diesel_async::sync_connection_wrapper::SyncConnectionWrapper<SqliteConnection, BlockingThreads>;

/// A table name as the SQL names it, and as the SQLite file holds it, both quoted as Diesel
/// quotes them on SQLite (`` `eventlog`.`events` ``, `` `events` ``).
pub type Rename = (&'static str, &'static str);

/// Diesel's `SqliteConnection`, as this crate opens it (see the module's notes).
pub struct SqliteConnection {
    inner: diesel::SqliteConnection,
    renames: &'static [Rename],
}

impl SqliteConnection {
    /// Opens `path` (created when missing, as SQLite does) and sets the connection up; the SQL
    /// it runs has each of `renames` replaced.
    pub fn open(
        path: &str,
        settings: &SqliteSettings,
        renames: &'static [Rename],
    ) -> diesel::ConnectionResult<Self> {
        let mut inner = diesel::SqliteConnection::establish(path)?;
        let setup =
            |e: diesel::result::Error| diesel::ConnectionError::CouldntSetupConfiguration(e);
        // The wait first, so the PRAGMAs after it wait for a busy file too. Where SQLite skips
        // that wait, each PRAGMA tries again for as long (`busy_retried`).
        inner
            .batch_execute(&format!(
                "PRAGMA busy_timeout = {}",
                settings.busy_timeout.as_millis()
            ))
            .map_err(setup)?;
        // The other PRAGMAs before the journal mode: a new file's `page_size`, `encoding` and
        // `auto_vacuum` take only before it turns to WAL. Those three first, in that order:
        // `page_size` and `encoding` take only before the file is written, and `auto_vacuum`
        // (full or incremental) writes it, as `user_version` or `application_id` would. A value
        // goes as SQL text, which SQLite reads as a number or a keyword where the PRAGMA wants
        // one. SQLite's own message can repeat the value, so it is not passed on.
        let mut others: Vec<&(String, String)> = settings.other_pragmas.iter().collect();
        others.sort_by_key(|(name, _)| {
            FILE_SHAPING
                .iter()
                .position(|shaping| shaping == name)
                .unwrap_or(FILE_SHAPING.len())
        });
        for (name, value) in others {
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                return Err(diesel::ConnectionError::BadConnection(format!(
                    "'{name}' is not a PRAGMA name"
                )));
            }
            let sql = format!("PRAGMA {name} = '{}'", value.replace('\'', "''"));
            busy_retried(settings.busy_timeout, || inner.batch_execute(&sql)).map_err(|e| {
                if is_busy(&e) {
                    return setup(e);
                }
                diesel::ConnectionError::BadConnection(format!(
                    "SQLite refused the value given for PRAGMA {name} (the value is not shown)"
                ))
            })?;
        }
        for pragma in settings.pragmas() {
            busy_retried(settings.busy_timeout, || inner.batch_execute(&pragma)).map_err(setup)?;
        }
        Ok(SqliteConnection { inner, renames })
    }

    /// Diesel's connection, for what needs it directly (a collation, a function).
    pub fn diesel(&mut self) -> &mut diesel::SqliteConnection {
        &mut self.inner
    }
}

/// How a SQLite connection is set up: the PRAGMAs it is opened with. `Debug` names the other
/// PRAGMAs but never shows their values, which may be secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct SqliteSettings {
    pub busy_timeout: Duration,
    pub journal_mode: String,
    pub foreign_keys: bool,
    pub synchronous: Option<String>,
    pub cache_size: Option<i64>,
    /// More PRAGMAs, `(name, value)`, each run as `PRAGMA name = 'value'` after `busy_timeout`
    /// and before the others above: `page_size`, `encoding` and `auto_vacuum` first, which shape
    /// a new file, then the rest in this order. A name is lower case letters and `_`.
    pub other_pragmas: Vec<(String, String)>,
}

/// The PRAGMAs that shape a new file, in the order they must run, before anything writes it.
const FILE_SHAPING: [&str; 3] = ["page_size", "encoding", "auto_vacuum"];

impl Default for SqliteSettings {
    fn default() -> Self {
        SqliteSettings {
            busy_timeout: DEFAULT_BUSY_TIMEOUT,
            journal_mode: "WAL".to_owned(),
            foreign_keys: true,
            synchronous: None,
            cache_size: None,
            other_pragmas: Vec::new(),
        }
    }
}

impl std::fmt::Debug for SqliteSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteSettings")
            .field("busy_timeout", &self.busy_timeout)
            .field("journal_mode", &self.journal_mode)
            .field("foreign_keys", &self.foreign_keys)
            .field("synchronous", &self.synchronous)
            .field("cache_size", &self.cache_size)
            .field(
                "other_pragmas",
                &self
                    .other_pragmas
                    .iter()
                    .map(|(name, _)| (name.as_str(), "<redacted>"))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// How long a connection waits for a busy file before "database is locked": Python's `sqlite3`
/// default.
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

impl SqliteSettings {
    /// The PRAGMAs after `busy_timeout`, in order. The values were checked when the config was
    /// read.
    fn pragmas(&self) -> Vec<String> {
        let mut pragmas = vec![
            format!("PRAGMA journal_mode = {}", self.journal_mode),
            format!(
                "PRAGMA foreign_keys = {}",
                if self.foreign_keys { "ON" } else { "OFF" }
            ),
        ];
        if let Some(synchronous) = &self.synchronous {
            pragmas.push(format!("PRAGMA synchronous = {synchronous}"));
        }
        if let Some(cache_size) = self.cache_size {
            pragmas.push(format!("PRAGMA cache_size = {cache_size}"));
        }
        pragmas
    }
}

/// The bind values of a query, moved out of it.
type Binds = <SqliteBindCollector<'static> as MoveableBindCollector<Sqlite>>::BindData;

/// `query`'s SQL with `renames` applied, when it names one of them; `None` when it names none
/// (the query runs as it is).
fn renamed<T>(query: &T, renames: &[Rename]) -> QueryResult<Option<CollectedQuery<Binds>>>
where
    T: QueryFragment<Sqlite>,
{
    if renames.is_empty() {
        return Ok(None);
    }
    let mut builder = SqliteQueryBuilder::new();
    query.to_sql(&mut builder, &Sqlite)?;
    let mut sql = builder.finish();
    if !renames.iter().any(|(named, _)| sql.contains(named)) {
        return Ok(None);
    }
    for (named, held) in renames {
        sql = sql.replace(named, held);
    }
    let mut binds = SqliteBindCollector::default();
    query.collect_binds(&mut binds, &mut (), &Sqlite)?;
    let safe = query.is_safe_to_cache_prepared(&Sqlite)?;
    Ok(Some(CollectedQuery::new(sql, safe, binds.moveable())))
}

impl ConnectionSealed for SqliteConnection {}

impl SimpleConnection for SqliteConnection {
    fn batch_execute(&mut self, query: &str) -> QueryResult<()> {
        // Diesel's transaction manager opens every transaction with exactly `BEGIN`.
        if query == "BEGIN" {
            return self.inner.batch_execute("BEGIN IMMEDIATE");
        }
        self.inner.batch_execute(query)
    }
}

impl Connection for SqliteConnection {
    type Backend = Sqlite;
    type TransactionManager = AnsiTransactionManager;

    /// Opens `sqlite://<path>` (the crate's own pool's form) or `<path>`, set up as
    /// [`SqliteSettings::default`] sets it.
    fn establish(database_url: &str) -> diesel::ConnectionResult<Self> {
        let path = database_url
            .strip_prefix("sqlite://")
            .unwrap_or(database_url);
        SqliteConnection::open(path, &SqliteSettings::default(), &[])
    }

    fn execute_returning_count<T>(&mut self, source: &T) -> QueryResult<usize>
    where
        T: QueryFragment<Sqlite> + QueryId,
    {
        match renamed(source, self.renames)? {
            Some(query) => self.inner.execute_returning_count(&query),
            None => self.inner.execute_returning_count(source),
        }
    }

    fn transaction_state(&mut self) -> &mut AnsiTransactionManager {
        self.inner.transaction_state()
    }

    fn instrumentation(&mut self) -> &mut dyn Instrumentation {
        self.inner.instrumentation()
    }

    fn set_instrumentation(&mut self, instrumentation: impl Instrumentation) {
        self.inner.set_instrumentation(instrumentation)
    }

    fn set_prepared_statement_cache_size(&mut self, size: CacheSize) {
        self.inner.set_prepared_statement_cache_size(size)
    }
}

impl LoadConnection<DefaultLoadingMode> for SqliteConnection {
    type Cursor<'conn, 'query> =
        <diesel::SqliteConnection as LoadConnection<DefaultLoadingMode>>::Cursor<'conn, 'query>;
    type Row<'conn, 'query> =
        <diesel::SqliteConnection as LoadConnection<DefaultLoadingMode>>::Row<'conn, 'query>;

    fn load<'conn, 'query, T>(
        &'conn mut self,
        source: T,
    ) -> QueryResult<Self::Cursor<'conn, 'query>>
    where
        T: Query + QueryFragment<Sqlite> + QueryId + 'query,
        Sqlite: QueryMetadata<T::SqlType>,
    {
        match renamed(&source, self.renames)? {
            Some(query) => load_collected(&mut self.inner, query),
            None => self.inner.load(source),
        }
    }
}

/// Loads a renamed query. Out of `load`, so that `Sqlite: QueryMetadata<Untyped>` is found by
/// its impl, not taken from `load`'s bound on the caller's query.
fn load_collected<'conn, 'query>(
    inner: &'conn mut diesel::SqliteConnection,
    query: CollectedQuery<Binds>,
) -> QueryResult<
    <diesel::SqliteConnection as LoadConnection<DefaultLoadingMode>>::Cursor<'conn, 'query>,
> {
    inner.load(query)
}

impl WithMetadataLookup for SqliteConnection {
    fn metadata_lookup(&mut self) -> &mut () {
        self.inner.metadata_lookup()
    }
}

impl MultiConnectionHelper for SqliteConnection {
    fn to_any<'a>(lookup: &mut ()) -> &mut (dyn std::any::Any + 'a) {
        lookup
    }

    fn from_any(lookup: &mut dyn std::any::Any) -> Option<&mut ()> {
        lookup.downcast_mut()
    }
}

/// Where a SQLite connection's calls run: tokio's blocking threads, of the runtime the call is
/// made on (a small runtime of this crate's when there is none).
///
/// A call dropped before it finished (a cancelled request, a timeout) waits for its statement
/// to end before the connection can be used again, as diesel-async's own does; unlike
/// diesel-async's, the wait works on a single-threaded runtime too (diesel-async's panics there).
pub struct BlockingThreads;

impl SpawnBlocking for BlockingThreads {
    fn spawn_blocking<'a, R>(
        &mut self,
        task: impl FnOnce() -> R + Send + 'static,
    ) -> BoxFuture<'a, Result<R, Box<dyn StdError + Send + Sync + 'static>>>
    where
        R: Send + 'static,
    {
        let finished = Arc::new(Finished::default());
        let signal = Signal(finished.clone());
        let run = move || {
            // Dropped when the task ends, or when the runtime drops it unrun.
            let _signal = signal;
            task()
        };
        let handle = match tokio::runtime::Handle::try_current() {
            Ok(handle) => handle.spawn_blocking(run),
            Err(_) => fallback_runtime().spawn_blocking(run),
        };
        Box::pin(WaitOnDrop { handle, finished })
    }

    fn get_runtime() -> Self {
        BlockingThreads
    }
}

/// The runtime a call made outside any runtime runs on.
fn fallback_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("db-scheduler-sqlite")
            .enable_all()
            .build()
            .expect("a tokio runtime for SQLite calls")
    })
}

/// Whether a blocking task has ended (or was dropped unrun).
#[derive(Default)]
struct Finished {
    done: Mutex<bool>,
    changed: Condvar,
}

impl Finished {
    fn wait(&self) {
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            done = self.changed.wait(done).unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct Signal(Arc<Finished>);

impl Drop for Signal {
    fn drop(&mut self) {
        *self.0.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.0.changed.notify_all();
    }
}

struct WaitOnDrop<R> {
    handle: tokio::task::JoinHandle<R>,
    finished: Arc<Finished>,
}

impl<R> std::future::Future for WaitOnDrop<R> {
    type Output = Result<R, Box<dyn StdError + Send + Sync + 'static>>;

    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        std::future::Future::poll(std::pin::Pin::new(&mut self.handle), cx)
            .map(|joined| joined.map_err(Box::from))
    }
}

impl<R> Drop for WaitOnDrop<R> {
    fn drop(&mut self) {
        if self.handle.is_finished() {
            return;
        }
        // The task holds the connection: wait until it lets go. On a multi-threaded runtime's
        // worker, step out of it first so other tasks move on meanwhile.
        let multi_threaded = tokio::runtime::Handle::try_current().is_ok_and(|handle| {
            handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
        });
        if multi_threaded {
            tokio::task::block_in_place(|| self.finished.wait());
        } else {
            self.finished.wait();
        }
    }
}

/// Runs `step`, again while SQLite answers "database is locked", until `limit` has passed.
/// SQLite skips `busy_timeout`'s wait where waiting could deadlock: when several connections
/// turn a new file to WAL at once, each holds a read lock and wants the file to itself, and all
/// but one are refused at once. This gives them the wait the setting asks for.
fn busy_retried<T>(limit: Duration, mut step: impl FnMut() -> QueryResult<T>) -> QueryResult<T> {
    let deadline = Instant::now() + limit;
    loop {
        match step() {
            Err(e) if is_busy(&e) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// SQLite's "database is locked" (`SQLITE_BUSY`), as Diesel reports it.
fn is_busy(error: &diesel::result::Error) -> bool {
    matches!(
        error,
        diesel::result::Error::DatabaseError(_, info) if info.message().contains("database is locked")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight connections opening one new file at the same moment all get set up. As they turn
    /// it to WAL, SQLite refuses all but one of them at once, without `busy_timeout`'s wait (it
    /// skips the wait where waiting could deadlock); each must try again within that time.
    #[test]
    fn connections_opening_a_new_file_at_once_all_get_set_up() {
        let dir = std::env::temp_dir().join(format!("ekbatan-wal-race-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut failures = Vec::new();
        for trial in 0..200 {
            let path = dir
                .join(format!("t{trial}.db"))
                .to_string_lossy()
                .into_owned();
            let gate = Arc::new(std::sync::Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let (gate, path) = (Arc::clone(&gate), path.clone());
                    std::thread::spawn(move || {
                        gate.wait();
                        SqliteConnection::open(&path, &SqliteSettings::default(), &[])
                            .err()
                            .map(|e| e.to_string())
                    })
                })
                .collect();
            failures.extend(threads.into_iter().filter_map(|t| t.join().unwrap()));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            failures.is_empty(),
            "{} connections of 1600 failed, the first: {:?}",
            failures.len(),
            failures.first()
        );
    }
}
