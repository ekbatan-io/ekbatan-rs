# Examples by setup (ledger)

The user, 2026-12-05: the examples merged every setup together (a MariaDB example carrying PostgreSQL and
MySQL code, one mode per example, a repository full of demo queries) instead of one example per setup, as
Java's and Python's are. Aspects named: sync / async, the database, and any other that matters.

## What Java and Python do

- Java (`../ekbatan/ekbatan-examples`): DI framework x build tool x database (x JVM / native) for the REST
  service; sharded, saga and job worker once, on PostgreSQL.
- Python (`../ekbatan-py/ekbatan-py-examples`): build tool x **sync / async** x database for the REST service;
  sharded, saga, job worker and a start-here service on one database, each with an async twin: 14 examples,
  each built three ways (42).
- Both: the domain is byte-identical across databases (Python checks `pg` == `mariadb`); only the URL, the
  migrations, the test container (and in Java / Python the lock provider) differ. The REST repository has
  Java's four wallet queries (`find_all_by_owner_id`, `find_all_on_shard`, `exists_on_shard`,
  `find_open_with_balance_below`) and the notification one (`find_all_by_wallet_id`).

## The matrix here

One build tool (cargo) and one web framework (axum), so those axes collapse: Python's 14, built once,
and since 2026-12-13 the REST service on SQLite too: 16.
A plain name is the blocking API (`ekbatan::blocking`), `-async-` the async one (`ekbatan::aio`), as in Python.

| | blocking | async |
|---|---|---|
| REST, PostgreSQL | `axum-wallet-rest-pg` | `axum-wallet-rest-async-pg` |
| REST, MySQL | `axum-wallet-rest-mysql` | `axum-wallet-rest-async-mysql` |
| REST, MariaDB | `axum-wallet-rest-mariadb` | `axum-wallet-rest-async-mariadb` |
| REST, SQLite | `axum-wallet-rest-sqlite` | `axum-wallet-rest-async-sqlite` |
| sharded, PostgreSQL | `axum-wallet-rest-sharded-pg` | `axum-wallet-rest-async-sharded-pg` |
| saga, PostgreSQL | `axum-wallet-saga-pg` | `axum-wallet-saga-async-pg` |
| job worker, PostgreSQL | `job-worker-pg` | `job-worker-async-pg` |
| start here, PostgreSQL | `wallet-service-pg` | `wallet-service-async-pg` |

## Steps

Each step ends with its examples building and their tests passing.

1. [x] Ledger and decisions (this file; DECISIONS "Examples by setup").
2. [x] Renames: today's async REST / sharded / saga get `-async-`; `wallet-service-blocking-pg` becomes
   `wallet-service-pg`. Crate names, workspace members, CI matrix, `sync-examples.py`.
3. [x] The async examples hold only their setup: Java's queries (plus the join the user asked for in the REST
   service), `find_all_by_wallet_id`, no per-database code; tests use the queries as Java's do.
4. [x] Blocking REST (`axum-wallet-rest-pg`, the source of its MySQL and MariaDB copies): the blocking API
   under axum, each request's work in `spawn_blocking`.
5. [x] Blocking sharded and saga.
6. [x] Async job worker and start-here service.
7. [x] `sync-examples.py`: both REST sources; copies formatted with rustfmt. (A twin check of shared files: not built.)
8. [x] README, docs and website pages naming examples, AGENTS.md, CI.
9. [x] Verification: every example's test on its database, clippy, fmt, sync `--check`, site checks; commit.

## Log
- 2026-12-05: renamed the async examples (`-async-`), `wallet-service-blocking-pg` -> `wallet-service-pg`; trimmed
  the repositories to Java's examples' queries (plus the user-requested join in the REST service), added
  `find_all_by_wallet_id`; the tests use them as Java's do. Wrote the blocking REST service (3 databases),
  sharded and saga, and the async job worker and start-here service. Found:
  - testcontainers' container needs a tokio runtime around its drop: the blocking tests drop it inside
    `ekbatan::blocking::runtime().enter()` (as `job-worker-pg` already did).
  - The sync script's text rewrite left blocking copies unformatted; it now runs rustfmt on each `.rs` copy.
  - Docker sometimes reports a started container's port as missing (`PortNotExposed`) when containers start in
    quick succession: seen on the async sharded test twice, passed alone. Environment, not code.
  - Docs that named the old async examples now name the `-async-` twins.

- 2026-12-05, step 9: the whole workspace (framework and all 14 examples) passed: 108 test groups, 179 tests;
  clippy, fmt, sync `--check`, site build and checks clean. EKB-0047.
- 2026-12-13: SQLite became the fourth database. `axum-wallet-rest-sqlite` and
  `axum-wallet-rest-async-sqlite` are written by `sync-examples.py` from the `-pg` sources, as the MySQL and
  MariaDB copies are: no Docker, no login, the database a file (`wallet.db`), and their own migrations
  (money as exact text, and `V0005__keyed_locks.sql`). Both joined the CI matrix.
