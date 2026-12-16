//! The warnings a pool logs, on each database:
//! - with no username, that the driver will log in as the operating-system user (Java's
//!   `DataSources` warns too), from the app's pool and from the migrator; SQLite has no login, so
//!   nothing to warn about;
//! - `leak_detection_threshold`, as Hikari's but below Hikari's 2-second floor: a connection held
//!   past it is reported with where it was taken, and an INFO line when it comes back; one given
//!   back in time never is.
//!
//! One test in this binary: it installs the process's log subscriber.

mod common;

use std::io::Write;
use std::sync::Mutex;
use std::time::Duration;

use common::{GLOBAL, start};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};

static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Capture;

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What was logged since the last call.
fn logged() -> String {
    String::from_utf8(std::mem::take(&mut *LOG.lock().unwrap())).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_username_and_a_connection_held_too_long_are_reported() {
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(|| Capture)
            .with_ansi(false)
            .finish(),
    )
    .unwrap();
    for dialect in [
        Dialect::Postgres,
        Dialect::MySql,
        Dialect::MariaDb,
        Dialect::Sqlite,
    ] {
        let cluster = start(dialect).await;
        logged();

        // No username: one WARN from the app's pool and one from the migrator, as each starts.
        let nobody = DataSourceConfig {
            username: None,
            ..cluster.config(GLOBAL)
        };
        ConnectionProvider::from_config(&nobody)
            .unwrap()
            .close()
            .await;
        let _ = Migrator::migrate(&nobody, [cluster.migrations()]).await;
        let warned = logged();
        let expected = match dialect {
            Dialect::Postgres => {
                "No username is configured: the driver logs in as PGUSER, or as the \
                 operating-system user"
            }
            Dialect::MySql | Dialect::MariaDb => {
                "No username is configured: the driver logs in as the operating-system user"
            }
            Dialect::Sqlite => "No username is configured",
        };
        if dialect == Dialect::Sqlite {
            assert!(!warned.contains(expected), "{warned}");
        } else {
            assert_eq!(warned.matches(expected).count(), 2, "{warned}");
            assert!(warned.contains(" WARN "), "{warned}");
        }

        let config = DataSourceConfig {
            leak_detection_threshold: Some(Duration::from_millis(500)),
            ..cluster.config(GLOBAL)
        };
        let provider = ConnectionProvider::from_config(&config).unwrap();
        provider
            .db()
            .execute(diesel::sql_query("SELECT 1"))
            .await
            .unwrap();
        logged();

        // Held for 1.2 seconds: reported once, with where it was taken; then given back.
        let held = provider.acquire().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let report = logged();
        assert_eq!(
            report
                .matches("Connection leak detection triggered")
                .count(),
            1,
            "{report}"
        );
        assert!(report.contains(" WARN "), "{report}");
        assert!(
            report.contains("a_missing_username_and_a_connection_held_too_long_are_reported"),
            "the backtrace doesn't show where: {report}"
        );
        drop(held);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let back = logged();
        assert!(
            back.contains(" INFO ") && back.contains("(unleaked)"),
            "{back}"
        );

        // Given back within the threshold, twice: never reported.
        for _ in 0..2 {
            let quick = provider.acquire().await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(quick);
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let quiet = logged();
        assert!(!quiet.contains("leak"), "{quiet}");
        provider.close().await;
        println!(
            "[{dialect:?}] no username: {}; a connection held 1.2s past a 0.5s threshold: one WARN \
             with where it was taken, an INFO when given back; two held 0.1s: nothing",
            if dialect == Dialect::Sqlite {
                "no WARN (no login)"
            } else {
                "a WARN from the pool and from the migrator"
            }
        );
    }
}
