---
name: ekbatan-rs-maintainer
description: Maintain and evolve ekbatan-rs, the Rust port of the Ekbatan persistence and action framework. Use for implementing or reviewing changes to the ekbatan crate (models, repositories, actions, the event outbox and local event handler, sharding, keyed locks, distributed jobs, the Flyway-like migrator), the macros, schemagen, the db-scheduler port, docs that describe framework semantics, or release-facing behaviour.
---

# ekbatan-rs maintainer

Use this when modifying the framework itself, not an application that depends on it.

## First reads

- `AGENTS.md` - the layout, one line per module, and the durable rules.
- `docs/DECISIONS-TO-REVIEW.md` before "fixing" something that looks wrong: many differences from
  Java and Python are decided there, with the reason.
- The ledger of the area (`docs/*-LEDGER.md`): `FLYWAY-LEDGER.md` for the migrator,
  `SQLITE-LEDGER.md` for SQLite, `db-scheduler/docs/` for the scheduler. Each row says what is
  the same as the original and what differs by design.
- The page under `docs/` (and its website copy) when changing documented behaviour.
- `references/architecture-map.md` for a compact refresher.

## This is a port

`../ekbatan` (Java) is the reference and `../ekbatan-py` the other port. The three are expected to
run beside each other on the same kinds of tables and events, and to agree on what a user sees.
**Read the Java file whole before changing its Rust counterpart**, and Python's when Python
already met the problem: most of Rust's defects were found that way, and parity is proven only by
running the same scenario on both sides (the `scripts/*-twins/` checks).

**Never commit in the Java or Python repositories** from here. Write what is needed and say so.

## Rules

- A library, not an application. It installs no signal handler and starts no runtime of its
  own, but `ekbatan::blocking::runtime()`, which the blocking API runs on.
- Names follow Java: Java's type names verbatim, fields and methods in snake_case. Only what Rust
  forces differs (no inheritance, `Result` instead of exceptions).
- Domain objects stay immutable. A change returns a new value; the plan holds them, and the
  executor writes them after `perform()` returns. No nested actions, and no concurrent work
  inside `perform()`.
- Optimistic locking: every update carries the version it read.
- SQL is Diesel, typed against the generated `table!`s, on diesel-async connections. No ORM
  session or identity map. Repository code never names a database, except a statement that
  differs by database, matched in `with_connection`.
- Four databases, all proven: PostgreSQL, MySQL, MariaDB, SQLite. A change to the database layer
  is run on all four.
- Time: the persistence layer writes and reads the time it is given, never shifted. `Instant` is
  UTC; columns are zone-less `TIMESTAMP` / `DATETIME(6)`, never `TIMESTAMPTZ` or a bare
  `DATETIME`.
- Event JSON is Java's Jackson text, byte for byte (`ekbatan/tests/java_json.rs`), and every
  number stays exact (AGENTS.md).
- The migrator is Flyway 13.10.3 as a user sees it (`docs/FLYWAY-LEDGER.md`), except where a copy
  would be wrong for Rust; a change to it runs `scripts/flyway-twins/run.sh`.
- No hidden transactions: the framework never opens a transaction or savepoint the caller did not
  ask for.
- Never print secrets: no password in any `Debug`, log, error or result.
- One spelling per thing: no second way to write what one way already says.
- Durations in config are ISO-8601 (`PT30S`); a bare number is refused.

## Workflow

1. Map the change to its module (AGENTS.md's layout) before editing.
2. Read the nearby code and tests; prefer local patterns over new abstractions.
3. Write the test first and **watch it fail on the old code** for the right reason: restore the
   old file from git (`git show HEAD:path > path`), run, put the new one back. Several tests here
   passed against the bug before this was the habit.
4. Keep changes narrow.
5. Update `docs/` and `website/src/pages/` together when public semantics change: every docs page
   has a website twin that says the same (`python3 website/scripts/check-twins.py`).
6. Record a judgement call in `docs/DECISIONS-TO-REVIEW.md`, with the other way and why not.
7. Run the focused tests, then the checks in `ekbatan-rs-verification`.

## Commits

On `main`, one `EKB-XXXX` subject line in plain words, no body, numbered on from the last
commit. Push only when asked.
