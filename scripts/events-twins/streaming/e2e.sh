#!/usr/bin/env bash
# The end-to-end run, by hand (docs/EVENTS-PARITY-LEDGER.md, R12): this app writes events on
# PostgreSQL or MySQL; Debezium 3.7.0.Final carries the outbox rows to Kafka three ways, as raw
# JSON and through Java's OutboxToAvroTransform and OutboxToProtobufTransform; this port's readers
# read all three topics (wallet-example's `streaming_twins` test, its ignored `e2e_*` tests).
#
#   scripts/events-twins/streaming/e2e.sh [pg] [mysql]     (both when none is named)
#
# Java's transform jars are built in a throwaway clone of the Java repo (JAVA_REPO, default
# ../ekbatan, cloned into WORK, default $TMPDIR/ekbatan-streaming-twins, the clone run.sh uses):
# nothing is published and the Java repo is not touched. The servers run under Docker Compose
# (e2e/compose.yaml, project ekbatan-streaming-e2e), one database at a time, and are removed
# afterwards; KEEP=1 leaves the last one running. Kafka's messages are kept in OUT.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-streaming-twins}"
OUT="${OUT:-$WORK/e2e}"
FIXTURES="$ROOT/wallet-example/tests/fixtures/streaming-twins"
export E2E_FILES="$OUT/files"
COMPOSE=(docker compose -f "$HERE/e2e/compose.yaml")

dbs=()
for arg in "$@"; do
  case "$arg" in
    pg|mysql) dbs+=("$arg") ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
[ ${#dbs[@]} -eq 0 ] && dbs=(pg mysql)
mkdir -p "$OUT" "$E2E_FILES/schemas"

# Java's transform jars and the envelope's descriptor set, built in the clone.
clone="$WORK/ekbatan-java"
if [ ! -d "$clone/.git" ]; then
  git clone --quiet "$JAVA_REPO" "$clone"
fi
echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
(cd "$clone" && ./gradlew -q \
    :ekbatan-events-streaming-debezium-smt-avro:shadowJar \
    :ekbatan-events-streaming-debezium-smt-protobuf:shadowJar \
    :ekbatan-events-streaming-action-event-protobuf:generateProto > "$OUT/gradle.log" 2>&1) \
  || { echo "  the Java build failed: see $OUT/gradle.log" >&2; exit 1; }
streaming="$clone/ekbatan-events/streaming"
cp "$streaming"/debezium-smt/avro/build/libs/ekbatan-debezium-smt-avro-*.jar "$E2E_FILES/ekbatan-debezium-smt-avro.jar"
cp "$streaming"/debezium-smt/protobuf/build/libs/ekbatan-debezium-smt-protobuf-*.jar "$E2E_FILES/ekbatan-debezium-smt-protobuf.jar"
cp "$streaming/action-event/avro/src/main/avro/ActionEvent.avsc" "$E2E_FILES/schemas/"
cp "$streaming/action-event/protobuf/build/generated/sources/proto/main/descriptor_set.desc" "$E2E_FILES/schemas/ActionEvent.desc"
cp "$FIXTURES"/schemas/*.avsc "$FIXTURES/wallet.streaming.desc" "$E2E_FILES/schemas/"

# A connector's registration: Debezium on the outbox table, its topic `<db>-<format>.eventlog.events`.
connector() {
  python3 - "$1" "$2" <<'PY'
import json, sys
db, fmt = sys.argv[1], sys.argv[2]
name = f"{db}-{fmt}"
config = {"topic.prefix": name, "table.include.list": "eventlog.events", "tasks.max": "1"}
if db == "pg":
    config.update({
        "connector.class": "io.debezium.connector.postgresql.PostgresConnector",
        "database.hostname": "postgres", "database.port": "5432", "database.dbname": "wallet",
        "database.user": "test", "database.password": "test",
        "plugin.name": "pgoutput", "slot.name": f"ekbatan_{fmt}", "publication.name": "ekbatan_e2e",
        "schema.include.list": "eventlog",
    })
else:
    config.update({
        "connector.class": "io.debezium.connector.mysql.MySqlConnector",
        "database.hostname": "mysql", "database.port": "3306",
        "database.user": "root", "database.password": "test",
        "database.server.id": str({"json": 184101, "avro": 184102, "protobuf": 184103}[fmt]),
        "database.include.list": "eventlog",
        "schema.history.internal.kafka.bootstrap.servers": "kafka:9092",
        "schema.history.internal.kafka.topic": f"schema-history.{name}",
    })
smt = "io.ekbatan.events.streaming.debeziumsmt"
if fmt == "json":
    config.update({
        "value.converter": "org.apache.kafka.connect.json.JsonConverter",
        "value.converter.schemas.enable": "false",
    })
elif fmt == "avro":
    config.update({
        "value.converter": "org.apache.kafka.connect.converters.ByteArrayConverter",
        "transforms": "encode",
        "transforms.encode.type": f"{smt}.avro.OutboxToAvroTransform",
        "transforms.encode.action.event.schema": "/opt/ekbatan/ActionEvent.avsc",
        "transforms.encode.payload.schemas": ",".join(
            f"wallet.streaming.avro.{t}:/opt/ekbatan/wallet.streaming.avro.{t}.avsc"
            for t in ("StreamingProbeEvent", "WalletCreatedEvent")),
    })
else:
    config.update({
        "value.converter": "org.apache.kafka.connect.converters.ByteArrayConverter",
        "transforms": "encode",
        "transforms.encode.type": f"{smt}.protobuf.OutboxToProtobufTransform",
        "transforms.encode.action.event.descriptor": "/opt/ekbatan/ActionEvent.desc",
        "transforms.encode.payload.descriptors": ",".join(
            f"wallet.streaming.proto.{t}:/opt/ekbatan/wallet.streaming.desc"
            for t in ("StreamingProbeEvent", "WalletCreatedEvent")),
    })
print(json.dumps({"name": name, "config": config}))
PY
}

# Waits up to $2 seconds for the command after it to succeed.
wait_for() {
  local what="$1" seconds="$2"
  shift 2
  for _ in $(seq "$seconds"); do
    if "$@" > /dev/null 2>&1; then return 0; fi
    sleep 1
  done
  echo "  $what: not ready after ${seconds}s" >&2
  return 1
}

# Only this project's containers, on any exit, unless KEEP=1 asks to leave the last one running.
cleanup() {
  [ "${KEEP:-0}" = 1 ] || "${COMPOSE[@]}" --profile pg --profile mysql down -v > /dev/null 2>&1 || true
}
trap cleanup EXIT

failed=0
for db in "${dbs[@]}"; do
  echo "== $db"
  rm -f "$OUT"/*."$db".txt
  "${COMPOSE[@]}" --profile "$db" up -d --quiet-pull > "$OUT/compose.$db.log" 2>&1
  connect="http://$("${COMPOSE[@]}" port connect 8083)"
  if [ "$db" = pg ]; then
    service=postgres user=test
    wait_for "PostgreSQL" 120 "${COMPOSE[@]}" exec -T postgres pg_isready -U test -h 127.0.0.1
    url="postgres://$("${COMPOSE[@]}" port postgres 5432)/wallet"
  else
    service=mysql user=root
    # Over TCP, so not the entrypoint's first server, which only listens on its socket.
    wait_for "MySQL" 180 "${COMPOSE[@]}" exec -T -e MYSQL_PWD=test mysql mysql -uroot -h127.0.0.1 -e "SELECT 1"
    url="mysql://$("${COMPOSE[@]}" port mysql 3306)/wallet"
  fi
  wait_for "Kafka Connect" 180 curl -sf "$connect/connector-plugins"
  curl -s "$connect/connector-plugins?connectorsOnly=false" | grep -q OutboxToAvroTransform \
    || { echo "  Connect did not load Java's transforms" >&2; exit 1; }

  export STREAMING_E2E_DB="$db" STREAMING_E2E_URL="$url" STREAMING_E2E_USER="$user" \
    STREAMING_E2E_PASSWORD=test STREAMING_E2E_DIR="$OUT"
  rust() {
    (cd "$ROOT" && cargo test -q -p wallet-example --test streaming_twins -- --ignored --exact "$1" \
      > "$OUT/rust.$1.$db.log" 2>&1) || { echo "  $1 failed: see $OUT/rust.$1.$db.log" >&2; return 1; }
  }
  echo "  the app migrates its $service database"
  rust e2e_migrate

  # One at a time: PostgreSQL's three share a publication, which the first one creates.
  for format in json avro protobuf; do
    connector "$db" "$format" | curl -s -o "$OUT/register.$db-$format.log" \
      -H 'Content-Type: application/json' -X POST --data @- "$connect/connectors"
    if ! wait_for "connector $db-$format" 120 sh -c \
        "curl -s '$connect/connectors/$db-$format/status' | grep -q '\"tasks\":\[{\"id\":0,\"state\":\"RUNNING\"'"; then
      curl -s "$connect/connectors/$db-$format/status" > "$OUT/status.$db-$format.log"
      echo "  see $OUT/status.$db-$format.log" >&2
      exit 1
    fi
  done
  # Running is not yet streaming: the app writes once each has taken its snapshot of the empty table.
  streaming() { [ "$("${COMPOSE[@]}" logs connect 2>/dev/null | grep -c 'Starting streaming')" -ge 3 ]; }
  wait_for "Debezium's streaming" 120 streaming || true
  echo "  Debezium runs three connectors: raw JSON, Java's Avro transform, Java's Protobuf transform"

  echo "  the app writes its events"
  rust e2e_write

  for format in json avro protobuf; do
    expected=3
    [ "$format" = json ] && expected=4
    topic="$db-$format.eventlog.events"
    "${COMPOSE[@]}" exec -T kafka /opt/kafka/bin/kafka-console-consumer.sh --bootstrap-server kafka:9092 \
      --topic "$topic" --from-beginning --max-messages "$expected" --timeout-ms 120000 \
      --formatter-property value.deserializer=org.apache.kafka.common.serialization.BytesDeserializer \
      > "$OUT/$format.$db.txt" 2> "$OUT/consumer.$format.$db.log" || true
    total=$("${COMPOSE[@]}" exec -T kafka /opt/kafka/bin/kafka-get-offsets.sh --bootstrap-server kafka:9092 \
      --topic "$topic" 2>/dev/null | awk -F: '{n += $3} END {print n + 0}')
    echo "  $topic: $total messages"
    [ "$total" = "$expected" ] || { echo "  expected $expected" >&2; failed=1; }
  done

  echo "  this port's readers read the three topics"
  if rust e2e_read; then
    echo "  every message reads as the row and the event the app wrote"
  else
    failed=1
  fi

  if [ "${KEEP:-0}" = 1 ] && [ "$db" = "${dbs[${#dbs[@]}-1]}" ]; then
    echo "  KEEP=1: left running; stop with: docker compose -f $HERE/e2e/compose.yaml --profile $db down -v"
  else
    "${COMPOSE[@]}" --profile "$db" down -v > "$OUT/compose.$db.down.log" 2>&1
  fi
done
exit "$failed"
