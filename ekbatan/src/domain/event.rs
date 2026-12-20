//! `ModelEvent`: what a model emits with a change, written to the event log. Java's
//! `ModelEvent`.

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

/// What every event can do whatever its model: name its type, write its JSON, be downcast.
/// `#[model_event]` implements it, and only it: an event is not written by hand, so each is named
/// by its type, as the handlers that subscribe to it name it, and written as the macro writes it.
///
/// ```compile_fail
/// # struct Wallet;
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
///
///     fn as_any(&self) -> &dyn std::any::Any {
///         self
///     }
/// }
/// ```
pub trait AnyModelEvent:
    crate::__private::ModelEventSeal + fmt::Debug + Send + Sync + 'static
{
    /// The event's type name, as Java uses the simple class name: `WalletCreatedEvent`.
    fn event_type(&self) -> &'static str {
        short_name(std::any::type_name::<Self>())
    }

    /// The full type path, to tell apart two event types with one simple name.
    fn type_path(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// The event's own fields as JSON text, in declaration order.
    fn to_json(&self) -> Result<String, Error>;

    fn as_any(&self) -> &dyn std::any::Any;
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
