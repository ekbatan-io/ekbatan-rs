//! `AsyncTransaction` and `AsyncTransactionManager`: transactions waited on with `.await`.
//! `blocking::Transaction` and `TransactionManager::begin` / `in_transaction` are the blocking twins.

use std::sync::Arc;

use diesel_async::{AsyncConnection, TransactionManager as _};
use tracing::{debug, warn};

use crate::TransactionManager;
use crate::aio::AsyncDb;
use crate::persistence::connect::is_broken;
use crate::persistence::connection::mark_broken;
use crate::persistence::transaction::ShardPools;
use crate::telemetry::{FutureExt, transaction_span};
use crate::{AnyConnection, Connection, ConnectionProvider, Dialect, Error, ShardIdentifier};

type Manager = <AnyConnection as AsyncConnection>::TransactionManager;

/// One shard's pools and transactions, waited on with `.await` (Python's
/// `AsyncTransactionManager`; Java's `TransactionManager`). It has only async methods, so async
/// code holding it can't call a blocking `in_transaction` by mistake. Its blocking twin is
/// `TransactionManager`, over the same pools (`blocking()`). Cloning shares the pools.
///
/// ```
/// use ekbatan::aio::AsyncDatabaseRegistry;
/// use ekbatan::{Error, ShardIdentifier};
///
/// async fn transfer(registry: &AsyncDatabaseRegistry) -> Result<(), Error> {
///     let manager = registry.transaction_manager(ShardIdentifier::DEFAULT)?;
///     manager.in_transaction(async |_tx| Ok(())).await?;
///     Ok(())
/// }
/// ```
///
/// The blocking form, written by mistake, doesn't compile on it:
///
/// ```compile_fail
/// use ekbatan::aio::AsyncDatabaseRegistry;
/// use ekbatan::{Error, ShardIdentifier};
///
/// async fn transfer(registry: &AsyncDatabaseRegistry) -> Result<(), Error> {
///     let manager = registry.transaction_manager(ShardIdentifier::DEFAULT)?;
///     manager.in_transaction(|_tx| Ok(()))?;
///     Ok(())
/// }
/// ```
#[derive(Clone)]
pub struct AsyncTransactionManager(pub(crate) ShardPools);

impl AsyncTransactionManager {
    /// `secondary` is the replica's pool. Without one, replica reads use the primary's pool,
    /// as in Java.
    pub fn new(
        shard_identifier: ShardIdentifier,
        primary: ConnectionProvider,
        secondary: Option<ConnectionProvider>,
    ) -> Self {
        AsyncTransactionManager(ShardPools::new(shard_identifier, primary, secondary))
    }

    pub fn shard_identifier(&self) -> ShardIdentifier {
        self.0.shard_identifier
    }

    pub fn dialect(&self) -> Dialect {
        self.0.primary.dialect()
    }

    pub fn primary_connection_provider(&self) -> &ConnectionProvider {
        &self.0.primary
    }

    pub fn secondary_connection_provider(&self) -> &ConnectionProvider {
        &self.0.secondary
    }

    /// The blocking twin, over the same pools: for blocking code in an async app, such as a
    /// blocking job.
    pub fn blocking(&self) -> TransactionManager {
        TransactionManager(self.0.clone())
    }

    /// Takes a primary connection and opens a transaction on it. End it with `commit()` or
    /// `rollback()`; one dropped without either has its connection discarded (the pool won't
    /// lend a connection left in a transaction), and the database rolls it back.
    pub async fn begin(&self) -> Result<AsyncTransaction, Error> {
        let connection = self.0.primary.acquire().await?;
        AsyncTransaction::begin(
            connection,
            self.0.shard_identifier,
            self.0.eventlog_schema.clone(),
        )
        .await
    }

    /// Java's `inTransaction(block)`: commits if the block returns `Ok`, rolls back if it
    /// returns `Err`, keeping the block's error as Java does.
    pub async fn in_transaction<R>(
        &self,
        block: impl AsyncFnOnce(&mut AsyncTransaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let span = transaction_span(self.0.shard_identifier);
        let result = async {
            let mut tx = self.begin().await?;
            match block(&mut tx).await {
                Ok(value) => {
                    tx.commit().await?;
                    Ok(value)
                }
                Err(error) => {
                    tx.roll_back_after(&error).await;
                    Err(error)
                }
            }
        }
        .with_context(span.context())
        .await;
        span.finish(result)
    }
}

impl From<TransactionManager> for AsyncTransactionManager {
    fn from(manager: TransactionManager) -> Self {
        AsyncTransactionManager(manager.0)
    }
}

impl std::fmt::Debug for AsyncTransactionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt_as("AsyncTransactionManager", f)
    }
}

/// A connection with a transaction open on it: Java's `Transaction`, a JDBC `Connection` with
/// auto-commit off.
pub struct AsyncTransaction {
    connection: Connection,
    shard_identifier: ShardIdentifier,
    eventlog_schema: Arc<str>,
}

impl AsyncTransaction {
    async fn begin(
        mut connection: Connection,
        shard_identifier: ShardIdentifier,
        eventlog_schema: Arc<str>,
    ) -> Result<Self, Error> {
        Manager::begin_transaction(connection.connection()).await?;
        debug!(
            "Transaction started [shard=({},{})]",
            shard_identifier.group, shard_identifier.member
        );
        Ok(AsyncTransaction {
            connection,
            shard_identifier,
            eventlog_schema,
        })
    }

    pub fn shard(&self) -> ShardIdentifier {
        self.shard_identifier
    }

    /// Queries inside the transaction; Ekbatan's event queries on it name the event tables in
    /// the registry's `eventlog_schema`.
    pub fn db(&mut self) -> AsyncDb<'_> {
        self.connection
            .db()
            .in_eventlog_schema(&self.eventlog_schema)
    }

    /// The connection itself, for a Diesel query run directly on it.
    pub fn connection(&mut self) -> &mut AnyConnection {
        self.connection.connection()
    }

    /// Diesel's transaction manager follows a failed `COMMIT` with a `ROLLBACK`, as Java does;
    /// a connection it couldn't bring back is discarded by the pool.
    pub async fn commit(mut self) -> Result<(), Error> {
        let (group, member) = (self.shard_identifier.group, self.shard_identifier.member);
        match Manager::commit_transaction(self.connection.connection()).await {
            Ok(()) => {
                debug!("Transaction committed [shard=({group},{member})]");
                Ok(())
            }
            Err(failed) => {
                let error = Error::from(failed);
                warn!(
                    "Transaction rolled back [shard=({group},{member})]: {}",
                    error.kind()
                );
                if is_broken(self.connection.connection()) {
                    self.evicting("commit", &error);
                }
                Err(error)
            }
        }
    }

    /// Rolls back on purpose: no warning, as nothing failed.
    pub async fn rollback(mut self) -> Result<(), Error> {
        match Manager::rollback_transaction(self.connection.connection()).await {
            Ok(()) => {
                debug!(
                    "Transaction rolled back [shard=({},{})]",
                    self.shard_identifier.group, self.shard_identifier.member
                );
                Ok(())
            }
            Err(failed) => {
                let error = Error::from(failed);
                self.evicting("rollback", &error);
                Err(error)
            }
        }
    }

    /// Rolls back after `cause` ended the work: Java's warning naming the cause's kind, and
    /// another if the rollback failed too, which leaves the connection to be thrown away.
    pub(crate) async fn roll_back_after(mut self, cause: &Error) {
        let rolled_back = Manager::rollback_transaction(self.connection.connection()).await;
        warn!(
            "Transaction rolled back [shard=({},{})]: {}",
            self.shard_identifier.group,
            self.shard_identifier.member,
            cause.kind()
        );
        if let Err(failed) = rolled_back {
            self.evicting("rollback", &Error::from(failed));
        }
    }

    /// The connection's state is in doubt after `what` failed: the pool throws it away when it
    /// comes back. Java's line, which names its own rollback or auto-commit reset.
    fn evicting(&mut self, what: &str, error: &Error) {
        mark_broken(self.connection.connection());
        warn!(
            "Evicting connection from pool - {what} failed leaving it in unknown state \
             [shard=({},{})]: {error}",
            self.shard_identifier.group, self.shard_identifier.member
        );
    }
}
