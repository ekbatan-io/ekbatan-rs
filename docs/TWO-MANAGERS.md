# A blocking and an async transaction manager (ledger)

The user, 2026-12-06: avoid mistakes like calling the blocking `in_transaction` from async code. Agreed design
(Python's names, the async side first-class, one set of pools):

- `TransactionManager` (blocking) and `AsyncTransactionManager` (async): two owned types over the same shard
  pools, each with only its own mode's `begin` / `in_transaction`. `as_async()` / `blocking()` switch.
- `DatabaseRegistry` (blocking) and `AsyncDatabaseRegistry` (async): the same, each buildable on its own
  (`new`, `builder`, `from_sharding_config`). Cheap to clone (the pools are shared), so no `Arc` around them.
- An async app builds and holds the async ones and never sees a blocking method; a blocking app holds the
  blocking ones, as before; an app mixing both asks for the other side explicitly.
- Repositories (`#[repository]`), executors and the event handler's jobs take either registry and keep the async
  one: in blocking code its methods can't be called without `.await`, so no mistake compiles.

## Steps

1. [x] Ledger (this file); DECISIONS "Two transaction managers" (7 items).
2. [x] Library: the four types (over `ShardPools` / `Shards`), the async builder, `RepositoryDatabases`,
   `#[repository]`, executors, event-handler jobs.
3. [x] wallet-example's tests (`cluster.registry()` is async; `blocking.rs` builds the blocking one), the 14
   examples (async ones hold `AsyncDatabaseRegistry`, blocking ones `DatabaseRegistry`, no `Arc`). Nothing to
   change in ekbatan-test-support or wallet-example's src.
4. [x] Docs and website: transaction-manager (new "Two managers" section), sharding (new "Blocking or async
   registry"), both blocking-or-async pages, wiring-a-service, your-first-action, learn/sharding, repository,
   action-executor, migrations, config-files; AGENTS.md.
5. [x] Doc tests on `AsyncTransactionManager` (the async form compiles, the blocking form is `compile_fail`);
   unit test: the conversions share one `Arc`; `repository_macro.rs`: closed through the blocking registry,
   the pools are closed for repositories made from either.
6. [x] Verification: the whole workspace on the three databases, clippy, fmt, site checks; commit (EKB-0052).

## Log

- Library, tests and examples compile with no warning; clippy clean; `sync-examples.py --check` passes; unit
  tests 34/34, doc tests pass (`compile_fail` included).
- Site: twins 39/39, build, classes and links checks pass; the new `#blocking-or-async-registry` anchor exists.
- Found while here: DECISIONS' Diesel item 11 (the pool check) had been filed under "Examples by setup";
  moved under "Diesel".
- Full run, `cargo test --workspace --no-fail-fast` (PostgreSQL, MySQL, MariaDB; all 14 examples): 109 test
  binaries, 188 passed, 0 failed, 2 ignored (the two doc examples marked `ignore`, as before).
- After it, one cleanup: the registries' `Debug` takes the manager's name as an argument instead of comparing
  the registry's name. Re-run: unit tests 34/34, doc tests, `repository_macro.rs`, clippy.
