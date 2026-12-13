# The migrator as Flyway 13.10.3 (ledger)

Asked by the user on 2026-12-13 ("A2"): one driver for the app and its migrations, sqlx gone,
one history table shaped as Flyway's `flyway_schema_history`, a one-time conversion of the old
history, and the migrator **as similar as possible to Flyway 13.10.3** (the version Java's
Ekbatan pins, `flywayVersion` in its `gradle.properties`).

Flyway's behaviour was read from its 13.10.3 sources (`flyway-core`, `flyway-database-postgresql`,
`flyway-mysql`) and checked by running real Flyway 13.10.3 beside ekbatan-rs on PostgreSQL 17,
MySQL 8.4 and MariaDB 11.8 (the twin runs, `ekbatan/tests/flyway_twins.rs`).

Flyway's own tests: Flyway's public repository has had no tests since 4.2.0 (2017; checked at
every tag from 5.0.0 to 13.10.3). The tests ported here come from 4.2.0, only where 13.10.3's code
still behaves the same (checked against its source); each names the test it came from. The
column says `-` where Flyway has no public test for the row.

Every row is decided:

- **built**: now as Flyway; the tests named prove it.
- **same**: ekbatan-rs already did what Flyway does.
- **n/a**: does not apply here (the reason is given).
- **left out**: not built (the reason is given).
- **differs by design**: Flyway's own machinery (its SQL parser, its JDBC layer) is not copied,
  by the user's rule of 2026-12-13 ("the same on the outside, not inside"); the simple way gives
  Flyway's result for ordinary files, and the row says where it doesn't.

Count the rows with `grep -cE '^\| [A-Z]+[0-9]+ \|' docs/FLYWAY-LEDGER.md`, and each decision with
`grep -E '^\| [A-Z]+[0-9]+ \|' docs/FLYWAY-LEDGER.md | awk -F'|' '{print $6}' | sort | uniq -c`.

## Finding the files (R)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| R1 | reads a location's subfolders too, skipping hidden ones (`.name`) | top folder only | subfolders read, hidden ones skipped | built | `flyway_ported.rs` | `MigrationTestCase.subDir` |
| R2 | `script` is the path inside the location (`sub/V1__x.sql`) | file name | path inside the location, with `/` | built | | `SqlMigrationResolverSmallTest.resolveMigrations` |
| R3 | `.sql` matched in any case (`V1__x.SQL`) | refused | read | built | | - |
| R4 | prefixes `V` and `R` matched in their case (`v1__x.sql` is no migration) | refused | not a migration (see R12) | built | | `MigrationInfoHelperSmallTest.extractSchemaVersionWithLeadingUnderscoreAndPrefix` |
| R5 | name split at the first `__`; the rest, `_` read as a space, is the description | the same | the same | same | | `MigrationInfoHelperSmallTest.extractSchemaVersionWithDescriptionWithSpaces` |
| R6 | version kept as written, `_` read as `.` (`V009_4` is `009.4`) | whole numbers only (`V0001` is `1`) | as Flyway | built | | `MigrationInfoHelperSmallTest.extractSchemaVersionDefaults`, `.extractSchemaVersionWithLeadingZeroes` |
| R7 | version parts are whole numbers of any size, split at `.` before a digit; `1.0` is `1`; `001` is `1`; refused: `1..1`, `.1`, `1.`, `abc`, `1-3` with "Version may only contain 0..9 and . (dot). Invalid version: X" | whole numbers (64-bit) | as Flyway | built | | `MigrationVersionSmallTest` (all 19 cases) |
| R8 | a version written `latest`, `current` or `next` is accepted, then its history row can't be read back | refused | refused as an unrecognised version (Flyway's own result is a history it can't read) | left out | | - |
| R9 | `R1__x.sql`: "Invalid repeatable migration / callback name format: ... (It cannot contain a version ...)" | refused | not a migration (see R12), Flyway's message | built | `flyway_ported.rs` | `MigrationInfoHelperSmallTest.repeatableMigrationVersion`, `FlywayMediumTest.repeatableVersion` |
| R10 | `V__x.sql`: "Invalid versioned migration name format: ... (It must contain a version ...)" | refused | not a migration (see R12), Flyway's message | built | | `MigrationInfoHelperSmallTest.versionedMigrationNoVersion` |
| R11 | no `V`/`R`/callback prefix: "Unrecognised migration name format: X" | refused | not a migration (see R12), Flyway's message | built | | - |
| R12 | a misnamed `.sql` file is skipped: INFO "N SQL migrations were detected but not run because they did not follow the filename convention." and a hint to set `validateMigrationNaming`; with it set, refused, every name listed | refused | as Flyway (skipped, logged); `validate_migration_naming(true)` refuses | built | `flyway_ported.rs` | `FlywayMediumTest.repeatableVersion` |
| R13 | SQL callbacks (`beforeMigrate.sql`, `afterMigrate__x.sql`, ...) run at their events | refused | still refused, naming the file: callbacks are not built | left out | | `SqlMigrationResolverSmallTest.isSqlCallback` |
| R14 | `V1__x.sql.conf` beside a file: Java properties; `executeInTransaction`, `placeholderReplacement`, `encoding`, `shouldExecute`; an unknown key refused ("Unknown configuration property: ...") | `executeInTransaction=false` only, others ignored | as Flyway; `encoding` only UTF-8 (R20); `shouldExecute` refused as Flyway Teams' | built | | - |
| R15 | a location that doesn't exist: ERROR "Skipping filesystem location: X (NOT_FOUND) ..." and carry on; `failOnMissingLocations` refuses | refused | as Flyway; `fail_on_missing_locations(true)` refuses | built | `flyway_ported.rs` | `SqlMigrationResolverSmallTest.resolveMigrationsNonExisting`, `FlywayMediumTest.invalidLocations` |
| R16 | two files with one version: "Found more than one migration with version V\nOffenders:\n-> A (SQL)\n-> B (SQL)" | refused, own words | Flyway's words | built | | `CompositeMigrationResolverSmallTest.checkForIncompatibilitiesMessage` |
| R17 | two repeatables with one description: "Found more than one repeatable migration with description D\nOffenders: ..." | refused, own words | Flyway's words | built | | - |
| R18 | the same file (same path inside its location, same text) in two locations counts once | refused as a duplicate | counts once | built | | `CompositeMigrationResolverSmallTest.collectMigrations`, `.collectMigrationsExactDuplicatesInDifferentLocations` |
| R19 | order: versions up, then repeatables by description in Java's string order (UTF-16) | the same | the same | same | | `CompositeMigrationResolverSmallTest.resolveMigrationsMultipleLocations` |
| R20 | reads UTF-8 by default (`encoding`); a byte that isn't UTF-8 becomes U+FFFD | refused | refused, naming the file: only UTF-8 | left out | | - |
| R21 | `V1__.sql`: description empty | refused | read, description "" | built | `flyway_ported.rs` | `MigrationTestCase.validateFails`, `FlywayMediumTest.noDescription` |
| R22 | files built into the binary (`embed_migrations!`): Flyway's classpath | a folder's top level | the folder and its subfolders, as R1 | built | | - |
| R23 | baseline migrations, `B5__name.sql` (Flyway calls them baseline migrations; open source since Flyway 9): a version that stands for every version up to it | - | as Flyway: read, checksummed, sorted with the versioned files (a `B` file and a `V` file may share a version) | built | | - |

## Checksums (C)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | CRC-32 of each line's UTF-8 bytes, line by line, kept as a signed 32-bit number | SHA-384 of the text | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.migrate`, `FlywayMediumTest.info` |
| C2 | line endings (`\n`, `\r\n`, `\r`), a last line ending and empty lines change nothing | line endings and a BOM changed nothing; an empty line did | as Flyway | built | | `SqlMigrationResolverSmallTest.calculateChecksum` |
| C3 | a byte-order mark at the start changes nothing | the same | the same | same | | - |
| C4 | a repeatable's checksum is taken after placeholders are filled in; its checksum before filling in is accepted too | - | as Flyway | built | | - |
| C5 | a versioned file's checksum is of the file as written (placeholders not filled in) | - | as Flyway | built | | - |
| C6 | the `.sql.conf` file is not part of the checksum | not part of it | the same | same | | - |

## Reading the SQL (P)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| P1 | a file is split into statements at `;` outside strings, comments, quoted names and blocks, and each runs alone | the whole file sent at once | a simple splitter, not Flyway's parser: `;` outside strings, quoted names, comments, brackets and `$tag$` bodies; the same statements for ordinary files (P4, P9, P10, P14 differ) | built | `flyway_ported.rs` | `SqlScriptSmallTest`, `MigrationTestCase.semicolonWithinStringLiteral`, `.comment`, `.quote`, `MigrationTestCase.quote`, `MigrationTestCase.comment`, `PostgreSQLMigrationMediumTest.type`, `PostgreSQLMigrationMediumTest.view`, `PostgreSQLMigrationMediumTest.materializedview`, `PostgreSQLMigrationMediumTest.inheritance`, `PostgreSQLMigrationMediumTest.domain`, `PostgreSQLMigrationMediumTest.enumeration`, `PostgreSQLMigrationMediumTest.multiLine`, `MySQLMigrationTestCase.view`, `MySQLMigrationTestCase.upperCase` |
| P2 | PostgreSQL: `$$ ... $$` and `$tag$ ... $tag$` strings | sent whole | as Flyway: the splitter skips `$$` and `$tag$` bodies | built | `flyway_ported.rs` | `PostgreSQLSqlScriptSmallTest`, `PostgreSQLMigrationMediumTest.dollarQuote`, `.function`, `.trigger`, `.multiLine`, `PostgreSQLMigrationMediumTest.storedProcedure`, `PostgreSQLMigrationMediumTest.function`, `PostgreSQLMigrationMediumTest.trigger`, `PostgreSQLMigrationMediumTest.aggregate`, `PostgreSQLMigrationMediumTest.multiLine` |
| P3 | PostgreSQL: `E'...'` (backslash escapes), `U&'...'`, `B'...'`, `X'...'` | sent whole | `E'...'` read with its backslash escapes; the others are plain strings to the splitter, as to Flyway | built | `flyway_ported.rs` | `PostgreSQLSqlStatementBuilderSmallTest`, `PostgreSQLMigrationMediumTest.dollarQuote` |
| P4 | PostgreSQL: `BEGIN ATOMIC ... END` bodies, with `CASE ... END` inside | sent whole | cut at the body's semicolons (no parser), so the database refuses it: write the body in `$$` | differs by design | | - |
| P5 | PostgreSQL: `COPY ... FROM STDIN` with the data in the file | sent whole (sqlx) | as Flyway: the lines up to `\.` are the data, sent with tokio-postgres's COPY | built | `flyway_ported.rs` | `PostgreSQLSqlStatementBuilderSmallTest.copy` (skipped), `PostgreSQLMigrationMediumTest.copy` |
| P6 | MySQL / MariaDB: `DELIMITER $$` changes the delimiter until the next `DELIMITER` | sent whole | as Flyway, as the `mysql` client reads it | built | `flyway_ported.rs` | `MySQLMigrationTestCase.delimiter`, `MySQLMigrationTestCase.storedProcedure`, `MySQLMigrationTestCase.trigger`, `MySQLMigrationTestCase.event` |
| P7 | MySQL / MariaDB: `#` comments; `'...'` and `"..."` strings with backslash escapes; `` `name` `` | sent whole | as Flyway | built | `flyway_ported.rs` | `MySQLSqlStatementBuilderSmallTest`, `MySQLMigrationTestCase.hashComment`, `.doubleQuote`, `.escapeSingleQuote`, `MigrationTestCase.quote`, `MySQLMigrationTestCase.doubleQuote`, `MySQLMigrationTestCase.escapeSingleQuote` |
| P8 | MySQL / MariaDB: `/*!50001 ... */` runs as part of its statement | sent whole | as Flyway | built | `flyway_ported.rs` | `MySQLSqlScriptSmallTest`, `MySQLSqlStatementBuilderSmallTest.isCommentDirective*`, `MySQLMigrationTestCase.dump` |
| P9 | MySQL / MariaDB: `CREATE PROCEDURE / FUNCTION / TRIGGER / EVENT` with `BEGIN ... END` | sent whole | with `DELIMITER`, as Flyway; without it, cut at the body's semicolons (Flyway's parser keeps the body whole), so the database refuses it | differs by design | `flyway_ported.rs` | `MySQLMigrationTestCase.storedProcedure`, `.trigger`, `.event`, `MySQLMigrationTestCase.trigger`, `MySQLMigrationTestCase.event` |
| P10 | MariaDB: `BEGIN NOT ATOMIC ... END` | sent whole | the same as P9 | differs by design | | - |
| P11 | a statement of only comments or blanks is not run | sent whole | as Flyway | built | `flyway_ported.rs` | `SqlScriptSmallTest`, `MigrationTestCase.comment`, `MySQLMigrationTestCase.dump` |
| P12 | PostgreSQL statements that can't run in a transaction make the file run outside one: `CREATE/DROP DATABASE / TABLESPACE / SUBSCRIPTION`, `ALTER SYSTEM`, `CREATE/DROP [UNIQUE] INDEX CONCURRENTLY`, `REINDEX ... SCHEMA/DATABASE/SYSTEM`, `VACUUM`, `DISCARD ALL` | needed `-- no-transaction` or the `.conf` | as Flyway, found by the statement's first words, from Flyway's list (before PostgreSQL 12 also `ALTER TYPE ... ADD VALUE`) | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.index`, `.vacuum`, `PostgreSQLMigrationMediumTest.vacuum` |
| P13 | both kinds in one file (with `mixed` off): "Detected both transactional and non-transactional statements within the same migration (even though mixed is false). Offending statement found at line N: SQL [non-transactional]" | - | as Flyway; `mixed(true)` allows it | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.vacuum` |
| P14 | a statement left open at the end: "Unable to parse statement in PATH at line L col C. See ... for more information. Incomplete statement at line L col C: SQL" | the database's error | the database's own error when that statement runs (the splitter doesn't parse SQL); the statements before it have run | differs by design | | - |
| P15 | placeholders `${name}` filled in (names in any case); one with no value refused: "No value provided for placeholder: ${x}.  Check your configuration!"; built in: `${flyway:defaultSchema}`, `:user`, `:database`, `:timestamp`, `:filename`, `:workingDirectory`, `:table`, `:environment` | none (`${x}` sent as written) | as Flyway, on by default | built | `flyway_ported.rs` | `PlaceholderReplacerSmallTest`, `FlywayMediumTest.failed` |
| P16 | `placeholderReplacement=false`, for all files or in one file's `.conf` | - | as Flyway | built | `flyway_ported.rs` | `FlywayMediumTest.noPlaceholderReplacement`, `FlywayMediumTest.placeholderDisabled` |
| P17 | each statement keeps its line number, for errors | - | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.failedMigration` |
| P18 | sqlx's `-- no-transaction` first line | ran the file outside a transaction | still does: files written for the releases before keep running as they did (Flyway reads the line as a comment and runs the file in a transaction); a `.sql.conf` setting wins | differs by design | | - |
| P19 | a placeholder with no value: the error names where its statement starts | - | names the placeholder's own line and column (there is no parser to know where the statement starts) | differs by design | `flyway_ported.rs` | `FlywayMediumTest.failed` |

## Running a file (X)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| X1 | PostgreSQL: two connections, one holding the lock and writing the history, one running the files | one sqlx connection | as Flyway, both from the app's own connection code | built | | - |
| X2 | MySQL / MariaDB: one connection | one sqlx connection | one connection from the app's own connection code | built | | - |
| X3 | each file in its own transaction (PostgreSQL `BEGIN`/`COMMIT`; MySQL / MariaDB autocommit off, then `COMMIT`) | sqlx's transaction | as Flyway: PostgreSQL `BEGIN` ... `COMMIT`; MySQL / MariaDB `SET autocommit=0` ... `COMMIT`, which is what Connector/J sends for `setAutoCommit(false)` | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.lock` |
| X4 | a file outside a transaction: each statement commits on its own | the same (sqlx) | the same | same | | - |
| X5 | PostgreSQL, a file in a transaction fails: rolled back, no history row, "Migration of ... failed! Changes successfully rolled back." | rolled back, no row | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.failedMigration`, `MigrationTestCase.futureFailedMigration`, `MigrationTestCase.futureFailedMigrationIgnoreAvailableMigrations`, `FlywayMediumTest.repairFirst`, `FlywayMediumTest.repeatableFailed`, `PostgreSQLMigrationMediumTest.warning` |
| X6 | MySQL / MariaDB (DDL commits on its own), or a file outside a transaction, fails: a failed row (`success` false), "Migration of ... failed! Please restore backups and roll back database and code!" | a failed sqlx row | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.failedMigration`, `MigrationTestCase.repair`, `FlywayMediumTest.repairFirst`, `FlywayMediumTest.repeatableFailed` |
| X7 | the error names the file, SQL state, error code, message, location and line: "Failed to execute script F\n..." | the database's error | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.failedMigration`, `MigrationTestCase.futureFailedMigrationIgnoreAvailableMigrations` |
| X8 | what the database warns of is logged: "DB: message" | sqlx logged PostgreSQL notices | as Flyway: PostgreSQL's notices at INFO (state `00000`), MySQL / MariaDB `SHOW WARNINGS` at WARN | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.warning` |
| X9 | before each file and each history write: PostgreSQL `SET ROLE` back to the login; MySQL / MariaDB user variables cleared, `foreign_key_checks` and `sql_safe_updates` put back | nothing | as Flyway | built | | - |
| X10 | statements run as plain text, not prepared | sqlx's simple query | the same | same | | - |
| X11 | DEBUG "Executing SQL: ..." for each statement | - | as Flyway | built | | - |
| X12 | `execution_time` in milliseconds | nanoseconds (sqlx) | as Flyway | built | | - |
| X13 | the app's connection settings (TLS, `connect_timeout`, `init_command`, MySQL session settings) | sqlx's copy of them | the app's own connection code, so the two can't drift | built | | - |
| X14 | a MySQL / MariaDB warning's line carries the SQL state Connector/J gives it from its own table of codes | - | the state is empty (the server sends none with a warning; the table is the JDBC driver's): `(SQL State:  - Error Code: 1050)` | differs by design | | - |
| X15 | MariaDB Connector/J puts `(conn=N) ` before a server's message | - | not added (the JDBC driver's) | differs by design | | - |
| X16 | a PostgreSQL error's `Message` line as PgJDBC writes it: `ERROR: message`, then `Detail:`, `Hint:`, `Position:`, `Where:` lines | - | the same layout, from tokio-postgres's fields | built | | - |
| X17 | `outputQueryResults` (on): a query's rows logged at INFO as Flyway's ASCII table ("No rows returned" when empty; NULL as empty); MySQL / MariaDB column headers as JDBC's `getColumnName` (the column's own name, else its alias) | - | as Flyway; `output_query_results(false)` turns it off | built | | - |
| X18 | the session a file runs in is the JDBC driver's (the JVM's time zone; MySQL's own `sql_mode`) | sqlx's (UTC; `PIPES_AS_CONCAT` and `NO_ENGINE_SUBSTITUTION` added to `sql_mode`) | the app's session (UTC, UTF-8; on MySQL / MariaDB the same `sql_mode` additions): PostgreSQL's `installed_on` is written in UTC | differs by design | | - |
| X19 | a failed statement's error shows the statement only with `-X` ("Run Flyway with -X option to see the actual statement causing the problem") | - | shown when DEBUG is on for `ekbatan::migration`, else "Enable DEBUG logging for ekbatan::migration to see the actual statement causing the problem" | built | `flyway_ported.rs` | `MigrationTestCase.failedMigration` |

## The history table (H)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| H1 | one table, `flyway_schema_history` (`table`), in the connection's schema (PostgreSQL `current_schema`, MySQL / MariaDB the URL's database) | `_sqlx_migrations` and `_ekbatan_migrations` | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.tableExists`, `PostgreSQLMigrationMediumTest.emptySearchPath` |
| H2 | PostgreSQL: Flyway's `CREATE TABLE` (column types, `flyway_schema_history_pk`, index `flyway_schema_history_s_idx`) | - | the same text | built | `flyway_ported.rs` | `MigrationTestCase.columnExists` |
| H3 | MySQL / MariaDB: Flyway's `CREATE TABLE` (`installed_on TIMESTAMP`, `success BOOL`) | - | the same text | built | `flyway_ported.rs` | `MigrationTestCase.columnExists` |
| H4 | created when first needed, tried up to 10 times a second apart; INFO "Creating Schema History table X ..." | - | as Flyway | built | | - |
| H5 | `installed_rank` is the last one plus 1, from 1 | - | as Flyway | built | | - |
| H6 | `version` as written (display text); empty for repeatables | a 64-bit number | as Flyway | built | | - |
| H7 | `description` cut to 200 characters (197 and `...`), `script` to 1000 | not cut | as Flyway | built | | - |
| H8 | `type` `SQL`, `BASELINE`, `DELETE`; `SCHEMA` is read | - | as Flyway (`SCHEMA` written when `createSchemas` creates the history's schema, S4) | built | `flyway_ported.rs` | `DbBaselineTest.schemaMarkerPresentAndBaselineVersionZero` |
| H9 | `checksum` signed 32-bit; empty for a baseline row | SHA-384 bytes | as Flyway | built | | - |
| H10 | `installed_by`: PostgreSQL `current_user`, MySQL / MariaDB the user part of `USER()`; `installedBy` overrides | - | as Flyway; `installed_by(...)` overrides | built | `flyway_ported.rs` | `FlywayMediumTest.installedBy` |
| H11 | `installed_on` by the database's default | the same | the same | same | | - |
| H12 | a type in the table that Flyway doesn't know is refused | warned | as Flyway | built | | - |
| H13 | read ordered by `installed_rank`; a table not there yet is INFO "Schema history table X does not exist yet" | - | as Flyway | built | | - |
| H14 | MySQL / MariaDB: `SELECT * FROM <table> FOR UPDATE` before writing a row | - | as Flyway | built | | - |
| H15 | a table Flyway wrote is carried on by ekbatan-rs, and the other way round | - | both ways | built | | - |

## The lock (L)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| L1 | PostgreSQL: `pg_try_advisory_xact_lock(0x466C79776179 + Java hash of "schema"."table")`, inside a transaction | sqlx's `pg_advisory_lock` on its own key | as Flyway, the same key | built | `flyway_ported.rs` | `ConcurrentMigrationTestCase.migrateConcurrently` |
| L2 | PostgreSQL: tried every second, 50 more times (`lockRetryCount`), then "Number of retries exceeded while attempting to acquire PostgreSQL advisory lock. ..." | waited forever | as Flyway; `lock_retry_count(-1)` waits forever | built | | - |
| L3 | PostgreSQL, `postgresql.transactional.lock=false`: `pg_try_advisory_lock` and `pg_advisory_unlock`, one connection | - | as Flyway; `postgresql_transactional_lock(false)` | built | | - |
| L4 | MySQL / MariaDB: `GET_LOCK('Flyway-<Java hash of `db`.`table`>', 10)` until taken, 100 ms apart; `RELEASE_LOCK` after | `GET_LOCK` on sqlx's name | as Flyway, the same name | built | `flyway_ported.rs` | `ConcurrentMigrationTestCase.migrateConcurrently`, `MySQLMigrationTestCase.lockOnConnectionReUse` |
| L5 | the lock is taken for each file, and the history read again each time | once for the whole run | as Flyway | built | `flyway_ported.rs` | `ConcurrentMigrationTestCase`, `ConcurrentMigrationTestCase.migrateConcurrently` |
| L6 | `validate` and `info` take no lock | - | as Flyway | built | | - |
| L7 | `repair` and `baseline` take no lock | `repair` took it | they take it: a repair racing a migration could remove a row the migration is writing; `baseline` takes it to create the table, as Flyway | differs by design | | - |
| L8 | nothing logged while waiting | INFO "waiting for the migration lock" | as Flyway: nothing at INFO while waiting | built | | - |
| L9 | MySQL / MariaDB on a Galera or Percona XtraDB cluster (`wsrep_on`): a lock table instead of `GET_LOCK` | - | not built: needs such a cluster to test, and is rare | left out | | - |

## migrate (M)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| M1 | validates first (`validateOnMigrate`), ignoring pending files and `ignoreMigrationPatterns` (`*:future`) | own checks | as Flyway | built | | - |
| M2 | a schema with objects but no history table is refused: "Found non-empty schema(s) S but no schema history table. Use baseline() or set baselineOnMigrate to true to initialize the schema history table." | migrated it | as Flyway (the old tables are converted first, K1) | built | `flyway_ported.rs` | `MigrationTestCase.nonEmptySchema`, `.isSchemaEmpty`, `MigrationTestCase.isSchemaEmpty` |
| M3 | creates the history table when it isn't there | created sqlx's | as Flyway | built | `flyway_ported.rs` | `FlywayMediumTest.emptyLocations` |
| M4 | INFO "Current version of schema S: V" (`<< Empty Schema >>` when none) | own words | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.isSchemaEmpty` |
| M5 | one file at a time: versioned in order, then repeatables | the same | the same | same | `flyway_ported.rs` | `MigrationTestCase.migrate`, `FlywayMediumTest.outOfOrderInOrder` |
| M6 | a file below the current version: not run, refused by validation as ignored; `outOfOrder` runs it, "[out of order]" | refused | as Flyway; `out_of_order(true)` runs it | built | `flyway_ported.rs` | `MigrationTestCase.outOfOrderMultipleRankIncrease`, `FlywayMediumTest.outOfOrder` |
| M7 | with `outOfOrder`: INFO "outOfOrder mode is active. Migration of schema S may not be reproducible." | - | as Flyway | built | | - |
| M8 | a version newer than every file: WARN "Schema S has a version (V) that is newer than the latest available migration (W) !" | warned, own words | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.twoAppliedOneFuture`, `FlywayMediumTest.futureMigrations` |
| M9 | a failed row: "Schema S contains a failed migration to version V !" (repeatable: "contains a failed repeatable migration (\"D\") !"); a failed future one only warned | refused | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.futureFailedMigration`, `.futureFailedMigrationIgnoreAvailableMigrations`, `MigrationTestCase.futureFailedMigrationIgnore`, `MigrationTestCase.futureFailedMigrationIgnoreAvailableMigrations`, `FlywayMediumTest.repeatableFailed` |
| M10 | a repeatable whose checksum changed runs again; unchanged, not | the same | the same | same | `flyway_ported.rs` | `FlywayMediumTest.repeatable` |
| M11 | a repeatable not run yet runs after the versioned files | the same | the same | same | `flyway_ported.rs` | `FlywayMediumTest.repeatable`, `FlywayMediumTest.repeatableOnly` |
| M12 | INFO "Migrating schema S to version \"V - D\"" (" [out of order]", " [non-transactional]"); "Migrating schema S with repeatable migration \"D\"" | own words | as Flyway | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.vacuum` |
| M13 | INFO "Successfully applied N migration(s) to schema S, now at version vV (execution time MM:SS.mmms)"; "Schema S is up to date. No migration necessary." | own words | as Flyway | built | | `TimeFormatSmallTest.format` |
| M14 | `target` (default latest): later files are not run (above target) | - | as Flyway; `target(...)` | built | `flyway_ported.rs` | `MigrationTestCase.target`, `FlywayMediumTest.info`, `FlywayMediumTest.migrateWithTargetCurrent` |
| M15 | the result: initial and final version, files run, warnings | whole-number versions | versions as written; no warnings list (Flyway's open-source edition never fills it) | built | | - |
| M16 | `baselineOnMigrate`: a non-empty schema without history gets a baseline row first | - | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.nonEmptySchemaWithInitOnMigrate`, `MigrationTestCase.nonEmptySchemaWithInitOnMigrateHighVersion`, `FlywayMediumTest.baselineOnMigrate`, `FlywayMediumTest.baselineOnMigrateCheck`, `FlywayMediumTest.baselineOnMigrateSkipFailed` |
| M17 | files at or below the baseline are not run (below baseline) | - | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.belowBaseline`, `MigrationTestCase.nonEmptySchemaWithInitOnMigrateHighVersion`, `FlywayMediumTest.baselineRepair`, `FlywayMediumTest.baselineOnMigrateSkipFailed` |
| M18 | a file with no statements is recorded as run | refused by sqlx? | as Flyway | built | | - |
| M19 | two processes at once: the second waits for the lock, then finds nothing to do | the same (sqlx's lock) | as Flyway | built | `flyway_ported.rs` | `ConcurrentMigrationTestCase.migrateConcurrently` |
| M20 | a process killed in the middle of a file: PostgreSQL rolls it back; MySQL / MariaDB keep what was done, no row | the same | the same, proved | same | | - |
| M21 | `group` (all pending files in one transaction) | - | not built: rarely used, and MySQL / MariaDB commit DDL anyway | left out | | - |
| M22 | `skipExecutingMigrations` (record without running) | - | not built: rarely used, and easy to misuse | left out | | - |
| M23 | baseline migrations: on a database with nothing applied, the newest `B` file at or below `target` runs (recorded as `SQL_BASELINE`) instead of the versioned files up to it ("Below Baseline", its own version "Ignored (Baseline)"); once anything is applied, `B` files are skipped ("Ignored", no validation error) | - | as Flyway | built | | - |
| M24 | no migration on disk: INFO "No migrations found on disk.\nHere are some relevant configuration settings." and a table of the settings | - | as Flyway | built | | - |
| M25 | INFO "Database: <url> (PostgreSQL 17.6)", the banner ("Flyway OSS Edition ...") and the version-support lines | - | not logged: a URL can hold a password, and the banner names a product that isn't running | left out | | - |

## validate (V)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| V1 | `validate()` on its own | only inside migrate | `Migrator::builder()...validate()` | built | `flyway_ported.rs` | `MigrationTestCase.validateFails`, `.validateMoreAppliedThanAvailable`, `MigrationTestCase.validateMoreAppliedThanAvailable`, `FlywayMediumTest.validateApplied` |
| V2 | "Detected failed migration to version V (D).\nPlease remove any half-completed changes then run repair to fix the schema history." | own words | Flyway's words | built | | `MigrationInfoImplSmallTest.validateFailed` |
| V3 | "Detected failed repeatable migration: D.\nPlease remove ..." | own words | Flyway's words | built | `flyway_ported.rs` | `FlywayMediumTest.repeatableFailed` |
| V4 | "Detected applied migration not resolved locally: V.\nIf you removed this migration intentionally, run repair to mark the migration as deleted." | own words | Flyway's words | built | `flyway_ported.rs` | `MigrationInfoImplSmallTest.validateFuture`, `MigrationInfoServiceImplSmallTest.missing`, `MigrationTestCase.validateFails`, `MigrationTestCase.validateMoreAppliedThanAvailable`, `FlywayMediumTest.missingMigrations`, `FlywayMediumTest.missingMigrationsNotAllowed`, `FlywayMediumTest.futureMigrationsNotAllowed`, `FlywayMediumTest.validateMissing` |
| V5 | "Detected resolved migration not applied to database: V.\nTo ignore this migration, set -ignoreMigrationPatterns='*:ignored'. To allow executing this migration, set -outOfOrder=true." | own words | Flyway's words | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.oneAppliedOneSkipped`, `FlywayMediumTest.outOfOrder`, `FlywayMediumTest.validateOutOfOrder` |
| V6 | pending files refused by `validate()` (not by migrate): "Detected resolved migration not applied to database: V.\nTo fix this error, either run migrate, or set -ignoreMigrationPatterns='*:pending'." | - | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.onlyPending`, `FlywayMediumTest.repeatableFailed`, `FlywayMediumTest.validateOutOfOrder`, `FlywayMediumTest.validateNotApplied`, `FlywayMediumTest.validateWithPendingWithoutTarget`, `FlywayMediumTest.validateWithPendingWithTarget` |
| V7 | "Detected outdated resolved repeatable migration that should be re-applied to database: D.\nRun migrate to execute this migration." (validate only) | - | as Flyway | built | | - |
| V8 | "Migration type mismatch for migration X\n-> Applied to database : A\n-> Resolved locally    : B\nEither revert the changes to the migration, or run repair to update the schema history." | - | as Flyway | built | | - |
| V9 | the same for a checksum | own words | Flyway's words | built | `flyway_ported.rs` | `MigrationInfoImplSmallTest.validate`, `MigrationTestCase.validateMoreAppliedThanAvailable`, `FlywayMediumTest.repairDescription` |
| V10 | the same for a description | own words | Flyway's words | built | | - |
| V11 | applied versions newer than every file are allowed (`*:future`); refused without that pattern | allowed, warned | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.twoAppliedOneFuture`, `MigrationTestCase.validateFails`, `MigrationTestCase.validateMoreAppliedThanAvailable`, `FlywayMediumTest.futureMigrations`, `FlywayMediumTest.futureMigrationsNotAllowed` |
| V12 | `ignoreMigrationPatterns`: `type:state`, type `versioned`, `repeatable` or `*`, state `missing`, `pending`, `ignored`, `future` or `*`; anything else refused | - | as Flyway | built | `flyway_ported.rs` | `FlywayMediumTest.missingMigrations` |
| V13 | the refusal: "Validate failed: Migrations have failed validation\n<each problem>\nNeed more flexibility with validation rules? Learn more: <link>" | a list | Flyway's words | built | `flyway_ported.rs` | `FlywayMediumTest.missingMigrationsNotAllowed`, `FlywayMediumTest.futureMigrationsNotAllowed`, `FlywayMediumTest.validateNotApplied` |
| V14 | INFO "Successfully validated N migrations (execution time ...)"; WARN "No migrations found. Are your locations set up correctly?" | warned, own words | as Flyway | built | `flyway_ported.rs` | `FlywayMediumTest.validateApplied`, `FlywayMediumTest.validateEmpty` |
| V15 | nothing at or below the baseline is checked | - | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.checkValidationWithInitRow`, `FlywayMediumTest.baselineRepair` |
| V16 | a migration marked deleted is no longer checked | the same | as Flyway | built | | - |

## repair (RP)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| RP1 | removes failed rows; when none, INFO "Repair of failed migration in Schema History table T not necessary. No failed migration detected." | removed them | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.repair`, `FlywayMediumTest.repairFirst`, `FlywayMediumTest.baselineRepair` |
| RP2 | an applied file that is gone gets a `DELETE` row, INFO "Repairing Schema History table for version \"V\" (Marking as DELETED)  ..." | moved its row to `_ekbatan_migrations` | as Flyway | built | | - |
| RP3 | versions newer than every file are not marked (`*:future`) | left alone | as Flyway | built | | - |
| RP4 | an applied file's changed checksum, description or type is written over | checksum and description | as Flyway | built | `flyway_ported.rs` | `MigrationTestCase.repairChecksum`, `FlywayMediumTest.repairDescription` |
| RP5 | a repeatable is realigned only when it differs by placeholders alone | - | as Flyway | built | | - |
| RP6 | INFO "Successfully repaired schema history table T (execution time ...)." and Flyway's notes | own words | as Flyway | built | | - |
| RP7 | all in one transaction | the same | the same | same | | - |
| RP8 | the result: rows removed, marked deleted, realigned | the same | the same, versions as written | same | | - |

## baseline (B)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| B1 | `baseline()`: the table with one row: rank 1, `baselineVersion` (1), `<< Flyway Baseline >>`, type `BASELINE`, no checksum; INFO "Successfully baselined schema with version: V" | - | as Flyway | built | `flyway_ported.rs` | `DbBaselineTest.newBaseline`, `MigrationTestCase.nonEmptySchemaWithInit`, `.checkValidationWithInitRow`, `MigrationTestCase.tableExists`, `MigrationTestCase.checkValidationWithInitRow`, `FlywayMediumTest.infoBaseline` |
| B2 | the same baseline again: INFO "Schema history table T already initialized with (V,D). Skipping." | - | as Flyway | built | `flyway_ported.rs` | `DbBaselineTest.sameBaselineMarkerPresentWithoutMigrations`, `FlywayMediumTest.baselineAgainWithSameVersion`, `FlywayMediumTest.baselineAfterInit`, `DbBaselineTest.sameBaselineMarkerPresentWithMigrations` |
| B3 | another baseline: "Unable to baseline schema history table T with (V,D) as it has already been baselined with (V2,D2)\n..." | - | as Flyway | built | `flyway_ported.rs` | `DbBaselineTest.differentBaselineMarkerVersionPresent`, `.differentBaselineMarkerDescriptionPresent`, `FlywayMediumTest.baselineAgainWithDifferentVersion`, `DbBaselineTest.differentBaselineMarkerDescriptionPresent` |
| B4 | migrations already run: "Unable to baseline schema history table T with (V,D) as it already contains migrations\n..." | - | as Flyway | built | `flyway_ported.rs` | `DbBaselineTest.newBaselineWithMigrations` |
| B5 | an empty table: "... as it already exists, and is empty.\nDelete the schema history table, and run baseline again." | - | as Flyway | built | | - |
| B6 | `baselineVersion`, `baselineDescription` | - | `baseline_version(...)`, `baseline_description(...)` | built | `flyway_ported.rs` | `MigrationTestCase.checkValidationWithInitRow`, `MigrationTestCase.nonEmptySchemaWithInit` |
| B7 | baseline at version 0 with a schema marker refused | - | as Flyway: schema markers are written by `createSchemas` (S4) | built | `flyway_ported.rs` | `DbBaselineTest.schemaMarkerPresentAndBaselineVersionZero` |

## info (I)

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| I1 | `info()`: every migration, applied or not, with its state (Pending, Success, Failed, Outdated, Superseded, Deleted, Missing, Future, Ignored, Below Baseline, Baseline, Above Target) | - | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest` (all 10 cases), `FlywayMediumTest.info`, `FlywayMediumTest.infoBaseline`, `FlywayMediumTest.outOfOrderInOrder`, `FlywayMediumTest.repeatable` |
| I2 | the current version: the highest applied one | - | as Flyway | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.allApplied`, `MigrationTestCase.migrate`, `FlywayMediumTest.info` |
| I3 | the order: applied ones by rank, then the rest | - | as Flyway | built | `flyway_ported.rs` | `MigrationInfoImplSmallTest.compareToRepeatable`, `MigrationTestCase.nonEmptySchemaWithInitOnMigrate`, `MigrationTestCase.nonEmptySchemaWithInitOnMigrateHighVersion`, `MigrationTestCase.outOfOrderMultipleRankIncrease`, `FlywayMediumTest.info`, `FlywayMediumTest.baselineRepair`, `FlywayMediumTest.outOfOrder` |
| I4 | a table printout (`MigrationInfoDumper`) | - | not built: the list is returned; printing is the app's | left out | | - |

## Settings (S)

Flyway's settings that touch migrate, validate, repair, baseline or info. Java's Ekbatan runs
every one at its default (`FlywayMigrator` sets only the data source and the locations); so does
ekbatan-rs unless told otherwise on `Migrator::builder()`.

| ID | Flyway 13.10.3 | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| S1 | `locations` (default `db/migration` on the classpath); none given: Flyway reads none, Java's `FlywayMigrator` its default; a blank one refused (Java: "locations cannot contain blank values") | folders and embedded files, default `migrations`; none given refused | the same default (a Rust crate has no classpath); none given is the default, as in Java's `FlywayMigrator`; a blank one refused with Java's message | built | `flyway_ported.rs`, `migration::tests` (2) | `FlywayMediumTest.noLocations` |
| S2 | `table` | - | `table(...)` | built | `flyway_ported.rs` | `MigrationTestCase.customTableName`, `.tableExists`, `.columnExists`, `MigrationTestCase.tableExists`, `FlywayMediumTest.baselineOnMigrate` |
| S3 | `tablespace` | - | not built: rarely used | left out | | - |
| S4 | `schemas`, `defaultSchema`, `createSchemas` | - | `createSchemas` built for the one schema the history lives in (`create_schemas(false)` turns it off, with Flyway's warning); `schemas` and `defaultSchema` not built: the history lives where the connection points, as in every Ekbatan app; with no schema (PostgreSQL's `search_path` empty, no database in a MySQL URL) Flyway's first sentence, "Unable to determine schema for the schema history table.", then where to set one, in place of its `defaultSchema` advice | built | `flyway_ported.rs` | `DbBaselineTest.schemaMarkerPresentAndBaselineVersionZero`, `PostgreSQLMigrationMediumTest.emptySearchPath` |
| S5 | `sqlMigrationPrefix` (`V`) | - | `sql_migration_prefix(...)` | built | `flyway_ported.rs` | `MigrationInfoHelperSmallTest.extractSchemaVersionWithVUnderscorePrefix`, `MigrationTestCase.validateFails` |
| S6 | `repeatableSqlMigrationPrefix` (`R`) | - | `repeatable_sql_migration_prefix(...)` | built | | - |
| S7 | `sqlMigrationSeparator` (`__`) | - | `sql_migration_separator(...)` | built | `flyway_ported.rs` | `MigrationInfoHelperSmallTest.extractSchemaVersionCustomSeparator`, `FlywayMediumTest.noDescription` |
| S8 | `sqlMigrationSuffixes` (`.sql`) | - | `sql_migration_suffixes(...)` | built | `flyway_ported.rs` | `MigrationTestCase.validateFails`, `FlywayMediumTest.noDescription` |
| S9 | `validateMigrationNaming` (false) | - | `validate_migration_naming(...)` | built | `flyway_ported.rs` | `FlywayMediumTest.repeatableVersion` |
| S10 | `encoding` (UTF-8), `detectEncoding` | - | not built: UTF-8 only | left out | | - |
| S11 | `placeholderReplacement` (true) | - | `placeholder_replacement(...)` | built | `flyway_ported.rs` | `FlywayMediumTest.noPlaceholderReplacement`, `FlywayMediumTest.placeholderDisabled` |
| S12 | `placeholders` | - | `placeholder(name, value)` | built | | `PlaceholderReplacerSmallTest.antStylePlaceholders` |
| S13 | `placeholderPrefix` (`${`), `placeholderSuffix` (`}`), `placeholderSeparator` (`:`) | - | `placeholder_prefix`, `placeholder_suffix`, `placeholder_separator` | built | | `PlaceholderReplacerSmallTest.exoticPlaceholders` |
| S14 | `scriptPlaceholderPrefix`, `scriptPlaceholderSuffix` | - | for script migrations (Flyway Teams) | n/a | | - |
| S15 | `target` (latest; `current`, `next`, a version) | - | `target(...)` | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.oneAppliedOneSkippedCurrent`, `MigrationTestCase.target`, `FlywayMediumTest.info`, `FlywayMediumTest.currentEmpty`, `FlywayMediumTest.validateWithPendingWithTarget`, `FlywayMediumTest.migrateWithTargetCurrent` |
| S16 | `failOnMissingTarget`: a target version with no file fails, unless written `5?` | - | Flyway 13.10.3 writes it as a `?` after the target: `target("5?")` doesn't fail on a missing version 5 | built | | - |
| S17 | `outOfOrder` (false) | refused | `out_of_order(...)` | built | `flyway_ported.rs` | `MigrationInfoServiceImplSmallTest.twoAppliedOnePending`, `MigrationTestCase.outOfOrderMultipleRankIncrease`, `FlywayMediumTest.outOfOrder`, `FlywayMediumTest.validateOutOfOrder` |
| S18 | `ignoreMigrationPatterns` (`*:future`) | - | `ignore_migration_patterns(...)` | built | `flyway_ported.rs` | `MigrationTestCase.validateFails`, `MigrationTestCase.futureFailedMigration`, `MigrationTestCase.futureFailedMigrationIgnore`, `FlywayMediumTest.missingMigrations`, `FlywayMediumTest.futureMigrations` |
| S19 | `validateOnMigrate` (true) | - | `validate_on_migrate(...)` | built | `flyway_ported.rs` | `FlywayMediumTest.outOfOrder` |
| S20 | `baselineOnMigrate` (false) | - | `baseline_on_migrate(...)` | built | `flyway_ported.rs` | `MigrationTestCase.nonEmptySchemaWithInitOnMigrate`, `FlywayMediumTest.baselineOnMigrate`, `FlywayMediumTest.baselineOnMigrateCheck` |
| S21 | `baselineVersion` (1), `baselineDescription` (`<< Flyway Baseline >>`) | - | `baseline_version(...)`, `baseline_description(...)` | built | `flyway_ported.rs` | `MigrationTestCase.nonEmptySchemaWithInitOnMigrate`, `FlywayMediumTest.baselineAgainWithSameVersion` |
| S22 | `executeInTransaction` (true) | - | `execute_in_transaction(...)` | built | | - |
| S23 | `mixed` (false) | - | `mixed(...)` | built | `flyway_ported.rs` | `PostgreSQLMigrationMediumTest.vacuum`, `PostgreSQLMigrationMediumTest.index` |
| S24 | `group` (false) | - | see M21 | left out | | - |
| S25 | `installedBy` | - | `installed_by(...)` | built | `flyway_ported.rs` | `FlywayMediumTest.installedBy` |
| S26 | `skipExecutingMigrations` (false) | - | see M22 | left out | | - |
| S27 | `lockRetryCount` (50) | - | `lock_retry_count(...)` | built | | - |
| S28 | `postgresql.transactional.lock` (true) | - | `postgresql_transactional_lock(...)` | built | | - |
| S29 | `failOnMissingLocations` (false) | - | `fail_on_missing_locations(...)` | built | | - |
| S30 | `clean`, `cleanDisabled` | - | not built: dropping every object is not an app's job at startup | left out | | - |
| S31 | `callbacks`, `callbackLocations`, `skipDefaultCallbacks` | - | see R13 | left out | | - |
| S32 | `resolvers`, `skipDefaultResolvers`, Java migrations | - | migrations in code are not built (as before) | left out | | - |
| S33 | `batch`, `stream` | - | JDBC batching; each statement runs alone | n/a | | - |
| S34 | `errorOverrides`, `dryRunOutput`, `cherryPick`, `undo` | - | Flyway Teams only | n/a | | - |
| S35 | `connectRetries`, `connectRetriesInterval`, `initSql`, `jdbcProperties`, `url`, `user`, `password` | - | the app's `DataSourceConfig` (`connect_timeout`, `init_command`, `dataSourceProperties`) | n/a | | - |
| S36 | `environment`, `provisionMode`, `reportEnabled`, `loggers`, `outputType`, `color`, `kerberosConfigFile`, `jarDirs`, `powershellExecutable`, `communityDBSupportEnabled`, `pluginConfigurations`, `propertyResolvers` | - | Flyway's command line and plugins | n/a | | - |
| S37 | `baselineMigrationPrefix` (`B`) | - | `baseline_migration_prefix(...)` | built | | - |
| S38 | `outputQueryResults` (true) | - | `output_query_results(...)`, see X17 | built | | - |

## Java's Ekbatan around Flyway (J)

| ID | Java's Ekbatan (`FlywayMigrator`) | ekbatan-rs before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| J1 | every shard of `ShardingConfig` migrated, each named `name (group:member)` | the same | the same | same | | - |
| J2 | INFO "Migrating {label}", then "{label} is at version V (N applied)" | other words | Java's words | built | | - |
| J3 | on failure ERROR "Migrating {label} failed", then "Stopped at {label}; already migrated: [...]" | the same | the same | same | | - |
| J4 | the shard and target in the log context (MDC `ekbatanShard`, `ekbatanTarget`) | - | the same names as `tracing` span fields | built | | - |

## Converting the old history (K, ekbatan-rs only)

Not Flyway rows: what a database migrated by the sqlx release gets on its first start under this
one.

| ID | What | before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| K1 | `_sqlx_migrations` and `_ekbatan_migrations` become `flyway_schema_history` rows, once, on the first `migrate`, `repair` or `baseline` | - | every row kept: numbered rows by version, repeatable runs and deleted marks by rank, merged by when they were written (a numbered row first at the same time); `installed_by` is the login moving them, times and execution times (nanoseconds to milliseconds) copied | built | | - |
| K2 | a version is written as its file writes it (`V0001` gives `0001`, as Flyway would) | - | from the file; from the number when the file is gone (`V3__gone.sql` as the script) | built | | - |
| K3 | a checksum: the file's CRC-32 when the file is the one that ran (the SHA-384 matches, line endings and a byte-order mark aside, as the releases before compared) | - | a numbered migration changed after it was applied stops the move, as it stopped those releases (Flyway's validate accepts an empty checksum, so leaving it empty would hide the edit); `repair` moves the history recording the file as it is now, reported as aligned; empty for a gone file, a repeatable's earlier text (it runs again, as before) and a failed row's edited file | built | | - |
| K4 | failed rows, repeatable runs, and `repair`'s deletions (a deleted version gets its applied row back, then the `DELETE` row) | - | as Flyway would have them; a deleted version's applied row carries the time of the repair, the history before kept no other | built | | - |
| K5 | done under the new lock and sqlx's old one, so a process of either release waits | - | the new lock, then sqlx's (PostgreSQL `pg_advisory_lock`, MySQL / MariaDB `GET_LOCK` on sqlx's name); written in one transaction on PostgreSQL; on MySQL / MariaDB the table is created, then the rows and the mark in one transaction, and a table left empty by a crash between is moved into | built | | - |
| K6 | the old tables are kept, with one added row that stops a release before this one from migrating again | - | a successful row at version 9223372036854775807 ("moved to flyway_schema_history by a newer release: migrations are recorded there now"): a release before this one starts when it has nothing to apply (a rolling deploy), with a warning naming the row, and refuses a numbered migration it would apply | built | | - |
| K7 | `validate` and `info` read the old tables without writing | - | they show the history as it will be moved; `validate` refuses what would stop the move | built | | - |
| K8 | a history both in the old tables and in Flyway's | - | refused, naming both and what to drop | built | | - |

## One driver (D, ekbatan-rs only)

| ID | What | before | after | decision | tests | Flyway test |
| --- | --- | --- | --- | --- | --- | --- |
| D1 | migrations connect with the app's own connection code and `DataSourceConfig` | sqlx | the app's code | built | `wallet-example/tests/driver_settings.rs`, `tls.rs`, `pg_environment.rs`, and every migration test | - |
| D2 | sqlx gone from the workspace (`cargo tree` shows none) | in 4 crates | gone | built | `ekbatan/tests/one_driver.rs` | - |
| D3 | schemagen reads the catalog with the app's driver | sqlx | the app's driver | built | `ekbatan-schemagen` tests; wallet-example's `build.rs` on the three databases | - |
| D4 | no password in any log, error or `Debug` output | - | proved with a real password | built | `migration_rules.rs` `password_never_shown`, `connection_provider.rs`, `tls.rs` | - |
