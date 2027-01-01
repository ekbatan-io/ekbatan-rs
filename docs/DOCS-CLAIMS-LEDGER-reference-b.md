# Docs claims ledger: reference pages (b)

A claims pass over fifteen reference pages, done 2027-01-01: every statement on them about
what the software does (a default, a limit, an error or log text, a setting's name, what a call
returns or writes, what happens on a given database, a span or metric name) settled by a run, and
every wrong one fixed. Advice, design reasons and opinions are left out.

In all: 551 claims; 521 were right, 30 were wrong on the page and are fixed there and in the
website twin, none needed a code fix, and one question is left for the user (below).

Each row gives its proof: a test that asserts the claim (run, and passed), a probe run once (its
command and what it printed), or the code read (`read: <file:line>`): for a claim about Java,
Python or a library, and for a claim about Ekbatan's own code that the code states outright, such
as which module logs a line or what a default is built from. The result is one of: **ok**, **fixed page** (the page and its website
twin changed), **fixed code** (with a regression test seen failing before the fix), **for the
user** (a behaviour choice, below).

To re-run a row: the test named in it, e.g. `cargo test -p wallet-example --test shard_reads`
(a `wallet-example` test file runs on PostgreSQL, MySQL and MariaDB in Docker, and SQLite;
`on_mysql` etc. runs one database), `cargo test -p ekbatan --lib <module>`, or
`cargo test -p ekbatan --doc` for the compile-fail examples. Tests added by this pass are marked
**new**.

A **probe** is a one-off test (its file is named in the row, mostly `wallet-example/tests/zz_*.rs`),
run once with `cargo test -p <crate> --test <file> <name> -- --nocapture` and then deleted; its
printed line is quoted. A **compile probe** is a one-off file in `wallet-example/tests/`, built
with `cargo test -p wallet-example --test <file> --no-run`, whose compiler error is quoted, then
deleted. Java is read at `/Users/mike/workspace/ekbatan` (main, and the `v1.3.2` tag where a
release is named), Python at `/Users/mike/workspace/ekbatan-py`.

## docs/reference/sharding.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| S1 | group 8 bits (0-255), member 6 bits (0-63); `MIN_GROUP`... are 0, 255, 0, 63; `DEFAULT` is `0/0`; `shard.group`, `shard.member` are `u8`s | `shard_layout` **new** `a_shard_is_a_group_of_8_bits_and_a_member_of_6`: passed | ok |
| S2 | 16,384 shards, each carried inside an id | `shard_layout` **new** `every_one_of_the_16384_shards_travels_in_an_id`: passed | ok |
| S3 | `new`: a member above 63 stops the build in a `const`, panics anywhere else | `shard_layout` (panic `member must be 0 or 63 or between them`); compile probe `const M: ShardIdentifier = ShardIdentifier::new(0, 64);` -> `error[E0080]: evaluation panicked: member must be 0 or 63 or between them` | ok |
| S4 | `of` takes `u32`s, `Error::Invalid` for a group above 255 or a member above 63 | `shard_layout` (`of(256, 0)`, `of(0, 64)`) | ok |
| S5 | prints `1/0`; `Debug` is `ShardIdentifier(1, 0)`, "which is how the log lines write shards" - the transaction lines write `shard=(1,0)` | `logs`: `Transaction committed [shard=(0,0)]` beside `Shard ShardIdentifier(9, 9) is not registered...`: passed; read Java `TransactionManager.java:169-201` (`[shard=({},{})]`) | fixed page |
| S6 | sorts by group, then member | `shard_layout` (sorted `[ShardIdentifier(0, 0), ShardIdentifier(0, 5), ShardIdentifier(1, 0), ShardIdentifier(1, 1)]`) | ok |
| S7 | the layout's fields; `ShardingConfig::single` is `0/0` in a group named `default`, the default shard; `eventlog_schema` is `eventlog` unless named | `shard_layout` **new** `one_database_is_the_default_shard_in_a_group_named_default` | ok |
| S8 | the same layout reads from YAML, TOML or JSON | `cargo test -p ekbatan --test config`: 36 passed (`a_json_file_is_read`, `javas_sharded_file_reads_the_same_in_yaml_toml_and_json_...`) | ok |
| S9 | `primary_config` required; `secondary_config` optional, reads going to the primary without it; pools only for those two; others read back with `config_for` and built with `ConnectionProvider::from_config` | `shard_layout` `the_config_names_read_in_any_spelling`; `replica_reads` **new** (no replica -> primary); read `ekbatan/src/persistence/registry.rs:93-103` | ok |
| S10 | `primaryConfig`, `primary-config`, `primary_config` are one name; `config_for` finds any | `shard_layout` `the_config_names_read_in_any_spelling` | ok |
| S11 | a group needs a name; a member's name is optional and names it in migration logs | `shard_layout` (blank name refused); probe `migration_logs_name_each_member`: `Migrating global/global-eu-1 (0:0)`, `Migrating mexico/member-0 (1:0)` | ok |
| S12 | what `validate()` refuses, with `Error::Config`: no group, no member, blank name, a group or member twice, no `primary_config`, default shard not configured, a bad `eventlog_schema`, a failing `DataSourceConfig` | `shard_layout` **new** `a_layout_is_checked_before_the_registry_takes_it` (each message, and `from_sharding_config` refuses the same) | ok |
| S13 | no connection opened when the registry is built | `shard_layout` (registries built on `localhost:1`, where nothing listens; `an_empty_list_of_ids_asks_no_database`) | ok |
| S14 | `as_async()` / `blocking()` give the other registry on the same pools; a clone shares the pools | lib `the_blocking_and_async_registries_share_one_set_of_pools`: passed; read `ekbatan/src/persistence/aio/registry.rs:23` (`Arc<Shards>`) | ok |
| S15 | builder: `with_default_database` names the default; one database is the default unsaid; none, several with no default, or a shard twice refused | lib `the_builder_picks_the_default_as_javas_does` | ok |
| S16 | each shard has its own event tables; an action's event rows go to the database of its rows | `actions` (a cross-shard action: one event row in each shard's database, one `action_id`): passed | ok |
| S17 | `ShardedId` bit layout, shared with Java: an id made by either reads the same shard in the other | lib `an_id_keeps_its_shard_in_javas_layout`, `reads_the_shard_of_an_id_built_by_hand_the_way_java_builds_it`; `cargo test -p ekbatan --test java_ids`: 2 passed | ok |
| S18 | `shard()`, `instant()`, `uuid()`, `from_uuid` | `shard_layout` `a_sharded_id_prints_as_its_uuid_and_debugs_with_its_shard` (version 7, timestamp within the last minute) | ok |
| S19 | "ids made later sort later in the database's own order" | probe `ids_sort_*` on PostgreSQL, MySQL, MariaDB, SQLite: `30 ids 2 ms apart, ORDER BY id = creation order: true`; `200 ids made back to back over 2 milliseconds: ~100 out of order` on all four | fixed page (same millisecond: random order) |
| S20 | `ShardedId` prints as the plain uuid, `Debug` adds `(shard 1/0)` | `shard_layout` | ok |
| S21 | `#[repository(sharding = EmbeddedBits)]`; the default is `NoSharding` | `shard_layout` `there_are_two_strategies`, `repository_macro`: passed | ok |
| S22 | `NoSharding`: every id to the default shard, `dbs()` the default shard only | probe `nosharding_reads_the_default_shard_only`: `MEXICO holds Some(1); find_all 0 count 0 dbs() [ShardIdentifier(0, 0)]` | ok |
| S23 | `EmbeddedBits`: the shard in a version-7 uuid's bits, any other uuid the default shard | lib `the_strategy_decides_whether_an_id_names_a_shard`; read `ekbatan/src/shard.rs:185-192` | ok |
| S24 | routing table: by id for the single reads and writes; `_all` writes on one shard, two is `Error::CrossShard` | `repository`, `diesel_repository` ("models on two shards refused (CrossShard)") | ok |
| S25 | `find_all_by_ids`: grouped by shard, each shard asked once, repeats dropped, an empty list touches no database | `diesel_repository` (two shards, a repeated id); `shard_layout` **new** `an_empty_list_of_ids_asks_no_database` | ok |
| S26 | reads by condition: every shard's primary, at the same time, answers in shard order | `shard_reads` (both shards' reads waiting at once; "first shard first"); `replica_reads` **new** (primary, not replica) | ok |
| S27 | `find_one_where` / `exists_where`: first shard with a match answers; a failing shard fails the read with its own error; WARN `Reading wallets failed on one shard, so the read across shards failed [shard=(1,0)]: ...`; a shard failing after the answer fails nothing | `shard_reads` | ok |
| S28 | selectors: `db`, `readonly_db` (replica, else primary), `tx_db` (`Error::WrongShard` on another shard), `tx_db_else_db`, `dbs`/`readonly_dbs` | `repository`, `diesel_repository` (WrongShard), `replica_reads` **new** | ok |
| S29 | `load` and `get_results` on `dbs()` / `readonly_dbs()` ask every shard at the same time ("the ready-made reads go one shard at a time") | `shard_reads` (extended: a query of the app's own on `dbs()` and `readonly_dbs()` waits on both shards at once) | fixed page (commit 1) |
| S30 | the registry's own methods: `transaction_manager`, `default_transaction_manager`, `effective_shard`, `shards` (in order), `default_shard`, `primary`, `secondary`; `repository.effective_shard` applies the policy | `shard_layout`, `replica_reads` (`secondary`); read `ekbatan/src/persistence/aio/registry.rs` | ok |
| S31 | an unknown shard goes to the default shard, WARN each time, in Java's words | `shard_layout` **new** `an_unknown_shard_is_routed_to_the_default_with_a_warning_each_time` (the exact line, twice) | ok |
| S32 | `Fail`: `no database for shard 9/9`, `Error::UnknownShard`, reads and writes alike; `with_unknown_shard_policy` on the registry | `shard_layout` **new** `under_fail_an_unknown_shard_refuses_reads_and_writes_alike` | ok |
| S33 | the policy's `FromStr`: case, `_` and `-` ignored, blank is the default | lib `the_policy_reads_as_javas_does` | ok |
| S34 | `ShardingStrategy` has exactly two values | `shard_layout` `there_are_two_strategies` (exhaustive match) | ok |
| S35 | cross-shard refused: `one call can't write to shard 0/0 and shard 1/0`, `Error::CrossShard`, nothing written | `logs`, `actions` | ok |
| S36 | allowed: a transaction per shard, committed one after another; one `action_id`; a later failure leaves earlier shards committed, `CRITICAL: Cross-shard action ... PARTIALLY COMMITTED!` | `logs` (the exact line), `partial_commit`, `telemetry` | ok |
| S37 | migrating: `with_sharding_config`, `Migrator::targets(...)` filtered; targets named `<group>/<member>`, `member-<n>` when unnamed | `shard_layout` **new** `each_shard_is_a_migration_target_named_by_its_group_and_member`; probe `migration_logs_name_each_member` | ok |
| S38 | "The ready-made reads that visit every shard go one shard at a time" (What sharding does not do) | `shard_reads` | fixed page (commit 1) |
| S39 | the event jobs work through every shard at once | read `ekbatan/src/local_event_handler/jobs.rs:137,370` (`join_all`); probe `event_jobs_visit_every_shard_at_once`: two shards that never answer, `pool_timeout` 1.5 s: one fan-out round `1504 ms`, one handling round `1508 ms` (one at a time: 3 s) | ok |
| S40 | one transaction is one shard: a repository write with another shard's transaction is `Error::WrongShard` | `diesel_repository`, `repository` | ok |

## docs/reference/repository.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| R1 | the `WalletRepository` at the top is a whole repository; the ready-made methods come with it | `repository`, `diesel_repository`, `shard_reads` (that mapping): passed | ok |
| R2 | `Repository` and `AsyncRepository` are implemented for every `AbstractRepository` | the same repository used by both in `blocking`, `repository_macro`: passed | ok |
| R3 | both traits imported: `wallets.get_by_id(id)` doesn't compile; `AsyncRepository::get_by_id(&*wallets, &id)` does | compile probe -> `error[E0034]: multiple applicable items in scope` | ok |
| R4 | the same SQL in both kinds; the blocking one waits on the async one | read `ekbatan/src/repository/blocking.rs` (each method `block_on`s the async one) | ok |
| R5 | the record: Diesel table, `WalletsRecord` (`Queryable`, `Selectable`), `TableRecord`, `insert_values()` | `repository` ("add_if_absent": `insert_values()` in each database's own insert-or-skip) | ok |
| R6 | the compiler refuses a wrong-type value, two columns of different types, another table's column | compile probes: `String` against `owner_id` -> `E0277 ... AsExpression<DbUuidSql>`; `wallets::currency.eq(wallets::balance)` -> `E0277`; `notifications::recipient` in a wallets read -> `E0271` | ok |
| R7 | `id` UUID, `version` BIGINT, `state` text, NOT NULL; another shape: a build warning naming the column, no ready-made methods | `cargo test -p ekbatan-schemagen --test generate a_`: 6 passed, among them **new** `a_model_shaped_table_the_ready_made_methods_cannot_use_is_warned_about` (`loose has id, version and state, but its version is not a BIGINT that is NOT NULL: it gets no TableRecord impl, so no repository can use it`) | ok |
| R8 | UUID columns as `DbUuid`, timestamps as `Instant` (the UTC digits, unchanged), JSON as `serde_json::Value`, forced types | `ekbatan-schemagen` `generate` tests; `repository` (round trip equal on 4 databases) | ok |
| R9 | `#[repository]` adds `database_registry`, `new(registry)` taking either registry, `RepositoryDatabases`; own fields after the registry, in order | `repository_macro`: passed | ok |
| R10 | `database_registry()` is the async registry whichever `new()` was given | `repository_macro` | ok |
| R11 | unit or named-field structs only; `Clone` and `Debug` derive; `Debug` never prints an address or login | `cargo test -p ekbatan --doc` (compile-fail: tuple, generic, unknown option, other sharding, own `database_registry`); `repository_macro` (Debug with a real password: not printed) | ok |
| R12 | `from_record`: a model read back has no events; unknown state is `Error::Mapping` | `repository_returns` **new** (rows read back carry no events) | ok |
| R13 | `with Some(tx)` joins the transaction; `None` runs on its own and commits | `repository` (tx_db_else_db: Err rolls back, Ok commits) | ok |
| R14 | a batch past one statement's values (65535 PostgreSQL/MySQL/MariaDB: 8191 rows of 8 columns; 32766 SQLite: 4095) goes in several statements, no transaction opened; with `None` each commits as it runs | `large_batches`: passed on 4 databases ("outside a transaction, a batch insert failing in its last statement kept the others"; "inside a transaction, the same failure left nothing behind") | ok |
| R15 | `update` is the optimistic lock (`WHERE id = ? AND version = ?`, `Error::StaleRecord`); `_all` one statement, `Error::StaleRecords` when fewer rows matched | `repository` ("update_all: one statement updates all three; stale ones are counted"), `diesel_repository` (StaleRecords, also partly stale) | ok |
| R16 | the `_all` forms refuse two shards with `Error::CrossShard` | `diesel_repository`, `repository` (`one call can't write to shard 1/0 and shard 0/0`) | ok |
| R17 | what `add`/`update` give back on each database (the table: RETURNING on PostgreSQL and MariaDB for `add`, PostgreSQL only for `update`) | `repository_returns` **new**, on PostgreSQL, MySQL, MariaDB, SQLite | ok |
| R18 | a row read back has no events; a value given back as passed keeps them | `repository_returns` **new** | ok |
| R19 | read methods and their return types; `get_by_id` missing is `Error::NotFound` | `diesel_repository`, `repository` | ok |
| R20 | a condition with another table's column or a wrong-type value doesn't compile; a borrowed `&str` doesn't, a `String` does | compile probes -> `E0271`, `E0277`; `wallets::currency.eq(currency)` with `currency: &str` -> `error[E0521]: borrowed data escapes outside of function`; `.to_owned()` compiles | ok; then changed (EKB-0384): a lent `&str` compiles and runs (`wallet-example/tests/borrowed_values.rs`), and the page says so |
| R21 | ready-made reads skip `DELETED`, read the primary, route by id, read by condition on every shard at once in shard order, run outside any transaction; `NoSharding`: the default shard only | `diesel_repository` (soft delete), `replica_reads` **new**, `shard_reads`, probe `nosharding_reads_the_default_shard_only` | ok |
| R22 | `find_all_by_ids`: `id = ANY(...)` on PostgreSQL, `id IN (...)` elsewhere; a repeat asked once | probe `find_all_by_ids_sql` (`debug_query`): PostgreSQL `... "wallets"."id" = ANY($1) ...`, MySQL and SQLite `... IN (?, ?) ...`; `diesel_repository` (repeat id) | ok |
| R23 | `find_one_where`: the first shard's row; more than one on a shard is `Error::TooManyRows` | `diesel_repository` (TooManyRows), `shard_reads` | ok |
| R24 | custom-query selectors, blocking `Db`/`Dbs` and async `AsyncDb`/`AsyncDbs` | `repository`, `diesel_repository`, `blocking`: passed | ok |
| R25 | `key`: an id, a `ShardIdentifier` or `DefaultShard`; an unknown shard as the policy says; no replica: `readonly_db` reads the primary | `repository_macro` (`db(ShardIdentifier::DEFAULT)`), `shard_layout`, `replica_reads` **new** | ok |
| R26 | `tx_db` refuses another shard's transaction with `Error::WrongShard` | `diesel_repository` | ok |
| R27 | what a `Db` runs; `get_result` with no row is `Error::Database(NotFound)` | probe `executor_*`: `get_result with no row: Err(Database(NotFound))` | ok |
| R28 | `with_connection` hands over the connection; `diesel_async::RunQueryDsl` runs your database's own SQL | `repository` ("add_if_absent": `with_connection`, PostgreSQL's `ON CONFLICT DO NOTHING`, MySQL's and MariaDB's `INSERT IGNORE`) | ok |
| R29 | on a pool a statement borrows a connection only while it runs; in a transaction every statement uses its connection | probe `a_statement_borrows_a_connection_only_while_it_runs` (pool of 1): `a Db held across statements: Ok(1) Ok(1) Ok(1)`; with a transaction open, `tx_db` Ok and `db()` -> `Err(Pool("timed out waiting for a connection from the pool after 1s (pool_timeout)"))` after 1000 ms | ok |
| R30 | the examples: a read on every replica at once, a join, a count added up, a write joining the caller's transaction and raising the version | `repository` (`find_all_by_owner_id`, `total_opened_wallets`, `mark_all_settled` in a transaction, on 4 databases); the join: read `ekbatan-rs-examples/axum-wallet-rest-async-pg/src/repository/wallet_repository.rs` (`find_all_notifying`) | ok |
| R31 | joining two columns of different types doesn't compile | compile probe -> `E0277` | ok |
| R32 | a write inside `perform()` with `None` commits at once, outside the action, with no event row | probe `executor_*`: `write with None inside perform, then Err: ...; wallets of the owner 1, event rows 0` (SQLite, PostgreSQL) | ok |
| R33 | ready-made reads skip `DELETED`; a query you write does not | `diesel_repository`, `repository` ("soft delete") | ok |
| R34 | `RepositoryRegistry` keys each repository by its `Persistable` type; the executor writes each staged type through it | `actions` **extended** (no repository for `Wallet`: `Error::Unexpected` `No repository found for entity type: Wallet. ...`, nothing written) | ok |

## docs/reference/action.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| A1 | the `Action` / `AsyncAction` traits as shown | every action test compiles against them (`actions`, `action_macro`): passed | ok |
| A2 | `execute::<A>` takes `A::Params`; wrong params don't compile | compile probe -> `error[E0308]: mismatched types` | ok |
| A3 | every `Action` is an `AsyncAction`; both kinds in one registry; both executors run both | `action_macro` `async_and_blocking_actions_run_through_the_executor_with_their_principal`, `blocking`: passed | ok |
| A4 | `#[action]` writes `Action` for a plain `fn`, `AsyncAction` for an `async fn`; `Params` from `&Params`, `Result` from the return type; the principal optional | `action_macro` (both kinds, with and without the principal); `cargo test -p ekbatan-macros`: 11 passed | ok |
| A5 | other methods stay the action's own; a generic action works | `ekbatan-macros` tests; `action_macro` (`fn who` beside `perform`) | ok |
| A6 | `use ekbatan::action` brings both; a module with its own `action` writes `#[ekbatan::action]` | compile probe (`mod action {}` + `use ekbatan::action`) -> `error[E0255]: the name \`action\` is defined multiple times` | ok |
| A7 | the compile-time refusals, each with a message | `ekbatan-macros` (`a_block_without_perform_is_refused`, `a_hand_written_trait_impl_is_refused`, `the_plan_principal_and_params_in_another_order_are_refused`, `self_other_than_borrowed_is_refused`, `params_other_than_borrowed_are_refused`, `a_return_type_other_than_result_is_refused`, `params_or_result_named_through_self_are_refused`); `cargo test -p ekbatan --doc` (8 compile-fail on `Action`) | ok |
| A8 | a hand-written impl works the same | `hand_written_event`, `action_spec`: passed | ok |
| A9 | params saved as camelCase JSON in `action_params` of every event row | `actions`, `event_persister_ported`: passed | ok |
| A10 | `#[action_params]` derives `Clone, Debug, Serialize, Deserialize` with `rename_all = "camelCase"`; deriving them yourself, or params without it, don't compile | `cargo test -p ekbatan --doc` (8 compile-fail in `action/params.rs`) | ok |
| A11 | no input: an empty struct with braces | every `NoParams {}` in the tests | ok |
| A12 | refused at compile time: `()`, unit, tuple, enum, own `rename_all`, `transparent`/`into`/`from`/`try_from` | `cargo test -p ekbatan --doc`; compile probe: `#[action_params]: serde's \`transparent\`, \`into\`, \`from\` and \`try_from\` write or read the params as another type's JSON; ...` | ok |
| A13 | a nested struct keeps its own field names | probe `nested_keys_unknown_and_missing_keys`: `nested params: {"orderLines":[{"unit_price":10.50}]}` | ok |
| A14 | values written as in an event: base64 bytes, Java's times, `PT1.5S` | `cargo test -p ekbatan --test java_shapes` (`params_write_bytes_and_times_as_jackson`, `params_write_durations_as_jackson`): 11 passed | ok |
| A15 | params that aren't a JSON object: `Error::Invalid`, "action params must serialize to a JSON object", refused "when the event rows are written", the changes roll back | probe `executor_*` (SQLite, PostgreSQL): `Err(Invalid("actionParams must serialize to a JSON object; use a struct params object, not null/scalar/list")); wallets written 0, event rows 0`; read `ekbatan/src/action/aio/executor.rs` (`serialize_action_params` before any transaction) | fixed page |
| A16 | registering the same type twice keeps the last one | `executor_setup` **new** `the_registry_keeps_one_instance_per_type_the_last_one_registered` | ok |
| A17 | never registered: `Error::Invalid` "No action registered for class ...", before `perform()` | `executor_setup` **new** (`No action registered for class NeverRegistered`), `actions` | ok |
| A18 | phase one opens no transaction; phase two writes rows and event rows together | `telemetry` (perform span ends before the transaction spans), `partial_commit` | ok |
| A19 | each attempt gets a fresh plan | `actions` (retried action), `event_row_dates` **new** (second attempt's dates) | ok |
| A20 | the principal is in no column; it is in the log line and `ekbatan.action.principal`, taken or not | `logs` (`Executing OpenOne [principal=]`), `telemetry` (`ekbatan.action.principal`); read `ekbatan/src/action/event_persister.rs:228` (`EventEntity`: no principal column) | ok |
| A21 | `Err` stops: nothing staged is written | `actions` ("refused, nothing written"), probe `executor_*` | ok |
| A22 | `Error::action(...)`, `action_error::<T>()`, `RetryOn::error::<T>()` | `actions` (`gave_up.action_error::<Flaky>()`), `action_spec` | ok |
| A23 | the executor's clock stamps the event rows' dates | `event_row_dates` **new** (a ticking clock: `started_date`, `completion_date`, `event_date` from its readings) | ok |
| A24 | a write in `perform()` with no transaction is written at once, no event row | probe `executor_*` (see R32) | ok |
| A25 | a retry runs `perform()` again; `no_retry()` turns retries off | probe `executor_*`: `max_retries 0: 1 call(s)`; `executor_setup` **new** (`no_retry` empties the list) | ok |
| A26 | one instance serves every call | `executor_setup` **new** | ok |
| A27 | default: a stale record retried once after 100 ms, `StaleRecord` or `StaleRecords` | `executor_setup` **new** (default list `[("StaleRecord", 1, 100ms)]`); probe `executor_*`: two stale rows -> `Retrying StaleTwoOnce (retry 1/1) due to StaleRecord: expected to update 2 rows of wallets but updated 0`, then Ok | ok |
| A28 | `max_retries` counts retries: `RetryConfig::new(1, ...)` runs up to twice | probe `executor_*` (above: 2 calls) | ok |
| A29 | cross-shard refused by default, nothing written; allowed per call; no two-phase commit | `actions`, `logs`, `partial_commit` | ok |
| A30 | an action run inside `perform()` commits at once and stays if the outer one fails | probe `nesting_*` (PostgreSQL, SQLite): `outer failed: Err(Invalid("the outer action fails")); inner's wallet kept: 1; inner's event rows 1, outer's 0` | ok |
| A31 | a blocking action in the async executor runs through `block_in_place`; a current-thread runtime panics | probe `blocking_action_on_a_current_thread_runtime`: `panicked: can call blocking only when running on the multi-threaded runtime` | ok |

## docs/reference/action-plan.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| P1 | the signatures shown | `action_plan` **new** (calls each): passed | ok |
| P2 | a model's events become event rows, an entity has none | `action_plan` **new** `changes_and_events_in_the_order_things_were_staged` (a notification adds no event) | ok |
| P3 | `plan.add(wallet)` gives back a `Wallet` | `action_plan` **new** | ok |
| P4 | one writer at a time (`&mut ActionPlan`) | read `ekbatan/src/action/blocking/action.rs` (`plan: &mut ActionPlan`) | ok |
| P5 | `add` returns the value as given, events included; the plan fills in nothing; `with_initial_version()` is 1 | `action_plan` **new** `add_gives_back_the_value_as_given_and_update_the_next_version`; `model` `the_plan_hands_back_models_with_their_events_as_java` | ok |
| P6 | `update` returns version + 1, events kept | `action_plan` **new** | ok |
| P7 | `add_all` / `update_all` keep the order and stop at the first error | `action_plan` **new** `add_all_and_update_all_keep_the_order_and_stop_at_the_first_error` | ok |
| P8 | one id once per call per type: `Error::Unexpected` `Wallet ... is already registered for addition operation, cannot update. ...`; nothing written | `action_plan` **new** `one_row_is_staged_once`; `actions` **extended** (StagesTwice: no wallet, no event row) | ok |
| P9 | `additions::<E>()` / `updates::<E>()` in staging order, empty for other types; `updates` at the read version | `action_plan` **new** | ok |
| P10 | `has_changes()`; an empty plan is not an error, one event row is written | `action_plan` **new**; `actions` ("no changes: one action row on the default shard") | ok |
| P11 | `changes()` in first-staged type order, with `model_name()`, `addition_count()`, `update_count()`, `events()` | `action_plan` **new** | ok |
| P12 | `events()`: per type, additions then updates; entities add nothing | `action_plan` **new** | ok |
| P13 | `ActionAssert` is built on them | read `ekbatan-test-support/src/action.rs:30-79` | ok |
| P14 | the executor's steps: per type one INSERT, one UPDATE, then the event rows | `telemetry`, `large_batches`; read `ekbatan/src/repository/registry.rs:103,107` | ok |
| P15 | a staged type with no repository: `Error::Unexpected` ("No repository found for entity type: ..."), before any transaction | `actions` **extended** (the message, no wallet, no event row) | ok |
| P16 | types written in the order first staged | probe `executor_*`: the same two taken ids staged in either order fail on the first type staged (PostgreSQL `notifications_pkey` vs `wallets_pkey`; SQLite `UNIQUE constraint failed: notifications.id` vs `wallets.id`) | ok |
| P17 | (missing) a type with more rows than one statement holds goes in several statements in the same transaction | `large_batches` | fixed page (added) |
| P18 | a stale update rolls back the shard: `StaleRecord` (one row) / `StaleRecords` (several); the default retries both | `large_batches` ("one stale wallet undid the whole update"); probe `executor_*` (two stale rows retried) | ok |
| P19 | a retry gets a new plan | `actions`, `event_row_dates` **new** | ok |
| P20 | a call staging nothing writes one event row, no event, on the default shard | `actions` ("no changes: one action row on the default shard") | ok |

## docs/reference/action-executor.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| E1 | the signatures shown; `pub event_persister` | `executor_setup` **new** (`as_async().event_persister`, `ActionExecutor::from`) | ok |
| E2 | `execute` uses the default configuration, `execute_with` the one passed | `actions`, probe `executor_*` | ok |
| E3 | both executors run both kinds; the blocking executor is the async one under `block_on`; `as_async()`, `ActionExecutor::from` | `action_macro`, `blocking`, `executor_setup` **new** | ok |
| E4 | an unregistered type: `Error::Invalid`, before anything runs | `executor_setup` **new**, `actions` | ok |
| E5 | builder: four required parts; defaults `SingleTableJsonEventPersister`, `SystemClock`, one stale retry after 100 ms, cross-shard refused | `executor_setup` **new** (missing parts, default configuration); read `ekbatan/src/action/aio/executor.rs:476-477` | ok |
| E6 | a missing part is `Error::Invalid` naming it (`namespace is required`, ...) | `executor_setup` **new** (async and blocking builders) | ok |
| E7 | namespace: dot-separated identifiers; `my-service` refused, write `my_service` | `executor_setup` **new** (the message), lib `namespace_is_dot_separated_identifiers` | ok |
| E8 | steps 1-6 of one call | `executor_setup`, `actions`, probe `executor_*` (params checked before writing), `logs`, `telemetry` | ok |
| E9 | one transaction: one multi-row INSERT per type, one UPDATE per type matched on id and version, raising it | `repository` ("update_all: one statement"), `large_batches`; read `ekbatan/src/repository/registry.rs:103,107` | ok |
| E10 | no events: one row with the event columns empty | `event_persister_ported` (`should_persist_sentinel_row_for_zero_events`): passed | ok |
| E11 | commit together or not at all: a stale UPDATE or failing event rows roll the shard back | `large_batches`, `telemetry` **extended** (event rows refused on MEXICO: MEXICO rolled back), `logs` (`Transaction rolled back [shard=(1,0)]: Invalid`) | ok |
| E12 | 65535 / 32766 values per statement; 8191 / 4095 rows of 8 columns; 5041 / 2520 event rows; in order, in the same transaction | `large_batches` (9000 wallets and their 9000 events in one action, on 4 databases) | ok |
| E13 | Java's jOOQ sends such a batch as one statement, values written into the SQL | read Java `AbstractRepository.java:398-409` (one `insertInto(table, fields)` with every record's `values`); jOOQ 3.21.9 `DefaultRenderContext.java:835-840, 900-903, 1043-1047` (past 65535 bind values on PostgreSQL: rendered again `INLINED`; on MySQL and MariaDB the drivers' client-side prepared statements, their default, write the values into the SQL); Java's recorded run: `docs/ACTIONS-LEDGER.md` A1 (15000 wallets in one action, on all three) | ok |
| E14 | a call that staged nothing: one event row on the default shard | `actions` | ok |
| E15 | the `ExecutionConfiguration`, `RetryConfig`, `RetryOn` API | `executor_setup` **new** | ok |
| E16 | `builder()` starts from the default; `with_retry` adds, replaces one for the same failure; `retry_configs` replaces all; `no_retry` removes all | `executor_setup` **new** | ok |
| E17 | `max_retries` counts tries after the first; 0 turns it off; 2 allows three attempts | probe `executor_*`: `max_retries 0: 1 call(s)`, `max_retries 3, delay 200 ms: 4 calls` | ok |
| E18 | the delay is fixed | probe `executor_*`: `4 calls in 605-608 ms (fixed: ~600, doubling: ~1400)` | ok |
| E19 | a failure from `perform()` or from the writes can be retried | `actions` (Flaky from perform), probe (stale from the writes) | ok |
| E20 | the chain is searched; policies in order, first match used; a driver's error type matches inside `Error::Database` | probe `executor_*`: `Error::Database under RetryOn::error::<diesel::result::Error>: 2 calls`; read `ekbatan/src/action/config.rs` | ok |
| E21 | no match or retries used up: the last error returned | `actions` (`gave_up.action_error::<Flaky>()`) | ok |
| E22 | cross-shard refused before anything is written, naming two shards | `logs` (`one call can't write to shard 0/0 and shard 1/0`), `actions` | ok |
| E23 | allowed: a WARN before the first commit naming the shards; a partial failure an ERROR line starting `CRITICAL:` naming committed and failed shards | `logs` (`FailsOnMexico spans 2 shards: [...] [allowCrossShard=true]` at WARN, then the CRITICAL line) | ok |
| E24 | span attributes `ekbatan.shard.cross_shard`; on a partial failure `partial_commit_failure`, `committed_shards`, `failed_shard` | `telemetry` **extended**: a partial commit gives `partial_commit_failure` true, `committed_shards` `[0/0]`, `failed_shard` `1/0` on `ekbatan.action.persist` | ok |
| E25 | the alarm fires on a panic or a dropped call; a call dropped during a shard's `COMMIT` still names that shard as failed | `partial_commit` (panic and drop: `Error: Panic: ...`, `Error: Cancelled: ...`); read `ekbatan/src/action/aio/executor.rs:213-239, 520-537` (a shard counts as committed only once its commit returned) | ok |
| E26 | the `EventPersister` trait; called once per shard in its transaction after the staged rows; an `Err` rolls the shard back | `telemetry` **extended** and `partial_commit` (persisters of their own), `event_persister_ported` | ok |
| E27 | `event_payload(&emitted)`; the persister public on both executors | read `ekbatan/src/action/event_persister.rs:169`; `executor_setup` **new** | ok |
| E28 | span names: `ekbatan.action.execute` > `perform`, `persist`, one `ekbatan.transaction` per shard; log lines are `tracing` events | `telemetry`, `logs` | ok |

## docs/reference/model.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| M1 | `id` and `state` required, `validate` optional; the state bound `Copy + Eq + Debug + Send + Sync + 'static` | compile probes: `#[model] needs \`id = ...\``, `#[model] needs \`state = ...\``; read `ekbatan/src/domain/model.rs:13` | ok |
| M2 | named fields, no generics, no `base` field; field types `Clone`, `Debug`, `PartialEq` | compile probes: `#[model] needs named fields`, `... a struct without generic parameters`, `... adds a field called \`base\`; rename this one`; a field type without them -> `E0277` (Clone, Debug), `E0369` (`==`) | ok |
| M3 | a private `base`; fields private with getters returning references | `cargo test -p wallet-example --doc`: 2 compile-fail (`E0616` on `balance` and `base`): passed | ok |
| M4 | the macro derives `Clone, Debug, PartialEq`: deriving them again fails | compile probe `#[derive(Clone)]` -> `error[E0119]: conflicting implementations of trait \`Clone\`` | ok |
| M5 | the trait methods listed; `model_name()` is the event rows' `model_type` | `event_persister_ported`, `model`: passed | ok |
| M6 | `build()` refuses a field not set (`owner_id cannot be null`) and a version below 1, then runs `validate` | `model` `a_missing_field_is_named_as_java_names_it`, **new** `validate_runs_in_build_and_not_in_next_version` | ok |
| M7 | `created_date` required; `updated_date` defaults to it; both cut to microseconds; SQLite keeps the text as written | `model` **new** `dates_are_cut_to_microseconds_and_created_date_is_required` (123,456,789 ns -> 123,456,000; `createdDate cannot be null`); read `ekbatan/src/persistence/instant.rs:101-118` (SQLite gets `%F %T%.f`) | ok |
| M8 | nothing moves `updated_date`; the version moves in the write | `repository` (update gives back `next_version()`, dates unchanged), `action_plan` **new** | ok |
| M9 | a change makes a new value; setting a field in place doesn't compile (`E0616`) | `cargo test -p wallet-example --doc` | ok |
| M10 | `with_event` takes `impl ModelEvent<Wallet>`: another model's event doesn't compile | compile probe -> `E0277` (`ModelEvent<Wallet>` not implemented) | ok |
| M11 | a model read back has no events; `copy()` keeps them; a written value still carries them | `model` `copy_keeps_the_events_and_adds_new_ones`, `repository_returns` **new** | ok |
| M12 | `WHERE version = ?`, raised by one; `Error::StaleRecord`; one retry by default | `repository`, `executor_setup` **new** | ok |
| M13 | a row at `i64::MAX` is refused by `ActionPlan::update` and every repository update with `Error::Invalid`, before any SQL | `repository` (`largest_version`, on 4 databases), `model` `the_largest_version_has_no_next_one` | ok |
| M14 | "as Ekbatan for Java refuses it" | read Java `ActionPlan.java:80-84` (`nextVersion()`), `Model.java:88,112,238` (the version wraps, the builder refuses it); but `AbstractRepository.java:462-464, 521-530` (`update`, `updateNoResult`: `currentVersion + 1`, no check before the SQL), `:631, :670` (`updateAll`: the database's `version + 1`) | fixed page (Java's `ActionPlan.update` only) |
| M15 | ready-made reads skip `state` = `DELETED`; no delete method | `diesel_repository` (soft delete) | ok |
| M16 | `PartialEq`: the base (id, state, version, both dates) and the fields; events don't count | `model` `equality_ignores_events_and_next_version_adds_one`; read `ekbatan/src/domain/model.rs:82-90` | ok |
| M17 | `validate` runs last in `build()`, on `copy()...build()` and on rows read back; not in `next_version()` | `model` **new** `validate_runs_in_build_and_not_in_next_version` | ok |
| M18 | the builder table: `copy_base` takes id, state, version, dates, events; `events(...)` replaces them; `with_initial_version` is 1; `increase_version` adds one | `model` **new** `copy_base_takes_the_base_of_another_value` | ok |

## docs/reference/entity.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| EN1 | the same arguments and struct rules as `#[model]` | compile probes: `#[entity] needs named fields`, `... a struct without generic parameters`, `... adds a field called \`base\``; `Notification` (`validate = ...`) in every test | ok |
| EN2 | `GenericState`: `Active`, `Deleted`, written `ACTIVE`, `DELETED` (`as_str`, `parse`) | `model` **new** `generic_state_and_plain_ids` | ok |
| EN3 | what `#[entity]` writes; `is_model()` false | `model` `a_new_wallet_has_version_1_its_event_and_equal_dates` (`!Notification::is_model()`) | ok |
| EN4 | without the trait imported, `notification.state()` doesn't compile; `ekbatan::Entity::state(&notification)` does | compile probe -> `error[E0599]: no method named \`state\` found ... trait \`Entity\` which provides \`state\` is implemented but not in scope`; probe `an_entity_trait_named_in_the_call`: `Pending` | ok |
| EN5 | no `with_event`, no dates on the builder | compile probe: `with_event`, `created_date` on `NotificationBuilder` -> `E0599` | ok |
| EN6 | an action writing only entities writes its one row with the event columns empty | `action_plan` **new** (entities add no events), `event_persister_ported` (`should_persist_sentinel_row_for_zero_events`) | ok |
| EN7 | `build()` checks every field and version >= 1, then `validate` | `model` `an_entity_runs_its_validate` (`recipient cannot be blank`) | ok |
| EN8 | `Id::random()` a version-4 UUID; `Id::of` wraps one; an entity can use `ShardedId` | `model` **new** `generic_state_and_plain_ids`; compile probe (a `ShardedId` entity builds) | ok |
| EN9 | `PartialEq`: id, state, version and the fields | read `ekbatan/src/domain/entity.rs:60-64` | ok |
| EN10 | the builder API | `model` **new** `copy_base_takes_the_base_of_another_value` (a notification); EN5 | ok |

## docs/reference/model-event.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| ME1 | `#[model_event(Wallet)]` derives `Clone, Debug, Serialize, Deserialize` with `rename_all = "camelCase"`; deriving them again fails | compile probe `#[derive(Clone)]` -> `E0119`; `model` `events_serialize_with_java_names` | ok |
| ME2 | no generic parameters | compile probe -> `#[model_event] needs a struct without generic parameters` | ok |
| ME3 | no serde dependency needed; own `#[serde(...)]` lines below the macro work | probe crate with no `serde` dependency, `#[serde(rename = "name")]` on a field: `cargo run --offline` printed `{"label":"a","name":null}` | ok |
| ME4 | a field written `modelId`/`modelName` doesn't compile; one through `#[serde(flatten)]` fails the write with `Error::Invalid`, the shard rolls back | `cargo test -p ekbatan --doc` (compile-fail in `domain/event.rs`); `event_persister_ported` (`should_reject_an_event_that_does_not_serialize_to_a_json_object`) | ok |
| ME5 | unit and tuple structs don't compile; an empty event needs braces | `cargo test -p ekbatan --doc` | ok |
| ME6 | `event_type()` is the struct's name; `event_type_name::<E>()` the same; an impl of your own doesn't compile | `hand_written_event`, `cargo test -p ekbatan --doc` (`EventTypeInfo` compile-fail) | ok |
| ME7 | a hand-written event: what the macro would write, named by its type; without the `with` modules bytes are lists of numbers, durations serde's pairs | `hand_written_event`; `cargo test -p ekbatan --test java_shapes` `serde_s_own_shapes_are_not_java_s` | ok |
| ME8 | JSON that isn't an object, or has `modelId`/`modelName`, fails the write with `Error::Invalid` | `event_persister_ported` | ok |
| ME9 | params are saved on the same row; a handler reads them from `envelope.action_params` | `exact_numbers` (wallet-example) `on_*`: 5 passed (handlers' `envelope.action_params`) | ok |
| ME10 | `with_event` refuses another model's event at compile time | compile probe -> `E0277` | ok |
| ME11 | the column table: `namespace`, `action_id` (one per call, the same on every shard), `action_name` without path or generics, `action_params`, `model_id`, `model_type`, `event_type`, `payload`, `delivered` false, `id` | `event_persister_ported` (`should_persist_single_event_with_denormalized_action_context`, `should_persist_namespace_on_every_row`, ...), `partial_commit` (one `action_id` on both shards) | ok |
| ME12 | `started_date` when the attempt began; `completion_date` and `event_date` inside the shard's transaction | `event_row_dates` **new** (a ticking clock, a retried action: `started_date` is the second attempt's reading, `event_date` = `completion_date` after `perform()`) | ok |
| ME13 | two event types with one name in different modules: `Error::Invalid`, "Event type simple name collision" | `event_persister_ported` (`should_reject_different_event_classes_with_same_simple_name`) | ok |
| ME14 | payload: `modelId`, `modelName` first, then the fields in order, camelCase | `cargo test -p ekbatan --test java_json` `an_event_matches_jackson_byte_for_byte`: 9 passed | ok |
| ME15 | a nested struct keeps its own names; Java's and Python's readers skip `unit_price`, reading `unitPrice` as null | probe `nested_keys_unknown_and_missing_keys`: `{"orderLines":[{"unit_price":10.50}],"note":null}`; read Jackson 3.1.8 `DeserializationFeature.java:150` (`FAIL_ON_UNKNOWN_PROPERTIES(false)`), Java `EventHandlingJob.java:654` (the app's mapper, `treeToValue`); Python `src/ekbatan/_json.py:656` ("Unknown keys are ignored") | ok |
| ME16 | a `Decimal` is a JSON number with its digits: `10.50`, `0.00`, `1E-7` below exponent -6, never `-0` | `java_json` `decimals_match_jackson`, `exact_event_json` (4 databases) | ok |
| ME17 | `f64`/`f32` like `0.1`, `1.0`, `1.0E20`, `1.234E-5`; NaN and the infinities as text | `cargo test -p ekbatan --test java_floats`: 7 passed; `float_events` (4 databases) | ok |
| ME18 | `Instant` ISO-8601 ending `Z`; `NaiveDateTime`, `NaiveTime`, `DateTime<FixedOffset>` as Java | `java_json` (`instants_...`, `local_date_times_...`, `local_times_...`, `offset_date_times_match_jackson`) | ok |
| ME19 | bytes as base64 | `java_json` `bytes_match_jackson` | ok |
| ME20 | durations as Java's text: `PT1.5S`, `PT-0.5S`, `PT26H3M4.000005S`, `PT0S`, `PT-1H-0.5S`; no days | `cargo test -p ekbatan --test java_durations`: 5 passed; `duration_events` (4 databases) | ok |
| ME21 | a `Uuid` is its text; an `Id`/`ShardedId` is `{"id":"...","value":"..."}` | `actions` (`wallet-example/tests/actions.rs:213`: the params' id as `{"id": id, "value": id}`) | ok |
| ME22 | an enum by serde's rules; Java's and Python's readers and Java's Avro transform refuse `"Opened"` for `OPENED`; so does the Protobuf transform from Java's next release; 1.3.2's turns it into the first value | read Jackson 3.1.8 `MapperFeature.java:413` (`ACCEPT_CASE_INSENSITIVE_ENUMS(false)`), `EnumFeature.java:82,97` (unknown values refused); Python `_json.py:757` (`origin[str(value)]`); Java `JsonToAvro.java:148-152` (main) and `:135-140` (`v1.3.2`); `OutboxToProtobufTransform.java:314-324` (main refuses); `v1.3.2` `:301` (`ignoringUnknownFields()`, the field left at its first value) | ok |
| ME23 | the macro writes those forms on fields and their `Option`s (a missing key reads `None`); rows written before read back | `java_json` `what_serde_wrote_before_still_reads`, `java_shapes` `an_event_reads_back_what_it_wrote_and_what_serde_wrote_before`; probe `nested_keys_...`: `missing Option: Ok(... note: None)` | ok |
| ME24 | a nested struct without the `with` modules: NaN as null, `{"secs":1,"nanos":500000000}`, `[1,2,255]` | `java_shapes` `serde_s_own_shapes_are_not_java_s`, `serde_s_own_floats_lose_nan` | ok |
| ME25 | number reading: text numbers, whole numbers refuse `"5.0"`, `"1e3"`, `"1_0"`; fractions cut toward zero; out of range refused; NaN spellings; empty text and `"null"` no value; `true`/arrays/objects refused | `cargo test -p ekbatan --test java_numbers`: 4 passed (`reads_what_jackson_read_into_every_number_type`, Python's recording); `java_floats` `reads_what_java_reads_and_refuses_what_it_refuses` | ok |
| ME26 | `i128` and unsigned read as a `BigInteger` in their range; `i8` refuses 128-255; `f64` keeps `-0.0` | `java_numbers` (`rust_types`, `expected`) | ok |
| ME27 | a `Decimal` refuses what it can't hold, never rounds; rust_decimal's `from_str` rounds `0.12345678901234567890123456789` to `0.1234567890123456789012345679` | `cargo test -p ekbatan --test big_numbers` `a_decimal_refuses_a_number_it_can_t_hold_exactly_rather_than_round_it`; probe `rust_decimal_s_own_from_str`: `"0.1234567890123456789012345679"` | ok |
| ME28 | `BigInt`, `BigUint`, `BigDecimal` with `big_number`: every digit as a JSON number; `BigInt` refuses `1.5`, `1E+3`; any type printing a number works | `big_numbers`: 6 passed | ok |
| ME29 | durations read Java's forms (`P1DT2H`, `-PT1S`, `PT1H-30M`, `pt1.5s`, `1.5`, empty text) | `java_durations` `reads_what_jackson_reads_and_refuses_what_it_refuses` | ok |
| ME30 | `std::time::Duration` can't be negative: a handler fails naming the field (`lapse: a negative duration, ...`); one past Java's 2^63 s fails the action; `TimeDelta` ~292 million years; Python keeps microseconds | `duration_events` (4 databases: the `lapse` line, the action past Java's refused), `java_durations` (`python_reads_this_port_s_text_to_the_microsecond`) | ok |
| ME31 | checked against values Java wrote; `HashMap` order; a `Decimal` has no negative scale (`1E+3` written `1000`) | `java_json`, `events_twins` (Java's recorded rows): 3 passed | ok |
| ME32 | every database keeps the digits; MySQL's own `JSON` would give `10.0`; MariaDB rows Java wrote have spaces after `:` and `,` | `exact_event_json` (4 databases), `mysql_json_column`: 2 passed; `wallet-example/tests/fixtures/events-twins/java.mariadb.out:27` | ok |
| ME33 | unknown keys ignored; a missing key an error unless an `Option` | probe `nested_keys_...`: unknown `modelId`, `modelName` -> Ok; `{"note":"n"}` -> `Err("missing field \`orderLines\` ...")` | ok |
| ME34 | `EventEntityRepository::find_all(&mut db)` reads the rows | probe `events_named` (used in every executor probe) | ok |

## docs/reference/keyed-locks.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| K1 | `acquire` waits; `try_acquire` gives `None` while the key stays taken; other keys free | `keyed_locks` (PG, MySQL, MariaDB, SQLite), lib `in_process_locks_serialize_one_key_and_free_on_max_hold`, `redis_locks` on_redis/on_valkey: passed | ok |
| K2 | blocking: the same calls without `.await`, `Lease::release()` | `lock_twins` (blocking_acquire lines, PG/MySQL/MariaDB), `redis_locks` (blocking lease on a plain thread): passed | ok |
| K3 | both traits imported: spell `AsyncKeyedLockProvider::acquire(&*locks, key, hold)` | probe `wallet-example/tests/zz_fork_probe_ambig.rs` (deleted): `cargo test -p wallet-example --test zz_fork_probe_ambig --no-run` -> `error[E0034]: multiple applicable items in scope`; with the spelled-out call: 1 passed | ok |
| K4 | at `max_hold` the lock is let go, WARN `Lock 'wallet:42' force-released: held longer than its max hold` | `keyed_lock_rules` (new): that line at WARN and `is_held()` false on PG, MySQL, MariaDB, SQLite, in-process, Redis; `keyed_locks`: key free after max_hold | ok |
| K5 | `Ok(None)` after all of `max_wait`; zero = one try; `Duration::MAX` has no limit | `keyed_locks` (ZERO, 300/700 ms, Duration::MAX; 4 DBs), `redis_locks` (Duration::MAX) | ok |
| K6 | broken backend: `Error::Lock { key, source }`, text `lock 'wallet:42' could not be acquired: ...`; source an ekbatan `Error` (SQL) or `redis::RedisError` | `cargo test -p ekbatan --features redis --lib keyed_lock` (8 passed: out-of-reach database and Redis tests check key and source type); `keyed_lock_rules`: text `lock 'wallet:4' could not be acquired: no database connection: ...` on 4 DBs | ok |
| K7 | blank key, zero `max_hold`: `Error::Invalid` before the backend is asked | lib `blank_keys_and_zero_holds_are_refused_before_any_connection`, `on_redis::blank_keys_zero_holds_and_blank_namespaces_are_refused_without_redis`: passed | ok |
| K8 | a dropped lease is released: `AsyncLease` in the background, `Lease` before the drop returns (background on a runtime thread) | `keyed_locks` (dropped lease, plain-thread drop; 4 DBs), `redis_locks` (on a runtime, no runtime, blocking lease) | ok |
| K9 | `AsyncLease` dropped with no runtime: "the SQL provider's by closing its connection" - not on SQLite, whose row is released on ekbatan's runtime, as Redis's | read `ekbatan/src/keyed_lock/aio.rs:138-160`, `sql.rs:101` (`freed_by_drop` false on SQLite); `keyed_locks` plain-thread drop passes on SQLite | fixed page |
| K10 | "Releasing twice is harmless" - `release()` takes the lease; a second release doesn't compile | `cargo test -p ekbatan --doc keyed_lock`: `aio.rs AsyncLease::release (line 126) - compile fail ... ok` | fixed page |
| K11 | `is_held()` "false after `release()`" - can't be asked after `release()`; false once `max_hold` passed | same doctest; `keyed_locks`, `keyed_lock_rules` (false after max_hold) | fixed page |
| K12 | the deposit-endpoint and job-worker code is the examples' | read `ekbatan-rs-examples/axum-wallet-rest-async-pg/src/web.rs:150-160`, `job-worker-pg/src/jobs.rs:103` | ok |
| K13 | `perform()` runs before the transaction; commit before `execute` returns | read `ekbatan/src/action/aio/executor.rs:143,280,325`; `telemetry` (perform and persist > transaction spans under execute): passed | ok |
| K14 | not re-entrant: a task taking a key it holds waits for itself | `keyed_lock_rules`: own try for the held key -> `None` on PG, MySQL, MariaDB, SQLite, in-process, Redis | ok |
| K15 | Java and Python let the same thread / Python task back in | read Java `ekbatan-core/.../concurrent/KeyedReentrantHolder.java`, Java's recorded `locks-twins/java.mysql.out` (`reenter.fast: true`); Python `src/ekbatan/locks/base.py:4`, `aio/locks/base.py:195` | ok |
| K16 | in-process: tokio mutex per key; served in the order they came; idle keys forgotten | read `in_process.rs:18-31`; `keyed_lock_rules`: 5 waiters served 0,1,2,3,4; probe `zz_fork_probe_forget.rs` (deleted): 200,000 distinct keys taken and let go, RSS 7,792 -> 10,256 KB, last 1000 calls 6.5 ms vs first 1000 7.8 ms (a kept map is scanned on each call) | ok |
| K17 | scope: PG the database; MySQL/MariaDB server-wide names; SQLite the file | `keyed_lock_rules`: held in one database -> free in another database on the same PG server and in another file beside the SQLite one; taken in another database on the same MySQL and MariaDB server | ok |
| K18 | one connection per lease (SQLite too) | `keyed_lock_rules`: pool of 1 with a lease held -> the next try waits `pool_timeout`, `Error::Lock` (4 DBs) | ok |
| K19 | `Postgres/MySql/MariaDb/SqliteKeyedLockProvider` are other names; SQL from the pool's dialect | read `ekbatan/src/keyed_lock/mod.rs:43`, `sql.rs` (match on dialect) | ok |
| K20 | an app can't build an `AsyncLease`, so can't write a fake provider | read `aio.rs:83` (`pub(crate) fn new`) | ok |
| K21 | Java and Python have no in-process provider; their apps can write a fake | read Java `ekbatan-core/.../concurrent/` (PG/MySQL/MariaDB providers only; `KeyedLockProvider.java:77`, `Lease` :137 interfaces); Python `locks/__init__.py:4`, `base.py:118` (Protocol) | ok |
| K22 | a dead session frees the key; the holder isn't told: `is_held()` true, the release logs it | `keyed_locks` (session killed: others get in, `is_held()` true, ERROR/WARN at release; 4 DBs) | ok |
| K23 | connection pooled only after a clean unlock; ERROR `Lock 'wallet:42' could not be released (...)`; WARN when no longer held | `keyed_locks` (ERROR on PG/MySQL/MariaDB; WARN `was no longer held by its connection` on SQLite); read `sql.rs` release | ok |
| K24 | anything given up part way closes its connection | `keyed_locks` (waiter given up by timeout, release cancelled part way, plain-thread drop) | ok |
| K25 | key -> first 8 bytes of SHA-256 (`lock_key_hash`); PG advisory key; MySQL/MariaDB hex name; SQLite `lock_key`; Java same numbers | lib `keys_hash_as_javas_lock_key_hash`; `lock_twins` (`name.wallet_abc` = `[-9133792321015084474]` PG, `[813e4046e5b48a46]` MySQL/MariaDB, as Java's recorded lines); `keyed_lock_rules` (SQLite row); read Java `LockKeyHash.java:40-41` | ok |
| K26 | SQLite row: number, holder, runs out `max_hold` after taking, ms since 1970 UTC | `keyed_lock_rules`: `lock_key` -9133792321015084474, owner not 0, `locked_until` within the system clock's ms + 10000 | ok |
| K27 | SQLite takes a free or run-out row; release deletes its own; a dead holder frees only at its time | `keyed_lock_rules`: row gone after release; a dead holder's row (owner 42, 1.5 s): try ZERO `None`, then taken over after its time with a new owner | ok |
| K28 | SQLite wait given up part way deletes its row in the background | `keyed_locks` `sqlite_waits_given_up_mid_insert_leave_no_row`: passed | ok |
| K29 | SQLite waiters poll 5 ms doubling to 50 ms; see a release within about 50 ms | read `sql.rs:284-309`; `keyed_lock_rules`: waiter got the key 8.2 ms after the release | ok |
| K30 | SQLite table is the app's; the error gives the `CREATE TABLE` shown | `keyed_locks` `sqlite_table` (Error::Lock -> Error::Invalid containing `SQLITE_KEYED_LOCKS_TABLE`); read `sql.rs:27-31` = page's block | ok |
| K31 | pool used up: waits `pool_timeout` before it even waits for the key | `keyed_lock_rules`: a ZERO-wait try took 501-504 ms with `pool_timeout` 500 ms, then `Error::Lock` (4 DBs) | ok |
| K32 | `member.config_for("lock_config").unwrap_or(member.primary_config())`; examples' `ekbatan.toml` has `lock_config` | read `ekbatan-rs-examples/axum-wallet-rest-async-pg/src/app.rs:85-92` and its `ekbatan.toml` | ok |
| K33 | 5 s segments; PG `lock_timeout` + `pg_advisory_lock`, zero wait `pg_try_advisory_lock`, 55P03 not the message | read `sql.rs`; `keyed_locks` `postgres_with_german_messages`: passed | ok |
| K34 | MySQL/MariaDB `GET_LOCK(name, seconds)` | read `sql.rs`; `keyed_locks` (statements counted) | ok |
| K35 | queued inside the database: gets the lock the moment the holder lets go | `keyed_lock_rules`: 2.9 ms (PG), 1.9 ms (MySQL), 2.0 ms (MariaDB) after the release | ok |
| K36 | MySQL rounds 300 ms to 0, 500/700 ms to 1 s, 1500 ms to 2 s, as Java; MariaDB keeps the fraction | `keyed_locks` (300/700 ms); `lock_twins --nocapture`: MySQL 500->1000, 1500->2000 ms buckets (= Java's `java.mysql.out`), MariaDB 500->500, 1500->1500 | ok |
| K37 | the wait is sent as given; the last segment's once | read `sql.rs:330-345`; `keyed_locks` (700 ms on MySQL takes >= 900 ms) | ok |
| K38 | Java's is `ekbatan-keyed-lock-redis`; here the `redis` feature | read Java `ekbatan-keyed-lock-redis/src/main/java/.../RedisKeyedLockProvider.java`; `ekbatan/Cargo.toml:44` | ok |
| K39 | `ekbatan::redis` is the `redis` crate; blank namespace refused | read `ekbatan/src/lib.rs:56-57`; lib on_redis blank-namespace test: passed | ok |
| K40 | shared with Java and Python | `redis_locks` `shared_with_java_and_python`: passed | ok |
| K41 | hash `ekbatan-lock:wallet:42`, one owner `<provider id>:<n>`, count 1, expiry `max_hold` | `redis_locks` on_redis/on_valkey: passed | ok |
| K42 | Redis holder that dies frees the key only at `max_hold` | `redis_locks` ("never released: the expiry frees it") | ok |
| K43 | release deletes only its owner's lock, publishes `0`; DEBUG when gone, ERROR `could not be released` when Redis is away | `redis_locks` (own owner only + DEBUG; server stopped: ERROR after 1.16 s); `shared_with_java_and_python` (Java waiter gets Redisson's message) | ok |
| K44 | at `max_hold` nothing is sent; a late release is harmless | `redis_locks`: passed | ok |
| K45 | a waiter subscribes and gets the key a few ms after the release; one connection per waiter | `redis_locks --nocapture`: woken 2.8 ms after the release; read `redis.rs:313` (`get_async_pubsub` per waiter) | ok |
| K46 | given up part way gives the key back; refused outright gives nothing back; tested Redis 8.12, Valkey 9.2 | `redis_locks` on `redis:8.12-alpine` and `valkey/valkey:9.2-alpine`: passed | ok |
| K47 | `ConnectionManager` "3 attempts, and 3 seconds ... the numbers of Redisson" - Redisson 4.8.0 (Java's) waits 3 s but retries 4 times | read `ekbatan/src/keyed_lock/redis.rs:98,102`; `redisson-4.8.0-sources.jar` `org/redisson/config/BaseConfig.java:58` (`timeout = 3000`), `:62` (`retryAttempts = 4`; its Javadoc at :302 still says 3) | fixed page; for the user |
| K48 | a command meeting a dropped connection or timeout is sent once more; own-owner try counts as taken | read `redis.rs:282-303`; `redis_locks` ("a try sent twice ... counts its owner once") | ok |
| K49 | Redis down: `Error::Lock` after about a second | `redis_locks on_redis --nocapture`: `Error::Lock` after 1.158 s | ok |
| K50 | `rediss://` with Mozilla's roots; `build_with_tls` with your CA trusts only it | `redis_locks` `over_tls`: passed; read `redis-1.8.4/src/tls.rs:131` (`RootCertStore::empty()` + the given CA), workspace `Cargo.toml` (`tls-rustls-webpki-roots`) | ok |
| K51 | a password in the URL is never printed | `redis_locks` `no_password_is_ever_printed`: passed | ok |
| K52 | the ACL list, exactly | `redis_locks` `with_only_the_permissions_the_docs_list` (same rules as the page): passed | ok |
| K53 | one server or primary with replicas; no Cluster/Sentinel, which Java's Redisson takes | read `redis.rs:105-111` (`redis::Client`); Java `RedisKeyedLockProvider.java:163-179` (any `RedissonClient`) | ok |

## docs/reference/events/types-across-ports.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| T1 | Ekbatan's reader refuses a decimal past a `Decimal`'s 28 digits | `ekbatan` test `big_numbers` (`a_decimal_refuses_a_number_it_can_t_hold_exactly_rather_than_round_it`): 6 passed | ok |
| T2 | rust_decimal's own serde rounds `0.123456789012345678901234567890` to `0.1234567890123456789012345679` | probe `ekbatan-action-event/tests/zz_fork_probe_types.rs` (deleted), `cargo test -p ekbatan-action-event --features avro --test zz_fork_probe_types -- --nocapture`: printed exactly that | ok |
| T3 | `#[model_event]` puts `ekbatan::json::number` on `Decimal`, `big_number` on `BigInt`/`BigDecimal`; written and read as JSON numbers | read `ekbatan-macros/src/lib.rs:927,932`; `big_numbers` (`an_event_writes_big_numbers_as_json_numbers_with_every_digit`): passed | ok |
| T4 | Java refuses a number past 1,000 characters: "Number value length (1200) exceeds the maximum allowed (1000 ..." | read jackson-core 3.1.8 `StreamReadConstraints.java:61` (`DEFAULT_MAX_NUM_LEN = 1000`), `:533` (the message); Java main sets no other limit (no `StreamReadConstraints`/`maxNumberLength` outside tests); the 1,200-digit run is `docs/OPEN-ITEMS.md` item 7 | ok |
| T5 | Python reads it; Python's `int` up to 4,300 digits | read ekbatan-py `src/ekbatan/_json.py:644` (`json.loads(..., parse_float=Decimal)`); `python3 -c` (3.14.7): 4,301-digit int "Exceeds the limit (4300 digits)", 4,300 read | ok |
| T6 | serde_json's `Number`, `BigInt` and `BigDecimal` keep a number whole | probe types: a 90-character `Number` kept; `big_numbers`: passed | ok |
| T7 | `i128`/`u128` about 38 digits, refuse a longer number | probe types: 40 digits -> "number out of range" for both; `i128::MAX` (39 digits) read | ok |
| T8 | `tree_to_value` gives a number past 64 bits to a `Decimal`, `u128` or `BigInt` as written | `ekbatan-action-event` `tree_to_value` (Decimal, u128, i128, Number): 5 passed; probe `wallet-example/tests/zz_fork_probe_tree.rs` (deleted): 60 digits into a `big_number` field unchanged | ok |
| T9 | NaN, Infinity, -Infinity written as text by all three ports, read back by all three | `float_events` (4 DBs), `java_floats` (Java's recorded lines): passed; read jackson-core `JsonWriteFeature.java:38` (`WRITE_NAN_AS_STRINGS(true)`), ekbatan-py `_json.py:530-532,780-784` | ok |
| T10 | Protobuf carries them in a `double`; Avro from Java's next release; 1.3.2's Avro transform refuses | read protobuf-java-util 4.36.2 `JsonFormat.java:2363,2401` ("NaN" for double); Java `v1.3.2` `JsonToAvro.java:116-119,479-483` (double needs a JSON number); main `JsonToAvro.java:517-526` (same at v1.3.1 as at v1.3.2) | ok |
| T11 | `-0.0` comes back as `0.0` from PostgreSQL (the others keep it, in Rust) | probe `wallet-example/tests/zz_fork_probe_negzero.rs` (deleted), 4 DBs: PG stored `"value": 0.0`, read 0.0; MySQL, MariaDB, SQLite stored `-0.0`, read -0.0 | ok |
| T12 | Java reads `-0.0` as `0.0` from every database | `java_floats` (KNOWN_DIFFERENCES from Java's recorded run): passed | ok |
| T13 | numbers as text read as numbers; a whole-number field cuts `5.99` to 5; empty text is no value | `java_numbers` (Rust vs Java's and Python's recorded lines): 4 passed; jackson-databind `DeserializationFeature.java:463` (`ACCEPT_FLOAT_AS_INT(true)`) | ok |
| T14 | an `i8` refuses 128-255 (Java's `byte` wraps); an `f64` keeps `-0.0`'s sign | `java_numbers`, `java_floats`: passed | ok |
| T15 | Avro: `120.50` at scale 18 is `120.500000000000000000` | probe types: `record_to_json` gave `{"price":120.500000000000000000}` | ok |
| T16 | a decimal that doesn't fit the scale is refused, naming the field | read Java `JsonToAvro.java:368` (v1.3.2 and main) | ok |
| T17 | 1.3.2's Avro transform reads numbers as doubles first | read `v1.3.2` `OutboxToAvroTransform.java:85,226` (Jackson 2 `readTree`, fractions as doubles) | ok |
| T18 | an unlimited decimal goes in a `string` field with every digit from the next release; 1.3.2 refuses a number there | read main `JsonToAvro.java:114` (`WrittenNumbers.text`); `v1.3.2` `JsonToAvro.java:457-462` | ok |
| T19 | Protobuf: a nullable number needs `optional`; a plain field turns null into 0 | read `JsonFormat.java:2146-2149,2496` (null means absent); `wallet.streaming.proto` uses `optional double` | ok |
| T20 | Java and Rust keep ns; Python keeps µs without a warning; Avro `timestamp-micros` µs, `timestamp-nanos` ns | `python3`: `fromisoformat('...14:00:00.123456789')` -> `.123456`; read ekbatan-py `_json.py:896,901`; `ekbatan-action-event` `avro` (micros `.123456Z`, nanos `.123456789Z`): 11 passed | ok |
| T21 | Python holds years 1 to 9999 | `python3`: `MAXYEAR 9999`, `'+10000-01-01T00:00:00'` ValueError | ok |
| T22 | an offset: Python and Rust keep `+03:30`; Java gives UTC (ADJUST_DATES_TO_CONTEXT_TIME_ZONE on) | probe `zz_fork_probe_shapes.rs` (deleted): `ekbatan::json::offset_date_time` read `+03:30` back; ekbatan-py `_json.py:901`; jackson-databind 3.1.8 `DateTimeFeature.java:37` (`(true)`) | ok |
| T23 | a zone name never travels | read `DateTimeFeature.java:249` (`WRITE_DATES_WITH_ZONE_ID(false)`), ekbatan-py `_json.py:439` (offset only), workspace `Cargo.toml` (chrono, no chrono-tz) | ok |
| T24 | durations as Java's text; each port reads the others' | `duration_events` (4 DBs), `java_durations` (5 passed), fixtures `java.durations.txt`, `python.durations.txt` | ok |
| T25 | Python keeps µs (`PT0.000000001S` is zero), at most 999,999,999 days | `ekbatan/tests/fixtures/python.durations.txt:7,15`; `python3`: `timedelta.max` 999999999 days | ok |
| T26 | `TimeDelta` about 292 million years either way, less than Java's | probe types: `TimeDelta::MAX` 106,751,991,167 days = 292.3 million years, MIN the same | ok |
| T27 | `\u0000`: PG jsonb refuses (the action fails); MySQL, MariaDB, SQLite keep it | `wallet-example` `exact_numbers` (4 DBs): 5 passed (parent's run) | ok |
| T28 | Protobuf: an empty list reads as a missing one | read `JsonFormat.java:2146` and proto3's repeated fields (no presence) | ok |
| T29 | a nested struct keeps serde's names; Java and Python skip `unit_price` | probe shapes: payload `{"firstLine":{"unit_price":10.50},"color":"Red"}`; read jackson-databind `DeserializationFeature.java:150` (`FAIL_ON_UNKNOWN_PROPERTIES(false)`), ekbatan-py `_json.py:656` | ok |
| T30 | an enum variant `Red` is refused where the enum has `RED` | probe shapes: `"color":"Red"`; read `MapperFeature.java:413` (`ACCEPT_CASE_INSENSITIVE_ENUMS(false)`), ekbatan-py `_json.py:757`, Java `JsonToAvro.java:148-153` | ok |
| T31 | a name the schema lacks: refused naming the field; 1.3.2's Protobuf transform gives the first value | read main `OutboxToProtobufTransform.java:315-327`; `v1.3.2` `:301` (`ignoringUnknownFields()`; no `PayloadEnumValues` at v1.3.2) | ok |
| T32 | "each fact here comes from a run" | read `docs/OPEN-ITEMS.md` items 5-8 (the 2026-12-26 cross-port runs) | ok |

## docs/reference/events/local-event-handler.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| L1 | fan-out writes one notification per (event, subscribed handler) and marks events delivered; handling calls the handlers, retrying with a growing wait | `local_event_handler` (4 DBs: "3 events -> 4 notifications ... marked delivered", retry after backoff): passed | ok |
| L2 | both are distributed jobs on a `JobRegistry`; a stalled run can be taken over | `local_event_handler` (end to end in a `JobRegistry`), `distributed_jobs` ("taken over mid-run"): passed | ok |
| L3 | handler code is the job worker example's; `aliases()` empty and `timeout()` `None` unless overridden | read `ekbatan-rs-examples/job-worker-pg/src/handler.rs:26-58`, `ekbatan/src/local_event_handler/aio.rs:20-48` | ok |
| L4 | a blocking `EventHandler` is an `AsyncEventHandler`: one registry holds both | `float_events` (an async and a blocking handler in one registry, 4 DBs): passed | ok |
| L5 | the envelope's fields; `event_id` the same on every retry | read `handler.rs:20-34`; `local_event_handler` (the envelope's event id, amount, model id, action name) | ok |
| L6 | `build()` refuses a blank name/alias, a name or alias used twice (the same handler twice too), an alias repeating its name, two event types with one short name, a zero `timeout()` | lib `handler::tests` (blank, alias duplicates, name/alias collisions, same simple name, zero limit): passed; probe `zz_fork_probe_leh.rs` (deleted): the same handler twice -> `Handler name or alias already registered: twice (...)` | ok |
| L7 | several handlers per event type, each its own row and retries | lib `one_event_type_for_two_handlers_is_fine`; `local_event_handler` (two deposit handlers) | ok |
| L8 | subscriptions by the short name in `events.event_type`; a handler runs after the action committed | `local_event_handler`, `float_events` (event_type `Measured`): passed | ok |
| L9 | the wiring code (`LocalEventHandlerConfig::from_value`, `handling_enabled`, `fanout_job`, `handling_job`) | read `ekbatan-rs-examples/axum-wallet-rest-async-pg/src/app.rs`, `ekbatan/src/local_event_handler/config.rs:30,121,133` | ok |
| L10 | the jobs don't read `handling.enabled` | read `config.rs:121-160` (`fanout_job`/`handling_job` never look at it); probe: `LocalEventHandlerConfig::default().handling_enabled` is false | ok |
| L11 | builder defaults: 1s/200/`ekbatan-event-fanout`; 1s/100/`ekbatan-event-handling`, 5 min cap, 7 days, 1 minute, on | read `jobs.rs:86-100,275-292,29`; probe: job names `ekbatan-event-fanout` / `ekbatan-event-handling` | ok |
| L12 | `.handler_timeout(d)` returns a `Result`, zero refused; a zero delay, size, cap or window refused when the registry takes the job (`batch_size must be positive`) | `ekbatan` test `event_jobs` (3 passed: each zero setting, Java's words); `handler_timeout` ("zero limits are refused") | ok |
| L13 | config keys; durations ISO-8601 and positive; sizes above 0; a key that means nothing refused | lib `config::tests` (reads, refuses): passed; probe: `fanout_batch_size: 0`, `PT0S`, `"5"`, an unknown key, `handling.extra` each refused with the key named | ok |
| L14 | schema: `event_notifications`, `scheduled_tasks`, index partial on PG/SQLite, composite on MySQL/MariaDB, in the examples' migrations | read `ekbatan-rs-examples/axum-wallet-rest-{pg,sqlite,mysql,mariadb}/migrations/V0001__eventlog.sql`, `V0002__scheduled_tasks.sql` | ok |
| L15 | without its own `jobs.schema`, a second service on one database never handles its events | `wallet-example` `jobs_schema`: 5 passed (4 DBs + config files) | ok |
| L16 | fan-out on every shard at once; undelivered events with a handler, oldest first; from the replica if any | read `jobs.rs:136`, `event_persister.rs:403-406`; `events_twins` (`r.fanout_from_replica`, Java's lines, PG/MySQL/MariaDB): passed | ok |
| L17 | rows copied: `PENDING`, attempts 0, `next_retry_at = event_date`; one transaction; events marked delivered | read `jobs.rs:165-225`; `local_event_handler` (PENDING, attempts 0); `events_twins` | ok |
| L18 | safe to repeat: an existing `(event_id, handler_name)` skipped, no error | `local_event_handler` ("fanned out again: the 4 notifications are kept") | ok |
| L19 | action rows (event_type null) skipped; events with no handler stay undelivered until one is deployed | read `event_persister.rs:404` (`event_type IN (...)`); `local_event_handler_ported` (`zero_subscribers_for_event_type_leaves_events_available_for_later_fanout`) | ok |
| L20 | handling reads due rows from the primary: PENDING/FAILED, `next_retry_at <= now`, oldest first | read `notification.rs:245-251`, `jobs.rs:379`; `local_event_handler` ("not due yet: nothing runs") | ok |
| L21 | past the window: EXPIRED without calling; Ok -> SUCCEEDED +1; Err -> FAILED +1, now + backoff, or EXPIRED +1 past the window; a timeout as Err | `local_event_handler` (states and attempts asserted), `local_event_handler_ported` (pre-flight and post-failure expiry), `handler_timeout` | ok |
| L22 | outcomes written one UPDATE per group, no transaction around them | read `jobs.rs:411-430` | ok |
| L23 | backoff `30s x 2^(attempts-1)`, at most 5 min; `backoff_delay` | lib `backoff_doubles_from_30s_up_to_the_cap`; probe: 30s, 60s, 120s, 240s, 300s, 300s; read `mod.rs:23` (exported) | ok |
| L24 | a batch's handlers run at once; blocking via `block_in_place`, on a current-thread runtime `spawn_blocking` | `local_event_handler_ported` (`blocking_handlers_of_one_batch_run_side_by_side`: 3 at once; `a_blocking_handler_works_on_a_current_thread_runtime`) | ok |
| L25 | a panic is a failed delivery, retried then expired; the rest of the batch recorded | `local_event_handler_ported` (`an_error_from_one_handler_does_not_discard_the_rest_of_its_batch`); probe: the panicking handler's row FAILED attempts 1, EXPIRED later | ok |
| L26 | log target `ekbatan::local_event_handler` - it is `ekbatan::local_event_handler::jobs` | probe (SQLite, `capture_logs`): `WARN ekbatan::local_event_handler::jobs: Handler 'fails' failed ...`; read `jobs.rs` (no `target:`) | fixed page |
| L27 | the four lines: failed (WARN), panicked (ERROR), timed out (WARN), DISCARDED (ERROR) with the window - shown as `(P7D)`, written `(PT168H)` | probe: `WARN ... failed while processing event <id> (attempts=0): it went wrong`, `ERROR ... panicked ... : a bug in the handler`, `ERROR ... DISCARDED 1 event notification(s) for handler 'fails' - each was already past the retention window when it was claimed (PT168H). ...`; `handler_timeout` (timed-out line, `PT1M`) | fixed page |
| L28 | time limit: 1 minute; a stuck call holds up neither its batch, later events nor `stop()`; own limit wins; zero refused; switched off no limit at all | `handler_timeout`: 6 passed (4 DBs, current-thread runtime, YAML/TOML settings) | ok |
| L29 | `timeout()` asked once, when the registry is built | probe `zz_fork_probe_stuck.rs` (deleted): 2 registries built, 3 calls handled -> asked 2 times | ok |
| L30 | past the limit: FAILED/EXPIRED, WARN line, `ekbatan.events.handler.duration` with `outcome = timed_out`; async dropped, blocking runs on with nothing logged or written | `handler_timeout`: passed | ok |
| L31 | a stuck blocking handler keeps the process from exiting; `Runtime::shutdown_timeout` waits only as long as asked | probe stuck: 3 calls stuck for 3 s, round over in 308 ms; dropping the runtime took 2.70 s; `shutdown_timeout(100ms)` took 110 ms | ok |
| L32 | a taken-over handling run: heartbeat lost for 60 s on the defaults | lib `the_defaults_are_ekbatans` (10 s heartbeat); read `registry.rs` doc (x 6 missed) | ok |
| L33 | a renamed handler's queued rows fail with `No handler registered with name: <old> (event <id>)`, WARN, retried, then expire; an alias still reaches them | probe: `old-name` row FAILED with that text in the WARN line, EXPIRED 8 days on; `old-aliased` row SUCCEEDED through the new handler's alias | ok |
| L34 | the "Tested" section's files and cases | `local_event_handler` 4, `local_event_handler_ported` 5, `events_twins` 3, `handler_timeout` 6: all passed; cases match their `say` lines | ok |

## docs/reference/events/streaming.md

Runs (all in `refb-runs/`): `cargo test -p ekbatan-action-event --all-features -- --nocapture` (lib 4, avro 11, docs_examples 4, exact_numbers 9, json 10, protobuf 3, robustness 8, tree_to_value 5, doctest 1: all passed; `fork_action_event_all.log`); same crate with no features (json 10, doctest 1); `streaming_twins` 6 passed + 3 e2e ignored; `exact_event_json` 4; `mysql_json_column` 2; `eventlog_schema` 11; the end-to-end script re-run against Java main (`fork_e2e.log`).

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| ST1 | the crate reads JSON always, Avro and Protobuf as features | no features: `json` 10 passed, doctest 1; `cargo build -p ekbatan-action-event --features avro`, `--features protobuf`: each builds; all features: every test passed | ok |
| ST2 | the transforms are Java's plugins `ekbatan-debezium-smt-avro` / `-protobuf`, run by Kafka Connect | read Java `debezium-smt/avro/build.gradle.kts:85`, `protobuf/build.gradle.kts:74` (`archiveBaseName`); the e2e run loaded both jars into Debezium's Connect | ok |
| ST3 | they encode this port's rows as Java's, on PostgreSQL, MySQL and MariaDB | `streaming_twins` (`rows_on_*`, `java_s_messages_for_pg/mysql/mariadb`): 6 passed; e2e (ST64) | ok |
| ST4 | no Kafka client, no database driver, no async runtime | `cargo tree -p ekbatan-action-event --all-features -e normal`: 62 crates, none of diesel, mysql, postgres, sqlite, tokio, async, futures, kafka | ok |
| ST5 | connector reads `eventlog.events` or `<name>.events` (`sharding.eventlog_schema`); `schema.include.list` (PG), `database.include.list` (MySQL, MariaDB); topic named after it | e2e: connectors with those settings, topics `pg-json.eventlog.events`, `mysql-json.eventlog.events`; `eventlog_schema`: 11 passed; read `ekbatan/src/config/sharding.rs:122-126` | ok (Debezium's MariaDB connector not run) |
| ST6 | not on crates.io | read `ekbatan-action-event/Cargo.toml` (`publish = false`) | ok |
| ST7 | feature table (`from_row`/`from_message` always; `avro` adds `from_avro` and `avro::apache_avro`; `protobuf` adds `from_protobuf`) | read `src/lib.rs:31-34`, `src/avro.rs:17` (`pub use apache_avro`); builds in ST1 | ok |
| ST8 | `ActionEvent` fields and their types | read `src/lib.rs:47-74` | ok |
| ST9 | payload: an object from the JSON readers, the event's bytes from Avro and Protobuf | read `src/avro.rs:327`, `src/protobuf.rs:270` (`impl ActionEvent<Vec<u8>>`) | ok |
| ST10 | `delivered` is false when written | `docs_examples` (asserts `!delivered` on Debezium's recorded rows); e2e messages: `"delivered":false` (PG), `0` (MySQL) | ok |
| ST11 | an action with no event writes one row with no type or payload; `is_sentinel()` | e2e: 4 JSON messages for 3 events; `json` a_sentinel_row_reads_with_its_four_empty_fields; `docs_examples` "three events, the sentinel skipped" | ok |
| ST12 | the Raw JSON example | `docs_examples` the_json_example_reads_debezium_s_messages (the page's code, on Debezium's recorded messages): passed | ok |
| ST13 | row under `after`; with schemas under `payload.after`; `ExtractNewRecordState` makes the row the whole message | read Debezium's docs (PostgreSQL connector: a value is `{schema, payload}` with `after` in `payload`; event flattening: "replaces the original change event with only its `after` field") | ok (not run) |
| ST14 | Debezium sends JSON columns (`jsonb` on PG, `JSON` on MySQL and MariaDB) as text, times as microseconds | e2e messages: `action_params`/`payload` are strings, `started_date` 1767261600000000 (PG and MySQL); Debezium docs: JSON/JSONB are `STRING` `io.debezium.data.Json`; but MySQL's columns are `LONGTEXT ... CHECK (JSON_VALID(...))` (`wallet-example/migrations/mysql/V0001__eventlog.sql:10,16`), as the page's own "Per database" says | fixed page |
| ST15 | without the options `from_message` reads as `from_row`: objects, ISO-8601 text with a zone | `json` a_plain_row_is_read_by_from_row, the_other_form_is_refused_naming_the_option: passed | ok |
| ST16 | keep the default `time.precision.mode`; `connect` sends milliseconds | Debezium docs: PG default `adaptive`, MySQL `adaptive_time_microseconds`; TIMESTAMP(4-6) / DATETIME(4-6) are `MicroTimestamp` (microseconds); `connect` gives `Timestamp`, "the number of milliseconds since the epoch" | ok |
| ST17 | `delivered` a boolean from PG, a number from MySQL/MariaDB; both read | e2e: `false` / `0`; Debezium docs: `TINYINT` is `INT8`; `json` delivered_is_read_as_mysql_sends_it | ok |
| ST18 | the own-type example | `docs_examples` the_own_type_example_reads_debezium_s_messages: passed | ok |
| ST19 | `serde_json::from_value` refuses `12345678901234567890123456790` for a `Decimal`; `tree_to_value` reads it | `tree_to_value` from_value_refuses_what_tree_to_value_reads: passed | ok |
| ST20 | `action_params` is a JSON object from all three readers | `tree_to_value` a_json_row, an_avro_message, a_protobuf_message: passed | ok |
| ST21 | error text `items[1].amount: holds text, where it takes a Decimal type representing a fixed-point number` | `tree_to_value` a_value_the_type_cannot_take_is_named_never_repeated (the same text): passed | ok |
| ST22 | the envelope is Java's `ActionEvent.avsc`, the crate carries the same file | `cmp` with Java's `action-event/avro/src/main/avro/ActionEvent.avsc`: same; `avro` the_envelope_schema_is_java_s_byte_for_byte | ok |
| ST23 | single-object encoding `C3 01` + 8-byte fingerprint; marker and fingerprint checked before the record | `robustness` --nocapture: AE03-05 ("shorter than the 10-byte header"), AE10/AE12-14 ("does not start with C3 01"), AE11/AE25/AE26 (fingerprint); `avro` bytes_that_are_not_single_object_avro_are_refused | ok |
| ST24 | the payload schema is picked by full name `<namespace>.avro.<EventType>` | read Java `PayloadSchemaBindings.java:95-97`, `OutboxToAvroTransform.java` `configure` (the schema's full name must equal the binding); e2e: `wallet.streaming.avro.*` | ok |
| ST25 | the Avro example | `docs_examples` the_avro_example_reads_java_s_message: passed | ok |
| ST26 | `record_to_json` shapes: `120.50`, `Instant` text, `2026-12-30`, `10:15:30.123456`, base64, enum symbol | `avro` record_to_json_gives_each_avro_type_java_s_json_shape; probe `ekbatan-action-event/tests/zz_fork_probe_avro.rs` (deleted): `{"amount":120.50,"at":"2026-12-30T01:15:50.123456Z","clock":"10:15:30.123456","data":"AQL/","on":"2026-12-30"}` | ok |
| ST27 | the same marks: `json::bytes`, `duration`, `number` on an `f64` that may be NaN | read `ekbatan/src/json/mod.rs:29-36`; `streaming_twins` reads the Avro record's durations with `ekbatan::json::duration`: passed; `java_floats` (NaN text with `json::number`): passed | ok |
| ST28 | `apache_avro::from_value`: unscaled decimal, micros, days; `Decimal`, `DateTime<Utc>`, `NaiveDate`, `Vec<u8>` refuse | probe: `Decimal { value: 12050, len: 2 }`, 1798593350123456, 20817; `Decimal` "invalid type: byte array", `DateTime<Utc>` and `NaiveDate` "Expected a String\|Bytes\|Fixed\|Uuid", `Vec<u8>` "Expected an Array or Union"; `avro` a_payload_turns_into_a_type_of_the_app_s_own | ok |
| ST29 | another schema version is refused, naming the fingerprint as Java's logs do | `robustness` AE11: Rust "fingerprint 1367077760564417932", Java "MissingSchemaException ... 1367077760564417932" (the test checks the number) | ok |
| ST30 | `read_avro_payload_with_writer_schemas` reads as Java's `addSchema`; `from_avro_with_writer_schemas` for the envelope | `robustness` AP09, AP10 (payload), AE27 (envelope): Java and Rust read the same values | ok |
| ST31 | Avro: a `Decimal` with a scale is `bytes`/`decimal`, never rounded; with no limit a `string` with the number's text | read main `JsonToAvro.java:383-409` (`setScale(.., UNNECESSARY)`, precision check), `:114` (`WrittenNumbers.text`), `OutboxToAvroTransform.java:96-100` (numbers read exactly); Java `JsonToAvroTest` in a throwaway clone of main: 74 passed; `exact_numbers` avro_string_fields_keep_each_numbers_text | ok |
| ST32 | `f64`/`f32` are `double`/`float`, NaN and the infinities as text | read main `JsonToAvro.java:520-537`; `exact_numbers` avro_doubles_hold_nan_and_infinity; T10 | ok |
| ST33 | `DateTime<Utc>` timestamp-micros; `NaiveDateTime` a string (no local type filled); `Uuid` string/uuid; `Vec<u8>` bytes from base64; durations strings; `Option<T>` `["null", T]` | read main `JsonToAvro.java:354-381` (decimal, timestamp-millis/micros/nanos, date, uuid only), `:499-512`, `:199-218`; `streaming_twins` java_s_messages (bytes, instant, local date-time, optional, durations): passed | ok |
| ST34 | 1.3.2 refuses a number in a `string` and NaN/Infinity in a `double`; the next release takes them | read `v1.3.2` `JsonToAvro.java:97,116-119,458-462`; main `:114,:520-527` | ok |
| ST35 | a key the schema lacks is dropped, with a warning in Connect's log | read main `JsonToAvro.java:332-347` -> `OutboxToAvroTransform.java:307-313` (`LOG.warn`, once per reason); `JsonToAvroTest$Drift` among the 74 passed | ok |
| ST36 | the `#[serde(with = "ekbatan::json::duration")]` snippet | `streaming_twins` (the same mark on `wait`, read from Java's Avro record): passed | ok |
| ST37 | Protobuf envelope `io.ekbatan...protobuf.ActionEvent`, the same `.proto`, no `protoc` | `cmp` with Java's `ActionEvent.proto`: same; no `build.rs`; `protobuf` the_hand_written_envelope_has_java_s_fields | ok |
| ST38 | payload message by full name `<namespace>.proto.<EventType>` | read Java `OutboxToProtobufTransform.java:167-181`; e2e: `wallet.streaming.proto.*` | ok |
| ST39 | protobuf's JSON parser: `ownerId` fills `owner_id`, unknown keys dropped | read `OutboxToProtobufTransform.java:327` (`JsonFormat.parser().ignoringUnknownFields()`); `streaming_twins` reads `owner_id` as the app's `ownerId` | ok |
| ST40 | a descriptor set built with `--include_imports` | read `OutboxToProtobufTransform.java:201-238` (a missing import is refused: "Regenerate it with --include_imports") | ok |
| ST41 | the Protobuf example | `docs_examples` the_protobuf_example_reads_java_s_message: passed | ok |
| ST42 | Protobuf table (decimal string, Timestamp, strings, bytes, durations; `optional`/wrapper `None` not set; plain number 0) | `streaming_twins` check_protobuf_payload: passed; `exact_numbers` protobuf_keeps_every_number_a_string_field_holds; T19 | ok |
| ST43 | prost gives a duration as text; the `StrDeserializer` snippet | `streaming_twins` (the same code, lines 896-900): passed | ok |
| ST44 | envelope times to the nanosecond; years past 9999 | `robustness` where_java_and_rust_read_a_value_python_could_not (PE15 `+789ns`, PE16/AE21 253402300800000000): passed | ok |
| ST45 | every reader returns `ekbatan_action_event::Error`; names the field, never a value | read signatures `lib.rs:170,186,373`, `avro.rs:336,346,364,377,525`, `protobuf.rs:280`; `robustness` a_refused_binary_message_never_repeats_what_it_holds; `json` a_refused_json_column_is_not_repeated_in_the_error; `avro` record_to_json_names_the_field_it_can_t_turn_and_never_its_value | ok |
| ST46 | refuse what Java refuses: cut short, no marker, unknown fingerprint, schema missing a needed field | `robustness` --nocapture (41 Avro + 21 Protobuf inputs); an_envelope_from_a_schema_lacking_fields_is_refused_even_when_given | ok |
| ST47 | also refuse a non-UUID id and non-object `action_params`; Ekbatan never writes those | `robustness` RUST_REFUSES: AE18-20, PE03, PE12-14; `ekbatan` lib params_must_be_a_json_object (5 event_persister tests passed); read `ekbatan/src/action/event_persister.rs:155-156` | ok |
| ST48 | numbers arrive exactly from all three formats; the awkward event's list | `exact_numbers` (ekbatan-action-event): 9 passed; `fixtures/streaming/exact-numbers/input/*.json` hold the listed values | ok |
| ST49 | JSON keeps each number's text; `1E-7` reads back `1e-7` | `exact_numbers` a_json_row_keeps_every_number (expects `1e-7`); probe `fork-serde-probe`: `1E-7 -> 1e-7` | ok |
| ST50 | Avro: each decimal at its scale (`1E-7` at scale 7 is `0.0000001`); a `string` holds `1E-7`; 1.3.2 reads doubles | `exact_numbers` avro_keeps_every_number, avro_string_fields_keep_each_numbers_text; read `v1.3.2` `OutboxToAvroTransform.java:85,226` (`new ObjectMapper()`) | ok |
| ST51 | Protobuf: a `string` keeps the text, a `double` about 17 digits | `exact_numbers` protobuf_keeps_every_number_a_string_field_holds | ok |
| ST52 | own types: `Decimal` 28 digits, rounded silently; `json::number` refuses; `Number`, `BigInt`, `BigDecimal` whole | wallet-example `exact_numbers` a_decimal_holds_28_digits (50 decimals become `3.1415926535897932384626433833`); T1, T6 | ok |
| ST53 | PG `jsonb` keeps digits, reorders keys | `exact_event_json` on_postgres: passed (4 passed); Debezium's recorded `pg.jsonl`: keys `modelId, ownerId, currency, modelName, initialBalance`, `1.50` kept | ok |
| ST54 | MySQL text columns; a `JSON`-type database keeps doubles (`10.50` -> `10.5`); Debezium prints 10,000,000 or more, or below 0.001, in full | `mysql_json_column`: 2 passed (`120.50` -> `120.5` in `JSON`, kept in text); e2e MySQL payload as written; `javap` of `JsonStringFormatter.value(double)` in mysql-binlog-connector-java 0.41.5 from the `debezium/connect:3.7.0.Final` image: `Double.toString`, then `new BigDecimal(double)` plain when it holds an `E`; recorded `debezium/mysql.jsonl` holds `12345678.9100000001490116119384765625` | ok |
| ST55 | "The Avro transform gives `12345678.91` back at the schema's scale" | read main `OutboxToAvroTransform.java:96-100` (numbers read exactly) and `JsonToAvro.java:401-404` (a value that needs rounding is refused); Java's a_decimal_past_a_doubles_digits_too_precise_for_the_scale_fails passed; `v1.3.2` read doubles (`OutboxToAvroTransform.java:85`), so only 1.3.2 gives `12345678.91` | fixed page |
| ST56 | MariaDB `JSON` is text, kept as written | `mysql_json_column` on_mariadb | ok |
| ST57 | `arbitrary_precision` on in this crate and `ekbatan`, so in your serde_json too | read `ekbatan-action-event/Cargo.toml`, `ekbatan/Cargo.toml:29`; wallet-example's own serde_json (no feature named) keeps 90 digits (T6) | ok |
| ST58 | "Without it a number is an `f64`" | probe `fork-serde-probe` (serde_json 1.0.157, no `arbitrary_precision`): `10` a u64, `-7` an i64, `10.50` an f64 `10.5`, a 23-digit whole an f64 | fixed page |
| ST59 | rust_decimal's `serde-with-arbitrary-precision`; without it `invalid type: map` | probe with `arbitrary_precision` and rust_decimal `serde` only: "invalid type: map, expected a Decimal type representing a fixed-point number"; with the feature: `10.50` and 23 digits exact; the feature exists in rust_decimal 1.43.0 | ok |
| ST60 | `preserve_order` keeps the keys' order, as Java; without it they are sorted | probe: without, `{"amount","currency","modelId"}`; with, the written order | ok |
| ST61 | 62 more inputs; seven typed-field refusals | `robustness` every_input_of_the_comparison_is_a_case (41 + 21 = 62); --nocapture: the only cases Java reads and Rust refuses are the seven | ok (a few of the 62 are whole messages; wording left) |
| ST62 | this port's rows through Java's transforms: bytes, decimal, instant, local date-time, optional field | `streaming_twins`, run again after the rebase on main's fixtures (recorded against Java's current transforms): 6 passed, 3 ignored (the end-to-end ones, run by hand with `scripts/events-twins/streaming/e2e.sh`) | ok |
| ST63 | the awkward event: Java's Avro and Protobuf messages, "its JSON row both ways Debezium sends one" | `exact_numbers` 9 passed; its two JSON rows are one as Debezium sends it (text columns, microseconds) and one plain row (objects, ISO text), which Debezium never sends | fixed page |
| ST64 | end to end on PG and MySQL: Debezium 3.7.0.Final, Java's transforms, Kafka, all three formats | re-ran `scripts/events-twins/streaming/e2e.sh` (JAVA_REPO = Java main 956a53c4, built in a throwaway clone): pg and mysql each 4 JSON, 3 Avro, 3 Protobuf messages, "every message reads as the row and the event the app wrote", EXIT 0 | ok |

## docs/reference/jobs/distributed-jobs.md

Runs (all in `refb-runs/`): `cargo test -p wallet-example --test distributed_jobs -- --nocapture` 5 passed on SQLite, PostgreSQL 17, MariaDB 11.8, MySQL 8.4 and 26.7 (`fork-jobs-nocap.log`); `--test jobs_schema` 5 passed (`fork-jobs-schema.log`); `cargo test -p ekbatan --lib distributed_jobs` 55 passed, 1 ignored (the Java duration twin, needs its script) (`fork_ekbatan_lib_jobs.log`); `cargo test -p db-scheduler --lib -- --skip db_tests` 605 passed (`fork_dbs_lib.log`); `cargo test -p db-scheduler --lib db_tests` 5 passed: on_postgresql, on_mysql_8_4, on_the_current_mysql, on_mariadb, on_sqlite (`fork_dbs_dbtests.log`); `--lib zone` 24 passed (`fork-dbs-zone.log`); the parent's job_panic 2, job_logs 1, job_metrics 1. Probes, each deleted after its run: `zz_fork_probe_jobs.rs` (`fork_probe_jobs.log`), `zz_fork_probe_double.rs` (`fork_probe_double.log`), `zz_fork_probe_jobs2.rs` (`fork_probe_jobs2.log`), all `cargo test -p wallet-example --test <probe> -- --nocapture`, on SQLite unless named.

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| J1 | the scheduler is the `db-scheduler` crate, reachable as `ekbatan::db_scheduler` | the probes import `ekbatan::db_scheduler::Clock` and build | ok |
| J2 | a registry is one scheduler, each job one recurring task | read: registry.rs:13, 270, 556 (`RecurringTask`) | ok |
| J3 | the blocking `WalletReportJob` is the job worker example's | compared with job-worker-pg/src/jobs.rs:30-48 (the page's log line is shortened) | ok |
| J4 | the async twin: `AsyncDistributedJob`, `async fn execute`, `find_all().await` | job-worker-async-pg/src/jobs.rs:43; probes implement `AsyncDistributedJob` the same way | ok |
| J5 | `name()` is asked once, at build | probe jobs `manual_clock`: "after build: name() asked 1"; still 1 after start and two polls | ok |
| J6 | `schedule()` is asked once, at build | same probe: schedule() asked 1 throughout | ok |
| J7 | a schedule that fails to build fails `build()`, naming the job | `build_throws_when_a_job_cannot_give_its_schedule` ("DistributedJob 'daily-report' could not give its schedule(): ...") | ok |
| J8 | `Ok(())` success, `Err` failure | distributed_jobs: "a failing job: rescheduled by its schedule, failures counted, row released" | ok |
| J9 | blocking and async jobs in one registry | job_panic `a_panicking_job_runs_again` registers one of each: passed | ok |
| J10 | a blocking job runs under `block_in_place`, needs a multi-threaded runtime; the blocking API's runtime is one | probe jobs `blocking_job_on_a_current_thread_runtime`: on a current-thread runtime it panics "can call blocking only when running on the multi-threaded runtime" (distributed_jobs/blocking.rs:37), the body never runs, the run counts as failed (consecutive_failures 1); the multi-threaded probes ran blocking jobs fine; read: ekbatan/src/blocking.rs:30-39 | ok |
| J11 | a job changes data through an ordinary action; its event rows look like a request's | distributed_jobs: "a job deposited through the executor ..., and again a day later" | ok |
| J12 | the stipend snippet (keyed lock, then the deposit action) is the worker's | compared with job-worker-pg/src/jobs.rs:87-120 (page condensed) | ok |
| J13 | all schedules from `ekbatan::distributed_jobs` | read: distributed_jobs/mod.rs:36-38 exports CronSchedule, Daily, DisabledSchedule, FixedDelay, Schedules, ...; probes import from there | ok |
| J14 | fixed delay: first when the row is written, then `d` after each run ends; zero refused | probe jobs: row at start 2024-01-01 12:00:00 (now), ran on the first poll, next 12:01:00; db-scheduler `the_first_run_is_now_not_now_plus_the_delay`, `the_next_run_is_the_delay_after_the_last_one_ended`, `a_zero_delay_is_refused_by_every_constructor` | ok |
| J15 | `daily_in_zone`: those times in that zone, at least one | probe jobs: 02:00 UTC gives 2024-01-02 02:00:00, then 2024-01-05 02:00:00; `should_not_allow_empty_times` ("times cannot be empty") | ok |
| J16 | `daily` and `cron` use the machine's zone | db-scheduler `--lib zone` 24 passed; read: schedules.rs:30, 48 | ok |
| J17 | `cron_in_zone` with a seconds field, `"0 0 2 * * *"` is 02:00 daily | probe jobs2 `execution_time_is_the_slot`: row at 2024-01-02 02:00:00, then 2024-01-05 02:00:00; `spring53_is_the_default_and_puts_seconds_first` | ok |
| J18 | cron `-` is disabled | `should_mark_schedule_as_disabled` | ok |
| J19 | `parse_schedule` takes `FIXED_DELAY\|120s`, `DAILY\|12:00,13:45`, `DAILY\|12:00\|Europe/Rome`, `-` | probe jobs2: all four (and `DAILY\|12:00,13:45\|Europe/Rome`) parse | ok |
| J20 | `DisabledSchedule`: no row; an old row is deleted at start | distributed_jobs: "disabled job: no row", "a job switched off: its row was removed at start"; `a_disabled_job_is_not_expected_to_have_a_row` | ok |
| J21 | the `daily_in_zone` code sample | the probes use the same call; it builds and runs | ok |
| J22 | machine zone: `TZ`, then the system setting, then UTC; a bad `TZ` is passed over with a warning | db-scheduler `--lib zone` 24 passed (the_zone_tz_names_comes_first, without_tz_the_system_s_zone_is_taken, utc_when_nothing_names_a_zone, a_tz_that_names_no_zone_is_passed_over_with_a_warning) | ok |
| J23 | default poll 10 s; a 2 s fixed delay runs about every 10 s | probe jobs `default_polling`: runs at 0.01, 10.01, 20.01, 30.01 s | ok |
| J24 | the job worker example polls every second: `"jobs": { "polling_interval": "PT1S" }` | the example's file is TOML: job-worker-pg/ekbatan.toml:14-15 `[ekbatan.jobs]` / `polling_interval = "PT1S"` (job-worker-async-pg the same); jobs_schema `the_setting_from_config_files_and_the_rule_without_a_database` reads that TOML form | fixed page: `polling_interval = "PT1S"` under `[ekbatan.jobs]`, the spelling the page uses for `schema` |
| J25 | every instance polls for due rows | distributed_jobs (two and four instances) | ok |
| J26 | exactly one instance wins a slot, by an update that checks the version | distributed_jobs: "two instances, one due slot: one run"; read: db-scheduler/src/jdbc/mod.rs:735-736 (`... where picked = ? and task_name = ? and task_instance = ? and version = ?`) | ok |
| J27 | a stale heartbeat: another instance revives the row and runs it again, the first maybe still running | distributed_jobs: "dead run ... revived and run once", "taken over mid-run: the result was not recorded" | ok |
| J28 | an `Err` is logged, `consecutive_failures` rises, rescheduled by the schedule, no backoff | distributed_jobs (failing job); job_logs (failure at ERROR) | ok |
| J29 | slots missed while every instance was down run once | probe jobs: after 3 days with no poll, the daily job ran once, the fixed delay once | ok |
| J30 | "One instance never runs the same job twice at the same time" | probe double `one_instance_and_a_failing_heartbeat` (one instance, a trigger refuses the row's heartbeat): "run 2 of 'long' starts at 1.24 s, 2 running"; run 1 ends at 4.01 s; at most 2 at once (the thread limit) | fixed page: "..., unless the run's heartbeat goes stale: then any instance, that one included, runs it again." |
| J31 | tested on PG 17, MySQL 8.4 and 26.7, MariaDB 11.8, SQLite 3.54.1; the listed cases; the scheduler's own tests on the same databases | distributed_jobs 5 passed with each listed line; db_tests 5 passed; SQLite: libsqlite3-sys 0.40.0 bundled, its sqlite3.h says 3.54.1 | ok |
| J32 | a slot can run twice; the taken-over instance doesn't record its result | distributed_jobs "taken over mid-run"; probe jobs2 starve: A's completion "Failed while completing execution ... updated 0" | ok |
| J33 | the worker re-reads balances each run; deposits under the keyed lock and the version check | read: job-worker-pg/src/jobs.rs:87-120 | ok |
| J34 | dead after 60 s (10 s x 6) | `the_defaults_are_ekbatans`; read: scheduler.rs:489-491 | ok |
| J35 | the replaced instance is not told or interrupted | probe double: run 1 went on to its end (4.01 s) after run 2 began (1.24 s) | ok |
| J36 | the scheduler writes the heartbeat, so a slow job keeps its row; a pool with no free connection or a database refusing the write stops it | probe jobs `stop_cancels`: a sleeping job's heartbeat was stamped while it slept; probe double (database refuses the write) and jobs2 starve (pool of 1 held by the job): both ran the job a second time | ok |
| J37 | the `fraction_dead()` loop sample; 0.0 after a good heartbeat, 1.0 when it may be taken over | `fraction_dead_reaches_one_at_the_dead_threshold`; distributed_jobs "0.0 when just picked", "fraction_dead rose to 1.25"; the call chain exists: abstract_task.rs:114, executor.rs:91, heartbeat.rs:78 | ok |
| J38 | returning early is a normal run | returning `Ok` is a success (J8) | ok |
| J39 | `execution().execution_time()` is the slot the run was due at | probe jobs2: run at 2024-01-04 12:00, execution_time() 2024-01-02 02:00:00 | ok |
| J40 | `scheduler_state().is_shutting_down()` turns true at stop | distributed_jobs: "a job running until stopped saw the stop" | ok |
| J41 | `currently_executing().heartbeat_state().fraction_dead()` | as J37 | ok |
| J42 | `scheduler_client()` to list executions | read: abstract_task.rs:106; client.rs (execution listing) | ok |
| J43 | no sleep that wakes at stop | read: ExecutionContext has only scheduler_state, scheduler_client, execution, currently_executing (abstract_task.rs:100-114); nothing in ekbatan/src/distributed_jobs | ok |
| J44 | the local event handler's jobs wait in 100 ms steps | read: local_event_handler/jobs.rs:46 (`SLEEP_SLICE` 100 ms), :50, :61 | ok |
| J45 | "From the sharded example:" then a snippet with `WalletReportJob`, `WalletStipendJob`, `.build().await?` | `grep -rln WalletReportJob ekbatan-rs-examples`: only job-worker-pg and job-worker-async-pg; the snippet is job-worker-async-pg/src/app.rs:79-112 (the sharded example registers only the event jobs and uses `block_on`) | fixed page: "From the async job worker example:" |
| J46 | from blocking code, `block_on(jobs.build())?` etc. | read: axum-wallet-rest-sharded-pg/src/app.rs:124-125, 143 | ok |
| J47 | they run inside a tokio runtime; `start()` spawns the loops there | every probe ran them in a tokio test; read: executor.rs:209 `tokio::spawn` | ok |
| J48 | the event handler's two jobs go on this registry | read: job-worker-async-pg/src/app.rs:96-110 | ok |
| J49 | `build()` opens no connection | every registry unit test builds on `postgres://nowhere-9e3f:5432/db` (`build_succeeds_when_the_schedule_is_present` and others); `without_the_pin_building_the_scheduler_needs_the_database` shows why the pin matters | ok |
| J50 | `build()` refuses with `Error::Config`: no pool, no job, blank name (naming the type), duplicate names, failed schedule, zero poll or heartbeat | `build_throws_when_the_connection_provider_is_missing`, `..._no_jobs_are_registered`, `..._a_jobs_name_is_blank` ("DistributedJob ekbatan::...::Noop returned a blank name()"), `..._job_names_are_duplicate`, `..._a_job_cannot_give_its_schedule`, `an_interval_that_would_spin_is_refused`; `refused()` asserts `Error::Config` | ok |
| J51 | the scheduler builder's refusals are `Error::Scheduler` (missed-heartbeats limit below 4) | `what_db_scheduler_refuses_comes_back_as_a_scheduler_error` | ok |
| J52 | `start()` writes missing rows and checks each enabled job has one | distributed_jobs: "table gone ...", "a pool that may only read ..." | ok |
| J53 | the scheduler only logs a row it could not write | the start() message "db-scheduler logs the cause at ERROR during startup" (asserted in distributed_jobs) | ok |
| J54 | `start()` fails with `Error::Unexpected`, could-not-check or which jobs, naming the table | distributed_jobs asserts `Error::Unexpected` with both texts, table named | ok |
| J55 | the scheduler is left running; call `stop()` | the message says "The scheduler is running but may have no work"; the test calls `stop()` after the failure | ok |
| J56 | `poll_interval` / `polling_interval` 10 s, how late a job starts | `the_defaults_are_ekbatans` (PT10S); probe `default_polling` | ok |
| J57 | `heartbeat_interval` 10 s | `the_defaults_are_ekbatans` | ok |
| J58 | `shutdown_max_wait` 30 minutes, in each of two steps | `the_defaults_are_ekbatans` (PT30M); probe `stop_cancels`: a blocking job, 300 ms: stop() took 605 ms | ok |
| J59 | `schema(name)`; no effect on SQLite | `the_schema_has_no_effect_on_sqlite`; jobs_schema 5 passed | ok |
| J60 | `customize_scheduler`: missed_heartbeats_limit (6, at least 4), clock, listeners, threads, stats registry; applied last | `the_customizer_runs_last_and_its_override_wins`, `the_defaults_are_ekbatans` (6), `what_db_scheduler_refuses...` (4); distributed_jobs "customizer: its 50ms poll beat the registry's 10s"; job_metrics (own stats registry replaces the metrics) | ok |
| J61 | the `ekbatan.jobs` keys are `polling_interval`, `heartbeat_interval`, `shutdown_max_wait`, `schema` | jobs_schema reads a TOML `[ekbatan.jobs]` with `polling_interval`; config.rs:41-62 names the four | ok |
| J62 | dead = heartbeat interval x limit, 60 s on the defaults | as J34 | ok |
| J63 | why the short window (the event jobs are single rows) | reasoning, follows J34 and the event jobs' design | ok |
| J64 | two services on one database: `schema = "orders_jobs"` under `[ekbatan.jobs]`, each its own table | jobs_schema `with_the_setting_no_service_deletes_the_other_services_job` | ok |
| J65 | left out: one service's event jobs never run; each deletes the other's jobs as unknown | jobs_schema `without_the_setting_the_second_services_event_jobs_never_run`, `without_the_setting_one_service_deletes_the_other_services_job` (with `delete_unresolved_after` 1 s; 14 days by default) | ok (the page gives no time; the linked table page does) |
| J66 | the registry polls and stamps heartbeats from its own tasks | read: LOOP_TASKS 3; executor.rs:209 | ok |
| J67 | on a shared pool, a burst can starve the heartbeat, and the job runs twice | probe jobs2 `a_starved_heartbeat_means_a_second_run`: A on a pool of 1, its job holds the connection 3 s; "instance B runs the job at 1.25 s"; A's run ends at 3.00 s and its completion fails | ok |
| J68 | the examples build the registry on `jobs_config` | read: job-worker-pg app.rs:89, job-worker-async-pg app.rs:88, sharded app.rs:103 | ok |
| J69 | size: one connection per job plus three | the warning's advice is threads + LOOP_TASKS (3): probe jobs2 "Give the pool at least 4 connections" for one job; `it_warns_when_the_pool_cannot_outnumber_the_threads` ("at least 6 connections" for 3) | ok |
| J70 | a warning at `build()` when the pool is not larger than the number of jobs | probe jobs2: WARN at build, "The connection pool holds at most 1 connection(s) but the scheduler runs 1 execution(s) at once ..."; `it_catches_the_default_threads_on_a_pool_of_ten`, `it_is_quiet_when_there_is_room` | ok |
| J71 | jobs writing through the executor use the executor's pools | read: job-worker-pg app.rs (executor on the registry's pools, jobs on `jobs_config`) | ok |
| J72 | as many runs at once as jobs | `the_default_is_one_thread_per_registered_job`, `the_defaults_are_ekbatans` (threads: 1 for one job) | ok |
| J73 | "A job is one row, so it never runs twice at once on one instance, and every due job can start at once" | probe double: 2 runs at once on one instance once the heartbeat failed, and the two runs took both threads (run 3 waited for a free one) | fixed page: "so unless its heartbeat goes stale it never runs twice at once on one instance, and every due job can start at once" |
| J74 | each run is a tokio task | read: db-scheduler/src/executor.rs:209 | ok |
| J75 | stop() step 1: polling stops, `is_shutting_down()` true | distributed_jobs "a job running until stopped saw the stop" | ok |
| J76 | step 2: waits up to `shutdown_max_wait` | distributed_jobs "stop(): waited for the running job; row released" | ok |
| J77 | step 3: cancels, waits again; up to twice the wait; the row stays claimed, heartbeat frozen, revived later | probe `stop_cancels`: blocking job 605 ms for 300 ms; async job's row picked=1 with the same last_heartbeat 1 s later; `stopping_cancels_what_takes_too_long`, `what_cannot_be_cancelled_is_named_when_the_stop_gives_up`; revival as J27 | ok |
| J78 | an async job is cancelled at its next `.await` | probe `stop_cancels`: stop() took 301 ms for 300 ms, the body never finished | ok |
| J79 | a blocking job can't be cancelled; it runs on to its end | probe `stop_cancels`: its body finished 1496 ms after stop() began, after stop() returned (605 ms); its row stayed picked | ok |
| J80 | no signal handling in the registry | `grep -rn signal ekbatan/src db-scheduler/src`: none (only a local name in jdbc/sqlite.rs) | ok |
| J81 | the examples stop after Ctrl-C or SIGTERM; jobs finish, then pools close | read: job-worker-pg main.rs (`ctrl_c` or `terminate`) and app.rs:124-127 (`jobs.stop()`, then `registry.close()`); job-worker-async-pg main.rs:29-32 | ok |
| J82 | a panic is logged and a failed run; row released; runs at its next slot | probe jobs2: ERROR "Job 'panics' execution failed: it panicked: a bug in the job"; row picked 0, consecutive_failures 1, next 12:01:00; job_panic `a_panicking_job_runs_again` | ok |
| J83 | `build_manual`: runs nothing until asked, on the test's clock | probe jobs `manual_clock`: nothing ran after start; ran at `run_any_due_executions` | ok |
| J84 | the test sample: `SettableClock::new()` is 2024-01-01 12:00 UTC; start writes rows, runs nothing; `run_any_due_executions` runs what is due before returning; `tick` moves time | probe jobs: "SettableClock::new() reads 2024-01-01 12:00:00 UTC"; "first poll, same time: counted ran 1"; tick 3 days moved the clock to 2024-01-04 12:00:00 | ok |
| J85 | the manual registry: same jobs, pool, heartbeat, checks; no polling, shutdown wait or customizer; no job metrics | probe jobs2: "MANUAL: customizer ran: false; ... metrics seen []" against "NORMAL: customizer ran: true; ... metrics seen [io.ekbatan.distributedjobs:...]"; distributed_jobs: the manual registry's start() fails the same way (the checks); read: registry.rs:421-446 | ok |
| J86 | one row per job | distributed_jobs "four instances registered the same job: one row" | ok |
| J87 | the layout is db-scheduler's, unchanged | the Rust scheduler's own db_tests run on these migrations' tables (5 passed) | ok |
| J88 | PG time columns `timestamp with time zone`; SQLite UTC text | probe jobs2 `postgres_time_columns`: execution_time, last_failure, last_heartbeat, last_success all "timestamp with time zone"; probe jobs: SQLite `typeof` text, "2024-01-01 12:00:00" for 12:00 UTC | ok |
| J89 | with `schema`, `<schema>.scheduled_tasks` | `the_schema_names_the_jobs_table`; jobs_schema | ok |

## docs/reference/runtime/observability.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| O1 | the crate depends on the OpenTelemetry API only; with no SDK every call does nothing | read: `ekbatan/Cargo.toml` (`opentelemetry` only; `opentelemetry_sdk` a dev-dependency), `Cargo.toml:89-90` | ok |
| O2 | the SDK snippet: `SdkTracerProvider::builder().with_simple_exporter(..)`, `SdkMeterProvider::builder().with_reader(PeriodicReader::builder(..).build())`, `global::set_*` | the same calls run in `telemetry` and in probe `zz_refb_otel` | ok |
| O3 | a provider installed after the executor and the jobs were built is still used | `telemetry` (PostgreSQL, MySQL, MariaDB): passed; probe `zz_refb_otel` (SQLite): providers installed after the executor was built recorded perform, repository, event.persist, transaction, persist, execute; `job_metrics` (registry built before the SDK): passed | ok |
| O4 | spans are made with the OpenTelemetry API, not as `tracing` spans | read: `ekbatan/src/telemetry.rs:75-80` (`global::tracer_with_scope`) | ok |
| O5 | the span tree: execute > perform, persist > transaction > repository, event.persist | `telemetry` (parents checked, telemetry.rs:194): passed | ok |
| O6 | cross-shard: one transaction per shard, each with its own repository and event.persist | probe `zz_refb_otel`: each transaction span's children `["ekbatan.repository", "ekbatan.event.persist"]`; `telemetry` ("a transaction span per shard"): passed | ok |
| O7 | a retry: one perform (and persist if reached) per attempt under one execute; a `retry` event with `retry.count` (1 first) and `retry.exception`, `StaleRecord` or the simple name of the type given to `RetryOn::error` | `telemetry` (retry.count 1, a retry event, both attempts under one execute): passed; probe `zz_refb_otel`: `RetryOn::error::<Flaky>` gives `retry.count 1`, `retry.exception "Flaky"` | ok |
| O8 | a failing `perform()` has no persist span | `telemetry` (telemetry.rs:375): passed | ok |
| O9 | an action never registered is refused before any span starts | probe `zz_refb_otel`: `Err(Invalid("No action registered for class Never"))`, spans `[]` | ok |
| O10 | `in_transaction` (both kinds) is one transaction span; `begin()` makes none | `telemetry` (async and blocking `in_transaction`): passed; probe `zz_refb_otel`: `begin()` + `commit()` -> no spans | ok |
| O11 | `add_all_no_result` and `update_all_no_result` called directly are repository spans; the other ready-made methods make none | probe `zz_refb_otel`: `add_all_no_result` -> `ekbatan.repository` `BATCH_INSERT` `Wallet` batch.size 1, `update_all_no_result` -> `BATCH_UPDATE`; `add`, `update`, the reads, `add_all`, `update_all`, `add_no_result`, `update_no_result` -> no spans | ok |
| O12 | action.name on execute and event.persist; principal empty when `None`; outcome `success` / `error`; retry.count 0 if none | `telemetry` (outcome, retry.count 0 and 1): passed; probe `zz_refb_otel`: principal `None` -> `""`, event.persist has `ekbatan.action.name "WalletCreateAction"` and `ekbatan.event.count 1` | ok |
| O13 | `ekbatan.shard.cross_shard` present, and true, only when the changes span shards | probe `zz_refb_otel`: a single-shard persist has no `cross_shard`; `telemetry` (cross-shard, allowed): true | ok |
| O14 | transaction spans carry the shard's group and member | probe `zz_refb_otel`: `ekbatan.shard.group 0`, `ekbatan.shard.member 0` | ok |
| O15 | `ekbatan.batch.size` is "rows in the statement" | probe `zz_refb_otel`: 5,000 wallets in one `add_all_no_result` on SQLite (two statements, 4,095 rows at most each) -> one repository span, `batch.size 5000`. Java sets the call's count too: read `AbstractRepository.java:434,580` (`domainObjects.size()`) | fixed page: the rows the call writes, in one statement or several |
| O16 | `db.operation.name` is the standard name; every other attribute starts `ekbatan.` | read: every attribute key in `ekbatan/src` (grep `"ekbatan.` / `"db.`): only `db.operation.name` (repository/aio.rs:602) is not `ekbatan.` | ok |
| O17 | `ekbatan.action.retry.count` is set once, when the call ends | read: `ekbatan/src/action/aio/executor.rs:91,120` (set on the final success or the final error only) | ok |
| O18 | partial commit: persist gets `partial_commit_failure` true, `committed_shards` as `[0/0]`, `failed_shard`; an ERROR line starting `CRITICAL:` | `telemetry` (partial commit, last in the run): passed; `partial_commit` (4 databases): passed | ok |
| O19 | "they are set only when a shard's write or commit returns an error" | probe `zz_refb_otel`: a panic on the second shard, and a call dropped by a timeout there, each set `partial_commit_failure true`, `committed_shards "[0/0]"`, `failed_shard "1/0"` on persist; `partial_commit` asserts the `CRITICAL:` line for both | fixed page: both happen too when the call panics or is dropped after a shard committed |
| O20 | scopes `io.ekbatan.core`, `io.ekbatan.events.localeventhandler`, `io.ekbatan.distributedjobs`, each with the `ekbatan` crate's version | probes `zz_refb_otel`, `zz_refb_jobs_otel`: all three scopes at version `0.0.0`, ekbatan's (db-scheduler is `0.1.0`); read: `ekbatan/src/telemetry.rs:49-52` | ok |
| O21 | Java reports the same span, attribute and metric names and scopes, but no job metrics | read (Java main): `ActionExecutor.java:81` (tracer `io.ekbatan.core`), `:312`; `AbstractRepository.java:434`; `EventFanoutJob.java:45`, `EventHandlingJob.java:81` (meter `io.ekbatan.events.localeventhandler`); no `StatsRegistry` anywhere in Java's sources | ok |
| O22 | a failing span: status ERROR with the error's text and an `exception` event, on execute and where it failed (perform, or persist and the spans under it) | `telemetry` (failing perform): passed; probe `zz_refb_otel` (a stale write): repository, transaction, persist and execute ERROR "wallets <id> is no longer at version 1", each with an exception event; perform unset | ok |
| O23 | a child of the current context; `.with_context(cx)` and `cx.attach()` put the spans under the app's; with nothing current, a new trace | `telemetry` (execute's parent `SpanId::INVALID`): passed; probe `zz_refb_otel`: under `with_context` -> execute is the app span's child: true; the blocking executor under `cx.attach()`: true | ok |
| O24 | metric names, types, units (`{event}`, `{notification}`, `s`) and attributes | `telemetry` (metrics): passed; probe `zz_refb_otel`: units `{event}`, `{notification}`, `{notification}`, `s`, `s`, scope version `0.0.0` | ok |
| O25 | `fanned_out` and `notifications_created` are added after the round commits | read: `ekbatan/src/local_event_handler/jobs.rs:202-215` (`tx.commit()`, then the counters) | ok |
| O26 | `handler.duration` by the wall clock; `delivery.lag` by the job's clock, on success only | read: `jobs.rs:637` (`std::time::Instant::now()`), `jobs.rs:469-480` (`after` from the job's clock, `succeeded` only); `telemetry` (delivery.lag for successes): passed | ok |
| O27 | `outcome` values: `succeeded`, `failed_retry` (an `Err`, past the time limit, or a missing handler), `expired_preflight` (handler never ran), `expired_postfailure` | probe `zz_refb_otel`: `succeeded`; a handler name nobody registers -> `failed_retry`; failing with a 10 s window -> `expired_postfailure`; a 1 ms window -> `expired_preflight` and no `handler.duration` point; `handler_timeout`: passed | ok |
| O28 | `handler.duration` outcomes `succeeded`, `failed`, `timed_out` | `handler_timeout` (handler_timeout.rs:863, `timed_out`): passed; probe `zz_refb_otel`: a missing handler records `failed` | ok |
| O29 | each `expired_postfailure` batch is logged at ERROR, starting `DISCARDED` | `handler_timeout` (handler_timeout.rs:1070): passed | ok |
| O30 | job metrics: names, types, units, attributes | probe `zz_refb_jobs_otel` (PostgreSQL): `dbscheduler_task_completions` a monotonic u64 sum, no unit, `task` and `result` `ok` / `failed`; `dbscheduler_task_duration` an f64 histogram, unit `s`; `dbscheduler_task_last_run_duration` an f64 gauge and `dbscheduler_task_last_run_timestamp_seconds` an i64 gauge, both unit `""`. Java's db-scheduler gives the gauges no unit either: read `MicrometerStatsRegistry.java:88-96` (db-scheduler 16.12.0) | fixed page: the gauges' unit is none (the values are seconds) |
| O31 | on with nothing to set; made when the first run finishes, from the provider installed by then; an app's own stats registry replaces them | `job_metrics`: passed | ok |
| O32 | a registry built with `build_manual` reports none | probe `zz_refb_jobs_otel`: the manual registry ran its job once (`runs 1`), no metrics exported | ok |
| O33 | each line's target is its module; a filter on `ekbatan` covers all but the scheduler's, `db_scheduler` | read: no `target:` in ekbatan's log calls; `db-scheduler/src/logging.rs:70` (`db_scheduler::scheduler`); the macros generate no log calls | ok |
| O34 | the targets table, including "both executors log here", "blocking transactions log here too", "blocking reads log here too" | probe `zz_refb_otel`: lines under `ekbatan::action::aio::executor` (the blocking executor's too), `ekbatan::persistence::aio::transaction` (a blocking `in_transaction` error too: WARN "Transaction rolled back [shard=(0,0)]: Invalid"), `ekbatan::migration`, `ekbatan::local_event_handler::jobs` (WARN "Handler 'gone' failed while processing event <id> (attempts=0): No handler registered with name: gone"), `ekbatan::keyed_lock::aio` (WARN "Lock 'wallet:obs' force-released: held longer than its max hold"); `shard_layout` (shard_layout.rs:340, `WARN ekbatan::persistence::registry`), `shard_reads`, `warnings`, `job_logs`: passed; read: `repository/aio.rs:589`, `config/data_source.rs:509-513`, `persistence/connect.rs:129,146,2008` (the last under `cfg(target_os = "linux")`) | ok |
| O34b | `ekbatan::local_event_handler::jobs` logs "a failed fan-out or handling round; a handler that failed or is missing (WARN); `DISCARDED` (ERROR)" | probe `zz_refb_eventlogs` (SQLite): with the events table dropped, `ERROR ekbatan::local_event_handler::jobs: Event fan-out failed: database error: no such table: events`; with event_notifications dropped, `ERROR ... Event handling failed: ... no such table: event_notifications`; a handler task cancelled by a runtime shut down mid-call, `ERROR ... Handler 'slow' died while processing event <id> (attempts=0); recording FAILED: task 198 was cancelled`; `events_twins` (its recorded `ERROR Handler 'error-handler' panicked while processing event ...`), `handler_timeout` (the `timed out` WARN): passed. The row left out the level of a failed round and the panicked, timed-out and died lines | fixed page: all of them, with their levels |
| O35 | the lines read like Java's: `Executing X [principal=alice]`, `X completed in 12ms [principal=alice]`, `ShardIdentifier(1, 0)`, `[shard=(1,0)]`, `X failed: StaleRecord: wallets ... is no longer at version 3` | probe `zz_refb_otel`: "Executing WalletCreateAction [principal=alice]", "WalletCreateAction completed in 0ms [principal=alice]", "OpenOnBoth spans 2 shards: [ShardIdentifier(0, 0), ShardIdentifier(1, 0)] [allowCrossShard=true]", "Transaction started [shard=(0,0)]", "StaleAlways failed: StaleRecord: wallets <id> is no longer at version 1"; `logs`: passed | ok |
| O36 | `mysql_async` logs through `tracing` | read: `Cargo.toml:82` builds mysql_async without its `tracing` feature; mysql_async 0.37.1 logs only under `cfg(feature = "tracing")` (`src/tracing_utils.rs`) | fixed page: it logs nothing |
| O37 | `tokio_postgres` logs through the `log` crate | read: `Cargo.lock` (tokio-postgres depends on `log`) | ok |
| O38 | the migrator logs under `ekbatan::migration`, a database's notices and warnings among them (`DB: ...`) | `migration_rules` (capture filtered on `ekbatan::migration`; PostgreSQL "DB: hello from a notice", MySQL and MariaDB "DB: Table 't' already exists (SQL State:  - Error Code: 1050)", none on SQLite): 4 passed | ok |
| O39 | not instrumented: reads and single writes (no spans), keyed locks (no spans or metrics), distributed jobs (no spans) | probe `zz_refb_otel` (reads, single writes, a keyed lock: no spans, no metrics); read: no tracer in `ekbatan/src/distributed_jobs` or `db-scheduler/src` | ok |

## docs/reference/runtime/blocking-and-async.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| B1 | the blocking API runs the async code on a tokio runtime of its own | read: `ekbatan/src/blocking.rs:28-39,48-64` | ok |
| B2 | each twin lives where the table says | compile probe `zz_refb_blocking`: `ekbatan::blocking::{Action, ActionExecutor, ActionExecutorBuilder, Db, Dbs, DistributedJob, EventHandler, KeyedLockProvider, Lease, Repository, Transaction, block_on, runtime}`, every `ekbatan::aio` twin, `ekbatan::{DatabaseRegistry, TransactionManager}` build; `ekbatan::DatabaseRegistryBuilder` -> `error[E0432]: unresolved import`; it is `ekbatan::persistence::DatabaseRegistryBuilder` (`persistence/mod.rs:39`) | fixed page: `DatabaseRegistryBuilder` (`ekbatan::persistence`) |
| B3 | the registries have `primary`, `secondary`, `primaries`, `secondaries`, `close`, the transaction managers `begin` and `in_transaction`, each only its own kind | read: `persistence/blocking/registry.rs:10-42`, `persistence/aio/registry.rs:112-144`, `persistence/blocking/transaction.rs:12-18`, `persistence/aio/transaction.rs:86-98` | ok |
| B4 | `as_async()` and `blocking()` switch over the same pools and open nothing | read: `persistence/registry.rs:264`, `persistence/aio/registry.rs:153` (both wrap the same `Arc<Shards>`); `persistence/transaction.rs:99`, `persistence/aio/transaction.rs:79` | ok |
| B5 | repositories, executors and the event handler's jobs take either registry | read: `ekbatan-macros/src/lib.rs:1193`, `action/aio/executor.rs:423-426`, `action/blocking/executor.rs:72`, `local_event_handler/jobs.rs:89-90,278-279` (all `impl Into<AsyncDatabaseRegistry>`); `blocking` builds them from the blocking registry: passed | ok |
| B6 | the shared types are at the crate root or in their topic module | compile probe `zz_refb_blocking`: `ekbatan::action::{ActionPlan, ActionRegistry, ExecutionConfiguration}`, `ekbatan::repository::RepositoryRegistry`, `ekbatan::{AbstractRepository, ConnectionProvider, Error}` build | ok |
| B7 | one engine: the blocking executor is the async one, waited on | read: `action/blocking/executor.rs:9` (`block_on`); probe `zz_refb_otel`: the blocking executor's spans and log lines are the async one's | ok |
| B8 | every blocking `Action`, `DistributedJob`, `EventHandler` is also the async trait; every `AsyncKeyedLockProvider` a `KeyedLockProvider`; both repository traits for every `AbstractRepository` | read: `action/blocking/action.rs:202`, `distributed_jobs/blocking.rs:27`, `local_event_handler/blocking.rs:40`, `keyed_lock/blocking.rs:26`, `repository/blocking.rs:218`, `repository/aio.rs:512` | ok |
| B9 | both executors run both kinds of action | `action_macro` (`async_and_blocking_actions_run_through_the_executor_with_their_principal`): passed; `blocking` (an async `#[action]` and a blocking one in the blocking executor, 4 databases): passed | ok |
| B10 | `runtime()` is multi-thread, its threads named `ekbatan-blocking`, made on first use, living until the process ends | read: `blocking.rs:28-39` (a `static OnceLock`, `new_multi_thread`, `thread_name("ekbatan-blocking")`); probe `zz_refb_blocking`: a task spawned on `runtime()` runs on thread `Some("ekbatan-blocking")` | ok |
| B11 | every blocking method is built on `block_on` | read: every blocking module (action executor, persistence db / registry / transaction, repository, keyed lock) calls `crate::blocking::block_on` | ok |
| B12 | the migration snippet's calls exist | read: `migration.rs:224` (`builder`), `:319` (`with_sharding_config`), `:331` (`locations`), `:527` (`migrate`) | ok |
| B13 | the calls with no blocking twin | read: every `pub async fn` outside the `aio` modules: the migrator's (`migration.rs`), `JobRegistry` `start` / `stop` and the manual registry's (`distributed_jobs/registry.rs:105,120,171,182`), `build` (`:379`), `build_manual` (`:421`), `ConnectionProvider` (`connection.rs:65,95`), `EventEntityRepository` (`event_persister.rs:353-414`), the notification repository (`notification.rs:225-367`), `drain_one_round` (`jobs.rs:134,367`). The list missed `build_manual` and the manual registry's `start` and `stop` | fixed page: adds them |
| B14 | a pool built outside any runtime goes on the blocking API's runtime; one built inside a runtime lives there | read: `persistence/connect.rs:835-836`, `blocking.rs` (`in_some_runtime`); probe `zz_refb_blocking` (PostgreSQL, `minimum_idle` 2, `idle_timeout` PT1S): built in plain code -> `size 2 idle 2` after 500 ms; after four were used, 35 s later `size 2 idle 2` again (its housekeeping ran) | ok |
| B15 | "a pool whose runtime was dropped still answers, but its housekeeping has stopped" | probe `zz_refb_blocking`: built in a runtime dropped at once -> `size 0 idle 0`, and every `acquire` -> `Err(Pool("timed out waiting for a connection from the pool after 3s (pool_timeout)"))`; built in a runtime that lived 500 ms -> answers (`Ok` after 69 ms), but 35 s later still `size 4 idle 4` (nothing closed). Why, read: bb8 0.9.1 `src/inner.rs:49-68` (the first `minimum_idle` connections are opened by a task on the build runtime), `src/internals.rs:228-239` (a caller asks for a new connection only while waiters outnumber those being opened, and the dropped task's are never finished) | fixed page: such a pool has lost its housekeeping, and one whose runtime was dropped while opening its `minimum_idle` connections doesn't answer at all |
| B16 | from async code on a current-thread runtime the blocking API panics, naming the fix | `cargo test -p ekbatan --lib blocking` (`a_single_threaded_runtime_is_refused_with_a_message_naming_the_fix`, `spawn_blocking_on_a_single_threaded_runtime_works`): passed | ok |
| B17 | "on a multi-thread runtime it blocks that worker thread while it waits, and the tasks queued there wait too" | **new** `blocking_and_async` `on_a_multi_thread_runtime_a_blocking_call_holds_up_only_its_own_task` (one worker thread): during a 300 ms blocking call another task ticked 26 times, a future joined in the same task 0 times, a branch of the same `select!` 0 times; read: `blocking.rs:55` (`block_in_place`) | fixed page: it holds up its own task and what that task joins; the other tasks go on |
| B18 | the `spawn_blocking` snippet | compile probe `zz_refb_blocking`: builds | ok |
| B19 | a blocking `Action`, `DistributedJob` or `EventHandler` body runs through `block_in_place` | read: `action/blocking/action.rs:212`, `distributed_jobs/blocking.rs:37`, `local_event_handler/blocking.rs:63` | ok |
| B20 | a blocking action or job run by the async engine on a current-thread runtime panics | probe `zz_refb_probe` `blocking_action_on_a_current_thread_runtime`: panicked "can call blocking only when running on the multi-threaded runtime"; the job: read `distributed_jobs/blocking.rs:37` (the same `block_in_place`) | ok |
| B21 | a blocking `EventHandler` on a current-thread runtime gets a thread of its own: it works, the blocking API inside it too, its time limit holds, a batch's handlers run side by side | read: `local_event_handler/handler.rs:96-104,144` (`spawn_blocking`); `local_event_handler_ported` (`a_blocking_handler_works_on_a_current_thread_runtime`), `handler_timeout` (`on_a_current_thread_runtime_the_limit_holds_too`): passed; **new** `blocking_and_async` `on_a_current_thread_runtime_blocking_handlers_run_side_by_side_and_can_use_the_blocking_api` (SQLite: three handlers at once, each counting the wallets with the blocking repository): passed | ok |
| B22 | the blocking `ActionExecutor`, from a plain thread, runs everything on the blocking API's runtime | `blocking` (from a plain thread, 4 databases): passed; read: `action/blocking/executor.rs:9` | ok |
| B23 | with both traits imported `wallets.get_by_id(..)` is ambiguous; `Repository::get_by_id(&*self.wallets, ..)` works | compile probe `zz_refb_blocking`: `error[E0034]: multiple applicable items in scope` (candidates in `AsyncRepository` and `Repository`); the named call builds | ok |
| B24 | code that is not async needs no runtime of its own | `blocking` (asserts no runtime is current, then does everything): passed | ok |

## For the user

1. **The Redis lock: 3 attempts, or Redisson's 4.** The Redis provider makes 3 connection
   attempts (`RECONNECTS`, `ekbatan/src/keyed_lock/redis.rs:100-102`), and its comment calls that
   "Redisson's 3". Redisson 4.8.0, the version Java's provider uses, makes 4 (`BaseConfig.java:62`;
   its own Javadoc still says 3). ekbatan-py has the same 3 and the same comment
   (`redis.py:104-105`). While Redis is down, a lock call fails after about 1.16 s. The page now
   gives both numbers (K47).
   - Keep 3: nothing changes, and a lock call gives up a little sooner than Java's. The two
     comments then need correcting.
   - Make it 4 in Rust and in Python: the ports match Java, and a lock call takes a little longer
     to fail while Redis is down. It is one constant and its comment in each port.

## Not checked

- Keyed locks: that Java's and Python's providers need the same Redis ACL rules, and the
  `+select` advice. Checking them needs a Redis ACL setup for both other ports.
- Streaming: Debezium's MariaDB connector (ST5; the end-to-end run covered PostgreSQL and MySQL,
  with Java main's transforms, not 1.3.2's), and the shape of Debezium's messages, taken from
  Debezium's docs (ST13).

## Judgement calls

Settled in this pass, each with its reason:

1. **Sharding, "What sharding does not do".** Its bullet said the ready-made reads go one shard
   at a time; they ask every shard at once. The bullet now says what is still true there: no
   partial results, one shard failing fails the whole read.
2. **Action plan.** That a type with more rows than one statement can carry goes in several
   statements, in the same transaction, was missing. It is added as a bullet linking to the
   executor page; the diagram is left as it is.
3. **Action page.** The page now quotes the executor's own words, "actionParams must serialize
   to a JSON object", so the text a reader sees can be searched for.
4. **Model page, Java.** "As Ekbatan for Java refuses it" is narrowed to Java's
   `ActionPlan.update`: Java's repository `update` and `updateNoResult` send `version + 1` with
   no check (M14).
5. **E13 stays ok.** Java's jOOQ sends a large batch as one statement with the values written
   into the SQL: on PostgreSQL jOOQ does that itself, on MySQL and MariaDB the drivers'
   client-side prepared statements do. The page doesn't say which layer does it.
6. **`DatabaseRegistryBuilder`.** The page put it at the crate root; it is in
   `ekbatan::persistence`. The page was fixed rather than adding a root re-export: the code
   works, apps get the builder from `DatabaseRegistry::builder()`, and adding to the public API
   is not a docs pass's call.
7. **A pool whose runtime was dropped.** The page now says what happens (B15); the code is left
   alone. Putting every pool on Ekbatan's own runtime would start that runtime in every async
   app too, and the page already tells blocking apps where to build their pools.
8. **Long decimals from a MySQL `JSON` column.** Java 1.3.2's Avro transform rounded them to the
   schema's scale; Java main refuses the record. The page says both (ST55). Keeping the refusal
   follows the decision that numbers in events stay exact, so it is not asked again.
9. **"One instance never runs the same job twice at once"** (J30, J73). A probe showed a run
   whose heartbeat was refused start again on the same instance after 1.24 s. That is
   db-scheduler's behaviour (Java's detector doesn't skip its own runs either), so the pages were
   fixed and the code left. J65 ("deletes the other's jobs as unknown") holds only after
   `delete_unresolved_after`, 14 days by default; the linked table page gives that, so it was
   left.
10. **Java 1.3.2 on the types page.** The page names it, though it is uploaded but not
    published; left, as 1.3.1 behaves the same for those claims.
11. **Comments that said what a fixed page said** were fixed with it: `is_held` in
    `ekbatan/src/keyed_lock/aio.rs` and `blocking.rs` (no "after release" case, since `release()`
    takes the lease), and the module comment of `ekbatan-action-event/tests/exact_numbers.rs`
    (its two JSON rows). `streaming_twins`' `as_java_scales_it` helper, which models 1.3.x's
    double path, was left.
12. **Probes kept as tests.** A claim an app's code relies on became a test, named after what it
    checks, on every database the claim covers: what a call returns, refuses or writes, in what
    order, and the keyed-lock rules (`keyed_lock_rules.rs`). Facts about internals were run once
    and quoted: thread names, telemetry units, a pool's bookkeeping, what compiles.
