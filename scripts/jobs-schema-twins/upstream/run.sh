#!/usr/bin/env bash
# Java's db-scheduler itself (16.12.0, the version Ekbatan uses) with its table named
# `schema.table`, as the jobs table is with `jobs.schema` set: it schedules into
# `orders_jobs.scheduled_tasks` on PostgreSQL and MySQL and reads the row back, and tries a name
# that is not a table name. The port's own `a_table_in_another_schema` case
# (DB_SCHEDULER_CASE=a_table_in_another_schema cargo test -p db-scheduler --lib db_tests::) does the
# same on each database.
#
#   scripts/jobs-schema-twins/upstream/run.sh
#
# Needs a JDK and Docker. The jars come from the local Maven repository (~/.m2), where a build of
# the Java repo leaves them; the script stops the two containers it starts.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
M2="${M2:-$HOME/.m2/repository}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-jobs-schema-upstream}"
CP="$M2/com/github/kagkarlsson/db-scheduler/16.12.0/db-scheduler-16.12.0.jar"
CP+=":$M2/org/postgresql/postgresql/42.7.14/postgresql-42.7.14.jar"
CP+=":$M2/com/mysql/mysql-connector-j/9.7.0/mysql-connector-j-9.7.0.jar"
CP+=":$M2/org/slf4j/slf4j-api/2.0.17/slf4j-api-2.0.17.jar"
for jar in ${CP//:/ }; do
  [ -f "$jar" ] || { echo "missing $jar (build the Java repo once, or fetch it)" >&2; exit 1; }
done
mkdir -p "$WORK/classes"
javac -cp "$CP" -d "$WORK/classes" "$HERE/UpstreamSchemaTable.java"

pg=$(docker run -d --rm -e POSTGRES_PASSWORD=pw -p 127.0.0.1::5432 mirror.gcr.io/postgres:17-alpine)
my=$(docker run -d --rm -e MYSQL_ROOT_PASSWORD=pw -e MYSQL_DATABASE=app -p 127.0.0.1::3306 mirror.gcr.io/mysql:8.4)
trap 'docker stop "$pg" "$my" > /dev/null' EXIT
for _ in $(seq 60); do docker exec "$pg" pg_isready -U postgres > /dev/null 2>&1 && break; sleep 1; done
for _ in $(seq 90); do docker exec "$my" mysql -uroot -ppw -e 'select 1' app > /dev/null 2>&1 && break; sleep 1; done
sleep 2
pg_port=$(docker port "$pg" 5432 | head -1 | cut -d: -f2)
my_port=$(docker port "$my" 3306 | head -1 | cut -d: -f2)
java -cp "$WORK/classes:$CP" UpstreamSchemaTable pg \
  "jdbc:postgresql://127.0.0.1:$pg_port/postgres?user=postgres&password=pw" 2>&1 | grep '^UPSTREAM'
java -cp "$WORK/classes:$CP" UpstreamSchemaTable mysql \
  "jdbc:mysql://127.0.0.1:$my_port/app?user=root&password=pw" 2>&1 | grep '^UPSTREAM'
