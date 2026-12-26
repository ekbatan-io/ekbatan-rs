//! Java's `EventNotification`, `EventNotificationState` and `EventNotificationRepository`: one
//! row per (event, handler) in `eventlog.event_notifications`.

use diesel::prelude::*;
use uuid::Uuid;

use crate::AsyncDb;
use crate::persistence::eventlog::execute_eventlog_on;
use crate::persistence::tables::event_notifications;
use crate::repository::rows_per_statement;
use crate::{AnyConnection, DbJson, DbUuid, Error, Instant, truncate_to_micros};

/// A notification's state: Java's `EventNotificationState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventNotificationState {
    Pending,
    Succeeded,
    Failed,
    Expired,
}

impl EventNotificationState {
    pub fn as_str(self) -> &'static str {
        match self {
            EventNotificationState::Pending => "PENDING",
            EventNotificationState::Succeeded => "SUCCEEDED",
            EventNotificationState::Failed => "FAILED",
            EventNotificationState::Expired => "EXPIRED",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "PENDING" => Some(EventNotificationState::Pending),
            "SUCCEEDED" => Some(EventNotificationState::Succeeded),
            "FAILED" => Some(EventNotificationState::Failed),
            "EXPIRED" => Some(EventNotificationState::Expired),
            _ => None,
        }
    }
}

/// One delivery of one event to one handler: Java's `EventNotification`. A copy of the event's
/// row, so the handler needs nothing else; JSON columns as text.
#[derive(Clone, Debug, PartialEq)]
pub struct EventNotification {
    pub id: Uuid,
    pub event_id: Uuid,
    pub handler_name: String,
    pub namespace: String,
    pub action_id: Uuid,
    pub action_name: String,
    pub action_params: String,
    pub started_date: Instant,
    pub completion_date: Instant,
    pub model_id: Option<String>,
    pub model_type: Option<String>,
    pub event_type: String,
    pub payload: Option<String>,
    pub event_date: Instant,
    pub state: EventNotificationState,
    pub attempts: i32,
    pub next_retry_at: Instant,
    pub created_date: Instant,
    pub updated_date: Instant,
}

/// The columns of `Row`: the values one notification row carries in an INSERT.
const NOTIFICATION_COLUMNS: usize = 19;

/// One multi-row INSERT of `notifications`, skipping any whose (event, handler) has a row
/// already: Java's `ON CONFLICT DO NOTHING` on PostgreSQL and `INSERT IGNORE` on MySQL and
/// MariaDB (jOOQ's `onConflictDoNothing`); `ON CONFLICT DO NOTHING` on SQLite too, which, unlike
/// its `INSERT OR IGNORE`, skips only a row that is there already.
async fn insert_notifications(
    db: &mut AsyncDb<'_>,
    notifications: &[EventNotification],
) -> Result<(), Error> {
    if notifications.is_empty() {
        return Ok(());
    }
    let values: Vec<Row> = notifications.iter().map(Row::from).collect();
    let schema = db.renamed_eventlog();
    let schema = schema.as_deref();
    db.with_connection(async move |connection| {
        match connection {
            AnyConnection::Postgresql(connection) => {
                let insert = diesel::insert_into(event_notifications::table)
                    .values(values)
                    .on_conflict_do_nothing();
                execute_eventlog_on(connection, insert, schema).await?
            }
            AnyConnection::Mysql(connection) => {
                let insert =
                    diesel::insert_or_ignore_into(event_notifications::table).values(values);
                execute_eventlog_on(connection, insert, schema).await?
            }
            AnyConnection::Mariadb(connection) => {
                let insert =
                    diesel::insert_or_ignore_into(event_notifications::table).values(values);
                execute_eventlog_on(connection, insert, schema).await?
            }
            // Diesel writes SQLite's multi-row INSERT on its blocking connection only.
            AnyConnection::Sqlite(connection) => {
                connection
                    .spawn_blocking(move |connection| {
                        diesel::RunQueryDsl::execute(
                            diesel::insert_into(event_notifications::table)
                                .values(values)
                                .on_conflict_do_nothing(),
                            connection,
                        )
                    })
                    .await?
            }
        };
        Ok(())
    })
    .await
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = event_notifications)]
// A `None` is written as NULL, as Java's jOOQ writes it, not as `DEFAULT` (the columns' default
// is NULL either way): SQLite has no `DEFAULT` in a multi-row INSERT, and Diesel would write
// such a batch row by row in a transaction of its own.
#[diesel(treat_none_as_default_value = false)]
struct Row {
    id: DbUuid,
    event_id: DbUuid,
    handler_name: String,
    namespace: String,
    action_id: DbUuid,
    action_name: String,
    action_params: DbJson,
    started_date: chrono::NaiveDateTime,
    completion_date: chrono::NaiveDateTime,
    model_id: Option<String>,
    model_type: Option<String>,
    event_type: String,
    payload: Option<DbJson>,
    event_date: chrono::NaiveDateTime,
    state: String,
    attempts: i32,
    next_retry_at: chrono::NaiveDateTime,
    created_date: chrono::NaiveDateTime,
    updated_date: chrono::NaiveDateTime,
}

impl TryFrom<Row> for EventNotification {
    type Error = Error;

    fn try_from(row: Row) -> Result<Self, Error> {
        Ok(EventNotification {
            id: row.id.0,
            event_id: row.event_id.0,
            handler_name: row.handler_name,
            namespace: row.namespace,
            action_id: row.action_id.0,
            action_name: row.action_name,
            action_params: row.action_params.0,
            started_date: row.started_date.and_utc(),
            completion_date: row.completion_date.and_utc(),
            model_id: row.model_id,
            model_type: row.model_type,
            event_type: row.event_type,
            payload: row.payload.map(|payload| payload.0),
            event_date: row.event_date.and_utc(),
            state: EventNotificationState::parse(&row.state).ok_or_else(|| {
                Error::Mapping(format!("unknown notification state {:?}", row.state))
            })?,
            attempts: row.attempts,
            next_retry_at: row.next_retry_at.and_utc(),
            created_date: row.created_date.and_utc(),
            updated_date: row.updated_date.and_utc(),
        })
    }
}

impl From<&EventNotification> for Row {
    fn from(n: &EventNotification) -> Self {
        Row {
            id: DbUuid(n.id),
            event_id: DbUuid(n.event_id),
            handler_name: n.handler_name.clone(),
            namespace: n.namespace.clone(),
            action_id: DbUuid(n.action_id),
            action_name: n.action_name.clone(),
            action_params: DbJson(n.action_params.clone()),
            started_date: naive(n.started_date),
            completion_date: naive(n.completion_date),
            model_id: n.model_id.clone(),
            model_type: n.model_type.clone(),
            event_type: n.event_type.clone(),
            payload: n.payload.clone().map(DbJson),
            event_date: naive(n.event_date),
            state: n.state.as_str().to_owned(),
            attempts: n.attempts,
            next_retry_at: naive(n.next_retry_at),
            created_date: naive(n.created_date),
            updated_date: naive(n.updated_date),
        }
    }
}

fn naive(at: Instant) -> chrono::NaiveDateTime {
    truncate_to_micros(at).naive_utc()
}

fn rows(rows: Vec<Row>) -> Result<Vec<EventNotification>, Error> {
    rows.into_iter().map(EventNotification::try_from).collect()
}

/// `eventlog.event_notifications`: Java's `EventNotificationRepository`.
pub struct EventNotificationRepository;

impl EventNotificationRepository {
    /// One multi-row INSERT (on each database's own connection: the multi-connection can't
    /// write one); more rows than one statement can carry go in several, one after another, on
    /// the db it was given. A notification whose (event, handler) has a row already is skipped,
    /// as Java's: a fan-out reading a replica that is behind may meet an event twice. No
    /// transaction is opened for them: inside the caller's transaction (an action's, the
    /// fan-out job's) they join it; with none open, a failed one leaves the ones before it
    /// saved.
    pub async fn add_all_no_result(
        db: &mut AsyncDb<'_>,
        notifications: &[EventNotification],
    ) -> Result<(), Error> {
        for chunk in notifications.chunks(rows_per_statement(db.dialect(), NOTIFICATION_COLUMNS)) {
            insert_notifications(db, chunk).await?;
        }
        Ok(())
    }

    /// Up to `limit` PENDING or FAILED notifications due by `now`, soonest first: Java's
    /// `findDue`.
    pub async fn find_due(
        db: &mut AsyncDb<'_>,
        limit: u64,
        now: Instant,
    ) -> Result<Vec<EventNotification>, Error> {
        rows(
            db.load_eventlog(
                event_notifications::table
                    .filter(event_notifications::state.eq_any(vec![
                        EventNotificationState::Pending.as_str().to_owned(),
                        EventNotificationState::Failed.as_str().to_owned(),
                    ]))
                    .filter(event_notifications::next_retry_at.le(naive(now)))
                    .order(event_notifications::next_retry_at.asc())
                    .limit(limit as i64)
                    .select(Row::as_select()),
            )
            .await?,
        )
    }

    /// Every notification of one event.
    pub async fn find_by_event_id(
        db: &mut AsyncDb<'_>,
        event_id: Uuid,
    ) -> Result<Vec<EventNotification>, Error> {
        rows(
            db.load_eventlog(
                event_notifications::table
                    .filter(event_notifications::event_id.eq(DbUuid(event_id)))
                    .select(Row::as_select()),
            )
            .await?,
        )
    }

    /// Every notification.
    pub async fn find_all(db: &mut AsyncDb<'_>) -> Result<Vec<EventNotification>, Error> {
        rows(
            db.load_eventlog(event_notifications::table.select(Row::as_select()))
                .await?,
        )
    }

    async fn set(
        db: &mut AsyncDb<'_>,
        ids: &[Uuid],
        state: EventNotificationState,
        count_attempt: bool,
        next_retry_at: Option<Instant>,
        now: Instant,
    ) -> Result<u64, Error> {
        use event_notifications::{attempts, updated_date};
        if ids.is_empty() {
            return Ok(0);
        }
        let ids: Vec<DbUuid> = ids.iter().copied().map(DbUuid).collect();
        let target = event_notifications::table.filter(event_notifications::id.eq_any(ids));
        let state = event_notifications::state.eq(state.as_str().to_owned());
        let now = updated_date.eq(naive(now));
        let changed = match (count_attempt, next_retry_at) {
            (true, Some(next)) => {
                db.execute_eventlog(diesel::update(target).set((
                    state,
                    now,
                    attempts.eq(attempts + 1),
                    event_notifications::next_retry_at.eq(naive(next)),
                )))
                .await?
            }
            (true, None) => {
                db.execute_eventlog(diesel::update(target).set((
                    state,
                    now,
                    attempts.eq(attempts + 1),
                )))
                .await?
            }
            (false, Some(next)) => {
                db.execute_eventlog(diesel::update(target).set((
                    state,
                    now,
                    event_notifications::next_retry_at.eq(naive(next)),
                )))
                .await?
            }
            (false, None) => {
                db.execute_eventlog(diesel::update(target).set((state, now)))
                    .await?
            }
        };
        Ok(changed as u64)
    }
    /// Java's `markSucceededAll`: SUCCEEDED, one more attempt.
    pub async fn mark_succeeded_all(
        db: &mut AsyncDb<'_>,
        ids: &[Uuid],
        now: Instant,
    ) -> Result<u64, Error> {
        Self::set(db, ids, EventNotificationState::Succeeded, true, None, now).await
    }

    /// Java's `markFailedBucket`: FAILED, one more attempt, retried at `next_retry_at`.
    pub async fn mark_failed_bucket(
        db: &mut AsyncDb<'_>,
        ids: &[Uuid],
        next_retry_at: Instant,
        now: Instant,
    ) -> Result<u64, Error> {
        Self::set(
            db,
            ids,
            EventNotificationState::Failed,
            true,
            Some(next_retry_at),
            now,
        )
        .await
    }

    /// Java's `markExpiredAllPreflight`: EXPIRED before running (no attempt counted).
    pub async fn mark_expired_all_preflight(
        db: &mut AsyncDb<'_>,
        ids: &[Uuid],
        now: Instant,
    ) -> Result<u64, Error> {
        Self::set(db, ids, EventNotificationState::Expired, false, None, now).await
    }

    /// Java's `markExpiredAllPostFailure`: EXPIRED after a failed attempt.
    pub async fn mark_expired_all_post_failure(
        db: &mut AsyncDb<'_>,
        ids: &[Uuid],
        now: Instant,
    ) -> Result<u64, Error> {
        Self::set(db, ids, EventNotificationState::Expired, true, None, now).await
    }
}
