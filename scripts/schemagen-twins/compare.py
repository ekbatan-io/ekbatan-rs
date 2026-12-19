"""The schemagen twin run's verdict (run.sh): Rust's and Python's labels, column by column,
must be the same but for the lines of expected-differences.txt, each of which must still occur.

    python3 compare.py OUT expected-differences.txt
"""

import sys
from pathlib import Path


def read(path: Path) -> dict[str, str]:
    lines = [line.split() for line in path.read_text().splitlines() if line.strip()]
    return {column: label for column, label in lines}


def main() -> int:
    out, expected_file = Path(sys.argv[1]), Path(sys.argv[2])
    expected = {}
    for line in expected_file.read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            run, column, rust, python = line.split()[:4]
            expected[(run, column)] = (rust, python)
    seen, unexpected, columns = set(), [], 0
    rust_runs = sorted(p.name for p in (out / "rust").glob("*.txt"))
    python_runs = sorted(p.name for p in (out / "python").glob("*.txt"))
    if rust_runs != python_runs:
        print(f"different runs: rust {rust_runs}, python {python_runs}")
        return 1
    for name in rust_runs:
        run = name.removesuffix(".txt")
        rust, python = read(out / "rust" / name), read(out / "python" / name)
        if list(rust) != list(python):
            unexpected.append(f"{run}: columns differ: rust {list(rust)}, python {list(python)}")
            continue
        for column in rust:
            columns += 1
            pair = (rust[column], python[column])
            if pair[0] == pair[1]:
                continue
            if expected.get((run, column)) == pair:
                seen.add((run, column))
            else:
                unexpected.append(f"{run} {column}: rust {pair[0]}, python {pair[1]}")
    missing = [f"{run} {column}" for (run, column) in expected if (run, column) not in seen]
    for line in unexpected:
        print(f"unexpected: {line}")
    for line in missing:
        print(f"expected but not seen: {line}")
    if unexpected or missing:
        return 1
    print(
        f"the same: {len(rust_runs)} runs, {columns} columns; "
        f"{len(seen)} expected differences, each seen"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
