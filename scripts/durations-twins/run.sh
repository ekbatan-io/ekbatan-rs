#!/usr/bin/env bash
# The durations twin check: Java Ekbatan, ekbatan-py and this port on the same durations.
#
#   scripts/durations-twins/run.sh [--record]
#
# 1. This port writes its text for 500-odd durations (ekbatan's `java_durations` test):
#    rust.durations.txt in OUT.
# 2. Java's Jackson, from a throwaway clone of the Java repo (JAVA_REPO, default ../ekbatan,
#    cloned into WORK, default $TMPDIR/ekbatan-durations-twins): java/DurationsTwinProbeTest.java,
#    copied into the clone's ekbatan-core tests, writes 2,000 and more durations, reads every
#    input of inputs.txt, and reads this port's text: java.durations.txt. Nothing is published,
#    and the Java repo itself is not touched.
# 3. ekbatan-py (PY_REPO, default ../ekbatan-py, its .venv) reads this port's text as its handler
#    reads an event: python.durations.txt.
# 4. The `java_durations` test checks this port against all three.
#
# With --record, java.durations.txt and python.durations.txt replace ekbatan/tests/fixtures',
# which a plain `cargo test` reads.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
PY_REPO="${PY_REPO:-$ROOT/../ekbatan-py}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-durations-twins}"
OUT="${OUT:-$WORK/out}"
FIXTURES="$ROOT/ekbatan/tests/fixtures"

record=no
for arg in "$@"; do
  case "$arg" in
    --record) record=yes ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
mkdir -p "$OUT"
rm -f "$OUT"/rust.durations.txt "$OUT"/java.durations.txt "$OUT"/python.durations.txt

echo "Rust writes its text..."
# This also compares the text with the recorded one; with --record a difference is expected.
(cd "$ROOT" && DURATIONS_TWINS_OUT="$OUT" \
    cargo test -q -p ekbatan --test java_durations -- rust_text_for_the_twins > "$OUT/rust.write.log" 2>&1) || true
[ -s "$OUT/rust.durations.txt" ] || { echo "  no text: see $OUT/rust.write.log" >&2; exit 1; }
echo "  $(wc -l < "$OUT/rust.durations.txt" | xargs) durations"

clone="$WORK/ekbatan-java"
if [ ! -d "$clone/.git" ]; then
  git clone --quiet "$JAVA_REPO" "$clone"
fi
echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
probe="$clone/ekbatan-core/src/test/java/io/ekbatan/core/durations_twins"
mkdir -p "$probe"
cp "$HERE/java/DurationsTwinProbeTest.java" "$probe/"
(cd "$clone" && DURATIONS_TWINS_OUT="$OUT" DURATIONS_TWINS_INPUTS="$HERE/inputs.txt" \
    DURATIONS_TWINS_RUST="$OUT/rust.durations.txt" \
    ./gradlew -q :ekbatan-core:test --rerun --tests '*DurationsTwinProbeTest' > "$OUT/java.log" 2>&1) \
  || { echo "  Java failed: see $OUT/java.log" >&2; exit 1; }
for kind in write read rust; do
  echo "  $kind: $(grep -c "^$kind	" "$OUT/java.durations.txt") lines"
done

echo "Python reads Rust's text..."
[ -x "$PY_REPO/.venv/bin/python" ] || { echo "  no $PY_REPO/.venv: run uv sync there" >&2; exit 1; }
"$PY_REPO/.venv/bin/python" "$HERE/python/read_durations.py" "$OUT/rust.durations.txt" \
  > "$OUT/python.durations.txt"
echo "  $(wc -l < "$OUT/python.durations.txt" | xargs) lines"

if [ "$record" = yes ]; then
  cp "$OUT/java.durations.txt" "$OUT/python.durations.txt" "$FIXTURES/"
  echo "Recorded in $FIXTURES"
fi

echo "Rust checks all three..."
if (cd "$ROOT" && DURATIONS_TWINS_DIR="$OUT" \
    cargo test -q -p ekbatan --test java_durations > "$OUT/rust.check.log" 2>&1); then
  echo "  every check passes"
else
  echo "  a check failed: see $OUT/rust.check.log" >&2
  exit 1
fi
