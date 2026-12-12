//! `ActionRegistry`: every action, by type. Java's `ActionRegistry`.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

use crate::Error;
use crate::aio::AsyncAction;

/// The simple name of an action type, as Java's `getSimpleName()`: the event log's
/// `action_name`. Generic arguments are left out, as Java's are: `Echo<Wallet>` is `Echo`.
pub fn action_name<A: AsyncAction>() -> &'static str {
    crate::domain::short_name(std::any::type_name::<A>())
}

/// Every action, by type: Java's `ActionRegistry`.
#[derive(Clone, Default)]
pub struct ActionRegistry {
    actions: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl ActionRegistry {
    pub fn builder() -> ActionRegistryBuilder {
        ActionRegistryBuilder::default()
    }

    pub fn get<A: AsyncAction>(&self) -> Result<Arc<A>, Error> {
        self.actions
            .get(&TypeId::of::<A>())
            .and_then(|action| action.clone().downcast::<A>().ok())
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "No action registered for class {}",
                    action_name::<A>()
                ))
            })
    }
}

#[derive(Default)]
pub struct ActionRegistryBuilder {
    actions: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl ActionRegistryBuilder {
    pub fn with_action<A: AsyncAction>(mut self, action: A) -> Self {
        self.actions.insert(TypeId::of::<A>(), Arc::new(action));
        self
    }

    pub fn build(self) -> ActionRegistry {
        ActionRegistry {
            actions: self.actions,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::marker::PhantomData;

    use super::*;
    use crate::action::{ActionParams, ActionPlan};

    /// What `#[action_params]` writes, by hand: the macro's paths name `::ekbatan`, which this
    /// crate's own tests can't.
    #[derive(serde::Serialize)]
    struct NoParams {}

    impl ActionParams for NoParams {}

    struct Plain;

    impl AsyncAction for Plain {
        type Params = NoParams;
        type Result = ();

        async fn perform(
            &self,
            _: &mut ActionPlan,
            _: Option<&str>,
            _: &NoParams,
        ) -> Result<(), Error> {
            Ok(())
        }
    }

    struct Echo<T>(PhantomData<fn() -> T>);

    impl<T: 'static> AsyncAction for Echo<T> {
        type Params = NoParams;
        type Result = ();

        async fn perform(
            &self,
            _: &mut ActionPlan,
            _: Option<&str>,
            _: &NoParams,
        ) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn an_action_is_named_by_its_type_without_path_or_generic_arguments() {
        assert_eq!(action_name::<Plain>(), "Plain");
        assert_eq!(action_name::<Echo<String>>(), "Echo");
        assert_eq!(
            action_name::<Echo<Echo<std::collections::HashMap<u8, u8>>>>(),
            "Echo"
        );
    }
}
