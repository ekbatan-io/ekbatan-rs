# Adding a shard

Take a single-database service to two shards. Actions, queries and endpoints stay the same; the model's id carries its shard.

A **shard** is one of several databases that together hold one kind of row: some wallets live
on one database, the rest on another. This page takes the wallet service from one database to
two.

The claim is narrow, and you can check it: **going from one database to two changes the model's
id type, the repository's strategy, the one action that creates the row, and the config.
Nothing else.** The other actions, the queries and the HTTP layer stay as they are.

In the examples it is narrower still. The single-database
[`axum-wallet-rest-async-pg`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-pg)
already has steps 1 to 3 below, running on one shard. Its two-database twin,
[`axum-wallet-rest-async-sharded-pg`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-sharded-pg),
differs from it by its `ekbatan.toml`, its `compose.yaml` and its test. Not one action, endpoint
or model changed. (The single-database example also shows a forced type and a join query, which
its twin leaves out.)

## 1. Change the model's id type

```rust
#[model(id = ShardedId<Wallet>, state = WalletState)]
pub struct Wallet {
    pub owner_id: Uuid,
    pub currency: String,
    pub balance: Decimal,
}
```

`ShardedId<Wallet>` rather than `Id<Wallet>`. The shard is a `(group, member)` pair, and it is
packed into 14 bits of the id itself, a version 7 UUID:

```
┌────────────────────────────────────────────────────────────────┐
│ high: [48-bit time in ms][4-bit version=7][12 random bits]     │
│ low:  [2-bit variant][8-bit GROUP][6-bit MEMBER][48 random]    │
└────────────────────────────────────────────────────────────────┘
```

**The shard can be read from the id, with no lookup.** A request arrives with a wallet id;
ekbatan reads the bits, finds the database, and opens the transaction there. No directory
service, no sticky sessions.

The layout is the same as in Ekbatan for Java, so a Java service reading one of these ids finds
the same shard in it.

## 2. Tell the repository

```rust
#[repository(sharding = EmbeddedBits)]
pub struct WalletRepository;

// impl AbstractRepository for WalletRepository: unchanged
```

One option. Without it (`#[repository]`) the repository uses `ShardingStrategy::NoSharding`:
every row on the default shard.

## 3. Pick the shard at creation

A row keeps its shard for its whole life, so the shard is chosen once, when the row is created.
The model's constructor takes a `ShardIdentifier` and hands it to `ShardedId::generate`:

```rust
pub fn create_wallet(
    shard: ShardIdentifier,
    owner_id: Uuid,
    currency: &str,
    initial_balance: Decimal,
    created_date: Instant,
) -> WalletBuilder {
    WalletBuilder::new()
        .id(ShardedId::generate(shard)) // the shard bits live in the id from now on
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
}
```

Then the create action decides *which* shard, from what it knows about the wallet:

**Blocking**

```rust
pub const GLOBAL_SHARD: ShardIdentifier = ShardIdentifier::new(0, 0);
pub const MEXICO_SHARD: ShardIdentifier = ShardIdentifier::new(1, 0);

#[action]
impl WalletCreateAction {
    fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = Wallet::create_wallet(
            Self::resolve_shard(params.country_code.as_deref()),
            params.owner_id,
            &params.currency,
            params.initial_balance,
            self.clock.instant(),
        )
        .build()?;
        plan.add(wallet)
    }
}
```

**Async**

```rust
pub const GLOBAL_SHARD: ShardIdentifier = ShardIdentifier::new(0, 0);
pub const MEXICO_SHARD: ShardIdentifier = ShardIdentifier::new(1, 0);

#[action]
impl WalletCreateAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = Wallet::create_wallet(
            Self::resolve_shard(params.country_code.as_deref()),
            params.owner_id,
            &params.currency,
            params.initial_balance,
            self.clock.instant(),
        )
        .build()?;
        plan.add(wallet)
    }
}
```

```rust
fn resolve_shard(country_code: Option<&str>) -> ShardIdentifier {
    match country_code {
        Some(code) if code.eq_ignore_ascii_case("MX") => MEXICO_SHARD,
        _ => GLOBAL_SHARD,
    }
}
```

**That `match` is the only code in the whole application that knows there is more than one
database.** Every other action, every endpoint, and every test that does not check where a row
was placed is unchanged.

It is also final. A row cannot move to another shard, because moving it would change its id,
and its id is how everything else refers to it. Choosing on the country means a customer who
moves keeps their first shard. That is usually right: the reason for the shard was where the
data was allowed to live when it was created. If it is not right for you, decide here, not in a
migration later.

## 4. Add the second database to the config

A second group in `ekbatan.toml`, with its own request pool:

```toml
[[ekbatan.sharding.groups]]
group = 0
name = "global"

[[ekbatan.sharding.groups.members]]
member = 0
name = "global"

[ekbatan.sharding.groups.members.configs.primary_config]
url = "${GLOBAL_DATABASE_URL:-postgres://localhost:5432/wallet_global}"
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD:-wallet}"
maximum_pool_size = 20

# jobs_config and lock_config as before

[[ekbatan.sharding.groups]]
group = 1
name = "mexico"

[[ekbatan.sharding.groups.members]]
member = 0
name = "mexico"

[ekbatan.sharding.groups.members.configs.primary_config]
url = "${MEXICO_DATABASE_URL:-postgres://localhost:5433/wallet_mexico}"
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD:-wallet}"
maximum_pool_size = 20
```

Each `[[ekbatan.sharding.groups]]` starts a group, and the `[[...members]]` and `[...configs...]`
tables after it belong to that group. The real file, with every setting, is in the example.
Its blocking twin, `axum-wallet-rest-sharded-pg`, holds the same settings in YAML, laid out as
Java's `application.yml`.

That is the whole wiring change. `from_sharding_config` now builds a pool for each shard's
`primary_config`. The job registry and the lock provider stay on the default shard's
database, on its `jobs_config` and `lock_config`, as [Wiring a service](/learn/wiring-a-service/#three-pools-and-why)
built them, so the Mexico member needs only its `primary_config`.

A group says *where data is allowed to live*: a country, say. A member says *which of the
databases sharing that group's load* holds the row. See
[Two axes](#two-axes-group-and-member) below.

## 5. Start the second database, and migrate both

Two databases, not two schemas in one: the point is separate capacity, and a second schema shares
the first one's connections, disk and CPU. The example's `compose.yaml`:

```yaml
services:
  postgres-global:
    image: postgres:17-alpine
    environment:
      POSTGRES_USER: wallet
      POSTGRES_PASSWORD: wallet
      POSTGRES_DB: wallet_global
      TZ: UTC
    ports:
      - "5432:5432"
  postgres-mexico:
    image: postgres:17-alpine
    environment:
      POSTGRES_USER: wallet
      POSTGRES_PASSWORD: wallet
      POSTGRES_DB: wallet_mexico
      TZ: UTC
    ports:
      - "5433:5432"
```

The migration call does not change: `Migrator::builder().with_sharding_config(sharding)` now
visits both databases, in config order, and stops at the first failure, naming the shards
already done. Every shard gets the same schema, the event tables included: **each database
keeps its own event log**, and an event is written to the database of the row it is about.

On MySQL and MariaDB, give each shard a **server** of its own. The event tables live in a
database called `eventlog` (or the name `sharding.eventlog_schema` gives), which belongs to the
server, and one name serves every shard of the app, so two shards on one server would both try
to own it. On SQLite each shard is a file, with its own event tables.

## 6. Run it

```bash
docker compose up -d
cargo run -p axum-wallet-rest-async-sharded-pg

curl -X POST http://localhost:8080/wallets \
    -H 'Content-Type: application/json' \
    -d '{"countryCode":"MX","ownerId":"00000000-0000-0000-0000-000000000001","currency":"MXN","initialBalance":"0.00"}'
```

The response says `"shardGroup": 1`. The row is only on the Mexico database, and so is its
event:

```bash
psql -h localhost -p 5433 -U wallet wallet_mexico -c "SELECT count(*) FROM wallets"          # 1
psql -h localhost -p 5432 -U wallet wallet_global -c "SELECT count(*) FROM wallets"          # 0
psql -h localhost -p 5433 -U wallet wallet_mexico -c "SELECT count(*) FROM eventlog.events"  # 1
```

A deposit to that wallet, a read and a close all find the Mexico database from the id alone.
The example's test checks each row landed only where its id says.

## What changes for reads

- **`get_by_id`, `find_by_id`, `exists_by_id`** read the shard from the id and ask one
  database.
- **`find_all`, `find_all_where`, `count_where`, `find_one_where`** have no id to read, so they
  **ask every shard** at the same time, and put the answers together in shard order. Each read
  still takes one connection on every shard, so on many shards it costs more than a read by
  id.
- **Your own queries** pick their databases themselves. `readonly_dbs()` gives every shard's
  replica (or its primary, when it has no `secondary_config`), and `load` on it asks them
  **all at the same time**:

```rust
// The example's wallets of one owner: the same query on every shard, run together.
let records: Vec<WalletsRecord> = self
    .readonly_dbs()
    .load(
        wallets::table
            .filter(wallets::owner_id.eq(DbUuid(owner_id)))
            .select(WalletsRecord::as_select()),
    )
    .await?;
records.into_iter().map(Self::from_record).collect()
```

A repository with `NoSharding` never looks past the default shard, even in a sharded
deployment. In the example, notifications are like that: they all live on the default shard,
wherever their wallet is.

## Cross-shard actions are refused

Two wallets on two databases cannot change in one transaction. Nothing can do that: there is
no atomic commit across databases to have.

So an action whose staged changes land on more than one shard is refused, before anything is
written, with `Error::CrossShard`.

You have two honest answers. One is to allow it for one call, and accept that each shard
commits on its own:

**Blocking**

```rust
let config = ExecutionConfiguration::builder().allow_cross_shard(true).build();
executor.execute_with::<TransferAction>(Some("alice"), params, &config)?;
```

**Async**

```rust
let config = ExecutionConfiguration::builder().allow_cross_shard(true).build();
executor.execute_with::<TransferAction>(Some("alice"), params, &config).await?;
```

The executor then opens **one transaction per shard**. A failure rolls back only its own
shard; the ones that already committed stay committed. ekbatan logs that as an error naming
them, and the trace's `ekbatan.action.persist` span carries
`ekbatan.shard.partial_commit_failure`, `ekbatan.shard.committed_shards` and
`ekbatan.shard.failed_shard`. That is the [dual-write trap](/learn/the-dual-write-trap/) again,
with two of your own databases in place of a database and a broker.

The other is a [saga](/learn/sagas/): one action per shard, chained by events, with a
compensating action if a later step fails. Slower to write, and the only version that recovers
from a partial failure without a person stepping in.

Allow it **per call** rather than as the executor's default
(`default_execution_configuration`), so the risk is visible where it is taken.

## Two axes: group and member

| axis | the question | what decides how many | range |
| --- | --- | --- | --- |
| **group** | where is this data *allowed* to live? | law, a tenant's contract, keeping business areas apart. **The world picks how many you have** | 8 bits: 0 to 255 |
| **member** | how many writes per second can one database take? | capacity. You add members when one database cannot keep up | 6 bits: 0 to 63 per group |

A new group - "a customer requires their data to stay in their country" - is a big event: a
new region, new rules, something that can fail on its own. A new member is routine: the same
region, more machines. Keeping them apart lets the create action route for the first with a
plain rule and for the second however it spreads load.

`ShardIdentifier::new(group, member)` is for constants: a member above 63 stops the build (the
group is a `u8`, so it cannot pass 255). `ShardIdentifier::of(group, member)` is for numbers
read at run time, and returns an error for a group above 255 or a member above 63.

## What ekbatan offers, and what it does not

- **`NoSharding`** (the default): every row on the default shard. Use it until a write-capacity
  problem or a rule about where data lives forces you off it. Stay there as long as you can.
- **`EmbeddedBits`**: the shard in the id's bits, chosen at creation, fixed for the row's life.
  This covers most needs.
- **No strategy of your own.** `ShardingStrategy` is a closed list of those two. Routing that
  moves rows, hashes keys into shards after the fact, or looks the shard up somewhere is not
  possible today.

And what sharding never solves:

- **transactions across shards** - no framework can give you those;
- **searches by anything but the id** ask every shard;
- **a hot shard** - if most traffic is one customer, that customer's shard is hot however many
  others exist.

If you are reaching for sharding to fix slow *reads*, it is probably the wrong tool: a replica
(`secondary_config`), a cache or a precomputed read table answers that, and none of them costs
you cross-shard transactions.

## An id that names a shard you do not have

A `ShardedId` can name a shard this deployment has no database for: an id from another
environment, say, or from before a shard was removed. `unknown_shard_policy` in the `sharding`
section decides what happens: `USE_DEFAULT_SHARD` (the default) looks on the default shard,
and `FAIL` refuses with `Error::UnknownShard`.

## See also

- [Sagas](/learn/sagas/) - the workflow that survives a partial commit
- Reference: [Sharding](/reference/sharding/), [Multiple databases](/reference/multi-database/),
  [Migrations](/reference/migrations/) - one call migrates every shard,
  [Config files](/reference/config-files/)
- [`axum-wallet-rest-async-sharded-pg`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-sharded-pg)
  - two databases, running, with a test that checks where each row landed
