# The Rust-vs-Python audit: items 2, 3 and 5-13

On 2026-12-31 the user asked whether anything they did in the Python and Java ports was never
compared in Rust. Four read-only helpers compared about 430 items and reported 13 open points.
Item 1 (the `TZ` variable, EKB-0291/0292) and item 4 (schemagen against jOOQ, EKB-0293..0297) are
done and pushed. On 2027-01-01 the user said "do all of them" for the other eleven.

A row is done only when a run shows it. Judgement calls go to DECISIONS-TO-REVIEW.md, section
"The audit's items (2027-01-01, EKB-0298-)". Commits start at EKB-0298, on main, not pushed.

## Items

| item | what the audit found | what is done about it | status |
| --- | --- | --- | --- |
| 2 | The docs are never checked against the code. Python checked about 220 claims by running them and runs three checks in CI (the docs' code exists and parses, each page matches its website copy, links work). Rust's wiring-a-service and going-to-production pages say the services stop on Ctrl-C only; they stop on SIGTERM too. | Rows D1-D4 | open |
| 3 | Java's core tests were never mapped or ported case by case (ActionSpecTest: Java 38, Python 46, Rust 5). | Rows T1-T3 | open |
| 5 | The migration lock gives up after 50 tries on PostgreSQL (Flyway's `lockRetryCount`), while MySQL and MariaDB wait as long as it takes. For Python the user judged the limit an accident that crashes every instance waiting behind a long migration (ekbatan-py DECISIONS, "The migrator stays on yoyo", item 38). | Row M1 | done |
| 6 | Rust has no shutdown hook (db-scheduler port decision 14); Python's is on by default (ekbatan-py EKB-0562). | Row S1 | done |
| 7 | Async reads across shards go to one shard after another, and a failed read doesn't name its shard. Python asks every shard at once, keeps shard order and names the shard (ekbatan-py async Dracula 6, EKB-0392). | Row R1 | done |
| 8 | The migrator creates a missing schema (`create_schemas` on, as Flyway). For Python the user said: "if an schema does not exist, people should manually create it, automatic is not good". | Row M2 | done |
| 9 | The event jobs' builders turn 0 into 1 (`batch_size`) or 1 ms (`poll_delay`, `max_backoff_cap`, `retention_window`). Java refuses 0 when the job is built. | Row J1 | done |
| 10 | No `.github/dependabot.yml`, and GitHub's Dependabot alerts are off for ekbatan-rs (ekbatan-py has both). | Row G1 | done |
| 11 | Seven differences from Java no decision records: log names, no pre-filled pool, an unknown shard, shard order, stricter payload reads, a typed `find_by_id`, `validate()` being optional. | Row X1 | done |
| 12 | Small docs gaps: the MySQL JSON-column warning, a page for running beside a Java or Python service, a cap on requests in flight, the exact-numbers rule in AGENTS.md, and agent-skills/. | Rows K1-K5 | done |
| 13 | Nobody has followed the setup guide in an empty folder, as Python's nightly job does. | Row U1 | open |

## Rows

| row | what | proof that settles it | status |
| --- | --- | --- | --- |
| J1 | The fan-out and handling jobs keep `poll_delay`, `batch_size`, `max_backoff_cap` and `retention_window` as given, and refuse zero when the registry takes the job (its `schedule()`) or a round is drained, with Java's words in Rust's names ("batch_size must be positive") | a test per setting and job, failing before the change | done - EKB-0298: `ekbatan/tests/event_jobs.rs`, 3 tests; the two refusal tests failed on the old jobs.rs |
| M1 | The migration lock waits as long as it takes on every database by default (`lock_retry_count` -1); a number still limits PostgreSQL's tries, as Flyway's setting does. No waiting log: FLYWAY-LEDGER L8 keeps Flyway's silence (DECISIONS, audit item 2) | a test: the default waits past Flyway's limit; the setting still limits; the Flyway twin check passes with the setting named where a scenario needs Flyway's default | done - EKB-0299: unit test of the defaults; `migration_rules` (all 4 databases) shows `lock_retry_count(1)` still gives up; a one-off run of the PostgreSQL case with the default builder was still waiting after 55 s and then migrated; the Flyway twin check (13.10.3, all scenarios, 4 databases): 0 differences outside the allowed list |
| M2 | A missing schema is not created unless `create_schemas(true)` is set: the migrator stops with the database's own error | a test on PostgreSQL; the twin scenarios that create a schema name `createSchemas=true` | done - EKB-0299: `migration_rules::missing_schema_is_not_created` (PostgreSQL): the error, Flyway's warning, no schema made; `create_schemas(true)` makes it; baseline warns only on a missing schema |
| R1 | The async reads across shards (`find_all`, `count`, `count_where`, `find_one_where`, `find_all_where`, `exists_where` and their kin) ask every shard at once, keep shard order, and a failed read names the shard | a test with a slow shard (the rounds overlap) and a failing one (the error names it); blocking API too | done - EKB-0300: `wallet-example/tests/shard_reads.rs` on 4 databases: both shards' reads wait at once behind a table lock (PostgreSQL, MySQL, MariaDB); the old code failed it (`[1, 0] reads waiting`); a dropped table on one shard fails each read with that shard's own error and a WARN naming `[shard=(1,0)]`; the blocking API too |
| S1 | A shutdown hook for Rust, or a recorded reason for none, settled against what Java and Python do | the behaviour shown by a run on SIGTERM | done - no hook, reason in DECISIONS (audit item 5); wiring-a-service, going-to-production and distributed-jobs (and the website) now show the examples' SIGTERM-or-Ctrl-C stop |
| X1 | The seven differences recorded with their reasons; the payload reads settled by a run (`{"note":5}`, a duplicate key, a missing key) | the run's output in the decision | done - DECISIONS (audit item 6); EKB-0302: `java_shapes::a_payload_jackson_would_bend_is_refused`, `pool_health` scenario 0 on 4 databases, the registry's sorted shards; `validate()` left to the user |
| K1 | MySQL's JSON type rewrites an app's own numbers (`120.50` reads `120.5`, digits past about 17 lost): docs and a test | a test on MySQL and MariaDB | done - EKB-0304: `wallet-example/tests/mysql_json_column.rs`: MySQL gave back `{"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}`; MariaDB and a checked LONGTEXT kept the text; the MySQL and MariaDB pages say so |
| K2 | A page for running beside a Java or Python service: one database each, eventlog name, namespace, ids, event payloads, locks, streaming, traces and logs | each fact traced to a twin run or test | done - EKB-0308: docs/reference/beside-java-and-python.md and its website twin, each fact naming its test or twin check; found on the way: ids had no order, now Java's (EKB-0307) |
| K3 | Cap the requests in flight near the pool's size, with tower's limit, so a burst fails fast instead of waiting `pool_timeout` | a run: a burst with and without the cap | done - EKB-0306: `wallet-example/tests/request_cap.rs` on 4 databases: no cap, all 10 waited `pool_timeout`; a global cap of 4, 6 refused at once; a one-off run with `ConcurrencyLimitLayer` refused none; going-to-production's "Cap the requests in flight" |
| K4 | AGENTS.md: the exact-numbers rule (serde_json's `arbitrary_precision`, MySQL's event columns as text with a JSON check) | - | done - EKB-0305: the rule in AGENTS.md, naming the feature, the MySQL columns and the two tests |
| K5 | agent-skills/: maintaining the code, the examples and the checks, as Java and Python have | each command in them run once | done - EKB-0305: `agent-skills/` (maintainer, examples, verification) and `scripts/sync.sh`, mirrored to `.claude/skills` and `.agents/skills`; run once: sync.sh, fmt, sync-examples --check, check-twins.py, npm run check and build, `cargo test -p axum-wallet-rest-async-pg`, `cargo run -p wallet-service-pg`; clippy and the whole suite in Z1 |
| T1 | A map of every Java core test class and case to its Rust test, or the reason it has none | docs/JAVA-TESTS-LEDGER.md | open |
| T2 | ActionSpecTest's 38 cases ported with Java's messages | the tests | open |
| T3 | The other unmapped suites' missing cases ported (ModelTest, EntityTest, ActionPlanTest, ActionExecutorTest, ActionExecutorTracingTest, RetryTest, TransactionManagerTest, DatabaseRegistryFromConfigTest, DataSourceConfigValidationTest, PropertyKeyNormalizerTest, BaseRepositoryTest, BaseShardedRepositoryTest, the SQL lock provider tests), on all four databases where a database is involved | the tests | open |
| D1 | A CI check that the docs' Rust code compiles against the crates | the check, failing on a broken snippet | open |
| D2 | A CI check that each docs/ page and its website copy say the same, and that docs links resolve | the check, failing on a drifted pair and a dead link | open |
| D3 | The claims pass: every checkable claim in docs/learn and docs/reference settled by a run, stale ones fixed (the Ctrl-C-only lines first) | docs/DOCS-CLAIMS-LEDGER.md | open |
| D4 | The website twins carry every fix | the website build and its checks | open |
| G1 | `.github/dependabot.yml` as ekbatan-py's, and Dependabot alerts turned on | the file; `gh api` answers 204 for the alerts | done - EKB-0301; `gh api` answered 204 after the PUT (0 alerts open) |
| U1 | The setup guide followed in an empty folder, on all four databases, with the crates by path (they are not on crates.io yet); what breaks fixed; a script to repeat it | the script's run | open |
| Z1 | Full `cargo test --no-fail-fast`, clippy (`--workspace --all-targets -D warnings`, and `-p ekbatan --no-default-features`), fmt, the twin checks, the website build and checks | the outputs | open |
