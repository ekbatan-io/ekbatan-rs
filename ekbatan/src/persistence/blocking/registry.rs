//! `DatabaseRegistry`'s statements and `close()`, waited on. `aio::AsyncDatabaseRegistry` is the
//! async twin.

use crate::aio::AsyncDbs;
use crate::blocking::{Db, Dbs, block_on};
use crate::{DatabaseRegistry, Error, ShardIdentifier};

impl DatabaseRegistry {
    /// Statements on the shard's primary pool: Java's `primary.get(shard)`.
    pub fn primary(&self, shard: ShardIdentifier) -> Result<Db<'_>, Error> {
        Ok(Db::new(self.0.pools(shard)?.primary.db()))
    }

    /// Statements on the shard's replica pool (the primary's when it has none).
    pub fn secondary(&self, shard: ShardIdentifier) -> Result<Db<'_>, Error> {
        Ok(Db::new(self.0.pools(shard)?.secondary.db()))
    }

    /// Every shard's primary pool.
    pub fn primaries(&self) -> Dbs<'_> {
        Dbs::new(AsyncDbs(
            self.0
                .pools
                .values()
                .map(|pools| pools.primary.db())
                .collect(),
        ))
    }

    /// Every shard's replica pool.
    pub fn secondaries(&self) -> Dbs<'_> {
        Dbs::new(AsyncDbs(
            self.0
                .pools
                .values()
                .map(|pools| pools.secondary.db())
                .collect(),
        ))
    }

    /// Closes every pool: Java's `close()`.
    pub fn close(&self) {
        block_on(self.as_async().close())
    }
}
