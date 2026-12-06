# Layer 13: ekbatan's jobs on this crate (plan and ledger)

Java's ekbatan hands its distributed jobs to db-scheduler: `JobRegistry` is a thin layer over one
`Scheduler`, each `DistributedJob` a recurring task, and a job gets db-scheduler's own `Schedule`
and `ExecutionContext`. ekbatan-py did the same on its port. ekbatan-rs had its own small copy of
db-scheduler's claim and heartbeat (`distributed_jobs/store.rs`); this layer replaces it with this
crate, as Java's.

Judgement calls are in `docs/DECISIONS-TO-REVIEW.md`, section "db-scheduler port, layer 13".

## Steps

| # | Step | Status |
| --- | --- | --- |
| 1 | ekbatan's MySQL and MariaDB connections report the rows a statement found, not only those it changed (`CLIENT_FOUND_ROWS`), as Java's drivers, diesel-async's own connections and PostgreSQL do (DECISIONS layer 6, item 10) | done |
| 2 | `ekbatan` depends on `db-scheduler`; `Error::Scheduler` carries its errors | done |
| 3 | `ConnectionProvider` lends its connections to the scheduler (`db_scheduler::jdbc::DataSource`) | done |
| 4 | `distributed_jobs` on the crate: the job traits take db-scheduler's schedules and `ExecutionContext`; `JobRegistry` wraps a `Scheduler` (start, the check that every job has its row, stop); the builder checks what Java's checks, pins the database type from the pool (Java's `jdbcCustomizationFor`), and has Java's `customizeScheduler`; `build_manual` gives a registry on a manual scheduler, as ekbatan-py's; the old claim code goes | done |
| 5 | The event jobs (`EventFanoutJob`, `EventHandlingJob`) on the new context | done |
| 6 | Tests: Java's `JobRegistryBuilderTest`, `JobRegistryDialectPinningTest`, the `JobsConfig` tests, ekbatan-py's job tests, and the earlier Rust scenarios on the new code, on all four databases | done |
| 7 | The examples on the new API | done |
| 8 | Docs and website pages (each `docs/` page with its website twin) | done |
| 9 | Full run (every test, all four databases, the examples once each), clippy, fmt, changes made by hand to the new code | done (PORTING, verification status: 791 tests, 14 examples, 39 of 39 faults caught) |
| 10 | PORTING, ledgers, DECISIONS, commit | done (EKB-0066) |

## Decisions taken up front

- **`DATETIME(6)`** in ekbatan-rs's `scheduled_tasks` migrations on MySQL and MariaDB, the
  user's choice after this layer (EKB-0067): db-scheduler's current schema, and ekbatan's rule for
  time columns; good until 9999. This layer had first kept `TIMESTAMP(6)` (DECISIONS layer 6, item
  9), as Java's ekbatan does, which ends in 2038 (2106 on MariaDB 11.5+).
- **The job's schedule is db-scheduler's**: `fn schedule(&self) -> Result<impl IntoSchedule,
  Error>`, as Java's `schedule()` returns db-scheduler's `Schedule` (and can throw, which Java's
  `build()` surfaces).
- **The job's context is db-scheduler's `ExecutionContext`**, as Java's. ekbatan-rs's own
  `ExecutionContext` (with `sleep` and `is_shutting_down`) and `HeartbeatState` go.
- **`build()` becomes async**, as this crate's `SchedulerBuilder::build` is.

## Tests

`registry::tests` is `ekbatan/src/distributed_jobs/registry/tests.rs` (no database: every pool
points at a host that does not exist); `config::tests` is `ekbatan/src/distributed_jobs/config.rs`;
the database scenarios are in `wallet-example/tests/distributed_jobs.rs`, run on PostgreSQL 17,
MySQL 8.4, MySQL 26.7 and MariaDB 11.8.

| source | test | Rust | status |
| --- | --- | --- | --- |
| Java `JobRegistryBuilderTest` | `build_throws_whenConnectionProviderIsMissing` | `registry::tests::build_throws_when_the_connection_provider_is_missing` | done |
| | `withJob_rejectsNullAtTheCallSite` | a Rust value cannot be null | n/a |
| | `withJobs_rejectsANullElement` | the same | n/a |
| | `withJobs_stillRejectsANullCollection` | the same | n/a |
| | `build_throws_whenNoJobsRegistered` | `registry::tests::build_throws_when_no_jobs_are_registered` | done |
| | `build_throws_whenJobNamesAreDuplicate` | `registry::tests::build_throws_when_job_names_are_duplicate` | done |
| | `build_throws_whenAJobReturnsANullSchedule` | `registry::tests::build_throws_when_a_job_cannot_give_its_schedule`: a schedule cannot be null; one that cannot be made (a cron pattern that does not parse) is refused at `build()`, naming the job | done |
| | `build_succeeds_whenTheScheduleIsPresent` | `registry::tests::build_succeeds_when_the_schedule_is_present` | done |
| | `build_throws_whenAJobsNameIsBlank` | `registry::tests::build_throws_when_a_jobs_name_is_blank` (`""`, `"   "`, `"\t"`; the job's type in the message) | done |
| | `theNameIsReadOnlyOnce_soAnUnstableNameCannotDisagreeWithItself` | `registry::tests::the_name_is_read_only_once_so_an_unstable_name_cannot_disagree_with_itself` (the schedule is asked once too) | done |
| Java `JobRegistryDialectPinningTest` | `the_generic_fallback_emits_sql_mysql_and_mariadb_cannot_parse` | this port has no generic fallback: every database type writes `LIMIT` (db-scheduler's `customization::tests::the_limit_is_written_as_limit_on_all_three`). Its own reason to pin, db-scheduler asking the database when built, is `registry::tests::without_the_pin_building_the_scheduler_needs_the_database` | done |
| | `the_customization_is_set_before_the_scheduler_is_created` | `registry::tests::the_customization_is_set_before_the_scheduler_is_created` (read off the builder's `Debug`, as Java reads the field; Java's names through `name()`), `registry::tests::the_manual_registry_needs_no_database_to_be_built_either` | done |
| | `the_poll_query_uses_limit_on_mysql_and_mariadb` | db-scheduler's `customization::tests::the_limit_is_written_as_limit_on_all_three` and `the_due_query_orders_by_time_or_by_priority_then_time` | done |
| Java `JobRegistryIntegrationTest` (PostgreSQL there; all four here) | `start_failsLoudly_whenTheSchedulerCouldNotRegisterItsJobs` | `start_fails_when_it_cannot_check_the_rows` (the table renamed after `build()`, as Java), `start_fails_when_a_job_got_no_row` (a user that may only read the table) | done |
| | `start_succeeds_whenTheJobsRegisterNormally` | `one_instance_runs_its_job_on_schedule`, and every scenario's `start()` | done |
| | `start_succeeds_whenAJobsScheduleIsDisabled` | `a_disabled_job_writes_no_row_and_start_does_not_mind` | done |
| | `singleInstance_runsRegisteredJobOnSchedule` | `one_instance_runs_its_job_on_schedule` (Java's settings: 200 ms job, 50 ms poll, 2 s, at least 5 runs) | done |
| | `multipleInstances_runJobOncePerSlot` | `two_instances_run_each_slot_once`: the earlier Rust scenario, stronger (each run's slot is checked, not only their number) | done |
| | `customizeScheduler_runsLastAndCanOverrideEkbatanDefaults` | `the_customizer_runs_last_and_its_override_wins` (Java's timing), `registry::tests::the_customizer_runs_last_and_its_override_wins` (read off the built scheduler) | done |
| Java `EkbatanDistributedJobsConfigurationTest` (Spring) | the Spring wiring | no DI container; the examples wire it | n/a |
| Java `JobsConfigDurationValidationTest` | `a_non_positive_polling_interval_is_rejected` | `config::tests::a_non_positive_polling_interval_is_rejected` | done |
| | `a_non_positive_heartbeat_interval_is_rejected` | `config::tests::a_non_positive_heartbeat_interval_is_rejected` | done |
| | `a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not` | `config::tests::a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not` | done |
| | `the_error_names_the_property_and_the_offending_value` | `config::tests::the_error_names_the_property_and_the_offending_value` | done |
| | `ordinary_values_are_accepted` | `config::tests::ordinary_values_are_accepted` | done |
| | `unset_knobs_remain_empty` | `config::tests::unset_knobs_remain_empty` | done |
| | `a_sub_millisecond_interval_is_accepted` | `config::tests::a_sub_millisecond_interval_is_accepted` | done |
| Java `JobsConfigJacksonBindingTest` | `defaults_returnsEmptyOptionals` | `config::tests::defaults_return_nothing` | done |
| | `builder_setsOptionalDurations` | `JobsConfig` has no builder: its fields are public (`registry::tests::the_jobs_config_applies_only_what_is_set` sets them) | n/a |
| | `builder_treatsNullAsAbsent` | `config::tests::a_null_is_absent` | done |
| | `camel_case_keys_bind_because_that_is_what_the_normalizer_emits` | `config::tests::camel_case_keys_bind` | done |
| | `kebab_case_keys_bind_once_the_normalizer_has_folded_them` | `config::tests::kebab_case_keys_bind` | done |
| | `unset_knobs_stay_empty` | `config::tests::unset_knobs_stay_empty` | done |
| | `an_unknown_property_fails_fast` | `config::tests::an_unknown_property_fails_fast` | done |
| | `spring_style_duration_shorthand_is_rejected` | `config::tests::spring_style_duration_shorthand_is_rejected` | done |
| ekbatan-py `unit/test_jobs.py` | `test_with_jobs_rejects_a_none_collection` | a Rust value cannot be null | n/a |
| | `test_build_succeeds_when_the_schedule_is_present`, `test_the_name_is_read_only_once_...` | as Java's | done |
| | `test_the_customization_is_set_before_the_scheduler_is_created`, `test_the_poll_query_uses_limit_on_mysql_and_mariadb` | as Java's | done |
| | `test_an_unknown_database_falls_back_rather_than_failing` | `Dialect` has three values: no unknown database reaches the registry | n/a |
| | the seven `TestJobsConfigDurationValidation` tests | as Java's | done |
| | `test_the_builder_validates_what_the_dataclass_validates` | one reader (`JobsConfig::from_value`); the registry checks its own intervals (`registry::tests::an_interval_that_would_spin_is_refused`) | done |
| | `test_the_default_is_one_worker_per_registered_job` | `registry::tests::the_default_is_one_thread_per_registered_job` | done |
| | `test_it_can_be_raised_for_jobs_that_overlap_themselves`, `test_and_lowered_below_the_job_count` | no `workers()`: `customize_scheduler` sets `threads` (`registry::tests::the_customizer_runs_last_and_its_override_wins`) | done |
| | `test_a_pool_that_cannot_run_anything_is_refused` | db-scheduler's `scheduler::tests::a_thread_count_of_zero_is_refused` | done |
| | `test_the_manual_builder_sizes_the_same_way` | `registry::tests::the_manual_builder_sizes_the_same_way` | done |
| ekbatan-py `unit/test_event_job_loop.py` | `test_a_shutdown_is_noticed_without_waiting_out_the_whole_poll_delay` | `local_event_handler.rs`: both jobs idling on a 30 s delay see `stop()` at once | done |
| | `test_it_keeps_going_round_until_it_is_told_to_stop`, `test_an_idle_round_waits_the_poll_delay_rather_than_spinning` | `local_event_handler.rs`, end to end in a `JobRegistry` (100 ms delay: a deposit reaches the handler, then `stop()` ends the loops) | done |
| | `test_it_does_not_start_a_round_when_it_is_already_stopping` | the loop checks before each round (`while !should_stop(ctx)`); not observable from outside | n/a |
| | `test_a_context_without_a_scheduler_state_is_not_a_crash` | a context always has a scheduler state here | n/a |
| ekbatan-py `integration/test_jobs.py` | `test_a_job_runs_and_reschedules`, `test_a_slot_that_is_not_due_yet_does_not_run`, `test_work_done_by_a_job_is_audited_like_any_other` | `a_job_works_as_any_caller_does_and_recurs` | done |
| | `test_one_row_per_job_however_many_instances_register_it` | `one_row_per_job_however_many_instances_register_it` | done |
| | `test_a_failing_job_is_rescheduled_rather_than_dropped` | `a_failing_job_is_rescheduled_rather_than_dropped` (also the earlier Rust failing-job scenario, now counted exactly) | done |
| | `test_the_job_is_told_its_own_heartbeat_standing` | `the_job_is_told_its_own_heartbeat_standing` | done |
| | `test_a_disabled_schedule_registers_no_row_and_never_runs`, `test_and_start_does_not_mistake_that_for_a_failure` | `a_disabled_job_writes_no_row_and_start_does_not_mind`, `switching_a_job_off_removes_its_row` | done |
| | `test_it_refuses_to_report_success_when_a_job_has_no_row` | `start_fails_when_a_job_got_no_row`: a real user that may only read, where ekbatan-py uses a stand-in | done |
| | `test_and_says_so_when_it_cannot_even_check` | `start_fails_when_it_cannot_check_the_rows` | done |
| | `test_a_healthy_start_says_nothing` | every scenario's `start()` | done |
| | the six `TestRefusingARegistryThatCannotWork` tests | the builder tests above (the `None` job: n/a) | done |
| | `test_two_instances_and_one_due_slot_produce_one_execution` | `two_instances_and_one_due_slot_make_one_run` | done |
| | `test_and_the_slot_after_it_is_claimable_by_the_other` | `and_the_next_slot_can_go_to_the_other_instance` | done |
| | `test_the_customizer_runs_and_its_override_wins`, `test_without_a_customizer_the_builders_own_value_stands` | the customizer tests above, `registry::tests::the_default_is_one_thread_per_registered_job` | done |
| | the four `TestShutdownHook` tests | no shutdown hook (DECISIONS layer 13) | n/a |
| ekbatan-rs (before this layer) | two instances, each slot once | `two_instances_run_each_slot_once` | done |
| | a failing job | `a_failing_job_is_rescheduled_rather_than_dropped` | done |
| | a ghost row revived | `a_dead_run_is_revived_and_run_once` | done |
| | taken over mid-run | `a_run_taken_over_by_another_instance_is_not_recorded` | done |
| | `stop()` waits for a running job | `stop_waits_for_a_running_job` | done |
| | a disabled schedule writes no row | `a_disabled_job_writes_no_row_and_start_does_not_mind` | done |
| | a missing table fails `start()` | `start_fails_when_it_cannot_check_the_rows` | done |
| | a repeated or blank name | the builder tests above | done |
| | `job_panic.rs`, `local_event_handler.rs`, `blocking.rs` | on the new API, unchanged in what they check | done |
| this layer | the found-rows setting | `diesel_framework_types.rs`: an UPDATE that changes nothing counts 1 | done |
| | the defaults, each setting, `jobs_config`, the disabled-job bookkeeping, `Debug`, panic messages, what db-scheduler refuses, the pool's size reaching the scheduler, `Error::Scheduler` shown with its cause | `registry::tests` (23 in all; the clock adapter's test went with the `clock` setting, EKB-0067) | done |
| | the manual registry's `start()` makes the same check | `start_fails_when_a_job_got_no_row` | done |
| | a clock given through the customizer reaches the scheduler, and the table holds times past 2038 | `a_clock_given_through_the_customizer_runs_the_scheduler_past_2038` (the year 2500, all four databases) | done |
| | a long job sees the stop | `a_long_job_sees_the_stop_and_ends_early` | done |
| | the job metrics, on by default under `io.ekbatan.distributedjobs` (ok and failed runs; an SDK installed after building still gets them), and replaced by an app's own stats registry | `job_metrics.rs`; `the_scheduler_can_report_each_jobs_runs_as_metrics` on all four databases | done |
| | the builder shows the database type and the shutdown wait | db-scheduler's `scheduler::tests::the_builder_and_the_scheduler_say_what_they_are` | done |
