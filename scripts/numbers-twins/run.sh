#!/usr/bin/env bash
# The numbers twin check: what Java's Jackson reads from a JSON value into each of Java's number
# types, text above all ("5", " 1.5 ", ""), and this port's number module on the same values
# (docs/FINISH-RUST-LEDGER.md, the follow-up to items 2 and 10).
#
#   scripts/numbers-twins/run.sh [--record]
#
# 1. Java's Jackson, from a throwaway clone of the Java repo (JAVA_REPO, default ../ekbatan,
#    cloned into WORK, default $TMPDIR/ekbatan-numbers-twins): java/NumbersTwinProbeTest.java,
#    copied into the clone's ekbatan-core tests, reads every value of inputs.txt into byte, Byte,
#    short, Short, int, Integer, long, Long, BigInteger, float, Float, double, Double and
#    BigDecimal fields, the way Ekbatan's handler reads an event, and lists the Unicode digits
#    Java's Character.digit reads: java.numbers.txt in OUT. Nothing is published, and the Java
#    repo itself is not touched.
# 2. ekbatan's `java_numbers` test reads the same values into every Rust number type and its
#    Option, and checks each against its Java twin, and against ekbatan-py's own recording of
#    Jackson (tests/fixtures/python.jackson-numbers.txt).
#
# inputs.txt begins with ekbatan-py's 54 values (tests/fixtures/number_text/input.txt), in order.
# With --record, java.numbers.txt replaces ekbatan/tests/fixtures', which a plain `cargo test`
# reads.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JAVA_REPO="${JAVA_REPO:-$ROOT/../ekbatan}"
WORK="${WORK:-${TMPDIR:-/tmp}/ekbatan-numbers-twins}"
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
OUT="$(cd "$OUT" && pwd)"
rm -f "$OUT"/java.numbers.txt

clone="$WORK/ekbatan-java"
if [ ! -d "$clone/.git" ]; then
  git clone --quiet "$JAVA_REPO" "$clone"
fi
echo "Java: $(git -C "$clone" log -1 --format='%h %s' | cut -c1-80)"
probe="$clone/ekbatan-core/src/test/java/io/ekbatan/core/numbers_twins"
mkdir -p "$probe"
cp "$HERE/java/NumbersTwinProbeTest.java" "$probe/"
(cd "$clone" && NUMBERS_TWINS_OUT="$OUT" NUMBERS_TWINS_INPUTS="$HERE/inputs.txt" \
    ./gradlew -q :ekbatan-core:test --rerun --tests '*NumbersTwinProbeTest' > "$OUT/java.log" 2>&1) \
  || { echo "  Java failed: see $OUT/java.log" >&2; exit 1; }
echo "  $(grep -c '^PROBE' "$OUT/java.numbers.txt") answers, $(grep '^JAVA' "$OUT/java.numbers.txt")"

if [ "$record" = yes ]; then
  cp "$OUT/java.numbers.txt" "$FIXTURES/"
  echo "Recorded in $FIXTURES"
fi

echo "Rust reads the same values..."
if (cd "$ROOT" && NUMBERS_TWINS_DIR="$OUT" \
    cargo test -q -p ekbatan --test java_numbers -- --nocapture > "$OUT/rust.log" 2>&1); then
  grep -E "checked" "$OUT/rust.log" | sed 's/^/  /'
  echo "  every check passes"
else
  echo "  a check failed: see $OUT/rust.log" >&2
  exit 1
fi
