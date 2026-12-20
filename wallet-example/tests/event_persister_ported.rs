//! Java's `BaseSingleTableJsonEventPersisterTest`, ported: the event log's writer on its own, on
//! PostgreSQL, MySQL, MariaDB and SQLite. Each case keeps Java's test name. Java's events belong
//! to `Object`, so its rows say `model_type` "Object"; here the caller names the model, and these
//! say "Wallet".

mod common;

use std::collections::{HashMap, HashSet};

use ekbatan::action::{
    EmittedEvent, EventEntity, EventEntityRepository, EventPersister, SingleTableJsonEventPersister,
};
use ekbatan::aio::AsyncDatabaseRegistry;
use ekbatan::{Dialect, Error, Instant, action_params, model_event};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;

use common::{GLOBAL, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

/// Java's `TestModelEvent`.
#[model_event(Wallet)]
pub struct TestModelEvent {
    pub description: String,
    pub event_time: Instant,
    pub count: i32,
    pub amount: Decimal,
    pub reference_id: Uuid,
    pub active: bool,
    pub tags: Vec<String>,
}

/// Java's `TestStatusChangedEvent`.
#[model_event(Wallet)]
pub struct TestStatusChangedEvent {
    pub old_status: String,
    pub new_status: String,
}

/// Java's `TestActionParams`.
#[action_params]
pub struct TestActionParams {
    pub action: String,
    pub priority: i32,
}

mod first_namespace {
    use ekbatan::model_event;
    use wallet_example::model::Wallet;

    #[model_event(Wallet)]
    pub struct CollidingEvent {}
}

mod second_namespace {
    use ekbatan::model_event;
    use wallet_example::model::Wallet;

    #[model_event(Wallet)]
    pub struct CollidingEvent {}
}

/// Java's `ScalarPayloadEvent`, rendered as a bare string (Java: by `@JsonValue`).
#[model_event(Wallet)]
#[serde(into = "String")]
pub struct ScalarPayloadEvent {}

impl From<ScalarPayloadEvent> for String {
    fn from(_: ScalarPayloadEvent) -> String {
        "not-an-object".to_owned()
    }
}

fn params(action: &str, priority: i32) -> String {
    ekbatan::json::to_string(&TestActionParams {
        action: action.to_owned(),
        priority,
    })
    .unwrap()
}

#[allow(clippy::too_many_arguments)]
fn test_event(
    description: &str,
    event_time: Instant,
    count: i32,
    amount: Decimal,
    reference_id: Uuid,
    active: bool,
    tags: &[&str],
) -> TestModelEvent {
    TestModelEvent {
        description: description.to_owned(),
        event_time,
        count,
        amount,
        reference_id,
        active,
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
    }
}

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}

fn now() -> Instant {
    chrono::Utc::now()
}

/// A field of a row's JSON payload.
fn node(payload: &Option<String>, field: &str) -> serde_json::Value {
    let payload: serde_json::Value =
        serde_json::from_str(payload.as_deref().expect("a payload")).unwrap();
    payload[field].clone()
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

struct Persister {
    registry: AsyncDatabaseRegistry,
    persister: SingleTableJsonEventPersister,
}

impl Persister {
    /// Java's `persistActionEvents` on the default shard, in a transaction of its own.
    #[allow(clippy::too_many_arguments)]
    async fn persist(
        &self,
        namespace: &str,
        action_name: &str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &str,
        model_events: &[EmittedEvent<'_>],
        action_event_id: Uuid,
    ) -> Result<(), Error> {
        let manager = self.registry.transaction_manager(GLOBAL).unwrap();
        let mut tx = manager.begin().await.unwrap();
        let written = self
            .persister
            .persist_action_events(
                &mut tx,
                namespace,
                action_name,
                started_date,
                completion_date,
                action_params,
                model_events,
                GLOBAL,
                action_event_id,
            )
            .await;
        match written {
            Ok(()) => tx.commit().await.map(|_| ()),
            Err(error) => {
                tx.rollback().await.unwrap();
                Err(error)
            }
        }
    }

    async fn all(&self) -> Vec<EventEntity> {
        let mut db = self.registry.primary(GLOBAL).unwrap();
        EventEntityRepository::find_all(&mut db).await.unwrap()
    }

    /// Java's `persistAndFetchEvents`: the rows this call wrote.
    async fn persist_and_fetch_events(
        &self,
        namespace: &str,
        action_name: &str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &str,
        model_events: &[EmittedEvent<'_>],
    ) -> Vec<EventEntity> {
        let existing: HashSet<Uuid> = self.all().await.iter().map(|e| e.id).collect();
        self.persist(
            namespace,
            action_name,
            started_date,
            completion_date,
            action_params,
            model_events,
            Uuid::new_v4(),
        )
        .await
        .unwrap();
        self.all()
            .await
            .into_iter()
            .filter(|e| !existing.contains(&e.id))
            .collect()
    }

    /// Java's `assertRejectsInvalidActionParams`.
    async fn assert_rejects_invalid_action_params(&self, action_params: &str) {
        let refused = self
            .persist(
                "com.example.finance",
                "InvalidParamsAction",
                now(),
                now(),
                action_params,
                &[],
                Uuid::new_v4(),
            )
            .await;
        assert!(
            matches!(&refused, Err(Error::Invalid(m))
                if m.contains("action params must serialize to a JSON object")),
            "{action_params}: {refused:?}"
        );
    }
}

fn emitted<'a>(model_id: &'a str, event: &'a dyn ekbatan::AnyModelEvent) -> EmittedEvent<'a> {
    EmittedEvent {
        model_id,
        model_name: "Wallet",
        event,
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let p = Persister {
        registry: cluster.registry().await,
        persister: SingleTableJsonEventPersister::new(),
    };
    let say = |case: &str| println!("[{dialect:?}] {case}");

    should_persist_single_event_with_denormalized_action_context(&p).await;
    say("should_persist_single_event_with_denormalized_action_context");
    should_persist_multiple_events_with_shared_action_context(&p).await;
    say("should_persist_multiple_events_with_shared_action_context");
    should_persist_sentinel_row_for_zero_events(&p).await;
    say("should_persist_sentinel_row_for_zero_events");
    should_persist_mixed_event_types(&p).await;
    say("should_persist_mixed_event_types");
    should_reject_different_event_classes_with_same_simple_name(&p).await;
    say("should_reject_different_event_classes_with_same_simple_name");
    should_persist_namespace_on_every_row(&p).await;
    say("should_persist_namespace_on_every_row");
    should_find_events_by_action_id(&p).await;
    say("should_find_events_by_action_id");
    // Java's `null`, a scalar and a list: in Rust the params come as JSON text.
    p.assert_rejects_invalid_action_params("null").await;
    say("should_reject_null_action_params");
    p.assert_rejects_invalid_action_params(&ekbatan::json::to_string("not-an-object").unwrap())
        .await;
    say("should_reject_scalar_action_params");
    p.assert_rejects_invalid_action_params(
        &ekbatan::json::to_string(&["not", "an", "object"]).unwrap(),
    )
    .await;
    say("should_reject_list_action_params");
    should_reject_an_event_that_does_not_serialize_to_a_json_object(&p).await;
    say("should_reject_an_event_that_does_not_serialize_to_a_json_object");
}

async fn should_persist_single_event_with_denormalized_action_context(p: &Persister) {
    let started_date = at("2025-01-15T10:00:00Z");
    let completion_date = at("2025-01-15T10:00:01Z");
    let model_id = Uuid::new_v4().to_string();
    let event = test_event(
        "wallet created",
        now(),
        42,
        Decimal::new(19999, 2),
        Uuid::new_v4(),
        true,
        &["vip"],
    );

    let events = p
        .persist_and_fetch_events(
            "com.example.finance",
            "CreateWalletAction",
            started_date,
            completion_date,
            &params("create", 5),
            &[emitted(&model_id, &event)],
        )
        .await;

    assert_eq!(events.len(), 1);
    let persisted = &events[0];
    assert!(!persisted.id.is_nil());
    assert_eq!(persisted.namespace, "com.example.finance");
    assert_eq!(persisted.action_name, "CreateWalletAction");
    assert_eq!(persisted.started_date, started_date);
    assert_eq!(persisted.completion_date, completion_date);
    assert_eq!(
        json(&persisted.action_params),
        json(r#"{"action":"create","priority":5}"#)
    );
    assert_eq!(persisted.model_id.as_deref(), Some(&*model_id));
    assert_eq!(persisted.model_type.as_deref(), Some("Wallet"));
    assert_eq!(persisted.event_type.as_deref(), Some("TestModelEvent"));
    assert_eq!(persisted.event_date, completion_date);
    assert_eq!(node(&persisted.payload, "description"), "wallet created");
}

async fn should_persist_multiple_events_with_shared_action_context(p: &Persister) {
    let (model_id1, model_id2) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    let reference_id = Uuid::new_v4();
    let event_time = at("2025-03-10T08:00:00Z");
    let one = test_event(
        "event one",
        event_time,
        1,
        Decimal::new(1000, 2),
        reference_id,
        true,
        &["a"],
    );
    let two = test_event(
        "event two",
        event_time,
        2,
        Decimal::new(2000, 2),
        reference_id,
        false,
        &["b", "c"],
    );

    let persisted = p
        .persist_and_fetch_events(
            "com.example.finance",
            "BatchAction",
            now(),
            now(),
            &params("batch", 3),
            &[emitted(&model_id1, &one), emitted(&model_id2, &two)],
        )
        .await;

    assert_eq!(persisted.len(), 2);
    let action_ids: HashSet<Uuid> = persisted.iter().map(|e| e.action_id).collect();
    assert_eq!(action_ids.len(), 1);
    for e in &persisted {
        assert_eq!(e.namespace, "com.example.finance");
        assert_eq!(e.action_name, "BatchAction");
        assert_eq!(e.event_type.as_deref(), Some("TestModelEvent"));
    }
    let ids: HashSet<Uuid> = persisted.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 2);
}

async fn should_persist_sentinel_row_for_zero_events(p: &Persister) {
    let started_date = at("2025-06-01T12:00:00Z");
    let completion_date = at("2025-06-01T12:00:01Z");

    let persisted = p
        .persist_and_fetch_events(
            "com.example.finance",
            "NoOpAction",
            started_date,
            completion_date,
            &params("noop", 0),
            &[],
        )
        .await;

    assert_eq!(persisted.len(), 1);
    let sentinel = &persisted[0];
    assert_eq!(sentinel.namespace, "com.example.finance");
    assert_eq!(sentinel.action_name, "NoOpAction");
    assert_eq!(sentinel.started_date, started_date);
    assert_eq!(sentinel.completion_date, completion_date);
    assert_eq!(
        json(&sentinel.action_params),
        json(r#"{"action":"noop","priority":0}"#)
    );
    assert_eq!(sentinel.model_id, None);
    assert_eq!(sentinel.model_type, None);
    assert_eq!(sentinel.event_type, None);
    assert_eq!(sentinel.payload, None);
}

async fn should_persist_mixed_event_types(p: &Persister) {
    let model_id = Uuid::new_v4().to_string();
    let created = test_event(
        "created",
        at("2025-04-20T14:00:00Z"),
        1,
        Decimal::ONE,
        Uuid::new_v4(),
        true,
        &[],
    );
    let status = TestStatusChangedEvent {
        old_status: "ACTIVE".to_owned(),
        new_status: "SUSPENDED".to_owned(),
    };

    let persisted = p
        .persist_and_fetch_events(
            "com.example.finance",
            "MixedAction",
            now(),
            now(),
            &params("mixed", 2),
            &[emitted(&model_id, &created), emitted(&model_id, &status)],
        )
        .await;

    assert_eq!(persisted.len(), 2);
    let by_type: HashMap<&str, &EventEntity> = persisted
        .iter()
        .map(|e| (e.event_type.as_deref().unwrap(), e))
        .collect();
    let test_model_event = by_type["TestModelEvent"];
    assert_eq!(test_model_event.model_id.as_deref(), Some(&*model_id));
    assert_eq!(node(&test_model_event.payload, "description"), "created");
    let status_changed_event = by_type["TestStatusChangedEvent"];
    assert_eq!(status_changed_event.model_id.as_deref(), Some(&*model_id));
    assert_eq!(node(&status_changed_event.payload, "oldStatus"), "ACTIVE");
    assert_eq!(
        node(&status_changed_event.payload, "newStatus"),
        "SUSPENDED"
    );
}

async fn should_reject_different_event_classes_with_same_simple_name(p: &Persister) {
    let (first, second) = (
        first_namespace::CollidingEvent {},
        second_namespace::CollidingEvent {},
    );

    let refused = p
        .persist(
            "com.example.finance",
            "CollisionAction",
            now(),
            now(),
            &params("collision", 1),
            &[emitted("first-id", &first), emitted("second-id", &second)],
            Uuid::new_v4(),
        )
        .await;

    let Err(Error::Invalid(message)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(
        message.contains("Event type simple name collision: CollidingEvent"),
        "{message}"
    );
    assert!(
        message.contains(std::any::type_name::<first_namespace::CollidingEvent>()),
        "{message}"
    );
    assert!(
        message.contains(std::any::type_name::<second_namespace::CollidingEvent>()),
        "{message}"
    );
}

async fn should_persist_namespace_on_every_row(p: &Persister) {
    let reference_id = Uuid::new_v4();
    let event_time = now();
    let e1 = test_event("e1", event_time, 1, Decimal::ZERO, reference_id, true, &[]);
    let e2 = test_event("e2", event_time, 2, Decimal::ZERO, reference_id, true, &[]);
    let (id1, id2) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());

    let persisted = p
        .persist_and_fetch_events(
            "com.example.payments",
            "MultiAction",
            now(),
            now(),
            &params("multi", 0),
            &[emitted(&id1, &e1), emitted(&id2, &e2)],
        )
        .await;

    assert_eq!(persisted.len(), 2);
    assert!(
        persisted
            .iter()
            .all(|e| e.namespace == "com.example.payments")
    );
}

async fn should_find_events_by_action_id(p: &Persister) {
    let action_event_id = Uuid::new_v4();
    let event = test_event(
        "findable",
        now(),
        1,
        Decimal::ONE,
        Uuid::new_v4(),
        true,
        &[],
    );
    let model_id = Uuid::new_v4().to_string();
    p.persist(
        "com.example.finance",
        "FindAction",
        now(),
        now(),
        &params("find", 1),
        &[emitted(&model_id, &event)],
        action_event_id,
    )
    .await
    .unwrap();

    let mut db = p.registry.primary(GLOBAL).unwrap();
    let found = EventEntityRepository::find_by_action_id(&mut db, action_event_id)
        .await
        .unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action_id, action_event_id);
    assert_eq!(found[0].action_name, "FindAction");
    assert_eq!(node(&found[0].payload, "description"), "findable");
}

async fn should_reject_an_event_that_does_not_serialize_to_a_json_object(p: &Persister) {
    let event = ScalarPayloadEvent {};

    let refused = p
        .persist(
            "com.example.finance",
            "ScalarPayloadAction",
            now(),
            now(),
            &params("deposit", 1),
            &[emitted("model-1", &event)],
            Uuid::new_v4(),
        )
        .await;

    assert!(
        matches!(&refused, Err(Error::Invalid(m)) if m.contains("event must serialize to a JSON object")),
        "{refused:?}"
    );
}
