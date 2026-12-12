//! `#[action]`'s actions run as hand-written ones do: the principal reaches a `perform` that takes
//! it, under both specs and through the executor; a `perform` that leaves it out still runs; and
//! a plain `fn perform` and an `async fn perform` both write what they stage through the executor.

mod common;

use std::sync::Arc;

use ekbatan::action::{ActionPlan, ActionRegistry};
use ekbatan::aio::{AsyncActionExecutor, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, Dialect, Error, Persistable, SystemClock, action, action_params};
use ekbatan_test_support::aio::AsyncActionSpec;
use ekbatan_test_support::blocking::ActionSpec;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, start};

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

fn owner() -> OwnerParams {
    OwnerParams {
        owner_id: Uuid::new_v4(),
    }
}

fn open(owner: Uuid) -> Wallet {
    Wallet::create_wallet(GLOBAL, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// Opens a wallet and answers who ran it: an `async fn perform` that takes the principal, with a
/// method of its own in the same block.
struct OpenAsync;

#[action]
impl OpenAsync {
    async fn perform(
        &self,
        plan: &mut ActionPlan,
        principal: Option<&str>,
        params: &OwnerParams,
    ) -> Result<(Wallet, String), Error> {
        let wallet = plan.add(open(params.owner_id))?;
        Ok((wallet, Self::who(principal)))
    }

    fn who(principal: Option<&str>) -> String {
        principal.unwrap_or("nobody").to_owned()
    }
}

/// The same with a plain `fn perform`.
struct OpenBlocking;

#[action]
impl OpenBlocking {
    fn perform(
        &self,
        plan: &mut ActionPlan,
        principal: Option<&str>,
        params: &OwnerParams,
    ) -> Result<(Wallet, String), Error> {
        let wallet = plan.add(open(params.owner_id))?;
        Ok((wallet, principal.unwrap_or("nobody").to_owned()))
    }
}

/// Leaves the principal out: it is handed one, and ignores it.
struct OpenWithoutPrincipal;

#[action]
impl OpenWithoutPrincipal {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<Wallet, Error> {
        plan.add(open(params.owner_id))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_principal_reaches_perform_under_the_async_spec() {
    let (_, who) = AsyncActionSpec::of(&OpenAsync)
        .with_principal("alice")
        .execute(owner())
        .await
        .into_result();
    assert_eq!(who, "alice");
    let (_, who) = AsyncActionSpec::of(&OpenAsync)
        .execute(owner())
        .await
        .into_result();
    assert_eq!(who, "nobody");
    // A blocking action under the async spec, through `block_in_place`.
    let (_, who) = AsyncActionSpec::of(&OpenBlocking)
        .with_principal("bob")
        .execute(owner())
        .await
        .into_result();
    assert_eq!(who, "bob");
    AsyncActionSpec::of(&OpenWithoutPrincipal)
        .with_principal("carol")
        .execute(owner())
        .await
        .assert_total_additions(1);
}

#[test]
fn the_principal_reaches_perform_under_the_blocking_spec() {
    let (_, who) = ActionSpec::of(&OpenBlocking)
        .with_principal("bob")
        .execute(owner())
        .into_result();
    assert_eq!(who, "bob");
    let (_, who) = ActionSpec::of(&OpenBlocking).execute(owner()).into_result();
    assert_eq!(who, "nobody");
}

#[tokio::test(flavor = "multi_thread")]
async fn async_and_blocking_actions_run_through_the_executor_with_their_principal() {
    let cluster = start(Dialect::Postgres).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry)
        .action_registry(
            ActionRegistry::builder()
                .with_action(OpenAsync)
                .with_action(OpenBlocking)
                .with_action(OpenWithoutPrincipal)
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .build(),
        )
        .build()
        .expect("an executor");

    let (wallet, who) = executor
        .execute::<OpenAsync>(Some("alice"), owner())
        .await
        .unwrap();
    assert_eq!(who, "alice");
    assert_eq!(wallets.get_by_id(wallet.id()).await.unwrap(), wallet);

    let (wallet, who) = executor
        .execute::<OpenBlocking>(Some("bob"), owner())
        .await
        .unwrap();
    assert_eq!(who, "bob");
    assert_eq!(wallets.get_by_id(wallet.id()).await.unwrap(), wallet);

    let (_, who) = executor.execute::<OpenAsync>(None, owner()).await.unwrap();
    assert_eq!(who, "nobody");

    let wallet = executor
        .execute::<OpenWithoutPrincipal>(Some("carol"), owner())
        .await
        .unwrap();
    assert_eq!(wallets.get_by_id(wallet.id()).await.unwrap(), wallet);
}
