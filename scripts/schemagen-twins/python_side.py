"""Python's side of the schemagen twin run (run.sh): each scenario's migrations through
ekbatan-py's schemagen, as a project runs it (`python -m ekbatan.schemagen`, the scenario's
rules.toml as its config), on each database, and per column what took it: rule NN (a forced
type `name = "String(10NN)"`), a built-in kind, or the default mapping.

    uv run --project ../ekbatan-py python python_side.py SCENARIOS OUT
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

IMAGES = {
    "postgres": "postgres:17-alpine",
    "mysql": "mysql:8.4",
    "mariadb": "mariadb:11.8",
    "sqlite": "sqlite",
}

TABLE = re.compile(r'^    "(?P<name>[^"]+)",$')
COLUMN = re.compile(r'^    sqlalchemy\.Column\("(?P<name>[^"]+)", (?P<type>.+)$')
PARAMETER = re.compile(r"^        (?P<name>\w+): (?P<type>.+),$")


def label(column_type: str, record_type: str, built_ins: bool) -> str:
    rule = re.match(r"sqlalchemy\.String\(10(\d\d)\)", column_type)
    if rule:
        return f"R{int(rule.group(1))}"
    kind = record_type.removesuffix(" | None")
    # A TIMESTAMPTZ's record says OffsetDateTime with the built-ins off too: the type table's.
    if kind == "OffsetDateTime" and built_ins:
        return "OffsetDateTime"
    if column_type.startswith("timestamp_column("):
        return "Kind::LocalDateTime" if kind == "LocalDateTime" else "Kind::Instant"
    if column_type.startswith("json_column("):
        return "Kind::Json"
    if column_type.startswith("uuid_column("):
        return "Kind::Uuid"
    return "default"


def labels(module: str, built_ins: bool) -> list[str]:
    """`table.column label`, in the module's order."""
    columns: dict[tuple[str, str], str] = {}
    records: dict[tuple[str, str], str] = {}
    table = None
    in_table = in_init = False
    for line in module.splitlines():
        if line.endswith("sqlalchemy.Table("):
            in_table, table = True, None
            continue
        if in_table and table is None:
            found = TABLE.match(line)
            if found:
                table = found["name"]
            continue
        if in_table and line == ")":
            in_table = False
            continue
        if in_table:
            found = COLUMN.match(line)
            if found:
                columns[(table, found["name"])] = found["type"]
            continue
        if line == "    def __init__(":
            in_init = True
            continue
        if in_init and line.startswith("    ) -> None:"):
            in_init = False
            continue
        if in_init:
            found = PARAMETER.match(line)
            if found:
                records[(table, found["name"])] = found["type"]
    return [
        f"{table}.{column} {label(kind, records.get((table, column), ''), built_ins)}"
        for (table, column), kind in columns.items()
    ]


def main() -> int:
    scenarios, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for scenario in sorted(p for p in scenarios.iterdir() if p.is_dir()):
        rules = scenario / "rules.toml"
        table = tomllib.loads(rules.read_text())["tool"]["ekbatan"]["schemagen"]
        built_ins = table.get("default-forced-types", True)
        for database, image in IMAGES.items():
            sql = scenario / f"{database}.sql"
            if not sql.exists():
                continue
            with tempfile.TemporaryDirectory() as folder:
                migrations = Path(folder) / "migrations"
                migrations.mkdir()
                (migrations / "V0001__tables.sql").write_text(sql.read_text())
                out_file = Path(folder) / "schema.py"
                command = [sys.executable, "-m", "ekbatan.schemagen", "--config", str(rules)]
                command += ["--migrations", str(migrations), "--out", str(out_file)]
                subprocess.run([*command, "--image", image], check=True)
                module = out_file.read_text()
            lines = labels(module, built_ins)
            (out / f"{scenario.name}-{database}.txt").write_text("\n".join(lines) + "\n")
            print(f"python: {scenario.name} on {database}: {len(lines)} columns", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
