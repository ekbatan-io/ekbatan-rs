# Complete project setup

Every file of a small service that runs, from an empty folder: the dependencies, the migrations, the generated schema, the config file, a model, two actions and main. On PostgreSQL; what changes on MySQL, MariaDB and SQLite is at the end.

[Your first action](/learn/your-first-action/) explains the pieces one at a time. This page puts
them together in one project you can copy file by file and run. It is checked: a script
(`scripts/check-setup-guide.py`) follows it in an empty folder, with each API on each of the four
databases.

You need Rust (the framework is built and tested with 1.99.1) and Docker. Building starts a
throwaway database in Docker to generate the schema, and the service below talks to a
PostgreSQL in Docker.

What you end with:

```
wallet-service/
  Cargo.toml
  build.rs                          # generates the schema from the migrations
  ekbatan.toml                      # the database, the namespace
  migrations/
    V0001__eventlog.sql             # the framework's events table
    V0002__wallets.sql              # your table
  src/
    main.rs                         # migrate, build the executor, run two actions
    schema.rs                       # the generated tables
    model.rs                        # Wallet and its two events
    repository.rs                   # a wallet to a row and back
    action/
      mod.rs
      wallet_create_action.rs
      wallet_deposit_money_action.rs
```

## 1. The project

```sh
cargo new wallet-service
cd wallet-service
mkdir -p migrations src/action
```

## 2. The dependencies

The crates are not on crates.io yet, so they come from the repository. `Cargo.lock` keeps the
commit you built with; `cargo update` takes the newest.

**Blocking**

```toml
# Cargo.toml
[package]
name = "wallet-service"
version = "0.1.0"
edition = "2024"

[dependencies]
ekbatan = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
# Named by the generated schema, and by your own code.
chrono = "0.4"
diesel = "2.4"
diesel-async = "0.10"
rust_decimal = "1.43"
uuid = { version = "1", features = ["v4"] }

[build-dependencies]
ekbatan = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
ekbatan-schemagen = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
```

**Async**

```toml
# Cargo.toml
[package]
name = "wallet-service"
version = "0.1.0"
edition = "2024"

[dependencies]
ekbatan = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
# Named by the generated schema, and by your own code.
chrono = "0.4"
diesel = "2.4"
diesel-async = "0.10"
rust_decimal = "1.43"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
uuid = { version = "1", features = ["v4"] }

[build-dependencies]
ekbatan = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
ekbatan-schemagen = { git = "https://github.com/ekbatan-io/ekbatan-rs" }
```

The generated schema names `chrono`, `diesel`, `diesel-async`, `rust_decimal` and `uuid` by
their full paths, so your crate needs them even where your own code does not. ekbatan pins
Diesel's exact version and turns on the features it needs; these lines take what it picked.

## 3. The migrations

Two SQL files, each run once, in the order of its number, when the service starts. The first is
the framework's: the [`events`](/reference/tables/events/) table, where every event is written in
the same transaction as the row that changed.

```sql
-- migrations/V0001__eventlog.sql
CREATE SCHEMA IF NOT EXISTS eventlog;

CREATE TABLE eventlog.events (
    id              UUID         PRIMARY KEY,
    namespace       VARCHAR(255) NOT NULL,
    action_id       UUID         NOT NULL,
    action_name     VARCHAR(255) NOT NULL,
    action_params   JSONB        NOT NULL,
    started_date    TIMESTAMP    NOT NULL,
    completion_date TIMESTAMP    NOT NULL,
    model_id        VARCHAR(255),
    model_type      VARCHAR(255),
    event_type      VARCHAR(255),
    payload         JSONB,
    event_date      TIMESTAMP    NOT NULL,
    delivered       BOOLEAN      NOT NULL
);

CREATE INDEX idx_events_action_id ON eventlog.events(action_id);

CREATE INDEX events_undelivered
    ON eventlog.events (event_type, event_date)
    WHERE delivered = FALSE;
```

The second is yours:

```sql
-- migrations/V0002__wallets.sql
CREATE TABLE wallets (
    id           UUID           PRIMARY KEY,
    version      BIGINT         NOT NULL,
    state        VARCHAR(24)    NOT NULL,
    owner_id     UUID           NOT NULL,
    currency     CHAR(3)        NOT NULL,
    balance      DECIMAL(19, 4) NOT NULL,
    created_date TIMESTAMP      NOT NULL,
    updated_date TIMESTAMP      NOT NULL
);
```

Handling events in the same service, or running jobs, needs more of the framework's tables: see
[Consuming events](/learn/consuming-events/) and [Migrations](/reference/migrations/).

## 4. The generated schema

```rust
// build.rs
fn main() {
    ekbatan_schemagen::Schemagen::new(ekbatan::Dialect::Postgres)
        .migrations("migrations")
        .write_for_build()
        .expect("schema generated from the migrations");
}
```

```rust
// src/schema.rs
ekbatan::include_schema!();
```

`cargo build` starts a throwaway PostgreSQL in Docker, runs the migrations into it, and writes
`wallets` (Diesel's table and its columns) and `WalletsRecord` (one row) from what it finds. It
runs again when a migration changes; the generated file is not committed. See
[Schema generation](/reference/schemagen/).

## 5. The config file

```toml
# ekbatan.toml
[ekbatan]
namespace = "example.wallet"

[ekbatan.sharding.default_shard]
group = 0
member = 0

[[ekbatan.sharding.groups]]
group = 0
name = "global"

[[ekbatan.sharding.groups.members]]
member = 0
name = "global"

[ekbatan.sharding.groups.members.configs.primary_config]
url = "postgres://localhost:5432/wallet"
username = "wallet"
# Read from the environment when the file is loaded, so no password sits in the file.
password = "${DATABASE_PASSWORD}"
maximum_pool_size = 5
```

One database, with one pool. Groups and members are how shards are named; with one database
there is one of each, and [Adding a shard](/learn/sharding/) adds the next. The namespace is
written on every event row. Every setting is in [Config files](/reference/config-files/).

## 6. The model

```rust
// src/model.rs
use ekbatan::{Error, Instant, Model, ShardIdentifier, ShardedId, model, model_event};
use rust_decimal::Decimal;
use uuid::Uuid;

#[model_event(Wallet)]
pub struct WalletCreatedEvent {
    pub owner_id: Uuid,
    pub currency: String,
    pub initial_balance: Decimal,
}

#[model_event(Wallet)]
pub struct WalletMoneyDepositedEvent {
    pub amount: Decimal,
    pub new_balance: Decimal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalletState {
    Opened,
    Closed,
}

impl WalletState {
    /// The text in the `state` column.
    pub fn as_str(self) -> &'static str {
        match self {
            WalletState::Opened => "OPENED",
            WalletState::Closed => "CLOSED",
        }
    }

    pub fn parse(text: &str) -> Option<WalletState> {
        match text {
            "OPENED" => Some(WalletState::Opened),
            "CLOSED" => Some(WalletState::Closed),
            _ => None,
        }
    }
}

#[model(id = ShardedId<Wallet>, state = WalletState)]
pub struct Wallet {
    pub owner_id: Uuid,
    pub currency: String,
    pub balance: Decimal,
}

impl Wallet {
    pub fn open(
        owner_id: Uuid,
        currency: &str,
        initial_balance: Decimal,
        created_date: Instant,
    ) -> Result<Wallet, Error> {
        WalletBuilder::new()
            .id(ShardedId::generate(ShardIdentifier::DEFAULT))
            .state(WalletState::Opened)
            .owner_id(owner_id)
            .currency(currency.to_owned())
            .balance(initial_balance)
            .created_date(created_date)
            .with_initial_version()
            .with_event(WalletCreatedEvent {
                owner_id,
                currency: currency.to_owned(),
                initial_balance,
            })
            .build()
    }

    pub fn deposit(&self, amount: Decimal) -> Result<Wallet, Error> {
        if amount <= Decimal::ZERO {
            return Err(Error::Invalid("Deposit amount must be positive".to_owned()));
        }
        let new_balance = self.balance + amount;
        self.copy()
            .with_event(WalletMoneyDepositedEvent {
                amount,
                new_balance,
            })
            .balance(new_balance)
            .build()
    }
}
```

`#[model]` writes the id, version, state and dates, the getters and `WalletBuilder`. A change
makes a new wallet with the event attached. See [Models and entities](/learn/models-and-entities/).

## 7. The repository

```rust
// src/repository.rs
use ekbatan::{AbstractRepository, DbUuid, Error, Model, Persistable, ShardedId, repository};

use crate::model::{Wallet, WalletBuilder, WalletState};
use crate::schema::WalletsRecord;

#[repository(sharding = EmbeddedBits)]
pub struct WalletRepository;

impl AbstractRepository for WalletRepository {
    type Persistable = Wallet;
    type Record = WalletsRecord;

    fn from_record(record: WalletsRecord) -> Result<Wallet, Error> {
        let state = WalletState::parse(&record.state)
            .ok_or_else(|| Error::Mapping(format!("unknown wallet state {:?}", record.state)))?;
        WalletBuilder::new()
            .id(ShardedId::from_uuid(record.id.0))
            .version(record.version)
            .state(state)
            .owner_id(record.owner_id.0)
            .currency(record.currency)
            .balance(record.balance)
            .created_date(record.created_date)
            .updated_date(record.updated_date)
            .build()
    }

    fn to_record(wallet: &Wallet) -> WalletsRecord {
        WalletsRecord {
            id: DbUuid(wallet.id().uuid()),
            version: wallet.version(),
            state: wallet.state().as_str().to_owned(),
            owner_id: DbUuid(*wallet.owner_id()),
            currency: wallet.currency().clone(),
            balance: *wallet.balance(),
            created_date: wallet.created_date(),
            updated_date: wallet.updated_date(),
        }
    }
}
```

The same repository serves both APIs: `get_by_id`, `add`, `update` and the rest come with it.
See [Repository](/reference/repository/).

## 8. The actions

```rust
// src/action/mod.rs
pub mod wallet_create_action;
pub mod wallet_deposit_money_action;

pub use wallet_create_action::WalletCreateAction;
pub use wallet_deposit_money_action::WalletDepositMoneyAction;
```

**Blocking**

```rust
// src/action/wallet_create_action.rs
use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::{Clock, Error, action, action_params};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::model::Wallet;

#[action_params]
pub struct Params {
    pub owner_id: Uuid,
    pub currency: String,
    pub initial_balance: Decimal,
}

pub struct WalletCreateAction {
    pub clock: Arc<dyn Clock>,
}

#[action]
impl WalletCreateAction {
    fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = Wallet::open(
            params.owner_id,
            &params.currency,
            params.initial_balance,
            self.clock.instant(),
        )?;
        plan.add(wallet)
    }
}
```

**Async**

```rust
// src/action/wallet_create_action.rs
use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::{Clock, Error, action, action_params};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::model::Wallet;

#[action_params]
pub struct Params {
    pub owner_id: Uuid,
    pub currency: String,
    pub initial_balance: Decimal,
}

pub struct WalletCreateAction {
    pub clock: Arc<dyn Clock>,
}

#[action]
impl WalletCreateAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = Wallet::open(
            params.owner_id,
            &params.currency,
            params.initial_balance,
            self.clock.instant(),
        )?;
        plan.add(wallet)
    }
}
```

**Blocking**

```rust
// src/action/wallet_deposit_money_action.rs
use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::blocking::Repository;
use ekbatan::{Error, ShardedId, action, action_params};
use rust_decimal::Decimal;

use crate::model::Wallet;
use crate::repository::WalletRepository;

#[action_params]
pub struct Params {
    pub wallet_id: ShardedId<Wallet>,
    pub amount: Decimal,
}

pub struct WalletDepositMoneyAction {
    pub wallet_repository: Arc<WalletRepository>,
}

#[action]
impl WalletDepositMoneyAction {
    fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id)?;
        let updated = wallet.deposit(params.amount)?;
        plan.update(updated)
    }
}
```

**Async**

```rust
// src/action/wallet_deposit_money_action.rs
use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::aio::AsyncRepository;
use ekbatan::{Error, ShardedId, action, action_params};
use rust_decimal::Decimal;

use crate::model::Wallet;
use crate::repository::WalletRepository;

#[action_params]
pub struct Params {
    pub wallet_id: ShardedId<Wallet>,
    pub amount: Decimal,
}

pub struct WalletDepositMoneyAction {
    pub wallet_repository: Arc<WalletRepository>,
}

#[action]
impl WalletDepositMoneyAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let updated = wallet.deposit(params.amount)?;
        plan.update(updated)
    }
}
```

`perform` reads, changes and stages; the executor writes the change and its event in one
transaction after `perform` returns. See [Actions](/learn/actions/).

## 9. Main

**Blocking**

```rust
// src/main.rs
mod action;
mod model;
mod repository;
mod schema;

use std::sync::Arc;

use ekbatan::action::ActionRegistry;
use ekbatan::blocking::{ActionExecutor, block_on};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{DatabaseRegistry, EkbatanConfig, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::action::{WalletCreateAction, WalletDepositMoneyAction};
use crate::action::{wallet_create_action, wallet_deposit_money_action};
use crate::repository::WalletRepository;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = EkbatanConfig::load("ekbatan.toml")?;
    let sharding = config.sharding.as_ref().ok_or("ekbatan.sharding is missing")?;

    // The tables first. Migrations are async only; block_on runs one to its end.
    let applied = block_on(
        Migrator::builder()
            .with_sharding_config(sharding)
            .locations(["migrations"])
            .migrate(),
    )?;
    let executed: usize = applied.iter().map(|r| r.migrations_executed).sum();
    println!("migrated: {executed} migration file(s) applied");

    // Built once at startup: the databases, the repository, the actions, the executor.
    let registry = DatabaseRegistry::from_sharding_config(sharding)?;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = ActionExecutor::builder()
        .namespace(config.namespace.clone().unwrap_or_default())
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(WalletDepositMoneyAction {
                    wallet_repository: wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()?;

    let wallet = executor.execute::<WalletCreateAction>(
        Some("alice"),
        wallet_create_action::Params {
            owner_id: Uuid::new_v4(),
            currency: "EUR".to_owned(),
            initial_balance: Decimal::new(1000, 2),
        },
    )?;
    println!(
        "opened wallet {} with {} {} (version {})",
        wallet.id(),
        wallet.balance(),
        wallet.currency(),
        wallet.version()
    );

    let deposited = executor.execute::<WalletDepositMoneyAction>(
        Some("alice"),
        wallet_deposit_money_action::Params {
            wallet_id: *wallet.id(),
            amount: Decimal::new(2550, 2),
        },
    )?;
    println!(
        "deposited 25.50: balance {} (version {})",
        deposited.balance(),
        deposited.version()
    );

    registry.close();
    Ok(())
}
```

**Async**

```rust
// src/main.rs
mod action;
mod model;
mod repository;
mod schema;

use std::sync::Arc;

use ekbatan::action::ActionRegistry;
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{EkbatanConfig, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::action::{WalletCreateAction, WalletDepositMoneyAction};
use crate::action::{wallet_create_action, wallet_deposit_money_action};
use crate::repository::WalletRepository;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = EkbatanConfig::load("ekbatan.toml")?;
    let sharding = config.sharding.as_ref().ok_or("ekbatan.sharding is missing")?;

    // The tables first.
    let applied = Migrator::builder()
        .with_sharding_config(sharding)
        .locations(["migrations"])
        .migrate()
        .await?;
    let executed: usize = applied.iter().map(|r| r.migrations_executed).sum();
    println!("migrated: {executed} migration file(s) applied");

    // Built once at startup: the databases, the repository, the actions, the executor.
    let registry = AsyncDatabaseRegistry::from_sharding_config(sharding)?;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace(config.namespace.clone().unwrap_or_default())
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(WalletDepositMoneyAction {
                    wallet_repository: wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()?;

    let wallet = executor
        .execute::<WalletCreateAction>(
            Some("alice"),
            wallet_create_action::Params {
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::new(1000, 2),
            },
        )
        .await?;
    println!(
        "opened wallet {} with {} {} (version {})",
        wallet.id(),
        wallet.balance(),
        wallet.currency(),
        wallet.version()
    );

    let deposited = executor
        .execute::<WalletDepositMoneyAction>(
            Some("alice"),
            wallet_deposit_money_action::Params {
                wallet_id: *wallet.id(),
                amount: Decimal::new(2550, 2),
            },
        )
        .await?;
    println!(
        "deposited 25.50: balance {} (version {})",
        deposited.balance(),
        deposited.version()
    );

    registry.close().await;
    Ok(())
}
```

`Some("alice")` is who is acting: in a real service it comes from your login layer. A service
that runs until it is stopped, with jobs and more pools, is in
[Wiring a service](/learn/wiring-a-service/).

## 10. Run it

Start a PostgreSQL with the login the config file names, and run:

```sh
docker run -d --name wallet-pg -p 5432:5432 -e POSTGRES_USER=wallet -e POSTGRES_PASSWORD=wallet -e POSTGRES_DB=wallet postgres:17-alpine
DATABASE_PASSWORD=wallet cargo run
```

```
migrated: 2 migration file(s) applied
opened wallet 01a1a602-3a48-77b0-8000-6e42fb18d855 with 10.00 EUR (version 1)
deposited 25.50: balance 35.5000 (version 2)
```

The balance reads back as `35.5000` because the column is `DECIMAL(19, 4)`. A second run applies
no migration and opens another wallet.

The two events are in the events table, written by the two actions, with nothing in your code
writing them:

```sh
docker exec wallet-pg psql -U wallet -d wallet -c "SELECT action_name, event_type FROM eventlog.events ORDER BY event_date"
```

```
       action_name        |        event_type
--------------------------+---------------------------
 WalletCreateAction       | WalletCreatedEvent
 WalletDepositMoneyAction | WalletMoneyDepositedEvent
(2 rows)
```

`docker rm -f wallet-pg` removes the database when you are done.

## On another database

The code is the same on all four. What changes is the dialect in `build.rs`, the `url` and login
in `ekbatan.toml`, the column types in the migrations, and where the events table lives.

| | MySQL | MariaDB | SQLite |
| --- | --- | --- | --- |
| `build.rs` | `Dialect::MySql` | `Dialect::MariaDb` | `Dialect::Sqlite` |
| `url` | `mysql://localhost:3306/wallet` | `mariadb://localhost:3306/wallet` | `sqlite://wallet.db` |
| login | as above | as above | none: leave out `username` and `password` |
| Docker | `mysql:8.4` | `mariadb:11.8` | none, to build or to run |
| the events table | in a database of its own, named after your service | the same as MySQL | plain `events`, in your file |
| your tables | the types in the [cheatsheet](/reference/multi-database/#column-type-cheatsheet) | the same | the same; money is `DECIMAL_TEXT(19, 4) COLLATE decimal` |

**MySQL and MariaDB.** A schema there is a database, shared by every service on the server, so
the events table goes in one named after your service:

- `ekbatan.toml` names it, under `[ekbatan.sharding]`: `eventlog_schema = "wallet_eventlog"`.
- A first migration creates it: `migrations/V0000__create_eventlog_database.sql` with
  `CREATE DATABASE IF NOT EXISTS wallet_eventlog;`.
- `V0001__eventlog.sql` is the MySQL one on the [`events`](/reference/tables/events/#mysql) page,
  with `wallet_eventlog` in place of `eventlog`. MariaDB takes it as it is.
- The login needs the right to create and use it. Run once as root, after the container is up:
  `GRANT ALL PRIVILEGES ON wallet_eventlog.* TO 'wallet'@'%';`

More in [MySQL](/reference/dialects/mysql/#migration-order) and
[MariaDB](/reference/dialects/mariadb/).

**SQLite** has no schemas and no server: the events table is a plain `events` in your own file,
as on the [`events`](/reference/tables/events/#sqlite) page, and `cargo run` makes `wallet.db` in
the folder it is started from. The balance reads back as `35.50` there: a `DECIMAL_TEXT` column
keeps a number as it was written, and `10.00` was written. See [SQLite](/reference/dialects/sqlite/).

The `axum-wallet-rest-mysql`, `-mariadb` and `-sqlite` examples in `ekbatan-rs-examples/` have
every migration for their database, ready to copy.

## See also

- [Your first action](/learn/your-first-action/): the same pieces, explained one at a time
- [Wiring a service](/learn/wiring-a-service/): a service that runs until stopped, with jobs
  and a pool for each kind of work
- [Going to production](/learn/going-to-production/)
