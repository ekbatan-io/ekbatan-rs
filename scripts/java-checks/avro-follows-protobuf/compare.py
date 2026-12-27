"""Compares what Java's Avro and Protobuf transforms made of each case in cases.tsv.

Usage: compare.py cases.tsv avro.tsv protobuf.tsv

Prints one line per case and exits 1 when a case is not as its `expect` column says:
`same` (both messages hold the same), `differs` (a known difference), `avro=<outcome>` (Avro only).
"""

from __future__ import annotations

import sys
from pathlib import Path


def outcomes(path: Path) -> dict[str, tuple[str, str]]:
    found: dict[str, tuple[str, str]] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line:
            continue
        case_id, outcome, reason = (line.split("\t", 2) + ["", ""])[:3]
        found[case_id] = (outcome, reason)
    return found


def shown(text: str, width: int = 44) -> str:
    return text if len(text) <= width else text[: width - 3] + "..."


def main() -> int:
    cases_path, avro_path, protobuf_path = (Path(arg) for arg in sys.argv[1:4])
    avro = outcomes(avro_path)
    protobuf = outcomes(protobuf_path)
    wrong = 0
    counts = {"same": 0, "differs": 0, "avro": 0}
    refusals: list[str] = []
    print(f"{'case':<6} {'what':<46} {'Avro':<44} {'Protobuf':<44} {'expect':<8} verdict")
    for line in cases_path.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        column = line.split("\t")
        case_id, avro_type, proto_type, expect, what = (
            column[0],
            column[2],
            column[3],
            column[5],
            column[6],
        )
        a, a_reason = avro.get(case_id, ("-", "")) if avro_type != "-" else ("-", "")
        p, p_reason = protobuf.get(case_id, ("-", "")) if proto_type != "-" else ("-", "")
        if expect == "same":
            ok = a == p and a != "-"
            verdict = "ok" if ok else "NOT THE SAME"
        elif expect == "differs":
            ok = a != p
            verdict = "ok (differs)" if ok else "NOW THE SAME"
        elif expect.startswith("avro="):
            ok = a == expect[len("avro=") :]
            verdict = "ok" if ok else "NOT " + expect
        else:
            ok = False
            verdict = "unknown expect " + expect
        counts["avro" if expect.startswith("avro=") else expect] = (
            counts.get("avro" if expect.startswith("avro=") else expect, 0) + 1
        )
        if not ok:
            wrong += 1
        print(f"{case_id:<6} {shown(what, 46):<46} {shown(a):<44} {shown(p):<44} {shown(expect, 8):<8} {verdict}")
        if a == "refused":
            refusals.append(f"  {case_id} Avro: {a_reason}")
        if p == "refused":
            refusals.append(f"  {case_id} Protobuf: {p_reason}")
    print()
    print("Why each refusal:")
    print("\n".join(refusals))
    print()
    total = sum(counts.values())
    print(
        f"{total} cases: {counts['same']} must match, {counts['differs']} known differences,"
        f" {counts['avro']} Avro only; {wrong} not as expected"
    )
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
