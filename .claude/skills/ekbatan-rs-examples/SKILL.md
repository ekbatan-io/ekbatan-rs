---
name: ekbatan-rs-examples
description: Maintain the ekbatan-rs example applications. Use when adding, updating, auditing or verifying anything under ekbatan-rs-examples/ - the REST services on PostgreSQL, MySQL, MariaDB and SQLite, the sharded, saga and job-worker examples, and the wallet-service story - in their blocking and async twins.
---

# ekbatan-rs examples

## First reads

- `ekbatan-rs-examples/README.md` - the sixteen examples, what each shows, and the five things
  that differ between databases.
- `references/example-matrix.md` - each example, its database, its mode and its container.
- The example's own `README.md`, `ekbatan.toml` and test before changing it.

## How the examples are built

- Each example is its own crate and a workspace member, but not a default member: `cargo test`
  at the root never builds one. Build, run or test one with `-p`.
- Each generates its `schema.rs` in `build.rs` from a throwaway database with its migrations
  applied, so **building one needs Docker** (SQLite's needs no Docker: its database is a file).
- Each reads its config file with `EkbatanConfig::load` (`ekbatan.toml`;
  `axum-wallet-rest-sharded-pg` uses `ekbatan.yaml`), and its test reads the same file, with the
  containers' addresses in its placeholders.
- **The `-pg` REST projects are the sources.** Change `axum-wallet-rest-pg` or
  `axum-wallet-rest-async-pg`, then run `python3 ekbatan-rs-examples/sync-examples.py` to write
  the MySQL, MariaDB and SQLite copies. Never edit a copy's `src/`, `Cargo.toml`, `build.rs`,
  `ekbatan.toml`, `README.md` or `tests/` by hand: the next sync overwrites it, and CI's
  `sync-examples.py --check` fails first. A copy's `migrations/` is its own.
- Every example comes twice, blocking (plain name) and async (`-async-`), with the same domain and
  the same test. A change to one goes into its twin, and its README's "Blocking or async" section
  stays true.

## Rules

- An example imports only `ekbatan` and what its `Cargo.toml` names; nothing imports it.
- Show the normal way a new user would write it: config file and code, no dependency injection,
  one database per page of explanation.
- Settings match the Java and Python twins' examples; the config file's comments say what each
  setting is for.
- A service example waits for SIGTERM or Ctrl-C, whichever comes first, then stops serving, stops
  the jobs and closes the pools, in that order.
- Time comes from the clock (`clock.instant()`), never the machine's local time.

## Verify

```bash
python3 ekbatan-rs-examples/sync-examples.py --check   # the copies are up to date
cargo test -p axum-wallet-rest-async-pg                # one example, against a real database
cargo run  -p wallet-service-pg                        # the story, on a throwaway PostgreSQL
```

Locally, run the example you changed, its twin, and one copy per database the change touches.
The whole matrix, one job per example, is CI's `examples` job.
