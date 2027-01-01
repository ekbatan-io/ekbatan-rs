//! What the ActionPlan page says the plan does, with no database: what staging gives back, the
//! order things are kept in, one change per row, and what the reading methods show. An entity
//! stages like a model and carries no events.

use ekbatan::action::ActionPlan;
use ekbatan::{Clock, Error, Model, Persistable, ShardIdentifier, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Notification, Wallet};

fn wallet(balance: i64) -> Wallet {
    Wallet::create_wallet(
        ShardIdentifier::new(0, 0),
        Uuid::new_v4(),
        "EUR",
        Decimal::new(balance, 0),
        SystemClock.instant(),
    )
    .build()
    .unwrap()
}

fn notification() -> Notification {
    Notification::create_notification(Uuid::new_v4(), "DEPOSIT", "a@example.com", "hi")
        .build()
        .unwrap()
}

#[test]
fn add_gives_back_the_value_as_given_and_update_the_next_version() {
    let mut plan = ActionPlan::new();
    assert!(!plan.has_changes());
    let new = wallet(1);
    let added: Wallet = plan.add(new.clone()).unwrap();
    // As given: the plan fills in nothing, events included.
    assert_eq!(added, new);
    assert_eq!(added.version(), 1);
    assert_eq!(added.events().len(), 1);
    assert!(plan.has_changes());

    let read = wallet(2);
    let changed = read.deposit(Decimal::ONE).unwrap();
    let updated = plan.update(changed.clone()).unwrap();
    assert_eq!(updated.version(), changed.version() + 1);
    assert_eq!(updated, changed.next_version());
    assert_eq!(updated.events().len(), 2, "its events stay on it");
    // `updates` keeps the value as staged, at the version it was read at.
    assert_eq!(plan.updates::<Wallet>(), std::slice::from_ref(&changed));
    assert_eq!(plan.updates::<Wallet>()[0].version(), 1);
    assert_eq!(plan.additions::<Wallet>(), [new]);
    assert!(plan.additions::<Notification>().is_empty());
    assert!(plan.updates::<Notification>().is_empty());
}

#[test]
fn add_all_and_update_all_keep_the_order_and_stop_at_the_first_error() {
    let mut plan = ActionPlan::new();
    let batch = vec![wallet(1), wallet(2), wallet(3)];
    let added = plan.add_all(batch.clone()).unwrap();
    assert_eq!(added, batch);
    assert_eq!(plan.additions::<Wallet>(), &batch[..]);

    let changed: Vec<Wallet> = [wallet(4), wallet(5)]
        .iter()
        .map(|w| w.deposit(Decimal::ONE).unwrap())
        .collect();
    let updated = plan.update_all(changed.clone()).unwrap();
    let next: Vec<Wallet> = changed.iter().map(Wallet::next_version).collect();
    assert_eq!(updated, next);

    // The second of three is staged already: the call stops there, with its error.
    let mut plan = ActionPlan::new();
    let (a, b, c) = (wallet(1), wallet(2), wallet(3));
    plan.add(b.clone()).unwrap();
    let refused = plan.add_all(vec![a.clone(), b.clone(), c.clone()]);
    assert!(matches!(refused, Err(Error::Unexpected(_))), "{refused:?}");
    let ids: Vec<_> = plan.additions::<Wallet>().iter().map(|w| *w.id()).collect();
    assert_eq!(ids, [*b.id(), *a.id()], "c was never staged");
}

#[test]
fn one_row_is_staged_once() {
    let mut plan = ActionPlan::new();
    let new = wallet(1);
    plan.add(new.clone()).unwrap();
    let twice = plan.update(new.deposit(Decimal::TEN).unwrap());
    let message = match twice {
        Err(Error::Unexpected(message)) => message,
        other => panic!("{other:?}"),
    };
    assert!(
        message.starts_with(&format!(
            "Wallet {} is already registered for addition operation, cannot update. ",
            new.id()
        )),
        "{message}"
    );
    let again = plan.add(new.clone());
    assert!(
        matches!(&again, Err(Error::Unexpected(m)) if m.contains("already registered for addition operation, cannot add")),
        "{again:?}"
    );

    let mut plan = ActionPlan::new();
    let read = wallet(1);
    plan.update(read.clone()).unwrap();
    let again = plan.update(read.clone());
    assert!(
        matches!(&again, Err(Error::Unexpected(m)) if m.contains("already registered for update operation, cannot update")),
        "{again:?}"
    );

    // Composed first, then staged once: fine.
    let mut plan = ActionPlan::new();
    let composed = read
        .deposit(Decimal::TEN)
        .unwrap()
        .deposit(Decimal::ONE)
        .unwrap();
    plan.update(composed).unwrap();
}

#[test]
fn changes_and_events_in_the_order_things_were_staged() {
    let mut plan = ActionPlan::new();
    let first = wallet(1);
    let read = wallet(2).copy().events(Vec::new()).build().unwrap();
    let deposited = read.deposit(Decimal::ONE).unwrap();
    plan.update(deposited).unwrap();
    plan.add(notification()).unwrap();
    plan.add(first).unwrap();

    let changes: Vec<_> = plan
        .changes()
        .map(|c| {
            (
                c.model_name(),
                c.addition_count(),
                c.update_count(),
                c.events().len(),
            )
        })
        .collect();
    // Types in the order first staged; an entity has no events.
    assert_eq!(changes, [("Wallet", 1, 1, 2), ("Notification", 1, 0, 0)]);
    // Per type, its additions first, then its updates.
    let events: Vec<_> = plan.events().iter().map(|e| e.event_type()).collect();
    assert_eq!(events, ["WalletCreatedEvent", "WalletMoneyDepositedEvent"]);
}
