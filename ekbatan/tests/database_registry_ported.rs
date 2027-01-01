//! Java's `DatabaseRegistryFromConfigTest` and `DatabaseRegistrySecondaryPoolTest`
//! (ekbatan-core), case for case, on `DatabaseRegistry::from_sharding_config`.
//!
//! As in Java, the pools open no connection until first used, so the hosts here need not exist.
//! Java compares providers with `isSameAs`; a Rust `ConnectionProvider` is a handle to a pool,
//! so a shared pool is told by closing it through one handle and borrowing through the other:
//! "the pool is closed" means one pool. A pool not closed tries to connect instead, here to
//! 127.0.0.1:1, where nothing listens.

use ekbatan::{
    DataSourceConfig, DatabaseRegistry, Dialect, Error, ShardGroupConfig, ShardIdentifier,
    ShardMemberConfig, ShardingConfig, UnknownShardPolicy,
};

fn pg(host: &str) -> DataSourceConfig {
    let mut config = DataSourceConfig::from_url(&format!("postgres://{host}:5432/db"), 5).unwrap();
    config.username = Some("user".to_owned());
    config.password = Some("pass".to_owned());
    config
}

/// A database that refuses at once: nothing listens on port 1.
fn nowhere(pool: u32) -> DataSourceConfig {
    let mut config = DataSourceConfig::from_url("postgres://127.0.0.1:1/db", pool).unwrap();
    config.username = Some("user".to_owned());
    config.password = Some("pass".to_owned());
    config
}

fn member(
    member: u8,
    primary: DataSourceConfig,
    secondary: Option<DataSourceConfig>,
) -> ShardMemberConfig {
    let mut configs = vec![(ShardMemberConfig::PRIMARY_CONFIG.to_owned(), primary)];
    if let Some(secondary) = secondary {
        configs.push((ShardMemberConfig::SECONDARY_CONFIG.to_owned(), secondary));
    }
    ShardMemberConfig {
        member,
        name: None,
        configs,
    }
}

fn group(group: u8, name: &str, members: Vec<ShardMemberConfig>) -> ShardGroupConfig {
    ShardGroupConfig {
        group,
        name: name.to_owned(),
        members,
    }
}

fn sharding(default_shard: ShardIdentifier, groups: Vec<ShardGroupConfig>) -> ShardingConfig {
    ShardingConfig {
        default_shard,
        groups,
        unknown_shard_policy: UnknownShardPolicy::default(),
        eventlog_schema: ShardingConfig::DEFAULT_EVENTLOG_SCHEMA.to_owned(),
    }
}

fn shard(group: u8, member: u8) -> ShardIdentifier {
    ShardIdentifier::new(group, member)
}

/// Java's `twoShards(policy)`: global 0/0 and mexico 1/0, no replicas.
fn two_shards(policy: Option<UnknownShardPolicy>) -> ShardingConfig {
    let mut config = sharding(
        shard(0, 0),
        vec![
            group(0, "global", vec![member(0, pg("host-g0-m0"), None)]),
            group(1, "mexico", vec![member(0, pg("host-g1-m0"), None)]),
        ],
    );
    if let Some(policy) = policy {
        config.unknown_shard_policy = policy;
    }
    config
}

const RULE: &str = "eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not \
                    starting with a digit";

mod database_registry_from_config_test {
    use super::*;

    #[test]
    fn should_create_registry_with_two_shards_across_two_groups() {
        let config = sharding(
            shard(0, 0),
            vec![
                group(
                    0,
                    "global",
                    vec![member(0, pg("host-g0-m0"), Some(pg("host-g0-m0")))],
                ),
                group(
                    1,
                    "mexico",
                    vec![member(0, pg("host-g1-m0"), Some(pg("host-g1-m0")))],
                ),
            ],
        );

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(registry.default_shard(), shard(0, 0));
        assert_eq!(registry.shards(), [shard(0, 0), shard(1, 0)]);
        assert_eq!(registry.all_transaction_managers().count(), 2);
        for id in [shard(0, 0), shard(1, 0)] {
            let manager = registry.transaction_manager(id).unwrap();
            assert_eq!(manager.shard_identifier(), id);
            assert_eq!(manager.dialect(), Dialect::Postgres);
        }
    }

    #[test]
    fn should_create_registry_with_single_shard() {
        let config = sharding(
            shard(0, 0),
            vec![group(
                0,
                "default",
                vec![member(0, pg("host-g0-m0"), Some(pg("host-g0-m0")))],
            )],
        );

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(registry.shards(), [shard(0, 0)]);
        assert_eq!(
            registry.default_transaction_manager().shard_identifier(),
            shard(0, 0)
        );
    }

    /// Java's `isNotSameAs`: two shards, two managers over pools of their own (closing one's
    /// leaves the other's open).
    #[tokio::test(flavor = "multi_thread")]
    async fn should_create_registry_with_multiple_members_in_one_group() {
        let config = sharding(
            shard(0, 0),
            vec![group(
                0,
                "global",
                vec![
                    member(0, nowhere(5), Some(nowhere(5))),
                    member(1, nowhere(5), Some(nowhere(5))),
                ],
            )],
        );

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(registry.shards(), [shard(0, 0), shard(0, 1)]);
        let first = registry.transaction_manager(shard(0, 0)).unwrap();
        let second = registry.transaction_manager(shard(0, 1)).unwrap();
        assert_eq!(first.shard_identifier(), shard(0, 0));
        assert_eq!(second.shard_identifier(), shard(0, 1));
        first.primary_connection_provider().close().await;
        assert_closed(first.primary_connection_provider()).await;
        assert_open(second.primary_connection_provider()).await;
    }

    #[test]
    fn should_derive_dialect_from_member_config() {
        let config = sharding(
            shard(0, 0),
            vec![group(
                0,
                "postgres-group",
                vec![member(0, pg("host-g0-m0"), Some(pg("host-g0-m0")))],
            )],
        );

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(
            registry.transaction_manager(shard(0, 0)).unwrap().dialect(),
            Dialect::Postgres
        );
    }

    /// Java: "defaultShard must reference a registered database".
    #[test]
    fn should_fail_when_default_shard_not_in_config() {
        let config = sharding(
            shard(9, 9),
            vec![group(
                0,
                "global",
                vec![member(0, pg("host-g0-m0"), Some(pg("host-g0-m0")))],
            )],
        );

        match DatabaseRegistry::from_sharding_config(&config) {
            Err(Error::Config(message)) => assert_eq!(
                message,
                "default_shard 9/9 is not one of the configured shards"
            ),
            other => panic!("expected Error::Config, got {other:?}"),
        }
    }

    #[test]
    fn should_set_default_transaction_manager_correctly() {
        let config = sharding(
            shard(1, 0),
            vec![
                group(
                    0,
                    "global",
                    vec![member(0, pg("host-g0-m0"), Some(pg("host-g0-m0")))],
                ),
                group(
                    1,
                    "mexico",
                    vec![member(0, pg("host-g1-m0"), Some(pg("host-g1-m0")))],
                ),
            ],
        );

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(registry.default_shard(), shard(1, 0));
        assert_eq!(
            registry.default_transaction_manager().shard_identifier(),
            registry
                .transaction_manager(shard(1, 0))
                .unwrap()
                .shard_identifier()
        );
    }

    #[test]
    fn should_fall_back_to_the_default_for_an_unregistered_shard() {
        let registry = DatabaseRegistry::from_sharding_config(&two_shards(None)).unwrap();

        assert_eq!(
            registry.unknown_shard_policy(),
            UnknownShardPolicy::UseDefaultShard
        );
        assert_eq!(registry.effective_shard(shard(9, 9)).unwrap(), shard(0, 0));
        assert_eq!(registry.effective_shard(shard(1, 0)).unwrap(), shard(1, 0));
    }

    /// Java: "... is not registered and unknownShardPolicy is FAIL". Rust's `Error::UnknownShard`
    /// says "no database for shard 9/9".
    #[test]
    fn should_fail_on_an_unregistered_shard_when_configured_to() {
        let registry =
            DatabaseRegistry::from_sharding_config(&two_shards(Some(UnknownShardPolicy::Fail)))
                .unwrap();

        let refused = registry.effective_shard(shard(9, 9)).unwrap_err();
        assert!(matches!(refused, Error::UnknownShard(s) if s == shard(9, 9)));
        assert_eq!(refused.to_string(), "no database for shard 9/9");
        assert_eq!(registry.effective_shard(shard(1, 0)).unwrap(), shard(1, 0));
    }

    #[test]
    fn should_use_default_shard_when_the_config_does_not_name_a_policy() {
        assert_eq!(
            two_shards(None).unknown_shard_policy,
            UnknownShardPolicy::UseDefaultShard
        );
        let built = DatabaseRegistry::builder()
            .with_database(
                DatabaseRegistry::from_sharding_config(&two_shards(None))
                    .unwrap()
                    .default_transaction_manager(),
            )
            .build()
            .unwrap();
        assert_eq!(
            built.unknown_shard_policy(),
            UnknownShardPolicy::UseDefaultShard
        );
    }

    #[test]
    fn should_name_the_event_tables_schema_eventlog_when_nothing_sets_it() {
        let from_config = DatabaseRegistry::from_sharding_config(&two_shards(None)).unwrap();
        let built = DatabaseRegistry::builder()
            .with_database(from_config.default_transaction_manager())
            .build()
            .unwrap();

        assert_eq!(from_config.eventlog_schema(), "eventlog");
        assert_eq!(built.eventlog_schema(), "eventlog");
    }

    #[test]
    fn should_copy_the_event_tables_schema_from_the_config() {
        let mut config = sharding(
            shard(0, 0),
            vec![group(0, "global", vec![member(0, pg("host-g0-m0"), None)])],
        );
        config.eventlog_schema = "orders_eventlog".to_owned();

        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();

        assert_eq!(registry.eventlog_schema(), "orders_eventlog");
    }

    /// Java's message whole, the setting in Rust's spelling; the builder checks it at `build()`,
    /// a registry's `with_eventlog_schema` at once.
    #[test]
    fn should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on() {
        let registry = DatabaseRegistry::from_sharding_config(&two_shards(None)).unwrap();
        let expected = format!("{RULE}; got 'Orders'");

        let built = DatabaseRegistry::builder()
            .with_database(registry.default_transaction_manager())
            .with_eventlog_schema("Orders")
            .build();
        match built {
            Err(Error::Config(message)) => assert_eq!(message, expected),
            other => panic!("expected Error::Config, got {other:?}"),
        }
        match registry.with_eventlog_schema("Orders") {
            Err(Error::Config(message)) => assert_eq!(message, expected),
            other => panic!("expected Error::Config, got {other:?}"),
        }
    }

    /// Java's PROBE lines, for the comparison with the other ports.
    #[test]
    fn should_refuse_and_default_exactly_as_the_other_ports_do() {
        let registry = || DatabaseRegistry::from_sharding_config(&two_shards(None)).unwrap();
        let long = "a".repeat(64);
        let names = ["Orders", "orders-log", "1x", "", long.as_str()];

        let message = registry()
            .with_eventlog_schema("Orders")
            .unwrap_err()
            .to_string();
        let refused: Vec<String> = names
            .iter()
            .filter(|name| registry().with_eventlog_schema(name).is_err())
            .map(|name| match name.len() {
                0 => "<empty>".to_owned(),
                64 => "<64 chars>".to_owned(),
                _ => (*name).to_owned(),
            })
            .collect();
        let default_name = registry().eventlog_schema().to_owned();

        assert_eq!(
            message,
            format!("invalid configuration: {RULE}; got 'Orders'")
        );
        assert_eq!(
            refused,
            ["Orders", "orders-log", "1x", "<empty>", "<64 chars>"]
        );
        assert_eq!(default_name, "eventlog");
        println!("PROBE validate.message: {message}");
        println!("PROBE validate.refused: {}", refused.join(", "));
        println!("PROBE default.eventlog_schema: {default_name}");
    }
}

async fn borrow_error(provider: &ekbatan::ConnectionProvider) -> String {
    match provider.acquire().await {
        Ok(_) => panic!("nothing listens there, yet a connection was lent"),
        Err(error) => error.to_string(),
    }
}

/// The pool is closed: nothing is lent, and no connect is tried.
async fn assert_closed(provider: &ekbatan::ConnectionProvider) {
    assert_eq!(
        borrow_error(provider).await,
        "no database connection: the pool is closed"
    );
}

/// The pool is open: it tries to connect, and fails for the address, not for being closed.
async fn assert_open(provider: &ekbatan::ConnectionProvider) {
    let message = borrow_error(provider).await;
    assert!(!message.contains("the pool is closed"), "{message}");
}

mod database_registry_secondary_pool_test {
    use super::*;

    /// One pool: closed through the primary's handle, the replica's handle finds it closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_member_with_no_replica_shares_one_pool() {
        let config = sharding(
            shard(0, 0),
            vec![group(0, "g0", vec![member(0, nowhere(20), None)])],
        );
        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();
        let manager = registry.default_transaction_manager();

        manager.primary_connection_provider().close().await;

        assert_closed(manager.secondary_connection_provider()).await;
    }

    /// Java also compares the replica's JDBC URL; a Rust provider never shows its URL, so the
    /// replica's own pool size (7, the primary's 20) tells it instead.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_member_with_a_replica_keeps_two_pools() {
        let config = sharding(
            shard(0, 0),
            vec![group(
                0,
                "g0",
                vec![member(0, nowhere(20), Some(nowhere(7)))],
            )],
        );
        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();
        let manager = registry.default_transaction_manager();
        assert_eq!(manager.primary_connection_provider().max_size(), 20);
        assert_eq!(manager.secondary_connection_provider().max_size(), 7);

        manager.primary_connection_provider().close().await;

        assert_closed(manager.primary_connection_provider()).await;
        assert_open(manager.secondary_connection_provider()).await;
    }

    /// The blocking registry's `close()`, twice, over a pool the primary and the replica share:
    /// the second call does nothing, and both handles stay closed.
    #[test]
    fn closing_a_shared_provider_happens_once_and_stays_closed() {
        let config = sharding(
            shard(0, 0),
            vec![group(0, "g0", vec![member(0, nowhere(20), None)])],
        );
        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();
        let manager = registry.default_transaction_manager();

        registry.close();
        registry.close();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            assert_closed(manager.primary_connection_provider()).await;
            assert_closed(manager.secondary_connection_provider()).await;
        });
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn separate_members_never_share_a_pool() {
        let config = sharding(
            shard(0, 0),
            vec![group(
                0,
                "g0",
                vec![member(0, nowhere(20), None), member(1, nowhere(20), None)],
            )],
        );
        let registry = DatabaseRegistry::from_sharding_config(&config).unwrap();
        let first = registry.transaction_manager(shard(0, 0)).unwrap();
        let second = registry.transaction_manager(shard(0, 1)).unwrap();

        first.primary_connection_provider().close().await;

        assert_closed(first.primary_connection_provider()).await;
        assert_open(second.primary_connection_provider()).await;
    }

    /// Java reads the order off the error: a pool that fails to build would fail first. Rust
    /// checks the config (`ShardingConfig::validate`) before building any pool, and its refusal
    /// is `Error::Config`; were the pools built first, `Shards::new` would refuse with
    /// `Error::UnknownShard`.
    #[test]
    fn a_default_shard_naming_no_member_builds_no_pools() {
        let config = sharding(
            shard(9, 9),
            vec![group(0, "g0", vec![member(0, nowhere(20), None)])],
        );

        match DatabaseRegistry::from_sharding_config(&config) {
            Err(Error::Config(message)) => assert_eq!(
                message,
                "default_shard 9/9 is not one of the configured shards"
            ),
            other => panic!("expected Error::Config, got {other:?}"),
        }
    }
}
