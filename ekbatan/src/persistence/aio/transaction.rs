//! `AsyncTransaction` and `AsyncTransactionManager`: transactions waited on with `.await`.
//! `blocking::Transaction` and `TransactionManager::begin` / `in_transaction` are the blocking twins.

use diesel_async::{AsyncConnection, TransactionManager as _};

use crate::aio::AsyncDb;
use crate::telemetry::{FutureExt, transaction_span};
use crate::{AnyConnection, Connection, Error, ShardIdentifier, TransactionManager};

type Manager = <AnyConnection as AsyncConnection>::TransactionManager;

/// A shard's transactions, waited on with `.await`: the async twin of `TransactionManager`'s
/// `begin` and `in_transaction` (Python's `AsyncTransactionManager`). `manager.as_async()`.
#[derive(Clone, Copy, Debug)]
pub struct AsyncTransactionManager<'a>(pub(crate) &'a TransactionManager);

impl<'a> AsyncTransactionManager<'a> {
    pub fn shard_identifier(&self) -> ShardIdentifier {
        self.0.shard_identifier()
    }

    /// Takes a primary connection and opens a transaction on it. End it with `commit()` or
    /// `rollback()`; one dropped without either has its connection discarded (the pool won't
    /// lend a connection left in a transaction), and the database rolls it back.
    pub async fn begin(&self) -> Result<AsyncTransaction, Error> {
        let connection = self.0.primary_connection_provider().acquire().await?;
        AsyncTransaction::begin(connection, self.0.shard_identifier()).await
    }

    /// Java's `inTransaction(block)`: commits if the block returns `Ok`, rolls back if it
    /// returns `Err`, keeping the block's error as Java does.
    pub async fn in_transaction<R>(
        &self,
        block: impl AsyncFnOnce(&mut AsyncTransaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let span = transaction_span(self.0.shard_identifier());
        let result = async {
            let mut tx = self.begin().await?;
            match block(&mut tx).await {
                Ok(value) => {
                    tx.commit().await?;
                    Ok(value)
                }
                Err(error) => {
                    let _ = tx.rollback().await;
                    Err(error)
                }
            }
        }
        .with_context(span.context())
        .await;
        span.finish(result)
    }
}

/// A connection with a transaction open on it: Java's `Transaction`, a JDBC `Connection` with
/// auto-commit off.
pub struct AsyncTransaction {
    connection: Connection,
    shard_identifier: ShardIdentifier,
}

impl AsyncTransaction {
    async fn begin(
        mut connection: Connection,
        shard_identifier: ShardIdentifier,
    ) -> Result<Self, Error> {
        Manager::begin_transaction(connection.connection()).await?;
        Ok(AsyncTransaction {
            connection,
            shard_identifier,
        })
    }

    pub fn shard(&self) -> ShardIdentifier {
        self.shard_identifier
    }

    /// Queries inside the transaction.
    pub fn db(&mut self) -> AsyncDb<'_> {
        self.connection.db()
    }

    /// The connection itself, for a Diesel query run directly on it.
    pub fn connection(&mut self) -> &mut AnyConnection {
        self.connection.connection()
    }

    /// Diesel's transaction manager follows a failed `COMMIT` with a `ROLLBACK`, as Java does;
    /// a connection it couldn't bring back is discarded by the pool.
    pub async fn commit(mut self) -> Result<(), Error> {
        Ok(Manager::commit_transaction(self.connection.connection()).await?)
    }

    pub async fn rollback(mut self) -> Result<(), Error> {
        Ok(Manager::rollback_transaction(self.connection.connection()).await?)
    }
}
