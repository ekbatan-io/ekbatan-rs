//! Where executions are kept: Java's `TaskRepository`. So far the three statements a handler
//! needs; the rest of the interface, and its Diesel implementation for PostgreSQL, MySQL and
//! MariaDB, come with layer 6.

use futures_util::future::BoxFuture;

use crate::task::{Execution, RescheduleUpdate, ScheduledTaskInstance, TaskData};
use crate::{Error, Instant};

/// The `scheduled_tasks` table: Java's `TaskRepository`. Data arrives serialized.
pub trait TaskRepository: Send + Sync {
    /// Deletes the execution (only at the version given).
    fn remove<'a>(&'a self, execution: &'a Execution) -> BoxFuture<'a, Result<(), Error>>;

    /// Makes the execution's row the new instance, in one statement, and returns its execution
    /// time.
    fn replace<'a>(
        &'a self,
        to_be_replaced: &'a Execution,
        new_instance: ScheduledTaskInstance<TaskData>,
    ) -> BoxFuture<'a, Result<Instant, Error>>;

    /// Moves the execution to a new time, unpicked, changing the columns the update names.
    /// (Java's two shorter `reschedule` forms build one of these.)
    fn reschedule<'a>(
        &'a self,
        execution: &'a Execution,
        update: RescheduleUpdate<Vec<u8>>,
    ) -> BoxFuture<'a, Result<bool, Error>>;
}

#[cfg(test)]
pub(crate) mod recording {
    //! A repository that records what it is asked, for testing what calls it.

    use std::sync::Mutex;

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum Call {
        Remove(Execution),
        Replace(Execution, ScheduledTaskInstance<TaskData>, TaskData),
        Reschedule(Execution, RescheduleUpdate<Vec<u8>>),
    }

    #[derive(Default)]
    pub(crate) struct RecordingRepository {
        pub(crate) calls: Mutex<Vec<Call>>,
        /// When set, every call fails with an `IllegalState` of this text (and is still recorded).
        pub(crate) failing: Option<String>,
    }

    impl RecordingRepository {
        pub(crate) fn failing(message: &str) -> Self {
            RecordingRepository {
                calls: Mutex::default(),
                failing: Some(message.to_owned()),
            }
        }

        pub(crate) fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        fn record(&self, call: Call) -> Result<(), Error> {
            self.calls.lock().unwrap().push(call);
            match &self.failing {
                Some(message) => Err(Error::illegal_state(message.clone())),
                None => Ok(()),
            }
        }
    }

    impl TaskRepository for RecordingRepository {
        fn remove<'a>(&'a self, execution: &'a Execution) -> BoxFuture<'a, Result<(), Error>> {
            Box::pin(async move { self.record(Call::Remove(execution.clone())) })
        }

        fn replace<'a>(
            &'a self,
            to_be_replaced: &'a Execution,
            new_instance: ScheduledTaskInstance<TaskData>,
        ) -> BoxFuture<'a, Result<Instant, Error>> {
            Box::pin(async move {
                let time = new_instance.execution_time();
                // ScheduledTaskInstance's equality ignores the data, so the data is kept apart
                let data = new_instance.task_instance().data().clone();
                self.record(Call::Replace(to_be_replaced.clone(), new_instance, data))?;
                Ok(time)
            })
        }

        fn reschedule<'a>(
            &'a self,
            execution: &'a Execution,
            update: RescheduleUpdate<Vec<u8>>,
        ) -> BoxFuture<'a, Result<bool, Error>> {
            Box::pin(async move {
                self.record(Call::Reschedule(execution.clone(), update))?;
                Ok(true)
            })
        }
    }
}
