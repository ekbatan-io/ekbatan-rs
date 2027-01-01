use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

/// Which database a row lives on: Java's `ShardIdentifier`. It prints (`Display`) as
/// `group/member`, `1/0`; its `Debug` is Java's `toString()`, `ShardIdentifier(1, 0)`, so a log
/// line naming shards reads as Java's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShardIdentifier {
    pub group: u8,
    pub member: u8,
}

impl ShardIdentifier {
    pub const DEFAULT: ShardIdentifier = ShardIdentifier::new(0, 0);
    pub const MIN_GROUP: u32 = 0;
    pub const MAX_GROUP: u32 = 255;
    pub const MIN_MEMBER: u32 = 0;
    pub const MAX_MEMBER: u32 = 63;

    /// From numbers read at run time (config, a request): Java's `ShardIdentifier.of`, which
    /// refuses coordinates that don't fit the bits `ShardedId` keeps (group 0..255, member
    /// 0..63).
    pub fn of(group: u32, member: u32) -> Result<ShardIdentifier, crate::Error> {
        if group > Self::MAX_GROUP {
            return Err(crate::Error::Invalid(
                "group must be 0 or 255 or between them".to_owned(),
            ));
        }
        if member > Self::MAX_MEMBER {
            return Err(crate::Error::Invalid(
                "member must be 0 or 63 or between them".to_owned(),
            ));
        }
        Ok(ShardIdentifier {
            group: group as u8,
            member: member as u8,
        })
    }

    /// For constants: a bad member stops the build.
    pub const fn new(group: u8, member: u8) -> ShardIdentifier {
        assert!(member <= 63, "member must be 0 or 63 or between them");
        ShardIdentifier { group, member }
    }
}

impl fmt::Display for ShardIdentifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.group, self.member)
    }
}

impl fmt::Debug for ShardIdentifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ShardIdentifier({}, {})", self.group, self.member)
    }
}

const MEMBER_BITS: u32 = 6;
const SHARD_BITS: u32 = 8 + MEMBER_BITS;
const RANDOM_BITS: u32 = 62 - SHARD_BITS;

/// A UUID that carries its shard, in Java's `ShardedUUID` layout, so both read the same ids:
/// high 64 bits `[48-bit millis][version 7][12 random bits]`, low 64 bits
/// `[variant][8-bit group][6-bit member][48 random bits]`.
pub struct ShardedId<M> {
    value: Uuid,
    model: PhantomData<fn() -> M>,
}

impl<M> ShardedId<M> {
    pub fn generate(shard: ShardIdentifier) -> Self {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is after 1970")
            .as_millis() as u64;
        let (random_a, random_b) = Uuid::new_v4().as_u64_pair();
        let high = ((millis & 0xFFFF_FFFF_FFFF) << 16) | 0x7000 | (random_a & 0xFFF);
        let shard_bits = (u64::from(shard.group) << MEMBER_BITS) | u64::from(shard.member);
        let low = (1 << 63) | (shard_bits << RANDOM_BITS) | (random_b & ((1 << RANDOM_BITS) - 1));
        ShardedId::from_uuid(Uuid::from_u64_pair(high, low))
    }

    pub fn from_uuid(value: Uuid) -> Self {
        ShardedId {
            value,
            model: PhantomData,
        }
    }

    pub fn uuid(&self) -> Uuid {
        self.value
    }

    /// When it was generated: the millisecond timestamp in its first 48 bits. Java's
    /// `ShardedUUID.instant()`.
    pub fn instant(&self) -> crate::Instant {
        let millis = (self.value.as_u64_pair().0 >> 16) as i64;
        chrono::DateTime::from_timestamp_millis(millis).expect("48 bits of millis fit")
    }

    pub fn shard(&self) -> ShardIdentifier {
        let (_, low) = self.value.as_u64_pair();
        let bits = (low >> RANDOM_BITS) & ((1 << SHARD_BITS) - 1);
        ShardIdentifier {
            group: (bits >> MEMBER_BITS) as u8,
            member: (bits & ((1 << MEMBER_BITS) - 1)) as u8,
        }
    }
}

impl<M> Clone for ShardedId<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for ShardedId<M> {}

impl<M> PartialEq for ShardedId<M> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<M> Eq for ShardedId<M> {}

impl<M> Hash for ShardedId<M> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

/// Java's order (`ShardedId.compareTo`, `UUID.compareTo`): each 64-bit half read as a signed
/// number. Ids of one shard come in the order they were made.
impl<M> PartialOrd for ShardedId<M> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<M> Ord for ShardedId<M> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        crate::domain::java_uuid_order(self.value, other.value)
    }
}

impl<M> fmt::Debug for ShardedId<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (shard {})", self.value, self.shard())
    }
}

impl<M> fmt::Display for ShardedId<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

/// How a repository finds the shard of an id: Java's `ShardingStrategy`. The default is
/// `NoSharding`, as Java's repositories default to `NoShardingStrategy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShardingStrategy {
    /// Everything on the default shard; `dbs()` is the default shard only. Java's
    /// `NoShardingStrategy`.
    #[default]
    NoSharding,
    /// The shard is in the id's bits (a version-7 UUID in `ShardedUUID`'s layout). Java's
    /// `EmbeddedBitsShardingStrategy`.
    EmbeddedBits,
}

impl ShardingStrategy {
    /// Java's `usesShardAwareId()`.
    pub fn uses_shard_aware_id(self) -> bool {
        self == ShardingStrategy::EmbeddedBits
    }

    /// The shard an id names, if this strategy reads one from it: Java's
    /// `resolveShardIdentifierById`. `EmbeddedBits` reads only version-7 UUIDs, as Java does.
    pub fn resolve_shard_identifier_by_id(self, id: Uuid) -> Option<ShardIdentifier> {
        match self {
            ShardingStrategy::NoSharding => None,
            ShardingStrategy::EmbeddedBits if id.get_version_num() == 7 => {
                Some(ShardedId::<()>::from_uuid(id).shard())
            }
            ShardingStrategy::EmbeddedBits => None,
        }
    }
}

/// Anything that names a shard. A repository's selector takes any of them, which covers Java's
/// overloads: `db(DefaultShard)` is `db()`, `db(shard)` is `db(shard)`, `db(&id)` is `db(id)`.
/// An id names a shard through the repository's `ShardingStrategy`; `None` means the default
/// shard.
pub trait ShardKey {
    fn resolve(&self, strategy: ShardingStrategy) -> Option<ShardIdentifier>;
}

/// The registry's default shard: Java's no-argument `db()`.
pub struct DefaultShard;

impl ShardKey for DefaultShard {
    fn resolve(&self, _: ShardingStrategy) -> Option<ShardIdentifier> {
        None
    }
}

/// A shard named outright, whatever the strategy, as Java's `db(ShardIdentifier)`.
impl ShardKey for ShardIdentifier {
    fn resolve(&self, _: ShardingStrategy) -> Option<ShardIdentifier> {
        Some(*self)
    }
}

impl<M> ShardKey for ShardedId<M> {
    fn resolve(&self, strategy: ShardingStrategy) -> Option<ShardIdentifier> {
        strategy.resolve_shard_identifier_by_id(self.value)
    }
}

impl<T: ShardKey + ?Sized> ShardKey for &T {
    fn resolve(&self, strategy: ShardingStrategy) -> Option<ShardIdentifier> {
        (**self).resolve(strategy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shard_prints_as_group_slash_member_and_debugs_as_javas_to_string() {
        let shard = ShardIdentifier::new(1, 0);
        assert_eq!(shard.to_string(), "1/0");
        assert_eq!(format!("{shard:?}"), "ShardIdentifier(1, 0)");
        assert_eq!(
            format!("{:?}", [ShardIdentifier::DEFAULT, shard]),
            "[ShardIdentifier(0, 0), ShardIdentifier(1, 0)]"
        );
    }

    #[test]
    fn an_id_keeps_its_shard_in_javas_layout() {
        for shard in [
            ShardIdentifier::new(0, 0),
            ShardIdentifier::new(1, 0),
            ShardIdentifier::new(255, 63),
        ] {
            let id = ShardedId::<()>::generate(shard);
            assert_eq!(id.shard(), shard);
            assert_eq!(id.uuid().get_version_num(), 7);
            assert_eq!(id.uuid().get_variant(), uuid::Variant::RFC4122);
        }
    }

    #[test]
    fn reads_the_shard_of_an_id_built_by_hand_the_way_java_builds_it() {
        // group 1, member 2, every random bit zero: low = variant | (1 << 6 | 2) << 48.
        let low = (1u64 << 63) | (((1u64 << 6) | 2) << 48);
        let id = ShardedId::<()>::from_uuid(Uuid::from_u64_pair(0x7000, low));
        assert_eq!(id.shard(), ShardIdentifier::new(1, 2));
    }

    #[test]
    fn the_strategy_decides_whether_an_id_names_a_shard() {
        let mexico = ShardIdentifier::new(1, 0);
        let id = ShardedId::<()>::generate(mexico);
        assert_eq!(id.resolve(ShardingStrategy::EmbeddedBits), Some(mexico));
        assert_eq!(id.resolve(ShardingStrategy::NoSharding), None);
        // EmbeddedBits reads only version-7 UUIDs, as Java's does.
        let v4 = Uuid::new_v4();
        assert_eq!(
            ShardingStrategy::EmbeddedBits.resolve_shard_identifier_by_id(v4),
            None
        );
        assert_eq!(mexico.resolve(ShardingStrategy::NoSharding), Some(mexico));
    }

    #[test]
    fn coordinates_are_checked_as_javas_are() {
        assert_eq!(
            ShardIdentifier::of(255, 63).unwrap(),
            ShardIdentifier::new(255, 63)
        );
        assert!(ShardIdentifier::of(256, 0).is_err());
        assert!(ShardIdentifier::of(0, 64).is_err());
    }

    #[test]
    fn a_sharded_id_knows_when_it_was_made() {
        let before = chrono::Utc::now().timestamp_millis();
        let id = ShardedId::<()>::generate(ShardIdentifier::new(3, 5));
        let after = chrono::Utc::now().timestamp_millis();
        let made = id.instant().timestamp_millis();
        assert!(before <= made && made <= after, "{before} {made} {after}");
        // Java's ShardedUUID.instant() on a fixed value: the high 48 bits are the millis.
        let fixed = ShardedId::<()>::from_uuid(uuid::Uuid::from_u64_pair(
            (1_700_000_000_123u64 << 16) | 0x7abc,
            0x8000_0000_0000_0000,
        ));
        assert_eq!(fixed.instant().timestamp_millis(), 1_700_000_000_123);
    }
}
