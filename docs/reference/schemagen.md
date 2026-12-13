# schemagen

Table definitions generated in build.rs from a migrated throwaway database. ekbatan-schemagen starts a database in Docker (on SQLite, makes a throwaway file), runs your migrations into it, reads the tables back, and writes one Rust module: a column enum and a row struct per table. It comes from the real database, so it cannot drift from your migrations.

**Docker has to be running** to build a crate that generates from PostgreSQL, MySQL or MariaDB.
There is no way around that: the module always comes from a real database with your migrations
applied. **SQLite needs no Docker**: its throwaway database is a file in a temporary folder.

## Wiring it in

The generator runs in your crate's `build.rs`, so every build matches its migrations:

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

The crates are not on crates.io yet; the examples take them by path:

```toml
# Cargo.toml
[build-dependencies]
ekbatan = { path = "../ekbatan" }
ekbatan-schemagen = { path = "../ekbatan-schemagen" }
```

The generated code names `diesel`, `diesel_async`, `uuid`, `rust_decimal` and `chrono` by their
full paths, so the crate needs those as ordinary dependencies, as the examples have them.

What `write_for_build()` does, in order:

1. starts a throwaway database in Docker (Testcontainers): PostgreSQL `17-alpine`, MySQL `8.4` or
   MariaDB `11.8`, or the tag you give with `.image_tag("...")`. On SQLite, it makes a file in a
   temporary folder instead;
2. runs your migrations into it with the framework's own `Migrator` - the same code your service
   runs at startup;
3. reads every table of the default schema from `information_schema` (on SQLite, from SQLite's
   own description of each table);
4. maps each column to a Rust type;
5. writes `$OUT_DIR/schema.rs`, which `include_schema!()` pulls in;
6. tells cargo to run it again when a migration folder changes, and stops the container.

**The output is not committed.** It lives in cargo's build folder and is made again when a
migration changes. An editor that runs build scripts (rust-analyzer does) starts a container when
the migrations change, too.

If Docker is not running, the build fails with:

```
can't start the database (is Docker running?): ...
```

## What you get

For each table, the table for [Diesel](https://diesel.rs) (its `table!`), which queries are
written against, and a row struct that Diesel reads. For the example's `wallets` table:

```rust
::diesel::table! {
    use ::diesel::sql_types::*;
    use ::ekbatan::DbUuidSql;

    /// The `wallets` table, for Diesel queries.
    wallets (id) {
        id -> DbUuidSql,
        version -> BigInt,
        state -> Text,
        owner_id -> DbUuidSql,
        currency -> Text,
        balance -> Numeric,
        created_date -> Timestamp,
        updated_date -> Timestamp,
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    ::diesel::prelude::Queryable,
    ::diesel::prelude::Selectable,
    ::diesel::prelude::QueryableByName,
)]
#[diesel(table_name = wallets)]
pub struct WalletsRecord {
    pub id: ::ekbatan::DbUuid,
    pub version: i64,
    pub state: ::std::string::String,
    pub owner_id: ::ekbatan::DbUuid,
    pub currency: ::std::string::String,
    pub balance: ::rust_decimal::Decimal,
    pub created_date: ::chrono::NaiveDateTime,
    pub updated_date: ::chrono::NaiveDateTime,
}

impl WalletsRecord {
    /// Every column's value, for an INSERT of your own.
    pub fn insert_values(&self) -> (/* each column = its value */) { /* ... */ }
}

impl ::ekbatan::TableRecord for WalletsRecord { /* the ready-made methods' SQL for this table */ }

::diesel::allow_tables_to_appear_in_same_query!(notifications, wallets);
```

- The table is named as in the database (`wallets`), with one column per column in snake_case,
  in column order, each with its SQL type. A nullable column is `Nullable<...>`.
- The struct is `<Table>Record`, one field per column, with the same names. A nullable column is
  an `Option<...>`.
- `TableRecord` - what a repository's ready-made methods need - is written **only for a table
  that has `id`, `version` and `state` columns**. Any other table gets the table and the struct,
  for your own queries.
- Every table may appear with every other in one query, so joins compile.
- A column named like a Rust keyword becomes a raw name (`r#type`). A column named like one of the
  names Diesel puts in each table (`table`, `star`, `columns`, `dsl`, `all_columns`) gets
  `_column` added (`table_column`). Either way, SQL still uses the column's real name.

A repository then names these in its `AbstractRepository` implementation
(`type Record = WalletsRecord;`) and writes queries with `wallets::table`, `wallets::owner_id`
and so on. See [Repository](/reference/repository/).

## The default mapping

### PostgreSQL

| database type | Rust type |
| --- | --- |
| `uuid` | `ekbatan::DbUuid` |
| `bigint`, `integer`, `smallint` | `i64`, `i32`, `i16` |
| `boolean` | `bool` |
| `character varying`, `character`, `text` | `String` |
| `numeric` | `rust_decimal::Decimal` |
| `timestamp without time zone` | `chrono::NaiveDateTime` |
| `timestamp with time zone` | `ekbatan::DbInstant` (`.0` is the `chrono::DateTime<chrono::Utc>`) |
| `date`, `time without time zone` | `chrono::NaiveDate`, `chrono::NaiveTime` |
| `double precision`, `real` | `f64`, `f32` |
| `bytea` | `Vec<u8>` |

### MySQL and MariaDB

| database type | Rust type |
| --- | --- |
| `char(36)` on a column named `id` or ending `_id` | `ekbatan::DbUuid` |
| `uuid` (MariaDB) | `ekbatan::DbUuid` |
| `bigint`, `int`, `smallint` | `i64`, `i32`, `i16` |
| `tinyint(1)` | `bool` |
| `varchar`, `char`, `text`, `tinytext`, `mediumtext`, `longtext`, `enum` | `String` |
| `decimal` | `rust_decimal::Decimal` |
| `datetime`, `timestamp` | `chrono::NaiveDateTime` |
| `date`, `time` | `chrono::NaiveDate`, `chrono::NaiveTime` |
| `double`, `float` | `f64`, `f32` |
| `blob`, `tinyblob`, `mediumblob`, `longblob`, `binary`, `varbinary` | `Vec<u8>` |

**`TINYINT` (other than `TINYINT(1)`) and unsigned integers stop the build**, asking for a
forced type: only MySQL and MariaDB have them, and Diesel queries are written once for all four
databases.

**A `CHAR(36)` is a uuid only on `id` and `*_id` columns**, the same rule as Ekbatan for Java's
build. Anywhere else it is text. To read another `CHAR(36)` column as a uuid, map the `String`
yourself in `from_record`.

`DbUuid` reads a uuid the way each database keeps it: PostgreSQL's `uuid`, MySQL's and SQLite's
`CHAR(36)` text, and MariaDB's `UUID`. So the example's migrations give **the same module, byte
for byte,** from PostgreSQL, MySQL, MariaDB and SQLite (`ekbatan-schemagen/tests/generate.rs`),
and one schema serves every database. The example generates from PostgreSQL.

### SQLite

SQLite keeps each column's type as the migration declares it, and that is what is read, in any
letter case:

| declared type | Rust type |
| --- | --- |
| `CHAR(36)` on a column named `id` or ending `_id`, or `UUID` | `ekbatan::DbUuid` |
| `BIGINT`, `INTEGER` or `INT`, `SMALLINT` | `i64`, `i32`, `i16` |
| `BOOLEAN`, `BOOL` | `bool` |
| `TEXT`, `VARCHAR`, `CHAR`, `CLOB`, `NVARCHAR`, `NCHAR` | `String` |
| `DECIMAL_TEXT(p, s)`, with `COLLATE decimal` | `rust_decimal::Decimal` |
| `TIMESTAMP`, `DATETIME` | `chrono::NaiveDateTime` |
| `TIMESTAMP WITH TIME ZONE`, `TIMESTAMPTZ` | `ekbatan::DbInstant` |
| `DATE`, `TIME` | `chrono::NaiveDate`, `chrono::NaiveTime` |
| `DOUBLE`, `DOUBLE PRECISION`; `REAL`, `FLOAT` | `f64`; `f32` |
| `BLOB`, `BYTEA`, `BINARY`, `VARBINARY` | `Vec<u8>` |

**A `DECIMAL` or `NUMERIC` column stops the build on SQLite.** SQLite keeps it as a float past 15
digits, so money would lose cents. A column `amount DECIMAL(19,4)` of a table `prices` gives:

```
prices.amount is DECIMAL(19,4): SQLite keeps such a column as a float past 15 digits, so money would lose cents; declare it DECIMAL_TEXT(p,s) COLLATE decimal, which SQLite keeps as text and ekbatan reads as an exact Decimal
```

A `DECIMAL_TEXT` column without `COLLATE decimal` stops it too: it would compare as text
(`'9.5' > '10'`). See [SQLite](/reference/dialects/sqlite/).

### Every database

**Times are `NaiveDateTime`**: the database's zone-less column, holding UTC digits. The repository
turns them into the model's UTC `Instant` (`record.created_date.and_utc()`) and back
(`wallet.created_date().naive_utc()`). See [Always UTC](/reference/multi-database/#always-utc).

**A type not in these tables stops the build**, naming the column:

```
audit.payload has type jsonb, which schemagen has no Rust type for: add a ForcedType for it
```

JSON columns are among them: there is no Rust type for them by default.

## Settings

| | |
| --- | --- |
| `Schemagen::new(dialect)` | which database to generate from: `Dialect::Postgres`, `MySql`, `MariaDb` or `Sqlite` |
| `.migrations(location)` | a migration folder, relative to the crate, or `embed_migrations!(...)`. Call it more than once for several; they are applied together. At least one |
| `.image_tag("16-alpine")` | another image tag for the throwaway database (not used on SQLite) |
| `.includes("wallets\|notifications")` | only tables whose name matches. A regular expression, matched against the whole name, any letter case |
| `.excludes("tmp_.*")` | leave out tables whose name matches |
| `.forced_type(ForcedType::new(...))` | a column's Rust type, chosen by you - below |
| `.write_for_build()` | from `build.rs`: write `$OUT_DIR/schema.rs` |
| `.write_to(path)` | write the module somewhere else |
| `.generate()` / `.generate_async()` | the module as a `String`. `generate()` runs its own runtime, so call it from code that is not async |

## Forced types

A `ForcedType` picks the Rust type of the columns it matches, before the default mapping is
looked at. It matches on two regular expressions, **both** of which must match the whole text, in
any letter case:

- `include_expression`: `table.column`;
- `include_types`: the database type as `information_schema` gives it - PostgreSQL's `data_type`
  (`numeric`, `jsonb`), MySQL's and MariaDB's `column_type` (`char(36)`,
  `bigint(20) unsigned`) - or, on SQLite, as the migration declares it (`CHAR(3)`).

Either left out matches everything. The first forced type that matches wins.

```rust
use ekbatan_schemagen::{ForcedType, Schemagen};

Schemagen::new(ekbatan::Dialect::Postgres)
    .migrations("migrations")
    .forced_type(
        ForcedType::new("crate::money::Cents")
            .include_expression(r"payments\.amount_cents")
            .include_types("bigint")
            .sql_type("BigInt"),
    )
    .write_for_build()
    .expect("schema generated from the migrations");
```

The type is written into the module as given, so name it by a path that resolves from where the
module is included. `.sql_type(...)` names the column's Diesel SQL type (`BigInt`, `Text`, or a
path to one of your own). The type must convert to and from that SQL type on each of the four
databases and on `ekbatan::MultiBackend` (the connection for all four), as `ekbatan::DbUuid`
does. The REST examples have a small one: every `CHAR(3)` column becomes the app's
`Currency` (`src/currency.rs`: a text wrapper, its conversions written once for every database),
by a rule in their `build.rs`. Without `.sql_type(...)`, its table gets only the struct: no Diesel table and no
`TableRecord`.

## The framework's own tables

Left out of the module: `scheduled_tasks`, the migration history (`flyway_schema_history`, and
the earlier releases' `_sqlx_migrations` and `_ekbatan_migrations` if they are there), and
everything outside the
default schema - which
leaves out `eventlog.events` and `eventlog.event_notifications`. On SQLite, which has no other
schema, `events`, `event_notifications` and `keyed_locks` are left out by name. The framework
reads and writes those itself; your code does not need their definitions.

## See also

- [Migrations](/reference/migrations/) - the files schemagen applies
- [Repository](/reference/repository/) - where the record and the model meet
- [Multi-database](/reference/multi-database/#column-type-cheatsheet) - the column types to write
  in a migration
