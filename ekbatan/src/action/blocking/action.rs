//! `Action`: an action whose `perform` is a plain `fn`. `aio::AsyncAction` is the async twin;
//! every `Action` is also an `AsyncAction`.

use crate::Error;
use crate::action::{ActionParams, ActionPlan};
use crate::aio::AsyncAction;

/// One unit of domain work: Java's `Action<PARAM, RESULT>`. One instance serves every call, so
/// it holds only what its constructor gave it (repositories, a clock); what one call stages goes
/// on the `plan` it is handed.
///
/// `perform` returns `Err` to abort: nothing it staged is written. An app's own error goes in
/// `Error::action(...)`. Every `Action` is also an `AsyncAction` (its async twin), so it
/// registers with `ActionRegistry::builder().with_action(...)` like any other.
///
/// `#[ekbatan::action]` on the action's own impl block writes this impl from `perform`, and
/// `AsyncAction`'s for an `async fn perform`: `Params` from the `params: &Params` parameter,
/// `Result` from the return type. The principal is `perform`'s to take or leave out; methods of
/// the action's own may sit in the same block, and a generic action works as any other.
///
/// ```
/// use std::marker::PhantomData;
///
/// use ekbatan::action::{ActionPlan, ActionRegistry};
/// use ekbatan::{Error, action, action_params};
///
/// #[action_params]
/// pub struct Params {
///     pub owner_id: u64,
/// }
///
/// pub struct CountOwner;
///
/// #[action]
/// impl CountOwner {
///     fn perform(&self, _plan: &mut ActionPlan, params: &Params) -> Result<u64, Error> {
///         Ok(params.owner_id)
///     }
/// }
///
/// pub struct Greet<T>(PhantomData<fn() -> T>);
///
/// #[action]
/// impl<T: 'static> Greet<T> {
///     async fn perform(
///         &self,
///         _plan: &mut ActionPlan,
///         principal: Option<&str>,
///         _params: &Params,
///     ) -> Result<String, Error> {
///         Ok(Self::greeting(principal))
///     }
///
///     fn greeting(principal: Option<&str>) -> String {
///         format!("hello {}", principal.unwrap_or("nobody"))
///     }
/// }
///
/// let actions = ActionRegistry::builder()
///     .with_action(CountOwner)
///     .with_action(Greet::<u8>(PhantomData))
///     .build();
/// ```
///
/// Refused at compile time, each with a message on the line at fault: a block without `perform`;
///
/// ```compile_fail
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn close(&self) {}
/// }
/// ```
///
/// `perform` without the plan, or with the plan, principal and params in another order;
///
/// ```compile_fail
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(&self, params: &Params) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(&self, params: &Params, plan: &mut ActionPlan) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(
///         &self,
///         plan: &mut ActionPlan,
///         params: &Params,
///         principal: Option<&str>,
///     ) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
///
/// `self` taken other than as `&self` (one instance serves every call);
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(self, plan: &mut ActionPlan, params: &Params) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
///
/// params taken other than borrowed;
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(&self, plan: &mut ActionPlan, params: Params) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
///
/// a return type other than `Result<_, _>`;
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl Close {
///     fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Option<()> {
///         Some(())
///     }
/// }
/// ```
///
/// and the macro on an `impl Action for ..` written by hand, which needs no macro.
///
/// ```compile_fail
/// # use ekbatan::action::ActionPlan;
/// # #[ekbatan::action_params] pub struct Params {}
/// pub struct Close;
///
/// #[ekbatan::action]
/// impl ekbatan::blocking::Action for Close {
///     type Params = Params;
///     type Result = ();
///
///     fn perform(
///         &self,
///         _: &mut ActionPlan,
///         _: Option<&str>,
///         _: &Params,
///     ) -> Result<(), ekbatan::Error> {
///         Ok(())
///     }
/// }
/// ```
pub trait Action: Send + Sync + 'static {
    /// The input, written to the event log as a JSON object with Java's camelCase keys: a struct
    /// marked `#[ekbatan::action_params]` (see `ActionParams`).
    type Params: ActionParams + Send + Sync;
    type Result: Send;

    fn perform(
        &self,
        plan: &mut ActionPlan,
        principal: Option<&str>,
        params: &Self::Params,
    ) -> Result<Self::Result, Error>;
}

impl<A: Action> AsyncAction for A {
    type Params = A::Params;
    type Result = A::Result;

    async fn perform(
        &self,
        plan: &mut ActionPlan,
        principal: Option<&str>,
        params: &A::Params,
    ) -> Result<A::Result, Error> {
        tokio::task::block_in_place(|| Action::perform(self, plan, principal, params))
    }
}
