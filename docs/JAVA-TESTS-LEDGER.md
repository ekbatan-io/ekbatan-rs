# Java's tests in Rust

Every test class of the Java Ekbatan, and where each of its cases stands in ekbatan-rs.

Java's tests pin what the framework promises: what a model may hold, what a failed action leaves
behind, which message a wrong setting gets. A Rust port whose code reads right can still differ on
every one of those, and nothing says so until the same case runs here. So the unit of this ledger
is **the case**: each `@Test` and `@ParameterizedTest` method of each Java test class, settled by
a run on 2027-01-01 (branch `audit-java-tests`). A parameterized case counts once.

The counts come from the Java repository (ekbatan, main branch): every file under
a `src/test` or `src/testFixtures` folder with a `@Test` or `@ParameterizedTest` method, or a class
extending one. 21 of the classes have no case of their own: each runs an abstract base class's
cases on one database, so its cases are counted once, at the base class.

## Counts

| status | cases | classes with such a case |
| --- | --- | --- |
| covered: an existing Rust test, run here | 323 | 64 |
| ported: a new Rust test, named after Java's case | 611 | 84 |
| n/a: what the case pins is Java's alone | 351 | 84 |
| differs: Rust does another thing, both outputs given | 184 | 51 |
| not settled | 0 | 0 |
| all | 1469 | 165 (144 with cases of their own) |

All 144 classes with cases of their own are settled in full.

A class can have cases of several kinds, so the classes column adds up to more than the classes.

## The words

- **covered** - a Rust test that existed before this audit checks the same thing; it is named, and
  it was run here. Three classes mapped before this audit (`RedisKeyedLockProviderIntegrationTest`,
  `RedisKeyedLockProviderLeaseTest`, `LockKeyHashTest`) have one row for the whole class, naming
  their Rust tests and the run; the others mapped before (`VirtualClockTest`, the Flyway migrator
  tests, `JobRegistryIntegrationTest`) are linked case by case.
- **ported** - a new Rust test, named after Java's case, checking what Java's checks, with Java's
  message word for word where Java checks a message. Where a database is involved it runs on
  PostgreSQL, MySQL, MariaDB and SQLite.
- **n/a** - what the case pins exists in Java alone: a null check, a Java type, jOOQ's or JDBC's or
  HikariCP's own API, a DI container, Mockito's bookkeeping. The reason is given in one line.
- **differs** - Rust does something else for the same input. Both outputs are given, Java's from
  its assertion and Rust's from the run; a test pins Rust's. Library behaviour was not changed to
  match Java.

A message that names Rust's own field or key where Java names its own (`maximum_pool_size` for
`maximumPoolSize`, a config path such as `ekbatan.sharding.groups[0]...idle_timeout` for
`idleTimeout`, "Set password instead" for "Give it to password(...) instead") counts as the same
message. Any other difference in the words is **differs**.

## Bugs fixed on the way

Each in its own commit, with a test that failed before the fix:

- **e0ada1e** - a data source's `maximum_pool_size` or `minimum_idle` past 4294967295 in a config
  file was cut to its low 32 bits: 4294967297 read as a pool of 1. It is now refused naming the
  key ("... maximum_pool_size must be between 0 and 4294967295").
- **43d3963** - `DbUuid` refused a MySQL or MariaDB `BINARY(16)` UUID's 16 raw bytes ("database
  error: Error deserializing field 'uid'"), though docs/reference/multi-database.md says it reads
  them. The sqlx-era reader did; the switch to Diesel (EKB-0040) lost it.
- **7acad55** - on SQLite, a lock whose release failed was logged as "closing its connection, so
  the database frees it", which is true only of a session's lock. It now says the lock stays held
  until its max_hold runs out, as `keyed_lock/sql.rs`'s docs say.
- **44c471f** - a key written in two spellings inside `ekbatan.jobs` or
  `ekbatan.local_event_handler` was taken without a word, one of the two winning
  (`polling-interval: PT1S` beside `pollingInterval: PT9S` read as 9 seconds). It is now refused
  naming both, as everywhere else in a config file.


## Classes

One row per Java class, by module: its cases by status, and the section below that lists them case by case.


### ekbatan-annotation-processor

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| AutoBuilderProcessorTest | 3 | 1 | 1 |  | 1 | Events, jobs, Flyway and the other integration suites |

### ekbatan-core

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| ActionExecutorNamespaceValidationTest | 5 |  | 5 |  |  | Executor |
| ActionExecutorTest | 12 |  | 11 | 1 |  | Executor |
| ActionExecutorTracingTest | 13 |  | 10 |  | 3 | Executor |
| ActionPlanTest | 18 |  | 12 | 6 |  | Domain types and the action plan |
| ActionRegistryBuilderTest | 2 |  | 2 |  |  | Executor |
| ActionRegistryTest | 8 |  | 6 | 2 |  | Executor |
| ActionSpecTest | 38 |  | 36 |  | 2 | ActionSpec |
| ExecutionConfigurationTest | 6 |  | 5 | 1 |  | Executor |
| ChangePersisterTest | 8 |  | 8 |  |  | Executor |
| EventEntityDeliveredDefaultTest | 2 |  | 2 |  |  | Executor |
| PersistableChangesTest | 10 |  | 8 | 2 |  | Executor |
| RetryConfigTest | 5 |  | 2 | 3 |  | Executor |
| RetryTest | 14 |  | 13 | 1 |  | Executor |
| KeyedReentrantHolderTest | 5 |  | 2 | 3 |  | Keyed locks |
| MariaDBKeyedLockProviderTest | 33 | 1 | 16 | 9 | 7 | Keyed locks |
| MySQLKeyedLockProviderTest | 33 | 1 | 16 | 9 | 7 | Keyed locks |
| PostgresKeyedLockProviderTest | 33 | 1 | 18 | 9 | 5 | Keyed locks |
| DataSourceConfigCredentialsTest | 9 |  | 5 | 2 | 2 | Configuration, data sources, registries and pools |
| DataSourceConfigDialectTest | 5 |  | 3 |  | 2 | Configuration, data sources, registries and pools |
| DataSourceConfigDurationBindingTest | 21 |  | 5 | 2 | 14 | Configuration, data sources, registries and pools |
| DataSourceConfigUrlCredentialsTest | 9 |  | 4 |  | 5 | Configuration, data sources, registries and pools |
| DataSourceConfigValidationTest | 21 |  | 10 | 3 | 8 | Configuration, data sources, registries and pools |
| DriverSettingsLedgerTest | 3 |  |  | 3 |  | Configuration, data sources, registries and pools |
| JdbcUrlCredentialsDriverTest | 4 |  |  | 4 |  | Configuration, data sources, registries and pools |
| JdbcUrlCredentialsTest | 24 |  | 10 | 12 | 2 | Configuration, data sources, registries and pools |
| PropertyKeyNormalizerTest | 16 |  | 9 | 7 |  | Configuration, data sources, registries and pools |
| ShardingConfigJacksonBindingTest | 11 |  | 9 |  | 2 | Configuration, data sources, registries and pools |
| ShardingConfigPropertiesReaderTest | 5 |  |  | 5 |  | Configuration, data sources, registries and pools |
| ShardingConfigYamlTest | 3 |  | 2 |  | 1 | Configuration, data sources, registries and pools |
| EntityTest | 17 |  | 16 | 1 |  | Domain types and the action plan |
| IdTest | 13 |  | 9 | 4 |  | Domain types and the action plan |
| ModelEventTest | 7 |  |  | 7 |  | Domain types and the action plan |
| ModelTest | 28 |  | 25 | 3 |  | Domain types and the action plan |
| TypedValueTest | 10 |  |  | 10 |  | Domain types and the action plan |
| CollectionUtilsTest | 3 |  |  | 3 |  | Domain types and the action plan |
| ConfigDurationsTest | 12 |  | 1 |  | 11 | Events, jobs, Flyway and the other integration suites |
| EventlogSchemaTest | 8 | 5 | 2 | 1 |  | Events, jobs, Flyway and the other integration suites |
| LockKeyHashTest | 6 | 6 |  |  |  | Keyed locks |
| MapUtilsTest | 3 |  |  | 3 |  | Domain types and the action plan |
| ValidateTest | 23 |  |  | 23 |  | Domain types and the action plan |
| ConnectionProviderTest | 4 | 4 |  |  |  | Configuration, data sources, registries and pools |
| DataSourcesTest | 4 | 2 |  | 2 |  | Configuration, data sources, registries and pools |
| InstantConverterTest | 8 |  | 6 | 2 |  | jOOQ converters |
| JSONArrayNodeConverterTest | 10 | 2 | 4 | 3 | 1 | jOOQ converters |
| JSONBArrayNodeConverterTest | 10 | 2 | 4 | 3 | 1 | jOOQ converters |
| JSONBObjectNodeConverterTest | 10 | 2 | 4 | 3 | 1 | jOOQ converters |
| JSONObjectNodeConverterTest | 10 | 2 | 4 | 3 | 1 | jOOQ converters |
| UuidBinaryConverterTest | 8 |  | 3 | 2 | 3 | jOOQ converters |
| UuidStringConverterTest | 7 |  | 5 | 2 |  | jOOQ converters |
| TextObjectNodeConverterTest | 9 | 2 | 2 | 2 | 3 | jOOQ converters |
| TransactionManagerTest | 16 |  | 12 | 3 | 1 | Executor |
| RepositoryRegistryTest | 10 |  | 5 | 5 |  | Executor |
| DatabaseRegistryFromConfigTest | 15 | 1 | 11 | 1 | 2 | Configuration, data sources, registries and pools |
| DatabaseRegistrySecondaryPoolTest | 5 |  | 5 |  |  | Configuration, data sources, registries and pools |
| ShardIdentifierTest | 7 |  | 5 | 2 |  | Domain types and the action plan |

### ekbatan-di/micronaut

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| EkbatanCoreConfigurationTest | 50 | 15 | 21 |  | 14 | DI, the Debezium transforms and the event pipeline |
| EkbatanPropertiesTest | 3 | 1 |  | 1 | 1 | DI, the Debezium transforms and the event pipeline |
| OwnBeansTest | 18 | 3 | 1 | 14 |  | DI, the Debezium transforms and the event pipeline |
| OwnShardingBeansTest | 3 | 3 |  |  |  | DI, the Debezium transforms and the event pipeline |

### ekbatan-di/quarkus

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| EkbatanCoreConfigurationTest | 57 | 17 | 23 | 6 | 11 | DI, the Debezium transforms and the event pipeline |
| EkbatanPropertiesTest | 2 |  | 1 |  | 1 | DI, the Debezium transforms and the event pipeline |
| EkbatanPropertyNameInterceptorTest | 12 |  | 9 | 2 | 1 | DI, the Debezium transforms and the event pipeline |

### ekbatan-di/spring

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| EkbatanCoreConfigurationTest | 41 | 15 | 13 | 1 | 12 | DI, the Debezium transforms and the event pipeline |
| EkbatanDistributedJobsConfigurationTest | 5 | 2 |  | 3 |  | DI, the Debezium transforms and the event pipeline |
| EkbatanLocalEventHandlerConfigurationTest | 5 | 1 | 3 | 1 |  | DI, the Debezium transforms and the event pipeline |
| EkbatanActionsHolderTest | 3 |  |  | 3 |  | DI, the Debezium transforms and the event pipeline |
| EkbatanBootDatabaseAutoConfigurationFilterTest | 3 |  |  | 3 |  | DI, the Debezium transforms and the event pipeline |

### ekbatan-distributed-jobs

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| JobsConfigDurationValidationTest | 7 | 7 |  |  |  | Events, jobs, Flyway and the other integration suites |
| JobsConfigJacksonBindingTest | 13 | 7 | 1 | 1 | 4 | Events, jobs, Flyway and the other integration suites |
| JobsConfigSchemaTest | 7 | 3 | 2 | 1 | 1 | Events, jobs, Flyway and the other integration suites |
| JobRegistryBuilderTest | 12 | 9 |  | 3 |  | Events, jobs, Flyway and the other integration suites |
| JobRegistryDialectPinningTest | 3 | 2 |  | 1 |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-events/local-event-handler

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| LocalEventHandlerConfigJacksonBindingTest | 11 |  | 5 | 2 | 4 | Events, jobs, Flyway and the other integration suites |
| EventHandlerRegistryBuilderTest | 11 | 6 | 2 | 2 | 1 | Events, jobs, Flyway and the other integration suites |
| EventHandlingJobBuilderTest | 4 |  | 3 | 1 |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-events/streaming

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| ActionEventTest | 1 | 1 |  |  |  | Events, jobs, Flyway and the other integration suites |
| ActionEventTest | 7 | 2 | 1 | 3 | 1 | Events, jobs, Flyway and the other integration suites |
| JsonToAvroTest | 44 | 17 | 10 | 17 |  | DI, the Debezium transforms and the event pipeline |
| OutboxToAvroTransformTest | 27 | 11 |  | 16 |  | DI, the Debezium transforms and the event pipeline |
| OutboxColumnsTest | 20 | 11 |  | 6 | 3 | DI, the Debezium transforms and the event pipeline |
| OutboxRecordsTest | 19 |  |  | 19 |  | DI, the Debezium transforms and the event pipeline |
| PayloadSchemaBindingsTest | 12 |  |  | 12 |  | DI, the Debezium transforms and the event pipeline |
| OutboxToProtobufTransformTest | 36 | 6 | 1 | 29 |  | DI, the Debezium transforms and the event pipeline |

### ekbatan-flyway

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| FlywayMigratorLogContextTest | 6 | 4 | 1 | 1 |  | Events, jobs, Flyway and the other integration suites |
| FlywayMigratorTest | 10 | 3 | 2 | 5 |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/core-repo

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| MariadbSingleTableJsonEventPersisterTest | 0 | | | | | no case of its own: runs BaseSingleTableJsonEventPersisterTest's cases on its database |
| MariadbDataSourcePropertiesIntegrationTest | 2 |  |  | 1 | 1 | Events, jobs, Flyway and the other integration suites |
| MariadbMaxLifetimeIntegrationTest | 0 | | | | | no case of its own: runs BaseMaxLifetimeIntegrationTest's cases on its database |
| MariadbPoolTimeoutIntegrationTest | 0 | | | | | no case of its own: runs BasePoolTimeoutIntegrationTest's cases on its database |
| MariadbRepositoryTest | 0 | | | | | no case of its own: runs BaseRepositoryTest's cases on its database |
| MariadbShardedRepositoryTest | 0 | | | | | no case of its own: runs BaseShardedRepositoryTest's cases on its database |
| MariadbTimeZoneIntegrationTest | 3 |  | 1 |  | 2 | Events, jobs, Flyway and the other integration suites |
| MysqlSingleTableJsonEventPersisterTest | 2 | 2 |  |  |  | Events, jobs, Flyway and the other integration suites |
| MysqlDataSourcePropertiesIntegrationTest | 1 |  |  |  | 1 | Events, jobs, Flyway and the other integration suites |
| MysqlMaxLifetimeIntegrationTest | 0 | | | | | no case of its own: runs BaseMaxLifetimeIntegrationTest's cases on its database |
| MysqlPoolTimeoutIntegrationTest | 0 | | | | | no case of its own: runs BasePoolTimeoutIntegrationTest's cases on its database |
| MysqlRepositoryTest | 0 | | | | | no case of its own: runs BaseRepositoryTest's cases on its database |
| MysqlShardedRepositoryTest | 0 | | | | | no case of its own: runs BaseShardedRepositoryTest's cases on its database |
| MysqlTimeZoneIntegrationTest | 3 |  | 1 |  | 2 | Events, jobs, Flyway and the other integration suites |
| PgSingleTableJsonEventPersisterTest | 0 | | | | | no case of its own: runs BaseSingleTableJsonEventPersisterTest's cases on its database |
| PgMaxLifetimeIntegrationTest | 0 | | | | | no case of its own: runs BaseMaxLifetimeIntegrationTest's cases on its database |
| PgPoolTimeoutIntegrationTest | 0 | | | | | no case of its own: runs BasePoolTimeoutIntegrationTest's cases on its database |
| PgRepositoryTest | 1 |  | 1 |  |  | Repositories |
| PgShardedRepositoryTest | 0 | | | | | no case of its own: runs BaseShardedRepositoryTest's cases on its database |
| PgTimeZoneIntegrationTest | 3 |  | 2 |  | 1 | Events, jobs, Flyway and the other integration suites |
| BaseSingleTableJsonEventPersisterTest | 13 | 13 |  |  |  | Events, jobs, Flyway and the other integration suites |
| SomeTest | 1 |  |  | 1 |  | Events, jobs, Flyway and the other integration suites |
| BaseMaxLifetimeIntegrationTest | 1 | 1 |  |  |  | Events, jobs, Flyway and the other integration suites |
| BasePoolTimeoutIntegrationTest | 1 |  | 1 |  |  | Events, jobs, Flyway and the other integration suites |
| BaseRepositoryTest | 51 | 3 | 44 |  | 4 | Repositories |
| BaseShardedRepositoryTest | 35 |  | 35 |  |  | Repositories |

### ekbatan-integration-tests/di

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| EkbatanMicronautIntegrationTest | 6 | 5 |  |  | 1 | DI, the Debezium transforms and the event pipeline |
| EkbatanMicronautKeySpellingTest | 15 | 6 | 4 |  | 5 | DI, the Debezium transforms and the event pipeline |
| EkbatanQuarkusExtensionNativeIT | 2 |  |  | 2 |  | DI, the Debezium transforms and the event pipeline |
| EkbatanQuarkusExtensionIntegrationTest | 7 | 6 |  |  | 1 | DI, the Debezium transforms and the event pipeline |
| OwnActionExecutorTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnActionRegistryTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnClockTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnDatabaseRegistryBeanTest | 1 | 1 |  |  |  | DI, the Debezium transforms and the event pipeline |
| OwnEventHandlerRegistryTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnJobRegistryTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnJobsConfigTest | 1 | 1 |  |  |  | DI, the Debezium transforms and the event pipeline |
| OwnJobsConnectionProviderTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnJsonMapperTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnLocalEventHandlerConfigTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnRepositoryRegistryTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnShardingConfigBeanTest | 1 | 1 |  |  |  | DI, the Debezium transforms and the event pipeline |
| OwnUnnamedConnectionProviderTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| OwnUnrelatedJobTest | 1 |  |  | 1 |  | DI, the Debezium transforms and the event pipeline |
| EkbatanSpringBootStarterIntegrationTest | 7 | 6 |  |  | 1 | DI, the Debezium transforms and the event pipeline |
| SpringBootJacksonOffsetTest | 2 |  |  | 2 |  | DI, the Debezium transforms and the event pipeline |

### ekbatan-integration-tests/distributed-jobs-mariadb

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| MariadbJobRegistryIntegrationTest | 3 | 1 | 2 |  |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/distributed-jobs-mysql

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| MysqlJobRegistryIntegrationTest | 3 | 1 | 2 |  |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/distributed-jobs-pg

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| JobRegistryIntegrationTest | 6 | 6 |  |  |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/event-pipeline

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| EventStreamingAvroSmtIntegrationTest | 4 | 4 |  |  |  | DI, the Debezium transforms and the event pipeline |
| MariadbSmtIntegrationTest | 6 | 6 |  |  |  | DI, the Debezium transforms and the event pipeline |
| MysqlSmtIntegrationTest | 7 | 7 |  |  |  | DI, the Debezium transforms and the event pipeline |
| UnwrappedSmtIntegrationTest | 3 | 1 |  | 2 |  | DI, the Debezium transforms and the event pipeline |
| EventStreamingIntegrationTest | 7 | 3 |  | 4 |  | DI, the Debezium transforms and the event pipeline |
| EventStreamingProtobufSmtIntegrationTest | 4 | 4 |  |  |  | DI, the Debezium transforms and the event pipeline |

### ekbatan-integration-tests/keyed-lock-provider

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| MariaDBKeyedLockProviderIntegrationTest | 19 |  | 13 |  | 6 | Keyed locks |
| MySQLKeyedLockProviderIntegrationTest | 19 |  | 13 |  | 6 | Keyed locks |
| PostgresKeyedLockProviderIntegrationTest | 18 |  | 12 |  | 6 | Keyed locks |
| WalletDepositLockingIntegrationTest | 2 |  | 2 |  |  | Keyed locks |
| RedisKeyedLockProviderIntegrationTest | 28 | 28 |  |  |  | Keyed locks |

### ekbatan-integration-tests/local-event-handler

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| MariadbEventlogSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseEventlogSchemaIntegrationTest's cases on its database |
| MariadbJobsSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseJobsSchemaIntegrationTest's cases on its database |
| MariadbLocalEventHandlerIntegrationTest | 0 | | | | | no case of its own: runs BaseLocalEventHandlerIntegrationTest's cases on its database |
| MysqlEventlogSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseEventlogSchemaIntegrationTest's cases on its database |
| MysqlJobsSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseJobsSchemaIntegrationTest's cases on its database |
| MysqlLocalEventHandlerIntegrationTest | 2 | 1 | 1 |  |  | Events, jobs, Flyway and the other integration suites |
| PgEventlogSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseEventlogSchemaIntegrationTest's cases on its database |
| PgJobsSchemaIntegrationTest | 0 | | | | | no case of its own: runs BaseJobsSchemaIntegrationTest's cases on its database |
| PgLocalEventHandlerIntegrationTest | 0 | | | | | no case of its own: runs BaseLocalEventHandlerIntegrationTest's cases on its database |
| BaseEventlogSchemaIntegrationTest | 4 | 2 | 2 |  |  | Events, jobs, Flyway and the other integration suites |
| BaseJobsSchemaIntegrationTest | 6 | 6 |  |  |  | Events, jobs, Flyway and the other integration suites |
| BaseLocalEventHandlerIntegrationTest | 20 | 17 | 1 |  | 2 | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/postgres-sharded

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| DataSourcePropertiesCertificateLoginIntegrationTest | 5 |  | 1 |  | 4 | Events, jobs, Flyway and the other integration suites |
| FlywayMigratorConnectionIntegrationTest | 7 | 1 | 3 | 3 |  | Events, jobs, Flyway and the other integration suites |
| FlywayMigratorLogsIntegrationTest | 4 |  | 2 |  | 2 | Events, jobs, Flyway and the other integration suites |
| ShardedWalletIntegrationTest | 12 |  | 12 |  |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-integration-tests/postgres-simple

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| SimpleWalletIntegrationTest | 4 |  | 4 |  |  | Events, jobs, Flyway and the other integration suites |

### ekbatan-keyed-lock-redis

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| RedisKeyedLockProviderLeaseTest | 3 | 3 |  |  |  | Keyed locks |

### ekbatan-test-support

| Java class | cases | covered | ported | n/a | differs | section below |
| --- | --- | --- | --- | --- | --- | --- |
| VirtualClockTest | 9 | 9 |  |  |  | Events, jobs, Flyway and the other integration suites |

## Cases, class by class


### ActionSpec

#### ActionSpecTest (38 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionSpecTest.java

Rust: `ekbatan-test-support/tests/action_spec_ported.rs`, Java's fixtures (`TestModel`, `TestProduct`, the create, create-both, delete, rename and failing actions) and Java's case names. Java's overloads are separate methods here (`assertAdded(type, verifier)` is `assert_added_one`, `(type, count)` `assert_added`, `(type, count, verifier)` `assert_added_with`; the same for updates; `assertEmitted(type)` is `assert_emitted`, with a verifier `assert_emitted_one`, a count `assert_emitted_count`, both `assert_emitted_with`; `assertThrows` is `assert_fails_with::<E>`, for an app error in `Error::Action`). Every failure message is compared whole, not only the words Java's test looks for. Run: 45 passed (38 Java cases, 7 of Rust's own).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | assertAdded_single_with_verifier | `assert_added_single_with_verifier` | ported | |
| 2 | assertAdded_with_count | `assert_added_with_count` | ported | |
| 3 | assertAdded_with_count_and_verifier | `assert_added_with_count_and_verifier` | ported | |
| 4 | assertAdded_fails_when_count_mismatch | `assert_added_fails_when_count_mismatch` | ported | "Expected 2 addition(s) of TestModel but found 1", whole |
| 5 | assertUpdated_single_with_verifier | `assert_updated_single_with_verifier` | ported | |
| 6 | assertUpdated_with_count | `assert_updated_with_count` | ported | |
| 7 | assertUpdated_fails_when_no_updates | `assert_updated_fails_when_no_updates` | ported | "Expected 1 update(s) of TestModel but found 0" |
| 8 | assertEmitted_with_verifier | `assert_emitted_with_verifier` | ported | |
| 9 | assertEmitted_with_count | `assert_emitted_with_count` | ported | |
| 10 | assertEmitted_with_count_and_verifier | `assert_emitted_with_count_and_verifier` | ported | |
| 11 | assertEmitted_fails_when_no_events | `assert_emitted_fails_when_no_events` | ported | "Expected at least 1 event of TestCreatedEvent but none were emitted" |
| 12 | assertNotEmitted_passes_when_event_absent | `assert_not_emitted_passes_when_event_absent` | ported | |
| 13 | assertNotEmitted_fails_when_event_present | `assert_not_emitted_fails_when_event_present` | ported | "Expected no events of TestCreatedEvent but found 1" |
| 14 | assertNoAdditions_passes_on_update_only | `assert_no_additions_passes_on_update_only` | ported | |
| 15 | assertNoAdditions_fails_when_additions_exist | `assert_no_additions_fails_when_additions_exist` | ported | "Expected no additions but found 1" |
| 16 | assertNoUpdates_passes_on_create_only | `assert_no_updates_passes_on_create_only` | ported | |
| 17 | assertNoUpdates_fails_when_updates_exist | `assert_no_updates_fails_when_updates_exist` | ported | "Expected no updates but found 1" |
| 18 | assertNoEvents_passes_when_no_events | `assert_no_events_passes_when_no_events` | ported | |
| 19 | assertNoEvents_fails_when_events_exist | `assert_no_events_fails_when_events_exist` | ported | "Expected no events but found 1" |
| 20 | assertNoChanges_passes_for_unrelated_type | `assert_no_changes_passes_for_unrelated_type` | ported | |
| 21 | assertNoChanges_fails_when_changes_exist | `assert_no_changes_fails_when_changes_exist` | ported | Java checks only that it fails; Rust's message is checked too: "Expected no additions but found 1", what Java's `assertNoChanges` would say (it checks additions first) |
| 22 | assertNoAdditionsOf_passes_for_unrelated_type | `assert_no_additions_of_passes_for_unrelated_type` | ported | |
| 23 | assertNoAdditionsOf_fails_when_additions_of_type_exist | `assert_no_additions_of_fails_when_additions_of_type_exist` | ported | "Expected no additions of TestProduct but found 1" |
| 24 | assertNoUpdatesOf_passes_for_unrelated_type | `assert_no_updates_of_passes_for_unrelated_type` | ported | |
| 25 | assertNoChangesOf_passes_for_unrelated_type | `assert_no_changes_of_passes_for_unrelated_type` | ported | Java's body asserts the two additions instead of calling `assertNoChangesOf`: ported as written (case 20 calls it) |
| 26 | assertNoChangesOf_fails_when_changes_of_type_exist | `assert_no_changes_of_fails_when_changes_of_type_exist` | ported | "Expected no additions of TestModel but found 1" |
| 27 | assertTotalAdditions_counts_across_types | `assert_total_additions_counts_across_types` | ported | |
| 28 | assertTotalAdditions_fails_on_mismatch | `assert_total_additions_fails_on_mismatch` | ported | "Expected 1 total addition(s) but found 2" |
| 29 | assertTotalUpdates_counts_across_types | `assert_total_updates_counts_across_types` | ported | |
| 30 | assertResult | `assert_result` | ported | |
| 31 | assertThrows_passes_on_expected_exception | `assert_throws_passes_on_expected_exception` | ported | the failing action returns `Error::action(IllegalArgumentException)`, an app error type named as Java's exception |
| 32 | assertThrows_with_verifier | `assert_throws_with_verifier` | ported | |
| 33 | assertThrows_fails_when_no_exception | `assert_throws_fails_when_no_exception` | differs | Java: "Expected IllegalArgumentException to be thrown but nothing was thrown". Rust: "Expected the action to fail but nothing was returned as an error" (names no type). Pinned as it is |
| 34 | assertThrows_fails_when_wrong_exception_type | `assert_throws_fails_when_wrong_exception_type` | differs | Java: "Expected IllegalStateException but got IllegalArgumentException". Rust: "Expected action_spec_ported::IllegalStateException but got Action(IllegalArgumentException(\"boom\"))" (the expected type's full path, the error's `Debug`). Pinned as it is |
| 35 | result_returns_raw_value | `result_returns_raw_value` | ported | |
| 36 | additions_returns_list | `additions_returns_list` | ported | |
| 37 | updates_returns_list | `updates_returns_list` | ported | |
| 38 | createBoth_full_verification | `create_both_full_verification` | ported | |

Rust's own, in the same file: `every_failure_message_is_javas_word_for_word` (the eleven failure messages Java's test never triggers, each equal to Java's `ActionAssert` text), `a_verifier_that_fails_fails_the_assertion_with_its_own_message`, `the_principal_reaches_the_action_and_none_is_none`, `a_failing_action_under_execute_panics_with_its_error_and_execute_err_returns_it` (Java's `execute` throws the action's exception; Rust's panics with "Expected the action to succeed but it failed: boom"), `each_execute_stages_on_a_fresh_plan`, `a_created_date_with_nanoseconds_is_kept_to_microseconds`, `the_async_spec_runs_the_same_actions_with_the_same_messages` (`AsyncActionSpec`: the same two messages as cases 33 and 34).


### Domain types and the action plan

#### ModelTest (28 cases) - ekbatan-core/src/test/java/io/ekbatan/core/domain/ModelTest.java

Rust: `ekbatan/tests/domain_ported.rs`, module `model_test`, Java's `SampleModel` (a model with no fields of its own) and `SampleEvent`. Java's builder throws `NullPointerException` / `IllegalArgumentException`; Rust's `build()` returns `Error::Invalid` with Java's message, compared whole. Run: 57 passed (the whole file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | withInitialVersion_sets_version_to_1 | `model_test::with_initial_version_sets_version_to_1` | ported | |
| 2 | increaseVersion_increments_version | `model_test::increase_version_increments_version` | ported | |
| 3 | version_sets_explicit_version | `model_test::version_sets_explicit_version` | ported | |
| 4 | version_rejects_zero | `model_test::version_rejects_zero` | ported | "version must be greater than or equal to 1" |
| 5 | version_rejects_negative | `model_test::version_rejects_negative` | ported | the same message |
| 6 | withEvent_adds_event_to_list | `model_test::with_event_adds_event_to_list` | ported | `isInstanceOf` is a downcast through `as_any()` |
| 7 | withEvent_accumulates_multiple_events | `model_test::with_event_accumulates_multiple_events` | ported | |
| 8 | events_replaces_event_list | `model_test::events_replaces_event_list` | ported | `isSameAs` is `Arc::ptr_eq` |
| 9 | events_list_is_immutable | - | n/a | `events()` is a shared slice `&[Arc<dyn ModelEvent>]`: it has no add, and the field behind it is private (wallet-example's `Wallet` doc has the compile_fail test that the base fields can't be reached; run: `cargo test -p wallet-example --doc model`, 3 passed) |
| 10 | events_are_snapshot_from_builder | - | n/a | `build()` takes the builder by value: a builder can't be built twice, so a later `with_event` can't reach a model already built |
| 11 | builder_without_events_has_empty_list | `model_test::builder_without_events_has_empty_list` | ported | |
| 12 | createdDate_truncated_to_microseconds | `model_test::created_date_truncated_to_microseconds` | ported | |
| 13 | updatedDate_defaults_to_createdDate_when_null | `model_test::updated_date_defaults_to_created_date_when_null` | ported | |
| 14 | updatedDate_set_explicitly | `model_test::updated_date_set_explicitly` | ported | |
| 15 | updatedDate_truncated_to_microseconds | `model_test::updated_date_truncated_to_microseconds` | ported | |
| 16 | build_rejects_null_id | `model_test::build_rejects_null_id` | ported | "id cannot be null" |
| 17 | build_rejects_null_state | `model_test::build_rejects_null_state` | ported | "state cannot be null" |
| 18 | build_rejects_null_createdDate | `model_test::build_rejects_null_created_date` | ported | "createdDate cannot be null" |
| 19 | build_rejects_null_version | `model_test::build_rejects_null_version` | ported | "version cannot be null" |
| 20 | copyBase_copies_all_fields | `model_test::copy_base_copies_all_fields` | ported | |
| 21 | copyBase_events_are_independent_of_original | `model_test::copy_base_events_are_independent_of_original` | ported | |
| 22 | equals_same_fields | `model_test::equals_same_fields` | ported | |
| 23 | equals_ignores_events | `model_test::equals_ignores_events` | ported | |
| 24 | not_equal_different_id | `model_test::not_equal_different_id` | ported | |
| 25 | not_equal_different_version | `model_test::not_equal_different_version` | ported | |
| 26 | hashCode_based_on_id | - | n/a | Java's `hashCode`: `#[model]` derives `Clone`, `Debug`, `PartialEq`, not `Hash`, so a model is not a map key in Rust |
| 27 | isModel_returns_true | `model_test::is_model_returns_true` | ported | `is_model()` is an associated function |
| 28 | nextVersion_returns_copy_with_incremented_version | `model_test::next_version_returns_copy_with_incremented_version` | ported | |

Rust's own, in the same module: `equality_also_compares_the_models_own_fields_unlike_javas` (see "Found on the way"), `a_missing_field_of_its_own_is_refused_by_name` ("name cannot be null").

#### EntityTest (17 cases) - ekbatan-core/src/test/java/io/ekbatan/core/domain/EntityTest.java

Rust: `ekbatan/tests/domain_ported.rs`, module `entity_test`, Java's `SampleEntity`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | withInitialVersion_sets_version_to_1 | `entity_test::with_initial_version_sets_version_to_1` | ported | |
| 2 | increaseVersion_increments_version | `entity_test::increase_version_increments_version` | ported | |
| 3 | version_sets_explicit_version | `entity_test::version_sets_explicit_version` | ported | |
| 4 | version_rejects_zero | `entity_test::version_rejects_zero` | ported | "version must be >= 1": Java's `Entity` words it shorter than `Model`, and so does Rust's |
| 5 | version_rejects_negative | `entity_test::version_rejects_negative` | ported | |
| 6 | build_rejects_null_id | `entity_test::build_rejects_null_id` | ported | |
| 7 | build_rejects_null_state | `entity_test::build_rejects_null_state` | ported | |
| 8 | build_rejects_null_version | `entity_test::build_rejects_null_version` | ported | |
| 9 | copyBase_copies_all_fields | `entity_test::copy_base_copies_all_fields` | ported | |
| 10 | copyBase_allows_field_override | `entity_test::copy_base_allows_field_override` | ported | |
| 11 | equals_same_fields | `entity_test::equals_same_fields` | ported | |
| 12 | not_equal_different_id | `entity_test::not_equal_different_id` | ported | |
| 13 | not_equal_different_state | `entity_test::not_equal_different_state` | ported | |
| 14 | not_equal_different_version | `entity_test::not_equal_different_version` | ported | |
| 15 | hashCode_based_on_id | - | n/a | Java's `hashCode`: `#[entity]` derives no `Hash`, as `#[model]` |
| 16 | isModel_returns_false | `entity_test::is_model_returns_false` | ported | |
| 17 | nextVersion_returns_copy_with_incremented_version | `entity_test::next_version_returns_copy_with_incremented_version` | ported | |

#### IdTest (13 cases) - ekbatan-core/src/test/java/io/ekbatan/core/domain/IdTest.java

Rust: `ekbatan/tests/domain_ported.rs`, module `id_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | of_with_uuid_creates_id | `id_test::of_with_uuid_creates_id` | ported | Java's `getId()` alias is case 13 |
| 2 | of_with_string_creates_id | - | n/a | Java's `Id.of(Class, String)` overload: Rust's `Id::of` takes a `Uuid` (text goes through `Uuid::parse_str`) |
| 3 | of_rejects_null_class | - | n/a | a null `Class`: the model is a type argument here |
| 4 | random_creates_non_null_id | `id_test::random_creates_non_null_id` | ported | not the nil UUID |
| 5 | random_creates_unique_ids | `id_test::random_creates_unique_ids` | ported | |
| 6 | random_rejects_null_class | - | n/a | as case 3 |
| 7 | equals_same_uuid_same_type | `id_test::equals_same_uuid_same_type` | ported | |
| 8 | equals_different_uuid | `id_test::equals_different_uuid` | ported | |
| 9 | hashCode_consistent_with_equals | `id_test::hash_code_consistent_with_equals` | ported | `Id` implements `Hash` |
| 10 | compareTo_delegates_to_uuid | - | n/a | Java's `Comparable`: Rust's `Id` has no ordering (`PartialOrd`/`Ord`) |
| 11 | toString_returns_uuid_string | `id_test::to_string_returns_uuid_string` | ported | `Display` |
| 12 | stringValue_returns_uuid_string | `id_test::string_value_returns_uuid_string` | ported | `ModelId::uuid(&id).to_string()` |
| 13 | getId_returns_same_as_getValue | `id_test::get_id_returns_same_as_get_value` | ported | `ModelId::uuid` and `value()` agree |

#### ShardIdentifierTest (7 cases) - ekbatan-core/src/test/java/io/ekbatan/core/shard/ShardIdentifierTest.java

Rust: `ekbatan/tests/domain_ported.rs`, module `shard_identifier_test`; `ekbatan/src/shard.rs`'s `coordinates_are_checked_as_javas_are` and `an_id_keeps_its_shard_in_javas_layout` covered part of it before (run: 6 passed).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_accept_minimum_coordinates | `shard_identifier_test::should_accept_minimum_coordinates` | ported | |
| 2 | should_accept_maximum_coordinates | `shard_identifier_test::should_accept_maximum_coordinates` | ported | |
| 3 | should_reject_group_below_range | - | n/a | `ShardIdentifier::of` takes `u32`: -1 doesn't type-check |
| 4 | should_reject_group_above_range | `shard_identifier_test::should_reject_group_above_range` | ported | "group must be 0 or 255 or between them", Java's message whole |
| 5 | should_reject_member_below_range | - | n/a | as case 3 |
| 6 | should_reject_member_above_range | `shard_identifier_test::should_reject_member_above_range` | ported | "member must be 0 or 63 or between them" |
| 7 | should_round_trip_maximum_coordinates_through_sharded_uuid | `shard_identifier_test::should_round_trip_maximum_coordinates_through_sharded_uuid` | ported | |

#### ModelEventTest (7 cases) - ekbatan-core/src/test/java/io/ekbatan/core/domain/ModelEventTest.java

Java's event carries `modelId` and `modelName` itself, set by its constructor. A Rust event carries neither: the event log takes both from the model the event is attached to, and writes them first in the payload as Java's JSON has them (`ekbatan/src/domain/event.rs`). So the constructor's rules have nothing to act on.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | constructor_sets_modelId_and_modelName | - | n/a | no such fields on a Rust event; what they feed, the row's `model_id` and `model_type`, is checked by `wallet-example/tests/event_persister_ported.rs` `should_persist_single_event_with_denormalized_action_context` (4 databases) |
| 2 | modelName_is_class_simple_name | - | n/a | as case 1; the simple name is `Persistable::model_name()`, which `ActionSpecTest`'s ported messages show ("TestModel") |
| 3 | constructor_rejects_null_modelId | - | n/a | no model id is passed to a Rust event |
| 4 | constructor_rejects_blank_modelId | - | n/a | as case 3 |
| 5 | constructor_rejects_whitespace_modelId | - | n/a | as case 3 |
| 6 | constructor_rejects_null_modelClass | - | n/a | as case 3; the model is the type argument of `#[model_event(Model)]` |
| 7 | is_serializable | - | n/a | Java's `Serializable`; a Rust event derives serde's `Serialize` (`wallet-example/tests/model.rs` `events_serialize_with_java_names`) |

#### TypedValueTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/domain/TypedValueTest.java

`TypedValue<T>` is Java's base class for one-value wrappers (equality, hash and `toString` by value). Rust has none: a newtype with `#[derive(PartialEq, Eq, Hash, Debug)]` is the language's own form, and nothing in the framework takes a `TypedValue`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | getValue_returns_wrapped_value | - | n/a | Java's `TypedValue` base class; Rust's newtypes derive the same by value |
| 2 | constructor_rejects_null | - | n/a | as 1 |
| 3 | equals_same_type_same_value | - | n/a | as 1 |
| 4 | equals_same_type_different_value | - | n/a | as 1 |
| 5 | equals_different_type_same_value_not_equal | - | n/a | as 1 |
| 6 | equals_null | - | n/a | as 1 |
| 7 | equals_same_instance | - | n/a | as 1 |
| 8 | hashCode_same_for_equal_values | - | n/a | as 1 |
| 9 | hashCode_different_for_different_values | - | n/a | as 1 |
| 10 | toString_includes_class_name_and_value | - | n/a | as 1 |

#### ValidateTest (23 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/ValidateTest.java

Java's internal `Validate` helper (`notNull`, `isTrue`, `notBlank`, `inclusiveBetween`, `notEmpty`, `isInstanceOf`, each with a varargs form). Rust has no such helper: each check is written where it applies and returns `Error::Invalid` with Java's message, and those messages are tested where they are used (`ModelTest`, `EntityTest`, `ShardIdentifierTest` above, the config classes).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | notNull_returns_the_value_when_non_null | - | n/a | Java's internal `Validate` helper; Rust writes each check where it applies |
| 2 | notNull_throws_NPE_with_message_when_null | - | n/a | as 1 |
| 3 | isTrue_returns_normally_when_true | - | n/a | as 1 |
| 4 | isTrue_throws_IAE_with_message_when_false | - | n/a | as 1 |
| 5 | notBlank_returns_the_value_when_populated | - | n/a | as 1 |
| 6 | notBlank_throws_NPE_when_null | - | n/a | as 1 |
| 7 | notBlank_throws_IAE_when_empty | - | n/a | as 1 |
| 8 | notBlank_throws_IAE_when_whitespace_only | - | n/a | as 1 |
| 9 | inclusiveBetween_returns_normally_at_endpoints_and_inside | - | n/a | as 1 |
| 10 | inclusiveBetween_throws_IAE_below_range | - | n/a | as 1 |
| 11 | inclusiveBetween_throws_IAE_above_range | - | n/a | as 1 |
| 12 | notEmpty_returns_the_collection_when_populated | - | n/a | as 1 |
| 13 | notEmpty_throws_NPE_when_null | - | n/a | as 1 |
| 14 | notEmpty_throws_IAE_when_empty | - | n/a | as 1 |
| 15 | isInstanceOf_returns_normally_for_matching_type | - | n/a | as 1 |
| 16 | isInstanceOf_throws_IAE_for_mismatched_type | - | n/a | as 1 |
| 17 | isInstanceOf_throws_IAE_when_obj_is_null | - | n/a | as 1 |
| 18 | isTrue_varargs_formats_message_when_false | - | n/a | as 1 |
| 19 | notNull_varargs_formats_message_when_null | - | n/a | as 1 |
| 20 | notBlank_varargs_formats_message_when_blank | - | n/a | as 1 |
| 21 | notEmpty_varargs_formats_message_when_empty | - | n/a | as 1 |
| 22 | inclusiveBetween_varargs_formats_message_when_out_of_range | - | n/a | as 1 |
| 23 | isInstanceOf_varargs_formats_message_when_mismatched | - | n/a | as 1 |

#### CollectionUtilsTest (3 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/CollectionUtilsTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | isEmpty_returns_true_for_null | - | n/a | a null-safe emptiness helper for Java collections; Rust's can't be null and have `is_empty()` |
| 2 | isEmpty_returns_true_for_empty_collection | - | n/a | as 1 |
| 3 | isEmpty_returns_false_for_populated_collection | - | n/a | as 1 |

#### MapUtilsTest (3 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/MapUtilsTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | isNotEmpty_returns_false_for_null | - | n/a | as CollectionUtilsTest, for maps |
| 2 | isNotEmpty_returns_false_for_empty_map | - | n/a | as 1 |
| 3 | isNotEmpty_returns_true_for_populated_map | - | n/a | as 1 |

#### ActionPlanTest (18 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionPlanTest.java

Rust: `ekbatan/tests/action_plan_ported.rs`, Java's `TestModel` and `TestProduct`. Java's plan keeps a type's changes in a map keyed by id and hands back the very object (`isSameAs`); Rust's keeps them in staging order, a clone of what was staged, so "the same" is checked as equal. Run: 14 passed (12 Java cases, 2 of Rust's own).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | empty_plan_has_no_changes | `empty_plan_has_no_changes` | ported | |
| 2 | add_registers_addition | `add_registers_addition` | ported | the staged one is equal to the model, with the same id |
| 3 | add_returns_the_entity | `add_returns_the_entity` | ported | equal, events included |
| 4 | update_registers_update | `update_registers_update` | ported | |
| 5 | update_returns_next_version | `update_returns_next_version` | ported | |
| 6 | addAll_registers_multiple_additions | `add_all_registers_multiple_additions` | ported | |
| 7 | addAll_with_empty_list_returns_empty | `add_all_with_empty_list_returns_empty` | ported | |
| 8 | addAll_with_null_is_refused | - | n/a | a null collection |
| 9 | add_with_null_is_refused | - | n/a | a null entity |
| 10 | addAll_with_a_null_inside_is_refused | - | n/a | a null element |
| 11 | updateAll_with_empty_list_returns_empty | `update_all_with_empty_list_returns_empty` | ported | |
| 12 | updateAll_with_null_is_refused | - | n/a | a null collection |
| 13 | update_with_null_is_refused | - | n/a | a null entity |
| 14 | additions_returns_empty_for_unregistered_type | `additions_returns_empty_for_unregistered_type` | ported | |
| 15 | updates_returns_empty_for_unregistered_type | `updates_returns_empty_for_unregistered_type` | ported | |
| 16 | changes_map_is_unmodifiable | - | n/a | `changes()` is an iterator over shared borrows: nothing can be put through it |
| 17 | mixed_types_tracked_separately | `mixed_types_tracked_separately` | ported | |
| 18 | add_same_id_twice_throws | `add_same_id_twice_throws` | ported | Java's three fragments found; the whole Rust message is pinned too. It shows Rust code where Java's shows Java's (`wallet.deposit(10)?.withdraw(5)?`, `plan.update(...)`), on purpose |

Rust's own: `an_update_of_a_row_staged_for_insert_is_refused_naming_both_operations`, `the_plans_events_are_its_models_events_additions_first`.


### Configuration, data sources, registries and pools

#### DataSourceConfigValidationTest (21 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DataSourceConfigValidationTest.java

Rust: `ekbatan/tests/data_source_config_ported.rs`. Java's builder takes `int`/`long` milliseconds and checks in `build()`; Rust's `DataSourceConfig` holds `u32` and `Duration`, checked by `validate()`. A negative number can't be written in Rust code, so those cases read a config tree (what a YAML, TOML or JSON file becomes, through `EkbatanConfig::from_tree_with_env`). Messages name Rust's spelling of a setting (`pool_timeout` for `poolTimeout`). Run: `cargo test -p ekbatan --test data_source_config_ported`, 19 passed (30.0 s: case 9 waits out a real pool).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_reject_a_pool_that_can_never_serve_a_connection | `should_reject_a_pool_that_can_never_serve_a_connection` | ported | "maximum_pool_size must be at least 1" (Java: "maximumPoolSize must be at least 1") |
| 2 | should_reject_a_negative_pool_size | `should_reject_a_negative_pool_size` | ported | from a file only; refused naming the key: "...primary_config.maximum_pool_size must be a whole number" (Java: "maximumPoolSize must be at least 1"; Java's test asks only for the name) |
| 3 | should_reject_a_minimum_idle_above_the_maximum | `should_reject_a_minimum_idle_above_the_maximum` | ported | "minimum_idle cannot exceed maximum_pool_size (5)" |
| 4 | should_reject_a_negative_minimum_idle | `should_reject_a_negative_minimum_idle` | ported | from a file only: "...minimum_idle must be a whole number" (Java: "minimumIdle cannot be negative"; Java's test asks only for the name) |
| 5 | should_reject_a_negative_idle_timeout | `should_reject_a_negative_idle_timeout` | ported | from a file only (`PT-0.001S`): "...idle_timeout cannot be negative", Java's words |
| 6 | should_reject_a_pool_timeout_that_is_not_more_than_zero | `should_reject_a_pool_timeout_that_is_not_more_than_zero` | differs | 0: Rust "pool_timeout must be more than zero (left out, it is 30 seconds)", Java's words. -1 and -30000 (from a file, `PT-0.001S`, `PT-30S`): Rust "...primary_config.pool_timeout cannot be negative"; Java "poolTimeout must be more than zero (left out, it is 30 seconds)" |
| 7 | should_reject_a_pool_timeout_below_hikaris_floor | `should_reject_a_pool_timeout_below_hikaris_floor` | differs | 1, 100, 249 ms: Java refuses, "poolTimeout must be at least 250 ms (PT0.25S), HikariCP's floor"; Rust takes them (no HikariCP; bb8 takes any wait above zero) |
| 8 | should_accept_a_pool_timeout_from_hikaris_floor_up | `should_accept_a_pool_timeout_from_hikaris_floor_up` | ported | 250, 1000, 30000 ms kept as given |
| 9 | a_pool_timeout_left_out_is_ekbatans_own_30_seconds | `a_pool_timeout_left_out_is_ekbatans_own_30_seconds` | differs | Java's config holds 30000; Rust's holds `None` and the pool waits 30 seconds: run on a SQLite pool of one, its connection held, the next statement failed after 30.0 s with "...timed out waiting for a connection from the pool after 30s (pool_timeout)" |
| 10 | should_reject_a_max_lifetime_that_is_not_more_than_zero | `should_reject_a_max_lifetime_that_is_not_more_than_zero` | differs | 0: Rust "max_lifetime must be more than zero (left out, it is 30 minutes); for practically no limit, write a long one, such as P30D"; Java "...write a long duration such as P30D". -1 and -1800000 (from a file): Rust "...max_lifetime cannot be negative" |
| 11 | should_reject_a_max_lifetime_below_hikaris_floor | `should_reject_a_max_lifetime_below_hikaris_floor` | differs | 1 ms, 10 s, 29.999 s: Java refuses, "maxLifetime must be at least 30 seconds (PT30S); HikariCP replaces anything shorter with 30 minutes"; Rust takes them (no HikariCP) |
| 12 | should_accept_a_max_lifetime_from_hikaris_floor_up | `should_accept_a_max_lifetime_from_hikaris_floor_up` | ported | 30 s, 10 min, 30 min, 30 days kept as given |
| 13 | a_max_lifetime_left_out_is_30_minutes | `a_max_lifetime_left_out_is_30_minutes` | differs | Java's config holds 1800000; Rust's holds `None`, and the pool applies 30 minutes (`persistence/connect.rs`, `MAX_LIFETIME`). The 30 minutes are read, not run (a run would take 30 minutes); `wallet-example/tests/max_lifetime.rs` runs a left-out lifetime keeping a connection |
| 14 | should_accept_zero_as_leak_detection_disabled | `should_accept_zero_as_leak_detection_disabled` | ported | |
| 15 | should_accept_a_leak_detection_threshold_hikari_will_honour | `should_accept_a_leak_detection_threshold_hikari_will_honour` | ported | |
| 16 | should_reject_a_leak_detection_threshold_hikari_would_silently_disable | `should_reject_a_leak_detection_threshold_hikari_would_silently_disable` | differs | 1000 ms: Java refuses, "leakDetectionThreshold must be 0 (disabled) or at least 2000 ms; Hikari disables anything smaller"; Rust takes it and warns about a connection held longer (Rust's own leak watch, no Hikari) |
| 17 | should_reject_a_negative_leak_detection_threshold | `should_reject_a_negative_leak_detection_threshold` | ported | from a file only (`PT-1S`): "...leak_detection_threshold cannot be negative" (Java's test asks only for the name) |
| 18 | should_name_the_field_when_an_optional_setter_is_given_null | - | n/a | Java's null passed to an `Optional` setter; Rust's field is an `Option`, no null |
| 19 | a_blank_driver_class_name_means_none | - | n/a | Rust has no driver class: the dialect picks the driver. A config file's `driverClassName` is refused as any unknown key (`ekbatan/tests/config.rs`, `javas_driver_class_name_is_refused_as_any_unknown_key`, passed) |
| 20 | a_driver_class_name_loses_its_surrounding_spaces | - | n/a | as 19 |
| 21 | should_still_build_with_defaults_untouched | `should_still_build_with_defaults_untouched` | differs | pool 10, no minimum idle, idle timeout or leak detection, as Java; `pool_timeout` and `max_lifetime` `None` where Java's hold 30000 and 1800000 (as 9 and 13) |

Rust's own, found on the way: `a_pool_size_past_32_bits_is_refused_not_cut_down`. A config file's `maximum_pool_size` or `minimum_idle` past 4294967295 was cut to its low 32 bits: 4294967297 read as a pool of 1, 4294967306 as 10, and 4294967296 was refused as "must be at least 1". A plain bug (a wrong result), fixed in its own commit in `ekbatan/src/config/sharding.rs` (`count`); the test failed before the fix (`left: "...: maximum_pool_size must be at least 1"`) and passes after: "...maximum_pool_size must be between 0 and 4294967295".

#### PropertyKeyNormalizerTest (16 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/PropertyKeyNormalizerTest.java

Rust: `ekbatan/tests/sharding_config_ported.rs`, module `property_key_normalizer_test`. Java's `kebabToCamel` is Rust's public `ekbatan::canonical_key` (its doc says so; it folds snake_case too); Java's inputs and outputs are used as they are. Java's `toReaderKey(s)` turn a flat dotted key into the slash path of Jackson's properties reader, for the flat properties every Java DI integration hands over; Rust reads a tree (YAML, TOML, JSON) and has no DI integration (the user's decision of 2026-12-25), so it has no such path. Run: `cargo test -p ekbatan --test sharding_config_ported`, 25 passed.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | leavesPlainCamelCaseUntouched | `property_key_normalizer_test::leaves_plain_camel_case_untouched` | ported | |
| 2 | leavesEmptyAndSingleSegmentUntouched | `property_key_normalizer_test::leaves_empty_and_single_segment_untouched` | ported | |
| 3 | foldsSingleHyphen | `property_key_normalizer_test::folds_single_hyphen` | ported | |
| 4 | foldsMultipleHyphensPerSegment | `property_key_normalizer_test::folds_multiple_hyphens_per_segment` | ported | |
| 5 | preservesDotSeparatedPaths | `property_key_normalizer_test::preserves_dot_separated_paths` | ported | |
| 6 | handlesMixedKebabAndCamelInSamePath | `property_key_normalizer_test::handles_mixed_kebab_and_camel_in_same_path` | ported | |
| 7 | uppercasesOnlyTheCharacterAfterTheHyphen | `property_key_normalizer_test::uppercases_only_the_character_after_the_hyphen` | ported | |
| 8 | leavesNumericSegmentsAlone | `property_key_normalizer_test::leaves_numeric_segments_alone` | ported | |
| 9 | leavesDriverSettingNamesInsideDataSourcePropertiesExactlyAsWritten | `property_key_normalizer_test::leaves_driver_setting_names_inside_data_source_properties_exactly_as_written` | ported | through the reader: `data-source-properties` folded as any key; `keyStorePassword`, `ha.enableJMX`, `some-driver-setting` each refused by PostgreSQL's check under its own name as written; `application_name` kept as written |
| 10 | readerKeyTurnsTheStructureDotsIntoSlashesAndLeavesTheSettingNameAlone | - | n/a | Java's flat properties path for DI integrations; Rust reads a tree and has no DI |
| 11 | readerKeyTurnsEveryDotOfAnyOtherKeyIntoASlash | - | n/a | as 10 |
| 12 | readerKeySplitsAtTheFirstDataSourcePropertiesSegmentOnly | - | n/a | as 10 |
| 13 | readerKeyRefusesASettingNameTheReaderWouldTreatAsStructure | - | n/a | as 10 |
| 14 | readerKeyRefusesAConfigNamedDataSourceProperties | - | n/a | as 10 |
| 15 | readerKeyRefusesAStructuralKeyHoldingTheSeparator | - | n/a | as 10 |
| 16 | readerKeysCopyTheValuesUntouched | - | n/a | as 10 |

#### DataSourceConfigDialectTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DataSourceConfigDialectTest.java

Rust: `ekbatan/tests/sharding_config_ported.rs`, module `data_source_config_dialect_test`, through `DataSourceConfig::from_url`. Java's URLs are JDBC URLs, which Rust refuses naming its own form (the user's decision of 2026-12-13; `ekbatan/src/config/data_source.rs`, `a_jdbc_url_is_refused_naming_rusts_form`); Java's URLs to be read are written in Rust's forms, and Java's refused URLs are used as they are. Run: 25 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | resolves_the_dialect_from_the_scheme_not_from_the_rest_of_the_url | `data_source_config_dialect_test::resolves_the_dialect_from_the_scheme_not_from_the_rest_of_the_url` | ported | Java's 12 URLs in Rust's forms (`jdbc:mysql:aurora://` as plain `mysql://`, `jdbc:mariadb:sequential://h1,h2` as `mariadb://h1,h2`), each its scheme's dialect |
| 2 | rejects_a_url_it_cannot_recognise | `data_source_config_dialect_test::rejects_a_url_it_cannot_recognise` | differs | `not-a-jdbc-url`: Java "Cannot determine the database dialect ..."; Rust "The URL starts with no scheme (such as postgres://) to tell the database by. A URL is written postgres://host:5432/db (or postgresql://), mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the file>, with the login in username and password." |
| 3 | rejects_a_recognised_but_unsupported_database_with_a_distinct_message | `data_source_config_dialect_test::rejects_a_recognised_but_unsupported_database_with_a_distinct_message` | differs | `jdbc:h2:mem:test`: Java "... does not support ... PostgreSQL, MySQL, MariaDB"; Rust "The URL is a JDBC URL (jdbc:h2:...), which is the Java port's form. Here a URL is written ..." A distinct message, as Java asks, in other words; `sqlserver://db1/orders`: "The URL starts 'sqlserver://', which is not read here. ..." |
| 4 | never_repeats_a_refused_url_since_it_can_carry_the_password | `data_source_config_dialect_test::never_repeats_a_refused_url_since_it_can_carry_the_password` | ported | Java's five URLs as they are; no message holds `Zq7-s3cret` |
| 5 | still_names_the_scheme_of_a_refused_url | `data_source_config_dialect_test::still_names_the_scheme_of_a_refused_url` | ported | Rust names the scheme as written, "(jdbc:h2:...)", where Java names "H2"; no password |

#### ShardingConfigYamlTest (3 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/ShardingConfigYamlTest.java

Rust: `ekbatan/tests/sharding_config_ported.rs`, module `sharding_config_yaml_test`. Java's test walks a parsed YAML map into the builders by hand, "the framework does not ship a YAML loader"; Rust ships one, so Java's YAML (under `ekbatan:`, with `url` in Rust's forms) is read by `EkbatanConfig::load_with_env` as an app's file is. Run: 25 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_deserialize_full_sharding_config_from_yaml | `sharding_config_yaml_test::should_deserialize_full_sharding_config_from_yaml` | differs | every field as Java's; the data source properties use PostgreSQL names tokio-postgres reads (`application_name`, `keepalives`, `connect_timeout`; Java's `ApplicationName` and `ha.enableJMX` are refused by name on PostgreSQL in Rust). Differs on a boolean value: Java keeps `true` as "true"; Rust writes it on PostgreSQL as tokio-postgres reads a switch, "1" (MySQL's `prefer_socket: true` stays "true", run in a probe) |
| 2 | should_handle_member_with_only_primary_config | `sharding_config_yaml_test::should_handle_member_with_only_primary_config` | ported | pool size 10 when left out |
| 3 | should_throw_clear_error_when_member_omits_primary_config | `sharding_config_yaml_test::should_throw_clear_error_when_member_omits_primary_config` | ported | "ekbatan.sharding.groups[0].members[0]: configs.primary_config is required" |

#### ShardingConfigJacksonBindingTest (11 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/ShardingConfigJacksonBindingTest.java

Rust: `ekbatan/tests/sharding_config_ported.rs`, module `sharding_config_jackson_binding_test`; Java's cases 1 to 3 are the YAML of `ShardingConfigYamlTest` read by Jackson, so they map to the same Rust tests. Run: 25 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_deserialize_full_sharding_config_from_yaml | `sharding_config_yaml_test::should_deserialize_full_sharding_config_from_yaml` | differs | as ShardingConfigYamlTest 1 (a PostgreSQL boolean property is "1") |
| 2 | should_handle_member_with_only_primary_config | `sharding_config_yaml_test::should_handle_member_with_only_primary_config` | ported | |
| 3 | should_throw_clear_error_when_member_omits_primary_config | `sharding_config_yaml_test::should_throw_clear_error_when_member_omits_primary_config` | ported | |
| 4 | should_fail_fast_on_unknown_property | `sharding_config_jackson_binding_test::should_fail_fast_on_unknown_property` | ported | "ekbatan.sharding.groups[0].memmbers means nothing here; known keys: group, name, members" |
| 5 | should_bind_unknown_shard_policy_from_yaml_whatever_the_spelling | `sharding_config_jackson_binding_test::should_bind_unknown_shard_policy_from_yaml_whatever_the_spelling` | ported | all six of Java's spellings |
| 6 | should_use_default_shard_when_yaml_omits_the_policy | `sharding_config_jackson_binding_test::should_use_default_shard_when_yaml_omits_the_policy` | ported | |
| 7 | should_refuse_a_policy_value_that_names_neither | `sharding_config_jackson_binding_test::should_refuse_a_policy_value_that_names_neither` | differs | `shrug`: Java "unknownShardPolicy must be 'useDefaultShard' or 'fail'"; Rust "ekbatan.sharding.unknown_shard_policy must be USE_DEFAULT_SHARD or FAIL" |
| 8 | should_name_the_event_tables_schema_eventlog_when_yaml_omits_it | `sharding_config_jackson_binding_test::should_name_the_event_tables_schema_eventlog_when_yaml_omits_it` | ported | |
| 9 | should_bind_the_event_tables_schema_from_yaml | `sharding_config_jackson_binding_test::should_bind_the_event_tables_schema_from_yaml` | ported | |
| 10 | should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on | `sharding_config_jackson_binding_test::should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on` | ported | Java's message whole, the setting as `eventlog_schema`: "... must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'" |
| 11 | should_keep_the_event_tables_schema_set_in_code | `sharding_config_jackson_binding_test::should_keep_the_event_tables_schema_set_in_code` | ported | a `ShardingConfig` built in code, validated |

#### ShardingConfigPropertiesReaderTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/ShardingConfigPropertiesReaderTest.java

Every case reads flat properties lines through `PropertyKeyNormalizer.toReaderKeys` and Jackson's properties reader, the path of Java's DI integrations. Rust has neither (a tree is read; no DI). The intent of 1 and 2, names and values arriving as written and each config keeping its own, is run in `sharding_config_yaml_test::should_deserialize_full_sharding_config_from_yaml` (primary's three, none on the secondary) and `property_key_normalizer_test::leaves_driver_setting_names_inside_data_source_properties_exactly_as_written`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_driver_setting_name_and_value_arrives_exactly_as_written | - | n/a | flat properties path (Java DI) |
| 2 | each_config_keeps_its_own_driver_settings | - | n/a | as 1 |
| 3 | without_the_escape_a_name_that_begins_another_is_lost | - | n/a | a test of Jackson's plain properties reader |
| 4 | a_driver_setting_name_the_reader_would_treat_as_structure_is_refused | - | n/a | as 1 |
| 5 | list_positions_still_work_for_several_groups_and_members | - | n/a | as 1; Rust's lists are YAML/TOML/JSON arrays (`ekbatan/tests/config.rs`, `javas_sharded_file_reads_the_same_in_yaml_toml_and_json_once_its_datasources_are_rusts`, passed) |

#### DriverSettingsLedgerTest (3 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DriverSettingsLedgerTest.java

Java keeps a ledger of every setting of the JDBC drivers (pgjdbc, MySQL Connector/J, MariaDB Connector/J), saying which holds a user name or a secret, and these tests fail when a driver upgrade brings a setting the ledger lacks. Rust's drivers are other libraries, and Rust needs no such list: every value of a data source property is treated as a secret and never shown, and only the login names (`user`, `password`, any letter case) are refused (`ekbatan/src/config/data_source.rs`, `only_the_login_names_are_refused`, `a_value_never_shows_when_the_driver_refuses_it`, `debug_shows_property_names_never_values`; run: `cargo test -p ekbatan --lib config`, 76 passed, 1 ignored).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_postgresql_setting_is_in_the_ledger | - | n/a | pgjdbc's `PGProperty`; no ledger in Rust (every value secret) |
| 2 | every_mysql_setting_and_alias_is_in_the_ledger | - | n/a | Connector/J's `PropertyKey`; as 1 |
| 3 | every_mariadb_setting_and_alias_is_in_the_ledger | - | n/a | MariaDB Connector/J's options; as 1 |

#### DatabaseRegistryFromConfigTest (15 cases) - ekbatan-core/src/test/java/io/ekbatan/core/shard/DatabaseRegistryFromConfigTest.java

Rust: `ekbatan/tests/database_registry_ported.rs`, module `database_registry_from_config_test`, on `DatabaseRegistry::from_sharding_config` (Java's `fromConfig`). Pools open no connection until used, as Java's (`initializationFailTimeout = -1`), so Java's made-up hosts are used. Java's `isSameAs`/`isNotSameAs` on managers and providers: Rust compares shard identifiers, and tells pools apart by closing one (see DatabaseRegistrySecondaryPoolTest). Run: `cargo test -p ekbatan --test database_registry_ported`, 18 passed.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_create_registry_with_two_shards_across_two_groups | `database_registry_from_config_test::should_create_registry_with_two_shards_across_two_groups` | ported | two shards, each manager PostgreSQL |
| 2 | should_create_registry_with_single_shard | `database_registry_from_config_test::should_create_registry_with_single_shard` | ported | |
| 3 | should_create_registry_with_multiple_members_in_one_group | `database_registry_from_config_test::should_create_registry_with_multiple_members_in_one_group` | ported | not the same: closing 0/0's pool leaves 0/1's open |
| 4 | should_derive_dialect_from_member_config | `database_registry_from_config_test::should_derive_dialect_from_member_config` | ported | |
| 5 | should_fail_when_default_shard_not_in_config | `database_registry_from_config_test::should_fail_when_default_shard_not_in_config` | differs | Java "defaultShard must reference a registered database"; Rust `Error::Config` "default_shard 9/9 is not one of the configured shards" |
| 6 | should_set_default_transaction_manager_correctly | `database_registry_from_config_test::should_set_default_transaction_manager_correctly` | ported | |
| 7 | should_fall_back_to_the_default_for_an_unregistered_shard | `database_registry_from_config_test::should_fall_back_to_the_default_for_an_unregistered_shard` | ported | |
| 8 | should_fail_on_an_unregistered_shard_when_configured_to | `database_registry_from_config_test::should_fail_on_an_unregistered_shard_when_configured_to` | differs | Java "... is not registered and unknownShardPolicy is FAIL"; Rust `Error::UnknownShard(9/9)`, "no database for shard 9/9" |
| 9 | should_use_default_shard_when_the_config_does_not_name_a_policy | `database_registry_from_config_test::should_use_default_shard_when_the_config_does_not_name_a_policy` | ported | `UnknownShardPolicy::default()`, and a registry built with no policy |
| 10 | should_name_the_event_tables_schema_eventlog_when_nothing_sets_it | `database_registry_from_config_test::should_name_the_event_tables_schema_eventlog_when_nothing_sets_it` | ported | from a config and from the builder |
| 11 | should_copy_the_event_tables_schema_from_the_config | `database_registry_from_config_test::should_copy_the_event_tables_schema_from_the_config` | ported | |
| 12 | should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on | `database_registry_from_config_test::should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on` | ported | Java's message whole, as `eventlog_schema`; the builder refuses at `build()`, the registry's `with_eventlog_schema` at once |
| 13 | should_take_null_for_the_default_event_tables_schema_like_the_other_settings | - | n/a | Java's null; Rust's builder takes a name or nothing (left out, `eventlog`: case 10) |
| 14 | should_leave_the_registrys_own_contexts_on_eventlog_whatever_the_event_tables_schema | `wallet-example/tests/eventlog_schema.rs` (`on_*`) | covered | Java checks its jOOQ contexts render the app's own `eventlog.events` unchanged; Rust's registry hands out connections, not a query renderer, and the Rust run writes the app's own `eventlog.events` beside events in another schema and finds it untouched (PROBE `events_in_eventlog_app_table_untouched: yes`) |
| 15 | should_refuse_and_default_exactly_as_the_other_ports_do | `database_registry_from_config_test::should_refuse_and_default_exactly_as_the_other_ports_do` | ported | the same five names refused, default `eventlog`; PROBE message "invalid configuration: eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'" (Java's: "eventlogSchema must be ..." with no prefix) |

#### DatabaseRegistrySecondaryPoolTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/shard/DatabaseRegistrySecondaryPoolTest.java

Rust: `ekbatan/tests/database_registry_ported.rs`, module `database_registry_secondary_pool_test`. A Rust `ConnectionProvider` is a handle to a pool: one pool is told by closing it through one handle and borrowing through the other ("no database connection: the pool is closed", no connect tried); a pool of its own tries to connect instead (to 127.0.0.1:1, refused at once). Run: 18 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_member_with_no_replica_shares_one_pool | `database_registry_secondary_pool_test::a_member_with_no_replica_shares_one_pool` | ported | |
| 2 | a_member_with_a_replica_keeps_two_pools | `database_registry_secondary_pool_test::a_member_with_a_replica_keeps_two_pools` | ported | Java also compares the replica's JDBC URL; a Rust provider never shows its URL, so the replica's own pool size (7 against the primary's 20) tells it |
| 3 | closing_a_shared_provider_happens_once_and_stays_closed | `database_registry_secondary_pool_test::closing_a_shared_provider_happens_once_and_stays_closed` | ported | the blocking registry's `close()` twice; both handles closed |
| 4 | separate_members_never_share_a_pool | `database_registry_secondary_pool_test::separate_members_never_share_a_pool` | ported | |
| 5 | a_default_shard_naming_no_member_builds_no_pools | `database_registry_secondary_pool_test::a_default_shard_naming_no_member_builds_no_pools` | ported | read off the error as Java does: `Error::Config` from the config check, which runs before any pool is built (pools first would give `Error::UnknownShard`) |

#### DataSourceConfigDurationBindingTest (21 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DataSourceConfigDurationBindingTest.java

Rust: `ekbatan/tests/data_source_durations_ported.rs`. Java binds with Jackson (properties and YAML); Rust reads a config tree through `EkbatanConfig::from_tree_with_env`, and a YAML file where Java uses YAML. Rust keeps a `Duration` to the nanosecond where Java keeps whole milliseconds, never repeats a value in a message, and has no HikariCP floors. Run: `cargo test -p ekbatan --test data_source_durations_ported`, 20 passed.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | idle_timeout_reads_an_iso_duration_as_milliseconds | `idle_timeout_reads_an_iso_duration_as_milliseconds` | differs | seven of Java's eight values read the same (`pt10m`, `PT0,25S`, spaces around); `PT0S`: Java takes it, Rust refuses "...: idle_timeout must be more than zero (left out, it is 10 minutes)" (bb8 panics on zero) |
| 2 | leak_detection_threshold_reads_an_iso_duration_as_milliseconds | `leak_detection_threshold_reads_an_iso_duration_as_milliseconds` | ported | |
| 3 | pool_timeout_reads_an_iso_duration_as_milliseconds | `pool_timeout_reads_an_iso_duration_as_milliseconds` | ported | |
| 4 | max_lifetime_reads_an_iso_duration_as_milliseconds | `max_lifetime_reads_an_iso_duration_as_milliseconds` | ported | |
| 5 | all_four_read_from_yaml_too | `all_four_read_from_yaml_too` | ported | a YAML file through `EkbatanConfig::load_with_env` |
| 6 | a_configuration_without_a_pool_timeout_gets_30_seconds | `a_configuration_without_a_pool_timeout_gets_30_seconds` | differs | Java's config holds 30000; Rust's holds `None` and the pool waits 30 s (run in `data_source_config_ported.rs`) |
| 7 | a_configuration_without_a_max_lifetime_gets_30_minutes | `a_configuration_without_a_max_lifetime_gets_30_minutes` | differs | Java's config holds 1800000; Rust's holds `None` and the pool applies 30 minutes |
| 8 | a_bare_number_is_refused_with_what_it_used_to_mean | `a_bare_number_is_refused_with_what_it_used_to_mean` | differs | Java tells the written number's old meaning ("60000 is PT1M", "-5 is PT-0.005S", "5 is PT0.005S", "0 is PT0S"); Rust always says "(it used to mean milliseconds: 600000 is PT10M)"; `1e3`: Java gives the hint, Rust reads it as other text, "...idle_timeout must be an ISO-8601 duration such as PT10M" |
| 9 | a_bare_pool_timeout_is_refused_without_an_old_meaning | `a_bare_pool_timeout_is_refused_without_an_old_meaning` | differs | Java "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused"; Rust adds "(it used to mean milliseconds: 30000 is PT30S)": Rust's pool wait was `connection_timeout` in milliseconds until 2026-12-16 |
| 10 | a_bare_max_lifetime_is_refused_without_an_old_meaning | `a_bare_max_lifetime_is_refused_without_an_old_meaning` | ported | Java's words: "...max_lifetime must be an ISO-8601 duration such as PT30M; a bare number is refused" |
| 11 | a_number_written_as_a_number_is_refused_too | `a_number_written_as_a_number_is_refused_too` | differs | 60000: Java "leakDetectionThreshold must be an ISO-8601 duration such as PT1M; a bare number is refused (it used to mean milliseconds: 60000 is PT1M)"; Rust "...leak_detection_threshold must be an ISO-8601 duration such as PT30S, or PT0S for off; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" |
| 12 | text_that_is_not_an_iso_duration_is_refused_without_the_bare_number_hint | `text_that_is_not_an_iso_duration_is_refused_without_the_bare_number_hint` | differs | Java ends "..., but was '<text>'"; Rust "...idle_timeout must be an ISO-8601 duration such as PT10M", no value shown (by design); neither gives the hint |
| 13 | a_fraction_of_a_millisecond_is_refused_not_rounded | `a_fraction_of_a_millisecond_is_refused_not_rounded` | differs | Java refuses `PT0.0005S` and `PT1.0000001S`; Rust keeps 500 us and 1.0000001 s |
| 14 | a_duration_too_long_for_milliseconds_is_refused | `a_duration_too_long_for_milliseconds_is_refused` | differs | Java refuses `PT10000000000000000S`; Rust keeps it, and a SQLite pool with it in all four settings lends and takes back connections (`a_pool_takes_a_duration_of_any_length_in_each_setting`) |
| 15 | a_blank_value_leaves_the_setting_unset | `a_blank_value_leaves_the_setting_unset` | differs | Java reads `""` and `"   "` as left out; Rust refuses, "...idle_timeout must be an ISO-8601 duration such as PT10M" (each key with its example) |
| 16 | the_range_rules_stay_as_they_were | `the_range_rules_stay_as_they_were` | differs | negative idle timeout: Java's words; leak detection `PT1S`: Java refuses (Hikari's 2 s), Rust takes it |
| 17 | the_pool_timeout_range_holds_for_configuration_too | `the_pool_timeout_range_holds_for_configuration_too` | differs | zero: Java's words; `PT0.249S`: Java refuses (HikariCP's floor), Rust takes it; `PT0.25S` both |
| 18 | the_max_lifetime_range_holds_for_configuration_too | `the_max_lifetime_range_holds_for_configuration_too` | differs | zero: "...write a long one, such as P30D" (Java: "a long duration such as"); `-PT30M`: Rust "cannot be negative", Java the zero message; `PT29.999S`: Java refuses, Rust takes it; `PT30S`, `P30D` both |
| 19 | hikaris_name_for_the_pool_timeout_is_refused_with_a_pointer_to_ekbatans | `hikaris_name_for_the_pool_timeout_is_refused_with_a_pointer_to_ekbatans` | differs | refused with a pointer in both; Java "connectionTimeout is HikariCP's name for this setting; write poolTimeout (pool-timeout) instead"; Rust "...connectionTimeout means nothing here; rename it to pool_timeout, the wait for a connection from the pool" |
| 20 | hikaris_name_is_refused_even_by_a_reader_that_drops_unknown_fields | - | n/a | a Jackson reader set to drop unknown fields; Rust's reader has no such mode and refuses every unknown key ("...someTimeout means nothing here; known keys: ...", probe run) |
| 21 | the_builder_still_takes_milliseconds | - | n/a | Java's builder takes `long` milliseconds; Rust's fields are `Duration`s |

#### DataSourceConfigCredentialsTest (9 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DataSourceConfigCredentialsTest.java

Rust: `ekbatan/tests/url_credentials_ported.rs`, module `data_source_config_credentials_test`. Run: `cargo test -p ekbatan --test url_credentials_ported`, 28 passed.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | username_and_password_may_both_be_left_out | `data_source_config_credentials_test::username_and_password_may_both_be_left_out` | ported | |
| 2 | a_blank_username_is_refused_not_taken_as_none | `data_source_config_credentials_test::a_blank_username_is_refused_not_taken_as_none` | ported | "username cannot be empty; leave it out when the driver supplies the user" |
| 3 | the_empty_string_stays_a_valid_password | `data_source_config_credentials_test::the_empty_string_stays_a_valid_password` | ported | |
| 4 | driver_settings_are_kept_exactly_as_written | `data_source_config_credentials_test::driver_settings_are_kept_exactly_as_written` | differs | in code kept as given (a list); from a config file, names as written and values as text, but in the names' sorted order, not the file's ("options, application_name, keepalives" read as "application_name, keepalives, options"), and a PostgreSQL boolean becomes "1"; Java keeps the order and "true" |
| 5 | a_nested_block_is_refused_with_a_hint | `data_source_config_credentials_test::a_nested_block_is_refused_with_a_hint` | differs | Java "... nested block ... ha.enableJMX"; Rust "...data_source_properties.ha must be a single value: no driver setting holds a map or a list (a dotted name split by mistake?)" |
| 6 | a_name_that_begins_another_stays_its_own_setting | - | n/a | guards Jackson's properties reader merging `a` into `a.b`; Rust reads a tree, where `a` and `a.b` are two keys (a dotted name arrives whole: `sharding_config_ported.rs`, `leaves_driver_setting_names_inside_data_source_properties_exactly_as_written`) |
| 7 | driver_settings_cannot_be_changed_after_build | - | n/a | Java's unmodifiable map; a Rust config is a plain value its owner may change, and a pool built from it keeps its own copy |
| 8 | the_login_cannot_hide_among_the_driver_settings | `data_source_config_credentials_test::the_login_cannot_hide_among_the_driver_settings` | ported | "'<name>' does not belong in data_source_properties, where it would silently win over username; set username instead" (password likewise); the value never shown |
| 9 | a_driver_setting_must_be_a_single_value | `data_source_config_credentials_test::a_driver_setting_must_be_a_single_value` | ported | |

#### DataSourceConfigUrlCredentialsTest (9 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/DataSourceConfigUrlCredentialsTest.java

Rust: `ekbatan/tests/url_credentials_ported.rs`, module `data_source_config_url_credentials_test`; Java's JDBC URLs in Rust's forms, with Java's login set (`configFor`). Rust's message ends ": a URL is logged and repeated where user names and secrets must never be. The URL is not repeated here." Java points to its builder ("Give it to password(...) instead"), Rust to its field ("Set password instead"), counted as the same advice. Run: 28 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | refuses_the_login_password_and_points_to_password | `data_source_config_url_credentials_test::refuses_the_login_password_and_points_to_password` | ported | "The URL carries the login password (its 'password' setting). Set password instead..."; no secret, no host |
| 2 | refuses_the_login_user_and_points_to_username | `data_source_config_url_credentials_test::refuses_the_login_user_and_points_to_username` | ported | three of Java's four URLs (the Secrets Manager driver's has no Rust form) |
| 3 | refuses_any_other_secret_and_points_to_data_source_properties | `data_source_config_url_credentials_test::refuses_any_other_secret_and_points_to_data_source_properties` | differs | Java points to data-source-properties; Rust "The URL carries a secret (its 'sslpassword' setting). Remove it..." (no Rust driver reads them). `azure.clientSecret` is not on Rust's list: refused as "data_source_properties 'azure.clientSecret' is not a setting read for PostgreSQL ...", value not shown. Java's two AWS wrapper URLs have no Rust form |
| 4 | refuses_any_other_user_name_and_points_to_data_source_properties | `data_source_config_url_credentials_test::refuses_any_other_user_name_and_points_to_data_source_properties` | differs | Java "carries a user name"; Rust refuses `idpUsername`, `dbUser`, `azure.username` as settings its drivers don't read ("data_source_properties 'dbUser' is not a setting read for MySQL and MariaDB ..."), "jane" never shown |
| 5 | refuses_a_user_and_password_before_an_at_sign | `data_source_config_url_credentials_test::refuses_a_user_and_password_before_an_at_sign` | ported | |
| 6 | refuses_a_password_the_driver_itself_does_not_report | `data_source_config_url_credentials_test::refuses_a_password_the_driver_itself_does_not_report` | ported | two hosts, refused by the URL's text |
| 7 | accepts_a_url_whose_password_the_driver_takes_from_a_file | `data_source_config_url_credentials_test::accepts_a_url_whose_password_the_driver_takes_from_a_file` | differs | Java takes `service=orders` (pgjdbc reads the service file); Rust refuses "data_source_properties 'service' is not a setting read for PostgreSQL ..." (tokio-postgres reads no service file) |
| 8 | checks_a_url_whose_driver_is_not_on_the_classpath | `data_source_config_url_credentials_test::checks_a_url_whose_driver_is_not_on_the_classpath` | differs | Java names "'ssl.key.password' setting" as a secret; Rust refuses it as a setting PostgreSQL's driver doesn't read; value not shown |
| 9 | accepts_a_url_without_a_user_name_or_a_secret | `data_source_config_url_credentials_test::accepts_a_url_without_a_user_name_or_a_secret` | differs | Rust's forms accepted, but the URL kept is not the one given (Java asserts it is): the query's settings move to `data_source_properties` and `mariadb://` is kept as `mysql://` (dialect MariaDB). Java's three Connector/J settings whose names hold "password" (`disconnectOnExpiredPasswords`, `passwordCharacterEncoding`) are refused as settings mysql_async doesn't read |

#### JdbcUrlCredentialsTest (24 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/JdbcUrlCredentialsTest.java

Rust: `ekbatan/tests/url_credentials_ported.rs`, module `jdbc_url_credentials_test`, through `DataSourceConfig::from_url` and `validate()` (Rust's check, `check_url`, is private). Java's cases over JDBC-only URL grammar, and over its ledger of every JDBC driver's settings, have no Rust counterpart. Run: 28 passed (the file).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_setting_that_holds_a_user_name_or_a_secret_is_refused_in_every_form | - | n/a | driven by Java's ledger of every JDBC driver's settings (`DriverSettingsLedger`); Rust's list is `secret_kind` in `data_source.rs`, and its drivers refuse a name they don't read |
| 2 | every_other_setting_of_every_driver_is_accepted_in_every_form | - | n/a | as 1 |
| 3 | no_name_holds_a_secret_for_one_driver_and_nothing_for_another | - | n/a | as 1 |
| 4 | the_check_refuses_exactly_what_the_ledger_marks | - | n/a | as 1 |
| 5 | a_user_name_or_secret_passed_on_by_a_prefix_is_refused | - | n/a | the AWS JDBC wrapper's prefixes (`monitoring-`, ...); no such driver in Rust |
| 6 | a_prefix_on_an_ordinary_setting_is_accepted | - | n/a | as 5 |
| 7 | a_user_and_password_before_an_at_sign_are_refused | `jdbc_url_credentials_test::a_user_and_password_before_an_at_sign_are_refused` | ported | Java's five URLs of Rust's forms; "The URL carries a user name and a password before an '@'. Set username and password instead..." (Java: "username(...) and password(...)"); no secret, no user |
| 8 | a_user_before_an_at_sign_is_refused | `jdbc_url_credentials_test::a_user_before_an_at_sign_is_refused` | ported | |
| 9 | a_password_without_a_user_before_an_at_sign_is_refused | `jdbc_url_credentials_test::a_password_without_a_user_before_an_at_sign_is_refused` | ported | |
| 10 | an_at_sign_outside_the_host_part_is_not_a_user | `jdbc_url_credentials_test::an_at_sign_outside_the_host_part_is_not_a_user` | ported | six URLs; Java's MySQL `address=(...)` form has none in Rust |
| 11 | a_url_without_a_user_name_or_a_secret_is_accepted | `jdbc_url_credentials_test::a_url_without_a_user_name_or_a_secret_is_accepted` | ported | the five of Java's 26 URLs with a Rust form; the rest are JDBC-only (wrappers, Cloud SQL, Testcontainers, p6spy, ...) |
| 12 | a_name_written_with_spaces_inside_is_refused | - | n/a | CData's `Server=...;SSH Password=...` form |
| 13 | a_secret_inside_another_settings_value_is_refused | - | n/a | CData's and DataDirect's forms |
| 14 | a_watched_word_outside_a_setting_is_not_a_setting | `jdbc_url_credentials_test::a_watched_word_outside_a_setting_is_not_a_setting` | ported | the seven of Java's 18 URLs with a Rust form |
| 15 | a_setting_with_no_value_carries_nothing_and_is_accepted | `jdbc_url_credentials_test::a_setting_with_no_value_carries_nothing_and_is_accepted` | differs | kept whole in a PostgreSQL URL (`DataSourceConfig::new`), `?password=` is taken as in Java; through `from_url`, as a config file makes it, the query's settings become properties, where `user` and `password` are refused whatever their value: "'password' does not belong in data_source_properties, where it would silently win over password; set password instead"; on MySQL, `?user` is refused either way ("url's 'user' setting is not a setting read for MySQL and MariaDB") |
| 16 | a_url_inside_the_url_is_read_the_same_way | - | n/a | JDBC wrapper URLs (sshj, rmi, lisasim, wrap-jdbc) |
| 17 | a_separator_inside_a_value_stays_in_the_value | - | n/a | MySQL's `address=(...)`, CData's and DataDirect's forms |
| 18 | a_first_cdata_setting_whose_value_holds_two_slashes_is_still_read | - | n/a | CData's form |
| 19 | in_mysqls_list_form_a_comma_does_separate_settings | - | n/a | MySQL Connector/J's `(host=...,user=...)` list form |
| 20 | a_huge_or_deeply_nested_url_is_read_quickly_and_never_breaks_the_check | `jdbc_url_credentials_test::a_huge_or_deeply_nested_url_is_read_quickly_and_never_breaks_the_check` | ported | in Rust's forms: 60,000 URLs nested in one (refused, for a setting `k` the driver doesn't read) and a password after 20,000 settings (refused, not shown), both well under 5 s |
| 21 | random_text_never_breaks_the_check_and_never_shows_a_value | `jdbc_url_credentials_test::random_text_never_breaks_the_check_and_never_shows_a_value` | ported | Java's alphabet, 50,000 texts (own generator, Java's seed number), read by `from_url` and by each dialect's `validate`: no panic, no message shows the value |
| 22 | every_refused_setting_is_named_once_with_where_it_goes | `jdbc_url_credentials_test::every_refused_setting_is_named_once_with_where_it_goes` | ported | "The URL carries the login user (its 'user' setting) - set username instead; the login password (its 'password' setting) - set password instead: ..." (Java: "The JDBC URL carries ... - give it to username(...); ..."); each named once though written twice |
| 23 | a_login_before_an_at_and_other_secrets_are_named_together | `jdbc_url_credentials_test::a_login_before_an_at_and_other_secrets_are_named_together` | differs | Java names three; Rust names the login before the '@' and `sslpassword`, not `idpUsername` (Java's AWS wrapper setting, not on Rust's list): "The URL carries a user name and a password before an '@' - set username and password instead; a secret (its 'sslpassword' setting) - remove it: ..." |
| 24 | only_names_are_read_never_values | `jdbc_url_credentials_test::only_names_are_read_never_values` | ported | the URL is taken; its two settings decoded into properties |

#### JdbcUrlCredentialsDriverTest (4 cases) - ekbatan-core/src/test/java/io/ekbatan/core/config/JdbcUrlCredentialsDriverTest.java

Every case asks a JDBC driver (Connector/J, MariaDB Connector/J, pgjdbc) how it parses a URL and compares the check's answer with it. Rust has no JDBC driver; its drivers are asked through `validate()` (`ekbatan/src/config/data_source.rs`, `every_other_name_goes_to_the_driver`, `mysql_async_is_asked_about_its_settings_together`, run in `cargo test -p ekbatan --lib config`, 76 passed).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_login_or_secret_mysql_reads_is_refused | - | n/a | Connector/J's own parsing |
| 2 | a_mysql_url_with_only_harmless_or_empty_settings_is_accepted | - | n/a | as 1 |
| 3 | mariadb_and_the_check_agree_on_every_query_setting | - | n/a | MariaDB Connector/J's parsing |
| 4 | pgjdbc_and_the_check_agree_on_every_query_setting | - | n/a | pgjdbc's parsing |

#### ConnectionProviderTest (4 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/ConnectionProviderTest.java

Java checks the values handed to HikariCP, whatever a `hikaricp.configurationFile` says. Rust's pool (bb8) reads no outside file; what matters, the wait and the age the pool applies, is run in these Rust tests.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_pool_left_without_a_pool_timeout_waits_ekbatans_30_seconds_whatever_hikaricp_is_told | `ekbatan/tests/data_source_config_ported.rs`, `a_pool_timeout_left_out_is_ekbatans_own_30_seconds` | covered | a SQLite pool of one, its connection held: the next statement failed after 30.0 s, "...after 30s (pool_timeout)" |
| 2 | a_configured_pool_timeout_reaches_the_pool | `wallet-example/tests/connections.rs`, `postgres_connections` | covered | pool_timeout 1 s: the starved statement waited at least 0.9 s and ended "...after 1s (pool_timeout)" (PostgreSQL) |
| 3 | a_pool_left_without_a_max_lifetime_keeps_30_minutes_whatever_hikaricp_is_told | `wallet-example/tests/max_lifetime.rs` | covered | a left-out lifetime keeps a connection a short one closes; the 30 minutes are `MAX_LIFETIME` in `persistence/connect.rs`, read, not waited |
| 4 | a_configured_max_lifetime_reaches_the_pool | `wallet-example/tests/max_lifetime.rs` | covered | a configured lifetime closes a connection past it |

#### DataSourcesTest (4 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/DataSourcesTest.java

Java's `DataSources.driverDataSource`, a JDBC `DataSource` over the configured driver with no pool, for Flyway and db-scheduler; tested with a recording JDBC driver and Mockito. Rust has no JDBC: its migrator and jobs connect with the app's own connection code.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_call_opens_a_new_connection_through_the_configured_driver | - | n/a | a JDBC `DataSource`'s contract; the login reaching the migrator's connections is run in `wallet-example/tests/driver_settings.rs` |
| 2 | the_driver_gets_the_extra_settings_and_no_user_when_none_is_configured | `wallet-example/tests/driver_settings.rs`, `driver_properties.rs` | covered | settings reach the app's and the migrator's sessions alike; with no username both log in as the operating system's user |
| 3 | every_driver_setting_reaches_the_driver_as_its_own_setting | `wallet-example/tests/driver_properties.rs` | covered | each setting seen by the database where it shows it, on the four databases; Java's dotted names are refused by Rust's drivers |
| 4 | a_null_configuration_is_refused | - | n/a | Java's null |


### jOOQ converters


Java's converters turn a jOOQ value in memory. In Rust the generated record does their work: an instant on a zone-less `TIMESTAMP` or `DATETIME` (schemagen's built-in `Kind::Instant`, "Java's `Instant` + `InstantConverter`" in `ekbatan-schemagen/src/lib.rs`) is the column's `NaiveDateTime` taken as UTC; a UUID is a `DbUuid`; a JSON column of any type is a `DbJson`, its text, read with `serde_json::from_str::<Value>` and written with `Value::to_string()`. The instant and UUID cases run through the generated `ItemsRecord` on the four databases (`schemagen-roundtrip/tests/converters_ported.rs`); the JSON cases run the generated read and write on their own, as Java's run the converter on its own (`ekbatan/tests/json_converters_ported.rs`). Java's `fromType()` / `toType()` cases are jOOQ's `Converter` API: n/a, the compiler checks a column's type. Runs: `cargo test -p schemagen-roundtrip --test converters_ported`, 4 passed (PostgreSQL, MySQL, MariaDB, SQLite); `cargo test -p ekbatan --test json_converters_ported`, 25 passed; `cargo test -p schemagen-roundtrip --test round_trip`, 6 passed.

#### InstantConverterTest (8 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/InstantConverterTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_local_date_time_to_instant_in_utc | `converters_ported.rs`, `from_converts_local_date_time_to_instant_in_utc` | ported | a row written by SQL with `2025-06-15 10:30:00` reads as 2025-06-15T10:30:00Z, four databases |
| 2 | from_returns_null_for_null | `converters_ported.rs`, `instant_from_returns_null_for_null` | ported | a NULL `due_at` reads as `None` |
| 3 | to_converts_instant_to_local_date_time_in_utc | `converters_ported.rs`, `to_converts_instant_to_local_date_time_in_utc` | ported | 2025-06-15T10:30:00Z is stored as `2025-06-15 10:30:00` |
| 4 | to_returns_null_for_null | `converters_ported.rs`, `instant_to_returns_null_for_null` | ported | `None` is stored as NULL |
| 5 | round_trip_preserves_value | `converters_ported.rs`, `instant_round_trip_preserves_value` | ported | |
| 6 | round_trip_preserves_value_with_seconds | `converters_ported.rs`, `round_trip_preserves_value_with_seconds` | ported | |
| 7 | fromType_returns_local_date_time | - | n/a | jOOQ's `Converter` API |
| 8 | toType_returns_instant | - | n/a | as 7 |

#### UuidStringConverterTest (7 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/mysql/UuidStringConverterTest.java

A `CHAR(36)` on MySQL, MariaDB and SQLite; PostgreSQL's own `uuid` too.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_string_to_uuid | `converters_ported.rs`, `from_converts_string_to_uuid` | ported | `550e8400-e29b-41d4-a716-446655440000` written by SQL |
| 2 | from_returns_null_for_null | `converters_ported.rs`, `uuid_from_returns_null_for_null` | ported | a NULL `parent_id` reads as `None` |
| 3 | to_converts_uuid_to_string | `converters_ported.rs`, `to_converts_uuid_to_string` | ported | stored as the hyphenated text |
| 4 | to_returns_null_for_null | `converters_ported.rs`, `uuid_to_returns_null_for_null` | ported | |
| 5 | round_trip_preserves_value | `converters_ported.rs`, `uuid_round_trip_preserves_value` | ported | `id` and `parent_id` |
| 6 | fromType_returns_string | - | n/a | jOOQ's `Converter` API |
| 7 | toType_returns_uuid | - | n/a | as 6 |

#### UuidBinaryConverterTest (8 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/mysql/UuidBinaryConverterTest.java

MySQL's `BINARY(16)`: run on MySQL and MariaDB, on a table of the test's own read and written as a `DbUuid`. Rust writes a UUID as text (docs/reference/multi-database.md: "`BINARY(16)` is not supported for writing").

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_bytes_to_uuid | `converters_ported.rs`, `from_converts_bytes_to_uuid` | ported | **bug fixed** (commit 43d3963): `DbUuid` refused 16 raw bytes, "database error: Error deserializing field 'uid'" (cause "failed to parse a UUID"), though the docs say it reads them; the sqlx-era reader did, the switch to Diesel (EKB-0040) lost it. The case failed before the fix on both databases |
| 2 | from_returns_null_for_null | `converters_ported.rs`, `binary_from_returns_null_for_null` | ported | |
| 3 | to_converts_uuid_to_16_bytes | `converters_ported.rs`, `to_converts_uuid_to_16_bytes` | differs | Java writes 16 bytes; Rust writes the 36-character text, refused: "Data too long for column 'uid' at row 1" |
| 4 | to_returns_null_for_null | `converters_ported.rs`, `binary_to_returns_null_for_null` | ported | |
| 5 | round_trip_preserves_value | `converters_ported.rs`, `binary_round_trip_preserves_value` | differs | the write is refused as in 3 |
| 6 | round_trip_preserves_well_known_uuid | `converters_ported.rs`, `round_trip_preserves_well_known_uuid` | differs | as 5, the nil UUID |
| 7 | fromType_returns_byte_array | - | n/a | jOOQ's `Converter` API |
| 8 | toType_returns_uuid | - | n/a | as 7 |

#### TextObjectNodeConverterTest (9 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/TextObjectNodeConverterTest.java

Rust: `ekbatan/tests/json_converters_ported.rs`, module `text_object_node_converter_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_text_to_object_node | `text_object_node_converter_test::from_converts_text_to_object_node` | ported | |
| 2 | from_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | a NULL JSON column (`details`) reads back as `None` on the four databases |
| 3 | to_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | `None` written as NULL, same run |
| 4 | from_reads_a_decimal_as_written | `text_object_node_converter_test::from_reads_a_decimal_as_written` | ported | 120.50 keeps its scale of 2; digits and scale compared as `BigDecimal.equals` does |
| 5 | a_copy_writes_the_text_back_unchanged | `text_object_node_converter_test::a_copy_writes_the_text_back_unchanged` | differs | numbers exact, keys sorted: Java `{"modelId":"w-1","modelName":"Wallet","amount":19.99,"newBalance":120.50,"big":12345678901234567.89,"large":12345678.91}` unchanged; Rust `{"amount":19.99,"big":12345678901234567.89,"large":12345678.91,"modelId":"w-1","modelName":"Wallet","newBalance":120.50}` (ekbatan's serde_json has no `preserve_order`) |
| 6 | to_converts_object_node_to_compact_text | `text_object_node_converter_test::to_converts_object_node_to_compact_text` | differs | Java `{"b":"two","a":120.50}`; Rust `{"a":120.50,"b":"two"}` |
| 7 | from_refuses_text_that_is_not_json | `text_object_node_converter_test::from_refuses_text_that_is_not_json` | differs | Java "Failed to convert JSON text to ObjectNode"; Rust (serde_json) "expected ident at line 1 column 2" |
| 8 | fromType_returns_string | - | n/a | jOOQ's `Converter` API |
| 9 | toType_returns_object_node | - | n/a | as 8 |

#### JSONObjectNodeConverterTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/JSONObjectNodeConverterTest.java

Rust: `ekbatan/tests/json_converters_ported.rs`, module `json_object_node_converter_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_json_to_object_node | `json_object_node_converter_test::from_converts_json_to_object_node` | ported | |
| 2 | from_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | a NULL JSON column reads back as `None` on the four databases |
| 3 | from_returns_null_for_null_data | - | n/a | jOOQ's `JSON` holding a null text; a Rust `DbJson` always holds text |
| 4 | to_converts_object_node_to_json | `json_object_node_converter_test::to_converts_object_node_to_json` | ported | |
| 5 | to_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | `None` written as NULL, same run |
| 6 | round_trip_preserves_value | `json_object_node_converter_test::round_trip_preserves_value` | ported | |
| 7 | from_reads_a_decimal_as_written | `json_object_node_converter_test::from_reads_a_decimal_as_written` | ported | digits and scale compared as `BigDecimal.equals` does |
| 8 | a_copy_writes_the_numbers_back_as_written | `json_object_node_converter_test::a_copy_writes_the_numbers_back_as_written` | differs | every digit kept, but the exponent's E comes back small: Java `{"amount":120.50,"rate":0.123456789012345678,"tiny":1E-7}`; Rust `{"amount":120.50,"rate":0.123456789012345678,"tiny":1e-7}` |
| 9 | fromType_returns_json | - | n/a | jOOQ's `Converter` API |
| 10 | toType_returns_object_node | - | n/a | as 9 |

#### JSONBObjectNodeConverterTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/JSONBObjectNodeConverterTest.java

Rust: `ekbatan/tests/json_converters_ported.rs`, module `jsonb_object_node_converter_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_jsonb_to_object_node | `jsonb_object_node_converter_test::from_converts_jsonb_to_object_node` | ported | |
| 2 | from_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | a NULL JSON column reads back as `None` on the four databases |
| 3 | from_returns_null_for_null_data | - | n/a | jOOQ's `JSONB` holding a null text; a Rust `DbJson` always holds text |
| 4 | to_converts_object_node_to_jsonb | `jsonb_object_node_converter_test::to_converts_object_node_to_jsonb` | ported | |
| 5 | to_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | `None` written as NULL, same run |
| 6 | round_trip_preserves_value | `jsonb_object_node_converter_test::round_trip_preserves_value` | ported | |
| 7 | from_reads_a_decimal_as_written | `jsonb_object_node_converter_test::from_reads_a_decimal_as_written` | ported | digits and scale compared as `BigDecimal.equals` does |
| 8 | a_copy_writes_the_numbers_back_as_written | `jsonb_object_node_converter_test::a_copy_writes_the_numbers_back_as_written` | differs | every digit kept, but the exponent's E comes back small: Java `{"amount":120.50,"rate":0.123456789012345678,"tiny":1E-7}`; Rust `{"amount":120.50,"rate":0.123456789012345678,"tiny":1e-7}` |
| 9 | fromType_returns_jsonb | - | n/a | jOOQ's `Converter` API |
| 10 | toType_returns_object_node | - | n/a | as 9 |

#### JSONArrayNodeConverterTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/JSONArrayNodeConverterTest.java

Rust: `ekbatan/tests/json_converters_ported.rs`, module `json_array_node_converter_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_json_to_array_node | `json_array_node_converter_test::from_converts_json_to_array_node` | ported | |
| 2 | from_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | a NULL JSON column reads back as `None` on the four databases |
| 3 | from_returns_null_for_null_data | - | n/a | jOOQ's `JSON` holding a null text; a Rust `DbJson` always holds text |
| 4 | to_converts_array_node_to_json | `json_array_node_converter_test::to_converts_array_node_to_json` | ported | |
| 5 | to_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | `None` written as NULL, same run |
| 6 | round_trip_preserves_value | `json_array_node_converter_test::round_trip_preserves_value` | ported | |
| 7 | from_reads_a_decimal_as_written | `json_array_node_converter_test::from_reads_a_decimal_as_written` | ported | digits and scale compared as `BigDecimal.equals` does |
| 8 | a_copy_writes_the_numbers_back_as_written | `json_array_node_converter_test::a_copy_writes_the_numbers_back_as_written` | differs | every digit kept, but the exponent's E comes back small: Java `[120.50,0.123456789012345678,1E-7]`; Rust `[120.50,0.123456789012345678,1e-7]` |
| 9 | fromType_returns_json | - | n/a | jOOQ's `Converter` API |
| 10 | toType_returns_array_node | - | n/a | as 9 |

#### JSONBArrayNodeConverterTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/jooq/converter/JSONBArrayNodeConverterTest.java

Rust: `ekbatan/tests/json_converters_ported.rs`, module `jsonb_array_node_converter_test`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | from_converts_jsonb_to_array_node | `jsonb_array_node_converter_test::from_converts_jsonb_to_array_node` | ported | |
| 2 | from_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | a NULL JSON column reads back as `None` on the four databases |
| 3 | from_returns_null_for_null_data | - | n/a | jOOQ's `JSONB` holding a null text; a Rust `DbJson` always holds text |
| 4 | to_converts_array_node_to_jsonb | `jsonb_array_node_converter_test::to_converts_array_node_to_jsonb` | ported | |
| 5 | to_returns_null_for_null | `schemagen-roundtrip/tests/round_trip.rs`, `on_*` | covered | `None` written as NULL, same run |
| 6 | round_trip_preserves_value | `jsonb_array_node_converter_test::round_trip_preserves_value` | ported | |
| 7 | from_reads_a_decimal_as_written | `jsonb_array_node_converter_test::from_reads_a_decimal_as_written` | ported | digits and scale compared as `BigDecimal.equals` does |
| 8 | a_copy_writes_the_numbers_back_as_written | `jsonb_array_node_converter_test::a_copy_writes_the_numbers_back_as_written` | differs | every digit kept, but the exponent's E comes back small: Java `[120.50,0.123456789012345678,1E-7]`; Rust `[120.50,0.123456789012345678,1e-7]` |
| 9 | fromType_returns_jsonb | - | n/a | jOOQ's `Converter` API |
| 10 | toType_returns_array_node | - | n/a | as 9 |


### Executor


Rust side: `ekbatan/src/action/` (the retry loop and the change persister are inside
`aio/executor.rs`), `ekbatan/src/persistence/`, `ekbatan/src/repository/registry.rs`,
`ekbatan/src/telemetry.rs`. New test files, all in `wallet-example/tests/`: `retry_ported.rs`,
`registries_ported.rs`, `change_persister_ported.rs`, `action_executor_ported.rs`,
`transaction_manager_ported.rs`, `action_executor_tracing_ported.rs`. "4 DBs" = PostgreSQL 17,
MySQL 8.4, MariaDB 11.8, SQLite (the `on_postgres` / `on_mysql` / `on_mariadb` / `on_sqlite` tests).

All 111 cases settled by runs: 89 ported, 18 n/a, 4 differs, 0 covered (where an older Rust test
checks the same thing on fewer databases, the note names it; the port runs each Java case on its
own on all four). No library code changed.

#### RetryTest (14 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/RetryTest.java

Java's `Retry` is a class of its own run on a lambda; Rust's retry loop is inside the executor, so
each case runs its lambda as an action's `perform` through `AsyncActionExecutor::execute_with`, with
`retry_configs(...)` as the whole policy (Java's map). Java's exception classes are app error types
in `Error::action(...)`, a retry is keyed with `RetryOn::error::<E>()`, and `source()` is the cause
chain.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | execute_returns_result_on_success | `wallet-example/tests/retry_ported.rs` `execute_returns_result_on_success` (4 DBs) | ported | |
| 2 | execute_throws_when_no_retry_configured | `retry_ported.rs` `execute_throws_when_no_retry_configured` (4 DBs) | ported | the app's error comes back as given, message "fail", 1 attempt |
| 3 | execute_retries_on_configured_exception | `retry_ported.rs` `execute_retries_on_configured_exception` (4 DBs) | ported | |
| 4 | execute_retries_when_configured_exception_is_wrapped_as_cause | `retry_ported.rs` `execute_retries_when_configured_exception_is_wrapped_as_cause` (4 DBs) | ported | the wrapper's `source()` is the configured type |
| 5 | execute_retries_when_configured_exception_is_nested_in_cause_chain | `retry_ported.rs` `execute_retries_when_configured_exception_is_nested_in_cause_chain` (4 DBs) | ported | |
| 6 | execute_throws_after_max_attempts_exhausted | `retry_ported.rs` `execute_throws_after_max_attempts_exhausted` (4 DBs) | ported | 2 attempts |
| 7 | execute_does_not_retry_unconfigured_exception_type | `retry_ported.rs` `execute_does_not_retry_unconfigured_exception_type` (4 DBs) | ported | |
| 8 | execute_does_not_retry_unrelated_wrapper_exception | `retry_ported.rs` `execute_does_not_retry_unrelated_wrapper_exception` (4 DBs) | ported | the wrapper comes back, message "unrelated" |
| 9 | execute_does_not_retry_configured_exception_when_only_suppressed | `retry_ported.rs` `execute_does_not_retry_configured_exception_when_only_suppressed` (4 DBs) | ported | Rust errors have no suppressed list: the nearest, an error held in a field but not given as `source()`, is not matched |
| 10 | execute_does_not_retry_configured_superclass_when_only_subclass_is_thrown | - | n/a | Rust types have no subclasses: `RetryOn::error::<E>()` matches the exact type `E` only (ACTIONS-LEDGER AK8), the rule case 7 runs |
| 11 | execute_does_not_loop_forever_on_cyclic_cause_chain | `retry_ported.rs` `execute_does_not_loop_forever_on_cyclic_cause_chain` (4 DBs) | ported | an error whose `source()` is itself: 1 attempt, returned (Rust stops the walk at 64 levels) |
| 12 | execute_with_zero_max_attempts_does_not_retry | `retry_ported.rs` `execute_with_zero_max_attempts_does_not_retry` (4 DBs) | ported | |
| 13 | execute_retries_exact_number_of_times | `retry_ported.rs` `execute_retries_exact_number_of_times` (4 DBs) | ported | 4 attempts |
| 14 | execute_restores_interrupt_flag_when_retry_delay_is_interrupted | `retry_ported.rs` `execute_restores_interrupt_flag_when_retry_delay_is_interrupted` (4 DBs) | ported | Rust has no thread interrupt flag; its way to stop a call is dropping it: dropped (a timeout) during a 1 s retry delay, the call ends and no retry runs afterwards (1 attempt, checked 1.5 s later) |

#### RetryConfigTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/RetryConfigTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | constructor_sets_fields | `retry_ported.rs` `constructor_sets_fields` | ported | |
| 2 | constructor_allows_zero_attempts | `retry_ported.rs` `constructor_allows_zero_attempts` | ported | |
| 3 | constructor_rejects_negative_attempts | - | n/a | `max_retries` is a `u32`: a negative count doesn't compile |
| 4 | constructor_rejects_null_delay | - | n/a | a null check: `Duration` is a value, never null |
| 5 | should_reject_a_negative_delay | - | n/a | `std::time::Duration` can't be negative |

#### ExecutionConfigurationTest (6 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ExecutionConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | default_config_has_stale_record_retry | `retry_ported.rs` `default_config_has_stale_record_retry` | ported | `RetryOn::stale_record()`, 1 retry after 100 ms |
| 2 | withRetry_adds_custom_exception_retry | `retry_ported.rs` `with_retry_adds_custom_exception_retry` | ported | |
| 3 | withRetry_overrides_existing_exception_config | `retry_ported.rs` `with_retry_overrides_existing_exception_config` | ported | |
| 4 | retryConfigs_replaces_all_configs | `retry_ported.rs` `retry_configs_replaces_all_configs` | ported | |
| 5 | noRetry_clears_all_configs | `retry_ported.rs` `no_retry_clears_all_configs` | ported | |
| 6 | retryConfigs_map_is_immutable | - | n/a | `retry_config_list()` gives a shared slice `&[(RetryOn, RetryConfig)]`: a change through it doesn't compile |

#### ActionRegistryTest (8 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionRegistryTest.java

No database. Rust's registry keeps its map private: "registered" is checked by looking the type up,
"the same instance" by `Arc::ptr_eq` (the action is moved in; the one given back holds the clock it
was built with).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | build_creates_empty_registry | `wallet-example/tests/registries_ported.rs` `action_registry_test::build_creates_empty_registry` | ported | no public map: empty means `get` refuses every type |
| 2 | withAction_registers_action_supplier | `registries_ported.rs` `action_registry_test::with_action_registers_action_supplier` | ported | |
| 3 | get_returns_new_action_instance | `registries_ported.rs` `action_registry_test::get_returns_new_action_instance` | ported | typed: `get::<CreateAction>()` gives an `Arc<CreateAction>` |
| 4 | get_returns_the_registered_singleton_on_every_call | `registries_ported.rs` `action_registry_test::get_returns_the_registered_singleton_on_every_call` | ported | |
| 5 | get_throws_for_unregistered_action | `registries_ported.rs` `action_registry_test::get_throws_for_unregistered_action` | ported | `Error::Invalid("No action registered for class CreateAction")` |
| 6 | withAction_rejects_null_class | - | n/a | a null check: the class is a type parameter |
| 7 | withAction_rejects_null_action | - | n/a | a null check: the action is passed by value |
| 8 | multiple_actions_registered | `registries_ported.rs` `action_registry_test::multiple_actions_registered` | ported | |

#### ActionRegistryBuilderTest (2 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionRegistryBuilderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | withActions_indexes_each_action_by_its_concrete_class | `registries_ported.rs` `action_registry_builder_test::with_actions_indexes_each_action_by_its_concrete_class` | ported | no `with_actions`: Java's takes a DI container's list of beans, and Rust has no DI; two actions of one signature registered with `with_action`, each found under its own type |
| 2 | withActions_returns_the_same_singleton_on_every_call | `registries_ported.rs` `action_registry_builder_test::with_actions_returns_the_same_singleton_on_every_call` | ported | through `with_action`, as case 1 |

#### RepositoryRegistryTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/repository/RepositoryRegistryTest.java

No database: the wallet example's repositories on a registry pointing at a host that doesn't resolve
(pools open no connection until used). Java's Mockito mocks are the real repositories. One
`with_repository` takes models and entities (Java's `withModelRepository` / `withEntityRepository`).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | build_creates_empty_registry | `registries_ported.rs` `repository_registry_test::build_creates_empty_registry` | ported | no public map: nothing found for Wallet or Notification |
| 2 | withModelRepository_registers_and_retrieves | `registries_ported.rs` `repository_registry_test::with_model_repository_registers_and_retrieves` | ported | Java's isSameAs: the registry keeps the `Arc` it was given (strong count 2), no copy |
| 3 | withEntityRepository_registers_and_retrieves | `registries_ported.rs` `repository_registry_test::with_entity_repository_registers_and_retrieves` | ported | Notification, an entity |
| 4 | repository_returns_null_for_unregistered_type | `registries_ported.rs` `repository_registry_test::repository_returns_null_for_unregistered_type` | ported | `None` |
| 5 | multiple_repositories_registered | `registries_ported.rs` `repository_registry_test::multiple_repositories_registered` | ported | |
| 6 | withModelRepository_rejects_null_class | - | n/a | a null check: the type comes from the repository's type |
| 7 | withModelRepository_rejects_null_repository | - | n/a | a null check: an `Arc` is never null |
| 8 | withEntityRepository_rejects_null_class | - | n/a | a null check, as 6 |
| 9 | withEntityRepository_rejects_null_repository | - | n/a | a null check, as 7 |
| 10 | repositories_map_is_immutable | - | n/a | no public map, and nothing changes the registry after `build()` (the builder is consumed) |

#### PersistableChangesTest (10 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/persister/PersistableChangesTest.java

No database. Rust's `PersistableChanges` is filled through the plan (its `add` / `update` are
crate-private; `ActionPlan::add` / `update` call them), so each case stages on an `ActionPlan` and
checks the `PersistableChanges<Notification>` it holds. Java's `Item` entity is `Notification`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | empty_changes_has_no_additions_or_updates | `wallet-example/tests/change_persister_ported.rs` `persistable_changes_test::empty_changes_has_no_additions_or_updates` | ported | on `PersistableChanges::default()` itself |
| 2 | add_registers_addition | `change_persister_ported.rs` `persistable_changes_test::add_registers_addition` | ported | Java's isSameAs: the staged value equals the one given |
| 3 | update_registers_update | `change_persister_ported.rs` `persistable_changes_test::update_registers_update` | ported | kept as given (the plan hands back version + 1) |
| 4 | add_multiple_items | `change_persister_ported.rs` `persistable_changes_test::add_multiple_items` | ported | |
| 5 | add_rejects_duplicate_id_already_added | `change_persister_ported.rs` `persistable_changes_test::add_rejects_duplicate_id_already_added` | ported | `Error::Unexpected` (Java's IllegalStateException), with "already registered for addition", the type's name and "composed before they are staged" |
| 6 | add_rejects_duplicate_id_already_updated | `change_persister_ported.rs` `persistable_changes_test::add_rejects_duplicate_id_already_updated` | ported | "already registered for update" |
| 7 | update_rejects_duplicate_id_already_added | `change_persister_ported.rs` `persistable_changes_test::update_rejects_duplicate_id_already_added` | ported | |
| 8 | update_rejects_duplicate_id_already_updated | `change_persister_ported.rs` `persistable_changes_test::update_rejects_duplicate_id_already_updated` | ported | |
| 9 | additions_map_is_unmodifiable | - | n/a | `additions()` gives a shared slice `&[E]`: a change through it doesn't compile |
| 10 | updates_map_is_unmodifiable | - | n/a | `updates()` likewise |

#### EventEntityDeliveredDefaultTest (2 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/persister/event/single_table_json/EventEntityDeliveredDefaultTest.java

Rust's `EventEntity` is a plain struct with no builder (no default to read), so the invariant is
checked on the rows the executor writes, read back from the database.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_newly_persisted_event_row_is_not_marked_delivered | `change_persister_ported.rs` `event_entity_delivered_default_test::a_newly_persisted_event_row_is_not_marked_delivered` (4 DBs) | ported | an event's row and the row of an action with no event, both `delivered = false` |
| 2 | the_flag_is_still_settable_for_the_fanout_that_owns_it | `change_persister_ported.rs` `event_entity_delivered_default_test::the_flag_is_still_settable_for_the_fanout_that_owns_it` (4 DBs) | ported | `EventEntityRepository::mark_delivered` (the fan-out's write): 1 row, read back `true` |

#### ChangePersisterTest (8 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/persister/ChangePersisterTest.java

Rust has no `ChangePersister` class: its work is the executor's, inside each shard's transaction.
Each case runs an action through the executor with the real wallet repository (Java's recording
repository) and an event persister that records its inputs, as Java's does, then writes the rows.
Java's `Item` model is `Wallet`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | persist_addition_calls_repository_addAll | `change_persister_ported.rs` `change_persister_test::persist_addition_calls_repository_add_all` (4 DBs) | ported | the row is in the table at version 1 (an update would have raised it) |
| 2 | persist_update_calls_repository_updateAll | `change_persister_ported.rs` `change_persister_test::persist_update_calls_repository_update_all` (4 DBs) | ported | the row at version 2, DELETED, and no row added (read as stored: the repository's reads pass over DELETED rows) |
| 3 | persist_extracts_model_events_from_additions | `change_persister_ported.rs` `change_persister_test::persist_extracts_model_events_from_additions` (4 DBs) | ported | one event, `WalletCreatedEvent` |
| 4 | persist_passes_action_name_to_event_persister | `change_persister_ported.rs` `change_persister_test::persist_passes_action_name_to_event_persister` (4 DBs) | ported | "CreateItemAction", and the namespace |
| 5 | persist_passes_start_and_completion_dates | `change_persister_ported.rs` `change_persister_test::persist_passes_start_and_completion_dates` (4 DBs) | ported | Java passes the start date in; the executor reads both off its clock, frozen at 11:59:59 and moved one second by the action: 11:59:59 and 12:00:00, Java's |
| 6 | persist_no_changes_still_calls_event_persister | `change_persister_ported.rs` `change_persister_test::persist_no_changes_still_calls_event_persister` (4 DBs) | ported | one call, no events, "NoOpAction" |
| 7 | persist_throws_when_no_repository_for_type | `change_persister_ported.rs` `change_persister_test::persist_throws_when_no_repository_for_type` (4 DBs) | ported | `Error::Unexpected` "No repository found for entity type: Wallet. ..."; refused before the event persister is called |
| 8 | persist_passes_params_to_event_persister | `change_persister_ported.rs` `change_persister_test::persist_passes_params_to_event_persister` (4 DBs) | ported | Java passes the params object (isSameAs); Rust's event persister gets the params' JSON text: `{"name":"params-of-this-call"}`, this call's |

#### ActionExecutorTest (12 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionExecutorTest.java

Java mocks the transaction manager and records what the repository and event persister get. Here on
real databases: real transactions, the real wallet repository (the stored rows are Java's recording
repository's lists), an event persister that records its inputs and then writes them. Java's `Item`
is `Wallet`, its name the wallet's currency (a CHAR(3) column: "CHF", and "REC" for Java's
"recovered").

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | execute_calls_action_perform_and_returns_result | `wallet-example/tests/action_executor_ported.rs` `action_executor_test::execute_calls_action_perform_and_returns_result` (4 DBs) | ported | |
| 2 | execute_persists_additions_via_repository | `action_executor_ported.rs` `action_executor_test::execute_persists_additions_via_repository` (4 DBs) | ported | the wallet read back from its table, version 1 |
| 3 | execute_persists_events_via_event_persister | `action_executor_ported.rs` `action_executor_test::execute_persists_events_via_event_persister` (4 DBs) | ported | one call, "CreateItemAction", one `WalletCreatedEvent` |
| 4 | execute_wraps_persistence_in_transaction | `action_executor_ported.rs` `action_executor_test::execute_wraps_persistence_in_transaction` (4 DBs) | ported | Java verifies `inTransactionChecked` ran once; here the event persister runs once and, inside it, the wallet the repository wrote is seen through the transaction (1) but not from another connection (0); committed afterwards. The rollback side: `actions.rs` "event log write fails: the wallet is rolled back with it" |
| 5 | execute_uses_virtual_clock_for_created_date | `action_executor_ported.rs` `action_executor_test::execute_uses_virtual_clock_for_created_date` (4 DBs) | ported | also read back from the table |
| 6 | execute_retries_on_stale_record_exception | `action_executor_ported.rs` `action_executor_test::execute_retries_on_stale_record_exception` (4 DBs) | ported | `perform` returns `Error::StaleRecord` once; default config: 2 attempts, recovered |
| 7 | execute_throws_after_retry_exhausted | `action_executor_ported.rs` `action_executor_test::execute_throws_after_retry_exhausted` (4 DBs) | ported | `Error::StaleRecord`, after 2 attempts |
| 8 | execute_with_custom_execution_configuration | `action_executor_ported.rs` `action_executor_test::execute_with_custom_execution_configuration` (4 DBs) | ported | 4 attempts |
| 9 | execute_with_no_retry_configuration | `action_executor_ported.rs` `action_executor_test::execute_with_no_retry_configuration` (4 DBs) | ported | 1 attempt |
| 10 | execute_rejects_null_action_class | - | n/a | a null check: the action is a type parameter |
| 11 | build_rejects_null_databaseRegistry | `action_executor_ported.rs` `action_executor_test::build_rejects_null_database_registry` | ported | no database: `Error::Invalid("databaseRegistry is required")` |
| 12 | execute_names_the_type_when_no_repository_is_registered | `action_executor_ported.rs` `action_executor_test::execute_names_the_type_when_no_repository_is_registered` (4 DBs) | ported | `Error::Unexpected`, naming Wallet and how to register it: Rust's `RepositoryRegistry::builder().with_repository(...)` where Java's names `withModelRepository` (Rust has one method for models and entities) |

#### ActionExecutorNamespaceValidationTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionExecutorNamespaceValidationTest.java

No database: built on a registry pointing at a host that doesn't resolve, as Java's. Java's
parameterized cases loop over the same values. Rust's unit test `namespace_is_dot_separated_identifiers`
(in `ekbatan/src/action/aio/executor.rs`) checks the rule itself; these check it through the builder.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_namespace_shaped_like_a_java_package_is_accepted | `action_executor_ported.rs` `action_executor_namespace_validation_test::a_namespace_shaped_like_a_java_package_is_accepted` | ported | Java's 6 values |
| 2 | a_hyphenated_namespace_is_rejected | `action_executor_ported.rs` `action_executor_namespace_validation_test::a_hyphenated_namespace_is_rejected` | ported | Java's 3 values; `Error::Invalid` naming the namespace and "my_service" |
| 3 | anything_else_that_is_not_an_identifier_is_rejected | `action_executor_ported.rs` `action_executor_namespace_validation_test::anything_else_that_is_not_an_identifier_is_rejected` | ported | Java's 7 values |
| 4 | a_blank_namespace_still_says_it_is_required | `action_executor_ported.rs` `action_executor_namespace_validation_test::a_blank_namespace_still_says_it_is_required` | ported | "namespace is required" |
| 5 | a_valid_prefix_does_not_smuggle_in_an_invalid_remainder | `action_executor_ported.rs` `action_executor_namespace_validation_test::a_valid_prefix_does_not_smuggle_in_an_invalid_remainder` | ported | |

#### TransactionManagerTest (16 cases) - ekbatan-core/src/test/java/io/ekbatan/core/persistence/TransactionManagerTest.java

Java mocks the pool and the JDBC connection and verifies `release` or `evict`. Here each case has a
transaction manager of its own over a pool of one connection, on a real database: given back = the
pool holds 1 open, 1 idle connection (on a server, the same session id as before); thrown away = 0
open. The failures are real: the database closes the connection (`pg_terminate_backend`,
`KILL CONNECTION_ID()`; SQLite, with no server, has its transaction rolled back under the framework,
as `logs.rs` does), and a COMMIT fails on a deferred constraint in a temporary table (PostgreSQL:
deferred unique key; SQLite: deferred foreign key; MySQL and MariaDB have none). Java's `Error` from
the block is a panic. All in `wallet-example/tests/transaction_manager_ported.rs`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | releases_connection_when_block_succeeds_and_commit_succeeds | `transaction_manager_ported.rs` `releases_connection_when_block_succeeds_and_commit_succeeds` (4 DBs) | ported | committed; given back, same session |
| 2 | releases_connection_when_block_throws_but_rollback_succeeds | `transaction_manager_ported.rs` `releases_connection_when_block_throws_but_rollback_succeeds` (4 DBs) | ported | the block's error comes back ("boom 1"); nothing committed; given back, same session |
| 3 | evicts_connection_when_rollback_itself_throws_sqlexception | `transaction_manager_ported.rs` `evicts_connection_when_rollback_itself_throws_sqlexception` (4 DBs) | ported | the block's error comes back, not the rollback's; nothing committed; thrown away |
| 4 | evicts_connection_when_autocommit_reset_throws_sqlexception | - | n/a | no auto-commit switch in Rust (it sends BEGIN/COMMIT/ROLLBACK): no reset to fail |
| 5 | evicts_connection_when_commit_fails_and_rollback_also_fails | `transaction_manager_ported.rs` `evicts_connection_when_commit_fails_and_rollback_also_fails` (4 DBs) | ported | PostgreSQL, MySQL, MariaDB: `Error::Database`, nothing committed, thrown away. SQLite can't have its rollback fail here: with the transaction ended under the framework, the COMMIT fails ("no transaction is active") and Diesel, seeing nothing left to roll back, sends no ROLLBACK; the SQLite run pins that the healthy connection is given back (1 open, 1 idle) |
| 6 | releases_connection_when_commit_fails_but_rollback_succeeds | `transaction_manager_ported.rs` `releases_connection_when_commit_fails_but_rollback_succeeds` (PostgreSQL, SQLite) | ported | `Error::Database`; nothing committed; given back, same session. Not on MySQL/MariaDB: no deferred constraint to fail a COMMIT on a live connection |
| 7 | does_not_restore_autocommit_when_rollback_fails | `transaction_manager_ported.rs` `does_not_restore_autocommit_when_rollback_fails` (4 DBs) | ported | no reset in Rust; what it protects: after the failed rollback nothing of the transaction is committed, the connection is thrown away, and the pool's next write (new connection) commits on its own |
| 8 | restores_autocommit_after_a_successful_rollback | `transaction_manager_ported.rs` `restores_autocommit_after_a_successful_rollback` (4 DBs) | ported | what the reset protects: given back with no transaction open, so the next write on it commits at once (seen from another connection); the rolled-back row is absent |
| 9 | does_not_restore_autocommit_between_a_failed_commit_and_its_rollback | `transaction_manager_ported.rs` `does_not_restore_autocommit_between_a_failed_commit_and_its_rollback` (PostgreSQL, SQLite) | ported | nothing of the failed COMMIT is committed, and the next write on the pool commits on its own. Not on MySQL/MariaDB, as #6 |
| 10 | rolls_back_when_the_block_throws_an_error | `transaction_manager_ported.rs` `rolls_back_when_the_block_throws_an_error` (4 DBs) | differs | Java: `rollback()` called, connection `release`d, never evicted, the `AssertionError` rethrown. Rust (run on all 4): a panicking block gets no rollback from the framework; the transaction is dropped while unwinding and the pool closes its connection (0 open, 0 idle: thrown away, not given back); the database discards the transaction (nothing committed); the panic comes out. The test pins this |
| 11 | restores_autocommit_when_the_block_throws_an_error | `transaction_manager_ported.rs` `restores_autocommit_when_the_block_throws_an_error` (4 DBs) | ported | what the reset protects: after the panic the pool's next write runs on a new connection and commits on its own; the panicked transaction's row is absent |
| 12 | evicts_when_the_block_throws_an_error_and_the_rollback_also_fails | `transaction_manager_ported.rs` `evicts_when_the_block_throws_an_error_and_the_rollback_also_fails` (4 DBs) | ported | the connection lost, then a panic: thrown away, nothing committed, the panic comes out (Rust never tries the rollback on a panic, see #10) |
| 13 | an_error_is_rethrown_unchanged_and_not_wrapped | `transaction_manager_ported.rs` `an_error_is_rethrown_unchanged_and_not_wrapped` (4 DBs) | ported | an `Err` comes back as returned (the app error inside, value 7), and a panic's own value (`panic_any(Payload(42))`) arrives unchanged |
| 14 | no_release_or_evict_when_acquire_itself_throws | `transaction_manager_ported.rs` `no_release_or_evict_when_acquire_itself_throws` (4 DBs) | ported | the pool's one connection held, `pool_timeout` 300 ms: `Error::Pool("timed out waiting for a connection from the pool after 300ms (pool_timeout)")` (Java's "pool exhausted"), the block never runs, the pool untouched (1 open, 0 idle, then 1 idle once the held one is back) |
| 15 | exposes_dsl_context_to_current_transaction_when_block_running | - | n/a | no ambient "current transaction" in Rust: the block is handed the transaction as its argument |
| 16 | current_transaction_db_context_is_empty_outside_block | - | n/a | as #15 |

#### ActionExecutorTracingTest (13 cases) - ekbatan-core/src/test/java/io/ekbatan/core/action/ActionExecutorTracingTest.java

Java mocks the transaction managers and installs an in-memory OpenTelemetry SDK. Here the actions run
on real databases with an in-memory SDK installed for the test process (one database's run records
at a time). Java's `Item` is `Wallet`; shard A is GLOBAL (0/0), shard B is MEXICO (1/0). Java's shard
B fails its transaction; here the event persister fails inside MEXICO's transaction, with
`Error::Unexpected("shard B unavailable")` (Java's `IllegalStateException`, not retried) or, for
Java's `Error`, a panic. `wallet-example/tests/telemetry.rs` already checks cases 1-6 on PostgreSQL,
MySQL and MariaDB inside one larger scenario; these run each case on its own, SQLite included. All
in `wallet-example/tests/action_executor_tracing_ported.rs`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | successful_action_creates_execute_span_with_attributes | `action_executor_tracing_ported.rs` `successful_action_creates_execute_span_with_attributes` (4 DBs) | ported | name "CreateItemAction", principal "test-user", outcome "success", status Unset |
| 2 | failed_action_records_error_on_execute_span | `action_executor_tracing_ported.rs` `failed_action_records_error_on_execute_span` (4 DBs) | ported | `Error::Invalid("always fails")` (Java's IllegalArgumentException): outcome "error", ERROR, an "exception" event |
| 3 | perform_span_is_child_of_execute_span | `action_executor_tracing_ported.rs` `perform_span_is_child_of_execute_span` (4 DBs) | ported | |
| 4 | persist_span_is_child_of_execute_span | `action_executor_tracing_ported.rs` `persist_span_is_child_of_execute_span` (4 DBs) | ported | |
| 5 | all_spans_share_same_trace_id | `action_executor_tracing_ported.rs` `all_spans_share_same_trace_id` (4 DBs) | ported | |
| 6 | retry_records_events_and_count_on_action_span | `action_executor_tracing_ported.rs` `retry_records_events_and_count_on_action_span` (4 DBs) | differs | Java: one `retry` event, `retry.count` 1, `retry.exception` "StaleRecordException", span `ekbatan.action.retry.count` 1. Rust: the same except `retry.exception` "StaleRecord" (Rust names the retry rule; already recorded as A6 in docs/ACTIONS-LEDGER.md). The test pins "StaleRecord" |
| 7 | no_retry_records_zero_count | `action_executor_tracing_ported.rs` `no_retry_records_zero_count` (4 DBs) | ported | |
| 8 | exhausted_retries_still_record_count_and_events | `action_executor_tracing_ported.rs` `exhausted_retries_still_record_count_and_events` (4 DBs) | ported | retry.count 2, two `retry` events, `Error::StaleRecord`, 3 attempts |
| 9 | no_otel_sdk_does_not_affect_execution | `action_executor_tracing_ported.rs` `no_otel_sdk_does_not_affect_execution` (4 DBs) | ported | as Java's, with the SDK installed: the result is the created wallet |
| 10 | partial_cross_shard_failure_is_recorded_on_persist_span | `action_executor_tracing_ported.rs` `partial_cross_shard_failure_is_recorded_on_persist_span` (4 DBs) | ported | `partial_commit_failure` true, `committed_shards` "[0/0]" (has A, not B), `failed_shard` "1/0", `cross_shard` true, persist ERROR |
| 11 | partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error | `action_executor_tracing_ported.rs` `partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error` (4 DBs) | differs | Java: the three partial-commit attributes, persist span ERROR, execute span ERROR, outcome "error". Rust (shard B panics): the three attributes are set (`partial_commit_failure` true, `committed_shards` "[0/0]", `failed_shard` "1/0"), but the persist and execute spans end with status Unset and the execute span has no `ekbatan.action.outcome`. The test pins this |
| 12 | an_error_from_perform_is_recorded_on_the_perform_span | `action_executor_tracing_ported.rs` `an_error_from_perform_is_recorded_on_the_perform_span` (4 DBs) | differs | Java: perform and execute spans ERROR. Rust (`perform` panics): both end with status Unset (a span dropped while unwinding is just ended). The test pins this |
| 13 | failure_before_any_shard_commits_is_not_flagged_as_partial | `action_executor_tracing_ported.rs` `failure_before_any_shard_commits_is_not_flagged_as_partial` (4 DBs) | ported | no `partial_commit_failure`, no `failed_shard`, persist ERROR |

#### Test commands run (final run, all green)

In the worktree, with `export CARGO_TARGET_DIR=<audit target>/wt-java-tests-target-exec CARGO_INCREMENTAL=0`:

| command | result |
| --- | --- |
| `cargo test -p wallet-example --test retry_ported -- --nocapture` | 11 passed, 0 failed (4 DB tests x 13 RetryTest cases, 7 plain) |
| `cargo test -p wallet-example --test registries_ported` | 13 passed, 0 failed (plain) |
| `cargo test -p wallet-example --test change_persister_ported -- --nocapture` | 12 passed, 0 failed (4 DB tests x 10 cases, 8 plain). One earlier run failed once on MySQL inside the shared helper's container start (`common/mod.rs:177`, "a port"), before any case ran; the rerun was green |
| `cargo test -p wallet-example --test action_executor_ported -- --nocapture` | 10 passed, 0 failed (4 DB tests x 10 cases, 6 plain) |
| `cargo test -p wallet-example --test transaction_manager_ported -- --nocapture` | 4 passed, 0 failed (13 cases on PostgreSQL and SQLite, 11 on MySQL and MariaDB) |
| `cargo test -p wallet-example --test action_executor_tracing_ported -- --nocapture` | 4 passed, 0 failed (4 DB tests x 13 cases) |
| `cargo fmt --all`, then `cargo clippy -p wallet-example --all-targets -- -D warnings` | clean before each commit |


### Repositories


Rust side: `ekbatan/src/repository/` (`aio.rs`: the ready-made methods; `mod.rs`: shard
resolution), run on wallet-example's `WalletRepository` and `NotificationRepository`. New test
files: `wallet-example/tests/repository_ported.rs`, `wallet-example/tests/sharded_repository_ported.rs`.
Each runs every case on PostgreSQL 17, MySQL 8.4, MariaDB 11.8 and SQLite (`on_postgres`,
`on_mysql`, `on_mariadb`, `on_sqlite`, each printing a case's name as it passes); "4 DBs" below
means the case passed on all four.

Mapping: Java's `Dummy` (a model with a plain id, in an unsharded `DummyRepository`) is the
wallet here (`Wallet`, a model, in `WalletRepository`), every wallet of the unsharded suite made
on the default shard 0/0, which is where an unsharded repository keeps its rows. Dummy's
`withdraw` is a test helper that lowers the balance (the wallet has only `deposit`); `delete`
sets the state to DELETED. Where a Java case reads with a random plain UUID, it runs on
`Notification` (an entity with a plain `Id`, in the unsharded `NotificationRepository`) too.
Java's `inTransaction(...)` is `in_transaction` on the default shard with the repository given
`Some(tx)`; the exception Java throws inside is the block's `Err`; `truncate("dummies")` is a
DELETE of every wallet on both shards. The sharded suite's `ShardedDummyRepository` is
`WalletRepository` (EmbeddedBits); SHARD_A is 0/0 (the default, `GLOBAL`), SHARD_B 1/0
(`MEXICO`), UNREGISTERED_SHARD 2/0. No table or migration was added to wallet-example: Dummy's
extra columns (`reward_points`, `aliases`, `due_at`, `alarm_time`) have no wallet column, so
those three cases cite schemagen-roundtrip / schemagen-completeness runs.

#### BaseRepositoryTest (51 cases) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/test/repository/BaseRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_add_correctly | `wallet-example/tests/repository_ported.rs` `should_add_correctly` (4 DBs) | ported | |
| 2 | should_add_correctly_in_transaction | `repository_ported.rs` `should_add_correctly_in_transaction` (4 DBs) | ported | |
| 3 | should_rollback_add_in_transaction_upon_exception | `repository_ported.rs` `should_rollback_add_in_transaction_upon_exception` (4 DBs) | ported | |
| 4 | should_addNoResult | `repository_ported.rs` `should_add_no_result` (4 DBs) | ported | |
| 5 | should_addNoResult_inTransaction | `repository_ported.rs` `should_add_no_result_in_transaction` (4 DBs) | ported | |
| 6 | should_addAll | `repository_ported.rs` `should_add_all` (4 DBs) | ported | |
| 7 | should_addAll_inTransaction | `repository_ported.rs` `should_add_all_in_transaction` (4 DBs) | ported | |
| 8 | should_rollback_addAll_inTransaction_when_exception | `repository_ported.rs` `should_rollback_add_all_in_transaction_when_exception` (4 DBs) | ported | |
| 9 | should_addAllNoResult | `repository_ported.rs` `should_add_all_no_result` (4 DBs) | ported | |
| 10 | should_addAllNoResult_inTransaction | `repository_ported.rs` `should_add_all_no_result_in_transaction` (4 DBs) | ported | |
| 11 | should_rollback_addAllNoResult_inTransaction_when_exception | `repository_ported.rs` `should_rollback_add_all_no_result_in_transaction_when_exception` (4 DBs) | ported | |
| 12 | should_update | `repository_ported.rs` `should_update` (4 DBs) | ported | |
| 13 | should_update_inTransaction | `repository_ported.rs` `should_update_in_transaction` (4 DBs) | ported | |
| 14 | should_not_update_inTransaction_when_exception | `repository_ported.rs` `should_not_update_in_transaction_when_exception` (4 DBs) | ported | |
| 15 | should_updateNoResult | `repository_ported.rs` `should_update_no_result` (4 DBs) | ported | |
| 16 | should_updateNoResult_inTransaction | `repository_ported.rs` `should_update_no_result_in_transaction` (4 DBs) | ported | 100.50 - 20.25 = 80.25 exactly |
| 17 | should_rollback_updateNoResult_inTransaction_when_exception | `repository_ported.rs` `should_rollback_update_no_result_in_transaction_when_exception` (4 DBs) | ported | |
| 18 | should_throw_StaleRecordException_when_updating_stale_version | `repository_ported.rs` `should_throw_stale_record_exception_when_updating_stale_version` (4 DBs) | differs | The message only; the rest matches (a stale refusal, the row at version 2 with the first writer's balance). Java: `Model Dummy[id=<id>, version=1] was concurrently modified or not found` (asserts it contains "was concurrently modified or not found"). Rust: `Error::StaleRecord { table: "wallets", version: 1, .. }`, `wallets <id> is no longer at version 1` (pinned). Wording already judged fine: EVENTS-PARITY-LEDGER P9 (EKB-0214) |
| 19 | should_throw_StaleRecordException_when_updating_stale_version_with_update_method | `repository_ported.rs` `should_throw_stale_record_exception_when_updating_stale_version_with_update_method` (4 DBs) | differs | As #18, through `update`: Java `... was concurrently modified or not found`; Rust `wallets <id> is no longer at version 1` |
| 20 | should_updateAll | `repository_ported.rs` `should_update_all` (4 DBs) | ported | |
| 21 | should_updateAll_inTransaction | `repository_ported.rs` `should_update_all_in_transaction` (4 DBs) | ported | |
| 22 | should_throw_optimistic_lock_exception_when_updateAll_with_stale_versions | `repository_ported.rs` `should_throw_optimistic_lock_exception_when_update_all_with_stale_versions` (4 DBs) | differs | The message only. Java: `Expected to update 2 records but only updated 1`. Rust: `Error::StaleRecords { table: "wallets", expected: 2, updated: 1 }`, `expected to update 2 rows of wallets but updated 1` (pinned). Same effect as Java: the one statement runs in no transaction, so dummy2's row stays changed (balance 9, version 2) beside the refused dummy1 |
| 23 | should_preserve_exact_timestamps_when_updateAll_batches_multiple_rows | `repository_ported.rs` `should_preserve_exact_timestamps_when_update_all_batches_multiple_rows` (4 DBs) | ported | on the wallet's `created_date` (TIMESTAMP / DATETIME(6)) |
| 24 | should_updateAll_and_update_store_identical_timestamps | `repository_ported.rs` `should_update_all_and_update_store_identical_timestamps` (4 DBs) | ported | |
| 25 | should_updateAll_when_a_nullable_column_is_null_in_every_row | `schemagen-roundtrip/tests/round_trip.rs` `postgres_moments_and_plain_json` | covered | PostgreSQL only, the database Java's case guards (an untyped NULL fails there with 42804): a bulk update (`update_all_returning`) whose every row has the TIMESTAMPTZ `deadline` and JSON `doc_value` NULL, read back. The wallet has no nullable column; no run on MySQL, MariaDB or SQLite puts NULL in every row of a bulk update (there a NULL needs no type). Run: 1 passed |
| 26 | should_keep_fractions_of_a_second_when_updateAll_has_null_times_in_some_rows | `schemagen-completeness/tests/postgres.rs` `every_type_name_and_shape_round_trips`, `tests/mysql_like.rs` `on_mysql` / `on_mariadb`; `schemagen-roundtrip/tests/round_trip.rs` `on_postgres` / `on_mysql` / `on_mariadb` / `on_sqlite` | covered | Bulk updates of TIME(6) 23:59:59.999999 and TIMESTAMP/DATETIME(6) .123456 (completeness: PG, MySQL, MariaDB) and a TIMESTAMP with 30 us (roundtrip: all four) beside a row where they are NULL, read back exact (the MySQL fix of EKB-0183). There the NULL row is the last of two; Java also puts it first and in the middle, which no Rust run does. Runs: completeness 3 passed, roundtrip 4 passed |
| 27 | should_preserve_converted_values_when_updateAll_batches_multiple_rows | `schemagen-roundtrip/tests/round_trip.rs` `on_postgres` / `on_mysql` / `on_mariadb` / `on_sqlite` | covered | A bulk update changing converter-backed columns (`Details` as JSON, `Note`, `Sku`, `Money`, `Deadline`), read back equal, on all four. Java's `aliases` (JSON list under a converter) and `rewardPoints` have no wallet column. Run: 4 passed |
| 28 | should_rollback_updateAll_inTransaction_when_exception | `repository_ported.rs` `should_rollback_update_all_in_transaction_when_exception` (4 DBs) | ported | |
| 29 | should_updateAllNoResult | `repository_ported.rs` `should_update_all_no_result` (4 DBs) | ported | |
| 30 | should_updateAllNoResult_inTransaction | `repository_ported.rs` `should_update_all_no_result_in_transaction` (4 DBs) | ported | 94.50, 104.50, 114.50 exactly |
| 31 | should_rollback_updateAllNoResult_inTransaction_when_exception | `repository_ported.rs` `should_rollback_update_all_no_result_in_transaction_when_exception` (4 DBs) | ported | |
| 32 | should_throw_StaleRecordException_when_updatingAll_with_stale_versions | `repository_ported.rs` `should_throw_stale_record_exception_when_updating_all_with_stale_versions` (4 DBs) | ported | Java checks the type only; Rust's `StaleRecords { expected: 3, updated: 2 }` checked too |
| 33 | should_findById | `repository_ported.rs` `should_find_by_id` (4 DBs) | ported | |
| 34 | should_return_empty_when_findById_with_non_existent_id | `repository_ported.rs` `should_return_empty_when_find_by_id_with_non_existent_id` (4 DBs) | ported | a random version-4 id on wallets (names no shard: the default one), and a random plain `Id` on notifications |
| 35 | should_return_empty_when_findById_when_marked_as_deleted | `repository_ported.rs` `should_return_empty_when_find_by_id_when_marked_as_deleted` (4 DBs) | ported | |
| 36 | should_getById | `repository_ported.rs` `should_get_by_id` (4 DBs) | ported | |
| 37 | should_throw_EntityNotFoundException_when_getById_with_non_existent_id | `repository_ported.rs` `should_throw_entity_not_found_exception_when_get_by_id_with_non_existent_id` (4 DBs) | differs | The message only. Java: `No entity found with id: Dummy[id=<id>]`. Rust: `Error::NotFound { table: "wallets", id }`, `no row <id> in wallets`; on notifications `no row <id> in notifications` (both pinned) |
| 38 | should_throw_EntityNotFoundException_when_getById_when_marked_as_deleted | `repository_ported.rs` `should_throw_entity_not_found_exception_when_get_by_id_when_marked_as_deleted` (4 DBs) | ported | Java's body reads with `findById` (empty), despite its name; ported as written, plus `get_by_id` giving `NotFound` as the name says |
| 39 | should_findAllByIds | `repository_ported.rs` `should_find_all_by_ids` (4 DBs) | ported | |
| 40 | findAllByIds_should_return_non_DELETED_items | `repository_ported.rs` `find_all_by_ids_should_return_non_deleted_items` (4 DBs) | ported | |
| 41 | should_return_empty_list_when_findAllByIds_with_empty_input | `repository_ported.rs` `should_return_empty_list_when_find_all_by_ids_with_empty_input` (4 DBs) | ported | |
| 42 | should_findAll | `repository_ported.rs` `should_find_all` (4 DBs) | ported | |
| 43 | should_findAll_excludes_deleted | `repository_ported.rs` `should_find_all_excludes_deleted` (4 DBs) | ported | |
| 44 | should_existsById | `repository_ported.rs` `should_exists_by_id` (4 DBs) | ported | the random id on notifications too |
| 45 | should_existsById_excludes_deleted | `repository_ported.rs` `should_exists_by_id_excludes_deleted` (4 DBs) | ported | |
| 46 | should_count_excludes_deleted | `repository_ported.rs` `should_count_excludes_deleted` (4 DBs) | ported | |
| 47 | should_countWhere_excludes_deleted | `repository_ported.rs` `should_count_where_excludes_deleted` (4 DBs) | ported | Java's `DSL.field("CURRENCY").eq("EUR")` is the typed `wallets::currency.eq("EUR")` |
| 48 | should_findOneWhere_excludes_deleted | `repository_ported.rs` `should_find_one_where_excludes_deleted` (4 DBs) | ported | |
| 49 | should_findAllWhere_condition_excludes_deleted | `repository_ported.rs` `should_find_all_where_condition_excludes_deleted` (4 DBs) | ported | |
| 50 | should_existsWhere_returns_true_when_exists | `repository_ported.rs` `should_exists_where_returns_true_when_exists` (4 DBs) | ported | |
| 51 | should_existsWhere_returns_false_when_deleted | `repository_ported.rs` `should_exists_where_returns_false_when_deleted` (4 DBs) | ported | |

#### PgRepositoryTest (1 case) - ekbatan-integration-tests/core-repo/pg/repository/src/test/java/io/ekbatan/core/test/repository/PgRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_preserve_exact_timestamps_when_the_session_is_not_utc | `repository_ported.rs` `should_preserve_exact_timestamps_when_the_session_is_not_utc` (PostgreSQL) | ported | PostgreSQL only, as Java. `SET LOCAL TIME ZONE 'America/New_York'` in the transaction, then the two-row `update_all`; also checks the session really was on that zone and the column's text is `2026-01-01 10:00:00`. Java sets rewardPoints and aliases so nothing else fails first; the wallet has neither |
| - | (the class) | `repository_ported.rs` `on_postgres` | ported | Runs the 51 base cases on postgres:latest (TZ=UTC, pool 10, Flyway); Rust runs them on PostgreSQL 17 from `common::start`. No override, nothing disabled |

#### MysqlRepositoryTest (0 cases) - ekbatan-integration-tests/core-repo/mysql/repository/src/test/java/io/ekbatan/core/test/repository/MysqlRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| - | (the class) | `repository_ported.rs` `on_mysql` | ported | Only setup: mysql:9.4.0 (TZ=UTC, pool 10, Flyway) for the 51 base cases; Rust runs them on MySQL 8.4 (`common::MYSQL_TAG`). No override, nothing disabled |

#### MariadbRepositoryTest (0 cases) - ekbatan-integration-tests/core-repo/mariadb/repository/src/test/java/io/ekbatan/core/test/repository/MariadbRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| - | (the class) | `repository_ported.rs` `on_mariadb` | ported | Only setup: mariadb:latest (TZ=UTC, pool 10, Flyway) for the 51 base cases; Rust runs them on MariaDB 11.8. No override, nothing disabled |

#### BaseShardedRepositoryTest (35 cases) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/test/repository/BaseShardedRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_add_to_correct_shard_and_find_on_that_shard | `wallet-example/tests/sharded_repository_ported.rs` `should_add_to_correct_shard_and_find_on_that_shard` (4 DBs) | ported | in a transaction on shard A |
| 2 | should_isolate_data_between_shards | `sharded_repository_ported.rs` `should_isolate_data_between_shards` (4 DBs) | ported | Java's `createRepository(singleShardRegistry(shard))` is a wallet repository over a registry holding that one shard's database (its default then) |
| 3 | should_update_on_correct_shard | `sharded_repository_ported.rs` `should_update_on_correct_shard` (4 DBs) | ported | 10 + 50 = 60 |
| 4 | should_rollback_on_correct_shard | `sharded_repository_ported.rs` `should_rollback_on_correct_shard` (4 DBs) | ported |  |
| 5 | should_add_without_transaction_routes_to_correct_shard | `sharded_repository_ported.rs` `should_add_without_transaction_routes_to_correct_shard` (4 DBs) | ported |  |
| 6 | should_findById_inside_transaction_on_correct_shard | `sharded_repository_ported.rs` `should_find_by_id_inside_transaction_on_correct_shard` (4 DBs) | ported | the read doesn't join the transaction in either port (Java's `db(id)` is the shard's primary); it sees the wallet committed before |
| 7 | should_addAll_in_transaction_on_correct_shard | `sharded_repository_ported.rs` `should_add_all_in_transaction_on_correct_shard` (4 DBs) | ported | `add_all_no_result`, as Java |
| 8 | should_updateAll_in_transaction_on_correct_shard | `sharded_repository_ported.rs` `should_update_all_in_transaction_on_correct_shard` (4 DBs) | ported | `update_all_no_result`, as Java: 15 and 17 |
| 9 | should_rollback_addAll_on_correct_shard | `sharded_repository_ported.rs` `should_rollback_add_all_on_correct_shard` (4 DBs) | ported |  |
| 10 | transaction_on_shard_A_does_not_affect_shard_B | `sharded_repository_ported.rs` `transaction_on_shard_a_does_not_affect_shard_b` (4 DBs) | ported |  |
| 11 | should_findAll_across_shards | `sharded_repository_ported.rs` `should_find_all_across_shards` (4 DBs) | ported |  |
| 12 | should_count_across_shards | `sharded_repository_ported.rs` `should_count_across_shards` (4 DBs) | ported |  |
| 13 | should_countWhere_across_shards | `sharded_repository_ported.rs` `should_count_where_across_shards` (4 DBs) | ported | at least 2, as Java (earlier cases' rows stay, as in Java's class) |
| 14 | should_findAllWhere_across_shards | `sharded_repository_ported.rs` `should_find_all_where_across_shards` (4 DBs) | ported |  |
| 15 | should_findOneWhere_across_shards | `sharded_repository_ported.rs` `should_find_one_where_across_shards` (4 DBs) | ported |  |
| 16 | should_existsWhere_across_shards | `sharded_repository_ported.rs` `should_exists_where_across_shards` (4 DBs) | ported |  |
| 17 | should_existsById_on_correct_shard | `sharded_repository_ported.rs` `should_exists_by_id_on_correct_shard` (4 DBs) | ported | the random version-4 id names no shard, so the default one is asked |
| 18 | should_findAllByIds_across_shards | `sharded_repository_ported.rs` `should_find_all_by_ids_across_shards` (4 DBs) | ported |  |
| 19 | should_findAllByIds_with_nonexistent_ids | `sharded_repository_ported.rs` `should_find_all_by_ids_with_nonexistent_ids` (4 DBs) | ported |  |
| 20 | should_reject_addAll_across_shards | `sharded_repository_ported.rs` `should_reject_add_all_across_shards` (4 DBs) | ported | Java checks the type only; Rust's `Error::CrossShard { first: 0/0, second: 1/0 }` checked too |
| 21 | should_reject_addAllNoResult_across_shards | `sharded_repository_ported.rs` `should_reject_add_all_no_result_across_shards` (4 DBs) | ported | as #20 |
| 22 | should_reject_updateAll_across_shards | `sharded_repository_ported.rs` `should_reject_update_all_across_shards` (4 DBs) | ported | as #20 |
| 23 | should_reject_updateAllNoResult_across_shards | `sharded_repository_ported.rs` `should_reject_update_all_no_result_across_shards` (4 DBs) | ported | as #20 |
| 24 | should_reject_cross_shard_batch_without_persisting_anything | `sharded_repository_ported.rs` `should_reject_cross_shard_batch_without_persisting_anything` (4 DBs) | ported | `countDummies(shard)` is a count of every row on the shard's primary, DELETED ones too |
| 25 | should_add_unregistered_shard_to_default_shard | `sharded_repository_ported.rs` `should_add_unregistered_shard_to_default_shard` (4 DBs) | ported | shard 2/0 has no database: the wallet goes to 0/0 (Rust logs a warning, the default `UseDefaultShard` policy) |
| 26 | should_add_unregistered_shard_in_transaction_to_default_shard | `sharded_repository_ported.rs` `should_add_unregistered_shard_in_transaction_to_default_shard` (4 DBs) | ported | in a transaction on shard A, which is the wallet's shard once resolved |
| 27 | should_update_unregistered_shard_on_default_shard | `sharded_repository_ported.rs` `should_update_unregistered_shard_on_default_shard` (4 DBs) | ported | 10 + 25 = 35 |
| 28 | should_findById_unregistered_shard_from_default_shard | `sharded_repository_ported.rs` `should_find_by_id_unregistered_shard_from_default_shard` (4 DBs) | ported |  |
| 29 | should_existsById_unregistered_shard_on_default_shard | `sharded_repository_ported.rs` `should_exists_by_id_unregistered_shard_on_default_shard` (4 DBs) | ported |  |
| 30 | should_findAllByIds_with_unregistered_shard | `sharded_repository_ported.rs` `should_find_all_by_ids_with_unregistered_shard` (4 DBs) | ported |  |
| 31 | should_findAll_includes_unregistered_shard_data | `sharded_repository_ported.rs` `should_find_all_includes_unregistered_shard_data` (4 DBs) | ported | Java's body reads with findAllWhere, despite its name; ported as written, plus `find_all` as the name says |
| 32 | should_count_includes_unregistered_shard_data | `sharded_repository_ported.rs` `should_count_includes_unregistered_shard_data` (4 DBs) | ported |  |
| 33 | should_addAll_unregistered_shard_to_default_shard | `sharded_repository_ported.rs` `should_add_all_unregistered_shard_to_default_shard` (4 DBs) | ported |  |
| 34 | should_reject_batch_mixing_registered_and_unregistered_shards | `sharded_repository_ported.rs` `should_reject_batch_mixing_registered_and_unregistered_shards` (4 DBs) | ported | Java checks the type only; Rust's refusal names 1/0, then 0/0 (the unregistered shard resolved to the default) |
| 35 | should_allow_batch_mixing_default_and_unregistered_shards | `sharded_repository_ported.rs` `should_allow_batch_mixing_default_and_unregistered_shards` (4 DBs) | ported | both resolve to 0/0, so no refusal |

#### PgShardedRepositoryTest (0 cases) - ekbatan-integration-tests/core-repo/pg/repository/src/test/java/io/ekbatan/core/test/repository/PgShardedRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| - | (the class) | `sharded_repository_ported.rs` `on_postgres` | ported | Only setup: two postgres:latest containers (shard_a_db the default, shard_b_db; TZ=UTC, pool 10, Flyway on both) for the 35 base cases. Rust: one PostgreSQL 17 server with two databases (`postgres` for 0/0, `shard_1_0` for 1/0). Rust: `common::start` gives shard 0/0 (`GLOBAL`, the default) and 1/0 (`MEXICO`), migrated by `cluster.registry()`; `ShardedDummyRepository` is `WalletRepository` (EmbeddedBits). No override beyond `createRepository`, nothing disabled |

#### MysqlShardedRepositoryTest (0 cases) - ekbatan-integration-tests/core-repo/mysql/repository/src/test/java/io/ekbatan/core/test/repository/MysqlShardedRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| - | (the class) | `sharded_repository_ported.rs` `on_mysql` | ported | Only setup: two mysql:9.4.0 containers (TZ=UTC, pool 10, Flyway on both). Rust: two MySQL 8.4 servers. Rust: `common::start` gives shard 0/0 (`GLOBAL`, the default) and 1/0 (`MEXICO`), migrated by `cluster.registry()`; `ShardedDummyRepository` is `WalletRepository` (EmbeddedBits). No override beyond `createRepository`, nothing disabled |

#### MariadbShardedRepositoryTest (0 cases) - ekbatan-integration-tests/core-repo/mariadb/repository/src/test/java/io/ekbatan/core/test/repository/MariadbShardedRepositoryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| - | (the class) | `sharded_repository_ported.rs` `on_mariadb` | ported | Only setup: two mariadb:latest containers (TZ=UTC, pool 10, Flyway on both). Rust: two MariaDB 11.8 servers. Rust: `common::start` gives shard 0/0 (`GLOBAL`, the default) and 1/0 (`MEXICO`), migrated by `cluster.registry()`; `ShardedDummyRepository` is `WalletRepository` (EmbeddedBits). No override beyond `createRepository`, nothing disabled |

SQLite has no Java class; both files run every case on it too (`on_sqlite`: two database files, 0/0 and 1/0).

#### Counts

86 base cases (51 + 35) and 1 own case (PgRepositoryTest): 80 ported, 3 covered (BaseRepositoryTest #25-#27, by schemagen runs), 4 differs (#18, #19, #22, #37: the message wording only), 0 n/a. The 6 per-database classes have no cases of their own besides PgRepositoryTest's one; each has a class row above.

Gaps found, not fixed (no library change was needed for any case):
- No Rust run puts NULL in a column of every row of a bulk update on MySQL, MariaDB or SQLite (the wallet has no nullable column; the schemagen runs put NULL in some rows only). On PostgreSQL, where an untyped NULL fails, `postgres_moments_and_plain_json` does.
- The fractions case: the schemagen runs put the NULL row last; Java's case also puts it first and in the middle. No Rust run does.

#### Commands run (all with CARGO_TARGET_DIR=<audit target>/wt-java-tests-target-repo CARGO_INCREMENTAL=0, in the worktree)

- `cargo test -p wallet-example --test repository_ported -- --nocapture`: 4 passed, 0 failed (on_postgres, on_mysql, on_mariadb, on_sqlite); printed cases: PostgreSQL 49, MySQL 48, MariaDB 48, SQLite 48. Run twice (before and after `cargo fmt`), same result.
- `cargo test -p wallet-example --test sharded_repository_ported -- --nocapture`: 4 passed, 0 failed; printed cases: 35 on each of the four. Run three times (first version, after `cargo fmt`, after adding `find_all` to #31), same result.
- `cargo test -p schemagen-roundtrip --test round_trip -- on_ postgres_moments_and_plain_json --test-threads=2`: 5 passed, 0 failed, 1 filtered out (on_postgres, on_mysql, on_mariadb, on_sqlite, postgres_moments_and_plain_json).
- `cargo test -p schemagen-completeness --test postgres --test mysql_like -- --test-threads=1`: mysql_like 2 passed (on_mysql, on_mariadb), postgres 1 passed (every_type_name_and_shape_round_trips); 0 failed.
- `cargo clippy -p wallet-example --all-targets -- -D warnings`: clean before the first commit; before the third it failed only in another agent's `wallet-example/tests/keyed_lock_providers_ported.rs` (E0599/E0277), so `cargo clippy -p wallet-example --lib --test sharded_repository_ported --test repository_ported -- -D warnings` was run instead: clean.
- `cargo fmt --all` before each commit; `rustfmt --edition 2024 --check` on both files: clean.


### Keyed locks


Rust side: `ekbatan/src/keyed_lock/` (`sql.rs`: one `SqlKeyedLockProvider` for PostgreSQL,
MySQL, MariaDB and SQLite; `aio.rs`: `AsyncLease` and its max-hold watchdog; `in_process.rs`;
`redis.rs`). New test file: `wallet-example/tests/keyed_lock_providers_ported.rs`.

How the file works: `on_postgres`, `on_mysql`, `on_mariadb` and `on_sqlite` each start one
server and run one `run(dialect)`, which calls one function per Java case, named after it in
snake_case, and prints `[<db>] <JavaClass>.<case>` as it passes. Cases that need no database are
plain `#[tokio::test]`s of the same name. In the tables, "on_postgres" means the function of the
Java case's name, run by `on_postgres`.

Java's Mockito cases run on real servers. A TCP proxy in the file (Java's `JdbcMocks`) sits
between the lock's pool and the server: it reads each statement the lock's connection sends
(Java's `verify`) and can swap one statement for another of the same length (Java's `doThrow` /
`thenReturn`): `SELECT 1/0` (PostgreSQL) or `SELECT 1 FROM nowhere` (MySQL, MariaDB) to make it
fail on a live connection, `SELECT CAST(NULL AS SIGNED) AS value` or `SELECT CAST(0 AS SIGNED) AS
value` for a NULL or 0 answer. Java's `release(connection)` / `evict(connection)` are read from
the pool's counts: given back = still open and idle (and the same session lent next); closed = no
longer open. Rust has no "evict": a connection it doesn't trust is closed (dropped), which is
what Java's evict does.

SQLite: Java has no SQLite lock provider. Rust's (`SqliteKeyedLockProvider`, the same
`SqlKeyedLockProvider` on a SQLite pool) is a row of the app's `keyed_locks` table, with an owner
and a time it runs out; the app's migrations create the table (`SQLITE_KEYED_LOCKS_TABLE`; the
wallet example's SQLite migrations don't, so the test adds it after migrating). `on_sqlite` runs
every case that doesn't need a server's own lock statement, with no proxy: a failure there is
another connection holding the file's write lock (`BEGIN IMMEDIATE`) while the lock's pool has
`busy_timeout` 0 ("database is locked"). Not run on SQLite, as they test statements SQLite's
lock doesn't send: `lock_timeout`, `GET_LOCK`'s 0/NULL answers and fractional seconds, the five-
second rounds, the 1 ms clamp (SQLite polls its row every 5 ms, doubling to 50 ms).

Bug fixed on the way (its own commit, `7acad55`): on SQLite a lock whose release failed was
logged as "closing its connection, so the database frees it", which only a session's lock does;
SQLite's row stays until its `max_hold` runs out, as `sql.rs`'s own docs say. Now:
"Lock '<key>' could not be released (<error>); it stays held until its max_hold runs out". Seen
failing first: `no ERROR line saying "it stays held until its max_hold runs out": ["ERROR
ekbatan::keyed_lock::sql: Lock 'test-key-...' could not be released (database error: database
is locked); closing its connection, so the database frees it"]`.

#### PostgresKeyedLockProviderTest (33 cases) - ekbatan-core/src/test/java/io/ekbatan/core/concurrent/PostgresKeyedLockProviderTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_reject_null_key | - | n/a | a key is a `&str`, never null |
| 2 | acquire_should_reject_null_max_hold | - | n/a | a `Duration` is never null |
| 3 | acquire_should_reject_zero_max_hold | `acquire_should_reject_zero_max_hold` | ported | `Error::Invalid` naming max_hold, on all four databases, before any connection (the provider's database is out of reach) |
| 4 | acquire_should_reject_negative_max_hold | - | n/a | a std `Duration` can't be negative |
| 5 | try_acquire_should_reject_null_key | - | n/a | a key is a `&str`, never null |
| 6 | try_acquire_should_reject_null_max_wait | - | n/a | a `Duration` is never null |
| 7 | try_acquire_should_reject_negative_max_wait | - | n/a | a std `Duration` can't be negative |
| 8 | try_acquire_should_reject_zero_max_hold | `try_acquire_should_reject_zero_max_hold` | ported | as #3, for `try_acquire` |
| 9 | builder_should_reject_missing_connection_provider | - | n/a | no builder: `SqlKeyedLockProvider::new(provider)` can't be called without the pool |
| 10 | acquire_success_should_return_held_lease_and_keep_connection | on_postgres, on_sqlite | ported | held; sent `SET lock_timeout = 5000`, `SELECT pg_advisory_lock(<hash>)`, `SET lock_timeout = 0`; the pool: 1 open, 1 lent (kept); another caller can't have the key |
| 11 | acquire_sql_failure_should_release_connection_and_throw | on_postgres, on_sqlite | differs | Java: `LockAcquisitionException` "Failed to acquire lock for key k" with the `SQLException` as cause; the connection released to the pool, never evicted. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: division by zero" (source `Error::Database`); the connection closed (pool: 0 open), not given back. SQLite: "... database error: database is locked", closed |
| 12 | acquire_should_wait_in_bounded_segments_not_forever | on_postgres | ported | the wait is sent as `SET lock_timeout = 5000` (five-second rounds) |
| 13 | acquire_should_throw_when_already_interrupted | - | n/a | Rust has no thread interrupt flag; a future cancelled before it runs sends nothing (a cancel mid-wait is `blocked_acquire_should_be_released_by_interrupt`) |
| 14 | close_lease_should_unlock_and_release_connection | on_postgres, on_sqlite | ported | last statement `SELECT pg_advisory_unlock(<hash>)::int::int8 AS value`; key free; pool of one: 1 open, 0 lent, and the next borrower is the holder's backend pid. `is_held()` after `release()` doesn't compile (release takes the lease) |
| 15 | close_lease_should_be_idempotent | doctest `AsyncLease::release` (ekbatan/src/keyed_lock/aio.rs line 126, compile_fail) | covered | a second `release()` doesn't compile |
| 16 | close_lease_should_evict_connection_when_unlock_fails | on_postgres, on_sqlite | ported | unlock swapped for a failing statement: ERROR "could not be released"; connection closed (Java: evicted); the server frees the key within 2 s. SQLite: ERROR "...; it stays held until its max_hold runs out" (fixed, above); the key stays held, then is free once its 1 s max_hold ran out |
| 17 | try_acquire_zero_wait_acquired_should_return_held_lease | on_postgres, on_sqlite | ported | only `SELECT pg_try_advisory_lock(<hash>)::int::int8 AS value` sent; held; kept (1 open, 1 lent) |
| 18 | try_acquire_zero_wait_not_acquired_should_release_connection | on_postgres, on_sqlite | ported | key held elsewhere: `None` in under 1 s; 1 open, 0 lent (given back) |
| 19 | try_acquire_zero_wait_sql_failure_should_throw_and_release | on_postgres | differs | Java: `RuntimeException` with the `SQLException` as cause; connection released, never evicted. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: division by zero"; connection closed (SQLite's counterpart runs as MySQL's `try_acquire_sql_failure_should_throw_and_release`) |
| 20 | try_acquire_positive_wait_acquired_clean_should_return_held_lease | on_postgres | ported | `SET lock_timeout = 1000`, the lock, `SET lock_timeout = 0`; held; kept |
| 21 | try_acquire_positive_wait_lock_not_available_should_return_empty | on_postgres | ported | key held elsewhere: `None` after the 1 s wait (55P03); the reset sent; given back; the next borrower reads `lock_timeout` 0 |
| 22 | try_acquire_positive_wait_other_sql_error_should_throw | on_postgres | differs | Java: `RuntimeException` with the SQL cause; `SET lock_timeout = 0` sent; connection released. Rust: `Error::Lock` (database error); the reset sent as well; connection closed |
| 23 | try_acquire_set_lock_timeout_failure_should_release_and_throw | on_postgres | differs | Java: exception; the lock never run; connection released. Rust: `Error::Lock`; only `SET lock_timeout = 1000` sent (no lock, no reset); connection closed |
| 24 | try_acquire_acquired_but_reset_fails_should_return_lease_that_evicts_on_close | on_postgres | ported | held; WARN "lock_timeout could not be set back to 0"; kept while held; `release()` sends the unlock, then closes the connection |
| 25 | try_acquire_lock_failed_and_reset_fails_should_evict_immediately | on_postgres | ported | `Error::Lock`; WARN "lock_timeout could not be set back to 0"; connection closed at once |
| 26 | try_acquire_lock_not_available_with_reset_failure_should_return_empty_and_evict | on_postgres | ported | `None`; WARN; connection closed |
| 27 | try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond | on_postgres | ported | 500 ns sent as `SET lock_timeout = 1` and the waiting lock, not as a try |
| 28 | max_hold_expiration_should_release_lock_automatically | on_postgres, on_sqlite | ported | 50 ms hold: not held within 2 s; unlock sent; given back (1 open, 0 lent); WARN "force-released: held longer than its max hold"; key free |
| 29 | close_after_expire_should_be_no_op | on_postgres, on_sqlite | ported | after the watchdog's release and a new holder, a late `release()` sends nothing, logs nothing, and the new holder keeps the key |
| 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | on_postgres, on_sqlite | differs | Java: the interrupted holder's second acquire returns a lease at once (re-entry). Rust: no interrupt flag and no re-entry (LOCKS-LEDGER LK4): the holder's own acquire is still waiting after 500 ms; its zero-wait try gives `None` |
| 31 | connection_acquisition_failure_should_surface_as_lock_acquisition_exception | `connection_acquisition_failure_should_surface_as_lock_acquisition_exception` | ported | all four databases out of reach: `Error::Lock { key: "k", source: Error::Pool }`, e.g. "lock 'k' could not be acquired: no database connection: error connecting to server: Connection refused (os error 61)" |
| 32 | acquire_should_translate_connection_acquisition_failure_too | `acquire_should_translate_connection_acquisition_failure_too` | ported | the same for `acquire` |
| 33 | acquire_failure_should_not_be_masked_by_connection_release_failure | - | n/a | giving a connection back is a drop in Rust and can't fail |

#### MySQLKeyedLockProviderTest (33 cases) - ekbatan-core/src/test/java/io/ekbatan/core/concurrent/MySQLKeyedLockProviderTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_reject_null_key | - | n/a | a key is a `&str`, never null |
| 2 | acquire_should_reject_null_max_hold | - | n/a | a `Duration` is never null |
| 3 | acquire_should_reject_zero_max_hold | `acquire_should_reject_zero_max_hold` | ported | `Error::Invalid` naming max_hold, before any connection |
| 4 | acquire_should_reject_negative_max_hold | - | n/a | a std `Duration` can't be negative |
| 5 | try_acquire_should_reject_null_key | - | n/a | a key is a `&str`, never null |
| 6 | try_acquire_should_reject_null_max_wait | - | n/a | a `Duration` is never null |
| 7 | try_acquire_should_reject_negative_max_wait | - | n/a | a std `Duration` can't be negative |
| 8 | try_acquire_should_reject_zero_max_hold | `try_acquire_should_reject_zero_max_hold` | ported | as #3 |
| 9 | builder_should_reject_missing_connection_provider | - | n/a | no builder: `new(provider)` needs the pool |
| 10 | acquire_success_should_return_held_lease_and_keep_connection | on_mysql, on_sqlite | ported | sent `SELECT CAST(GET_LOCK('<hex>', 5) AS SIGNED) AS value`; held; kept (1 open, 1 lent) |
| 11 | acquire_sql_failure_should_release_connection_and_throw | on_mysql, on_sqlite | differs | Java: `LockAcquisitionException` "Failed to acquire lock for key k", `SQLException` cause; connection released. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: Table 'test.nowhere' doesn't exist"; connection closed |
| 12 | acquire_zero_response_should_retry_until_acquired | on_mysql | ported | key held elsewhere for 5.5 s: the first `GET_LOCK(.., 5)` answers 0, the second gets it (after >= 5 s); two `GET_LOCK`s sent |
| 13 | acquire_null_response_should_release_and_throw | on_mysql | differs | Java: `LockAcquisitionException` containing "server-side error", not retried; connection released. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: GET_LOCK returned NULL (server-side error)", asked once; connection closed |
| 14 | close_lease_should_release_lock_and_return_connection | on_mysql, on_sqlite | ported | last statement `SELECT CAST(RELEASE_LOCK('<hex>') AS SIGNED) AS value`; key free; given back, the same connection id lent next |
| 15 | close_lease_should_be_idempotent | doctest `AsyncLease::release` (compile_fail) | covered | a second `release()` doesn't compile |
| 16 | close_lease_should_evict_connection_when_release_lock_throws | on_mysql, on_sqlite | ported | ERROR "could not be released"; closed (Java: evicted); key freed by the server |
| 17 | close_lease_should_return_connection_when_release_lock_returns_zero | on_mysql, on_sqlite | differs | Java: connection released to the pool, not evicted. Rust: WARN "Lock 'test-key-...' was no longer held by its connection when released (the database answered 0); closing the connection"; connection closed. SQLite (row deleted from outside): the same |
| 18 | close_lease_should_return_connection_when_release_lock_returns_null | on_mysql | differs | Java: connection released. Rust: WARN "... (the database answered NULL); closing the connection"; connection closed |
| 19 | try_acquire_zero_wait_acquired_should_return_held_lease | on_mysql, on_sqlite | ported | `GET_LOCK('<hex>', 0)` (Java: `setDouble(2, 0.0)`); held; kept |
| 20 | try_acquire_zero_wait_not_acquired_should_release_connection | on_mysql, on_sqlite | ported | `None` in under 1 s; given back |
| 21 | try_acquire_null_response_should_throw | on_mysql | differs | Java: `LockAcquisitionException` containing "server-side error" (not an empty result); connection released. Rust: `Error::Lock` "... GET_LOCK returned NULL (server-side error)"; connection closed |
| 22 | try_acquire_sql_failure_should_throw_and_release | on_mysql, on_sqlite | differs | Java: exception with the SQL cause; connection released. Rust: `Error::Lock` "... database error: Table 'test.nowhere' doesn't exist" (SQLite: "database is locked"); connection closed |
| 23 | try_acquire_positive_wait_acquired_should_pass_fractional_seconds | on_mysql | ported | 2500 ms sent as `GET_LOCK('<hex>', 2.5)` |
| 24 | try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond | on_mysql | ported | 500 ns sent as `GET_LOCK('<hex>', 0.001)` |
| 25 | try_acquire_positive_wait_timed_out_should_return_empty | on_mysql, on_sqlite | ported | key held elsewhere: `None` after >= 0.9 s; given back |
| 26 | acquire_should_wait_in_bounded_segments_not_forever | on_mysql | ported | `GET_LOCK('<hex>', 5)` |
| 27 | acquire_should_throw_when_already_interrupted | - | n/a | no thread interrupt flag in Rust (see the PostgreSQL table) |
| 28 | max_hold_expiration_should_release_lock_automatically | on_mysql, on_sqlite | ported | as PostgreSQL's, with `RELEASE_LOCK` |
| 29 | close_after_expire_should_be_no_op | on_mysql, on_sqlite | ported | as PostgreSQL's |
| 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | on_mysql, on_sqlite | differs | Java: re-enters at once. Rust: not re-entrant (LK4): the holder's own acquire is still waiting after 500 ms; its try gives `None` |
| 31 | connection_acquisition_failure_should_surface_as_lock_acquisition_exception | `connection_acquisition_failure_should_surface_as_lock_acquisition_exception` | ported | "lock 'k' could not be acquired: no database connection: Input/output error: Input/output error: Connection refused (os error 61)" |
| 32 | acquire_should_translate_connection_acquisition_failure_too | `acquire_should_translate_connection_acquisition_failure_too` | ported | the same for `acquire` |
| 33 | acquire_failure_should_not_be_masked_by_connection_release_failure | - | n/a | giving a connection back can't fail in Rust |

#### MariaDBKeyedLockProviderTest (33 cases) - ekbatan-core/src/test/java/io/ekbatan/core/concurrent/MariaDBKeyedLockProviderTest.java

Java's class is MySQL's with MariaDB's names; every row is MySQL's, run by `on_mariadb` (MariaDB
11.8) instead of `on_mysql`, with the same outputs.

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_reject_null_key | - | n/a | never null |
| 2 | acquire_should_reject_null_max_hold | - | n/a | never null |
| 3 | acquire_should_reject_zero_max_hold | `acquire_should_reject_zero_max_hold` | ported | as MySQL's |
| 4 | acquire_should_reject_negative_max_hold | - | n/a | can't be negative |
| 5 | try_acquire_should_reject_null_key | - | n/a | never null |
| 6 | try_acquire_should_reject_null_max_wait | - | n/a | never null |
| 7 | try_acquire_should_reject_negative_max_wait | - | n/a | can't be negative |
| 8 | try_acquire_should_reject_zero_max_hold | `try_acquire_should_reject_zero_max_hold` | ported | as MySQL's |
| 9 | builder_should_reject_missing_connection_provider | - | n/a | no builder |
| 10 | acquire_success_should_return_held_lease_and_keep_connection | on_mariadb | ported | as MySQL's |
| 11 | acquire_sql_failure_should_release_connection_and_throw | on_mariadb | differs | Java: released. Rust: `Error::Lock` "... database error: Table 'test.nowhere' doesn't exist"; closed |
| 12 | acquire_zero_response_should_retry_until_acquired | on_mariadb | ported | as MySQL's |
| 13 | acquire_null_response_should_release_and_throw | on_mariadb | differs | Java: "server-side error", released. Rust: `Error::Lock` "... GET_LOCK returned NULL (server-side error)", asked once; closed |
| 14 | close_lease_should_release_lock_and_return_connection | on_mariadb | ported | as MySQL's |
| 15 | close_lease_should_be_idempotent | doctest `AsyncLease::release` (compile_fail) | covered | as MySQL's |
| 16 | close_lease_should_evict_connection_when_release_lock_throws | on_mariadb | ported | as MySQL's |
| 17 | close_lease_should_return_connection_when_release_lock_returns_zero | on_mariadb | differs | Java: released. Rust: WARN "... (the database answered 0); closing the connection"; closed |
| 18 | close_lease_should_return_connection_when_release_lock_returns_null | on_mariadb | differs | Java: released. Rust: WARN "... (the database answered NULL); closing the connection"; closed |
| 19 | try_acquire_zero_wait_acquired_should_return_held_lease | on_mariadb | ported | as MySQL's |
| 20 | try_acquire_zero_wait_not_acquired_should_release_connection | on_mariadb | ported | as MySQL's |
| 21 | try_acquire_null_response_should_throw | on_mariadb | differs | Java: released. Rust: `Error::Lock` (server-side error); closed |
| 22 | try_acquire_sql_failure_should_throw_and_release | on_mariadb | differs | Java: released. Rust: `Error::Lock` (database error); closed |
| 23 | try_acquire_positive_wait_acquired_should_pass_fractional_seconds | on_mariadb | ported | `GET_LOCK('<hex>', 2.5)` |
| 24 | try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond | on_mariadb | ported | `GET_LOCK('<hex>', 0.001)` |
| 25 | try_acquire_positive_wait_timed_out_should_return_empty | on_mariadb | ported | as MySQL's |
| 26 | acquire_should_wait_in_bounded_segments_not_forever | on_mariadb | ported | `GET_LOCK('<hex>', 5)` |
| 27 | acquire_should_throw_when_already_interrupted | - | n/a | no thread interrupt flag |
| 28 | max_hold_expiration_should_release_lock_automatically | on_mariadb | ported | as MySQL's |
| 29 | close_after_expire_should_be_no_op | on_mariadb | ported | as MySQL's |
| 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | on_mariadb | differs | Java: re-enters. Rust: not re-entrant, still waiting after 500 ms |
| 31 | connection_acquisition_failure_should_surface_as_lock_acquisition_exception | `connection_acquisition_failure_should_surface_as_lock_acquisition_exception` | ported | as MySQL's |
| 32 | acquire_should_translate_connection_acquisition_failure_too | `acquire_should_translate_connection_acquisition_failure_too` | ported | as MySQL's |
| 33 | acquire_failure_should_not_be_masked_by_connection_release_failure | - | n/a | can't fail in Rust |

#### PostgresKeyedLockProviderIntegrationTest (18 cases) - ekbatan-integration-tests/keyed-lock-provider/pg/src/test/java/io/ekbatan/test/keyed_lock_provider/PostgresKeyedLockProviderIntegrationTest.java

All run by `on_postgres` and `on_sqlite` (SQLite has no Java class) on a shared provider of 16
connections, as Java's.

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_provide_mutual_exclusion_for_same_key | on_postgres, on_sqlite | ported | held; another task can't have it; after release it can |
| 2 | acquire_should_not_block_different_keys | on_postgres, on_sqlite | ported | a second key within 10 s while the first is held |
| 3 | try_acquire_zero_wait_should_succeed_when_free | on_postgres, on_sqlite | ported | |
| 4 | try_acquire_zero_wait_should_return_empty_when_held_by_another_thread | on_postgres, on_sqlite | ported | another task's zero-wait try gets `None` |
| 5 | try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time | on_postgres, on_sqlite | ported | holder lets go after 200 ms; a 5 s wait gets it in under 2 s |
| 6 | try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release | on_postgres, on_sqlite | ported | a 200 ms wait gives `None` in under 5 s |
| 7 | max_hold_should_auto_release_the_lock | on_postgres, on_sqlite | ported | 200 ms hold; after 600 ms not held and another acquire gets it; a late `release()` is safe |
| 8 | close_lease_should_return_connection_to_pool | on_postgres, on_sqlite | ported | 50 acquire/release cycles: lent connections back to the starting count |
| 9 | concurrent_threads_should_serialize_increments_under_same_key | on_postgres, on_sqlite | ported | 8 OS threads x 25 through the blocking API, read-then-write increments: 200 |
| 10 | blocked_acquire_should_be_released_by_interrupt | on_postgres, on_sqlite | ported | Rust has no thread interrupt: the waiting task is aborted, which drops its acquire mid-wait. It ends at once (0.1-1 ms after the abort across runs), never acquires, and leaves nothing behind: the key is acquirable after, the connections back |
| 11 | blocked_acquire_should_still_acquire_when_holder_releases | on_postgres, on_sqlite | ported | holder lets go after 7 s (past a five-second round): the waiter gets it |
| 12 | reentry_same_thread_should_not_block_or_borrow_extra_connections | on_postgres, on_sqlite | differs | Java: the same thread's second acquire is held at once, on the outer's connection (1 connection lent). Rust (not re-entrant, LK4): the same task's second acquire is still waiting after 1 s, on a second connection (2 lent) |
| 13 | reentry_inner_close_should_not_release_underlying_lock | on_postgres, on_sqlite | differs | Java: an inner lease, closed, leaves the outer held. Rust: no inner lease (the same task's try gets `None`); the outer stays held, others can't have the key |
| 14 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | on_postgres, on_sqlite | differs | Java: outer closed first, the inner keeps the key until it closes. Rust: no inner lease (`None`); the outer's release frees the key at once |
| 15 | reentry_inner_max_hold_should_be_ignored | on_postgres, on_sqlite | differs | Java: the inner's 50 ms hold is ignored, both held after 200 ms. Rust: no inner lease (`None`); the outer is held after 200 ms |
| 16 | reentry_child_thread_should_be_a_different_identity_and_block | on_postgres, on_sqlite | ported | another task, and a plain thread through the blocking API, can't have the key |
| 17 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | on_postgres, on_sqlite | differs | Java: the holder's zero-wait try gets a lease at once. Rust: `None` |
| 18 | reentry_inner_close_should_be_idempotent | on_postgres, on_sqlite | differs | Java: an inner lease closed three times counts down once; the outer still holds. Rust: no inner lease, and a lease can't be released twice (`release` takes it); the outer's one release frees the key |

Also run by `on_postgres` and `on_sqlite`: MariaDB's `try_acquire_should_honor_sub_second_max_wait`
(PostgreSQL's `lock_timeout` and SQLite's polling keep the fraction too: a 500 ms wait took
516 ms and 502 ms in the last run).

#### MySQLKeyedLockProviderIntegrationTest (19 cases) - ekbatan-integration-tests/keyed-lock-provider/mysql/src/test/java/io/ekbatan/test/keyed_lock_provider/MySQLKeyedLockProviderIntegrationTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_provide_mutual_exclusion_for_same_key | on_mysql | ported | as PostgreSQL's |
| 2 | acquire_should_not_block_different_keys | on_mysql | ported | |
| 3 | try_acquire_zero_wait_should_succeed_when_free | on_mysql | ported | |
| 4 | try_acquire_zero_wait_should_return_empty_when_held_by_another_thread | on_mysql | ported | |
| 5 | try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time | on_mysql | ported | |
| 6 | try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release | on_mysql | ported | |
| 7 | try_acquire_max_wait_should_round_up_to_whole_seconds | on_mysql | ported | MySQL 8.4 rounds `GET_LOCK`'s 0.5 s up: the 500 ms wait took 1.014 s in the last run (Java's bounds 900-1500 ms) |
| 8 | max_hold_should_auto_release_the_lock | on_mysql | ported | |
| 9 | close_lease_should_return_connection_to_pool | on_mysql | ported | |
| 10 | concurrent_threads_should_serialize_increments_under_same_key | on_mysql | ported | 200 |
| 11 | blocked_acquire_should_be_released_by_interrupt | on_mysql | ported | aborted task, as PostgreSQL's |
| 12 | blocked_acquire_should_still_acquire_when_holder_releases | on_mysql | ported | |
| 13 | reentry_same_thread_should_not_block_or_borrow_extra_connections | on_mysql | differs | Java: held at once, 1 connection. Rust: still waiting after 1 s, 2 connections lent |
| 14 | reentry_inner_close_should_not_release_underlying_lock | on_mysql | differs | Java: inner lease closed, outer held. Rust: no inner lease (`None`), outer held |
| 15 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | on_mysql | differs | Java: held until the inner closes. Rust: no inner lease; the outer's release frees the key |
| 16 | reentry_inner_max_hold_should_be_ignored | on_mysql | differs | Java: inner hold ignored. Rust: no inner lease; outer held after 200 ms |
| 17 | reentry_child_thread_should_be_a_different_identity_and_block | on_mysql | ported | |
| 18 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | on_mysql | differs | Java: a lease at once. Rust: `None` |
| 19 | reentry_inner_close_should_be_idempotent | on_mysql | differs | Java: counts down once. Rust: no inner lease; a second release doesn't compile |

#### MariaDBKeyedLockProviderIntegrationTest (19 cases) - ekbatan-integration-tests/keyed-lock-provider/mariadb/src/test/java/io/ekbatan/test/keyed_lock_provider/MariaDBKeyedLockProviderIntegrationTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | acquire_should_provide_mutual_exclusion_for_same_key | on_mariadb | ported | |
| 2 | acquire_should_not_block_different_keys | on_mariadb | ported | |
| 3 | try_acquire_zero_wait_should_succeed_when_free | on_mariadb | ported | |
| 4 | try_acquire_zero_wait_should_return_empty_when_held_by_another_thread | on_mariadb | ported | |
| 5 | try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time | on_mariadb | ported | |
| 6 | try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release | on_mariadb | ported | |
| 7 | try_acquire_should_honor_sub_second_max_wait | on_mariadb (also on_postgres, on_sqlite) | ported | MariaDB 11.8 keeps the fraction: the 500 ms wait took 502 ms in the last run (Java's bounds 200-950 ms) |
| 8 | max_hold_should_auto_release_the_lock | on_mariadb | ported | |
| 9 | close_lease_should_return_connection_to_pool | on_mariadb | ported | |
| 10 | concurrent_threads_should_serialize_increments_under_same_key | on_mariadb | ported | 200 |
| 11 | blocked_acquire_should_be_released_by_interrupt | on_mariadb | ported | aborted task |
| 12 | blocked_acquire_should_still_acquire_when_holder_releases | on_mariadb | ported | |
| 13 | reentry_same_thread_should_not_block_or_borrow_extra_connections | on_mariadb | differs | Java: held at once, 1 connection. Rust: still waiting after 1 s, 2 connections lent |
| 14 | reentry_inner_close_should_not_release_underlying_lock | on_mariadb | differs | Java: inner lease closed, outer held. Rust: no inner lease (`None`), outer held |
| 15 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | on_mariadb | differs | Java: held until the inner closes. Rust: the outer's release frees the key |
| 16 | reentry_inner_max_hold_should_be_ignored | on_mariadb | differs | Java: inner hold ignored. Rust: no inner lease; outer held |
| 17 | reentry_child_thread_should_be_a_different_identity_and_block | on_mariadb | ported | |
| 18 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | on_mariadb | differs | Java: a lease at once. Rust: `None` |
| 19 | reentry_inner_close_should_be_idempotent | on_mariadb | differs | Java: counts down once. Rust: no inner lease |

#### WalletDepositLockingIntegrationTest (2 cases) - ekbatan-integration-tests/keyed-lock-provider/pg/src/test/java/io/ekbatan/test/keyed_lock_provider/WalletDepositLockingIntegrationTest.java

Java runs on PostgreSQL only; Rust runs both cases on all four databases: the wallet example
migrated, its create and deposit actions through an `AsyncActionExecutor`, and the lock on a
provider of its own (16 connections), the key `wallet:<id>`.

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | deposit_succeeds_when_lock_is_uncontested | `deposit_succeeds_when_lock_is_uncontested`, on all four | ported | 100.00 + 25.50 under the lease: 125.50, returned and stored |
| 2 | brokenAcquire_blocksIndefinitely_whenLockHeldElsewhere | `broken_acquire_blocks_indefinitely_when_lock_held_elsewhere`, on all four | ported | key held elsewhere for 1 min: the deposit's acquire still waiting after 750 ms; once the holder lets go it finishes within 10 s: 110.00 |

#### KeyedReentrantHolderTest (5 cases) - ekbatan-core/src/test/java/io/ekbatan/core/concurrent/KeyedReentrantHolderTest.java

Rust has no `KeyedReentrantHolder`: each `AsyncLease` has its own watchdog task, and there is no
re-entry bookkeeping to register.

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| 1 | registration_failure_does_not_leave_stale_reentry | - | n/a | no registration step that can fail (Java's fails making a watchdog thread with a null name); no re-entry state to leave |
| 2 | registration_failure_invokes_release_callback_with_close | - | n/a | as #1 |
| 3 | watchdog_fires_with_the_watchdog_reason | `watchdog_fires_with_the_watchdog_reason` (no database: the in-process provider) | ported | 50 ms hold: not held within 10 s; the reason shows in the WARN "force-released: held longer than its max hold"; the key is free to the next caller (Java: `tryReenter` empty) |
| 4 | watchdog_release_failure_does_not_escape_the_watchdog_thread | on_postgres, on_mysql, on_mariadb, on_sqlite | ported | the watchdog's unlock fails on a live connection (SQLite: the file's write lock held): ERROR "could not be released" through the log, then the watchdog's WARN "force-released"; no panic anywhere in the binary (a panic-hook counter); the connection closed; the provider still takes keys |
| 5 | registration_failure_suppresses_cleanup_exception | - | n/a | as #1 |

#### RedisKeyedLockProviderIntegrationTest (28 cases) - ekbatan-integration-tests/keyed-lock-provider/redis/src/test/java/io/ekbatan/test/keyed_lock_provider/RedisKeyedLockProviderIntegrationTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| all 28 | (class-level row, mapped before) | wallet-example/tests/redis_locks.rs: `on_redis`, `on_valkey` (and `no_password_is_ever_printed`, `shared_with_java_and_python`, `with_only_the_permissions_the_docs_list`, `over_tls`) | covered | ran: 6 passed, 0 failed; mapping in docs/LOCKS-LEDGER.md R1-R13 |

#### RedisKeyedLockProviderLeaseTest (3 cases) - ekbatan-keyed-lock-redis/src/test/java/io/ekbatan/keyedlock/redis/RedisKeyedLockProviderLeaseTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| all 3 | (class-level row) sub_millisecond_hold_does_not_truncate_to_zero, whole_millisecond_holds_pass_through_unchanged, a_very_long_hold_is_not_clamped | ekbatan/src/keyed_lock/mod.rs `on_redis::max_hold_becomes_whole_milliseconds_never_zero_never_past_redis_clock` | covered | ran (with `--features redis`): passed. 1 us and 999 us -> 1 ms, 250 ms -> 250; Java's 7 days is a century here, not clamped; only `Duration::MAX` is capped, at i64::MAX/2 ms (Rust only) |

#### LockKeyHashTest (6 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/LockKeyHashTest.java

| # | Java case | Rust test | status | note |
|---|---|---|---|---|
| all 6 | (class-level row) | ekbatan/src/keyed_lock/mod.rs `keys_hash_as_javas_lock_key_hash` | covered | ran: passed. Java's two values (empty, "abc") and more (`wallet:abc`, `caf\u{e9}:1`, MySQL hex names); Rust hashes a `&str`'s UTF-8 bytes only, so Java's hash-vs-hashUtf8 case has one form here; the 64-byte block boundary is the `sha2` crate's |

#### Counts

Ported classes (162 cases): ported 92, covered 3, n/a 30, differs 37.

- PostgresKeyedLockProviderTest: ported 18, covered 1, n/a 9, differs 5
- MySQLKeyedLockProviderTest: ported 16, covered 1, n/a 9, differs 7
- MariaDBKeyedLockProviderTest: ported 16, covered 1, n/a 9, differs 7
- PostgresKeyedLockProviderIntegrationTest: ported 12, differs 6
- MySQLKeyedLockProviderIntegrationTest: ported 13, differs 6
- MariaDBKeyedLockProviderIntegrationTest: ported 13, differs 6
- WalletDepositLockingIntegrationTest: ported 2
- KeyedReentrantHolderTest: ported 2, n/a 3

Class-level rows (covered, 37 cases): RedisKeyedLockProviderIntegrationTest 28,
RedisKeyedLockProviderLeaseTest 3, LockKeyHashTest 6.

The differs rows are two things only: (1) Rust closes a lock's connection wherever Java gives it
back after a failure or an unexpected answer (a failing lock statement, `GET_LOCK` NULL,
`RELEASE_LOCK` 0 or NULL); Java evicts only when the unlock or the reset fails; (2) Rust's locks
are not re-entrant (LK4).

#### Commands run (worktree, `CARGO_TARGET_DIR=<audit target>/wt-java-tests-target-locks CARGO_INCREMENTAL=0`)

- `cargo test -p wallet-example --test keyed_lock_providers_ported -- --nocapture`: 9 passed,
  0 failed (26 s; 41 case lines each on PostgreSQL, MySQL, MariaDB, 34 on SQLite). One earlier
  full run had `on_mariadb` fail before any case, at the container's start (`PortNotExposed` at
  tests/common/mod.rs:214, while other agents' containers were starting); `on_mariadb` alone
  then passed (1 passed), and the full run after it passed 9 of 9.
- Seen failing before the fix: `cargo test -p wallet-example --test keyed_lock_providers_ported
  on_sqlite`: 0 passed, 1 failed (the ERROR message above); after it: 1 passed.
- `cargo test -p wallet-example --test keyed_locks sqlite`: 2 passed (after the fix).
- `cargo test -p wallet-example --test redis_locks`: 6 passed, 0 failed.
- `cargo test -p ekbatan --features redis --lib keyed_lock`: 8 passed, 0 failed.
- `cargo test -p ekbatan --doc AsyncLease`: 2 passed (the `release` example, and its
  compile_fail second release).
- `cargo clippy -p wallet-example --all-targets -- -D warnings` and
  `cargo clippy -p ekbatan --all-targets -- -D warnings`: clean.

Nothing left undone in this suite.


### Events, jobs, Flyway and the other integration suites


Rust side: `ekbatan/src/local_event_handler/` (the handler registry, the fan-out and handling
jobs, their config), `ekbatan/src/distributed_jobs/` (the job registry on db-scheduler, `JobsConfig`),
`ekbatan/src/migration.rs` (Java's `FlywayMigrator`), `ekbatan/src/persistence/eventlog.rs` (the
event tables' schema name), `ekbatan/src/action/event_persister.rs`, the `ekbatan-action-event`
crate (the consumer's `ActionEvent`), `ekbatan-test-support` (`VirtualClock`), `ekbatan-macros`
(Java's annotation processor).

How a row is settled: "covered" = a Rust test that checks the same thing, run here (its file's
run is at the end); "ported" = a new test of mine, named after Java's case; "differs" = Rust does
another thing, both outputs given; "n/a" = what the case pins is Java-only. Rust's config keys are
written snake_case by default (the user's decision of 2026-12-16), so a message naming
`ekbatan.jobs.polling_interval` where Java names `ekbatan.jobs.polling-interval` counts as the same
output; any other difference in a message is "differs". Rust's config errors print with
"invalid configuration: " before them (`Error::Config`); the messages below leave it out.

Java paths are relative to the Java checkout; Rust paths to the Rust worktree. "4 DBs" = the
case runs on PostgreSQL, MySQL, MariaDB and SQLite (`on_postgres` ... `on_sqlite`, each printing
the case's name).

All 230 cases are settled: 110 covered, 56 ported, 26 n/a, 38 differs.

#### New test files (all on branch `audit-java-tests`)

| file | Java classes | run |
| --- | --- | --- |
| `wallet-example/tests/sharded_wallet_ported.rs` | ShardedWalletIntegrationTest, SimpleWalletIntegrationTest | 4 passed (16 cases x 4 DBs) |
| `wallet-example/tests/time_zone_ported.rs` | Pg/Mysql/MariadbTimeZoneIntegrationTest, Mysql/MariadbJobRegistryIntegrationTest (2 each) | 4 passed; 4 passed again under `TZ=Asia/Tokyo` |
| `wallet-example/tests/event_handling_ported.rs` | EventHandlerRegistryBuilderTest (2), EventHandlingJobBuilderTest, BaseLocalEventHandlerIntegrationTest (3), MysqlLocalEventHandlerIntegrationTest (1), BaseEventlogSchemaIntegrationTest (2) | 8 passed |
| `wallet-example/tests/config_ported.rs` | LocalEventHandlerConfigJacksonBindingTest, JobsConfigJacksonBindingTest (5), JobsConfigSchemaTest (3), ConfigDurationsTest, EventlogSchemaTest (2) | 31 passed |
| `ekbatan-action-event/tests/action_event_ported.rs` | ActionEventTest (json, 2) | 2 passed |
| `wallet-example/tests/migrator_ported.rs` | FlywayMigratorConnectionIntegrationTest (3), FlywayMigratorLogsIntegrationTest, FlywayMigratorTest (2), FlywayMigratorLogContextTest (1) | 4 passed |
| `wallet-example/tests/certificate_login_ported.rs` | DataSourcePropertiesCertificateLoginIntegrationTest | 1 passed (5 cases) |
| `wallet-example/tests/data_source_properties_ported.rs` | Mysql/MariadbDataSourcePropertiesIntegrationTest | 2 passed |
| `wallet-example/tests/pool_timeout_ported.rs` | BasePoolTimeoutIntegrationTest | 4 passed (4 DBs) |

#### EventHandlerRegistryBuilderTest (11 cases) - ekbatan-events/local-event-handler/src/test/java/io/ekbatan/events/localeventhandler/EventHandlerRegistryBuilderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | withHandlers_indexes_handlers_by_name_and_event_type | `ekbatan/src/local_event_handler/handler.rs` `with_handlers_indexes_handlers_by_name_and_event_type` | covered | |
| 2 | withHandler_resolves_aliases_without_using_them_for_fanout | handler.rs `with_handler_resolves_aliases_without_using_them_for_fanout` | covered | |
| 3 | withHandler_rejects_alias_that_duplicates_canonical_name | handler.rs `with_handler_rejects_alias_that_duplicates_canonical_name` | covered | |
| 4 | withHandler_rejects_alias_collision_with_existing_lookup_name | handler.rs `with_handler_rejects_alias_collision_with_existing_lookup_name` | covered | |
| 5 | withHandler_rejects_name_collision_with_existing_alias | handler.rs `with_handler_rejects_name_collision_with_existing_alias` | covered | |
| 6 | withHandler_rejects_different_event_classes_with_same_simple_name | handler.rs `with_handler_rejects_different_event_classes_with_same_simple_name` | covered | |
| 7 | timeoutFor_gives_a_handlers_own_limit_under_its_name_and_aliases | `event_handling_ported.rs` `timeout_for_gives_a_handlers_own_limit_under_its_name_and_aliases` (4 DBs); handler.rs `a_handlers_own_time_limit_is_kept` | ported | Rust's lookup (`handler_for`) is crate-private, so the limit is seen in a real handling run: a notification under the alias timed out after the handler's own limit ("Handler 'old-alpha-<db>' timed out after PT0.3S while processing event ..."), another handler's after the job's PT1S. Java's "an unknown name gives empty" has no public lookup to ask |
| 8 | withHandler_accepts_a_limit_longer_than_the_jobs | `event_handling_ported.rs` `with_handler_accepts_a_limit_longer_than_the_jobs` | ported | 30 days builds |
| 9 | withHandler_refuses_a_zero_limit_naming_the_handler | handler.rs `a_zero_time_limit_is_refused` | differs | Java, at `withHandler`: "Handler 'alpha' returned a timeout() of PT0S; it must be more than zero, or Optional.empty() to use the job's handlerTimeout". Rust, at `build()`: "Handler 'limited' returned a timeout() of PT0S; it must be more than zero, or None to use the job's handler_timeout" |
| 10 | withHandler_refuses_a_negative_limit_naming_the_handler | - | n/a | a `std::time::Duration` can't be negative |
| 11 | withHandler_refuses_a_null_timeout | - | n/a | the limit is an `Option<Duration>`; `None` means "use the job's" |

#### LocalEventHandlerConfigJacksonBindingTest (11 cases) - ekbatan-events/local-event-handler/src/test/java/io/ekbatan/events/localeventhandler/config/LocalEventHandlerConfigJacksonBindingTest.java

Rust: each setting written into a real YAML file and a real TOML file, read with
`EkbatanConfig::load`, then `LocalEventHandlerConfig::from_value`; both formats must agree.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | defaults_returnsEmptyOptionalsAndDisabledHandling | `config_ported.rs` `defaults_returns_empty_optionals_and_disabled_handling` | ported | `default()` and an empty section alike |
| 2 | builder_setsAllKnobs | - | n/a | no builder: a plain struct with public fields |
| 3 | builder_handlingNullKeepsDefault | - | n/a | no null; `handling_enabled` is a `bool` |
| 4 | jacksonBindsKebabCaseKeysToCamelCaseMethods | `config_ported.rs` `jackson_binds_kebab_case_keys_to_camel_case_methods` | ported | every value as text, as Java's tree has it |
| 5 | jacksonLeavesUnsetFieldsEmpty | `config_ported.rs` `jackson_leaves_unset_fields_empty` | ported | |
| 6 | a_bare_number_is_refused_with_what_it_used_to_mean | `config_ported.rs` `a_bare_number_is_refused_with_what_it_used_to_mean` | differs | Java (10 and "10"): "ekbatan.local-event-handler.fanout-poll-delay must be an ISO-8601 duration such as PT1S; a bare number is refused (it used to mean seconds: 10 is PT10S)", the example per key (PT1S, PT1S, PT5M, P7D). Rust, every key: "ekbatan.local_event_handler.fanout_poll_delay must be a positive ISO-8601 duration such as PT1S": no old meaning, PT1S for all four |
| 7 | a_bare_number_for_the_handler_timeout_is_refused_without_an_old_meaning | `config_ported.rs` same name | differs | Java: "ekbatan.local-event-handler.handling-handler-timeout must be an ISO-8601 duration such as PT1M; a bare number is refused". Rust: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| 8 | the_handler_timeout_switch_reads_only_true_or_false | `config_ported.rs` same name | differs | "true" read in both. "off": Java's message contains "off"; Rust's is "ekbatan.local_event_handler.handling_handler_timeout_enabled must be true or false", the value not repeated |
| 9 | every_duration_reads_each_form_duration_parse_reads | `config_ported.rs` same name | ported | pt0.2s, PT0,15S (comma), PT5M, P7D, pt0.5s |
| 10 | text_that_is_not_an_iso_duration_names_the_setting | `config_ported.rs` same name | differs | Java: "ekbatan.local-event-handler.handling-retention-window must be an ISO-8601 duration such as P7D, but was '7d'". Rust: "ekbatan.local_event_handler.handling_retention_window must be a positive ISO-8601 duration such as PT1S" |
| 11 | jackson_failsFastOnUnknownProperty | `config_ported.rs` `jackson_fails_fast_on_unknown_property` | ported | "ekbatan.local_event_handler.not_a_real_field means nothing here; known keys: ..." |

#### EventHandlingJobBuilderTest (4 cases) - ekbatan-events/local-event-handler/src/test/java/io/ekbatan/events/localeventhandler/job/EventHandlingJobBuilderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_handler_timeout_of_zero_or_less_is_refused_saying_how_to_turn_the_limit_off | `event_handling_ported.rs` same name | ported | PT0S: "handler_timeout must be more than zero (left out, it is 1 minute); to turn the limit off, set handler_timeout_enabled to false", Java's words in Rust's names, refused by the setter rather than `build()`. PT-1S and -PT0.001S can't be written: a `Duration` can't be negative |
| 2 | zero_is_refused_even_with_the_limit_turned_off | `event_handling_ported.rs` same name | ported | |
| 3 | a_null_handler_timeout_is_refused | - | n/a | no null |
| 4 | a_valid_limit_passes_its_check_and_reaches_the_next_one | `event_handling_ported.rs` same name | ported | 30 days passes; Rust has no "databaseRegistry is required" step after it: the registry is an argument of `new()` |

#### ActionEventTest, json (7 cases) - ekbatan-events/streaming/action-event/json/src/test/java/io/ekbatan/events/streaming/actionevent/json/ActionEventTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | an_action_event_round_trips_through_jackson | `ekbatan-action-event/tests/action_event_ported.rs` same name | differs | Java writes the event with Jackson (camelCase keys) and reads every field back. Rust's `ActionEvent` is read-only (from the outbox row, column names): no writer, and Java's JSON is refused: "not an outbox row: missing action_id, action_name, action_params, completion_date, event_date, started_date" |
| 2 | a_number_keeps_its_digits_whatever_mapper_reads_the_event | `action_event_ported.rs` same name | ported | the row in Rust's column names, with the columns a row must have. 120.50, 0.123456789012345678, the 60-digit decimal (`Number`), 2^70 (`u128`), 0.1 (`f64`) all as Java's; the params' 19.99 and 1E-7 read into `Decimal` as 19.99 and 0.0000001. serde_json gives the exponent back as "1e-7" (same digits and value) |
| 3 | a_sentinel_event_round_trips | `ekbatan-action-event/tests/json.rs` `a_sentinel_row_reads_with_its_four_empty_fields` | covered | |
| 4 | timestamps_keep_their_precision | json.rs `times_are_exact_to_the_microsecond_on_both_sides_of_the_epoch` | covered | |
| 5 | every_setter_lands_in_its_own_field | - | n/a | no builder: a struct literal names each field, checked by the compiler |
| 6 | the_transposable_pairs_land_in_their_own_fields | - | n/a | as above |
| 7 | an_unset_field_stays_null_rather_than_failing | - | n/a | a struct literal gives every field; the optional ones are `Option` (the sentinel read is row 3) |

#### ActionEventTest, avro (1 case) - ekbatan-events/streaming/action-event/avro/src/test/java/io/ekbatan/events/streaming/actionevent/avro/ActionEventTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | an_action_event_round_trips_with_no_avro_allow_list_set | `ekbatan-action-event/tests/avro.rs` `an_avro_message_java_wrote_is_read_whole` | covered | Rust has no allow-list to set; Java's own message is read whole |

#### JobRegistryBuilderTest (12 cases) - ekbatan-distributed-jobs/src/test/java/io/ekbatan/distributedjobs/JobRegistryBuilderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | build_throws_whenConnectionProviderIsMissing | `ekbatan/src/distributed_jobs/registry/tests.rs` `build_throws_when_the_connection_provider_is_missing` | covered | |
| 2 | withJob_rejectsNullAtTheCallSite | - | n/a | no null |
| 3 | withJobs_rejectsANullElement | - | n/a | no null |
| 4 | withJobs_stillRejectsANullCollection | - | n/a | no null |
| 5 | build_throws_whenNoJobsRegistered | registry/tests.rs `build_throws_when_no_jobs_are_registered` | covered | |
| 6 | build_throws_whenJobNamesAreDuplicate | registry/tests.rs `build_throws_when_job_names_are_duplicate` | covered | |
| 7 | build_throws_whenAJobReturnsANullSchedule | registry/tests.rs `build_throws_when_a_job_cannot_give_its_schedule` | covered | Rust's `schedule()` returns a `Result`; an `Err` is Java's null |
| 8 | build_succeeds_whenTheScheduleIsPresent | registry/tests.rs `build_succeeds_when_the_schedule_is_present` | covered | |
| 9 | build_throws_whenTheSchemaBreaksTheRule | registry/tests.rs `a_schema_outside_the_rule_is_refused_when_built` | covered | |
| 10 | build_succeeds_withASchemaOrWithout | registry/tests.rs `the_schema_names_the_jobs_table` | covered | |
| 11 | build_throws_whenAJobsNameIsBlank | registry/tests.rs `build_throws_when_a_jobs_name_is_blank` | covered | |
| 12 | theNameIsReadOnlyOnce_soAnUnstableNameCannotDisagreeWithItself | registry/tests.rs `the_name_is_read_only_once_so_an_unstable_name_cannot_disagree_with_itself` | covered | |

#### JobRegistryDialectPinningTest (3 cases) - ekbatan-distributed-jobs/src/test/java/io/ekbatan/distributedjobs/JobRegistryDialectPinningTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_generic_fallback_emits_sql_mysql_and_mariadb_cannot_parse | - | n/a | Rust's db-scheduler port has no generic fallback: every database writes `LIMIT` (db-scheduler `jdbc::customization::tests::the_limit_is_written_as_limit_on_all_four`, run). The pin's own reason, db-scheduler asking the database when built, is registry/tests.rs `without_the_pin_building_the_scheduler_needs_the_database` (run) |
| 2 | the_customization_is_set_before_the_scheduler_is_created | registry/tests.rs `the_customization_is_set_before_the_scheduler_is_created` | covered | |
| 3 | the_poll_query_uses_limit_on_mysql_and_mariadb | db-scheduler `jdbc::customization::tests::the_limit_is_written_as_limit_on_all_four`, `the_due_query_orders_by_time_or_by_priority_then_time` | covered | " LIMIT 10" |

#### JobsConfigDurationValidationTest (7 cases) - ekbatan-distributed-jobs/src/test/java/io/ekbatan/distributedjobs/config/JobsConfigDurationValidationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_non_positive_polling_interval_is_rejected | `ekbatan/src/distributed_jobs/config.rs` `a_non_positive_polling_interval_is_rejected` | covered | |
| 2 | a_non_positive_heartbeat_interval_is_rejected | config.rs `a_non_positive_heartbeat_interval_is_rejected` | covered | |
| 3 | a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not | config.rs `a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not` | covered | |
| 4 | the_error_names_the_property_and_the_offending_value | config.rs `the_error_names_the_property_and_the_offending_value` | covered | |
| 5 | ordinary_values_are_accepted | config.rs `ordinary_values_are_accepted` | covered | |
| 6 | unset_knobs_remain_empty | config.rs `unset_knobs_remain_empty` | covered | |
| 7 | a_sub_millisecond_interval_is_accepted | config.rs `a_sub_millisecond_interval_is_accepted` | covered | |

#### JobsConfigJacksonBindingTest (13 cases) - ekbatan-distributed-jobs/src/test/java/io/ekbatan/distributedjobs/config/JobsConfigJacksonBindingTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | defaults_returnsEmptyOptionals | config.rs `defaults_return_nothing` | covered | |
| 2 | builder_setsOptionalDurations | - | n/a | no builder: public fields |
| 3 | builder_treatsNullAsAbsent | config.rs `a_null_is_absent` | covered | null from a config |
| 4 | camel_case_keys_bind_because_that_is_what_the_normalizer_emits | config.rs `camel_case_keys_bind` | covered | |
| 5 | kebab_case_keys_bind_once_the_normalizer_has_folded_them | config.rs `kebab_case_keys_bind` | covered | |
| 6 | unset_knobs_stay_empty | config.rs `unset_knobs_stay_empty` | covered | |
| 7 | an_unknown_property_fails_fast | config.rs `an_unknown_property_fails_fast` | covered | |
| 8 | spring_style_duration_shorthand_is_rejected | config.rs `spring_style_duration_shorthand_is_rejected` | covered | |
| 9 | a_bare_number_is_refused_with_what_it_used_to_mean | `config_ported.rs` `jobs_a_bare_number_is_refused_with_what_it_used_to_mean` | differs | Java: "ekbatan.jobs.polling-interval must be an ISO-8601 duration such as PT10S; a bare number is refused (it used to mean seconds: 10 is PT10S)" (and 3, 0, -5, 1.5 likewise). Rust, written as text: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was '10'"; written as a number: "... such as PT10S (a bare number is refused: is it seconds or millis?), but was 10" |
| 10 | every_form_duration_parse_reads_is_accepted | `config_ported.rs` same name | ported | pt5s, PT0.5S, PT0.0001S, P1D (24h), " PT5S " |
| 11 | a_blank_value_leaves_the_setting_unset | `config_ported.rs` same name | differs | Java: unset. Rust: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was ''" |
| 12 | text_that_is_not_an_iso_duration_names_the_setting | `config_ported.rs` `jobs_text_that_is_not_an_iso_duration_names_the_setting` | differs | the example only. Java: "ekbatan.jobs.shutdown-max-wait must be an ISO-8601 duration such as PT30M, but was '30 minutes'". Rust: "... such as PT10S or PT0.5S, but was '30 minutes'" |
| 13 | the_range_rules_stay_as_they_were | `config_ported.rs` same name | differs | PT0S the same ("ekbatan.jobs.polling_interval must be positive, but was PT0S. ..."). -PT1S: Java "ekbatan.jobs.shutdown-max-wait cannot be negative, but was PT-1S."; Rust "... but was -PT1S." (the text as written) |

#### JobsConfigSchemaTest (7 cases) - ekbatan-distributed-jobs/src/test/java/io/ekbatan/distributedjobs/config/JobsConfigSchemaTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | left_out_there_is_no_schema | config.rs `the_schema_reads_beside_the_other_keys_and_null_is_unset`, `defaults_return_nothing` | covered | |
| 2 | the_builder_sets_it | - | n/a | no builder: a public field |
| 3 | configuration_binds_it | config.rs `the_schema_reads_beside_the_other_keys_and_null_is_unset` | covered | |
| 4 | a_name_within_the_rule_is_kept | `config_ported.rs` same name | ported | orders_jobs, _jobs, a, j0bs_2: kept by the registry builder's `schema()` and read from YAML and TOML |
| 5 | sixty_three_characters_is_the_limit | config.rs `a_schema_outside_the_rule_is_refused_naming_the_key` | covered | 63 kept, 64 refused |
| 6 | a_name_that_breaks_the_rule_is_refused | `config_ported.rs` same name | ported | Orders, "", 1jobs, orders-jobs, orders.jobs, "orders jobs", "jobs;": "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got '<name>'", Java's words, from the registry builder |
| 7 | a_configured_name_that_breaks_the_rule_is_refused | `config_ported.rs` same name | differs | Java's root cause: "schema must be 1 to 63 ...; got 'Orders'". Rust names the setting by its path: "ekbatan.jobs.schema must be 1 to 63 ...; got 'Orders'" |

#### FlywayMigratorTest (10 cases) - ekbatan-flyway/src/test/java/io/ekbatan/flyway/FlywayMigratorTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_detect_native_image_runtime_only | - | n/a | GraalVM native image: Java-only |
| 2 | should_build_the_native_scanner_from_the_locations_the_customizer_left_behind | - | n/a | native image |
| 3 | should_keep_a_resource_provider_the_customizer_supplied | - | n/a | native image |
| 4 | should_not_install_the_native_scanner_outside_a_native_image | - | n/a | native image |
| 5 | should_read_a_filesystem_location_in_a_native_image | `wallet-example/tests/migration_rules.rs` `basics`, `file_names` (4 DBs) | covered | Rust has one folder reader: V and R files read from a folder (`basics`), `notes.txt` beside them not taken for a migration (`file_names`) |
| 6 | should_answer_flyway_when_it_asks_for_a_migrations_conf_file_on_disk | migration_rules.rs `outside_a_transaction` | covered | `V2__conf.sql.conf` with `executeInTransaction=false` read from the disk and applied |
| 7 | should_refuse_a_location_a_native_image_cannot_read | - | n/a | native image; Rust's builder takes folders and embedded files, no `s3:` or other prefixes (docs/FLYWAY-LEDGER.md W5) |
| 8 | should_build_targets_from_sharding_config_in_group_member_order | `migrator_ported.rs` same name | ported | (0,0) "global/eu", (1,0) "mexico/member-0", each with its own primary config |
| 9 | should_fail_when_no_targets_are_configured | `migrator_ported.rs` same name | ported | "at least one migration target is required" |
| 10 | should_reject_blank_locations | ekbatan lib `migration::tests::a_blank_location_is_refused_as_in_javas_flyway_migrator` | covered | "locations cannot contain blank values"; Rust refuses at `migrate()`, Java at `locations(" ")` |

#### FlywayMigratorLogContextTest (6 cases) - ekbatan-flyway/src/test/java/io/ekbatan/flyway/FlywayMigratorLogContextTest.java

Java's MDC keys are Rust's `tracing` span fields `ekbatanShard` and `ekbatanTarget`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_mdc_in_this_test_run_is_a_real_one | - | n/a | checks SLF4J's MDC backend; Rust's tests capture the spans with their own subscriber |
| 2 | puts_the_shard_and_the_target_in_the_mdc_while_the_target_migrates | migration_rules.rs `basics` (the target's span holds shard "0:0"); `migrator_ported.rs` `every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password` | covered | |
| 3 | puts_back_what_the_caller_had_under_the_same_keys_even_when_the_migration_fails | `migrator_ported.rs` same name | ported | a failing target (no server): its two lines carry "1:0 mexico/member-0"; "Stopped at ..." and the caller's next line carry the caller's "caller-shard caller-target" |
| 4 | logs_a_line_before_and_after_each_target_naming_it | migration_rules.rs `basics` | covered | "Migrating {label}" first, "{label} is at version 2 (5 applied)" last |
| 5 | reports_the_version_it_found_when_nothing_was_applied | migration_rules.rs `basics` | covered | "{label} is at version 2 (0 applied)" |
| 6 | logs_a_failure_naming_the_target_and_nothing_from_the_exception | migration_rules.rs `one_target_fails` | covered | the target's last line is exactly "Migrating {label} failed" |

#### VirtualClockTest (9 cases) - ekbatan-test-support/src/test/java/io/ekbatan/testsupport/time/VirtualClockTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | default_clock_returns_real_time | `ekbatan-test-support/src/virtual_clock.rs` `default_clock_returns_real_time` | covered | |
| 2 | pause_freezes_time | virtual_clock.rs `pause_freezes_time` | covered | |
| 3 | pause_at_freezes_at_specific_instant | virtual_clock.rs `pause_at_freezes_at_specific_instant` | covered | |
| 4 | advance_moves_frozen_time_forward | virtual_clock.rs `advance_moves_frozen_time_forward` | covered | |
| 5 | advance_throws_when_not_paused | virtual_clock.rs `advance_throws_when_not_paused` | covered | |
| 6 | resume_from_ticks_forward_from_given_instant | virtual_clock.rs `resume_from_ticks_forward_from_given_instant` | covered | |
| 7 | resume_returns_to_real_time | virtual_clock.rs `resume_returns_to_real_time` | covered | |
| 8 | pause_after_resume_from_freezes_at_offset_time | virtual_clock.rs `pause_after_resume_from_freezes_at_offset_time` | covered | |
| 9 | concurrent_advances_do_not_lose_updates | virtual_clock.rs `concurrent_advances_do_not_lose_updates` | covered | |

#### EventlogSchemaTest (8 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/EventlogSchemaTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | keeps_a_name_that_follows_the_rule | `config_ported.rs` same name | ported | eventlog, orders_eventlog, _x, a, wallet2_eventlog through `with_eventlog_schema` |
| 2 | keeps_a_name_of_63_characters | ekbatan lib `persistence::eventlog::tests::the_name_rule` | covered | |
| 3 | refuses_a_name_with_capitals_naming_the_setting_and_quoting_the_value | eventlog.rs `the_name_rule` | covered | "eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'" |
| 4 | refuses_a_name_that_breaks_the_rule | `config_ported.rs` same name | ported | Orders, orders-log, 1x, "", "orders eventlog", orders.eventlog, "\"orders\"": each ends "; got '<name>'" |
| 5 | refuses_a_name_of_64_characters | eventlog.rs `the_name_rule` | covered | |
| 6 | every_statement_shape_names_the_configured_schema | eventlog.rs `every_backend_renames_but_sqlite` | covered | |
| 7 | the_default_name_returns_the_context_itself | - | n/a | a jOOQ `DSLContext`; Rust has no rendering context to hand back |
| 8 | the_context_it_came_from_and_the_apps_tables_are_untouched | eventlog.rs `only_the_two_tables_are_renamed` | covered | |

#### ConfigDurationsTest (12 cases) - ekbatan-core/src/test/java/io/ekbatan/core/internal/ConfigDurationsTest.java

Java's `ConfigDurations` is one helper every duration setting goes through; Rust has none, so each
case runs through the reader of a setting of the same family: the jobs' (seconds; Java's example
setting `ekbatan.x.wait` is `ekbatan.jobs.shutdown_max_wait` here), a datasource's `idle_timeout`
and `pool_timeout` (milliseconds, path `ekbatan.sharding.groups[0].members[0].configs.primary_config`,
shown as `<ds>` below), the handler time limit (new), and `parse_iso_duration`. All in
`config_ported.rs`, same names, YAML and TOML.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | reads_what_duration_parse_reads | `config_ported.rs` same name | differs | all the same but -PT5S: Java PT-5S; Rust `None` (a `Duration` can't be negative; each reader refuses it) |
| 2 | a_missing_or_blank_value_is_not_set | `config_ported.rs` same name | differs | null: unset in both. "", " ", "\t": Java unset; Rust refused: jobs "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was ''", a datasource "<ds>.idle_timeout must be an ISO-8601 duration such as PT10M" |
| 3 | a_bare_number_says_what_it_used_to_mean_in_seconds | `config_ported.rs` same name | differs | Java: "ekbatan.x.wait must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean seconds: 30 is PT30S)". Rust: "ekbatan.jobs.shutdown_max_wait must be an ISO-8601 duration such as PT10S or PT0.5S, but was '30'" (30, 007, -1, 86400, 2.5, .5, 99999999999999999999) |
| 4 | a_bare_number_says_what_it_used_to_mean_in_milliseconds | `config_ported.rs` same name | ported | "<ds>.idle_timeout must be an ISO-8601 duration such as PT10M; a bare number is refused (it used to mean milliseconds: 600000 is PT10M)" |
| 5 | anything_else_is_refused_with_the_value_written_and_no_bare_number_hint | `config_ported.rs` same name | differs | no bare-number hint in either. Java: "... such as PT30S, but was '<written>'". Rust jobs: "... such as PT10S or PT0.5S, but was '<written>'"; a datasource: "<ds>.idle_timeout must be an ISO-8601 duration such as PT10M", no value (all 15 values) |
| 6 | millis_holds_whole_milliseconds_exactly | `config_ported.rs` same name | differs | PT0.001S, PT10M, P1D the same lengths. PT0S: Java 0; Rust "<ds>: idle_timeout must be more than zero (left out, it is 10 minutes)". -PT1S: Java -1000; Rust "<ds>.idle_timeout cannot be negative" |
| 7 | millis_refuses_a_fraction_of_a_millisecond_rather_than_round_it | `config_ported.rs` same name | differs | Java: "idleTimeout must be a whole number of milliseconds, but was PT0.0001S". Rust keeps 100 us, 1.5 ms, 1 s + 1 ns |
| 8 | millis_refuses_a_duration_too_long_to_count | `config_ported.rs` same name | differs | Java: "idleTimeout is too long to hold in milliseconds, but was PT2777777777777H46M40S". Rust holds 10^16 seconds; no panic |
| 9 | new_millis_refuses_a_bare_number_without_an_old_meaning | `config_ported.rs` same name | differs | Java: "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused". Rust: "<ds>.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" (Rust's pool wait was `connection_timeout` in ms until 2026-12-16) |
| 10 | new_duration_refuses_a_bare_number_without_an_old_meaning | `config_ported.rs` same name | differs | Java: "handlerTimeout must be an ISO-8601 duration such as PT1M; a bare number is refused". Rust: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| 11 | new_duration_reads_and_refuses_everything_else_as_parse_does | `config_ported.rs` same name | differs | " PT0.5S " 500 ms in both. " ": Java unset, Rust refused (row 10's message). "1m": Java "handlerTimeout must be an ISO-8601 duration such as PT1M, but was '1m'", Rust row 10's message, no value |
| 12 | new_millis_reads_and_refuses_everything_else_as_millis_does | `config_ported.rs` same name | differs | " PT5S " 5 s in both. " ": Java unset, Rust "<ds>.pool_timeout must be an ISO-8601 duration such as PT30S". "5s": Java "... but was '5s'", Rust no value. PT0.0005S: Java "poolTimeout must be a whole number of milliseconds, but was PT0.0005S", Rust keeps 500 us |

#### AutoBuilderProcessorTest (3 cases) - ekbatan-annotation-processor/src/test/java/io/ekbatan/core/processor/AutoBuilderProcessorTest.java

Rust's counterpart is `#[model]` in ekbatan-macros. First settled by compile runs of a throwaway
crate outside the repo with Java's three classes; the two refusals are now unit tests of what
`#[model]` writes or refuses (`ekbatan-macros/src/lib.rs`, module `auto_builder_processor_test`,
commit d3164b4; run: `cargo test -p ekbatan-macros`, 13 passed).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | annotating_a_class_that_does_not_extend_model_reports_an_error_instead_of_crashing | `auto_builder_processor_test::annotating_a_class_that_does_not_extend_model_reports_an_error_instead_of_crashing` | ported | a reported error at the struct's name, no panic: "#[model] needs `id = ...`" (the compile run showed it at `NotAModel`) |
| 2 | a_generic_domain_class_gets_its_type_variables_on_the_generated_builder | `auto_builder_processor_test::a_generic_domain_class_gets_its_type_variables_on_the_generated_builder` | differs | Java generates `class BoxBuilder<T>` with `T contents` and `static <T> BoxBuilder<T> box()`. Rust refuses: "error: #[model] needs a struct without generic parameters" |
| 3 | a_non_generic_domain_class_is_generated_exactly_as_before | scratch compile run (`Wallet`: `WalletBuilder::new()` builds); every `#[model]` in the repo (wallet-example's `Wallet`, used by every wallet test run here) | covered | |

#### BaseSingleTableJsonEventPersisterTest (13 cases) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/action/persister/event/single_table_json/BaseSingleTableJsonEventPersisterTest.java

Java runs it on PostgreSQL, MySQL and MariaDB (Pg/Mysql/MariadbSingleTableJsonEventPersisterTest).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_persist_single_event_with_denormalized_action_context | `wallet-example/tests/event_persister_ported.rs` same name (4 DBs) | covered | |
| 2 | should_keep_a_decimals_digits_in_the_stored_json | `wallet-example/tests/exact_event_json.rs` (4 DBs) | covered | 120.50 kept in the row, each handler's copy and the event handed over |
| 3 | should_keep_the_awkward_events_values_exactly | `wallet-example/tests/exact_numbers.rs` (4 DBs) | covered | |
| 4 | should_persist_multiple_events_with_shared_action_context | event_persister_ported.rs same name | covered | |
| 5 | should_persist_sentinel_row_for_zero_events | event_persister_ported.rs same name | covered | |
| 6 | should_persist_mixed_event_types | event_persister_ported.rs same name | covered | |
| 7 | should_reject_different_event_classes_with_same_simple_name | event_persister_ported.rs same name | covered | |
| 8 | should_persist_namespace_on_every_row | event_persister_ported.rs same name | covered | |
| 9 | should_find_events_by_action_id | event_persister_ported.rs same name | covered | |
| 10 | should_reject_null_action_params | event_persister_ported.rs (printed case) | covered | |
| 11 | should_reject_scalar_action_params | event_persister_ported.rs (printed case) | covered | |
| 12 | should_reject_list_action_params | event_persister_ported.rs (printed case) | covered | |
| 13 | should_reject_an_event_that_does_not_serialize_to_a_json_object | event_persister_ported.rs same name | covered | |

#### MysqlSingleTableJsonEventPersisterTest (2 cases of its own) - ekbatan-integration-tests/core-repo/mysql/events/src/test/java/io/ekbatan/core/action/persister/event/single_table_json/MysqlSingleTableJsonEventPersisterTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_store_the_json_exactly_as_written | `exact_event_json.rs` (on_mysql) | covered | |
| 2 | should_refuse_a_payload_that_is_not_json | `exact_event_json.rs` (on_mysql: the text column's JSON_VALID check) | covered | |

#### BaseMaxLifetimeIntegrationTest (1 case) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/test/repository/BaseMaxLifetimeIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_connection_older_than_the_max_lifetime_gives_way_to_a_new_session | `wallet-example/tests/max_lifetime.rs` (4 DBs) | covered | |

#### BasePoolTimeoutIntegrationTest (1 case) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/test/repository/BasePoolTimeoutIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_caller_waits_the_pool_timeout_for_a_connection_and_then_fails | `wallet-example/tests/pool_timeout_ported.rs` same name (4 DBs) | ported | waited 1.00-1.02 s on each: "no database connection: timed out waiting for a connection from the pool after 1s (pool_timeout)". connections.rs had it on PostgreSQL only |

#### PgTimeZoneIntegrationTest (3 cases) - ekbatan-integration-tests/core-repo/pg/repository/src/test/java/io/ekbatan/core/test/repository/PgTimeZoneIntegrationTest.java

Server on Tehran time (+03:30) in both. Java also moves the JVM to Tokyo time; Rust has no JVM
zone, and every session Ekbatan opens is UTC (diesel-async sets it).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones | `time_zone_ported.rs` same name | ported | stored "2026-01-15 12:00:00.123456", read back as written |
| 2 | a_session_takes_the_jvms_zone_not_the_servers | `time_zone_ported.rs` same name | differs | Java: session Asia/Tokyo (the JVM's), minutes from the row to LOCALTIMESTAMP / NOW() / NOW() in UTC 540 / 540 / 0. Rust: Ekbatan's session "UTC" (a plain session "Asia/Tehran"), 0 / 0 / 0; `options=-c TimeZone=Asia/Tokyo` still gives UTC |
| 3 | with_the_jvm_in_utc_the_session_and_its_clock_are_utc | `time_zone_ported.rs` same name | ported | session "UTC", 0 minutes to LOCALTIMESTAMP |

#### MysqlTimeZoneIntegrationTest (3 cases) - ekbatan-integration-tests/core-repo/mysql/repository/src/test/java/io/ekbatan/core/test/repository/MysqlTimeZoneIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones | `time_zone_ported.rs` same name | ported | stored "2026-01-15 12:00:00.123456", read back as written; the server's 210-minute clock read on a plain session |
| 2 | the_database_clock_is_the_servers_until_the_session_runs_in_utc | `time_zone_ported.rs` same name | differs | Java: the pool's session SYSTEM, NOW() 210 minutes off until `sessionVariables=time_zone='+00:00'`. Rust: Ekbatan's session "+00:00" and 0 minutes from the start (a plain session SYSTEM, 210); `sessionVariables` refused ("data_source_properties 'sessionVariables' is not a setting read for MySQL and MariaDB: ..."); Rust's `timezone` gives "+00:00", 0 |
| 3 | server_timezone_stores_ekbatans_values_shifted_by_the_jvms_offset | `time_zone_ported.rs` same name | differs | Java (`serverTimezone=UTC`, JVM on Tokyo): stored "2026-01-15 03:00:00.123456". Rust: `serverTimezone` refused; `timezone=+09:00` still stores "2026-01-15 12:00:00.123456" |

#### MariadbTimeZoneIntegrationTest (3 cases) - ekbatan-integration-tests/core-repo/mariadb/repository/src/test/java/io/ekbatan/core/test/repository/MariadbTimeZoneIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones | `time_zone_ported.rs` same name | ported | as MySQL |
| 2 | the_database_clock_is_the_servers_until_the_session_runs_in_utc | `time_zone_ported.rs` same name | differs | as MySQL |
| 3 | server_timezone_changes_nothing | `time_zone_ported.rs` same name | differs | Java: `serverTimezone` accepted and ignored by MariaDB's driver (session SYSTEM, 210, stored unshifted). Rust: refused; `timezone=+09:00` stores unshifted |

#### MysqlDataSourcePropertiesIntegrationTest (1 case) - ekbatan-integration-tests/core-repo/mysql/repository/src/test/java/io/ekbatan/core/test/repository/MysqlDataSourcePropertiesIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_setting_reaches_the_driver_for_migrations_and_the_application_pool | `data_source_properties_ported.rs` same name (MySQL 8.4) | differs | Java: `sessionVariables` (wait_timeout=1234), `connectionAttributes` and `ha.enableJMX` reach Connector/J for the migration and the pool. Rust: each refused, "data_source_properties '<name>' is not a setting read for MySQL and MariaDB: Ekbatan reads sslmode, sslca, ..., init_command, ..."; Rust's `init_command` "SET SESSION wait_timeout = 1234" gives 1234 in the migrator's session and the app's. Rust has no setting for connection attributes |

#### MariadbDataSourcePropertiesIntegrationTest (2 cases) - ekbatan-integration-tests/core-repo/mariadb/repository/src/test/java/io/ekbatan/core/test/repository/MariadbDataSourcePropertiesIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_setting_reaches_the_driver_for_migrations_and_the_application_pool | `data_source_properties_ported.rs` same name (MariaDB 11.8) | differs | as MySQL: `sessionVariables` refused; `init_command` gives 1234 in both |
| 2 | a_login_plugin_named_in_the_settings_supplies_the_user_and_the_password | - | n/a | MariaDB Connector/J's login plugin (`credentialType`); Rust has none (`credentialType` is refused as not read, seen in the run) |

#### SomeTest (1 case) - ekbatan-integration-tests/core-repo/shared/src/testFixtures/java/io/ekbatan/core/test/model/SomeTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | someTest | - | n/a | asserts 2 == 2; tests nothing of Ekbatan |

#### BaseLocalEventHandlerIntegrationTest (20 cases) - ekbatan-integration-tests/local-event-handler/shared/src/testFixtures/java/io/ekbatan/test/local_event_handler/BaseLocalEventHandlerIntegrationTest.java

Java runs it on PostgreSQL, MySQL and MariaDB.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | happy_path_action_to_dispatch_invokes_every_subscribed_handler | `wallet-example/tests/local_event_handler_ported.rs` same name (4 DBs) | covered | |
| 2 | the_awkward_event_reaches_the_handler_exactly | `exact_numbers.rs` (4 DBs) | covered | |
| 3 | a_time_with_an_offset_is_handed_over_as_the_mapper_reads_it | `event_handling_ported.rs` same name (4 DBs) | ported | stored "2026-03-14T14:00:00+03:30"; an event type holding `DateTime<Utc>` gets 2026-03-14T10:30:00+00:00, one holding `DateTime<FixedOffset>` 2026-03-14T14:00:00+03:30, as Java's two mappers |
| 4 | zero_subscribers_for_event_type_leaves_events_available_for_later_fanout | local_event_handler_ported.rs same name | covered | |
| 5 | flaky_handler_is_retried_until_it_succeeds | local_event_handler_ported.rs same name | covered | |
| 6 | event_past_retention_is_expired_without_invoking_handler | local_event_handler_ported.rs same name | covered | |
| 7 | always_failing_handler_eventually_expires_and_stops_retrying | local_event_handler_ported.rs same name | covered | |
| 8 | an_error_from_one_handler_does_not_discard_the_rest_of_its_batch | local_event_handler_ported.rs same name | covered | |
| 9 | preflight_expiration_handles_multiple_events_in_one_batch | local_event_handler_ported.rs same name | covered | |
| 10 | post_failure_expiration_handles_multiple_events_in_one_batch | local_event_handler_ported.rs same name | covered | |
| 11 | slow_failing_handler_expires_using_post_invocation_time | local_event_handler_ported.rs same name | covered | |
| 12 | widget_handler_chains_into_note_action_and_note_handler_writes_audit_entry | local_event_handler_ported.rs same name | covered | |
| 13 | a_call_past_its_limit_is_recorded_failed_and_its_batch_mates_are_saved | `wallet-example/tests/handler_timeout.rs` `past_its_limit_a_call_is_given_up_and_its_batch_saved` (4 DBs) | covered | |
| 14 | a_handlers_own_longer_limit_wins_over_the_jobs | handler_timeout.rs `a_handlers_own_limit_wins_over_the_jobs` | covered | longer and shorter in one test |
| 15 | a_handlers_own_shorter_limit_wins_over_the_jobs | handler_timeout.rs `a_handlers_own_limit_wins_over_the_jobs` | covered | |
| 16 | with_the_limit_turned_off_the_job_waits_for_a_stuck_call_as_before | handler_timeout.rs `switched_off_the_job_waits_as_before` | covered | |
| 17 | a_later_event_is_handled_while_a_call_that_ignores_interrupts_is_stuck | handler_timeout.rs `in_the_job_loop_a_stuck_handler_holds_back_nothing` | covered | |
| 18 | a_call_past_its_limit_expires_when_its_retry_would_pass_the_retention_window | handler_timeout.rs `a_timed_out_call_past_its_window_expires` | covered | |
| 19 | a_stop_that_interrupts_the_handling_job_still_releases_its_scheduled_task | `event_handling_ported.rs` same name (4 DBs) | differs | Java: `stop()` interrupts the run; the scheduled task's row is released (picked false, picked_by NULL, last_success set). Rust: `stop()` waits `shutdown_max_wait` (2.00 s here), then cancels the run ("Interrupting executor service threads for shutdown." logged; no "Failed while completing execution"); the row stays claimed (picked true, picked_by set, last_success NULL) until another instance revives it after the dead-run window, as docs/reference/jobs/distributed-jobs.md says |
| 20 | a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task | `event_handling_ported.rs` same name (PostgreSQL, MySQL, MariaDB) | differs | as row 19, and the cut-short round delivered 0 events (Java: 1). On SQLite the round's write lock kept the job registry from registering its job ("JobRegistry.start() completed but 1 of 1 job(s) were not registered"), so the case can't start there |

#### MysqlLocalEventHandlerIntegrationTest (2 cases of its own) - ekbatan-integration-tests/local-event-handler/mysql/src/test/java/io/ekbatan/test/local_event_handler_mysql/MysqlLocalEventHandlerIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_deposit_keeps_its_decimals_from_the_action_to_the_handler | `exact_event_json.rs` (4 DBs) | covered | the handler is given 120.50 |
| 2 | a_notification_payload_that_is_not_json_is_refused | `event_handling_ported.rs` same name (4 DBs) | ported | MySQL: "ERROR 3819 (HY000): Check constraint 'event_notifications_chk_2' is violated."; MariaDB: "ERROR 4025 (23000): CONSTRAINT `event_notifications.payload` failed ..."; PostgreSQL: "invalid input syntax for type json". SQLite takes it (a TEXT column with no check; Ekbatan writes only JSON there) |

#### BaseEventlogSchemaIntegrationTest (4 cases) - ekbatan-integration-tests/local-event-handler/shared/src/testFixtures/java/io/ekbatan/test/local_event_handler/BaseEventlogSchemaIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_event_is_written_fanned_out_and_handled_under_the_configured_name | `wallet-example/tests/eventlog_schema.rs` (4 DBs) | covered | |
| 2 | a_rolled_back_action_leaves_no_event_under_the_configured_name | eventlog_schema.rs (4 DBs) | covered | |
| 3 | two_apps_with_their_own_names_do_not_see_each_others_events | `event_handling_ported.rs` same name (PostgreSQL, MySQL, MariaDB); eventlog_schema.rs `two_apps_on_one_mysql_server_keep_their_own_events`, `..._mariadb_...` | ported | SQLite has one file per app: n/a there |
| 4 | the_failure_and_expiry_updates_reach_the_configured_name | `event_handling_ported.rs` same name (4 DBs) | ported | FAILED with 1 attempt, EXPIRED with 2; the preflight expiry keeps 2; `find_due` empty; the handler not called. SQLite: on the file's plain tables |

#### BaseJobsSchemaIntegrationTest (6 cases) - ekbatan-integration-tests/local-event-handler/shared/src/testFixtures/java/io/ekbatan/test/local_event_handler/BaseJobsSchemaIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | without_the_setting_the_second_services_event_jobs_never_run | `wallet-example/tests/jobs_schema.rs` same name | covered | |
| 2 | with_the_setting_each_service_runs_its_own_event_jobs | jobs_schema.rs same name | covered | |
| 3 | without_the_setting_one_service_deletes_the_other_services_job | jobs_schema.rs same name | covered | |
| 4 | with_the_setting_no_service_deletes_the_other_services_job | jobs_schema.rs same name | covered | |
| 5 | a_table_only_under_a_named_schema_needs_the_setting | jobs_schema.rs same name | covered | |
| 6 | a_name_that_breaks_the_rule_is_refused | jobs_schema.rs same name | covered | |

#### JobRegistryIntegrationTest (6 cases) - ekbatan-integration-tests/distributed-jobs-pg/src/test/java/io/ekbatan/test/distributed_jobs_pg/JobRegistryIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | start_failsLoudly_whenTheSchedulerCouldNotRegisterItsJobs | `wallet-example/tests/distributed_jobs.rs` `start_fails_when_a_job_got_no_row` (4 DBs) | covered | a pool that may only read: start() fails naming the job |
| 2 | start_succeeds_whenTheJobsRegisterNormally | distributed_jobs.rs `one_instance_runs_its_job_on_schedule` | covered | |
| 3 | start_succeeds_whenAJobsScheduleIsDisabled | distributed_jobs.rs `a_disabled_job_writes_no_row_and_start_does_not_mind` | covered | |
| 4 | singleInstance_runsRegisteredJobOnSchedule | distributed_jobs.rs `one_instance_runs_its_job_on_schedule` | covered | |
| 5 | multipleInstances_runJobOncePerSlot | distributed_jobs.rs `two_instances_run_each_slot_once` | covered | |
| 6 | customizeScheduler_runsLastAndCanOverrideEkbatanDefaults | distributed_jobs.rs `the_customizer_runs_last_and_its_override_wins` | covered | |

#### MysqlJobRegistryIntegrationTest (3 cases) - ekbatan-integration-tests/distributed-jobs-mysql/src/test/java/io/ekbatan/test/distributed_jobs_mysql/MysqlJobRegistryIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_runs_times_are_saved_as_utc_whatever_the_jvm_zone | `time_zone_ported.rs` same name (server on Tehran time; 4 DBs) | ported | last_success between before and after; execution_time - last_success exactly 1 h |
| 2 | a_job_runs_and_is_rescheduled_in_the_year_2500 | distributed_jobs.rs `a_clock_given_through_the_customizer_runs_the_scheduler_past_2038` | covered | |
| 3 | a_cron_pattern_with_no_next_time_still_gets_its_row | `time_zone_ported.rs` same name (4 DBs) | ported | "0 0 0 30 2 *": the row's next time is db-scheduler's NEVER, 2500-01-01T12:00:00Z |

#### MariadbJobRegistryIntegrationTest (3 cases) - ekbatan-integration-tests/distributed-jobs-mariadb/src/test/java/io/ekbatan/test/distributed_jobs_mariadb/MariadbJobRegistryIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_runs_times_are_saved_as_utc_whatever_the_jvm_zone | `time_zone_ported.rs` same name | ported | as MySQL |
| 2 | a_job_runs_and_is_rescheduled_in_the_year_2500 | distributed_jobs.rs `a_clock_given_through_the_customizer_runs_the_scheduler_past_2038` | covered | |
| 3 | a_cron_pattern_with_no_next_time_still_gets_its_row | `time_zone_ported.rs` same name | ported | as MySQL |

#### ShardedWalletIntegrationTest (12 cases) - ekbatan-integration-tests/postgres-sharded/src/test/java/io/ekbatan/test/postgres_sharded/wallet/action/ShardedWalletIntegrationTest.java

All in `wallet-example/tests/sharded_wallet_ported.rs`, same names, 4 DBs (GLOBAL (0,0) and
MEXICO (1,0); AUSTRALIA (2,0) has no database and falls back to the default).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | single_shard_action_persists_wallet_to_correct_shard | sharded_wallet_ported.rs same name | ported | |
| 2 | wallets_are_isolated_between_shards | same name | ported | |
| 3 | single_shard_action_events_on_correct_shard | same name | ported | |
| 4 | cross_shard_action_throws_by_default | same name | ported | `Error::CrossShard` |
| 5 | cross_shard_action_throws_with_explicit_disallow | same name | ported | |
| 6 | cross_shard_action_no_data_persisted_when_rejected | same name | ported | |
| 7 | cross_shard_action_allowed_persists_data_and_events_correctly | same name | ported | |
| 8 | cross_shard_partial_commit_keeps_committed_shard_and_rolls_back_the_failing_one | same name | ported | `Error::StaleRecord`; GLOBAL +1 wallet, MEXICO unchanged |
| 9 | unregistered_shard_wallet_persisted_to_default_shard | same name | ported | |
| 10 | unregistered_shard_wallet_findable_alongside_registered_shards | same name | ported | |
| 11 | unregistered_shard_wallet_action_events_on_default_shard | same name | ported | |
| 12 | unregistered_shard_wallets_coexist_with_default_shard_wallets | same name | ported | |

#### SimpleWalletIntegrationTest (4 cases) - ekbatan-integration-tests/postgres-simple/src/test/java/io/ekbatan/test/postgres_simple/wallet/action/SimpleWalletIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | create_action_persists_wallet_and_emits_created_event | `sharded_wallet_ported.rs` same name (4 DBs) | ported | the example's actions on the GLOBAL shard alone |
| 2 | deposit_action_updates_balance_and_emits_deposited_event | same name | ported | |
| 3 | close_action_transitions_state_and_emits_closed_event | same name | ported | |
| 4 | each_action_writes_one_row_per_event | same name | ported | |

#### FlywayMigratorConnectionIntegrationTest (7 cases) - ekbatan-integration-tests/postgres-sharded/src/test/java/io/ekbatan/test/postgres_sharded/FlywayMigratorConnectionIntegrationTest.java

`migrator_ported.rs` runs on a PostgreSQL 17 of its own, whose log it reads to count refused logins.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_driver_named_in_the_config_is_the_one_a_migration_connects_through | - | n/a | Rust has no driver-class setting: the dialect picks the driver crate, and no URL is refused for want of a Flyway plugin |
| 2 | the_url_overload_connects_the_same_way | - | n/a | no URL overload and no driver registry: `Migrator::migrate` takes the `DataSourceConfig` |
| 3 | the_url_overload_refuses_a_url_that_carries_a_password | `migrator_ported.rs` same name | ported | the password in the config's URL: refused before connecting (no refused login in the server's log, no connection): "The URL carries the login password (its 'password' setting). Set password instead: a URL is logged and repeated where user names and secrets must never be. The URL is not repeated here." |
| 4 | driver_settings_reach_both_migrations_and_the_application_pool | `wallet-example/tests/driver_properties.rs` (on_postgres, step 1, YAML and TOML) | covered | `application_name` reaches the migrator's session and the app's; pgjdbc's name `ApplicationName` is refused as not read |
| 5 | a_migration_leaves_no_connection_open | `migrator_ported.rs` same name | ported | no client connection left in pg_stat_activity |
| 6 | a_refused_login_fails_at_the_first_attempt_and_says_why | `migrator_ported.rs` same name | ported | 34 ms; exactly 1 refused login in the server's log; "no database connection: db error: FATAL: password authentication failed for user "app""; the password shown nowhere |
| 7 | flyway_connect_retries_still_apply | - | n/a | Rust's migrator has no `connectRetries` (docs/FLYWAY-LEDGER.md S35); a refused login is tried once (row 6) |

#### FlywayMigratorLogsIntegrationTest (4 cases) - ekbatan-integration-tests/postgres-sharded/src/test/java/io/ekbatan/test/postgres_sharded/FlywayMigratorLogsIntegrationTest.java

Rust: every `tracing` line from every crate at every level, with its fields and its spans', is
searched. Lines written through the `log` crate (tokio-postgres's) are not seen: that needs a
dependency wallet-example doesn't have.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password | `migrator_ported.rs` same name | differs | the same: each applied migration's line carried "0:0 global/member-0" (2) then "1:0 mexico/member-0" (2); "Migrating global/member-0 (0:0)", "global/member-0 (0:0) is at version 2 (2 applied)", the same for mexico; every line of the migrator's in its target's span, none after; no password in the 56 lines (DEBUG, INFO). Differs: Java's log has "Database: jdbc:postgresql:..." and Hikari's lines; Rust's is "Database: postgres://******** (PostgreSQL 17.12)" (FLYWAY-LEDGER W2) and there is no Hikari; Java's driver secret (`sslpassword`) can't be set in Rust (row 4) |
| 2 | a_refused_login_neither_logs_nor_throws_the_password_it_tried | `migrator_ported.rs` same name | ported | ERROR "Migrating global/member-0 (0:0) failed", ERROR "Stopped at global/member-0 (0:0); already migrated: []"; the wrong password in no line and no error |
| 3 | a_missing_username_is_warned_about_without_repeating_the_url | `migrator_ported.rs` same name | ported | one WARN "No username is configured: the driver logs in as PGUSER, or as the operating-system user"; no URL, no password |
| 4 | the_application_pool_logs_neither_the_password_nor_a_driver_secret | `migrator_ported.rs` same name | differs | Java: Hikari's DEBUG dump of its configuration is captured and holds neither secret. Rust: the pool logs 0 lines starting, lending and closing (no dump), so none holds the password; `sslpassword` among the settings is refused before anything, without its value: "data_source_properties 'sslpassword' is not a setting read for PostgreSQL: Ekbatan reads sslmode, sslrootcert, sslcert, sslkey, ..." |

#### DataSourcePropertiesCertificateLoginIntegrationTest (5 cases) - ekbatan-integration-tests/postgres-sharded/src/test/java/io/ekbatan/test/postgres_sharded/DataSourcePropertiesCertificateLoginIntegrationTest.java

`certificate_login_ported.rs`: a PostgreSQL 17 whose `pg_hba.conf` allows only `hostssl ... cert`;
the CA, server and client certificates made fresh in its container. Rust reads no encrypted
client key (docs/DB-CONFIG-LEDGER.md C29: it needs a new crate, which needs the user).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | a_certificate_login_with_an_encrypted_key_works_for_migrations_and_the_application_pool | `certificate_login_ported.rs` same name | differs | Java logs in with the encrypted key, opened by `sslpassword`. Rust refuses `sslpassword`: "data_source_properties 'sslpassword' is not a setting read for PostgreSQL: ...". The same certificate with the key unencrypted logs in with no password: the migration's login orders_app, TLS true, client DN "/CN=orders_app"; the pool's login orders_app, TLS true. The key password in no line |
| 2 | without_the_key_password_the_login_fails | `certificate_login_ported.rs` same name | differs | Java: "Could not read password for SSL key file". Rust: "data_source_properties 'sslkey' can't be read as PEM" |
| 3 | a_wrong_key_password_fails_and_is_never_repeated | `certificate_login_ported.rs` same name | differs | Java: "Could not decrypt SSL key file", not repeating it. Rust: `sslpassword` refused before connecting (row 1's message), not repeating it |
| 4 | the_key_password_in_the_url_is_refused_before_anything_connects | `certificate_login_ported.rs` same name | differs | the pointer only. Java: "... 'sslpassword' setting ... data-source-properties". Rust: "The URL carries a secret (its 'sslpassword' setting). Remove it: a URL is logged and repeated where user names and secrets must never be. The URL is not repeated here." Neither repeats the password or the key's path; Rust's migrator refuses it too |
| 5 | this_server_accepts_no_login_but_a_certificate | `certificate_login_ported.rs` same name | ported | "no database connection: db error: FATAL: no pg_hba.conf entry for host "172.17.0.1", user "orders_app", database "orders", no encryption" |

#### Counts

| status | cases |
| --- | --- |
| covered | 110 |
| ported | 56 |
| n/a | 26 |
| differs | 38 |
| total | 230 |

#### Commands and results

Each with `export CARGO_TARGET_DIR=<audit target>/wt-java-tests-target-events CARGO_INCREMENTAL=0`,
in the worktree; database files one at a time.

New files:

| command | result |
| --- | --- |
| `cargo test -p wallet-example --test sharded_wallet_ported -- --nocapture --test-threads=1` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test time_zone_ported -- --nocapture --test-threads=1` | 4 passed, 0 failed |
| `TZ=Asia/Tokyo cargo test -p wallet-example --test time_zone_ported -- --nocapture --test-threads=1` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test event_handling_ported -- --nocapture --test-threads=1` | 8 passed, 0 failed (two earlier runs failed while writing it: 6, then 1; fixed in the test) |
| `cargo test -p wallet-example --test config_ported` | 31 passed, 0 failed (the first run: 1 failed, my PT0S expectation; fixed in the test) |
| `cargo test -p ekbatan-action-event --test action_event_ported -- --nocapture --test-threads=1` | 2 passed, 0 failed (first run: 1 failed, "1E-7" comes back "1e-7"; pinned) |
| `cargo test -p wallet-example --test migrator_ported -- --nocapture --test-threads=1` | 4 passed, 0 failed (first run: 1 failed, my Database-line expectation; fixed) |
| `cargo test -p wallet-example --test certificate_login_ported -- --nocapture --test-threads=1` | 1 passed, 0 failed |
| `cargo test -p wallet-example --test data_source_properties_ported -- --nocapture --test-threads=1` | 2 passed, 0 failed |
| `cargo test -p wallet-example --test pool_timeout_ported -- --nocapture --test-threads=1` | 4 passed, 0 failed |
| AutoBuilder scratch crate (`events-work/autobuilder`): `cargo build --offline`, three times | NotAModel: exit 101, "#[model] needs `id = ...`"; Box<T>: exit 101, "#[model] needs a struct without generic parameters"; Wallet: exit 0 |

Existing tests the "covered" rows rest on:

| command | result |
| --- | --- |
| `cargo test -p ekbatan --lib -- distributed_jobs local_event_handler persistence::eventlog` | 72 passed, 0 failed, 1 ignored |
| `cargo test -p ekbatan --lib -- migration::tests` | 2 passed, 0 failed |
| `cargo test -p ekbatan --test config` | 36 passed, 0 failed |
| `cargo test -p db-scheduler -- customization` | 9 passed, 0 failed |
| `cargo test -p ekbatan-test-support --lib -- virtual_clock` | 9 passed, 0 failed |
| `cargo test -p ekbatan-macros` | 11 passed, 0 failed (doc tests: 2 ignored) |
| `cargo test -p ekbatan-action-event --features avro,protobuf` | all passed: lib 4, avro 11, docs_examples 4, exact_numbers 9, json 10, protobuf 3, robustness 8, tree_to_value 5, doc test 1 |
| `cargo test -p wallet-example --test event_persister_ported` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test local_event_handler_ported` | 5 passed, 0 failed |
| `cargo test -p wallet-example --test handler_timeout` | 6 passed, 0 failed |
| `cargo test -p wallet-example --test exact_numbers` | 5 passed, 0 failed |
| `cargo test -p wallet-example --test exact_event_json` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test eventlog_schema` | 11 passed, 0 failed |
| `cargo test -p wallet-example --test jobs_schema` | 5 passed, 0 failed |
| `cargo test -p wallet-example --test distributed_jobs` | 5 passed, 0 failed |
| `cargo test -p wallet-example --test max_lifetime` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test migration_rules` | 4 passed, 0 failed |
| `cargo test -p wallet-example --test driver_properties` | 6 passed, 0 failed |

Before each commit: `cargo fmt --all`, then clippy on my own targets only
(`cargo clippy -p wallet-example --lib --test <file> -- -D warnings`, and
`cargo clippy -p ekbatan-action-event --test action_event_ported -- -D warnings`): clean.

#### Left

Nothing in this suite. The AutoBuilder case 3 rests on every `#[model]` in the repo compiling (and
on a compile run outside it); cases 1 and 2 are unit tests of `#[model]` since d3164b4. Not built
in Rust, so pinned as refusals: an encrypted client key (C29), connection attributes on MySQL, a
login plugin.


### DI, the Debezium transforms and the event pipeline


Rust has no DI modules (the user's decision: Python and Rust get code and a config file only),
and Java's Debezium transforms run in Kafka Connect, not in an app. So most of these cases are
Java's alone. A case is settled here when it checks something Rust has too: a rule of Rust's
config-file reader (a key spelling, a duration rule, a default, a refusal), a layout read from a
file, a behaviour of the core reached through DI, or a message shape Rust's
`ekbatan-action-event` readers must read.

Files named short below:
- `di_rules_ported.rs`: wallet-example/tests/di_rules_ported.rs (mine, new; no database)
- `config.rs`: ekbatan/tests/config.rs
- `jobs config unit`: the tests in ekbatan/src/distributed_jobs/config.rs
- `handler config unit`: the tests in ekbatan/src/local_event_handler/config.rs
- `registry unit`: the tests in ekbatan/src/distributed_jobs/registry/tests.rs

Java's trees hold a JDBC URL under `jdbcUrl`; Rust's port of each case writes `url:
postgres://...`, Rust's only form (a `jdbcUrl` key is refused, `config.rs`
`javas_jdbc_url_key_is_refused_in_every_spelling_and_format`). Rust's messages name a key by its
path in snake_case (`ekbatan.sharding.groups[0].members[0].configs.primary_config.idle_timeout`),
Java's by the field (`idleTimeout`); that alone is not counted as a difference. "differs" means
the same input gives another outcome or tells something else.

#### EkbatanCoreConfigurationTest (41 cases) - ekbatan-di/spring/autoconfigure/src/test/java/io/ekbatan/spring/EkbatanCoreConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | aUrlCarryingAPasswordFailsTheContextWithoutEverPrintingIt | `di_rules_ported.rs` `a_url_carrying_a_password_fails_without_ever_printing_it` | ported | "...primary_config.url: The URL carries the login password (its 'password' setting). Set password instead: ... The URL is not repeated here."; neither the message nor the error's debug form holds the password |
| 2 | shouldBuildShardingConfigBeanFromProperties | `di_rules_ported.rs` `should_build_sharding_config_bean_from_properties` | ported | the layout (group, named member, URL, pool 20, PostgreSQL); the beans are DI's. Also `config.rs` `javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts` (ran) |
| 3 | shouldAcceptAllKebabCaseShardingKeys | `di_rules_ported.rs` `should_accept_all_kebab_case_sharding_keys` | ported | the config is held as `primaryConfig` |
| 4 | shouldReadDriverSettingsUnderTheCamelCaseKey | `di_rules_ported.rs` `should_read_driver_settings_under_the_camel_case_key` | differs | Java keeps pgjdbc's `ApplicationName`, `ha.enableJMX`, `keyStorePassword`. Rust refuses each when the file is read: "invalid configuration: ekbatan.sharding.groups[0].members[0].configs.primary_config: data_source_properties 'ApplicationName' is not a setting read for PostgreSQL: Ekbatan reads sslmode, sslrootcert, sslcert, sslkey, statement-cache-capacity, application_name, options, connect_timeout, and tokio-postgres (the driver) reads libpq's names, such as target_session_attrs and keepalives. Names are case-sensitive." (Rust's driver reads libpq's names). libpq's names under `dataSourceProperties` read as written |
| 5 | shouldKeepDriverSettingNamesExactlyAsWritten | `di_rules_ported.rs` `should_keep_driver_setting_names_exactly_as_written` | differs | Java keeps all eight names and fills `${EKBATAN_TEST_KEY_PASSWORD:k3y-from-default}`. Rust refuses each of the eight (pgjdbc's) as in 4, and Spring's placeholder form: "...data_source_properties.application_name uses ${EKBATAN_TEST_KEY_PASSWORD:...}, Spring's form, which is not read here: write ${EKBATAN_TEST_KEY_PASSWORD:-...} for a value to use when EKBATAN_TEST_KEY_PASSWORD is unset or empty, as the shell and Docker Compose read it" (the fallback not shown). The rule holds with names Rust's drivers read: `application_name`, kebab `statement-cache-capacity`, `options`, SQLite's `Cache_Size` kept exactly; `${APP_NAME:-orders}` fills a value; no password stays `None` |
| 6 | shouldAcceptMixedKebabAndCamelCaseShardingKeys | `di_rules_ported.rs` `should_accept_mixed_kebab_and_camel_case_sharding_keys` | ported | |
| 7 | actionsShouldNotBeSpringBeansAndShouldBeRegisteredAsSingletons | - | n/a | Spring's classpath scan and bean factory; a Rust app registers its actions in code |
| 8 | shouldFailFastWhenShardingPrefixIsAbsent | `di_rules_ported.rs` `should_fail_fast_when_sharding_prefix_is_absent` | differs | Java: startup fails naming `ekbatan.sharding`. Rust: a tree with no `ekbatan` section is refused, "invalid configuration: the config has no ekbatan section"; with `ekbatan` but no `sharding` it reads, `sharding` is `None` and the app decides (DB-CONFIG-LEDGER C53, kept) |
| 9 | returnsDefaults_whenSubtreeAbsent | `jobs config unit` `defaults_return_nothing`, `unset_knobs_remain_empty` | covered | [JobsConfigBinding] |
| 10 | bindsKebabCaseKeysWithIso8601Durations | `jobs config unit` `kebab_case_keys_bind` | covered | [JobsConfigBinding] PT5S, PT3S, PT30S |
| 11 | bindsCamelCaseKeys | `jobs config unit` `camel_case_keys_bind` | covered | [JobsConfigBinding] |
| 12 | bindsMixedKebabAndCamelCaseKeys | `jobs config unit` `the_section_reads_with_kebab_keys_and_refuses_bare_numbers` | covered | [JobsConfigBinding] `polling-interval` beside `shutdownMaxWait` |
| 13 | failsOnUnknownProperty | `jobs config unit` `an_unknown_property_fails_fast` | covered | [JobsConfigBinding] Java "Failed to bind 'ekbatan.jobs'"; Rust's refusal names the key `notARealField` |
| 14 | bindsTheSchemaKey | `jobs config unit` `the_schema_reads_beside_the_other_keys_and_null_is_unset` | covered | [JobsConfigBinding] |
| 15 | refusesASchemaBreakingTheRule | `jobs config unit` `a_schema_outside_the_rule_is_refused_naming_the_key`, `the_code_path_message_has_no_key` | covered | [JobsConfigBinding] Java "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'"; Rust from a file "ekbatan.jobs.schema must be ...; got 'Orders'", from code Java's words |
| 16 | returnsDefaults_whenSubtreeAbsent | `di_rules_ported.rs` `local_event_handler_config_binding::returns_defaults_when_subtree_absent` | ported | [LocalEventHandlerConfigBinding] left out or empty: nothing set, handling off |
| 17 | bindsTheHandlerTimeLimitInEitherSpelling | `di_rules_ported.rs` `local_event_handler_config_binding::binds_the_handler_time_limit_in_either_spelling` | ported | [LocalEventHandlerConfigBinding] the section named `local-event-handler` and `localEventHandler`; leaf spellings also `handler config unit` `the_handler_time_limit_reads` (ran) |
| 18 | bindsFlatAndNestedKnobs | `di_rules_ported.rs` `local_event_handler_config_binding::binds_flat_and_nested_knobs` | ported | [LocalEventHandlerConfigBinding] PT0.2S, "100", PT0.15S, `handling.enabled` "true" |
| 19 | bindsCamelCaseKeys | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_case_keys` | ported | [LocalEventHandlerConfigBinding] |
| 20 | bindsCamelCasedParentSegment | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment` | ported | [LocalEventHandlerConfigBinding] |
| 21 | bindsCamelCasedParentSegmentWithKebabLeaves | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment_with_kebab_leaves` | ported | [LocalEventHandlerConfigBinding] |
| 22 | failsOnUnknownProperty | `di_rules_ported.rs` `local_event_handler_config_binding::fails_on_unknown_property` | ported | [LocalEventHandlerConfigBinding] Java "Failed to bind 'ekbatan.local-event-handler'"; Rust "ekbatan.local_event_handler.not_a_real_field means nothing here; known keys: fanout_poll_delay, fanout_batch_size, handling_poll_delay, handling_batch_size, handling_max_backoff_cap, handling_retention_window, handling_handler_timeout, handling_handler_timeout_enabled, handling" |
| 23 | the_pool_timeouts_read_iso_8601_as_milliseconds | `config.rs` `a_datasources_timeouts_are_iso_8601_durations_in_every_format` | covered | [DurationsAreIso8601] idle PT10M, leak PT1M; Rust holds a `Duration`, not milliseconds |
| 24 | a_bare_pool_timeout_fails_startup_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] `idleTimeout` 600000: Java's words after Rust's path. `leak-detection-threshold` 600000: Java "...(it used to mean milliseconds: 600000 is PT10M)"; Rust "...primary_config.leak_detection_threshold must be an ISO-8601 duration such as PT30S, or PT0S for off; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)": Rust's hint is a fixed example per setting, not the number written |
| 25 | the_pool_timeout_reads_iso_8601_in_either_spelling_and_is_30_seconds_when_left_out | `config.rs` `a_datasources_timeouts_are_iso_8601_durations_in_every_format`; ekbatan/tests/data_source_config_ported.rs `a_pool_timeout_left_out_is_ekbatans_own_30_seconds` | differs | [DurationsAreIso8601] spellings read as Java's. Left out: Java's config holds 30000; Rust's holds `None` and the pool waits 30 seconds (run: see the end) |
| 26 | a_bare_pool_timeout_fails_startup_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] Java "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused" (it never took a number); Rust "...primary_config.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" |
| 27 | hikaris_connection_timeout_fails_startup_with_a_pointer_to_the_pool_timeout | `config.rs` `the_old_connection_timeout_key_is_refused_naming_pool_timeout` | covered | [DurationsAreIso8601] all three spellings, in YAML, TOML and JSON. Java "connectionTimeout is HikariCP's name for this setting; write poolTimeout (pool-timeout) instead"; Rust "...primary_config.connectionTimeout means nothing here; rename it to pool_timeout, the wait for a connection from the pool" |
| 28 | the_max_lifetime_reads_iso_8601_in_either_spelling_and_is_30_minutes_when_left_out | `config.rs` `a_datasources_max_lifetime_is_read_in_every_spelling_and_format`; ekbatan/tests/data_source_config_ported.rs `a_max_lifetime_left_out_is_30_minutes` | differs | [DurationsAreIso8601] spellings read as Java's. Left out: Java's config holds 1800000; Rust's holds `None` (run), and the pool applies 30 minutes (`persistence/connect.rs` `MAX_LIFETIME`, `config.max_lifetime.unwrap_or(MAX_LIFETIME)`: read, not run, as a run would take 30 minutes) |
| 29 | a_bare_max_lifetime_fails_startup_without_an_old_unit | `config.rs` `a_max_lifetime_refuses_numbers_other_text_and_zero` | covered | [DurationsAreIso8601] "...max_lifetime must be an ISO-8601 duration such as PT30M; a bare number is refused", Java's words after the path |
| 30 | a_max_lifetime_under_30_seconds_fails_startup_rather_than_turning_into_30_minutes | `di_rules_ported.rs` `durations_are_iso8601::a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes` | differs | [DurationsAreIso8601] Java "maxLifetime must be at least 30 seconds (PT30S); HikariCP replaces anything shorter with 30 minutes"; Rust reads PT10S as 10 seconds (no HikariCP; DB-CONFIG-LEDGER C14) |
| 31 | a_unit_suffix_is_refused_without_the_bare_number_hint | `di_rules_ported.rs` `durations_are_iso8601::a_unit_suffix_is_refused_without_the_bare_number_hint` | differs | [DurationsAreIso8601] Java "idleTimeout must be an ISO-8601 duration such as PT10M, but was '5s'"; Rust "...primary_config.idle_timeout must be an ISO-8601 duration such as PT10M": Rust never shows the value. Neither gives the bare-number hint |
| 32 | a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] Java, all seven keys, "10" or 10: "<key> must be an ISO-8601 duration ...; a bare number is refused (it used to mean seconds: 10 is PT10S)". Rust, jobs, "10": "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was '10'"; jobs, 10: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S (a bare number is refused: is it seconds or millis?), but was 10"; the event handler's four, either: "ekbatan.local_event_handler.fanout_poll_delay must be a positive ISO-8601 duration such as PT1S" |
| 33 | a_bare_handler_timeout_is_refused_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_handler_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] Java "ekbatan.local-event-handler.handling-handler-timeout must be an ISO-8601 duration such as PT1M; a bare number is refused"; Rust, "60" or 60: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| 34 | the_local_event_handler_durations_read_iso_8601 | `di_rules_ported.rs` `durations_are_iso8601::the_local_event_handler_durations_read_iso_8601` | ported | [DurationsAreIso8601] PT5M, P7D, PT0.5S |
| 35 | the_key_reaches_the_registry_in_either_spelling | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] three spellings; the registry built from the layout names it |
| 36 | the_registry_names_eventlog_when_the_key_is_left_out | `di_rules_ported.rs` `eventlog_schema_setting::the_registry_names_eventlog_when_the_key_is_left_out` | ported | [EventlogSchemaSetting] |
| 37 | a_name_breaking_the_rule_fails_startup_saying_why | `config.rs` `the_event_tables_schema_is_refused_outside_the_name_rule` | covered | [EventlogSchemaSetting] Java "eventlogSchema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'"; Rust "invalid configuration: ekbatan.sharding: eventlog_schema must be ...; got 'Orders'" |
| 38 | a_snake_case_key_fails_startup_like_every_other_key | `di_rules_ported.rs` `eventlog_schema_setting::a_snake_case_key_is_refused_like_every_other_key` | differs | [EventlogSchemaSetting] Java's Spring module refuses `eventlog_schema`; Rust reads it (snake_case is Rust's default spelling, EKB-0162..0168): layout and registry "orders_eventlog" |
| 39 | the_apps_own_sharding_config_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] Rust has no beans: a layout changed in code after loading wins over the file (registry "billing_eventlog") |
| 40 | the_apps_own_registry_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] `registry.with_eventlog_schema("payments_eventlog")` wins |
| 41 | the_key_reads_from_a_real_application_properties | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] real YAML, TOML and JSON files (Rust has no .properties) |

#### EkbatanCoreConfigurationTest (57 cases) - ekbatan-di/quarkus/runtime/src/test/java/io/ekbatan/quarkus/runtime/EkbatanCoreConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | readsDriverSettingsUnderTheCamelCaseKey | `di_rules_ported.rs` `should_read_driver_settings_under_the_camel_case_key` | differs | as Spring's 4 |
| 2 | keepsDriverSettingNamesExactlyAsWritten | `di_rules_ported.rs` `should_keep_driver_setting_names_exactly_as_written` | differs | as Spring's 5 (Quarkus's `sslpassword` is plain text `k3y-pass`: refused here as not libpq's) |
| 3 | bindsAllCamelCaseKeys | `di_rules_ported.rs` `casing::binds_all_camel_case_keys` | ported | [Casing] |
| 4 | bindsAllKebabCaseKeys | `di_rules_ported.rs` `casing::binds_all_kebab_case_keys` | ported | [Casing] |
| 5 | bindsMixedCamelAndKebabCaseInSameTree | `di_rules_ported.rs` `casing::binds_mixed_camel_and_kebab_case_in_same_tree` | ported | [Casing] |
| 6 | optionalDataSourceFields_areEmpty_whenAbsent | `di_rules_ported.rs` `optional_fields::optional_data_source_fields_are_empty_when_absent` | ported | [OptionalFields] `driverClassName` has no twin: the URL's scheme picks the driver |
| 7 | optionalDataSourceFields_areBound_whenPresent | `di_rules_ported.rs` `optional_fields::optional_data_source_fields_are_bound_when_present` | ported | [OptionalFields] minimumIdle "2", PT10M, PT1M; Java's `driverClassName` is refused as any unknown key (`config.rs` `javas_driver_class_name_is_refused_as_any_unknown_key`, ran) |
| 8 | optionalMemberName_isEmpty_whenAbsent | `di_rules_ported.rs` `optional_fields::optional_member_name_is_empty_when_absent` | ported | [OptionalFields] |
| 9 | optionalMemberName_isBound_whenPresent | `di_rules_ported.rs` `optional_fields::optional_member_name_is_bound_when_present` | ported | [OptionalFields] |
| 10 | bindsMultipleNamedConfigsForOneMember | `di_rules_ported.rs` `topology::binds_multiple_named_configs_for_one_member` | ported | [Topology] |
| 11 | bindsMultiGroupMultiMemberTopology | `di_rules_ported.rs` `topology::binds_multi_group_multi_member_topology` | ported | [Topology] |
| 12 | bindsArrayIndicesBeyondZero | `di_rules_ported.rs` `topology::binds_array_indices_beyond_zero` | ported | [Topology] |
| 13 | coercesNumericStrings | `config.rs` `a_quoted_number_or_flag_is_read_as_java_reads_it` | covered | [TypeCoercion] `maximumPoolSize` "20" reads 20; the ports above also write every number as text |
| 14 | throwsWhenEkbatanShardingIsAbsent | `di_rules_ported.rs` `should_fail_fast_when_sharding_prefix_is_absent` | differs | [ErrorPaths] as Spring's 8 (Java's message names `ekbatan.sharding` and `primaryConfig`) |
| 15 | aUrlCarryingAPasswordFailsWithoutEverPrintingIt | `di_rules_ported.rs` `a_url_carrying_a_password_fails_without_ever_printing_it` | ported | [ErrorPaths] |
| 16 | failsOnUnknownPropertySurfacesTypos | `config.rs` `mistakes_are_named_by_path_never_by_value` | covered | [ErrorPaths] a datasource's unknown key: "...primary_config.poolSize means nothing here" (Java "Failed to bind 'ekbatan.sharding'") |
| 17 | returnsDefaults_whenSubtreeAbsent | `jobs config unit` `defaults_return_nothing`, `unset_knobs_remain_empty` | covered | [JobsConfigBinding] |
| 18 | bindsKebabCaseKeysWithIso8601Durations | `jobs config unit` `kebab_case_keys_bind` | covered | [JobsConfigBinding] |
| 19 | bindsCamelCaseKeys | `jobs config unit` `camel_case_keys_bind` | covered | [JobsConfigBinding] |
| 20 | bindsMixedKebabAndCamelCaseKeys | `jobs config unit` `the_section_reads_with_kebab_keys_and_refuses_bare_numbers` | covered | [JobsConfigBinding] |
| 21 | failsOnUnknownProperty | `jobs config unit` `an_unknown_property_fails_fast` | covered | [JobsConfigBinding] as Spring's 13 |
| 22 | bindsTheSchemaKey | `jobs config unit` `the_schema_reads_beside_the_other_keys_and_null_is_unset` | covered | [JobsConfigBinding] |
| 23 | refusesASchemaBreakingTheRule | `jobs config unit` `a_schema_outside_the_rule_is_refused_naming_the_key`, `the_code_path_message_has_no_key` | covered | [JobsConfigBinding] as Spring's 15 |
| 24 | returnsDefaults_whenSubtreeAbsent | `di_rules_ported.rs` `local_event_handler_config_binding::returns_defaults_when_subtree_absent` | ported | [LocalEventHandlerConfigBinding] |
| 25 | bindsTheHandlerTimeLimitInEitherSpelling | `di_rules_ported.rs` `local_event_handler_config_binding::binds_the_handler_time_limit_in_either_spelling` | ported | [LocalEventHandlerConfigBinding] |
| 26 | bindsFlatAndNestedKnobs | `di_rules_ported.rs` `local_event_handler_config_binding::binds_flat_and_nested_knobs` | ported | [LocalEventHandlerConfigBinding] |
| 27 | bindsCamelCaseKeys | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_case_keys` | ported | [LocalEventHandlerConfigBinding] |
| 28 | bindsCamelCasedParentSegment | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment` | ported | [LocalEventHandlerConfigBinding] |
| 29 | bindsCamelCasedParentSegmentWithKebabLeaves | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment_with_kebab_leaves` | ported | [LocalEventHandlerConfigBinding] |
| 30 | failsOnUnknownProperty | `di_rules_ported.rs` `local_event_handler_config_binding::fails_on_unknown_property` | ported | [LocalEventHandlerConfigBinding] as Spring's 22 |
| 31 | bindsAValueSuppliedOnlyByAnEnvironmentVariable | `config.rs` `environment_variables_fill_in_with_defaults_and_escapes`; `di_rules_ported.rs` `empty_values::binds_an_empty_password_supplied_by_an_environment_variable` | covered | [EnvironmentVariables] Rust takes a value from the environment where the file names it, `${NAME}`; the sharded example's password is `${DB_PASSWORD}` |
| 32 | doesNotCreateAPhantomLowerCasedConfigEntry | - | n/a | [EnvironmentVariables] SmallRye's environment source publishes a lower-cased alias; Rust has no environment source |
| 33 | environmentVariableOverridesTheSameKeyFromAFile | `config.rs` `a_fallback_is_used_when_the_variable_is_unset_or_empty` | covered | [EnvironmentVariables] Rust's form of "the environment wins over the file": `${NAME:-value in the file}`; set, the variable's value is used |
| 34 | repairsCasingForAKebabSpelledMapKey | - | n/a | [EnvironmentVariables] SmallRye's alias spelling; no environment source in Rust |
| 35 | unrelatedEnvironmentVariablesAreIgnored | - | n/a | [EnvironmentVariables] Rust reads only the variables the file names |
| 36 | bindsWithNoEnvironmentSourceAtAll | - | n/a | [EnvironmentVariables] as 32 |
| 37 | singleUnderscoreSpellingIsADifferentPropertyAndIsRejected | - | n/a | [EnvironmentVariables] SmallRye's variable-name rule |
| 38 | environmentOnlyCamelCaseLeafCannotBeRecoveredAndFailsLoudly | - | n/a | [EnvironmentVariables] SmallRye's variable-name rule |
| 39 | environmentOverridesAnOptionalSubtreeValueDeclaredInAFile | `config.rs` `placeholders_fill_in_jobs_and_the_event_handler_too` | covered | [EnvironmentVariables] a placeholder in `ekbatan.jobs` and the event handler's section is filled from the environment, its fallback used when unset |
| 40 | bindsAnEmptyPasswordAsAnEmptyString | `di_rules_ported.rs` `empty_values::binds_an_empty_password_as_an_empty_string` | ported | [EmptyValues] `Some("")` |
| 41 | bindsAnEmptyPasswordSuppliedByAnEnvironmentVariable | `di_rules_ported.rs` `empty_values::binds_an_empty_password_supplied_by_an_environment_variable` | ported | [EmptyValues] `${DB_PASSWORD}`, the variable set empty: `Some("")` |
| 42 | anEmptyValueIsDistinctFromAnAbsentOne | `di_rules_ported.rs` `empty_values::an_empty_value_is_distinct_from_an_absent_one` | ported | [EmptyValues] left out: `None` |
| 43 | a_bare_pool_timeout_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] as Spring's 24 |
| 44 | a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] as Spring's 32 |
| 45 | a_zero_handler_timeout_stops_the_handling_job_even_with_the_limit_turned_off | `di_rules_ported.rs` `durations_are_iso8601::a_zero_handler_timeout_stops_the_handling_job_even_with_the_limit_turned_off` | ported | [DurationsAreIso8601] both refuse zero with the limit switched off and point to the switch. Java's job refuses it when built: "handlerTimeout must be more than zero (left out, it is 1 minute); to turn the limit off, set handlerTimeoutEnabled to false"; Rust's reader refuses it when the section is read: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false"; a zero set in code is refused by Rust's job as by Java's: "handler_timeout must be more than zero (left out, it is 1 minute); to turn the limit off, set handler_timeout_enabled to false" (wallet-example/tests/handler_timeout.rs `zero_limits_are_refused`, in `on_*`, run: see the end) |
| 46 | a_bare_handler_timeout_is_refused_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_handler_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] as Spring's 33 |
| 47 | every_duration_reads_iso_8601 | `di_rules_ported.rs` `durations_are_iso8601::every_duration_reads_iso_8601` | ported | [DurationsAreIso8601] |
| 48 | the_pool_timeout_reads_iso_8601_in_either_spelling_and_is_30_seconds_when_left_out | as Spring's 25 | differs | [DurationsAreIso8601] as Spring's 25 |
| 49 | a_bare_pool_timeout_is_refused_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] as Spring's 26 |
| 50 | hikaris_connection_timeout_is_refused_with_a_pointer_to_the_pool_timeout | `config.rs` `the_old_connection_timeout_key_is_refused_naming_pool_timeout` | covered | [DurationsAreIso8601] as Spring's 27 |
| 51 | the_max_lifetime_reads_iso_8601_in_either_spelling_and_is_30_minutes_when_left_out | `config.rs` `a_datasources_max_lifetime_is_read_in_every_spelling_and_format` | differs | [DurationsAreIso8601] as Spring's 28 |
| 52 | a_bare_max_lifetime_is_refused_without_an_old_unit | `config.rs` `a_max_lifetime_refuses_numbers_other_text_and_zero` | covered | [DurationsAreIso8601] as Spring's 29 |
| 53 | a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes | `di_rules_ported.rs` `durations_are_iso8601::a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes` | differs | [DurationsAreIso8601] as Spring's 30 |
| 54 | the_key_binds_in_either_spelling | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] |
| 55 | the_name_is_eventlog_when_the_key_is_left_out | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] left out: "eventlog" |
| 56 | a_name_breaking_the_rule_is_refused_saying_why | `config.rs` `the_event_tables_schema_is_refused_outside_the_name_rule` | covered | [EventlogSchemaSetting] as Spring's 37 |
| 57 | a_snake_case_key_is_refused_like_every_other_key | `di_rules_ported.rs` `eventlog_schema_setting::a_snake_case_key_is_refused_like_every_other_key` | differs | [EventlogSchemaSetting] as Spring's 38 |

#### EkbatanCoreConfigurationTest (50 cases) - ekbatan-di/micronaut/src/test/java/io/ekbatan/micronaut/EkbatanCoreConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | bindsAllCamelCaseKeys | `di_rules_ported.rs` `casing::binds_all_camel_case_keys` | ported | [Casing] |
| 2 | readsDriverSettingsUnderTheCamelCaseKey | `di_rules_ported.rs` `should_read_driver_settings_under_the_camel_case_key` | differs | [Casing] as Spring's 4 |
| 3 | keepsDriverSettingNamesExactlyAsWritten | `di_rules_ported.rs` `should_keep_driver_setting_names_exactly_as_written` | differs | [Casing] as Spring's 5 |
| 4 | keepsDriverSettingsWrittenInsideAYamlList | `di_rules_ported.rs` `casing::keeps_driver_settings_written_inside_a_yaml_list` | differs | [Casing] Java keeps `ApplicationName`, `ha.enableJMX`, `a`, `a.b` and fills Spring's placeholder form. Rust refuses pgjdbc's names ("data_source_properties 'ApplicationName' is not a setting read for PostgreSQL ...") and Spring's form ("...uses ${EKBATAN_TEST_KEY_PASSWORD:...}, Spring's form, which is not read here ..."); libpq's `application_name`, `keepalives_idle` in the same list shape kept as written |
| 5 | bindsAllKebabCaseKeys | `di_rules_ported.rs` `casing::binds_all_kebab_case_keys` | ported | [Casing] |
| 6 | bindsMixedCamelAndKebabCaseInSameTree | `di_rules_ported.rs` `casing::binds_mixed_camel_and_kebab_case_in_same_tree` | ported | [Casing] |
| 7 | readsDriverSettingsFromAPropertiesFileUnderEveryContainerSpelling | `di_rules_ported.rs` `snake_case::reads_driver_settings_from_a_properties_file_under_every_container_spelling` | differs | [SnakeCase] the key read in all three spellings, as Java. Java's six names kept; Rust keeps `sslmode` (libpq's) and refuses the other five, each named ("data_source_properties 'ApplicationName' is not a setting read for PostgreSQL ...", and so for `ha.enableJMX`, `some-kebab-name`, `some_snake_name`, `UPPER_NAME`); libpq's and Ekbatan's own names kept as written under every spelling. Rust has no .properties files: a config tree |
| 8 | readsDriverSettingsInsideAYamlListUnderEveryContainerSpelling | `di_rules_ported.rs` `snake_case::reads_driver_settings_inside_a_yaml_list_under_every_container_spelling` | differs | [SnakeCase] as 7 |
| 9 | aSnakeCaseConfigNameReadsLikeTheKebabCaseOne | `di_rules_ported.rs` `snake_case::a_snake_case_config_name_reads_like_the_kebab_case_one` | ported | [SnakeCase] `primary_config` and `jobs_config` held as `primaryConfig`, `jobsConfig`; `maximum_pool_size` 7; each config's own driver setting (libpq's `application_name` for pgjdbc's `ApplicationName`), under every spelling of the key |
| 10 | optionalDataSourceFields_areEmpty_whenAbsent | `di_rules_ported.rs` `optional_fields::optional_data_source_fields_are_empty_when_absent` | ported | [OptionalFields] as Quarkus's 6 |
| 11 | optionalDataSourceFields_areBound_whenPresent | `di_rules_ported.rs` `optional_fields::optional_data_source_fields_are_bound_when_present` | ported | [OptionalFields] as Quarkus's 7 |
| 12 | optionalMemberName_isEmpty_whenAbsent | `di_rules_ported.rs` `optional_fields::optional_member_name_is_empty_when_absent` | ported | [OptionalFields] |
| 13 | optionalMemberName_isBound_whenPresent | `di_rules_ported.rs` `optional_fields::optional_member_name_is_bound_when_present` | ported | [OptionalFields] |
| 14 | optionalDataSourceFields_bindUnderKebabCaseKeys | `di_rules_ported.rs` `optional_fields::optional_data_source_fields_bind_under_kebab_case_keys` | ported | [OptionalFields] `minimum-idle`, `idle-timeout`, `leak-detection-threshold`; `driver-class-name` as Quarkus's 7 |
| 15 | bindsMultipleNamedConfigsForOneMember | `di_rules_ported.rs` `topology::binds_multiple_named_configs_for_one_member` | ported | [Topology] |
| 16 | bindsMultiGroupMultiMemberTopology | `di_rules_ported.rs` `topology::binds_multi_group_multi_member_topology` | ported | [Topology] |
| 17 | bindsArrayIndicesBeyondZero | `di_rules_ported.rs` `topology::binds_array_indices_beyond_zero` | ported | [Topology] |
| 18 | coercesNumericStrings | `config.rs` `a_quoted_number_or_flag_is_read_as_java_reads_it` | covered | [TypeCoercion] |
| 19 | throwsWhenEkbatanShardingIsAbsent | `di_rules_ported.rs` `should_fail_fast_when_sharding_prefix_is_absent` | differs | [ErrorPaths] as Spring's 8 |
| 20 | aUrlCarryingAPasswordFailsWithoutEverPrintingIt | `di_rules_ported.rs` `a_url_carrying_a_password_fails_without_ever_printing_it` | ported | [ErrorPaths] |
| 21 | failsOnUnknownPropertySurfacesTypos | `config.rs` `mistakes_are_named_by_path_never_by_value` | covered | [ErrorPaths] as Quarkus's 16 |
| 22 | returnsDefaults_whenSubtreeAbsent | `jobs config unit` `defaults_return_nothing`, `unset_knobs_remain_empty` | covered | [JobsConfigBinding] |
| 23 | bindsKebabCaseKeysWithIso8601Durations | `jobs config unit` `kebab_case_keys_bind` | covered | [JobsConfigBinding] |
| 24 | bindsCamelCaseKeys | `jobs config unit` `camel_case_keys_bind` | covered | [JobsConfigBinding] |
| 25 | bindsMixedKebabAndCamelCaseKeys | `jobs config unit` `the_section_reads_with_kebab_keys_and_refuses_bare_numbers` | covered | [JobsConfigBinding] |
| 26 | failsOnUnknownProperty | `jobs config unit` `an_unknown_property_fails_fast` | covered | [JobsConfigBinding] |
| 27 | bindsTheSchemaKey | `jobs config unit` `the_schema_reads_beside_the_other_keys_and_null_is_unset` | covered | [JobsConfigBinding] |
| 28 | refusesASchemaBreakingTheRule | `jobs config unit` `a_schema_outside_the_rule_is_refused_naming_the_key`, `the_code_path_message_has_no_key` | covered | [JobsConfigBinding] |
| 29 | returnsDefaults_whenSubtreeAbsent | `di_rules_ported.rs` `local_event_handler_config_binding::returns_defaults_when_subtree_absent` | ported | [LocalEventHandlerConfigBinding] |
| 30 | bindsTheHandlerTimeLimitInEitherSpelling | `di_rules_ported.rs` `local_event_handler_config_binding::binds_the_handler_time_limit_in_either_spelling` | ported | [LocalEventHandlerConfigBinding] |
| 31 | bindsFlatAndNestedKnobs | `di_rules_ported.rs` `local_event_handler_config_binding::binds_flat_and_nested_knobs` | ported | [LocalEventHandlerConfigBinding] |
| 32 | bindsCamelCaseKeys | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_case_keys` | ported | [LocalEventHandlerConfigBinding] |
| 33 | bindsCamelCasedParentSegment | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment` | ported | [LocalEventHandlerConfigBinding] |
| 34 | bindsCamelCasedParentSegmentWithKebabLeaves | `di_rules_ported.rs` `local_event_handler_config_binding::binds_camel_cased_parent_segment_with_kebab_leaves` | ported | [LocalEventHandlerConfigBinding] |
| 35 | failsOnUnknownProperty | `di_rules_ported.rs` `local_event_handler_config_binding::fails_on_unknown_property` | ported | [LocalEventHandlerConfigBinding] |
| 36 | a_bare_pool_timeout_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] as Spring's 24, text and number alike |
| 37 | a_bare_jobs_duration_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_jobs_duration_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] the jobs half of Spring's 32 |
| 38 | a_bare_local_event_handler_duration_is_refused_with_its_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_local_event_handler_duration_is_refused_with_its_old_unit` | differs | [DurationsAreIso8601] the event handler's half of Spring's 32 |
| 39 | a_bare_handler_timeout_is_refused_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_handler_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] as Spring's 33 |
| 40 | every_duration_reads_iso_8601 | `di_rules_ported.rs` `durations_are_iso8601::every_duration_reads_iso_8601` | ported | [DurationsAreIso8601] Micronaut's set, every key |
| 41 | the_pool_timeout_reads_iso_8601_in_every_spelling_and_is_30_seconds_when_left_out | as Spring's 25 | differs | [DurationsAreIso8601] as Spring's 25 (`pool_timeout` too: Rust's default spelling) |
| 42 | a_bare_pool_timeout_is_refused_without_an_old_unit | `di_rules_ported.rs` `durations_are_iso8601::a_bare_pool_timeout_is_refused_without_an_old_unit` | differs | [DurationsAreIso8601] as Spring's 26, text and number alike |
| 43 | hikaris_connection_timeout_is_refused_with_a_pointer_in_every_spelling | `config.rs` `the_old_connection_timeout_key_is_refused_naming_pool_timeout` | covered | [DurationsAreIso8601] all three spellings |
| 44 | the_max_lifetime_reads_iso_8601_in_every_spelling_and_is_30_minutes_when_left_out | `config.rs` `a_datasources_max_lifetime_is_read_in_every_spelling_and_format` | differs | [DurationsAreIso8601] as Spring's 28 |
| 45 | a_bare_max_lifetime_is_refused_without_an_old_unit | `config.rs` `a_max_lifetime_refuses_numbers_other_text_and_zero` | covered | [DurationsAreIso8601] text and number |
| 46 | a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes | `di_rules_ported.rs` `durations_are_iso8601::a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes` | differs | [DurationsAreIso8601] as Spring's 30 |
| 47 | the_key_binds_in_every_spelling | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] `eventlog_schema` too, as Micronaut |
| 48 | the_name_is_eventlog_when_the_key_is_left_out | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] |
| 49 | a_name_breaking_the_rule_is_refused_saying_why | `config.rs` `the_event_tables_schema_is_refused_outside_the_name_rule` | covered | [EventlogSchemaSetting] |
| 50 | the_key_reads_from_a_real_application_properties | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | [EventlogSchemaSetting] real files |

#### EkbatanDistributedJobsConfigurationTest (5 cases) - ekbatan-di/spring/autoconfigure/src/test/java/io/ekbatan/spring/EkbatanDistributedJobsConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | shouldNotCreateJobRegistryWhenNoDistributedJobBeansExist | - | n/a | the starter's conditional bean; a Rust app builds a `JobRegistry` when it has jobs |
| 2 | shouldFailFastWithClearMessageWhenJobsConfigIsMissing | - | n/a | the starter builds the jobs pool from the `jobsConfig` datasource; a Rust app hands `JobRegistry::builder()` a connection provider itself (none: refused, `registry unit` `build_throws_when_the_connection_provider_is_missing`, ran) |
| 3 | shouldRegisterJobRegistryWhenJobAndJobsConfigBothPresent | - | n/a | the starter's conditional beans |
| 4 | theJobsSchemaNamesTheRegistrysTable | `registry unit` `the_jobs_config_sets_the_schema_and_code_after_it_wins`, `the_schema_names_the_jobs_table` | covered | "orders_jobs.scheduled_tasks"; left out "scheduled_tasks" |
| 5 | theAppsOwnJobsConfigWinsOverTheKey | `registry unit` `the_jobs_config_sets_the_schema_and_code_after_it_wins` | covered | Rust has no beans: the app hands over the `JobsConfig` it built; the schema set in code after it wins |

#### EkbatanLocalEventHandlerConfigurationTest (5 cases) - ekbatan-di/spring/autoconfigure/src/test/java/io/ekbatan/spring/EkbatanLocalEventHandlerConfigurationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | shouldNotCreateEventHandlerRegistryOrJobsWhenNoEventHandlerBeansExist | - | n/a | the starter's conditional beans |
| 2 | shouldCreateRegistryAndFanoutJobButNotHandlingJobByDefault | `di_rules_ported.rs` `local_event_handler_config_binding::returns_defaults_when_subtree_absent` | ported | the rule beneath: `handling_enabled` is off unless set; the beans are DI's |
| 3 | shouldCreateHandlingJobOnlyWhenExplicitlyEnabled | `di_rules_ported.rs` `local_event_handler_config_binding::binds_flat_and_nested_knobs` | ported | `handling.enabled: "true"` reads as on (off by default, 2); the app builds the handling job from it |
| 4 | theHandlingJobIsBuiltWithTheHandlerTimeLimitAndItsSwitchFromConfiguration | wallet-example/tests/handler_timeout.rs `switched_off_the_job_waits_as_before` (in `on_postgres`, `on_mysql`, `on_mariadb`, `on_sqlite`) | covered | the handling job built from a TOML file's `handling_handler_timeout = "PT1S"` and `handling_handler_timeout_enabled = false` waits for a stuck call to its end (run: see the end) |
| 5 | aZeroHandlerTimeLimitStopsTheApplicationEvenWithTheLimitTurnedOff | `di_rules_ported.rs` `durations_are_iso8601::a_zero_handler_timeout_stops_the_handling_job_even_with_the_limit_turned_off` | ported | as Quarkus's 45 |

#### EkbatanActionsHolderTest (3 cases) - ekbatan-di/spring/autoconfigure/src/test/java/io/ekbatan/spring/internal/EkbatanActionsHolderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | should_hand_over_the_classes_that_were_set | - | n/a | Spring AOT's holder of scanned action classes |
| 2 | should_be_empty_for_the_next_reader | - | n/a | as above |
| 3 | should_be_empty_when_nothing_was_ever_set | - | n/a | as above |

#### EkbatanBootDatabaseAutoConfigurationFilterTest (3 cases) - ekbatan-di/spring/autoconfigure/src/test/java/io/ekbatan/spring/internal/EkbatanBootDatabaseAutoConfigurationFilterTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | excludesBootDatabaseAutoConfigurationWhenEkbatanCoreIsImported | - | n/a | Spring Boot's auto-configuration filter |
| 2 | leavesBootDatabaseAutoConfigurationAloneWhenEkbatanCoreIsNotImported | - | n/a | as above |
| 3 | leavesBootDatabaseAutoConfigurationAloneWhenEscapeHatchAllowsIt | - | n/a | as above |

#### EkbatanPropertiesTest (2 cases) - ekbatan-di/quarkus/runtime/src/test/java/io/ekbatan/quarkus/runtime/EkbatanPropertiesTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | namespaceDefaultsToDefault | `di_rules_ported.rs` `namespace_defaults_to_default` | differs | Java's DI modules default the namespace to "default". Rust's config holds `None` when the file has none, and the executor refuses to be built without one (ekbatan unit test `action::aio::executor::tests::namespace_is_dot_separated_identifiers`, ran: no namespace is an error) |
| 2 | namespaceCanBeOverridden | `di_rules_ported.rs` `namespace_defaults_to_default` | ported | "orders.service" reads |

#### EkbatanPropertyNameInterceptorTest (12 cases) - ekbatan-di/quarkus/runtime/src/test/java/io/ekbatan/quarkus/runtime/EkbatanPropertyNameInterceptorTest.java

Java's lookups by a key's spelling are SmallRye's API; Rust looks keys up by their canonical form only, so each case is the file's spelling of the section, read.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | interceptor_is_discovered_by_service_loader | - | n/a | Java's ServiceLoader |
| 2 | kebab_lookup_finds_camel_source | `di_rules_ported.rs` `property_names::kebab_lookup_finds_camel_source` | ported | `localEventHandler` |
| 3 | kebab_lookup_finds_kebab_source | `di_rules_ported.rs` `property_names::kebab_lookup_finds_kebab_source` | ported | `local-event-handler` |
| 4 | camel_lookup_finds_kebab_source | `di_rules_ported.rs` `property_names::camel_lookup_finds_kebab_source` | ported | `local-event-handler` |
| 5 | absent_property_stays_absent | `di_rules_ported.rs` `property_names::absent_property_stays_absent` | ported | |
| 6 | explicit_spelling_wins_over_alias | `di_rules_ported.rs` `property_names::explicit_spelling_wins_over_alias` | differs | Java reads each spelling's own value (kebab "false", camel "true"). Rust refuses: "invalid configuration: ekbatan: 'local-event-handler' and 'localEventHandler' are one key, written twice; keep one" (DB-CONFIG-LEDGER C55). Found beside it: inside `ekbatan.jobs` and `ekbatan.local_event_handler` a key in two spellings was read, one of the two winning without a word; fixed (see "Bug fixed" at the end) |
| 7 | non_ekbatan_keys_are_untouched | `di_rules_ported.rs` `property_names::non_ekbatan_keys_are_untouched` | ported | another section of the file is neither read nor refused |
| 8 | kebab_lookup_finds_a_mixed_spelling_source | `di_rules_ported.rs` `property_names::kebab_lookup_finds_a_mixed_spelling_source` | ported | `local-eventHandler` |
| 9 | kebab_lookup_finds_the_other_mixed_spelling_source | `di_rules_ported.rs` `property_names::kebab_lookup_finds_the_other_mixed_spelling_source` | ported | `localEvent-handler` |
| 10 | camel_lookup_finds_a_mixed_spelling_source | `di_rules_ported.rs` `property_names::camel_lookup_finds_a_mixed_spelling_source` | ported | `local-eventHandler` |
| 11 | mixed_lookup_finds_a_kebab_source | - | n/a | a lookup by a mixed spelling; Rust has no lookup by spelling (the kebab source reads: 3) |
| 12 | a_different_key_is_not_matched_by_the_scan | `di_rules_ported.rs` `property_names::a_different_key_is_not_matched_by_the_scan` | ported | `handling.enabled` sets nothing else |

#### EkbatanPropertiesTest (3 cases) - ekbatan-di/micronaut/src/test/java/io/ekbatan/micronaut/EkbatanPropertiesTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | namespaceDefaultsToDefault | `di_rules_ported.rs` `namespace_defaults_to_default` | differs | [PojoContract] as Quarkus's 1 |
| 2 | namespaceCanBeOverriddenViaSetter | - | n/a | [PojoContract] a Java setter |
| 3 | namespaceResolvesUnderTheEkbatanPrefix | `config.rs` `javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts` | covered | [EnvironmentKeyResolution] `ekbatan.namespace` reads "example.wallet" |

#### OwnBeansTest (18 cases) - ekbatan-di/micronaut/src/test/java/io/ekbatan/micronaut/OwnBeansTest.java

An app's own bean replacing the module's is DI. Rust has no container: the app builds each object itself. Where the point is a config rule, the Rust test of that rule is named.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | clock | - | n/a | bean replacement: a Rust app passes its own clock |
| 2 | json_mapper | - | n/a | bean replacement; Rust has no JSON mapper object |
| 3 | jobs_config | `registry unit` `the_jobs_config_applies_only_what_is_set` | covered | what the app's `JobsConfig` sets reaches the scheduler, the rest kept; the key has no say unless the app reads it |
| 4 | the_jobs_schema_key_names_the_registrys_table | `registry unit` `the_jobs_config_sets_the_schema_and_code_after_it_wins`, `the_schema_names_the_jobs_table` | covered | |
| 5 | a_jobs_schema_breaking_the_rule_fails_startup_saying_why | `jobs config unit` `a_schema_outside_the_rule_is_refused_naming_the_key`; `registry unit` `a_schema_outside_the_rule_is_refused_when_built` | covered | Rust's registry gives Java's words: "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'" |
| 6 | local_event_handler_config | - | n/a | bean replacement; a Rust app applies its `LocalEventHandlerConfig` with `fanout_job` and `handling_job` (handler_timeout.rs builds its handling job that way) |
| 7 | repository_registry | - | n/a | bean replacement |
| 8 | action_registry | - | n/a | bean replacement |
| 9 | action_executor | - | n/a | bean replacement |
| 10 | jobs_connection_provider | - | n/a | bean replacement |
| 11 | an_unnamed_connection_provider_of_the_apps_leaves_the_jobs_one_alone | - | n/a | Micronaut's bean qualifiers |
| 12 | job_registry | - | n/a | bean replacement |
| 13 | event_handler_registry | - | n/a | bean replacement |
| 14 | event_fanout_job | - | n/a | bean replacement |
| 15 | event_handling_job | - | n/a | bean replacement |
| 16 | a_job_of_the_apps_own_leaves_the_two_event_jobs_in_place | - | n/a | Micronaut's bean lists |
| 17 | without_own_beans_this_module_makes_each_one | - | n/a | the module's beans |
| 18 | the_handling_job_still_needs_its_switch | `di_rules_ported.rs` `local_event_handler_config_binding::returns_defaults_when_subtree_absent` | ported | `handling_enabled` is off unless set |

#### OwnShardingBeansTest (3 cases) - ekbatan-di/micronaut/src/test/java/io/ekbatan/micronaut/OwnShardingBeansTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | without_an_own_bean_the_key_names_the_schema | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | the registry built from the layout names the file's schema |
| 2 | the_apps_own_sharding_config_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | as Spring's EkbatanCoreConfigurationTest 39 |
| 3 | the_apps_own_registry_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | as Spring's EkbatanCoreConfigurationTest 40 |

#### EkbatanSpringBootStarterIntegrationTest (7 cases) - ekbatan-integration-tests/di/spring-boot-starter/src/test/java/io/ekbatan/test/di/EkbatanSpringBootStarterIntegrationTest.java

What the starter wires is Java's; what each case checks beneath it is the core's, and Rust's test of that is named.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_handler_time_limit_switch_from_the_configuration_file_is_honoured | wallet-example/tests/handler_timeout.rs `switched_off_the_job_waits_as_before` (in `on_postgres`, `on_mysql`, `on_mariadb`, `on_sqlite`) | covered | the switch read from a TOML file; switched off, a stuck call is waited for to its end |
| 2 | createAction_persists_widget_and_repository_can_fetch_it | wallet-example/tests/actions.rs `on_postgres`, `on_mysql`, `on_mariadb`, `on_sqlite` | covered | an action's model is stored and the repository gets it back by id |
| 3 | event_handler_is_invoked_after_widget_is_created_via_action | wallet-example/tests/local_event_handler_ported.rs `happy_path_action_to_dispatch_invokes_every_subscribed_handler` (in `on_*`, 4 databases) | covered | |
| 4 | driver_settings_from_the_configuration_file_reach_the_application_connections | wallet-example/tests/config_file.rs `on_postgres`, `on_mysql`, `on_mariadb`, `on_sqlite` | covered | a YAML file's driver settings read back from the server: PostgreSQL "wallet-service 1234ms" (`application_name`, and `options` holding `-c statement_timeout=1234`); MySQL and MariaDB "+05:30 1234"; SQLite "1234 1". Java's key is pgjdbc's `ApplicationName`; Rust's `application_name` (Spring's 4) |
| 5 | the_jobs_schema_from_the_configuration_file_holds_the_jobs_rows | wallet-example/tests/jobs_schema.rs `on_postgres`, `on_mysql`, `on_mariadb`, `on_sqlite`, `the_setting_from_config_files_and_the_rule_without_a_database` | covered | `ekbatan.jobs.schema` from a config file; the jobs' rows land in that schema |
| 6 | the_pool_durations_from_the_configuration_file_are_read_as_iso_8601 | `config.rs` `a_datasources_timeouts_are_iso_8601_durations_in_every_format`, `a_datasources_max_lifetime_is_read_in_every_spelling_and_format`; `di_rules_ported.rs` `key_spelling_in_a_real_file::every_duration_in_a_real_application_yml_reads_iso_8601` | covered | PT5M, PT5S, PT20M, PT30S read from real files; Java holds milliseconds, Rust a `Duration` |
| 7 | a_time_with_an_offset_reaches_the_handler_in_utc | `di_rules_ported.rs` `offset::a_time_with_an_offset_reaches_the_handler_in_utc`; through the handler on 4 databases: wallet-example/tests/event_handling_ported.rs `a_time_with_an_offset_is_handed_over_as_the_mapper_reads_it` (another agent's port, commit 9aea7ea; not run by me) | differs | Java: the handler's `OffsetDateTime` is `2026-03-14T10:30:00Z` (the starter's JSON mapper moves it to UTC). Rust: the payload keeps `{"modelId":"wallet-1","modelName":"Wallet","pickupAt":"2026-03-14T14:00:00+03:30"}`, and the handler's event type decides: `DateTime<FixedOffset>` gives `2026-03-14T14:00:00+03:30`, `DateTime<Utc>` gives `2026-03-14T10:30:00+00:00` (docs/reference/events/types-across-ports.md says so) |

#### SpringBootJacksonOffsetTest (2 cases) - ekbatan-integration-tests/di/spring-boot-starter/src/test/java/io/ekbatan/test/di/SpringBootJacksonOffsetTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | spring_boots_mapper_moves_an_offset_to_utc_by_default | - | n/a | Spring Boot's own JSON mapper and its key; Rust has no app mapper (the event type decides, above) |
| 2 | the_key_keeps_the_offset | - | n/a | as above |

#### EkbatanQuarkusExtensionIntegrationTest (7 cases) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/EkbatanQuarkusExtensionIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_handler_time_limit_switch_from_the_configuration_file_is_honoured | as Spring's 1 | covered | |
| 2 | createAction_persists_widget_and_repository_can_fetch_it | as Spring's 2 | covered | |
| 3 | event_handler_is_invoked_after_widget_is_created_via_action | as Spring's 3 | covered | |
| 4 | driver_settings_from_the_configuration_file_reach_the_application_connections | as Spring's 4 | covered | |
| 5 | the_jobs_schema_from_the_configuration_file_holds_the_jobs_rows | as Spring's 5 | covered | |
| 6 | the_pool_durations_from_the_configuration_file_are_read_as_iso_8601 | as Spring's 6 | covered | |
| 7 | a_time_with_an_offset_reaches_the_handler_in_utc | as Spring's 7 | differs | as Spring's 7 (Quarkus's default mapper) |

#### EkbatanQuarkusExtensionNativeIT (2 cases) - ekbatan-integration-tests/di/quarkus/src/integrationTest/java/io/ekbatan/test/di/EkbatanQuarkusExtensionNativeIT.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | createAction_persists_widget_and_repository_can_fetch_it | - | n/a | a GraalVM native image over HTTP; the behaviour is Spring's 2 |
| 2 | event_handler_is_invoked_after_widget_is_created_via_action | - | n/a | as above; the behaviour is Spring's 3 |

#### OwnActionExecutorTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnActionExecutorTest.java

Each checks that the app's own bean replaces the extension's and the other beans are built with it (`OwnBeanTestBase`). Rust has no container: the app builds and passes each object itself.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnActionRegistryTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnActionRegistryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnClockTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnClockTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | as above (a Rust app passes its clock) |

#### OwnDatabaseRegistryBeanTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnDatabaseRegistryBeanTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | the app's registry, `with_eventlog_schema`, wins over the file's `eventlog_schema` |

#### OwnEventHandlerRegistryTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnEventHandlerRegistryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnJobRegistryTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnJobRegistryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnJobsConfigTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnJobsConfigTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | `registry unit` `the_jobs_config_applies_only_what_is_set`, `the_schema_names_the_jobs_table` | covered | the app's `JobsConfig` reaches the scheduler (shutdown wait) and, with no schema, the table is "scheduled_tasks" |

#### OwnJobsConnectionProviderTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnJobsConnectionProviderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnJsonMapperTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnJsonMapperTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement; keeping the offset is the event type's in Rust (Spring's EkbatanSpringBootStarterIntegrationTest 7) |

#### OwnLocalEventHandlerConfigTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnLocalEventHandlerConfigTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnRepositoryRegistryTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnRepositoryRegistryTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean replacement |

#### OwnShardingConfigBeanTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnShardingConfigBeanTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_wins_over_the_key | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | a layout changed in code after loading wins over the file's `eventlog_schema`. Events landing in a named schema: wallet-example/tests/eventlog_schema.rs (run: 11 passed) |

#### OwnUnnamedConnectionProviderTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnUnnamedConnectionProviderTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean qualifiers |

#### OwnUnrelatedJobTest (1 case) - ekbatan-integration-tests/di/quarkus/src/test/java/io/ekbatan/test/di/OwnUnrelatedJobTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_apps_own_bean_is_the_one_used | - | n/a | bean lists |

#### EkbatanMicronautIntegrationTest (6 cases) - ekbatan-integration-tests/di/micronaut/src/test/java/io/ekbatan/test/di/EkbatanMicronautIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_handler_time_limit_switch_from_the_configuration_file_is_honoured | as Spring's 1 | covered | |
| 2 | createAction_persists_widget_and_repository_can_fetch_it | as Spring's 2 | covered | |
| 3 | event_handler_is_invoked_after_widget_is_created_via_action | as Spring's 3 | covered | |
| 4 | driver_settings_from_the_configuration_file_reach_the_application_connections | as Spring's 4 | covered | |
| 5 | the_jobs_schema_from_the_configuration_file_holds_the_jobs_rows | as Spring's 5 | covered | |
| 6 | a_time_with_an_offset_reaches_the_handler_in_utc | as Spring's 7 | differs | as Spring's 7 (Micronaut's default mapper) |

#### EkbatanMicronautKeySpellingTest (15 cases) - ekbatan-integration-tests/di/micronaut/src/test/java/io/ekbatan/test/di/EkbatanMicronautKeySpellingTest.java

Each case reads a real `application.yml`; the Rust ports read real YAML files with `EkbatanConfig::load`.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | driver_settings_arrive_exactly_as_written_under_every_container_spelling | `di_rules_ported.rs` `key_spelling_in_a_real_file::driver_settings_arrive_exactly_as_written_under_every_container_spelling` | differs | the key read in all three spellings, as Java. Java's names are pgjdbc's and kept; Rust refuses them as in Spring's EkbatanCoreConfigurationTest 4, and keeps libpq's as written |
| 2 | a_snake_case_config_name_reads_like_the_kebab_case_one | `di_rules_ported.rs` `key_spelling_in_a_real_file::a_snake_case_config_name_reads_like_the_kebab_case_one` | ported | |
| 3 | the_jobs_and_local_event_handler_settings_read_in_snake_case | `di_rules_ported.rs` `key_spelling_in_a_real_file::the_jobs_and_local_event_handler_settings_read_in_snake_case` | ported | |
| 4 | the_handler_time_limit_and_its_switch_read_from_a_real_application_yml | `config.rs` `the_handler_time_limit_and_its_switch_read_from_files` | covered | YAML, TOML and JSON files |
| 5 | a_zero_handler_time_limit_in_a_real_application_yml_stops_the_handling_job | `di_rules_ported.rs` `key_spelling_in_a_real_file::a_zero_handler_time_limit_in_a_real_application_yml_stops_the_handling_job` | ported | refused: Java when the job is built, Rust when the file's section is read (Quarkus's EkbatanCoreConfigurationTest 45) |
| 6 | every_duration_in_a_real_application_yml_reads_iso_8601 | `di_rules_ported.rs` `key_spelling_in_a_real_file::every_duration_in_a_real_application_yml_reads_iso_8601` | ported | libpq's `connect_timeout` 10 (seconds, for pgjdbc's `connectTimeout`) kept as "10" |
| 7 | a_bare_number_in_a_real_application_yml_is_refused | `di_rules_ported.rs` `key_spelling_in_a_real_file::a_bare_number_in_a_real_application_yml_is_refused` | differs | idle 600000: Java's words after Rust's path. Jobs `polling-interval: 10`: Java "ekbatan.jobs.polling-interval must be an ISO-8601 duration such as PT10S; a bare number is refused (it used to mean seconds: 10 is PT10S)"; Rust "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S (a bare number is refused: is it seconds or millis?), but was 10" |
| 8 | the_pool_timeout_in_a_real_application_yml_reads_in_every_spelling | `config.rs` `a_datasources_timeouts_are_iso_8601_durations_in_every_format` | covered | each spelling, in real YAML, TOML and JSON files |
| 9 | a_real_application_yml_without_a_pool_timeout_gets_30_seconds | ekbatan/tests/data_source_config_ported.rs `a_pool_timeout_left_out_is_ekbatans_own_30_seconds` | differs | as Spring's EkbatanCoreConfigurationTest 25: Java's config holds 30000; Rust's `None`, and the pool waits 30 seconds |
| 10 | a_bare_pool_timeout_in_a_real_application_yml_is_refused_without_an_old_unit | `di_rules_ported.rs` `key_spelling_in_a_real_file::a_bare_pool_timeout_in_a_real_application_yml_is_refused_without_an_old_unit` | differs | as Spring's EkbatanCoreConfigurationTest 26: Rust adds "(it used to mean milliseconds: 30000 is PT30S)" |
| 11 | hikaris_name_in_a_real_application_yml_is_refused_with_a_pointer | `config.rs` `the_old_connection_timeout_key_is_refused_naming_pool_timeout`; wallet-example/tests/config_file.rs `the_old_pool_wait_key_is_refused_in_each_format` | covered | each spelling; wording as Spring's EkbatanCoreConfigurationTest 27 |
| 12 | the_max_lifetime_in_a_real_application_yml_reads_in_every_spelling | `config.rs` `a_datasources_max_lifetime_is_read_in_every_spelling_and_format` | covered | |
| 13 | a_real_application_yml_without_a_max_lifetime_gets_30_minutes | ekbatan/tests/data_source_config_ported.rs `a_max_lifetime_left_out_is_30_minutes` | differs | as Spring's EkbatanCoreConfigurationTest 28: Java's config holds 1800000; Rust's `None`, and the pool applies 30 minutes |
| 14 | a_bare_max_lifetime_in_a_real_application_yml_is_refused_without_an_old_unit | `config.rs` `a_max_lifetime_refuses_numbers_other_text_and_zero` | covered | |
| 15 | the_event_tables_schema_reaches_the_registry_from_a_real_application_yml | `config.rs` `the_event_tables_schema_reads_in_every_spelling_format_and_placeholder` | covered | |


Java's transforms run inside Kafka Connect: they read Debezium's row and write one Avro or Protobuf message. Rust has no transform; its `ekbatan-action-event` readers read what the transforms put on Kafka, and its JSON reader reads Debezium's own JSON rows. So a case is mapped to the Rust test that reads what the case puts on Kafka. A case where the transform refuses, skips or is set up puts nothing on Kafka for Rust to read: n/a.

Files named short below (all in ekbatan-action-event/tests/ unless a path is given): `json.rs`, `avro.rs`, `protobuf.rs`, `exact_numbers.rs`, `docs_examples.rs`, `streaming_ported.rs` (mine, new); `twins` is wallet-example/tests/streaming_twins.rs: `rows_on_<db>` reads the rows Rust wrote on PostgreSQL, MySQL and MariaDB as Debezium's JSON carries them (databases run), and `java_s_messages_for_<db>` reads the messages Java's two transforms wrote from those rows (recorded). "A message Java wrote" means a fixture Java's own transform wrote.

#### OutboxColumnsTest (20 cases) - ekbatan-events/streaming/debezium-smt/common/src/test/java/io/ekbatan/events/streaming/debeziumsmt/common/OutboxColumnsTest.java

The transform's reading of each column form Debezium sends. The same forms reach Rust's JSON reader (`ActionEvent::from_message`) on the JSON pipeline; each case is mapped to that reader's rule.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | postgres_sends_a_real_boolean | `json.rs` `delivered_is_read_as_mysql_sends_it`, `a_debezium_row_is_read_whole` | covered | [Booleans] true and false |
| 2 | mysql_and_mariadb_send_tinyint_one_as_int16 | `json.rs` `delivered_is_read_as_mysql_sends_it`; `twins` `rows_on_mysql`, `rows_on_mariadb` | covered | [Booleans] 1 true, 0 false |
| 3 | any_other_integer_width_is_accepted_too | `json.rs` `delivered_is_read_as_mysql_sends_it` | covered | [Booleans] a JSON number has no width: any whole number but 0 is true |
| 4 | a_string_is_refused_rather_than_guessed_at | `json.rs` `delivered_is_read_as_mysql_sends_it` | covered | [Booleans] Java names the column and "boolean"; Rust "delivered is not true or false: it holds a string" |
| 5 | null_names_the_column | `json.rs` `delivered_is_read_as_mysql_sends_it` | differs | [Booleans] Java's transform refuses a null `delivered`, naming the column. Rust's JSON reader reads null, or the column missing, as false (as `from_row`'s docs say). The column is NOT NULL in Ekbatan's tables |
| 6 | postgres_timestamp_and_mysql_datetime6_are_micros | `json.rs` `a_debezium_row_is_read_whole`, `times_are_exact_to_the_microsecond_on_both_sides_of_the_epoch`; `twins` `rows_on_pg`, `rows_on_mysql`, `rows_on_mariadb` | covered | [Timestamps] with `MessageOptions::timestamps_are_epoch_micros` |
| 7 | mysql_datetime3_is_millis | - | n/a | [Timestamps] a DATETIME(3) column; Ekbatan's MySQL and MariaDB event tables are DATETIME(6), which Debezium sends as microseconds (6). Milliseconds from `connect` mode: 10 |
| 8 | nanos_are_narrowed | - | n/a | [Timestamps] Debezium's NanoTimestamp comes from a column with more than six fractional digits; PostgreSQL, MySQL and MariaDB have none |
| 9 | mysql_timestamp_and_postgres_timestamptz_are_iso_strings | `json.rs` `a_plain_row_is_read_by_from_row` | covered | [Timestamps] ISO-8601 text with `Z` or an offset |
| 10 | time_precision_mode_connect_sends_a_java_util_date | `streaming_ported.rs` `time_precision_mode_connect_sends_a_java_util_date` | differs | [Timestamps] Java: the milliseconds read as the same instant, 2026-07-31T10:15:30.123Z. Rust's JSON reader takes a number only as microseconds: with `timestamps_are_epoch_micros`, 1785492930123 reads as 1970-01-21T15:58:12.930123Z; without it: "started_date is a number, not ISO-8601 text; read with MessageOptions::timestamps_are_epoch_micros when the connector sends times as microseconds from the epoch". Rust's docs (`MessageOptions`) say `connect` sends milliseconds, and there is no option for them |
| 11 | debezium_date_is_days_since_epoch | - | n/a | [Timestamps] a DATE column; none of the event table's times is one |
| 12 | every_form_agrees_on_the_same_instant | - | n/a | [Timestamps] the transform's own property over its five forms; the forms Ekbatan's tables give: 6, 9, 10 |
| 13 | an_unlabelled_int64_is_refused_rather_than_assumed_to_be_micros | `json.rs` `the_other_form_is_refused_naming_the_option` | covered | [Timestamps] a JSON row carries no unit label at all: the unit is the caller's statement, and without it a number is refused, naming the option (Java names MicroTimestamp) |
| 14 | an_unparseable_iso_string_names_the_column_and_the_value | `json.rs` `times_are_exact_to_the_microsecond_on_both_sides_of_the_epoch` | differs | [Timestamps] Java names the column and the value ('not-a-timestamp'); Rust names the column only: "event_date is not an ISO-8601 time with a zone, such as 2026-07-31T10:15:30.123456Z" (Rust's readers never repeat a value) |
| 15 | null_names_the_column | `json.rs` `a_row_without_a_required_field_is_not_an_outbox_row` | covered | [Timestamps] a null required column is named: "not an outbox row: missing action_id, id" (the three times are required the same way) |
| 16 | a_string_passes_through | `json.rs` `a_debezium_row_is_read_whole` | covered | [Text] |
| 17 | null_is_returned_so_the_caller_can_leave_the_field_unset | `json.rs` `a_sentinel_row_reads_with_its_four_empty_fields` | covered | [Text] null `model_id`, `model_type`, `event_type`, `payload` read as `None` |
| 18 | sixteen_bytes_render_as_a_canonical_uuid | - | n/a | [Text] a BINARY(16) id is not Ekbatan's layout: PostgreSQL's UUID, MySQL's CHAR(36) and MariaDB's UUID reach Debezium's JSON as text (`twins` `rows_on_*`; `json.rs` `ids_are_the_36_character_form_java_reads`) |
| 19 | any_other_byte_length_is_refused_rather_than_guessed_at | - | n/a | [Text] as 18 |
| 20 | a_number_is_refused | `json.rs` `ids_are_the_36_character_form_java_reads` | covered | [Text] "id is not text: it holds a number" |

#### OutboxRecordsTest (19 cases) - ekbatan-events/streaming/debezium-smt/common/src/test/java/io/ekbatan/events/streaming/debeziumsmt/common/OutboxRecordsTest.java

Which Debezium records the transform encodes, skips, drops or fails on. Rust has no transform: its JSON reader is handed one row, and taking it out of Debezium's message, and skipping an update, a tombstone or a heartbeat, is the caller's step (the reference page's example does it, run by `docs_examples.rs` `the_json_example_reads_debezium_s_messages`: an update skipped, the sentinel skipped).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | an_insert_or_snapshot_read_is_encoded | - | n/a | [OutboxRows] the transform's choice of records |
| 2 | a_business_op_is_encoded_even_when_the_row_is_already_delivered | - | n/a | [OutboxRows] as above |
| 3 | an_already_unwrapped_row_is_encoded | - | n/a | [OutboxRows] as above |
| 4 | an_unwrapped_row_honours_a_carried_op | - | n/a | [OutboxRows] as above |
| 5 | an_unwrapped_row_with_neither_op_nor_delivered_is_encoded_but_warns | - | n/a | [OutboxRows] as above |
| 6 | a_wrapped_row_is_encoded_with_no_warning | - | n/a | [OutboxRows] as above |
| 7 | an_unwrapped_row_already_delivered_is_the_fanout_flip_and_is_skipped | - | n/a | [OutboxRows] as above |
| 8 | an_unwrapped_row_not_yet_delivered_is_the_insert_and_is_encoded | - | n/a | [OutboxRows] as above |
| 9 | the_delivered_flag_is_read_through_the_dialect_conversion | - | n/a | [OutboxRows] as above (the flag's forms: OutboxColumnsTest 1-3) |
| 10 | a_carried_op_takes_precedence_over_the_delivered_flag | - | n/a | [OutboxRows] as above |
| 11 | the_configured_column_names_are_what_is_looked_for | - | n/a | [OutboxRows] the transform's setting |
| 12 | a_non_business_op_is_skipped | - | n/a | [RecognisedButNotPublished] as 1 |
| 13 | a_change_event_with_no_after_row_is_skipped | - | n/a | [RecognisedButNotPublished] as 1 |
| 14 | a_heartbeat_is_dropped_not_passed_through | - | n/a | [DebeziumHousekeeping] as 1 |
| 15 | a_schema_change_record_is_dropped_not_passed_through | - | n/a | [DebeziumHousekeeping] as 1 |
| 16 | a_transaction_metadata_record_is_dropped_not_passed_through | - | n/a | [DebeziumHousekeeping] as 1 |
| 17 | a_row_from_another_table_fails_rather_than_being_discarded | - | n/a | [ForeignDataRows] as 1 |
| 18 | a_tombstone_is_skipped_so_pruning_the_outbox_cannot_unpublish_events | - | n/a | [Tombstones] as 1 |
| 19 | a_value_that_is_not_a_struct_fails | - | n/a | [Tombstones] as 1 |

#### PayloadSchemaBindingsTest (12 cases) - ekbatan-events/streaming/debezium-smt/common/src/test/java/io/ekbatan/events/streaming/debeziumsmt/common/PayloadSchemaBindingsTest.java

The transforms' `payload.schemas` and `payload.descriptors` settings, read by Kafka Connect. A Rust consumer hands each reader the payload's schema or type itself (`read_avro_payload(bytes, &schema)`, the app's prost type).

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_name_a_row_expects_is_namespace_then_format_then_event_type | - | n/a | the transform's setting |
| 2 | entries_are_parsed_in_declaration_order | - | n/a | as above |
| 3 | two_namespaces_may_share_an_event_name | - | n/a | as above |
| 4 | a_path_containing_a_colon_survives | - | n/a | as above |
| 5 | the_format_segment_must_match_the_transform | - | n/a | as above |
| 6 | a_key_without_a_namespace_and_format_is_rejected | - | n/a | as above |
| 7 | a_key_that_is_not_dot_separated_identifiers_is_rejected | - | n/a | as above |
| 8 | an_entry_with_no_path_is_rejected | - | n/a | as above |
| 9 | the_same_name_mapped_to_two_paths_is_rejected | - | n/a | as above |
| 10 | the_same_name_mapped_to_the_same_path_twice_is_accepted | - | n/a | as above |
| 11 | an_empty_mapping_is_rejected_rather_than_yielding_a_transform_that_encodes_nothing | - | n/a | as above |
| 12 | blank_entries_and_padding_are_tolerated | - | n/a | as above |

#### JsonToAvroTest (44 cases) - ekbatan-events/streaming/debezium-smt/avro/src/test/java/io/ekbatan/events/streaming/debeziumsmt/avro/JsonToAvroTest.java

The Avro transform writes the payload's JSON into the event's Avro record. A case whose record reaches Kafka is mapped to the Rust test reading that Avro value back (`record_to_json`, or `read_avro_payload` on a message Java wrote); `streaming_ported.rs` builds the record the case asserts, checks it against the case's schema, and reads it. A refusal puts nothing on Kafka.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | text_in_a_numeric_field_fails_instead_of_becoming_zero | - | n/a | [LeavesThatCanFail] a refusal: nothing reaches Kafka |
| 2 | a_number_too_large_for_an_int_fails_rather_than_wrapping | - | n/a | [LeavesThatCanFail] as 1 |
| 3 | a_number_in_a_string_field_keeps_its_text | `exact_numbers.rs` `avro_string_fields_keep_each_numbers_text` | covered | [LeavesThatCanFail] a string field holding a number's text, from a message Java wrote |
| 4 | a_boolean_in_a_string_field_fails | - | n/a | [LeavesThatCanFail] as 1 |
| 5 | well_typed_values_convert | `streaming_ported.rs` `well_typed_values_convert` | ported | [LeavesThatCanFail] {"s":"x","n":7,"b":true,"d":1.5} |
| 6 | a_field_missing_with_no_default_names_itself | - | n/a | [LeavesThatCanFail] as 1 |
| 7 | a_field_missing_with_a_default_takes_it | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [LeavesThatCanFail] the transform fills the default; the long it writes reads as a JSON number (`count`) |
| 8 | a_decimal_encodes_from_a_json_number | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [LogicalTypes] 77.10 at scale 2, from a message Java wrote |
| 9 | a_decimal_too_precise_for_the_scale_fails_rather_than_rounding | - | n/a | [LogicalTypes] as 1 |
| 10 | a_decimal_past_a_doubles_digits_encodes_exactly | `exact_numbers.rs` `avro_keeps_every_number` | covered | [LogicalTypes] 0.123456789012345678 at scale 18, from a message Java wrote |
| 11 | a_decimal_past_a_doubles_digits_too_precise_for_the_scale_fails | - | n/a | [LogicalTypes] as 1 |
| 12 | a_timestamp_accepts_both_a_number_and_an_iso_string | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [LogicalTypes] a timestamp-millis field, "2026-07-31T10:15:30.123Z" |
| 13 | timestamp_micros_is_scaled_not_truncated | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [LogicalTypes] "2026-12-30T00:55:50.123456Z" |
| 14 | a_number_is_taken_to_be_already_in_the_declared_unit | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [LogicalTypes] each field read in its schema's unit: millis, micros, nanos |
| 15 | timestamp_nanos_accepts_an_iso_string | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [LogicalTypes] "2026-12-30T00:55:50.123456789Z" |
| 16 | a_timestamp_beyond_the_range_of_its_unit_names_the_field | - | n/a | [LogicalTypes] as 1 |
| 17 | a_date_accepts_an_iso_string | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [LogicalTypes] "2026-12-30" |
| 18 | an_unparseable_timestamp_names_the_field_and_the_value | - | n/a | [LogicalTypes] as 1 |
| 19 | an_optional_field_is_decided_by_the_schema_alone | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape`, `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [Unions] a null union branch, and a union's string branch |
| 20 | text_in_a_long_or_string_union_picks_string_not_zero | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [Unions] `ref` ["null","long","string"] holding "ORDER-123", from a message Java wrote |
| 21 | a_number_in_the_same_union_still_picks_long | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [Unions] `ref` 42 |
| 22 | a_union_of_records_picks_the_branch_that_explains_the_payload | `streaming_ported.rs` `a_union_of_records_picks_the_branch_that_explains_the_payload` | ported | [Unions] {"method":{"kind":"card","last4":"1234"}} |
| 23 | a_value_matching_no_branch_names_the_field_and_what_was_tried | - | n/a | [Unions] as 1 |
| 24 | a_number_in_a_string_field_is_the_text_it_was_written_with | `exact_numbers.rs` `avro_string_fields_keep_each_numbers_text` | covered | [FollowsProtobuf] from a message Java wrote: 120.50, 60 digits, 1E-7, -0.01, 1180591620717411303424 among them; a string field reads as its text, whatever it holds |
| 25 | three_hundred_digits_arrive_whole | `exact_numbers.rs` `avro_string_fields_keep_each_numbers_text` | covered | [FollowsProtobuf] `unlimitedDecimal`, 300 decimal places |
| 26 | an_optional_string_takes_a_number_as_its_text | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | [FollowsProtobuf] a union's string branch reads as its text |
| 27 | a_number_in_a_union_with_a_number_branch_stays_a_number | `streaming_ported.rs` `a_number_in_a_union_with_a_number_branch_stays_a_number` | ported | [FollowsProtobuf] 42 and 1.5 |
| 28 | the_text_nan_in_a_union_with_a_string_branch_stays_text | `streaming_ported.rs` `the_text_nan_in_a_union_with_a_string_branch_stays_text` | ported | [FollowsProtobuf] "NaN" and "Infinity": the same JSON a double's NaN gives, so the app's type decides |
| 29 | nan_and_infinity_as_text_fill_a_double | `exact_numbers.rs` `avro_doubles_hold_nan_and_infinity`; `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [FollowsProtobuf] from a message Java wrote; `record_to_json` gives "NaN" |
| 30 | nan_and_infinity_as_text_fill_a_float | `streaming_ported.rs` `nan_and_infinity_as_text_fill_a_float` | ported | [FollowsProtobuf] "NaN", "Infinity", "-Infinity" |
| 31 | nan_as_text_fills_an_optional_double_and_a_union_without_a_string_branch | `streaming_ported.rs` `nan_as_text_fills_an_optional_double_and_a_union_without_a_string_branch` | ported | [FollowsProtobuf] {"d":"NaN"} and {"d":"-Infinity"} |
| 32 | any_other_text_in_a_double_fails_naming_the_three | - | n/a | [FollowsProtobuf] as 1 |
| 33 | a_number_in_an_enum_still_fails | - | n/a | [FollowsProtobuf] as 1 |
| 34 | a_refused_number_is_quoted_as_written | - | n/a | [FollowsProtobuf] as 1 |
| 35 | a_fraction_or_a_number_out_of_range_in_an_int_fails | - | n/a | [WholeNumbers] as 1 |
| 36 | a_fraction_or_a_number_out_of_range_in_a_long_fails | - | n/a | [WholeNumbers] as 1 |
| 37 | a_whole_value_written_with_a_fraction_or_an_exponent_passes | `streaming_ported.rs` `a_whole_value_written_with_a_fraction_or_an_exponent_passes` | ported | [WholeNumbers] 1, 100, 0, 2147483647; 10000000000, 9223372036854775807 |
| 38 | a_fraction_in_a_timestamp_or_a_date_fails | `avro.rs` `record_to_json_gives_each_avro_type_java_s_json_shape` | covered | [WholeNumbers] the refusals put nothing on Kafka; the whole date the case lets through reads as a date |
| 39 | a_number_past_the_range_of_a_double_or_a_float_fails_rather_than_turning_into_infinity | `streaming_ported.rs` `a_number_past_the_range_of_a_double_or_a_float_fails_rather_than_turning_into_infinity` | ported | [WholeNumbers] the refusals put nothing on Kafka; what the case lets through reads back: the largest double `1.7976931348623157e+308`, the largest float `340282350000000000000000000000000000000` (its own shortest text, Java's `3.4028235E38`, a float again), a float's "Infinity", 0.0 |
| 40 | a_fraction_in_a_union_of_int_and_double_goes_to_the_double | `streaming_ported.rs` `a_fraction_in_a_union_of_int_and_double_goes_to_the_double` | ported | [WholeNumbers] 1.5 and 7 |
| 41 | nested_records_and_arrays_convert_all_the_way_down | `streaming_ported.rs` `nested_records_and_arrays_convert_all_the_way_down` | ported | [Structure] [{"sku":"A","qty":2},{"sku":"B","qty":3}] |
| 42 | a_failure_deep_in_the_tree_reports_its_path | - | n/a | [Structure] as 1 |
| 43 | an_undeclared_payload_field_is_dropped_with_a_warning | - | n/a | [Drift] the transform drops the field and logs it; the record on Kafka lacks it |
| 44 | a_matching_payload_warns_about_nothing | - | n/a | [Drift] the transform's log |

#### OutboxToAvroTransformTest (27 cases) - ekbatan-events/streaming/debezium-smt/avro/src/test/java/io/ekbatan/events/streaming/debeziumsmt/avro/OutboxToAvroTransformTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | mysql_row_round_trips | `twins` `java_s_messages_for_mysql`, `rows_on_mysql`; `avro.rs` `an_avro_message_java_wrote_is_read_whole` | covered | Rust's own MySQL rows, through Java's transform, read back: the envelope is the row, `delivered` false from TINYINT(1) |
| 2 | postgres_row_round_trips | `twins` `java_s_messages_for_pg`, `rows_on_pg` | covered | |
| 3 | every_dialect_produces_identical_bytes_for_the_same_row | - | n/a | the transform's own property; Rust reads its one output (1, 2, and `twins` `java_s_messages_for_mariadb`) |
| 4 | the_published_consumer_api_can_read_what_this_smt_emits | `avro.rs` `an_avro_message_java_wrote_is_read_whole` | covered | single-object encoding, the fingerprint checked first |
| 5 | the_payload_is_framed_the_same_way_as_the_envelope | `avro.rs` `a_payload_turns_into_a_type_of_the_app_s_own`, `bytes_that_are_not_single_object_avro_are_refused` | covered | the payload read as single-object Avro |
| 6 | every_timestamp_field_declares_its_unit | `avro.rs` `the_envelope_schema_is_java_s_byte_for_byte` | covered | Rust's envelope schema is Java's `ActionEvent.avsc`, timestamp-micros included |
| 7 | a_consumer_applying_the_declared_unit_recovers_the_original_instant | `avro.rs` `an_avro_message_java_wrote_is_read_whole` | covered | the three times read as the instants Java wrote |
| 8 | declaring_the_unit_did_not_change_the_bytes | ekbatan-action-event lib test `avro::tests::canonical_forms_and_fingerprints_are_java_s` | covered | the canonical form leaves logical types out, as Java's does: the envelope's fingerprint is Java's |
| 9 | overriding_the_payload_column_still_populates_the_payload_field | - | n/a | the transform's setting |
| 10 | overriding_the_event_type_column_still_populates_the_event_type_field | - | n/a | as 9 |
| 11 | a_schema_that_declares_a_different_name_is_refused_at_startup | - | n/a | the transform's start-up check |
| 12 | a_row_with_no_namespace_column_is_refused | - | n/a | a refusal: nothing reaches Kafka |
| 13 | an_unconfigured_namespace_names_the_key_it_wanted | - | n/a | as 12 |
| 14 | a_malformed_payload_raises_a_data_exception_naming_the_event | - | n/a | as 12 |
| 15 | a_malformed_mapping_is_reported_by_config_validation | - | n/a | Kafka Connect's config validation |
| 16 | a_protobuf_key_is_reported_by_config_validation | - | n/a | as 15 |
| 17 | a_well_formed_mapping_passes_validation_without_touching_the_filesystem | - | n/a | as 15 |
| 18 | a_schema_field_with_no_column_binding_fails_at_startup | - | n/a | as 11 |
| 19 | a_column_whose_type_cannot_be_converted_raises_a_data_exception_naming_it | - | n/a | as 12 |
| 20 | sentinel_rows_are_dropped | `twins` `java_s_messages_for_pg`, `_mysql`, `_mariadb` | covered | Rust's sentinel row, given to Java's transform, gives no message ("Java drops the sentinel row") |
| 21 | the_payload_decodes_with_its_real_values | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json` | covered | the same payload: "Ada", 77.10, the time, `ref` "ORDER-123" |
| 22 | the_awkward_event_reaches_avro_with_every_digit | `exact_numbers.rs` `avro_keeps_every_number` | covered | every digit, from a message Java wrote |
| 23 | the_awkward_event_in_string_fields_holds_the_texts_protobuf_holds | `exact_numbers.rs` `avro_string_fields_keep_each_numbers_text`, `avro_doubles_hold_nan_and_infinity` | covered | |
| 24 | the_emitted_value_is_raw_bytes | - | n/a | Kafka Connect's value schema |
| 25 | debezium_housekeeping_is_dropped_rather_than_passed_through | - | n/a | as OutboxRecordsTest |
| 26 | a_row_from_another_table_raises_a_data_exception | - | n/a | as OutboxRecordsTest |
| 27 | a_tombstone_is_not_published | - | n/a | as OutboxRecordsTest |

#### OutboxToProtobufTransformTest (36 cases) - ekbatan-events/streaming/debezium-smt/protobuf/src/test/java/io/ekbatan/events/streaming/debeziumsmt/protobuf/OutboxToProtobufTransformTest.java

A Rust consumer reads the Protobuf payload with its own prost type, so how the transform writes a payload field (enums included) is prost's to read, not Ekbatan's code.

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | mysql_row_round_trips | `twins` `java_s_messages_for_mysql`, `rows_on_mysql`; `protobuf.rs` `a_protobuf_message_java_wrote_is_read_whole` | covered | |
| 2 | postgres_row_round_trips | `twins` `java_s_messages_for_pg`, `rows_on_pg` | covered | |
| 3 | the_awkward_event_reaches_protobuf_with_every_digit | `exact_numbers.rs` `protobuf_keeps_every_number_a_string_field_holds`, `the_protobuf_type_is_the_one_java_was_given` | covered | from a message Java wrote |
| 4 | every_dialect_produces_identical_bytes_for_the_same_row | - | n/a | as OutboxToAvroTransformTest 3 |
| 5 | overriding_the_payload_column_still_populates_the_payload_field | - | n/a | the transform's setting |
| 6 | overriding_the_event_type_column_still_populates_the_event_type_field | - | n/a | as 5 |
| 7 | every_timestamp_field_is_a_google_protobuf_timestamp | `protobuf.rs` `a_protobuf_message_java_wrote_is_read_whole`; ekbatan-action-event lib test `protobuf::tests::the_hand_written_envelope_has_java_s_fields` | covered | Rust reads fields 6, 7 and 12 as `google.protobuf.Timestamp` (`schemas/ActionEvent.proto`, Java's file) |
| 8 | the_encoded_timestamp_is_the_instant_that_went_in | `protobuf.rs` `a_protobuf_message_java_wrote_is_read_whole` | covered | |
| 9 | an_instant_before_1970_keeps_the_non_negative_nanos_protobuf_requires | `streaming_ported.rs` `an_instant_before_1970_keeps_the_non_negative_nanos_protobuf_requires` | ported | 1969-07-20T20:17:40.123456Z read back; the form with negative nanoseconds is refused: "event_date has nanoseconds outside 0 to 999,999,999, which no Timestamp may have" |
| 10 | a_timestamp_field_reverted_to_int64_is_refused_at_startup | - | n/a | the transform's start-up check |
| 11 | a_descriptor_set_missing_an_import_names_the_file_it_needs | - | n/a | as 10 |
| 12 | an_unchecked_protobuf_failure_is_reported_as_a_data_exception | - | n/a | a refusal: nothing reaches Kafka |
| 13 | a_value_a_field_cannot_take_is_reported_with_the_event_and_the_field | - | n/a | as 12 |
| 14 | an_enum_value_protobuf_would_drop_is_refused_naming_the_field_and_the_enum | - | n/a | as 12 |
| 15 | a_number_a_closed_enum_lacks_is_refused | - | n/a | as 12 |
| 16 | a_value_protobuf_reads_as_the_enum_passes_with_the_same_bytes | - | n/a | the transform's writing of a payload field; the consumer's prost type reads it |
| 17 | a_value_a_closed_enum_has_passes_with_the_same_bytes | - | n/a | as 16 |
| 18 | null_for_an_enum_field_of_its_own_clears_it_as_before | - | n/a | as 16 |
| 19 | protobuf_refuses_null_in_a_list_or_map_of_any_other_type | - | n/a | as 12 |
| 20 | what_protobuf_refuses_on_its_own_is_reported_as_before | - | n/a | as 12 |
| 21 | the_check_refuses_exactly_what_protobuf_would_drop_without_a_word | - | n/a | as 12 |
| 22 | a_key_the_descriptor_lacks_is_still_dropped_beside_a_valid_enum | - | n/a | as 16 |
| 23 | a_payload_type_with_no_enum_is_encoded_as_before | - | n/a | as 16 |
| 24 | a_name_the_enum_lacks_is_refused_as_deep_as_protobuf_reads | - | n/a | as 12 |
| 25 | a_payload_nested_deeper_than_protobuf_reads_is_refused_by_protobuf | - | n/a | as 12 |
| 26 | only_payload_types_that_can_hold_an_enum_are_checked | - | n/a | as 16 |
| 27 | a_malformed_mapping_is_reported_by_config_validation | - | n/a | Kafka Connect's config validation |
| 28 | an_avro_key_is_reported_by_config_validation | - | n/a | as 27 |
| 29 | a_well_formed_mapping_passes_validation_without_touching_the_filesystem | - | n/a | as 27 |
| 30 | a_schema_field_with_no_column_binding_fails_at_startup | - | n/a | as 10 |
| 31 | a_column_whose_type_cannot_be_converted_raises_a_data_exception_naming_it | - | n/a | as 12 |
| 32 | sentinel_rows_are_dropped | `twins` `java_s_messages_for_pg`, `_mysql`, `_mariadb` | covered | as OutboxToAvroTransformTest 20 |
| 33 | the_emitted_value_is_raw_bytes | - | n/a | Kafka Connect's value schema |
| 34 | debezium_housekeeping_is_dropped_rather_than_passed_through | - | n/a | as OutboxRecordsTest |
| 35 | a_row_from_another_table_raises_a_data_exception | - | n/a | as OutboxRecordsTest |
| 36 | a_tombstone_is_not_published | - | n/a | as OutboxRecordsTest |


Java's pipeline tests run Debezium, Kafka Connect with Java's transforms, Kafka, and consumers and a router written in the test sources (`EventRouter`, `RetryingEventConsumer` and its Avro and Protobuf kin: routing by model or event type, retries, a dead-letter topic). Rust has no router or Kafka consumer. What a Rust consumer reads from such a pipeline is covered by: `docs_examples.rs` `the_json_example_reads_debezium_s_messages` (Debezium 3.7's own JSON messages, recorded in the end-to-end run of 2026-12-20, for rows wallet-example wrote on PostgreSQL 17 and MySQL 8.4); `twins` `rows_on_*` and `java_s_messages_for_*` (Rust's rows on three databases, through Java's transforms). The end-to-end run itself (`twins` `e2e_migrate`, `e2e_write`, `e2e_read`, by hand with scripts/events-twins/streaming/e2e.sh) was not run by me.

#### EventStreamingIntegrationTest (7 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-json/src/test/java/io/ekbatan/test/event_pipeline/json/EventStreamingIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | action_event_flows_through_debezium_and_router_to_model_topic | `docs_examples.rs` `the_json_example_reads_debezium_s_messages` | covered | Debezium's own messages read into `ActionEvent`: namespace, model type, payload. The routing is the test's own |
| 2 | action_event_flows_through_debezium_and_router_to_event_type_topic | - | n/a | the test's own router (a topic per event type); the reading as 1 |
| 3 | single_event_routed_to_both_model_and_event_type_topics | - | n/a | as 2 |
| 4 | the_awkward_event_reaches_the_consumer_exactly | `exact_numbers.rs` `a_debezium_row_with_json_as_text_keeps_every_number`, `a_json_row_keeps_every_number` | covered | the awkward event's row, the two ways Debezium's JSON sends it: every number as written |
| 5 | sentinel_row_skipped_by_router | `docs_examples.rs` `the_json_example_reads_debezium_s_messages`; `json.rs` `a_sentinel_row_reads_with_its_four_empty_fields` | covered | the reference page's example skips the recorded sentinel row (`is_sentinel`) |
| 6 | selective_consumer_receives_only_deposit_events_not_create_events | - | n/a | as 2 (a Rust consumer filters on `event_type` itself) |
| 7 | failing_handler_retries_then_sends_to_dlq | - | n/a | the test's own consumer's retries and dead-letter topic |

#### EventStreamingAvroSmtIntegrationTest (4 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-avro-smt/src/test/java/io/ekbatan/test/event_pipeline/avro_smt/EventStreamingAvroSmtIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | wallet_created_event_is_fully_avro_encoded | `twins` `java_s_messages_for_pg`, `rows_on_pg` | covered | Rust's `WalletCreatedEvent` row on PostgreSQL, through Java's Avro transform: envelope and payload read back |
| 2 | wallet_deposit_event_is_fully_avro_encoded | `avro.rs` `a_java_written_payload_reads_into_natural_types_through_record_to_json`; `twins` `java_s_messages_for_pg` | covered | a decimal payload field at its scale, from messages Java wrote |
| 3 | the_awkward_event_reaches_avro_with_every_digit | `exact_numbers.rs` `avro_keeps_every_number`, `avro_string_fields_keep_each_numbers_text`, `avro_doubles_hold_nan_and_infinity` | covered | |
| 4 | sentinel_row_is_dropped_and_connector_continues | `twins` `java_s_messages_for_pg` | covered | as OutboxToAvroTransformTest 20 |

#### EventStreamingProtobufSmtIntegrationTest (4 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-protobuf-smt/src/test/java/io/ekbatan/test/event_pipeline/protobuf_smt/EventStreamingProtobufSmtIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | wallet_created_event_is_fully_protobuf_encoded | `twins` `java_s_messages_for_pg`, `rows_on_pg` | covered | |
| 2 | wallet_deposit_event_is_fully_protobuf_encoded | `protobuf.rs` `a_protobuf_message_java_wrote_is_read_whole`; `twins` `java_s_messages_for_pg` | covered | |
| 3 | the_awkward_event_reaches_protobuf_with_every_digit | `exact_numbers.rs` `protobuf_keeps_every_number_a_string_field_holds` | covered | |
| 4 | sentinel_row_is_dropped_and_connector_continues | `twins` `java_s_messages_for_pg` | covered | as OutboxToAvroTransformTest 20 |

#### MysqlSmtIntegrationTest (7 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-dialects-smt/src/test/java/io/ekbatan/test/event_pipeline/dialects/MysqlSmtIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_row_survives_the_whole_pipeline | `twins` `rows_on_mysql`, `java_s_messages_for_mysql` | covered | Rust's MySQL rows as Debezium's JSON carries them, then Java's Protobuf (and Avro) message, read back equal to the row |
| 2 | delivered_is_a_boolean_not_an_int16 | `twins` `rows_on_mysql`, `java_s_messages_for_mysql` | covered | TINYINT(1) in the row, false in the message |
| 3 | timestamps_arrive_as_instants_in_the_present | `twins` `rows_on_mysql`, `java_s_messages_for_mysql` | covered | DATETIME(6) microseconds to Timestamps, equal to the row's times |
| 4 | identifiers_are_uuid_strings | `twins` `rows_on_mysql`, `java_s_messages_for_mysql` | covered | CHAR(36) ids read as UUIDs |
| 5 | a_decimal_in_the_action_params_arrives_as_written | `exact_numbers.rs` `avro_keeps_every_number` | covered | `action_params` numbers (120.50 among them) from messages Java wrote, every digit |
| 6 | the_payload_and_action_params_survive | `twins` `rows_on_mysql`, `java_s_messages_for_mysql` | covered | |
| 7 | the_awkward_event_arrives_as_written | `exact_numbers.rs` `protobuf_keeps_every_number_a_string_field_holds` | covered | the reading half; the MySQL storage half is the event log's own tests (not in this part) |

#### MariadbSmtIntegrationTest (6 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-dialects-smt/src/test/java/io/ekbatan/test/event_pipeline/dialects/MariadbSmtIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_row_survives_the_whole_pipeline | `twins` `rows_on_mariadb`, `java_s_messages_for_mariadb` | covered | |
| 2 | delivered_is_a_boolean_not_an_int16 | `twins` `rows_on_mariadb`, `java_s_messages_for_mariadb` | covered | |
| 3 | timestamps_arrive_as_instants_in_the_present | `twins` `rows_on_mariadb`, `java_s_messages_for_mariadb` | covered | |
| 4 | native_uuid_columns_arrive_as_canonical_uuid_strings | `twins` `rows_on_mariadb`, `java_s_messages_for_mariadb` | covered | MariaDB's UUID column read as text, then as a UUID |
| 5 | the_payload_and_action_params_survive | `twins` `rows_on_mariadb`, `java_s_messages_for_mariadb` | covered | |
| 6 | the_awkward_event_arrives_as_written | `exact_numbers.rs` `protobuf_keeps_every_number_a_string_field_holds` | covered | as MySQL's 7 |

#### UnwrappedSmtIntegrationTest (3 cases) - ekbatan-integration-tests/event-pipeline/debezium-kafka-dialects-smt/src/test/java/io/ekbatan/test/event_pipeline/dialects/UnwrappedSmtIntegrationTest.java

| # | Java case | Rust test | status | note |
| --- | --- | --- | --- | --- |
| 1 | the_persister_writes_rows_that_are_not_yet_delivered | `docs_examples.rs` `the_json_example_reads_debezium_s_messages` | covered | each recorded Debezium message of a row wallet-example wrote carries `delivered` false |
| 2 | the_insert_is_published | - | n/a | the transform's choice of records on the unwrapped path (OutboxRecordsTest) |
| 3 | the_delivered_flip_publishes_nothing_further | - | n/a | as 2; on the wrapped JSON path the reference page's example skips the update (`docs_examples.rs`) |


- covered: an existing Rust test, named, that I ran, checks the same rule. For a transform case it is the Rust test reading what the case puts on Kafka.
- ported: my new test (wallet-example/tests/di_rules_ported.rs or ekbatan-action-event/tests/streaming_ported.rs), run.
- differs: the same input gives another outcome, or the message tells something else (accepted where Java refuses, another value or default, a value shown where Rust hides it, another hint). Java's output is from Java's assertion, Rust's from my run. Only the wording, Rust's path in front, or Rust's snake_case names, with the same outcome, is not a difference.
- n/a: the case checks something Java alone has (a bean, Spring's or SmallRye's API, Kafka Connect's settings, a refusal inside the transform that puts nothing on Kafka, the Java test's own router and consumers).

Counts: 444 cases. covered 153, ported 86, n/a 154, differs 51. Many differs rows are one rule counted once per DI module (Spring, Quarkus, Micronaut).


Commit 44c471f: a key written in two spellings inside `ekbatan.jobs` or `ekbatan.local_event_handler` was read without a word, the later one in byte order winning (`polling-interval: PT1S` beside `pollingInterval: PT9S` read as 9 seconds), where docs/reference/config-files.md says one key written twice is refused, and the rest of the file refuses it. Now refused naming both: "invalid configuration: ekbatan.jobs: 'polling-interval' and 'pollingInterval' are one key, written twice; keep one". Regression test `di_rules_ported.rs` `a_jobs_or_event_handler_key_written_twice_is_refused`, seen failing first (it read `polling_interval: Some(9s)`). Found beside Quarkus's `explicit_spelling_wins_over_alias`.


- wallet-example/tests/streaming_twins.rs `java_s_messages_for_*` reads Java answers recorded before Java's EKB-0113: there, Java's Avro transform refuses the `MeasuredProbeEvent` with `"NaN"` in a double field, and the test asserts `(checked, refused) == (9, 1)`. Java's transform now takes NaN and the infinities in a double (`JsonToAvroTest.nan_and_infinity_as_text_fill_a_double`, and the Avro pipeline's awkward event asserts `getNotANumber()` is NaN). A fresh run of scripts/events-twins/streaming/run.sh would likely write that message and fail the test's count. Not run: it needs a Java build.


No database:
- `cargo test -p wallet-example --test di_rules_ported`: 65 passed, 0 failed (63 before the regression test and the offset port; the regression test failed before the fix, as it should)
- `cargo test -p ekbatan --test config`: 36 passed, 0 failed
- `cargo test -p ekbatan --lib -- distributed_jobs::config local_event_handler::config distributed_jobs::registry action::aio::executor::tests::namespace`: 59 passed, 0 failed, 1 ignored (`twin_inputs_and_results`, ignored in the source)
- `cargo test -p ekbatan-action-event --all-features`: lib 4, action_event_ported 2, avro 11, docs_examples 4, exact_numbers 9, json 10, protobuf 3, robustness 8, tree_to_value 5, doc-tests 1: all passed, 0 failed
- `cargo test -p ekbatan-action-event --all-features --test streaming_ported`: 12 passed, 0 failed (one assertion of mine on the largest float was wrong at first and corrected to Rust's real text)
- `cargo test -p wallet-example --test streaming_twins java_s_messages`: 3 passed, 0 failed

Databases (PostgreSQL, MySQL, MariaDB, SQLite from the tests' own containers), one file at a time, `-- --test-threads=1`:
- `cargo test -p wallet-example --test config_file`: 7 passed, 0 failed
- `cargo test -p wallet-example --test handler_timeout`: 6 passed, 0 failed
- `cargo test -p wallet-example --test jobs_schema`: 5 passed, 0 failed
- `cargo test -p wallet-example --test actions`: 4 passed, 0 failed
- `cargo test -p wallet-example --test local_event_handler_ported`: 5 passed, 0 failed (the panics in its log are its handler's own, on purpose)
- `cargo test -p ekbatan --test data_source_config_ported -- --test-threads=1 left_out`: 2 passed, 0 failed, 17 filtered out
- `cargo test -p wallet-example --test streaming_twins rows_on -- --test-threads=1`: 3 passed, 0 failed, 6 filtered out

Lint: `cargo fmt --all`, `cargo clippy -p wallet-example --all-targets -- -D warnings`, `cargo clippy -p ekbatan --all-targets -- -D warnings`, `cargo clippy -p ekbatan-action-event --all-features --all-targets -- -D warnings`: clean.

Not run: the end-to-end pipeline by hand (scripts/events-twins/streaming/e2e.sh, `e2e_*`), wallet-example/tests/eventlog_schema.rs, and wallet-example/tests/event_handling_ported.rs (another agent's).

Nothing left: every case of the classes named is in a row above.


## Every differs case

The same rows as above, together: Java's output and Rust's, as the runs gave them.

| Java class | # | Java case | what happens |
| --- | --- | --- | --- |
| ActionSpecTest | 33 | assertThrows_fails_when_no_exception | Java: "Expected IllegalArgumentException to be thrown but nothing was thrown". Rust: "Expected the action to fail but nothing was returned as an error" (names no type). Pinned as it is |
| ActionSpecTest | 34 | assertThrows_fails_when_wrong_exception_type | Java: "Expected IllegalStateException but got IllegalArgumentException". Rust: "Expected action_spec_ported::IllegalStateException but got Action(IllegalArgumentException(\"boom\"))" (the expected type's full path, the error's `Debug`). Pinned as it is |
| DataSourceConfigValidationTest | 6 | should_reject_a_pool_timeout_that_is_not_more_than_zero | 0: Rust "pool_timeout must be more than zero (left out, it is 30 seconds)", Java's words. -1 and -30000 (from a file, `PT-0.001S`, `PT-30S`): Rust "...primary_config.pool_timeout cannot be negative"; Java "poolTimeout must be more than zero (left out, it is 30 seconds)" |
| DataSourceConfigValidationTest | 7 | should_reject_a_pool_timeout_below_hikaris_floor | 1, 100, 249 ms: Java refuses, "poolTimeout must be at least 250 ms (PT0.25S), HikariCP's floor"; Rust takes them (no HikariCP; bb8 takes any wait above zero) |
| DataSourceConfigValidationTest | 9 | a_pool_timeout_left_out_is_ekbatans_own_30_seconds | Java's config holds 30000; Rust's holds `None` and the pool waits 30 seconds: run on a SQLite pool of one, its connection held, the next statement failed after 30.0 s with "...timed out waiting for a connection from the pool after 30s (pool_timeout)" |
| DataSourceConfigValidationTest | 10 | should_reject_a_max_lifetime_that_is_not_more_than_zero | 0: Rust "max_lifetime must be more than zero (left out, it is 30 minutes); for practically no limit, write a long one, such as P30D"; Java "...write a long duration such as P30D". -1 and -1800000 (from a file): Rust "...max_lifetime cannot be negative" |
| DataSourceConfigValidationTest | 11 | should_reject_a_max_lifetime_below_hikaris_floor | 1 ms, 10 s, 29.999 s: Java refuses, "maxLifetime must be at least 30 seconds (PT30S); HikariCP replaces anything shorter with 30 minutes"; Rust takes them (no HikariCP) |
| DataSourceConfigValidationTest | 13 | a_max_lifetime_left_out_is_30_minutes | Java's config holds 1800000; Rust's holds `None`, and the pool applies 30 minutes (`persistence/connect.rs`, `MAX_LIFETIME`). The 30 minutes are read, not run (a run would take 30 minutes); `wallet-example/tests/max_lifetime.rs` runs a left-out lifetime keeping a connection |
| DataSourceConfigValidationTest | 16 | should_reject_a_leak_detection_threshold_hikari_would_silently_disable | 1000 ms: Java refuses, "leakDetectionThreshold must be 0 (disabled) or at least 2000 ms; Hikari disables anything smaller"; Rust takes it and warns about a connection held longer (Rust's own leak watch, no Hikari) |
| DataSourceConfigValidationTest | 21 | should_still_build_with_defaults_untouched | pool 10, no minimum idle, idle timeout or leak detection, as Java; `pool_timeout` and `max_lifetime` `None` where Java's hold 30000 and 1800000 (as 9 and 13) |
| DataSourceConfigDialectTest | 2 | rejects_a_url_it_cannot_recognise | `not-a-jdbc-url`: Java "Cannot determine the database dialect ..."; Rust "The URL starts with no scheme (such as postgres://) to tell the database by. A URL is written postgres://host:5432/db (or postgresql://), mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the file>, with the login in username and password." |
| DataSourceConfigDialectTest | 3 | rejects_a_recognised_but_unsupported_database_with_a_distinct_message | `jdbc:h2:mem:test`: Java "... does not support ... PostgreSQL, MySQL, MariaDB"; Rust "The URL is a JDBC URL (jdbc:h2:...), which is the Java port's form. Here a URL is written ..." A distinct message, as Java asks, in other words; `sqlserver://db1/orders`: "The URL starts 'sqlserver://', which is not read here. ..." |
| ShardingConfigYamlTest | 1 | should_deserialize_full_sharding_config_from_yaml | every field as Java's; the data source properties use PostgreSQL names tokio-postgres reads (`application_name`, `keepalives`, `connect_timeout`; Java's `ApplicationName` and `ha.enableJMX` are refused by name on PostgreSQL in Rust). Differs on a boolean value: Java keeps `true` as "true"; Rust writes it on PostgreSQL as tokio-postgres reads a switch, "1" (MySQL's `prefer_socket: true` stays "true", run in a probe) |
| ShardingConfigJacksonBindingTest | 1 | should_deserialize_full_sharding_config_from_yaml | as ShardingConfigYamlTest 1 (a PostgreSQL boolean property is "1") |
| ShardingConfigJacksonBindingTest | 7 | should_refuse_a_policy_value_that_names_neither | `shrug`: Java "unknownShardPolicy must be 'useDefaultShard' or 'fail'"; Rust "ekbatan.sharding.unknown_shard_policy must be USE_DEFAULT_SHARD or FAIL" |
| DatabaseRegistryFromConfigTest | 5 | should_fail_when_default_shard_not_in_config | Java "defaultShard must reference a registered database"; Rust `Error::Config` "default_shard 9/9 is not one of the configured shards" |
| DatabaseRegistryFromConfigTest | 8 | should_fail_on_an_unregistered_shard_when_configured_to | Java "... is not registered and unknownShardPolicy is FAIL"; Rust `Error::UnknownShard(9/9)`, "no database for shard 9/9" |
| DataSourceConfigDurationBindingTest | 1 | idle_timeout_reads_an_iso_duration_as_milliseconds | seven of Java's eight values read the same (`pt10m`, `PT0,25S`, spaces around); `PT0S`: Java takes it, Rust refuses "...: idle_timeout must be more than zero (left out, it is 10 minutes)" (bb8 panics on zero) |
| DataSourceConfigDurationBindingTest | 6 | a_configuration_without_a_pool_timeout_gets_30_seconds | Java's config holds 30000; Rust's holds `None` and the pool waits 30 s (run in `data_source_config_ported.rs`) |
| DataSourceConfigDurationBindingTest | 7 | a_configuration_without_a_max_lifetime_gets_30_minutes | Java's config holds 1800000; Rust's holds `None` and the pool applies 30 minutes |
| DataSourceConfigDurationBindingTest | 8 | a_bare_number_is_refused_with_what_it_used_to_mean | Java tells the written number's old meaning ("60000 is PT1M", "-5 is PT-0.005S", "5 is PT0.005S", "0 is PT0S"); Rust always says "(it used to mean milliseconds: 600000 is PT10M)"; `1e3`: Java gives the hint, Rust reads it as other text, "...idle_timeout must be an ISO-8601 duration such as PT10M" |
| DataSourceConfigDurationBindingTest | 9 | a_bare_pool_timeout_is_refused_without_an_old_meaning | Java "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused"; Rust adds "(it used to mean milliseconds: 30000 is PT30S)": Rust's pool wait was `connection_timeout` in milliseconds until 2026-12-16 |
| DataSourceConfigDurationBindingTest | 11 | a_number_written_as_a_number_is_refused_too | 60000: Java "leakDetectionThreshold must be an ISO-8601 duration such as PT1M; a bare number is refused (it used to mean milliseconds: 60000 is PT1M)"; Rust "...leak_detection_threshold must be an ISO-8601 duration such as PT30S, or PT0S for off; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" |
| DataSourceConfigDurationBindingTest | 12 | text_that_is_not_an_iso_duration_is_refused_without_the_bare_number_hint | Java ends "..., but was '<text>'"; Rust "...idle_timeout must be an ISO-8601 duration such as PT10M", no value shown (by design); neither gives the hint |
| DataSourceConfigDurationBindingTest | 13 | a_fraction_of_a_millisecond_is_refused_not_rounded | Java refuses `PT0.0005S` and `PT1.0000001S`; Rust keeps 500 us and 1.0000001 s |
| DataSourceConfigDurationBindingTest | 14 | a_duration_too_long_for_milliseconds_is_refused | Java refuses `PT10000000000000000S`; Rust keeps it, and a SQLite pool with it in all four settings lends and takes back connections (`a_pool_takes_a_duration_of_any_length_in_each_setting`) |
| DataSourceConfigDurationBindingTest | 15 | a_blank_value_leaves_the_setting_unset | Java reads `""` and `"   "` as left out; Rust refuses, "...idle_timeout must be an ISO-8601 duration such as PT10M" (each key with its example) |
| DataSourceConfigDurationBindingTest | 16 | the_range_rules_stay_as_they_were | negative idle timeout: Java's words; leak detection `PT1S`: Java refuses (Hikari's 2 s), Rust takes it |
| DataSourceConfigDurationBindingTest | 17 | the_pool_timeout_range_holds_for_configuration_too | zero: Java's words; `PT0.249S`: Java refuses (HikariCP's floor), Rust takes it; `PT0.25S` both |
| DataSourceConfigDurationBindingTest | 18 | the_max_lifetime_range_holds_for_configuration_too | zero: "...write a long one, such as P30D" (Java: "a long duration such as"); `-PT30M`: Rust "cannot be negative", Java the zero message; `PT29.999S`: Java refuses, Rust takes it; `PT30S`, `P30D` both |
| DataSourceConfigDurationBindingTest | 19 | hikaris_name_for_the_pool_timeout_is_refused_with_a_pointer_to_ekbatans | refused with a pointer in both; Java "connectionTimeout is HikariCP's name for this setting; write poolTimeout (pool-timeout) instead"; Rust "...connectionTimeout means nothing here; rename it to pool_timeout, the wait for a connection from the pool" |
| DataSourceConfigCredentialsTest | 4 | driver_settings_are_kept_exactly_as_written | in code kept as given (a list); from a config file, names as written and values as text, but in the names' sorted order, not the file's ("options, application_name, keepalives" read as "application_name, keepalives, options"), and a PostgreSQL boolean becomes "1"; Java keeps the order and "true" |
| DataSourceConfigCredentialsTest | 5 | a_nested_block_is_refused_with_a_hint | Java "... nested block ... ha.enableJMX"; Rust "...data_source_properties.ha must be a single value: no driver setting holds a map or a list (a dotted name split by mistake?)" |
| DataSourceConfigUrlCredentialsTest | 3 | refuses_any_other_secret_and_points_to_data_source_properties | Java points to data-source-properties; Rust "The URL carries a secret (its 'sslpassword' setting). Remove it..." (no Rust driver reads them). `azure.clientSecret` is not on Rust's list: refused as "data_source_properties 'azure.clientSecret' is not a setting read for PostgreSQL ...", value not shown. Java's two AWS wrapper URLs have no Rust form |
| DataSourceConfigUrlCredentialsTest | 4 | refuses_any_other_user_name_and_points_to_data_source_properties | Java "carries a user name"; Rust refuses `idpUsername`, `dbUser`, `azure.username` as settings its drivers don't read ("data_source_properties 'dbUser' is not a setting read for MySQL and MariaDB ..."), "jane" never shown |
| DataSourceConfigUrlCredentialsTest | 7 | accepts_a_url_whose_password_the_driver_takes_from_a_file | Java takes `service=orders` (pgjdbc reads the service file); Rust refuses "data_source_properties 'service' is not a setting read for PostgreSQL ..." (tokio-postgres reads no service file) |
| DataSourceConfigUrlCredentialsTest | 8 | checks_a_url_whose_driver_is_not_on_the_classpath | Java names "'ssl.key.password' setting" as a secret; Rust refuses it as a setting PostgreSQL's driver doesn't read; value not shown |
| DataSourceConfigUrlCredentialsTest | 9 | accepts_a_url_without_a_user_name_or_a_secret | Rust's forms accepted, but the URL kept is not the one given (Java asserts it is): the query's settings move to `data_source_properties` and `mariadb://` is kept as `mysql://` (dialect MariaDB). Java's three Connector/J settings whose names hold "password" (`disconnectOnExpiredPasswords`, `passwordCharacterEncoding`) are refused as settings mysql_async doesn't read |
| JdbcUrlCredentialsTest | 15 | a_setting_with_no_value_carries_nothing_and_is_accepted | kept whole in a PostgreSQL URL (`DataSourceConfig::new`), `?password=` is taken as in Java; through `from_url`, as a config file makes it, the query's settings become properties, where `user` and `password` are refused whatever their value: "'password' does not belong in data_source_properties, where it would silently win over password; set password instead"; on MySQL, `?user` is refused either way ("url's 'user' setting is not a setting read for MySQL and MariaDB") |
| JdbcUrlCredentialsTest | 23 | a_login_before_an_at_and_other_secrets_are_named_together | Java names three; Rust names the login before the '@' and `sslpassword`, not `idpUsername` (Java's AWS wrapper setting, not on Rust's list): "The URL carries a user name and a password before an '@' - set username and password instead; a secret (its 'sslpassword' setting) - remove it: ..." |
| UuidBinaryConverterTest | 3 | to_converts_uuid_to_16_bytes | Java writes 16 bytes; Rust writes the 36-character text, refused: "Data too long for column 'uid' at row 1" |
| UuidBinaryConverterTest | 5 | round_trip_preserves_value | the write is refused as in 3 |
| UuidBinaryConverterTest | 6 | round_trip_preserves_well_known_uuid | as 5, the nil UUID |
| TextObjectNodeConverterTest | 5 | a_copy_writes_the_text_back_unchanged | numbers exact, keys sorted: Java `{"modelId":"w-1","modelName":"Wallet","amount":19.99,"newBalance":120.50,"big":12345678901234567.89,"large":12345678.91}` unchanged; Rust `{"amount":19.99,"big":12345678901234567.89,"large":12345678.91,"modelId":"w-1","modelName":"Wallet","newBalance":120.50}` (ekbatan's serde_json has no `preserve_order`) |
| TextObjectNodeConverterTest | 6 | to_converts_object_node_to_compact_text | Java `{"b":"two","a":120.50}`; Rust `{"a":120.50,"b":"two"}` |
| TextObjectNodeConverterTest | 7 | from_refuses_text_that_is_not_json | Java "Failed to convert JSON text to ObjectNode"; Rust (serde_json) "expected ident at line 1 column 2" |
| JSONObjectNodeConverterTest | 8 | a_copy_writes_the_numbers_back_as_written | every digit kept, but the exponent's E comes back small: Java `{"amount":120.50,"rate":0.123456789012345678,"tiny":1E-7}`; Rust `{"amount":120.50,"rate":0.123456789012345678,"tiny":1e-7}` |
| JSONBObjectNodeConverterTest | 8 | a_copy_writes_the_numbers_back_as_written | every digit kept, but the exponent's E comes back small: Java `{"amount":120.50,"rate":0.123456789012345678,"tiny":1E-7}`; Rust `{"amount":120.50,"rate":0.123456789012345678,"tiny":1e-7}` |
| JSONArrayNodeConverterTest | 8 | a_copy_writes_the_numbers_back_as_written | every digit kept, but the exponent's E comes back small: Java `[120.50,0.123456789012345678,1E-7]`; Rust `[120.50,0.123456789012345678,1e-7]` |
| JSONBArrayNodeConverterTest | 8 | a_copy_writes_the_numbers_back_as_written | every digit kept, but the exponent's E comes back small: Java `[120.50,0.123456789012345678,1E-7]`; Rust `[120.50,0.123456789012345678,1e-7]` |
| TransactionManagerTest | 10 | rolls_back_when_the_block_throws_an_error | Java: `rollback()` called, connection `release`d, never evicted, the `AssertionError` rethrown. Rust (run on all 4): a panicking block gets no rollback from the framework; the transaction is dropped while unwinding and the pool closes its connection (0 open, 0 idle: thrown away, not given back); the database discards the transaction (nothing committed); the panic comes out. The test pins this |
| ActionExecutorTracingTest | 6 | retry_records_events_and_count_on_action_span | Java: one `retry` event, `retry.count` 1, `retry.exception` "StaleRecordException", span `ekbatan.action.retry.count` 1. Rust: the same except `retry.exception` "StaleRecord" (Rust names the retry rule; already recorded as A6 in docs/ACTIONS-LEDGER.md). The test pins "StaleRecord" |
| ActionExecutorTracingTest | 11 | partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error | Java: the three partial-commit attributes, persist span ERROR, execute span ERROR, outcome "error". Rust (shard B panics): the three attributes are set (`partial_commit_failure` true, `committed_shards` "[0/0]", `failed_shard` "1/0"), but the persist and execute spans end with status Unset and the execute span has no `ekbatan.action.outcome`. The test pins this |
| ActionExecutorTracingTest | 12 | an_error_from_perform_is_recorded_on_the_perform_span | Java: perform and execute spans ERROR. Rust (`perform` panics): both end with status Unset (a span dropped while unwinding is just ended). The test pins this |
| BaseRepositoryTest | 18 | should_throw_StaleRecordException_when_updating_stale_version | The message only; the rest matches (a stale refusal, the row at version 2 with the first writer's balance). Java: `Model Dummy[id=<id>, version=1] was concurrently modified or not found` (asserts it contains "was concurrently modified or not found"). Rust: `Error::StaleRecord { table: "wallets", version: 1, .. }`, `wallets <id> is no longer at version 1` (pinned). Wording already judged fine: EVENTS-PARITY-LEDGER P9 (EKB-0214) |
| BaseRepositoryTest | 19 | should_throw_StaleRecordException_when_updating_stale_version_with_update_method | As #18, through `update`: Java `... was concurrently modified or not found`; Rust `wallets <id> is no longer at version 1` |
| BaseRepositoryTest | 22 | should_throw_optimistic_lock_exception_when_updateAll_with_stale_versions | The message only. Java: `Expected to update 2 records but only updated 1`. Rust: `Error::StaleRecords { table: "wallets", expected: 2, updated: 1 }`, `expected to update 2 rows of wallets but updated 1` (pinned). Same effect as Java: the one statement runs in no transaction, so dummy2's row stays changed (balance 9, version 2) beside the refused dummy1 |
| BaseRepositoryTest | 37 | should_throw_EntityNotFoundException_when_getById_with_non_existent_id | The message only. Java: `No entity found with id: Dummy[id=<id>]`. Rust: `Error::NotFound { table: "wallets", id }`, `no row <id> in wallets`; on notifications `no row <id> in notifications` (both pinned) |
| PostgresKeyedLockProviderTest | 11 | acquire_sql_failure_should_release_connection_and_throw | Java: `LockAcquisitionException` "Failed to acquire lock for key k" with the `SQLException` as cause; the connection released to the pool, never evicted. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: division by zero" (source `Error::Database`); the connection closed (pool: 0 open), not given back. SQLite: "... database error: database is locked", closed |
| PostgresKeyedLockProviderTest | 19 | try_acquire_zero_wait_sql_failure_should_throw_and_release | Java: `RuntimeException` with the `SQLException` as cause; connection released, never evicted. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: division by zero"; connection closed (SQLite's counterpart runs as MySQL's `try_acquire_sql_failure_should_throw_and_release`) |
| PostgresKeyedLockProviderTest | 22 | try_acquire_positive_wait_other_sql_error_should_throw | Java: `RuntimeException` with the SQL cause; `SET lock_timeout = 0` sent; connection released. Rust: `Error::Lock` (database error); the reset sent as well; connection closed |
| PostgresKeyedLockProviderTest | 23 | try_acquire_set_lock_timeout_failure_should_release_and_throw | Java: exception; the lock never run; connection released. Rust: `Error::Lock`; only `SET lock_timeout = 1000` sent (no lock, no reset); connection closed |
| PostgresKeyedLockProviderTest | 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | Java: the interrupted holder's second acquire returns a lease at once (re-entry). Rust: no interrupt flag and no re-entry (LOCKS-LEDGER LK4): the holder's own acquire is still waiting after 500 ms; its zero-wait try gives `None` |
| MySQLKeyedLockProviderTest | 11 | acquire_sql_failure_should_release_connection_and_throw | Java: `LockAcquisitionException` "Failed to acquire lock for key k", `SQLException` cause; connection released. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: database error: Table 'test.nowhere' doesn't exist"; connection closed |
| MySQLKeyedLockProviderTest | 13 | acquire_null_response_should_release_and_throw | Java: `LockAcquisitionException` containing "server-side error", not retried; connection released. Rust: `Error::Lock` "lock 'test-key-...' could not be acquired: GET_LOCK returned NULL (server-side error)", asked once; connection closed |
| MySQLKeyedLockProviderTest | 17 | close_lease_should_return_connection_when_release_lock_returns_zero | Java: connection released to the pool, not evicted. Rust: WARN "Lock 'test-key-...' was no longer held by its connection when released (the database answered 0); closing the connection"; connection closed. SQLite (row deleted from outside): the same |
| MySQLKeyedLockProviderTest | 18 | close_lease_should_return_connection_when_release_lock_returns_null | Java: connection released. Rust: WARN "... (the database answered NULL); closing the connection"; connection closed |
| MySQLKeyedLockProviderTest | 21 | try_acquire_null_response_should_throw | Java: `LockAcquisitionException` containing "server-side error" (not an empty result); connection released. Rust: `Error::Lock` "... GET_LOCK returned NULL (server-side error)"; connection closed |
| MySQLKeyedLockProviderTest | 22 | try_acquire_sql_failure_should_throw_and_release | Java: exception with the SQL cause; connection released. Rust: `Error::Lock` "... database error: Table 'test.nowhere' doesn't exist" (SQLite: "database is locked"); connection closed |
| MySQLKeyedLockProviderTest | 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | Java: re-enters at once. Rust: not re-entrant (LK4): the holder's own acquire is still waiting after 500 ms; its try gives `None` |
| MariaDBKeyedLockProviderTest | 11 | acquire_sql_failure_should_release_connection_and_throw | Java: released. Rust: `Error::Lock` "... database error: Table 'test.nowhere' doesn't exist"; closed |
| MariaDBKeyedLockProviderTest | 13 | acquire_null_response_should_release_and_throw | Java: "server-side error", released. Rust: `Error::Lock` "... GET_LOCK returned NULL (server-side error)", asked once; closed |
| MariaDBKeyedLockProviderTest | 17 | close_lease_should_return_connection_when_release_lock_returns_zero | Java: released. Rust: WARN "... (the database answered 0); closing the connection"; closed |
| MariaDBKeyedLockProviderTest | 18 | close_lease_should_return_connection_when_release_lock_returns_null | Java: released. Rust: WARN "... (the database answered NULL); closing the connection"; closed |
| MariaDBKeyedLockProviderTest | 21 | try_acquire_null_response_should_throw | Java: released. Rust: `Error::Lock` (server-side error); closed |
| MariaDBKeyedLockProviderTest | 22 | try_acquire_sql_failure_should_throw_and_release | Java: released. Rust: `Error::Lock` (database error); closed |
| MariaDBKeyedLockProviderTest | 30 | interrupted_thread_should_still_re_enter_a_lock_it_already_holds | Java: re-enters. Rust: not re-entrant, still waiting after 500 ms |
| PostgresKeyedLockProviderIntegrationTest | 12 | reentry_same_thread_should_not_block_or_borrow_extra_connections | Java: the same thread's second acquire is held at once, on the outer's connection (1 connection lent). Rust (not re-entrant, LK4): the same task's second acquire is still waiting after 1 s, on a second connection (2 lent) |
| PostgresKeyedLockProviderIntegrationTest | 13 | reentry_inner_close_should_not_release_underlying_lock | Java: an inner lease, closed, leaves the outer held. Rust: no inner lease (the same task's try gets `None`); the outer stays held, others can't have the key |
| PostgresKeyedLockProviderIntegrationTest | 14 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | Java: outer closed first, the inner keeps the key until it closes. Rust: no inner lease (`None`); the outer's release frees the key at once |
| PostgresKeyedLockProviderIntegrationTest | 15 | reentry_inner_max_hold_should_be_ignored | Java: the inner's 50 ms hold is ignored, both held after 200 ms. Rust: no inner lease (`None`); the outer is held after 200 ms |
| PostgresKeyedLockProviderIntegrationTest | 17 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | Java: the holder's zero-wait try gets a lease at once. Rust: `None` |
| PostgresKeyedLockProviderIntegrationTest | 18 | reentry_inner_close_should_be_idempotent | Java: an inner lease closed three times counts down once; the outer still holds. Rust: no inner lease, and a lease can't be released twice (`release` takes it); the outer's one release frees the key |
| MySQLKeyedLockProviderIntegrationTest | 13 | reentry_same_thread_should_not_block_or_borrow_extra_connections | Java: held at once, 1 connection. Rust: still waiting after 1 s, 2 connections lent |
| MySQLKeyedLockProviderIntegrationTest | 14 | reentry_inner_close_should_not_release_underlying_lock | Java: inner lease closed, outer held. Rust: no inner lease (`None`), outer held |
| MySQLKeyedLockProviderIntegrationTest | 15 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | Java: held until the inner closes. Rust: no inner lease; the outer's release frees the key |
| MySQLKeyedLockProviderIntegrationTest | 16 | reentry_inner_max_hold_should_be_ignored | Java: inner hold ignored. Rust: no inner lease; outer held after 200 ms |
| MySQLKeyedLockProviderIntegrationTest | 18 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | Java: a lease at once. Rust: `None` |
| MySQLKeyedLockProviderIntegrationTest | 19 | reentry_inner_close_should_be_idempotent | Java: counts down once. Rust: no inner lease; a second release doesn't compile |
| MariaDBKeyedLockProviderIntegrationTest | 13 | reentry_same_thread_should_not_block_or_borrow_extra_connections | Java: held at once, 1 connection. Rust: still waiting after 1 s, 2 connections lent |
| MariaDBKeyedLockProviderIntegrationTest | 14 | reentry_inner_close_should_not_release_underlying_lock | Java: inner lease closed, outer held. Rust: no inner lease (`None`), outer held |
| MariaDBKeyedLockProviderIntegrationTest | 15 | reentry_outer_close_first_should_keep_lock_held_until_inner_closes | Java: held until the inner closes. Rust: the outer's release frees the key |
| MariaDBKeyedLockProviderIntegrationTest | 16 | reentry_inner_max_hold_should_be_ignored | Java: inner hold ignored. Rust: no inner lease; outer held |
| MariaDBKeyedLockProviderIntegrationTest | 18 | reentry_try_acquire_should_succeed_immediately_with_zero_wait | Java: a lease at once. Rust: `None` |
| MariaDBKeyedLockProviderIntegrationTest | 19 | reentry_inner_close_should_be_idempotent | Java: counts down once. Rust: no inner lease |
| EventHandlerRegistryBuilderTest | 9 | withHandler_refuses_a_zero_limit_naming_the_handler | Java, at `withHandler`: "Handler 'alpha' returned a timeout() of PT0S; it must be more than zero, or Optional.empty() to use the job's handlerTimeout". Rust, at `build()`: "Handler 'limited' returned a timeout() of PT0S; it must be more than zero, or None to use the job's handler_timeout" |
| LocalEventHandlerConfigJacksonBindingTest | 6 | a_bare_number_is_refused_with_what_it_used_to_mean | Java (10 and "10"): "ekbatan.local-event-handler.fanout-poll-delay must be an ISO-8601 duration such as PT1S; a bare number is refused (it used to mean seconds: 10 is PT10S)", the example per key (PT1S, PT1S, PT5M, P7D). Rust, every key: "ekbatan.local_event_handler.fanout_poll_delay must be a positive ISO-8601 duration such as PT1S": no old meaning, PT1S for all four |
| LocalEventHandlerConfigJacksonBindingTest | 7 | a_bare_number_for_the_handler_timeout_is_refused_without_an_old_meaning | Java: "ekbatan.local-event-handler.handling-handler-timeout must be an ISO-8601 duration such as PT1M; a bare number is refused". Rust: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| LocalEventHandlerConfigJacksonBindingTest | 8 | the_handler_timeout_switch_reads_only_true_or_false | "true" read in both. "off": Java's message contains "off"; Rust's is "ekbatan.local_event_handler.handling_handler_timeout_enabled must be true or false", the value not repeated |
| LocalEventHandlerConfigJacksonBindingTest | 10 | text_that_is_not_an_iso_duration_names_the_setting | Java: "ekbatan.local-event-handler.handling-retention-window must be an ISO-8601 duration such as P7D, but was '7d'". Rust: "ekbatan.local_event_handler.handling_retention_window must be a positive ISO-8601 duration such as PT1S" |
| ActionEventTest, json | 1 | an_action_event_round_trips_through_jackson | Java writes the event with Jackson (camelCase keys) and reads every field back. Rust's `ActionEvent` is read-only (from the outbox row, column names): no writer, and Java's JSON is refused: "not an outbox row: missing action_id, action_name, action_params, completion_date, event_date, started_date" |
| JobsConfigJacksonBindingTest | 9 | a_bare_number_is_refused_with_what_it_used_to_mean | Java: "ekbatan.jobs.polling-interval must be an ISO-8601 duration such as PT10S; a bare number is refused (it used to mean seconds: 10 is PT10S)" (and 3, 0, -5, 1.5 likewise). Rust, written as text: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was '10'"; written as a number: "... such as PT10S (a bare number is refused: is it seconds or millis?), but was 10" |
| JobsConfigJacksonBindingTest | 11 | a_blank_value_leaves_the_setting_unset | Java: unset. Rust: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was ''" |
| JobsConfigJacksonBindingTest | 12 | text_that_is_not_an_iso_duration_names_the_setting | the example only. Java: "ekbatan.jobs.shutdown-max-wait must be an ISO-8601 duration such as PT30M, but was '30 minutes'". Rust: "... such as PT10S or PT0.5S, but was '30 minutes'" |
| JobsConfigJacksonBindingTest | 13 | the_range_rules_stay_as_they_were | PT0S the same ("ekbatan.jobs.polling_interval must be positive, but was PT0S. ..."). -PT1S: Java "ekbatan.jobs.shutdown-max-wait cannot be negative, but was PT-1S."; Rust "... but was -PT1S." (the text as written) |
| JobsConfigSchemaTest | 7 | a_configured_name_that_breaks_the_rule_is_refused | Java's root cause: "schema must be 1 to 63 ...; got 'Orders'". Rust names the setting by its path: "ekbatan.jobs.schema must be 1 to 63 ...; got 'Orders'" |
| ConfigDurationsTest | 1 | reads_what_duration_parse_reads | all the same but -PT5S: Java PT-5S; Rust `None` (a `Duration` can't be negative; each reader refuses it) |
| ConfigDurationsTest | 2 | a_missing_or_blank_value_is_not_set | null: unset in both. "", " ", "\t": Java unset; Rust refused: jobs "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was ''", a datasource "<ds>.idle_timeout must be an ISO-8601 duration such as PT10M" |
| ConfigDurationsTest | 3 | a_bare_number_says_what_it_used_to_mean_in_seconds | Java: "ekbatan.x.wait must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean seconds: 30 is PT30S)". Rust: "ekbatan.jobs.shutdown_max_wait must be an ISO-8601 duration such as PT10S or PT0.5S, but was '30'" (30, 007, -1, 86400, 2.5, .5, 99999999999999999999) |
| ConfigDurationsTest | 5 | anything_else_is_refused_with_the_value_written_and_no_bare_number_hint | no bare-number hint in either. Java: "... such as PT30S, but was '<written>'". Rust jobs: "... such as PT10S or PT0.5S, but was '<written>'"; a datasource: "<ds>.idle_timeout must be an ISO-8601 duration such as PT10M", no value (all 15 values) |
| ConfigDurationsTest | 6 | millis_holds_whole_milliseconds_exactly | PT0.001S, PT10M, P1D the same lengths. PT0S: Java 0; Rust "<ds>: idle_timeout must be more than zero (left out, it is 10 minutes)". -PT1S: Java -1000; Rust "<ds>.idle_timeout cannot be negative" |
| ConfigDurationsTest | 7 | millis_refuses_a_fraction_of_a_millisecond_rather_than_round_it | Java: "idleTimeout must be a whole number of milliseconds, but was PT0.0001S". Rust keeps 100 us, 1.5 ms, 1 s + 1 ns |
| ConfigDurationsTest | 8 | millis_refuses_a_duration_too_long_to_count | Java: "idleTimeout is too long to hold in milliseconds, but was PT2777777777777H46M40S". Rust holds 10^16 seconds; no panic |
| ConfigDurationsTest | 9 | new_millis_refuses_a_bare_number_without_an_old_meaning | Java: "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused". Rust: "<ds>.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" (Rust's pool wait was `connection_timeout` in ms until 2026-12-16) |
| ConfigDurationsTest | 10 | new_duration_refuses_a_bare_number_without_an_old_meaning | Java: "handlerTimeout must be an ISO-8601 duration such as PT1M; a bare number is refused". Rust: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| ConfigDurationsTest | 11 | new_duration_reads_and_refuses_everything_else_as_parse_does | " PT0.5S " 500 ms in both. " ": Java unset, Rust refused (row 10's message). "1m": Java "handlerTimeout must be an ISO-8601 duration such as PT1M, but was '1m'", Rust row 10's message, no value |
| ConfigDurationsTest | 12 | new_millis_reads_and_refuses_everything_else_as_millis_does | " PT5S " 5 s in both. " ": Java unset, Rust "<ds>.pool_timeout must be an ISO-8601 duration such as PT30S". "5s": Java "... but was '5s'", Rust no value. PT0.0005S: Java "poolTimeout must be a whole number of milliseconds, but was PT0.0005S", Rust keeps 500 us |
| AutoBuilderProcessorTest | 2 | a_generic_domain_class_gets_its_type_variables_on_the_generated_builder | Java generates `class BoxBuilder<T>` with `T contents` and `static <T> BoxBuilder<T> box()`. Rust refuses: "error: #[model] needs a struct without generic parameters" |
| PgTimeZoneIntegrationTest | 2 | a_session_takes_the_jvms_zone_not_the_servers | Java: session Asia/Tokyo (the JVM's), minutes from the row to LOCALTIMESTAMP / NOW() / NOW() in UTC 540 / 540 / 0. Rust: Ekbatan's session "UTC" (a plain session "Asia/Tehran"), 0 / 0 / 0; `options=-c TimeZone=Asia/Tokyo` still gives UTC |
| MysqlTimeZoneIntegrationTest | 2 | the_database_clock_is_the_servers_until_the_session_runs_in_utc | Java: the pool's session SYSTEM, NOW() 210 minutes off until `sessionVariables=time_zone='+00:00'`. Rust: Ekbatan's session "+00:00" and 0 minutes from the start (a plain session SYSTEM, 210); `sessionVariables` refused ("data_source_properties 'sessionVariables' is not a setting read for MySQL and MariaDB: ..."); Rust's `timezone` gives "+00:00", 0 |
| MysqlTimeZoneIntegrationTest | 3 | server_timezone_stores_ekbatans_values_shifted_by_the_jvms_offset | Java (`serverTimezone=UTC`, JVM on Tokyo): stored "2026-01-15 03:00:00.123456". Rust: `serverTimezone` refused; `timezone=+09:00` still stores "2026-01-15 12:00:00.123456" |
| MariadbTimeZoneIntegrationTest | 2 | the_database_clock_is_the_servers_until_the_session_runs_in_utc | as MySQL |
| MariadbTimeZoneIntegrationTest | 3 | server_timezone_changes_nothing | Java: `serverTimezone` accepted and ignored by MariaDB's driver (session SYSTEM, 210, stored unshifted). Rust: refused; `timezone=+09:00` stores unshifted |
| MysqlDataSourcePropertiesIntegrationTest | 1 | every_setting_reaches_the_driver_for_migrations_and_the_application_pool | Java: `sessionVariables` (wait_timeout=1234), `connectionAttributes` and `ha.enableJMX` reach Connector/J for the migration and the pool. Rust: each refused, "data_source_properties '<name>' is not a setting read for MySQL and MariaDB: Ekbatan reads sslmode, sslca, ..., init_command, ..."; Rust's `init_command` "SET SESSION wait_timeout = 1234" gives 1234 in the migrator's session and the app's. Rust has no setting for connection attributes |
| MariadbDataSourcePropertiesIntegrationTest | 1 | a_setting_reaches_the_driver_for_migrations_and_the_application_pool | as MySQL: `sessionVariables` refused; `init_command` gives 1234 in both |
| BaseLocalEventHandlerIntegrationTest | 19 | a_stop_that_interrupts_the_handling_job_still_releases_its_scheduled_task | Java: `stop()` interrupts the run; the scheduled task's row is released (picked false, picked_by NULL, last_success set). Rust: `stop()` waits `shutdown_max_wait` (2.00 s here), then cancels the run ("Interrupting executor service threads for shutdown." logged; no "Failed while completing execution"); the row stays claimed (picked true, picked_by set, last_success NULL) until another instance revives it after the dead-run window, as docs/reference/jobs/distributed-jobs.md says |
| BaseLocalEventHandlerIntegrationTest | 20 | a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task | as row 19, and the cut-short round delivered 0 events (Java: 1). On SQLite the round's write lock kept the job registry from registering its job ("JobRegistry.start() completed but 1 of 1 job(s) were not registered"), so the case can't start there |
| FlywayMigratorLogsIntegrationTest | 1 | every_flyway_line_of_a_shard_carries_its_shard_and_no_line_carries_the_password | the same: each applied migration's line carried "0:0 global/member-0" (2) then "1:0 mexico/member-0" (2); "Migrating global/member-0 (0:0)", "global/member-0 (0:0) is at version 2 (2 applied)", the same for mexico; every line of the migrator's in its target's span, none after; no password in the 56 lines (DEBUG, INFO). Differs: Java's log has "Database: jdbc:postgresql:..." and Hikari's lines; Rust's is "Database: postgres://******** (PostgreSQL 17.12)" (FLYWAY-LEDGER W2) and there is no Hikari; Java's driver secret (`sslpassword`) can't be set in Rust (row 4) |
| FlywayMigratorLogsIntegrationTest | 4 | the_application_pool_logs_neither_the_password_nor_a_driver_secret | Java: Hikari's DEBUG dump of its configuration is captured and holds neither secret. Rust: the pool logs 0 lines starting, lending and closing (no dump), so none holds the password; `sslpassword` among the settings is refused before anything, without its value: "data_source_properties 'sslpassword' is not a setting read for PostgreSQL: Ekbatan reads sslmode, sslrootcert, sslcert, sslkey, ..." |
| DataSourcePropertiesCertificateLoginIntegrationTest | 1 | a_certificate_login_with_an_encrypted_key_works_for_migrations_and_the_application_pool | Java logs in with the encrypted key, opened by `sslpassword`. Rust refuses `sslpassword`: "data_source_properties 'sslpassword' is not a setting read for PostgreSQL: ...". The same certificate with the key unencrypted logs in with no password: the migration's login orders_app, TLS true, client DN "/CN=orders_app"; the pool's login orders_app, TLS true. The key password in no line |
| DataSourcePropertiesCertificateLoginIntegrationTest | 2 | without_the_key_password_the_login_fails | Java: "Could not read password for SSL key file". Rust: "data_source_properties 'sslkey' can't be read as PEM" |
| DataSourcePropertiesCertificateLoginIntegrationTest | 3 | a_wrong_key_password_fails_and_is_never_repeated | Java: "Could not decrypt SSL key file", not repeating it. Rust: `sslpassword` refused before connecting (row 1's message), not repeating it |
| DataSourcePropertiesCertificateLoginIntegrationTest | 4 | the_key_password_in_the_url_is_refused_before_anything_connects | the pointer only. Java: "... 'sslpassword' setting ... data-source-properties". Rust: "The URL carries a secret (its 'sslpassword' setting). Remove it: a URL is logged and repeated where user names and secrets must never be. The URL is not repeated here." Neither repeats the password or the key's path; Rust's migrator refuses it too |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 4 | shouldReadDriverSettingsUnderTheCamelCaseKey | Java keeps pgjdbc's `ApplicationName`, `ha.enableJMX`, `keyStorePassword`. Rust refuses each when the file is read: "invalid configuration: ekbatan.sharding.groups[0].members[0].configs.primary_config: data_source_properties 'ApplicationName' is not a setting read for PostgreSQL: Ekbatan reads sslmode, sslrootcert, sslcert, sslkey, statement-cache-capacity, application_name, options, connect_timeout, and tokio-postgres (the driver) reads libpq's names, such as target_session_attrs and keepalives. Names are case-sensitive." (Rust's driver reads libpq's names). libpq's names under `dataSourceProperties` read as written |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 5 | shouldKeepDriverSettingNamesExactlyAsWritten | Java keeps all eight names and fills `${EKBATAN_TEST_KEY_PASSWORD:k3y-from-default}`. Rust refuses each of the eight (pgjdbc's) as in 4, and Spring's placeholder form: "...data_source_properties.application_name uses ${EKBATAN_TEST_KEY_PASSWORD:...}, Spring's form, which is not read here: write ${EKBATAN_TEST_KEY_PASSWORD:-...} for a value to use when EKBATAN_TEST_KEY_PASSWORD is unset or empty, as the shell and Docker Compose read it" (the fallback not shown). The rule holds with names Rust's drivers read: `application_name`, kebab `statement-cache-capacity`, `options`, SQLite's `Cache_Size` kept exactly; `${APP_NAME:-orders}` fills a value; no password stays `None` |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 8 | shouldFailFastWhenShardingPrefixIsAbsent | Java: startup fails naming `ekbatan.sharding`. Rust: a tree with no `ekbatan` section is refused, "invalid configuration: the config has no ekbatan section"; with `ekbatan` but no `sharding` it reads, `sharding` is `None` and the app decides (DB-CONFIG-LEDGER C53, kept) |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 24 | a_bare_pool_timeout_fails_startup_with_its_old_unit | [DurationsAreIso8601] `idleTimeout` 600000: Java's words after Rust's path. `leak-detection-threshold` 600000: Java "...(it used to mean milliseconds: 600000 is PT10M)"; Rust "...primary_config.leak_detection_threshold must be an ISO-8601 duration such as PT30S, or PT0S for off; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)": Rust's hint is a fixed example per setting, not the number written |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 25 | the_pool_timeout_reads_iso_8601_in_either_spelling_and_is_30_seconds_when_left_out | [DurationsAreIso8601] spellings read as Java's. Left out: Java's config holds 30000; Rust's holds `None` and the pool waits 30 seconds (run: see the end) |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 26 | a_bare_pool_timeout_fails_startup_without_an_old_unit | [DurationsAreIso8601] Java "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused" (it never took a number); Rust "...primary_config.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)" |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 28 | the_max_lifetime_reads_iso_8601_in_either_spelling_and_is_30_minutes_when_left_out | [DurationsAreIso8601] spellings read as Java's. Left out: Java's config holds 1800000; Rust's holds `None` (run), and the pool applies 30 minutes (`persistence/connect.rs` `MAX_LIFETIME`, `config.max_lifetime.unwrap_or(MAX_LIFETIME)`: read, not run, as a run would take 30 minutes) |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 30 | a_max_lifetime_under_30_seconds_fails_startup_rather_than_turning_into_30_minutes | [DurationsAreIso8601] Java "maxLifetime must be at least 30 seconds (PT30S); HikariCP replaces anything shorter with 30 minutes"; Rust reads PT10S as 10 seconds (no HikariCP; DB-CONFIG-LEDGER C14) |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 31 | a_unit_suffix_is_refused_without_the_bare_number_hint | [DurationsAreIso8601] Java "idleTimeout must be an ISO-8601 duration such as PT10M, but was '5s'"; Rust "...primary_config.idle_timeout must be an ISO-8601 duration such as PT10M": Rust never shows the value. Neither gives the bare-number hint |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 32 | a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit | [DurationsAreIso8601] Java, all seven keys, "10" or 10: "<key> must be an ISO-8601 duration ...; a bare number is refused (it used to mean seconds: 10 is PT10S)". Rust, jobs, "10": "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, but was '10'"; jobs, 10: "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S (a bare number is refused: is it seconds or millis?), but was 10"; the event handler's four, either: "ekbatan.local_event_handler.fanout_poll_delay must be a positive ISO-8601 duration such as PT1S" |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 33 | a_bare_handler_timeout_is_refused_without_an_old_unit | [DurationsAreIso8601] Java "ekbatan.local-event-handler.handling-handler-timeout must be an ISO-8601 duration such as PT1M; a bare number is refused"; Rust, "60" or 60: "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to false" |
| EkbatanCoreConfigurationTest (ekbatan-di/spring) | 38 | a_snake_case_key_fails_startup_like_every_other_key | [EventlogSchemaSetting] Java's Spring module refuses `eventlog_schema`; Rust reads it (snake_case is Rust's default spelling, EKB-0162..0168): layout and registry "orders_eventlog" |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 1 | readsDriverSettingsUnderTheCamelCaseKey | as Spring's 4 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 2 | keepsDriverSettingNamesExactlyAsWritten | as Spring's 5 (Quarkus's `sslpassword` is plain text `k3y-pass`: refused here as not libpq's) |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 14 | throwsWhenEkbatanShardingIsAbsent | [ErrorPaths] as Spring's 8 (Java's message names `ekbatan.sharding` and `primaryConfig`) |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 43 | a_bare_pool_timeout_is_refused_with_its_old_unit | [DurationsAreIso8601] as Spring's 24 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 44 | a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit | [DurationsAreIso8601] as Spring's 32 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 46 | a_bare_handler_timeout_is_refused_without_an_old_unit | [DurationsAreIso8601] as Spring's 33 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 48 | the_pool_timeout_reads_iso_8601_in_either_spelling_and_is_30_seconds_when_left_out | [DurationsAreIso8601] as Spring's 25 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 49 | a_bare_pool_timeout_is_refused_without_an_old_unit | [DurationsAreIso8601] as Spring's 26 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 51 | the_max_lifetime_reads_iso_8601_in_either_spelling_and_is_30_minutes_when_left_out | [DurationsAreIso8601] as Spring's 28 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 53 | a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes | [DurationsAreIso8601] as Spring's 30 |
| EkbatanCoreConfigurationTest (ekbatan-di/quarkus) | 57 | a_snake_case_key_is_refused_like_every_other_key | [EventlogSchemaSetting] as Spring's 38 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 2 | readsDriverSettingsUnderTheCamelCaseKey | [Casing] as Spring's 4 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 3 | keepsDriverSettingNamesExactlyAsWritten | [Casing] as Spring's 5 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 4 | keepsDriverSettingsWrittenInsideAYamlList | [Casing] Java keeps `ApplicationName`, `ha.enableJMX`, `a`, `a.b` and fills Spring's placeholder form. Rust refuses pgjdbc's names ("data_source_properties 'ApplicationName' is not a setting read for PostgreSQL ...") and Spring's form ("...uses ${EKBATAN_TEST_KEY_PASSWORD:...}, Spring's form, which is not read here ..."); libpq's `application_name`, `keepalives_idle` in the same list shape kept as written |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 7 | readsDriverSettingsFromAPropertiesFileUnderEveryContainerSpelling | [SnakeCase] the key read in all three spellings, as Java. Java's six names kept; Rust keeps `sslmode` (libpq's) and refuses the other five, each named ("data_source_properties 'ApplicationName' is not a setting read for PostgreSQL ...", and so for `ha.enableJMX`, `some-kebab-name`, `some_snake_name`, `UPPER_NAME`); libpq's and Ekbatan's own names kept as written under every spelling. Rust has no .properties files: a config tree |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 8 | readsDriverSettingsInsideAYamlListUnderEveryContainerSpelling | [SnakeCase] as 7 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 19 | throwsWhenEkbatanShardingIsAbsent | [ErrorPaths] as Spring's 8 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 36 | a_bare_pool_timeout_is_refused_with_its_old_unit | [DurationsAreIso8601] as Spring's 24, text and number alike |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 37 | a_bare_jobs_duration_is_refused_with_its_old_unit | [DurationsAreIso8601] the jobs half of Spring's 32 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 38 | a_bare_local_event_handler_duration_is_refused_with_its_old_unit | [DurationsAreIso8601] the event handler's half of Spring's 32 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 39 | a_bare_handler_timeout_is_refused_without_an_old_unit | [DurationsAreIso8601] as Spring's 33 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 41 | the_pool_timeout_reads_iso_8601_in_every_spelling_and_is_30_seconds_when_left_out | [DurationsAreIso8601] as Spring's 25 (`pool_timeout` too: Rust's default spelling) |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 42 | a_bare_pool_timeout_is_refused_without_an_old_unit | [DurationsAreIso8601] as Spring's 26, text and number alike |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 44 | the_max_lifetime_reads_iso_8601_in_every_spelling_and_is_30_minutes_when_left_out | [DurationsAreIso8601] as Spring's 28 |
| EkbatanCoreConfigurationTest (ekbatan-di/micronaut) | 46 | a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes | [DurationsAreIso8601] as Spring's 30 |
| EkbatanPropertiesTest (ekbatan-di/quarkus) | 1 | namespaceDefaultsToDefault | Java's DI modules default the namespace to "default". Rust's config holds `None` when the file has none, and the executor refuses to be built without one (ekbatan unit test `action::aio::executor::tests::namespace_is_dot_separated_identifiers`, ran: no namespace is an error) |
| EkbatanPropertyNameInterceptorTest | 6 | explicit_spelling_wins_over_alias | Java reads each spelling's own value (kebab "false", camel "true"). Rust refuses: "invalid configuration: ekbatan: 'local-event-handler' and 'localEventHandler' are one key, written twice; keep one" (DB-CONFIG-LEDGER C55). Found beside it: inside `ekbatan.jobs` and `ekbatan.local_event_handler` a key in two spellings was read, one of the two winning without a word; fixed (see "Bug fixed" at the end) |
| EkbatanPropertiesTest (ekbatan-di/micronaut) | 1 | namespaceDefaultsToDefault | [PojoContract] as Quarkus's 1 |
| EkbatanSpringBootStarterIntegrationTest | 7 | a_time_with_an_offset_reaches_the_handler_in_utc | Java: the handler's `OffsetDateTime` is `2026-03-14T10:30:00Z` (the starter's JSON mapper moves it to UTC). Rust: the payload keeps `{"modelId":"wallet-1","modelName":"Wallet","pickupAt":"2026-03-14T14:00:00+03:30"}`, and the handler's event type decides: `DateTime<FixedOffset>` gives `2026-03-14T14:00:00+03:30`, `DateTime<Utc>` gives `2026-03-14T10:30:00+00:00` (docs/reference/events/types-across-ports.md says so) |
| EkbatanQuarkusExtensionIntegrationTest | 7 | a_time_with_an_offset_reaches_the_handler_in_utc | as Spring's 7 (Quarkus's default mapper) |
| EkbatanMicronautIntegrationTest | 6 | a_time_with_an_offset_reaches_the_handler_in_utc | as Spring's 7 (Micronaut's default mapper) |
| EkbatanMicronautKeySpellingTest | 1 | driver_settings_arrive_exactly_as_written_under_every_container_spelling | the key read in all three spellings, as Java. Java's names are pgjdbc's and kept; Rust refuses them as in Spring's EkbatanCoreConfigurationTest 4, and keeps libpq's as written |
| EkbatanMicronautKeySpellingTest | 7 | a_bare_number_in_a_real_application_yml_is_refused | idle 600000: Java's words after Rust's path. Jobs `polling-interval: 10`: Java "ekbatan.jobs.polling-interval must be an ISO-8601 duration such as PT10S; a bare number is refused (it used to mean seconds: 10 is PT10S)"; Rust "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S (a bare number is refused: is it seconds or millis?), but was 10" |
| EkbatanMicronautKeySpellingTest | 9 | a_real_application_yml_without_a_pool_timeout_gets_30_seconds | as Spring's EkbatanCoreConfigurationTest 25: Java's config holds 30000; Rust's `None`, and the pool waits 30 seconds |
| EkbatanMicronautKeySpellingTest | 10 | a_bare_pool_timeout_in_a_real_application_yml_is_refused_without_an_old_unit | as Spring's EkbatanCoreConfigurationTest 26: Rust adds "(it used to mean milliseconds: 30000 is PT30S)" |
| EkbatanMicronautKeySpellingTest | 13 | a_real_application_yml_without_a_max_lifetime_gets_30_minutes | as Spring's EkbatanCoreConfigurationTest 28: Java's config holds 1800000; Rust's `None`, and the pool applies 30 minutes |
| OutboxColumnsTest | 5 | null_names_the_column | [Booleans] Java's transform refuses a null `delivered`, naming the column. Rust's JSON reader reads null, or the column missing, as false (as `from_row`'s docs say). The column is NOT NULL in Ekbatan's tables |
| OutboxColumnsTest | 10 | time_precision_mode_connect_sends_a_java_util_date | [Timestamps] Java: the milliseconds read as the same instant, 2026-07-31T10:15:30.123Z. Rust's JSON reader takes a number only as microseconds: with `timestamps_are_epoch_micros`, 1785492930123 reads as 1970-01-21T15:58:12.930123Z; without it: "started_date is a number, not ISO-8601 text; read with MessageOptions::timestamps_are_epoch_micros when the connector sends times as microseconds from the epoch". Rust's docs (`MessageOptions`) say `connect` sends milliseconds, and there is no option for them |
| OutboxColumnsTest | 14 | an_unparseable_iso_string_names_the_column_and_the_value | [Timestamps] Java names the column and the value ('not-a-timestamp'); Rust names the column only: "event_date is not an ISO-8601 time with a zone, such as 2026-07-31T10:15:30.123456Z" (Rust's readers never repeat a value) |

## Found on the way

Things the runs showed that are not a case's own difference and were not changed here. Each is
for someone to decide.

1. **A config file's driver settings come in sorted order, not the file's.** Read from YAML, TOML
   or JSON, `data_source_properties` arrive sorted by name (`temp_store, page_size, Synchronous,
   synchronous` read as `Synchronous, page_size, synchronous, temp_store`), because ekbatan's
   `serde_json` keeps an object's keys in a sorted map (no `preserve_order`). `data_source.rs`
   says SQLite's settings run "in the order given", and "the last value of a name wins" can pick
   the other one of a PRAGMA written in two letter cases. Not fixed: turning `preserve_order` on
   changes the key order of every JSON value the crate writes, event payloads included.
2. **The same sorted map reorders a JSON column's keys.** A JSON column read into a
   `serde_json::Value` and written back comes out with its keys sorted and an exponent's `E` as
   `e` (`1E-7` as `1e-7`): the same values, other text. MariaDB and SQLite keep a JSON column's
   text as written, so there the stored text changes. (PostgreSQL's `jsonb` and MySQL's `JSON`
   reorder keys themselves.) `ekbatan/Cargo.toml` says "a number keeps its text"; its digits do.
3. **The login check depends on how the config is made.** `?password=` with no value is taken in
   a PostgreSQL URL kept whole (`DataSourceConfig::new`), and refused through `from_url`, as a
   config file makes it. With `new`, whether the driver then gets an empty password was not
   checked.
4. **The `#[model]` macro's code for a model with no fields of its own trips clippy's
   `needless_update`**; `ekbatan/tests/domain_ported.rs` allows it at the top.
5. **A Rust model's equality counts its own fields; Java's doesn't.** Java's `Model.equals`
   compares the base fields only; Rust's derived `PartialEq` compares every field
   (`domain_ported.rs`, Rust's own cases).
6. **The repository tests have gaps Java's don't:** no bulk update with NULL in every row on MySQL,
   MariaDB or SQLite, and the fractions case has its NULL row last only (repository part).
7. **A span dropped during a panic ends with status Unset**, not ERROR: Rust's perform and execute
   spans when `perform` panics, and the persist and execute spans when a shard panics mid-commit
   (executor part, ActionExecutorTracingTest). Marking them ERROR would be a library change.
8. **On a panic inside a transaction the framework sends no ROLLBACK**; the pool closes the
   connection and the database discards the transaction (executor part, TransactionManagerTest).
   Nothing is committed either way.
9. **No setting reads Debezium's `connect` time mode.** A `connect`-mode time is milliseconds
   since 1970. Rust's JSON reader refuses the number, naming `timestamps_are_epoch_micros`, and
   with that option set reads it as microseconds (1785492930123 as 1970-01-21T15:58:12.930123Z).
   Rust's own docs say `connect` mode sends milliseconds; Java reads them as the same instant (DI
   and streaming part, OutboxColumnsTest).
10. **The recorded Java answers in `wallet-example/tests/streaming_twins.rs` predate Java's
    EKB-0113**, where Java's Avro transform started taking `"NaN"` in a double. The test asserts
    `(checked, refused) == (9, 1)` over them; a fresh `scripts/events-twins/streaming/run.sh`
    would likely change the count. Not run: it needs a Java build.
11. **An encrypted client key is refused as "can't be read as PEM".** With `sslkey` pointing at
    an encrypted PEM key, the message is "data_source_properties 'sslkey' can't be read as PEM";
    the key is PEM, only encrypted, which Rust doesn't support yet (DB-CONFIG-LEDGER C29). Pinned
    as it is (events part, DataSourcePropertiesCertificateLoginIntegrationTest).

## Judgement calls

1. **Java's JDBC URLs in Rust's forms.** `jdbc:postgresql://h/db?x` is written
   `postgres://h/db?x`, and so on. A Java URL form no Rust driver reads (CData, DataDirect, the
   AWS wrapper's prefixes, MySQL's `address=(...)` and list forms, JDBC wrappers) makes its case
   n/a; where a case mixes forms, the ones with a Rust form run.
2. **Java's YAML and Jackson-properties cases read through Rust's own reader**: a YAML case from a
   real file through `EkbatanConfig::load_with_env`, a properties case from the same tree through
   `EkbatanConfig::from_tree_with_env`.
3. **HikariCP's floors and defaults are "differs", not n/a.** Rust's pool (bb8) has no 250 ms,
   2 s or 30 s floor and keeps a left-out setting as `None` in the config. The same config gives
   another outcome, so the cases count as differences, each pinned.
4. **The 30-minute max lifetime default was read, not waited for.** `MAX_LIFETIME` in
   `persistence/connect.rs`; `wallet-example/tests/max_lifetime.rs` runs a configured lifetime
   and a left-out one on the four databases. The 30-second pool wait was waited for (30.0 s).
5. **jOOQ's converters map to the generated record.** Java's converters turn a value in memory;
   Rust's generated record does their work with schemagen's built-in kinds. The instant and UUID
   cases run through `ItemsRecord` on the four databases; the JSON cases run the generated read
   and write on their own, as Java's ran the converter on its own. A Java `null` case with a Rust
   counterpart (a nullable column) is ported as NULL and `None`; a `null` with none is n/a.
6. **Numbers compared as `BigDecimal.equals` compares them**: digits and scale, so 120.50 is not
   120.5. Java's cases use `isEqualTo` on `BigDecimal`s.
7. **Java's Mockito cases run as the behaviour they pin, on real databases.** The keyed-lock
   suite puts a small TCP proxy between the lock's pool and the server, which records the
   statements sent (Java's `verify`) and swaps one for a failing or NULL-answering statement of
   the same length (Java's `doThrow`, `thenReturn`).
8. **A DI case repeated in Spring's, Quarkus's and Micronaut's modules counts once per module**,
   as Java has it, so one Rust rule can settle three rows (most of the DI part's differs rows are
   17 rules).
9. **A case that needs what a database lacks runs where it can.** TransactionManagerTest's
   failing COMMIT needs a deferred constraint, which MySQL and MariaDB don't have, so those two
   cases run on PostgreSQL and SQLite; SQLite's keyed lock, which Java lacks, runs the cases that
   don't depend on a server's lock statements.
10. **Java's shared duration helper has no Rust twin**, so each `ConfigDurationsTest` case runs
    through a Rust reader that holds that rule: the jobs settings, a data source's `idle_timeout`
    or `pool_timeout`, or the handler time limit.
11. **"A class that does not extend Model" is, for `#[model]`, a struct with none of what makes a
    model** (no `id = ...`, no `state = ...`): the refusal, not a panic, is what the case pins.

## Commands run

All in the worktree with `CARGO_TARGET_DIR` set to the audit's own target folder and
`CARGO_INCREMENTAL=0`; the database tests start their own containers (testcontainers) or SQLite
files.

The final run, on the branch with every test commit in (d3164b4):

| command | result |
| --- | --- |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --no-fail-fast -- --test-threads=2`: CI's test job, the workspace's default members, every database test on PostgreSQL, MySQL, MariaDB and SQLite | 130 test targets, 1904 passed, 0 failed, 11 ignored |
| `cargo test -p ekbatan-action-event --all-features` | 11 targets, 69 passed, 0 failed |

The ported test files in that run: the audit's, and three from before it
(`event_persister_ported.rs`, `flyway_ported.rs`, `local_event_handler_ported.rs`), with
`round_trip.rs`, whose database helper the audit moved into a shared module. A database test
file's count is one test per database, each running every case of its Java class. The
`#[model]` cases are unit tests of ekbatan-macros: 13 passed, 0 failed in the same run.

| test file | result |
| --- | --- |
| `action_plan_ported.rs` | 14 passed, 0 failed |
| `data_source_config_ported.rs` | 19 passed, 0 failed |
| `data_source_durations_ported.rs` | 20 passed, 0 failed |
| `database_registry_ported.rs` | 18 passed, 0 failed |
| `domain_ported.rs` | 57 passed, 0 failed |
| `json_converters_ported.rs` | 25 passed, 0 failed |
| `sharding_config_ported.rs` | 25 passed, 0 failed |
| `url_credentials_ported.rs` | 28 passed, 0 failed |
| `action_event_ported.rs` | 2 passed, 0 failed |
| `streaming_ported.rs` | 12 passed, 0 failed |
| `action_spec_ported.rs` | 45 passed, 0 failed |
| `converters_ported.rs` | 4 passed, 0 failed |
| `round_trip.rs` | 6 passed, 0 failed |
| `action_executor_ported.rs` | 10 passed, 0 failed |
| `action_executor_tracing_ported.rs` | 4 passed, 0 failed |
| `certificate_login_ported.rs` | 1 passed, 0 failed |
| `change_persister_ported.rs` | 12 passed, 0 failed |
| `config_ported.rs` | 31 passed, 0 failed |
| `data_source_properties_ported.rs` | 2 passed, 0 failed |
| `di_rules_ported.rs` | 65 passed, 0 failed |
| `event_handling_ported.rs` | 8 passed, 0 failed |
| `event_persister_ported.rs` | 4 passed, 0 failed |
| `flyway_ported.rs` | 4 passed, 0 failed |
| `keyed_lock_providers_ported.rs` | 9 passed, 0 failed |
| `local_event_handler_ported.rs` | 5 passed, 0 failed |
| `migrator_ported.rs` | 4 passed, 0 failed |
| `pool_timeout_ported.rs` | 4 passed, 0 failed |
| `registries_ported.rs` | 13 passed, 0 failed |
| `repository_ported.rs` | 4 passed, 0 failed |
| `retry_ported.rs` | 11 passed, 0 failed |
| `sharded_repository_ported.rs` | 4 passed, 0 failed |
| `sharded_wallet_ported.rs` | 4 passed, 0 failed |
| `time_zone_ported.rs` | 4 passed, 0 failed |
| `transaction_manager_ported.rs` | 4 passed, 0 failed |

Each part above ends with its own runs, made while its cases were ported.

## Where this stopped

Nothing is left: every case of every Java test class is settled by a run, and every new test is
committed on `audit-java-tests`.

Not run in this audit, each for its own reason:

- the twin runs against Java, Python and Flyway (`scripts/*-twins`): they need a Java or Python
  build; the recorded Java answers in `streaming_twins.rs` are older than Java's EKB-0113 (found
  on the way, 10);
- the end-to-end event pipeline (`streaming_twins.rs`'s `e2e_*`, through Kafka and Debezium);
- the example applications under `ekbatan-rs-examples` (CI's examples job);
- the 30-minute max lifetime default, read rather than waited for (judgement call 4);
- lines tokio-postgres writes through the `log` crate, which the migrator log cases can't
  capture: only `tracing` lines are searched (events part).
