# Repository

A repository reads and writes one model or entity type. You write the mapping - how a row becomes a value and back - by implementing AbstractRepository. The common reads and writes then come with it, in a blocking and an async kind, and you add only the queries your business needs.

```rust
use ekbatan::{AbstractRepository, DbUuid, Error, Model, Persistable, ShardedId, repository};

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
            .created_date(record.created_date.and_utc())
            .updated_date(record.updated_date.and_utc())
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
            created_date: wallet.created_date().naive_utc(),
            updated_date: wallet.updated_date().naive_utc(),
        }
    }
}
```

That is a whole repository. `find_by_id`, `add`, `update`, `find_all_where` and the rest come
with it.

## The three traits

| trait | what it is |
|---|---|
| `ekbatan::AbstractRepository` | **what you implement**: the types, where the databases are, the mapping, the sharding |
| `ekbatan::blocking::Repository` | the ready-made methods and database selectors, blocking |
| `ekbatan::aio::AsyncRepository` | the same, `async`, waited on with `.await` |

`Repository` and `AsyncRepository` are implemented for **every** `AbstractRepository`. So one
repository serves blocking and async code alike: import the trait of the kind you use.

If a module imports both, a call like `wallets.get_by_id(id)` matches both traits and doesn't
compile. Name the trait in the call:

```rust
AsyncRepository::get_by_id(&*wallets, &id).await?
```

The same ready-made method has the same SQL in both kinds. The blocking one waits on the async
one.

## The record

A repository maps between your model and a **record**: one row of its table, as plain values.
You don't write the record. [schemagen](/reference/schemagen/) generates it in `build.rs`, from a
database with your migrations applied, and `ekbatan::include_schema!()` brings it into a module.
For a `wallets` table you get:

- **`wallets`**: the table for [Diesel](https://diesel.rs), the library queries are written
  with: `wallets::table`, and each column with its SQL type (`wallets::owner_id`,
  `wallets::balance`). A query is plain Rust:
  `wallets::table.filter(wallets::owner_id.eq(DbUuid(owner)))`.
- **`WalletsRecord`**: a struct with one field per column, read by Diesel (`Queryable`,
  `Selectable`). It implements `ekbatan::TableRecord`: the ready-made methods' SQL for this
  table, generated. `record.insert_values()` gives every column's value, for an INSERT of your
  own.

The compiler checks each query against the tables: a value of the wrong type for a column, two
columns of different types compared, or a column of a table the query doesn't read is refused
before anything runs.

The ready-made methods need the table to have an `id`, a `version` and a `state` column.

UUID columns come as `DbUuid`, a wrapper that reads the same from all four databases
(`record.id.0` is the `Uuid`). Timestamp columns come as `chrono::NaiveDateTime`: a model's
`Instant` goes in with `.naive_utc()` and comes out with `.and_utc()`, the digits unchanged. See
[Multi-database](/reference/multi-database/).

## `#[repository]`: the databases

A repository needs two things besides its mapping: the registry it reads and writes through
(every shard's pools), and how its ids name shards. `#[repository]` on the struct
supplies both:

```rust
#[repository(sharding = EmbeddedBits)]   // or #[repository]: NoSharding, the default
pub struct WalletRepository;
```

It adds a `database_registry` field, writes `WalletRepository::new(registry)`, and implements
`RepositoryDatabases`. `new()` takes the `DatabaseRegistry` or the `AsyncDatabaseRegistry`,
whichever the app holds:

```rust
pub trait RepositoryDatabases: Send + Sync {
    fn database_registry(&self) -> &AsyncDatabaseRegistry;
    fn sharding_strategy(&self) -> ShardingStrategy { ShardingStrategy::NoSharding }
}
```

- **`database_registry()`** is the async registry, whichever one `new()` was given: the two use
  the same pools. Its methods need `.await`, so blocking code can't misuse it either.

- **`sharding`**: `NoSharding` (the default) puts everything on the default shard.
  `EmbeddedBits` reads the shard from each id, which must then be a `ShardedId`. See
  [Sharding](/reference/sharding/).
- **Fields of your own** stay as you write them, and come after the registry in `new()`, in
  order:

```rust
#[repository]
pub struct AuditRepository {
    label: String,
}
// AuditRepository::new(database_registry, label)
```

It takes a unit struct or one with named fields; not a tuple struct or a generic one. Your
own `#[derive(...)]` lines stay: `Clone` and `Debug` work, and `Debug` prints the shards and
each pool's state, never a database address or login. Write
`RepositoryDatabases` by hand instead if you need something it doesn't do, such as your own
constructor.

## Write the mapping

```rust
pub trait AbstractRepository: RepositoryDatabases {
    type Persistable: Persistable;   // the model or entity
    type Record: TableRecord;        // its generated record

    fn from_record(record: Self::Record) -> Result<Self::Persistable, Error>;
    fn to_record(persistable: &Self::Persistable) -> Self::Record;

    fn effective_shard(&self, key: impl ShardKey) -> Result<ShardIdentifier, Error>;
    fn shard_of_all(&self, models: &[Self::Persistable]) -> Result<ShardIdentifier, Error>;
}
```

- **`from_record`** builds a value from a row. Use the builder, so the row is checked like any
  new value (and your `validate` runs). A state text you don't know is `Error::Mapping`. A model
  read back has **no events**.
- **`to_record`** turns a value into a row. Every column, including `version` and `state`.
`effective_shard` and `shard_of_all` are provided. Leave them as they are.

The state is stored as text. Give your state enum an `as_str()` and a `parse()`, as in the
example, so the text in the column is what the soft-delete rule looks for (`DELETED`).

## Ready-made writes

**Blocking**

```rust
use ekbatan::blocking::Repository;

repo.add(tx, &model)?;              // -> the row as written
repo.add_no_result(tx, &model)?;    // -> ()
repo.add_all(tx, &models)?;         // -> Vec, one multi-row INSERT
repo.add_all_no_result(tx, &models)?;
repo.update(tx, &model)?;           // -> the row at version + 1
repo.update_no_result(tx, &model)?;
repo.update_all(tx, &models)?;      // -> Vec, one UPDATE
repo.update_all_no_result(tx, &models)?;
```

**Async**

```rust
use ekbatan::aio::AsyncRepository;

repo.add(tx, &model).await?;              // -> the row as written
repo.add_no_result(tx, &model).await?;    // -> ()
repo.add_all(tx, &models).await?;         // -> Vec, one multi-row INSERT
repo.add_all_no_result(tx, &models).await?;
repo.update(tx, &model).await?;           // -> the row at version + 1
repo.update_no_result(tx, &model).await?;
repo.update_all(tx, &models).await?;      // -> Vec, one UPDATE
repo.update_all_no_result(tx, &models).await?;
```

`tx` is `Option<&mut Transaction>` (`Option<&mut AsyncTransaction>` in async code). With
`Some(tx)` the write joins that [transaction](/reference/transaction-manager/). With `None` it
runs on its own on the shard's primary and commits at once.

A batch with more values than one statement can carry (65535 on PostgreSQL, MySQL and MariaDB:
8191 rows of an 8-column table; 32766 on SQLite: 4095 rows) goes in several statements, in
order. No transaction is opened for them.
With `Some(tx)` they join it, so they are all or nothing with the rest of that transaction (an
action's writes always are). With `None` each statement commits as it runs: if one fails, the
ones before it stay saved. Pass a transaction when a large batch has to be all or nothing.

- **`update` is the optimistic lock**: `UPDATE ... SET every column, version = version + 1 WHERE
  id = ? AND version = ?`, with the version the value was read at. No row matched means someone
  saved first: `Error::StaleRecord`. The `_all` forms match each row on its id and version in
  one statement, and return `Error::StaleRecords` when fewer rows matched than values given.
- **The `_all` forms need every value on one shard.** Values on two shards are refused with
  `Error::CrossShard`.
- **The `_no_result` forms** return nothing, which saves reading rows back. The executor uses
  these.

What the others return depends on the database:

| | PostgreSQL | MariaDB | MySQL | SQLite |
|---|---|---|---|---|
| `add`, `add_all` | the rows read back (`RETURNING`) | the rows read back (`RETURNING`) | the values as given | the values as given |
| `update`, `update_all` | the rows read back (`RETURNING`) | the values at version + 1 | the values at version + 1 | the values at version + 1 |

A row read back has no events. A value given back as passed keeps the events it carried.

Inside an action, don't call these: stage on the [plan](/reference/action-plan/), and the
executor writes it. See [Custom queries inside perform()](#custom-queries-inside-perform).

## Ready-made reads

**Blocking**

```rust
repo.find_by_id(&id)?;                  // -> Option<M>
repo.get_by_id(&id)?;                   // -> M, or Error::NotFound
repo.find_all_by_ids(&ids)?;            // -> Vec<M>
repo.find_all()?;                       // -> Vec<M>
repo.find_one_where(condition)?;        // -> Option<M>
repo.find_all_where(condition)?;        // -> Vec<M>
repo.count()?;                          // -> i64
repo.count_where(condition)?;           // -> i64
repo.exists_by_id(&id)?;                // -> bool
repo.exists_where(condition)?;          // -> bool
```

**Async**

```rust
repo.find_by_id(&id).await?;            // -> Option<M>
repo.get_by_id(&id).await?;             // -> M, or Error::NotFound
repo.find_all_by_ids(&ids).await?;      // -> Vec<M>
repo.find_all().await?;                 // -> Vec<M>
repo.find_one_where(condition).await?;  // -> Option<M>
repo.find_all_where(condition).await?;  // -> Vec<M>
repo.count().await?;                    // -> i64
repo.count_where(condition).await?;     // -> i64
repo.exists_by_id(&id).await?;          // -> bool
repo.exists_where(condition).await?;    // -> bool
```

A condition is a Diesel expression on the repository's table that is true or false.
`.and(...)` and `.or(...)` join several:

```rust
use diesel::prelude::*;

let mine = wallets.find_all_where(wallets::owner_id.eq(DbUuid(owner_id)))?;

let poor = wallets.find_all_where(
    wallets::state
        .eq(WalletState::Opened.as_str().to_owned())
        .and(wallets::balance.lt(threshold)),
)?;
```

A column of another table doesn't compile, nor does a value of the wrong type. A value in a
condition is owned or a literal: a `String`, not a borrowed `&str` (write `currency.to_owned()`).

Every one of them:

- **skips soft-deleted rows**: `state <> 'DELETED'` is added for you;
- **reads the primary**, never a replica;
- **reads by id on the id's shard**, through the sharding strategy;
- **reads by condition on every shard, one after the other**, and puts the answers together.
  Under `NoSharding`, "every shard" is the default shard only;
- **runs on its own**, outside any transaction.

`find_all_by_ids` groups the ids by shard and asks each shard once (`id = ANY(...)` on
PostgreSQL, `id IN (...)` on MySQL, MariaDB and SQLite). A repeated id is asked for once.
`find_one_where` returns the row of the first shard that has one; more than one matching row on a
shard is `Error::TooManyRows`.

There is no offset paging. "Rows 100 to 120" has no meaning when the rows are on several
databases, each in its own order. Page by key instead ("the next 20 after the last id I saw"),
in a method of your own.

## Custom queries

When the ready-made methods are not enough, write the query with Diesel and run it on a
database you pick. Which one you pick decides what your query sees:

**Blocking**

```rust
self.db(key)?                     // Db: the shard's primary
self.readonly_db(key)?            // Db: the shard's replica
self.tx_db(tx, key)?              // Db: inside your transaction
self.tx_db_else_db(tx, key)?      // Db: the transaction if Some, else the primary
self.dbs()                        // Dbs: every shard's primary
self.readonly_dbs()               // Dbs: every shard's replica
```

**Async**

```rust
self.db(key)?                     // AsyncDb: the shard's primary
self.readonly_db(key)?            // AsyncDb: the shard's replica
self.tx_db(tx, key)?              // AsyncDb: inside your transaction
self.tx_db_else_db(tx, key)?      // AsyncDb: the transaction if Some, else the primary
self.dbs()                        // AsyncDbs: every shard's primary
self.readonly_dbs()               // AsyncDbs: every shard's replica
```

`key` names the shard. It can be an id (`&wallet_id`, read through the sharding strategy), a
`ShardIdentifier`, or `DefaultShard`. A shard the registry doesn't have goes to the default
shard, or is refused, as the registry's [unknown-shard policy](/reference/sharding/) says.

A shard with no replica configured reads its primary for `readonly_db`.

`tx_db` refuses a transaction on another shard than the key, with `Error::WrongShard`. One
transaction can't reach two databases.

### Picking the right one

| you want | use |
| --- | --- |
| the usual read | a ready-made read: the primary, outside any transaction |
| a custom read that must be current | `db(key)` or `dbs()` |
| a custom read where some lag is fine | `readonly_db(key)` or `readonly_dbs()` |
| a read that must see your transaction's uncommitted writes | `tx_db(tx, key)` |
| an insert, update or delete | `tx_db_else_db(tx, key)`: joins the transaction you pass, or runs on its own |
| "this must run inside a transaction" | `tx_db(tx, key)`: it takes a transaction, not an `Option` |
| one query on every shard | `dbs()` or `readonly_dbs()` |

### What a Db runs

**Blocking**

```rust
// ekbatan::blocking::Db
db.load::<Record, _>(query)?                  // -> Vec<Record>: every row
db.get_optional::<Record, _>(query)?          // -> Option<Record>: the first row, if any
db.get_result::<i64, _>(query)?               // -> one row, such as a count
db.execute(statement)?                        // -> rows changed (usize)
db.with_connection(async |connection| ...)?   // a statement that differs by database
db.dialect()                                  // Postgres, MySql, MariaDb or Sqlite

// ekbatan::blocking::Dbs: every shard at the same time
dbs.load::<Record, _>(query)?                 // -> every shard's rows
dbs.get_results::<i64, _>(query)?             // -> one row per shard
dbs.into_vec()                                // -> Vec<Db>, to go shard by shard
```

**Async**

```rust
// ekbatan::aio::AsyncDb
db.load::<Record, _>(query).await?
db.get_optional::<Record, _>(query).await?
db.get_result::<i64, _>(query).await?
db.execute(statement).await?
db.with_connection(async |connection| ...).await?
db.dialect()

// ekbatan::aio::AsyncDbs: every shard at the same time
dbs.load::<Record, _>(query).await?
dbs.get_results::<i64, _>(query).await?
dbs.into_vec()
```

A query is a Diesel query, written once for all four databases; it becomes the shard's SQL
when it runs. It owns its values (a `String`, not a borrowed `&str`). It gives back a generated
record (`.select(WalletsRecord::as_select())`), a column, a tuple of columns, or a struct of your
own that derives Diesel's `Queryable`. `get_result` with no row is `Error::Database(NotFound)`.
Bring the query methods in with `use diesel::prelude::*;`.

A few statements differ by database: an INSERT that skips duplicates, `RETURNING` (PostgreSQL,
MariaDB and SQLite only). `with_connection` hands you the connection; match on it and write each
database's statement. Run them with `diesel_async::RunQueryDsl` (imported by name, it replaces
the blocking one the prelude brings):

```rust
use diesel::sql_types::{BigInt, Text, Timestamp};
use diesel_async::RunQueryDsl;
use ekbatan::{AnyConnection, DbDecimal, DbDecimalSql, DbUuidSql};

let record = Self::to_record(wallet);
let values = record.insert_values();
let added = self
    .tx_db_else_db(tx, wallet.id())?
    .with_connection(async move |connection| {
        Ok(match connection {
            AnyConnection::Postgresql(connection) => {
                diesel::insert_into(wallets::table)
                    .values(values)
                    .on_conflict(wallets::id)
                    .do_nothing()
                    .execute(connection)
                    .await?
            }
            AnyConnection::Mysql(connection) => {
                diesel::insert_or_ignore_into(wallets::table)
                    .values(values)
                    .execute(connection)
                    .await?
            }
            AnyConnection::Mariadb(connection) => {
                diesel::insert_or_ignore_into(wallets::table)
                    .values(values)
                    .execute(connection)
                    .await?
            }
            // SQLite's is PostgreSQL's statement, written out so the balance is bound as
            // SQLite's decimal text: Diesel's own `Numeric` is a float there.
            AnyConnection::Sqlite(connection) => {
                diesel::sql_query(
                    "INSERT INTO wallets (id, version, state, owner_id, currency, balance, \
                     created_date, updated_date) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (id) DO NOTHING",
                )
                .bind::<DbUuidSql, _>(record.id)
                .bind::<BigInt, _>(record.version)
                .bind::<Text, _>(record.state)
                .bind::<DbUuidSql, _>(record.owner_id)
                .bind::<Text, _>(record.currency)
                .bind::<DbDecimalSql, _>(DbDecimal(record.balance))
                .bind::<Timestamp, _>(record.created_date)
                .bind::<Timestamp, _>(record.updated_date)
                .execute(connection)
                .await?
            }
        })
    })
    .await?;
```

The SQLite arm is the wallet example's (`wallet-example/src/repository/wallet_repository.rs`,
`add_if_absent`). On SQLite, bind money as `DbDecimalSql` in a statement of your own; queries
through `db` bind it right on their own. See [SQLite](/reference/dialects/sqlite/).

In blocking code it is the same, without the last `.await`: `work` stays async, as Diesel's
connections are.

On a pool, each statement borrows a connection only while it runs. In a transaction, every
statement uses the transaction's connection.

### Examples

A read from every shard's replica, at the same time:

```rust
pub async fn find_all_by_owner_id(&self, owner_id: Uuid) -> Result<Vec<Wallet>, Error> {
    let records: Vec<WalletsRecord> = self
        .readonly_dbs()
        .load(
            wallets::table
                .filter(wallets::owner_id.eq(DbUuid(owner_id)))
                .filter(wallets::state.ne(WalletState::Deleted.as_str().to_owned()))
                .select(WalletsRecord::as_select()),
        )
        .await?;
    records.into_iter().map(Self::from_record).collect()
}
```

A join, on every shard's replica (each shard joins the rows it has):

```rust
pub async fn find_all_notifying(&self, recipient: &str) -> Result<Vec<Wallet>, Error> {
    let records: Vec<WalletsRecord> = self
        .readonly_dbs()
        .load(
            wallets::table
                .inner_join(notifications::table.on(notifications::wallet_id.eq(wallets::id)))
                .filter(notifications::recipient.eq(recipient.to_owned()))
                .select(WalletsRecord::as_select())
                .distinct(),
        )
        .await?;
    records.into_iter().map(Self::from_record).collect()
}
```

Joining two columns of different types doesn't compile.

A count on every shard, added up:

```rust
pub async fn total_opened_wallets(&self) -> Result<i64, Error> {
    let per_shard: Vec<i64> = self
        .readonly_dbs()
        .get_results(
            wallets::table
                .filter(wallets::state.eq(WalletState::Opened.as_str().to_owned()))
                .count(),
        )
        .await?;
    Ok(per_shard.into_iter().sum())
}
```

A write that joins the caller's transaction when given one:

```rust
pub async fn mark_all_settled(
    &self,
    tx: Option<&mut AsyncTransaction>,
    ids: &[ShardedId<Wallet>],
) -> Result<u64, Error> {
    let Some(first) = ids.first() else {
        return Ok(0);
    };
    let ids: Vec<DbUuid> = ids.iter().map(|id| DbUuid(id.uuid())).collect();
    let changed = self
        .tx_db_else_db(tx, first)?
        .execute(
            diesel::update(wallets::table.filter(wallets::id.eq_any(ids)))
                .set(wallets::state.eq(WalletState::Settled.as_str().to_owned())),
        )
        .await?;
    Ok(changed as u64)
}
```

A write that changes rows behind the models' backs should raise their version itself
(`wallets::version.eq(wallets::version + 1)` in its `.set(...)`), so a copy read before it gets
`Error::StaleRecord` when it is saved.

### Custom queries inside perform()

`perform()` runs **before** the action's transaction opens. So a write from inside `perform()`
has no transaction to join: with `None` it runs on its own and commits at once, outside the
action's commit and with no event row. That is the [dual write](/learn/the-dual-write-trap/) the
framework exists to prevent. Inside `perform()`, read freely, and stage writes on the plan.

The same write is right inside a job, a handler, or your own
[transaction](/reference/transaction-manager/).

## Soft delete in custom queries

The ready-made reads skip rows whose `state` is `DELETED`. A query you write does not. Add the
condition yourself when you want it, as the examples above do with
`wallets::state.ne(...)`.

## Registering repositories

The executor writes each staged type through the repository registered for it:

```rust
let repositories = RepositoryRegistry::builder()
    .with_repository(wallets.clone())          // Arc<WalletRepository>
    .with_repository(notifications.clone())    // Arc<NotificationRepository>
    .build();
```

`ekbatan::repository::RepositoryRegistry` keys each repository by its `Persistable` type. Hold
repositories in an `Arc`, so the registry, the actions and the rest of your code share one.

## See also

- [Model](/reference/model/) · [Entity](/reference/entity/) - what a repository stores
- [TransactionManager](/reference/transaction-manager/) - transactions to pass as `tx`
- [schemagen](/reference/schemagen/) - where the record comes from
- [Sharding](/reference/sharding/) - strategies and shard keys
