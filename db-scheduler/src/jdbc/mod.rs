//! The repository on the database: Java's `JdbcTaskRepository` (package `scheduler.jdbc`), for
//! PostgreSQL, MySQL and MariaDB, over Diesel and diesel-async.
//!
//! Every method is one statement, or a few in one transaction, against the table; the ones that
//! claim or change an execution carry `version = ?` in their `WHERE` clause, the check that makes
//! "several schedulers polling one table" into "exactly one of them runs each execution". The
//! statements are Java's, as text (so the table name can be chosen).

mod customization;
mod data_source;
mod execution_update;
mod query_builder;
pub mod schema;
mod sql;
pub mod sqlite;
#[cfg(test)]
pub(crate) mod tests;

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;

pub use customization::JdbcCustomization;
pub use data_source::{DataSource, Database, DbConnection, LentConnection, PooledDataSource};

use self::execution_update::ExecutionUpdate;
use self::query_builder::{AndCondition, QueryBuilder};
use self::sql::{Row, Statement, SummaryRow, Value, database_error, execute, is_table_name, load};
use crate::repository::{ScheduledExecutionsFilter, TaskRepository, TaskSummary};
use crate::resolver::{SimpleResolvable, TaskResolver};
use crate::task::{
    Execution, HasTaskName, Priority, RescheduleUpdate, ScheduledTaskInstance, TaskData,
    TaskInstance, TaskInstanceId,
};
use crate::{Clock, Error, Instant, SystemClock, java_fmt};

/// Runs `$body` in a transaction on `$connection`, with `$conn` bound to the transaction's
/// connection: committed if it returns `Ok`, rolled back if not.
macro_rules! transaction {
    ($connection:expr, |$conn:ident| $body:expr) => {{
        use diesel_async::AsyncConnection as _;
        match $connection {
            DbConnection::Postgresql(c) => {
                c.transaction(async |c| {
                    #[allow(unused_mut)]
                    let mut $conn = DbConnection::Postgresql(c);
                    $body
                })
                .await
            }
            DbConnection::Mysql(c) => {
                c.transaction(async |c| {
                    #[allow(unused_mut)]
                    let mut $conn = DbConnection::Mysql(c);
                    $body
                })
                .await
            }
            DbConnection::Mariadb(c) => {
                c.transaction(async |c| {
                    #[allow(unused_mut)]
                    let mut $conn = DbConnection::Mariadb(c);
                    $body
                })
                .await
            }
            // `BEGIN IMMEDIATE`: the SQLite connection starts every transaction so.
            DbConnection::Sqlite(c) => {
                c.transaction(async |c| {
                    #[allow(unused_mut)]
                    let mut $conn = DbConnection::Sqlite(c);
                    $body
                })
                .await
            }
        }
    }};
}

/// How many rows one `INSERT` of a batch writes (7 values each, well under every database's
/// limit on values in one statement).
const BATCH_ROWS: usize = 1000;

/// The scheduler's name is cut to this many characters in `picked_by`, as Java cuts it.
const PICKED_BY_MAX: usize = 50;

/// The `scheduled_tasks` table on PostgreSQL, MySQL or MariaDB: Java's `JdbcTaskRepository`.
pub struct JdbcTaskRepository {
    data_source: Arc<dyn DataSource>,
    customization: JdbcCustomization,
    table_name: String,
    task_resolver: Arc<TaskResolver>,
    picked_by: String,
    order_by_priority: bool,
    clock: Arc<dyn Clock>,
}

impl JdbcTaskRepository {
    /// Java's `DEFAULT_TABLE_NAME`.
    pub const DEFAULT_TABLE_NAME: &'static str = "scheduled_tasks";

    /// A repository on `data_source`'s database, resolving task names with `task_resolver`,
    /// writing `scheduler_name` (cut to 50 characters) as `picked_by`.
    pub fn builder(
        data_source: Arc<dyn DataSource>,
        task_resolver: Arc<TaskResolver>,
        scheduler_name: impl Into<String>,
    ) -> JdbcTaskRepositoryBuilder {
        JdbcTaskRepositoryBuilder {
            data_source,
            task_resolver,
            scheduler_name: scheduler_name.into(),
            customization: None,
            table_name: Self::DEFAULT_TABLE_NAME.to_owned(),
            order_by_priority: false,
            clock: Arc::new(SystemClock),
        }
    }

    pub fn customization(&self) -> JdbcCustomization {
        self.customization
    }

    pub fn table_name(&self) -> &str {
        &self.table_name
    }

    pub fn task_resolver(&self) -> &Arc<TaskResolver> {
        &self.task_resolver
    }

    async fn run(&self, statement: Statement) -> Result<usize, Error> {
        let mut lent = self.data_source.connection().await?;
        execute(lent.get(), statement).await.map_err(database_error)
    }

    async fn query(&self, statement: Statement) -> Result<Vec<Row>, Error> {
        let mut lent = self.data_source.connection().await?;
        load(lent.get(), statement).await.map_err(database_error)
    }

    /// The names the resolver could not resolve: the polls leave them out.
    fn unresolved_filter(&self) -> Option<AndCondition> {
        let names: Vec<String> = self
            .task_resolver
            .unresolved()
            .iter()
            .map(|unresolved| unresolved.task_name().to_owned())
            .collect();
        AndCondition::unresolved(&names)
    }

    fn insert_statement(
        &self,
        executions: &[ScheduledTaskInstance<TaskData>],
    ) -> Result<Statement, Error> {
        let rows = vec!["(?, ?, ?, ?, ?, ?, ?)"; executions.len()].join(", ");
        let mut statement = Statement::new(format!(
            "insert into {}(task_name, task_instance, task_data, execution_time, picked, version, \
             priority) values{rows}",
            self.table_name
        ));
        for execution in executions {
            let instance = execution.task_instance();
            statement = statement.values([
                Value::Text(instance.task_name().to_owned()),
                Value::Text(instance.id().to_owned()),
                Value::NullableBytes(instance.data().clone()),
                Value::Instant(execution.execution_time()),
                Value::Bool(false),
                Value::BigInt(1),
                Value::NullableSmallInt(Some(priority_column(instance)?)),
            ]);
        }
        Ok(statement)
    }

    /// Java's `ExecutionResultSetConsumer`: rows as executions. A row whose task is not known
    /// here is dropped unless `include_unresolved`; when `add_unresolved_to_exclusion_filter`,
    /// its name is remembered (so the polls leave it out) and the drop is logged.
    fn to_executions(
        &self,
        rows: Vec<Row>,
        include_unresolved: bool,
        add_unresolved_to_exclusion_filter: bool,
    ) -> Vec<Execution> {
        let mut executions = Vec::with_capacity(rows.len());
        for row in rows {
            let execution_time = row.execution_time.0;
            let task = self.task_resolver.resolve_with(
                &SimpleResolvable::of(row.task_name.clone(), execution_time),
                add_unresolved_to_exclusion_filter,
            );
            if task.is_none() && !include_unresolved {
                if add_unresolved_to_exclusion_filter {
                    tracing::warn!(
                        "Failed to find implementation for task with name '{}'. Execution will be \
                         excluded from due. The scheduler normally delete unresolved tasks after \
                         14d. To handle manually, either delete the execution from the database, \
                         or add an implementation for it. ",
                        row.task_name
                    );
                }
                continue;
            }
            // A row written without a priority has the default one.
            let priority = row.priority.map_or(Priority::MEDIUM, i32::from);
            executions.push(Execution {
                task_instance: TaskInstance::with_priority(
                    row.task_name,
                    row.task_instance,
                    row.task_data,
                    priority,
                ),
                execution_time,
                picked: row.picked,
                picked_by: row.picked_by,
                consecutive_failures: row.consecutive_failures.unwrap_or(0),
                last_heartbeat: row.last_heartbeat.map(|time| time.0),
                version: row.version,
                last_failure: row.last_failure.map(|time| time.0),
                last_success: row.last_success.map(|time| time.0),
            });
        }
        executions
    }

    /// Java's `queryForFilter`: the filter's conditions, its order and its limit.
    fn query_for_filter(&self, filter: &ScheduledExecutionsFilter) -> QueryBuilder {
        let mut query = QueryBuilder::select_from_table(&self.table_name);
        if let Some(picked) = filter.picked_value() {
            query = query.and_condition(AndCondition::picked(picked));
        }
        if let Some(after) = filter.after_execution() {
            query = query.and_condition(AndCondition::execution_time_after(
                after.execution_time(),
                after.task_instance_id(),
            ));
        }
        if let Some(before) = filter.before_execution() {
            query = query.and_condition(AndCondition::execution_time_before(
                before.execution_time(),
                before.task_instance_id(),
            ));
        }
        // Backwards only when paging backwards: a range reads forwards like any other listing.
        let backward = filter.before_execution().is_some() && filter.after_execution().is_none();
        query = query.order_by(if backward {
            "execution_time desc, task_instance desc"
        } else {
            "execution_time asc, task_instance asc"
        });
        if let Some(limit) = filter.limit_value() {
            query = query.limit(limit);
        }
        query
    }

    async fn scheduled_executions(
        &self,
        filter: &ScheduledExecutionsFilter,
        task_name: Option<&str>,
    ) -> Result<Vec<Execution>, Error> {
        let mut query = self.query_for_filter(filter);
        if !filter.include_unresolved()
            && let Some(unresolved) = self.unresolved_filter()
        {
            query = query.and_condition(unresolved);
        }
        if let Some(task_name) = task_name {
            query = query.and_condition(AndCondition::task(task_name));
        }
        let rows = self.query(query.statement()).await?;
        Ok(self.to_executions(rows, filter.include_unresolved(), false))
    }

    /// PostgreSQL: claims and returns the due executions in one statement. The statement leaves
    /// out only the names already known to be unresolved, so an execution of a name found
    /// unresolved now is claimed too, and given back at once.
    async fn lock_and_fetch_single_statement(
        &self,
        now: Instant,
        limit: usize,
    ) -> Result<Vec<Execution>, Error> {
        let unresolved = self.unresolved_filter();
        let and_condition = unresolved.as_ref().map_or(String::new(), |filter| {
            format!("and {}", filter.query_part())
        });
        let order = JdbcCustomization::order_part(self.order_by_priority);
        let table = &self.table_name;
        let statement = Statement::new(format!(
            " WITH locked_executions as (UPDATE {table} st1 SET picked = ?, picked_by = ?, \
             last_heartbeat = ?, version = version + 1  WHERE (st1.task_name, st1.task_instance) \
             IN (SELECT st2.task_name, st2.task_instance FROM {table} st2  WHERE picked = ? and \
             execution_time <= ? {and_condition}{order} FOR UPDATE SKIP LOCKED {}) RETURNING \
             st1.*)  SELECT * FROM locked_executions {order}",
            JdbcCustomization::query_limit_part(limit)
        ))
        .values([
            Value::Bool(true),
            Value::Text(self.picked_by.clone()),
            Value::Instant(now),
            Value::Bool(false),
            Value::Instant(now),
        ])
        .values(
            unresolved
                .iter()
                .flat_map(|filter| filter.values().to_vec()),
        );
        let rows = self.query(statement).await?;
        let candidates = self.to_executions(rows, true, true);
        let (unresolved, resolved): (Vec<Execution>, Vec<Execution>) = candidates
            .into_iter()
            .partition(|execution| self.task_resolver.is_unresolved(execution.task_name()));
        if !unresolved.is_empty() {
            self.unpick_picked_batch(&unresolved).await?;
        }
        Ok(resolved)
    }

    /// The generic claim, inside the transaction: lock the due rows, update each, return them
    /// picked. No version check in the updates: the rows are locked until the transaction ends.
    async fn lock_and_fetch_generic_in(
        &self,
        mut connection: DbConnection<'_>,
        select_for_update: Statement,
    ) -> Result<Vec<Execution>, Error> {
        let rows = load(connection.reborrow(), select_for_update)
            .await
            .map_err(database_error)?;
        let candidates = self.to_executions(rows, false, true);
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let last_heartbeat = self.clock.now();
        let mut updated = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let statement = Statement::new(format!(
                "update {} set picked = ?, picked_by = ?, last_heartbeat = ?, version = version + \
                 1  where task_name = ?  and task_instance = ? ",
                self.table_name
            ))
            .values([
                Value::Bool(true),
                Value::Text(self.picked_by.clone()),
                Value::Instant(last_heartbeat),
                Value::Text(candidate.task_name().to_owned()),
                Value::Text(candidate.id().to_owned()),
            ]);
            let count = execute(connection.reborrow(), statement)
                .await
                .map_err(database_error)?;
            updated.push(count);
        }
        let total: usize = updated.iter().sum();
        let locked = if total == candidates.len() {
            candidates
        } else {
            tracing::error!(
                "Did not update same amount of executions that were locked in the transaction. \
                 This might mean some assumption is wrong here, or that transaction is not \
                 working. Needs to be investigated. Updated: {}, expected: {}",
                total,
                candidates.len()
            );
            let mut locked = Vec::new();
            let mut no_lock = Vec::new();
            for (candidate, count) in candidates.into_iter().zip(updated) {
                if count > 1 {
                    tracing::error!("Should never happen, indicates a bug.");
                }
                if count > 0 {
                    locked.push(candidate);
                } else {
                    no_lock.push(candidate);
                }
            }
            let not_locked: Vec<String> = no_lock
                .iter()
                .map(|execution| execution.task_instance.to_string())
                .collect();
            tracing::warn!(
                "Returning picked executions for processing. Did not manage to pick executions: {}",
                not_locked.join(",")
            );
            locked
        };
        Ok(locked
            .into_iter()
            .map(|execution| execution.update_to_picked(self.picked_by.clone(), last_heartbeat))
            .collect())
    }

    async fn insert_in_batches(
        &self,
        mut connection: DbConnection<'_>,
        executions: &[ScheduledTaskInstance<TaskData>],
    ) -> Result<(), Error> {
        for chunk in executions.chunks(BATCH_ROWS) {
            let statement = self.insert_statement(chunk)?;
            execute(connection.reborrow(), statement)
                .await
                .map_err(database_error)?;
        }
        Ok(())
    }
}

/// The priority as the `SMALLINT` column keeps it.
fn priority_column<T>(instance: &TaskInstance<T>) -> Result<i16, Error> {
    i16::try_from(instance.priority()).map_err(|_| {
        Error::illegal_argument(format!(
            "the priority {} of {} does not fit the priority column (SMALLINT: {} to {})",
            instance.priority(),
            instance,
            i16::MIN,
            i16::MAX
        ))
    })
}

impl TaskRepository for JdbcTaskRepository {
    fn create_if_not_exists(
        &self,
        execution: ScheduledTaskInstance<TaskData>,
    ) -> BoxFuture<'_, Result<bool, Error>> {
        Box::pin(async move {
            let (task_name, id) = (execution.task_name(), execution.id());
            if let Some(existing) = self.get_execution(task_name, id).await? {
                tracing::debug!(
                    "Execution not created, it already exists. Due: {}",
                    java_fmt::instant(existing.execution_time)
                );
                return Ok(false);
            }
            let statement = self.insert_statement(std::slice::from_ref(&execution))?;
            match self.run(statement).await {
                Ok(_) => Ok(true),
                Err(error) => {
                    tracing::debug!(
                        "Exception when inserting execution. Assuming it to be a constraint \
                         violation. ({error})"
                    );
                    if self.get_execution(task_name, id).await?.is_none() {
                        return Err(Error::task_instance(
                            "Failed to add new execution.",
                            task_name,
                            id,
                            Some(Box::new(error)),
                        ));
                    }
                    tracing::debug!("Execution not created, another thread created it.");
                    Ok(false)
                }
            }
        })
    }

    fn get_due(&self, now: Instant, limit: usize) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
        Box::pin(async move {
            tracing::trace!("Using generic fetch-then-lock query");
            let unresolved = self.unresolved_filter();
            let and_condition = unresolved.as_ref().map_or(String::new(), |filter| {
                format!("and {}", filter.query_part())
            });
            let statement = Statement::new(self.customization.select_due_query(
                &self.table_name,
                limit,
                &and_condition,
                self.order_by_priority,
            ))
            .values([Value::Bool(false), Value::Instant(now)])
            .values(
                unresolved
                    .iter()
                    .flat_map(|filter| filter.values().to_vec()),
            );
            let rows = self.query(statement).await?;
            Ok(self.to_executions(rows, false, true))
        })
    }

    fn create_batch(
        &self,
        executions: Vec<ScheduledTaskInstance<TaskData>>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            if executions.is_empty() {
                return Ok(());
            }
            let mut lent = self.data_source.connection().await?;
            let inserted: Result<(), Error> = transaction!(lent.get(), |conn| {
                self.insert_in_batches(conn.reborrow(), &executions).await
            });
            inserted.map_err(|error| {
                tracing::debug!(
                    "Failed to create all executions. Some might already exist. ({error})"
                );
                Error::FailedToScheduleBatch {
                    message: "Failed to create all executions.".to_owned(),
                    cause: Some(Box::new(error)),
                }
            })
        })
    }

    fn replace<'a>(
        &'a self,
        to_be_replaced: &'a Execution,
        new_instance: ScheduledTaskInstance<TaskData>,
    ) -> BoxFuture<'a, Result<Instant, Error>> {
        Box::pin(async move {
            let new_execution_time = new_instance.execution_time();
            let instance = new_instance.task_instance();
            let statement = Statement::new(format!(
                "update {} set task_name = ?, task_instance = ?, picked = ?, picked_by = ?, \
                 last_heartbeat = ?, last_success = ?, last_failure = ?, consecutive_failures = ?, \
                 execution_time = ?, task_data = ?, priority = ?, version = 1 where task_name = ? \
                 and task_instance = ? and version = ?",
                self.table_name
            ))
            .values([
                Value::Text(instance.task_name().to_owned()),
                Value::Text(instance.id().to_owned()),
                Value::Bool(false),
                Value::NullableText(None),
                Value::NullableInstant(None),
                Value::NullableInstant(None),
                Value::NullableInstant(None),
                Value::NullableInteger(Some(0)),
                Value::Instant(new_execution_time),
                Value::NullableBytes(instance.data().clone()),
                Value::NullableSmallInt(Some(priority_column(instance)?)),
                Value::Text(to_be_replaced.task_name().to_owned()),
                Value::Text(to_be_replaced.id().to_owned()),
                Value::BigInt(to_be_replaced.version),
            ]);
            let updated = self.run(statement).await?;
            if updated == 0 {
                return Err(Error::illegal_state(format!(
                    "Failed to replace execution, found none matching {to_be_replaced}"
                )));
            }
            if updated > 1 {
                tracing::error!(
                    "Expected one execution to be updated, but updated {}. Indicates a bug. \
                     Replaced {} with {}",
                    updated,
                    to_be_replaced.task_instance,
                    instance
                );
            }
            Ok(new_execution_time)
        })
    }

    fn get_scheduled_executions<'a>(
        &'a self,
        filter: &'a ScheduledExecutionsFilter,
    ) -> BoxFuture<'a, Result<Vec<Execution>, Error>> {
        Box::pin(self.scheduled_executions(filter, None))
    }

    fn get_scheduled_executions_for_task<'a>(
        &'a self,
        filter: &'a ScheduledExecutionsFilter,
        task_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Execution>, Error>> {
        Box::pin(self.scheduled_executions(filter, Some(task_name)))
    }

    fn get_scheduled_executions_summary_by_task(
        &self,
    ) -> BoxFuture<'_, Result<Vec<TaskSummary>, Error>> {
        Box::pin(async move {
            // COUNT of a CASE rather than Java's SUM: the same numbers, and a BIGINT on every
            // database (MySQL's SUM is a DECIMAL).
            let statement = Statement::new(format!(
                "select task_name, count(*) as instance_count, count(case when picked = ? then 1 \
                 end) as running_count, count(case when picked = ? and \
                 coalesce(consecutive_failures, 0) > 0 then 1 end) as failing_count, count(case \
                 when picked = ? and coalesce(consecutive_failures, 0) = 0 then 1 end) as \
                 scheduled_count, min(execution_time) as earliest_execution_time, \
                 max(last_success) as latest_last_success, max(last_failure) as \
                 latest_last_failure, max(consecutive_failures) as max_consecutive_failures from \
                 {} group by task_name order by task_name",
                self.table_name
            ))
            .values([Value::Bool(true), Value::Bool(false), Value::Bool(false)]);
            let mut lent = self.data_source.connection().await?;
            let rows: Vec<SummaryRow> =
                load(lent.get(), statement).await.map_err(database_error)?;
            Ok(rows
                .into_iter()
                .map(|row| TaskSummary {
                    task_name: row.task_name,
                    instance_count: count(row.instance_count),
                    running_count: count(row.running_count),
                    failing_count: count(row.failing_count),
                    scheduled_count: count(row.scheduled_count),
                    earliest_execution_time: row.earliest_execution_time.0,
                    latest_last_success: row.latest_last_success.map(|time| time.0),
                    latest_last_failure: row.latest_last_failure.map(|time| time.0),
                    max_consecutive_failures: row.max_consecutive_failures.unwrap_or(0),
                })
                .collect())
        })
    }

    fn lock_and_fetch_generic(
        &self,
        now: Instant,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
        Box::pin(async move {
            let unresolved = self.unresolved_filter();
            let and_condition = unresolved.as_ref().map_or(String::new(), |filter| {
                format!("and {}", filter.query_part())
            });
            let select_for_update =
                Statement::new(self.customization.generic_select_for_update_query(
                    &self.table_name,
                    limit,
                    &and_condition,
                    self.order_by_priority,
                )?)
                .values([Value::Bool(false), Value::Instant(now)])
                .values(
                    unresolved
                        .iter()
                        .flat_map(|filter| filter.values().to_vec()),
                );
            let mut lent = self.data_source.connection().await?;
            transaction!(lent.get(), |conn| {
                self.lock_and_fetch_generic_in(conn.reborrow(), select_for_update)
                    .await
            })
        })
    }

    fn lock_and_get_due(
        &self,
        now: Instant,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
        Box::pin(async move {
            if self
                .customization
                .supports_single_statement_lock_and_fetch()
            {
                tracing::trace!("Using single-statement lock-and-fetch");
                self.lock_and_fetch_single_statement(now, limit).await
            } else if self.customization.supports_generic_lock_and_fetch() {
                tracing::trace!("Using generic transaction-based lock-and-fetch");
                self.lock_and_fetch_generic(now, limit).await
            } else {
                Err(Error::UnsupportedOperation(
                    "The JdbcCustomization in use for the database indicates that it does not \
                     support SELECT FOR UPDATE .. SKIP LOCKED. If it indeed does, please indicate \
                     so in the JdbcCustomization."
                        .to_owned(),
                ))
            }
        })
    }

    fn remove<'a>(&'a self, execution: &'a Execution) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let statement = Statement::new(format!(
                "delete from {} where task_name = ? and task_instance = ? and version = ?",
                self.table_name
            ))
            .values([
                Value::Text(execution.task_name().to_owned()),
                Value::Text(execution.id().to_owned()),
                Value::BigInt(execution.version),
            ]);
            let removed = self.run(statement).await?;
            if removed != 1 {
                return Err(Error::execution(
                    format!(
                        "Expected one execution to be removed, but removed {removed}. Indicates a \
                         bug."
                    ),
                    execution.task_name(),
                    execution.id(),
                    execution.version,
                ));
            }
            Ok(())
        })
    }

    fn reschedule<'a>(
        &'a self,
        execution: &'a Execution,
        update: RescheduleUpdate<Vec<u8>>,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let mut execution_update = ExecutionUpdate::for_execution(execution)
                .picked(false)
                .picked_by(None)
                .last_heartbeat(None)
                .execution_time(update.execution_time);
            if let Some(last_success) = update.last_success {
                execution_update = execution_update.last_success(last_success.value);
            }
            if let Some(last_failure) = update.last_failure {
                execution_update = execution_update.last_failure(last_failure.value);
            }
            if let Some(consecutive_failures) = update.consecutive_failures {
                execution_update =
                    execution_update.consecutive_failures(consecutive_failures.value);
            }
            if let Some(data) = update.data {
                execution_update = execution_update.task_data(data.value);
            }
            let mut lent = self.data_source.connection().await?;
            execution_update
                .update_single(lent.get(), &self.table_name)
                .await?;
            Ok(true)
        })
    }

    fn pick<'a>(
        &'a self,
        execution: &'a Execution,
        time_picked: Instant,
    ) -> BoxFuture<'a, Result<Option<Execution>, Error>> {
        Box::pin(async move {
            let statement = Statement::new(format!(
                "update {} set picked = ?, picked_by = ?, last_heartbeat = ?, version = version + 1 \
                 where picked = ? and task_name = ? and task_instance = ? and version = ?",
                self.table_name
            ))
            .values([
                Value::Bool(true),
                Value::Text(self.picked_by.clone()),
                Value::Instant(time_picked),
                Value::Bool(false),
                Value::Text(execution.task_name().to_owned()),
                Value::Text(execution.id().to_owned()),
                Value::BigInt(execution.version),
            ]);
            match self.run(statement).await? {
                0 => {
                    tracing::trace!(
                        "Failed to pick execution. It must have been picked by another scheduler. \
                         {}",
                        execution
                    );
                    Ok(None)
                }
                1 => match self
                    .get_execution(execution.task_name(), execution.id())
                    .await?
                {
                    None => Err(Error::illegal_state(
                        "Unable to find picked execution. Must have been deleted by another \
                         thread. Indicates a bug.",
                    )),
                    Some(picked) if !picked.picked => Err(Error::illegal_state(format!(
                        "Picked execution does not have expected state in database: {picked}"
                    ))),
                    Some(picked) => Ok(Some(picked)),
                },
                _ => Err(Error::illegal_state(format!(
                    "Updated multiple rows when picking single execution. Should never happen \
                     since name and id is primary key. Execution: {execution}"
                ))),
            }
        })
    }

    fn unpick_picked_batch<'a>(
        &'a self,
        picked_executions: &'a [Execution],
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            if picked_executions.is_empty() {
                return Ok(());
            }
            let mut lent = self.data_source.connection().await?;
            let mut unpicked = Vec::new();
            let mut not_unpicked = Vec::new();
            for execution in picked_executions {
                let statement = Statement::new(format!(
                    "update {} set picked = ?, picked_by = ?, version = version + 1 where picked = \
                     ? and version = ? and task_name = ? and task_instance = ?",
                    self.table_name
                ))
                .values([
                    Value::Bool(false),
                    Value::NullableText(None),
                    Value::Bool(true),
                    Value::BigInt(execution.version),
                    Value::Text(execution.task_name().to_owned()),
                    Value::Text(execution.id().to_owned()),
                ]);
                let updated = execute(lent.get(), statement)
                    .await
                    .map_err(database_error)?;
                if updated == 1 {
                    unpicked.push(execution);
                } else {
                    not_unpicked.push(execution);
                }
            }
            if not_unpicked.is_empty() {
                tracing::debug!("Successfully unpicked tasks: {}", java_fmt::list(&unpicked));
            } else {
                tracing::error!(
                    "Error while unpicking tasks batch. Failed to unpick: {}, successfully \
                     unpicked: {}",
                    java_fmt::list(&not_unpicked),
                    java_fmt::list(&unpicked)
                );
            }
            Ok(())
        })
    }

    fn get_dead_executions(
        &self,
        older_than: Instant,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
        Box::pin(async move {
            let unresolved = self.unresolved_filter();
            let and_condition = unresolved.as_ref().map_or(String::new(), |filter| {
                format!("and {}", filter.query_part())
            });
            let statement = Statement::new(format!(
                "select * from {} where picked = ? and last_heartbeat <= ? {and_condition} order by \
                 last_heartbeat asc",
                self.table_name
            ))
            .values([Value::Bool(true), Value::Instant(older_than)])
            .values(unresolved.iter().flat_map(|filter| filter.values().to_vec()));
            let rows = self.query(statement).await?;
            Ok(self.to_executions(rows, false, true))
        })
    }

    fn update_heartbeat_with_retry<'a>(
        &'a self,
        execution: &'a Execution,
        new_heartbeat: Instant,
        tries: u32,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let mut tries = tries;
            loop {
                match self.update_heartbeat(execution, new_heartbeat).await {
                    Ok(updated) => return updated,
                    Err(error) if tries <= 1 => {
                        tracing::warn!("Failed to update heartbeat. No more retries. ({error})");
                        return false;
                    }
                    Err(error) => {
                        tracing::info!(
                            "Failed to update heartbeat. Remaining retries={}. ({error})",
                            tries - 1
                        );
                        tries -= 1;
                    }
                }
            }
        })
    }

    fn update_heartbeat<'a>(
        &'a self,
        execution: &'a Execution,
        heartbeat_time: Instant,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let statement = Statement::new(format!(
                "update {} set last_heartbeat = ? where task_name = ? and task_instance = ? and \
                 version = ?",
                self.table_name
            ))
            .values([
                Value::Instant(heartbeat_time),
                Value::Text(execution.task_name().to_owned()),
                Value::Text(execution.id().to_owned()),
                Value::BigInt(execution.version),
            ]);
            match self.run(statement).await? {
                0 => {
                    // A race: a completion handler can move the execution just before its
                    // heartbeat is written.
                    tracing::debug!(
                        "Did not update heartbeat. Execution must have been removed or \
                         rescheduled(i.e. CompletionHandler ran and finished just before \
                         heartbeat-update). This is a race-condition that may occur, but is very \
                         unlikely. task-instance={}",
                        execution.task_instance
                    );
                    Ok(false)
                }
                1 => {
                    tracing::debug!("Updated heartbeat for execution: {}", execution);
                    Ok(true)
                }
                _ => {
                    tracing::error!(
                        "Updated multiple rows updating heartbeat for execution. Should never \
                         happen since name and id is primary key. Execution: {}",
                        execution
                    );
                    Ok(true)
                }
            }
        })
    }

    fn get_executions_failing_longer_than(
        &self,
        interval: Duration,
    ) -> BoxFuture<'_, Result<Vec<Execution>, Error>> {
        Box::pin(async move {
            let interval = chrono::TimeDelta::from_std(interval)
                .map_err(|_| Error::illegal_argument("the interval is too long"))?;
            let unresolved = self.unresolved_filter();
            let and_condition = unresolved.as_ref().map_or(String::new(), |filter| {
                format!("and {}", filter.query_part())
            });
            let statement = Statement::new(format!(
                "select * from {} where     consecutive_failures > 0     and (last_success is null \
                 or last_success < ?) {and_condition}",
                self.table_name
            ))
            .value(Value::Instant(self.clock.now() - interval))
            .values(
                unresolved
                    .iter()
                    .flat_map(|filter| filter.values().to_vec()),
            );
            let rows = self.query(statement).await?;
            Ok(self.to_executions(rows, false, false))
        })
    }

    fn get_execution<'a>(
        &'a self,
        task_name: &'a str,
        task_instance_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Execution>, Error>> {
        Box::pin(async move {
            let statement = Statement::new(format!(
                "select * from {} where task_name = ? and task_instance = ?",
                self.table_name
            ))
            .values([
                Value::Text(task_name.to_owned()),
                Value::Text(task_instance_id.to_owned()),
            ]);
            let rows = self.query(statement).await?;
            let mut executions = self.to_executions(rows, true, false);
            if executions.len() > 1 {
                return Err(Error::task_instance(
                    "Found more than one matching execution for task name/id combination.",
                    task_name,
                    task_instance_id,
                    None,
                ));
            }
            Ok(executions.pop())
        })
    }

    fn remove_executions<'a>(&'a self, task_name: &'a str) -> BoxFuture<'a, Result<usize, Error>> {
        Box::pin(async move {
            let statement = Statement::new(format!(
                "delete from {} where task_name = ?",
                self.table_name
            ))
            .value(Value::Text(task_name.to_owned()));
            self.run(statement).await
        })
    }

    fn verify_supports_lock_and_fetch(&self) -> Result<(), Error> {
        if self.customization.supports_lock_and_fetch() {
            Ok(())
        } else {
            Err(Error::illegal_argument(format!(
                "Database using jdbc-customization '{}' does not support lock-and-fetch polling \
                 (i.e. Select-for-update)",
                self.customization.name()
            )))
        }
    }
}

/// A `count(*)`, never negative.
fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

impl std::fmt::Debug for JdbcTaskRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JdbcTaskRepository")
            .field("customization", &self.customization.name())
            .field("table_name", &self.table_name)
            .field("picked_by", &self.picked_by)
            .field("order_by_priority", &self.order_by_priority)
            .finish()
    }
}

/// How a [`JdbcTaskRepository`] is set up.
pub struct JdbcTaskRepositoryBuilder {
    data_source: Arc<dyn DataSource>,
    task_resolver: Arc<TaskResolver>,
    scheduler_name: String,
    customization: Option<JdbcCustomization>,
    table_name: String,
    order_by_priority: bool,
    clock: Arc<dyn Clock>,
}

impl JdbcTaskRepositoryBuilder {
    /// The database's differences; unset, they are asked of the database when built (Java's
    /// `AutodetectJdbcCustomization`).
    pub fn customization(mut self, customization: JdbcCustomization) -> Self {
        self.customization = Some(customization);
        self
    }

    /// The table, [`JdbcTaskRepository::DEFAULT_TABLE_NAME`] unless set; checked when built.
    pub fn table_name(mut self, table_name: impl Into<String>) -> Self {
        self.table_name = table_name.into();
        self
    }

    /// Due executions by priority (highest first), then by time.
    pub fn order_by_priority(mut self, order_by_priority: bool) -> Self {
        self.order_by_priority = order_by_priority;
        self
    }

    /// The clock for the times the repository reads itself (the generic claim's heartbeat, the
    /// failing executions' boundary).
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The repository. Refuses a table name that is not a plain identifier (perhaps with a
    /// schema).
    pub async fn build(self) -> Result<JdbcTaskRepository, Error> {
        if !is_table_name(&self.table_name) {
            return Err(Error::illegal_argument(format!(
                "'{}' is not a table name: letters, digits and '_', perhaps with a schema \
                 ('schema.table')",
                self.table_name
            )));
        }
        let customization = match self.customization {
            Some(customization) => customization,
            None => JdbcCustomization::autodetect(&*self.data_source).await?,
        };
        Ok(JdbcTaskRepository {
            data_source: self.data_source,
            customization,
            table_name: self.table_name,
            task_resolver: self.task_resolver,
            picked_by: self.scheduler_name.chars().take(PICKED_BY_MAX).collect(),
            order_by_priority: self.order_by_priority,
            clock: self.clock,
        })
    }
}
