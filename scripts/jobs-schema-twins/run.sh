#!/usr/bin/env bash
# The jobs table's schema setting (docs/JOBS-SCHEMA-LEDGER.md), the twin check: the same
# scenarios on this port, on ekbatan-py and (with --with-java) on Java Ekbatan, each printing the
# ledger's `PROBE <db>.<key>: <value>` lines, then compared per database. Rust's lines must equal
# Python's, and Java's on PostgreSQL, MySQL and MariaDB.
#
#   scripts/jobs-schema-twins/run.sh [--with-java] [--rust-only]
#
# Rust: the cargo test `jobs_schema` in wallet-example, which writes rust.<db>.txt into
# JOBS_SCHEMA_TWINS_OUT. Python: tests/integration/test_jobs_schema.py of PY_REPO (default
# ../ekbatan-py), its PROBE lines read from pytest's output. Java: scripts/java-checks/jobs-schema/
# run.sh on the Java working tree. Needs Docker; every side removes its containers when its tests
# end. OUT (default $TMPDIR/ekbatan-jobs-schema-twins) keeps each side's lines.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
PY_REPO="${PY_REPO:-$ROOT/../ekbatan-py}"
OUT="${OUT:-${TMPDIR:-/tmp}/ekbatan-jobs-schema-twins}"

java=no
python=yes
for arg in "$@"; do
  case "$arg" in
    --with-java) java=yes ;;
    --rust-only) python=no ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
rm -rf "$OUT"
mkdir -p "$OUT"

# Splits PROBE lines on stdin into <side>.<db>.txt by their database prefix.
split_by_db() {
  local side="$1"
  local db
  local lines
  lines="$(grep -o 'PROBE [a-z]*\.[^ ]*: .*' || true)"
  for db in pg mysql mariadb sqlite; do
    grep "^PROBE $db\." <<<"$lines" > "$OUT/$side.$db.txt" || true
  done
}

echo "Rust..."
(cd "$ROOT" && JOBS_SCHEMA_TWINS_OUT="$OUT" cargo test -q -p wallet-example --test jobs_schema \
    -- --test-threads=1 > "$OUT/rust.log" 2>&1) || { echo "Rust failed: see $OUT/rust.log" >&2; exit 1; }

if [ "$python" = yes ]; then
  echo "Python ($PY_REPO)..."
  (cd "$PY_REPO" && uv run pytest -q -s -p no:cacheprovider tests/integration/test_jobs_schema.py \
      > "$OUT/python.log" 2>&1) || { echo "Python failed: see $OUT/python.log" >&2; exit 1; }
  split_by_db python < "$OUT/python.log"
fi

if [ "$java" = yes ]; then
  echo "Java..."
  "$ROOT/scripts/java-checks/jobs-schema/run.sh" > "$OUT/java.log" 2>&1 \
    || { echo "Java failed: see $OUT/java.log" >&2; exit 1; }
  split_by_db java < "$OUT/java.log"
fi

status=0
for db in pg mysql mariadb sqlite; do
  rust="$OUT/rust.$db.txt"
  if [ ! -s "$rust" ]; then
    echo "$db: no Rust lines" >&2
    status=1
    continue
  fi
  sides=()
  [ "$python" = yes ] && sides+=(python)
  [ "$java" = yes ] && [ "$db" != sqlite ] && sides+=(java)
  report="$db: rust $(wc -l < "$rust" | tr -d ' ')"
  for side in ${sides[@]+"${sides[@]}"}; do
    other="$OUT/$side.$db.txt"
    if [ ! -s "$other" ]; then
      report+=", $side none"
      status=1
    elif diff <(sort "$rust") <(sort "$other") > "$OUT/diff.$side.$db.txt"; then
      report+=", $side $(wc -l < "$other" | tr -d ' ') same"
    else
      report+=", $side DIFFERS ($OUT/diff.$side.$db.txt)"
      status=1
    fi
  done
  echo "$report"
done
[ "$status" -eq 0 ] && echo "OK" || echo "DIFFERENT or missing: lines in $OUT" >&2
exit "$status"
