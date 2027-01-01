//! `Id`: a plain UUID id, with no shard in it. Java's `Id`. (`ShardedId` is in `shard`.)

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use uuid::Uuid;

use super::ModelId;
use crate::{ShardKey, ShardingStrategy};

/// A plain UUID id, with no shard in it: Java's `Id`. Under `EmbeddedBits`, a version-7 one
/// still names its shard by its bits, as Java's strategy reads it.
pub struct Id<M> {
    value: Uuid,
    model: PhantomData<fn() -> M>,
}

impl<M> Id<M> {
    pub fn of(value: Uuid) -> Self {
        Id {
            value,
            model: PhantomData,
        }
    }

    /// Java's `Id.random(...)`: a random (version 4) UUID.
    pub fn random() -> Self {
        Id::of(Uuid::new_v4())
    }

    pub fn value(&self) -> Uuid {
        self.value
    }
}

impl<M> Clone for Id<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for Id<M> {}

impl<M> PartialEq for Id<M> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<M> Eq for Id<M> {}

impl<M> Hash for Id<M> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

/// Java's order (`Id.compareTo`, `UUID.compareTo`): each 64-bit half read as a signed number, so a
/// Java, a Python and a Rust service sort the same ids alike. See `java_uuid_order` in this file.
impl<M> PartialOrd for Id<M> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<M> Ord for Id<M> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        java_uuid_order(self.value, other.value)
    }
}

/// Java's `UUID.compareTo`: the high 64 bits, then the low, each read as a signed number. It is
/// not the byte order the `uuid` crate and the databases use: a UUID whose first digit is `8` to
/// `f` comes before one whose first digit is `0` to `7`. Version-7 ids, the time in their first
/// bits, come in the order they were made either way (until the year 6429).
pub(crate) fn java_uuid_order(a: Uuid, b: Uuid) -> std::cmp::Ordering {
    let signed = |value: Uuid| {
        let (high, low) = value.as_u64_pair();
        (high as i64, low as i64)
    };
    signed(a).cmp(&signed(b))
}

impl<M> fmt::Debug for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

impl<M> fmt::Display for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

impl<M: 'static> ModelId for Id<M> {
    fn uuid(&self) -> Uuid {
        self.value
    }
}

impl<M> ShardKey for Id<M> {
    fn resolve(&self, strategy: ShardingStrategy) -> Option<crate::ShardIdentifier> {
        strategy.resolve_shard_identifier_by_id(self.value)
    }
}
