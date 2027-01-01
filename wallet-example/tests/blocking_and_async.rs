//! The Blocking and async page's claims about blocking code in async code: on a multi-thread
//! runtime a blocking call holds up only its own task, and on a current-thread runtime blocking
//! event handlers run side by side and can call the blocking API.

mod common;

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ekbatan::action::ActionRegistry;
use ekbatan::aio::AsyncActionExecutor;
use ekbatan::blocking::{EventHandler, Repository, block_on};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository, EventNotificationState,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Dialect, Error, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::WalletCreatedEvent;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, start};

/// On a multi-thread runtime, a blocking call made from async code holds up its own task, and
/// whatever that task joins or selects, until it is done. The runtime's other tasks go on, even with one
/// worker thread: `block_in_place` hands them to another thread first.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn on_a_multi_thread_runtime_a_blocking_call_holds_up_only_its_own_task() {
    let ticks = Arc::new(AtomicU32::new(0));
    let ticking = ticks.clone();
    let other_task = tokio::spawn(async move {
        loop {
            ticking.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    let seen = ticks.clone();
    let (other_tasks_ticks, joined_ticks, selected_ticks) = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let before = seen.load(Ordering::SeqCst);
        block_on(tokio::time::sleep(Duration::from_millis(300)));
        let other_tasks_ticks = seen.load(Ordering::SeqCst) - before;

        let joined = AtomicU32::new(0);
        let ((), joined_ticks) = tokio::join!(
            async {
                for _ in 0..5 {
                    joined.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            },
            async {
                let before = joined.load(Ordering::SeqCst);
                block_on(tokio::time::sleep(Duration::from_millis(300)));
                joined.load(Ordering::SeqCst) - before
            },
        );

        let selected = AtomicU32::new(0);
        let selected_ticks = tokio::select! {
            biased;
            () = async {
                for _ in 0..100 {
                    selected.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => panic!("the ticking branch ended first"),
            ticks = async {
                let before = selected.load(Ordering::SeqCst);
                block_on(tokio::time::sleep(Duration::from_millis(300)));
                selected.load(Ordering::SeqCst) - before
            } => ticks,
        };
        (other_tasks_ticks, joined_ticks, selected_ticks)
    })
    .await
    .unwrap();
    other_task.abort();

    assert!(
        other_tasks_ticks >= 10,
        "the other task ticked {other_tasks_ticks} times in 300 ms"
    );
    assert_eq!(joined_ticks, 0, "a future joined in the same task waits");
    assert_eq!(selected_ticks, 0, "a branch of the same select! waits");
    println!(
        "during a 300 ms blocking call: another task ticked {other_tasks_ticks} times, a joined \
         future {joined_ticks} times, a select! branch {selected_ticks} times"
    );
}

#[derive(Default)]
struct AtOnce {
    running: AtomicI32,
    most: AtomicI32,
}

/// A blocking handler that counts the wallets through the blocking repository, then takes
/// 300 ms, counting how many handlers run at once.
struct CountsWallets {
    name: &'static str,
    wallets: Arc<WalletRepository>,
    at_once: Arc<AtOnce>,
    counted: Arc<Mutex<Vec<i64>>>,
}

impl EventHandler for CountsWallets {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let now = self.at_once.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.at_once.most.fetch_max(now, Ordering::SeqCst);
        let wallets = Repository::count(&*self.wallets)?;
        std::thread::sleep(Duration::from_millis(300));
        self.counted.lock().unwrap().push(wallets);
        self.at_once.running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

/// On a current-thread runtime the event handling job runs each blocking handler on a thread of
/// its own: the handlers of a batch run side by side, and each can call the blocking API.
#[tokio::test(flavor = "current_thread")]
async fn on_a_current_thread_runtime_blocking_handlers_run_side_by_side_and_can_use_the_blocking_api()
 {
    let cluster = start(Dialect::Sqlite).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("test.blocking_and_async")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()
        .unwrap();
    executor
        .execute::<WalletCreateAction>(
            Some("tester"),
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();

    let at_once = Arc::new(AtOnce::default());
    let counted = Arc::new(Mutex::new(Vec::new()));
    let handler = |name| CountsWallets {
        name,
        wallets: wallets.clone(),
        at_once: at_once.clone(),
        counted: counted.clone(),
    };
    let handlers = EventHandlerRegistry::builder()
        .with_handler(handler("counts-a"))
        .with_handler(handler("counts-b"))
        .with_handler(handler("counts-c"))
        .build()
        .unwrap();
    EventFanoutJob::new(registry.clone(), handlers.clone())
        .drain_one_round()
        .await
        .unwrap();
    EventHandlingJob::new(registry.clone(), handlers.clone())
        .drain_one_round()
        .await
        .unwrap();

    let mut db = registry.primary(GLOBAL).unwrap();
    let states: Vec<EventNotificationState> = EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .map(|n| n.state)
        .collect();
    assert_eq!(states, [EventNotificationState::Succeeded; 3]);
    assert_eq!(*counted.lock().unwrap(), [1, 1, 1]);
    assert_eq!(at_once.most.load(Ordering::SeqCst), 3);
    println!(
        "three blocking handlers ran at once, each counting the wallets through the blocking repository"
    );
}
