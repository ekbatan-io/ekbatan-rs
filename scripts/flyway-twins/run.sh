#!/usr/bin/env bash
# The twin runs: real Flyway 13.10.3 beside ekbatan-rs's migrator on PostgreSQL, MySQL, MariaDB
# and SQLite (wallet-example/tests/flyway_twins.rs). Needs a JDK (17 or newer) and Docker for the
# three servers; SQLite runs on a file, with Flyway on the SQLite JDBC driver (classpath.sh).
#
#   scripts/flyway-twins/run.sh              jars from ~/.m2 or Gradle's cache only
#   scripts/flyway-twins/run.sh --download   jars missing there fetched (CI): from Google's copy
#                                            of Maven Central, or Maven Central when it fails
#
# EKBATAN_FLYWAY_TWINS_DATABASES=postgres,mysql,mariadb,sqlite and EKBATAN_FLYWAY_TWINS_SCENARIOS=a,b
# narrow the run. The report and every output land in target/tmp/flyway-twins/.
set -euo pipefail
cd "$(dirname "$0")/../.."
EKBATAN_FLYWAY_TWINS_CLASSPATH="$(scripts/flyway-twins/classpath.sh "$@")"
export EKBATAN_FLYWAY_TWINS_CLASSPATH
exec cargo test -p wallet-example --test flyway_twins -- --nocapture
