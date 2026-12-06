//! The name a scheduler writes into the rows it picks: Java's `SchedulerName`.

use std::fmt;
use std::time::Instant;

/// The name a scheduler writes into each row it picks (the `picked_by` column), so a picked
/// row says which scheduler holds it. The builder's default is [`Hostname`].
pub trait SchedulerName: Send + Sync {
    fn name(&self) -> &str;
}

/// A name given in code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fixed {
    name: String,
}

impl Fixed {
    pub fn new(name: impl Into<String>) -> Self {
        Fixed { name: name.into() }
    }
}

impl SchedulerName for Fixed {
    fn name(&self) -> &str {
        &self.name
    }
}

/// The machine's hostname, read once when made. If it cannot be read the name is
/// `failed.hostname.lookup`, as in Java.
#[derive(Clone, PartialEq, Eq)]
pub struct Hostname {
    cached_hostname: String,
}

impl Hostname {
    /// What the name is when the hostname cannot be read.
    pub const FAILED_LOOKUP: &'static str = "failed.hostname.lookup";

    pub fn new() -> Self {
        Self::from_lookup(whoami::hostname)
    }

    fn from_lookup<E>(lookup: impl FnOnce() -> Result<String, E>) -> Self {
        let started = Instant::now();
        tracing::debug!("Resolving hostname..");
        let cached_hostname = match lookup() {
            Ok(hostname) => {
                tracing::debug!("Resolved hostname..");
                let took = started.elapsed();
                if took.as_millis() > 1000 {
                    tracing::warn!("Hostname-lookup took {}ms", took.as_millis());
                }
                hostname
            }
            Err(_) => {
                tracing::warn!("Failed to resolve hostname. Using dummy-name for scheduler.");
                Self::FAILED_LOOKUP.to_owned()
            }
        };
        Hostname { cached_hostname }
    }
}

impl Default for Hostname {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerName for Hostname {
    fn name(&self) -> &str {
        &self.cached_hostname
    }
}

impl fmt::Debug for Hostname {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hostname({:?})", self.cached_hostname)
    }
}

#[cfg(test)]
mod tests {
    //! ekbatan-py's scheduler-name tests (`test_events.py`), then the port's own.

    use super::*;
    use crate::test_support::Logs;

    #[test]
    fn a_fixed_name() {
        let name = Fixed::new("scheduler-1");
        assert_eq!(name.name(), "scheduler-1");
        assert_eq!(format!("{name:?}"), r#"Fixed { name: "scheduler-1" }"#);
    }

    #[test]
    fn the_hostname() {
        // the machine's, as the operating system gives it
        let expected = whoami::hostname().unwrap();
        assert!(!expected.is_empty());
        assert_eq!(Hostname::new().name(), expected);
        assert_eq!(Hostname::default().name(), expected);
    }

    #[test]
    fn a_hostname_that_cannot_be_read_is_java_s_dummy_name() {
        let (logs, _guard) = Logs::capture();
        let name = Hostname::from_lookup(|| Err::<String, _>("no network"));
        assert_eq!(name.name(), "failed.hostname.lookup");
        assert!(
            logs.text()
                .contains("Failed to resolve hostname. Using dummy-name for scheduler.")
        );
    }

    #[test]
    fn a_slow_lookup_is_reported() {
        let (logs, _guard) = Logs::capture();
        let name = Hostname::from_lookup(|| {
            std::thread::sleep(std::time::Duration::from_millis(1010));
            Ok::<_, ()>("slow-host".to_owned())
        });
        assert_eq!(name.name(), "slow-host");
        assert!(
            logs.text().contains("Hostname-lookup took 10"),
            "{}",
            logs.text()
        );
    }
}
