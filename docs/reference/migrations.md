# Migrations

Plain SQL files with Flyway's names, run by the app on every shard by Flyway 13.10.3's rules: its history table, its checks, `repair`, `baseline`, `info` and its lock.

Migrations are **plain SQL files** with a version in their name, such as
`V0003__wallets.sql`. They run in version order, on every database - every shard - when the
application starts.

The migrator does what Flyway 13.10.3 does - the Flyway that Ekbatan for Java uses - with no
separate tool to install: the same file names, the same history table
(`flyway_schema_history`), the same checks, the same `repair`, `baseline`, `validate` and `info`,
the same lock and the same log lines. It runs on the app's own connections, made from the same
`DataSourceConfig`. Around Flyway it adds what Ekbatan for Java's `FlywayMigrator` adds: one
target per shard, and a run that stops at the first failing shard and says which ones were
already done.

So migration files written for Ekbatan for Java copy over as they are, and a database Flyway
migrated is carried on here, and the other way round. Every Flyway behaviour, and whether it is
the same here, is listed in the repository's `docs/FLYWAY-LEDGER.md`; what is left out is at the
end of this page.

## One call, every shard

```rust
use ekbatan::migration::Migrator;

Migrator::builder()
    .with_sharding_config(&layout)
    .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
    .migrate()
    .await?;
```

`layout` is your `ShardingConfig` - see [Sharding](/reference/sharding/#the-layout). Each
shard's `primary_config` is migrated. Its replica follows it, and any other named config on the
member is another pool onto the same database.

`migrate()` is async only. From blocking code, run it with `block_on`:

```rust
ekbatan::blocking::block_on(Migrator::builder().with_sharding_config(&layout).migrate())?;
```

Shards go **one at a time, in the configured order**. The run stops at the first failure, and
logs at `ERROR` which shard failed **and which were already migrated**:

```
Migrating mexico/mexico (1:0) failed
Stopped at mexico/mexico (1:0); already migrated: [global/global]
```

The error itself is `Error::Migration { target, source }`, where `target` names the shard the
same way. Half a migrated cluster is a state someone has to reason about, and the database's own
error names only a connection. `source` says what went wrong, in Flyway's words:

| `MigrationError` | meaning |
| --- | --- |
| `Validate { error, problems }` | the files and the database's history disagree, so **nothing ran**; `problems` has one entry per migration - see [Checked before anything runs](#checked-before-anything-runs) |
| `Failed { version, description, rolled_back, message }` | a file's SQL failed - see [When a migration fails](#when-a-migration-fails) |
| `Other(message)` | anything else Flyway refuses or fails at: the lock, the history table, a setting |

A database that can't be reached is `Error::Pool`, as for the app's own connections, and does not
name the target. `Error::Migration` prints as `<target>: <what went wrong>`.

`migrate()` returns one `MigrationResult` per target:

| field | |
| --- | --- |
| `target` | the target |
| `initial_schema_version` | the schema's version before the run; `None` for an empty schema |
| `target_schema_version` | the last version this run applied; `None` when it applied no versioned migration |
| `migrations` | what this run applied, in order: each one's `version` (as written; empty for a repeatable migration), `description`, `script` and `execution_time` (milliseconds) |
| `migrations_executed` | how many |

### Targets

| call | migrates |
| --- | --- |
| `.with_sharding_config(&layout)` | every shard's `primary_config`, named `<group name>/<member name>` (`member-<n>` when the member has no name) |
| `.with_data_source(config)` | one database, as the default shard, named `default` |
| `.with_target(Migrator::target(shard, config))` | one database, as that shard, named `shard-<group>-<member>` |
| `.with_target(Migrator::named_target(shard, "name", config))` | the same, with your name |
| `.with_targets(targets)` | several - for example `Migrator::targets(&layout)` filtered to some shards |
| `Migrator::migrate(&config, ["migrations"])` | a shortcut: one database, one call |

A builder with no target is refused. `validate()`, `repair()`, `baseline()` and `info()` take the
same targets.

### Locations

`.locations([...])` replaces the default location, the `migrations` folder in the current
directory (Flyway's is `db/migration` on the classpath, which a Rust program doesn't have); given
none, it is the default again, as in Java's `FlywayMigrator`. A location is a folder path, read
when the command runs, or files built into the binary with `embed_migrations!`:

```rust
use ekbatan::embed_migrations;

Migrator::builder()
    .with_sharding_config(&layout)
    .locations([embed_migrations!("migrations")])
    .migrate()
    .await?;
```

`embed_migrations!("migrations")` reads the folder at **build time**, relative to the crate's
`Cargo.toml`, and puts every `*.sql` and `*.sql.conf` file into the binary, its subfolders'
included. So the service ships without a migrations folder beside it.

A file **changed** is picked up on the next build. A file **added** is picked up only if Cargo is
told to watch the folder - a macro can't ask for that itself - with a line in the crate's
`build.rs`:

```rust
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
```

Without it, the binary is built without the new file and starts as if it weren't there. A
`build.rs` that runs [schemagen](/reference/schemagen/) on the same folder already prints this
line.

Each location's subfolders are read too, except hidden ones (a name starting with `.`). Several
locations are applied together, in one version order. A folder that doesn't exist is skipped
with an `ERROR` line, as Flyway does; `.fail_on_missing_locations(true)` refuses it instead.

## The files

```
migrations/
  V0001__eventlog.sql
  V0002__scheduled_tasks.sql
  V0003__wallets.sql
  V0003.1__wallet_index.sql
  V0003.1__wallet_index.sql.conf     (optional, see below)
  R__wallet_totals.sql                (a repeatable migration, see below)
```

- **`V<version>__<description>.sql`**. The version is numbers with dots between them: `3`,
  `0003`, `1.2`, `2026.12.13`. An underscore in it reads as a dot (`V1_2__x.sql` is version
  `1.2`). Leading zeros don't count, so `V0003` and `V3` are the same version, and neither do
  trailing zeros after a dot (`1.0` is `1`). Files run in the order of their versions, part by
  part, so `V10` runs after `V2` and `V1.10` after `V1.9`. The version is recorded as the file
  writes it (`0003`).
- The **description** is the part after `__`, with `_` read as a space.
- **`R__<description>.sql`** is a [repeatable migration](#repeatable-migrations).
- **`B<version>__<description>.sql`** is a baseline migration: on a database with nothing applied
  yet, the newest one runs in place of every numbered file up to its version.
- `.sql` may be in any case (`.SQL`); `V`, `R` and `B` must be capitals.
- **Several statements per file** are fine - see [How a file is run](#how-a-file-is-run).
- **The text is UTF-8.** A file that isn't is refused, naming the file.

A `.sql` file whose name isn't a migration's - `v1__x.sql`, `V__x.sql` (no version), `R1__x.sql`
(a repeatable migration with a version) - is **skipped**, with an `INFO` line saying how many were
skipped and why, as Flyway does. To refuse such files instead, set
`.validate_migration_naming(true)`. A Flyway callback (`beforeMigrate.sql`) is refused, naming the
file: callbacks are not supported. Files that don't end in
`.sql` are left alone, so a `README` beside them is fine.

Two files with the same version, or two repeatable files with the same description, are refused
before any file runs, in Flyway's words, each file by its full path:

```
Found more than one migration with version 0003
Offenders:
-> /srv/wallet/migrations/V0003__b.sql (SQL)
-> /srv/wallet/migrations/V3__a.sql (SQL)
```

### The checksum

Each file's checksum is Flyway's: a CRC-32 of its lines, so **line endings and a byte-order mark
don't count**. A file checked out with Windows line endings is the same file. Any other change,
even a comment, is a change, and an applied numbered file that changed is
[refused](#checked-before-anything-runs).

### Placeholders

As in Flyway, `${name}` in a file is replaced before it runs, with a value given to the builder:

```rust
Migrator::builder()
    .placeholder("owner", "wallet_app")
    // ...
```

```sql
GRANT SELECT ON wallets TO ${owner};
```

A `${...}` with no value is refused: `No value provided for placeholder: ${owner}.  Check your
configuration!` Flyway's built-in ones are there too:
`${flyway:defaultSchema}`, `${flyway:database}`, `${flyway:user}`, `${flyway:timestamp}`,
`${flyway:filename}`, `${flyway:workingDirectory}`, `${flyway:table}`, `${flyway:environment}`.
On SQLite `${flyway:database}` has no value, as in Flyway: a file using it fails there.

A file that holds `${` as text of its own - in a string, say - needs placeholders off:
`.placeholder_replacement(false)` for every file, or `placeholderReplacement=false` in that
file's `.sql.conf`. The releases before this one didn't replace placeholders, so check older
files for `${`.

### A file's own settings: `.sql.conf`

A file beside a migration, named after it with `.conf` added, holds settings for that migration
alone, as `key=value` lines:

```
# V0003.1__wallet_index.sql.conf
executeInTransaction=false
```

The keys are Flyway's: `executeInTransaction`, `placeholderReplacement` and `encoding` (only
`UTF-8`). Any other key is refused, in Flyway's words: `Unknown configuration property: <key>.
Please check your script config files`.

## Repeatable migrations

A file named `R__<description>.sql` holds something that is replaced as a whole, such as a view
or a function:

```sql
-- R__wallet_totals.sql
CREATE OR REPLACE VIEW wallet_totals AS
SELECT currency, SUM(balance) AS total FROM wallets GROUP BY currency;
```

- It runs **after every numbered file**, the first time it is seen, and again **each time its
  checksum changes** (taken after placeholders are replaced, so a new placeholder value runs it
  again). Unchanged, it is left alone.
- Several run in the order of their descriptions, as Java orders text (by character code, so
  capitals come before lower case).
- It runs over its own earlier version, so write it to do that: `CREATE OR REPLACE`, or
  `DROP ... IF EXISTS` first. PostgreSQL's `CREATE OR REPLACE VIEW` can't remove or rename a
  column; drop the view first for that.
- Each run is a row of its own in the history table, with no version.

## How a file is run

The file is cut into statements at each `;` outside strings, quoted names, comments, brackets
and PostgreSQL's `$$` bodies, and each statement is sent on its own, as written. On MySQL and
MariaDB, `DELIMITER` lines change the delimiter, as in the `mysql` client. On SQLite, a trigger's
`BEGIN ... END` body is one statement, as Flyway reads it.

Each file runs **in a transaction of its own**: PostgreSQL's `BEGIN` ... `COMMIT`; on MySQL and
MariaDB autocommit off, then `COMMIT`; on SQLite, the transaction that holds the file's write
lock (see [Several processes at once](#several-processes-at-once)). MySQL and MariaDB commit each
schema change on its own anyway, transaction or not - see
[When a migration fails](#when-a-migration-fails).

A file runs **outside a transaction**, each statement committing on its own, when:

- on PostgreSQL, it holds a statement that refuses to run in a transaction: `CREATE INDEX
  CONCURRENTLY` (and `DROP INDEX CONCURRENTLY`), `CREATE` / `DROP DATABASE`, `TABLESPACE` or
  `SUBSCRIPTION`, `ALTER SYSTEM`, `VACUUM`, `REINDEX SCHEMA` / `DATABASE` / `SYSTEM`,
  `DISCARD ALL`, and before PostgreSQL 12 `ALTER TYPE ... ADD VALUE`. The log line says
  `[non-transactional]`. A file holding both kinds is refused, as in Flyway, unless
  `.mixed(true)`. One difference: real Flyway never finishes a `CREATE INDEX CONCURRENTLY` file
  under its default lock, while this migrator runs it. Both keep the lock's transaction open on
  their other connection while the file runs. Flyway's driver sends its queries there the
  prepared way, which leaves the last SELECT's view of the data open in that transaction, and
  the index build waits for that view. This migrator sends them as plain text, which leaves
  none. If Flyway may run the same files, use the session lock,
  `.postgresql_transactional_lock(false)`, under which both run it;
- on SQLite, it holds `PRAGMA foreign_keys`, which SQLite ignores inside a transaction, as
  Flyway decides it;
- its `.sql.conf` says `executeInTransaction=false`, or the builder says
  `.execute_in_transaction(false)` for every file;
- its very first line is `-- no-transaction`, the mark the releases before this one used. It
  still works, so their files run as they did; a `.sql.conf` setting wins over it. (Flyway reads
  the line as a comment.)

What a statement returns is logged at `INFO` as Flyway's table (`.output_query_results(false)`
turns that off), and what the database warns of is logged as `DB: <message>`: a PostgreSQL
notice at `INFO`; a warning at `WARN`, with its SQL state and error code
(`DB: Table 't' already exists (SQL State:  - Error Code: 1050)` on MySQL).

The session each file runs in is the app's: in UTC, in UTF-8, on MySQL and MariaDB with the
app's `sql_mode` additions (`PIPES_AS_CONCAT`, `NO_ENGINE_SUBSTITUTION`), and on SQLite with the
app's settings (`busy_timeout`, `foreign_keys` ...) - see [Connecting](/reference/connecting/).
So a migration and the app read and write alike.

## What each database has applied

Each database keeps its history in Flyway's table, **`flyway_schema_history`**, created by
Flyway's own `CREATE TABLE` the first time it is needed, in the connection's schema (PostgreSQL's
`current_schema`; on MySQL and MariaDB the URL's database; on SQLite `main`, the file itself).
`.table("...")` names it otherwise.
One row per migration run:

| column | |
| --- | --- |
| `installed_rank` | 1, 2, 3 ... in the order the rows were written |
| `version` | as the file writes it (`0003`, `1.1`); empty for a repeatable migration |
| `description` | from the file name (cut to 200 characters) |
| `type` | `SQL`; `SQL_BASELINE` for a baseline migration; `BASELINE` for [`baseline()`](#starting-from-an-existing-database)'s row; `DELETE` for [`repair()`](#repairing-the-history)'s; `SCHEMA` when the history's schema was created |
| `script` | the file's path inside its location (`sub/V3__wallets.sql`) |
| `checksum` | the [checksum](#the-checksum) |
| `installed_by` | the database user, or `.installed_by("...")`. Empty on SQLite, which has no user, as in Flyway |
| `installed_on` | when, by the database's clock, in UTC (the app's sessions are in UTC). On SQLite, UTC text to the millisecond, as Flyway's table has it |
| `execution_time` | milliseconds |
| `success` | `false` for a failed run - see [When a migration fails](#when-a-migration-fails) |

The rows are the ones Flyway writes, value for value. A database migrated by Ekbatan for Java's
Flyway is carried on here, and the other way round. [schemagen](/reference/schemagen/) leaves the
table out of `schema.rs`.

### Moving from the release before

The releases before this one kept their history elsewhere: numbered files in `_sqlx_migrations`,
repeatable runs and `repair()`'s marks in `_ekbatan_migrations`. The **first `migrate()`,
`repair()` or `baseline()`** on such a database moves that history to `flyway_schema_history`,
once, under the migration lock, and logs it:

```
Moving the migration history in _sqlx_migrations and _ekbatan_migrations, kept by the releases before this one, to Schema History table "public"."flyway_schema_history" ...
Moved 6 rows to Schema History table "public"."flyway_schema_history". _sqlx_migrations and _ekbatan_migrations are kept; a row added to _sqlx_migrations stops the releases before this one from applying migrations to this database.
```

- **Every row is kept**: applied and failed numbered files, every run of a repeatable migration,
  and `repair()`'s deletions, in the order they were written, with their times. Each row is
  written as Flyway would have written it, with the file's checksum.
- **A numbered file changed after it was applied stops the move**, as it stopped the releases
  before, and nothing is written:

  ```
  Unable to move the migration history kept by the releases before this one to Schema History table "public"."flyway_schema_history": these migrations changed after they were applied
  -> version 0002 (V0002__accounts.sql)
  Either revert the changes to the migrations, or run repair to move the history and record them as they are now.
  ```

  `repair()` moves the history and records such a file as it is now, reported as an aligned
  checksum.
- **The old tables are kept**, with one row added to `_sqlx_migrations`: a migration at version
  9223372036854775807, "moved to flyway_schema_history by a newer release: migrations are recorded
  there now". An instance of the
  release before that is still running, or started during a rolling deploy, reads it as applied
  by a newer release: it **starts** when it has nothing to apply, and **refuses** to apply a
  numbered file of its own. So the two releases can't both write a history. Drop the old tables
  once no instance of the release before is left.
- `validate()` and `info()` don't move anything: they show the history as the move will write
  it, and `validate()` refuses what would stop the move.
- A database with a history in **both** places is refused, naming both: only one can be right.

The move takes the release before's own lock too, so an instance of it migrating at that moment
is waited for. It is tested by running that release itself, on the three databases. SQLite has
nothing to move: no release before this one ran on it, so a `_sqlx_migrations` table there is
never read as old history.

### Checked before anything runs

Before any file runs (`.validate_on_migrate(false)` turns this off), the files are compared with
the history, as Flyway compares them. Each of these is refused, and **nothing runs**:

| found | Flyway's message starts |
| --- | --- |
| an applied file whose text changed | `Migration checksum mismatch for migration version 3` |
| an applied file renamed: its description changed | `Migration description mismatch for migration version 3` |
| an applied file that is gone | `Detected applied migration not resolved locally: 2.` |
| a file not applied yet, numbered below the newest applied one | `Detected resolved migration not applied to database: 1.5.` |
| a failed migration (MySQL, MariaDB) | `Detected failed migration to version 4 (wallets).` |

The error lists every problem, each with what to do:

```
default (0:0): Validate failed: Migrations have failed validation
Migration checksum mismatch for migration version 1
-> Applied to database : 1260378443
-> Resolved locally    : 356224849
Either revert the changes to the migration, or run repair to update the schema history.
Need more flexibility with validation rules? Learn more: https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=flyway-blog/older-posts/customize-validation-rules-with-ignoremigrationpatterns
```

Two settings loosen this, as in Flyway:

- `.out_of_order(true)` applies a file numbered below the newest applied one, instead of refusing
  it. The log line says `[out of order]`.
- `.ignore_migration_patterns(["*:missing"])` lets problems of a kind pass: `type:state`, where
  type is `versioned`, `repeatable` or `*` and state is `missing`, `pending`, `ignored`, `future`
  or `*`. The default is `*:future`.

`validate()` makes the same checks on its own, without running anything, and also refuses files
not applied yet and repeatable migrations that changed.

When nothing is refused, the pending numbered files are applied in version order, then the
repeatable migrations that are new or changed.

### An older release on a newer database

A newer release of the service may have migrated the database past the files an older release
has: during a rolling deploy, or after a rollback. As with Flyway's defaults, the older release
**starts anyway** - versions newer than every file it has pass, by `*:future` - and logs a
`WARN`:

```
Schema "public" has a version (0005) that is newer than the latest available migration (0004) !
```

A file gone from **below** the newest file here is still refused: that file was removed from this
release, not added by a newer one.

## When a migration fails

**On PostgreSQL** a failing file is rolled back as a whole, and nothing is recorded
(`rolled_back: true`). The log says `Migration of schema "public" to version "3 - wallets"
failed! Changes successfully rolled back.` Fix the file and start again.

A PostgreSQL file that runs [outside a transaction](#how-a-file-is-run) is different: a failure
half-way leaves what it already did (`rolled_back: false`). With the default lock nothing is
recorded, as in Flyway: the failed row is written in the lock's transaction, and the failure
rolls that back too, so the next run applies the file again. With
`.postgresql_transactional_lock(false)` the run is recorded as failed, and the next run refuses
until [`repair()`](#repairing-the-history) removes the row. Either way, write such a file so it
is safe to run twice: `CREATE INDEX CONCURRENTLY IF NOT EXISTS`.

**On MySQL and MariaDB** every schema change commits the moment it runs. So a file with a schema
change in it that fails leaves behind whatever it had done, and its run is recorded as
**failed** (`rolled_back: false`; the log says `Please restore backups and roll back database and
code!`). The next run refuses to go on until someone has looked:

1. put the database right by hand, finishing what the file started or undoing it;
2. fix the file;
3. run [`repair()`](#repairing-the-history), which removes the failed row;
4. start again.

So keep **one schema change per file** on those two databases. A file that only changes data is
rolled back as a whole there too, and still recorded as failed, as Flyway records it: fix the file,
run `repair()`, and start again.

**On SQLite** a schema change runs inside the transaction too, so a failing file is rolled back
as a whole, schema changes included, and nothing is recorded, as on PostgreSQL. Fix the file and
start again.

Either way, the run stops at the failing file; what it applied before stays applied. The error
names the file, the database's error code and message, and the line:

```
Failed to execute script V3__wallets.sql
----------------------------------------
SQL State  : 42P01
Error Code : 0
Message    : ERROR: relation "nope" does not exist
  Position: 15
Location   : migrations/V3__wallets.sql (/app/migrations/V3__wallets.sql)
Line       : 2
Statement  : Enable DEBUG logging for ekbatan::migration to see the actual statement causing the problem
```

With `DEBUG` on for `ekbatan::migration`, the failed statement is shown in its place, and each
statement is logged as it runs.

A process killed in the middle of a file leaves what a failure would: nothing of a PostgreSQL
or SQLite file run in a transaction; on MySQL and MariaDB whatever had committed, with no row.
The next run applies the file again.

## Repairing the history

`repair()` corrects the history after the files were changed on purpose, as Flyway's does. It
changes the history only, never the schema, in one transaction per database. It:

1. removes the rows of failed migrations, so the next run applies them again - after a person
   has put the schema right;
2. marks an applied migration whose file is gone as deleted (a `DELETE` row), so the next run
   goes on without it;
3. records the checksum, description and type an applied file has now, for an edit or a rename
   that was meant.

Versions newer than every file here are left alone (`*:future`).

```rust
let repaired = Migrator::builder()
    .with_sharding_config(&layout)
    .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
    .repair()
    .await?;
```

`Migrator::repair(&config, ["migrations"])` does one database. Each target gets a
`RepairResult`: `migrations_removed`, `migrations_deleted`, `migrations_aligned`, and Flyway's
`repair_actions` ("Removed failed migrations", "Marked missing migrations as deleted", "Aligned
applied migration checksums"). Flyway's lines are logged at `INFO`.

Flyway's `repair()` takes no lock; here it does, so a repair can't remove a row a migration is
writing at the same moment.

Don't run `repair()` at every start: a refusal is there to make someone look. Run it once, with the
files of the release that should win, from an admin command or a one-off deploy step.

## Starting from an existing database

A database that already has tables but no history is refused by `migrate()`, as by Flyway:

```
Found non-empty schema(s) "public" but no schema history table. Use baseline() or set 'baseline_on_migrate' to true to initialize the schema history table.
```

`baseline()` writes the history table with one `BASELINE` row at version 1 (`<< Flyway
Baseline >>`); files up to that version are then never run. `.baseline_version("5")` and
`.baseline_description("...")` choose the row. `.baseline_on_migrate(true)` makes `migrate()`
write that row itself on a database with tables and no history. Each target gets a
`BaselineResult`.

## Looking without changing: `info()` and `validate()`

`info()` lists every migration, files and history rows together, in Flyway's order: one
`InfoResult` per target, with the current version and a `MigrationInfo` per migration (version,
description, type, script, checksum, rank, when, by whom, how long, and its `MigrationState`:
`Pending`, `Success`, `Failed`, `Outdated`, `Superseded`, `Deleted`, `Ignored`, `BelowBaseline`,
`Baseline`, `MissingSuccess`, `FutureSuccess` and the rest of Flyway's states). Printing it is up
to the app.

`validate()` runs the [checks](#checked-before-anything-runs) and returns a `ValidateResult`
(how many were validated), or the same `Validate` error `migrate()` would give.

Neither writes anything, and neither takes the lock.

## Settings

Each is Flyway's setting of the same name. The migrator's messages name them by the builder's
name, in quotes (`'baseline_on_migrate'`).

| builder | Flyway | default |
| --- | --- | --- |
| `.locations([...])` | `locations` | `migrations` |
| `.table("...")` | `table` | `flyway_schema_history` |
| `.target("...")` | `target`: `latest`, `current`, `next` or a version; `5?` doesn't fail when version 5 has no file | `latest` |
| `.out_of_order(true)` | `outOfOrder` | false |
| `.ignore_migration_patterns([...])` | `ignoreMigrationPatterns` | `*:future` |
| `.validate_on_migrate(false)` | `validateOnMigrate` | true |
| `.validate_migration_naming(true)` | `validateMigrationNaming` | false |
| `.baseline_on_migrate(true)` | `baselineOnMigrate` | false |
| `.baseline_version("...")`, `.baseline_description("...")` | `baselineVersion`, `baselineDescription` | `1`, `<< Flyway Baseline >>` |
| `.execute_in_transaction(false)` | `executeInTransaction` | true |
| `.mixed(true)` | `mixed` | false |
| `.placeholder("name", "value")` | `placeholders` | none |
| `.placeholder_replacement(false)` | `placeholderReplacement` | true |
| `.placeholder_prefix`, `.placeholder_suffix`, `.placeholder_separator` | `placeholderPrefix`, `placeholderSuffix`, `placeholderSeparator` | `${`, `}`, `:` |
| `.sql_migration_prefix`, `.repeatable_sql_migration_prefix`, `.baseline_migration_prefix` | `sqlMigrationPrefix`, `repeatableSqlMigrationPrefix`, `baselineMigrationPrefix` | `V`, `R`, `B` |
| `.sql_migration_separator`, `.sql_migration_suffixes` | `sqlMigrationSeparator`, `sqlMigrationSuffixes` | `__`, `.sql` |
| `.installed_by("...")` | `installedBy` | the database user |
| `.create_schemas(true)` | `createSchemas` | false (Flyway's: true) |
| `.fail_on_missing_locations(true)` | `failOnMissingLocations` | false |
| `.output_query_results(false)` | `outputQueryResults` | true |
| `.lock_retry_count(n)` | `lockRetryCount` (PostgreSQL) | -1, no limit (Flyway's: 50) |
| `.postgresql_transactional_lock(false)` | `postgresql.transactional.lock` | true |

A value Flyway can't read - a `target`, an `ignore_migration_patterns` entry or a
`baseline_version` that isn't valid - fails only a command that reads it, once connected, with
Flyway's error, as `Error::Migration`: `info()` reads the target; `validate()` the patterns, then
the target; `repair()` the patterns; `migrate()` the patterns, then the target, and the baseline
version only when it baselines; `baseline()` the baseline version. An empty list of targets or a
blank location is refused before anything connects, as `Error::Config`, as in Java's Ekbatan.

The connection settings - URL, login, TLS, timeouts - are the app's `DataSourceConfig`, not
Flyway's `url`, `user` and `password`. The history lives in the schema the connection points at:
PostgreSQL's current schema (the first one on the `search_path` that exists), the database in
a MySQL or MariaDB URL, or SQLite's `main`, the file. With none - an empty `search_path`, a URL
naming no database - every command fails once connected, with Flyway's error.

A schema the `search_path` names that doesn't exist is not created, where Flyway creates it:
`migrate()` and `baseline()` log Flyway's warning ("The configuration option 'create_schemas' is
false. ...") and stop with the database's own error (`schema "app" does not exist`). Whoever owns
the database creates the schema; `.create_schemas(true)` gives Flyway's behaviour back.

## Several processes at once

Several replicas starting together is safe. Each database is locked while a file is applied, with
Flyway's lock, so one process migrates and the others wait, then find nothing left to do:

- **PostgreSQL**: an advisory lock held by a transaction (`pg_try_advisory_xact_lock`), keyed by
  the history table's name as Flyway keys it. It is tried every second, as long as it takes, as
  on the other databases. Flyway gives up after 50 more tries there; `.lock_retry_count(50)` does
  the same, and the run fails. With `.postgresql_transactional_lock(false)` it is a session lock
  instead.
- **MySQL and MariaDB**: `GET_LOCK('Flyway-<number>', 10)`, the name made from the history table's
  name as Flyway makes it, asked again until it is taken.
- **SQLite**: Flyway takes no lock there. This migrator takes the file's write lock
  (`BEGIN IMMEDIATE`) for each migration, and waits for it as long as it takes: each try waits
  `busy_timeout`, then 100 ms more. So a second process waits, then finds nothing left to do. A
  file that runs outside a transaction gives the lock up while it runs, and takes it again to
  write its history row. Where Flyway logs at `DEBUG` that SQLite can't be locked, this
  migrator logs `Locked "main"."flyway_schema_history" with SQLite's write lock on the file
  (BEGIN IMMEDIATE): a concurrent migration waits for it.`

The lock is Flyway's own, so a Flyway process (Ekbatan for Java's, say) migrating the same
database waits too, and the other way round. Not on SQLite: Flyway takes none there. A process
that dies holding it does not leave it behind: the database drops it when the connection ends.
`repair()` and `baseline()` take it too; `validate()` and `info()` don't.

Each target is migrated over the app's own connection code, from its `DataSourceConfig`: the same
URL, login, driver settings and TLS as the app's connections, each meaning the same (see
[Connecting](/reference/connecting/#tls)). On PostgreSQL, with the default lock, there are two
connections, as in Flyway: one holds the lock and writes the history, the other runs the files.
MySQL, MariaDB and SQLite use one. They are closed when the target is done. Migrate over a direct
connection to each shard's primary: a lock does not survive a pooler that changes connections
between statements, such as PgBouncer in transaction mode.

## What is logged

Flyway's lines, under the `ekbatan::migration` target, at `INFO`, with the shard and target in
the span (`ekbatanShard`, `ekbatanTarget`):

```
Migrating default (0:0)
Database: postgres://******** (PostgreSQL 17.12)
Schema history table "public"."flyway_schema_history" does not exist yet
Successfully validated 3 migrations (execution time 00:00.001s)
Creating Schema History table "public"."flyway_schema_history" ...
Current version of schema "public": << Empty Schema >>
Migrating schema "public" to version "1 - wallets"
Migrating schema "public" to version "1.1 - wallets index" [non-transactional]
Migrating schema "public" with repeatable migration "wallet count"
Successfully applied 3 migrations to schema "public", now at version v1.1 (execution time 00:00.007s)
default (0:0) is at version 1.1 (3 applied)
```

Every command starts, once connected, with the `Database:` line: the URL's scheme in Rust's
form, from the dialect (`postgres://`, `mysql://`, `mariadb://` or `sqlite://`), nothing of the
URL after it, then the database's version. Flyway's `Environment: default` line before it is
left out: this migrator has no environments. A run with nothing to do says `Schema "public" is
up to date. No migration necessary.` Locations with no migration files in them give a `WARN`:
`No migrations found. Are your locations set up correctly?`, and `migrate()` then shows a table
of the settings that decide which files are found, under the builder's names. Flyway's lines
about the database versions Redgate supports or has tested Flyway with are left out, and so is
its advert when it finds a MySQL option file or a `.pgpass` file (only Redgate's paid editions
read them): they say nothing about this migrator.

The rest is Flyway's wording, so Flyway's help still explains it, except where it would be
wrong here: a message that names a setting gives the builder's name in quotes, where Flyway
gives its own (`set 'out_of_order' to true` for `set -outOfOrder=true`), and none points at
Flyway's parser, which this migrator doesn't run.

## Writing the first migration

The framework's tables have to exist, and you write their DDL yourself, in your first migration
files. Copy them from the examples' migrations for your database:
`wallet-example/migrations/postgres`, or the `mysql`, `mariadb` or `sqlite` folder beside it. Each table's page
has the DDL: [Framework tables](/reference/tables/).

```
migrations/
  V0000__create_eventlog_database.sql   # MySQL and MariaDB only
  V0001__eventlog.sql                   # eventlog.events and eventlog.event_notifications
  V0002__scheduled_tasks.sql            # only with distributed jobs or the local event handler
  V0003__wallets.sql                    # your own tables
```

On SQLite the event tables are plain `events` and `event_notifications` in your own file, and
the SQL keyed lock provider needs one more file: its `keyed_locks` table,
`ekbatan::keyed_lock::SQLITE_KEYED_LOCKS_TABLE`.

Write column types from the [cheatsheet](/reference/multi-database/#column-type-cheatsheet):
timestamps are `TIMESTAMP` on PostgreSQL and SQLite, `DATETIME(6)` on MySQL and MariaDB, holding
UTC; money on SQLite is `DECIMAL_TEXT(p, s) COLLATE decimal`.

## Order at startup

Migrate **before** anything uses a pool against a schema that may not be there yet:

```rust
Migrator::builder().with_sharding_config(sharding).locations([migrations]).migrate().await?;
let registry = AsyncDatabaseRegistry::from_sharding_config(sharding)?;
```

Whether the service migrates itself at startup, or a deploy step does it first, is your call.
The examples do it at startup, because that makes them runnable on their own.

## Not supported

Flyway features left out, each rarely used here or not an app's job at startup: callbacks
(`beforeMigrate.sql` ...), migrations written in code, `clean`, `group` (every pending file in one
transaction), `skipExecutingMigrations`, `tablespace`, `schemas` and `defaultSchema` (the history
lives where the connection points), file encodings other than UTF-8, the lock table Flyway uses on
a Galera or Percona XtraDB cluster, and Flyway Teams' features (undo migrations, script
migrations, dry runs).

Where Flyway reads SQL with a full parser, this migrator uses the simple cut described in
[How a file is run](#how-a-file-is-run). For ordinary files the statements are the same. They
differ for a body with `;` inside that isn't in `$$` or between `DELIMITER` lines - PostgreSQL's
`BEGIN ATOMIC ... END`, a MySQL procedure written without `DELIMITER`, MariaDB's `BEGIN NOT
ATOMIC ... END` - which the database then refuses: write the body in `$$`, or use `DELIMITER`. A
statement left open at the end of a file fails with the database's own error, not Flyway's.

## See also

- [schemagen](/reference/schemagen/) - runs these same migrations into a throwaway database and
  reads the tables back
- [Framework tables](/reference/tables/) - what has to exist
- [Sharding](/reference/sharding/) - the layout this reads
- [Connecting](/reference/connecting/) - the connection settings migrations share with the app
