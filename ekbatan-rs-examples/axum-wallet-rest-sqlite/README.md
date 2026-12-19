# axum-wallet-rest-sqlite

A wallet service over HTTP on SQLite, built with Ekbatan's blocking API (`ekbatan::blocking`)
under [axum](https://github.com/tokio-rs/axum). It has the same
endpoints, domain and tables as Java's `spring-boot-wallet-rest-gradle-pg` (Java's Ekbatan has no
SQLite).

## Blocking or async

This is the blocking twin of [`axum-wallet-rest-async-sqlite`](../axum-wallet-rest-async-sqlite): the same service, endpoints and test. Here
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
| Migrations | `migrations/`, run by the app at startup; `V0005__keyed_locks.sql` makes the table SQLite's keyed locks are rows of |
| Local database | a file, `wallet.db`, made in the working directory on first start |
| Generated schema | `build.rs` (a throwaway SQLite file; no Docker) |
| A forced type with a converter | `build.rs` makes every `CHAR(3)` column the app's `Currency` (`src/currency.rs`: two `From` impls, no Diesel code) instead of plain text |
| A driver setting | `data_source_properties` in `ekbatan.toml` (`synchronous`); the test reads it back from a live connection |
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

No Docker: the build generates the schema from a throwaway SQLite file, and the app makes its
own, `wallet.db`, in the working directory.

```bash
cd ekbatan-rs-examples/axum-wallet-rest-sqlite
cargo run -p axum-wallet-rest-sqlite
```

The app runs its migrations at startup; the API is at `http://localhost:8080/wallets`. The
database file comes from `ekbatan.toml`, where `DATABASE_URL` overrides the default
(`sqlite://wallet.db`); `PORT` changes the port.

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
cargo test -p axum-wallet-rest-sqlite
```

The test makes a SQLite file in a temporary folder, builds the app from the shipped `ekbatan.toml`,
read as `main` reads it (with that file in its placeholder), calls every endpoint, sends two
deposits at once, and waits for the notifications the handler writes.

## Configuration

`ekbatan.toml` holds the `ekbatan` section, with the keys of Java's `application.yml` but `url` for
the URL, as in Python. One database has three pools: `primary_config` for requests (a request waits
at most 5 seconds for a connection), `jobs_config` for the background jobs, and `lock_config` for
keyed locks. Kept apart, held locks and polling jobs never take a connection a request needs.
`local_event_handler.handling.enabled` turns the event handler on. The file's comments say what
each setting is for and how each pool is sized. In TOML every placeholder is quoted, a number's too:
`maximum_pool_size = "${POOL_SIZE:-20}"` is read as the number 20 once filled in.

On SQLite the three pools open the same file. SQLite lets one connection write at a time: a write
waits for the one before it (up to `busy_timeout`, 5 seconds unless set) instead of failing.
