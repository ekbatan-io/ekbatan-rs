#!/usr/bin/env python3
"""Follow the Complete project setup page, as written, in an empty folder - and check it worked.

    python3 scripts/check-setup-guide.py                          # each database, each API: 8 runs
    python3 scripts/check-setup-guide.py --db pg --mode async

It reads docs/learn/complete-project-setup.md (its website copy says the same: the twins check
compares them), keeps the blocks for one API, and in page order writes every file the page shows
(a block whose first line names its file) and runs every shell command. Then it checks what the
page promises: no warning while building, the program's output, and the two rows in the events
table.

On MySQL, MariaDB and SQLite it makes the changes the page's "On another database" part lists,
and checks that the page still says each one:
  - build.rs: the dialect; ekbatan.toml: the url, the login, and on MySQL and MariaDB
    `eventlog_schema`;
  - the events table: the block for that database on docs/reference/tables/events.md, as the page
    says (MySQL's on MariaDB too), and on MySQL and MariaDB the first migration and the grant;
  - the wallets table: the migration of the example the page names for that database;
  - the Docker image, with a container of the script's own (wallet-mysql, wallet-mariadb).

One substitution, and only one, on every database: the page takes the crates from the git
repository; this takes them from this checkout, by path, so the page is checked against this
commit. Everything else, the versions of the other crates included, is resolved fresh, as a new
project would.

Needs cargo, Docker (not for SQLite) and the network (crates.io). The builds share one target
folder (--target-dir), so only the first builds the framework. A port the page's database needs
(5432, 3306) must be free; a container already named as the page's is left alone and the run
stops.
"""

from __future__ import annotations

import argparse
import os
import re
import shlex
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGE = ROOT / "docs" / "learn" / "complete-project-setup.md"
EVENTS_PAGE = ROOT / "docs" / "reference" / "tables" / "events.md"
GIT = "https://github.com/ekbatan-io/ekbatan-rs"
#: The one substitution: each crate the page takes from git, and its folder in this checkout.
CRATES = {"ekbatan": ROOT / "ekbatan", "ekbatan-schemagen": ROOT / "ekbatan-schemagen"}
DATABASES = ("pg", "mysql", "mariadb", "sqlite")
MODES = ("blocking", "async")
LABELS = {"**Blocking**": "blocking", "**Async**": "async"}
#: A block's first line naming its file: `# Cargo.toml`, `// src/main.rs`, `-- migrations/...`.
FILE_LINE = re.compile(r"^(?:#|//|--) ([\w./-]+\.(?:toml|rs|sql))$")
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
EVENTLOG_DATABASE = "wallet_eventlog"


@dataclass(frozen=True)
class Other:
    """What the page's "On another database" part says changes, for one database."""

    dialect: str
    url: str
    image: str | None
    container: str | None
    port: int | None
    events_section: str
    example: str


OTHERS = {
    "mysql": Other(
        "Dialect::MySql",
        "mysql://localhost:3306/wallet",
        "mysql:8.4",
        "wallet-mysql",
        3306,
        "MySQL",
        "axum-wallet-rest-mysql",
    ),
    "mariadb": Other(
        "Dialect::MariaDb",
        "mariadb://localhost:3306/wallet",
        "mariadb:11.8",
        "wallet-mariadb",
        3306,
        "MySQL",
        "axum-wallet-rest-mariadb",
    ),
    "sqlite": Other(
        "Dialect::Sqlite",
        "sqlite://wallet.db",
        None,
        None,
        None,
        "SQLite",
        "axum-wallet-rest-sqlite",
    ),
}
#: What the page must still say, for each change the script makes on another database.
PAGE_SAYS = {
    "mysql": [
        "`Dialect::MySql`",
        "`mysql://localhost:3306/wallet`",
        "`mysql:8.4`",
        f'`eventlog_schema = "{EVENTLOG_DATABASE}"`',
        f"`CREATE DATABASE IF NOT EXISTS {EVENTLOG_DATABASE};`",
        f"`GRANT ALL PRIVILEGES ON {EVENTLOG_DATABASE}.* TO 'wallet'@'%';`",
        "`axum-wallet-rest-mysql`",
    ],
    "mariadb": [
        "`Dialect::MariaDb`",
        "`mariadb://localhost:3306/wallet`",
        "`mariadb:11.8`",
        "MariaDB takes it as it is",
        "`-mariadb`",
    ],
    "sqlite": [
        "`Dialect::Sqlite`",
        "`sqlite://wallet.db`",
        "leave out `username` and `password`",
        "`DECIMAL_TEXT(19, 4) COLLATE decimal`",
        "The balance reads back as `35.50` there",
        "`-sqlite`",
    ],
}


@dataclass(frozen=True)
class Block:
    lang: str
    body: str
    mode: str | None


class Failed(Exception):
    pass


def blocks_of(text: str) -> list[Block]:
    """The page's fenced blocks, in order, each with the Blocking/Async label just above it."""
    blocks: list[Block] = []
    lines = text.splitlines()
    label: str | None = None
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.strip() in LABELS:
            label = LABELS[line.strip()]
        elif line.startswith("```"):
            lang = line[3:].strip()
            end = i + 1
            while not lines[end].startswith("```"):
                end += 1
            blocks.append(Block(lang, "\n".join(lines[i + 1 : end]) + "\n", label))
            label = None
            i = end
        elif line.strip():
            label = None
        i += 1
    return blocks


def section_block(text: str, heading: str, lang: str) -> str:
    """The first `lang` block under the `### heading` of a page."""
    start = text.index(f"\n### {heading}\n")
    fence = text.index(f"```{lang}\n", start) + len(f"```{lang}\n")
    return text[fence : text.index("```", fence)]


def substitute(cargo_toml: str) -> str:
    """The one substitution: each crate from this checkout, by path, instead of from git."""
    out = cargo_toml
    for name, folder in CRATES.items():
        git_form = f'{name} = {{ git = "{GIT}" }}'
        if git_form not in out:
            raise Failed(f"Cargo.toml no longer takes {name} as {git_form}")
        out = out.replace(git_form, f'{name} = {{ path = "{folder}" }}')
    if GIT in out:
        raise Failed("Cargo.toml takes a crate from git that this script doesn't know")
    return out


def port_free(port: int) -> bool:
    with socket.socket() as s:
        return s.connect_ex(("127.0.0.1", port)) != 0


def run(cmd: str, cwd: Path, env: dict[str, str], *, check: bool = True) -> subprocess.CompletedProcess:
    done = subprocess.run(cmd, shell=True, cwd=cwd, env=env, capture_output=True, text=True)
    if check and done.returncode != 0:
        raise Failed(f"`{cmd}` failed ({done.returncode}):\n{done.stdout}{done.stderr}")
    return done


def matches(expected: str, got: str) -> bool:
    """The same lines, trailing spaces aside, with any uuid standing for any other."""

    def lines(text: str) -> str:
        return "\n".join(line.rstrip() for line in text.strip().splitlines())

    pattern = re.escape(lines(expected)).replace(r"\-", "-")
    pattern = UUID.sub("[0-9a-f-]{36}", pattern)
    return re.fullmatch(pattern, lines(got)) is not None


class Run:
    """One database, one API: the page followed in a fresh folder."""

    def __init__(self, db: str, mode: str, target_dir: Path, keep: bool) -> None:
        self.db, self.mode, self.keep = db, mode, keep
        self.folder = Path(tempfile.mkdtemp(prefix=f"setup-guide-{db}-{mode}-"))
        self.cwd = self.folder
        self.env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir))
        self.started: list[str] = []
        self.migrations = 0

    def follow(self) -> None:
        page = PAGE.read_text()
        if self.db != "pg":
            for said in PAGE_SAYS[self.db]:
                if said not in page:
                    raise Failed(f"the page no longer says {said}, which the {self.db} run uses")
        blocks = [b for b in blocks_of(page) if b.mode in (None, self.mode)]
        expect_next: str | None = None
        for block in blocks:
            first = block.body.splitlines()[0] if block.body.strip() else ""
            named = FILE_LINE.match(first)
            if named:
                self.write(named.group(1), block.body)
            elif block.lang == "sh":
                for line in block.body.splitlines():
                    if line.strip():
                        expect_next = self.command(line.strip())
            elif block.lang == "" and expect_next is not None:
                self.check_output(expect_next, block.body)
                expect_next = None
        if self.db != "pg":
            self.other_database()

    # --- the page's files and commands ---

    def write(self, name: str, body: str) -> None:
        if name == "Cargo.toml":
            body = substitute(body)
        if self.db != "pg":
            body = self.changed_for_database(name, body)
            if body is None:
                return
        path = self.cwd / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body)
        if name.startswith("migrations/"):
            self.migrations += 1

    def command(self, line: str) -> str | None:
        """Runs one line of a shell block; says what its output is checked for, if anything."""
        words = shlex.split(line)
        if words[:1] == ["cd"]:
            self.cwd = self.cwd / words[1]
            return None
        if words[:2] == ["docker", "run"]:
            self.start_database(line)
            return None
        if words[:2] == ["docker", "exec"]:
            self.output = self.events_rows(line)
            return "events"
        if "cargo" in words and "run" in words:
            self.output = self.cargo_run(line)
            return "program"
        run(line, self.cwd, self.env)
        return None

    def start_database(self, line: str) -> None:
        if self.db == "sqlite":
            return
        other = OTHERS.get(self.db)
        name = other.container if other else "wallet-pg"
        port = other.port if other else 5432
        if run(f"docker ps -a --format '{{{{.Names}}}}'", self.cwd, self.env).stdout.split().count(name):
            raise Failed(f"a container named {name} exists already; this script leaves it alone")
        if not port_free(port):
            raise Failed(f"port {port} is taken; the page's database needs it")
        if other:
            line = self.other_docker_run(other)
        run(line, self.cwd, self.env)
        self.started.append(name)
        if other:
            # The page: run the grant once as root, after the container is up. PostgreSQL's
            # commands follow at once, as on the page.
            self.wait_ready(name)
            self.grant()

    def wait_ready(self, name: str) -> None:
        probe = {
            "pg": f"docker exec {name} pg_isready -U wallet -d wallet",
            "mysql": f"docker exec -e MYSQL_PWD=wallet {name} mysql -uwallet -h127.0.0.1 -e 'SELECT 1'",
            "mariadb": f"docker exec -e MYSQL_PWD=wallet {name} mariadb -uwallet -h127.0.0.1 -e 'SELECT 1'",
        }[self.db]
        for _ in range(120):
            if run(probe, self.cwd, self.env, check=False).returncode == 0:
                return
            time.sleep(1)
        raise Failed(f"{name} did not accept the login within 120 seconds")

    def cargo_run(self, line: str) -> str:
        done = run(line, self.cwd, self.env)
        warnings = [l for l in done.stderr.splitlines() if re.match(r"^warning\b", l)]
        if warnings:
            raise Failed("building printed warnings:\n" + done.stderr)
        return done.stdout

    def events_rows(self, line: str) -> str:
        if self.db == "pg":
            return run(line, self.cwd, self.env).stdout
        return ""

    def check_output(self, what: str, expected: str) -> None:
        if what == "program":
            expected = re.sub(r"migrated: \d+ ", f"migrated: {self.migrations} ", expected)
            if self.db == "sqlite":
                # The page: a DECIMAL_TEXT column keeps the number as written, so 35.50.
                expected = expected.replace("balance 35.5000 ", "balance 35.50 ")
            if not matches(expected, self.output):
                raise Failed(f"the program printed\n{self.output}\nwhere the page shows\n{expected}")
        elif what == "events" and self.db == "pg":
            if not matches(expected, self.output):
                raise Failed(f"the events table holds\n{self.output}\nwhere the page shows\n{expected}")

    # --- another database: the page's "On another database" part ---

    def changed_for_database(self, name: str, body: str) -> str | None:
        other = OTHERS[self.db]
        if name == "build.rs":
            return body.replace("Dialect::Postgres", other.dialect)
        if name == "ekbatan.toml":
            body = body.replace("postgres://localhost:5432/wallet", other.url)
            if self.db == "sqlite":
                body = "\n".join(
                    l
                    for l in body.splitlines()
                    if not l.startswith(("username", "password", "# Read from the environment"))
                ) + "\n"
            else:
                body = body.replace(
                    "[ekbatan.sharding.default_shard]",
                    f'[ekbatan.sharding]\neventlog_schema = "{EVENTLOG_DATABASE}"\n\n'
                    "[ekbatan.sharding.default_shard]",
                )
            return body
        if name == "migrations/V0001__eventlog.sql":
            events = section_block(EVENTS_PAGE.read_text(), other.events_section, "sql")
            if self.db != "sqlite":
                events = events[events.index("-- V0001__eventlog.sql") :]
                events = events.replace("eventlog.", f"{EVENTLOG_DATABASE}.")
                self.write_file(
                    "migrations/V0000__create_eventlog_database.sql",
                    f"CREATE DATABASE IF NOT EXISTS {EVENTLOG_DATABASE};\n",
                )
            return events
        if name == "migrations/V0002__wallets.sql":
            example = ROOT / "ekbatan-rs-examples" / other.example / "migrations" / "V0003__wallets.sql"
            return example.read_text()
        return body

    def write_file(self, name: str, body: str) -> None:
        path = self.cwd / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body)
        self.migrations += 1

    def other_docker_run(self, other: Other) -> str:
        prefix = "MYSQL" if self.db == "mysql" else "MARIADB"
        return (
            f"docker run -d --name {other.container} -p {other.port}:3306 "
            f"-e {prefix}_ROOT_PASSWORD=root -e {prefix}_USER=wallet -e {prefix}_PASSWORD=wallet "
            f"-e {prefix}_DATABASE=wallet {other.image}"
        )

    def other_database(self) -> None:
        """The checks the page's PostgreSQL commands make, done on this database."""
        expected = [("WalletCreateAction", "WalletCreatedEvent"), ("WalletDepositMoneyAction", "WalletMoneyDepositedEvent")]
        query = "SELECT action_name, event_type FROM {t} ORDER BY event_date"
        if self.db == "sqlite":
            with sqlite3.connect(self.cwd / "wallet.db") as conn:
                rows = conn.execute(query.format(t="events")).fetchall()
        else:
            client = "mysql" if self.db == "mysql" else "mariadb"
            out = run(
                f"docker exec -e MYSQL_PWD=wallet {OTHERS[self.db].container} {client} -uwallet -N -B "
                f"-e {shlex.quote(query.format(t=EVENTLOG_DATABASE + '.events'))}",
                self.cwd,
                self.env,
            ).stdout
            rows = [tuple(l.split("\t")) for l in out.splitlines() if l.strip()]
        if rows != expected:
            raise Failed(f"the events table holds {rows}, not {expected}")

    def grant(self) -> None:
        other = OTHERS[self.db]
        client = "mysql" if self.db == "mysql" else "mariadb"
        statement = f"GRANT ALL PRIVILEGES ON {EVENTLOG_DATABASE}.* TO 'wallet'@'%';"
        run(
            f"docker exec -e MYSQL_PWD=root {other.container} {client} -uroot -h127.0.0.1 "
            f"-e {shlex.quote(statement)}",
            self.cwd,
            self.env,
        )

    def close(self) -> None:
        for name in self.started:
            subprocess.run(["docker", "rm", "-f", name], capture_output=True)
        if not self.keep:
            shutil.rmtree(self.folder, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--db", choices=DATABASES, action="append")
    parser.add_argument("--mode", choices=MODES, action="append")
    parser.add_argument(
        "--target-dir",
        type=Path,
        default=Path(tempfile.gettempdir()) / "ekbatan-rs-setup-guide-target",
        help="the cargo target folder every run shares",
    )
    parser.add_argument("--keep", action="store_true", help="keep each project folder")
    args = parser.parse_args()
    failures = 0
    for db in args.db or DATABASES:
        for mode in args.mode or MODES:
            started = time.monotonic()
            one = Run(db, mode, args.target_dir, args.keep)
            try:
                one.follow()
                print(f"ok    {db:8} {mode:9} {time.monotonic() - started:6.1f}s")
            except Failed as failure:
                failures += 1
                print(f"FAIL  {db:8} {mode:9} {failure}")
            finally:
                one.close()
            if args.keep:
                print(f"      kept {one.folder}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
