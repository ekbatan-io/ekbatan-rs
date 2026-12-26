#!/usr/bin/env python3
"""Writes each example's MySQL, MariaDB and SQLite copies from its PostgreSQL source.

The `-pg` project is the source. Its `src/` is copied byte for byte (with the crate name
changed); its `Cargo.toml`, `build.rs`, `ekbatan.toml`, `README.md` and `tests/` are copied with
the few database-specific lines changed. A copy's `migrations/` is its own and is never
touched: the DDL differs per database (native UUID and JSONB against CHAR(36), MariaDB's JSON
and MySQL's checked text; on SQLite, money as text and the keyed locks' table).

SQLite is a file, not a server: its copies have no `compose.yaml` and no container in the test,
and no login in `ekbatan.toml`.

    python3 ekbatan-rs-examples/sync-examples.py           # write the copies
    python3 ekbatan-rs-examples/sync-examples.py --check   # fail if a copy is out of date
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SOURCES = ["axum-wallet-rest", "axum-wallet-rest-async"]

DATABASES = {
    "mysql": {
        "name": "MySQL",
        "dialect": "MySql",
        "url": "mysql://localhost:3306/wallet",
        "container": ("mysql::Mysql", "Mysql", "8.4", 3306),
        "test_url": "mysql://127.0.0.1:{port}/test",
        "env": ("MYSQL_USER", "MYSQL_PASSWORD"),
        "compose": """# The database `cargo run` talks to, with the login and database `ekbatan.toml` defaults to.
# `docker compose up -d` starts it; `docker compose down` removes it. init.sql lets `wallet`
# create the `wallet_eventlog` database the first migration makes.
services:
  mysql:
    image: mysql:8.4
    environment:
      MYSQL_ROOT_PASSWORD: root
      MYSQL_USER: wallet
      MYSQL_PASSWORD: wallet
      MYSQL_DATABASE: wallet
      TZ: UTC
    ports:
      - "3306:3306"
    volumes:
      - "./init.sql:/docker-entrypoint-initdb.d/init.sql:ro"
""",
    },
    "mariadb": {
        "name": "MariaDB",
        "dialect": "MariaDb",
        "url": "mariadb://localhost:3306/wallet",
        "container": ("mariadb::Mariadb", "Mariadb", "11.8", 3306),
        "test_url": "mariadb://127.0.0.1:{port}/test",
        "env": ("MARIADB_USER", "MARIADB_PASSWORD"),
        "compose": """# The database `cargo run` talks to, with the login and database `ekbatan.toml` defaults to.
# `docker compose up -d` starts it; `docker compose down` removes it. init.sql lets `wallet`
# create the `wallet_eventlog` database the first migration makes.
services:
  mariadb:
    image: mariadb:11.8
    environment:
      MARIADB_ROOT_PASSWORD: root
      MARIADB_USER: wallet
      MARIADB_PASSWORD: wallet
      MARIADB_DATABASE: wallet
      TZ: UTC
    ports:
      - "3306:3306"
    volumes:
      - "./init.sql:/docker-entrypoint-initdb.d/init.sql:ro"
""",
    },
    "sqlite": {
        "name": "SQLite",
        "dialect": "Sqlite",
        "url": "sqlite://wallet.db",
    },
}


def replace(text: str, old: str, new: str) -> str:
    """`old` replaced by `new`; `old` must be there, so a change to the source isn't missed."""
    if old not in text:
        raise SystemExit(f"sync-examples.py: the source no longer has:\n{old}")
    return text.replace(old, new)


def rewrite_sqlite(text: str, path: Path) -> str:
    """SQLite's lines: a file in place of a server, no login, SQLite's own settings."""
    name = path.name
    if name == "ekbatan.toml":
        text = replace(
            text,
            """# One database, with a pool for each kind of work. `${NAME:-default}` is an environment variable
# with a default, so the file runs as it is against the server in compose.yaml, and the same file
# runs anywhere else with the variables set. The test fills them from its container.""",
            """# One database file, with a pool for each kind of work. `${NAME:-default}` is an environment
# variable with a default, so the file runs as it is (the file `wallet.db`, made in the working
# directory on first start), and the same file runs anywhere else with the variable set. The test
# points it at a file in a temporary folder.""",
        )
        text = replace(
            text,
            """# The login lives here, never in the URL - a URL is logged and repeated.
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD:-wallet}"
""",
            "# SQLite has no login: no username or password.\n",
        )
        text = replace(
            text,
            """username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD:-wallet}"
""",
            "",
        )
        text = replace(
            text,
            """# Extra driver settings, each name exactly as the driver spells it; handed to the driver beside
# the URL, never printed. PostgreSQL shows application_name in pg_stat_activity. Every session
# is in UTC without a setting: ekbatan's connections set it.
data_source_properties = { application_name = "wallet-service" }""",
            """# SQLite's settings (busy_timeout, journal_mode, synchronous, foreign_keys, cache_size), set on
# every connection. Without them: WAL, foreign keys on, a write waiting up to 5 seconds for
# another. synchronous = normal is safe in WAL and saves a disk flush on each commit. Times are
# written as UTC text without a setting.
data_source_properties = { synchronous = "normal" }""",
        )
        text = replace(
            text,
            """# Held locks - the deposit's. Each held lock keeps one connection, so this is the most locks held
# at once. A lock is held on purpose for as long as it takes, so leak detection stays off
# (PT0S).""",
            """# Held locks - the deposit's. On SQLite a lock is a row of the keyed_locks table
# (migrations/V0005__keyed_locks.sql). Each held lock keeps one connection, so this is the most
# locks held at once. A lock is held on purpose for as long as it takes, so leak detection stays
# off (PT0S).""",
        )
    elif name == "Cargo.toml":
        text = replace(text, "testcontainers-modules.workspace = true\n", "")
    elif name == "build.rs":
        text = replace(
            text,
            """//! Generates `schema.rs` (the tables, read by `ekbatan-schemagen` from a throwaway PostgreSQL
//! with `migrations/` applied), as Java's build runs jOOQ's codegen. Needs Docker. Runs again
//! when a migration changes.""",
            """//! Generates `schema.rs` (the tables, read by `ekbatan-schemagen` from a throwaway SQLite file
//! with `migrations/` applied), as Java's build runs jOOQ's codegen. No Docker. Runs again when
//! a migration changes.""",
        )
    elif name == "api.rs":
        text = replace(text, "on a real PostgreSQL", "on a real SQLite file")
        text = text.replace("use ekbatan::blocking::block_on;\n", "")
        text = replace(
            text,
            """use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
""",
            "",
        )
        text = replace(
            text,
            """/// The config file `main` reads. The test reads the same file, its placeholders filled from the
/// containers.""",
            """/// The config file `main` reads. The test reads the same file, its placeholder filled with a
/// file in a temporary folder.""",
        )
        text = replace(
            text,
            """("current_setting('application_name')", "wallet-service")""",
            """("CAST((SELECT synchronous FROM pragma_synchronous) AS TEXT)", "1")""",
        )
        start = (
            "    let container = block_on(Postgres::default().with_tag(\"17-alpine\").start()).unwrap();\n"
            "    let port = block_on(container.get_host_port_ipv4(5432)).unwrap();\n"
        )
        start_async = (
            "    let container = Postgres::default()\n"
            "        .with_tag(\"17-alpine\")\n"
            "        .start()\n"
            "        .await\n"
            "        .unwrap();\n"
            "    let port = container.get_host_port_ipv4(5432).await.unwrap();\n"
        )
        text = replace(text, start if start in text else start_async, "    let folder = Folder::new();\n")
        text = replace(
            text,
            """    // The shipped config file, read as `main` reads it, with the container's address in its
    // placeholders.
    let url = format!("postgres://127.0.0.1:{port}/postgres");
    let env = move |name: &str| match name {
        "DATABASE_URL" => Some(url.clone()),
        "DATABASE_USER" | "DATABASE_PASSWORD" => Some("postgres".to_owned()),
        _ => None,
    };""",
            """    // The shipped config file, read as `main` reads it, with a file in a temporary folder in its
    // placeholder.
    let url = format!("sqlite://{}", folder.0.join("wallet.db").display());
    let env = move |name: &str| match name {
        "DATABASE_URL" => Some(url.clone()),
        _ => None,
    };""",
        )
        text = text.replace(
            """    // The container removes itself on drop, which needs a runtime around it.
    let _inside = ekbatan::blocking::runtime().enter();
    drop(container);
""",
            "",
        )
        text = replace(
            text,
            """fn wallet(value: Value) -> WalletResponse {
    serde_json::from_value(value).unwrap()
}
""",
            """fn wallet(value: Value) -> WalletResponse {
    serde_json::from_value(value).unwrap()
}

/// A temporary folder for the database file, removed when the test ends.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Folder {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("wallet-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
""",
        )
    elif name == "README.md":
        text = replace(
            text,
            """It is the Rust counterpart of Java's
`spring-boot-wallet-rest-gradle-pg`: the same endpoints, the same domain, the same tables.""",
            """It has the same
endpoints, domain and tables as Java's `spring-boot-wallet-rest-gradle-pg` (Java's Ekbatan has no
SQLite).""",
        )
        text = replace(
            text,
            "| Local database | `compose.yaml` |",
            "| Local database | a file, `wallet.db`, made in the working directory on first start |",
        )
        text = replace(
            text,
            "| Generated schema | `build.rs` (needs Docker) |",
            "| Generated schema | `build.rs` (a throwaway SQLite file; no Docker) |",
        )
        text = replace(
            text,
            "| Migrations | `migrations/`, run by the app at startup |",
            "| Migrations | `migrations/`, run by the app at startup; `V0005__keyed_locks.sql` makes the "
            "table SQLite's keyed locks are rows of |",
        )
        text = replace(text, "`ekbatan.toml` (`application_name`)", "`ekbatan.toml` (`synchronous`)")
        text = replace(
            text,
            """You need Docker: the build generates the schema from a throwaway database, and `compose.yaml`
starts the database the app talks to.""",
            """No Docker: the build generates the schema from a throwaway SQLite file, and the app makes its
own, `wallet.db`, in the working directory.""",
        )
        text = replace(text, "docker compose up -d\n", "")
        text = replace(
            text,
            """database address comes from `ekbatan.toml`, where `DATABASE_URL`, `DATABASE_USER` and
`DATABASE_PASSWORD` override the defaults; `PORT` changes the port.""",
            """database file comes from `ekbatan.toml`, where `DATABASE_URL` overrides the default
(`sqlite://wallet.db`); `PORT` changes the port.""",
        )
        text = replace(
            text,
            """The test starts PostgreSQL in Docker, builds the app from the shipped `ekbatan.toml`, read as `main`
reads it (with the container's address in its placeholders), calls every endpoint, sends two""",
            """The test makes a SQLite file in a temporary folder, builds the app from the shipped `ekbatan.toml`,
read as `main` reads it (with that file in its placeholder), calls every endpoint, sends two""",
        )
        text = text.rstrip("\n") + """

On SQLite the three pools open the same file. SQLite lets one connection write at a time: a write
waits for the one before it (up to `busy_timeout`, 5 seconds unless set) instead of failing.
"""
    return text


def rewrite(text: str, source: str, db: str, path: Path) -> str:
    d = DATABASES[db]
    crate, target = f"{source}-pg", f"{source}-{db}"
    text = text.replace(crate, target).replace(crate.replace("-", "_"), target.replace("-", "_"))
    # The twin a README names is the other API's copy for the same database.
    twin = SOURCES[1 - SOURCES.index(source)]
    text = text.replace(f"twin of [`{twin}-pg`](../{twin}-pg)", f"twin of [`{twin}-{db}`](../{twin}-{db})")
    text = text.replace("ekbatan::Dialect::Postgres", f"ekbatan::Dialect::{d['dialect']}")
    text = text.replace("postgres://localhost:5432/wallet", d["url"])
    if db == "sqlite":
        return rewrite_sqlite(text, path).replace("PostgreSQL", d["name"])
    # The driver setting each database's twins in Java and Python set, read back by the test:
    # PostgreSQL's application name; on MySQL and MariaDB, a lock wait that gives up after ten
    # seconds (Java's `sessionVariables`, Python's `init_command`).
    text = text.replace(
        """# Extra driver settings, each name exactly as the driver spells it; handed to the driver beside
# the URL, never printed. PostgreSQL shows application_name in pg_stat_activity. Every session
# is in UTC without a setting: ekbatan's connections set it.
data_source_properties = { application_name = "wallet-service" }""",
        """# Extra driver settings, each name exactly as the driver spells it; handed to the driver beside
# the URL, never printed. init_command runs on each new connection: here a lock wait gives up
# after ten seconds. Every session is in UTC without a setting: ekbatan's connections set it.
data_source_properties = { init_command = "SET SESSION innodb_lock_wait_timeout = 10" }""",
    )
    text = text.replace(
        """("current_setting('application_name')", "wallet-service")""",
        """("CAST(@@session.innodb_lock_wait_timeout AS CHAR)", "10")""",
    )
    text = text.replace("`ekbatan.toml` (`application_name`)", "`ekbatan.toml` (`init_command`)")
    # The event tables' database. On MySQL and MariaDB a schema is a database of the server, so
    # the copy names it after the service, in ekbatan.toml as in its migrations (V0000, V0001).
    if path.name == "ekbatan.toml":
        text = replace(
            text,
            '[ekbatan]\nnamespace = "example.wallet"\n',
            '[ekbatan]\nnamespace = "example.wallet"\n\n'
            f"# The event tables' database. On {d['name']} a schema is a database of the server, shared by\n"
            "# every service on it, so the event tables get one named after this service:\n"
            "# migrations/V0000 creates it and V0001 puts the tables in it, under the same name.\n"
            "[ekbatan.sharding]\n"
            'eventlog_schema = "wallet_eventlog"\n',
        )
    elif path.name == "README.md":
        text = replace(
            text,
            "| Migrations | `migrations/`, run by the app at startup |\n",
            "| Migrations | `migrations/`, run by the app at startup |\n"
            "| The event tables' database | `wallet_eventlog`, named after the service in `ekbatan.toml` "
            f"(`eventlog_schema` under `[ekbatan.sharding]`) and in `migrations/V0000` and `V0001`: on {d['name']} a "
            "schema is a database of the server, shared by every service on it |\n",
        )
    # The test's container.
    module, image, tag, port = d["container"]
    text = text.replace("testcontainers_modules::postgres::Postgres", f"testcontainers_modules::{module}")
    text = text.replace("Postgres::default()", f"{image}::default()")
    user_var, password_var = d["env"]
    text = text.replace(
        '.with_tag("17-alpine")',
        f'.with_tag("{tag}")\n'
        f'        .with_env_var("{user_var}", "wallet")\n'
        f'        .with_env_var("{password_var}", "wallet")\n'
        '        .with_copy_to(\n'
        '            "/docker-entrypoint-initdb.d/init.sql",\n'
        '            include_bytes!("../init.sql").to_vec(),\n'
        '        )',
    )
    text = text.replace("get_host_port_ipv4(5432)", f"get_host_port_ipv4({port})")
    text = text.replace(
        'format!("postgres://127.0.0.1:{port}/postgres")',
        'format!("' + d["test_url"] + '")',
    )
    text = text.replace(
        '"DATABASE_USER" | "DATABASE_PASSWORD" => Some("postgres".to_owned()),',
        '"DATABASE_USER" | "DATABASE_PASSWORD" => Some("wallet".to_owned()),',
    )
    text = text.replace("PostgreSQL", d["name"])
    return text


INIT_SQL = """-- Runs as root when the container is first created, after the image has made the named user
-- (`wallet`) and given it its own database. The first migration creates the event tables' own
-- database, wallet_eventlog, and writes tables into it, so the user gets that database too, and
-- nothing more. Java's examples grant the same.
GRANT ALL PRIVILEGES ON wallet_eventlog.* TO 'wallet'@'%';
FLUSH PRIVILEGES;
"""


def rustfmt(text: str) -> str:
    """The copy formatted as `cargo fmt` formats the source (the rewrites change line lengths)."""
    return subprocess.run(
        ["rustfmt", "--edition", "2024", "--emit", "stdout"],
        input=text, capture_output=True, text=True, check=True, cwd=ROOT,
    ).stdout


def expected_files(source: str, db: str) -> dict[Path, str]:
    src_dir = ROOT / f"{source}-pg"
    files = {}
    for path in sorted(src_dir.rglob("*")):
        rel = path.relative_to(src_dir)
        if not path.is_file() or rel.parts[0] in ("migrations", "target"):
            continue
        if rel == Path("compose.yaml"):
            if "compose" in DATABASES[db]:
                files[rel] = DATABASES[db]["compose"]
        else:
            text = rewrite(path.read_text(), source, db, rel)
            files[rel] = rustfmt(text) if rel.suffix == ".rs" else text
    if "compose" in DATABASES[db]:
        files[Path("init.sql")] = INIT_SQL
    return files


def main() -> int:
    check = "--check" in sys.argv
    stale = []
    for source in SOURCES:
        for db in DATABASES:
            out_dir = ROOT / f"{source}-{db}"
            if not (out_dir / "migrations").is_dir():
                print(f"{out_dir.name}/migrations is missing: a copy's migrations are its own")
                return 1
            expected = expected_files(source, db)
            present = {
                p.relative_to(out_dir)
                for p in out_dir.rglob("*")
                if p.is_file() and p.relative_to(out_dir).parts[0] not in ("migrations", "target")
            }
            for rel, text in expected.items():
                target = out_dir / rel
                if not target.exists() or target.read_text() != text:
                    stale.append(f"{out_dir.name}/{rel}")
                    if not check:
                        target.parent.mkdir(parents=True, exist_ok=True)
                        target.write_text(text)
            for rel in present - set(expected):
                stale.append(f"{out_dir.name}/{rel} (not in the source)")
                if not check:
                    (out_dir / rel).unlink()
    if check and stale:
        print("Out of date; run python3 ekbatan-rs-examples/sync-examples.py:")
        for line in stale:
            print(f"  {line}")
        return 1
    if not check:
        print(f"wrote {len(stale)} file(s)" if stale else "already up to date")
    return 0


if __name__ == "__main__":
    sys.exit(main())
