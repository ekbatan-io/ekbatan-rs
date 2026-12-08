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
| LC9 | no Redis provider (Java and Python have one) | needs the `redis` crate | the user asked for it ("do the redis as well, it's important"): see "The Redis provider" below | done | R1-R12 |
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

## The Redis provider (asked 2026-12-08)

Java's is a Redisson `RLock` (`ekbatan-keyed-lock-redis`); Python writes Redisson's hash and
scripts byte for byte so Java and Python services share a lock. Sharing with Java is not a goal
here (no-cross-port-sharing), so the layout is chosen on its merits; the behaviour is Java's.

| ID | What | Java / Python | Rust | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| R1 | opt-in | a separate module / an optional extra | the `redis` cargo feature; `ekbatan::redis` re-exports the client crate (Java's `api` dependency on Redisson) | done | `cargo clippy -p ekbatan` with and without the feature; `cargo tree`: one rustls, `ring` only |
| R2 | building it | builder: `redissonClient`, `namespace` (blank refused) | `RedisKeyedLockProvider::new(client)`, `.namespace(ns)?`, `.connection_config(config)`; the app owns the `redis::Client` | done | unit test `blank_keys_zero_holds_and_blank_namespaces_are_refused_without_redis` |
| R3 | the data | Redisson's hash at `<namespace>:<key>`, TTL `max_hold` | Redisson's hash, the user's call ("sharing should be possible, so use the java python format"): one field `<provider id>:<n>` counting 1, `PEXPIRE` = `max_hold` in ms (at least 1; past Redis's range, capped). First built as a string with a token | done | `redis_locks`: the hash, its one owner counted once, its expiry; `my-app-locks:<key>`; unit test of the milliseconds; `Duration::MAX` held for good |
| R4 | waiting | Redisson subscribes to the key's channel and retries on each release or when the holder's TTL runs out | the same: try; subscribe; try again on each release message or at the holder's TTL, until `max_wait`. One connection per waiter while it waits (as Python) | done | `redis_locks`: handed over 1.5-2.3 ms after the release with a 30 s expiry; a 1 s wait ends at 1.006 s |
| R5 | release | owner-checked; "not held" at DEBUG; a failure at ERROR, the key stays until its TTL | the same, with Redisson's unlock script verbatim (its latch included), publishing `0` on `redisson_lock__channel:{<key>}` | done | `redis_locks`: the next holder's key survives a late release (DEBUG logged); a stopped server: ERROR logged; unit test: the unlock script's SHA-1 is Redisson 4.8.0's |
| R6 | `max_hold` | a local watchdog marks the lease not held and sends nothing; the TTL frees the key | the same | done | `redis_locks`: no script runs at `max_hold` (seen failing when the watchdog unlocked) |
| R7 | errors | Java lets Redisson's exceptions through; Python `LockAcquisitionError` | `Error::Lock { key, source }` with the Redis error; `source` widens to any error (Java's `Throwable` cause) | done | unit test `a_redis_out_of_reach_is_a_lock_error_naming_the_key`; `redis_locks`: a stopped server |
| R8 | given up part way | Python sends the release for the owner when cancelled mid-script | the same for a cancelled or failed acquire; a lease dropped anywhere releases, with no runtime on ekbatan's | done | `redis_locks`: an acquire cancelled, and one whose answers time out, while Redis is paused: each gives back the key Redis takes for it afterwards (each seen failing without it); a refused one gives nothing back (seen logging a WARN per call when it did); drops with no runtime (seen failing without it) |
| R9 | the connection | Redisson reconnects and retries (3 s timeout) | redis's `ConnectionManager` (reconnects); a script is retried once after a dropped connection or a timeout (safe: each is idempotent for its token); 3 s response timeout | done | `redis_locks`: a runtime that ended (seen failing without the retry); a stopped server fails calls in 1.2 s (9.5 s with redis's 6 attempts) |
| R10 | TLS | `rediss://` | `rediss://` on rustls, Mozilla's roots like ekbatan's database TLS | done | `redis_locks` `over_tls`: works with the CA given; Mozilla's roots refuse the self-made certificate |
| R11 | secrets | Python proves no password is printed | no password in Debug, logs or errors, proved with a real password | done | `redis_locks` `no_password_is_ever_printed`: every log field, `Debug`, the error and its causes, right and wrong password |
| R12 | tests | Java's integration cases; Python's on a real Redis | on Redis 8.12 and Valkey 9.2: Java's cases, Python's extras, cancellation, drops with and without a runtime, a runtime that ended, a stopped server, TLS (Valkey), the password | done | `redis_locks`: 6 tests on Redis 8.12 and Valkey 9.2 (TLS on Valkey), all passing |
| R13 | shared with Java and Python | one lock for both: Java's Redisson `RLock`, Python's copy of its layout | the same lock: Rust's leases and Java's or Python's exclude each other, and each side's release wakes the other's waiters. The lock script is Redisson's but for one branch (DECISIONS 1a) | done | `redis_locks` `shared_with_java_and_python`: Redisson 4.8.0's scripts run by hand, both ways, and a key with `{`; one real run on one Redis (2026-12-08) with Java's provider (Redisson 4.8.0) and Python's: Java to Rust, Rust to Java, Python to Rust, Rust to Python and Java to Python, each waiter handed the key 8-36 ms after the holder's release, after waiting over 5 s; the stored hash the same shape from all three |

Not done, as in Java: Redlock (multi-master). Not done, unlike Java: Redis Cluster and Sentinel
(Redisson supports them; Python, like this, takes one server's client).

## Log

- 2026-12-08: Java and Python mapped; probes P1-P9 run; re-checks above. The user asked for the
  decisions to be made here, not handed back.
- 2026-12-08: LC1-LC7 and LC10 done with tests; LC8 kept after its re-check; LC9 waits for the
  user. EKB-0074. Before the fix, the new test failed at its first new check on each server (the
  plain-thread drop on PostgreSQL and MariaDB, the 300 ms wait on MySQL, the timed-out wait on the
  German server). A test stops at its first failure, so the checks after those were seen failing
  only in the probes, not in the test itself.
- 2026-12-08: the user asked for Redis too. R1-R12 done with tests on Redis 8.12 and Valkey 9.2;
  six guards were each broken on purpose, one at a time, and each break was caught by a test.
  EKB-0076.
- 2026-12-08: the user asked for sharing ("sharing should be possible, so use the java python
  format"): Redisson's layout, its unlock script verbatim, its lock script but for one branch
  (found by the timeout test: a re-sent try counted its owner twice). R13 added and run for real
  against Java and Python; nine parts broken on purpose, each break caught by a test. EKB-0077.
