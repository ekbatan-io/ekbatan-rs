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

    /// Java's `DataClassMismatchException`: the data is not of the type asked for.
    #[error(
        "Task data mismatch. If actual data-class is byte[], it might have been fetched without \
         knowledge of task-data types, and is thus not deserialized. Use getRawData() to get \
         non-deserialized data in that case. Expected class : {expected}, actual : {actual}"
    )]
    DataClassMismatch { expected: String, actual: String },

    /// Java's `MissingRawDataException`.
    #[error(
        "Scheduled execution has typed data, use getData() to read the deserialized object. \
         Data-class : {data_class}"
    )]
    MissingRawData { data_class: String },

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
        assert!(
            executing
                .to_string()
                .starts_with("Cannot use SchedulerClient to modify a task-instance")
        );
        assert!(
            executing
                .to_string()
                .ends_with("(task name: report, instance id: daily)")
        );
    }
}
