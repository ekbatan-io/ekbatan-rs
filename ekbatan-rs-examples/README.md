# Examples

Standalone apps, each its own crate: it imports only `ekbatan` and what its `Cargo.toml` names,
and nothing imports it. Each has a README, its migrations, its config (`ekbatan.toml`, or
`ekbatan.yaml` in `axum-wallet-rest-sharded-pg`), a generated schema (in `build.rs`, from a
throwaway database with its migrations applied, so Docker is needed to build; on SQLite the
throwaway database is a file, and no Docker is needed), and a test against a real database.

Each app reads its config file with `EkbatanConfig::load`, and its test reads the same file,
with the containers' addresses in its placeholders (on SQLite, a file in a temporary folder),
then checks on a live connection that the file's driver setting took effect. The settings match
the Java and Python twins', and the file's comments say what each is for.

They are members of the repository's workspace, so they share its lock file. They are not
default members: `cargo test` at the root is the framework's. Build or test one with `-p`:

```bash
cargo run  -p wallet-service-pg
cargo test -p axum-wallet-rest-async-mariadb
```

The framework's own tests have their own domain, in `wallet-example/`, which exists to exercise
every shape worth exercising. The examples only show what an app of their kind needs.

## Sixteen examples: every one in a blocking and an async twin

A reader picks a mode before anything else, so every example comes twice, with the same domain
and the same test:

| in the name | API | looks like |
|---|---|---|
| plain (`axum-wallet-rest-pg`) | blocking, `ekbatan::blocking` | plain `fn`s; under axum, each request's work runs in `spawn_blocking` |
| `-async-` (`axum-wallet-rest-async-pg`) | async, `ekbatan::aio` | `async fn`s, awaited, on the app's tokio runtime |

Both run the same engine underneath, so actions, events, transactions and retries behave the
same. Each example's README has a "Blocking or async" section saying what differs.

## The REST service, one per database

| | blocking | async |
|---|---|---|
| PostgreSQL | [`axum-wallet-rest-pg`](axum-wallet-rest-pg/) | [`axum-wallet-rest-async-pg`](axum-wallet-rest-async-pg/) |
| MySQL | [`axum-wallet-rest-mysql`](axum-wallet-rest-mysql/) | [`axum-wallet-rest-async-mysql`](axum-wallet-rest-async-mysql/) |
| MariaDB | [`axum-wallet-rest-mariadb`](axum-wallet-rest-mariadb/) | [`axum-wallet-rest-async-mariadb`](axum-wallet-rest-async-mariadb/) |
| SQLite | [`axum-wallet-rest-sqlite`](axum-wallet-rest-sqlite/) | [`axum-wallet-rest-async-sqlite`](axum-wallet-rest-async-sqlite/) |

Java's `*-wallet-rest-*` grid, on [axum](https://github.com/tokio-rs/axum): four endpoints,
migrations run at startup, three pools per database (requests, jobs, locks), the deposit under
a keyed lock, and an event handler recording a notification after each deposit. The
repositories have Java's queries (`find_all_by_owner_id`, `find_all_on_shard`,
`exists_on_shard`, `find_open_with_balance_below`, `find_all_by_wallet_id`), plus one join.
Each also shows a forced type with a converter (schemagen makes every `CHAR(3)` column the
app's `Currency`) and a driver setting from `ekbatan.toml` that its test reads back from a live
connection.

The domain is byte-identical across the databases. Five things differ, each because the
databases do:

- the **URL** scheme (`postgres://`, `mysql://`, `mariadb://`, `sqlite://wallet.db`);
- the **migrations**: native `UUID` and `JSONB` against `CHAR(36)` and `JSON`; on SQLite,
  `CHAR(36)`, `TEXT`, money as `DECIMAL_TEXT(19, 4) COLLATE decimal` (exact text), and one more
  file, `V0005__keyed_locks.sql`, the table SQLite's keyed locks are rows of;
- the **event tables' schema**. On MySQL and MariaDB a schema is a database of the server, shared
  by every service on it, so those copies name it after the service: `wallet_eventlog`, in
  `ekbatan.toml` (`eventlog_schema` under `[ekbatan.sharding]`) and in their migrations. On
  PostgreSQL `eventlog` is a schema inside the app's own database, so it keeps that name; SQLite
  has no schemas;
- the **database the schema is generated from**;
- the **test database**. The MySQL and MariaDB ones log in with a password over TLS, and their
  `init.sql` lets the app's user create the `wallet_eventlog` database the first migration makes.
  The SQLite one is a file in a temporary folder, with no login and no container.

**Each PostgreSQL project is the source of its copies.** Change `axum-wallet-rest-pg` or
`axum-wallet-rest-async-pg`, then run `python3 ekbatan-rs-examples/sync-examples.py`: it writes
the MySQL, MariaDB and SQLite copies. `--check` fails if a copy is out of date.

## Outside the database matrix

These exist once, on PostgreSQL, as their Java counterparts do: a copy per database would show
nothing the REST service doesn't. Each has its twin.

| blocking | async | shows |
|---|---|---|
| [`axum-wallet-rest-sharded-pg`](axum-wallet-rest-sharded-pg/) | [`axum-wallet-rest-async-sharded-pg`](axum-wallet-rest-async-sharded-pg/) | the REST service over **two** databases: the shard packed into each wallet's id, `MX` wallets on the Mexico shard, every later call routed by the id alone |
| [`axum-wallet-saga-pg`](axum-wallet-saga-pg/) | [`axum-wallet-saga-async-pg`](axum-wallet-saga-async-pg/) | a transfer as three single-wallet steps chained by events, with forward-only compensation; `POST /wallets/transfers` answers **202**, because only step one has committed |
| [`job-worker-pg`](job-worker-pg/) | [`job-worker-async-pg`](job-worker-async-pg/) | a worker with **no HTTP**: a scheduled query and a job that runs an action, each once per slot across every instance, and a clean shutdown |

## Start here

| blocking | async | shows |
|---|---|---|
| [`wallet-service-pg`](wallet-service-pg/) | [`wallet-service-async-pg`](wallet-service-async-pg/) | one wallet's life in a single function: open, deposit, read, its events, close, a refused change. Needs only Docker: it starts a throwaway database itself |

## Why sixteen

Java's grid is three DI frameworks x two build tools x three databases, each JVM and native;
Python's is one web framework x three build tools x sync / async x three databases. Here there is
one build tool (cargo) and one web framework (axum), so those axes collapse. The **database** axis
stays, for the four reasons above, and so does **blocking / async**: Python's fourteen, built once,
and the REST service on SQLite too, which Java's grid doesn't have (Java's Ekbatan has no SQLite).
PostgreSQL, MySQL, MariaDB and SQLite are the four supported, and each has its REST service here,
so there is no other database to add.
