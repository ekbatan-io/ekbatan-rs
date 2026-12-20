# Debezium's own messages

What Debezium 3.7.0.Final's JSON converter (`schemas.enable=false`) put on Kafka in the end-to-end
run of 2026-12-20 (`scripts/events-twins/streaming/e2e.sh`): one change event a line, as Kafka
held it, for the outbox rows wallet-example wrote on PostgreSQL 17 (`pg.jsonl`) and MySQL 8.4
(`mysql.jsonl`): three events and a sentinel row each. `tests/docs_examples.rs` reads them as
the reference page's example does.
