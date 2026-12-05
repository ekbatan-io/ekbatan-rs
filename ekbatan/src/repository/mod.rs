//! Repositories: Java's `io.ekbatan.core.repository`.
//!
//! A repository implements `AbstractRepository` (Java's name): where its databases are, how a
//! row becomes a model or entity and back, how it shards. Its selectors and ready-made methods
//! come in a blocking kind (`blocking::Repository`) and an async kind (`aio::AsyncRepository`),
//! both given to every `AbstractRepository`; `blocking` and `aio` here. `RepositoryRegistry`
//! says which repository writes each type an action stages.

pub(crate) mod aio;
pub(crate) mod blocking;
pub(crate) mod diesel_aio;
mod diesel_table;
mod registry;
pub(crate) mod sql;

pub use diesel_table::{Condition, DieselTable, update_all_sql};
pub use registry::{AnyRepository, RepositoryRegistry, RepositoryRegistryBuilder};

use sea_query::{Iden, Value};

use crate::{
    DatabaseRegistry, Error, Persistable, Record, ShardIdentifier, ShardKey, ShardingStrategy,
};

/// A table, as schemagen writes it: its name and the columns the ready-made methods use.
pub trait Table: Iden + PartialEq + Copy + Send + Sync + 'static {
    const TABLE: Self;
    const ID: Self;
    const VERSION: Self;
    const STATE: Self;
    const COLUMNS: &'static [Self];
}

/// One row of a table, as schemagen writes it: read by sqlx, written as column-value pairs.
pub trait TableRecord: Record + 'static {
    type Table: Table;

    fn values(&self) -> Vec<(Self::Table, Value)>;
}

pub(crate) type TableOf<R> = <<R as AbstractRepository>::Record as TableRecord>::Table;
pub(crate) type IdOf<R> = <<R as AbstractRepository>::Persistable as Persistable>::Id;

/// Where a repository's databases are, and how its ids name shards: what Java's repositories
/// pass to the `AbstractRepository` constructor (`databaseRegistry`, `shardingStrategy`). Rust
/// has no base class to hold them, so a repository hands them over through these two methods.
///
/// `#[repository]` writes this impl (with the `database_registry` field and `new()`); write it
/// by hand only when that doesn't fit.
///
/// ```
/// use std::sync::Arc;
/// use ekbatan::{DatabaseRegistry, RepositoryDatabases, ShardingStrategy, repository};
///
/// #[repository(sharding = EmbeddedBits)]
/// pub struct WalletRepository;
///
/// #[repository]
/// pub struct AuditRepository {
///     label: String,
/// }
///
/// fn wire(registry: Arc<DatabaseRegistry>) {
///     let wallets = WalletRepository::new(registry.clone());
///     assert_eq!(wallets.sharding_strategy(), ShardingStrategy::EmbeddedBits);
///     let audit = AuditRepository::new(registry, "audit".to_owned());
///     assert_eq!(audit.sharding_strategy(), ShardingStrategy::NoSharding);
/// }
/// ```
///
/// Refused at compile time: a tuple struct, a generic one, an unknown option, a sharding other
/// than `EmbeddedBits` / `NoSharding`, and a field of its own named `database_registry`.
///
/// ```compile_fail
/// #[ekbatan::repository]
/// pub struct WalletRepository(String);
/// ```
///
/// ```compile_fail
/// #[ekbatan::repository]
/// pub struct WalletRepository<T> { value: T }
/// ```
///
/// ```compile_fail
/// #[ekbatan::repository(sharding = Hashed)]
/// pub struct WalletRepository;
/// ```
///
/// ```compile_fail
/// #[ekbatan::repository(table = Wallets)]
/// pub struct WalletRepository;
/// ```
///
/// ```compile_fail
/// #[ekbatan::repository]
/// pub struct WalletRepository { database_registry: String }
/// ```
pub trait RepositoryDatabases: Send + Sync {
    /// Every shard's pools: the repository's way to its databases.
    fn database_registry(&self) -> &DatabaseRegistry;

    /// How ids name shards: `NoSharding` unless overridden, as Java's repositories default to
    /// `NoShardingStrategy`.
    fn sharding_strategy(&self) -> ShardingStrategy {
        ShardingStrategy::NoSharding
    }
}

/// Java's `AbstractRepository` (and its `ModelRepository` / `EntityRepository`, which differ
/// only in what they store): how a row becomes a model or entity and back (`from_record` /
/// `to_record`, as in Java). With `RepositoryDatabases` (where the databases are), the
/// selectors and the ready-made methods work from that, with Java's SQL.
pub trait AbstractRepository: RepositoryDatabases {
    type Persistable: Persistable;
    /// The row type schemagen generates for the table. While the move onto Diesel is under way
    /// (docs/DIESEL-REWRITE.md) it is a sea-query `TableRecord` or a Diesel `DieselTable`; the
    /// ready-made methods of each kind ask for theirs.
    type Record: Send + Sync + 'static;

    fn from_record(record: Self::Record) -> Result<Self::Persistable, Error>;
    fn to_record(persistable: &Self::Persistable) -> Self::Record;

    /// The shard a key names through this repository's strategy, or the default shard; then the
    /// registry's unknown-shard policy. Java's `effectiveShard(...)`.
    fn effective_shard(&self, key: impl ShardKey) -> Result<ShardIdentifier, Error> {
        let registry = self.database_registry();
        let shard = key
            .resolve(self.sharding_strategy())
            .unwrap_or_else(|| registry.default_shard());
        registry.effective_shard(shard)
    }

    /// The one shard all `models` are on: Java's `effectiveShard(Collection)`, which refuses
    /// models on two shards with `CrossShardException`.
    fn shard_of_all(&self, models: &[Self::Persistable]) -> Result<ShardIdentifier, Error> {
        if self.sharding_strategy() == ShardingStrategy::NoSharding {
            return Ok(self.database_registry().default_shard());
        }
        let mut first = None;
        for model in models {
            let shard = self.effective_shard(model.id())?;
            match first {
                None => first = Some(shard),
                Some(first) if first != shard => {
                    return Err(Error::CrossShard {
                        first,
                        second: shard,
                    });
                }
                Some(_) => {}
            }
        }
        Ok(first.unwrap_or_else(|| self.database_registry().default_shard()))
    }
}
