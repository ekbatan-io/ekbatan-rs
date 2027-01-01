//! Java's `ActionSpecTest` (ekbatan-core), case for case, then what only Rust needs.
//!
//! The fixtures are Java's: `TestModel` and `TestProduct`, their events, and the five actions
//! (create, create both, delete, rename: an update that emits nothing, and one that always
//! fails). Java's actions take a clock; here only the two that read it hold one.
//!
//! Java's overloads are separate methods here: `assertAdded(type, verifier)` is
//! `assert_added_one`, `assertAdded(type, count)` is `assert_added`, `assertAdded(type, count,
//! verifier)` is `assert_added_with`; the same for updates; `assertEmitted(type)` is
//! `assert_emitted`, with a verifier `assert_emitted_one`, with a count `assert_emitted_count`,
//! with both `assert_emitted_with`. `assertThrows(type, params[, verifier])` is
//! `assert_fails_with::<E>(params, verifier)`, for an app's own error in `Error::Action`.
//!
//! Every failure message is checked whole, not only for the words Java's test looks for: a test
//! helper's message is what its user reads. The two where Rust's words are not Java's are pinned
//! as they are, and named in docs/JAVA-TESTS-LEDGER.md.

use std::any::Any;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::{Clock, Error, Id, Instant, Model, Persistable, action, action_params, model};
use ekbatan::{model_event, truncate_to_micros};
use ekbatan_test_support::VirtualClock;
use ekbatan_test_support::aio::AsyncActionSpec;
use ekbatan_test_support::blocking::ActionSpec;

// ---- Java's fixtures (TestModel.java, TestProduct.java and the five actions)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestState {
    Active,
    Deleted,
}

#[model_event(TestModel)]
pub struct TestCreatedEvent {
    pub name: String,
}

#[model_event(TestModel)]
pub struct TestDeletedEvent {}

#[model(id = Id<TestModel>, state = TestState)]
pub struct TestModel {
    pub name: String,
}

impl TestModel {
    /// Java's `createTestModel`: version 1, with the event that says so.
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

    /// Java's `delete()`.
    fn delete(&self) -> Result<TestModel, Error> {
        self.copy()
            .state(TestState::Deleted)
            .with_event(TestDeletedEvent {})
            .build()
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

/// `testModel().id(Id.random(...)).state(ACTIVE).name(name).createdDate(...)
/// .withInitialVersion().build()`: an existing model, with no event.
fn existing(name: &str, created_date: Instant) -> TestModel {
    TestModelBuilder::new()
        .id(Id::random())
        .state(TestState::Active)
        .name(name.to_owned())
        .created_date(created_date)
        .with_initial_version()
        .build()
        .unwrap()
}

#[action_params]
pub struct CreateParams {
    pub name: String,
}

#[action_params]
pub struct CreateBothParams {
    pub name: String,
    pub sku: String,
}

#[action_params]
pub struct DeleteParams {}

#[action_params]
pub struct RenameParams {
    pub new_name: String,
}

#[action_params]
pub struct FailingParams {
    pub message: String,
}

/// Java's `CreateAction`.
struct CreateAction {
    clock: Arc<dyn Clock>,
}

#[action]
impl CreateAction {
    fn perform(&self, plan: &mut ActionPlan, params: &CreateParams) -> Result<TestModel, Error> {
        plan.add(TestModel::create_test_model(&params.name, self.clock.instant()).build()?)
    }
}

/// Java's `CreateBothAction`: a product, then a model, in one plan.
struct CreateBothAction {
    clock: Arc<dyn Clock>,
}

#[action]
impl CreateBothAction {
    fn perform(
        &self,
        plan: &mut ActionPlan,
        params: &CreateBothParams,
    ) -> Result<TestModel, Error> {
        plan.add(TestProduct::create_test_product(&params.sku, self.clock.instant()).build()?)?;
        plan.add(TestModel::create_test_model(&params.name, self.clock.instant()).build()?)
    }
}

/// Java's `DeleteAction`.
struct DeleteAction {
    existing: TestModel,
}

#[action]
impl DeleteAction {
    fn perform(&self, plan: &mut ActionPlan, _params: &DeleteParams) -> Result<TestModel, Error> {
        plan.update(self.existing.delete()?)
    }
}

/// Java's `RenameAction`: an update that emits nothing.
struct RenameAction {
    existing: TestModel,
}

#[action]
impl RenameAction {
    fn perform(&self, plan: &mut ActionPlan, params: &RenameParams) -> Result<TestModel, Error> {
        plan.update(self.existing.copy().name(params.new_name.clone()).build()?)
    }
}

/// Java's `FailingAction`, which throws `IllegalArgumentException(message)`. An app's own error
/// goes in `Error::Action`; the two error types are named as Java's exceptions so the messages
/// compare.
struct FailingAction;

#[action]
impl FailingAction {
    fn perform(&self, _plan: &mut ActionPlan, params: &FailingParams) -> Result<TestModel, Error> {
        Err(Error::action(IllegalArgumentException(
            params.message.clone(),
        )))
    }
}

#[derive(Debug)]
struct IllegalArgumentException(String);

impl fmt::Display for IllegalArgumentException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for IllegalArgumentException {}

#[derive(Debug)]
struct IllegalStateException(String);

impl fmt::Display for IllegalStateException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for IllegalStateException {}

// ---- helpers

fn clock() -> Arc<VirtualClock> {
    Arc::new(VirtualClock::new())
}

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}

fn create(name: &str) -> CreateParams {
    CreateParams {
        name: name.to_owned(),
    }
}

fn create_both(name: &str, sku: &str) -> CreateBothParams {
    CreateBothParams {
        name: name.to_owned(),
        sku: sku.to_owned(),
    }
}

fn boom() -> FailingParams {
    FailingParams {
        message: "boom".to_owned(),
    }
}

/// `assertThatThrownBy(check).isInstanceOf(AssertionError.class)`: the message `check` panics
/// with. Panics itself if `check` passes.
fn failure_of(check: impl FnOnce()) -> String {
    match catch_unwind(AssertUnwindSafe(check)) {
        Ok(()) => panic!("expected the assertion to fail, and it passed"),
        Err(panic) => panic_text(&*panic),
    }
}

/// A panic's message: `panic!` with arguments gives a `String`, without them a `&str`.
fn panic_text(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .expect("a panic with a message")
}

// ---- assertAdded

#[test]
fn assert_added_single_with_verifier() {
    let clock = clock();
    clock.pause_at(at("2025-01-01T00:00:00Z"));

    ActionSpec::of(&CreateAction {
        clock: clock.clone(),
    })
    .with_principal("test-user")
    .execute(create("my-wallet"))
    .assert_added_one::<TestModel>(|model| {
        assert_eq!(model.name(), "my-wallet");
        assert_eq!(model.state(), TestState::Active);
        assert_eq!(model.created_date(), at("2025-01-01T00:00:00Z"));
    })
    .assert_emitted::<TestCreatedEvent>()
    .assert_no_updates();
}

#[test]
fn assert_added_with_count() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_added::<TestModel>(1);
}

#[test]
fn assert_added_with_count_and_verifier() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_added_with::<TestModel>(1, |models| {
            assert_eq!(models.len(), 1);
            assert_eq!(models[0].name(), "test");
        });
}

#[test]
fn assert_added_fails_when_count_mismatch() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_added::<TestModel>(2);
        }),
        "Expected 2 addition(s) of TestModel but found 1"
    );
}

// ---- assertUpdated

#[test]
fn assert_updated_single_with_verifier() {
    let clock = clock();
    let existing = existing("to-delete", clock.instant());

    ActionSpec::of(&DeleteAction { existing })
        .with_principal("admin")
        .execute(DeleteParams {})
        .assert_updated_one::<TestModel>(|model| assert_eq!(model.state(), TestState::Deleted))
        .assert_emitted::<TestDeletedEvent>()
        .assert_no_additions();
}

#[test]
fn assert_updated_with_count() {
    let clock = clock();
    let existing = existing("test", clock.instant());

    ActionSpec::of(&DeleteAction { existing })
        .with_principal("admin")
        .execute(DeleteParams {})
        .assert_updated::<TestModel>(1);
}

#[test]
fn assert_updated_fails_when_no_updates() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_updated::<TestModel>(1);
        }),
        "Expected 1 update(s) of TestModel but found 0"
    );
}

// ---- assertEmitted

#[test]
fn assert_emitted_with_verifier() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("inspected"))
        .assert_emitted_one::<TestCreatedEvent>(|event| assert_eq!(event.name, "inspected"));
}

#[test]
fn assert_emitted_with_count() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_emitted_count::<TestCreatedEvent>(1);
}

#[test]
fn assert_emitted_with_count_and_verifier() {
    ActionSpec::of(&CreateBothAction { clock: clock() })
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"))
        .assert_emitted_with::<TestCreatedEvent>(1, |events| assert_eq!(events[0].name, "model"));
}

#[test]
fn assert_emitted_fails_when_no_events() {
    let clock = clock();
    let action = DeleteAction {
        existing: existing("test", clock.instant()),
    };
    let assert_ = ActionSpec::of(&action)
        .with_principal("admin")
        .execute(DeleteParams {});

    assert_eq!(
        failure_of(|| {
            assert_.assert_emitted::<TestCreatedEvent>();
        }),
        "Expected at least 1 event of TestCreatedEvent but none were emitted"
    );
}

// ---- assertNotEmitted

#[test]
fn assert_not_emitted_passes_when_event_absent() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_not_emitted::<TestDeletedEvent>();
}

#[test]
fn assert_not_emitted_fails_when_event_present() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_not_emitted::<TestCreatedEvent>();
        }),
        "Expected no events of TestCreatedEvent but found 1"
    );
}

// ---- assertNoAdditions / assertNoUpdates / assertNoEvents / assertNoChanges

#[test]
fn assert_no_additions_passes_on_update_only() {
    let clock = clock();

    ActionSpec::of(&DeleteAction {
        existing: existing("test", clock.instant()),
    })
    .with_principal("admin")
    .execute(DeleteParams {})
    .assert_no_additions();
}

#[test]
fn assert_no_additions_fails_when_additions_exist() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_additions();
        }),
        "Expected no additions but found 1"
    );
}

#[test]
fn assert_no_updates_passes_on_create_only() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_no_updates();
}

#[test]
fn assert_no_updates_fails_when_updates_exist() {
    let clock = clock();
    let action = DeleteAction {
        existing: existing("test", clock.instant()),
    };
    let assert_ = ActionSpec::of(&action)
        .with_principal("admin")
        .execute(DeleteParams {});

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_updates();
        }),
        "Expected no updates but found 1"
    );
}

#[test]
fn assert_no_events_passes_when_no_events() {
    let clock = clock();

    ActionSpec::of(&RenameAction {
        existing: existing("old-name", clock.instant()),
    })
    .with_principal("admin")
    .execute(RenameParams {
        new_name: "new-name".to_owned(),
    })
    .assert_no_events()
    .assert_updated_one::<TestModel>(|model| assert_eq!(model.name(), "new-name"));
}

#[test]
fn assert_no_events_fails_when_events_exist() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_events();
        }),
        "Expected no events but found 1"
    );
}

#[test]
fn assert_no_changes_passes_for_unrelated_type() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_no_changes_of::<TestProduct>();
}

/// Java's asserts only that it fails; Java's `assertNoChanges` checks additions first, so its
/// message is `assertNoAdditions`'s, and so is Rust's.
#[test]
fn assert_no_changes_fails_when_changes_exist() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("test"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_changes();
        }),
        "Expected no additions but found 1"
    );
}

// ---- assertNoAdditionsOf / assertNoUpdatesOf / assertNoChangesOf

#[test]
fn assert_no_additions_of_passes_for_unrelated_type() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("test"))
        .assert_no_additions_of::<TestProduct>();
}

#[test]
fn assert_no_additions_of_fails_when_additions_of_type_exist() {
    let action = CreateBothAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_additions_of::<TestProduct>();
        }),
        "Expected no additions of TestProduct but found 1"
    );
}

#[test]
fn assert_no_updates_of_passes_for_unrelated_type() {
    let clock = clock();

    ActionSpec::of(&DeleteAction {
        existing: existing("test", clock.instant()),
    })
    .with_principal("admin")
    .execute(DeleteParams {})
    .assert_no_updates_of::<TestProduct>();
}

/// Java's body asserts the two additions rather than calling `assertNoChangesOf`; ported as
/// written (`assert_no_changes_passes_for_unrelated_type` calls it).
#[test]
fn assert_no_changes_of_passes_for_unrelated_type() {
    ActionSpec::of(&CreateBothAction { clock: clock() })
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"))
        .assert_added::<TestModel>(1)
        .assert_added::<TestProduct>(1);
}

#[test]
fn assert_no_changes_of_fails_when_changes_of_type_exist() {
    let action = CreateBothAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_no_changes_of::<TestModel>();
        }),
        "Expected no additions of TestModel but found 1"
    );
}

// ---- assertTotalAdditions / assertTotalUpdates

#[test]
fn assert_total_additions_counts_across_types() {
    ActionSpec::of(&CreateBothAction { clock: clock() })
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"))
        .assert_total_additions(2)
        .assert_total_updates(0);
}

#[test]
fn assert_total_additions_fails_on_mismatch() {
    let action = CreateBothAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"));

    assert_eq!(
        failure_of(|| {
            assert_.assert_total_additions(1);
        }),
        "Expected 1 total addition(s) but found 2"
    );
}

#[test]
fn assert_total_updates_counts_across_types() {
    let clock = clock();

    ActionSpec::of(&DeleteAction {
        existing: existing("test", clock.instant()),
    })
    .with_principal("admin")
    .execute(DeleteParams {})
    .assert_total_updates(1)
    .assert_total_additions(0);
}

// ---- assertResult

#[test]
fn assert_result() {
    ActionSpec::of(&CreateAction { clock: clock() })
        .with_principal("test-user")
        .execute(create("result-check"))
        .assert_result(|result| {
            assert_eq!(result.name(), "result-check");
            assert_eq!(result.version(), 1);
        });
}

// ---- assertThrows

#[test]
fn assert_throws_passes_on_expected_exception() {
    ActionSpec::of(&FailingAction)
        .with_principal("test-user")
        .assert_fails_with::<IllegalArgumentException>(boom(), |_| {});
}

#[test]
fn assert_throws_with_verifier() {
    ActionSpec::of(&FailingAction)
        .with_principal("test-user")
        .assert_fails_with::<IllegalArgumentException>(boom(), |error| {
            assert_eq!(error.to_string(), "boom")
        });
}

/// Differs: Java's message is "Expected IllegalArgumentException to be thrown but nothing was
/// thrown". Rust's names no type: pinned as it is.
#[test]
fn assert_throws_fails_when_no_exception() {
    let action = CreateAction { clock: clock() };

    assert_eq!(
        failure_of(|| {
            ActionSpec::of(&action)
                .with_principal("test-user")
                .assert_fails_with::<IllegalArgumentException>(create("test"), |_| {});
        }),
        "Expected the action to fail but nothing was returned as an error"
    );
}

/// Differs: Java's message is "Expected IllegalStateException but got IllegalArgumentException"
/// (two simple names). Rust's gives the expected type's full path and the error's `Debug`:
/// pinned as it is.
#[test]
fn assert_throws_fails_when_wrong_exception_type() {
    assert_eq!(
        failure_of(|| {
            ActionSpec::of(&FailingAction)
                .with_principal("test-user")
                .assert_fails_with::<IllegalStateException>(boom(), |_| {});
        }),
        "Expected action_spec_ported::IllegalStateException but got \
         Action(IllegalArgumentException(\"boom\"))"
    );
}

// ---- raw accessors

#[test]
fn result_returns_raw_value() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create("raw"));

    let result: &TestModel = assert_.result();
    assert_eq!(result.name(), "raw");
}

#[test]
fn additions_returns_list() {
    let action = CreateBothAction { clock: clock() };
    let assert_ = ActionSpec::of(&action)
        .with_principal("test-user")
        .execute(create_both("model", "SKU-001"));

    assert_eq!(assert_.additions::<TestModel>().len(), 1);
    assert_eq!(assert_.additions::<TestProduct>().len(), 1);
    assert_eq!(assert_.additions::<TestProduct>()[0].sku(), "SKU-001");
}

#[test]
fn updates_returns_list() {
    let clock = clock();
    let action = DeleteAction {
        existing: existing("test", clock.instant()),
    };
    let assert_ = ActionSpec::of(&action)
        .with_principal("admin")
        .execute(DeleteParams {});

    assert_eq!(assert_.updates::<TestModel>().len(), 1);
    assert_eq!(
        assert_.updates::<TestModel>()[0].state(),
        TestState::Deleted
    );
    assert!(assert_.updates::<TestProduct>().is_empty());
}

// ---- multi-type combined assertions

#[test]
fn create_both_full_verification() {
    let clock = clock();
    clock.pause_at(at("2025-06-01T12:00:00Z"));

    ActionSpec::of(&CreateBothAction {
        clock: clock.clone(),
    })
    .with_principal("test-user")
    .execute(create_both("widget", "SKU-999"))
    .assert_added_one::<TestModel>(|model| {
        assert_eq!(model.name(), "widget");
        assert_eq!(model.created_date(), at("2025-06-01T12:00:00Z"));
    })
    .assert_added_one::<TestProduct>(|product| assert_eq!(product.sku(), "SKU-999"))
    .assert_total_additions(2)
    .assert_total_updates(0)
    .assert_emitted::<TestCreatedEvent>()
    .assert_emitted::<TestProductCreatedEvent>()
    .assert_not_emitted::<TestDeletedEvent>()
    .assert_no_updates()
    .assert_result(|result| assert_eq!(result.name(), "widget"));
}

// ---- only in Rust

/// Every failure message `ActionAssert` has, against Java's `ActionAssert` word for word,
/// including the ones Java's test never makes fail (the single-item and count forms of updates
/// and events, the per-type update check, the update total).
#[test]
fn every_failure_message_is_javas_word_for_word() {
    let clock = clock();
    let create_action = CreateAction {
        clock: clock.clone(),
    };
    let created = ActionSpec::of(&create_action).execute(create("x"));
    let delete_action = DeleteAction {
        existing: existing("x", clock.instant()),
    };
    let deleted = ActionSpec::of(&delete_action).execute(DeleteParams {});

    let cases: Vec<(String, &str)> = vec![
        (
            failure_of(|| {
                created.assert_added_one::<TestProduct>(|_| {});
            }),
            "Expected exactly 1 addition of TestProduct but found 0",
        ),
        (
            failure_of(|| {
                created.assert_added_with::<TestModel>(3, |_| {});
            }),
            "Expected 3 addition(s) of TestModel but found 1",
        ),
        (
            failure_of(|| {
                created.assert_updated_one::<TestModel>(|_| {});
            }),
            "Expected exactly 1 update of TestModel but found 0",
        ),
        (
            failure_of(|| {
                deleted.assert_updated_with::<TestModel>(2, |_| {});
            }),
            "Expected 2 update(s) of TestModel but found 1",
        ),
        (
            failure_of(|| {
                deleted.assert_no_updates_of::<TestModel>();
            }),
            "Expected no updates of TestModel but found 1",
        ),
        (
            failure_of(|| {
                deleted.assert_total_updates(0);
            }),
            "Expected 0 total update(s) but found 1",
        ),
        (
            failure_of(|| {
                deleted.assert_emitted_one::<TestCreatedEvent>(|_| {});
            }),
            "Expected exactly 1 event of TestCreatedEvent but found 0",
        ),
        (
            failure_of(|| {
                created.assert_emitted_count::<TestCreatedEvent>(2);
            }),
            "Expected 2 event(s) of TestCreatedEvent but found 1",
        ),
        (
            failure_of(|| {
                created.assert_emitted_with::<TestDeletedEvent>(1, |_| {});
            }),
            "Expected 1 event(s) of TestDeletedEvent but found 0",
        ),
        (
            failure_of(|| {
                deleted.assert_no_changes();
            }),
            "Expected no updates but found 1",
        ),
        (
            failure_of(|| {
                deleted.assert_no_changes_of::<TestModel>();
            }),
            "Expected no updates of TestModel but found 1",
        ),
    ];
    for (found, expected) in cases {
        assert_eq!(found, expected);
    }
}

/// A verifier's own failure is the test's failure, as a Java `Consumer` that asserts inside.
#[test]
fn a_verifier_that_fails_fails_the_assertion_with_its_own_message() {
    let action = CreateAction { clock: clock() };
    let assert_ = ActionSpec::of(&action).execute(create("right"));

    let message = failure_of(|| {
        assert_.assert_added_one::<TestModel>(|model| {
            assert_eq!(model.name(), "wrong", "my own message");
        });
    });
    assert!(message.contains("my own message"), "{message}");
}

/// Java's `ActionSpec` passes the principal to `perform`; with none set, `perform` gets none.
#[test]
fn the_principal_reaches_the_action_and_none_is_none() {
    struct Recording;

    #[action]
    impl Recording {
        fn perform(
            &self,
            _plan: &mut ActionPlan,
            principal: Option<&str>,
            _params: &DeleteParams,
        ) -> Result<Option<String>, Error> {
            Ok(principal.map(str::to_owned))
        }
    }

    let with = ActionSpec::of(&Recording)
        .with_principal("alice")
        .execute(DeleteParams {});
    assert_eq!(with.result().as_deref(), Some("alice"));
    let without = ActionSpec::of(&Recording).execute(DeleteParams {});
    assert_eq!(without.result(), &None);
}

/// Java's `execute` lets the action's exception out (`throws Exception`); Rust's `execute`
/// panics with the error, and `execute_err` hands it back.
#[test]
fn a_failing_action_under_execute_panics_with_its_error_and_execute_err_returns_it() {
    assert_eq!(
        failure_of(|| {
            ActionSpec::of(&FailingAction).execute(boom());
        }),
        "Expected the action to succeed but it failed: boom"
    );
    let error = ActionSpec::of(&FailingAction).execute_err(boom());
    assert_eq!(
        error
            .action_error::<IllegalArgumentException>()
            .map(|e| e.0.as_str()),
        Some("boom")
    );
}

/// Each `execute` runs on a fresh plan, as Java's makes a new `ActionPlan` per call: a second
/// run of the same spec does not see the first one's changes.
#[test]
fn each_execute_stages_on_a_fresh_plan() {
    let action = CreateAction { clock: clock() };
    let spec = ActionSpec::of(&action);
    let first = spec.execute(create("one"));
    let second = spec.execute(create("two"));

    first.assert_total_additions(1);
    second.assert_total_additions(1);
    assert_eq!(second.additions::<TestModel>()[0].name(), "two");
}

/// The model keeps whole microseconds, as Java's constructor truncates to micros: a verifier
/// comparing against the clock sees the truncated value.
#[test]
fn a_created_date_with_nanoseconds_is_kept_to_microseconds() {
    let clock = clock();
    clock.pause_at(at("2025-01-01T00:00:00.123456789Z"));

    ActionSpec::of(&CreateAction {
        clock: clock.clone(),
    })
    .execute(create("x"))
    .assert_added_one::<TestModel>(|model| {
        assert_eq!(
            model.created_date(),
            truncate_to_micros(at("2025-01-01T00:00:00.123456789Z"))
        );
        assert_eq!(model.created_date(), at("2025-01-01T00:00:00.123456Z"));
    });
}

/// The async spec shares `ActionAssert`, so its messages are the same; its own two failure
/// messages are the blocking spec's.
#[tokio::test(flavor = "multi_thread")]
async fn the_async_spec_runs_the_same_actions_with_the_same_messages() {
    let clock = clock();
    let create_action = CreateAction {
        clock: clock.clone(),
    };
    AsyncActionSpec::of(&create_action)
        .with_principal("test-user")
        .execute(create("async"))
        .await
        .assert_added_one::<TestModel>(|model| assert_eq!(model.name(), "async"))
        .assert_emitted::<TestCreatedEvent>();

    let error = AsyncActionSpec::of(&FailingAction)
        .execute_err(boom())
        .await;
    assert!(error.action_error::<IllegalArgumentException>().is_some());

    let no_error = tokio::spawn(async {
        let action = CreateAction {
            clock: Arc::new(VirtualClock::new()),
        };
        AsyncActionSpec::of(&action)
            .assert_fails_with::<IllegalArgumentException>(create("test"), |_| {})
            .await;
    })
    .await
    .expect_err("the assertion fails");
    assert_eq!(
        panic_text(&*no_error.into_panic()),
        "Expected the action to fail but nothing was returned as an error"
    );

    let wrong_type = tokio::spawn(async {
        AsyncActionSpec::of(&FailingAction)
            .assert_fails_with::<IllegalStateException>(boom(), |_| {})
            .await;
    })
    .await
    .expect_err("the assertion fails");
    assert_eq!(
        panic_text(&*wrong_type.into_panic()),
        "Expected action_spec_ported::IllegalStateException but got \
         Action(IllegalArgumentException(\"boom\"))"
    );
}
