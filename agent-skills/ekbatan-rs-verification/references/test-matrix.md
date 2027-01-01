# Test matrix

## The suite (`cargo test`)

| where | what | databases |
| --- | --- | --- |
| `ekbatan/src/**` (`--lib`) | unit tests: config reading, JSON, migration states, registries, durations | none |
| `ekbatan/tests/` | JSON, numbers, durations and floats as Java writes them (`java_*`), config files, the event jobs' settings; `sqlite` | none but SQLite files |
| `wallet-example/tests/` | the framework on real databases: repositories, actions, events, locks, jobs, migrations, connections, TLS, telemetry, logs | PostgreSQL, MySQL, MariaDB, SQLite |
| `db-scheduler/` | the scheduler's port and its ported tests (`db-scheduler/docs/TEST-LEDGER.md`) | PostgreSQL, MySQL 8.4 and 26.7, MariaDB, SQLite |
| `ekbatan-action-event/tests/` | the streaming readers, on bytes Java's transforms wrote | none |
| `ekbatan-schemagen/`, `schemagen-completeness/`, `schemagen-roundtrip/` | generated code, compiled and run | the four |
| `ekbatan-test-support/` | `VirtualClock`'s unit tests; `ActionSpec` and `ActionAssert` are tested in `wallet-example/tests/action_spec.rs` | none |

A `wallet-example` test file has one test per database (`on_postgres`, `on_mysql`, `on_mariadb`,
`on_sqlite`); filter by name to run one.

## Twin checks (beside the suite, by hand or in their own workflow)

| script | compares this port with | needs |
| --- | --- | --- |
| `scripts/flyway-twins/run.sh` | real Flyway 13.10.3, every migrator scenario on the four databases | a JDK, Docker |
| `scripts/events-twins/run.sh` | Java Ekbatan's outbox, fan-out and handling | a JDK, Docker |
| `scripts/jobs-schema-twins/run.sh` | ekbatan-py (and Java with `--with-java`) on the jobs table's schema | uv, ekbatan-py beside this repository |
| `scripts/schemagen-twins/run.sh` | ekbatan-py's schemagen, column by column | Docker, uv, ekbatan-py |
| `scripts/durations-twins/run.sh` | Java and ekbatan-py on durations' text | a JDK, uv |
| `scripts/duration-twins/run.sh` | Java's `Duration.parse` on 400,000 inputs | a JDK |
| `scripts/floats-twins/run.sh` | Java and ekbatan-py on doubles, NaN and the infinities | a JDK, uv |
| `scripts/numbers-twins/run.sh` | Jackson reading numbers into Java's number types | a JDK |
| `scripts/old-release-check.sh` | the release before Flyway's history table, during a rolling deploy | Docker |

Java's outputs that the suite compares against without a JDK are recorded under
`ekbatan/tests/fixtures/` and `ekbatan-action-event/tests/fixtures/`.

## Which to run

| the change touches | run |
| --- | --- |
| one module's logic | its test file, fmt, clippy |
| SQL, the database layer, connections | the test files involved on all four databases, then `cargo test` |
| the migrator | `migration_rules`, `flyway_ported`, `migrations`, `old_history`, then `scripts/flyway-twins/run.sh` |
| event JSON or the outbox | `java_json`, `exact_numbers`, `local_event_handler*`, then `scripts/events-twins/run.sh` |
| an example | the example, its twin, `sync-examples.py --check` |
| docs | `check-twins.py`, `check-docs-links.py`, `cargo test -p docs-check`, `npm run check`, `npm run build` |
