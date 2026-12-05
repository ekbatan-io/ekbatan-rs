//! The scheduler's statements on `scheduled_tasks` (db-scheduler's layout). Every change to a
//! row is conditional on its `version`, which every change raises: of two instances acting on one
//! row, exactly one's update matches.

use diesel::prelude::*;
use diesel_async::RunQueryDsl;

use crate::persistence::tables::scheduled_tasks;
use crate::{AnyConnection, ConnectionProvider, DbInstant, Error, Instant, truncate_to_micros};

/// Recurring jobs have one row each, under this instance name (db-scheduler's).
const RECURRING: &str = "recurring";

/// A row this instance holds: the version its claim wrote.
#[derive(Clone, Debug)]
pub(super) struct Claimed {
    pub task_name: String,
    pub task_instance: String,
    pub execution_time: Instant,
    pub version: i64,
    pub consecutive_failures: i32,
}

#[derive(Debug)]
pub(super) struct Row {
    pub task_name: String,
    pub task_instance: String,
    pub execution_time: Instant,
    pub picked_by: Option<String>,
    pub last_heartbeat: Option<Instant>,
    pub version: i64,
    pub consecutive_failures: Option<i32>,
}

type RowColumns = (
    String,
    String,
    DbInstant,
    Option<String>,
    Option<DbInstant>,
    i64,
    Option<i32>,
);

impl From<RowColumns> for Row {
    fn from(row: RowColumns) -> Self {
        Row {
            task_name: row.0,
            task_instance: row.1,
            execution_time: row.2.0,
            picked_by: row.3,
            last_heartbeat: row.4.map(|at| at.0),
            version: row.5,
            consecutive_failures: row.6,
        }
    }
}

fn at(instant: Instant) -> DbInstant {
    DbInstant(truncate_to_micros(instant))
}

pub(super) struct Store {
    provider: ConnectionProvider,
}

impl Store {
    pub fn new(provider: ConnectionProvider) -> Self {
        Store { provider }
    }

    /// The job's row, unless it has one already (then its schedule and state are kept):
    /// `ON CONFLICT DO NOTHING` on PostgreSQL, `INSERT IGNORE` on MySQL and MariaDB.
    pub async fn register(&self, name: &str, first: Instant) -> Result<(), Error> {
        use scheduled_tasks::*;
        let values = (
            task_name.eq(name.to_owned()),
            task_instance.eq(RECURRING.to_owned()),
            execution_time.eq(at(first)),
            picked.eq(false),
            consecutive_failures.eq(0),
            version.eq(1_i64),
        );
        self.provider
            .db()
            .with_connection(async move |connection| {
                match connection {
                    AnyConnection::Postgresql(connection) => {
                        diesel::insert_into(table)
                            .values(values)
                            .on_conflict_do_nothing()
                            .execute(connection)
                            .await?
                    }
                    AnyConnection::Mysql(connection) => {
                        diesel::insert_or_ignore_into(table)
                            .values(values)
                            .execute(connection)
                            .await?
                    }
                    AnyConnection::Mariadb(connection) => {
                        diesel::insert_or_ignore_into(table)
                            .values(values)
                            .execute(connection)
                            .await?
                    }
                };
                Ok(())
            })
            .await
    }

    /// Which of `names` have a row.
    pub async fn registered(&self, names: &[String]) -> Result<Vec<String>, Error> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        self.provider
            .db()
            .load(
                scheduled_tasks::table
                    .filter(scheduled_tasks::task_name.eq_any(names.to_vec()))
                    .select(scheduled_tasks::task_name),
            )
            .await
    }

    /// Unpicked rows of `names` due by `now`, oldest first.
    pub async fn due(&self, names: &[String], now: Instant) -> Result<Vec<Row>, Error> {
        use scheduled_tasks::*;
        let rows: Vec<RowColumns> = self
            .provider
            .db()
            .load(
                table
                    .filter(task_name.eq_any(names.to_vec()))
                    .filter(picked.eq(false))
                    .filter(execution_time.le(at(now)))
                    .order(execution_time.asc())
                    .select((
                        task_name,
                        task_instance,
                        execution_time,
                        picked_by,
                        last_heartbeat,
                        version,
                        consecutive_failures,
                    )),
            )
            .await?;
        Ok(rows.into_iter().map(Row::from).collect())
    }

    /// Picked rows of `names` whose last heartbeat is older than `before`.
    pub async fn dead(&self, names: &[String], before: Instant) -> Result<Vec<Row>, Error> {
        use scheduled_tasks::*;
        let rows: Vec<RowColumns> = self
            .provider
            .db()
            .load(
                table
                    .filter(task_name.eq_any(names.to_vec()))
                    .filter(picked.eq(true))
                    .filter(last_heartbeat.lt(at(before)))
                    .select((
                        task_name,
                        task_instance,
                        execution_time,
                        picked_by,
                        last_heartbeat,
                        version,
                        consecutive_failures,
                    )),
            )
            .await?;
        Ok(rows.into_iter().map(Row::from).collect())
    }

    /// Takes a due row: wins only if no one changed it since it was read.
    pub async fn claim(
        &self,
        row: &Row,
        instance: &str,
        now: Instant,
    ) -> Result<Option<Claimed>, Error> {
        use scheduled_tasks::*;
        let changed = self
            .provider
            .db()
            .execute(
                diesel::update(
                    table
                        .filter(task_name.eq(row.task_name.clone()))
                        .filter(task_instance.eq(row.task_instance.clone()))
                        .filter(picked.eq(false))
                        .filter(version.eq(row.version)),
                )
                .set((
                    picked.eq(true),
                    picked_by.eq(Some(instance.to_owned())),
                    last_heartbeat.eq(Some(at(now))),
                    version.eq(version + 1),
                )),
            )
            .await?;
        if changed != 1 {
            return Ok(None);
        }
        Ok(Some(Claimed {
            task_name: row.task_name.clone(),
            task_instance: row.task_instance.clone(),
            execution_time: row.execution_time,
            version: row.version + 1,
            consecutive_failures: row.consecutive_failures.unwrap_or(0),
        }))
    }

    /// Stamps the heartbeat of a row this instance holds. `false`: it was taken over.
    pub async fn heartbeat(&self, claimed: &Claimed, now: Instant) -> Result<bool, Error> {
        use scheduled_tasks::*;
        let changed = self
            .provider
            .db()
            .execute(
                diesel::update(
                    table
                        .filter(task_name.eq(claimed.task_name.clone()))
                        .filter(task_instance.eq(claimed.task_instance.clone()))
                        .filter(picked.eq(true))
                        .filter(version.eq(claimed.version)),
                )
                .set(last_heartbeat.eq(Some(at(now)))),
            )
            .await?;
        Ok(changed == 1)
    }

    /// Releases a row after its execution, with its next slot. `false`: it was taken over and
    /// this result is not recorded.
    pub async fn complete(
        &self,
        claimed: &Claimed,
        succeeded: bool,
        done: Instant,
        next: Instant,
    ) -> Result<bool, Error> {
        use scheduled_tasks::*;
        let target = table
            .filter(task_name.eq(claimed.task_name.clone()))
            .filter(task_instance.eq(claimed.task_instance.clone()))
            .filter(version.eq(claimed.version));
        let released = (
            picked.eq(false),
            picked_by.eq(None::<String>),
            last_heartbeat.eq(None::<DbInstant>),
            execution_time.eq(at(next)),
            version.eq(version + 1),
        );
        let mut db = self.provider.db();
        let changed = if succeeded {
            db.execute(diesel::update(target).set((
                released,
                last_success.eq(Some(at(done))),
                consecutive_failures.eq(Some(0)),
            )))
            .await?
        } else {
            db.execute(diesel::update(target).set((
                released,
                last_failure.eq(Some(at(done))),
                consecutive_failures.eq(Some(claimed.consecutive_failures + 1)),
            )))
            .await?
        };
        Ok(changed == 1)
    }

    /// A dead execution, due again now: db-scheduler's revive-dead-execution handler.
    pub async fn revive(&self, row: &Row, now: Instant) -> Result<bool, Error> {
        use scheduled_tasks::*;
        let changed = self
            .provider
            .db()
            .execute(
                diesel::update(
                    table
                        .filter(task_name.eq(row.task_name.clone()))
                        .filter(task_instance.eq(row.task_instance.clone()))
                        .filter(picked.eq(true))
                        .filter(version.eq(row.version)),
                )
                .set((
                    picked.eq(false),
                    picked_by.eq(None::<String>),
                    last_heartbeat.eq(None::<DbInstant>),
                    execution_time.eq(at(now)),
                    version.eq(version + 1),
                )),
            )
            .await?;
        Ok(changed == 1)
    }
}
