# Keyed locks: as Java's and Python's where it matters (ledger)

Asked by the user on 2026-12-08 ("now the next thing i want you to do is the locking and lock
providers"), then: "do the sane decisions" yourself, and before fixing each item "check if your
assessment was right and the solution you had in mind is sane".

Java's and Python's behaviour was mapped from their code, specs and parity probes. Each Rust
finding below came from a run on PostgreSQL 17, MySQL 8.4 and MariaDB 11.8 (plus a PostgreSQL
started with German messages), not from reading.

## Changes

| ID | Finding (from a run) | Re-check before fixing | Fix | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| LC1 | a lease dropped on a thread with no runtime kept the lock (3 DBs): its connection went back to the pool still holding it | also a `release()` cancelled part way: the lock stayed held on PostgreSQL (not on MySQL). bb8 starts a replacement connection in the background when `minimum_idle` is set, which needs a runtime | a lock's connection goes back to the pool only after a clean unlock; dropped any other way it is closed (inside ekbatan's runtime when none is current), and the database frees the lock | done | `keyed_locks` "dropped on a thread with no runtime" and "release cancelled part way", 3 DBs (the first failed before on PostgreSQL and MariaDB) |
| LC2 | PostgreSQL with German messages: a timed-out wait came back as an error (`acquire` would fail after 5 s) | my first fix (a PL/pgSQL block with our own message) rested on a code comment saying Diesel hides the error code. Wrong: Diesel 2.4 gives `sqlstate()`, 55P03 on both servers (run) | check the code 55P03, as Java and Python do | done | `keyed_locks` `postgres_with_german_messages`: before, an error ("storniere Anfrage wegen Zeitüberschreitung einer Sperre"); after, `None`, and `acquire` waits through a timed-out round |
| LC3 | MySQL: a 300 ms try sent 295 statements (0.3 s rounds to 0, and Rust asked again until the time was up); also the last part of longer waits | Java sends the wait once, Python in up-front pieces: either way MySQL's rounding happens once | the round given all the time left ends the wait. MySQL then rounds as in Java and Python | done | `keyed_locks`: MySQL 300 ms gives up at once with under 10 statements (failed before: it waited 300 ms), 700 ms waits about a second |
| LC4 | `try_acquire(Duration::MAX)` panicked ("overflow when adding duration to instant") | tokio's own `timeout` treats an uncountable wait as no limit; Java throws; Python waits | a wait too long to count has no limit, like `acquire` | done | `keyed_locks` "Duration::MAX as the wait", 3 DBs |
| LC5 | a blank key and `max_hold = 0` were accepted (the zero hold gave a lease taken back at once) | Java and Python refuse both | `Error::Invalid`, before any connection is taken; the in-process provider too | done | unit test `blank_keys_and_zero_holds_are_refused_before_any_connection` (both providers, against a database nobody listens on) |
| LC6 | a failed release logged nothing (holder's session killed) | Java and Python log ERROR, and WARN when MySQL answers "not held" and when PostgreSQL's `lock_timeout` can't be set back | log those three, in Rust's wording | done | `keyed_locks` "holder's session killed": the release logs an ERROR, 3 DBs (nothing was logged before) |
| LC7 | lock failures were `Error::Unexpected(text)`: the cause was lost | Java has `LockAcquisitionException(key, cause)`, Python `LockAcquisitionError(key)`; Rust already has `Error::Migration { target, source }` | `Error::Lock { key, source }`; busy stays `Ok(None)` | done | unit test `a_database_out_of_reach_is_a_lock_error_naming_the_key` |
| LC8 | `InProcessKeyedLockProvider` has no use in the framework; Java and Python removed theirs | an app can't build its own `AsyncLease` (compile error E0624: `new` is private), so unlike Java and Python, Rust apps can't write a fake | **kept**: it is the database-free stand-in for tests. Its docs say so | kept | compile probe |
| LC9 | no Redis provider (Java and Python have one) | needs the `redis` crate | not built; ask first (DECISIONS item 9b.5) | not built | |
| LC10 | found while re-checking LC2: a timed-out round whose `SET lock_timeout = 0` failed returned its connection to the pool with the wait's `lock_timeout` still set | Java closes that connection | close it | done | no test: the reset can't be made to fail on a live connection |

## Kept (checked)

| ID | What stays | Evidence |
| --- | --- | --- |
| LK1 | key to number and MySQL name exactly as Java's: SHA-256's first 8 bytes | run: `""` and `"abc"` give Java's test values; the unit test `keys_hash_as_javas_lock_key_hash` now pins them |
| LK2 | one connection per held lock, from the provider's own pool; waiting for a pool connection doesn't count toward `max_wait` | same in all three |
| LK3 | waits in rounds of at most 5 s; `acquire` never sends an endless wait; waiters aren't served in order across rounds | same in all three |
| LK4 | not re-entrant (Java and Python are) | run: futures joined in one task share its id, so "same task" can't mean "same holder" |
| LK5 | `is_held()` reads the lease only; a killed session goes unnoticed until release (LC6 logs it then) | run; Java's spec rejects checking first |
| LK6 | `max_hold` releases with a WARN; a cancelled wait closes its connection | Python does the same |
| LK7 | MySQL and MariaDB lock names cover the server, PostgreSQL's one database | run; in the docs |
| LK8 | PostgreSQL's unlock answering "not held" closes the connection (Java and Python ignore it) | stricter, kept |
| LK9 | the blocking API panics with a message on a single-threaded runtime | same idea as Python's refusal |

## Log

- 2026-12-08: Java and Python mapped; probes P1-P9 run; re-checks above. The user asked for the
  decisions to be made here, not handed back.
- 2026-12-08: LC1-LC7 and LC10 done with tests; LC8 kept after its re-check; LC9 waits for the
  user. EKB-0074. Before the fix, the new test failed at its first new check on each server (the
  plain-thread drop on PostgreSQL and MariaDB, the 300 ms wait on MySQL, the timed-out wait on the
  German server). A test stops at its first failure, so the checks after those were seen failing
  only in the probes, not in the test itself.
