//! The worker, built from `ekbatan.toml`, all async: migrations, pools, the executor, the keyed
//! lock provider, and a job registry running the two jobs and the event handler's jobs.

use std::sync::Arc;

use ekbatan::action::ActionRegistry;
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry};
use ekbatan::distributed_jobs::{JobRegistry, JobsConfig};
use ekbatan::keyed_lock::SqlKeyedLockProvider;
use ekbatan::local_event_handler::{
    EventFanoutJob, EventHandlerRegistry, EventHandlingJob, LocalEventHandlerConfig,
};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{ConnectionProvider, EkbatanConfig, Error, SystemClock};

use crate::action::{CreateNotificationAction, WalletCreateAction, WalletDepositMoneyAction};
use crate::handler::WalletMoneyDepositedEventHandler;
use crate::jobs::{WalletReportJob, WalletStipendJob};
use crate::repository::{NotificationRepository, WalletRepository};

/// The running worker.
pub struct Worker {
    pub registry: AsyncDatabaseRegistry,
    pub executor: Arc<AsyncActionExecutor>,
    pub wallets: Arc<WalletRepository>,
    pub notifications: Arc<NotificationRepository>,
    pub jobs: JobRegistry,
}

impl Worker {
    pub async fn start(config: &EkbatanConfig) -> Result<Worker, Error> {
        let sharding = config
            .sharding
            .as_ref()
            .ok_or_else(|| Error::Config("ekbatan.sharding is required".to_owned()))?;
        Migrator::builder()
            .with_sharding_config(sharding)
            .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
            .migrate()
            .await?;

        // The async registry: only async methods, so nothing here can block by mistake.
        let registry = AsyncDatabaseRegistry::from_sharding_config(sharding)?;
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        let notifications = Arc::new(NotificationRepository::new(registry.clone()));
        let executor = Arc::new(
            AsyncActionExecutor::builder()
                .namespace(config.namespace.clone().unwrap_or_default())
                .database_registry(registry.clone())
                .action_registry(
                    ActionRegistry::builder()
                        .with_action(WalletCreateAction {
                            clock: Arc::new(SystemClock),
                        })
                        .with_action(WalletDepositMoneyAction {
                            wallet_repository: wallets.clone(),
                        })
                        .with_action(CreateNotificationAction)
                        .build(),
                )
                .repository_registry(
                    RepositoryRegistry::builder()
                        .with_repository(wallets.clone())
                        .with_repository(notifications.clone())
                        .build(),
                )
                .build()?,
        );

        let home = sharding
            .member(sharding.default_shard)
            .ok_or_else(|| Error::Config("the default shard has no member".to_owned()))?;
        let pool_for = |name: &str| {
            ConnectionProvider::from_config(home.config_for(name).unwrap_or(home.primary_config()))
        };
        let locks = Arc::new(SqlKeyedLockProvider::new(pool_for("lock_config")?));

        let jobs_config = match &config.jobs {
            Some(section) => JobsConfig::from_value(section)?,
            None => JobsConfig::default(),
        };
        let handler_config = match &config.local_event_handler {
            Some(section) => LocalEventHandlerConfig::from_value(section)?,
            None => LocalEventHandlerConfig::default(),
        };
        let mut jobs = JobRegistry::builder()
            .connection_provider(pool_for("jobs_config")?)
            .jobs_config(&jobs_config)
            .with_job(WalletReportJob::new(wallets.clone()))
            .with_job(WalletStipendJob::new(
                executor.clone(),
                locks,
                wallets.clone(),
            ));
        if handler_config.handling_enabled {
            let handlers = || {
                EventHandlerRegistry::builder()
                    .with_handler(WalletMoneyDepositedEventHandler::new(executor.clone()))
                    .build()
            };
            jobs = jobs
                .with_job(
                    handler_config.fanout_job(EventFanoutJob::new(registry.clone(), handlers()?)),
                )
                .with_job(
                    handler_config
                        .handling_job(EventHandlingJob::new(registry.clone(), handlers()?)),
                );
        }
        let jobs = jobs.build().await?;
        jobs.start().await?;
        Ok(Worker {
            registry,
            executor,
            wallets,
            notifications,
            jobs,
        })
    }

    /// Stops taking new slots, lets running jobs finish, then closes every pool.
    pub async fn stop(&self) {
        self.jobs.stop().await;
        self.registry.close().await;
    }
}
