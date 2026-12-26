# axum-wallet-rest-mariadb

A wallet service over HTTP on MariaDB, built with Ekbatan's blocking API (`ekbatan::blocking`)
under [axum](https://github.com/tokio-rs/axum). It is the Rust counterpart of Java's
`spring-boot-wallet-rest-gradle-pg`: the same endpoints, the same domain, the same tables.

## Blocking or async

This is the blocking twin of [`axum-wallet-rest-async-mariadb`](../axum-wallet-rest-async-mariadb): the same service, endpoints and test. Here
the actions, repositories and event handler are plain `fn`s on `ekbatan::blocking`, the app is
built from a plain `fn main`, and axum, which is async, runs each request's work in
`spawn_blocking` so the waiting happens off its threads. The async twin uses `ekbatan::aio`, with
`.await` from the handler down.

## What it shows

| Piece | Where |
|---|---|
| `Model` (versioned, emits events) | `Wallet` in `src/model.rs` |
| `Entity` (no events) | `Notification` in `src/model.rs` |
| Actions | `src/action/`: `WalletCreateAction`, `WalletDepositMoneyAction`, `WalletCloseAction`, `CreateNotificationAction` |
| Repositories | `WalletRepository`, `NotificationRepository` in `src/repository/`, one file each |
| Event handler | `WalletMoneyDepositedEventHandler` in `src/handler.rs` |
| HTTP endpoints | `src/web.rs` |
| Wiring from config | `src/app.rs`, reading `ekbatan.toml` |
| Migrations | `migrations/`, run by the app at startup |
| The event tables' database | `wallet_eventlog`, named after the service in `ekbatan.toml` (`eventlog_schema` under `[ekbatan.sharding]`) and in `migrations/V0000` and `V0001`: on MariaDB a schema is a database of the server, shared by every service on it |
| Local database | `compose.yaml` |
| Generated schema | `build.rs` (needs Docker) |
| A forced type with a converter | `build.rs` makes every `CHAR(3)` column the app's `Currency` (`src/currency.rs`: two `From` impls, no Diesel code) instead of plain text |
| A driver setting | `data_source_properties` in `ekbatan.toml` (`init_command`); the test reads it back from a live connection |
| Test against a real database | `tests/api.rs` |

### What happens on a deposit

1. `POST /wallets/{id}/deposits` takes the keyed lock `wallet:{id}`, then runs
   `WalletDepositMoneyAction`. The wallet row and its `WalletMoneyDepositedEvent` commit in one
   transaction. Two deposits to the same wallet wait for each other instead of one failing on
   the optimistic lock.
2. The framework's fan-out and handling jobs pick up the event, in this process.
3. The handler reads the `recipient` from the deposit's own params and runs
   `CreateNotificationAction`, which writes a `Notification` row in a second transaction.

If the handler fails, it is retried with backoff (30s, doubling, up to 5 minutes) for up to
7 days.

## Run it

You need Docker: the build generates the schema from a throwaway database, and `compose.yaml`
starts the database the app talks to.

```bash
cd ekbatan-rs-examples/axum-wallet-rest-mariadb
docker compose up -d
cargo run -p axum-wallet-rest-mariadb
```

The app runs its migrations at startup; the API is at `http://localhost:8080/wallets`. The
database address comes from `ekbatan.toml`, where `DATABASE_URL`, `DATABASE_USER` and
`DATABASE_PASSWORD` override the defaults; `PORT` changes the port.

```bash
# Open
curl -X POST http://localhost:8080/wallets \
    -H 'Content-Type: application/json' \
    -d '{"ownerId":"00000000-0000-0000-0000-000000000001","currency":"USD","initialBalance":"0.00"}'

# Deposit
curl -X POST http://localhost:8080/wallets/<id>/deposits \
    -H 'Content-Type: application/json' \
    -d '{"amount":"25.50","recipient":"alice@example.com"}'

# Read
curl http://localhost:8080/wallets/<id>

# Close
curl -X POST http://localhost:8080/wallets/<id>/close
```

Errors come back as `{"error": "..."}`: 422 for a rejected request (for example a negative
deposit), 404 for an unknown wallet, 409 when a wallet changed underneath a request. Ctrl-C
stops the server: requests in flight finish, the jobs stop, the pools close.

## Test

```bash
cargo test -p axum-wallet-rest-mariadb
```

The test starts MariaDB in Docker, builds the app from the shipped `ekbatan.toml`, read as `main`
reads it (with the container's address in its placeholders), calls every endpoint, sends two
deposits at once, and waits for the notifications the handler writes.

## Configuration

`ekbatan.toml` holds the `ekbatan` section, with the keys of Java's `application.yml` but `url` for
the URL, as in Python. One database has three pools: `primary_config` for requests (a request waits
at most 5 seconds for a connection), `jobs_config` for the background jobs, and `lock_config` for
keyed locks. Kept apart, held locks and polling jobs never take a connection a request needs.
`local_event_handler.handling.enabled` turns the event handler on. The file's comments say what
each setting is for and how each pool is sized. In TOML every placeholder is quoted, a number's too:
`maximum_pool_size = "${POOL_SIZE:-20}"` is read as the number 20 once filled in.
