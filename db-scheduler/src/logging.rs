//! How a failed run is logged: Java's `logging` package, `ConfigurableLogger` and `LogLevel`.

use std::error::Error as StdError;
use std::fmt;

/// The level failed runs are logged at, or `Off`: Java's `LogLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogLevel {
    Off,
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// Logs at a level chosen at run time, with or without the error's causes: Java's
/// `ConfigurableLogger`, which the scheduler logs failed runs through.
///
/// Java appends the exception's stack trace when asked; a Rust error has no stack trace, so the
/// error and each of its sources are appended instead, one per line, as Java's `Caused by:`
/// lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigurableLogger {
    log_level: LogLevel,
    log_stack_trace: bool,
}

impl ConfigurableLogger {
    /// The logger the scheduler logs failed runs through. Its lines carry the scheduler's
    /// target, as Java's are written through the scheduler's logger.
    pub fn create(log_level: LogLevel, log_stack_trace: bool) -> Self {
        ConfigurableLogger {
            log_level,
            log_stack_trace,
        }
    }

    pub fn log_level(&self) -> LogLevel {
        self.log_level
    }

    pub fn log_stack_trace(&self) -> bool {
        self.log_stack_trace
    }

    /// Logs `message` at the level, followed by `cause` and its sources if so configured.
    pub fn log(&self, message: fmt::Arguments<'_>, cause: &(dyn StdError + 'static)) {
        if self.log_level == LogLevel::Off {
            return;
        }
        let text = if self.log_stack_trace {
            format!("{message}\n{}", stack_trace(cause))
        } else {
            message.to_string()
        };
        match self.log_level {
            LogLevel::Off => {}
            LogLevel::Trace => tracing::trace!(target: TARGET, "{text}"),
            LogLevel::Debug => tracing::debug!(target: TARGET, "{text}"),
            LogLevel::Info => tracing::info!(target: TARGET, "{text}"),
            LogLevel::Warn => tracing::warn!(target: TARGET, "{text}"),
            LogLevel::Error => tracing::error!(target: TARGET, "{text}"),
        }
    }
}

/// The target of the lines: the scheduler's, as Java logs failures through the scheduler's
/// logger.
const TARGET: &str = "db_scheduler::scheduler";

/// The error, then each source as a `Caused by:` line.
fn stack_trace(cause: &(dyn StdError + 'static)) -> String {
    let mut text = cause.to_string();
    let mut source = cause.source();
    while let Some(next) = source {
        text.push_str(&format!("\nCaused by: {next}"));
        source = next.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::test_support::Logs;

    fn cause() -> Error {
        Error::Serialization {
            message: "Failed to read the data".to_owned(),
            cause: Some("bad byte at 3".into()),
        }
    }

    const LEVELS: [(LogLevel, &str); 5] = [
        (LogLevel::Trace, "TRACE"),
        (LogLevel::Debug, "DEBUG"),
        (LogLevel::Info, " INFO"),
        (LogLevel::Warn, " WARN"),
        (LogLevel::Error, "ERROR"),
    ];

    #[test]
    fn should_log_using_correct_log_level() {
        // Java's ConfigurableLoggerTest.should_log_using_correct_log_level
        for (level, shown) in LEVELS {
            let (logs, _guard) = Logs::capture_all();
            ConfigurableLogger::create(level, false).log(format_args!("test {}", "test"), &cause());
            let text = logs.text();
            assert!(
                text.contains(&format!("{shown} db_scheduler::scheduler: test test\n")),
                "{level:?}: {text}"
            );
        }
    }

    #[test]
    fn should_log_stack_trace_if_configured() {
        // Java's ConfigurableLoggerTest.should_log_stack_trace_if_configured
        for (level, shown) in LEVELS {
            let (logs, _guard) = Logs::capture_all();
            ConfigurableLogger::create(level, true).log(format_args!("test {}", "test"), &cause());
            let text = logs.text();
            assert!(
                text.contains(&format!(
                    "{shown} db_scheduler::scheduler: test test\nFailed to read the data\n\
                     Caused by: bad byte at 3\n"
                )),
                "{level:?}: {text}"
            );
        }

        let (logs, _guard) = Logs::capture();
        ConfigurableLogger::create(LogLevel::Warn, false).log(format_args!("Failed"), &cause());
        assert!(!logs.text().contains("bad byte"), "{}", logs.text());
    }

    #[test]
    fn should_log_nothing_with_log_level_off() {
        // Java's ConfigurableLoggerTest.should_log_nothing_with_log_level_OFF
        let (logs, _guard) = Logs::capture_all();
        ConfigurableLogger::create(LogLevel::Off, true).log(format_args!("Failed"), &cause());
        assert_eq!(logs.text(), "");
    }

    #[test]
    fn it_says_how_it_was_made() {
        let logger = ConfigurableLogger::create(LogLevel::Info, true);
        assert_eq!(
            (logger.log_level(), logger.log_stack_trace()),
            (LogLevel::Info, true)
        );
    }
}
