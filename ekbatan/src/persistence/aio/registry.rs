//! `AsyncDatabaseRegistry`: every shard's databases, waited on with `.await`.

use std::fmt;
use std::sync::Arc;

use crate::aio::AsyncTransactionManager;
use crate::persistence::DatabaseRegistryBuilder;
use crate::persistence::registry::Shards;
use crate::{
    AsyncDb, AsyncDbs, DatabaseRegistry, Error, ShardIdentifier, ShardingConfig, UnknownShardPolicy,
};

/// Every shard's `AsyncTransactionManager`, and with them every pool, waited on with `.await`
/// (Python's `AsyncDatabaseRegistry`; Java's `DatabaseRegistry`). It has only async methods, so
/// async code holding it can't call a blocking one by mistake. An async app builds this one
/// (`from_sharding_config`, `new`, `builder`).
///
/// Its blocking twin is `DatabaseRegistry`, over the same pools (`blocking()`), for blocking code
/// in an async app. Cheap to clone: clones share the pools, so pass it around as it is, without
/// an `Arc`. `Debug` shows the shards, the default shard, the policy and each pool's state; never
/// a URL or login.
#[derive(Clone)]
pub struct AsyncDatabaseRegistry(pub(crate) Arc<Shards>);

impl AsyncDatabaseRegistry {
    pub fn new(
        default_shard: ShardIdentifier,
        transaction_managers: impl IntoIterator<Item = AsyncTransactionManager>,
    ) -> Result<Self, Error> {
        Ok(AsyncDatabaseRegistry(Arc::new(Shards::new(
            default_shard,
            transaction_managers.into_iter().map(|manager| manager.0),
        )?)))
    }

    /// Java's `DatabaseRegistry.Builder.databaseRegistry()`.
    pub fn builder() -> AsyncDatabaseRegistryBuilder {
        AsyncDatabaseRegistryBuilder::default()
    }

    /// Every shard of the config: a pool for its `primary_config`, and one for its
    /// `secondary_config` when it has one (else replica reads use the primary), as Java's
    /// `DatabaseRegistry.fromConfig`. Pools open no connection until first used.
    pub fn from_sharding_config(config: &ShardingConfig) -> Result<Self, Error> {
        Ok(AsyncDatabaseRegistry(Arc::new(
            Shards::from_sharding_config(config)?,
        )))
    }

    /// Every configured shard, in order.
    pub fn shards(&self) -> Vec<ShardIdentifier> {
        self.0.pools.keys().copied().collect()
    }

    /// Java's `withUnknownShardPolicy(policy)`.
    pub fn with_unknown_shard_policy(mut self, policy: UnknownShardPolicy) -> Self {
        Arc::make_mut(&mut self.0).unknown_shard_policy = policy;
        self
    }

    /// The schema the event tables (`events`, `event_notifications`) live in: Java's
    /// `withEventlogSchema(name)`. `eventlog` unless set here or by the config's
    /// `sharding.eventlog_schema`; set after loading, this one wins. Refused unless 1 to 63
    /// lowercase letters, digits or underscores, not starting with a digit. The transaction
    /// managers, transactions and dbs this registry hands out carry it to Ekbatan's event
    /// queries (the executor's, the outbox's, the local event handler's jobs'); one taken before
    /// keeps the name it had. No effect on SQLite.
    pub fn with_eventlog_schema(mut self, schema: &str) -> Result<Self, Error> {
        Arc::make_mut(&mut self.0).set_eventlog_schema(schema)?;
        Ok(self)
    }

    /// The event tables' schema: Java's `eventlogSchema`.
    pub fn eventlog_schema(&self) -> &str {
        &self.0.eventlog_schema
    }

    pub fn default_shard(&self) -> ShardIdentifier {
        self.0.default_shard
    }

    pub fn unknown_shard_policy(&self) -> UnknownShardPolicy {
        self.0.unknown_shard_policy
    }

    /// `shard`, or the default shard when `shard` has no database and the policy says so: Java's
    /// `effectiveShard(shard)`.
    pub fn effective_shard(&self, shard: ShardIdentifier) -> Result<ShardIdentifier, Error> {
        self.0.effective_shard(shard)
    }

    /// The shard's transactions, async (Java's `transactionManager(shard)`), after
    /// `effective_shard`.
    pub fn transaction_manager(
        &self,
        shard: ShardIdentifier,
    ) -> Result<AsyncTransactionManager, Error> {
        Ok(AsyncTransactionManager(self.0.pools(shard)?.clone()))
    }

    /// The default shard's transactions: Java's `defaultTransactionManager()`.
    pub fn default_transaction_manager(&self) -> AsyncTransactionManager {
        AsyncTransactionManager(self.0.pools[&self.0.default_shard].clone())
    }

    /// Every shard's transactions, in shard order: Java's `allTransactionManagers()`.
    pub fn all_transaction_managers(&self) -> impl Iterator<Item = AsyncTransactionManager> + '_ {
        self.0.pools.values().cloned().map(AsyncTransactionManager)
    }

    /// Queries on the shard's primary pool: Java's `primary.get(shard)`.
    pub fn primary(&self, shard: ShardIdentifier) -> Result<AsyncDb<'_>, Error> {
        Ok(self.0.pools(shard)?.primary_db())
    }

    /// Queries on the shard's replica pool (the primary's when it has none).
    pub fn secondary(&self, shard: ShardIdentifier) -> Result<AsyncDb<'_>, Error> {
        Ok(self.0.pools(shard)?.secondary_db())
    }

    /// Every shard's primary pool.
    pub fn primaries(&self) -> AsyncDbs<'_> {
        AsyncDbs(
            self.0
                .pools
                .values()
                .map(|pools| pools.primary_db())
                .collect(),
        )
    }

    /// Every shard's replica pool.
    pub fn secondaries(&self) -> AsyncDbs<'_> {
        AsyncDbs(
            self.0
                .pools
                .values()
                .map(|pools| pools.secondary_db())
                .collect(),
        )
    }

    /// Closes every pool: Java's `close()`.
    pub async fn close(&self) {
        for pools in self.0.pools.values() {
            pools.primary.close().await;
            pools.secondary.close().await;
        }
    }

    /// The blocking twin, over the same pools: for blocking code in an async app, such as a
    /// blocking job.
    pub fn blocking(&self) -> DatabaseRegistry {
        DatabaseRegistry(self.0.clone())
    }
}

impl From<DatabaseRegistry> for AsyncDatabaseRegistry {
    fn from(registry: DatabaseRegistry) -> Self {
        AsyncDatabaseRegistry(registry.0)
    }
}

impl fmt::Debug for AsyncDatabaseRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .fmt_as("AsyncDatabaseRegistry", "AsyncTransactionManager", f)
    }
}

/// Java's `DatabaseRegistry.Builder`, for the async registry (Python's
/// `AsyncDatabaseRegistryBuilder`). The default shard is the one given with
/// `with_default_database`, or the only one when just one is given.
#[derive(Debug, Default)]
pub struct AsyncDatabaseRegistryBuilder(DatabaseRegistryBuilder);

impl AsyncDatabaseRegistryBuilder {
    /// A shard that is not the default.
    pub fn with_database(self, transaction_manager: AsyncTransactionManager) -> Self {
        AsyncDatabaseRegistryBuilder(self.0.with_database(transaction_manager.into()))
    }

    /// The default shard: where the executor writes when an action stages nothing shard-aware.
    pub fn with_default_database(self, transaction_manager: AsyncTransactionManager) -> Self {
        AsyncDatabaseRegistryBuilder(self.0.with_default_database(transaction_manager.into()))
    }

    /// Optional; `UseDefaultShard` unless set.
    pub fn with_unknown_shard_policy(self, policy: UnknownShardPolicy) -> Self {
        AsyncDatabaseRegistryBuilder(self.0.with_unknown_shard_policy(policy))
    }

    /// Optional; `eventlog` unless set. Checked by `build`, as `AsyncDatabaseRegistry`'s
    /// `with_eventlog_schema` checks it.
    pub fn with_eventlog_schema(self, schema: impl Into<String>) -> Self {
        AsyncDatabaseRegistryBuilder(self.0.with_eventlog_schema(schema))
    }

    pub fn build(self) -> Result<AsyncDatabaseRegistry, Error> {
        self.0.build().map(AsyncDatabaseRegistry::from)
    }
}
