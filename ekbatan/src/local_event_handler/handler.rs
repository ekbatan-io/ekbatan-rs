//! Java's `EventHandler`, `EventEnvelope` and `EventHandlerRegistry`.

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::notification::EventNotification;
use crate::aio::AsyncEventHandler;
use crate::distributed_jobs::java_duration;
use crate::{Error, Instant, event_type_name};

/// One delivery: the event, and the action it came from. Java's `EventEnvelope`.
#[derive(Clone, Debug)]
pub struct EventEnvelope<E> {
    pub event: E,
    /// The `eventlog.events` row's id: the same on every retry, a natural idempotency key.
    pub event_id: Uuid,
    pub namespace: String,
    pub action_id: Uuid,
    pub action_name: String,
    /// The action's params, as JSON text.
    pub action_params: String,
    pub started_date: Instant,
    pub completion_date: Instant,
    pub model_id: Option<String>,
    pub model_type: Option<String>,
    pub event_date: Instant,
}

/// A handler, whatever its event type.
pub(crate) trait AnyEventHandler: Send + Sync {
    /// The event type's simple name: what the event log's `event_type` holds.
    fn event_type(&self) -> &'static str;
    /// The event type itself, and its full path, to tell two types with one simple name apart.
    fn event_type_id(&self) -> TypeId;
    fn event_type_path(&self) -> &'static str;
    /// The handler's own time limit, as its `timeout()` gave it at registration.
    fn timeout(&self) -> Option<Duration>;
    /// One delivery. The handler comes by `Arc`, so a blocking one can be moved to a thread of
    /// its own.
    fn handle<'a>(
        self: Arc<Self>,
        notification: &'a EventNotification,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

/// A handler, with its `timeout()` as it was asked once, at registration.
struct Erased<H> {
    handler: H,
    timeout: Option<Duration>,
}

impl<H: AsyncEventHandler> AnyEventHandler for Erased<H> {
    fn event_type(&self) -> &'static str {
        event_type_name::<H::Event>()
    }

    fn event_type_id(&self) -> TypeId {
        TypeId::of::<H::Event>()
    }

    fn event_type_path(&self) -> &'static str {
        std::any::type_name::<H::Event>()
    }

    fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    fn handle<'a>(self: Arc<Self>, n: &'a EventNotification) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let payload = n
                .payload
                .as_deref()
                .ok_or_else(|| Error::Unexpected(format!("event {} has no payload", n.event_id)))?;
            let event: H::Event = read_event(payload)?;
            let envelope = EventEnvelope {
                event,
                event_id: n.event_id,
                namespace: n.namespace.clone(),
                action_id: n.action_id,
                action_name: n.action_name.clone(),
                action_params: n.action_params.clone(),
                started_date: n.started_date,
                completion_date: n.completion_date,
                model_id: n.model_id.clone(),
                model_type: n.model_type.clone(),
                event_date: n.event_date,
            };
            // A blocking handler on a runtime with no worker to spare for `block_in_place` (a
            // current-thread one) gets a thread of its own, so the runtime's one thread stays
            // free: to keep its time limit, and to run the batch's other handlers beside it.
            match (H::blocking_handle(), Handle::try_current()) {
                (Some(call), Ok(runtime))
                    if runtime.runtime_flavor() != RuntimeFlavor::MultiThread =>
                {
                    on_a_thread_of_its_own(&runtime, move || call(&self.handler, envelope)).await
                }
                _ => self.handler.handle(envelope).await,
            }
        })
    }
}

/// The event a handler takes, from the row's JSON. A value its type can't hold is refused, the
/// error naming the field: `lapse: a negative duration, which std::time::Duration can't hold ...`.
fn read_event<E: serde::de::DeserializeOwned>(payload: &str) -> Result<E, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(payload);
    let event = serde_path_to_error::deserialize(&mut deserializer).map_err(|e| {
        let path = e.path().to_string();
        let error = e.into_inner();
        if path == "." {
            error
        } else {
            serde::de::Error::custom(format!("{path}: {error}"))
        }
    })?;
    deserializer.end()?;
    Ok(event)
}

/// Runs a blocking handler call on one of the runtime's blocking threads and waits for it. If the
/// wait is dropped (the job gave up on the call) before the call has started, it never starts;
/// once started, it runs to its end, and what it returns goes nowhere. A panic in it goes on to
/// the job, which records the delivery as failed, as it does a panic anywhere else.
fn on_a_thread_of_its_own(
    runtime: &Handle,
    call: impl FnOnce() -> Result<(), Error> + Send + 'static,
) -> impl Future<Output = Result<(), Error>> + Send + 'static {
    struct AbortOnDrop(JoinHandle<Result<(), Error>>);

    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    let mut task = AbortOnDrop(runtime.spawn_blocking(call));
    async move {
        match (&mut task.0).await {
            Ok(result) => result,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(e) => Err(Error::Unexpected(format!("the handler never ran: {e}"))),
        }
    }
}

/// Every handler, by name and by event type: Java's `EventHandlerRegistry`.
#[derive(Clone, Default)]
pub struct EventHandlerRegistry {
    by_name: HashMap<String, Arc<dyn AnyEventHandler>>,
    /// Event type -> the handlers' current names, in registration order.
    subscribers: Vec<(&'static str, Vec<String>)>,
}

impl EventHandlerRegistry {
    pub fn builder() -> EventHandlerRegistryBuilder {
        EventHandlerRegistryBuilder::default()
    }

    /// The event types with at least one handler.
    pub fn handled_event_types(&self) -> Vec<String> {
        self.subscribers
            .iter()
            .map(|(t, _)| (*t).to_owned())
            .collect()
    }

    /// The names of the handlers of `event_type`.
    pub fn subscribers_for(&self, event_type: &str) -> &[String] {
        self.subscribers
            .iter()
            .find(|(t, _)| *t == event_type)
            .map_or(&[], |(_, names)| names.as_slice())
    }

    pub fn is_empty(&self) -> bool {
        self.subscribers.is_empty()
    }

    pub(crate) fn handler_for(&self, name: &str) -> Option<Arc<dyn AnyEventHandler>> {
        self.by_name.get(name).cloned()
    }
}

#[derive(Default)]
pub struct EventHandlerRegistryBuilder {
    handlers: Vec<(String, Vec<String>, Arc<dyn AnyEventHandler>)>,
}

impl EventHandlerRegistryBuilder {
    /// Adds a handler. Its `name()`, `aliases()` and `timeout()` are asked once, here.
    pub fn with_handler<H: AsyncEventHandler>(mut self, handler: H) -> Self {
        let name = handler.name();
        let aliases = handler.aliases();
        let timeout = handler.timeout();
        self.handlers
            .push((name, aliases, Arc::new(Erased { handler, timeout })));
        self
    }

    /// Java's rules, checked in Java's order with Java's words, each handler in turn: its name
    /// is not blank and not taken (by a name or an alias); its event type's simple name is not
    /// another type's (the event log knows an event by that name alone); each alias is not
    /// blank, not its own name, and not taken; its own time limit, if it has one, is more than
    /// zero.
    pub fn build(self) -> Result<EventHandlerRegistry, Error> {
        let mut registry = EventHandlerRegistry::default();
        let mut types_by_simple_name: HashMap<&'static str, (TypeId, &'static str)> =
            HashMap::new();
        let taken = |registry: &EventHandlerRegistry, key: &str| {
            if registry.by_name.contains_key(key) {
                Err(Error::Invalid(format!(
                    "Handler name or alias already registered: {key} (handler names and aliases \
                     must be globally unique)"
                )))
            } else {
                Ok(())
            }
        };
        for (name, aliases, handler) in self.handlers {
            if name.trim().is_empty() {
                return Err(Error::Invalid("handler.name() cannot be blank".to_owned()));
            }
            taken(&registry, &name)?;
            let event_type = handler.event_type();
            match types_by_simple_name.get(event_type) {
                Some((type_id, path)) if *type_id != handler.event_type_id() => {
                    return Err(Error::Invalid(format!(
                        "Event type simple name collision: {event_type} maps to both {path} and \
                         {}",
                        handler.event_type_path()
                    )));
                }
                Some(_) => {}
                None => {
                    types_by_simple_name.insert(
                        event_type,
                        (handler.event_type_id(), handler.event_type_path()),
                    );
                }
            }
            registry.by_name.insert(name.clone(), handler.clone());
            for alias in &aliases {
                if alias.trim().is_empty() {
                    return Err(Error::Invalid(
                        "handler.aliases() cannot contain blank values".to_owned(),
                    ));
                }
                if *alias == name {
                    return Err(Error::Invalid(format!(
                        "Handler alias duplicates canonical name: {name}"
                    )));
                }
                taken(&registry, alias)?;
                registry.by_name.insert(alias.clone(), handler.clone());
            }
            if let Some(limit) = handler.timeout().filter(Duration::is_zero) {
                return Err(Error::Invalid(format!(
                    "Handler '{name}' returned a timeout() of {}; it must be more than zero, or \
                     None to use the job's handler_timeout",
                    java_duration(limit)
                )));
            }
            match registry
                .subscribers
                .iter_mut()
                .find(|(t, _)| *t == event_type)
            {
                Some((_, names)) => names.push(name),
                None => registry.subscribers.push((event_type, vec![name])),
            }
        }
        Ok(registry)
    }
}

/// Java's `EventHandlerRegistryBuilderTest`, case for case.
#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::AnyModelEvent;

    #[derive(Debug, Deserialize)]
    struct FooEvent {}

    #[derive(Debug, Deserialize)]
    struct BarEvent {}

    mod first_namespace {
        #[derive(Debug, serde::Deserialize)]
        pub struct CollidingEvent {}
    }

    mod second_namespace {
        #[derive(Debug, serde::Deserialize)]
        pub struct CollidingEvent {}
    }

    macro_rules! event {
        ($($ty:ty),*) => {$(
            impl AnyModelEvent for $ty {
                fn to_json(&self) -> Result<String, Error> {
                    Ok("{}".to_owned())
                }
            }
        )*};
    }

    event!(
        FooEvent,
        BarEvent,
        first_namespace::CollidingEvent,
        second_namespace::CollidingEvent
    );

    struct TestHandler<E> {
        name: &'static str,
        aliases: Vec<String>,
        event: std::marker::PhantomData<fn() -> E>,
    }

    fn handler<E>(name: &'static str, aliases: &[&str]) -> TestHandler<E> {
        TestHandler {
            name,
            aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
            event: std::marker::PhantomData,
        }
    }

    impl<E: AnyModelEvent + serde::de::DeserializeOwned + Send> AsyncEventHandler for TestHandler<E> {
        type Event = E;

        fn name(&self) -> String {
            self.name.to_owned()
        }

        fn aliases(&self) -> Vec<String> {
            self.aliases.clone()
        }

        async fn handle(&self, _: EventEnvelope<E>) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Whether two lookup names lead to one handler.
    fn same(registry: &EventHandlerRegistry, a: &str, b: &str) -> bool {
        Arc::ptr_eq(
            &registry.handler_for(a).expect("a handler"),
            &registry.handler_for(b).expect("a handler"),
        )
    }

    fn refusal(builder: EventHandlerRegistryBuilder) -> String {
        match builder.build() {
            Ok(_) => panic!("built"),
            Err(Error::Invalid(message)) => message,
            Err(other) => panic!("not Invalid: {other:?}"),
        }
    }

    #[test]
    fn with_handlers_indexes_handlers_by_name_and_event_type() {
        let registry = EventHandlerRegistry::builder()
            .with_handler(handler::<FooEvent>("alpha", &[]))
            .with_handler(handler::<FooEvent>("beta", &[]))
            .with_handler(handler::<BarEvent>("gamma", &[]))
            .build()
            .unwrap();

        for name in ["alpha", "beta", "gamma"] {
            assert!(registry.handler_for(name).is_some(), "{name}");
        }
        assert!(!same(&registry, "alpha", "beta"));
        assert!(!same(&registry, "beta", "gamma"));
        assert!(registry.handler_for("missing").is_none());

        assert_eq!(registry.subscribers_for("FooEvent"), ["alpha", "beta"]);
        assert_eq!(registry.subscribers_for("BarEvent"), ["gamma"]);
        assert!(registry.subscribers_for("UnknownEvent").is_empty());
        assert_eq!(registry.handled_event_types(), ["FooEvent", "BarEvent"]);
    }

    #[test]
    fn with_handler_resolves_aliases_without_using_them_for_fanout() {
        let registry = EventHandlerRegistry::builder()
            .with_handler(handler::<FooEvent>("alpha", &["old-alpha", "older-alpha"]))
            .build()
            .unwrap();

        assert!(same(&registry, "alpha", "old-alpha"));
        assert!(same(&registry, "alpha", "older-alpha"));
        assert_eq!(registry.subscribers_for("FooEvent"), ["alpha"]);
    }

    #[test]
    fn with_handler_rejects_alias_that_duplicates_canonical_name() {
        let message = refusal(
            EventHandlerRegistry::builder().with_handler(handler::<FooEvent>("alpha", &["alpha"])),
        );
        assert_eq!(message, "Handler alias duplicates canonical name: alpha");
    }

    #[test]
    fn with_handler_rejects_alias_collision_with_existing_lookup_name() {
        let message = refusal(
            EventHandlerRegistry::builder()
                .with_handler(handler::<FooEvent>("alpha", &["old-alpha"]))
                .with_handler(handler::<FooEvent>("beta", &["old-alpha"])),
        );
        assert_eq!(
            message,
            "Handler name or alias already registered: old-alpha (handler names and aliases \
             must be globally unique)"
        );
    }

    #[test]
    fn with_handler_rejects_name_collision_with_existing_alias() {
        let message = refusal(
            EventHandlerRegistry::builder()
                .with_handler(handler::<FooEvent>("alpha", &["old-alpha"]))
                .with_handler(handler::<FooEvent>("old-alpha", &[])),
        );
        assert!(
            message.starts_with("Handler name or alias already registered: old-alpha"),
            "{message}"
        );
    }

    #[test]
    fn with_handler_rejects_different_event_classes_with_same_simple_name() {
        let message = refusal(
            EventHandlerRegistry::builder()
                .with_handler(handler::<first_namespace::CollidingEvent>("first", &[]))
                .with_handler(handler::<second_namespace::CollidingEvent>("second", &[])),
        );
        assert!(
            message.starts_with("Event type simple name collision: CollidingEvent"),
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

    /// Rust's own: blank names and aliases, Java's words.
    #[test]
    fn blank_names_and_aliases_are_refused() {
        assert_eq!(
            refusal(EventHandlerRegistry::builder().with_handler(handler::<FooEvent>(" ", &[]))),
            "handler.name() cannot be blank"
        );
        assert_eq!(
            refusal(
                EventHandlerRegistry::builder().with_handler(handler::<FooEvent>("alpha", &[""]))
            ),
            "handler.aliases() cannot contain blank values"
        );
    }

    /// A handler with a time limit of its own.
    struct Limited(Option<Duration>);

    impl AsyncEventHandler for Limited {
        type Event = FooEvent;

        fn name(&self) -> String {
            "limited".to_owned()
        }

        fn timeout(&self) -> Option<Duration> {
            self.0
        }

        async fn handle(&self, _: EventEnvelope<FooEvent>) -> Result<(), Error> {
            Ok(())
        }
    }

    /// The handler's own limit is kept, under its name and its aliases' alike; none by default.
    #[test]
    fn a_handlers_own_time_limit_is_kept() {
        let registry = EventHandlerRegistry::builder()
            .with_handler(Limited(Some(Duration::from_millis(1500))))
            .with_handler(handler::<BarEvent>("plain", &[]))
            .build()
            .unwrap();
        assert_eq!(
            registry.handler_for("limited").unwrap().timeout(),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(registry.handler_for("plain").unwrap().timeout(), None);
    }

    /// A zero limit is refused when the registry is built, naming the handler.
    #[test]
    fn a_zero_time_limit_is_refused() {
        assert_eq!(
            refusal(EventHandlerRegistry::builder().with_handler(Limited(Some(Duration::ZERO)))),
            "Handler 'limited' returned a timeout() of PT0S; it must be more than zero, or None \
             to use the job's handler_timeout"
        );
    }

    /// Rust's own: one event type under two handlers is no collision.
    #[test]
    fn one_event_type_for_two_handlers_is_fine() {
        let registry = EventHandlerRegistry::builder()
            .with_handler(handler::<first_namespace::CollidingEvent>("first", &[]))
            .with_handler(handler::<first_namespace::CollidingEvent>("again", &[]))
            .build()
            .unwrap();
        assert_eq!(
            registry.subscribers_for("CollidingEvent"),
            ["first", "again"]
        );
    }
}
