//! `DieselTransaction`: a Diesel connection with a transaction open on it, waited on with
//! `.await`. Takes over from `AsyncTransaction` (and its name) at the switch
//! (docs/DIESEL-REWRITE.md, step 7).

use diesel_async::{AsyncConnection, TransactionManager as _};

use crate::aio::{AsyncTransactionManager, DieselDb};
use crate::persistence::PooledAnyConnection;
use crate::telemetry::{FutureExt, transaction_span};
use crate::{AnyConnection, Dialect, Error, ShardIdentifier};

type Manager = <AnyConnection as AsyncConnection>::TransactionManager;

impl<'a> AsyncTransactionManager<'a> {
    /// Takes a primary Diesel connection and opens a transaction on it. End it with `commit()`
    /// or `rollback()`; one dropped without either has its connection discarded (the pool won't
    /// lend a connection left in a transaction), and the database rolls it back.
    pub async fn begin_diesel(&self) -> Result<DieselTransaction, Error> {
        let connection = self
            .0
            .primary_connection_provider()
            .diesel_connection()
            .await?;
        DieselTransaction::begin(connection, self.0.shard_identifier(), self.0.dialect()).await
    }

    /// Java's `inTransaction(block)`, on Diesel: commits if the block returns `Ok`, rolls back if
    /// it returns `Err`, keeping the block's error as Java does.
    pub async fn in_diesel_transaction<R>(
        &self,
        block: impl AsyncFnOnce(&mut DieselTransaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let span = transaction_span(self.0.shard_identifier());
        let result = async {
            let mut tx = self.begin_diesel().await?;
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

/// A Diesel connection with a transaction open on it: Java's `Transaction`, a JDBC `Connection`
/// with auto-commit off.
pub struct DieselTransaction {
    connection: PooledAnyConnection,
    shard_identifier: ShardIdentifier,
    dialect: Dialect,
}

impl DieselTransaction {
    async fn begin(
        mut connection: PooledAnyConnection,
        shard_identifier: ShardIdentifier,
        dialect: Dialect,
    ) -> Result<Self, Error> {
        Manager::begin_transaction(&mut *connection).await?;
        Ok(DieselTransaction {
            connection,
            shard_identifier,
            dialect,
        })
    }

    pub fn shard(&self) -> ShardIdentifier {
        self.shard_identifier
    }

    /// Queries inside the transaction.
    pub fn db(&mut self) -> DieselDb<'_> {
        DieselDb::on_connection(&mut self.connection, self.dialect)
    }

    /// The connection itself, for a Diesel query run directly on it.
    pub fn connection(&mut self) -> &mut AnyConnection {
        &mut self.connection
    }

    /// Diesel's transaction manager follows a failed `COMMIT` with a `ROLLBACK`, as Java does;
    /// a connection it couldn't bring back is discarded by the pool.
    pub async fn commit(mut self) -> Result<(), Error> {
        Ok(Manager::commit_transaction(&mut *self.connection).await?)
    }

    pub async fn rollback(mut self) -> Result<(), Error> {
        Ok(Manager::rollback_transaction(&mut *self.connection).await?)
    }
}
