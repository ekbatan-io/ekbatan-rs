//! What the Sharding page says about shard numbers, ids and the layout, with no database: a
//! shard's limits and order, every one of the 16,384 shards kept in an id, the checks a layout
//! gets, one database as a layout, the migrator's targets, and the unknown-shard policy: a
//! warning each time an id is routed to the default shard, or reads and writes refused alike.

mod common;

use common::{capture_logs, logged};

use ekbatan::aio::AsyncRepository;
use ekbatan::migration::Migrator;
use ekbatan::{
    AbstractRepository, Clock, DataSourceConfig, DatabaseRegistry, Dialect, Error, Persistable,
    ShardGroupConfig, ShardIdentifier, ShardMemberConfig, ShardedId, ShardingConfig,
    ShardingStrategy, SystemClock, UnknownShardPolicy,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

const GLOBAL: ShardIdentifier = ShardIdentifier::new(0, 0);
const MEXICO: ShardIdentifier = ShardIdentifier::new(1, 0);

/// Pools open nothing until used, so a layout needs no database to be built.
fn config() -> DataSourceConfig {
    DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/wallet", 2)
}

fn member(member: u8) -> ShardMemberConfig {
    ShardMemberConfig {
        member,
        name: None,
        configs: vec![("primary_config".to_owned(), config())],
    }
}

fn group(group: u8, name: &str, members: Vec<ShardMemberConfig>) -> ShardGroupConfig {
    ShardGroupConfig {
        group,
        name: name.to_owned(),
        members,
    }
}

fn layout() -> ShardingConfig {
    ShardingConfig {
        default_shard: GLOBAL,
        unknown_shard_policy: UnknownShardPolicy::UseDefaultShard,
        eventlog_schema: ShardingConfig::DEFAULT_EVENTLOG_SCHEMA.to_owned(),
        groups: vec![
            group(0, "global", vec![member(0)]),
            group(1, "mexico", vec![member(0)]),
        ],
    }
}

fn refused(layout: ShardingConfig) -> String {
    let checked = match layout.validate() {
        Err(Error::Config(message)) => message,
        other => panic!("not refused with Error::Config: {other:?}"),
    };
    // The registry checks the layout first.
    match DatabaseRegistry::from_sharding_config(&layout) {
        Err(Error::Config(message)) => assert_eq!(message, checked),
        other => panic!("the registry took it: {:?}", other.map(|_| ())),
    }
    checked
}

#[test]
fn a_shard_is_a_group_of_8_bits_and_a_member_of_6() {
    assert_eq!(
        (
            ShardIdentifier::MIN_GROUP,
            ShardIdentifier::MAX_GROUP,
            ShardIdentifier::MIN_MEMBER,
            ShardIdentifier::MAX_MEMBER
        ),
        (0, 255, 0, 63)
    );
    assert_eq!(ShardIdentifier::DEFAULT, ShardIdentifier::new(0, 0));
    assert_eq!(ShardIdentifier::DEFAULT.to_string(), "0/0");
    let shard: (u8, u8) = (MEXICO.group, MEXICO.member);
    assert_eq!(shard, (1, 0));

    // `of` is for numbers read at run time: u32s, refused past the bits.
    assert_eq!(
        ShardIdentifier::of(255, 63).unwrap(),
        ShardIdentifier::new(255, 63)
    );
    assert!(matches!(
        ShardIdentifier::of(256, 0),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(ShardIdentifier::of(0, 64), Err(Error::Invalid(_))));

    // `new` is for constants: a member above 63 panics outside a `const` (in a `const` the
    // same assert stops the build).
    let member = std::hint::black_box(64);
    let panicked = std::panic::catch_unwind(|| ShardIdentifier::new(0, member)).unwrap_err();
    let message = panicked
        .downcast_ref::<&str>()
        .map(|m| m.to_string())
        .or_else(|| panicked.downcast_ref::<String>().cloned())
        .unwrap();
    assert_eq!(message, "member must be 0 or 63 or between them");

    // It sorts by group, then member.
    let mut shards = vec![
        ShardIdentifier::new(1, 1),
        ShardIdentifier::new(0, 5),
        ShardIdentifier::new(1, 0),
        ShardIdentifier::new(0, 0),
    ];
    shards.sort();
    assert_eq!(
        format!("{shards:?}"),
        "[ShardIdentifier(0, 0), ShardIdentifier(0, 5), ShardIdentifier(1, 0), ShardIdentifier(1, 1)]"
    );
}

#[test]
fn every_one_of_the_16384_shards_travels_in_an_id() {
    let mut count = 0;
    for group in 0..=255u32 {
        for member in 0..=63u32 {
            let shard = ShardIdentifier::of(group, member).unwrap();
            let id = ShardedId::<Wallet>::generate(shard);
            assert_eq!(id.shard(), shard);
            assert_eq!(ShardedId::<Wallet>::from_uuid(id.uuid()).shard(), shard);
            count += 1;
        }
    }
    assert_eq!(count, 16_384);
}

#[test]
fn a_sharded_id_prints_as_its_uuid_and_debugs_with_its_shard() {
    let id = ShardedId::<Wallet>::generate(MEXICO);
    assert_eq!(id.to_string(), id.uuid().to_string());
    assert_eq!(format!("{id:?}"), format!("{} (shard 1/0)", id.uuid()));
    assert_eq!(format!("{:?}", id.shard()), "ShardIdentifier(1, 0)");
    // The version-7 layout: the millisecond timestamp first.
    assert_eq!(id.uuid().get_version_num(), 7);
    let made = id.instant().timestamp_millis();
    let now = chrono::Utc::now().timestamp_millis();
    assert!(made <= now && now - made < 60_000, "{made} {now}");
}

#[test]
fn one_database_is_the_default_shard_in_a_group_named_default() {
    let single = ShardingConfig::single(config());
    assert_eq!(single.default_shard, ShardIdentifier::DEFAULT);
    assert_eq!(single.groups.len(), 1);
    assert_eq!(single.groups[0].group, 0);
    assert_eq!(single.groups[0].name, "default");
    assert_eq!(single.groups[0].members.len(), 1);
    assert_eq!(single.groups[0].members[0].member, 0);
    assert_eq!(
        single.unknown_shard_policy,
        UnknownShardPolicy::UseDefaultShard
    );
    assert_eq!(single.eventlog_schema, "eventlog");
    assert_eq!(ShardingConfig::DEFAULT_EVENTLOG_SCHEMA, "eventlog");
    single.validate().unwrap();
    let registry = DatabaseRegistry::from_sharding_config(&single).unwrap();
    assert_eq!(registry.shards(), [ShardIdentifier::DEFAULT]);
    assert_eq!(registry.default_shard(), ShardIdentifier::DEFAULT);
}

#[test]
fn a_layout_is_checked_before_the_registry_takes_it() {
    layout().validate().unwrap();
    assert_eq!(
        DatabaseRegistry::from_sharding_config(&layout())
            .unwrap()
            .shards(),
        [GLOBAL, MEXICO]
    );

    let no_group = ShardingConfig {
        groups: Vec::new(),
        ..layout()
    };
    assert_eq!(refused(no_group), "at least one group is required");

    let mut no_member = layout();
    no_member.groups[1].members.clear();
    assert_eq!(refused(no_member), "at least one member is required");

    let mut blank_name = layout();
    blank_name.groups[1].name = " ".to_owned();
    assert_eq!(refused(blank_name), "name is required");

    let mut group_twice = layout();
    group_twice.groups[1].group = 0;
    assert_eq!(refused(group_twice), "group 0 appears twice");

    let mut member_twice = layout();
    member_twice.groups[1].members.push(member(0));
    assert_eq!(refused(member_twice), "member 0 appears twice in group 1");

    let mut no_primary = layout();
    no_primary.groups[1].members[0].configs = vec![("secondary_config".to_owned(), config())];
    assert_eq!(refused(no_primary), "configs.primary_config is required");

    let unknown_default = ShardingConfig {
        default_shard: ShardIdentifier::new(7, 0),
        ..layout()
    };
    assert_eq!(
        refused(unknown_default),
        "default_shard 7/0 is not one of the configured shards"
    );

    // 1 to 63 lowercase letters, digits or underscores, not starting with a digit.
    for good in ["e", "orders_eventlog2", &"a".repeat(63)] {
        ShardingConfig {
            eventlog_schema: good.to_owned(),
            ..layout()
        }
        .validate()
        .unwrap();
    }
    for bad in ["", "Eventlog", "2eventlog", "event-log", &"a".repeat(64)] {
        refused(ShardingConfig {
            eventlog_schema: bad.to_owned(),
            ..layout()
        });
    }

    // A member's datasource fails its own checks.
    let mut bad_pool = layout();
    bad_pool.groups[1].members[0].configs[0].1.maximum_pool_size = 0;
    assert_eq!(refused(bad_pool), "maximum_pool_size must be at least 1");
}

#[test]
fn the_config_names_read_in_any_spelling() {
    let lock = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/locks", 30);
    let member = ShardMemberConfig {
        member: 0,
        name: None,
        configs: vec![
            ("primary-config".to_owned(), config()),
            ("lockConfig".to_owned(), lock),
        ],
    };
    member.validate().unwrap();
    assert_eq!(member.primary_config().url, "postgres://localhost:1/wallet");
    for name in ["lock_config", "lockConfig", "lock-config"] {
        assert_eq!(
            member.config_for(name).unwrap().url,
            "postgres://localhost:1/locks"
        );
    }
    assert!(member.secondary_config().is_none());
}

#[tokio::test]
async fn under_fail_an_unknown_shard_refuses_reads_and_writes_alike() {
    let unknown = ShardIdentifier::new(9, 9);
    let layout = ShardingConfig {
        unknown_shard_policy: UnknownShardPolicy::Fail,
        ..layout()
    };
    let registry = ekbatan::aio::AsyncDatabaseRegistry::from_sharding_config(&layout).unwrap();
    let wallets = WalletRepository::new(registry.clone());
    let wallet = Wallet::create_wallet(
        unknown,
        Uuid::new_v4(),
        "EUR",
        Decimal::ONE,
        SystemClock.instant(),
    )
    .build()
    .unwrap();

    let read = wallets.find_by_id(wallet.id()).await.unwrap_err();
    assert!(
        matches!(read, Error::UnknownShard(shard) if shard == unknown),
        "{read:?}"
    );
    assert_eq!(read.to_string(), "no database for shard 9/9");
    let written = wallets.add(None, &wallet).await.unwrap_err();
    assert!(
        matches!(written, Error::UnknownShard(shard) if shard == unknown),
        "{written:?}"
    );
    assert!(matches!(
        registry.effective_shard(unknown),
        Err(Error::UnknownShard(_))
    ));
    assert!(matches!(
        wallets.effective_shard(wallet.id()),
        Err(Error::UnknownShard(_))
    ));

    // The default policy routes it to the default shard instead.
    let lenient =
        ekbatan::aio::AsyncDatabaseRegistry::from_sharding_config(&self::layout()).unwrap();
    assert_eq!(lenient.effective_shard(unknown).unwrap(), GLOBAL);
    let strict = lenient.with_unknown_shard_policy(UnknownShardPolicy::Fail);
    assert!(matches!(
        strict.effective_shard(unknown),
        Err(Error::UnknownShard(_))
    ));
}

#[test]
fn there_are_two_strategies() {
    // An exhaustive match: a third strategy would not compile here.
    let visits_every_shard = |strategy: ShardingStrategy| match strategy {
        ShardingStrategy::NoSharding => false,
        ShardingStrategy::EmbeddedBits => true,
    };
    assert!(!visits_every_shard(ShardingStrategy::default()));
    assert!(visits_every_shard(ShardingStrategy::EmbeddedBits));
}

#[test]
fn each_shard_is_a_migration_target_named_by_its_group_and_member() {
    let mut layout = layout();
    layout.groups[0].members[0].name = Some("global-eu-1".to_owned());
    layout.groups[1].members.push(ShardMemberConfig {
        member: 1,
        name: Some("mexico-2".to_owned()),
        configs: vec![("primary_config".to_owned(), config())],
    });
    let targets = Migrator::targets(&layout);
    let named: Vec<(ShardIdentifier, &str)> = targets
        .iter()
        .map(|target| (target.shard, target.name.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            (GLOBAL, "global/global-eu-1"),
            (MEXICO, "mexico/member-0"),
            (ShardIdentifier::new(1, 1), "mexico/mexico-2"),
        ]
    );
    let only_mexico: Vec<_> = Migrator::targets(&layout)
        .into_iter()
        .filter(|t| t.shard == MEXICO)
        .collect();
    assert_eq!(only_mexico.len(), 1);
}

#[tokio::test]
async fn an_unknown_shard_is_routed_to_the_default_with_a_warning_each_time() {
    capture_logs();
    let registry = ekbatan::aio::AsyncDatabaseRegistry::from_sharding_config(&layout()).unwrap();
    let unknown = ShardIdentifier::new(9, 9);
    for _ in 0..2 {
        assert_eq!(registry.effective_shard(unknown).unwrap(), GLOBAL);
    }
    let warning = "WARN ekbatan::persistence::registry: Shard ShardIdentifier(9, 9) is not \
                   registered, routing to default ShardIdentifier(0, 0) \
                   [registered=[ShardIdentifier(0, 0), ShardIdentifier(1, 0)]]";
    assert_eq!(logged().matches(warning).count(), 2, "{}", logged());
}

#[tokio::test]
async fn an_empty_list_of_ids_asks_no_database() {
    // Nothing listens on the pools' port: a read that asked a database would fail.
    let registry = ekbatan::aio::AsyncDatabaseRegistry::from_sharding_config(&layout()).unwrap();
    let wallets = WalletRepository::new(registry);
    assert!(wallets.find_all_by_ids(&[]).await.unwrap().is_empty());
}
