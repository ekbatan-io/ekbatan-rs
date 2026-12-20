//! `ModelEvent`: what a model emits with a change, written to the event log. Java's
//! `ModelEvent`.

use std::any::Any;
use std::fmt;

use crate::Error;

/// An event a model emits: Java's `ModelEvent`. `#[model_event(Model)]` implements it, and
/// derives serde's `Serialize` / `Deserialize` with Java's camelCase field names.
///
/// Java's event holds `modelId` and `modelName` itself; here the event log takes them from the
/// model the event is attached to, and writes them first in the payload as Java's JSON has them.
///
/// ```
/// # struct Wallet;
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletMoneyDepositedEvent {
///     pub amount: i64,
///     #[serde(rename = "note")]
///     pub model_id: String,
/// }
///
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletClosedEvent {}
/// ```
///
/// Refused at compile time, because the event log writes an event as a JSON object of its fields
/// with `modelId` and `modelName` first: a unit struct and a tuple struct (write
/// `pub struct WalletClosedEvent {}` for an event with no fields), and a field that would be
/// written as `modelId` or `modelName`.
///
/// ```compile_fail
/// # struct Wallet;
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletClosedEvent;
/// ```
///
/// ```compile_fail
/// # struct Wallet;
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletMoneyDepositedEvent(i64);
/// ```
///
/// ```compile_fail
/// # struct Wallet;
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletTaggedEvent {
///     pub model_id: String,
/// }
/// ```
///
/// ```compile_fail
/// # struct Wallet;
/// #[ekbatan::model_event(Wallet)]
/// pub struct WalletTaggedEvent {
///     #[serde(rename = "modelName")]
///     pub tag: String,
/// }
/// ```
pub trait ModelEvent<M>: AnyModelEvent {}

/// What every event can do whatever its model: write its JSON. `#[model_event]` implements it,
/// and an impl written by hand works the same.
///
/// The rest comes from the event's type, through [`EventTypeInfo`], which no event writes: an
/// event is named by its type, as Java's is by its class, and its handlers subscribe by that name.
///
/// ```
/// use ekbatan::{AnyModelEvent, ModelEvent};
/// use serde::{Deserialize, Serialize};
/// # struct Wallet;
///
/// #[derive(Clone, Debug, Serialize, Deserialize)]
/// #[serde(rename_all = "camelCase")]
/// pub struct WalletNoteAddedEvent {
///     pub note_text: String,
/// }
///
/// impl AnyModelEvent for WalletNoteAddedEvent {
///     fn to_json(&self) -> Result<String, ekbatan::Error> {
///         ekbatan::json::to_string(self)
///     }
/// }
///
/// impl ModelEvent<Wallet> for WalletNoteAddedEvent {}
///
/// let event: &dyn AnyModelEvent = &WalletNoteAddedEvent { note_text: "hi".to_owned() };
/// assert_eq!(event.event_type(), "WalletNoteAddedEvent");
/// assert_eq!(ekbatan::event_type_name::<WalletNoteAddedEvent>(), "WalletNoteAddedEvent");
/// assert_eq!(event.to_json().unwrap(), r#"{"noteText":"hi"}"#);
/// ```
///
/// An event can't name itself: `event_type` is not a method it writes.
///
/// ```compile_fail,E0407
/// #[derive(Debug)]
/// pub struct WalletRenamedEvent {}
///
/// impl ekbatan::AnyModelEvent for WalletRenamedEvent {
///     fn event_type(&self) -> &'static str {
///         "Renamed"
///     }
///
///     fn to_json(&self) -> Result<String, ekbatan::Error> {
///         Ok("{}".to_owned())
///     }
/// }
/// ```
pub trait AnyModelEvent: EventTypeInfo + fmt::Debug + Send + Sync + 'static {
    /// The event's own fields as JSON text, in declaration order.
    fn to_json(&self) -> Result<String, Error>;
}

/// What Ekbatan takes from an event's type alone: the name it is written and handled under, its
/// full path, and the event as `Any`. Implemented here for every event and by nothing else, so an
/// event is always named by its type, the name its handlers subscribe by. An impl of an app's own
/// conflicts with this one:
///
/// ```compile_fail,E0119
/// #[derive(Debug)]
/// pub struct WalletRenamedEvent {}
///
/// impl ekbatan::AnyModelEvent for WalletRenamedEvent {
///     fn to_json(&self) -> Result<String, ekbatan::Error> {
///         Ok("{}".to_owned())
///     }
/// }
///
/// impl ekbatan::EventTypeInfo for WalletRenamedEvent {
///     fn event_type(&self) -> &'static str {
///         "Renamed"
///     }
///
///     fn type_path(&self) -> &'static str {
///         "Renamed"
///     }
///
///     fn as_any(&self) -> &dyn std::any::Any {
///         self
///     }
/// }
/// ```
pub trait EventTypeInfo {
    /// The event's type name, as Java uses the simple class name: `WalletCreatedEvent`.
    fn event_type(&self) -> &'static str;

    /// The full type path, to tell apart two event types with one simple name.
    fn type_path(&self) -> &'static str;

    /// The event itself, for a handler or a test to downcast to its type.
    fn as_any(&self) -> &dyn Any;
}

impl<E: AnyModelEvent> EventTypeInfo for E {
    fn event_type(&self) -> &'static str {
        event_type_name::<E>()
    }

    fn type_path(&self) -> &'static str {
        std::any::type_name::<E>()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `wallet_example::model::WalletCreatedEvent` -> `WalletCreatedEvent`: Java's simple class name.
/// The event type name an event of type `E` is logged under: its simple type name, as Java's
/// `getSimpleName()`.
pub fn event_type_name<E: AnyModelEvent>() -> &'static str {
    short_name(std::any::type_name::<E>())
}

pub(crate) fn short_name(full: &'static str) -> &'static str {
    let path = full.split('<').next().unwrap_or(full);
    path.rsplit("::").next().unwrap_or(path)
}
