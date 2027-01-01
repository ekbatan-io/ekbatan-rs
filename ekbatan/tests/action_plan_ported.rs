//! Java's `ActionPlanTest` (ekbatan-core), case for case, with Java's `TestModel` and
//! `TestProduct`.
//!
//! Java's plan keeps each type's changes in a map keyed by id and hands back the very object
//! staged (`isSameAs`); Rust's keeps them in staging order and hands back an equal value (the
//! plan holds a clone). The null cases and the unmodifiable-map case have no Rust form: they are
//! in docs/JAVA-TESTS-LEDGER.md as n/a, with the reason.

use ekbatan::action::ActionPlan;
use ekbatan::{Clock, SystemClock};
use ekbatan::{Error, Id, Instant, Model, Persistable, model, model_event};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestState {
    Active,
    Deleted,
}

#[model_event(TestModel)]
pub struct TestCreatedEvent {
    pub name: String,
}

#[model(id = Id<TestModel>, state = TestState)]
pub struct TestModel {
    pub name: String,
}

impl TestModel {
    /// Java's `createTestModel`.
    fn create_test_model(name: &str, created_date: Instant) -> TestModelBuilder {
        TestModelBuilder::new()
            .id(Id::random())
            .state(TestState::Active)
            .name(name.to_owned())
            .created_date(created_date)
            .with_initial_version()
            .with_event(TestCreatedEvent {
                name: name.to_owned(),
            })
    }
}

#[model_event(TestProduct)]
pub struct TestProductCreatedEvent {
    pub sku: String,
}

#[model(id = Id<TestProduct>, state = TestState)]
pub struct TestProduct {
    pub sku: String,
}

impl TestProduct {
    /// Java's `createTestProduct`.
    fn create_test_product(sku: &str, created_date: Instant) -> TestProductBuilder {
        TestProductBuilder::new()
            .id(Id::random())
            .state(TestState::Active)
            .sku(sku.to_owned())
            .created_date(created_date)
            .with_initial_version()
            .with_event(TestProductCreatedEvent {
                sku: sku.to_owned(),
            })
    }
}

fn instant() -> Instant {
    SystemClock.instant()
}

/// `testModel().id(Id.random(...)).state(ACTIVE).name("test").createdDate(...)
/// .withInitialVersion().build()`.
fn existing() -> TestModel {
    TestModelBuilder::new()
        .id(Id::random())
        .state(TestState::Active)
        .name("test".to_owned())
        .created_date(instant())
        .with_initial_version()
        .build()
        .unwrap()
}

#[test]
fn empty_plan_has_no_changes() {
    let plan = ActionPlan::new();

    assert!(!plan.has_changes());
    assert_eq!(plan.changes().count(), 0);
}

#[test]
fn add_registers_addition() {
    let mut plan = ActionPlan::new();
    let model = TestModel::create_test_model("test", instant())
        .build()
        .unwrap();

    plan.add(model.clone()).unwrap();

    assert!(plan.has_changes());
    assert_eq!(plan.additions::<TestModel>().len(), 1);
    // Java's `additions(type).get(model.id)` is the very object; here an equal one.
    let staged = &plan.additions::<TestModel>()[0];
    assert_eq!(staged.id(), model.id());
    assert_eq!(staged, &model);
}

#[test]
fn add_returns_the_entity() {
    let mut plan = ActionPlan::new();
    let model = TestModel::create_test_model("test", instant())
        .build()
        .unwrap();

    let result = plan.add(model.clone()).unwrap();

    assert_eq!(result, model);
    assert_eq!(result.events().len(), 1, "with its events, as Java's");
}

#[test]
fn update_registers_update() {
    let mut plan = ActionPlan::new();

    plan.update(existing()).unwrap();

    assert!(plan.has_changes());
    assert_eq!(plan.updates::<TestModel>().len(), 1);
}

#[test]
fn update_returns_next_version() {
    let mut plan = ActionPlan::new();

    let result = plan.update(existing()).unwrap();

    assert_eq!(result.version(), 2);
}

#[test]
fn add_all_registers_multiple_additions() {
    let mut plan = ActionPlan::new();
    let m1 = TestModel::create_test_model("a", instant())
        .build()
        .unwrap();
    let m2 = TestModel::create_test_model("b", instant())
        .build()
        .unwrap();

    plan.add_all(vec![m1, m2]).unwrap();

    assert_eq!(plan.additions::<TestModel>().len(), 2);
}

#[test]
fn add_all_with_empty_list_returns_empty() {
    let mut plan = ActionPlan::new();

    let result = plan.add_all(Vec::<TestModel>::new()).unwrap();

    assert!(result.is_empty());
    assert!(!plan.has_changes());
}

#[test]
fn update_all_with_empty_list_returns_empty() {
    let mut plan = ActionPlan::new();

    let result = plan.update_all(Vec::<TestModel>::new()).unwrap();

    assert!(result.is_empty());
    assert!(!plan.has_changes());
}

#[test]
fn additions_returns_empty_for_unregistered_type() {
    assert!(ActionPlan::new().additions::<TestModel>().is_empty());
}

#[test]
fn updates_returns_empty_for_unregistered_type() {
    assert!(ActionPlan::new().updates::<TestModel>().is_empty());
}

#[test]
fn mixed_types_tracked_separately() {
    let mut plan = ActionPlan::new();

    plan.add(
        TestModel::create_test_model("model", instant())
            .build()
            .unwrap(),
    )
    .unwrap();
    plan.add(
        TestProduct::create_test_product("product", instant())
            .build()
            .unwrap(),
    )
    .unwrap();

    assert_eq!(plan.additions::<TestModel>().len(), 1);
    assert_eq!(plan.additions::<TestProduct>().len(), 1);
    assert_eq!(plan.changes().count(), 2);
}

/// Java's checks three pieces of the message; the whole of Rust's is checked too. It differs from
/// Java's only in the code it shows: `wallet.deposit(10)?.withdraw(5)?` and `plan.update(...)`
/// where Java's shows `wallet.deposit(10).withdraw(5)` and `plan().update(...)`.
#[test]
fn add_same_id_twice_throws() {
    let mut plan = ActionPlan::new();
    let model = TestModel::create_test_model("test", instant())
        .build()
        .unwrap();
    plan.add(model.clone()).unwrap();

    let message = match plan.add(model.clone()) {
        Err(Error::Unexpected(message)) => message,
        other => panic!("expected Error::Unexpected, got {other:?}"),
    };

    assert!(message.contains("already registered"), "{message}");
    assert!(message.contains("TestModel"), "{message}");
    assert!(
        message.contains("composed before they are staged"),
        "{message}"
    );
    assert_eq!(
        message,
        format!(
            "TestModel {} is already registered for addition operation, cannot add. An action \
             writes each row once, so two changes to one row must be composed before they are \
             staged - wallet.deposit(10)?.withdraw(5)? - and then staged with a single \
             plan.update(...), rather than staged one after another.",
            model.id()
        )
    );
}

// ---- only in Rust

/// An update of a row staged for insert in the same plan is refused the same way, naming both
/// operations, as Java's `checkNotRegistered` does for any second staging.
#[test]
fn an_update_of_a_row_staged_for_insert_is_refused_naming_both_operations() {
    let mut plan = ActionPlan::new();
    let model = TestModel::create_test_model("test", instant())
        .build()
        .unwrap();
    plan.add(model.clone()).unwrap();

    let message = match plan.update(model.clone()) {
        Err(Error::Unexpected(message)) => message,
        other => panic!("expected Error::Unexpected, got {other:?}"),
    };

    assert!(
        message.starts_with(&format!(
            "TestModel {} is already registered for addition operation, cannot update.",
            model.id()
        )),
        "{message}"
    );
    assert_eq!(plan.updates::<TestModel>().len(), 0, "nothing staged");
}

/// The plan's events are the staged models' events: additions first, then updates, type by
/// type, as Java's `ActionAssert` collects them.
#[test]
fn the_plans_events_are_its_models_events_additions_first() {
    let mut plan = ActionPlan::new();
    let deleted = existing()
        .copy()
        .state(TestState::Deleted)
        .with_event(TestCreatedEvent {
            name: "updated".to_owned(),
        })
        .build()
        .unwrap();
    plan.update(deleted).unwrap();
    plan.add(
        TestModel::create_test_model("added", instant())
            .build()
            .unwrap(),
    )
    .unwrap();

    let names: Vec<String> = plan
        .events()
        .iter()
        .map(|event| {
            event
                .as_any()
                .downcast_ref::<TestCreatedEvent>()
                .unwrap()
                .name
                .clone()
        })
        .collect();
    assert_eq!(names, ["added", "updated"]);
}
