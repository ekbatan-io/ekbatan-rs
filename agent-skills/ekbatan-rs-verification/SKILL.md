---
name: ekbatan-rs-verification
description: Choose and run ekbatan-rs verification. Use when asked to test, validate, run CI-equivalent checks, run the examples, run the twin checks against Java, Python or Flyway, inspect the GitHub Actions workflows, or decide which commands prove a change.
---

# ekbatan-rs verification

Test planning and running in this repository.

## First reads

- `references/test-matrix.md` - which tests and twin checks cover what.
- `.github/workflows/ci.yml` - what CI runs on every push; `flyway-twins.yml` when the migrator
  changes; `deploy-website.yml` for the website; `dependency-check.yml` on Mondays.

## Default strategy

1. **Focused tests first**, the file the change touches:

   ```bash
   cargo test -p wallet-example --test shard_reads        # one test file, all four databases
   cargo test -p wallet-example --test shard_reads on_mysql
   cargo test -p ekbatan --lib migration::tests           # unit tests of one module
   ```

   For a small change, that and the lint below are enough.
2. **Lint and format**, every time:

   ```bash
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo clippy -p ekbatan --all-targets -- -D warnings   # the redis feature off
   ```

3. **The whole suite** when shared code changed. It runs every database test on PostgreSQL,
   MySQL and MariaDB (Docker) and SQLite (files):

   ```bash
   cargo test --no-fail-fast
   ```

4. **The examples** when they changed, or the API they use:

   ```bash
   python3 ekbatan-rs-examples/sync-examples.py --check
   cargo test -p axum-wallet-rest-async-pg
   ```

5. **The docs and website** when a page changed:

   ```bash
   python3 website/scripts/check-twins.py       # every docs page has its website twin, saying the same
   python3 website/scripts/check-docs-links.py  # every link in docs/ leads somewhere
   cargo test -p docs-check                     # the docs' Rust code parses and names what exists
   (cd website && npm run check && npm run build)
   ```

6. **A twin check** when the change touches what it compares (`references/test-matrix.md`):
   `scripts/flyway-twins/run.sh` for the migrator, `scripts/events-twins/run.sh` for events, and
   so on. Each prints its differences; one outside its allowed list fails the run.

## Reporting

Say exactly what ran and what did not: which test files, on which databases, which twin checks,
and whether the examples and the website were built. A test that was never seen failing on the
old code proves less than it looks: say whether it was.

If Docker, the disk or the network stopped a run, say so; never report it as a pass.

## Traps this repository has fallen into

- **`cargo test` at the root builds no example**: the examples are not default members. Test
  them with `-p`.
- **The disk.** `target/` grows past 70 GB. Check free space before a long run; deleting
  `target/debug/incremental` is safe (the next build is slower).
- **SQLite never blocks a reader** (WAL): a test that proves two reads overlap by holding a lock
  can only run on the three servers.
- **MySQL has no `CAST(... AS BIGINT)`** (it is `SIGNED`), and PostgreSQL's `SELECT 1` is a
  32-bit integer: a probe query read on all four databases is simplest as text.
- **zsh does not split `$list`** in `for x in $list`: use an array or `${=list}`.
- **The captured log is one per test binary** (`common::capture_logs()`, `logged()`): the
  tests of one file run at once and write to it together, so look for a line only your test
  can write.

## CI

Four jobs on every push: format, clippy and the examples' copies; the whole suite on the four
databases; the scheduler and jobs tests again with `TZ=America/New_York`; and each of the
sixteen examples on its own runner. The Flyway twin check runs when the migrator changes.
