#!/usr/bin/env bash
# Runs CronOracle: Java db-scheduler's own cron engine (cron-utils 9.2.1), for every CronStyle.
# Reads "style TAB pattern TAB zone TAB start TAB count" lines on stdin; see CronOracle.java.
# Needs a JDK (17+), and network access the first time, to fetch two jars from Maven Central
# (checked against their SHA-1). CRON_ORACLE_CACHE points at another place to keep them.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cache="${CRON_ORACLE_CACHE:-$here/.cache}"
mkdir -p "$cache/lib" "$cache/classes"
fetch() { # path sha1
  local jar="$cache/lib/$(basename "$1")"
  if [ ! -f "$jar" ]; then
    curl -sSfL -o "$jar.part" "https://repo1.maven.org/maven2/$1"
    mv "$jar.part" "$jar"
  fi
  echo "$2  $jar" | shasum -a 1 -c --quiet - || { rm -f "$jar"; echo "checksum mismatch: $1" >&2; exit 1; }
}
fetch com/cronutils/cron-utils/9.2.1/cron-utils-9.2.1.jar 5d3738bc7a2eaa45a94a76c6e87af54a95414637
fetch org/slf4j/slf4j-api/2.0.17/slf4j-api-2.0.17.jar d9e58ac9c7779ba3bf8142aff6c830617a7fe60f
if [ ! -f "$cache/classes/CronOracle.class" ] || [ "$here/CronOracle.java" -nt "$cache/classes/CronOracle.class" ]; then
  javac -cp "$cache/lib/*" -d "$cache/classes" "$here/CronOracle.java"
fi
exec java -XX:-OmitStackTraceInFastThrow -cp "$cache/classes:$cache/lib/*" CronOracle
