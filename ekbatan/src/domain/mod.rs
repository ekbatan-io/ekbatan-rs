//! What the framework stores: Java's `Persistable`, `Model`, `Entity`, `ModelEvent`, `Id`,
//! `GenericState`. A model is immutable: a change makes a new version through its builder
//! (`copy()...build()`), and a model carries the events of its change. An entity is tracked
//! the same way but emits no events.
//!
//! Rust has no inheritance, so the fields Java's base classes hold live in one field, `base`
//! (`ModelBase` / `EntityBase`), that `#[model]` / `#[entity]` add to the struct, together with
//! the builder (Java's `@AutoBuilder`).

mod entity;
mod event;
mod id;
mod model;
mod state;

pub use entity::{Entity, EntityBase, EntityBuilderBase};
pub(crate) use event::short_name;
pub use event::{AnyModelEvent, ModelEvent, event_type_name};
pub use id::Id;
pub use model::{Model, ModelBase, ModelBuilderBase};
pub use state::GenericState;

use std::fmt;

use uuid::Uuid;

use crate::{Error, ShardKey, ShardedId};

/// What a repository stores: Java's `Persistable`.
pub trait Persistable: Clone + Send + Sync + 'static {
    type Id: ModelId;

    fn id(&self) -> &Self::Id;
    fn version(&self) -> i64;
    /// The same object at the next version: Java's `nextVersion()`.
    fn next_version(&self) -> Self;
    /// `true` for a model, `false` for an entity: Java's `isModel()`.
    fn is_model() -> bool;
    /// The type's simple name, as Java's `getSimpleName()`: the event log's `model_type`.
    fn model_name() -> &'static str;
    /// The events this version carries, whatever their type; empty for an entity. The action
    /// executor writes them to the event log.
    fn emitted_events(&self) -> Vec<&dyn AnyModelEvent> {
        Vec::new()
    }

    /// The same object without the events it carries: what `ActionPlan::add` and `update` hand
    /// back, so a model an action returned can go into the next action without its events being
    /// written a second time. An entity carries none.
    fn without_events(&self) -> Self {
        self.clone()
    }
}

/// Refuses an update of a row at the largest version, `i64::MAX`: it has no next version. Java's
/// `nextVersion()` refuses it too (its long wraps negative and the builder refuses that). Here it
/// is refused before any SQL, the same on every database. Without it, one row's next version,
/// worked out here, would panic in a debug build and be written as `i64::MIN` in a release one;
/// several rows' `version + 1`, worked out by the database, would fail on PostgreSQL, MySQL and
/// MariaDB each in its own words and be stored as a floating-point number by SQLite.
pub(crate) fn check_next_version<P: Persistable>(persistable: &P) -> Result<(), Error> {
    if persistable.version() == i64::MAX {
        return Err(Error::Invalid(format!(
            "{} {} is at version {}, the largest a version can be: it can't be updated again",
            P::model_name(),
            persistable.id(),
            i64::MAX
        )));
    }
    Ok(())
}

/// `version + 1`, for `next_version()`, which has no way to refuse: at `i64::MAX` it panics, the
/// same in every build (plain `+` would wrap negative in a release build). `ActionPlan::update`
/// and the repositories refuse such a row with [`Error::Invalid`] before it gets here.
pub(crate) fn next_version_number(version: i64) -> i64 {
    version.checked_add(1).unwrap_or_else(|| {
        panic!(
            "version {version} is the largest a version can be: it has no next version \
             (ActionPlan::update and the repositories refuse it with Error::Invalid)"
        )
    })
}

/// An id: a UUID that may know its shard. Java's `ModelId`.
pub trait ModelId:
    ShardKey + Clone + Eq + fmt::Debug + fmt::Display + Send + Sync + 'static
{
    fn uuid(&self) -> Uuid;
}

impl<M: 'static> ModelId for ShardedId<M> {
    fn uuid(&self) -> Uuid {
        ShardedId::uuid(self)
    }
}

pub(crate) fn missing(field: &str) -> Error {
    Error::Invalid(format!("{field} cannot be null"))
}
