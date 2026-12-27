#!/usr/bin/env bash
# Open item 19: one real end-to-end run of Java Ekbatan's event streaming with the event schema
# renamed (orders_eventlog), on PostgreSQL:
#
#   scripts/java-checks/eventlog-rename-debezium/run.sh
#
# Ekbatan's executor writes the events into orders_eventlog.events; Debezium reads them with the
# include lists docs/events/event-streaming.md gives for a renamed schema
# (schema.include.list=orders_eventlog, table.include.list=orders_eventlog.events); Ekbatan's
# OutboxToProtobufTransform encodes them; the check reads them from the documented topic
# dbserver1.orders_eventlog.events and fails if anything differs. PostgreSQL and Kafka come from
# mirror.gcr.io; Debezium Connect from quay.io (mirror.gcr.io copies only Docker Hub, where
# Debezium stopped publishing at 3.0.0.Final).
#
# Java's side runs from a throwaway copy of the Java repo's working tree (JAVA_REPO, default
# ../ekbatan, copied into WORK, default $TMPDIR/ekbatan-java-checks): every tracked or new file,
# not the ignored build output, so uncommitted work is what gets checked. The probe in java/ is
# copied into the copy's debezium-kafka-protobuf-smt test module. The Java repo itself is not
# touched. Needs Docker; the containers are removed when the probe ends.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-java-checks}"
clone="$WORK/ekbatan-java"
module_dir="ekbatan-integration-tests/event-pipeline/debezium-kafka-protobuf-smt"
module=":ekbatan-integration-tests-event-pipeline-debezium-kafka-protobuf-smt"

mkdir -p "$clone"
(cd "$JAVA_REPO" && git ls-files -z --cached --others --exclude-standard) \
  | rsync -a --from0 --files-from=- "$JAVA_REPO/" "$clone/"
echo "Java: working tree of $JAVA_REPO at $(git -C "$JAVA_REPO" log -1 --format='%h %s' | cut -c1-60)," \
  "$(git -C "$JAVA_REPO" status --porcelain | wc -l | tr -d ' ') files changed"

cp "$HERE/java/EventlogRenameDebeziumProbeTest.java" \
  "$clone/$module_dir/src/test/java/io/ekbatan/test/event_pipeline/protobuf_smt/"

status=0
(cd "$clone" && ./gradlew --quiet "$module:test" --tests '*EventlogRenameDebeziumProbeTest*' --rerun) \
  > "$WORK/eventlog-rename-debezium.log" 2>&1 || status=$?

report="$clone/$module_dir/build/test-results/test/TEST-io.ekbatan.test.event_pipeline.protobuf_smt.EventlogRenameDebeziumProbeTest.xml"
if [ -f "$report" ]; then
  grep -o 'PROBE [^&<]*' "$report" || true
  grep -o 'tests="[0-9]*" skipped="[0-9]*" failures="[0-9]*" errors="[0-9]*"' "$report" | head -1
fi
if [ "$status" -ne 0 ]; then
  echo "FAILED (exit $status); Gradle's output: $WORK/eventlog-rename-debezium.log" >&2
  exit "$status"
fi
echo "OK: the events arrived on dbserver1.orders_eventlog.events"
