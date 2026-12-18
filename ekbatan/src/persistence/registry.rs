use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::aio::AsyncDatabaseRegistry;
use crate::persistence::transaction::ShardPools;
use crate::{ConnectionProvider, Error, ShardIdentifier, ShardingConfig, TransactionManager};

/// What to do with a shard this deployment has no database for: Java's `UnknownShardPolicy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnknownShardPolicy {
    /// Route to the default shard (Java's default, `USE_DEFAULT_SHARD`).
    #[default]
    UseDefaultShard,
    /// Refuse with `Error::UnknownShard` (Java's `FAIL`).
    Fail,
}

impl std::str::FromStr for UnknownShardPolicy {
    type Err = Error;

    /// Java's `UnknownShardPolicy.from`: case, `_` and `-` ignored, so `USE_DEFAULT_SHARD`,
    /// `useDefaultShard` and `use-default-shard` all read; blank is `UseDefaultShard`.
    fn from_str(value: &str) -> Result<Self, Error> {
        let normalised: String = value
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalised.as_str() {
            "" | "usedefaultshard" => Ok(UnknownShardPolicy::UseDefaultShard),
            "fail" => Ok(UnknownShardPolicy::Fail),
            _ => Err(Error::Config(format!(
                "unknown_shard_policy '{value}' is neither USE_DEFAULT_SHARD nor FAIL"
            ))),
        }
    }
}

/// Every shard's pools, the default shard and the policy: what both registries are made of.
#[derive(Clone)]
pub(crate) struct Shards {
    pub(crate) pools: BTreeMap<ShardIdentifier, ShardPools>,
    pub(crate) default_shard: ShardIdentifier,
    pub(crate) unknown_shard_policy: UnknownShardPolicy,
}

impl Shards {
    pub(crate) fn new(
        default_shard: ShardIdentifier,
        pools: impl IntoIterator<Item = ShardPools>,
    ) -> Result<Self, Error> {
        let pools: BTreeMap<_, _> = pools
            .into_iter()
            .map(|shard| (shard.shard_identifier, shard))
            .collect();
        if !pools.contains_key(&default_shard) {
            return Err(Error::UnknownShard(default_shard));
        }
        Ok(Shards {
            pools,
            default_shard,
            unknown_shard_policy: UnknownShardPolicy::default(),
        })
    }

    /// Every shard of the config: a pool for its `primary_config`, and one for its
    /// `secondary_config` when it has one (else replica reads use the primary), as Java's
    /// `DatabaseRegistry.fromConfig`. Pools open no connection until first used.
    pub(crate) fn from_sharding_config(config: &ShardingConfig) -> Result<Self, Error> {
        config.validate()?;
        let mut pools = Vec::new();
        for (shard, _, member) in config.shards() {
            let primary = ConnectionProvider::from_config(member.primary_config())?;
            // A replica only reads: its pool takes a server that only reads.
            let secondary = member
                .secondary_config()
                .map(ConnectionProvider::replica_from_config)
                .transpose()?;
            pools.push(ShardPools::new(shard, primary, secondary));
        }
        let mut shards = Shards::new(config.default_shard, pools)?;
        shards.unknown_shard_policy = config.unknown_shard_policy;
        Ok(shards)
    }

    /// `shard`, or the default shard when `shard` has no database and the policy says so: Java's
    /// `effectiveShard(shard)`.
    pub(crate) fn effective_shard(&self, shard: ShardIdentifier) -> Result<ShardIdentifier, Error> {
        if self.pools.contains_key(&shard) {
            return Ok(shard);
        }
        match self.unknown_shard_policy {
            UnknownShardPolicy::UseDefaultShard => {
                tracing::warn!(
                    "Shard {shard:?} is not registered, routing to default {:?} [registered={:?}]",
                    self.default_shard,
                    self.pools.keys().collect::<Vec<_>>()
                );
                Ok(self.default_shard)
            }
            UnknownShardPolicy::Fail => Err(Error::UnknownShard(shard)),
        }
    }

    /// The shard's pools, after `effective_shard`.
    pub(crate) fn pools(&self, shard: ShardIdentifier) -> Result<&ShardPools, Error> {
        let shard = self.effective_shard(shard)?;
        Ok(&self.pools[&shard])
    }

    /// `Debug` for both registries (`name`, holding `manager`s): the shards, the default, the
    /// policy and each pool's state; never a URL or login, so a `#[derive(Debug)]` repository is
    /// safe to log.
    pub(crate) fn fmt_as(
        &self,
        name: &str,
        manager: &str,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        struct Pools<'a>(&'a BTreeMap<ShardIdentifier, ShardPools>, &'a str);
        impl fmt::Debug for Pools<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let mut map = f.debug_map();
                for (shard, pools) in self.0 {
                    map.key(shard).value(&Manager(pools, self.1));
                }
                map.finish()
            }
        }
        struct Manager<'a>(&'a ShardPools, &'a str);
        impl fmt::Debug for Manager<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt_as(self.1, f)
            }
        }
        f.debug_struct(name)
            .field("transaction_managers", &Pools(&self.pools, manager))
            .field("default_shard", &self.default_shard)
            .field("unknown_shard_policy", &self.unknown_shard_policy)
            .finish()
    }
}

/// Every shard's `TransactionManager`, and with them every pool, blocking: Java's
/// `DatabaseRegistry`. Its statements and `close()` wait for the database.
///
/// Its async twin is `aio::AsyncDatabaseRegistry`, over the same pools (`as_async()`); an async
/// program builds and holds that one instead, so no blocking method is there to call by mistake.
/// Cheap to clone: clones share the pools, so pass it around as it is, without an `Arc`. `Debug`
/// shows the shards, the default shard, the policy and each pool's state; never a URL or login.
#[derive(Clone)]
pub struct DatabaseRegistry(pub(crate) Arc<Shards>);

impl DatabaseRegistry {
    pub fn new(
        default_shard: ShardIdentifier,
        transaction_managers: impl IntoIterator<Item = TransactionManager>,
    ) -> Result<Self, Error> {
        Ok(DatabaseRegistry(Arc::new(Shards::new(
            default_shard,
            transaction_managers.into_iter().map(|manager| manager.0),
        )?)))
    }

    /// Java's `DatabaseRegistry.Builder.databaseRegistry()`.
    pub fn builder() -> DatabaseRegistryBuilder {
        DatabaseRegistryBuilder::default()
    }

    /// Every shard of the config: a pool for its `primary_config`, and one for its
    /// `secondary_config` when it has one (else replica reads use the primary), as Java's
    /// `DatabaseRegistry.fromConfig`. Pools open no connection until first used.
    pub fn from_sharding_config(config: &ShardingConfig) -> Result<Self, Error> {
        Ok(DatabaseRegistry(Arc::new(Shards::from_sharding_config(
            config,
        )?)))
    }

    /// Every configured shard, in order: Java's `allTransactionManagers()` by key.
    pub fn shards(&self) -> Vec<ShardIdentifier> {
        self.0.pools.keys().copied().collect()
    }

    /// Java's `withUnknownShardPolicy(policy)`.
    pub fn with_unknown_shard_policy(mut self, policy: UnknownShardPolicy) -> Self {
        Arc::make_mut(&mut self.0).unknown_shard_policy = policy;
        self
    }

    /// The default shard's `TransactionManager`: Java's `defaultTransactionManager()`.
    pub fn default_transaction_manager(&self) -> TransactionManager {
        TransactionManager(self.0.pools[&self.0.default_shard].clone())
    }

    /// Every shard's `TransactionManager`, in shard order: Java's `allTransactionManagers()`.
    pub fn all_transaction_managers(&self) -> impl Iterator<Item = TransactionManager> + '_ {
        self.0.pools.values().cloned().map(TransactionManager)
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

    /// The shard's `TransactionManager` (Java's `transactionManager(shard)`), after
    /// `effective_shard`.
    pub fn transaction_manager(&self, shard: ShardIdentifier) -> Result<TransactionManager, Error> {
        Ok(TransactionManager(self.0.pools(shard)?.clone()))
    }

    /// The async twin, over the same pools: statements and `close()` waited on with `.await`.
    pub fn as_async(&self) -> AsyncDatabaseRegistry {
        AsyncDatabaseRegistry(self.0.clone())
    }
}

impl From<AsyncDatabaseRegistry> for DatabaseRegistry {
    fn from(registry: AsyncDatabaseRegistry) -> Self {
        DatabaseRegistry(registry.0)
    }
}

impl fmt::Debug for DatabaseRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt_as("DatabaseRegistry", "TransactionManager", f)
    }
}

/// Java's `DatabaseRegistry.Builder`. The default shard is the one given with
/// `with_default_database`, or the only one when just one is given.
#[derive(Debug, Default)]
pub struct DatabaseRegistryBuilder {
    transaction_managers: Vec<TransactionManager>,
    default_shard: Option<ShardIdentifier>,
    unknown_shard_policy: UnknownShardPolicy,
}

impl DatabaseRegistryBuilder {
    /// A shard that is not the default.
    pub fn with_database(mut self, transaction_manager: TransactionManager) -> Self {
        self.transaction_managers.push(transaction_manager);
        self
    }

    /// The default shard: where the executor writes when an action stages nothing shard-aware.
    pub fn with_default_database(mut self, transaction_manager: TransactionManager) -> Self {
        self.default_shard = Some(transaction_manager.shard_identifier());
        self.transaction_managers.push(transaction_manager);
        self
    }

    /// Optional; `UseDefaultShard` unless set.
    pub fn with_unknown_shard_policy(mut self, policy: UnknownShardPolicy) -> Self {
        self.unknown_shard_policy = policy;
        self
    }

    pub fn build(self) -> Result<DatabaseRegistry, Error> {
        let default_shard = match (self.default_shard, self.transaction_managers.as_slice()) {
            (Some(shard), _) => shard,
            (None, [only]) => only.shard_identifier(),
            (None, []) => {
                return Err(Error::Config(
                    "a DatabaseRegistry needs at least one database".to_owned(),
                ));
            }
            (None, _) => {
                return Err(Error::Config(
                    "several databases and none is the default: use with_default_database"
                        .to_owned(),
                ));
            }
        };
        let mut seen = std::collections::BTreeSet::new();
        for manager in &self.transaction_managers {
            if !seen.insert(manager.shard_identifier()) {
                return Err(Error::Config(format!(
                    "shard {} is registered twice",
                    manager.shard_identifier()
                )));
            }
        }
        Ok(
            DatabaseRegistry::new(default_shard, self.transaction_managers)?
                .with_unknown_shard_policy(self.unknown_shard_policy),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionProvider, DataSourceConfig, Dialect};

    const GLOBAL: ShardIdentifier = ShardIdentifier::new(0, 0);
    const MEXICO: ShardIdentifier = ShardIdentifier::new(1, 0);
    const UNCONFIGURED: ShardIdentifier = ShardIdentifier::new(9, 0);

    /// Pools open nothing until used, so no database is needed here.
    fn registry() -> DatabaseRegistry {
        let config = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/none", 1);
        let managers = [GLOBAL, MEXICO].map(|shard| {
            TransactionManager::new(
                shard,
                ConnectionProvider::from_config(&config).unwrap(),
                None,
            )
        });
        DatabaseRegistry::new(GLOBAL, managers).unwrap()
    }

    #[tokio::test]
    async fn an_unconfigured_shard_goes_to_the_default_by_default() {
        let registry = registry();
        assert_eq!(
            registry.unknown_shard_policy(),
            UnknownShardPolicy::UseDefaultShard
        );
        assert_eq!(registry.effective_shard(UNCONFIGURED).unwrap(), GLOBAL);
        assert_eq!(registry.effective_shard(MEXICO).unwrap(), MEXICO);
        assert_eq!(
            registry
                .transaction_manager(UNCONFIGURED)
                .unwrap()
                .shard_identifier(),
            GLOBAL
        );
    }

    #[tokio::test]
    async fn an_unconfigured_shard_is_refused_under_fail() {
        let registry = registry().with_unknown_shard_policy(UnknownShardPolicy::Fail);
        assert!(
            matches!(registry.effective_shard(UNCONFIGURED), Err(Error::UnknownShard(shard)) if shard == UNCONFIGURED)
        );
        assert!(registry.primary(UNCONFIGURED).is_err());
        assert_eq!(registry.effective_shard(MEXICO).unwrap(), MEXICO);
    }

    fn manager(shard: ShardIdentifier) -> TransactionManager {
        let config = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/none", 1);
        TransactionManager::new(
            shard,
            ConnectionProvider::from_config(&config).unwrap(),
            None,
        )
    }

    #[tokio::test]
    async fn the_builder_picks_the_default_as_javas_does() {
        let registry = DatabaseRegistry::builder()
            .with_database(manager(MEXICO))
            .with_default_database(manager(GLOBAL))
            .with_unknown_shard_policy(UnknownShardPolicy::Fail)
            .build()
            .unwrap();
        assert_eq!(registry.default_shard(), GLOBAL);
        assert_eq!(
            registry.default_transaction_manager().shard_identifier(),
            GLOBAL
        );
        let all: Vec<_> = registry
            .all_transaction_managers()
            .map(|manager| manager.shard_identifier())
            .collect();
        assert_eq!(all, [GLOBAL, MEXICO]);
        assert!(matches!(
            registry.effective_shard(UNCONFIGURED),
            Err(Error::UnknownShard(_))
        ));
        let only = DatabaseRegistry::builder()
            .with_database(manager(MEXICO))
            .build()
            .unwrap();
        assert_eq!(only.default_shard(), MEXICO);
        assert!(DatabaseRegistry::builder().build().is_err());
        assert!(
            DatabaseRegistry::builder()
                .with_database(manager(GLOBAL))
                .with_database(manager(MEXICO))
                .build()
                .is_err()
        );
        assert!(
            DatabaseRegistry::builder()
                .with_default_database(manager(GLOBAL))
                .with_database(manager(GLOBAL))
                .build()
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_blocking_and_async_registries_share_one_set_of_pools() {
        let blocking = registry().with_unknown_shard_policy(UnknownShardPolicy::Fail);
        let async_registry = blocking.as_async();
        assert!(Arc::ptr_eq(&blocking.0, &async_registry.0));
        assert!(Arc::ptr_eq(&async_registry.blocking().0, &blocking.0));
        assert!(Arc::ptr_eq(
            &crate::aio::AsyncDatabaseRegistry::from(blocking.clone()).0,
            &blocking.0
        ));
        assert_eq!(
            async_registry.unknown_shard_policy(),
            UnknownShardPolicy::Fail
        );
        assert_eq!(async_registry.shards(), blocking.shards());
        let manager = async_registry.transaction_manager(MEXICO).unwrap();
        assert_eq!(manager.blocking().shard_identifier(), MEXICO);
        let built = crate::aio::AsyncDatabaseRegistry::builder()
            .with_database(manager.clone())
            .build()
            .unwrap();
        assert_eq!(built.default_shard(), MEXICO);
    }

    #[test]
    fn the_policy_reads_as_javas_does() {
        for text in [
            "USE_DEFAULT_SHARD",
            "useDefaultShard",
            "use-default-shard",
            " ",
            "",
        ] {
            assert_eq!(
                text.parse::<UnknownShardPolicy>().ok(),
                Some(UnknownShardPolicy::UseDefaultShard),
                "{text:?}"
            );
        }
        for text in ["FAIL", "fail", "Fail"] {
            assert_eq!(
                text.parse::<UnknownShardPolicy>().ok(),
                Some(UnknownShardPolicy::Fail)
            );
        }
        assert!("panic".parse::<UnknownShardPolicy>().is_err());
    }
}
