# MySQL: the event log's JSON columns as text

The user's decision of 2026-12-21: on MySQL, `eventlog.events` and `eventlog.event_notifications`
keep `action_params` and `payload` as text with a JSON check, in all three ports (Rust, Python,
Java), instead of MySQL's `JSON` type.

```sql
action_params   LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(action_params)),
payload         LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin CHECK (JSON_VALID(payload)),
```

## What was measured

| fact | how |
| --- | --- |
| MySQL's `JSON` keeps every number with a fraction as a double; a query gives it back short (`19.99`), `120.50` as `120.5`, keys in MySQL's order | MySQL 8.4.13 and 26.7.0, `JSON_TYPE` = `DOUBLE` |
| Debezium prints a stored double with `Double.toString`, and as `new BigDecimal(double)` when that has an `E` (10,000,000 or more, below 0.001): `12345678.91` arrives as `12345678.9100000001490116119384765625` | end-to-end run; `JsonStringFormatter.value(double)` in mysql-binlog-connector-java 0.41.5 (Debezium 3.7.0.Final), disassembled |
| The text column keeps the JSON byte for byte; `not json` is refused (ERROR 3819); a NULL payload is let through | MySQL 8.4.13 and 26.7.0 |
| `utf8mb4` must be spelled out: a plain `LONGTEXT` in a `latin1` database refused Persian text in all three ports | end-to-end run |
| Text is cheaper: writes about 20% faster, reads about 3 times faster, 10% smaller (200,000 event rows) | MySQL 8.4, three rounds |
| Debezium sends the text column as a plain string, also with `utf8mb4_bin`; Java's Avro and Protobuf transforms take it; the readers of all three ports read all three forms | end-to-end run, 8 Debezium runs |
| The `ALTER ... MODIFY` with the check works, copies the table (`ALGORITHM=INPLACE` refused), keeps old rows in MySQL's text, writes new rows exactly; Debezium streams through it | MySQL 8.4.13 and 26.7.0; live run with 4 connectors |
| Rust and Python already send plain text; Java 1.3.2 sends `CAST(? AS JSON)` (jOOQ's `SQLDataType.JSON` on MySQL), which MySQL rewrites even into a text column | 0 of 12, 0 of 6, 6 of 6 INSERTs with the cast |

The run's scripts and logs: the session scratchpad's `mysql-text-e2e/` (not kept in the repo).

## Rows

| # | port | what | status |
| --- | --- | --- | --- |
| R1 | Rust | wallet-example's MySQL migration and the two MySQL examples' | done (EKB-0225) |
| R2 | Rust | `exact_event_json`: on all four databases the row keeps `120.50`, `19.99` and the balance's own places, each handler's copy is the row byte for byte, the handler is given `120.50`; text that is not JSON is refused (PostgreSQL, MySQL, MariaDB). Fails on MySQL's old `JSON` table (`"initialBalance": 120.5`, keys reordered) | done (EKB-0225) |
| R3 | Rust | `actions`: MySQL now keeps `10.00` and `5.50` | done (EKB-0225) |
| R4 | Rust | `events_twins`: Java 1.3.2's MySQL rows are MySQL's rewrite; three keys listed in `known-differences.txt` for MySQL, as for MariaDB | done (EKB-0225) |
| R5 | Rust | `streaming_twins`: the MySQL rows recorded again, with Java's messages for them | done (EKB-0225) |
| R6 | Rust | docs and website: the two table pages (why, the upgrade `ALTER`), streaming's "Per database", model-event, models-and-entities; DECISIONS (Streaming readers, item 12) | done (EKB-0226) |
| P1 | Python | the library's event tables on MySQL (text, with two named table checks: Python's DDL comes from its table metadata), the suite's generated migrations, the 6 MySQL examples, a test on all four databases, docs | done (ekbatan-py EKB-0633, EKB-0634) |
| J1 | Java | `TextObjectNodeConverter`, the 6 MySQL eventlog fields as plain text, the 12 MySQL examples, the test migrations, tests, docs | in the Java working tree, uncommitted (the user's to commit) |
| J2 | Java and Rust | the events twin check on MySQL with that Java working tree (a throwaway clone with its diff applied): Java's lines differ from 1.3.2's only in `w.persister.action_params`, `w.persister.payload` and `w.sentinel.action_params`, which are now Rust's text byte for byte; the Rust side then fails only because those three listed differences are gone. Once that Java is released: record `java.mysql.out` again and take `mysql` off the three lines in `known-differences.txt` | done, by hand (2026-12-21) |
