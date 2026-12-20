#!/usr/bin/env bash
# The events twin check: the same scenarios on Java Ekbatan and on this port, on PostgreSQL, MySQL
# and MariaDB, each printing `PROBE key: value` lines, then compared.
#
#   scripts/events-twins/run.sh [--java-only | --rust-only] [pg mysql mariadb]
#
# Java's side runs from a throwaway clone of the Java repo (JAVA_REPO, default ../ekbatan, cloned
# into WORK, default $TMPDIR/ekbatan-events-twins): the probe sources in java/ are copied into its
# local-event-handler test modules, which get the OpenTelemetry SDK and a JUL binding for SLF4J
# as test dependencies. Nothing is published and the Java repo itself is not touched.
#
# Java's outputs are what wallet-example/tests/fixtures/events-twins/java.<db>.out hold: copy
# them there after a run that changed them (the script says so). The Rust side is the cargo test
# `events_twins` in wallet-example: it compares its lines with Java's (this run's, or the
# recorded ones on a plain `cargo test`), and fails on any difference that
# fixtures/events-twins/known-differences.txt doesn't list.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-events-twins}"
OUT="${OUT:-$WORK/out}"
FIXTURES="$ROOT/wallet-example/tests/fixtures/events-twins"

side=both
dbs=()
for arg in "$@"; do
  case "$arg" in
    --java-only) side=java ;;
    --rust-only) side=rust ;;
    pg|mysql|mariadb) dbs+=("$arg") ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
[ ${#dbs[@]} -eq 0 ] && dbs=(pg mysql mariadb)
mkdir -p "$OUT"

java_side() {
  local clone="$WORK/ekbatan-java"
  if [ ! -d "$clone/.git" ]; then
    git clone --quiet "$JAVA_REPO" "$clone"
  fi
  echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
  for db in "${dbs[@]}"; do
    local module="$clone/ekbatan-integration-tests/local-event-handler/$db"
    local cls
    case "$db" in
      pg) cls=PgEventsTwinProbeTest ;;
      mysql) cls=MysqlEventsTwinProbeTest ;;
      mariadb) cls=MariadbEventsTwinProbeTest ;;
    esac
    mkdir -p "$module/src/test/java/io/ekbatan/test/events_twins"
    cp "$HERE/java/EventsTwinProbe.java" "$HERE/java/$cls.java" "$module/src/test/java/io/ekbatan/test/events_twins/"
    if ! grep -q "events-twins probe" "$module/build.gradle.kts"; then
      cat >> "$module/build.gradle.kts" <<'GRADLE'

// events-twins probe (added by ekbatan-rs scripts/events-twins/run.sh)
dependencies {
    testImplementation("io.opentelemetry:opentelemetry-sdk:1.67.0")
    testImplementation("io.opentelemetry:opentelemetry-sdk-testing:1.67.0")
    testRuntimeOnly("org.slf4j:slf4j-jdk14:2.0.20")
}
GRADLE
    fi
    local project
    case "$db" in
      pg) project=":ekbatan-integration-tests-local-event-handler-pg" ;;
      *) project=":ekbatan-integration-tests-local-event-handler-$db" ;;
    esac
    echo "Java on $db..."
    (cd "$clone" && ./gradlew -q -i "$project:test" --rerun --tests "io.ekbatan.test.events_twins.$cls" \
        > "$OUT/java.$db.log" 2>&1) || { echo "Java on $db failed: see $OUT/java.$db.log" >&2; return 1; }
    grep -o 'PROBE .*' "$OUT/java.$db.log" > "$OUT/java.$db.out"
    echo "  $(wc -l < "$OUT/java.$db.out" | tr -d ' ') lines: $OUT/java.$db.out"
    if [ -f "$FIXTURES/java.$db.out" ] && ! cmp -s "$OUT/java.$db.out" "$FIXTURES/java.$db.out"; then
      echo "  differs from the recorded fixture ($FIXTURES/java.$db.out):"
      diff "$FIXTURES/java.$db.out" "$OUT/java.$db.out" | head -20 | sed 's/^/    /'
    fi
  done
}

rust_side() {
  local failed=0
  for db in "${dbs[@]}"; do
    echo "Rust on $db..."
    local java_dir=""
    [ "$side" = both ] && java_dir="$OUT"
    if (cd "$ROOT" && EVENTS_TWINS_OUT="$OUT" EVENTS_TWINS_JAVA_DIR="$java_dir" \
        cargo test -q -p wallet-example --test events_twins -- --exact "on_$db" > "$OUT/rust.$db.log" 2>&1); then
      echo "  same as Java (or a listed difference): $OUT/rust.$db.out"
    else
      echo "  differs from Java: see $OUT/rust.$db.log" >&2
      failed=1
    fi
  done
  return "$failed"
}

case "$side" in
  java) java_side ;;
  rust) rust_side ;;
  both) java_side; rust_side ;;
esac
