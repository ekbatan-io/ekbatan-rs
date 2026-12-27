#!/usr/bin/env bash
# Java's Kafka Connect transforms on rows this port wrote, read back by this port's readers
# (docs/EVENTS-PARITY-LEDGER.md, R11).
#
#   scripts/events-twins/streaming/run.sh [--record]
#
# 1. wallet-example's `streaming_twins` test writes events through the Rust app on PostgreSQL,
#    MySQL and MariaDB and dumps the outbox rows as Debezium's JSON converter carries them:
#    rows.<db>.jsonl in OUT.
# 2. Java's OutboxToAvroTransform and OutboxToProtobufTransform encode those rows, from a
#    throwaway clone of the Java repo (JAVA_REPO, default ../ekbatan, cloned into WORK, default
#    $TMPDIR/ekbatan-streaming-twins): the probes in java/ are copied into the clone's transform
#    test modules and run there. Nothing is published, and the Java repo itself is not touched.
#    They also read back what they wrote, as a Java consumer would: each duration through
#    Duration.parse, each double and float (NaN and the infinities among them) as Java prints it.
#    The Avro transform refuses the event with NaN: Avro has no text for it.
# 3. The same test reads Java's messages with the Rust readers: the envelope must be the row, and
#    the payload the event the app wrote.
#
# With --record, the rows and Java's messages replace wallet-example/tests/fixtures/streaming-twins,
# which a plain `cargo test` reads.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-streaming-twins}"
OUT="${OUT:-$WORK/out}"
FIXTURES="$ROOT/wallet-example/tests/fixtures/streaming-twins"

record=no
for arg in "$@"; do
  case "$arg" in
    --record) record=yes ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
mkdir -p "$OUT"
# Only what this script writes there, so a stale message can't pass for a fresh one.
rm -f "$OUT"/rows.*.jsonl "$OUT"/java.*.out "$OUT"/avro.*.bin "$OUT"/protobuf.*.bin "$OUT"/wallet.streaming.desc

echo "Rust writes the rows..."
# This step also compares the rows with the recorded ones; with --record a difference is expected.
if ! (cd "$ROOT" && STREAMING_TWINS_OUT="$OUT" \
    cargo test -q -p wallet-example --test streaming_twins -- rows_on > "$OUT/rust.rows.log" 2>&1); then
  if [ "$record" = no ]; then
    echo "  the rows differ from the recorded ones, or a database failed: see $OUT/rust.rows.log" >&2
    exit 1
  fi
fi
for db in pg mysql mariadb; do
  [ -s "$OUT/rows.$db.jsonl" ] || { echo "  no rows from $db: see $OUT/rust.rows.log" >&2; exit 1; }
done
echo "  $OUT/rows.{pg,mysql,mariadb}.jsonl"

clone="$WORK/ekbatan-java"
if [ ! -d "$clone/.git" ]; then
  git clone --quiet "$JAVA_REPO" "$clone"
fi
echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
smt="$clone/ekbatan-events/streaming/debezium-smt"
cp "$HERE/java/StreamingTwinAvroProbeTest.java" \
  "$smt/avro/src/test/java/io/ekbatan/events/streaming/debeziumsmt/avro/"
cp "$HERE/java/StreamingTwinProtobufProbeTest.java" \
  "$smt/protobuf/src/test/java/io/ekbatan/events/streaming/debeziumsmt/protobuf/"
echo "Java's transforms encode them..."
(cd "$clone" && STREAMING_TWINS_DIR="$OUT" STREAMING_TWINS_SCHEMAS="$FIXTURES/schemas" ./gradlew -q -i \
    :ekbatan-events-streaming-debezium-smt-avro:test --rerun --tests '*StreamingTwinAvroProbeTest' \
    :ekbatan-events-streaming-debezium-smt-protobuf:test --rerun --tests '*StreamingTwinProtobufProbeTest' \
    > "$OUT/java.log" 2>&1) || { echo "  Java failed: see $OUT/java.log" >&2; exit 1; }
for format in avro protobuf; do
  for db in pg mysql mariadb; do
    echo "  $format on $db: $(cut -f2 "$OUT/java.$format.$db.out" | sort | uniq -c | xargs)"
  done
done

if [ "$record" = yes ]; then
  find "$FIXTURES" -maxdepth 1 -type f \( -name '*.bin' -o -name '*.out' -o -name '*.jsonl' -o -name '*.desc' \) -delete
  cp "$OUT"/rows.*.jsonl "$OUT"/java.*.out "$OUT"/*.bin "$OUT"/wallet.streaming.desc "$FIXTURES/"
  echo "Recorded in $FIXTURES"
fi

echo "Rust reads Java's messages..."
if (cd "$ROOT" && STREAMING_TWINS_JAVA_DIR="$OUT" \
    cargo test -q -p wallet-example --test streaming_twins -- java_s_messages > "$OUT/rust.read.log" 2>&1); then
  echo "  every message reads as the row and the event the app wrote"
else
  echo "  a message did not read back: see $OUT/rust.read.log" >&2
  exit 1
fi
