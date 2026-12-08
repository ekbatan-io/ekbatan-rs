# Migrations

Plain SQL files with Flyway names, run by the app on every shard: numbered and repeatable, checked against what each database has applied, and repaired when that history needs correcting.

Migrations are **plain SQL files** with a version in their name, such as
`V0003__wallets.sql`. They run in version order, on every database - every shard - when the
application starts.

They are run by sqlx's migrator, used as a library: the application migrates itself, with no
separate tool to install. On top of it, the framework adds what Ekbatan for Java gets from Flyway:
Flyway's file names, repeatable migrations, the same checks of the files against what each
database has applied, and `repair`. It also adds one target per shard, and a run that stops at the
first failing shard and says which ones were already done.

The files are named as Flyway names them, so migration files written for Ekbatan for Java copy
over as they are. The history table is not Flyway's, though: see
[What each database has applied](#what-each-database-has-applied).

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
shard's `primaryConfig` is migrated. Its replica follows it, and any other named config on the
member is another pool onto the same database.

`migrate()` is async only. From blocking code, run it with `block_on`:

```rust
ekbatan::blocking::block_on(Migrator::builder().with_sharding_config(&layout).migrate())?;
```

Shards go **one at a time, in the configured order**. The run stops at the first failure, and
logs at `ERROR` which shard failed **and which were already migrated**:

```
Migrating mexico/mexico (1:0) failed
Stopped at mexico/mexico (1:0); already migrated: ["global/global"]
```

The error itself is `Error::Migration { target, source }`, where `target` names the shard the
same way. Half a migrated cluster is a state someone has to reason about, and the database's own
error names only a connection. `source` says what went wrong:

| `MigrationError` | meaning |
| --- | --- |
| `Validate(problems)` | the files and the database's history disagree, so **nothing ran**; every problem is listed - see [Checked before anything runs](#checked-before-anything-runs) |
| `Failed { migration, kept_as_failed, source }` | a file's SQL failed; `migration` names it (`version 3 (wallets)`) - see [When a migration fails](#when-a-migration-fails) |
| `Database { step, source }` | connecting, taking the lock, or reading or writing the history failed |

The error prints as `<target>: <what went wrong>`.

`migrate()` returns one `MigrationResult` per target:

| field | |
| --- | --- |
| `target` | the target |
| `initial_version` | the newest version before the run, a failed one included; `None` for an empty database |
| `target_version` | the newest version after it |
| `migrations` | the files this run applied, in the order it applied them |
| `migrations_executed` | how many |
| `warnings` | what the run went ahead despite - see [An older release](#an-older-release-on-a-newer-database) |

### Targets

| call | migrates |
| --- | --- |
| `.with_sharding_config(&layout)` | every shard's `primaryConfig`, named `<group name>/<member name>` (`member-<n>` when the member has no name) |
| `.with_data_source(config)` | one database, as the default shard, named `default` |
| `.with_target(Migrator::target(shard, config))` | one database, as that shard, named `shard-<group>-<member>` |
| `.with_target(Migrator::named_target(shard, "name", config))` | the same, with your name |
| `.with_targets(targets)` | several - for example `Migrator::targets(&layout)` filtered to some shards |
| `Migrator::migrate(&config, ["migrations"])` | a shortcut: one database, one call |

A builder with no target, or with no location, is refused. [`repair()`](#repairing-the-history)
takes the same targets.

### Locations

`.locations([...])` replaces the default location, the `migrations` folder in the current
directory. A location is a folder path, read when `migrate()` runs, or files built into the
binary with `embed_migrations!`:

```rust
use ekbatan::embed_migrations;

Migrator::builder()
    .with_sharding_config(&layout)
    .locations([embed_migrations!("migrations")])
    .migrate()
    .await?;
```

`embed_migrations!("migrations")` reads the folder at **build time**, relative to the crate's
`Cargo.toml`, and puts every `*.sql` and `*.sql.conf` file into the binary. So the service ships
without a migrations folder beside it.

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

Several locations are applied together, in one version order: a version may appear in only one
of them.

## The files

```
migrations/
  V0001__eventlog.sql
  V0002__scheduled_tasks.sql
  V0003__wallets.sql
  V0004__notifications.sql
  V0005__concurrent_index.sql
  V0005__concurrent_index.sql.conf     (optional, see below)
  R__wallet_totals.sql                  (a repeatable migration, see below)
```

- **`V<number>__<description>.sql`**. The version is a whole number; `V0003` and `V3` are the
  same version. Files run in the order of their version **numbers**, so `V10` runs after `V2`.
  The description is the part after `__`, with `_` read as a space.
- **`R__<description>.sql`** is a [repeatable migration](#repeatable-migrations).
- **Only the folder itself is read**, not folders inside it. Files that do not end in `.sql` are
  left alone, so a `README` beside them is fine.
- **Several statements per file** are fine.
- **Line endings and a byte-order mark don't count.** A file checked out with Windows line
  endings, or saved with a byte-order mark, is the same file. Any other change, even a comment,
  is a change.

Refused before any database is touched, with `Error::Config` naming the file:

- a `.sql` file whose name is neither `V<number>__<description>.sql` nor `R__<description>.sql` -
  skipping it would mean it silently never runs. This includes `V1_1__x.sql` and `V1.1__x.sql`
  (the version must be one whole number), `v1__x.sql` (a lower-case `v`), `R1__x.sql` (a
  repeatable migration has no version), and undo migrations (`U1__undo.sql`), which are not
  supported;
- two files with the same version, or two repeatable files with the same description, in one
  location or across several.

## Repeatable migrations

A file named `R__<description>.sql` holds something that is replaced as a whole, such as a view
or a function:

```sql
-- R__wallet_totals.sql
CREATE OR REPLACE VIEW wallet_totals AS
SELECT currency, SUM(balance) AS total FROM wallets GROUP BY currency;
```

- It runs **after every numbered file**, the first time it is seen, and again **each time its
  text changes**. Unchanged, it is left alone.
- Several run in the order of their descriptions, as Java orders text (by character code, so
  capitals come before lower case).
- It runs over its own earlier version, so write it to do that: `CREATE OR REPLACE`, or
  `DROP ... IF EXISTS` first. PostgreSQL's `CREATE OR REPLACE VIEW` can't remove or rename a
  column; drop the view first for that.
- Its runs are recorded in Ekbatan's table, `_ekbatan_migrations`, as sqlx's table has no place
  for them.
- The rest is as for a numbered file: a transaction of its own, or none when
  [marked](#outside-a-transaction), and the same lock.

## Outside a transaction

Each file runs in a transaction of its own, with its history row. A statement that refuses to run
inside a transaction - PostgreSQL's `CREATE INDEX CONCURRENTLY` - needs the file marked, in one of
two ways:

```sql
-- no-transaction
CREATE INDEX CONCURRENTLY idx_wallets_currency ON wallets (currency);
```

The marker must be the **very first line**, starting at its first character. Or, Flyway's way, a
file beside the migration named after it with `.conf` added, `V0005__concurrent_index.sql.conf`:

```
executeInTransaction=false
```

Both are tested on the three databases (`wallet-example/tests/migrations.rs`); the first-line
marker also on a repeatable migration, on PostgreSQL (`wallet-example/tests/migration_rules.rs`).
On MySQL and MariaDB the difference is small: those databases commit each schema change on its
own anyway, transaction or not.

## What each database has applied

Each database keeps its history in two tables:

- **`_sqlx_migrations`**, sqlx's: one row per applied numbered file, with its description, when
  it was applied, whether it succeeded, a checksum of the file, and how long it took.
- **`_ekbatan_migrations`**, Ekbatan's: each run of a repeatable migration, and each file
  [`repair()`](#repairing-the-history) marked deleted. It is created the first time it is needed.

A database migrated by Ekbatan for Java's Flyway is **not** seen as migrated here, and the other
way round: each tool has its own history table. Do not point both at one database.
[schemagen](/reference/schemagen/) leaves both tables out of `schema.rs`.

### Checked before anything runs

Before any file runs, the files are compared with the history. Each of these is refused, and
**nothing runs**. The error lists every problem found, each with what to do:

| found | refused as |
| --- | --- |
| a file not applied yet, numbered below one that is | `ResolvedVersionedMigrationNotApplied` |
| an applied file whose text changed | `ChecksumMismatch` |
| an applied file renamed: its description changed | `DescriptionMismatch` |
| an applied file that is gone, numbered below the newest file here | `AppliedVersionedMigrationNotResolved` |
| an applied repeatable migration whose file is gone | `AppliedRepeatableMigrationNotResolved` |
| a migration recorded as failed (MySQL, MariaDB) | `FailedVersionedMigration`, `FailedRepeatableMigration` |

For example:

```
default (0:0): the migrations here do not match what this database has applied, so nothing was run:
  - version 1 (a) has changed since it was applied. An applied migration is history: put the file back as it was, and make the change in a new migration - or, if the change was meant, run repair() to record the file as it is now.
  - version 2 (b) has been applied to this database, but its file is gone. An applied migration is history: restore the file - or, if it was removed on purpose, run repair() to record it as deleted.
```

These are the checks Ekbatan for Java's Flyway makes. A file numbered below one already applied
has to get a new number: running it out of order (Flyway's `outOfOrder`) is not supported.

When nothing is refused, the pending numbered files are applied in version order, then the
repeatable migrations that are new or changed.

### An older release on a newer database

A newer release of the service may have migrated the database past the files an older release
has: during a rolling deploy, or after a rollback. The older release **starts anyway**, as with
Flyway's defaults, and logs at `WARN` what it leaves alone (also in `MigrationResult::warnings`):

- versions newer than every numbered file it has, failed ones included;
- repeatable migrations a newer release added, changed or marked deleted, or that failed under
  it.

A file gone from **below** the newest file here is still refused: that file was removed from this
release, not added by a newer one.

A newer release is told apart by its newest numbered version, so this works when the newer
release added a numbered file. Two releases with the same numbered files and different repeatable
files each apply their own text over the other's when they start.

## When a migration fails

**On PostgreSQL** a failing file and its history row are rolled back together: nothing is left
behind and nothing is recorded (`kept_as_failed: false`). Fix the file and start again.

A PostgreSQL file marked to run outside a transaction is different. Its history row is written
only after it has finished, so a failure half-way leaves what it already did, records nothing,
and the next run starts the file again from the top. Write such a file so it is safe to run twice:
`CREATE INDEX CONCURRENTLY IF NOT EXISTS`.

**On MySQL and MariaDB** every schema change commits the moment it runs, and takes the
not-yet-finished history row with it. So a file with a schema change in it that fails leaves
behind whatever it had done, and its version is recorded as **failed** (`kept_as_failed: true`).
The next run refuses to go on until someone has looked:

1. put the database right by hand, finishing what the file started or undoing it;
2. fix the file;
3. run [`repair()`](#repairing-the-history), which removes the failed row;
4. start again.

So keep **one schema change per file** on those two databases. A file that only changes data is
rolled back as a whole there too.

Either way, the run stops at the failing file. What it applied before stays applied, and is
logged: `applied before the failure, and kept: [...]`. A failing numbered file stops the
repeatable migrations too.

## Repairing the history

`repair()` corrects the history after the files were changed on purpose. It changes the history
only, never the schema, in one transaction per database, under the migration lock. It:

1. removes the rows of failed migrations, so the next run applies them again - after a person has
   put the schema right;
2. marks an applied migration whose file is gone as deleted, so the next run goes on without it;
3. records the checksum and description an applied numbered file has now, for an edit or a
   rename that was meant.

A newer release's rows are left alone.

```rust
let repaired = Migrator::builder()
    .with_sharding_config(&layout)
    .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
    .repair()
    .await?;
```

`Migrator::repair(&config, ["migrations"])` does one database. Each target gets a
`RepairResult`: `removed`, `deleted` and `aligned`, each a list such as `["version 2 (b)"]`, also
logged at `INFO`. On a database never migrated, it does nothing.

A file marked deleted that comes back is a new file again: a numbered one is then below the
newest version and refused; a repeatable one runs.

Don't run `repair()` at every start: a refusal is there to make someone look. Run it once, with the
files of the release that should win, from an admin command or a one-off deploy step.

## Several processes at once

Several replicas starting together is safe. Each database is locked while it is migrated or
repaired - an advisory lock on PostgreSQL, `GET_LOCK` on MySQL and MariaDB, both keyed by the
database's name - so one process migrates and the others wait for it, then find nothing left to
do. A waiting process logs `waiting for the migration lock, which another process holds` (MySQL,
MariaDB). The wait has no time limit. A process that dies holding the lock does not leave it
behind: the database drops it when the connection ends. On PostgreSQL and MySQL it is the very
lock sqlx's own migrator takes, so a process running sqlx's migrator directly waits too, and the
other way round. On MariaDB sqlx's own migrator takes no lock at all: MariaDB refuses the way it
asks for one.

Each target is migrated over **one connection**, made from its `DataSourceConfig`: the same URL,
login, driver settings and TLS as the app's own connections, each meaning the same (see
[Connecting](/reference/connecting/#tls)). It is closed when the target is done. Migrate over a
direct connection to each shard's primary: a session lock does not survive a pooler that changes
connections between statements, such as PgBouncer in transaction mode.

## What is logged

Under the `ekbatan::migration` target, at `INFO`:

```
Migrating default (0:0)
default (0:0): current version 2
default (0:0): migrating to version 3 - wallets
default (0:0): applying repeatable migration "wallet totals"
default (0:0): applied 2 migrations, now at version 3
```

A run with nothing to do says `up to date, nothing to apply`. Locations with no migration files
in them give a `WARN`: `no migrations found - are the locations right?`.

## Writing the first migration

The framework's tables have to exist, and you write their DDL yourself, in your first migration
files. Copy them from the examples' migrations, one folder per database:
`wallet-example/migrations/postgres`, `.../mysql`, `.../mariadb`. Each table's page has the DDL:
[Framework tables](/reference/tables/).

```
migrations/
  V0000__create_eventlog_database.sql   # MySQL and MariaDB only
  V0001__eventlog.sql                   # eventlog.events and eventlog.event_notifications
  V0002__scheduled_tasks.sql            # only with distributed jobs or the local event handler
  V0003__wallets.sql                    # your own tables
```

Write column types from the [cheatsheet](/reference/multi-database/#column-type-cheatsheet):
timestamps are `TIMESTAMP` on PostgreSQL and `DATETIME(6)` on MySQL and MariaDB, holding UTC.

## Order at startup

Migrate **before** anything uses a pool against a schema that may not be there yet:

```rust
Migrator::builder().with_sharding_config(sharding).locations([migrations]).migrate().await?;
let registry = AsyncDatabaseRegistry::from_sharding_config(sharding)?;
```

Whether the service migrates itself at startup, or a deploy step does it first, is your call.
The examples do it at startup, because that makes them runnable on their own.

## Not supported

Undo migrations, versions with a dot or an underscore in them, running a file numbered below one
already applied, placeholders (`${...}`) inside SQL, callbacks, migrating up to a chosen version,
a baseline for a database built some other way, and migrations written in Rust.

## See also

- [schemagen](/reference/schemagen/) - runs these same migrations into a throwaway database and
  reads the tables back
- [Framework tables](/reference/tables/) - what has to exist
- [Sharding](/reference/sharding/) - the layout this reads
- [Connecting](/reference/connecting/) - the connection settings migrations share with the app
