#!/usr/bin/env bash
# The duration twin run: the same inputs - Java's own TCKDuration parse cases with their
# variants, and 400,000 seeded random ones - read by ekbatan's ISO-8601 duration reader
# (`distributed_jobs::config`, the test `twin_inputs_and_results`) and by Java's
# `Duration.parse` (Twin.java). The two results must be the same, line for line.
# Needs `java` 11 or later on the PATH.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$root/target/duration-twins"
mkdir -p "$dir"
cd "$root"
DURATION_TWINS_DIR="$dir" cargo test -p ekbatan --lib --quiet -- --ignored --exact \
  distributed_jobs::config::tests::twin_inputs_and_results
java "$root/scripts/duration-twins/Twin.java" "$dir"
if cmp -s "$dir/rust.txt" "$dir/java.txt"; then
  echo "the same: $(wc -l <"$dir/java.txt" | tr -d ' ') inputs," \
    "$(grep -vc 'refused$' "$dir/java.txt") read, $(grep -c 'refused$' "$dir/java.txt") refused"
else
  echo "different (rust.txt < > java.txt):"
  diff "$dir/rust.txt" "$dir/java.txt" | head -20
  exit 1
fi
