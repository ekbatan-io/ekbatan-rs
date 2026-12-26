# Java's transforms on rows this app wrote

Recorded by `scripts/events-twins/streaming/run.sh --record`, read by `tests/streaming_twins.rs`.

| file | written by |
| --- | --- |
| `rows.<db>.jsonl` | this app on PostgreSQL, MySQL and MariaDB: the outbox rows as Debezium's JSON converter carries them, one per line |
| `avro.<db>.<n>.bin`, `protobuf.<db>.<n>.bin` | Java's `OutboxToAvroTransform` and `OutboxToProtobufTransform` (Java Ekbatan af8bc16, 1.3.2), from row `n` |
| `java.<format>.<db>.out` | the same run: per row, `WRITTEN` or `SKIPPED` (the sentinel row); for a `StreamingProbeEvent`, also what a Java consumer reads back from the message: each duration's text through `Duration.parse`, as `seconds,nanos` |
| `wallet.streaming.desc` | the same run: `schemas/wallet.streaming.proto` compiled, with `google/protobuf/timestamp.proto` (protoc's `--include_imports`) |
| `schemas/` | the payload schemas, by hand: Avro `<namespace>.avro.<EventType>`, Protobuf package `<namespace>.proto` |
