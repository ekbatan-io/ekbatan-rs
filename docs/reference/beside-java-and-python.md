# Beside Java and Python

What has to line up when a Rust service runs next to services built with Ekbatan for Java or Python: one database each, the events and their JSON, ids, locks, streaming, traces and logs.

Ekbatan also exists for Java ([Ekbatan](https://github.com/ekbatan-io/ekbatan)) and Python
([ekbatan-py](https://github.com/ekbatan-io/ekbatan-py)). A Rust service and a Java or Python one
work together through one stream of events and, for locks, one Redis. They never share a
database: each service owns its own. This page lists what has to line up, and the test or twin
run that shows it does.

**If every service you run is written in Rust, you can skip this page.** Nothing here changes how
the framework behaves on its own.

| shared | what lines up | shown by |
| --- | --- | --- |
| [the `events` table](#the-events-table) | Java's migration files, so the same columns | `wallet-example/tests/migrations.rs` runs them |
| [event payloads](#event-payloads) | the text Java's Jackson writes, byte for byte | `ekbatan/tests/java_json.rs`, the events twin check |
| [streaming](#streaming) | Java's transforms read this service's rows; this port reads their messages | `wallet-example/tests/streaming_twins.rs`, `ekbatan-action-event/tests/` |
| [ids](#ids) | the same uuid text, the same shard bits, the same order | `ekbatan/src/shard.rs`'s tests, `ekbatan/tests/java_ids.rs` |
| [keyed locks](#keyed-locks) | Redisson's lock, on one Redis | `wallet-example/tests/redis_locks.rs` |
| [traces and logs](#traces-and-logs) | Java's span and metric names; log targets are Rust's | `wallet-example/tests/telemetry.rs` |

## What to set

Two things.

1. **One database per service.** A Rust service and a Java or Python service never share a
   database: not its tables, not its `events`, not its `scheduled_tasks`. Each writes its own
   `events` table, each table is streamed to the broker on its own, and the services meet on the
   broker. On MySQL and MariaDB that also means an event-table schema each, because `eventlog`
   is one database for the whole server: set it per service, such as `wallet_eventlog` in one
   and `orders_eventlog` in the other:

   ```toml
   [ekbatan.sharding]
   eventlog_schema = "wallet_eventlog"
   ```

   Java and Python read the same setting (`eventlog-schema`). Two apps on one server each keep
   their own events (`wallet-example/tests/eventlog_schema.rs`).
2. **The namespace.** Each service has its own (`namespace` in the config file, the executor's).
   It is written into every event row, so a consumer can tell whose event it is reading, and it
   names the Avro record and the Protobuf package Java's transforms use:
   [Consuming events](/learn/consuming-events/).

## The `events` table

The `events` table a Rust service makes is the one Java's migrations make, so its columns are the
ones Java's transforms expect: the framework's own tests run Java's migration files
(`wallet-example/migrations/<database>`), and the [`events`](/reference/tables/events/) page has
the table column by column, per database. `event_notifications` and `scheduled_tasks` stay inside
each service: the fan-out, the handling job and the distributed jobs read their own service's
rows only, so nothing in them has to line up.

## Event payloads

`payload` and `action_params` hold the text Java's Jackson writes for the same event, byte for
byte, checked against output recorded from Java (`ekbatan/tests/java_json.rs`) and by running
the same actions through both (`scripts/events-twins/run.sh`). PostgreSQL's `jsonb` then lays the
text out its own way, for both. On MySQL and MariaDB, Ekbatan for Java 1.3.2 lets the database
rewrite the text as it stores it (spaces added; on MySQL its own key order, and `1.50` as `1.5`),
where this port stores Jackson's text as written.

- **Keys are camelCase**, in the order the fields are declared: `new_balance` is written
  `newBalance`.
- **`modelId` and `modelName` come first.** Java's handler builds the event from the payload and
  refuses one without `modelId`.
- **`event_type` is the struct's bare name**, `WalletMoneyDepositedEvent`. A consumer routes on
  it, so give an event the same name in every language.
- **Every number keeps its digits**, a trailing zero included, on all four databases
  (`wallet-example/tests/exact_numbers.rs`).
- **A struct or an enum inside an event needs serde's renames** to match Java's names:
  `#[serde(rename_all = "camelCase")]` on a struct, `#[serde(rename_all =
  "SCREAMING_SNAKE_CASE")]` on an enum.

The few values that change on the way between languages, and what to do about each, are on
[Types across ports](/reference/events/types-across-ports/).

## Streaming

Debezium and Kafka Connect are Java programs, whatever language wrote the rows. Java's two
transforms, `OutboxToAvroTransform` and `OutboxToProtobufTransform`, read this service's
`events` rows as they read a Java service's: they were run on rows this port wrote, on
PostgreSQL, MySQL and MariaDB (`wallet-example/tests/streaming_twins.rs`). The JARs come from the
Java project's [releases page](https://github.com/ekbatan-io/ekbatan/releases). Nothing in your own
service runs Java.

On the other side, `ekbatan-action-event` reads the messages, whoever wrote the row; its tests
read bytes Java's transforms wrote. See [Streaming readers](/reference/events/streaming/).

## Ids

- **A uuid is stored as its 36 characters** on MySQL (`CHAR(36)`), and in the database's own
  uuid type on PostgreSQL and MariaDB, as Java stores it. The text a consumer reads is the same.
- **A `ShardedId` carries its shard in Java's `ShardedUUID` bits**, so a service in any of the
  three languages reads the shard out of an id in another's event (`ekbatan/src/shard.rs`:
  `an_id_keeps_its_shard_in_javas_layout`, `reads_the_shard_of_an_id_built_by_hand_the_way_java_builds_it`).
- **Ids sort as Java sorts them**: `Id` and `ShardedId` compare each half of the uuid as a signed
  number, as Java's `UUID.compareTo` does (`ekbatan/tests/java_ids.rs`, against 400 ids Java
  sorted). A random id whose first digit is `8` to `f` comes before one starting `0` to `7`;
  version-7 ids come in the order they were made. A database's `ORDER BY id` compares them the
  other way, as bytes.

## Keyed locks

**On Redis** the lock is kept the way Redisson keeps it, Redisson being the Redis client Java's
lock is built on and the format Python's uses: a hash at `ekbatan-lock:<key>`, one field per
holder, an expiry of `max_hold`, and on release a `0` published on
`redisson_lock__channel:{ekbatan-lock:<key>}`. So services of the three languages on one Redis
keep each other out, and a release on one side wakes a waiter on another at once, as long as they
use the same namespace and key. See [Keyed locks](/reference/keyed-locks/).

The SQL providers lock inside one database - on MySQL and MariaDB, one server, as lock names are
server-wide. The services never share a database, so to hold a lock across them, use Redis.

## Traces and logs

**Spans and metrics have Java's names and attributes** (`ekbatan.action.name` and the rest), under
Java's scopes: `io.ekbatan.core` for spans, `io.ekbatan.events.localeventhandler` for the event
handler's metrics. A dashboard or an alert written for one service covers the others. The jobs'
metrics, which Java doesn't report, are under `io.ekbatan.distributedjobs`. See
[Observability](/reference/runtime/observability/).

**Log targets are Rust module paths** (`ekbatan::action::aio::executor`), where Java and Python
log under Java's class names (`io.ekbatan.core.action.ActionExecutor`). The lines read the same;
a log filter shared with a Java or Python service needs a line of its own for Rust, such as
`RUST_LOG=ekbatan=info`.

While a migration runs, its log lines carry `ekbatanShard` and `ekbatanTarget`, the keys the Java
migrator puts in its logging context.

## See also

- [Types across ports](/reference/events/types-across-ports/) - what arrives unchanged, type by type
- [Framework tables](/reference/tables/) - each table in full
- [Sharding](/reference/sharding/) - the id layout
- [Keyed locks](/reference/keyed-locks/) - the providers
- [Streaming readers](/reference/events/streaming/) - reading the messages
