//! What can go wrong: Java's `exceptions` package (`DbSchedulerException` and its subclasses), with
//! Java's messages, plus the `IllegalArgumentException` / `IllegalStateException` cases the API
//! raises. Java's checked/unchecked pairs collapse into one variant each.

use std::fmt;

/// A boxed error, for a cause: Java's `Throwable`.
pub type Cause = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Every error db-scheduler returns.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A value the API refuses: Java's `IllegalArgumentException`.
    #[error("{0}")]
    IllegalArgument(String),

    /// A call that doesn't fit the current state: Java's `IllegalStateException`.
    #[error("{0}")]
    IllegalState(String),

    /// A call this value does not support: Java's `UnsupportedOperationException` (a disabled
    /// schedule asked for a time).
    #[error("{0}")]
    UnsupportedOperation(String),

    /// A schedule string no parser reads: Java's `Schedules.UnrecognizableSchedule`.
    #[error("{0}")]
    UnrecognizableSchedule(String),

    /// Java's `TaskInstanceException` (and `ExecutionException`, which adds the version).
    #[error("{message}{}", TaskAndInstance(task_name, instance_id))]
    TaskInstance {
        message: String,
        task_name: String,
        instance_id: String,
        /// The execution's version, when the error is about one execution.
        version: Option<i64>,
        #[source]
        cause: Option<Cause>,
    },

    /// Java's `TaskInstanceNotFoundException`.
    #[error(
        "Failed to perform action on task because it was not found.{}",
        TaskAndInstance(task_name, instance_id)
    )]
    TaskInstanceNotFound {
        task_name: String,
        instance_id: String,
    },

    /// Java's `TaskInstanceCurrentlyExecutingException`.
    #[error(
        "Cannot use SchedulerClient to modify a task-instance that is currently executing. If this \
         occurs often, consider only modifying executions not picked that has the next \
         execution-time a certain time into the future.{}",
        TaskAndInstance(task_name, instance_id)
    )]
    TaskInstanceCurrentlyExecuting {
        task_name: String,
        instance_id: String,
    },

    /// Java's `FailedToScheduleBatchException`.
    #[error("{message}")]
    FailedToScheduleBatch {
        message: String,
        #[source]
        cause: Option<Cause>,
    },

    /// Java's `SerializationException`.
    #[error("{message}")]
    Serialization {
        message: String,
        #[source]
        cause: Option<Cause>,
    },

    /// A statement failed: Java's `SQLRuntimeException` (micro-jdbc). The message is the
    /// database's, which carries no login detail.
    #[error("{message}")]
    Database {
        message: String,
        #[source]
        cause: Option<Cause>,
    },
}

impl Error {
    pub fn illegal_argument(message: impl Into<String>) -> Self {
        Error::IllegalArgument(message.into())
    }

    pub fn illegal_state(message: impl Into<String>) -> Self {
        Error::IllegalState(message.into())
    }

    /// The task an error is about, when it is about one task instance: Java's
    /// `TaskInstanceException.getTaskName()`, which the not-found, currently-executing and
    /// execution exceptions inherit. None for every other error.
    pub fn task_name(&self) -> Option<&str> {
        match self {
            Error::TaskInstance { task_name, .. }
            | Error::TaskInstanceNotFound { task_name, .. }
            | Error::TaskInstanceCurrentlyExecuting { task_name, .. } => Some(task_name),
            _ => None,
        }
    }

    /// The instance an error is about: Java's `TaskInstanceException.getInstanceId()`. None
    /// for an error not about one task instance.
    pub fn instance_id(&self) -> Option<&str> {
        match self {
            Error::TaskInstance { instance_id, .. }
            | Error::TaskInstanceNotFound { instance_id, .. }
            | Error::TaskInstanceCurrentlyExecuting { instance_id, .. } => Some(instance_id),
            _ => None,
        }
    }

    /// Java's `new TaskInstanceException(message, taskName, instanceId[, cause])`.
    pub fn task_instance(
        message: impl Into<String>,
        task_name: impl Into<String>,
        instance_id: impl Into<String>,
        cause: Option<Cause>,
    ) -> Self {
        Error::TaskInstance {
            message: message.into(),
            task_name: task_name.into(),
            instance_id: instance_id.into(),
            version: None,
            cause,
        }
    }

    /// Java's `new ExecutionException(message, taskName, instanceId, version)`: a
    /// `TaskInstance` error about one execution, at one version.
    pub fn execution(
        message: impl Into<String>,
        task_name: impl Into<String>,
        instance_id: impl Into<String>,
        version: i64,
    ) -> Self {
        Error::TaskInstance {
            message: message.into(),
            task_name: task_name.into(),
            instance_id: instance_id.into(),
            version: Some(version),
            cause: None,
        }
    }

    /// Java's `new UnrecognizableSchedule(input)` and `new UnrecognizableSchedule(input,
    /// examples)`.
    pub fn unrecognizable_schedule(input: &str, examples: Option<&[String]>) -> Self {
        match examples {
            None => Error::UnrecognizableSchedule(format!("Unrecognized schedule: '{input}'")),
            Some(examples) => Error::UnrecognizableSchedule(format!(
                "Unrecognized schedule: '{input}'. Parsable examples: {}",
                crate::java_fmt::list(examples)
            )),
        }
    }
}

/// A failed statement: Java's `SQLRuntimeException` (the repository's statements, and the
/// transactions they run in, fail with Diesel's errors).
impl From<diesel::result::Error> for Error {
    fn from(error: diesel::result::Error) -> Self {
        Error::Database {
            message: error.to_string(),
            cause: Some(Box::new(error)),
        }
    }
}

/// Java's `TASK_NAME_INSTANCE_MESSAGE_PART`: ` (task name: %s, instance id: %s)`.
struct TaskAndInstance<'a>(&'a str, &'a str);

impl fmt::Display for TaskAndInstance<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, " (task name: {}, instance id: {})", self.0, self.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unrecognizable_schedule_names_the_input_and_the_examples() {
        // Java's UnrecognizableScheduleTest (its `null` input has no Rust counterpart).
        assert_eq!(
            Error::unrecognizable_schedule("Wrong", None).to_string(),
            "Unrecognized schedule: 'Wrong'"
        );
        let examples = ["PARSABLE 1".to_owned(), "PARSABLE 2".to_owned()];
        assert_eq!(
            Error::unrecognizable_schedule("Wrong", Some(&examples)).to_string(),
            "Unrecognized schedule: 'Wrong'. Parsable examples: [PARSABLE 1, PARSABLE 2]"
        );
    }

    #[test]
    fn task_instance_errors_name_the_task_and_instance_as_java_does() {
        let not_found = Error::TaskInstanceNotFound {
            task_name: "report".to_owned(),
            instance_id: "daily".to_owned(),
        };
        assert_eq!(
            not_found.to_string(),
            "Failed to perform action on task because it was not found. (task name: report, \
             instance id: daily)"
        );
        let executing = Error::TaskInstanceCurrentlyExecuting {
            task_name: "report".to_owned(),
            instance_id: "daily".to_owned(),
        };
        assert_eq!(
            executing.to_string(),
            "Cannot use SchedulerClient to modify a task-instance that is currently executing. If \
             this occurs often, consider only modifying executions not picked that has the next \
             execution-time a certain time into the future. (task name: report, instance id: daily)"
        );
    }

    #[test]
    fn the_task_instance_errors_share_their_task_and_instance() {
        // Java's TaskInstanceException is the base of the not-found, currently-executing and
        // execution exceptions, and its getters name the task and instance for each of them
        let errors = [
            Error::task_instance("could not do the thing", "a-task", "an-id", None),
            Error::execution("lost the race", "a-task", "an-id", 7),
            Error::TaskInstanceNotFound {
                task_name: "a-task".to_owned(),
                instance_id: "an-id".to_owned(),
            },
            Error::TaskInstanceCurrentlyExecuting {
                task_name: "a-task".to_owned(),
                instance_id: "an-id".to_owned(),
            },
        ];
        for error in &errors {
            assert_eq!(
                (error.task_name(), error.instance_id()),
                (Some("a-task"), Some("an-id")),
                "{error:?}"
            );
        }
        assert_eq!(
            errors[0].to_string(),
            "could not do the thing (task name: a-task, instance id: an-id)"
        );
        for error in [
            Error::illegal_argument("x"),
            Error::unrecognizable_schedule("x", None),
            Error::Serialization {
                message: "x".to_owned(),
                cause: None,
            },
            Error::FailedToScheduleBatch {
                message: "x".to_owned(),
                cause: None,
            },
        ] {
            assert_eq!(
                (error.task_name(), error.instance_id()),
                (None, None),
                "{error:?}"
            );
        }
    }

    #[test]
    fn an_execution_error_is_a_task_instance_error_that_keeps_the_version() {
        let error = Error::execution("Expected one execution to be removed.", "t", "i", 7);
        assert_eq!(
            error.to_string(),
            "Expected one execution to be removed. (task name: t, instance id: i)"
        );
        assert!(matches!(
            error,
            Error::TaskInstance {
                version: Some(7),
                ..
            }
        ));
        let cause: Cause = "duplicate key".into();
        let error = Error::task_instance("Failed to add new execution.", "t", "i", Some(cause));
        assert!(matches!(error, Error::TaskInstance { version: None, .. }));
        let source = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(source.as_deref(), Some("duplicate key"));
    }
}
