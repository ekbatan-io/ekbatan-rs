#!/usr/bin/env bash
# The schemagen twin run: the same migrations and forced types (scenarios/, in Python's TOML)
# through ekbatan-py's schemagen and Rust's, on PostgreSQL, MySQL, MariaDB and SQLite. Per
# column, what took it - a rule, a built-in kind, the default mapping - must be the same, but for
# the lines of expected-differences.txt, each of which must still occur.
# Needs Docker, uv, and ekbatan-py beside this repository (or EKBATAN_PY pointing at it).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
here="$root/scripts/schemagen-twins"
out="$root/target/schemagen-twins"
python_project="${EKBATAN_PY:-$root/../ekbatan-py}"
rm -rf "$out"
mkdir -p "$out/rust" "$out/python"
cd "$root"
SCHEMAGEN_TWINS_SCENARIOS="$here/scenarios" SCHEMAGEN_TWINS_OUT="$out/rust" \
  cargo test -p ekbatan-schemagen --test twins --quiet -- --ignored --exact --nocapture twin_labels
uv run --quiet --project "$python_project" python "$here/python_side.py" \
  "$here/scenarios" "$out/python"
python3 "$here/compare.py" "$out" "$here/expected-differences.txt"
