//! A version-checked update of one execution's columns: Java's `ExecutionUpdate`.
//!
//! The `WHERE` clause names the row and the version it was read at; the update moves the version
//! on by one. An update that finds the row at another version (someone else moved it) changes
//! nothing, and is an error here, as in Java: every caller already holds the version.

use super::data_source::DbConnection;
use super::sql::{Statement, Value, database_error, execute};
use crate::task::{Execution, HasTaskName, TaskInstanceId};
use crate::{Error, Instant};

/// The columns to write on one row, at one version.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExecutionUpdate {
    task_name: String,
    instance_id: String,
    version_to_update: i64,
    execution_time: Option<Instant>,
    task_data: Option<Option<Vec<u8>>>,
    picked: Option<bool>,
    picked_by: Option<Option<String>>,
    last_success: Option<Option<Instant>>,
    last_failure: Option<Option<Instant>>,
    consecutive_failures: Option<Option<i32>>,
    last_heartbeat: Option<Option<Instant>>,
}

impl ExecutionUpdate {
    /// Java's `forExecution`: the execution's row, at its version.
    pub(crate) fn for_execution(execution: &Execution) -> Self {
        ExecutionUpdate {
            task_name: execution.task_name().to_owned(),
            instance_id: execution.id().to_owned(),
            version_to_update: execution.version,
            execution_time: None,
            task_data: None,
            picked: None,
            picked_by: None,
            last_success: None,
            last_failure: None,
            consecutive_failures: None,
            last_heartbeat: None,
        }
    }

    pub(crate) fn execution_time(mut self, execution_time: Instant) -> Self {
        self.execution_time = Some(execution_time);
        self
    }

    pub(crate) fn task_data(mut self, task_data: Option<Vec<u8>>) -> Self {
        self.task_data = Some(task_data);
        self
    }

    pub(crate) fn picked(mut self, picked: bool) -> Self {
        self.picked = Some(picked);
        self
    }

    pub(crate) fn picked_by(mut self, picked_by: Option<String>) -> Self {
        self.picked_by = Some(picked_by);
        self
    }

    pub(crate) fn last_success(mut self, last_success: Option<Instant>) -> Self {
        self.last_success = Some(last_success);
        self
    }

    pub(crate) fn last_failure(mut self, last_failure: Option<Instant>) -> Self {
        self.last_failure = Some(last_failure);
        self
    }

    /// A count of `None` is written as 0, as Java writes it.
    pub(crate) fn consecutive_failures(mut self, consecutive_failures: Option<i32>) -> Self {
        self.consecutive_failures = Some(consecutive_failures);
        self
    }

    pub(crate) fn last_heartbeat(mut self, last_heartbeat: Option<Instant>) -> Self {
        self.last_heartbeat = Some(last_heartbeat);
        self
    }

    /// The `UPDATE`: the columns set, in Java's order, then the new version.
    pub(crate) fn statement(&self, table_name: &str) -> Statement {
        let mut columns: Vec<(&str, Value)> = Vec::new();
        if let Some(time) = self.execution_time {
            columns.push(("execution_time", Value::Instant(time)));
        }
        if let Some(data) = &self.task_data {
            columns.push(("task_data", Value::NullableBytes(data.clone())));
        }
        if let Some(picked) = self.picked {
            columns.push(("picked", Value::Bool(picked)));
        }
        if let Some(picked_by) = &self.picked_by {
            columns.push(("picked_by", Value::NullableText(picked_by.clone())));
        }
        if let Some(last_success) = self.last_success {
            columns.push(("last_success", Value::NullableInstant(last_success)));
        }
        if let Some(last_failure) = self.last_failure {
            columns.push(("last_failure", Value::NullableInstant(last_failure)));
        }
        if let Some(failures) = self.consecutive_failures {
            columns.push((
                "consecutive_failures",
                Value::NullableInteger(Some(failures.unwrap_or(0))),
            ));
        }
        if let Some(last_heartbeat) = self.last_heartbeat {
            columns.push(("last_heartbeat", Value::NullableInstant(last_heartbeat)));
        }
        columns.push(("version", Value::BigInt(self.version_to_update + 1)));
        let set: Vec<String> = columns
            .iter()
            .map(|(column, _)| format!("{column} = ?"))
            .collect();
        Statement::new(format!(
            "UPDATE {table_name} SET {} WHERE task_name = ? AND task_instance = ? AND version = ?",
            set.join(", ")
        ))
        .values(columns.into_iter().map(|(_, value)| value))
        .values([
            Value::Text(self.task_name.clone()),
            Value::Text(self.instance_id.clone()),
            Value::BigInt(self.version_to_update),
        ])
    }

    /// Java's `updateSingle`: exactly one row must change.
    pub(crate) async fn update_single(
        &self,
        connection: DbConnection<'_>,
        table_name: &str,
    ) -> Result<(), Error> {
        let statement = self.statement(table_name);
        tracing::debug!("ExecutionUpdate query: {}", statement.sql);
        let updated = execute(connection, statement)
            .await
            .map_err(database_error)?;
        if updated != 1 {
            return Err(Error::execution(
                format!(
                    "Expected one execution to be updated, but updated {updated}. Indicates a bug."
                ),
                &self.task_name,
                &self.instance_id,
                self.version_to_update,
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::task::TaskInstance;

    fn execution() -> Execution {
        let mut execution = Execution::new(
            Utc.with_ymd_and_hms(2020, 1, 1, 12, 0, 0).unwrap(),
            TaskInstance::new("t", "id-1", None),
        );
        execution.version = 4;
        execution
    }

    #[test]
    fn only_the_columns_set_are_written_and_the_version_moves_on() {
        let time = Utc.with_ymd_and_hms(2022, 1, 1, 12, 0, 0).unwrap();
        let statement = ExecutionUpdate::for_execution(&execution())
            .execution_time(time)
            .statement("scheduled_tasks");
        assert_eq!(
            statement.sql,
            "UPDATE scheduled_tasks SET execution_time = ?, version = ? WHERE task_name = ? AND \
             task_instance = ? AND version = ?"
        );
        assert_eq!(
            statement.values,
            [
                Value::Instant(time),
                Value::BigInt(5),
                Value::Text("t".into()),
                Value::Text("id-1".into()),
                Value::BigInt(4)
            ]
        );
    }

    #[test]
    fn the_columns_come_in_java_s_order_whatever_order_they_are_set_in() {
        let time = Utc.with_ymd_and_hms(2022, 1, 1, 12, 0, 0).unwrap();
        let statement = ExecutionUpdate::for_execution(&execution())
            .last_heartbeat(None)
            .consecutive_failures(Some(2))
            .last_failure(Some(time))
            .last_success(None)
            .picked_by(Some("s".into()))
            .picked(true)
            .task_data(Some(vec![1]))
            .execution_time(time)
            .statement("t");
        assert_eq!(
            statement.sql,
            "UPDATE t SET execution_time = ?, task_data = ?, picked = ?, picked_by = ?, \
             last_success = ?, last_failure = ?, consecutive_failures = ?, last_heartbeat = ?, \
             version = ? WHERE task_name = ? AND task_instance = ? AND version = ?"
        );
    }

    #[test]
    fn no_count_is_written_as_zero() {
        let statement = ExecutionUpdate::for_execution(&execution())
            .consecutive_failures(None)
            .statement("t");
        assert_eq!(statement.values[0], Value::NullableInteger(Some(0)));
    }
}
