#!/usr/bin/env bash
# Avro follows Protobuf (docs/AVRO-FOLLOWS-PROTOBUF-LEDGER.md), the twin check:
#
#   scripts/java-checks/avro-follows-protobuf/run.sh
#
# Sends every payload in cases.tsv through Java's two Kafka Connect transforms,
# OutboxToAvroTransform and OutboxToProtobufTransform, each with a one-field schema of the case's
# type, decodes the two messages and compares what each holds: a number in a string field, NaN
# and Infinity, null in a number field, and the survey of other differences. compare.py prints a
# line per case and fails when a case is not as cases.tsv expects.
#
# Java's side runs from a throwaway copy of the Java repo's working tree (JAVA_REPO, default
# ../ekbatan, copied into WORK, default $TMPDIR/ekbatan-java-checks): every tracked or new file,
# not the ignored build output, so uncommitted work is what gets checked. The two probes in java/
# are copied into the copy's Avro and Protobuf transform modules. The Java repo itself is not
# touched. No Docker needed.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-java-checks}"
clone="$WORK/ekbatan-java"
out="$WORK/avro-follows-protobuf"
smt="ekbatan-events/streaming/debezium-smt"
package="src/test/java/io/ekbatan/events/streaming/debeziumsmt"

mkdir -p "$clone" "$out"
rm -f "$out/avro.tsv" "$out/protobuf.tsv"
(cd "$JAVA_REPO" && git ls-files -z --cached --others --exclude-standard) \
  | rsync -a --from0 --files-from=- "$JAVA_REPO/" "$clone/"
echo "Java: working tree of $JAVA_REPO at $(git -C "$JAVA_REPO" log -1 --format='%h %s' | cut -c1-60)," \
  "$(git -C "$JAVA_REPO" status --porcelain | wc -l | tr -d ' ') files changed"

cp "$HERE/java/AvroFollowsProtobufAvroProbeTest.java" "$clone/$smt/avro/$package/avro/"
cp "$HERE/java/AvroFollowsProtobufProtobufProbeTest.java" "$clone/$smt/protobuf/$package/protobuf/"

status=0
(cd "$clone" && AVRO_PROTOBUF_CASES="$HERE/cases.tsv" AVRO_PROTOBUF_OUT="$out" ./gradlew --quiet \
  :ekbatan-events-streaming-debezium-smt-avro:test --tests '*AvroFollowsProtobufAvroProbeTest' --rerun \
  :ekbatan-events-streaming-debezium-smt-protobuf:test --tests '*AvroFollowsProtobufProtobufProbeTest' --rerun) > "$WORK/avro-follows-protobuf.log" 2>&1 || status=$?
if [ "$status" -ne 0 ]; then
  echo "FAILED (exit $status); Gradle's output: $WORK/avro-follows-protobuf.log" >&2
  exit "$status"
fi

for f in avro protobuf; do
  if [ ! -s "$out/$f.tsv" ]; then
    echo "FAILED: the $f probe wrote nothing ($out/$f.tsv); Gradle's output: $WORK/avro-follows-protobuf.log" >&2
    exit 1
  fi
done

python3 "$HERE/compare.py" "$HERE/cases.tsv" "$out/avro.tsv" "$out/protobuf.tsv"
