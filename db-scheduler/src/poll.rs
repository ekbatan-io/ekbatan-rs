//! Fetching due executions: Java's `PollStrategy`, `PollingStrategyConfig`,
//! `DueExecutionsBatch`, `FetchCandidates` and `LockAndFetchCandidates`.
//!
//! Two ways to get work. [`FetchCandidates`] reads the due rows, then picks them one at a time
//! as they get their turn, losing some to other schedulers. [`LockAndFetchCandidates`] claims the
//! rows as it reads them, where the database can (`SELECT ... FOR UPDATE SKIP LOCKED`), so all
//! it gets are its own. Either asks for the next batch before the last one is done, once few
//! enough executions are left, so the threads need not wait for the slowest of a batch.

#[cfg(test)]
pub(crate) mod tests;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use futures_util::future::BoxFuture;

use crate::event::{CandidateEventType, SchedulerEventType, SchedulerListener};
use crate::executor::{ExecutePicked, ExecutionDependencies};
use crate::task::Execution;
use crate::{Error, java_fmt};

/// One poll for due executions: Java's `PollStrategy`.
pub(crate) trait PollStrategy: Send + Sync {
    /// Fetches due executions and hands them to the executor. A statement that fails is
    /// returned; the scheduler logs it and polls again later.
    fn run(&self) -> BoxFuture<'_, Result<(), Error>>;
}

/// Which way due executions are fetched: Java's `PollingStrategyConfig.Type`. Shown as Java's
/// constant (`LOCK_AND_FETCH`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PollingStrategyType {
    /// Claim the rows as they are read.
    LockAndFetch,
    /// Read the rows, then pick each.
    Fetch,
}

impl fmt::Display for PollingStrategyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PollingStrategyType::LockAndFetch => "LOCK_AND_FETCH",
            PollingStrategyType::Fetch => "FETCH",
        })
    }
}

/// How due executions are fetched, and how many, as fractions of the number of threads:
/// Java's `PollingStrategyConfig`. A poll asks for up to the upper limit; the next poll is
/// asked for once no more than the lower limit is left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PollingStrategyConfig {
    polling_type: PollingStrategyType,
    lower_limit_fraction_of_threads: f64,
    upper_limit_fraction_of_threads: f64,
}

impl PollingStrategyConfig {
    /// Fetch three times the threads (some will be lost to other schedulers), and fetch again
    /// at half: Java's `DEFAULT_FETCH`.
    pub const DEFAULT_FETCH: PollingStrategyConfig = PollingStrategyConfig {
        polling_type: PollingStrategyType::Fetch,
        lower_limit_fraction_of_threads: 0.5,
        upper_limit_fraction_of_threads: 3.0,
    };

    /// Claim as many as there are threads (a row claimed and not run would wait), and claim
    /// again at half: Java's `DEFAULT_SELECT_FOR_UPDATE`.
    pub const DEFAULT_SELECT_FOR_UPDATE: PollingStrategyConfig = PollingStrategyConfig {
        polling_type: PollingStrategyType::LockAndFetch,
        lower_limit_fraction_of_threads: 0.5,
        upper_limit_fraction_of_threads: 1.0,
    };

    /// Refuses a lower limit that is not below the upper one, and an upper limit below the
    /// number of threads, with Java's messages.
    pub fn new(
        polling_type: PollingStrategyType,
        lower_limit_fraction_of_threads: f64,
        upper_limit_fraction_of_threads: f64,
    ) -> Result<Self, Error> {
        if lower_limit_fraction_of_threads >= upper_limit_fraction_of_threads {
            return Err(Error::illegal_argument(
                "lowerLimitFractionOfThreads should be lower than upperLimitFractionOfThreads",
            ));
        }
        if upper_limit_fraction_of_threads < 1.0 {
            return Err(Error::illegal_argument(
                "upperLimit should be equals to number of threads or higher, i.e. fraction \
                 higher than 1",
            ));
        }
        Ok(PollingStrategyConfig {
            polling_type,
            lower_limit_fraction_of_threads,
            upper_limit_fraction_of_threads,
        })
    }

    pub fn polling_type(&self) -> PollingStrategyType {
        self.polling_type
    }

    pub fn lower_limit_fraction_of_threads(&self) -> f64 {
        self.lower_limit_fraction_of_threads
    }

    pub fn upper_limit_fraction_of_threads(&self) -> f64 {
        self.upper_limit_fraction_of_threads
    }

    /// How many a poll asks for (Java truncates, as `as` does).
    pub fn upper_limit(&self, threadpool_size: usize) -> usize {
        (self.upper_limit_fraction_of_threads * threadpool_size as f64) as usize
    }

    /// How few may be left before the next poll is asked for.
    pub fn lower_limit(&self, threadpool_size: usize) -> usize {
        (self.lower_limit_fraction_of_threads * threadpool_size as f64) as usize
    }

    /// Java's `describe()`: `type=FETCH, lowerLimit=0.5, upperLimit=3.0`.
    pub fn describe(&self) -> String {
        format!(
            "type={}, lowerLimit={:?}, upperLimit={:?}",
            self.polling_type,
            self.lower_limit_fraction_of_threads,
            self.upper_limit_fraction_of_threads
        )
    }
}

/// One fetch's executions, counting down as they finish: Java's `DueExecutionsBatch`. Once few
/// enough are left, and the fetch suggested more are due, it asks for the next fetch, once. A
/// batch overtaken by a newer fetch is stale and asks for nothing.
pub(crate) struct DueExecutionsBatch {
    generation_number: u64,
    executions_left_in_batch: AtomicI64,
    possibly_more_executions_in_db: bool,
    when_to_trigger_check_for_new_batch: Box<dyn Fn(i64) -> bool + Send + Sync>,
    stale: AtomicBool,
    triggered_execute_due: AtomicBool,
}

impl DueExecutionsBatch {
    pub(crate) fn new(
        generation_number: u64,
        executions_added: usize,
        possibly_more_executions_in_db: bool,
        when_to_trigger_check_for_new_batch: impl Fn(i64) -> bool + Send + Sync + 'static,
    ) -> Self {
        DueExecutionsBatch {
            generation_number,
            executions_left_in_batch: AtomicI64::new(
                i64::try_from(executions_added).unwrap_or(i64::MAX),
            ),
            possibly_more_executions_in_db,
            when_to_trigger_check_for_new_batch: Box::new(when_to_trigger_check_for_new_batch),
            stale: AtomicBool::new(false),
            triggered_execute_due: AtomicBool::new(false),
        }
    }

    pub(crate) fn mark_batch_as_stale(&self) {
        self.stale.store(true, Ordering::SeqCst);
    }

    /// One execution of the batch is done. `trigger_check_for_new_batch` may, in a race, be
    /// called by two at once, as in Java; the scheduler's wake-up absorbs that.
    pub(crate) fn one_execution_done(&self, trigger_check_for_new_batch: impl FnOnce()) {
        let left = self.executions_left_in_batch.fetch_sub(1, Ordering::SeqCst) - 1;
        let stale = self.stale.load(Ordering::SeqCst);
        let triggered = self.triggered_execute_due.load(Ordering::SeqCst);
        tracing::trace!(
            "Batch state: generationNumber:{}, stale:{}, triggeredExecuteDue:{}, \
             possiblyMoreExecutionsInDb:{}, executionsLeftInBatch:{}",
            self.generation_number,
            stale,
            triggered,
            self.possibly_more_executions_in_db,
            left
        );
        // The flag is claimed before asking, so two executions finishing at once cannot both ask
        // (Java checks it, asks, then sets it, and calls a second ask harmless).
        if !stale
            && !triggered
            && self.possibly_more_executions_in_db
            && (self.when_to_trigger_check_for_new_batch)(left)
            && self
                .triggered_execute_due
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            tracing::trace!("Triggering check for new batch.");
            trigger_check_for_new_batch();
        }
    }

    pub(crate) fn is_older_generation_than(&self, compare_to: u64) -> bool {
        self.generation_number < compare_to
    }

    pub(crate) fn generation_number(&self) -> u64 {
        self.generation_number
    }
}

impl fmt::Debug for DueExecutionsBatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DueExecutionsBatch(generation={}, left={}, stale={})",
            self.generation_number,
            self.executions_left_in_batch.load(Ordering::SeqCst),
            self.stale.load(Ordering::SeqCst)
        )
    }
}

/// What asks the scheduler to poll again at once.
pub(crate) type Trigger = Arc<dyn Fn() + Send + Sync>;

/// Reads the due executions, then picks each as it gets a thread: Java's `FetchCandidates`.
/// Each fetch starts a new generation; executions of an older one still waiting are dropped
/// (they will be read again).
pub(crate) struct FetchCandidates {
    dependencies: Arc<ExecutionDependencies>,
    trigger_check_for_new_executions: Trigger,
    current_generation_number: Arc<AtomicU64>,
    lower_limit: usize,
    upper_limit: usize,
}

impl FetchCandidates {
    pub(crate) fn new(
        dependencies: Arc<ExecutionDependencies>,
        threadpool_size: usize,
        polling_strategy_config: &PollingStrategyConfig,
        trigger_check_for_new_executions: Trigger,
    ) -> Self {
        FetchCandidates {
            dependencies,
            trigger_check_for_new_executions,
            current_generation_number: Arc::new(AtomicU64::new(0)),
            lower_limit: polling_strategy_config.lower_limit(threadpool_size),
            // Java: not really a limit, but how many to read; those still queued go stale.
            upper_limit: polling_strategy_config.upper_limit(threadpool_size),
        }
    }
}

impl PollStrategy for FetchCandidates {
    fn run(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let dependencies = &self.dependencies;
            let now = dependencies.clock.now();
            let executions_to_fetch = self.upper_limit;
            let fetched_due_executions = dependencies
                .task_repository
                .get_due(now, executions_to_fetch)
                .await?;
            tracing::trace!(
                "Fetched {} task instances due for execution at {}",
                fetched_due_executions.len(),
                java_fmt::instant(now)
            );
            let generation = self
                .current_generation_number
                .fetch_add(1, Ordering::SeqCst)
                + 1;
            let lower_limit = i64::try_from(self.lower_limit).unwrap_or(i64::MAX);
            let new_due_batch = Arc::new(DueExecutionsBatch::new(
                generation,
                fetched_due_executions.len(),
                executions_to_fetch == fetched_due_executions.len(),
                move |left_in_batch| left_in_batch <= lower_limit,
            ));
            for candidate in fetched_due_executions {
                let pick_due = PickDue {
                    dependencies: dependencies.clone(),
                    current_generation_number: self.current_generation_number.clone(),
                    candidate,
                    added_due_executions_batch: new_due_batch.clone(),
                };
                let batch = new_due_batch.clone();
                let trigger = self.trigger_check_for_new_executions.clone();
                dependencies.executor.add_to_queue(
                    async move {
                        if let Some(picked) = pick_due.call().await {
                            ExecutePicked::new(pick_due.dependencies, picked)
                                .run()
                                .await;
                        }
                    },
                    move || batch.one_execution_done(|| trigger()),
                )?;
            }
            // The manual scheduler's executor runs them only now (Java's, as each is handed over).
            dependencies.executor.run_held_work().await;
            dependencies
                .scheduler_listeners
                .on_scheduler_event(SchedulerEventType::RanExecuteDue);
            Ok(())
        })
    }
}

/// Picks one fetched execution when its turn comes, unless the scheduler is stopping, its batch
/// went stale, or another scheduler got there first: Java's `FetchCandidates.PickDue`.
struct PickDue {
    dependencies: Arc<ExecutionDependencies>,
    current_generation_number: Arc<AtomicU64>,
    candidate: Execution,
    added_due_executions_batch: Arc<DueExecutionsBatch>,
}

impl PickDue {
    async fn call(&self) -> Option<Execution> {
        let dependencies = &self.dependencies;
        let listeners = &dependencies.scheduler_listeners;
        if dependencies.scheduler_state.is_shutting_down() {
            tracing::info!(
                "Scheduler has been shutdown. Skipping fetched due execution: {}",
                self.candidate.task_instance.task_and_instance()
            );
            return None;
        }
        let current_generation = self.current_generation_number.load(Ordering::SeqCst);
        if self
            .added_due_executions_batch
            .is_older_generation_than(current_generation)
        {
            self.added_due_executions_batch.mark_batch_as_stale();
            listeners.on_candidate_event(CandidateEventType::Stale);
            tracing::trace!(
                "Skipping queued execution (current generationNumber: {}, execution \
                 generationNumber: {})",
                current_generation,
                self.added_due_executions_batch.generation_number()
            );
            return None;
        }
        match dependencies
            .task_repository
            .pick(&self.candidate, dependencies.clock.now())
            .await
        {
            Ok(Some(picked)) => Some(picked),
            Ok(None) => {
                tracing::debug!(
                    "Execution picked by another scheduler. Continuing to next due execution."
                );
                listeners.on_candidate_event(CandidateEventType::AlreadyPicked);
                None
            }
            Err(error) => {
                // Java lets this escape into its thread pool, which prints it.
                tracing::error!(
                    "Failed to pick due execution {}; it is left for a later fetch. ({error})",
                    self.candidate.task_instance.task_and_instance()
                );
                None
            }
        }
    }
}

/// Claims due executions as it reads them, only as many as there is room for: Java's
/// `LockAndFetchCandidates`.
pub(crate) struct LockAndFetchCandidates {
    dependencies: Arc<ExecutionDependencies>,
    trigger_check_for_new_executions: Trigger,
    lower_limit: usize,
    upper_limit: usize,
    more_executions_in_database: Arc<AtomicBool>,
}

impl LockAndFetchCandidates {
    pub(crate) fn new(
        dependencies: Arc<ExecutionDependencies>,
        threadpool_size: usize,
        polling_strategy_config: &PollingStrategyConfig,
        trigger_check_for_new_executions: Trigger,
    ) -> Self {
        LockAndFetchCandidates {
            dependencies,
            trigger_check_for_new_executions,
            lower_limit: polling_strategy_config.lower_limit(threadpool_size),
            upper_limit: polling_strategy_config.upper_limit(threadpool_size),
            more_executions_in_database: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl PollStrategy for LockAndFetchCandidates {
    fn run(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let dependencies = &self.dependencies;
            let now = dependencies.clock.now();
            let in_hand = dependencies.executor.number_in_queue_or_processing();
            // Happens when the upper limit is the number of threads and all are busy.
            if in_hand >= self.upper_limit {
                tracing::trace!("No executions to fetch.");
                return Ok(());
            }
            let executions_to_fetch = self.upper_limit - in_hand;
            let picked_executions = dependencies
                .task_repository
                .lock_and_get_due(now, executions_to_fetch)
                .await?;
            tracing::trace!(
                "Picked {} taskinstances due for execution",
                picked_executions.len()
            );
            // Whether there may be more due rows: as soon as a fetch says there are not, the
            // runs finishing stop asking for more (and the other way round).
            self.more_executions_in_database.store(
                picked_executions.len() == executions_to_fetch,
                Ordering::SeqCst,
            );
            if picked_executions.is_empty() {
                tracing::trace!("No executions due.");
                return Ok(());
            }
            for picked in picked_executions {
                let executor = dependencies.executor.clone();
                let more_executions_in_database = self.more_executions_in_database.clone();
                let trigger = self.trigger_check_for_new_executions.clone();
                let lower_limit = self.lower_limit;
                dependencies.executor.add_to_queue(
                    ExecutePicked::new(dependencies.clone(), picked).run(),
                    move || {
                        if more_executions_in_database.load(Ordering::SeqCst)
                            && executor.number_in_queue_or_processing() <= lower_limit
                        {
                            trigger();
                        }
                    },
                )?;
            }
            // The manual scheduler's executor runs them only now (Java's, as each is handed over).
            dependencies.executor.run_held_work().await;
            dependencies
                .scheduler_listeners
                .on_scheduler_event(SchedulerEventType::RanExecuteDue);
            Ok(())
        })
    }
}
