//! `Db` and `Dbs`: queries that wait for their rows. `aio::AsyncDb` is the async twin.

use diesel_async::RunQueryDsl;
use diesel_async::methods::{ExecuteDsl, LoadQuery};

use crate::aio::{AsyncDb, AsyncDbs};
use crate::blocking::block_on;
use crate::{AnyConnection, Dialect, Error};

/// Where queries run: jOOQ's `DSLContext`. Its async twin is `AsyncDb`; this one waits on it.
pub struct Db<'a>(AsyncDb<'a>);

impl<'a> Db<'a> {
    pub fn new(db: AsyncDb<'a>) -> Self {
        Db(db)
    }

    pub fn into_async(self) -> AsyncDb<'a> {
        self.0
    }

    pub fn dialect(&self) -> Dialect {
        self.0.dialect()
    }

    /// The schema Ekbatan's event queries on this db name the event tables in: the registry's
    /// `eventlog_schema` when the db came from a registry or from one of its transactions,
    /// `eventlog` otherwise. The app's own queries are never changed by it.
    pub fn eventlog_schema(&self) -> &str {
        self.0.eventlog_schema()
    }

    /// Runs `work` on a connection and waits for it: the held one, or one borrowed from the pool
    /// just for it. For statements that differ by database (`RETURNING`, an INSERT that skips
    /// duplicates, ...): `work` matches on the variant. `work` is async, as Diesel's connections
    /// are.
    pub fn with_connection<R>(
        &mut self,
        work: impl AsyncFnOnce(&mut AnyConnection) -> Result<R, Error>,
    ) -> Result<R, Error> {
        block_on(self.0.with_connection(work))
    }

    /// Every row a query gives back.
    pub fn load<R, Q>(&mut self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        block_on(self.0.load(query))
    }

    /// The one row a query gives back; none is `Error::Database(NotFound)`.
    pub fn get_result<R, Q>(&mut self, query: Q) -> Result<R, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        block_on(self.0.get_result(query))
    }

    /// The first row a query gives back, if any.
    pub fn get_optional<R, Q>(&mut self, query: Q) -> Result<Option<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        block_on(self.0.get_optional(query))
    }

    /// INSERT, UPDATE or DELETE. Returns how many rows it changed.
    pub fn execute<Q>(&mut self, query: Q) -> Result<usize, Error>
    where
        Q: ExecuteDsl<AnyConnection> + RunQueryDsl<AnyConnection> + Send + 'static,
    {
        block_on(self.0.execute(query))
    }
}

impl<'a> From<AsyncDb<'a>> for Db<'a> {
    fn from(db: AsyncDb<'a>) -> Self {
        Db(db)
    }
}

/// One `Db` per shard, for asking every shard at once: Java's `dbs()` / `readonlyDbs()`. The
/// shards are still asked at the same time; only the caller waits.
pub struct Dbs<'a>(AsyncDbs<'a>);

impl<'a> Dbs<'a> {
    pub fn new(dbs: AsyncDbs<'a>) -> Self {
        Dbs(dbs)
    }

    /// Runs `query` on every shard and returns all the rows.
    pub fn load<R, Q>(self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R>
            + RunQueryDsl<AnyConnection>
            + Clone
            + Send
            + 'static,
        R: Send + 'static,
    {
        block_on(self.0.load(query))
    }

    /// Runs `query` on every shard: one row per shard, such as a count.
    pub fn get_results<R, Q>(self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R>
            + RunQueryDsl<AnyConnection>
            + Clone
            + Send
            + 'static,
        R: Send + 'static,
    {
        block_on(self.0.get_results(query))
    }

    pub fn into_vec(self) -> Vec<Db<'a>> {
        self.0.into_vec().into_iter().map(Db).collect()
    }
}

impl<'a> From<AsyncDbs<'a>> for Dbs<'a> {
    fn from(dbs: AsyncDbs<'a>) -> Self {
        Dbs(dbs)
    }
}
