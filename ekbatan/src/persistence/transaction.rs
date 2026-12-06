use std::fmt;

use crate::aio::AsyncTransactionManager;
use crate::{ConnectionProvider, Dialect, ShardIdentifier};

/// One shard's pools: what both transaction managers are made of. Cloning shares the pools.
#[derive(Clone)]
pub(crate) struct ShardPools {
    pub(crate) shard_identifier: ShardIdentifier,
    pub(crate) primary: ConnectionProvider,
    pub(crate) secondary: ConnectionProvider,
}

impl ShardPools {
    /// `secondary` is the replica's pool. Without one, replica reads use the primary's pool,
    /// as in Java.
    pub(crate) fn new(
        shard_identifier: ShardIdentifier,
        primary: ConnectionProvider,
        secondary: Option<ConnectionProvider>,
    ) -> Self {
        let secondary = secondary.unwrap_or_else(|| primary.clone());
        ShardPools {
            shard_identifier,
            primary,
            secondary,
        }
    }

    /// `Debug` for both managers: the shard and each pool's state; never a URL or login.
    pub(crate) fn fmt_as(&self, name: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(name)
            .field("shard_identifier", &self.shard_identifier)
            .field("primary_connection_provider", &self.primary)
            .field("secondary_connection_provider", &self.secondary)
            .finish()
    }
}

/// One shard's pools and transactions, blocking: Java's `TransactionManager`. `begin` and
/// `in_transaction` wait for the database. Statements outside a transaction borrow from the
/// pools (through `DatabaseRegistry`); a transaction holds one primary connection from `begin`
/// until it ends.
///
/// Its async twin is `aio::AsyncTransactionManager`, over the same pools (`as_async()`). An async
/// program holds that one instead, so a blocking `in_transaction` is never there to call by
/// mistake. Cloning shares the pools. `Debug` shows the shard and each pool's state; never a URL
/// or login.
#[derive(Clone)]
pub struct TransactionManager(pub(crate) ShardPools);

impl TransactionManager {
    /// `secondary` is the replica's pool. Without one, replica reads use the primary's pool,
    /// as in Java.
    pub fn new(
        shard_identifier: ShardIdentifier,
        primary: ConnectionProvider,
        secondary: Option<ConnectionProvider>,
    ) -> Self {
        TransactionManager(ShardPools::new(shard_identifier, primary, secondary))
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

    /// The async twin, over the same pools: `begin().await`, `in_transaction(...).await`.
    pub fn as_async(&self) -> AsyncTransactionManager {
        AsyncTransactionManager(self.0.clone())
    }
}

impl From<AsyncTransactionManager> for TransactionManager {
    fn from(manager: AsyncTransactionManager) -> Self {
        TransactionManager(manager.0)
    }
}

impl fmt::Debug for TransactionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt_as("TransactionManager", f)
    }
}
