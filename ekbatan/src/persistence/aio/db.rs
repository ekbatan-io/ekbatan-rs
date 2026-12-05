//! `AsyncDb` and `AsyncDbs`: where Diesel queries run, waited on with `.await`. `blocking::Db` is
//! the blocking twin.
//!
//! A query here owns its values (`String`, not `&str`): Rust can't yet prove a borrowed one safe
//! to carry in the `Send` futures these return.

use diesel::result::OptionalExtension;
use diesel_async::RunQueryDsl;
use diesel_async::methods::{ExecuteDsl, LoadQuery};
use futures_util::future::try_join_all;

use crate::persistence::DieselPool;
use crate::{AnyConnection, Dialect, Error};

/// Where Diesel queries run: jOOQ's `DSLContext`. On a pool, each query borrows a connection
/// just while it runs; on a held connection (a transaction's), every query uses that one.
pub struct AsyncDb<'a> {
    target: Target<'a>,
    dialect: Dialect,
}

enum Target<'a> {
    Pool(&'a DieselPool),
    Connection(&'a mut AnyConnection),
}

impl<'a> AsyncDb<'a> {
    pub(crate) fn on_pool(pool: &'a DieselPool, dialect: Dialect) -> Self {
        AsyncDb {
            target: Target::Pool(pool),
            dialect,
        }
    }

    pub(crate) fn on_connection(connection: &'a mut AnyConnection, dialect: Dialect) -> Self {
        AsyncDb {
            target: Target::Connection(connection),
            dialect,
        }
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Runs `work` on a connection: the held one, or one borrowed from the pool just for it. For
    /// queries that differ by database (`RETURNING`, ...): `work` matches on the variant.
    pub async fn with_connection<R>(
        &mut self,
        work: impl AsyncFnOnce(&mut AnyConnection) -> Result<R, Error>,
    ) -> Result<R, Error> {
        match &mut self.target {
            Target::Pool(pool) => {
                let mut connection = pool.get().await?;
                work(&mut connection).await
            }
            Target::Connection(connection) => work(connection).await,
        }
    }

    /// Every row a query gives back.
    pub async fn load<R, Q>(&mut self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        Ok(match &mut self.target {
            Target::Pool(pool) => query.load(&mut *pool.get().await?).await?,
            Target::Connection(connection) => query.load(&mut **connection).await?,
        })
    }

    /// The one row a query gives back; none is `Error::Database(NotFound)`.
    pub async fn get_result<R, Q>(&mut self, query: Q) -> Result<R, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        Ok(match &mut self.target {
            Target::Pool(pool) => query.get_result(&mut *pool.get().await?).await?,
            Target::Connection(connection) => query.get_result(&mut **connection).await?,
        })
    }

    /// The first row a query gives back, if any.
    pub async fn get_optional<R, Q>(&mut self, query: Q) -> Result<Option<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        Ok(match &mut self.target {
            Target::Pool(pool) => query.get_result(&mut *pool.get().await?).await.optional()?,
            Target::Connection(connection) => {
                query.get_result(&mut **connection).await.optional()?
            }
        })
    }

    /// INSERT, UPDATE or DELETE. Returns how many rows it changed.
    pub async fn execute<Q>(&mut self, query: Q) -> Result<usize, Error>
    where
        Q: ExecuteDsl<AnyConnection> + RunQueryDsl<AnyConnection> + Send + 'static,
    {
        Ok(match &mut self.target {
            Target::Pool(pool) => query.execute(&mut *pool.get().await?).await?,
            Target::Connection(connection) => query.execute(&mut **connection).await?,
        })
    }
}

/// One `AsyncDb` per shard, for asking every shard at once: Java's `dbs()` / `readonlyDbs()`.
pub struct AsyncDbs<'a>(pub Vec<AsyncDb<'a>>);

impl<'a> AsyncDbs<'a> {
    /// Runs `query` on every shard at the same time and returns all the rows.
    pub async fn load<R, Q>(self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R>
            + RunQueryDsl<AnyConnection>
            + Clone
            + Send
            + 'static,
        R: Send + 'static,
    {
        let per_shard = try_join_all(self.0.into_iter().map(|mut db| {
            let query = query.clone();
            async move { db.load(query).await }
        }))
        .await?;
        Ok(per_shard.into_iter().flatten().collect())
    }

    /// Runs `query` on every shard at the same time: one row per shard, such as a count.
    pub async fn get_results<R, Q>(self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R>
            + RunQueryDsl<AnyConnection>
            + Clone
            + Send
            + 'static,
        R: Send + 'static,
    {
        try_join_all(self.0.into_iter().map(|mut db| {
            let query = query.clone();
            async move { db.get_result(query).await }
        }))
        .await
    }

    pub fn into_vec(self) -> Vec<AsyncDb<'a>> {
        self.0
    }
}
