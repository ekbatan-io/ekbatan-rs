#!/usr/bin/env bash
# The jobs table's schema setting (docs/JOBS-SCHEMA-LEDGER.md), Java's side of the twin check:
#
#   scripts/java-checks/jobs-schema/run.sh
#
# Runs Java's BaseJobsSchemaIntegrationTest on PostgreSQL, MySQL and MariaDB (its subclasses in
# ekbatan-integration-tests/local-event-handler/{pg,mysql,mariadb}) and prints its PROBE lines in
# the ledger's key order, one block per database. Two services share one database: left out, the
# second service's event jobs never run and one service's scheduler deletes the other's job; set,
# each service's rows are in its own schema. The tests are part of the Java repo, so they run in
# the Java working tree itself (JAVA_REPO, default ../ekbatan), uncommitted work included; nothing
# is copied into it. Needs Docker; the containers are removed when the tests end.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
LOG="${TMPDIR:-/tmp}/ekbatan-java-jobs-schema.log"

echo "Java: working tree of $JAVA_REPO at $(git -C "$JAVA_REPO" log -1 --format='%h %s' | cut -c1-60)," \
  "$(git -C "$JAVA_REPO" status --porcelain | wc -l | tr -d ' ') files changed"

status=0
(cd "$JAVA_REPO" && ./gradlew --quiet --continue \
  :ekbatan-integration-tests-local-event-handler-pg:test --tests '*PgJobsSchemaIntegrationTest' \
  :ekbatan-integration-tests-local-event-handler-mysql:test --tests '*MysqlJobsSchemaIntegrationTest' \
  :ekbatan-integration-tests-local-event-handler-mariadb:test --tests '*MariadbJobsSchemaIntegrationTest' \
  --rerun) > "$LOG" 2>&1 || status=$?

keys=(
  without.rows_in_default
  without.orders_event_handled
  without.billing_event_handled
  with.rows_in_default
  with.rows_in_orders_jobs
  with.rows_in_billing_jobs
  with.orders_event_handled
  with.billing_event_handled
  without.orders_report_deleted_by_billing
  with.orders_report_kept
  only_named.start_without_setting
  only_named.start_with_setting
  rule.message
)
for pair in pg:PgJobsSchemaIntegrationTest mysql:MysqlJobsSchemaIntegrationTest mariadb:MariadbJobsSchemaIntegrationTest; do
  db="${pair%%:*}"
  report="$JAVA_REPO/ekbatan-integration-tests/local-event-handler/$db/build/test-results/test/TEST-io.ekbatan.test.local_event_handler_$db.${pair#*:}.xml"
  if [ ! -f "$report" ]; then
    echo "PROBE $db: no test report" >&2
    status=1
    continue
  fi
  lines="$(grep -o 'PROBE [^&<]*' "$report" | sed "s/&apos;/'/g" || true)"
  for key in "${keys[@]}"; do
    grep -F "PROBE $db.$key: " <<<"$lines" || echo "PROBE $db.$key: (missing)"
  done
  grep -o 'tests="[0-9]*" skipped="[0-9]*" failures="[0-9]*" errors="[0-9]*"' "$report" | head -1 | sed "s/^/$db /"
done

if [ "$status" -ne 0 ]; then
  echo "FAILED (exit $status); Gradle's output: $LOG" >&2
  exit "$status"
fi
echo "OK"
