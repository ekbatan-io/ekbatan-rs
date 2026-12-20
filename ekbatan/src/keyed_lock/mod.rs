//! Keyed locks: Java's `io.ekbatan.core.concurrent`. Mutual exclusion on a text key: different
//! keys are independent, the same key serializes. Derive keys per type (`"wallet:" + id`).
//!
//! - `PostgresKeyedLockProvider`: `pg_advisory_lock`, across instances.
//! - `MySqlKeyedLockProvider` / `MariaDbKeyedLockProvider`: `GET_LOCK`, across instances.
//! - `SqliteKeyedLockProvider`: a row of the `keyed_locks` table, with a time it runs out, across
//!   the processes using the file (the table is the app's: [`SQLITE_KEYED_LOCKS_TABLE`]).
//! - `RedisKeyedLockProvider` (the `redis` feature): a key with an expiry in Redis, across
//!   instances.
//! - `InProcessKeyedLockProvider`: within one process, the stand-in for tests (an app can't
//!   build an `AsyncLease` of its own to fake one).
//!
//! Every lease has a `max_hold`: when it passes, the lock is released even if the holder never
//! released it - a safety net against a holder that hangs or forgets. A blank key or a zero
//! `max_hold` is refused (`Error::Invalid`), and a failing backend is `Error::Lock`; a key that
//! stays taken is not an error.
//!
//! Differences from Java: **not re-entrant** - Java's leases are re-entrant per thread, and an
//! async task has no thread of its own (futures joined in one task share it); acquiring a key the
//! same task already holds waits for it like any other caller. And a SQL lock's connection goes
//! back to the pool only after a clean unlock: an acquire or release cancelled part way, or a
//! lease dropped where no runtime can run its release, closes it, so a pooled connection never
//! holds a lock.
//!
//! A lock is taken through a provider in its blocking kind (`blocking::KeyedLockProvider`,
//! `blocking::Lease`) or its async kind (`aio::AsyncKeyedLockProvider`, `aio::AsyncLease`); the
//! providers serve both.

pub(crate) mod aio;
pub(crate) mod blocking;
mod in_process;
#[cfg(feature = "redis")]
mod redis;
mod sql;

use sha2::{Digest, Sha256};

use crate::Error;

pub use in_process::InProcessKeyedLockProvider;
#[cfg(feature = "redis")]
pub use redis::RedisKeyedLockProvider;
pub use sql::{
    MariaDbKeyedLockProvider, MySqlKeyedLockProvider, PostgresKeyedLockProvider,
    SQLITE_KEYED_LOCKS_TABLE, SqlKeyedLockProvider, SqliteKeyedLockProvider,
};

/// Java's `LockKeyHash`: the first 8 bytes of the key's SHA-256, as a signed 64-bit number.
pub fn lock_key_hash(key: &str) -> i64 {
    let digest = Sha256::digest(key.as_bytes());
    i64::from_be_bytes(digest[..8].try_into().expect("8 bytes"))
}

/// MySQL's lock name: Java's hex of the hash (lock names are limited to 64 characters).
pub(crate) fn mysql_name(hashed: i64) -> String {
    format!("{:x}", hashed as u64)
}

/// What every provider refuses, as Java's and Python's do: a blank key, and a `max_hold` of
/// zero (a lease that would be taken back as soon as it was given).
pub(crate) fn check_arguments(key: &str, max_hold: std::time::Duration) -> Result<(), Error> {
    if key.trim().is_empty() {
        return Err(Error::Invalid("a lock key can't be blank".to_owned()));
    }
    if max_hold.is_zero() {
        return Err(Error::Invalid(
            "a lock's max_hold must be more than zero".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{InProcessKeyedLockProvider, SqlKeyedLockProvider, lock_key_hash, mysql_name};
    use crate::aio::AsyncKeyedLockProvider;
    use crate::{ConnectionProvider, DataSourceConfig, Dialect, Error};
    use std::time::Duration;

    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn keys_hash_as_javas_lock_key_hash() {
        // The values of Java's LockKeyHashTest.
        assert_eq!(lock_key_hash("") as u64, 0xe3b0c44298fc1c14);
        assert_eq!(lock_key_hash("abc") as u64, 0xba7816bf8f01cfea);
        assert_eq!(mysql_name(lock_key_hash("abc")), "ba7816bf8f01cfea");
        assert_eq!(mysql_name(-1), "ffffffffffffffff");
        // The names Java's lock probe saw held (pg_locks, performance_schema.metadata_locks);
        // `lock_twins` checks them on the databases.
        assert_eq!(lock_key_hash("wallet:abc"), -9133792321015084474);
        assert_eq!(mysql_name(lock_key_hash("wallet:abc")), "813e4046e5b48a46");
        assert_eq!(lock_key_hash("caf\u{e9}:1"), 8236439431089013590);
        assert_eq!(mysql_name(lock_key_hash("caf\u{e9}:1")), "724db6062814c356");
    }

    /// A pool for a database nobody listens on: anything that reached for a connection fails
    /// with a pool error.
    fn nowhere() -> SqlKeyedLockProvider {
        let mut config = DataSourceConfig::new(Dialect::Postgres, "postgres://127.0.0.1:1/none", 1);
        config.pool_timeout = Some(Duration::from_secs(2));
        SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap())
    }

    #[tokio::test]
    async fn blank_keys_and_zero_holds_are_refused_before_any_connection() {
        let sql = nowhere();
        let local = InProcessKeyedLockProvider::new();
        let providers: [&dyn AsyncKeyedLockProvider; 2] = [&sql, &local];
        for locks in providers {
            for (key, hold) in [("", LONG), (" \t", LONG), ("wallet:1", Duration::ZERO)] {
                let acquired = locks.acquire(key, hold).await;
                assert!(
                    matches!(acquired, Err(Error::Invalid(_))),
                    "{key:?} {hold:?}"
                );
                let tried = locks.try_acquire(key, Duration::ZERO, hold).await;
                assert!(matches!(tried, Err(Error::Invalid(_))), "{key:?} {hold:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_database_out_of_reach_is_a_lock_error_naming_the_key() {
        match nowhere()
            .try_acquire("wallet:1", Duration::ZERO, LONG)
            .await
        {
            Err(Error::Lock { key, source }) => {
                assert_eq!(key, "wallet:1");
                assert!(
                    matches!(source.downcast_ref::<Error>(), Some(Error::Pool(_))),
                    "{source:?}"
                );
            }
            other => panic!("{:?}", other.map(|lease| lease.is_some())),
        }
    }

    #[tokio::test]
    async fn in_process_locks_serialize_one_key_and_free_on_max_hold() {
        let locks = InProcessKeyedLockProvider::new();
        let held = locks.acquire("a", Duration::from_secs(60)).await.unwrap();
        assert!(
            locks
                .try_acquire("a", Duration::ZERO, Duration::from_secs(1))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            locks
                .try_acquire("b", Duration::ZERO, Duration::from_secs(1))
                .await
                .unwrap()
                .is_some()
        );
        held.release().await;
        let short = locks.acquire("a", Duration::from_millis(50)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!short.is_held().await);
        assert!(
            locks
                .try_acquire("a", Duration::ZERO, Duration::from_secs(1))
                .await
                .unwrap()
                .is_some()
        );
    }

    #[cfg(feature = "redis")]
    mod on_redis {
        use super::LONG;
        use crate::Error;
        use crate::aio::AsyncKeyedLockProvider;
        use crate::keyed_lock::RedisKeyedLockProvider;
        use crate::keyed_lock::redis::{LOCK_SCRIPT, UNLOCK_SCRIPT, hold_millis};
        use std::time::Duration;

        /// The unlock script is Redisson's, character for character: the one Java's provider
        /// sends (Redisson 4.8.0's `RedissonLock`) and Python copies; the hash is of that source.
        /// The lock script is Redisson's but for one branch, so its hash differs.
        #[test]
        fn the_unlock_script_is_redissons_to_the_character() {
            assert_eq!(
                UNLOCK_SCRIPT.get_hash(),
                "6866459238a13a701d42f4971f12d9f3a50e2442"
            );
            assert_ne!(
                LOCK_SCRIPT.get_hash(),
                "149c5a8bf18676fd99e9e6e24923bd64d9b62f94"
            );
        }

        /// A provider for a Redis nobody listens on, giving up on it at once.
        fn nowhere() -> RedisKeyedLockProvider {
            let client = redis::Client::open("redis://127.0.0.1:1/").unwrap();
            RedisKeyedLockProvider::new(client).connection_config(
                redis::aio::ConnectionManagerConfig::new().set_number_of_retries(0),
            )
        }

        #[test]
        fn max_hold_becomes_whole_milliseconds_never_zero_never_past_redis_clock() {
            // Java's RedisKeyedLockProviderLeaseTest.
            assert_eq!(hold_millis(Duration::from_micros(1)), 1);
            assert_eq!(hold_millis(Duration::from_micros(999)), 1);
            assert_eq!(hold_millis(Duration::from_millis(250)), 250);
            let century = Duration::from_secs(100 * 365 * 24 * 3600);
            assert_eq!(hold_millis(century), 3_153_600_000_000);
            assert_eq!(hold_millis(Duration::MAX), i64::MAX as u64 / 2);
        }

        #[tokio::test]
        async fn blank_keys_zero_holds_and_blank_namespaces_are_refused_without_redis() {
            let locks = nowhere();
            for (key, hold) in [("", LONG), (" \t", LONG), ("wallet:1", Duration::ZERO)] {
                let acquired = locks.acquire(key, hold).await;
                assert!(
                    matches!(acquired, Err(Error::Invalid(_))),
                    "{key:?} {hold:?}"
                );
                let tried = locks.try_acquire(key, Duration::ZERO, hold).await;
                assert!(matches!(tried, Err(Error::Invalid(_))), "{key:?} {hold:?}");
            }
            for blank in ["", "  "] {
                assert!(matches!(nowhere().namespace(blank), Err(Error::Invalid(_))));
            }
            let named = nowhere().namespace("my-app-locks").unwrap();
            assert_eq!(
                format!("{named:?}"),
                "RedisKeyedLockProvider { namespace: \"my-app-locks\", .. }"
            );
        }

        #[tokio::test]
        async fn a_redis_out_of_reach_is_a_lock_error_naming_the_key() {
            match nowhere()
                .try_acquire("wallet:1", Duration::ZERO, LONG)
                .await
            {
                Err(Error::Lock { key, source }) => {
                    assert_eq!(key, "wallet:1");
                    let cause = source.downcast_ref::<redis::RedisError>();
                    assert!(
                        cause.is_some_and(|e| e.is_connection_refusal()),
                        "{source:?}"
                    );
                }
                other => panic!("{:?}", other.map(|lease| lease.is_some())),
            }
        }
    }
}
