#!/usr/bin/env bash
# Java's Parsing Canonical Form and fingerprint for every Avro schema the ekbatan-action-event tests
# use, written to ekbatan-action-event/tests/fixtures/avro-canonical-form/java.out. The crate's
# fingerprints must be Java's, or every message Java writes is refused; its test holds them to
# this file.
#
#   scripts/events-twins/streaming/canonical-form.sh
#
# Runs java/CanonicalForm.java on Avro 1.12.2, the version Java's ekbatan builds with
# (gradle.properties, avroVersion), with its Jackson 2 and SLF4J jars. They are taken from the
# Gradle cache that building Java's ekbatan fills; AVRO_CLASSPATH overrides it.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CRATE="$ROOT/ekbatan-action-event"
OUT="$CRATE/tests/fixtures/avro-canonical-form/java.out"

if [ -z "${AVRO_CLASSPATH:-}" ]; then
  cache="${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1"
  jar() { find "$cache/$1" -name "$2" ! -name '*-sources.jar' 2>/dev/null | sort | tail -1; }
  parts=(
    "$(jar org.apache.avro/avro/1.12.2 'avro-1.12.2.jar')"
    "$(jar com.fasterxml.jackson.core/jackson-core 'jackson-core-2.*.jar')"
    "$(jar com.fasterxml.jackson.core/jackson-databind 'jackson-databind-2.*.jar')"
    "$(jar com.fasterxml.jackson.core/jackson-annotations 'jackson-annotations-2.*.jar')"
    "$(jar org.slf4j/slf4j-api 'slf4j-api-2.*.jar')"
  )
  for part in "${parts[@]}"; do
    if [ -z "$part" ]; then
      echo "Avro 1.12.2 or its Jackson/SLF4J jars are not in the Gradle cache: build Java's ekbatan once, or set AVRO_CLASSPATH" >&2
      exit 1
    fi
  done
  AVRO_CLASSPATH="$(IFS=:; echo "${parts[*]}")"
fi

cd "$CRATE"
schemas=(
  schemas/ActionEvent.avsc
  tests/fixtures/streaming/avro/TestEvent.avsc
  tests/fixtures/streaming/robustness/avro/*.avsc
  tests/fixtures/avro-canonical-form/schemas/*.avsc
)
java -cp "$AVRO_CLASSPATH" "$HERE/java/CanonicalForm.java" "${schemas[@]}" > "$OUT" 2> /dev/null
echo "$(wc -l < "$OUT" | tr -d ' ') schemas: $OUT"
