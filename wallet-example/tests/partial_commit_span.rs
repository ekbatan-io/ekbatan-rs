//! A cross-shard action that commits one shard and fails on the next, as docs/learn/sharding.md
//! and going-to-production.md say, on real databases: the error log line names the shards, and
//! the trace's `ekbatan.action.persist` span carries `ekbatan.shard.partial_commit_failure`,
//! `ekbatan.shard.committed_shards` and `ekbatan.shard.failed_shard`. One test, so the
//! process-wide tracer provider serves it alone.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::Arc;

use ekbatan::action::{ActionPlan, ActionRegistry, ExecutionConfiguration};
use ekbatan::aio::{AsyncActionExecutor, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, Dialect, Error, Model, Persistable, ShardIdentifier, ShardedId, SystemClock, action,
    action_params,
};
use opentelemetry::{Value, global};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, MEXICO, start};

#[action_params]
struct Params {
    owner_id: Uuid,
    wallet_id: Uuid,
}

/// Adds a wallet on GLOBAL, and updates a MEXICO wallet it saves itself first: GLOBAL commits,
/// then MEXICO's update matches no row.
struct CommitsGlobalThenStaleOnMexico {
    wallets: Arc<WalletRepository>,
}

#[action]
impl CommitsGlobalThenStaleOnMexico {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<(), Error> {
        plan.add(open(GLOBAL, params.owner_id))?;
        let wallet = self
            .wallets
            .get_by_id(&ShardedId::from_uuid(params.wallet_id))
            .await?;
        self.wallets
            .update_no_result(None, &wallet.copy().build()?)
            .await?;
        plan.update(wallet)?;
        Ok(())
    }
}

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

fn attribute<'a>(span: &'a SpanData, key: &str) -> Option<&'a Value> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| &kv.value)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_persist_span_and_the_log_name_the_shards() {
    common::capture_logs();
    let spans = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    global::set_tracer_provider(provider.clone());

    for dialect in [
        Dialect::Postgres,
        Dialect::MySql,
        Dialect::MariaDb,
        Dialect::Sqlite,
    ] {
        spans.reset();
        let cluster = start(dialect).await;
        let registry = cluster.registry().await;
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        let executor = AsyncActionExecutor::builder()
            .namespace("example.wallet")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(CommitsGlobalThenStaleOnMexico {
                        wallets: wallets.clone(),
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
        let target = wallets
            .add(None, &open(MEXICO, Uuid::new_v4()))
            .await
            .unwrap();
        let owner = Uuid::new_v4();
        let failed = executor
            .execute_with::<CommitsGlobalThenStaleOnMexico>(
                None,
                Params {
                    owner_id: owner,
                    wallet_id: target.id().uuid(),
                },
                &ExecutionConfiguration::builder()
                    .allow_cross_shard(true)
                    .no_retry(),
            )
            .await;
        assert!(
            matches!(failed, Err(Error::StaleRecord { .. })),
            "{failed:?}"
        );
        assert_eq!(wallets.find_all_by_owner_id(owner).await.unwrap().len(), 1);

        let finished = spans.get_finished_spans().unwrap();
        let persist = finished
            .iter()
            .find(|s| s.name == "ekbatan.action.persist")
            .expect("a persist span");
        assert_eq!(
            attribute(persist, "ekbatan.shard.partial_commit_failure"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            attribute(persist, "ekbatan.shard.committed_shards").map(|v| v.as_str()),
            Some("[0/0]".into())
        );
        assert_eq!(
            attribute(persist, "ekbatan.shard.failed_shard").map(|v| v.as_str()),
            Some("1/0".into())
        );
        registry.close().await;
        println!("[{dialect:?}] partial commit: span attributes committed [0/0], failed 1/0");
    }
    let logged = common::logged();
    assert_eq!(
        logged
            .lines()
            .filter(|l| l.contains(
                "CRITICAL: Cross-shard action CommitsGlobalThenStaleOnMexico PARTIALLY COMMITTED!"
            ))
            .count(),
        4,
        "{logged}"
    );
    let _ = provider.shutdown();
}
