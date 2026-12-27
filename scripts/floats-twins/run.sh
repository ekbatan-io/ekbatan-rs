#!/usr/bin/env bash
# The floats twin check: Java Ekbatan, ekbatan-py and this port on the same doubles and floats,
# NaN and the infinities above all (docs/FINISH-RUST-LEDGER.md, item 2).
#
#   scripts/floats-twins/run.sh [--record] [--many]
#
# 1. This port writes its text for each case, in a field of each kind (ekbatan's `java_floats`
#    test): rust.floats.txt in OUT.
# 2. Java's Jackson, from a throwaway clone of the Java repo (JAVA_REPO, default ../ekbatan,
#    cloned into WORK, default $TMPDIR/ekbatan-floats-twins): java/FloatsTwinProbeTest.java, copied
#    into the clone's ekbatan-core tests, writes the same cases the way Ekbatan's event writer
#    does, reads every input of inputs.txt the way its handler reads an event, and reads this
#    port's text: java.floats.txt. Nothing is published, and the Java repo itself is not touched.
# 3. ekbatan-py (PY_REPO, default ../ekbatan-py, its .venv) writes the double cases, and reads this
#    port's text as its handler reads an event: python.floats.txt.
# 4. The `java_floats` test checks this port against both.
#
# With --record, java.floats.txt and python.floats.txt replace ekbatan/tests/fixtures', which a
# plain `cargo test` reads. With --many, also the deep run: Java's Double.toString and
# Float.toString for a million random values of each (java/ManyFloats.java, run with the `java` on
# the PATH), which this port must write as the same text.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
PY_REPO="${PY_REPO:-$ROOT/../ekbatan-py}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-floats-twins}"
OUT="${OUT:-$WORK/out}"
FIXTURES="$ROOT/ekbatan/tests/fixtures"

record=no
many=no
for arg in "$@"; do
  case "$arg" in
    --record) record=yes ;;
    --many) many=yes ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
rm -f "$OUT"/rust.floats.txt "$OUT"/java.floats.txt "$OUT"/python.floats.txt

echo "Rust writes its text..."
# This also compares the text with the recorded one; with --record a difference is expected.
(cd "$ROOT" && FLOATS_TWINS_OUT="$OUT" \
    cargo test -q -p ekbatan --test java_floats -- rust_text_for_the_twins > "$OUT/rust.write.log" 2>&1) || true
[ -s "$OUT/rust.floats.txt" ] || { echo "  no text: see $OUT/rust.write.log" >&2; exit 1; }
echo "  $(wc -l < "$OUT/rust.floats.txt" | xargs) values"

clone="$WORK/ekbatan-java"
if [ ! -d "$clone/.git" ]; then
  git clone --quiet "$JAVA_REPO" "$clone"
fi
echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
probe="$clone/ekbatan-core/src/test/java/io/ekbatan/core/floats_twins"
mkdir -p "$probe"
cp "$HERE/java/FloatsTwinProbeTest.java" "$probe/"
(cd "$clone" && FLOATS_TWINS_OUT="$OUT" FLOATS_TWINS_INPUTS="$HERE/inputs.txt" \
    FLOATS_TWINS_RUST="$OUT/rust.floats.txt" \
    ./gradlew -q :ekbatan-core:test --rerun --tests '*FloatsTwinProbeTest' > "$OUT/java.log" 2>&1) \
  || { echo "  Java failed: see $OUT/java.log" >&2; exit 1; }
for kind in write read rust; do
  echo "  $kind: $(grep -c "^$kind	" "$OUT/java.floats.txt") lines"
done

echo "Python writes its doubles and reads Rust's text..."
[ -x "$PY_REPO/.venv/bin/python" ] || { echo "  no $PY_REPO/.venv: run uv sync there" >&2; exit 1; }
"$PY_REPO/.venv/bin/python" "$HERE/python/floats.py" "$OUT/rust.floats.txt" \
  > "$OUT/python.floats.txt"
echo "  $(wc -l < "$OUT/python.floats.txt" | xargs) lines"

if [ "$record" = yes ]; then
  cp "$OUT/java.floats.txt" "$OUT/python.floats.txt" "$FIXTURES/"
  echo "Recorded in $FIXTURES"
fi

echo "Rust checks both..."
if (cd "$ROOT" && FLOATS_TWINS_DIR="$OUT" \
    cargo test -q -p ekbatan --test java_floats > "$OUT/rust.check.log" 2>&1); then
  echo "  every check passes"
else
  echo "  a check failed: see $OUT/rust.check.log" >&2
  exit 1
fi

if [ "$many" = yes ]; then
  echo "The deep run: a million random values of each kind..."
  java "$HERE/java/ManyFloats.java" 1000000 "$OUT/many.floats.txt"
  if (cd "$ROOT" && FLOATS_TWINS_MANY="$OUT/many.floats.txt" \
      cargo test -q --release -p ekbatan --test java_floats -- --ignored --nocapture \
      > "$OUT/rust.many.log" 2>&1); then
    echo "  $(grep -o '^[0-9]* values written as Java writes them' "$OUT/rust.many.log")"
  else
    echo "  a value differs: see $OUT/rust.many.log" >&2
    exit 1
  fi
fi
