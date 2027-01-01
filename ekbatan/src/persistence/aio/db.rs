//! `AsyncDb` and `AsyncDbs`: where Diesel queries run, waited on with `.await`. `blocking::Db` is
//! the blocking twin.
//!
//! A query may use values the caller lends: `wallets::currency.eq(currency)` with
//! `currency: &str`. Each query method returns a boxed future, as Rust can't yet prove an unboxed
//! one `Send` when its query borrows, and a spawned task or a web handler needs `Send`.

use diesel::result::{DatabaseErrorKind, OptionalExtension};
use diesel_async::RunQueryDsl;
use diesel_async::methods::{ExecuteDsl, LoadQuery};
use futures_util::future::{BoxFuture, try_join_all};

use crate::persistence::connection::mark_broken;
use crate::persistence::{DEFAULT_EVENTLOG_SCHEMA, DieselPool};
use crate::{AnyConnection, Dialect, Error};

/// Where Diesel queries run: jOOQ's `DSLContext`. On a pool, each query borrows a connection
/// just while it runs; on a held connection (a transaction's), every query uses that one.
pub struct AsyncDb<'a> {
    target: Target<'a>,
    dialect: Dialect,
    eventlog_schema: &'a str,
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
            eventlog_schema: DEFAULT_EVENTLOG_SCHEMA,
        }
    }

    pub(crate) fn on_connection(connection: &'a mut AnyConnection, dialect: Dialect) -> Self {
        AsyncDb {
            target: Target::Connection(connection),
            dialect,
            eventlog_schema: DEFAULT_EVENTLOG_SCHEMA,
        }
    }

    /// The same, with the event tables in `schema`: what a registry's dbs and transactions
    /// carry.
    pub(crate) fn in_eventlog_schema(mut self, schema: &'a str) -> Self {
        self.eventlog_schema = schema;
        self
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// The schema Ekbatan's event queries on this db name the event tables in: the registry's
    /// `eventlog_schema` when the db came from a registry or from one of its transactions,
    /// `eventlog` otherwise. The app's own queries are never changed by it.
    pub fn eventlog_schema(&self) -> &str {
        self.eventlog_schema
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
                let result = work(&mut connection).await;
                discard_if_lost(&mut connection, result)
            }
            Target::Connection(connection) => {
                let result = work(connection).await;
                discard_if_lost(connection, result)
            }
        }
    }

    /// Every row a query gives back.
    pub fn load<'f, 'q: 'f, R, Q>(&'f mut self, query: Q) -> BoxFuture<'f, Result<Vec<R>, Error>>
    where
        Q: LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'q,
        R: Send + 'static,
    {
        Box::pin(async move {
            match &mut self.target {
                Target::Pool(pool) => {
                    let mut connection = pool.get().await?;
                    let result = query.load(&mut *connection).await.map_err(Error::from);
                    discard_if_lost(&mut connection, result)
                }
                Target::Connection(connection) => {
                    let result = query.load(&mut **connection).await.map_err(Error::from);
                    discard_if_lost(connection, result)
                }
            }
        })
    }

    /// The one row a query gives back; none is `Error::Database(NotFound)`.
    pub fn get_result<'f, 'q: 'f, R, Q>(&'f mut self, query: Q) -> BoxFuture<'f, Result<R, Error>>
    where
        Q: LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'q,
        R: Send + 'static,
    {
        Box::pin(async move {
            match &mut self.target {
                Target::Pool(pool) => {
                    let mut connection = pool.get().await?;
                    let result = query
                        .get_result(&mut *connection)
                        .await
                        .map_err(Error::from);
                    discard_if_lost(&mut connection, result)
                }
                Target::Connection(connection) => {
                    let result = query
                        .get_result(&mut **connection)
                        .await
                        .map_err(Error::from);
                    discard_if_lost(connection, result)
                }
            }
        })
    }

    /// The first row a query gives back, if any.
    pub fn get_optional<'f, 'q: 'f, R, Q>(
        &'f mut self,
        query: Q,
    ) -> BoxFuture<'f, Result<Option<R>, Error>>
    where
        Q: LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'q,
        R: Send + 'static,
    {
        Box::pin(async move {
            match &mut self.target {
                Target::Pool(pool) => {
                    let mut connection = pool.get().await?;
                    let result = query.get_result(&mut *connection).await.optional();
                    discard_if_lost(&mut connection, result.map_err(Error::from))
                }
                Target::Connection(connection) => {
                    let result = query.get_result(&mut **connection).await.optional();
                    discard_if_lost(connection, result.map_err(Error::from))
                }
            }
        })
    }

    /// INSERT, UPDATE or DELETE. Returns how many rows it changed.
    pub fn execute<'f, Q>(&'f mut self, query: Q) -> BoxFuture<'f, Result<usize, Error>>
    where
        Q: ExecuteDsl<AnyConnection> + RunQueryDsl<AnyConnection> + Send + 'f,
    {
        Box::pin(async move {
            match &mut self.target {
                Target::Pool(pool) => {
                    let mut connection = pool.get().await?;
                    let result = query.execute(&mut *connection).await.map_err(Error::from);
                    discard_if_lost(&mut connection, result)
                }
                Target::Connection(connection) => {
                    let result = query.execute(&mut **connection).await.map_err(Error::from);
                    discard_if_lost(connection, result)
                }
            }
        })
    }
}

/// Passes `result` on; when it failed because its connection is gone, the connection is marked
/// broken first, so the pool throws it away when it comes back instead of lending it again - even
/// within the half second it would lend it unchecked.
fn discard_if_lost<R>(
    connection: &mut AnyConnection,
    result: Result<R, Error>,
) -> Result<R, Error> {
    if let Err(Error::Database(error)) = &result
        && connection_lost(error)
    {
        mark_broken(connection);
    }
    result
}

/// The SQLSTATEs besides class 08 (connection exception) that HikariCP, Java's pool, takes to
/// mean a connection is gone: feature not supported, disconnect error, and PostgreSQL's three
/// for a server ending the session, crashing or starting. (HikariCP's list also has two only
/// Sybase sends, and three vendor error numbers, which Diesel doesn't pass on.)
const LOST_CONNECTION_STATES: [&str; 5] = ["0A000", "01002", "57P01", "57P02", "57P03"];

/// Whether a query failed because its connection is gone, as HikariCP decides it: the driver
/// lost the connection, or the database said so by its SQLSTATE. A session the server ends
/// answers the query in flight with 57P01 before closing, and PostgreSQL's driver may not have
/// seen the close by the time the connection goes back to the pool.
fn connection_lost(error: &diesel::result::Error) -> bool {
    let diesel::result::Error::DatabaseError(kind, info) = error else {
        return false;
    };
    matches!(
        kind,
        DatabaseErrorKind::ClosedConnection | DatabaseErrorKind::UnableToSendCommand
    ) || info.sqlstate().is_some_and(|code| {
        let code = code.as_str();
        code.starts_with("08") || LOST_CONNECTION_STATES.contains(&code)
    })
}

/// One `AsyncDb` per shard, for asking every shard at once: Java's `dbs()` / `readonlyDbs()`.
pub struct AsyncDbs<'a>(pub Vec<AsyncDb<'a>>);

impl<'a> AsyncDbs<'a> {
    /// Runs `query` on every shard at the same time and returns all the rows.
    pub fn load<'f, 'q: 'f, R, Q>(self, query: Q) -> BoxFuture<'f, Result<Vec<R>, Error>>
    where
        'a: 'f,
        Q: LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Clone + Send + 'q,
        R: Send + 'static,
    {
        Box::pin(async move {
            let per_shard = try_join_all(self.0.into_iter().map(|mut db| {
                let query = query.clone();
                async move { db.load(query).await }
            }))
            .await?;
            Ok(per_shard.into_iter().flatten().collect())
        })
    }

    /// Runs `query` on every shard at the same time: one row per shard, such as a count.
    pub fn get_results<'f, 'q: 'f, R, Q>(self, query: Q) -> BoxFuture<'f, Result<Vec<R>, Error>>
    where
        'a: 'f,
        Q: LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Clone + Send + 'q,
        R: Send + 'static,
    {
        Box::pin(async move {
            try_join_all(self.0.into_iter().map(|mut db| {
                let query = query.clone();
                async move { db.get_result(query).await }
            }))
            .await
        })
    }

    pub fn into_vec(self) -> Vec<AsyncDb<'a>> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use diesel::result::{DatabaseErrorInformation, DatabaseErrorKind, Error, SqlState};

    use super::connection_lost;

    /// A server error with only a SQLSTATE, as a driver reports one.
    struct Coded(&'static str);

    impl DatabaseErrorInformation for Coded {
        fn message(&self) -> &str {
            "an error"
        }
        fn details(&self) -> Option<&str> {
            None
        }
        fn hint(&self) -> Option<&str> {
            None
        }
        fn table_name(&self) -> Option<&str> {
            None
        }
        fn column_name(&self) -> Option<&str> {
            None
        }
        fn constraint_name(&self) -> Option<&str> {
            None
        }
        fn statement_position(&self) -> Option<i32> {
            None
        }
        fn sqlstate(&self) -> Option<SqlState> {
            self.0.parse().ok()
        }
    }

    fn coded(code: &'static str) -> Error {
        Error::DatabaseError(DatabaseErrorKind::Unknown, Box::new(Coded(code)))
    }

    #[test]
    fn a_connection_is_lost_by_hikaris_codes_and_by_the_driver_only() {
        // The session ended by the server (pg_terminate_backend), a shutdown, a server starting,
        // the connection exceptions, and the rest of HikariCP's list.
        for code in [
            "57P01", "57P02", "57P03", "08000", "08006", "08S01", "0A000", "01002",
        ] {
            assert!(connection_lost(&coded(code)), "{code}");
        }
        for kind in [
            DatabaseErrorKind::ClosedConnection,
            DatabaseErrorKind::UnableToSendCommand,
        ] {
            assert!(connection_lost(&Error::DatabaseError(
                kind,
                Box::new("closed".to_owned())
            )));
        }
        // A broken query or a busy row is not a lost connection.
        for code in ["23505", "40001", "55P03", "57014", "42P01"] {
            assert!(!connection_lost(&coded(code)), "{code}");
        }
        assert!(!connection_lost(&Error::NotFound));
        assert!(!connection_lost(&Error::RollbackTransaction));
    }
}
