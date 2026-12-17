# Durations in ISO-8601 (ledger)

The user's decision of 2026-12-15, for every port: "i like the things other than the `driver
settings` to be iso in all of the projects ... all of the projects and all of the docs and all of
the examples and all of the websites". Every duration setting Ekbatan owns is written as ISO-8601
(`PT30S`, `PT10M`, `P7D`) in config files, docs, examples and the website. A bare number is
refused, never read in some unit. Driver settings (anything inside `dataSourceProperties`) keep
the driver's own unit. Code APIs keep their `std::time::Duration`.

One row per setting, piece of code, test, example, page or record touched or checked. Status:

- **done**: changed, and a test or check that ran proves it (the Proof column names it);
- **open**: not done yet;
- **unchanged**: checked and left as it is; the row says why.

Judgement calls are in `DECISIONS-TO-REVIEW.md`, "Durations in ISO-8601 (EKB-0153-)". Count the
rows by status:

```sh
awk -F'|' '/^\| [A-Z][0-9]+ \|/ {gsub(/^ +| +$/, "", $(NF-1)); print $(NF-1)}' docs/ISO-DURATIONS-LEDGER.md | sort | uniq -c
```

## Settings

Every duration-valued key Ekbatan reads from a config file. Found by reading the four sections
the reader knows (`namespace`, `sharding`, `jobs`, `local-event-handler`) and searching every
crate's sources for duration-like names; the migrator and db-scheduler read no settings from
files.

| ID | Setting | Before | After | Proof | Status |
| --- | --- | --- | --- | --- | --- |
| S1 | datasource `idleTimeout` | whole milliseconds | ISO-8601; a bare number refused, saying it used to mean milliseconds (600000 is PT10M); more than zero | `tests/config.rs` `a_datasources_timeouts_*`, `zero_pool_timeouts_*`; `config_file.rs` on SQLite and PostgreSQL | done |
| S2 | datasource `connectionTimeout` | whole milliseconds | ISO-8601, as S1 (30000 is PT30S); more than zero | as S1 | done |
| S3 | datasource `leakDetectionThreshold` | whole milliseconds, 0 or at least 2000 | ISO-8601, as S1; `PT0S` (off) or at least `PT2S`, the range unchanged | as S1; `a_zero_pool_timeout_is_refused_by_name_and_leak_detection_keeps_its_range` | done |
| S4 | `jobs.pollingInterval` | ISO-8601, read through floating point | ISO-8601 as Java's `Duration.parse` reads it, exactly; positive, unchanged | `distributed_jobs::config` tests (Java's JobsConfig tests, kept) and T1 | done |
| S5 | `jobs.heartbeatInterval` | as S4 | as S4 | as S4 | done |
| S6 | `jobs.shutdownMaxWait` | as S4; zero allowed | as S4; zero allowed, unchanged | as S4 | done |
| S7 | `local-event-handler.fanoutPollDelay` | ISO-8601 (the jobs' reader), positive | the one exact reader, positive | `local_event_handler::config` tests, kept, and T1 | done |
| S8 | `local-event-handler.handlingPollDelay` | as S7 | as S7 | as S7 | done |
| S9 | `local-event-handler.handlingMaxBackoffCap` | as S7 | as S7 | as S7 | done |
| S10 | `local-event-handler.handlingRetentionWindow` | as S7 | as S7 | as S7 | done |
| S11 | datasource `maxLifetime` (new on 2026-12-18) | - | ISO-8601; a bare number refused, the message saying only that (the key never took one); more than zero | `tests/config.rs` `a_datasources_max_lifetime_is_read_in_every_spelling_and_format`, `a_max_lifetime_refuses_numbers_other_text_and_zero`; `config_file.rs` on the four databases | done |

## Code

| ID | What | Proof | Status |
| --- | --- | --- | --- |
| K1 | One reader for all ten settings: Java's `Duration.parse` ported exactly, in whole nanoseconds (no floating point), after stripping surrounding spaces; `parse_iso_duration` keeps its name and place | T1 | done |
| K2 | The datasource reader (`config/sharding.rs`) reads S1-S3 through K1: a bare number or quoted digits refused with the old unit; other text refused with an example; a negative refused; the value never shown | T2, T5 | done |
| K3 | A zero `idleTimeout` or `connectionTimeout` is refused by `DataSourceConfig::validate`: bb8 panics on either | T7 | done |
| K4 | The `leakDetectionThreshold` message says "at least 2 seconds (PT2S)", not "2000 ms"; the rule unchanged | `a_zero_pool_timeout_is_refused_by_name_and_leak_detection_keeps_its_range` | done |

## Tests

| ID | What | Proof | Status |
| --- | --- | --- | --- |
| T1 | K1 against Java's own parse tests (TCKDuration's cases, with `+`, `-`, comma and lower-case variants, failures, too big and too small), and a twin run of the same inputs through Java 25's `Duration.parse` | `factory_parse*` (8 tests); `scripts/duration-twins/run.sh`: the same on 400,587 inputs (111,752 read to the same seconds and nanoseconds, 288,835 refused by both), Java 25.0.1 (Temurin), 2026-12-15; it found Java's `P9Dt` quirk, now kept | done |
| T2 | The datasource reader: ISO forms accepted in camelCase and kebab-case and through a placeholder; bare numbers and quoted digits refused with the message checked; other text, negatives and values Java's `Duration` cannot hold refused; no value shown | `a_datasources_timeouts_are_iso_8601_durations_in_every_format`, `a_datasources_timeouts_refuse_numbers_saying_they_were_milliseconds` (YAML, TOML, JSON; `600000` with the hint, `5s`, `10m`, `abc` and `1e3` text without it) | done |
| T3 | `ekbatan/tests/config.rs`, typed values from variables: the pool timeouts now ISO | `toml_placeholders_fill_numbers_and_flags_as_their_type` | done |
| T4 | `ekbatan/tests/fixtures/java_sharded.toml` and `.yml` (Java's sharded example): `leakDetectionThreshold: PT0S` | `javas_sharded_*` tests | done |
| T5 | `wallet-example/tests/config_file.rs`: YAML, TOML and JSON files with ISO pool timeouts load, and the pools built from them run migrations and queries; the old millisecond files are refused in each format | `on_sqlite`, `on_postgres` (run here; MySQL and MariaDB on CI), `millisecond_pool_timeouts_are_refused_in_each_format` | done |
| T6 | The new checks of T1, T2 and T5 fail on the old code | run on the old code: the 8 parser tests, the 3 new config tests, the zero test, `on_sqlite` and the millisecond test all failed | done |
| T7 | A zero `idleTimeout` / `connectionTimeout` (K3): refused with a message, where the old code panicked | with the check taken out, bb8 panicked on both ("idle_timeout must be greater than zero!", "connection_timeout must be non-zero"); with it, the message | done |

## Examples

Sixteen examples have a config file; fourteen write a pool timeout. Each of those writes
`connectionTimeout = "PT5S"` and `leakDetectionThreshold = "PT0S"`, with its comments saying so.
Proof for E1-E8: `sync-examples.py --check`; every example file loaded with the new reader (a
throwaway test: 16 files, 16 `connectionTimeout`s read as 5 s, 14 `leakDetectionThreshold`s as
off); `axum-wallet-rest-sqlite`'s end-to-end test, which builds the app from its file. The other
examples' tests run on CI.

| ID | Example | Files | Proof | Status |
| --- | --- | --- | --- | --- |
| E1 | `axum-wallet-rest-pg`, the source of the `-mysql`, `-mariadb` and `-sqlite` copies (`sync-examples.py`, whose SQLite lock comment now wraps at 100 columns) | 4 | as above | done |
| E2 | `axum-wallet-rest-async-pg`, the source of its three copies | 4 | as above | done |
| E3 | `axum-wallet-saga-pg` | 1 | as above | done |
| E4 | `axum-wallet-saga-async-pg` | 1 | as above | done |
| E5 | `job-worker-pg` | 1 | as above | done |
| E6 | `job-worker-async-pg` | 1 | as above | done |
| E7 | `axum-wallet-rest-async-sharded-pg`, two shards | 1 | as above | done |
| E8 | `axum-wallet-rest-sharded-pg`, the YAML one, two shards | 1 | as above | done |
| E9 | the examples' tests (`pollingInterval: "PT0.2S"`), and `wallet-service-pg` and `wallet-service-async-pg`, whose `ekbatan.toml` has no duration setting | - | already ISO, or no duration setting; loaded by the throwaway test | unchanged |

## Docs and website

Each page with its website twin (`website/scripts/check-twins.py`).

| ID | Page | What | Proof | Status |
| --- | --- | --- | --- | --- |
| D1 | `reference/config-files` | the datasource table's three rows; "Durations": every Ekbatan duration is ISO-8601, a bare number refused, driver settings keep the driver's unit; a note for old files (the pool timeouts were milliseconds: 600000 is PT10M) | `check-twins.py` (40 pairs); the website's build (51 pages) and check (0 broken links) | done |
| D2 | `learn/going-to-production` | `connectionTimeout` "(in milliseconds; ...)" and `leakDetectionThreshold` "(milliseconds, at least 2000)" | as D1 | done |
| D3 | `learn/wiring-a-service` | the example's `ekbatan.toml` shown on the page | as D1; the page's file is the example's, compared line by line | done |
| D4 | `reference/events/local-event-handler`, `reference/jobs/distributed-jobs` | already ISO-8601 | read: both write ISO-8601 and link to the config files page for the rule | unchanged |
| D5 | `reference/connecting`, `reference/keyed-locks`, `reference/runtime/observability` | name the code fields (`connection_timeout`, `Duration`) and the log line, not a file's value | code names and a log line, no file value | unchanged |

## Records

| ID | Record | Proof | Status |
| --- | --- | --- | --- |
| R1 | `DECISIONS-TO-REVIEW.md`: "Durations in ISO-8601 (EKB-0153-)", the decision quoted and each judgement call | written, items 1-13 | done |
| R2 | Earlier records that show millisecond values (`DECISIONS-TO-REVIEW.md`'s examples items 4 and 5, `DB-CONFIG-LEDGER.md` C12, C13 and C17, `DIESEL-REWRITE.md`) | history: left as written; R1 says they are superseded | unchanged |

## Not Ekbatan's: left in their own units

| ID | Setting | Unit | Status |
| --- | --- | --- | --- |
| N1 | PostgreSQL `connect_timeout` in `dataSourceProperties` | whole seconds, as libpq reads it | unchanged |
| N2 | MySQL and MariaDB `connect_timeout` in `dataSourceProperties` | whole seconds, read as libpq reads PostgreSQL's | unchanged |
| N3 | SQLite `busy_timeout` in `dataSourceProperties` | whole milliseconds, SQLite's PRAGMA | unchanged |
| N4 | server settings passed through (`options = "-c statement_timeout=..."`, `init_command`'s `wait_timeout`) | the server's | unchanged |
| N5 | db-scheduler's stored `fixedDelay` schedule | Java's serialized data, not a setting | unchanged |
| N6 | code APIs: `DataSourceConfig`'s, `JobsConfig`'s and `LocalEventHandlerConfig`'s `Duration` fields, `RetryConfig`, the keyed locks' waits | `std::time::Duration` | unchanged |
