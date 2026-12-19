# schemagen

Table definitions generated in build.rs from a migrated throwaway database. ekbatan-schemagen starts a database in Docker (on SQLite, makes a throwaway file), runs your migrations into it, reads the tables back, and writes one Rust module: a Diesel `table!` and a row struct per table. It comes from the real database, so it cannot drift from your migrations.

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
full paths, so the crate needs those as ordinary dependencies, as the examples have them. JSON
comes through ekbatan (`ekbatan::serde_json`), so it needs no dependency of its own.

What `write_for_build()` does, in order:

1. checks your forced types: a bad one stops the build here, naming it, before any database
   starts;
2. starts a throwaway database in Docker (Testcontainers): PostgreSQL `17-alpine`, MySQL `8.4` or
   MariaDB `11.8`, or the tag you give with `.image_tag("...")`. On SQLite, it makes a file in a
   temporary folder instead;
3. runs your migrations into it with the framework's own `Migrator` - the same code your service
   runs at startup;
4. reads every table of the default schema from the database's catalog (on SQLite, from SQLite's
   own description of each table);
5. gives each column its Rust type: your forced types first, then Ekbatan's built-in ones, then
   the default mapping;
6. writes `$OUT_DIR/schema.rs`, which `include_schema!()` pulls in, and has cargo show each
   warning;
7. tells cargo to run it again when a migration folder changes, and stops the container.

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
#[derive(Clone, Debug, PartialEq, ::diesel::prelude::Selectable)]
#[diesel(table_name = wallets)]
pub struct WalletsRecord {
    pub id: ::ekbatan::DbUuid,
    pub version: i64,
    pub state: ::std::string::String,
    pub owner_id: ::ekbatan::DbUuid,
    pub currency: ::std::string::String,
    pub balance: ::rust_decimal::Decimal,
    pub created_date: ::ekbatan::Instant,
    pub updated_date: ::ekbatan::Instant,
}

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

impl<...> ::diesel::deserialize::Queryable<...> for WalletsRecord { /* ... */ }
impl<...> ::diesel::deserialize::QueryableByName<...> for WalletsRecord { /* ... */ }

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
  an `Option<...>`. Diesel reads it by position (`Queryable`) and by column name
  (`QueryableByName`, for `sql_query`); those two impls are written out rather than derived, so
  a field can be read as one type and turned into another (a time column into an `Instant`, a
  converter's column into your type).
- `TableRecord` - what a repository's ready-made methods need - is written **only for a table
  whose `id` is a UUID, `version` a `BIGINT` and `state` text, each `NOT NULL`**. Any other table
  gets the table and the struct, for your own queries. A table that has those three columns but
  not in that shape gets a warning, so it does not lose its repository quietly:

  ```
  things has id, version and state, but its id is not a UUID column (DbUuidSql) that is NOT NULL: it gets no TableRecord impl, so no repository can use it
  ```

- Every table may appear with every other in one query, so joins compile.
- A column named like a Rust keyword becomes a raw name (`r#type`). A column named like one of the
  names Diesel puts in each table (`table`, `star`, `columns`, `dsl`, `all_columns`) gets
  `_column` added (`table_column`). Either way, SQL still uses the column's real name.

A repository then names these in its `AbstractRepository` implementation
(`type Record = WalletsRecord;`) and writes queries with `wallets::table`, `wallets::owner_id`
and so on. See [Repository](/reference/repository/).

## The default mapping

What a column becomes when no forced type takes it - neither yours nor a
[built-in one](#built-in-forced-types). The built-in ones change the time, JSON and `CHAR(36)` id
rows below; they are on unless you turn them off.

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
| `jsonb`, `json` | `ekbatan::DbJson` (`.0` is the JSON's text) |

### MySQL and MariaDB

| database type | Rust type |
| --- | --- |
| `uuid` (MariaDB) | `ekbatan::DbUuid` |
| `bigint`, `int`, `smallint` | `i64`, `i32`, `i16` |
| `tinyint(1)` | `bool` |
| `varchar`, `char`, `text`, `tinytext`, `mediumtext`, `longtext`, `enum` | `String` |
| `json` (MariaDB's: `longtext` with a `json_valid` check) | `ekbatan::DbJson` |
| `decimal` | `rust_decimal::Decimal` |
| `datetime`, `timestamp` | `chrono::NaiveDateTime` |
| `date`, `time` | `chrono::NaiveDate`, `chrono::NaiveTime` |
| `double`, `float` | `f64`, `f32` |
| `blob`, `tinyblob`, `mediumblob`, `longblob`, `binary`, `varbinary` | `Vec<u8>` |

**`TINYINT` (other than `TINYINT(1)`) and unsigned integers stop the build**, asking for a
forced type: `ekbatan::MultiBackend`, the connection type every query runs on, has no SQL
type for them.

`DbUuid` reads a uuid the way each database keeps it: PostgreSQL's `uuid`, MySQL's and SQLite's
`CHAR(36)` text, and MariaDB's `UUID`.

### SQLite

SQLite keeps each column's type as the migration declares it, and that is what is read, in any
letter case:

| declared type | Rust type |
| --- | --- |
| `UUID` | `ekbatan::DbUuid` |
| `BIGINT`, `INTEGER` or `INT`, `SMALLINT` | `i64`, `i32`, `i16` |
| `BOOLEAN`, `BOOL` | `bool` |
| `TEXT`, `VARCHAR`, `CHAR`, `CLOB`, `NVARCHAR`, `NCHAR` | `String` |
| `JSON` | `ekbatan::DbJson` |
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

**A type not in these tables stops the build**, naming the column:

```
audit.client has type inet, which schemagen has no Rust type for: add a ForcedType for it
```

## Built-in forced types

Ekbatan gives some columns a better type than the default mapping, by forced types of its own.
They are tried after yours, so a forced type of yours always wins:

| columns | databases | become |
| --- | --- | --- |
| `TIMESTAMP`, `DATETIME` | all | `ekbatan::Instant` (`Kind::Instant`) |
| `TIMESTAMPTZ` | PostgreSQL, SQLite | `ekbatan::Instant` (`Kind::Instant`) |
| `JSONB` | PostgreSQL | `serde_json::Value` (`Kind::Json`) |
| `JSON` | MySQL, MariaDB, SQLite | `serde_json::Value` (`Kind::Json`) |
| `CHAR(36)` named `id` or ending `_id` | MySQL, MariaDB, SQLite | `ekbatan::DbUuid` (`Kind::Uuid`) |

- **A time is an `Instant`**, the model's own type: the zone-less column's digits, read as UTC
  and written back unchanged. Nothing is shifted. See
  [Always UTC](/reference/multi-database/#always-utc).
- **A `TIMESTAMPTZ` is an `Instant` too**: PostgreSQL keeps the moment only, not the offset it
  was written with, so there is no offset to give back.
- **JSON is a parsed `serde_json::Value`**; a value that is not JSON fails the read. On
  PostgreSQL only `JSONB` is taken: a plain `JSON` column stays `DbJson`, its text as written.
- **A `CHAR(36)` is a uuid only on `id` and `*_id` columns**. Anywhere else it is text.

Each takes only the columns its kind fits, and never warns when it takes none. With
`.default_forced_types(false)` they are all off, and those columns get the default mapping
(`NaiveDateTime`, `DbInstant`, `DbJson`, `String`). A table whose `CHAR(36)` id is then a `String` gets no
`TableRecord`, and the warning above says so; a forced type of yours
(`ForcedType::kind(Kind::Uuid).include_expression("id")`) gives it back.

## Settings

| | |
| --- | --- |
| `Schemagen::new(dialect)` | which database to generate from: `Dialect::Postgres`, `MySql`, `MariaDb` or `Sqlite` |
| `.migrations(location)` | a migration folder, relative to the crate, or `embed_migrations!(...)`. Call it more than once for several; they are applied together. At least one |
| `.image_tag("16-alpine")` | another image tag for the throwaway database (not used on SQLite) |
| `.includes("wallets\|notifications")` | only tables whose name matches. A regular expression, matched against the whole name, any letter case |
| `.excludes("tmp_.*")` | leave out tables whose name matches |
| `.forced_type(...)` | a column's Rust type, chosen by you - below. Tried in the order given |
| `.default_forced_types(false)` | turn Ekbatan's built-in forced types off (on by default) |
| `.write_for_build()` | from `build.rs`: write `$OUT_DIR/schema.rs`, each warning shown by cargo |
| `.write_to(path)` | write the module somewhere else, each warning to stderr |
| `.generate()` / `.generate_async()` | the module as a `String`, each warning to stderr. `generate()` runs its own runtime, so call it from code that is not async |
| `.generate_with_warnings()` / `.generate_with_warnings_async()` | the module and its warnings, as a `Generated { code, warnings }` |

## Forced types

A `ForcedType` gives the columns it takes a Rust type of your choosing, as jOOQ's forced types
do for Java. It says two things: what the columns become, and which columns.

### What the columns become

| | the columns become | your type needs |
| --- | --- | --- |
| `ForcedType::kind(Kind::...)` | a type schemagen knows (below) | - |
| `ForcedType::converter("crate::money::Money")` | your type, made from the value the column would have without this forced type, and turned back into it to be written. The column keeps its SQL type | `TryFrom` that value (a `From` gives one), and `From<yours>` for that value |
| `ForcedType::new("crate::money::Cents").sql_type("BigInt")` | your type, which Diesel reads and writes itself. Without `.sql_type(...)`, its table gets only the struct: no Diesel table, no `TableRecord` | `ToSql` and `FromSql` for that SQL type on each of the four databases and on `ekbatan::MultiBackend` (the connection for all four), as `ekbatan::DbUuid` has them |

The kinds:

| kind | Rust type | fits |
| --- | --- | --- |
| `Kind::Instant` | `ekbatan::Instant` | a `TIMESTAMP`, `DATETIME` (UTC digits, unchanged) or `TIMESTAMPTZ` |
| `Kind::LocalDateTime` | `chrono::NaiveDateTime` | a zone-less `TIMESTAMP` or `DATETIME`: a wall-clock time, no zone meant |
| `Kind::Json` | `serde_json::Value` | a `JSON` or `JSONB` column; on MySQL, MariaDB and SQLite a text column too |
| `Kind::Uuid` | `ekbatan::DbUuid` | a `UUID` column; on MySQL, MariaDB and SQLite a text column (`CHAR(36)`) too |
| `Kind::Text` | `String` | a text column; on MySQL, MariaDB and SQLite a `UUID` or `JSON` column too, which they keep as text |

A kind of yours on a column it does not fit stops the build:

```
the forced type 1 (Kind::Json) takes things.meta, which is text: Kind::Json fits a JSON or JSONB column, and on MySQL, MariaDB and SQLite a text column only; narrow its include_expression or include_types
```

**A converter** is the usual way to put a type of your own in the record. The value it is made
from is what the column would be without it: what the next forced type that takes the column
gives (a built-in one too), or else the default mapping. So a converter on a `TIMESTAMP` column
is made from an `Instant`, one on a `CHAR(3)` from a `String`, one on a `DECIMAL` from a
`Decimal`. The REST examples make every `CHAR(3)` column the app's `Currency`:

```rust
// build.rs
.forced_type(ForcedType::converter("crate::currency::Currency").include_types(r"CHAR\(3\)"))
```

```rust
// src/currency.rs
pub struct Currency(pub String);

impl From<String> for Currency {
    fn from(code: String) -> Currency {
        Currency(code)
    }
}

impl From<Currency> for String {
    fn from(currency: Currency) -> String {
        currency.0
    }
}
```

- **It can refuse a value**: implement `TryFrom` instead of `From`, with an error that is a
  `std::error::Error` or a `String`. A row holding a refused value can't be read: the read fails
  with `Error::Database`, carrying your error's text.
- **`NULL` never reaches it**: a nullable column is an `Option` of your type.
- **A query compares the column's own values**, since the column keeps its SQL type:
  `wallets::currency.eq(String::from(currency))`, not the `Currency`. The same holds for the
  built-in kinds: a condition on an `Instant` column takes `instant.naive_utc()`.

The type is written into the module as given, so name it by a path that resolves from where the
module is included (`crate::...`). A type that does not convert fails to compile in the
generated module, naming it. A converter on a column that has no Rust type of its own (a MySQL
`TINYINT`) stops the build: there is nothing to convert from.

### Which columns

Each is a regular expression that must match the whole text:

| | matched against | letter case |
| --- | --- | --- |
| `.include_expression(...)` | the column's name, tried as `column`, `table.column` and `schema.table.column` | matters |
| `.include_types(...)` | the column's type, tried in each spelling (below) | doesn't matter |
| `.exclude_expression(...)` | as `include_expression`; a column it matches is left out | matters |
| `.exclude_types(...)` | as `include_types`; a column it matches is left out | doesn't matter |

`.nullability(Nullability::Null)` takes only columns that allow `NULL`;
`Nullability::NotNull` only those that don't. With both includes, both must match. At least one
include is needed: a forced type without one would take every column, and stops the build.

The schema in `schema.table.column` is the throwaway database's: `public` on PostgreSQL, `test`
on MySQL and MariaDB, `main` on SQLite.

**A type is tried in every spelling**: the database's own (PostgreSQL's `character varying(36)`,
MySQL's `bigint unsigned`, SQLite's as declared), each with and without its arguments, with
`(p,s)` and `(p, s)`, and the short names people write:

| column | spellings tried |
| --- | --- |
| PostgreSQL `VARCHAR(36)` | `CHARACTER VARYING(36)`, `CHARACTER VARYING`, `VARCHAR(36)`, `VARCHAR` |
| PostgreSQL `NUMERIC(19,4)` | `NUMERIC(19,4)`, `NUMERIC(19, 4)`, `NUMERIC` |
| PostgreSQL `TIMESTAMP(3)` | `TIMESTAMP(3) WITHOUT TIME ZONE`, `TIMESTAMP WITHOUT TIME ZONE`, `TIMESTAMP(3)`, `TIMESTAMP` |
| PostgreSQL `TIMESTAMPTZ` | `TIMESTAMP WITH TIME ZONE`, `TIMESTAMPTZ` |
| MySQL `INT` | `INT`, `INTEGER` |
| MariaDB `JSON` | `LONGTEXT`, `JSON` |
| SQLite `DECIMAL_TEXT(19,4)` | `DECIMAL_TEXT(19,4)`, `DECIMAL_TEXT(19, 4)`, `DECIMAL_TEXT` |

So `include_types(r"CHAR\(3\)")` takes a `CHAR(3)` on all four databases.

**The first forced type that takes a column wins**: yours in the order given, then the built-in
ones.

```rust
use ekbatan_schemagen::{ForcedType, Kind, Nullability, Schemagen};

Schemagen::new(ekbatan::Dialect::Postgres)
    .migrations("migrations")
    // every CHAR(3) is a currency
    .forced_type(ForcedType::converter("crate::currency::Currency").include_types(r"CHAR\(3\)"))
    // a wall-clock time, not a moment
    .forced_type(ForcedType::kind(Kind::LocalDateTime).include_expression(r"alarms\.rings_at"))
    // an optional note, on any table
    .forced_type(
        ForcedType::converter("crate::note::Note")
            .include_expression(".*_note")
            .nullability(Nullability::Null),
    )
    .write_for_build()
    .expect("schema generated from the migrations");
```

### Mistakes

**A bad forced type stops the build before any database starts**, naming it by its place among
yours and what it gives:

```
the forced type 2 (converter crate::money::Money) has a bad include_types "(": ...
```

**A forced type of yours that takes no column** is not an error, but cargo shows a warning:

```
warning: my-service@0.1.0: the forced type 3 (Kind::Text) took no column: check its patterns against the columns, or mark it .ignore_unused()
```

`.ignore_unused()` on it says that is meant: a forced type for another database, or for tables
still to come.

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
