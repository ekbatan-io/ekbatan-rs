# schemagen: completeness against jOOQ

Asked on 2026-12-31 (item 4 of the Rust-vs-Python audit): Rust's schemagen was never checked for
completeness the way ekbatan-py's was in October (`ekbatan-py/docs/SCHEMAGEN-COMPLETENESS-LEDGER.md`,
EKB-0427 to EKB-0463). The bar is what jOOQ's generated code gives a Java user, in the shape
Python settled on in its EKB-0603 ("schema.py carries what Java's carries"). The user's words for
Python's pass: "we don't want to limit the capabilities of the framework users".

Rust's schemagen writes Diesel code that queries run on; it builds no database from the module
(Python's `create_all` job), so what only rebuilding a database needs - indexes, checks,
defaults, partitioning, table options, collations, sequence options - is n/a here unless the
generated code needs it. Judgement calls: [DECISIONS-TO-REVIEW.md](DECISIONS-TO-REVIEW.md),
"schemagen: completeness (EKB-0293-)".

States: `ok` (measured right before any change), `fixed` (was missing or wrong, now right,
commit named), `n/a` (nothing for the generated code to carry, reason given), `proposal` (a
bigger addition written up for the user at the end, not built).

## How each row is measured

- **Before**: the migrations of a case through the schemagen of HEAD `3836f6b`, then the module
  compiled (a scratch crate with ekbatan's Diesel features); the catalog's own words read with
  `psql` where the mapping depends on them.
- **After**: `schemagen-completeness`, a crate whose `build.rs` generates a module from each of
  the four databases with an awkward schema applied (`migrations/<database>/V0001__awkward.sql`),
  compiles them all, and whose tests write and read back values of every type through the
  generated code on the database it belongs to (Python's "data round trip"): `insert`,
  `find_by_id`, `update`, `update_all`, and on PostgreSQL and MariaDB the `_returning` forms,
  each read compared with what was written. The names, keys, views, generated columns and joins
  are used the same way. The `ekbatan-schemagen` tests check what generation says; its unit tests
  the naming rules.

## The rows

### Column types

| # | feature | jOOQ | Python | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- | --- | --- |
| T1 | PG numeric family (smallint..bigint, numeric, real, double); `money` | yes | ok | numbers ok; `money` stops the build | yes | fixed (EKB-0293): `money` is a `String` in PostgreSQL's text for it (`$1,234.56`) |
| T2 | PG serial / bigserial / smallserial | yes | ok | ok (integer types) | yes | ok |
| T4 | PG char/varchar/text, lengths | yes | ok | ok | yes | ok |
| T5 | PG bytea, bool, uuid, json, jsonb; inet, cidr, macaddr(8), interval, oid, regclass, citext, hstore, ranges, multiranges | yes | ok | first five ok; every other one stops the build (`citext`, `hstore` as "USER-DEFINED") | yes | fixed (EKB-0293): each other one a `String` in its text; an `inet` reads with its mask in full (`::1` comes back `::1/128`, the same address), as PostgreSQL's cast to text writes it |
| T6 | PG bit(n), varbit | yes | ok | stops the build | yes | fixed (EKB-0293): `String` (`0101`) |
| T7 | PG xml, tsvector, tsquery, jsonpath | yes | fixed | stops the build | yes | fixed (EKB-0293): `String` |
| T8 | PG geometric (point, line, lseg, box, path, polygon, circle), pg_lsn, txid_snapshot | yes (Object) | ok | stops the build | low | fixed (EKB-0293): `String` |
| T9 | PG arrays, 1-D, of any type, enum arrays too | yes | ok | stops the build, the message says "ARRAY" | yes | fixed (EKB-0293) as text: `String` in PostgreSQL's array text (`{1,2}`), enum, uuid, numeric arrays and a domain over an array too; a `Vec` is proposal P1 |
| T10 | PG multi-dimensional arrays | yes | fixed | stops the build ("ARRAY") | yes | fixed (EKB-0293): `String` (`{{1,2},{3,4}}`) |
| T12 | PG enum | yes: a Java enum | ok (`Literal[...]`) | stops the build, the message says "USER-DEFINED"; `Kind::Text` on it is refused | yes | fixed (EKB-0293) as text: a `String`, written cast to the enum; `Kind::Text` takes it; a Rust enum is proposal P1 |
| T13 | PG domain | yes | fixed | a domain over a type in the table takes its base type (`posint` over integer: `i32`); a domain over a domain not measured | yes | fixed (EKB-0293): the type at the bottom of the domains (`small_posint` over `posint`: `i32`), NOT NULL when any of them is |
| T14 | PG composite type column | yes | noted | stops the build ("USER-DEFINED") | rare | fixed (EKB-0293) as text: `String` (`("Main St",Tehran)`); a struct is proposal P1 |
| T15 | PG extension types (citext, hstore) | yes | noted | stop the build ("USER-DEFINED") | yes | fixed (EKB-0293): `String` |
| T16 | MySQL ints: every size, unsigned, bool/tinyint(1) | yes | ok | `tinyint`, `mediumint` and every unsigned one stop the build; `int unsigned` with the generic message, as MySQL 8 writes `int unsigned` with no `(n)` and the unsigned branch is never reached | yes | fixed (EKB-0293): the smallest type every database shares that holds each value: `tinyint` and `tinyint unsigned` `i16`, `smallint unsigned`, `mediumint` and `mediumint unsigned` `i32`, `int unsigned` `i64`, `bigint unsigned` a `Decimal` (read from MySQL's whole number, up to 18446744073709551615); `tinyint(1)` stays `bool` |
| T17 | MySQL ZEROFILL (implies unsigned) | yes | fixed | stops the build | low | fixed (EKB-0293): as its unsigned type (`int zerofill`: `i64`); the zeros are MySQL's display only |
| T18 | MySQL decimal, float, double, double(m,d), bit(n), year, enum, set | yes | ok | decimal, float, double, enum ok; `bit`, `year`, `set` stop the build | yes | fixed (EKB-0293): `bit(1)` `bool` (jOOQ's `Boolean`), `bit(n)` its bytes, `year` `i16`, `set` `String` (`a,c`) |
| T19 | MySQL char/varchar/text sizes, binary/varbinary, blobs | yes | ok | ok | yes | ok |
| T20 | MySQL spatial (geometry, point, linestring, polygon, multi*, collections) | yes (Object) | fixed (`bytes`) | stops the build | low | fixed (EKB-0293): `Vec<u8>` as MySQL keeps it (the SRID's 4 bytes, then the well-known binary), read cast to binary as diesel-async reads no GEOMETRY |
| T22 | MariaDB uuid, inet4, inet6, json, vector | yes | fixed | uuid, json ok; `inet4`, `inet6`, `vector` stop the build | yes | fixed (EKB-0293): `inet4`, `inet6` `String`; `vector` `Vec<u8>` (4 bytes a float, as MariaDB keeps it) |
| T23 | SQLite affinities: any declared type (`TINYINT`, `INT8`, `UNSIGNED BIG INT`, `VARCHAR2`, `FLOAT8`, `MEDIUMBLOB`, ...) | yes | ok | a type outside a fixed list of names stops the build | yes | fixed (EKB-0293): the named list first (`BOOLEAN`, `DATE`, `DECIMAL_TEXT`, ...), then SQLite's own affinity rule: a type holding `INT` `i64`; `CHAR`, `CLOB`, `TEXT` `String`; `BLOB` bytes; `REAL`, `FLOA`, `DOUB` `f64`; anything else (`MONEY`, `DATETIME2`) `String` |
| T24 | SQLite column with no declared type | yes | fixed | stops the build | low | fixed (EKB-0293): `String` |
| T26 | PG `time with time zone`, `"char"`, `name` | yes | fixed | stop the build | low | fixed (EKB-0293): `String` |

### Columns

| # | feature | jOOQ | Python | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | nullability | yes | ok | ok | yes | ok |
| C2 | server defaults, C4/C5 sequence defaults, C8/C9 `AUTO_INCREMENT`, C10/C11 SQLite rowid keys | yes | ok | nothing written: Diesel's `table!` has no place for a default, and the database fills what is left out | - | n/a: nothing for the Diesel code to carry; the ready-made `insert` writes every column, as Java's repository does |
| C6 | identity columns | yes | ok | a `GENERATED ALWAYS AS IDENTITY` column is written by the generated INSERT and UPDATE like any other | yes | fixed (EKB-0293): an `ALWAYS` identity column is read, never written; a `BY DEFAULT` one and MySQL's `AUTO_INCREMENT` take the value given, as the database lets them |
| C12 | generated (computed) columns | yes (read-only) | ok | PG, MySQL, MariaDB: written by the generated INSERT and UPDATE, which the database refuses; SQLite: left out of the module with no word (`pragma_table_info` hides them) | yes | fixed (EKB-0293): read, never written, on all four (stored and virtual); SQLite's read with `pragma_table_xinfo`; a model table whose `id`, `version` or `state` the database fills gets no `TableRecord`, with a warning |
| C13 | column and table comments | yes (Javadoc) | ok | not carried | low | fixed (EKB-0293): doc comments on the record, its fields and the `table!` |
| C14 | MySQL/MariaDB `INVISIBLE` columns | n/a | noted | not measured | rare | ok: in the module and named in every statement; round trip on MySQL and MariaDB |

### Keys

| # | feature | jOOQ | Python | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- | --- | --- |
| K1 | the primary key, composite too | yes (Keys) | ok | the `table!`'s key is `id` when there is one, else the first column: `pk_code (name TEXT, code PRIMARY KEY)` declares `name`, a composite key declares its first column only, so Diesel's `find()` looks up the wrong column with no error | yes | fixed (EKB-0293): the primary key, composite too (`find((1, 2))`); a table or view with none keeps `id`, else its first column, as Diesel needs one |
| K7 | foreign keys | yes (`onKey()`) | ok | not carried: no `joinable!`, so a Diesel join needs its `ON` written out | yes | fixed (EKB-0293): a `joinable!` for each one-column key onto the other table's one-column primary key of the same type, so `children::table.inner_join(parents::table)` works; left out, as Diesel can't say them: a key of several columns, a table's key to itself (Diesel's `alias!`), a second key between the same two tables (one join per pair) |
| K2-K6, K8-K21 | unique keys, checks, indexes and their details | yes | ok/fixed | not carried | - | n/a: nothing for the Diesel code to carry (Python's carry them for `create_all`) |

### Tables and other objects

| # | feature | jOOQ | Python | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- | --- | --- |
| O1 | tables in another schema | yes | ok (`schemas`) | left out with no word (`other.things`) | yes | proposal P2 |
| O2 | odd names: quoted, mixed case, reserved words, spaces, dashes, unicode, emoji, 63 characters | yes | ok | see N1, N2 | yes | fixed (EKB-0293): see N1, N2 |
| O3 | views | yes (as tables) | ok | left out with no word on PG, MySQL, MariaDB and SQLite | yes | fixed (EKB-0293, EKB-0296): a record and a `table!` to read them with, no `TableRecord`, no warning; a view's column has its table's type (a decimal, uuid, JSON and bytes column, measured on all four), but on MariaDB a view's JSON column is a `String`, as MariaDB marks JSON by a check on its table only (`Kind::Json` on the view's column makes it JSON); SQLite's catalog is read with ekbatan's `decimal` collation registered, without which a view reading a `COLLATE decimal` column stopped the build (EKB-0296, a regression of EKB-0293) |
| O4 | PG materialized views | yes (as tables) | fixed | left out with no word | yes | fixed (EKB-0293): as views |
| O5 | PG partitioned table and its partitions | parent and partitions as tables | as tables (EKB-0603) | parent and each partition as a table | yes | ok (read from `pg_catalog` now, the same result) |
| O11 | sequences | yes | fixed | not carried | - | n/a: Diesel has no sequence object; `nextval` is `diesel::dsl::sql` |
| O12 | routines | yes | noted | not carried | some | proposal P3 |
| O13 | triggers, MySQL events | no | noted | not carried | - | n/a: jOOQ doesn't either |

### Naming

| # | feature | jOOQ | Python | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- | --- | --- |
| N1 | a table's module and record names: keywords, a leading digit, spaces, letter case | yes | ok | the table's name is the module's as it is: `"type"`, `"2fa"`, `"Order Items"` don't compile; `"Wallets"` and `wallets` both make `WalletsRecord` | yes | fixed (EKB-0293): modules in snake case (`r#type`, `_2fa`, `order_items`), a repeat numbered (`Wallets` beside `wallets`: `wallets_2`, `Wallets2Record`), a record `T` before a leading digit (`T2faRecord`), `diesel` made `diesel_table` (a module of the crate's name hides it from Diesel's derives); a table named `table` gets `TableRecord`, the name of ekbatan's trait: the generated code names the trait by its path, a user importing both renames one |
| N2 | column names: keywords, `self`/`Self`/`crate`/`super`, a leading digit, letter case, spaces, unicode, emoji, `_` | yes | ok | don't compile: `r#self`, `r#crate`, `r#super`; `final`, `try`, `box`, `do`, `yield`, `macro`, `abstract`, `virtual` (missing from the keyword list); `2fa`; `Name` and `name`, `a b` and `a_b` (the same field twice); `😀` and `_` (an empty name) | yes | fixed (EKB-0293): Python's rule (other characters `_`, names that needed no change keep theirs, repeats numbered: `Name` `name_2`), every keyword raw (`r#final`) or with `_` where Rust has no raw form (`self_`), `_2fa`, `column` for a name with no letter left, `_column` after one Diesel's `table!` takes (`table_column`, `odd_columns_column`); each keeps its SQL name |
| N3 | forced types | yes | ok | ok: SCHEMAGEN-FORCED-TYPES-LEDGER.md | yes | ok |
| N4 | includes / excludes | yes | ok | ok (tables only) | yes | ok (views too) |
| N5 | synthetic keys | yes | n/a | not supported | - | n/a: as Python |
| N6 | typed records: a value of each type written and read back | yes | fixed | only the shared types (schemagen-roundtrip) | yes | fixed (EKB-0293): `schemagen-completeness`, every type above on its database |

### Rust's own

| # | feature | Rust before (measured) | needed | action |
| --- | --- | --- | --- | --- |
| X1 | a table of more than 32 columns (ekbatan turns on Diesel's `32-column-tables`) | Diesel's own error: "`wide` contains 40 columns, which is more than the supported maximum number of columns. Try enabling a crate level feature" | yes | fixed (EKB-0293): a warning names the table and the feature to turn on (`64-column-tables`); with it the 40-column module compiled (scratch crate); not in CI, so the workspace's features stay as they are |
| X2 | the stop message names PostgreSQL's catalog words, not the type (`USER-DEFINED`, `ARRAY`) | yes | yes | fixed (EKB-0293): no column stops the build now; SQLite's `DECIMAL` without `COLLATE decimal` still does, on purpose, with its own message |
| X3 | a column named like its table (Diesel's `table!`) | Diesel refuses it: "column `x` cannot be named the same as it's table" | yes | fixed (EKB-0293): `{name}_column` |
| X4 | the bulk statements' quoting of a name holding a quote character | `"a"b"` written as is; `NamedRow::get(row, "say "hi"")` didn't compile | low | fixed (EKB-0293): the quote doubled; names written as Rust literals |
| X5 | `Kind::Text` on a column of a type schemagen has no Rust type for | refused | yes | fixed (EKB-0293): takes it |
| X6 | MySQL/MariaDB catalog: tables whose names differ only in letter case | `Wallets` and `wallets` mixed their columns (information_schema compares names ignoring case); a bug before this pass | yes | fixed (EKB-0293): compared byte for byte |
| X7 | MySQL's `update_all` of a bytes column | its `SELECT ? ... UNION ALL` reads bound bytes as text, refusing bytes that aren't UTF-8 ("Incorrect string value: '\xFF'") | yes | fixed (EKB-0293): cast to `BINARY` |
| X8 | MySQL's `update_all` of a `bool` in `BIT(1)` | the bool arrives as the text `'1'`, eight bits ("Data too long") | yes | fixed (EKB-0293): cast to `SIGNED` |
| X9 | MariaDB's `VECTOR` written through Diesel | the connection sends bytes as text, which `VECTOR` refuses ("Incorrect vector value") | yes | fixed (EKB-0293): the generated code writes bytes through `ekbatan::DbBytes`, cast to `BINARY` on MySQL and MariaDB |
| X10 | a hand-written query reading a kept-as-text column (PG) or a spatial one (MySQL/MariaDB) without the cast | - | - | n/a, documented: PostgreSQL's comes in binary and `DbOtherSql` stops with a message naming the way out (`Record::as_select()`, `DbAsText`); diesel-async panics on a spatial column ("Hit an unsupported type: MYSQL_TYPE_GEOMETRY"), so the docs say to read it through `DbAsBytes` |

## Proposals (not built)

- **P1 - PostgreSQL's own types as Rust types.** Arrays as `Vec<T>`, enums as a generated Rust
  enum, composites as a struct, ranges as Diesel's `Range` (T9, T12, T14). jOOQ gives a Java
  user these; Rust's schemagen gives their text, which works everywhere (read, write, compare
  through `DbCast`) but leaves the parsing to the user. Each needs a SQL type every backend of
  `ekbatan::MultiBackend` implements, so a PostgreSQL-only type can't pass through Diesel's
  `MultiConnection` as it is; a typed wrapper per kind (as `DbJson` is) would do it. Worth it
  for arrays and enums first.
- **P2 - tables in other schemas (O1)**: a `.schemas([...])` setting, as Python's `schemas`; the
  `table!` takes `schema.table`, the bulk statements need the schema quoted, and two tables of
  one name in two schemas need numbered modules.
- **P3 - routines (O12)**: a Diesel `define_sql_function!` per function, as jOOQ's `Routines`.
