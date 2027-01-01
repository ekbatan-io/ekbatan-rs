//! Java's domain tests (ekbatan-core's `ModelTest`, `EntityTest`, `IdTest` and
//! `ShardIdentifierTest`), case for case, each class in a module of its own, with Java's
//! fixtures: a model and an entity with no fields of their own, and one event.
//!
//! Java's builders fail by throwing (`NullPointerException` for a missing field,
//! `IllegalArgumentException` for a bad version); here `build()` returns `Error::Invalid` with
//! Java's message, checked whole. Cases that only Java can have (a null argument, a `Class`
//! argument, `hashCode`, `compareTo`, a builder built twice) are in docs/JAVA-TESTS-LEDGER.md
//! as n/a, each with its reason.

// `#[model]` and `#[entity]` write `next_version` as `Name { base, ..self.clone() }`, which
// clippy calls a needless update when the type has no fields of its own, as Java's samples
// here have none (docs/JAVA-TESTS-LEDGER.md, "Found on the way").
#![allow(clippy::needless_update)]

use std::hash::{BuildHasher, RandomState};

use ekbatan::{Entity, Error, GenericState, Id, Instant, Model, Persistable};
use ekbatan::{entity, model, model_event};

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}

fn now() -> Instant {
    chrono::Utc::now()
}

/// The message of an `Error::Invalid`; fails on any other outcome.
fn invalid<T: std::fmt::Debug>(built: Result<T, Error>) -> String {
    match built {
        Err(Error::Invalid(message)) => message,
        other => panic!("expected Error::Invalid, got {other:?}"),
    }
}

mod model_test {
    use std::sync::Arc;

    use ekbatan::ModelEvent;

    use super::*;

    #[model_event(SampleModel)]
    pub struct SampleEvent {}

    /// Java's `SampleModel`: a model with no fields of its own.
    #[model(id = Id<SampleModel>, state = GenericState)]
    pub struct SampleModel {}

    /// A model with a field of its own, for the one place Rust's equality differs.
    #[model(id = Id<NamedModel>, state = GenericState)]
    pub struct NamedModel {
        pub name: String,
    }

    fn create_sample() -> SampleModel {
        SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(at("2025-01-01T00:00:00Z"))
            .with_initial_version()
            .build()
            .unwrap()
    }

    fn is_sample_event(event: &Arc<dyn ModelEvent<SampleModel>>) -> bool {
        event.as_any().downcast_ref::<SampleEvent>().is_some()
    }

    // ---- builder

    #[test]
    fn with_initial_version_sets_version_to_1() {
        assert_eq!(create_sample().version(), 1);
    }

    #[test]
    fn increase_version_increments_version() {
        let model = create_sample();

        let updated = model.copy().increase_version().build().unwrap();

        assert_eq!(updated.version(), 2);
    }

    #[test]
    fn version_sets_explicit_version() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .version(5)
            .build()
            .unwrap();

        assert_eq!(model.version(), 5);
    }

    #[test]
    fn version_rejects_zero() {
        let built = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .version(0)
            .build();

        assert_eq!(invalid(built), "version must be greater than or equal to 1");
    }

    #[test]
    fn version_rejects_negative() {
        let built = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .version(-1)
            .build();

        assert_eq!(invalid(built), "version must be greater than or equal to 1");
    }

    #[test]
    fn with_event_adds_event_to_list() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .with_event(SampleEvent {})
            .build()
            .unwrap();

        assert_eq!(model.events().len(), 1);
        assert!(is_sample_event(&model.events()[0]));
    }

    #[test]
    fn with_event_accumulates_multiple_events() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .with_event(SampleEvent {})
            .with_event(SampleEvent {})
            .build()
            .unwrap();

        assert_eq!(model.events().len(), 2);
    }

    #[test]
    fn events_replaces_event_list() {
        let event: Arc<dyn ModelEvent<SampleModel>> = Arc::new(SampleEvent {});

        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .with_event(SampleEvent {})
            .with_event(SampleEvent {})
            .events(vec![event.clone()])
            .build()
            .unwrap();

        assert_eq!(model.events().len(), 1);
        // Java's `isSameAs`: the very event handed in.
        assert!(Arc::ptr_eq(&model.events()[0], &event));
    }

    #[test]
    fn builder_without_events_has_empty_list() {
        assert!(create_sample().events().is_empty());
    }

    #[test]
    fn created_date_truncated_to_microseconds() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(at("2025-01-01T00:00:00.123456789Z"))
            .with_initial_version()
            .build()
            .unwrap();

        assert_eq!(model.created_date(), at("2025-01-01T00:00:00.123456Z"));
    }

    #[test]
    fn updated_date_defaults_to_created_date_when_null() {
        let model = create_sample();

        assert_eq!(model.updated_date(), model.created_date());
    }

    #[test]
    fn updated_date_set_explicitly() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(at("2025-01-01T00:00:00Z"))
            .updated_date(at("2025-06-01T00:00:00Z"))
            .with_initial_version()
            .build()
            .unwrap();

        assert_eq!(model.updated_date(), at("2025-06-01T00:00:00Z"));
    }

    #[test]
    fn updated_date_truncated_to_microseconds() {
        let model = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .updated_date(at("2025-06-01T00:00:00.999999999Z"))
            .with_initial_version()
            .build()
            .unwrap();

        assert_eq!(model.updated_date(), at("2025-06-01T00:00:00.999999Z"));
    }

    // ---- validation

    #[test]
    fn build_rejects_null_id() {
        let built = SampleModelBuilder::new()
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "id cannot be null");
    }

    #[test]
    fn build_rejects_null_state() {
        let built = SampleModelBuilder::new()
            .id(Id::random())
            .created_date(now())
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "state cannot be null");
    }

    #[test]
    fn build_rejects_null_created_date() {
        let built = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "createdDate cannot be null");
    }

    #[test]
    fn build_rejects_null_version() {
        let built = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .build();

        assert_eq!(invalid(built), "version cannot be null");
    }

    // ---- copyBase

    #[test]
    fn copy_base_copies_all_fields() {
        let original = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(at("2025-01-01T00:00:00Z"))
            .updated_date(at("2025-06-01T00:00:00Z"))
            .version(3)
            .with_event(SampleEvent {})
            .build()
            .unwrap();

        let copy = original.copy().build().unwrap();

        assert_eq!(copy.id(), original.id());
        assert_eq!(copy.state(), original.state());
        assert_eq!(copy.created_date(), original.created_date());
        assert_eq!(copy.updated_date(), original.updated_date());
        assert_eq!(copy.version(), original.version());
        assert_eq!(copy.events().len(), 1);
    }

    #[test]
    fn copy_base_events_are_independent_of_original() {
        let original = SampleModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .with_event(SampleEvent {})
            .build()
            .unwrap();

        let copy = original.copy().with_event(SampleEvent {}).build().unwrap();

        assert_eq!(original.events().len(), 1);
        assert_eq!(copy.events().len(), 2);
    }

    // ---- equality

    #[test]
    fn equals_same_fields() {
        let id = Id::random();
        let created = at("2025-01-01T00:00:00Z");
        let build = || {
            SampleModelBuilder::new()
                .id(id)
                .state(GenericState::Active)
                .created_date(created)
                .with_initial_version()
                .build()
                .unwrap()
        };

        assert_eq!(build(), build());
    }

    #[test]
    fn equals_ignores_events() {
        let id = Id::random();
        let created = at("2025-01-01T00:00:00Z");
        let with_event = SampleModelBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .created_date(created)
            .with_initial_version()
            .with_event(SampleEvent {})
            .build()
            .unwrap();
        let without_event = SampleModelBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .created_date(created)
            .with_initial_version()
            .build()
            .unwrap();

        assert_eq!(with_event, without_event);
    }

    #[test]
    fn not_equal_different_id() {
        let created = at("2025-01-01T00:00:00Z");
        let build = || {
            SampleModelBuilder::new()
                .id(Id::random())
                .state(GenericState::Active)
                .created_date(created)
                .with_initial_version()
                .build()
                .unwrap()
        };

        assert_ne!(build(), build());
    }

    #[test]
    fn not_equal_different_version() {
        let id = Id::random();
        let created = at("2025-01-01T00:00:00Z");
        let v1 = SampleModelBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .created_date(created)
            .with_initial_version()
            .build()
            .unwrap();
        let v2 = SampleModelBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .created_date(created)
            .version(2)
            .build()
            .unwrap();

        assert_ne!(v1, v2);
    }

    // ---- Persistable

    #[test]
    fn is_model_returns_true() {
        assert!(SampleModel::is_model());
    }

    #[test]
    fn next_version_returns_copy_with_incremented_version() {
        let model = create_sample();

        let next = model.next_version();

        assert_eq!(next.version(), 2);
        assert_eq!(next.id(), model.id());
    }

    // ---- only in Rust

    /// Differs from Java: Java's `Model.equals` compares the base fields only (id, state,
    /// version, both dates), so two models differing only in a field of their own are equal
    /// there. `#[model]` derives `PartialEq`, which compares the model's own fields too.
    #[test]
    fn equality_also_compares_the_models_own_fields_unlike_javas() {
        let id = Id::random();
        let created = at("2025-01-01T00:00:00Z");
        let named = |name: &str| {
            NamedModelBuilder::new()
                .id(id)
                .state(GenericState::Active)
                .created_date(created)
                .with_initial_version()
                .name(name.to_owned())
                .build()
                .unwrap()
        };

        assert_eq!(named("a"), named("a"));
        assert_ne!(named("a"), named("b"));
    }

    /// A missing field of the model's own is named as Java's `Validate.notNull` names it.
    #[test]
    fn a_missing_field_of_its_own_is_refused_by_name() {
        let built = NamedModelBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .created_date(now())
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "name cannot be null");
    }
}

mod entity_test {
    use super::*;

    /// Java's `SampleEntity`: an entity with no fields of its own.
    #[entity(id = Id<SampleEntity>, state = GenericState)]
    pub struct SampleEntity {}

    fn create_sample() -> SampleEntity {
        SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .with_initial_version()
            .build()
            .unwrap()
    }

    // ---- builder

    #[test]
    fn with_initial_version_sets_version_to_1() {
        assert_eq!(create_sample().version(), 1);
    }

    #[test]
    fn increase_version_increments_version() {
        let entity = create_sample();

        let updated = entity.copy().increase_version().build().unwrap();

        assert_eq!(updated.version(), 2);
    }

    #[test]
    fn version_sets_explicit_version() {
        let entity = SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .version(5)
            .build()
            .unwrap();

        assert_eq!(entity.version(), 5);
    }

    #[test]
    fn version_rejects_zero() {
        let built = SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .version(0)
            .build();

        // Java's `Entity` says it shorter than `Model` does; the same here.
        assert_eq!(invalid(built), "version must be >= 1");
    }

    #[test]
    fn version_rejects_negative() {
        let built = SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .version(-1)
            .build();

        assert_eq!(invalid(built), "version must be >= 1");
    }

    // ---- validation

    #[test]
    fn build_rejects_null_id() {
        let built = SampleEntityBuilder::new()
            .state(GenericState::Active)
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "id cannot be null");
    }

    #[test]
    fn build_rejects_null_state() {
        let built = SampleEntityBuilder::new()
            .id(Id::random())
            .with_initial_version()
            .build();

        assert_eq!(invalid(built), "state cannot be null");
    }

    #[test]
    fn build_rejects_null_version() {
        let built = SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .build();

        assert_eq!(invalid(built), "version cannot be null");
    }

    // ---- copyBase

    #[test]
    fn copy_base_copies_all_fields() {
        let original = SampleEntityBuilder::new()
            .id(Id::random())
            .state(GenericState::Active)
            .version(3)
            .build()
            .unwrap();

        let copy = original.copy().build().unwrap();

        assert_eq!(copy.id(), original.id());
        assert_eq!(copy.state(), original.state());
        assert_eq!(copy.version(), original.version());
    }

    #[test]
    fn copy_base_allows_field_override() {
        let original = create_sample();

        let updated = original
            .copy()
            .state(GenericState::Deleted)
            .increase_version()
            .build()
            .unwrap();

        assert_eq!(updated.id(), original.id());
        assert_eq!(updated.state(), GenericState::Deleted);
        assert_eq!(updated.version(), 2);
    }

    // ---- equality

    #[test]
    fn equals_same_fields() {
        let id = Id::random();
        let build = || {
            SampleEntityBuilder::new()
                .id(id)
                .state(GenericState::Active)
                .with_initial_version()
                .build()
                .unwrap()
        };

        assert_eq!(build(), build());
    }

    #[test]
    fn not_equal_different_id() {
        assert_ne!(create_sample(), create_sample());
    }

    #[test]
    fn not_equal_different_state() {
        let id = Id::random();
        let with_state = |state| {
            SampleEntityBuilder::new()
                .id(id)
                .state(state)
                .with_initial_version()
                .build()
                .unwrap()
        };

        assert_ne!(
            with_state(GenericState::Active),
            with_state(GenericState::Deleted)
        );
    }

    #[test]
    fn not_equal_different_version() {
        let id = Id::random();
        let a = SampleEntityBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .with_initial_version()
            .build()
            .unwrap();
        let b = SampleEntityBuilder::new()
            .id(id)
            .state(GenericState::Active)
            .version(2)
            .build()
            .unwrap();

        assert_ne!(a, b);
    }

    // ---- Persistable

    #[test]
    fn is_model_returns_false() {
        assert!(!SampleEntity::is_model());
    }

    #[test]
    fn next_version_returns_copy_with_incremented_version() {
        let entity = create_sample();

        let next = entity.next_version();

        assert_eq!(next.version(), 2);
        assert_eq!(next.id(), entity.id());
    }
}

mod id_test {
    use ekbatan::ModelId;
    use uuid::Uuid;

    use super::*;

    /// Java's `DummyModel`: only the type argument.
    struct DummyModel;

    #[test]
    fn of_with_uuid_creates_id() {
        let uuid = Uuid::new_v4();

        let id = Id::<DummyModel>::of(uuid);

        assert_eq!(id.value(), uuid);
    }

    #[test]
    fn random_creates_non_null_id() {
        let id = Id::<DummyModel>::random();

        assert!(!id.value().is_nil());
    }

    #[test]
    fn random_creates_unique_ids() {
        assert_ne!(Id::<DummyModel>::random(), Id::<DummyModel>::random());
    }

    #[test]
    fn equals_same_uuid_same_type() {
        let uuid = Uuid::new_v4();

        assert_eq!(Id::<DummyModel>::of(uuid), Id::<DummyModel>::of(uuid));
    }

    #[test]
    fn equals_different_uuid() {
        assert_ne!(Id::<DummyModel>::random(), Id::<DummyModel>::random());
    }

    #[test]
    fn hash_code_consistent_with_equals() {
        let uuid = Uuid::new_v4();
        let hasher = RandomState::new();

        assert_eq!(
            hasher.hash_one(Id::<DummyModel>::of(uuid)),
            hasher.hash_one(Id::<DummyModel>::of(uuid))
        );
    }

    #[test]
    fn to_string_returns_uuid_string() {
        let uuid = Uuid::new_v4();

        assert_eq!(Id::<DummyModel>::of(uuid).to_string(), uuid.to_string());
    }

    /// Java's `stringValue()` is `ModelId`'s; here `ModelId::uuid` gives the value it prints.
    #[test]
    fn string_value_returns_uuid_string() {
        let uuid = Uuid::new_v4();
        let id = Id::<DummyModel>::of(uuid);

        assert_eq!(ModelId::uuid(&id).to_string(), uuid.to_string());
    }

    /// Java's `getId()` is another name for `getValue()`; here `ModelId::uuid` and `value()`.
    #[test]
    fn get_id_returns_same_as_get_value() {
        let id = Id::<DummyModel>::random();

        assert_eq!(ModelId::uuid(&id), id.value());
    }
}

mod shard_identifier_test {
    use ekbatan::{ShardIdentifier, ShardedId};

    use super::*;

    #[test]
    fn should_accept_minimum_coordinates() {
        let shard =
            ShardIdentifier::of(ShardIdentifier::MIN_GROUP, ShardIdentifier::MIN_MEMBER).unwrap();

        assert_eq!(shard.group, 0);
        assert_eq!(shard.member, 0);
    }

    #[test]
    fn should_accept_maximum_coordinates() {
        let shard =
            ShardIdentifier::of(ShardIdentifier::MAX_GROUP, ShardIdentifier::MAX_MEMBER).unwrap();

        assert_eq!(shard.group, 255);
        assert_eq!(shard.member, 63);
    }

    #[test]
    fn should_reject_group_above_range() {
        assert_eq!(
            invalid(ShardIdentifier::of(256, 0)),
            "group must be 0 or 255 or between them"
        );
    }

    #[test]
    fn should_reject_member_above_range() {
        assert_eq!(
            invalid(ShardIdentifier::of(0, 64)),
            "member must be 0 or 63 or between them"
        );
    }

    #[test]
    fn should_round_trip_maximum_coordinates_through_sharded_uuid() {
        let shard =
            ShardIdentifier::of(ShardIdentifier::MAX_GROUP, ShardIdentifier::MAX_MEMBER).unwrap();

        let decoded = ShardedId::<()>::generate(shard).shard();

        assert_eq!(decoded, shard);
    }
}
