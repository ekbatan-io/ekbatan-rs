#!/usr/bin/env bash
# Prints the classpath of real Flyway 13.10.3 and the JDBC drivers Java's Ekbatan pins, for the
# twin runs (wallet-example/tests/flyway_twins.rs).
#
# Each jar is taken from the local Maven repository (~/.m2) or Gradle's cache when it is there.
# With --download, a jar found in neither is fetched from Google's copy of Maven Central, or from
# Maven Central when the copy fails, into target/flyway-twins-jars (CI has no caches); every jar,
# cached or fetched, must match the SHA-256 written here, or the script stops.
set -euo pipefail

# group:artifact:version sha256
JARS=(
  "org.flywaydb:flyway-core:13.10.3 eb38d49092c423aa421fab351df5fd093e2bc07449b100a7ace4aca9efbb9f3c"
  "org.flywaydb:flyway-database-postgresql:13.10.3 7a012fd805f0752028d571dc9284e23697d70652fed5cc347dca3a0206939f6f"
  "org.flywaydb:flyway-database-cockroachdb:13.10.3 f3cb547d3c2fc3c881ad31a41e22ac0310f2083c048234dc85a494be9ce2cbcc"
  "org.flywaydb:flyway-mysql:13.10.3 678b40aa911d92eb334a1a14ca9a82b6b3dab47a6469e27f7b6b5380b15570d0"
  "com.fasterxml.jackson.core:jackson-annotations:2.22 21ddb598807d3a51a876704eb979d9296e1c6a6f47ab1826ff88c6d6a127a2d0"
  # Flyway reads a plugin's setting (`postgresql.transactional.lock`) with Jackson 3.
  "tools.jackson.core:jackson-databind:3.1.7 48c781de87e2016e1f0d973748a27130f11643e7ac080173f40e2d9669d84be3"
  "tools.jackson.core:jackson-core:3.1.7 7608c367fd8a92666d28711519599543c180298259963184ce04d2947a8f71e7"
  "org.postgresql:postgresql:42.7.14 73914527305a40cce504b0d3d90b23caf565136912d607ae8ae7c5895512332c"
  "com.mysql:mysql-connector-j:26.10.0 cef70caf532833c9ab8f41f74773ce22c08bf503fad215c9c2ee1e9db87e759e"
  "org.mariadb.jdbc:mariadb-java-client:4.0.0 bb1211dac59ef4c54b7a8ad4755a913d36d2e81b34ca1d4cb9ffa9d5633df01f"
  # The SQLite JDBC driver Flyway runs on for the SQLite twins (SQLite 3.55 inside).
  "org.xerial:sqlite-jdbc:3.55.0.0 e3c658125a6faf6399baa84bb4418c739f4eab8266be9648c0c1a0df97ec2c0f"
)

download=false
if [[ "${1:-}" == "--download" ]]; then
  download=true
fi

root="$(cd "$(dirname "$0")/../.." && pwd)"
fetched="$root/target/flyway-twins-jars"

sha256() {
  if command -v sha256sum >/dev/null; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

classpath=""
for entry in "${JARS[@]}"; do
  coordinates="${entry% *}"
  want="${entry#* }"
  IFS=: read -r group artifact version <<<"$coordinates"
  file="$artifact-$version.jar"
  jar=""
  m2="$HOME/.m2/repository/${group//.//}/$artifact/$version/$file"
  if [[ -f "$m2" ]]; then
    jar="$m2"
  else
    for candidate in "$HOME"/.gradle/caches/modules-2/files-2.1/"$group"/"$artifact"/"$version"/*/"$file"; do
      if [[ -f "$candidate" ]]; then
        jar="$candidate"
        break
      fi
    done
  fi
  if [[ -z "$jar" && -f "$fetched/$file" ]]; then
    jar="$fetched/$file"
  fi
  if [[ -z "$jar" ]]; then
    if [[ "$download" != true ]]; then
      echo "classpath.sh: $coordinates is in neither ~/.m2 nor Gradle's cache; run with --download" >&2
      exit 1
    fi
    mkdir -p "$fetched"
    # Google's copy of Maven Central first: Maven Central answers "429 Too Many Requests" when
    # GitHub's runners ask it too often. Either way, the SHA-256 below must match.
    path="${group//.//}/$artifact/$version/$file"
    curl -fsSL "https://maven-central.storage-download.googleapis.com/maven2/$path" -o "$fetched/$file.part" \
      || curl -fsSL "https://repo1.maven.org/maven2/$path" -o "$fetched/$file.part"
    mv "$fetched/$file.part" "$fetched/$file"
    jar="$fetched/$file"
  fi
  got="$(sha256 "$jar")"
  if [[ "$got" != "$want" ]]; then
    echo "classpath.sh: $jar has SHA-256 $got, expected $want" >&2
    exit 1
  fi
  classpath="${classpath:+$classpath:}$jar"
done
echo "$classpath"
