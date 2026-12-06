//! The repository on real databases: PostgreSQL 17, MySQL 8.4, the current MySQL (26.7) and
//! MariaDB 11.8, each in a container (Docker must be running). One test per database runs every
//! case against it, each case on a table of its own, and reports all the failing cases together.
//! `DB_SCHEDULER_CASE=<name>` runs one case only.
//!
//! The cases are Java's `JdbcTaskRepositoryTest`, `ExecutionUpdateTest`,
//! `JdbcTaskRepositoryExceptionsTest`, `CustomTableNameTest`, the repository half of
//! `CompatibilityTest` and `MssqlCompatibilityTest`'s odd-length data, then the port's own.

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeDelta, TimeZone, Utc};
use diesel_async::SimpleAsyncConnection;
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, join_all};
use serde::Serialize;
use serde::de::DeserializeOwned;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

use super::*;
use crate::SettableClock;
use crate::event::tests::RecordingListener;
use crate::event::{SchedulerEventType, SchedulerListener, SchedulerListeners};
use crate::repository::{ExecutionTimeAndId, get_execution_of};
use crate::serializer::{JsonSerializer, Serializer};
use crate::task::helper::Tasks;
use crate::task::{AnyTask, TaskResult};
use crate::test_support::Logs;

const ONE_TIME: &str = "OneTime";
const ALTERNATIVE_ONE_TIME: &str = "AlternativeOneTime";
const ONE_TIME_WITH_DATA: &str = "OneTimeWithData";
const UNKNOWN_ONE_TIME: &str = "UnknownOneTime";
const UNKNOWN_SECOND_ONE_TIME: &str = "UnknownAlternativeOneTime";
const SCHEDULER_NAME: &str = "scheduler1";
const POLLING_LIMIT: usize = 10_000;

#[tokio::test]
async fn on_postgresql() {
    run_all(Server::Postgresql).await;
}

#[tokio::test]
async fn on_mysql_8_4() {
    run_all(Server::Mysql84).await;
}

#[tokio::test]
async fn on_the_current_mysql() {
    run_all(Server::MysqlCurrent).await;
}

#[tokio::test]
async fn on_mariadb() {
    run_all(Server::Mariadb).await;
}

// ---------------------------------------------------------------- the servers and the cases

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Server {
    Postgresql,
    Mysql84,
    MysqlCurrent,
    Mariadb,
}

/// A database server in a container; the container stops when this is dropped.
struct Db {
    database: Database,
    url: String,
    _container: Box<dyn Any + Send + Sync>,
}

/// The image tag, unless the environment names another (`DB_SCHEDULER_<NAME>_TAG`).
fn tag(variable: &str, default: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| default.to_owned())
}

async fn start(server: Server) -> Db {
    match server {
        Server::Postgresql => {
            let container = Postgres::default()
                .with_tag(tag("DB_SCHEDULER_POSTGRES_TAG", "17-alpine"))
                .start()
                .await
                .expect("PostgreSQL starts");
            let port = container.get_host_port_ipv4(5432).await.expect("a port");
            Db {
                database: Database::Postgresql,
                url: format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres"),
                _container: Box::new(container),
            }
        }
        Server::Mysql84 | Server::MysqlCurrent => {
            let image_tag = if server == Server::Mysql84 {
                tag("DB_SCHEDULER_MYSQL_TAG", "8.4")
            } else {
                tag("DB_SCHEDULER_MYSQL_CURRENT_TAG", "26.7")
            };
            let container = Mysql::default()
                .with_tag(image_tag)
                .start()
                .await
                .expect("MySQL starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Db {
                database: Database::Mysql,
                url: format!("mysql://root@127.0.0.1:{port}/test"),
                _container: Box::new(container),
            }
        }
        Server::Mariadb => {
            let container = Mariadb::default()
                .with_tag(tag("DB_SCHEDULER_MARIADB_TAG", "11.8"))
                .start()
                .await
                .expect("MariaDB starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Db {
                database: Database::Mariadb,
                url: format!("mariadb://root@127.0.0.1:{port}/test"),
                _container: Box::new(container),
            }
        }
    }
}

/// What a case gets: the database, a pool, and a table of its own (already created).
#[derive(Clone)]
struct Ctx {
    server: Server,
    database: Database,
    url: String,
    data_source: Arc<PooledDataSource>,
    table: String,
}

type Case = fn(Ctx) -> BoxFuture<'static, ()>;

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        vec![$((stringify!($name), (|ctx| Box::pin($name(ctx))) as Case)),*]
    };
}

fn all_cases() -> Vec<(&'static str, Case)> {
    cases![
        // Java's JdbcTaskRepositoryTest
        create_if_not_exists,
        create_batch,
        create_batch_fails_if_any_execution_already_exists_and_writes_none,
        replace,
        get_due_should_only_include_due_executions,
        get_due_should_honor_max_results_limit,
        get_due_should_be_sorted,
        get_due_should_be_sorted_by_priority_when_enabled,
        get_due_should_not_include_previously_unresolved,
        picked_executions_should_not_be_returned_as_due,
        picked_execution_should_have_information_about_which_scheduler_processes_it,
        should_not_be_able_to_pick_execution_that_has_been_rescheduled,
        reschedule_should_move_execution_in_time,
        reschedule_should_persist_consecutive_failures,
        reschedule_should_update_data_if_specified,
        get_failing_executions,
        get_failing_executions_should_not_return_previously_failed_but_currently_successful,
        get_scheduled_executions,
        summary_by_task_name,
        get_scheduled_by_task_name,
        get_dead_executions_should_not_include_previously_unresolved,
        get_scheduled_executions_should_work_with_unresolved,
        lock_and_get_due_should_pick_due,
        lock_and_get_due_should_not_include_previously_unresolved,
        lock_and_fetch_generic_happy,
        should_release_unresolved_tasks,
        unpick_picked_batch_should_log_if_one_of_the_executions_is_not_picked,
        unpick_picked_batch_should_handle_an_empty_list,
        unpick_picked_batch_should_not_fail_when_the_executions_are_not_in_the_database,
        // Java's ExecutionUpdateTest
        execution_update_writes_each_column,
        // Java's JdbcTaskRepositoryExceptionsTest
        create_if_not_exists_fails_when_the_insert_fails_and_no_row_is_there,
        get_execution_refuses_more_than_one_row,
        remove_refuses_a_count_other_than_one,
        reschedule_refuses_a_count_other_than_one,
        // Java's CustomTableNameTest
        a_table_in_another_schema,
        // Java's CompatibilityTest (the repository half) and MssqlCompatibilityTest
        compatibility_without_data,
        compatibility_with_data,
        limit_before_after,
        // Java's ScrollingPostgresTest (on the repository; the client comes with layer 8)
        scrolling_through_one_task_s_executions,
        summary_by_task,
        select_for_update_compatibility,
        due_order_with_priority,
        due_order_without_priority,
        lock_and_get_due_order_with_priority,
        lock_and_get_due_order_without_priority,
        timestamps_in_the_far_future,
        the_session_time_zone_moves_no_instant,
        compatibility_set_data,
        data_of_odd_length_round_trips,
        // the port's own
        instants_keep_their_microseconds,
        a_timestamp_schema_works_too,
        autodetect_finds_the_database,
        a_priority_outside_smallint_is_refused,
        picked_by_is_cut_to_fifty_characters,
        a_table_name_that_is_not_an_identifier_is_refused,
        concurrent_schedulers_pick_each_execution_once,
        concurrent_schedulers_lock_and_fetch_each_execution_once,
        a_batch_larger_than_one_statement_is_written_whole,
        reschedule_releases_the_claim_and_can_clear_data_and_failures,
        replace_writes_the_new_instance_s_priority,
        get_execution_finds_an_unknown_task_s_row_without_remembering_it,
        remove_executions_returns_how_many,
        verify_supports_lock_and_fetch_per_database,
        a_heartbeat_finds_its_row_even_when_the_time_is_unchanged,
        a_heartbeat_after_the_execution_moved_on_is_refused,
        a_heartbeat_is_retried_then_given_up,
        the_pool_replaces_a_connection_the_server_closed,
        paging_through_executions_that_share_a_time_goes_by_id,
    ]
}

async fn run_all(server: Server) {
    let only = std::env::var("DB_SCHEDULER_CASE").ok();
    let db = start(server).await;
    let data_source = Arc::new(PooledDataSource::connect(&db.url, 8).await.expect("a pool"));
    let cases = all_cases();
    let total = cases.len();
    let mut failures = Vec::new();
    let mut ran = 0;
    for (index, (name, case)) in cases.into_iter().enumerate() {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        ran += 1;
        let ctx = Ctx {
            server,
            database: db.database,
            url: db.url.clone(),
            data_source: data_source.clone(),
            table: format!("t{index}"),
        };
        let outcome = AssertUnwindSafe(async move {
            ctx.create_table().await;
            case(ctx).await;
        })
        .catch_unwind()
        .await;
        if let Err(panic) = outcome {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default();
            failures.push(format!("{name}: {message}"));
        }
    }
    assert!(ran > 0, "no case is named {only:?}");
    eprintln!("{ran} of {total} cases ran on {server:?}");
    assert!(
        failures.is_empty(),
        "{} of {ran} cases failed on {server:?}:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

impl Ctx {
    /// Runs SQL as it is (several statements are fine).
    async fn sql(&self, sql: &str) {
        let mut lent = self.data_source.connection().await.expect("a connection");
        let result = match lent.get() {
            DbConnection::Postgresql(c) => c.batch_execute(sql).await,
            DbConnection::Mysql(c) => c.batch_execute(sql).await,
            DbConnection::Mariadb(c) => c.batch_execute(sql).await,
        };
        result.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    async fn create_table_named(&self, table: &str) {
        for statement in schema::statements(self.database, table).unwrap() {
            self.sql(&statement).await;
        }
    }

    async fn create_table(&self) {
        self.create_table_named(&self.table).await;
    }

    fn supports_lock_and_fetch(&self) -> bool {
        self.database != Database::Mariadb
    }

    fn customization(&self) -> JdbcCustomization {
        match self.server {
            Server::Postgresql => JdbcCustomization::POSTGRESQL,
            Server::Mysql84 | Server::MysqlCurrent => JdbcCustomization::MySql8,
            Server::Mariadb => JdbcCustomization::MariaDb,
        }
    }

    fn builder(&self, resolver: Arc<TaskResolver>) -> JdbcTaskRepositoryBuilder {
        JdbcTaskRepository::builder(self.data_source.clone(), resolver, SCHEDULER_NAME)
            .table_name(&self.table)
            .customization(self.customization())
    }

    async fn repository(
        &self,
        resolver: Arc<TaskResolver>,
        order_by_priority: bool,
    ) -> JdbcTaskRepository {
        self.builder(resolver)
            .order_by_priority(order_by_priority)
            .build()
            .await
            .unwrap()
    }
}

// ---------------------------------------------------------------- fixtures

/// 2026-03-01T12:00:00.123456Z: a time with microseconds, which every column keeps.
fn now() -> Instant {
    Utc.with_ymd_and_hms(2026, 3, 1, 12, 0, 0).unwrap() + TimeDelta::microseconds(123_456)
}

fn task(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Ok(()) }))
}

fn data_task(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time_with_data::<i32>(name).execute(|_, _| async { TaskResult::Ok(()) }))
}

fn resolver(
    listener: &Arc<RecordingListener>,
    clock: &Arc<SettableClock>,
    tasks: Vec<AnyTask>,
) -> Arc<TaskResolver> {
    let listeners: Vec<Arc<dyn SchedulerListener>> = vec![listener.clone()];
    Arc::new(TaskResolver::new(SchedulerListeners::new(listeners), clock.clone(), tasks).unwrap())
}

/// Java's `setUp`: the tasks `OneTime`, `OneTimeWithData` and `AlternativeOneTime` known.
struct Fixture {
    listener: Arc<RecordingListener>,
    clock: Arc<SettableClock>,
    resolver: Arc<TaskResolver>,
    repository: JdbcTaskRepository,
}

async fn fixture(ctx: &Ctx) -> Fixture {
    let listener = Arc::new(RecordingListener::default());
    let clock = Arc::new(SettableClock::at(now()));
    let resolver = resolver(
        &listener,
        &clock,
        vec![
            task(ONE_TIME),
            data_task(ONE_TIME_WITH_DATA),
            task(ALTERNATIVE_ONE_TIME),
        ],
    );
    let repository = ctx
        .builder(resolver.clone())
        .clock(clock.clone())
        .build()
        .await
        .unwrap();
    Fixture {
        listener,
        clock,
        resolver,
        repository,
    }
}

fn json<T: Serialize>(value: &T) -> TaskData {
    let serializer: &dyn Serializer = &JsonSerializer;
    serializer.serialize_data(value).unwrap()
}

fn read<T: DeserializeOwned>(execution: &Execution) -> T {
    let serializer: &dyn Serializer = &JsonSerializer;
    serializer
        .deserialize_data(execution.task_instance.data().as_deref())
        .unwrap()
}

fn scheduled(task: &str, id: &str, time: Instant) -> ScheduledTaskInstance<TaskData> {
    ScheduledTaskInstance::new(TaskInstance::new(task, id, None), time)
}

fn scheduled_with(
    task: &str,
    id: &str,
    data: TaskData,
    time: Instant,
) -> ScheduledTaskInstance<TaskData> {
    ScheduledTaskInstance::new(TaskInstance::new(task, id, data), time)
}

fn scheduled_at_priority(
    task: &str,
    id: &str,
    priority: i32,
    time: Instant,
) -> ScheduledTaskInstance<TaskData> {
    ScheduledTaskInstance::new(TaskInstance::with_priority(task, id, None, priority), time)
}

/// Java's `reschedule(execution, next, lastSuccess, lastFailure, consecutiveFailures)`.
fn moved(
    next: Instant,
    last_success: Option<Instant>,
    last_failure: Option<Instant>,
    consecutive_failures: i32,
) -> RescheduleUpdate<Vec<u8>> {
    RescheduleUpdate::to_execution_time(next)
        .last_success(last_success)
        .last_failure(last_failure)
        .consecutive_failures(consecutive_failures)
        .build()
}

async fn get(repository: &JdbcTaskRepository, task: &str, id: &str) -> Execution {
    repository
        .get_execution(task, id)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no execution {task}/{id}"))
}

async fn create(
    repository: &JdbcTaskRepository,
    instance: ScheduledTaskInstance<TaskData>,
) -> Execution {
    let (task, id) = (instance.task_name().to_owned(), instance.id().to_owned());
    assert!(repository.create_if_not_exists(instance).await.unwrap());
    get(repository, &task, &id).await
}

fn ids(executions: &[Execution]) -> Vec<&str> {
    executions.iter().map(|e| e.task_instance.id()).collect()
}

async fn single_due(repository: &JdbcTaskRepository) -> Execution {
    let due = repository.get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(due.len(), 1, "{due:?}");
    due.into_iter().next().unwrap()
}

// ---------------------------------------------------------------- Java's JdbcTaskRepositoryTest

async fn create_if_not_exists(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    assert!(
        r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
            .await
            .unwrap()
    );
    assert!(
        !r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
            .await
            .unwrap()
    );
    assert!(
        r.create_if_not_exists(scheduled(ONE_TIME, "id2", now()))
            .await
            .unwrap()
    );
    assert!(
        logs.text()
            .contains("Execution not created, it already exists. Due: 2026-03-01T12:00:00.123456Z")
    );
}

async fn create_batch(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_batch(vec![
        scheduled(ONE_TIME, "id1", now()),
        scheduled(ONE_TIME, "id2", now()),
    ])
    .await
    .unwrap();
    assert!(r.get_execution(ONE_TIME, "id1").await.unwrap().is_some());
    assert!(r.get_execution(ONE_TIME, "id2").await.unwrap().is_some());
    r.create_batch(vec![]).await.unwrap();
}

async fn create_batch_fails_if_any_execution_already_exists_and_writes_none(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id2", now()))
        .await
        .unwrap();
    let failed = r
        .create_batch(vec![
            scheduled(ONE_TIME, "id1", now()),
            scheduled(ONE_TIME, "id2", now()),
        ])
        .await;
    match failed {
        Err(Error::FailedToScheduleBatch { message, cause }) => {
            assert_eq!(message, "Failed to create all executions.");
            assert!(cause.is_some());
        }
        other => panic!("expected a failed batch, got {other:?}"),
    }
    // one statement, in one transaction: none of the batch was written
    assert!(r.get_execution(ONE_TIME, "id1").await.unwrap().is_none());
}

async fn replace(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let scheduled1 = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", json(&1), now()),
    )
    .await;
    assert_eq!(read::<i32>(&scheduled1), 1);
    let later = now() + TimeDelta::hours(1);
    let time = r
        .replace(
            &scheduled1,
            scheduled_with(ONE_TIME_WITH_DATA, "id2", json(&2), later),
        )
        .await
        .unwrap();
    assert_eq!(time, later);
    let replaced = get(r, ONE_TIME_WITH_DATA, "id2").await;
    assert_eq!(read::<i32>(&replaced), 2);
    assert_eq!(replaced.task_instance.id(), "id2");
    assert_eq!((replaced.execution_time, replaced.version), (later, 1));
    // the row itself became the new instance
    assert!(
        r.get_execution(ONE_TIME_WITH_DATA, "id1")
            .await
            .unwrap()
            .is_none()
    );
    // a second replace of the old version finds nothing
    let failed = r
        .replace(&scheduled1, scheduled(ONE_TIME_WITH_DATA, "id3", later))
        .await;
    let message = failed.unwrap_err().to_string();
    assert!(
        message.starts_with(
            "Failed to replace execution, found none matching Execution: task=OneTimeWithData, \
             id=id1"
        ),
        "{message}"
    );
}

async fn get_due_should_only_include_due_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    assert_eq!(r.get_due(now(), POLLING_LIMIT).await.unwrap().len(), 1);
    let a_second_before = now() - TimeDelta::seconds(1);
    assert!(
        r.get_due(a_second_before, POLLING_LIMIT)
            .await
            .unwrap()
            .is_empty()
    );
    // due at the very microsecond
    let a_microsecond_before = now() - TimeDelta::microseconds(1);
    assert!(
        r.get_due(a_microsecond_before, POLLING_LIMIT)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn get_due_should_honor_max_results_limit(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    for id in ["id1", "id2"] {
        r.create_if_not_exists(scheduled(ONE_TIME, id, now()))
            .await
            .unwrap();
    }
    assert_eq!(r.get_due(now(), 1).await.unwrap().len(), 1);
    assert_eq!(r.get_due(now(), 2).await.unwrap().len(), 2);
}

async fn get_due_should_be_sorted(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    // distinct times, in no order (7919 is prime to 10000)
    let instances = (0..100)
        .map(|i| {
            let seconds = (i * 7919) % 10_000;
            scheduled(
                ONE_TIME,
                &format!("id{i}"),
                now() - TimeDelta::seconds(seconds),
            )
        })
        .collect();
    r.create_batch(instances).await.unwrap();
    let due = r.get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(due.len(), 100);
    let mut sorted = due.clone();
    sorted.sort_by_key(|e| e.execution_time);
    assert_eq!(due, sorted);
}

async fn get_due_should_be_sorted_by_priority_when_enabled(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let with_priority = ctx.repository(fx.resolver.clone(), true).await;
    for (id, priority, days) in [("id1", 1, 1), ("id2", 10, 2), ("id3", 5, 3)] {
        with_priority
            .create_if_not_exists(scheduled_at_priority(
                ONE_TIME,
                id,
                priority,
                now() - TimeDelta::days(days),
            ))
            .await
            .unwrap();
    }
    let by_priority = with_priority.get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(ids(&by_priority), ["id2", "id3", "id1"]);
    assert_eq!(by_priority[0].task_instance.priority(), 10);
    // the default repository orders by time only
    let by_time = fx.repository.get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(ids(&by_time), ["id3", "id2", "id1"]);
}

async fn get_due_should_not_include_previously_unresolved(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let unresolved_events = || fx.listener.count(SchedulerEventType::UnresolvedTask);
    assert!(fx.resolver.unresolved().is_empty());
    r.create_if_not_exists(scheduled("unresolved1", "id", now()))
        .await
        .unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(fx.resolver.unresolved().len(), 1);
    assert_eq!(unresolved_events(), 1);
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(fx.resolver.unresolved().len(), 1);
    assert_eq!(
        unresolved_events(),
        1,
        "Execution should not have been in the result"
    );
    r.create_if_not_exists(scheduled("unresolved2", "id", now()))
        .await
        .unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(
        (fx.resolver.unresolved().len(), unresolved_events()),
        (2, 2)
    );
    r.create_if_not_exists(scheduled("unresolved3", "id", now()))
        .await
        .unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(
        (fx.resolver.unresolved().len(), unresolved_events()),
        (3, 3)
    );
}

async fn picked_executions_should_not_be_returned_as_due(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let due = single_due(r).await;
    r.pick(&due, now()).await.unwrap().unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
}

async fn picked_execution_should_have_information_about_which_scheduler_processes_it(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let due = single_due(r).await;
    let returned = r.pick(&due, now()).await.unwrap().unwrap();
    let picked = get(r, ONE_TIME, "id1").await;
    assert!(picked.picked);
    assert_eq!(picked.picked_by.as_deref(), Some(SCHEDULER_NAME));
    assert_eq!(picked.last_heartbeat, Some(now()));
    assert_eq!(picked.version, due.version + 1);
    assert_eq!(
        (returned.picked, returned.version, returned.last_heartbeat),
        (true, picked.version, picked.last_heartbeat)
    );
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
}

async fn should_not_be_able_to_pick_execution_that_has_been_rescheduled(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let execution = single_due(r).await;
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    r.reschedule(
        &picked,
        moved(now() + TimeDelta::seconds(1), Some(now()), None, 0),
    )
    .await
    .unwrap();
    assert!(r.pick(&picked, now()).await.unwrap().is_none());
    // nor the execution as first read
    assert!(r.pick(&execution, now()).await.unwrap().is_none());
}

async fn reschedule_should_move_execution_in_time(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let execution = single_due(r).await;
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    let next = now() + TimeDelta::minutes(1);
    assert!(
        r.reschedule(&picked, moved(next, Some(now()), None, 0))
            .await
            .unwrap()
    );
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(r.get_due(next, POLLING_LIMIT).await.unwrap().len(), 1);
    let rescheduled = get(r, ONE_TIME, "id1").await;
    assert!(!rescheduled.picked);
    assert_eq!(rescheduled.picked_by, None);
    assert_eq!(rescheduled.execution_time, next);
}

async fn reschedule_should_persist_consecutive_failures(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let picked = r.pick(&single_due(r).await, now()).await.unwrap().unwrap();
    let next = now() + TimeDelta::minutes(1);
    r.reschedule(
        &picked,
        moved(next, Some(now() - TimeDelta::seconds(1)), Some(now()), 1),
    )
    .await
    .unwrap();
    let rescheduled = get(r, ONE_TIME, "id1").await;
    assert_eq!(rescheduled.consecutive_failures, 1);
    assert_eq!(rescheduled.last_failure, Some(now()));
    assert_eq!(
        rescheduled.last_success,
        Some(now() - TimeDelta::seconds(1))
    );
}

async fn reschedule_should_update_data_if_specified(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let created = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", json(&1), now()),
    )
    .await;
    assert_eq!(read::<i32>(&created), 1);
    let next = now() + TimeDelta::minutes(1);
    let update = RescheduleUpdate::to_execution_time(next)
        .data(json(&2))
        .last_success(now())
        .last_failure(None)
        .consecutive_failures(0)
        .build();
    r.reschedule(&created, update).await.unwrap();
    assert_eq!(read::<i32>(&get(r, ONE_TIME_WITH_DATA, "id1").await), 2);
}

async fn get_failing_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let failing = |interval: Duration| r.get_executions_failing_longer_than(interval);
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    assert_eq!(r.get_due(now(), POLLING_LIMIT).await.unwrap().len(), 1);
    assert!(failing(Duration::ZERO).await.unwrap().is_empty());
    r.reschedule(&single_due(r).await, moved(now(), Some(now()), None, 0))
        .await
        .unwrap();
    assert!(failing(Duration::ZERO).await.unwrap().is_empty());
    r.reschedule(&single_due(r).await, moved(now(), None, Some(now()), 1))
        .await
        .unwrap();
    assert_eq!(failing(Duration::ZERO).await.unwrap().len(), 1);
    assert_eq!(failing(Duration::from_secs(60)).await.unwrap().len(), 1);
    assert_eq!(failing(Duration::from_secs(86_400)).await.unwrap().len(), 1);
    let a_minute_ago = now() - TimeDelta::minutes(1);
    r.reschedule(
        &single_due(r).await,
        moved(now(), Some(a_minute_ago), Some(now()), 1),
    )
    .await
    .unwrap();
    assert_eq!(failing(Duration::ZERO).await.unwrap().len(), 1);
    assert_eq!(failing(Duration::from_secs(1)).await.unwrap().len(), 1);
    assert!(failing(Duration::from_secs(3600)).await.unwrap().is_empty());
    // the boundary is the repository's clock
    fx.clock.tick(Duration::from_secs(7200));
    assert_eq!(failing(Duration::from_secs(3600)).await.unwrap().len(), 1);
}

async fn get_failing_executions_should_not_return_previously_failed_but_currently_successful(
    ctx: Ctx,
) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let third = now();
    let second = third - TimeDelta::minutes(1);
    let first = second - TimeDelta::minutes(1);
    let failing = |interval: Duration| r.get_executions_failing_longer_than(interval);
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", first))
        .await
        .unwrap();
    assert!(failing(Duration::ZERO).await.unwrap().is_empty());
    // a success
    r.reschedule(&single_due(r).await, moved(first, Some(first), None, 0))
        .await
        .unwrap();
    assert!(failing(Duration::ZERO).await.unwrap().is_empty());
    // a failure
    r.reschedule(
        &single_due(r).await,
        moved(first, Some(first), Some(second), 1),
    )
    .await
    .unwrap();
    assert_eq!(failing(Duration::ZERO).await.unwrap().len(), 1);
    assert!(failing(Duration::from_secs(300)).await.unwrap().is_empty());
    // a success
    r.reschedule(
        &single_due(r).await,
        moved(first, Some(third), Some(second), 0),
    )
    .await
    .unwrap();
    assert!(failing(Duration::ZERO).await.unwrap().is_empty());
}

async fn get_scheduled_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let instances = (0..100)
        .map(|i| {
            scheduled(
                ONE_TIME,
                &format!("id{i}"),
                now() + TimeDelta::hours(i % 10),
            )
        })
        .collect();
    r.create_batch(instances).await.unwrap();
    let unpicked = ScheduledExecutionsFilter::all().with_picked(false);
    let before_pick = r.get_scheduled_executions(&unpicked).await.unwrap();
    assert_eq!(before_pick.len(), 100);
    r.pick(&before_pick[0], now()).await.unwrap().unwrap();
    assert_eq!(
        r.get_scheduled_executions(&unpicked).await.unwrap().len(),
        99
    );
    let all = ScheduledExecutionsFilter::all();
    assert_eq!(r.get_scheduled_executions(&all).await.unwrap().len(), 100);
    let picked = ScheduledExecutionsFilter::all().with_picked(true);
    assert_eq!(r.get_scheduled_executions(&picked).await.unwrap().len(), 1);
}

async fn summary_by_task_name(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let minutes = |m: i64| now() + TimeDelta::minutes(m);
    // OneTime: scheduled (after a success), running, failing, and running after failures
    let scheduled1 = create(r, scheduled(ONE_TIME, "scheduled", minutes(10))).await;
    r.reschedule(&scheduled1, moved(minutes(10), Some(minutes(-2)), None, 0))
        .await
        .unwrap();
    let running = create(r, scheduled(ONE_TIME, "running", minutes(5))).await;
    r.pick(&running, now()).await.unwrap().unwrap();
    let failing = create(r, scheduled(ONE_TIME, "failing", minutes(20))).await;
    r.reschedule(&failing, moved(minutes(20), None, Some(minutes(-1)), 3))
        .await
        .unwrap();
    let running_failing = create(r, scheduled(ONE_TIME, "running-failing", minutes(15))).await;
    r.reschedule(
        &running_failing,
        moved(minutes(15), None, Some(minutes(-3)), 2),
    )
    .await
    .unwrap();
    let running_failing = get(r, ONE_TIME, "running-failing").await;
    r.pick(&running_failing, now()).await.unwrap().unwrap();
    // OneTimeWithData: one scheduled execution
    create(r, scheduled(ONE_TIME_WITH_DATA, "only", minutes(30))).await;
    // an unknown task is summarized too: the grouping is by name only
    create(r, scheduled(UNKNOWN_ONE_TIME, "only", minutes(1))).await;

    let summaries = r.get_scheduled_executions_summary_by_task().await.unwrap();
    let names: Vec<&str> = summaries.iter().map(|s| s.task_name.as_str()).collect();
    assert_eq!(names, [ONE_TIME, ONE_TIME_WITH_DATA, UNKNOWN_ONE_TIME]);
    let one_time = &summaries[0];
    assert_eq!(
        (
            one_time.instance_count,
            one_time.running_count,
            one_time.failing_count,
            one_time.scheduled_count
        ),
        (4, 2, 1, 1)
    );
    assert_eq!(one_time.earliest_execution_time, minutes(5));
    assert_eq!(one_time.latest_last_success, Some(minutes(-2)));
    assert_eq!(one_time.latest_last_failure, Some(minutes(-1)));
    assert_eq!(one_time.max_consecutive_failures, 3);
    let with_data = &summaries[1];
    assert_eq!(
        (
            with_data.instance_count,
            with_data.running_count,
            with_data.failing_count,
            with_data.scheduled_count
        ),
        (1, 0, 0, 1)
    );
    assert_eq!(with_data.earliest_execution_time, minutes(30));
    assert_eq!(
        (with_data.latest_last_success, with_data.latest_last_failure),
        (None, None)
    );
    assert_eq!(with_data.max_consecutive_failures, 0);
    let unresolved = &summaries[2];
    assert_eq!(
        (unresolved.instance_count, unresolved.scheduled_count),
        (1, 1)
    );
}

async fn get_scheduled_by_task_name(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let execution1 = create(r, scheduled(ONE_TIME, "id1", now() + TimeDelta::hours(3))).await;
    create(r, scheduled(ONE_TIME, "id2", now() + TimeDelta::hours(7))).await;
    create(
        r,
        scheduled(ALTERNATIVE_ONE_TIME, "id3", now() + TimeDelta::hours(1)),
    )
    .await;
    r.pick(&execution1, now()).await.unwrap().unwrap();
    let all = ScheduledExecutionsFilter::all;
    let of = |filter: ScheduledExecutionsFilter, task: &'static str| async move {
        r.get_scheduled_executions_for_task(&filter, task)
            .await
            .unwrap()
    };
    assert_eq!(of(all().with_picked(true), ONE_TIME).await.len(), 1);
    assert_eq!(of(all().with_picked(false), ONE_TIME).await.len(), 1);
    assert_eq!(of(all(), ONE_TIME).await.len(), 2);
    assert_eq!(
        of(all().with_picked(false), ALTERNATIVE_ONE_TIME)
            .await
            .len(),
        1
    );
    assert!(
        of(all().with_picked(false), "non-existing")
            .await
            .is_empty()
    );
}

async fn get_dead_executions_should_not_include_previously_unresolved(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let time_died = now() - TimeDelta::days(5);
    // Java's createDeadExecution
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", time_died))
        .await
        .unwrap();
    let unpicked = ScheduledExecutionsFilter::only_resolved().with_picked(false);
    let due = r
        .get_scheduled_executions(&unpicked)
        .await
        .unwrap()
        .remove(0);
    let picked = r.pick(&due, time_died).await.unwrap().unwrap();
    assert!(r.update_heartbeat(&picked, time_died).await.unwrap());
    assert_eq!(r.get_dead_executions(time_died).await.unwrap().len(), 1);

    let missing_task = resolver(&fx.listener, &fx.clock, vec![]);
    let repository_missing_task = ctx.repository(missing_task.clone(), false).await;
    assert!(missing_task.unresolved().is_empty());
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 0);
    assert!(
        repository_missing_task
            .get_dead_executions(time_died)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(missing_task.unresolved().len(), 1);
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 1);
    assert!(
        repository_missing_task
            .get_dead_executions(time_died)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(missing_task.unresolved().len(), 1);
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 1);
}

async fn get_scheduled_executions_should_work_with_unresolved(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled("unresolved1", "id", now()))
        .await
        .unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    assert_eq!(fx.resolver.unresolved().len(), 1);
    let only_resolved = ScheduledExecutionsFilter::only_resolved();
    let all = ScheduledExecutionsFilter::all();
    assert!(
        r.get_scheduled_executions(&only_resolved)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        r.get_scheduled_executions_for_task(&only_resolved, "unresolved1")
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(r.get_scheduled_executions(&all).await.unwrap().len(), 1);
    assert_eq!(
        r.get_scheduled_executions_for_task(&all, "unresolved1")
            .await
            .unwrap()
            .len(),
        1
    );
}

/// MariaDB has no lock-and-fetch: the call is refused with Java's message.
fn assert_no_lock_and_fetch(result: Result<Vec<Execution>, Error>) {
    match result {
        Err(Error::UnsupportedOperation(message)) => {
            assert!(message.contains("does not support"), "{message}")
        }
        other => panic!("expected lock-and-fetch to be refused, got {other:?}"),
    }
}

async fn lock_and_get_due_should_pick_due(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(
        ONE_TIME,
        "future1",
        now() + TimeDelta::seconds(10),
    ))
    .await
    .unwrap();
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    if !ctx.supports_lock_and_fetch() {
        assert_no_lock_and_fetch(r.lock_and_get_due(now(), POLLING_LIMIT).await);
        return;
    }
    let picked = r.lock_and_get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(ids(&picked), ["id1"]);
    assert!(picked[0].picked);
    assert_eq!(picked[0].picked_by.as_deref(), Some(SCHEDULER_NAME));
    let stored = get(r, ONE_TIME, "id1").await;
    assert_eq!(picked[0], stored);
    assert_eq!(picked[0].version, stored.version);
    // the same execution cannot be picked twice
    assert!(
        r.lock_and_get_due(now(), POLLING_LIMIT)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(r.pick(&picked[0], now()).await.unwrap().is_none());
}

async fn lock_and_get_due_should_not_include_previously_unresolved(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    assert!(fx.resolver.unresolved().is_empty());
    r.create_if_not_exists(scheduled("unresolved1", "id", now()))
        .await
        .unwrap();
    if !ctx.supports_lock_and_fetch() {
        assert_no_lock_and_fetch(r.lock_and_get_due(now(), POLLING_LIMIT).await);
        return;
    }
    for _ in 0..2 {
        assert!(
            r.lock_and_get_due(now(), POLLING_LIMIT)
                .await
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(fx.resolver.unresolved().len(), 1);
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 1);
    // and it was given back, not left picked
    assert!(!get(r, "unresolved1", "id").await.picked);
}

async fn lock_and_fetch_generic_happy(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(
        ONE_TIME,
        "future1",
        now() + TimeDelta::seconds(10),
    ))
    .await
    .unwrap();
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    if !ctx.supports_lock_and_fetch() {
        assert_no_lock_and_fetch(r.lock_and_fetch_generic(now(), POLLING_LIMIT).await);
        return;
    }
    let picked = r
        .lock_and_fetch_generic(now(), POLLING_LIMIT)
        .await
        .unwrap();
    assert_eq!(ids(&picked), ["id1"]);
    // picked as the database holds it: the version moved on, the heartbeat is the clock's
    let stored = get(r, ONE_TIME, "id1").await;
    assert_eq!(
        (
            picked[0].version,
            picked[0].last_heartbeat,
            picked[0].picked_by.clone()
        ),
        (stored.version, stored.last_heartbeat, stored.picked_by)
    );
    assert_eq!(stored.last_heartbeat, Some(now()));
    assert!(
        r.lock_and_fetch_generic(now(), POLLING_LIMIT)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(r.pick(&picked[0], now()).await.unwrap().is_none());
}

async fn should_release_unresolved_tasks(ctx: Ctx) {
    #[derive(Clone, Copy, Debug)]
    enum Pick {
        GetDue,
        LockAndFetchGeneric,
        LockAndGetDue,
    }
    let picks: &[(Pick, bool)] = if ctx.supports_lock_and_fetch() {
        &[
            (Pick::GetDue, false),
            (Pick::LockAndFetchGeneric, true),
            (Pick::LockAndGetDue, true),
        ]
    } else {
        &[(Pick::GetDue, false)]
    };
    for (n, &(pick, picks_known)) in picks.iter().enumerate() {
        let table = format!("{}_{n}", ctx.table);
        ctx.create_table_named(&table).await;
        let listener = Arc::new(RecordingListener::default());
        let clock = Arc::new(SettableClock::at(now()));
        let resolver = resolver(&listener, &clock, vec![task(ONE_TIME)]);
        let r = ctx
            .builder(resolver.clone())
            .table_name(&table)
            .clock(clock)
            .build()
            .await
            .unwrap();
        let instances = [
            (ONE_TIME, "knownTaskInstance"),
            (UNKNOWN_ONE_TIME, "unknownInstance1"),
            (UNKNOWN_ONE_TIME, "unknownInstance2"),
            (UNKNOWN_SECOND_ONE_TIME, "unknownAlternativeTaskInstance"),
        ];
        for (task_name, id) in instances {
            r.create_if_not_exists(scheduled(task_name, id, now()))
                .await
                .unwrap();
        }
        let picked = match pick {
            Pick::GetDue => r.get_due(now(), POLLING_LIMIT).await,
            Pick::LockAndFetchGeneric => r.lock_and_fetch_generic(now(), POLLING_LIMIT).await,
            Pick::LockAndGetDue => r.lock_and_get_due(now(), POLLING_LIMIT).await,
        }
        .unwrap();
        assert_eq!(ids(&picked), ["knownTaskInstance"], "{pick:?}");
        assert!(resolver.is_unresolved(UNKNOWN_ONE_TIME), "{pick:?}");
        assert!(resolver.is_unresolved(UNKNOWN_SECOND_ONE_TIME), "{pick:?}");
        for (task_name, id) in instances {
            let expected = picks_known && task_name == ONE_TIME;
            assert_eq!(
                get(&r, task_name, id).await.picked,
                expected,
                "{pick:?} {id}"
            );
        }
    }
}

async fn unpick_picked_batch_should_log_if_one_of_the_executions_is_not_picked(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let known = create(r, scheduled(ONE_TIME, "knownTaskInstance", now())).await;
    create(r, scheduled(UNKNOWN_ONE_TIME, "unknownTaskInstance", now())).await;
    r.pick(&known, now()).await.unwrap().unwrap();
    let not_found = Execution::new(
        now(),
        TaskInstance::new(ONE_TIME, "unknownTaskInstance", None),
    );
    let execution1 = get(r, ONE_TIME, "knownTaskInstance").await;
    let execution2 = get(r, UNKNOWN_ONE_TIME, "unknownTaskInstance").await;
    r.unpick_picked_batch(&[execution1.clone(), execution2.clone(), not_found.clone()])
        .await
        .unwrap();
    let log = logs.text();
    assert!(
        log.contains(&format!(
            "Error while unpicking tasks batch. Failed to unpick: [{execution2}, {not_found}], \
             successfully unpicked: [{execution1}]"
        )),
        "{log}"
    );
    assert!(!get(r, ONE_TIME, "knownTaskInstance").await.picked);
}

async fn unpick_picked_batch_should_handle_an_empty_list(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.repository.unpick_picked_batch(&[]).await.unwrap();
}

async fn unpick_picked_batch_should_not_fail_when_the_executions_are_not_in_the_database(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    let execution1 = Execution::new(
        now(),
        TaskInstance::new("task-that-does-not-exist", "1", None),
    );
    let execution2 = Execution::new(
        now(),
        TaskInstance::new("task-that-does-not-exist-2", "1", None),
    );
    fx.repository
        .unpick_picked_batch(&[execution1.clone(), execution2.clone()])
        .await
        .unwrap();
    let log = logs.text();
    assert!(
        log.contains(&format!(
            "Error while unpicking tasks batch. Failed to unpick: [{execution1}, {execution2}], \
             successfully unpicked: []"
        )),
        "{log}"
    );
}

// ---------------------------------------------------------------- Java's ExecutionUpdateTest

async fn execution_update_writes_each_column(ctx: Ctx) {
    type Change = fn(ExecutionUpdate, Instant) -> ExecutionUpdate;
    type Check = fn(&Execution, Instant) -> bool;
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let an_instant = Utc.with_ymd_and_hms(2020, 1, 1, 12, 0, 0).unwrap();
    let another_instant = Utc.with_ymd_and_hms(2022, 1, 1, 12, 0, 0).unwrap();
    let changes: [(&str, Change, Check); 7] = [
        (
            "execution_time",
            |u, t| u.execution_time(t),
            |e, t| e.execution_time == t,
        ),
        (
            "last_success",
            |u, t| u.last_success(Some(t)),
            |e, t| e.last_success == Some(t),
        ),
        (
            "last_failure",
            |u, t| u.last_failure(Some(t)),
            |e, t| e.last_failure == Some(t),
        ),
        ("picked", |u, _| u.picked(true), |e, _| e.picked),
        (
            "picked_by",
            |u, _| u.picked_by(Some("scheduler-1".into())),
            |e, _| e.picked_by.as_deref() == Some("scheduler-1"),
        ),
        (
            "consecutive_failures",
            |u, _| u.consecutive_failures(Some(3)),
            |e, _| e.consecutive_failures == 3,
        ),
        (
            "last_heartbeat",
            |u, t| u.last_heartbeat(Some(t)),
            |e, t| e.last_heartbeat == Some(t),
        ),
    ];
    for (n, (column, change, check)) in changes.into_iter().enumerate() {
        let id = format!("id-{n}");
        let execution = create(r, scheduled(ONE_TIME, &id, an_instant)).await;
        let mut lent = ctx.data_source.connection().await.unwrap();
        change(ExecutionUpdate::for_execution(&execution), another_instant)
            .update_single(lent.get(), &ctx.table)
            .await
            .unwrap();
        drop(lent);
        let updated = get(r, ONE_TIME, &id).await;
        assert!(check(&updated, another_instant), "{column}: {updated:?}");
        assert_eq!(updated.version, execution.version + 1, "{column}");
    }
    // the data
    let execution = create(
        r,
        scheduled_with(
            ONE_TIME_WITH_DATA,
            "data",
            json(&"initial-data"),
            an_instant,
        ),
    )
    .await;
    let mut lent = ctx.data_source.connection().await.unwrap();
    ExecutionUpdate::for_execution(&execution)
        .task_data(json(&"new-data"))
        .update_single(lent.get(), &ctx.table)
        .await
        .unwrap();
    drop(lent);
    assert_eq!(
        read::<String>(&get(r, ONE_TIME_WITH_DATA, "data").await),
        "new-data"
    );
}

// ---------------------------------------------------------------- Java's JdbcTaskRepositoryExceptionsTest

async fn create_if_not_exists_fails_when_the_insert_fails_and_no_row_is_there(ctx: Ctx) {
    // Java mocks the failing insert; here a CHECK constraint refuses the row
    ctx.sql(&format!(
        "alter table {} add constraint {}_refuse check (task_instance <> 'refused')",
        ctx.table, ctx.table
    ))
    .await;
    let fx = fixture(&ctx).await;
    let failed = fx
        .repository
        .create_if_not_exists(scheduled(ONE_TIME, "refused", now()))
        .await;
    match failed {
        Err(error @ Error::TaskInstance { .. }) => {
            assert_eq!(
                error.to_string(),
                "Failed to add new execution. (task name: OneTime, instance id: refused)"
            );
            assert!(std::error::Error::source(&error).is_some());
        }
        other => panic!("expected the insert to fail, got {other:?}"),
    }
}

/// A copy of the table without its primary key, for the counts a key makes impossible.
async fn table_without_key(ctx: &Ctx) -> JdbcTaskRepository {
    let table = format!("{}_nokey", ctx.table);
    for statement in schema::statements(ctx.database, &table).unwrap() {
        let statement = statement.replace(",\n  PRIMARY KEY (task_name, task_instance)", "");
        assert!(!statement.contains("PRIMARY KEY"), "{statement}");
        ctx.sql(&statement).await;
    }
    let fx = fixture(ctx).await;
    ctx.builder(fx.resolver.clone())
        .table_name(table)
        .build()
        .await
        .unwrap()
}

async fn get_execution_refuses_more_than_one_row(ctx: Ctx) {
    let r = table_without_key(&ctx).await;
    for _ in 0..2 {
        r.create_batch(vec![scheduled(ONE_TIME, "twice", now())])
            .await
            .unwrap();
    }
    let refused = r.get_execution(ONE_TIME, "twice").await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        "Found more than one matching execution for task name/id combination. (task name: \
         OneTime, instance id: twice)"
    );
}

async fn remove_refuses_a_count_other_than_one(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let execution = create(&fx.repository, scheduled(ONE_TIME, "id1", now())).await;
    let mut stale = execution.clone();
    stale.version += 1;
    let refused = fx.repository.remove(&stale).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "Expected one execution to be removed, but removed 0. Indicates a bug. (task name: \
         OneTime, instance id: id1)"
    );
    assert!(matches!(
        refused,
        Error::TaskInstance {
            version: Some(2),
            ..
        }
    ));
    fx.repository.remove(&execution).await.unwrap();
    assert!(
        fx.repository
            .get_execution(ONE_TIME, "id1")
            .await
            .unwrap()
            .is_none()
    );
    // two rows at once
    let r = table_without_key(&ctx).await;
    for _ in 0..2 {
        r.create_batch(vec![scheduled(ONE_TIME, "twice", now())])
            .await
            .unwrap();
    }
    let twice = Execution::new(now(), TaskInstance::new(ONE_TIME, "twice", None));
    assert_eq!(
        r.remove(&twice).await.unwrap_err().to_string(),
        "Expected one execution to be removed, but removed 2. Indicates a bug. (task name: \
         OneTime, instance id: twice)"
    );
}

async fn reschedule_refuses_a_count_other_than_one(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let execution = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", json(&1), now()),
    )
    .await;
    r.reschedule(&execution, moved(now(), Some(now()), None, 0))
        .await
        .unwrap();
    // without new data, then with it: the version read first has moved on
    for update in [
        moved(now(), Some(now()), None, 0),
        RescheduleUpdate::to_execution_time(now())
            .data(json(&2))
            .build(),
    ] {
        let refused = r.reschedule(&execution, update).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            "Expected one execution to be updated, but updated 0. Indicates a bug. (task name: \
             OneTimeWithData, instance id: id1)"
        );
    }
    assert_eq!(read::<i32>(&get(r, ONE_TIME_WITH_DATA, "id1").await), 1);
    // two rows at once
    let r = table_without_key(&ctx).await;
    for _ in 0..2 {
        r.create_batch(vec![scheduled(ONE_TIME, "twice", now())])
            .await
            .unwrap();
    }
    let twice = Execution::new(now(), TaskInstance::new(ONE_TIME, "twice", None));
    assert_eq!(
        r.reschedule(&twice, moved(now(), None, None, 0))
            .await
            .unwrap_err()
            .to_string(),
        "Expected one execution to be updated, but updated 2. Indicates a bug. (task name: \
         OneTime, instance id: twice)"
    );
}

// ---------------------------------------------------------------- Java's CustomTableNameTest

async fn a_table_in_another_schema(ctx: Ctx) {
    // every case runs on a table of its own name; this one is in another schema (a database of
    // its own on MySQL and MariaDB)
    let schema = format!("s_{}", ctx.table);
    let create = match ctx.database {
        Database::Postgresql => format!("create schema {schema}"),
        Database::Mysql | Database::Mariadb => format!("create database {schema}"),
    };
    ctx.sql(&create).await;
    let table = format!("{schema}.jobs");
    ctx.create_table_named(&table).await;
    let fx = fixture(&ctx).await;
    let r = ctx
        .builder(fx.resolver.clone())
        .table_name(&table)
        .build()
        .await
        .unwrap();
    assert_eq!(r.table_name(), table);
    create_and_count(&r).await;
    // the case's own table was not touched
    let all = ScheduledExecutionsFilter::all();
    assert!(
        fx.repository
            .get_scheduled_executions(&all)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn create_and_count(r: &JdbcTaskRepository) {
    assert!(
        r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
            .await
            .unwrap()
    );
    let all = ScheduledExecutionsFilter::all();
    assert_eq!(r.get_scheduled_executions(&all).await.unwrap().len(), 1);
}

// ---------------------------------------------------------------- Java's CompatibilityTest

/// Java's `doJDBCRepositoryCompatibilityTestUsingData`.
async fn compatibility_using(ctx: &Ctx, data: Option<&str>) {
    let fx = fixture(ctx).await;
    let r = &fx.repository;
    let with_priority = ctx.repository(fx.resolver.clone(), true).await;
    let task_data = data.and_then(|data| json(&data));
    let stored = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", task_data.clone(), now()),
    )
    .await;
    assert_eq!(stored.execution_time, now());
    assert_eq!(
        with_priority
            .get_due(now(), POLLING_LIMIT)
            .await
            .unwrap()
            .len(),
        1
    );
    let due = r.get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(due.len(), 1);
    let picked = r.pick(&due[0], now()).await.unwrap().unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    r.update_heartbeat(&picked, now() + TimeDelta::seconds(1))
        .await
        .unwrap();
    let a_day_later = now() + TimeDelta::days(1);
    assert_eq!(r.get_dead_executions(a_day_later).await.unwrap().len(), 1);
    let a_second_ago = Some(now() - TimeDelta::seconds(1));
    r.reschedule(
        &picked,
        moved(now() + TimeDelta::seconds(1), a_second_ago, a_second_ago, 0),
    )
    .await
    .unwrap();
    assert!(r.get_due(now(), POLLING_LIMIT).await.unwrap().is_empty());
    let a_minute_later = now() + TimeDelta::minutes(1);
    assert_eq!(
        r.get_due(a_minute_later, POLLING_LIMIT)
            .await
            .unwrap()
            .len(),
        1
    );
    let rescheduled = get(r, ONE_TIME_WITH_DATA, "id1").await;
    assert_eq!(rescheduled.last_heartbeat, None);
    assert!(!rescheduled.picked);
    assert_eq!(rescheduled.picked_by, None);
    assert_eq!(*rescheduled.task_instance.data(), task_data);
    r.remove(&rescheduled).await.unwrap();
}

async fn compatibility_without_data(ctx: Ctx) {
    compatibility_using(&ctx, None).await;
}

async fn compatibility_with_data(ctx: Ctx) {
    compatibility_using(&ctx, Some("my data")).await;
}

async fn limit_before_after(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    for n in 1..=5 {
        r.create_if_not_exists(scheduled(
            ONE_TIME,
            &n.to_string(),
            now() + TimeDelta::seconds(n * 10),
        ))
        .await
        .unwrap();
    }
    let all = ScheduledExecutionsFilter::all;
    let first_page = r
        .get_scheduled_executions(&all().limit(3).unwrap())
        .await
        .unwrap();
    assert_eq!(ids(&first_page), ["1", "2", "3"]);
    let (the_second, the_third) = (&first_page[1], &first_page[2]);
    let before = all()
        .before(ExecutionTimeAndId::of(the_third))
        .limit(10)
        .unwrap();
    assert_eq!(
        ids(&r.get_scheduled_executions(&before).await.unwrap()),
        ["2", "1"]
    );
    let after = all()
        .after(ExecutionTimeAndId::of(the_third))
        .limit(10)
        .unwrap();
    let after_page = r.get_scheduled_executions(&after).await.unwrap();
    assert_eq!(ids(&after_page), ["4", "5"]);
    let range = all()
        .after(ExecutionTimeAndId::of(the_second))
        .before(ExecutionTimeAndId::of(&after_page[0]))
        .limit(10)
        .unwrap();
    assert_eq!(
        ids(&r.get_scheduled_executions(&range).await.unwrap()),
        ["3"]
    );
}

async fn scrolling_through_one_task_s_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    for i in 1..=10 {
        r.create_if_not_exists(scheduled(
            ONE_TIME,
            &format!("task-{i:03}"),
            now() + TimeDelta::seconds(i),
        ))
        .await
        .unwrap();
    }
    // another task's execution is not in the listing
    r.create_if_not_exists(scheduled(ALTERNATIVE_ONE_TIME, "other", now()))
        .await
        .unwrap();
    let all = ScheduledExecutionsFilter::all;
    let of = |filter: ScheduledExecutionsFilter| async move {
        r.get_scheduled_executions_for_task(&filter, ONE_TIME)
            .await
            .unwrap()
    };
    let first_half = of(all().limit(5).unwrap()).await;
    assert_eq!(first_half.len(), 5);
    let fifth = ExecutionTimeAndId::of(&first_half[4]);
    let second_half = of(all().after(fifth.clone()).limit(10).unwrap()).await;
    assert_eq!(
        ids(&second_half),
        ["task-006", "task-007", "task-008", "task-009", "task-010"]
    );
    let all_before_fifth = of(all().before(fifth.clone()).limit(10).unwrap()).await;
    assert_eq!(
        ids(&all_before_fifth),
        ["task-004", "task-003", "task-002", "task-001"]
    );
    let all_results = of(all().limit(200).unwrap()).await;
    assert_eq!(all_results.len(), 10);
    let first = ExecutionTimeAndId::of(&all_results[0]);
    let between = of(all().after(first).before(fifth.clone())).await;
    assert_eq!(ids(&between), ["task-002", "task-003", "task-004"]);
    // a cursor handed out and read back pages the same
    let cursor = ExecutionTimeAndId::from_encoded_string(&fifth.to_encoded_string()).unwrap();
    assert_eq!(
        of(all().after(cursor).limit(10).unwrap()).await,
        second_half
    );
}

async fn summary_by_task(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let seconds = |s: i64| now() + TimeDelta::seconds(s);
    let scheduled1 = create(r, scheduled(ONE_TIME, "scheduled", seconds(600))).await;
    r.reschedule(
        &scheduled1,
        moved(seconds(600), Some(seconds(-120)), None, 0),
    )
    .await
    .unwrap();
    let running = create(r, scheduled(ONE_TIME, "running", seconds(300))).await;
    r.pick(&running, now()).await.unwrap().unwrap();
    let failing = create(r, scheduled(ONE_TIME, "failing", seconds(1200))).await;
    r.reschedule(&failing, moved(seconds(1200), None, Some(seconds(-60)), 3))
        .await
        .unwrap();
    let running_failing = create(r, scheduled(ONE_TIME, "running-failing", seconds(900))).await;
    r.reschedule(
        &running_failing,
        moved(seconds(900), None, Some(seconds(-180)), 2),
    )
    .await
    .unwrap();
    r.pick(&get(r, ONE_TIME, "running-failing").await, now())
        .await
        .unwrap()
        .unwrap();
    let summaries = r.get_scheduled_executions_summary_by_task().await.unwrap();
    assert_eq!(
        summaries,
        [TaskSummary {
            task_name: ONE_TIME.into(),
            instance_count: 4,
            running_count: 2,
            failing_count: 1,
            scheduled_count: 1,
            earliest_execution_time: seconds(300),
            latest_last_success: Some(seconds(-120)),
            latest_last_failure: Some(seconds(-60)),
            max_consecutive_failures: 3,
        }]
    );
}

async fn select_for_update_compatibility(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    r.create_if_not_exists(scheduled(
        ONE_TIME,
        "future1",
        now() + TimeDelta::seconds(10),
    ))
    .await
    .unwrap();
    r.create_if_not_exists(scheduled(ONE_TIME, "id1", now()))
        .await
        .unwrap();
    let picked = r.lock_and_get_due(now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(picked.len(), 1);
    assert!(r.pick(&picked[0], now()).await.unwrap().is_none());
}

/// Java's `assertCorrectOrder`.
async fn assert_correct_order(ctx: &Ctx, order_by_priority: bool, lock_and_get_due: bool) {
    let fx = fixture(ctx).await;
    let r = ctx.repository(fx.resolver.clone(), order_by_priority).await;
    for (id, priority, seconds) in [("1", 1, 10), ("2", 2, 30), ("3", 3, 20)] {
        r.create_if_not_exists(scheduled_at_priority(
            ONE_TIME,
            id,
            priority,
            now() - TimeDelta::seconds(seconds),
        ))
        .await
        .unwrap();
    }
    let picked = if lock_and_get_due {
        r.lock_and_get_due(now(), POLLING_LIMIT).await
    } else {
        r.get_due(now(), POLLING_LIMIT).await
    }
    .unwrap();
    let expected = if order_by_priority {
        ["3", "2", "1"]
    } else {
        ["2", "3", "1"]
    };
    assert_eq!(ids(&picked), expected);
}

async fn due_order_with_priority(ctx: Ctx) {
    assert_correct_order(&ctx, true, false).await;
}

async fn due_order_without_priority(ctx: Ctx) {
    assert_correct_order(&ctx, false, false).await;
}

async fn lock_and_get_due_order_with_priority(ctx: Ctx) {
    if ctx.supports_lock_and_fetch() {
        assert_correct_order(&ctx, true, true).await;
    }
}

async fn lock_and_get_due_order_without_priority(ctx: Ctx) {
    if ctx.supports_lock_and_fetch() {
        assert_correct_order(&ctx, false, true).await;
    }
}

async fn timestamps_in_the_far_future(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let far_future = Utc.with_ymd_and_hms(2500, 1, 1, 12, 0, 0).unwrap();
    let execution = create(r, scheduled(ONE_TIME, "id", now())).await;
    r.reschedule(
        &execution,
        moved(far_future, Some(far_future), Some(far_future), 0),
    )
    .await
    .unwrap();
    let execution = get(r, ONE_TIME, "id").await;
    assert!(r.update_heartbeat(&execution, far_future).await.unwrap());
    let execution = get(r, ONE_TIME, "id").await;
    assert_eq!(execution.execution_time, far_future);
    assert_eq!(execution.last_success, Some(far_future));
    assert_eq!(execution.last_failure, Some(far_future));
    assert_eq!(execution.last_heartbeat, Some(far_future));
}

/// Java's `test_has_peristent_time_zone` and `test_no_drift_when_storing_and_retrieving_instants`:
/// Java's repositories bind times through the JVM's zone, so Java checks that changing it moves
/// nothing. Here no time goes through a zone; what could move one is the database session's
/// zone, so the instants (around Oslo's clock changes) are written and read on a session in
/// another zone, and read again on one in UTC.
async fn the_session_time_zone_moves_no_instant(ctx: Ctx) {
    let instants = [
        (
            "winter",
            Utc.with_ymd_and_hms(2020, 1, 15, 11, 0, 0).unwrap(),
        ),
        (
            "summer",
            Utc.with_ymd_and_hms(2020, 7, 15, 11, 0, 0).unwrap(),
        ),
        (
            "spring_before",
            Utc.with_ymd_and_hms(2020, 3, 29, 0, 30, 0).unwrap(),
        ),
        (
            "spring_after",
            Utc.with_ymd_and_hms(2020, 3, 29, 1, 30, 0).unwrap(),
        ),
        (
            "fall_before",
            Utc.with_ymd_and_hms(2020, 10, 25, 0, 30, 0).unwrap(),
        ),
        (
            "fall_after",
            Utc.with_ymd_and_hms(2020, 10, 25, 1, 30, 0).unwrap(),
        ),
    ];
    let set_zone = match ctx.database {
        Database::Postgresql => "SET TIME ZONE 'Europe/Oslo'",
        Database::Mysql | Database::Mariadb => "SET time_zone = '-08:00'",
    };
    // a pool of one connection, so every statement runs on the session set here
    let zoned = Arc::new(PooledDataSource::connect(&ctx.url, 1).await.unwrap());
    {
        let mut lent = zoned.connection().await.unwrap();
        match lent.get() {
            DbConnection::Postgresql(c) => c.batch_execute(set_zone).await,
            DbConnection::Mysql(c) => c.batch_execute(set_zone).await,
            DbConnection::Mariadb(c) => c.batch_execute(set_zone).await,
        }
        .unwrap();
    }
    let fx = fixture(&ctx).await;
    let in_zone = JdbcTaskRepository::builder(zoned.clone(), fx.resolver.clone(), SCHEDULER_NAME)
        .table_name(&ctx.table)
        .customization(ctx.customization())
        .build()
        .await
        .unwrap();
    for (id, instant) in instants {
        in_zone
            .create_if_not_exists(scheduled(ONE_TIME, id, instant))
            .await
            .unwrap();
        assert_eq!(
            get(&in_zone, ONE_TIME, id).await.execution_time,
            instant,
            "{id}"
        );
        assert_eq!(
            get(&fx.repository, ONE_TIME, id).await.execution_time,
            instant,
            "{id}"
        );
    }
    // the session was in the other zone throughout
    let mut lent = zoned.connection().await.unwrap();
    let statement = Statement::new(match ctx.database {
        Database::Postgresql => "SELECT current_setting('TimeZone') AS text",
        Database::Mysql | Database::Mariadb => "SELECT @@session.time_zone AS text",
    });
    let zone: Vec<sql::TextRow> = load(lent.get(), statement).await.unwrap();
    assert_ne!(zone[0].text, "UTC");
    assert_ne!(zone[0].text, "+00:00");
}

async fn compatibility_set_data(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let round1 = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", json(&1), now()),
    )
    .await;
    assert_eq!(read::<i32>(&round1), 1);
    let update = |seconds: i64, data: TaskData| {
        RescheduleUpdate::to_execution_time(now() + TimeDelta::seconds(seconds))
            .data(data)
            .last_success(now() - TimeDelta::seconds(seconds))
            .last_failure(now() - TimeDelta::seconds(seconds))
            .consecutive_failures(0)
            .build()
    };
    r.reschedule(&round1, update(1, json(&2))).await.unwrap();
    let round2 = get(r, ONE_TIME_WITH_DATA, "id1").await;
    assert_eq!(read::<i32>(&round2), 2);
    r.reschedule(&round2, update(2, None)).await.unwrap();
    let round3 = get(r, ONE_TIME_WITH_DATA, "id1").await;
    assert_eq!(*round3.task_instance.data(), None);
    assert_eq!(read::<Option<i32>>(&round3), None);
}

/// Java's `MssqlCompatibilityTest.test_task_data_byte_array_roundtrip_with_odd_length`, on these
/// databases: the data column keeps any bytes.
async fn data_of_odd_length_round_trips(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let bytes: Vec<u8> = vec![0x00, 0xff, 0x7f, 0x80, 0x01];
    let stored = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "odd", Some(bytes.clone()), now()),
    )
    .await;
    assert_eq!(*stored.task_instance.data(), Some(bytes));
    let empty = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "empty", Some(vec![]), now()),
    )
    .await;
    assert_eq!(*empty.task_instance.data(), Some(vec![]));
}

// ---------------------------------------------------------------- the port's own

async fn instants_keep_their_microseconds(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let precise =
        Utc.with_ymd_and_hms(2026, 6, 30, 23, 59, 59).unwrap() + TimeDelta::microseconds(999_999);
    let execution = create(r, scheduled(ONE_TIME, "id", precise)).await;
    assert_eq!(execution.execution_time, precise);
    let picked = r.pick(&execution, precise).await.unwrap().unwrap();
    assert_eq!(picked.last_heartbeat, Some(precise));
    // the database compares at the microsecond too
    assert!(
        r.get_due(precise - TimeDelta::microseconds(1), POLLING_LIMIT)
            .await
            .unwrap()
            .is_empty()
    );
}

/// ekbatan-rs's own migrations give MySQL and MariaDB `TIMESTAMP(6)` columns (from an older
/// db-scheduler schema), not the `datetime(6)` of Java's current one: the repository works on
/// them too, the session being in UTC (until 2038, `TIMESTAMP`'s end).
async fn a_timestamp_schema_works_too(ctx: Ctx) {
    if ctx.database == Database::Postgresql {
        return;
    }
    let table = format!("{}_timestamp", ctx.table);
    for statement in schema::statements(ctx.database, &table).unwrap() {
        let statement = statement
            .replace("datetime(6) not null", "TIMESTAMP(6) NOT NULL")
            .replace("datetime(6) null", "TIMESTAMP(6) NULL");
        assert!(!statement.contains("datetime"), "{statement}");
        ctx.sql(&statement).await;
    }
    let fx = fixture(&ctx).await;
    let r = ctx
        .builder(fx.resolver.clone())
        .table_name(&table)
        .build()
        .await
        .unwrap();
    let execution = create(&r, scheduled(ONE_TIME, "id", now())).await;
    assert_eq!(execution.execution_time, now());
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    assert_eq!(picked.last_heartbeat, Some(now()));
    r.reschedule(
        &picked,
        moved(now() + TimeDelta::hours(1), Some(now()), None, 0),
    )
    .await
    .unwrap();
    assert_eq!(
        r.get_due(now() + TimeDelta::hours(1), POLLING_LIMIT)
            .await
            .unwrap()
            .len(),
        1
    );
}

async fn autodetect_finds_the_database(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let detected = JdbcCustomization::autodetect(&*ctx.data_source)
        .await
        .unwrap();
    assert_eq!(detected, ctx.customization());
    let log = logs.text();
    assert!(
        log.contains(&format!("Detected database {}.", ctx.database)),
        "{log}"
    );
    let expected = match detected {
        JdbcCustomization::MySql8 => "Using MySQL jdbc-overrides version 8 and later. (v ",
        JdbcCustomization::MariaDb => "Using MariaDB jdbc-overrides.",
        _ => "Using PostgreSQL jdbc-overrides.",
    };
    assert!(log.contains(expected), "{log}");
    // a repository with no customization given asks
    let fx = fixture(&ctx).await;
    let asked = JdbcTaskRepository::builder(ctx.data_source.clone(), fx.resolver.clone(), "s")
        .table_name(&ctx.table)
        .build()
        .await
        .unwrap();
    assert_eq!(asked.customization(), ctx.customization());
}

async fn a_priority_outside_smallint_is_refused(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    for priority in [i32::from(i16::MAX) + 1, i32::from(i16::MIN) - 1] {
        let refused = r
            .create_if_not_exists(scheduled_at_priority(ONE_TIME, "id", priority, now()))
            .await
            .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("does not fit the priority column (SMALLINT: -32768 to 32767)"),
            "{refused}"
        );
    }
    for priority in [i32::from(i16::MAX), i32::from(i16::MIN)] {
        let id = priority.to_string();
        let stored = create(r, scheduled_at_priority(ONE_TIME, &id, priority, now())).await;
        assert_eq!(stored.task_instance.priority(), priority);
    }
}

async fn picked_by_is_cut_to_fifty_characters(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let long_name = "s".repeat(49) + "\u{e9}tail";
    let r = JdbcTaskRepository::builder(ctx.data_source.clone(), fx.resolver.clone(), long_name)
        .table_name(&ctx.table)
        .customization(ctx.customization())
        .build()
        .await
        .unwrap();
    let execution = create(&r, scheduled(ONE_TIME, "id", now())).await;
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    let expected = "s".repeat(49) + "\u{e9}";
    assert_eq!(picked.picked_by.as_deref(), Some(expected.as_str()));
}

async fn a_table_name_that_is_not_an_identifier_is_refused(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let refused = ctx
        .builder(fx.resolver.clone())
        .table_name("scheduled_tasks; drop table x")
        .build()
        .await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        "'scheduled_tasks; drop table x' is not a table name: letters, digits and '_', perhaps \
         with a schema ('schema.table')"
    );
}

/// Several schedulers fetch the same due executions and race to pick them: each execution is
/// picked by exactly one.
async fn concurrent_schedulers_pick_each_execution_once(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let instances = (0..60)
        .map(|i| {
            scheduled(
                ONE_TIME,
                &format!("id{i:02}"),
                now() - TimeDelta::seconds(i),
            )
        })
        .collect();
    fx.repository.create_batch(instances).await.unwrap();
    let mut schedulers = Vec::new();
    for name in ["a", "b", "c", "d"] {
        let r = JdbcTaskRepository::builder(ctx.data_source.clone(), fx.resolver.clone(), name)
            .table_name(&ctx.table)
            .customization(ctx.customization())
            .build()
            .await
            .unwrap();
        schedulers.push(r);
    }
    let claims = join_all(schedulers.iter().map(|r| async move {
        let mut claimed = Vec::new();
        loop {
            let due = r.get_due(now(), 25).await.unwrap();
            if due.is_empty() {
                return claimed;
            }
            for execution in due {
                if let Some(picked) = r.pick(&execution, now()).await.unwrap() {
                    claimed.push(picked);
                }
            }
        }
    }))
    .await;
    assert_each_picked_once(&fx.repository, claims).await;
}

/// The same, claiming with lock-and-fetch.
async fn concurrent_schedulers_lock_and_fetch_each_execution_once(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let fx = fixture(&ctx).await;
    let instances = (0..60)
        .map(|i| {
            scheduled(
                ONE_TIME,
                &format!("id{i:02}"),
                now() - TimeDelta::seconds(i),
            )
        })
        .collect();
    fx.repository.create_batch(instances).await.unwrap();
    let mut schedulers = Vec::new();
    for (n, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
        // two claim in one statement, two with the transaction (on PostgreSQL)
        let customization = match ctx.customization() {
            JdbcCustomization::PostgreSql { .. } => JdbcCustomization::PostgreSql {
                use_generic_lock_and_fetch: n % 2 == 1,
            },
            other => other,
        };
        let r = JdbcTaskRepository::builder(ctx.data_source.clone(), fx.resolver.clone(), name)
            .table_name(&ctx.table)
            .customization(customization)
            .clock(fx.clock.clone())
            .build()
            .await
            .unwrap();
        schedulers.push(r);
    }
    let claims = join_all(schedulers.iter().map(|r| async move {
        let mut claimed = Vec::new();
        loop {
            let picked = r.lock_and_get_due(now(), 7).await.unwrap();
            if picked.is_empty() {
                return claimed;
            }
            claimed.extend(picked);
        }
    }))
    .await;
    assert_each_picked_once(&fx.repository, claims).await;
}

async fn assert_each_picked_once(r: &JdbcTaskRepository, claims: Vec<Vec<Execution>>) {
    let mut all: Vec<(String, String)> = claims
        .iter()
        .flatten()
        .map(|e| {
            (
                e.task_instance.id().to_owned(),
                e.picked_by.clone().unwrap(),
            )
        })
        .collect();
    assert_eq!(all.len(), 60, "{all:?}");
    all.sort();
    all.dedup_by(|a, b| a.0 == b.0);
    assert_eq!(all.len(), 60, "an execution was claimed twice");
    // and the database agrees with each claim
    for (id, picked_by) in &all {
        let stored = get(r, ONE_TIME, id).await;
        assert!(stored.picked);
        assert_eq!(stored.picked_by.as_ref(), Some(picked_by), "{id}");
    }
}

async fn a_batch_larger_than_one_statement_is_written_whole(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let instances: Vec<_> = (0..2500)
        .map(|i| scheduled(ONE_TIME, &format!("id{i}"), now()))
        .collect();
    r.create_batch(instances).await.unwrap();
    let all = ScheduledExecutionsFilter::all();
    assert_eq!(r.get_scheduled_executions(&all).await.unwrap().len(), 2500);
    // one already there, in the last statement of the batch: none of the batch is written
    let more: Vec<_> = (2500..4999)
        .map(|i| scheduled(ONE_TIME, &format!("id{i}"), now()))
        .chain(std::iter::once(scheduled(ONE_TIME, "id0", now())))
        .collect();
    assert!(r.create_batch(more).await.is_err());
    assert_eq!(r.get_scheduled_executions(&all).await.unwrap().len(), 2500);
}

async fn reschedule_releases_the_claim_and_can_clear_data_and_failures(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let created = create(
        r,
        scheduled_with(ONE_TIME_WITH_DATA, "id1", json(&5), now()),
    )
    .await;
    r.reschedule(&created, moved(now(), None, Some(now()), 4))
        .await
        .unwrap();
    let failed = get(r, ONE_TIME_WITH_DATA, "id1").await;
    let picked = r.pick(&failed, now()).await.unwrap().unwrap();
    let next = now() + TimeDelta::hours(1);
    let update = RescheduleUpdate::to_execution_time(next)
        .data(None)
        .last_success(now())
        .reset_failures()
        .build();
    r.reschedule(&picked, update).await.unwrap();
    let rescheduled = get(r, ONE_TIME_WITH_DATA, "id1").await;
    assert_eq!(
        (
            rescheduled.picked,
            rescheduled.picked_by.clone(),
            rescheduled.last_heartbeat
        ),
        (false, None, None)
    );
    assert_eq!(
        (rescheduled.consecutive_failures, rescheduled.last_failure),
        (0, None)
    );
    assert_eq!(rescheduled.last_success, Some(now()));
    assert_eq!(*rescheduled.task_instance.data(), None);
    assert_eq!(rescheduled.version, picked.version + 1);
    assert_eq!(rescheduled.execution_time, next);
    // a move that names no other column leaves them as they are
    r.reschedule(
        &rescheduled,
        RescheduleUpdate::to_execution_time(now()).build(),
    )
    .await
    .unwrap();
    let moved_only = get(r, ONE_TIME_WITH_DATA, "id1").await;
    assert_eq!(moved_only.last_success, Some(now()));
    assert_eq!(moved_only.execution_time, now());
}

async fn replace_writes_the_new_instance_s_priority(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let old = create(r, scheduled_at_priority(ONE_TIME, "old", 10, now())).await;
    r.replace(
        &old,
        scheduled_at_priority(ALTERNATIVE_ONE_TIME, "new", 90, now()),
    )
    .await
    .unwrap();
    let new = get(r, ALTERNATIVE_ONE_TIME, "new").await;
    assert_eq!(new.task_instance.priority(), 90);
    assert_eq!(
        (new.picked, new.consecutive_failures, new.version),
        (false, 0, 1)
    );
}

async fn get_execution_finds_an_unknown_task_s_row_without_remembering_it(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    create(
        r,
        scheduled_with(UNKNOWN_ONE_TIME, "id", Some(vec![1, 2, 3]), now()),
    )
    .await;
    let found = get_execution_of(r, &TaskInstance::new(UNKNOWN_ONE_TIME, "id", ()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*found.task_instance.data(), Some(vec![1, 2, 3]));
    assert!(fx.resolver.unresolved().is_empty());
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 0);
    assert!(
        r.get_execution(UNKNOWN_ONE_TIME, "other")
            .await
            .unwrap()
            .is_none()
    );
}

async fn remove_executions_returns_how_many(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let instances = vec![
        scheduled(UNKNOWN_ONE_TIME, "1", now()),
        scheduled(UNKNOWN_ONE_TIME, "2", now()),
        scheduled(ONE_TIME, "1", now()),
    ];
    r.create_batch(instances).await.unwrap();
    assert_eq!(r.remove_executions(UNKNOWN_ONE_TIME).await.unwrap(), 2);
    assert_eq!(r.remove_executions(UNKNOWN_ONE_TIME).await.unwrap(), 0);
    assert!(r.get_execution(ONE_TIME, "1").await.unwrap().is_some());
}

async fn verify_supports_lock_and_fetch_per_database(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let verified = fx.repository.verify_supports_lock_and_fetch();
    if ctx.supports_lock_and_fetch() {
        verified.unwrap();
    } else {
        assert_eq!(
            verified.unwrap_err().to_string(),
            "Database using jdbc-customization 'MariaDB' does not support lock-and-fetch polling \
             (i.e. Select-for-update)"
        );
    }
}

async fn a_heartbeat_finds_its_row_even_when_the_time_is_unchanged(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let execution = create(r, scheduled(ONE_TIME, "id", now())).await;
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    // the time the pick wrote, written again: the row matches, though nothing changes
    assert!(r.update_heartbeat(&picked, now()).await.unwrap());
    assert!(r.update_heartbeat(&picked, now()).await.unwrap());
    let later = now() + TimeDelta::seconds(5);
    assert!(r.update_heartbeat(&picked, later).await.unwrap());
    let stored = get(r, ONE_TIME, "id").await;
    assert_eq!(
        (stored.last_heartbeat, stored.version),
        (Some(later), picked.version)
    );
}

async fn a_heartbeat_after_the_execution_moved_on_is_refused(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let execution = create(r, scheduled(ONE_TIME, "id", now())).await;
    let picked = r.pick(&execution, now()).await.unwrap().unwrap();
    r.reschedule(
        &picked,
        moved(now() + TimeDelta::hours(1), Some(now()), None, 0),
    )
    .await
    .unwrap();
    assert!(!r.update_heartbeat(&picked, now()).await.unwrap());
    let log = logs.text();
    assert!(
        log.contains(
            "Did not update heartbeat. Execution must have been removed or rescheduled(i.e. \
             CompletionHandler ran and finished just before heartbeat-update). This is a \
             race-condition that may occur, but is very unlikely. task-instance=TaskInstance: \
             task=OneTime, id=id"
        ),
        "{log}"
    );
    assert!(!r.update_heartbeat_with_retry(&picked, now(), 3).await);
}

async fn a_heartbeat_is_retried_then_given_up(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    // a table that is not there: every statement fails
    let r = ctx
        .builder(fx.resolver.clone())
        .table_name(format!("{}_missing", ctx.table))
        .build()
        .await
        .unwrap();
    let execution = Execution::new(now(), TaskInstance::new(ONE_TIME, "id", None));
    assert!(!r.update_heartbeat_with_retry(&execution, now(), 3).await);
    let log = logs.text();
    assert!(
        log.contains("Failed to update heartbeat. Remaining retries=2."),
        "{log}"
    );
    assert!(
        log.contains("Failed to update heartbeat. Remaining retries=1."),
        "{log}"
    );
    assert!(
        log.contains("Failed to update heartbeat. No more retries."),
        "{log}"
    );
    assert!(!log.contains("Remaining retries=0"), "{log}");
}

/// A connection the server closed while it sat in the pool is checked before it is lent, and
/// replaced: the next statement works.
async fn the_pool_replaces_a_connection_the_server_closed(ctx: Ctx) {
    let single = Arc::new(PooledDataSource::connect(&ctx.url, 1).await.unwrap());
    let id_query = match ctx.database {
        Database::Postgresql => "SELECT CAST(pg_backend_pid() AS TEXT) AS text",
        Database::Mysql | Database::Mariadb => "SELECT CAST(CONNECTION_ID() AS CHAR) AS text",
    };
    let connection_id = |pool: Arc<PooledDataSource>| async move {
        let mut lent = pool.connection().await.unwrap();
        let rows: Vec<sql::TextRow> = load(lent.get(), Statement::new(id_query)).await.unwrap();
        rows[0].text.clone()
    };
    let first = connection_id(single.clone()).await;
    let kill = match ctx.database {
        Database::Postgresql => format!("SELECT pg_terminate_backend({first})"),
        Database::Mysql | Database::Mariadb => format!("KILL {first}"),
    };
    ctx.sql(&kill).await;
    // idle for longer than the half second: checked when lent
    tokio::time::sleep(Duration::from_millis(700)).await;
    let fx = fixture(&ctx).await;
    let r = JdbcTaskRepository::builder(single.clone(), fx.resolver.clone(), SCHEDULER_NAME)
        .table_name(&ctx.table)
        .customization(ctx.customization())
        .build()
        .await
        .unwrap();
    create_and_count(&r).await;
    assert_ne!(connection_id(single.clone()).await, first);
    assert_eq!(single.connections().0, 1);
}

/// Executions that share one time are paged by their ids, forwards and backwards: none is skipped
/// or repeated.
async fn paging_through_executions_that_share_a_time_goes_by_id(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let r = &fx.repository;
    let expected: Vec<String> = (0..25)
        .map(|i| format!("id{i:02}"))
        .chain((0..5).map(|i| format!("later{i}")))
        .collect();
    let instances = expected
        .iter()
        .map(|id| {
            let time = if id.starts_with("later") {
                now() + TimeDelta::microseconds(1)
            } else {
                now()
            };
            scheduled(ONE_TIME, id, time)
        })
        .collect();
    r.create_batch(instances).await.unwrap();
    for backwards in [false, true] {
        let mut seen = Vec::new();
        // a listing with no position reads forwards; backwards starts past the last row
        let mut position =
            backwards.then(|| ExecutionTimeAndId::new(now() + TimeDelta::hours(1), ""));
        loop {
            let mut filter = ScheduledExecutionsFilter::all().limit(7).unwrap();
            if let Some(position) = position.take() {
                filter = if backwards {
                    filter.before(position)
                } else {
                    filter.after(position)
                };
            }
            let page = r.get_scheduled_executions(&filter).await.unwrap();
            let Some(last) = page.last() else { break };
            position = Some(ExecutionTimeAndId::of(last));
            seen.extend(page.iter().map(|e| e.task_instance.id().to_owned()));
        }
        let mut order = expected.clone();
        if backwards {
            order.reverse();
        }
        assert_eq!(seen, order, "backwards: {backwards}");
    }
}
