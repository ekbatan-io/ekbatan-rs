# schemagen: forced types as Java's and Python's

The user's request of 2026-12-19: "i want the rust to be as powerful as java and python", about
schemagen's forced types. Each row is one thing Java (jOOQ 3.21.9's `forcedTypes`, Ekbatan
Java's converters and the recipes in `ekbatan/docs/database/jooq-codegen.md`) or Python
(ekbatan-py's schemagen: `website/src/pages/reference/schemagen.mdx`, its `src/`, its tests) can
say, with where Rust stood and what was done. Judgement calls go to DECISIONS-TO-REVIEW.md
("schemagen: forced types").

Sources read: jOOQ 3.21.9 `AbstractDatabase.getConfiguredForcedType`, `matches`,
`DefaultDataTypeDefinition.getMatchNames`, `AbstractDefinition.getPartiallyQualifiedNames`,
`GenerationTool` (unused elements); Python's `_config.py` (`ForcedType`, `DEFAULT_FORCED_TYPES`),
`_types.py` (`type_names`, `resolve`), `_render.py` (`column_type`, `_time_kind_fits`),
`_reflect.py` (`_raw_types`, `_mariadb_checks`).

## Steps

| step | what | status |
| --- | --- | --- |
| S0 | this ledger | done |
| S1 | matching: rows A1-A13 | done (`ekbatan-schemagen/src/forced.rs`) |
| S2 | what a column becomes: kinds, converter (rows B1-B3) | done (`lib.rs`: `Mapping`, `kind_mapping`, `mapping`) |
| S3 | the built-ins and their switch (rows C1-C7) | done (`forced::built_ins`, `default_forced_types`) |
| S4 | the unused warning (row D1) | done (`Generated::warnings`, `cargo:warning=` from build.rs) |
| S5 | tests: unit (no database), integration on the four databases, mutation checks | done: rows E1, E2, E4; the generated impls carry the clippy allows their shape needs, and clippy `-D warnings` is clean on the crates that include a schema |
| S6 | the twin check against Python's schemagen (scripts/schemagen-twins) | done: row E3 |
| S7 | wallet-example and ekbatan-rs-examples on the new defaults | done: records hold `Instant`, no `.and_utc()`/`.naive_utc()` in the repositories; the REST examples' `Currency` is a converter (two `From` impls, no Diesel code); all 16 examples compile with their tests; `sync-examples.py --check` clean |
| S8 | docs/reference/schemagen.md and its website twin, DECISIONS-TO-REVIEW.md | done: the forced types, the built-ins, the default mapping and the warnings in the reference; the repository, multi-database, first-action and production pages and the home page on records holding `Instant`; the website builds, its checks and `check-twins.py` pass |
| S9 | full `cargo test --no-fail-fast`, clippy, fmt; commits from EKB-0183, not pushed | done: `cargo test --no-fail-fast` on every default member, 1,204 passed and none failed (wallet-example's 156 in a run of its own); one example per database run (`axum-wallet-rest-pg`, `-mysql`, `-async-mariadb`, `-async-sqlite`: 16 passed); `cargo clippy --workspace --all-targets -- -D warnings` and `-p ekbatan --no-default-features` clean; `cargo fmt --all --check` clean. Commits EKB-0183 (code, tests, examples) and EKB-0184 (docs), not pushed |

## A. Which columns a forced type takes

| row | capability | Java (jOOQ) | Python | Rust before | Rust now |
| --- | --- | --- | --- | --- | --- |
| A1 | `include_expression` tried as `column`, `table.column`, `schema.table.column` | yes (`regexMatchesPartialQualification`, default on; catalog too) | yes | `table.column` only: a bare `note` matched nothing, silently | yes |
| A2 | expressions: case matters | yes | yes | ignored case | yes (breaking: Rust ignored case before) |
| A3 | `include_types` over every spelling: the database's own, with and without arguments, `(p,s)` and `(p, s)`, short names `TIMESTAMP`, `TIMESTAMPTZ`, `TIMETZ`, `VARCHAR`, `CHAR` | `getMatchNames`: the type, `(len)`, `(p)`, `(p,s)`, `(p, s)` | `type_names`: the database's, SQLAlchemy's, each with and without arguments, short names | one spelling; on PostgreSQL `data_type`, which has no length (`character`, `numeric`) | yes: PostgreSQL's `format_type`, MySQL's/MariaDB's `COLUMN_TYPE`, SQLite's declared type, each in Python's forms plus jOOQ's `(p, s)` |
| A4 | types: case ignored | no (patterns use `(?i:...)`) | yes | yes | yes |
| A5 | `exclude_expression` | yes | yes | no | yes |
| A6 | `exclude_types` | yes | yes | no | yes |
| A7 | `nullability`: all, null, not null | yes | yes | no | yes (`Nullability`) |
| A8 | at least one include | no (none matches every column) | yes, refused | none matched every column | yes, refused naming the rule |
| A9 | the first that matches wins | yes (#5885) | yes | yes | yes |
| A10 | yours before the built-ins | yes (built-ins added after) | yes | no built-ins | yes |
| A11 | a bad rule fails before any database starts, naming it: bad pattern, no include, empty text | bad pattern fails at codegen | yes | a bad pattern panicked when the rule was built, unnamed | yes: checked before the database starts, named `the forced type N (what)` |
| A12 | a kind on a column it can't hold is refused, naming rule and column | no | time kinds | no kinds | yes, every kind (a built-in one that doesn't fit is skipped) |
| A13 | patterns match the whole text | yes | yes | yes | yes |
| A14 | `priority` | yes (3.19) | no | no | not taken: the order is the priority, as in Python |
| A15 | `objectType` (attributes, parameters, sequences) | yes | no | n/a | n/a: Rust reads table columns only |
| A16 | `includeSql` / `excludeSql` (a query naming the columns) | yes | no | no | not taken, as Python |
| A17 | `regexFlags` (jOOQ's default: COMMENTS, so spaces in a pattern are ignored) | yes | no | no | not taken: plain patterns, as Python |

## B. What a column becomes

| row | capability | Java (jOOQ) | Python | Rust before | Rust now |
| --- | --- | --- | --- | --- | --- |
| B1 | your type with its own database binding | `userType` + `binding` | `sqlalchemy-type`, `name` = a SQLAlchemy type | `ForcedType::new(type).sql_type(diesel_sql_type)` | kept; round-trips on the four (`crate::Label` in schemagen-roundtrip) |
| B2 | a converter: your type made from the column's own value; the column keeps its type; `NULL` never reaches it; it wraps the next matching non-converter rule, else the default mapping | `userType` + `converter` | `converter` (`from_db`, `to_db`) | no | yes: `ForcedType::converter`, reading with `TryFrom`, writing with `Into`; round-trips on the four over a `String` (one refusing values: the read fails with `Error::Database` and the converter's text), a `Decimal`, the built-in `Instant` and JSON `Value`, nullable columns |
| B3 | named kinds | `name` (an `SQLDataType`) | `name`: `Instant`, `LocalDateTime`, `OffsetDateTime`, `uuid_column`, `json_column`, `timestamp_column` | no | yes: `Kind::{Instant, LocalDateTime, Json, Uuid, Text}`; one of yours on a column it can't hold stops the build naming both |
| B4 | an offset-carrying time (`OffsetDateTime`) | default for `TIMESTAMPTZ` | a kind | no | not taken: a `TIMESTAMPTZ` is an `Instant` (DECISIONS: D-TZ) |
| B5 | `enumConverter`, `jsonConverter`, `lambdaConverter`, `autoConverter` | yes | no (a converter does it) | no | not taken, as Python: a converter does each (an enum: `TryFrom<String>`; a JSON type: a converter over the built-in `Value`, as `Details` in schemagen-roundtrip) |
| B6 | `generator`, audit columns, `hidden`, `visibilityModifier` | yes (some commercial only) | no | no | n/a |

## C. Ekbatan's built-in forced types (on unless turned off)

| row | columns | Java (each recipe) | Python | Rust before | Rust now |
| --- | --- | --- | --- | --- | --- |
| C1 | zone-less `TIMESTAMP` / `DATETIME` | `Instant` + `InstantConverter` | `Instant` (`timestamp_column()`) | `NaiveDateTime`, converted by hand in every repository | `ekbatan::Instant`, the digits unchanged |
| C2 | PostgreSQL `TIMESTAMPTZ` | `OffsetDateTime` (jOOQ's default) | `OffsetDateTime` | `DbInstant` (default mapping) | `ekbatan::Instant` (D-TZ) |
| C3 | PostgreSQL `JSONB` | `ObjectNode` + `JSONBObjectNodeConverter` | `json_column()` | refused: no Rust type | `serde_json::Value` (as `ekbatan::serde_json`); the default mapping, built-ins off, is `DbJson` |
| C4 | MySQL, MariaDB, SQLite `JSON` | `ObjectNode` (MariaDB: by column name, its JSON is `LONGTEXT`) | `json_column()` (MariaDB's found by its `json_valid` check) | refused (MySQL, SQLite); MariaDB's a `String` | `serde_json::Value`; MariaDB's found by its `json_valid` check, as Python |
| C5 | `CHAR(36)` named `id` or `*_id` (MySQL, MariaDB, SQLite) | `UUID` + `UuidStringConverter`, in each MySQL build | none: a rule of your own | `DbUuid`, in the default mapping (no way out) | a built-in now: on by default as before, and a rule of yours or the switch overrides it (DECISIONS) |
| C6 | `UUID` | jOOQ's default `UUID` | `uuid_column()` | `DbUuid` (default mapping) | `DbUuid` by the default mapping: a built-in would give the same type |
| C7 | the switch | each build lists its own | `default-forced-types = false` | n/a | `.default_forced_types(false)`; a model's table that loses its `TableRecord` by it says so (D2) |

## D. A rule that takes no column

| row | capability | Java (jOOQ) | Python | Rust before | Rust now |
| --- | --- | --- | --- | --- | --- |
| D1 | said, not silent | logged ("Unused configuration elements encountered"); `ignoreUnused` per rule; `onUnused` | silent | silent | a warning per rule of yours, `.ignore_unused()` per rule; built-ins never. From build.rs cargo shows it (`warning: schemagen-roundtrip@0.0.0: the forced type 10 (Kind::Text) took no column: ...`, seen on a run) |
| D2 | a table with `id`, `version`, `state` that can't have a `TableRecord` | n/a | n/a | the impl was written and failed to compile | a warning naming the column, and no impl |

## E. Tests

| row | what | status |
| --- | --- | --- |
| E1 | unit tests, no database: Python's matching tests and jOOQ's rules, ported | done: 13 in `forced.rs`: 12 port Python's tests, each naming the one it ports; 1 checks Rust's own CHAR(36) built-in |
| E2 | integration, PostgreSQL, MySQL, MariaDB, SQLite: built-ins, kinds, converters; generated code that compiles and round-trips on `MultiBackend` | done: `tests/forced_types.rs` (9), `tests/generate.rs` (6), `schemagen-roundtrip` (6: insert, find, conditions, `sql_query` by name, update, bulk update with `NULL`s, the `RETURNING` forms, a refused value) |
| E3 | the twin check: the same migrations and rules through Python's schemagen and Rust's | done: `scripts/schemagen-twins/run.sh` (Python's side through `python -m ekbatan.schemagen`, as a project runs it), 3 scenarios on the four databases, 195 columns the same but the 7 listed differences (CHAR(36) ids, TIMESTAMPTZ); with `INT` no longer spelled `INTEGER` it fails on MySQL, MariaDB and SQLite. Run by hand: it needs ekbatan-py beside this repository and uv, so it has no CI workflow |
| E4 | mutation checks of the key rules | done: 10 of 10 caught - names without `schema.table.column`; built-ins first; a converter always over the default mapping; built-ins warning when unused; no `(p, s)`; MariaDB's JSON not found; rules checked after the database starts; a misfit kind of yours skipped; `exclude_expression` ignored; `nullability` ignored |

## F. Found on the way

| row | what | fix |
| --- | --- | --- |
| F1 | MySQL 8.4 cut the fractions of a second off every `DATETIME(6)` and `TIME(6)` value in Ekbatan's bulk UPDATE (`UPDATE t JOIN (SELECT ? AS c ... UNION ALL ...)`) once one row's value was `NULL`; `DECIMAL`, `DOUBLE`, text and MariaDB were fine. Found by schemagen-roundtrip's bulk update on MySQL; there before this work | `update_all_sql` writes such a value as `CAST(? AS DATETIME(6))` / `CAST(? AS TIME(6))` on MySQL and MariaDB, the generated `TableRecord` naming those columns; unit test `mysql_s_bulk_update_casts_the_values_it_is_told_to`, and the round trip passes on MySQL |
