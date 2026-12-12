//! `ActionParams`: what an action's input must be to go into the event log.

use serde::Serialize;

/// An action's input, written to the event log as a JSON object with Java's camelCase keys, as
/// Java's Jackson writes a params record. `#[action_params]` implements it, and derives `Clone`,
/// `Debug` and serde's `Serialize` / `Deserialize` with `rename_all = "camelCase"`, so the params
/// are written and read back by the same rule. Both `Action` traits require it, so params
/// without it don't compile. Don't implement it by hand: the camelCase keys are what it promises.
///
/// ```
/// #[ekbatan::action_params]
/// pub struct OpenWalletParams {
///     pub owner_id: uuid::Uuid, // written as "ownerId"
///     pub currency: String,
/// }
///
/// #[ekbatan::action_params]
/// pub struct NoParams {}
///
/// #[ekbatan::action_params]
/// #[serde(deny_unknown_fields)] // serde's other options are the app's
/// pub struct StrictParams {
///     pub owner_id: u64,
/// }
/// ```
///
/// A struct nested in the params is written by its own serde rules: give it
/// `#[serde(rename_all = "camelCase")]` too, or its keys stay as its field names.
///
/// Refused at compile time, because the event log writes params as a JSON object of their
/// fields, as Java's record: params without the macro, and `()`;
///
/// ```compile_fail
/// # use serde::Serialize;
/// #[derive(Serialize)]
/// pub struct OpenWalletParams { pub owner_id: u64 }
///
/// struct OpenWallet;
/// impl ekbatan::blocking::Action for OpenWallet {
///     type Params = OpenWalletParams;
///     type Result = ();
///     fn perform(&self, _: &mut ekbatan::action::ActionPlan, _: Option<&str>, _: &OpenWalletParams)
///         -> Result<(), ekbatan::Error> { Ok(()) }
/// }
/// ```
///
/// ```compile_fail
/// struct Ping;
/// impl ekbatan::blocking::Action for Ping {
///     type Params = ();
///     type Result = ();
///     fn perform(&self, _: &mut ekbatan::action::ActionPlan, _: Option<&str>, _: &())
///         -> Result<(), ekbatan::Error> { Ok(()) }
/// }
/// ```
///
/// a unit struct, a tuple struct and an enum (write `pub struct NoParams {}` for an action with
/// no input);
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// pub struct NoParams;
/// ```
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// pub struct OwnerParams(u64);
/// ```
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// pub enum Choice { Open, Close }
/// ```
///
/// a `rename_all` of the params' own, which would take Java's keys away;
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// #[serde(rename_all = "snake_case")]
/// pub struct OpenWalletParams { pub owner_id: u64 }
/// ```
///
/// serde's `transparent`, `into`, `from` and `try_from`, which write or read the params as
/// another type's JSON rather than their own fields';
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// #[serde(transparent)]
/// pub struct OwnerParams { pub owner_id: u64 }
/// ```
///
/// and a `#[derive]` of what the macro derives itself.
///
/// ```compile_fail
/// #[ekbatan::action_params]
/// #[derive(Clone)]
/// pub struct OwnerParams { pub owner_id: u64 }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not action params: put `#[ekbatan::action_params]` on it",
    label = "not marked `#[ekbatan::action_params]`",
    note = "the event log writes params as a JSON object with Java's camelCase keys, which the \
            macro derives; for an action with no input, write `#[ekbatan::action_params] pub \
            struct NoParams {{}}`"
)]
pub trait ActionParams: Serialize {}
