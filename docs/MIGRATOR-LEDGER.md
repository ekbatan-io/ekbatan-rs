# Migrator: as Java's and Python's where it matters (ledger)

**Superseded on 2026-12-13 by `docs/FLYWAY-LEDGER.md` (A2):** the migrator no longer runs on
sqlx; it runs Flyway 13.10.3's rules on the app's own drivers, with Flyway's history table. This
ledger is kept as the record of the work before.

Asked by the user on 2026-12-07, item by item. The migrator stays on sqlx's (the user's
decision): sqlx still runs each file, writes its history row (`_sqlx_migrations`) and takes the
lock; our code reads the history and decides what runs, as Flyway and ekbatan-py's migrator do.

The behaviour to match is Flyway's as measured for ekbatan-py (its `docs/MIGRATOR-LEDGER.md`,
proven by running Java and Python side by side).

## Agreed

| ID | What | Rust before | Agreed | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| C1 | a new file numbered below one already applied | ran it, no warning | refused | done | `plan` unit test; `migration_rules` refusals, 3 DBs |
| C2 | an older release on a database a newer release migrated | refused to start | warn and start; a file gone from below the newest applied one stays refused | done | `migration_rules` older_release, 3 DBs |
| C2a | ... and the newer release left a failed row | refused to start | warn and start | done | `migration_rules` older_release (row written by hand), 3 DBs |
| C3 | files in subfolders, `.SQL` in capitals | skipped without a word | dropped (settled 2026-12-08: the user wasn't sure it is useful, and asked for such calls to be made without them) | not done | |
| C4 | only line endings or a byte-order mark changed | counted as an edit | not an edit | done | `files` unit tests (also a history sqlx wrote from a CRLF checkout); `migration_rules` basics |
| C5 | recovering from a failed migration | delete sqlx's row by hand | `repair()` removes failed rows | done | `migration_rules` failure_and_repair: kept as failed on MySQL/MariaDB, refused, repaired |
| C5a | an applied file edited on purpose | update sqlx's checksum by hand | `repair()` records the file's checksum and description now | done | `migration_rules` repair_records_what_was_meant |
| C5b | an applied file deleted on purpose | refused for good | `repair()` marks it deleted, so migrate carries on | done | same; the numbered row moves to `_ekbatan_migrations` (sqlx's table keeps one row per version) |
| C6 | what migrate logs and returns | a line per target, a count | each migration by name, a summary, a warning when no files are found; the result lists them | done | `migration_rules` basics checks the log lines and the result |
| C7 | repeatable migrations (`R__x.sql`) | refused | run when the file changed, after the numbered ones, in description order; a table of our own; `repair` covers them | done | `plan` unit tests; `migration_rules` repeatables, failure_and_repair, 3 DBs |
| C7a | a repeatable a newer release added, seen by an older release | - | warn and start (Java and Python refuse) | done | `migration_rules` a_newer_releases_repeatables |
| K1-K8 | kept as Rust does it (history table, `-- no-transaction`, whole-number versions, no callbacks, no baseline/info, lock without a time limit, no placeholders/Rust migrations/undo/customize, misnamed files refused) | | unchanged | | |

## Checks (no change expected)

| ID | Check | Status | Evidence |
| --- | --- | --- | --- |
| T1 | the migration connection gets the app's login, TLS and driver settings | **found two differences, fixed; found a bug in the app's connections, fixed; one difference kept**: on PostgreSQL, sqlx's `allow` never used TLS and its `require` never checked the chain with `sslrootcert` - now as the app's. The app's connections dropped an `sslmode` written into the URL and went without TLS (`?sslmode=require` on a server without TLS connected unencrypted) - now it counts. Kept: on MySQL 8.4 with TLS off, the migrations' first login is refused until the server has the password cached (sqlx without `mysql-rsa`; Java's default) | `tls.rs`: each `sslmode`, `application_name`, MySQL `timezone`, wrong password unprinted, for the app's connections and the migrations'; each new check fails on the old code |
| T2 | migrations built into the binary pick up an edited file, and a new file, after a rebuild | **edited: yes; new: only with a build-script line** (a macro can't watch a folder). Documented on `embed_migrations!`; `wallet-example/build.rs` now watches its MySQL and MariaDB folders, which its tests build in | a throwaway crate (edit picked up, new file missed, then picked up with `rerun-if-changed`); `wallet-example`: a probe file in `migrations/mysql` missed with the old build script, in the test binary with the new one |
| T3 | several processes migrating at once, on every shard, run each file once | **found a bug, fixed**: on MariaDB sqlx's lock was never taken (`GET_LOCK(name, -1)`: MariaDB refuses -1, returns NULL); now our own `GET_LOCK` rounds of 10 s, on sqlx's lock name | `migration_rules` several_at_once (8 processes, both shards; failed on MariaDB before the fix); an older release's sqlx lock waited for on PG and MySQL |
| T4 | MySQL procedures and triggers, PostgreSQL `$$` bodies run as one statement | done, no change needed | `migration_rules` bodies, numbered and repeatable |
| T5 | the framework's own migrations match Java's on all three databases | done, no change needed: the same SQL; only comments differ (Java's own examples have two comment versions) | 144 files (every Java example, the wallet example, every Rust example) compared with comments left out: 0 differ; the docs' table pages match the files |

## Design

- **Plan, then run.** Under the lock, read `_sqlx_migrations` and our table, compare them with the
  files, and refuse before anything runs. Only then apply: each numbered file through sqlx's
  `Migrate::apply`, then the repeatables. The comparison is a function of its own (`plan`), unit
  tested for every rule without a database.
- **Our table, `_ekbatan_migrations`,** created only when something has to be written to it: a
  repeatable's run, or `repair` marking a file deleted. schemagen skips it.
- Judgement calls: `docs/DECISIONS-TO-REVIEW.md`, "Migrations as Java's and Python's".

## Log

- 2026-12-08: C1, C2, C2a, C4, C5, C5a, C5b, C6, C7, C7a built (`migration/files.rs`,
  `migration/plan.rs`, `migration.rs`); 27 unit tests; `wallet-example/tests/migration_rules.rs`
  (9 scenarios) and `migrations.rs` green on PostgreSQL 17, MySQL 8.4, MariaDB 11.8. T3 found
  MariaDB's lock never taken (measured on a throwaway MariaDB 11.8: `GET_LOCK('k', -1)` is NULL
  with warning 1411; MySQL 8.4 waits); fixed. schemagen skips `_ekbatan_migrations` (test fails
  without it).
- 2026-12-08: T1, T2, T5 checked. T1 fixed PostgreSQL `allow` / `require` + `sslrootcert` for
  migrations and the app's connections dropping a URL's `sslmode` (measured: `ssl = false` with
  `?sslmode=require` on a server without TLS); docs `reference/connecting`, `learn/going-to-production`,
  DECISIONS Diesel item 9. T2: `embed_migrations!` doc and the wallet example's build script.
