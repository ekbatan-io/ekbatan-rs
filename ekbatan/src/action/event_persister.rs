//! Java's `EventPersister` and `SingleTableJsonEventPersister`: the action's row(s) in
//! `eventlog.events`, written in the same transaction as the action's changes.

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Mutex;

use diesel::prelude::*;
use futures_util::future::BoxFuture;
use uuid::Uuid;

use crate::AsyncDb;
use opentelemetry::KeyValue;

use crate::persistence::eventlog::execute_eventlog_on;
use crate::persistence::tables::events;
use crate::repository::rows_per_statement;
use crate::telemetry::{FutureExt, Span};
use crate::{
    AnyConnection, AnyModelEvent, AsyncTransaction, DbJson, DbUuid, Error, Instant, ShardIdentifier,
};

/// One event as the event log receives it: the event and the model it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct EmittedEvent<'a> {
    /// The model's id, as text: Java's `modelId`.
    pub model_id: &'a str,
    /// The model's simple type name: Java's `modelName`, the `model_type` column.
    pub model_name: &'a str,
    pub event: &'a dyn AnyModelEvent,
}

/// Writes an action's events: Java's `EventPersister`. Called once per shard, inside that
/// shard's transaction, after the action's changes there.
pub trait EventPersister: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    fn persist_action_events<'a>(
        &'a self,
        tx: &'a mut AsyncTransaction,
        namespace: &'a str,
        action_name: &'a str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &'a str,
        model_events: &'a [EmittedEvent<'a>],
        shard: ShardIdentifier,
        action_event_id: Uuid,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

/// The default `EventPersister`: one row per event in `eventlog.events`, with the action's
/// params and the event's payload as JSON; one row with no event when the action emitted none.
#[derive(Default)]
pub struct SingleTableJsonEventPersister {
    event_types_by_simple_name: Mutex<HashMap<&'static str, (TypeId, &'static str)>>,
}

impl SingleTableJsonEventPersister {
    pub fn new() -> Self {
        SingleTableJsonEventPersister::default()
    }

    /// The event's simple type name; two event types with one simple name are refused, as a
    /// reader routes on that name alone.
    fn event_type_name(&self, event: &dyn AnyModelEvent) -> Result<&'static str, Error> {
        let name = event.event_type();
        let id = (event.as_any().type_id(), event.type_path());
        let mut seen = self
            .event_types_by_simple_name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = *seen.entry(name).or_insert(id);
        if previous.0 != id.0 {
            return Err(Error::Invalid(format!(
                "Event type simple name collision: {name} maps to both {} and {}",
                previous.1, id.1
            )));
        }
        Ok(name)
    }
}

impl EventPersister for SingleTableJsonEventPersister {
    fn persist_action_events<'a>(
        &'a self,
        tx: &'a mut AsyncTransaction,
        namespace: &'a str,
        action_name: &'a str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &'a str,
        model_events: &'a [EmittedEvent<'a>],
        _shard: ShardIdentifier,
        action_event_id: Uuid,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let span = Span::start(
            "ekbatan.event.persist",
            vec![
                KeyValue::new("ekbatan.action.name", action_name.to_owned()),
                KeyValue::new("ekbatan.event.count", model_events.len() as i64),
            ],
        );
        let cx = span.context();
        Box::pin(
            async move {
                let written = async {
                    params_object(action_params)?;
                    let mut rows = Vec::new();
                    if model_events.is_empty() {
                        rows.push(EventEntity {
                            id: Uuid::new_v4(),
                            namespace: namespace.to_owned(),
                            action_id: action_event_id,
                            action_name: action_name.to_owned(),
                            action_params: action_params.to_owned(),
                            started_date,
                            completion_date,
                            model_id: None,
                            model_type: None,
                            event_type: None,
                            payload: None,
                            event_date: completion_date,
                            delivered: false,
                        });
                    }
                    for emitted in model_events {
                        rows.push(EventEntity {
                            id: Uuid::new_v4(),
                            namespace: namespace.to_owned(),
                            action_id: action_event_id,
                            action_name: action_name.to_owned(),
                            action_params: action_params.to_owned(),
                            started_date,
                            completion_date,
                            model_id: Some(emitted.model_id.to_owned()),
                            model_type: Some(emitted.model_name.to_owned()),
                            event_type: Some(self.event_type_name(emitted.event)?.to_owned()),
                            payload: Some(event_payload(emitted)?),
                            event_date: completion_date,
                            delivered: false,
                        });
                    }
                    EventEntityRepository::add_all_no_result(&mut tx.db(), &rows).await
                }
                .await;
                span.finish(written)
            }
            .with_context(cx),
        )
    }
}

/// The action's params must be a JSON object, as Java's must: every row of the action carries
/// them, and a handler reads them back as the action's params.
fn params_object(action_params: &str) -> Result<(), Error> {
    if action_params.trim_start().starts_with('{') {
        Ok(())
    } else {
        Err(Error::Invalid(
            "action params must serialize to a JSON object; use a struct with named fields for \
             them, not a unit, a scalar or a list"
                .to_owned(),
        ))
    }
}

/// An event's payload as Java's Jackson writes it: `modelId` and `modelName` first, then the
/// event's own fields in declaration order.
pub fn event_payload(emitted: &EmittedEvent<'_>) -> Result<String, Error> {
    let fields = emitted.event.to_json()?;
    let Some(rest) = fields.strip_prefix('{') else {
        return Err(Error::Invalid(
            "event must serialize to a JSON object; check for a custom Serialize rendering it \
             as a scalar/list"
                .to_owned(),
        ));
    };
    refuse_model_keys(emitted, &fields)?;
    let mut payload = String::with_capacity(fields.len() + 64);
    payload.push_str("{\"modelId\":");
    payload.push_str(&serde_json::to_string(emitted.model_id)?);
    payload.push_str(",\"modelName\":");
    payload.push_str(&serde_json::to_string(emitted.model_name)?);
    if rest != "}" {
        payload.push(',');
    }
    payload.push_str(rest);
    Ok(payload)
}

/// The payload's `modelId` and `modelName` come from the model the event is attached to. An event
/// whose own JSON has either key would write it twice, and PostgreSQL and MySQL keep the last:
/// the event's value would replace the model's. `#[model_event]` refuses a field written under
/// those names; this catches the rest (a `#[serde(flatten)]` field, a container attribute, a
/// hand-written `to_json`). Only the top level counts: a nested object may have them.
fn refuse_model_keys(emitted: &EmittedEvent<'_>, fields: &str) -> Result<(), Error> {
    use serde::de::{Deserialize, Deserializer, IgnoredAny};

    fn present<'de, D: Deserializer<'de>>(value: D) -> Result<bool, D::Error> {
        IgnoredAny::deserialize(value).map(|_| true)
    }

    #[derive(serde::Deserialize)]
    struct Keys {
        #[serde(rename = "modelId", default, deserialize_with = "present")]
        model_id: bool,
        #[serde(rename = "modelName", default, deserialize_with = "present")]
        model_name: bool,
    }

    let keys: Keys = serde_json::from_str(fields)?;
    let key = match (keys.model_id, keys.model_name) {
        (true, _) => "modelId",
        (_, true) => "modelName",
        _ => return Ok(()),
    };
    Err(Error::Invalid(format!(
        "event {} writes its own `{key}`, which the event log writes from the model the event is \
         attached to ({} {}); rename it",
        emitted.event.event_type(),
        emitted.model_name,
        emitted.model_id,
    )))
}

/// One row of `eventlog.events`: Java's `EventEntity`. JSON columns as text.
#[derive(Clone, Debug, PartialEq)]
pub struct EventEntity {
    pub id: Uuid,
    pub namespace: String,
    pub action_id: Uuid,
    pub action_name: String,
    pub action_params: String,
    pub started_date: Instant,
    pub completion_date: Instant,
    pub model_id: Option<String>,
    pub model_type: Option<String>,
    pub event_type: Option<String>,
    pub payload: Option<String>,
    pub event_date: Instant,
    pub delivered: bool,
}

/// The columns of `EventRow`: the values one event row carries in an INSERT.
const EVENT_COLUMNS: usize = 13;

/// One multi-row INSERT of `entities`.
async fn insert_events(db: &mut AsyncDb<'_>, entities: &[EventEntity]) -> Result<(), Error> {
    if entities.is_empty() {
        return Ok(());
    }
    let rows: Vec<EventRow> = entities.iter().map(EventRow::from).collect();
    let insert = diesel::insert_into(events::table).values(rows);
    let schema = db.renamed_eventlog();
    let schema = schema.as_deref();
    db.with_connection(async move |connection| {
        match connection {
            AnyConnection::Postgresql(connection) => {
                execute_eventlog_on(connection, insert, schema).await?
            }
            AnyConnection::Mysql(connection) => {
                execute_eventlog_on(connection, insert, schema).await?
            }
            AnyConnection::Mariadb(connection) => {
                execute_eventlog_on(connection, insert, schema).await?
            }
            // Diesel writes SQLite's multi-row INSERT on its blocking connection only.
            AnyConnection::Sqlite(connection) => {
                connection
                    .spawn_blocking(move |connection| {
                        diesel::RunQueryDsl::execute(insert, connection)
                    })
                    .await?
            }
        };
        Ok(())
    })
    .await
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = events)]
// A `None` is written as NULL, as Java's jOOQ writes it, not as `DEFAULT` (the columns' default
// is NULL either way): SQLite has no `DEFAULT` in a multi-row INSERT, and Diesel would write
// such a batch row by row in a transaction of its own.
#[diesel(treat_none_as_default_value = false)]
struct EventRow {
    id: DbUuid,
    namespace: String,
    action_id: DbUuid,
    action_name: String,
    action_params: DbJson,
    started_date: chrono::NaiveDateTime,
    completion_date: chrono::NaiveDateTime,
    model_id: Option<String>,
    model_type: Option<String>,
    event_type: Option<String>,
    payload: Option<DbJson>,
    event_date: chrono::NaiveDateTime,
    delivered: bool,
}

impl From<EventRow> for EventEntity {
    fn from(row: EventRow) -> Self {
        EventEntity {
            id: row.id.0,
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
            delivered: row.delivered,
        }
    }
}

impl From<&EventEntity> for EventRow {
    fn from(entity: &EventEntity) -> Self {
        EventRow {
            id: DbUuid(entity.id),
            namespace: entity.namespace.clone(),
            action_id: DbUuid(entity.action_id),
            action_name: entity.action_name.clone(),
            action_params: DbJson(entity.action_params.clone()),
            started_date: entity.started_date.naive_utc(),
            completion_date: entity.completion_date.naive_utc(),
            model_id: entity.model_id.clone(),
            model_type: entity.model_type.clone(),
            event_type: entity.event_type.clone(),
            payload: entity.payload.clone().map(DbJson),
            event_date: entity.event_date.naive_utc(),
            delivered: entity.delivered,
        }
    }
}

/// `eventlog.events`: a schema on PostgreSQL, its own database on MySQL and MariaDB.
/// Java's `EventEntityRepository`.
pub struct EventEntityRepository;

impl EventEntityRepository {
    /// One multi-row INSERT (on each database's own connection: the multi-connection can't
    /// write one); more rows than one statement can carry go in several, one after another, on
    /// the db it was given. No transaction is opened for them: inside the caller's transaction
    /// (an action's, the fan-out job's) they join it; with none open, a failed one leaves the
    /// ones before it saved.
    pub async fn add_all_no_result(
        db: &mut AsyncDb<'_>,
        entities: &[EventEntity],
    ) -> Result<(), Error> {
        for chunk in entities.chunks(rows_per_statement(db.dialect(), EVENT_COLUMNS)) {
            insert_events(db, chunk).await?;
        }
        Ok(())
    }

    /// Every row, in no particular order.
    pub async fn find_all(db: &mut AsyncDb<'_>) -> Result<Vec<EventEntity>, Error> {
        let rows: Vec<EventRow> = db
            .load_eventlog(events::table.select(EventRow::as_select()))
            .await?;
        Ok(rows.into_iter().map(EventEntity::from).collect())
    }

    /// The rows of one action execution.
    pub async fn find_by_action_id(
        db: &mut AsyncDb<'_>,
        action_id: Uuid,
    ) -> Result<Vec<EventEntity>, Error> {
        let rows: Vec<EventRow> = db
            .load_eventlog(
                events::table
                    .filter(events::action_id.eq(DbUuid(action_id)))
                    .select(EventRow::as_select()),
            )
            .await?;
        Ok(rows.into_iter().map(EventEntity::from).collect())
    }

    pub async fn count(db: &mut AsyncDb<'_>) -> Result<i64, Error> {
        db.get_result_eventlog(events::table.count()).await
    }

    /// Up to `limit` undelivered events of the given types, oldest first: Java's
    /// `findUndelivered`. Rows with no event (an action that emitted none) never match.
    pub async fn find_undelivered(
        db: &mut AsyncDb<'_>,
        event_types: &[String],
        limit: u64,
    ) -> Result<Vec<EventEntity>, Error> {
        if event_types.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<EventRow> = db
            .load_eventlog(
                events::table
                    .filter(events::delivered.eq(false))
                    .filter(events::event_type.eq_any(event_types.to_vec()))
                    .order(events::event_date.asc())
                    .limit(limit as i64)
                    .select(EventRow::as_select()),
            )
            .await?;
        Ok(rows.into_iter().map(EventEntity::from).collect())
    }

    /// Java's `markDelivered`.
    pub async fn mark_delivered(db: &mut AsyncDb<'_>, ids: &[Uuid]) -> Result<u64, Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        let ids: Vec<DbUuid> = ids.iter().copied().map(DbUuid).collect();
        let changed = db
            .execute_eventlog(
                diesel::update(events::table.filter(events::id.eq_any(ids)))
                    .set(events::delivered.eq(true)),
            )
            .await?;
        Ok(changed as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An event written by hand, whose JSON is given as is: a `to_json` of an app's own, or a
    /// `#[serde(transparent)]` on a `#[model_event]` struct, can write something other than an
    /// object of its fields.
    #[derive(Debug)]
    struct Written(&'static str);

    impl AnyModelEvent for Written {
        fn to_json(&self) -> Result<String, Error> {
            Ok(self.0.to_owned())
        }
    }

    fn payload(json: &'static str) -> Result<String, Error> {
        event_payload(&EmittedEvent {
            model_id: "w-1",
            model_name: "Wallet",
            event: &Written(json),
        })
    }

    /// Java's `should_reject_null_action_params`, `..._scalar_...` and `..._list_...`: params
    /// that are not a JSON object are refused (with no database: the rule comes first).
    #[test]
    fn params_must_be_a_json_object() {
        for refused in [
            "null",
            "\"not-an-object\"",
            "[\"not\",\"an\",\"object\"]",
            "5",
        ] {
            let message = params_object(refused).unwrap_err().to_string();
            assert!(
                message.starts_with("action params must serialize to a JSON object"),
                "{refused}: {message}"
            );
        }
        params_object(r#"{"action":"create","priority":5}"#).unwrap();
        params_object("{}").unwrap();
    }

    #[test]
    fn the_model_comes_first_then_the_events_own_fields() {
        assert_eq!(
            payload(r#"{"amount":5,"note":"x"}"#).unwrap(),
            r#"{"modelId":"w-1","modelName":"Wallet","amount":5,"note":"x"}"#
        );
        assert_eq!(
            payload("{}").unwrap(),
            r#"{"modelId":"w-1","modelName":"Wallet"}"#
        );
    }

    #[test]
    fn an_event_that_writes_its_own_model_id_or_model_name_is_refused() {
        for json in [
            r#"{"modelId":"not-the-wallet"}"#,
            r#"{"amount":5,"modelId":null}"#,
            r#"{"modelName":"Purse","amount":5}"#,
            r#"{"model\u0049d":"escaped"}"#,
        ] {
            let refused = payload(json).unwrap_err();
            assert!(
                matches!(&refused, Error::Invalid(m) if m.contains("writes its own `model")
                    && m.contains("(Wallet w-1)")),
                "{json}: {refused:?}"
            );
        }
    }

    #[test]
    fn nested_objects_may_have_those_keys() {
        assert_eq!(
            payload(r#"{"source":{"modelId":"other","modelName":"Purse"}}"#).unwrap(),
            r#"{"modelId":"w-1","modelName":"Wallet","source":{"modelId":"other","modelName":"Purse"}}"#
        );
    }

    #[test]
    fn an_event_that_is_not_a_json_object_is_refused() {
        for json in ["null", "5", r#""text""#, "[1,2]"] {
            assert!(matches!(payload(json), Err(Error::Invalid(_))), "{json}");
        }
    }
}
