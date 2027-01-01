# Keyed locks

A lock named by a string, in-process, on the database or in Redis, and how a lease behaves. A keyed lock lets one caller at a time run the work you wrap in it, for a key you choose, such as one wallet. A second caller waits, then goes ahead.

Every write already has optimistic locking: each row carries a version, and when two callers
race, the loser's version check misses and it gets `Error::StaleRecord`. That is correct, but it
is correct by *failing*. A keyed lock is pessimistic: it makes the second caller *wait and then
succeed*, which is what anyone depositing into a busy wallet actually wants.

## Optimistic or pessimistic

| | |
| --- | --- |
| **optimistic** (the default, always on) | no lock, no waiting, no connection held. The loser fails and the action is retried. Right when conflicts are rare |
| **pessimistic** (a keyed lock) | the second caller waits and succeeds. Right when conflicts are expected and failing is the wrong answer |

The two work together. A keyed lock does not turn optimistic locking off: a write inside a lock
still checks its version. That catches a writer that did not take the lock.

## The contract

`locks` below is a lock provider: one value you build at startup and share.
[The providers](#the-providers) shows how.

```rust
use std::time::Duration;
use ekbatan::aio::AsyncKeyedLockProvider;

// waits as long as it takes
let lease = locks.acquire("wallet:42", Duration::from_secs(10)).await?;
// waits at most max_wait; None if the key stayed taken
let maybe = locks.try_acquire("wallet:42", Duration::from_millis(500), Duration::from_secs(10)).await?;
// ...
lease.release().await;
```

In blocking code, the same calls without `.await`, from `ekbatan::blocking::KeyedLockProvider`:

```rust
use ekbatan::blocking::KeyedLockProvider;

let lease = locks.acquire("wallet:42", Duration::from_secs(10))?;
// ...
lease.release();
```

Every provider serves both: `AsyncKeyedLockProvider` gives `AsyncLease`, `KeyedLockProvider`
gives `Lease`. If a module imports both traits, say which one you mean:
`AsyncKeyedLockProvider::acquire(&*locks, key, hold)`.

The rules that come with it:

- **A lease always ends.** The second argument, `max_hold`, is required. It is not a timeout on
  your code: nothing interrupts the work. It is the promise that the lock is let go of even if
  the holder hangs or forgets. When it passes, the lock is released and a warning is logged:
  `Lock 'wallet:42' force-released: held longer than its max hold`. Set it above the worst case
  for the work inside.
- **Busy is not broken.** `try_acquire` returns `Ok(None)` when the key stays taken for all of
  `max_wait`; a `max_wait` of zero is one try, and one too long to count (`Duration::MAX`) has no
  limit, like `acquire`, which keeps waiting. A broken backend, an unreachable database or Redis
  included, returns `Error::Lock { key, source }` (`lock 'wallet:42' could not be acquired: ...`),
  with the backend's own error as its source: an ekbatan `Error` from the SQL provider, a
  `redis::RedisError` from the Redis one (`source.downcast_ref::<...>()`). Busy means "come back
  shortly"; broken means a bug or an outage. Keeping them apart is what lets an HTTP handler answer
  "busy, retry" instead of a server error.
- **A blank key and a zero `max_hold` are refused** with `Error::Invalid`, before anything is
  asked of the database or Redis: the first is almost always a bug, the second a lease taken back
  the moment it is given.
- **The key is a string you choose**, and how much it covers is the whole design.
  `wallet:{id}` makes callers take turns on one wallet. `wallets` makes them take turns on every
  wallet, which is a different product.
- **Release it, or drop it.** `release()` lets go. A lease that is dropped without it - an early
  return, a `?`, a panic - is released too: an `AsyncLease` in the background, a blocking `Lease`
  before the drop returns (or in the background, when it is dropped on an async runtime's
  thread). An `AsyncLease` dropped on a thread with no runtime at all still frees its lock: the
  SQL provider's on PostgreSQL, MySQL and MariaDB by closing its connection, SQLite's and the
  Redis provider's by a release run on ekbatan's own runtime. `release()` takes the lease, so a
  lease can't be released twice.
- **`is_held()`** says whether the lease still holds the lock: false once `max_hold` has passed.

## Where to take the lock

### At the caller, around `execute` - the default

```
├─ acquire lock         ←─┐
├─ executor.execute()     │
│   ├─ perform()          │ lock held
│   │   ├─ read state     │
│   │   └─ plan.update    │
│   └─ commit             │
└─ release lock         ←─┘
```

From the example's deposit endpoint:

```rust
let lease = state
    .locks
    .acquire(&format!("wallet:{id}"), DEPOSIT_LOCK_MAX_HOLD)
    .await?;
let deposited = state
    .executor
    .execute::<WalletDepositMoneyAction>(Some(PRINCIPAL), params)
    .await;
lease.release().await;
Ok(Json(WalletResponse::from(&deposited?)))
```

The lease covers **both** `perform()` and the commit. The next caller cannot get in until the
previous commit is visible, so there is no race and no version conflict between the writes the
lock was meant to keep apart. **This is what most applications want.**

And from the job worker, blocking, with the lease held until the closure returns:

```rust
let deposited = self
    .locks
    .acquire(&format!("wallet:{}", id.uuid()), Duration::from_secs(10))
    .and_then(|_lease| {
        // the lease is released when this closure returns
        self.executor.execute::<WalletDepositMoneyAction>(Some("wallet-stipend-job"), params)
    });
```

Set `max_hold` to an honest upper bound on `perform()` plus the commit. When it runs out the lock
is released, even mid-commit, and the next caller gets the key while you are still writing.

### Inside `perform()` - only for side effects

`perform()` builds the plan; the executor opens the transaction after it returns, and commits it
before `execute` returns. So a lock taken and let go inside `perform()` is let go **before** the
commit. The next caller reads the old state, builds on a stale version, and its commit fails the
version check. No data is lost, but calls fail and retry where a lock at the caller would have
made them wait.

Lock inside `perform()` only to keep **side effects** apart - one outgoing call per resource at a
time, say - not the writes.

## Not re-entrant

**A task that takes a key it already holds waits for itself**, like any other caller, and with
`acquire` that is a wait that never ends. Async code has no thread to tell one holder from
another, and a task can't stand in for one: futures joined in one task (`join!`) run side by
side, so letting "the same task" back in would let two of them hold one key at once. Take each
key once, at the outermost point. (Ekbatan for Java and Python let the same thread, or the same
Python task, back in.)

## The providers

| provider | scope | how | notes |
| --- | --- | --- | --- |
| `InProcessKeyedLockProvider` | one process | a tokio mutex per key | for tests and single-process apps. Callers of one key are served in the order they came. Keys nobody holds or waits for are forgotten |
| `SqlKeyedLockProvider` on PostgreSQL | every process on the database | `pg_advisory_lock`, held by a session | one connection per lease |
| `SqlKeyedLockProvider` on MySQL or MariaDB | every process on the server | `GET_LOCK` | one connection per lease. Lock names are server-wide |
| `SqlKeyedLockProvider` on SQLite | every process using the file | a row of your `keyed_locks` table, with a time it runs out | one connection per lease. A holder that dies frees the key only when `max_hold` runs out. See [below](#the-sql-provider-on-sqlite) |
| `RedisKeyedLockProvider` (the `redis` feature) | every process on the Redis, Java's and Python's included | Redisson's lock: a hash with an expiry | no connection while held; one per waiter while it waits. A holder that dies frees the key only when `max_hold` runs out |

`PostgresKeyedLockProvider`, `MySqlKeyedLockProvider`, `MariaDbKeyedLockProvider` and
`SqliteKeyedLockProvider` are other names for `SqlKeyedLockProvider`; it picks its SQL from the
pool's dialect.

```rust
use ekbatan::keyed_lock::{InProcessKeyedLockProvider, SqlKeyedLockProvider};
use ekbatan::ConnectionProvider;

let in_process = InProcessKeyedLockProvider::new();
let locks = SqlKeyedLockProvider::new(ConnectionProvider::from_config(&lock_config)?);
```

**The in-process provider stops nothing outside its process.** Run two instances of a service and
callers from the other one walk straight in. Use it for a single process, or for tests; across
instances, use the SQL provider. In tests it is the stand-in for a database: an app can't build
an `AsyncLease` of its own, so it can't write a fake provider. (Ekbatan for Java and Python have
no in-process provider; their apps can.)

**Services that share a lock must share where it lives:** the SQL provider's in one database (on
MySQL and MariaDB, one server; on SQLite, one file), the Redis provider's in one Redis.

A provider is a plain value: build it, wrap it in an `Arc`, and hand it to whatever needs it.
Nothing finds it for you.

### The SQL provider holds a session

On PostgreSQL, MySQL and MariaDB, the lock exists because a connection is open and holds it.
So (for SQLite, see [below](#the-sql-provider-on-sqlite)):

- **A holder that dies frees the key.** When its process stops or its connection drops, the
  database ends the session and the lock with it. Nobody has to step in.
- **A holder whose session dies isn't told.** If only the connection goes (a network cut, a
  session killed on the server) while the holder carries on, other callers get the key at once,
  `is_held()` still says true (it reads the lease, not the database), and the release logs the
  loss. The version check on every write is what still protects the data then.
- **A connection goes back to the pool only after a clean unlock.** If the unlock fails, or the
  session was left in doubt, the connection is closed instead, so the database drops whatever it
  still holds, and the release logs it: an ERROR when the unlock fails (`Lock 'wallet:42' could
  not be released (...)`), a WARN when the database says the lock was no longer held.
- **Anything given up part way closes its connection.** An `acquire` or a `release()` whose
  future is dropped - a timeout around it, a request cancelled - and an `AsyncLease` dropped on a
  thread with no runtime close their connection rather than return it. The database might have
  granted the lock, or not yet let it go, and it must not stay behind on a pooled connection.
  Tested on the three databases (`wallet-example/tests/keyed_locks.rs`).

**What a held lock looks like on the server.** Each key is turned into a 64-bit number: the first
8 bytes of its SHA-256 (`lock_key_hash(key)`). On PostgreSQL that number is the advisory lock's
key. On MySQL and MariaDB the lock's name is that number in hex, with no prefix. That is what the
server shows for a held lock. On SQLite it is the row's `lock_key`. Ekbatan for Java turns keys
into the same numbers.

### The SQL provider on SQLite

SQLite has no lock that a connection holds, so the lock is a row of a `keyed_locks` table: the
key's number, its holder, and when it runs out (`max_hold` from when it was taken, in
milliseconds since 1970, UTC). Taking the lock inserts the row, or takes over one whose time has
run out; a release deletes it, if it is still the holder's. So:

- **A holder that dies frees the key only when `max_hold` runs out**, as a Redis lock does. Its
  row stays until then. Keep `max_hold` an honest upper bound for the work, not a generous one.
- **A held lock still keeps one connection**, as on the other databases, so size `lock_config`
  the same way.
- **A wait given up part way** (its future dropped while it was taking the row) deletes the row
  it may have taken, in the background. Tested (`wallet-example/tests/keyed_locks.rs`).
- **Waiters ask again** after a short pause, 5 ms at first, doubling up to 50 ms. So a waiter
  sees a release within about 50 ms, and waiters are not served in the order they came.
- **The table is yours to create**, in your migrations, from
  `ekbatan::keyed_lock::SQLITE_KEYED_LOCKS_TABLE`. Without it, taking a lock fails, and the error
  gives this `CREATE TABLE`:

```sql
CREATE TABLE keyed_locks (
    lock_key INTEGER NOT NULL PRIMARY KEY,
    owner INTEGER NOT NULL,
    locked_until INTEGER NOT NULL
);
```

### Give the locks a pool of their own

Each lease keeps a connection for as long as it is held. On the request pool, a lease taken
during a request ties up one more request connection for that long. So build the provider on a
pool of its own - the `lock_config` in the examples' `ekbatan.toml`:

```rust
let member = sharding.member(sharding.default_shard).expect("configured");
let lock_pool = ConnectionProvider::from_config(
    member.config_for("lock_config").unwrap_or(member.primary_config()),
)?;
let locks = Arc::new(SqlKeyedLockProvider::new(lock_pool));
```

Size that pool by **how many leases are held at the same moment**, not by request rate. A
hundred requests a second, each holding a lease for 20 ms, need two or three connections. Ten
long imports, each holding one for a minute, need ten. When the pool is used up, the next caller
waits for a connection, up to the pool's `pool_timeout`, before it even starts waiting for the key.

### How the SQL provider waits

It waits in **5-second segments**, not in one endless call, and asks again after each:

- **PostgreSQL:** a bounded wait sets `lock_timeout` for the call and runs `pg_advisory_lock`;
  a zero wait is one `pg_try_advisory_lock`. A wait that runs out is told apart by PostgreSQL's
  error code (55P03), not its message, so it works whatever language the server answers in
  (tested on a server answering in German).
- **MySQL and MariaDB:** `GET_LOCK(name, seconds)`, with the wait given in seconds.
- **SQLite:** an `INSERT` that takes the row when it is free or its time has run out, tried again
  after a short pause until the segment ends (above).

Within a segment the waiter is queued inside the database (not on SQLite), so it gets the lock
the moment the holder lets go. Each new segment joins at the back, so a long waiter can lose its
place to a newer one. The connection also sends traffic every five seconds, so network gear does
not close a long wait as idle.

**On MySQL, give `max_wait` in whole seconds.** `GET_LOCK` takes its wait in seconds, and MySQL
rounds a fraction to the nearest whole second, a half up: a 300 ms wait gives up at once, a 500 or
700 ms one after a second, a 1500 ms one after two, as in Ekbatan for Java. The wait is sent as
given, not the little less that is left once a connection is in hand, and the last segment's wait
is sent once, so MySQL's rounding happens once. MariaDB keeps the fraction.

### The Redis provider

Ekbatan for Java has it in `ekbatan-keyed-lock-redis`. Here it is behind the `redis` feature:

```toml
ekbatan = { path = "../ekbatan", features = ["redis"] }
```

```rust
use std::sync::Arc;
use ekbatan::keyed_lock::RedisKeyedLockProvider;

let client = ekbatan::redis::Client::open("redis://redis.internal:6379/")?;
let locks = Arc::new(RedisKeyedLockProvider::new(client).namespace("my-app-locks")?);
```

`ekbatan::redis` is the `redis` crate, so the client is built with the version the provider runs
on. `namespace` is optional; a blank one is refused.

What it keeps in Redis, and what follows from it:

- **Shared with Java and Python.** The lock is Redisson's, as Ekbatan for Java (a Redisson
  `RLock`) and Ekbatan for Python keep it, so services of the three ports share one lock when they
  use the same namespace and key. While one holds it, the others wait, and a release on any side
  wakes a waiter on another. Tested against Redisson's own scripts.
- **A held lock is a hash with an expiry.** `ekbatan-lock:wallet:42` (`namespace` changes the
  first part) holds one field, the lease's owner (`<provider id>:<n>`), counting 1, and expires
  after `max_hold`. Nothing stays open on the client while it is held.
- **A holder that dies frees the key only when `max_hold` runs out.** Unlike the SQL provider's,
  the lock isn't tied to a connection, so nobody else gets the key until its expiry. Keep
  `max_hold` an honest upper bound for the work, not a generous one.
- **A release deletes only its own owner's lock**, with Redisson's unlock script, and publishes
  Redisson's unlock message (`0`) on `redisson_lock__channel:{ekbatan-lock:wallet:42}`. A lease
  whose time ran out never deletes the next holder's key. A release that finds its owner gone
  logs at DEBUG (its time had just run out); one that can't reach Redis logs an ERROR
  (`Lock 'wallet:42' could not be released (...)`), and the key stays until its expiry.
- **At `max_hold`, nothing is sent.** The lease stops saying `is_held()`, and the key's expiry,
  which is `max_hold`, has freed it already. A `release()` after that is harmless.
- **A waiter listens for the release.** After a first try it subscribes to that channel and
  tries again on each release, or when the holder's expiry comes, until `max_wait`. It gets the
  key a few milliseconds after the holder lets go. Each waiter keeps a connection of its own to
  Redis while it waits.
- **Anything given up part way gives the key back.** An `acquire` cancelled while its command is
  on the way, or failing because the answer was lost (a timeout, a dropped connection), may have
  taken the key, so a release for its owner is sent in the background. One refused outright
  (Redis down, a wrong password) sent nothing, and gives nothing back. A lease dropped where no
  runtime runs is released on ekbatan's own runtime. Tested on Redis 8.12 and Valkey 9.2
  (`wallet-example/tests/redis_locks.rs`).

**The connection.** Commands share one connection, redis's `ConnectionManager`, which reconnects on
its own: 3 attempts, and 3 seconds for an answer (Redisson, Java's client, also waits 3 seconds,
but makes 4 attempts; `connection_config` sets your own). A command that meets a dropped connection
or a timeout is sent once more. Both scripts are safe to send twice: the unlock thanks to
Redisson's latch, the lock because it is Redisson's but for one branch - a try that finds its own
owner already there counts as taken, where Redisson would count the owner up again (Rust's leases
never re-enter). While Redis is down, a lock call fails with `Error::Lock` after about a second.

**TLS** is a `rediss://` URL. The trusted certificate authorities are Mozilla's list, as for the
database connections. To trust your own CA, build the client with
`ekbatan::redis::Client::build_with_tls(url, TlsCertificates { root_cert: Some(pem), client_tls:
None })`; it then trusts only that CA.

**A password in the URL is never printed**: not by the provider's `Debug`, its logs, or its
errors.

**With Redis ACLs**, the user needs Redisson's names under the namespace, and the commands the
provider and its scripts send:

```
ACL SETUSER locks on >password
  ~ekbatan-lock:*
  ~redisson_unlock_latch:{ekbatan-lock:* ~redisson_unlock_latch:ekbatan-lock:*
  ~redisson_lock__channel:{ekbatan-lock:* ~redisson_lock__channel:ekbatan-lock:*
  &redisson_lock__channel:{ekbatan-lock:* &redisson_lock__channel:ekbatan-lock:*
  +evalsha +script|load +subscribe
  +exists +hexists +hincrby +pexpire +pttl +get +set +del +publish
```

(all on one line; and `+select` for a database other than 0 in the URL). The latch is a short-lived
key each release writes; the channel is also passed to the unlock script as a key, so it needs a
key pattern too. Each name comes in two shapes, as Redisson writes it: the stored key in `{}`, or
bare when the key has a `{` of its own. Tested with exactly that user. Java's and Python's
providers need the same.

**One Redis server, or a primary with replicas.** It is not Redlock (several primaries), and it
doesn't take Redis Cluster or Sentinel, which Java's Redisson does. A failover that loses the key
loses the lock, as with Java's.

## Not the right tool at very high concurrency

A keyed lock makes everyone who wants one key take turns, and the SQL one costs a connection per
lease while it does (the Redis one costs none while held, but one per waiter). Both are fine for a busy wallet, a tenant-wide import, or a job that must not
overlap itself. Neither scales to thousands of callers wanting the same key at once.

Two signs tell you that you are past it: `try_acquire` returns `None` under normal traffic, not
just during incidents; or the lock pool runs out. Then the answer is not a bigger pool. Split the
key so callers spread out, batch the work so one holder does what many were queueing for, or go
back to optimistic locking and let the version check turn the losers away.

## See also

- [Model](/reference/model/) - optimistic locking, which is always on
- [Connecting](/reference/connecting/) - the lock pool's settings
- [Distributed jobs](/reference/jobs/distributed-jobs/) - the job worker example takes a lock per
  wallet
