# Test ledger

Every test method in kagkarlsson/db-scheduler@e2c911b, then every test in ekbatan-py's port (which
added scenarios Java lacks: clock skew, a starved pool, ...). Each gets a Rust test, or **n/a** with
the reason. Status: **done** (ported, and passing on every database it applies to), **todo**, **n/a**.

**Java: 246 test methods.**

## Java `jdbc/CommitWhenAutocommitDisabledTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `test_overridden_autocommit_behavior` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel: diesel-async runs each statement in autocommit unless in a transaction |
| `test_transactions` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; the transactions here are proven by jdbc::tests::create_batch_fails_if_any_execution_already_exists_and_writes_none |

## Java `jdbc/JdbcRunnerTest.java` (7)

| test | Rust | status |
| --- | --- | --- |
| `test_basics` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; every repository case runs its statements through `jdbc::sql::execute` and `load` |
| `test_map_multiple_rows` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; rows are Diesel `QueryableByName` structs (`jdbc::sql::Row`) |
| `test_batch_insert` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; a batch is multi-row INSERTs: jdbc::tests::a_batch_larger_than_one_statement_is_written_whole |
| `should_map_constraint_violations_to_custom_exception_for_primary_key_constraint` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; as Java's repository, `create_if_not_exists` reads the row again after a failed insert: jdbc::tests::create_if_not_exists_fails_when_the_insert_fails_and_no_row_is_there |
| `should_map_constraint_violations_to_custom_exception_for_unique_constraint_` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; as the row above |
| `test_in_transction` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel; diesel-async's transactions, proven by jdbc::tests::create_batch_fails_if_any_execution_already_exists_and_writes_none |
| `nested_in_transction_not_allowed` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel: no transaction is opened inside another here, and there is no thread-local transaction |

## Java `jdbc/TransactionManagerTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `should_commit_if_no_exceptions` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel: diesel-async's `transaction` commits on `Ok` (jdbc::tests::create_batch) |
| `should_rollback_if_exception` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel: and rolls back on `Err` (jdbc::tests::a_batch_larger_than_one_statement_is_written_whole) |
| `should_rollback_if_sql_exception_on_commit` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel |
| `should_close_on_exception_on_commit_and_rollback` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel |
| `should_restore_autocommit_if_enabled_on_connection_open` | - | n/a - micro-jdbc, Java's JDBC helper, is replaced by Diesel |

## Java `scheduler/CustomTableNameTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `can_customize_table_name` | `jdbc::tests::a_table_in_another_schema` (four databases; not SQLite, whose other schemas are attached files, one connection's own); every case runs on a table of its own name | done |

## Java `scheduler/DeadExecutionsTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `scheduler_should_handle_dead_executions` | `testhelper::tests::scheduler_should_handle_dead_executions` (five databases) | done - the row is put in through the manual scheduler's client (Java's, through its repository); picked and its heartbeat set by a repository named `scheduler1`, as in Java |
| `scheduler_should_detect_dead_execution_that_never_updated_heartbeat` | `testhelper::tests::scheduler_should_detect_dead_execution_that_never_updated_heartbeat` (five databases) | done |

## Java `scheduler/DueExecutionsBatchTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_trigger_check_for_more_due` | `poll::tests::test_trigger_check_for_more_due` | done |

## Java `scheduler/ExceptionUtilsTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `exceptionWithNoMessageDescribedAsItsClassSimpleName` | `executor::tests::an_error_without_a_message_is_empty_quotes` | done - Rust cannot name an error's type, so the message is all there is: `''` |
| `exceptionDescribedAsClassSimpleNameAndMessage` | `executor::tests::an_error_is_described_by_its_message` | done - `'timed out'`, without the type's name; a panic is `panic: 'message'` (`a_panic_is_described_as_one_whatever_it_carried`) |
| `describingNullIsNull` | - | n/a - `describe` takes an error; Rust has no null one |

## Java `scheduler/ExecutionTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_equals` | `execution::tests::test_equals` | done |

## Java `scheduler/HeartbeatStateTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `happy` | `heartbeat::tests::happy` | done |
| `success_resets_failing` | `heartbeat::tests::success_resets_failing` | done |
| `not_stale_until_tolerance_passed` | `heartbeat::tests::not_stale_until_tolerance_passed` | done |

## Java `scheduler/JdbcTaskRepositoryTest.java` (30)

| test | Rust | status |
| --- | --- | --- |
| `test_createIfNotExists` | `jdbc::tests::create_if_not_exists` (five databases) | done |
| `test_createBatch` | `jdbc::tests::create_batch` (five databases) | done |
| `test_createBatch_fails_if_any_execution_already_exists` | `jdbc::tests::create_batch_fails_if_any_execution_already_exists_and_writes_none` (five databases) | done |
| `test_replace` | `jdbc::tests::replace` (five databases) | done |
| `get_due_should_only_include_due_executions` | `jdbc::tests::get_due_should_only_include_due_executions` (five databases) | done |
| `get_due_should_honor_max_results_limit` | `jdbc::tests::get_due_should_honor_max_results_limit` (five databases) | done |
| `get_due_should_be_sorted` | `jdbc::tests::get_due_should_be_sorted` (five databases) | done |
| `get_due_should_be_sorted_by_priority_when_enabled` | `jdbc::tests::get_due_should_be_sorted_by_priority_when_enabled` (five databases) | done |
| `get_due_should_not_include_previously_unresolved` | `jdbc::tests::get_due_should_not_include_previously_unresolved` (five databases) | done |
| `picked_executions_should_not_be_returned_as_due` | `jdbc::tests::picked_executions_should_not_be_returned_as_due` (five databases) | done |
| `picked_execution_should_have_information_about_which_scheduler_processes_it` | `jdbc::tests::picked_execution_should_have_information_about_which_scheduler_processes_it` (five databases) | done |
| `should_not_be_able_to_pick_execution_that_has_been_rescheduled` | `jdbc::tests::should_not_be_able_to_pick_execution_that_has_been_rescheduled` (five databases) | done |
| `reschedule_should_move_execution_in_time` | `jdbc::tests::reschedule_should_move_execution_in_time` (five databases) | done |
| `reschedule_should_persist_consecutive_failures` | `jdbc::tests::reschedule_should_persist_consecutive_failures` (five databases) | done |
| `reschedule_should_update_data_if_specified` | `jdbc::tests::reschedule_should_update_data_if_specified` (five databases) | done |
| `test_get_failing_executions` | `jdbc::tests::get_failing_executions` (five databases) | done |
| `get_failing_executions_should_not_return_previously_failed_but_currently_successful` | `jdbc::tests::get_failing_executions_should_not_return_previously_failed_but_currently_successful` (five databases) | done |
| `get_scheduled_executions` | `jdbc::tests::get_scheduled_executions` (five databases) | done |
| `summary_by_task_name` | `jdbc::tests::summary_by_task_name` (five databases) | done |
| `get_scheduled_by_task_name` | `jdbc::tests::get_scheduled_by_task_name` (five databases) | done |
| `get_dead_executions_should_not_include_previously_unresolved` | `jdbc::tests::get_dead_executions_should_not_include_previously_unresolved` (five databases) | done |
| `get_scheduled_executions_should_work_with_unresolved` | `jdbc::tests::get_scheduled_executions_should_work_with_unresolved` (five databases) | done |
| `lockAndGetDue_should_pick_due` | `jdbc::tests::lock_and_get_due_should_pick_due` (five databases); refused on MariaDB and SQLite, as in Java | done |
| `lockAndGetDue_should_not_include_previously_unresolved` | `jdbc::tests::lock_and_get_due_should_not_include_previously_unresolved` (five databases) | done |
| `lockAndFetchGeneric_happy` | `jdbc::tests::lock_and_fetch_generic_happy` (five databases) | done |
| `should_release_unresolved_tasks` | `jdbc::tests::should_release_unresolved_tasks` (five databases) | done |
| `unpickPickedBatch_should_log_warn_if_one_of_tasks_is_not_picked` | `jdbc::tests::unpick_picked_batch_should_log_if_one_of_the_executions_is_not_picked` (five databases) | done |
| `unpickPickedBatch_should_handle_empty_collection_gracefully` | `jdbc::tests::unpick_picked_batch_should_handle_an_empty_list` (five databases) | done |
| `unpickPickedBatch_should_not_crash_when_Picked_batch_task_not_in_database` | `jdbc::tests::unpick_picked_batch_should_not_fail_when_the_executions_are_not_in_the_database` (five databases) | done |
| `task_data_should_be_deserialized_once_and_shared_when_accessed_concurrently` | - | n/a - the repository hands back the stored bytes; a task turns them into its type (PORTING.md, the `TaskInstance` row) |

## Java `scheduler/RunUntilShutdownTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `should_wait_on_ok_execution` | `scheduler::tests::should_wait_on_ok_execution` | done - one wait, not Java's two: the loop asks whether it is stopping before it waits (ekbatan-py's), so it does not wait after the run that stopped it |
| `should_wait_on_runtime_exception` | `scheduler::tests::should_wait_on_runtime_exception` | done - as the row above; each failed run is logged |

## Java `scheduler/ScheduledExecutionTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `test_equals` | `client::tests::test_equals` | done |
| `test_data_class_type_equals` | `client::tests::test_data_class_type_equals` | done |
| `test_data_class_type_not_equals` | `client::tests::test_data_class_type_not_equals` | done - a type the data does not read into is an `Error::Serialization` (Java's `DataClassMismatchException` is gone, PORTING.md) |

## Java `scheduler/SchedulerClientExceptionsTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `failsToRescheduleWhenTaskIsNotFound` | `client::tests::fails_to_reschedule_when_task_is_not_found` (five databases) | done - Java's mocked repository is a real table |
| `failsToRescheduleWhenATaskIsPickedAndExecuting` | `client::tests::fails_to_reschedule_when_a_task_is_picked_and_executing` (five databases) | done - the row is really picked |
| `failsToCancelWhenTaskIsNotFound` | `client::tests::fails_to_cancel_when_task_is_not_found` (five databases) | done |
| `failsToCancelWhenATaskIsPickedAndExecuting` | `client::tests::fails_to_cancel_when_a_task_is_picked_and_executing` (five databases) | done |

## Java `scheduler/SchedulerClientTest.java` (9)

| test | Rust | status |
| --- | --- | --- |
| `client_should_be_able_to_schedule_executions` | `client::tests::client_should_be_able_to_schedule_executions` (five databases) | done - the rows, and a manual scheduler running them, as Java's; the deprecated `schedule` is not ported: `schedule_if_not_exists` both times |
| `client_should_be_able_to_schedule_batch_executions` | `client::tests::client_should_be_able_to_schedule_batch_executions` (five databases) | done - the rows, and a manual scheduler running them |
| `should_be_able_to_schedule_other_executions_from_an_executionhandler` | `testhelper::tests::should_be_able_to_schedule_other_executions_from_an_executionhandler` (five databases), and on a real scheduler `scheduler::tests::cases::a_running_task_can_schedule_other_executions` (five databases) | done - a run's context carries the scheduler's client |
| `client_should_be_able_to_fetch_executions_for_task` | `client::tests::client_should_be_able_to_fetch_executions_for_task` (five databases) | done - listings return a `Vec` (no consumer form) |
| `client_should_be_able_to_fetch_single_scheduled_execution` | `client::tests::client_should_be_able_to_fetch_single_scheduled_execution` (five databases) | done |
| `client_should_be_able_to_reschedule_executions` | `client::tests::client_should_be_able_to_reschedule_executions` (five databases) | done - the rows' times and data, and a manual scheduler running them |
| `client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule` | `client::tests::client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule` (five databases) | done - the rows, and a manual scheduler running them |
| `client_should_do_nothing_when_task_instance_exists_and_schedule_with_when_exists_do_nothing` | `client::tests::client_should_do_nothing_when_task_instance_exists_and_schedule_with_when_exists_do_nothing` (five databases) | done - the rows, and a manual scheduler running them |
| `raw_client_should_be_able_to_fetch_executions` | `client::tests::raw_client_should_be_able_to_fetch_executions` (five databases) | done - JSON bytes where Java has Java-serialized ones |

## Java `scheduler/SchedulerTest.java` (10)

| test | Rust | status |
| --- | --- | --- |
| `scheduler_should_execute_task_when_exactly_due` | `testhelper::tests::scheduler_should_execute_task_when_exactly_due` (five databases) | done |
| `scheduler_should_execute_rescheduled_task_when_exactly_due` | `testhelper::tests::scheduler_should_execute_rescheduled_task_when_exactly_due` (five databases) | done |
| `scheduler_should_not_execute_canceled_tasks` | `testhelper::tests::scheduler_should_not_execute_canceled_tasks` (five databases) | done - Java's `executeDue()` on the manual scheduler is `run_any_due_executions()`, which does the same |
| `scheduler_should_execute_recurring_task_and_reschedule` | `testhelper::tests::scheduler_should_execute_recurring_task_and_reschedule` (five databases) | done - `run_any_due_executions()` for Java's `executeDue()` |
| `scheduler_should_track_duration` | `scheduler::tests::cases::scheduler_should_track_duration` (five databases) | done |
| `should_expose_cause_of_failure_to_completion_handler` | `testhelper::tests::should_expose_cause_of_failure_to_completion_handler` (five databases) | done - the cause is the error the run returned, read by its message |
| `should_only_attempt_task_when_max_retries_handler_used` | `testhelper::tests::should_only_attempt_task_when_max_retries_handler_used` (five databases) | done - Java draws the limit from 1 to 9 at random; here 1, 5 and 9, each a task of its own; Java's deprecated `MaxRetriesFailureHandler` is `max_retries(n).retry_every(..).then_remove()`, which also ends the execution after the limit |
| `should_reschedule_failure_on_exponential_backoff_with_default_rate` | `testhelper::tests::should_reschedule_failure_on_exponential_backoff_with_default_rate` (five databases) | done |
| `should_reschedule_failure_on_exponential_backoff_with_defined_rate` | `testhelper::tests::should_reschedule_failure_on_exponential_backoff_with_defined_rate` (five databases) | done |
| `should_unpick_unresolved_tasks_during_rolling_update` | `scheduler::tests::cases::should_unpick_unresolved_tasks_during_rolling_update` (five databases) | done - both ways of polling, as Java's parameters; lock-and-fetch is skipped on MariaDB and SQLite, which refuse it |

## Java `scheduler/SerializerExceptionsTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `onDeserializeFailureWillThrowExpectedException` | - | n/a - Java's own serialization, not ported; the JSON serializer's refusals keep Java's messages (`serializer::tests::bytes_that_are_not_json_are_refused`) |
| `onSerializeFailureWillThrowExpectedException` | - | n/a - Java's own serialization, not ported; JSON's refusal: `serializer::tests::data_serde_cannot_write_is_refused` |

## Java `scheduler/StringUtilsTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_truncate` | `jdbc::tests::picked_by_is_cut_to_fifty_characters` (five databases) | done - the one use of Java's `truncate`; a name of 50 characters or fewer is kept whole in every pick case; a name cannot be null in Rust |

## Java `scheduler/TaskResolverTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `shouldProduceUnresolvedTaskEventWhenTheTaskResolverIsUnableToResolveTheTask` | `resolver::tests::an_unknown_name_resolves_to_nothing_raises_the_event_and_is_logged` | done |
| `shouldReturnUnresolvedTasksWhenRequested` | `resolver::tests::it_lists_what_it_could_not_resolve` | done |
| `shouldReturnUnresolvedTasksOlderThanSpecifiedDuration` | `resolver::tests::only_those_unresolved_for_longer_than_asked`, `the_age_is_counted_in_whole_milliseconds_and_must_exceed_the_limit` | done |
| `shouldClearUnresolvedTaskWhenRequested` | `resolver::tests::clearing_one_leaves_the_others` | done |
| `shouldNotClearOtherUnresolvedTasksWhenClearingOne` | `resolver::tests::clearing_one_leaves_the_others` | done |

## Java `scheduler/WaiterTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `should_wait_at_least_duration` | `waiter::tests::should_wait_at_least_duration` | done |
| `should_wait_until_woken` | `waiter::tests::should_wait_until_woken` | done |
| `should_wait_for_duration_even_if_prematurely_notified` | `waiter::tests::should_wait_for_duration_even_if_prematurely_notified` | done |
| `should_not_wait_if_instructed_to_skip_next` | `waiter::tests::should_not_wait_if_instructed_to_skip_next` | done |

## Java `scheduler/compatibility/CompatibilityTest.java` (16)

| test | Rust | status |
| --- | --- | --- |
| `test_compatibility_fetch_and_lock_on_execute` | `scheduler::tests::cases::test_compatibility_fetch_and_lock_on_execute` (five databases) | done |
| `test_compatibility_lock_and_fetch` | `scheduler::tests::cases::test_compatibility_lock_and_fetch` (PostgreSQL and both MySQLs; MariaDB and SQLite refuse lock-and-fetch) | done |
| `test_jdbc_repository_compatibility` | `jdbc::tests::compatibility_without_data` (five databases) | done |
| `test_jdbc_limit_before_after_compatibility` | `jdbc::tests::limit_before_after` (five databases) | done |
| `test_jdbc_repository_summary_by_task` | `jdbc::tests::summary_by_task` (five databases) | done |
| `test_jdbc_repository_compatibility_with_data` | `jdbc::tests::compatibility_with_data` (five databases) | done |
| `test_jdbc_repository_select_for_update_compatibility` | `jdbc::tests::select_for_update_compatibility` (five databases) | done |
| `test_jdbc_repository_get_due_correct_order_with_priority` | `jdbc::tests::due_order_with_priority` (five databases) | done |
| `test_jdbc_repository_get_due_correct_order_without_priority` | `jdbc::tests::due_order_without_priority` (five databases) | done |
| `test_jdbc_repository_lock_and_get_due_correct_order_with_priority` | `jdbc::tests::lock_and_get_due_order_with_priority` (five databases) | done |
| `test_jdbc_repository_lock_and_get_due_correct_order_without_priority` | `jdbc::tests::lock_and_get_due_order_without_priority` (five databases) | done |
| `test_jdbc_repository_support_timestamps_in_far_future` | `jdbc::tests::timestamps_in_the_far_future` (five databases) | done |
| `test_has_peristent_time_zone` | `jdbc::tests::the_session_time_zone_moves_no_instant` (four databases; SQLite has no session zone): no time goes through a zone here, so the session's zone is what is changed | done |
| `test_no_drift_when_storing_and_retrieving_instants` | `jdbc::tests::the_session_time_zone_moves_no_instant` (four databases; SQLite has no session zone) (Oslo's clock changes), `instants_keep_their_microseconds` | done |
| `test_jdbc_repository_compatibility_set_data` | `jdbc::tests::compatibility_set_data` (five databases) | done |
| `test_compatibility_manual_scheduler` | `testhelper::tests::test_compatibility_manual_scheduler` (five databases) | done - Java's five repetitions are a loop, each run taking 200 ms as Java's handler does; the customization is the case database's |

## Java `scheduler/compatibility/MssqlCompatibilityTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_task_data_byte_array_roundtrip_with_odd_length` | `jdbc::tests::data_of_odd_length_round_trips` (five databases) (SQL Server is not ported; the bytes are tested on the three databases) | done |

## Java `scheduler/compatibility/NoAutocommitTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `onstartup_should_always_commit` | `scheduler::tests::cases::onstartup_should_always_commit` (five databases) | done - Diesel runs a statement outside a transaction in autocommit, and there is no setting to turn that off; the case checks that the start task's row is seen from another connection once `start()` returns |

## Java `scheduler/concurrent/MssqlClusterTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `test_concurrency_optimistic_locking` | - | n/a - SQL Server is not ported |
| `test_concurrency_select_for_update_generic` | - | n/a - SQL Server is not ported |
| `test_concurrency_recurring` | - | n/a - SQL Server is not ported |

## Java `scheduler/concurrent/PostgresClusterTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `test_concurrency_optimistic_locking` | `scheduler::tests::cases::test_concurrency_optimistic_locking` (five databases) | done - 10,000 executions, written 100 at a time rather than one at a time; the counts come from a listener rather than Java's stats registry (layer 11) |
| `test_concurrency_select_for_update` | `scheduler::tests::cases::test_concurrency_select_for_update` (PostgreSQL and both MySQLs; MariaDB and SQLite refuse lock-and-fetch) | done - as the row above; on MySQL it claims in a transaction, its only way |
| `test_concurrency_select_for_update_generic` | `scheduler::tests::cases::test_concurrency_select_for_update_generic` (PostgreSQL; elsewhere the generic claim is what the row above runs) | done |
| `test_concurrency_recurring` | `scheduler::tests::cases::test_concurrency_recurring` (five databases) | done - Java's recurring task has no delay at all; the shortest `FixedDelay` here is 1 ms |

## Java `scheduler/event/ExecutionChainTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `happy` | `event::tests::happy` | done |

## Java `scheduler/functional/DeadExecutionTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_dead_execution` | `scheduler::tests::cases::a_run_whose_completion_does_nothing_is_found_dead_and_revived` (five databases) | done |

## Java `scheduler/functional/DeleteUnresolvedTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `should_delete_executions_with_old_unresolved_tasknames` | `testhelper::tests::should_delete_executions_with_old_unresolved_tasknames` (five databases), and on a real scheduler `scheduler::tests::cases::unresolvable_rows_are_deleted_after_the_grace_period`, `scheduler::tests::cases::but_not_before_the_grace_period_is_over` (five databases) | done - the manual scheduler's clock moved 30 days, as Java's |

## Java `scheduler/functional/DetectStaleHeartbeatTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_dead_execution` | `scheduler::tests::cases::a_heartbeat_that_fails_leaves_the_execution_stale` (five databases) | done |

## Java `scheduler/functional/DisabledCronTaskTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `should_remove_existing_executions_for_tasks_with_disabled_schedule` | `testhelper::tests::should_remove_existing_executions_for_tasks_with_disabled_schedule` (five databases) | done |

## Java `scheduler/functional/DynamicRecurringTaskTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `should_schedule_multiple_instances_with_different_schedules` | `testhelper::tests::should_schedule_multiple_instances_with_different_schedules` (five databases) | done - `PlainScheduleAndData<Daily>`; Java's deprecated `schedule(instance)` is `schedule_if_not_exists_schedulable` |
| `should_support_statechanging_tasks` | `testhelper::tests::should_support_statechanging_tasks` (five databases) | done - Java's `PersistentFixedDelaySchedule` is `PlainScheduleAndData<FixedDelay, i32>` |

## Java `scheduler/functional/ExecutorPoolTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `test_execute_until_none_left_happy` | `scheduler::tests::cases::test_execute_until_none_left_happy` (five databases) | done - every run done within 30 s rather than Java's 1.1 s, timed from the same point (before the rows are written): with four databases tested at once beside the heavy cases, 200 runs on MySQL took 1.103 s in one full run and 6.6 s in another; half the one-minute poll interval still proves that no run waited for the next poll |
| `test_execute_until_none_left_low_polling_limit` | `scheduler::tests::cases::test_execute_until_none_left_low_polling_limit` (five databases) | done - every run done within 30 s rather than Java's 1.1 s, timed from the same point (before the rows are written): with four databases tested at once beside the heavy cases, 200 runs on MySQL took 1.103 s in one full run and 6.6 s in another; half the one-minute poll interval still proves that no run waited for the next poll |
| `test_execute_until_none_left_high_volume` | `scheduler::tests::cases::test_execute_until_none_left_high_volume` (five databases) | done - every run done within 30 s rather than Java's 1.1 s, timed from the same point (before the rows are written): with four databases tested at once beside the heavy cases, 200 runs on MySQL took 1.103 s in one full run and 6.6 s in another; half the one-minute poll interval still proves that no run waited for the next poll |

## Java `scheduler/functional/ImmediateExecutionTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `test_immediate_execution` | `scheduler::tests::cases::test_immediate_execution` (five databases) | done |
| `test_immediate_execution_by_completion_handler` | `scheduler::tests::cases::test_immediate_execution_by_completion_handler` (five databases) | done |

## Java `scheduler/functional/MaxRetriesFailureHandlerTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `maxRetries_thenRemove_should_remove_after_max_failures` | `testhelper::tests::max_retries_then_remove_should_remove_after_max_failures` (five databases) | done |
| `maxRetries_then_callback_should_run_when_max_exceeded` | `testhelper::tests::max_retries_then_callback_should_run_when_max_exceeded` (five databases) | done |
| `deprecated_MaxRetriesFailureHandler_should_still_work` | - (deprecated in Java, not ported) | n/a |
| `builder_should_throw_when_no_retry_strategy_set` | doc test on `MaxRetriesBuilder`: does not compile (E0599) | done |

## Java `scheduler/functional/PriorityExecutionTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `test_when_priority_is_enabled` | `scheduler::tests::cases::test_when_priority_is_enabled` (five databases) | done |
| `test_when_priority_is_disabled` | `scheduler::tests::cases::test_when_priority_is_disabled` (five databases) | done |

## Java `scheduler/functional/RecurringTaskScheduleTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `should_have_starttime_according_to_schedule_by_default` | `testhelper::tests::should_have_starttime_according_to_schedule_by_default` (five databases) | done |
| `should_have_starttime_now_if_overridden_by_schedule` | `testhelper::tests::should_have_starttime_now_if_overridden_by_schedule` (five databases) | done |
| `should_update_preexisting_exeutions_with_new_schedule_if_new_next_execution_time_before_preexisting` | `testhelper::tests::should_update_preexisting_exeutions_with_new_schedule_if_new_next_execution_time_before_preexisting` (five databases) | done - Java's names, misspelling and all, so a search finds both |
| `should_update_preexisting_exeutions_with_new_deterministic_schedule_if_new_next_execution_time_after_preexisting` | `testhelper::tests::should_update_preexisting_exeutions_with_new_deterministic_schedule_if_new_next_execution_time_after_preexisting` (five databases) | done |
| `should_not_update_data_of_preexisting_exeutions_even_if_rescheduling_because_of_updated_schedule` | `testhelper::tests::should_not_update_data_of_preexisting_exeutions_even_if_rescheduling_because_of_updated_schedule` (five databases) | done |

## Java `scheduler/jdbc/ExecutionUpdateTest.java` (8)

| test | Rust | status |
| --- | --- | --- |
| `should_update_execution_time` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_last_success` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_last_failed` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_picked` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_picked_by` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_consecutive_failures` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_last_heartbeat` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |
| `should_update_task_data` | `jdbc::tests::execution_update_writes_each_column` (five databases) | done |

## Java `scheduler/jdbc/JdbcTaskRepositoryExceptionsTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `createIfNotExistsFailsToAddNewTask` | `jdbc::tests::create_if_not_exists_fails_when_the_insert_fails_and_no_row_is_there` (five databases): a CHECK constraint refuses the row where Java mocks the failure | done |
| `getExecutionIsMoreThanOne` | `jdbc::tests::get_execution_refuses_more_than_one_row` (five databases) (a table without its key) | done |
| `removesUnexpectedNumberOfRows` | `jdbc::tests::remove_refuses_a_count_other_than_one` (five databases) (0 by a stale version, 2 without the key) | done |
| `rescheduleUpdatesUnexpectedNumberOfRowsWithoutNewData` | `jdbc::tests::reschedule_refuses_a_count_other_than_one` (five databases) | done |
| `rescheduleUpdatesUnexpectedNumberOfRowsWithNewData` | `jdbc::tests::reschedule_refuses_a_count_other_than_one` (five databases) | done |

## Java `scheduler/jdbc/PostgreSqlJdbcCustomizationTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test` | `jdbc::customization::tests::the_limit_is_written_as_limit_on_all_three` | done |

## Java `scheduler/jdbc/QueryBuilderTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test` | `jdbc::query_builder::tests::it_builds_the_query_java_builds` | done |

## Java `scheduler/logging/ConfigurableLoggerTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `should_log_using_correct_log_level` | `logging::tests::should_log_using_correct_log_level` | done |
| `should_log_stack_trace_if_configured` | `logging::tests::should_log_stack_trace_if_configured` | done - the cause and its `Caused by:` chain follow the line |
| `should_log_nothing_with_log_level_OFF` | `logging::tests::should_log_nothing_with_log_level_off` | done |

## Java `scheduler/scrolling/ExecutionTimeAndIdTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `testNullValidation` | - | n/a - nothing is null: both values are required by the type |
| `testEncoding` | `repository::tests::a_cursor_reads_back_as_the_position_it_was_made_from`, `a_cursor_is_java_s_text_in_base64` | done |
| `testInvalidEncoding` | `repository::tests::a_cursor_that_is_not_one_is_refused` | done |
| `testEqualsAndHashCode` | `repository::tests::positions_are_equal_when_their_time_and_id_are` | done |

## Java `scheduler/scrolling/ScheduledExecutionsFilterScrollTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `testScrollingAndLimiting` | `repository::tests::a_filter_keeps_what_it_is_given` | done |
| `testValidation` | `repository::tests::a_limit_of_zero_is_refused` (null and negative cannot be written: the types refuse them) | done |

## Java `scheduler/scrolling/ScrollingPostgresTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_scrolling` | `client::tests::test_scrolling` (five databases), and on the repository `jdbc::tests::scrolling_through_one_task_s_executions` (five databases) | done |

## Java `scheduler/serializer/gson/GsonSerializerTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `serialize_instant` | `serializer::tests::an_instant_round_trips` | done |
| `serialize_cron` | `task::schedule::stored::tests::a_cron_schedule_round_trips` | done |
| `serialize_daily` | `task::schedule::stored::tests::a_daily_schedule_round_trips` | done |
| `serialize_fixed_delay` | `task::schedule::stored::tests::a_fixed_delay_round_trips` | done |
| `serialize_schedule_and_data` | `helper::schedule_and_data_tests::a_type_of_your_own_keeps_a_concrete_schedule` | done |

## Java `scheduler/serializer/jackson/JacksonSerializerTest.java` (7)

| test | Rust | status |
| --- | --- | --- |
| `serialize_instant` | `serializer::tests::an_instant_round_trips` | done |
| `serialize_cron` | `task::schedule::stored::tests::a_cron_schedule_round_trips` | done |
| `serialize_daily` | `task::schedule::stored::tests::a_daily_schedule_round_trips` | done |
| `serialize_fixed_delay` | `task::schedule::stored::tests::a_fixed_delay_round_trips` | done |
| `serialize_plain_schedule_and_data` | `helper::schedule_and_data_tests::it_is_kept_with_any_shipped_schedule_and_its_data` (the schedule as a `Box<dyn Schedule>`) | done |
| `serialize_schedule_and_data` | `helper::schedule_and_data_tests::a_type_of_your_own_keeps_a_concrete_schedule` | done |
| `serialize_cron_schedule_with_unix_cron_style_and_custom_object_mapper` | `task::schedule::stored::tests::a_cron_schedule_keeps_its_style_and_zone` (one JSON form, so no custom mapper) | done |

## Java `scheduler/serializer/jackson3/Jackson3SerializerTest.java` (6)

| test | Rust | status |
| --- | --- | --- |
| `serialize_instant` | `serializer::tests::an_instant_round_trips` | done |
| `serialize_cron` | `task::schedule::stored::tests::a_cron_schedule_round_trips` | done |
| `serialize_daily` | `task::schedule::stored::tests::a_daily_schedule_round_trips` | done |
| `serialize_fixed_delay` | `task::schedule::stored::tests::a_fixed_delay_round_trips` | done |
| `serialize_plain_schedule_and_data` | `helper::schedule_and_data_tests::it_is_kept_with_any_shipped_schedule_and_its_data` (the schedule as a `Box<dyn Schedule>`) | done |
| `serialize_schedule_and_data` | `helper::schedule_and_data_tests::a_type_of_your_own_keeps_a_concrete_schedule` | done |

## Java `scheduler/task/AbstractTaskTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `test_default_priority_with_data` | `helper::tests::default_priority_with_data` | done |
| `test_default_priority_without_data` | `helper::tests::default_priority_without_data` | done |
| `test_default_priority_with_instance_builder` | `helper::tests::default_priority_with_instance_builder` | done |

## Java `scheduler/task/CronTest.java` (11)

| test | Rust | status |
| --- | --- | --- |
| `should_validate_pattern` | `cron::should_validate_pattern` | done |
| `should_validate_zone` | - | n/a - no null in Rust: a `ZoneId` is valid once made (`zone::ids_java_refuses_are_refused`) |
| `should_generate_next_date_correctly` | `cron::should_generate_next_date_correctly` | done |
| `should_generate_next_date_correctly_with_quartz_cron` | `cron::should_generate_next_date_correctly_with_quartz_cron` | done |
| `should_generate_next_date_correctly_with_unix_cron` | `cron::should_generate_next_date_correctly_with_unix_cron` | done |
| `should_take_time_zone_into_account` | `cron::should_take_time_zone_into_account` | done |
| `should_always_use_time_zone` | `cron::should_always_use_time_zone` | done |
| `should_mark_schedule_as_disabled` | `cron::should_mark_schedule_as_disabled` | done |
| `should_not_fail_on_cronschedule_without_next_execution_time` | `cron::should_not_fail_on_cronschedule_without_next_execution_time` | done |
| `validate_cron_schedule_equals` | `cron::validate_cron_schedule_equals` | done |
| `equals_and_hash_code` | `cron::equals_and_hash_code` | done |

## Java `scheduler/task/DailyTest.java` (13)

| test | Rust | status |
| --- | --- | --- |
| `should_not_allow_empty_times` | `daily::should_not_allow_empty_times` | done |
| `should_not_allow_null_zone_id` | - | n/a - no null in Rust: the zone is a required `ZoneId` |
| `should_generate_next_date_correctly` | `daily::should_generate_next_date_correctly` | done |
| `should_generate_next_date_correctly_during_standard_time` | `daily::should_generate_next_date_correctly_during_standard_time` | done |
| `should_generate_next_date_correctly_during_daylight_saving_time` | `daily::should_generate_next_date_correctly_during_daylight_saving_time` | done |
| `should_generate_next_date_correctly_on_the_day_before_time_changes_to_daylight_saving` | `daily::should_generate_next_date_correctly_on_the_day_before_time_changes_to_daylight_saving` | done |
| `should_generate_next_date_correctly_on_the_day_before_time_changes_to_standard` | `daily::should_generate_next_date_correctly_on_the_day_before_time_changes_to_standard` | done |
| `should_generate_next_date_correctly_on_the_day_when_time_changes_to_daylight_saving` | `daily::should_generate_next_date_correctly_on_the_day_when_time_changes_to_daylight_saving` | done |
| `should_generate_next_date_correctly_on_the_day_when_time_changes_to_standard` | `daily::should_generate_next_date_correctly_on_the_day_when_time_changes_to_standard` | done |
| `should_generate_next_date_correctly_on_the_day_when_time_changes_to_standard_exists_twice_should_run_once` | `daily::a_time_that_happens_twice_runs_once` | done |
| `should_generate_next_date_correctly_on_the_day_when_time_changes_to_daylight_saving_time_doesnt_exists_should_run_later_then_recover` | `daily::a_time_that_does_not_exist_runs_later_then_recovers` | done |
| `equals_and_hash_code` | `daily::equal_when_the_times_and_the_zone_are` | done |
| `to_string` | `daily::it_reads_as_java_writes_it` | done |

## Java `scheduler/task/SchedulesTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `should_validate_pattern` | `schedules::strings_that_are_no_schedule_are_refused_with_the_examples` | done |

## Java `scheduler/task/SerializableSchedulesTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `cron_schedule` | - | n/a - Java serialization is not ported (PORTING.md) |

## Java `scheduler/task/helper/CustomTaskTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `should_have_default_priority` | `helper::tests::a_custom_task_s_default_priority` | done |
| `should_override_default_priority` | `helper::tests::a_custom_task_s_default_priority` | done |

## Java `scheduler/task/helper/OneTimeTaskTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `should_have_default_priority` | `helper::tests::a_one_time_task_s_default_priority_is_medium` | done |
| `should_override_default_priority` | `helper::tests::a_one_time_task_s_default_priority_can_be_set` | done |

## Java `scheduler/task/helper/RecurringTaskTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `should_have_default_priority` | `helper::tests::a_recurring_task_s_default_priority_is_high` | done |
| `should_override_default_priority` | `helper::tests::a_recurring_task_s_default_priority_can_be_set` | done |

## Java `scheduler/task/helper/RecurringTaskWithPersistentScheduleTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `should_have_default_priority` | `helper::tests::its_default_priority_matches_a_recurring_task` | done |
| `should_override_default_priority` | `helper::tests::its_default_priority_matches_a_recurring_task` | done |
| `should_have_ReviveDeadExecution_as_default_DeadExecutionHandler` | `helper::tests::it_revives_a_dead_execution_by_default_and_the_handler_can_be_replaced` (by what the handler does, as Rust has no class to compare) | done |
| `should_overwrite_DeadExecutionHandler` | `helper::tests::it_revives_a_dead_execution_by_default_and_the_handler_can_be_replaced` | done |

## Java `scheduler/task/helper/ScheduleRecurringOnStartupTest.java` (4)

| test | Rust | status |
| --- | --- | --- |
| `checkForNewExecutionTime_no_new_execution_time_if_execution_imminent` | `task::helper::startup::tests::check_for_new_execution_time_no_new_execution_time_if_execution_imminent` | done - UTC where Java uses the machine's zone |
| `checkForNewExecutionTime_updated_if_deterministic_schedule_change` | `task::helper::startup::tests::check_for_new_execution_time_updated_if_deterministic_schedule_change` | done |
| `checkForNewExecutionTime_updated_if_non_deterministic_schedule_change_to_sooner` | `task::helper::startup::tests::check_for_new_execution_time_updated_if_non_deterministic_schedule_change_to_sooner` | done |
| `test_differenceGreaterThan` | `task::helper::startup::tests::test_difference_greater_than` | done |

## Java `scheduler/task/schedule/CompositeParserTest.java` (6)

| test | Rust | status |
| --- | --- | --- |
| `returns_schedule_from_the_first_matching_parser` | `parser::the_schedule_comes_from_the_first_parser_that_matches` | done |
| `fails_when_no_successful_parsers` | `parser::nothing_when_no_parser_matches` | done |
| `fails_when_one_required_delegate_fails` | `parser::a_failing_parser_before_any_match_fails_the_parse` | done |
| `cannot_create_from_null_or_empty_list` | `parser::a_composite_needs_at_least_one_parser` | done |
| `examples_should_be_parsable` | `parser::every_example_is_parsable` | done |
| `examples_should_come_from_delegates` | `parser::the_examples_come_from_the_delegates` | done |

## Java `scheduler/task/schedule/DailyParserTest.java` (5)

| test | Rust | status |
| --- | --- | --- |
| `should_return_empty_for_non_matching_string` | `parser::daily_returns_nothing_for_strings_that_are_not_its_kind` | done |
| `should_fail_when_unable_to_parse_timezone` | `parser::daily_fails_when_the_zone_cannot_be_read` | done |
| `should_recognize_correct_schedule_string_without_timezone` | `parser::daily_without_a_zone` | done |
| `should_recognize_correct_schedule_with_timezone_string` | `parser::daily_with_a_zone` | done |
| `examples_should_be_parsable` | `parser::every_example_is_parsable` | done |

## Java `scheduler/task/schedule/FixedDelayParserTest.java` (3)

| test | Rust | status |
| --- | --- | --- |
| `should_fail_on_unrecognizable_schedule_string` | `parser::fixed_delay_returns_nothing_for_strings_that_are_not_its_kind` | done |
| `should_recognize_correct_schedule_string` | `parser::fixed_delay_recognises_its_strings` | done |
| `examples_should_be_parsable` | `parser::every_example_is_parsable` | done |

## Java `scheduler/task/schedule/FixedDelayTest.java` (2)

| test | Rust | status |
| --- | --- | --- |
| `equals_and_hash_code` | `fixed_delay::equal_when_the_delays_are` | done |
| `to_string` | `fixed_delay::it_reads_as_java_writes_it` | done |

## Java `scheduler/task/schedule/UnrecognizableScheduleTest.java` (1)

| test | Rust | status |
| --- | --- | --- |
| `contains_correct_message` | `error::an_unrecognizable_schedule_names_the_input_and_the_examples` | done |

---

# ekbatan-py's port: 556 test functions

With their parametrised runs (databases, timestamp shapes) pytest collects 1,394.

## Python `integration/test_client.py` (40)

| test | Rust | status |
| --- | --- | --- |
| `test_it_writes_a_row` | `client::tests::it_writes_a_row` (five databases) | done |
| `test_a_schedulable_instance_carries_its_own_time` | `client::tests::a_schedulable_instance_carries_its_own_time` (five databases) | done |
| `test_scheduling_the_same_instance_twice_is_declined` | `client::tests::client_should_be_able_to_schedule_executions` (five databases) | done |
| `test_it_says_what_it_scheduled` | `client::tests::it_says_what_it_scheduled_and_nothing_when_it_declined` (five databases) | done |
| `test_and_says_nothing_when_it_declined` | `client::tests::it_says_what_it_scheduled_and_nothing_when_it_declined` (five databases) | done |
| `test_data_goes_with_it` | `client::tests::data_goes_with_it` (five databases) | done |
| `test_with_no_options_it_is_schedule_if_not_exists` | - | n/a - `schedule` always takes options; without them it is `schedule_if_not_exists` (PORTING.md) |
| `test_do_nothing_keeps_the_existing_time` | `client::tests::client_should_do_nothing_when_task_instance_exists_and_schedule_with_when_exists_do_nothing` (five databases) | done |
| `test_reschedule_moves_it` | `client::tests::client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule` (five databases) | done |
| `test_reschedule_carries_the_new_data` | `client::tests::client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule` (five databases) | done |
| `test_the_options_object_reads_back` | `client::tests::the_options_object_reads_back` | done - no `default_options()` without a policy (PORTING.md) |
| `test_a_batch_shares_one_execution_time` | `client::tests::a_batch_shares_one_execution_time_and_says_what_it_scheduled` (five databases) | done |
| `test_a_batch_of_schedulable_instances_keeps_its_own_times` | `client::tests::a_batch_of_schedulable_instances_keeps_its_own_times` (five databases) | done |
| `test_a_collision_fails_the_whole_batch` | `client::tests::a_collision_fails_the_whole_batch` (five databases) | done |
| `test_a_lazy_iterable_is_chunked` | `client::tests::a_long_iterator_is_written_in_chunks` (five databases) | done - `schedule_batch_in_chunks` |
| `test_it_says_what_it_scheduled` | `client::tests::a_batch_shares_one_execution_time_and_says_what_it_scheduled` (five databases) | done |
| `test_it_moves_the_execution` | `client::tests::rescheduling_moves_it_and_resets_the_failure_history` (five databases) | done |
| `test_it_resets_the_failure_history` | `client::tests::rescheduling_moves_it_and_resets_the_failure_history` (five databases) | done |
| `test_new_data_can_be_given` | `client::tests::rescheduling_moves_it_and_resets_the_failure_history`, `client::tests::client_should_be_able_to_reschedule_executions` (five databases) | done |
| `test_a_schedulable_instance_says_it_all_at_once` | `client::tests::a_schedulable_instance_says_it_all_at_once` (five databases) | done |
| `test_rescheduling_something_that_is_not_there_says_so` | `client::tests::fails_to_reschedule_when_task_is_not_found` (five databases) | done |
| `test_rescheduling_something_that_is_running_is_refused` | `client::tests::fails_to_reschedule_when_a_task_is_picked_and_executing` (five databases) | done |
| `test_it_says_what_it_rescheduled` | `client::tests::it_says_what_it_rescheduled` (five databases) | done |
| `test_it_removes_the_row` | `client::tests::cancel_removes_the_row` (five databases) | done |
| `test_cancelling_something_that_is_not_there_says_so` | `client::tests::fails_to_cancel_when_task_is_not_found` (five databases) | done |
| `test_cancelling_something_that_is_running_is_refused` | `client::tests::fails_to_cancel_when_a_task_is_picked_and_executing` (five databases) | done |
| `test_one_execution` | `client::tests::client_should_be_able_to_fetch_single_scheduled_execution` (five databases) | done |
| `test_one_that_is_not_there` | `client::tests::client_should_be_able_to_fetch_single_scheduled_execution` (five databases) | done |
| `test_the_default_listing_leaves_out_what_is_running` | `client::tests::the_default_listing_leaves_out_what_is_running` (five databases) | done |
| `test_a_filter_can_ask_for_everything` | `client::tests::a_filter_can_ask_for_everything` (five databases) | done |
| `test_by_task_name` | `client::tests::client_should_be_able_to_fetch_executions_for_task` (five databases) | done |
| `test_a_data_class_can_be_named` | `client::tests::raw_client_should_be_able_to_fetch_executions`, `client::tests::data_goes_with_it` (five databases) | done - the type is named when reading: `data::<T>()` |
| `test_fetching_hands_them_over_one_at_a_time` | - | n/a - listings return a `Vec`, as the repository's (no consumer form, PORTING.md) |
| `test_a_summary_by_task` | `client::tests::a_summary_by_task` (five databases) | done |
| `test_it_names_itself` | `client::tests::it_names_itself`; picking under it: `client::tests::the_builder_passes_on_every_setting` (five databases) | done |
| `test_it_carries_what_happened` | `client::tests::a_client_event_carries_what_happened` | done |
| `test_the_three_kinds` | `client::tests::the_three_kinds_of_client_event` | done |
| `test_its_client_schedules_what_a_scheduler_over_the_same_table_runs` | `client::tests::its_client_schedules_what_a_scheduler_over_the_same_table_runs` (five databases) | done - a built client schedules and lists; a manual scheduler over the same table a minute later runs it |
| `test_it_passes_on_every_setting_as_java_s_does` | `client::tests::the_builder_passes_on_every_setting` (five databases) | done - each setting seen at work (table, priority, serializer, customization, name) |
| `test_one_list_of_tasks_is_taken_as_the_tasks` | - | n/a - the builder takes one `Vec` of tasks |

## Python `integration/test_scheduler.py` (50)

| test | Rust | status |
| --- | --- | --- |
| `test_a_scheduled_task_runs` | `scheduler::tests::cases::a_scheduled_task_runs` (five databases) | done |
| `test_its_row_is_gone_afterwards` | `scheduler::tests::cases::its_row_is_gone_afterwards` (five databases) | done |
| `test_the_data_reaches_the_task` | `scheduler::tests::cases::the_data_reaches_the_task` (five databases) | done |
| `test_a_failing_task_is_rescheduled_rather_than_lost` | `scheduler::tests::cases::a_failing_task_is_rescheduled_rather_than_lost` (five databases) | done |
| `test_a_recurring_task_schedules_itself_at_startup` | `scheduler::tests::cases::a_recurring_task_schedules_itself_at_startup` (five databases) | done |
| `test_many_tasks_all_run` | `scheduler::tests::cases::many_tasks_all_run` (five databases) | done |
| `test_work_scheduled_for_now_does_not_wait_out_the_poll` | `scheduler::tests::cases::work_scheduled_for_now_does_not_wait_out_the_poll` (five databases) | done |
| `test_an_abandoned_execution_is_revived` | `scheduler::tests::cases::an_abandoned_execution_is_revived` (five databases) | done |
| `test_a_task_can_refuse_to_be_revived` | `scheduler::tests::cases::a_task_can_refuse_to_be_revived` (five databases) | done |
| `test_unresolvable_rows_are_deleted_after_the_grace_period` | `scheduler::tests::cases::unresolvable_rows_are_deleted_after_the_grace_period` (five databases), `scheduler::tests::cases::but_not_before_the_grace_period_is_over` (five databases) | done |
| `test_a_running_execution_is_kept_alive` | `scheduler::tests::cases::a_running_execution_is_kept_alive` (five databases) | done |
| `test_currently_executing_is_visible` | `scheduler::tests::cases::currently_executing_is_visible` (five databases) | done |
| `test_a_paused_scheduler_runs_nothing` | `scheduler::tests::cases::a_paused_scheduler_runs_nothing` (five databases) | done |
| `test_each_execution_runs_exactly_once` | `scheduler::tests::cases::each_execution_runs_exactly_once` (five databases) | done |
| `test_it_runs_work_where_the_dialect_supports_it` | `scheduler::tests::cases::lock_and_fetch_runs_work_where_the_database_supports_it` (five databases) | done |
| `test_it_is_refused_where_the_dialect_cannot` | `scheduler::tests::cases::lock_and_fetch_is_refused_where_the_database_cannot` (five databases), `scheduler::tests::lock_and_fetch_is_refused_on_a_database_without_it` | done |
| `test_stopping_twice_is_harmless` | `scheduler::tests::cases::stopping_twice_is_harmless` (five databases) | done |
| `test_the_state_reads_back` | `scheduler::tests::cases::the_state_reads_back` (five databases) | done |
| `test_a_scheduler_is_also_a_client` | `scheduler::tests::cases::a_scheduler_is_also_a_client` (five databases) | done |
| `test_the_heartbeat_limit_has_a_floor` | `scheduler::tests::the_heartbeat_limit_has_a_floor` | done |
| `test_the_polling_strategy_defaults_to_fetch` | `scheduler::tests::the_polling_strategy_defaults_to_fetch` | done |
| `test_a_clock_can_be_substituted` | `scheduler::tests::a_clock_can_be_substituted` | done |
| `test_a_hanging_task_does_not_block_stop_for_ever` | `scheduler::tests::cases::a_hanging_task_does_not_block_stop_for_ever` (five databases) | done |
| `test_and_names_what_did_not_finish` | `scheduler::tests::cases::a_blocking_task_left_running_is_named` (five databases) | done - only a blocking body can be left running (an async one is cancelled), and it is named when it is |
| `test_stopping_mid_poll_does_not_wait_out_the_poll_interval` | `scheduler::tests::cases::stopping_mid_poll_does_not_wait_out_the_poll_interval` (five databases) | done |
| `test_a_poll_interval_of_zero_or_less_is_refused` | `scheduler::tests::a_poll_interval_of_zero_is_refused` | done - a `Duration` cannot be negative |
| `test_a_heartbeat_interval_of_zero_or_less_is_refused` | `scheduler::tests::a_heartbeat_interval_of_zero_is_refused` | done - a `Duration` cannot be negative |
| `test_a_thread_count_of_zero_or_less_is_refused` | `scheduler::tests::a_thread_count_of_zero_is_refused` | done - the count is a `usize`, never negative |
| `test_a_negative_shutdown_wait_is_refused` | - | n/a - a `Duration` cannot be negative |
| `test_but_a_zero_shutdown_wait_is_allowed` | `scheduler::tests::but_a_zero_shutdown_wait_is_allowed` | done |
| `test_a_negative_unresolved_deletion_window_is_refused` | - | n/a - a `Duration` cannot be negative |
| `test_but_zero_is_allowed` | `scheduler::tests::and_so_is_deleting_unresolved_rows_at_once` | done |
| `test_a_valid_configuration_still_polls_at_its_interval` | `scheduler::tests::cases::a_valid_configuration_still_polls_at_its_interval` (five databases) | done |
| `test_a_task_name_over_the_column_width_is_never_silently_truncated` | `scheduler::tests::cases::a_task_name_over_the_column_width_is_never_silently_truncated` (five databases) | done |
| `test_unicode_survives_a_round_trip` | `scheduler::tests::cases::unicode_survives_a_round_trip` (five databases) | done |
| `test_task_data_that_cannot_be_deserialized_does_not_break_the_poll` | `scheduler::tests::cases::task_data_that_cannot_be_read_fails_alone` (five databases) | done - the poll reads bytes, so the row reaches its run, which fails reading the data and is tried again later; the other row runs |
| `test_a_long_running_execution_is_not_taken_over_while_it_lives` | `scheduler::tests::cases::a_long_running_execution_is_not_taken_over_while_it_lives` (five databases) | done |
| `test_but_one_that_stopped_heartbeating_is` | `scheduler::tests::cases::but_one_that_stopped_heartbeating_is` (five databases) | done |
| `test_it_warns_when_the_pool_cannot_outnumber_the_workers` | `scheduler::tests::it_warns_when_the_pool_cannot_outnumber_the_threads`, `scheduler::tests::cases::the_crate_s_own_pool_tells_the_builder_its_size` (five databases) | done |
| `test_it_is_quiet_when_there_is_headroom` | `scheduler::tests::it_is_quiet_when_there_is_room` | done |
| `test_it_catches_the_default_pool_with_too_many_threads` | `scheduler::tests::it_catches_the_default_threads_on_a_pool_of_ten` | done - there is no default pool here; the case that looks fine is the default ten threads on a pool of ten |
| `test_a_pool_with_no_ceiling_is_not_second_guessed` | `scheduler::tests::a_data_source_with_no_limit_is_not_second_guessed` | done |
| `test_a_recurring_task_carries_state_to_its_next_run` | `scheduler::tests::cases::a_recurring_task_carries_state_to_its_next_run` (five databases) | done |
| `test_a_task_whose_schedule_lives_in_its_own_row` | `scheduler::tests::cases::a_task_whose_schedule_lives_in_its_own_row` (five databases) | done |
| `test_a_task_gives_up_after_its_retry_limit` | `scheduler::tests::cases::a_task_gives_up_after_its_retry_limit` (five databases) | done |
| `test_a_task_can_hand_off_to_another` | `scheduler::tests::cases::a_task_can_hand_off_to_another` (five databases) | done |
| `test_sharing_an_exhausted_pool_loses_the_heartbeat` | `scheduler::tests::cases::sharing_an_exhausted_pool_loses_the_heartbeat` (five databases) | done |
| `test_a_dedicated_engine_prevents_it_entirely` | `scheduler::tests::cases::a_pool_of_its_own_prevents_it_entirely` (five databases) | done |
| `test_synchronised_clocks_never_take_live_work` | `scheduler::tests::cases::synchronised_clocks_never_take_live_work` (five databases) | done |
| `test_skew_beyond_the_dead_threshold_does` | `scheduler::tests::cases::skew_beyond_the_dead_threshold_does` (five databases) | done |

## Python `integration/test_shutdown_exit.py` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_a_hanging_execution_does_not_keep_the_process_alive` | `scheduler::tests::cases::a_hanging_execution_does_not_keep_the_runtime_alive` (five databases) | done - a runtime rather than a process: the case drops a runtime of its own after the stop and times it |

## Python `integration/test_testhelper.py` (20)

| test | Rust | status |
| --- | --- | --- |
| `test_nothing_runs_until_it_is_asked_to` | `testhelper::tests::nothing_runs_until_it_is_asked_to` (five databases) | done |
| `test_work_in_the_future_is_not_due_yet` | `testhelper::tests::work_in_the_future_is_not_due_yet` (five databases) | done |
| `test_the_clock_can_be_set_outright` | `testhelper::tests::the_clock_can_be_set_outright` (five databases) | done - and the scheduler runs on that clock |
| `test_it_runs_on_the_calling_thread` | `testhelper::tests::it_runs_in_the_calling_task` (five databases) | done - in the calling tokio task: what runs here is a task, not a thread |
| `test_an_hour_of_backoff_asserted_without_waiting_an_hour` | `testhelper::tests::an_hour_of_backoff_asserted_without_waiting_an_hour` (five databases) | done |
| `test_a_recurring_task_schedules_itself_at_start` | `testhelper::tests::a_recurring_task_schedules_itself_at_start` (five databases) | done |
| `test_and_reschedules_itself_after_each_run` | `testhelper::tests::and_reschedules_itself_after_each_run` (five databases) | done |
| `test_a_dead_execution_is_produced_without_killing_anything` | `testhelper::tests::a_dead_execution_is_produced_without_killing_anything` (five databases) | done |
| `test_a_task_that_refuses_revival_has_its_row_dropped` | `testhelper::tests::a_task_that_refuses_revival_has_its_row_dropped` (five databases) | done |
| `test_it_insists_on_a_settable_clock` | doc test on `ManualSchedulerBuilder::clock`: does not compile (E0308) | done - the type insists, as Java's signature does |
| `test_tasks_can_be_given_at_creation` | `testhelper::tests::tasks_can_be_given_at_creation` (five databases) | done - there is no list to read: the scheduler runs the task it was given |
| `test_starting_returns_a_started_scheduler` | `testhelper::tests::starting_returns_a_started_scheduler` (five databases) | done - and a built one is not started |
| `test_the_scheduler_is_named_manual` | `testhelper::tests::the_scheduler_is_named_manual` (five databases) | done - the run sees `manual` as its picker |
| `test_it_is_a_client_too` | `testhelper::tests::it_is_a_client_too` (five databases) | done - through `client()`, as for any scheduler |
| `test_an_unchanged_schedule_leaves_the_row_alone` | `testhelper::tests::an_unchanged_schedule_leaves_the_row_alone` (five databases) | done |
| `test_a_changed_deterministic_schedule_moves_the_row` | `testhelper::tests::a_changed_deterministic_schedule_moves_the_row` (five databases) | done |
| `test_a_non_deterministic_schedule_never_pushes_the_row_later` | `testhelper::tests::a_non_deterministic_schedule_never_pushes_the_row_later` (five databases) | done |
| `test_but_it_does_move_the_row_earlier` | `testhelper::tests::but_it_does_move_the_row_earlier` (five databases) | done |
| `test_disabling_the_schedule_removes_the_row` | `testhelper::tests::disabling_the_schedule_removes_the_row` (five databases) | done |
| `test_and_a_disabled_schedule_creates_nothing` | `testhelper::tests::and_a_disabled_schedule_creates_nothing` (five databases) | done |

## Python `integration/test_time_as_is.py` (3)

| test | Rust | status |
| --- | --- | --- |
| `test_a_naive_time_is_written_as_it_is_and_read_back_equal` | `jdbc::tests::instants_keep_their_microseconds` (five databases), `the_session_time_zone_moves_no_instant` | done |
| `test_an_aware_time_is_handed_to_the_driver_unchanged` | - | n/a - Python has naive and aware datetimes; Rust's `Instant` is one kind |
| `test_the_clock_s_own_value_is_what_a_pick_writes` | `jdbc::tests::lock_and_fetch_generic_happy` (five databases), `picked_execution_should_have_information_about_which_scheduler_processes_it` | done |

## Python `unit/test_cron.py` (32)

| test | Rust | status |
| --- | --- | --- |
| `test_it_validates_the_pattern` | `cron::should_validate_pattern` | done |
| `test_it_validates_the_zone` | `zone::ids_java_refuses_are_refused` (a `ZoneId` is valid once made) | done |
| `test_the_default_style_is_spring53` | `cron::spring53_is_the_default_and_puts_seconds_first` | done |
| `test_the_default_style_over_a_month_and_a_year` | `cron::should_generate_next_date_correctly` | done |
| `test_quartz_takes_a_seventh_field` | `cron::should_generate_next_date_correctly_with_quartz_cron` | done |
| `test_quartz_pins_the_year` | `cron::should_generate_next_date_correctly_with_quartz_cron`, `cron::quartz_has_no_years_after_2099` | done |
| `test_unix_has_five_fields_and_no_seconds` | `cron::each_style_has_its_number_of_fields` | done |
| `test_unix_over_a_month_and_a_year` | `cron::should_generate_next_date_correctly_with_unix_cron` | done |
| `test_it_takes_the_zone_into_account` | `cron::should_take_time_zone_into_account` | done |
| `test_the_zone_wins_even_when_the_completion_is_in_another` | `cron::should_always_use_time_zone` | done |
| `test_two_times_a_day_in_new_york` | `cron::should_always_use_time_zone` | done |
| `test_a_dash_marks_it_disabled` | `cron::should_mark_schedule_as_disabled` | done |
| `test_a_disabled_schedule_refuses_to_be_asked_for_a_time` | `cron::a_disabled_cron_refuses_to_give_a_time` | done |
| `test_a_pattern_that_never_matches_parks_at_never_rather_than_hanging` | `cron::should_not_fail_on_cronschedule_without_next_execution_time` | done |
| `test_equal_when_pattern_zone_and_style_match` | `cron::validate_cron_schedule_equals` | done |
| `test_the_pattern_is_part_of_it` | `cron::validate_cron_schedule_equals` | done |
| `test_the_zone_is_part_of_it` | `cron::validate_cron_schedule_equals` | done |
| `test_the_style_is_part_of_it` | `cron::validate_cron_schedule_equals` | done |
| `test_hashing_matches_equality` | `cron::equals_and_hash_code` | done |
| `test_a_cron_schedule_is_deterministic` | `cron::it_is_deterministic` | done |
| `test_it_exposes_what_it_was_built_with` | `cron::it_exposes_what_it_was_built_with` | done |
| `test_repr_names_the_three` | `cron::it_reads_as_java_writes_it` | done |
| `test_the_five_styles` | `cron::styles_read_and_write_java_names` | done |
| `test_the_default_is_spring53` | `cron::spring53_is_the_default_and_puts_seconds_first` | done |
| `test_none_falls_back_to_spring53` | - | n/a - no None in Rust: `CronStyle::default()` is SPRING53 (`cron::spring53_is_the_default_and_puts_seconds_first`) |
| `test_it_builds_a_cron_schedule_from_what_it_stored` | `task::schedule::persistent_cron::tests::its_schedule_is_the_cron_pattern_in_its_zone` | done |
| `test_it_keeps_the_zone_by_name` | `task::schedule::persistent_cron::tests::its_schedule_is_the_cron_pattern_in_its_zone`, `task::schedule::persistent_cron::tests::it_is_stored_with_java_s_field_names_and_read_back` | done |
| `test_the_zone_defaults_to_the_system_one` | `task::schedule::persistent_cron::tests::without_a_zone_it_takes_the_machine_s` | done |
| `test_it_carries_data_alongside` | `task::schedule::persistent_cron::tests::it_carries_data`, `task::schedule::persistent_cron::tests::without_a_zone_it_takes_the_machine_s` | done |
| `test_it_is_a_schedule_and_data` | `task::schedule::persistent_cron::tests::an_instance_can_be_scheduled_by_it` | done - it compiles only because the schedule is a `ScheduleAndData` |
| `test_scheduling_according_to_it_uses_the_stored_pattern` | `task::schedule::persistent_cron::tests::an_instance_can_be_scheduled_by_it` | done |
| `test_repr_names_the_pattern` | `task::schedule::persistent_cron::tests::it_reads_as_java_writes_it` | done |

## Python `unit/test_customization.py` (20)

| test | Rust | status |
| --- | --- | --- |
| `test_postgres_claims_in_one_statement` | `jdbc::customization::tests::postgresql_claims_in_one_statement_unless_told_to_use_the_generic_form` | done |
| `test_postgres_can_be_told_to_use_the_generic_form` | `jdbc::customization::tests::postgresql_claims_in_one_statement_unless_told_to_use_the_generic_form` | done |
| `test_mysql_8_uses_the_generic_form` | `jdbc::customization::tests::mysql_8_uses_the_generic_form_and_mysql_before_8_and_mariadb_cannot_lock_and_fetch` | done |
| `test_mysql_before_8_cannot_lock_and_fetch_at_all` | `jdbc::customization::tests::mysql_8_uses_the_generic_form_and_mysql_before_8_and_mariadb_cannot_lock_and_fetch` | done |
| `test_mssql_can_but_is_not_recommended_to` | - | n/a - SQL Server is not ported |
| `test_the_rest_fall_back_to_fetch_then_pick` | `jdbc::customization::tests::mysql_8_uses_the_generic_form_and_mysql_before_8_and_mariadb_cannot_lock_and_fetch`; on MariaDB and SQLite, `jdbc::tests::verify_supports_lock_and_fetch_per_database` (five databases) | done |
| `test_the_names_are_the_java_ones` | `jdbc::customization::tests::the_names_are_java_s` | done |
| `test_utc_is_the_default_here` | - | n/a - no `persistTimestampInUTC` switch: times are always UTC (PORTING.md) |
| `test_it_can_be_turned_off` | - | n/a - as the row above |
| `test_sqlite_is_always_utc` | `jdbc::tests::instants_keep_their_microseconds` and `timestamps_in_the_far_future` on SQLite | done - no switch: a time is written as UTC text and read back equal |
| `test_mysql_warns_when_it_is_off` | - | n/a - no switch, so no warning |
| `test_and_does_not_when_it_is_on` | - | n/a - as the row above |
| `test_it_recognises_the_dialects` | `jdbc::customization::tests::it_recognises_the_databases_and_splits_mysql_on_its_major_version` | done |
| `test_mysql_is_split_on_the_major_version` | `jdbc::customization::tests::it_recognises_the_databases_and_splits_mysql_on_its_major_version` | done |
| `test_mysqls_calendar_versions_are_on_the_modern_side` | `jdbc::customization::tests::it_recognises_the_databases_and_splits_mysql_on_its_major_version` (26.7.0); `jdbc::tests::autodetect_finds_the_database` (five databases) on MySQL 26.7 | done |
| `test_an_unknown_mysql_version_is_assumed_to_be_modern` | `jdbc::customization::tests::it_recognises_the_databases_and_splits_mysql_on_its_major_version` | done |
| `test_an_unknown_database_gets_the_default_rather_than_a_failure` | - | n/a - the database is known from the kind of connection (one of three) |
| `test_it_forwards_everything_to_what_it_detected` | `jdbc::tests::autodetect_finds_the_database` (five databases): a repository built without a customization asks the database and uses the answer | done |
| `test_the_utc_setting_reaches_the_detected_one` | - | n/a - no UTC switch |
| `test_mssql_is_always_utc_whatever_it_was_asked_for` | - | n/a - SQL Server is not ported |

## Python `unit/test_events.py` (19)

| test | Rust | status |
| --- | --- | --- |
| `test_every_callback_reaches_every_listener` | `event::tests::every_callback_reaches_every_listener` | done |
| `test_a_listener_that_raises_does_not_stop_the_others` | `event::tests::a_listener_that_panics_in_any_callback_does_not_stop_the_rest`, `event::tests::a_listener_that_panics_does_not_stop_the_rest` | done |
| `test_listeners_can_be_added_afterwards` | `event::tests::a_listener_added_afterwards_and_a_nested_group_hear_every_callback`, `event::tests::each_listener_is_told_in_turn` | done |
| `test_the_noop_ones_do_nothing_and_raise_nothing` | `event::tests::a_listener_need_override_none_of_the_callbacks`, `event::tests::a_listener_need_not_override_anything` | done |
| `test_it_is_itself_a_listener` | `event::tests::a_listener_added_afterwards_and_a_nested_group_hear_every_callback` | done - a group nested in another hears every callback |
| `test_every_scheduler_event_maps_to_a_stats_event` | `stats::tests::every_scheduler_event_maps_to_a_stats_event_of_its_own` | done - a new event fails to compile until the test lists it |
| `test_every_candidate_event_maps_to_a_stats_event` | `stats::tests::every_candidate_event_maps_to_a_stats_event_of_its_own` | done |
| `test_the_names_line_up` | `stats::tests::the_names_line_up` | done |
| `test_with_no_interceptors_it_just_runs_the_body` | `event::tests::with_no_interceptors_it_just_runs_the_body` | done |
| `test_interceptors_run_outermost_first` | `event::tests::interceptors_run_outermost_first` | done |
| `test_an_interceptor_can_decide_not_to_proceed` | `event::tests::an_interceptor_can_decide_not_to_proceed`, `executor::tests::an_interceptor_that_does_not_proceed_decides_what_happens` | done |
| `test_a_success_counts_as_completed` | `stats::adapter::tests::a_success_counts_as_completed_then_is_passed_on_whole` | done |
| `test_a_failure_counts_as_failed` | `stats::adapter::tests::a_failure_counts_as_failed` | done |
| `test_scheduler_and_candidate_events_are_translated` | `stats::adapter::tests::scheduler_and_candidate_events_are_translated` | done |
| `test_no_registry_is_allowed_and_counts_nothing` | `scheduler::tests::without_a_registry_nothing_is_counted_and_nothing_breaks` | done - the adapter always has a registry here; without one given, the builder's counts nothing |
| `test_the_default_registry_counts_nothing` | `stats::tests::the_default_registry_counts_nothing`, `stats::tests::a_registry_need_override_none_of_the_methods` | done |
| `test_a_fixed_name` | `scheduler_name::tests::a_fixed_name` | done |
| `test_the_hostname` | `scheduler_name::tests::the_hostname`, `scheduler_name::tests::a_hostname_that_cannot_be_read_is_java_s_dummy_name`, `scheduler_name::tests::a_slow_lookup_is_reported` | done |
| `test_they_are_reachable_under_their_java_names` | - | n/a - ekbatan-py's aliases for Java's nested class names; Rust has one name for each (`scheduler_name::Fixed`, `scheduler_name::Hostname`) |

## Python `unit/test_exceptions.py` (11)

| test | Rust | status |
| --- | --- | --- |
| `test_everything_is_a_db_scheduler_exception` | - | n/a - one error type: every failure the crate returns is a `db_scheduler::Error`, so one match catches the library and nothing else |
| `test_the_instance_scoped_ones_share_a_base` | `error::tests::the_task_instance_errors_share_their_task_and_instance` | done - Java's getters on the base, as `Error::task_name()` and `Error::instance_id()` |
| `test_a_data_class_mismatch_is_not_a_serialization_failure` | `client::tests::test_data_class_type_not_equals` | n/a - data read into a type it does not fit is an `Error::Serialization` here; there is no `DataClassMismatchException` (FILE-LEDGER) |
| `test_the_message_names_the_row` | `error::tests::the_task_instance_errors_share_their_task_and_instance`, `error::tests::an_execution_error_is_a_task_instance_error_that_keeps_the_version` | done |
| `test_not_found` | `error::tests::task_instance_errors_name_the_task_and_instance_as_java_does` | done |
| `test_currently_executing_says_what_to_do_about_it` | `error::tests::task_instance_errors_name_the_task_and_instance_as_java_does` | done - Java's whole message |
| `test_it_takes_an_execution_and_keeps_its_version` | `error::tests::an_execution_error_is_a_task_instance_error_that_keeps_the_version` | done |
| `test_it_can_be_given_the_parts_instead` | `error::tests::an_execution_error_is_a_task_instance_error_that_keeps_the_version` (`Error::execution` takes the parts) | done |
| `test_it_needs_one_or_the_other` | - | n/a - `Error::execution` takes every part; nothing can be left out |
| `test_a_mismatch_says_what_to_use_instead` | `client::tests::test_data_class_type_not_equals` | n/a - no `DataClassMismatchException`: the serialization error names the type asked for |
| `test_missing_raw_data_points_the_other_way` | `client::tests::no_data_is_no_data`, `client::tests::it_exposes_the_row` | n/a - `raw_data` always gives the stored bytes; there is no `MissingRawDataException` |

## Python `unit/test_executor.py` (36)

| test | Rust | status |
| --- | --- | --- |
| `test_a_zero_duration_does_not_wait` | `waiter::tests::a_zero_duration_does_not_wait` | done |
| `test_waking_cuts_the_wait_short` | `waiter::tests::should_wait_until_woken` | done |
| `test_waking_when_nobody_is_waiting_says_so` | `waiter::tests::waking_when_nobody_is_waiting_says_so` | done |
| `test_a_wake_up_that_arrives_early_is_not_lost` | `waiter::tests::should_not_wait_if_instructed_to_skip_next` | done |
| `test_and_is_only_honoured_once` | `waiter::tests::and_is_only_honoured_once` | done |
| `test_a_spurious_wakeup_does_not_restart_the_interval` | `waiter::tests::a_spurious_wakeup_does_not_restart_the_interval` | done |
| `test_it_still_waits_the_full_interval_when_undisturbed` | `waiter::tests::should_wait_at_least_duration` | done |
| `test_wake_or_skip_prefers_waking_when_it_can` | `waiter::tests::wake_or_skip_prefers_waking_when_it_can` | done |
| `test_the_fetch_default_asks_for_more_than_the_pool` | `poll::tests::the_fetch_default_asks_for_more_than_the_pool` | done |
| `test_the_lock_and_fetch_default_asks_for_exactly_the_pool` | `poll::tests::the_lock_and_fetch_default_asks_for_exactly_the_pool` | done |
| `test_the_limits_must_be_the_right_way_round` | `poll::tests::the_limits_must_be_the_right_way_round` | done - Java's messages |
| `test_the_upper_limit_must_be_at_least_the_pool` | `poll::tests::the_upper_limit_must_be_at_least_the_pool` | done - Java's messages |
| `test_describe` | `poll::tests::describe` | done |
| `test_it_asks_for_more_once_few_enough_are_left` | `poll::tests::it_asks_for_more_once_few_enough_are_left_and_only_once`, `poll::tests::fetch_candidates_asks_for_the_next_fetch_when_few_are_left` | done - the second on every database |
| `test_it_only_asks_once` | `poll::tests::it_asks_for_more_once_few_enough_are_left_and_only_once` | done |
| `test_it_does_not_ask_when_the_database_had_no_more` | `poll::tests::test_trigger_check_for_more_due`, `poll::tests::fetch_candidates_asks_for_nothing_more_when_it_got_less_than_it_asked_for` | done - the second on every database |
| `test_a_stale_batch_asks_for_nothing` | `poll::tests::a_batch_goes_stale_halfway_and_asks_for_nothing`, `poll::tests::test_trigger_check_for_more_due` | done |
| `test_generations_are_comparable` | `poll::tests::generations_are_comparable` | done |
| `test_the_countdown_is_safe_from_several_threads` | `poll::tests::the_countdown_is_safe_from_several_threads` | done |
| `test_it_runs_what_it_is_given_and_then_the_callback` | `executor::tests::it_runs_what_it_is_given_and_then_the_callback` | done |
| `test_the_callback_runs_even_when_the_work_raises` | `executor::tests::the_callback_runs_even_when_the_work_panics` | done |
| `test_the_in_flight_count_is_decremented_before_the_callback` | `executor::tests::the_in_flight_count_is_decremented_before_the_callback` | done |
| `test_it_tracks_what_is_currently_executing` | `executor::tests::it_tracks_what_is_currently_executing` | done |
| `test_removing_something_untracked_is_logged_not_raised` | `executor::tests::removing_something_untracked_is_logged_not_raised` | done |
| `test_a_one_time_task_runs_and_its_row_is_removed` | `executor::tests::a_one_time_task_runs_and_its_row_is_removed`, `poll::tests::fetch_candidates_runs_what_is_due_and_leaves_the_rest` | done - the second on every database |
| `test_the_completion_event_says_it_succeeded` | `executor::tests::the_completion_event_says_it_succeeded` | done |
| `test_a_body_that_raises_becomes_a_failure_not_a_crash` | `executor::tests::a_body_that_fails_becomes_a_failure_not_a_crash`, `executor::tests::a_body_that_panics_is_a_failure_too`, `poll::tests::a_failed_run_is_retried_later` | done - an `Err` and a panic both; the third on every database |
| `test_an_unresolvable_task_is_reported_rather_than_run` | `executor::tests::an_unresolvable_task_is_reported_rather_than_run`, `poll::tests::an_execution_of_an_unknown_task_is_not_run` | done - the second on every database (the repository leaves the row out) |
| `test_a_completion_handler_that_raises_leaves_the_row_picked` | `executor::tests::a_completion_handler_that_fails_leaves_the_row_picked`, `executor::tests::a_completion_handler_that_panics_is_reported` | done |
| `test_a_failure_handler_that_raises_is_reported_too` | `executor::tests::a_failure_handler_that_fails_is_reported_too` | done |
| `test_interceptors_wrap_the_body` | `executor::tests::interceptors_wrap_the_body` | done |
| `test_the_context_carries_the_scheduler_state` | `executor::tests::the_context_carries_the_scheduler_state_and_the_running_execution` | done |
| `test_it_is_tracked_while_it_runs` | `executor::tests::it_is_tracked_while_it_runs` | done |
| `test_it_logs_at_the_level_it_was_given` | `executor::tests::the_failure_logger_logs_at_its_level_or_not_at_all`, `logging::tests::should_log_using_correct_log_level` | done |
| `test_off_says_nothing` | `executor::tests::the_failure_logger_logs_at_its_level_or_not_at_all`, `logging::tests::should_log_nothing_with_log_level_off` | done |
| `test_the_stack_trace_is_optional` | `executor::tests::the_failure_logger_logs_at_its_level_or_not_at_all`, `logging::tests::should_log_stack_trace_if_configured` | done |

## Python `unit/test_handlers.py` (31)

| test | Rust | status |
| --- | --- | --- |
| `test_on_complete_remove_deletes_the_row` | `handler::tests::on_complete_remove_deletes_the_row` | done |
| `test_on_complete_reschedule_uses_the_schedule` | `handler::tests::on_complete_reschedule_uses_the_schedule` | done |
| `test_on_complete_reschedule_can_replace_the_data` | `handler::tests::on_complete_reschedule_can_replace_the_data` | done |
| `test_a_completion_handler_is_a_protocol_anything_can_satisfy` | `handler::tests::a_completion_handler_is_anything_that_implements_it` | done |
| `test_retry_later_adds_a_fixed_delay` | `handler::tests::retry_later_adds_a_fixed_delay` | done |
| `test_reschedule_on_failure_follows_the_schedule` | `handler::tests::reschedule_on_failure_follows_the_schedule` | done |
| `test_exponential_backoff_grows_with_the_failure_count` | `handler::tests::exponential_backoff_grows_with_the_failure_count` | done |
| `test_the_backoff_multiplier_can_be_set` | `handler::tests::the_backoff_multiplier_can_be_set` | done |
| `test_it_retries_until_the_cap_then_removes` | `handler::tests::it_retries_until_the_cap_then_removes` | done |
| `test_it_can_back_off_rather_than_retry_at_a_fixed_delay` | `handler::tests::it_can_back_off_rather_than_retry_at_a_fixed_delay` | done |
| `test_the_listener_is_told_when_the_cap_is_reached` | `handler::tests::the_listener_is_told_when_the_cap_is_reached` | done |
| `test_a_terminal_operation_without_a_retry_behaviour_is_refused` | doc test on `MaxRetriesBuilder`: does not compile (E0599) | done |
| `test_then_takes_an_arbitrary_terminal_handler` | `handler::tests::then_takes_an_arbitrary_final_handler` | done |
| `test_revive_reschedules_to_now` | `handler::tests::revive_reschedules_to_now` | done |
| `test_cancel_removes_the_row` | `handler::tests::cancel_removes_the_row` | done |
| `test_the_protocols_are_structural` | `handler::tests::a_completion_handler_is_anything_that_implements_it` (traits are nominal in Rust) | done |
| `test_it_delegates_while_under_the_cap` | - (the deprecated `MaxRetriesFailureHandler` is not ported; `max_retries(...)` does it) | n/a |
| `test_it_stops_once_the_cap_is_passed` | - (the deprecated `MaxRetriesFailureHandler` is not ported; `max_retries(...)` does it) | n/a |
| `test_the_exceeded_handler_runs_after_the_stop` | - (the deprecated `MaxRetriesFailureHandler` is not ported; `max_retries(...)` does it) | n/a |
| `test_the_exceeded_handler_defaults_to_doing_nothing` | - (the deprecated `MaxRetriesFailureHandler` is not ported; `max_retries(...)` does it) | n/a |
| `test_it_reads_the_schedule_off_the_instance_data` | `handler::tests::it_reads_the_schedule_off_the_instance_data` | done |
| `test_it_says_so_when_the_data_carries_no_schedule` | doc test on `OnFailureRescheduleUsingTaskDataSchedule`: does not compile (E0599) | done |
| `test_it_is_what_then_remove_uses_when_none_is_given` | `handler::tests::the_default_listener_warns` | done |
| `test_it_can_be_passed_explicitly` | `handler::tests::it_can_be_passed_explicitly` | done |
| `test_it_hands_over_a_schedulable_instance` | `handler::tests::the_next_step_keeps_the_same_instance_id` (`remove_and_schedule_new` takes only a `SchedulableInstance`) | done |
| `test_the_next_step_keeps_the_same_instance_id` | `handler::tests::the_next_step_keeps_the_same_instance_id` | done |
| `test_data_can_be_handed_to_the_next_step` | `handler::tests::data_can_be_handed_to_the_next_step` | done |
| `test_its_time_comes_from_the_clock_it_is_given` | `handler::tests::its_time_comes_from_the_clock_it_is_given` | done |
| `test_it_accepts_a_task_to_describe_the_next_step` | `handler::tests::it_accepts_a_task_to_describe_the_next_step` | done |
| `test_it_accepts_a_function_when_the_next_step_depends_on_this_one` | `handler::tests::it_accepts_a_function_when_the_next_step_depends_on_this_one` | done |
| `test_repr_names_the_next_task` | `handler::tests::it_reads_as_java_writes_it` | done |

## Python `unit/test_import_side_effects.py` (1)

| test | Rust | status |
| --- | --- | --- |
| `test_importing_the_schedules_does_not_import_croniter` | - | n/a - Python's import cost; a Rust crate is linked whole, and using a module loads nothing |

## Python `unit/test_pool.py` (27)

| test | Rust | status |
| --- | --- | --- |
| `test_it_runs_what_it_is_given` | `executor::tests::it_runs_what_it_is_given_and_then_the_callback` | done - the executor is the pool: a tokio task per execution, a permit per thread |
| `test_several_workers_run_in_parallel` | `executor::tests::at_most_threads_run_at_once_and_the_rest_wait_their_turn` | done |
| `test_every_job_runs` | `executor::tests::at_most_threads_run_at_once_and_the_rest_wait_their_turn` | done |
| `test_the_workers_are_daemon_threads` | - | n/a - no threads of its own: executions are tasks on the application's tokio runtime |
| `test_the_threads_are_named` | - | n/a - no threads of its own (Java's `defaultThreadFactoryWithPrefix` names its pool's) |
| `test_a_job_that_raises_does_not_kill_its_worker` | `executor::tests::the_callback_runs_even_when_the_work_panics`, `executor::tests::a_callback_that_panics_is_logged_and_the_executor_goes_on` | done |
| `test_and_it_is_logged` | `executor::tests::a_body_that_panics_is_a_failure_too`, `executor::tests::a_callback_that_panics_is_logged_and_the_executor_goes_on` | done - a run's panic is caught and logged where it runs; a panic past that is tokio's, printed by the panic hook, as Java's thread prints an uncaught exception |
| `test_it_stops_the_workers` | `executor::tests::stopping_lets_running_work_finish` | done |
| `test_submitting_afterwards_is_refused` | `executor::tests::work_handed_over_once_stopping_is_refused` | done |
| `test_queued_work_can_be_cancelled` | `executor::tests::queued_work_is_cancelled_with_the_rest_when_the_stop_gives_up` | done |
| `test_it_waits_for_running_work_when_asked` | `executor::tests::stopping_lets_running_work_finish` | done |
| `test_shutting_down_twice_is_harmless` | `executor::tests::stopping_twice_is_harmless` | done |
| `test_a_second_shutdown_with_cancel_futures_does_not_strand_the_workers` | `executor::tests::stopping_twice_is_harmless` | n/a - no worker threads to strand; a second stop is tested |
| `test_two_threads_shutting_down_at_once_do_not_strand_the_workers` | `executor::tests::two_stops_at_once_both_return` | done |
| `test_the_join_can_be_bounded` | `executor::tests::await_termination_says_whether_everything_finished` | done |
| `test_shutdown_does_not_block_on_a_hanging_job_unless_asked` | `executor::tests::stopping_cancels_what_takes_too_long`, `executor::tests::what_cannot_be_cancelled_is_named_when_the_stop_gives_up` | done - the stop returns after its two waits, even past work that cannot be cancelled |
| `test_the_pool_satisfies_it` | - | n/a - Python's executor protocol |
| `test_a_thread_pool_executor_does_too` | - | n/a - Python's executor protocol |
| `test_the_worker_count_must_be_positive` | `executor::tests::the_executor_needs_a_thread` | done |
| `test_repr` | - | n/a - the executor is internal; nothing shows it |
| `test_a_forked_pool_refuses_work_rather_than_losing_it` | - | n/a - Python's `os.fork`; a Rust process does not fork its runtime |
| `test_shutting_down_a_forked_pool_does_not_block` | - | n/a - Python's `os.fork` |
| `test_a_pool_created_after_the_fork_works_normally` | - | n/a - Python's `os.fork` |
| `test_a_pool_starts_no_threads_until_work_arrives` | - | n/a - no threads of its own; a task is spawned per execution |
| `test_a_pool_grows_only_as_far_as_the_work_needs` | - | n/a - no threads of its own |
| `test_a_waiting_worker_is_reused_rather_than_joined_by_another` | - | n/a - no threads of its own |
| `test_the_ceiling_still_holds` | `executor::tests::at_most_threads_run_at_once_and_the_rest_wait_their_turn` | done |

## Python `unit/test_quartz.py` (51)

| test | Rust | status |
| --- | --- | --- |
| `test_one_is_sunday` | `cron::quartz::one_is_sunday` | done |
| `test_names_mean_what_the_numbers_mean` | `cron::quartz::names_mean_what_the_numbers_mean` | done |
| `test_names_are_read_in_any_case` | `cron::quartz::names_are_read_in_any_case` | done |
| `test_zero_and_eight_are_refused` | `cron::quartz::zero_and_eight_are_refused` | done |
| `test_a_range` | `cron::quartz::a_range` | done |
| `test_a_range_that_wraps_over_the_weekend` | `cron::quartz::a_range_that_wraps_over_the_weekend` | done |
| `test_a_step_counts_from_its_start` | `cron::quartz::a_step_counts_from_its_start` | done |
| `test_a_question_mark_in_a_list_adds_nothing` | `cron::quartz::a_question_mark_in_a_list_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java drops it |
| `test_hash_is_the_kth_such_day_of_the_month` | `cron::quartz::hash_is_the_kth_such_day_of_the_month` | done |
| `test_a_fifth_one_only_in_months_that_have_one` | `cron::quartz::a_fifth_one_only_in_months_that_have_one` | done |
| `test_a_sixth_one_never_comes` | `cron::quartz::a_sixth_one_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused when made, where Java takes it and never runs it |
| `test_java_reads_only_the_first_hash` | `cron::quartz::a_second_hash_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads `6#3#2` as `6#3` |
| `test_nl_is_the_last_such_day_of_the_month` | `cron::quartz::nl_is_the_last_such_day_of_the_month` | done |
| `test_l_alone_means_every_saturday` | `cron::quartz::l_alone_means_every_saturday` | done (`L-2` in the day of week: differs, as PORTING.md "Cron" writes down: refused, where Java reads it as `L`) |
| `test_a_list_is_a_true_union_specials_included` | `cron::quartz::a_list_is_a_true_union_specials_included` | done |
| `test_a_wrapping_range_with_a_step_is_refused` | `cron::quartz::a_wrapping_range_with_a_step_is_refused` | done |
| `test_l_is_the_last_day` | `cron::quartz::l_is_the_last_day` | done |
| `test_l_in_february_follows_the_leap_years` | `cron::quartz::l_in_february_follows_the_leap_years` | done |
| `test_l_minus_n_counts_back_from_the_last_day` | `cron::quartz::l_minus_n_counts_back_from_the_last_day` | done |
| `test_l_minus_n_before_the_first_does_not_run_that_month` | `cron::quartz::l_minus_n_before_the_first_does_not_run_that_month` | done |
| `test_l_minus_31_never_runs` | `cron::quartz::l_minus_31_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused when made, where Java takes it and never runs it |
| `test_nl_in_day_of_month_is_just_l` | `cron::quartz::nl_in_the_day_of_month_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads `15L` as `L` |
| `test_lw_is_the_last_weekday` | `cron::quartz::lw_is_the_last_weekday` | done |
| `test_w_moves_a_sunday_to_monday` | `cron::quartz::w_moves_a_sunday_to_monday` | done |
| `test_1w_on_a_saturday_moves_forward_to_monday_the_3rd` | `cron::quartz::one_w_on_a_saturday_moves_forward_to_monday_the_3rd` | done |
| `test_w_on_a_sunday_that_ends_the_month_stays_on_that_sunday` | `cron::quartz::w_on_a_sunday_that_ends_the_month_moves_back_to_the_friday` | done - differs, as PORTING.md "Cron" writes down: the Friday before, Quartz's rule, where Java stays on the Sunday |
| `test_w_past_the_end_of_a_month_is_refused` | `cron::quartz::w_past_the_end_of_a_month_skips_that_month` | done - differs, as PORTING.md "Cron" writes down: a month without that day is skipped, where Java throws on reaching it (ekbatan-py refuses the pattern) |
| `test_w_past_the_end_is_fine_when_no_short_month_is_in_range` | `cron::quartz::w_past_the_end_is_fine_when_no_short_month_is_in_range` | done |
| `test_l_in_a_day_of_month_list_is_dropped` | `cron::quartz::l_in_a_day_of_month_list_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java drops it |
| `test_w_in_a_day_of_month_list_is_a_plain_day` | `cron::quartz::w_in_a_day_of_month_list_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads `15W` as 15 |
| `test_a_wrapping_range_is_only_its_first_value` | `cron::quartz::a_wrapping_range_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads only its first value |
| `test_a_wrapping_range_inside_a_list_is_nothing` | `cron::quartz::a_wrapping_range_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads it as nothing |
| `test_a_wrapping_month_range_too` | `cron::quartz::a_wrapping_range_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads `NOV-FEB` as `NOV` |
| `test_java_ignores_a_second_step` | `cron::quartz::a_second_step_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java ignores the second step |
| `test_java_reads_lwlw_as_lw` | `cron::quartz::lwlw_is_refused` | done - differs, as PORTING.md "Cron" writes down: refused, where Java reads it as `LW` |
| `test_a_fraction_is_kept_when_the_next_second_matches` | `cron::quartz::the_next_time_is_a_whole_second` | done - differs, as PORTING.md "Cron" writes down: the whole second, where Java keeps the fraction |
| `test_otherwise_the_next_time_is_a_whole_second` | `cron::quartz::the_next_time_is_a_whole_second` | done |
| `test_a_start_on_a_match_moves_on` | `cron::quartz::a_start_on_a_match_moves_on` | done |
| `test_nothing_after_2099` | `cron::quartz::nothing_after_2099` | done |
| `test_nothing_more_than_100_years_ahead` | `cron::quartz::nothing_more_than_100_years_ahead` | done |
| `test_double_bar_takes_the_earliest` | `cron::quartz::double_bar_takes_the_earliest` | done |
| `test_a_bar_inside_fields_makes_one_pattern_per_column` | `cron::quartz::a_bar_inside_fields_makes_one_pattern_per_column` | done |
| `test_each_part_keeps_or_drops_the_fraction_on_its_own` | `cron::quartz::each_part_gives_a_whole_second` | done - differs, as PORTING.md "Cron" writes down: every part gives a whole second |
| `test_where_java_refuses` | `cron::quartz::where_java_refuses` | done |
| `test_text_that_is_not_printable_ascii` | `cron::quartz::digits_that_are_not_ascii_are_refused` | done |
| `test_the_reason_is_in_the_message` | `cron::quartz::the_reason_is_in_the_message` | done |
| `test_it_is_refused_when_built_not_when_run` | `cron::quartz::w_past_the_end_of_a_month_skips_that_month`, `cron::quartz::where_java_refuses` | done - `31W` is not refused here (months without a 31st are skipped); what is refused is refused when the schedule is made, as every refusal test shows |
| `test_patterns` | `cron::quartz::what_croner_is_given` | done - what croner is given, as ekbatan-py pins what croniter is given |
| `test_l_becomes_explicit_days_by_month_length` | `cron::quartz::what_croner_is_given`, `cron::quartz::l_is_the_last_day`, `cron::quartz::l_in_february_follows_the_leap_years` | done - croner knows `L`, so it goes as `L`; `L-n` goes as the days it can be, checked against the month around croner |
| `test_the_other_day_field_is_always_a_star` | `cron::quartz::what_croner_is_given` | done - the other day field is always `?` in QUARTZ, so croner's rule for two set day fields never applies |
| `test_matches_and_next_agree` | `cron::quartz::the_years_a_year_field_names_are_the_years_it_runs_in` | done - no year search of its own here (the year goes to croner as a list), so the end result is checked |

## Python `unit/test_quartz_oracle.py` (6)

| test | Rust | status |
| --- | --- | --- |
| `test_the_catalogue` | `cron_oracle::the_catalogue_of_each_style_matches_java` | done - every style's catalogue, QUARTZ's among them |
| `test_zones` | `cron_oracle::zones_with_odd_offsets_match_java` | done |
| `test_every_value_range_and_step_of_every_field` | `cron_oracle::every_field_swept_matches_java` | done |
| `test_every_day_special_over_a_full_calendar_cycle` | `cron_oracle::the_calendar_specials_match_java` | done - over a full 28-year calendar cycle, as `scripts/cron-oracle/` writes them |
| `test_random_patterns` | `cron_oracle::random_patterns_match_java` | done |
| `test_the_cases_cover_every_outcome` | `cron_oracle::the_cases_cover_every_kind_of_java_answer` | done - per style |

## Python `unit/test_resolver.py` (15)

| test | Rust | status |
| --- | --- | --- |
| `test_a_known_name_resolves_to_its_task` | `resolver::tests::a_known_name_resolves_to_its_task` | done |
| `test_an_unknown_name_resolves_to_nothing` | `resolver::tests::an_unknown_name_resolves_to_nothing_raises_the_event_and_is_logged` | done |
| `test_an_unresolved_name_raises_the_event` | `resolver::tests::an_unknown_name_resolves_to_nothing_raises_the_event_and_is_logged`, `each_resolve_of_an_unknown_name_raises_the_event_but_it_is_kept_once` | done |
| `test_it_can_be_asked_not_to_remember` | `resolver::tests::it_can_be_asked_not_to_remember` | done |
| `test_a_task_can_be_added_later` | `resolver::tests::a_task_can_be_added_later`, `adding_a_task_does_not_clear_its_name_from_the_unresolved` | done |
| `test_it_lists_what_it_could_not_resolve` | `resolver::tests::it_lists_what_it_could_not_resolve` | done |
| `test_only_those_unresolvable_for_long_enough` | `resolver::tests::only_those_unresolved_for_longer_than_asked` | done |
| `test_the_first_sighting_is_the_one_that_counts` | `resolver::tests::the_first_sighting_is_the_one_that_counts` | done |
| `test_is_unresolved` | `resolver::tests::an_unknown_name_resolves_to_nothing_raises_the_event_and_is_logged`, `clearing_one_leaves_the_others` | done |
| `test_clearing_one` | `resolver::tests::clearing_one_leaves_the_others` | done |
| `test_clearing_one_leaves_the_others` | `resolver::tests::clearing_one_leaves_the_others` | done |
| `test_clearing_one_that_was_never_there_is_fine` | `resolver::tests::clearing_one_leaves_the_others` | done |
| `test_of_builds_a_simple_one` | `resolver::tests::a_simple_resolvable_is_its_name_and_time` | done |
| `test_equality_and_repr` | `resolver::tests::a_simple_resolvable_is_its_name_and_time`, `it_shows_what_it_knows_and_what_it_could_not_resolve` | done |
| `test_an_execution_is_resolvable` | `resolver::tests::an_execution_is_resolvable_by_its_name_and_execution_time` | done |

## Python `unit/test_schedule_on_startup.py` (18)

| test | Rust | status |
| --- | --- | --- |
| `test_it_schedules_the_named_instance_at_now_by_default` | `client::tests::once_on_startup_schedules_the_named_instance_at_now` (five databases) | done - the real client, where ekbatan-py has a fake |
| `test_it_carries_data` | `client::tests::once_on_startup_carries_data` (five databases) | done |
| `test_the_first_time_is_a_function_of_now` | `client::tests::once_on_startup_first_time_is_a_function_of_now` (five databases) | done |
| `test_if_not_exists_is_what_it_calls` | `client::tests::once_on_startup_leaves_an_existing_row` (five databases) | done |
| `test_it_creates_the_initial_execution` | `client::tests::recurring_on_startup_creates_the_initial_execution` (five databases) | done |
| `test_a_daily_schedule_starts_at_its_next_time` | `client::tests::recurring_on_startup_daily_starts_at_its_next_time` (five databases) | done |
| `test_it_carries_initial_data` | `client::tests::recurring_on_startup_carries_initial_data` (five databases) | done |
| `test_it_removes_an_existing_execution` | `client::tests::a_disabled_schedule_removes_an_existing_execution` (five databases) | done |
| `test_it_creates_nothing_when_there_is_nothing` | `client::tests::a_disabled_schedule_creates_nothing` (five databases) | done |
| `test_a_failed_cancel_is_survivable` | `client::tests::a_failed_cancel_is_survivable` (five databases) | done - the cancel fails for real: the row is running |
| `test_an_execution_due_within_ten_seconds_is_left_alone` | `client::tests::an_execution_due_within_ten_seconds_is_left_alone` (five databases) | done |
| `test_a_deterministic_schedule_that_moved_reschedules_the_row` | `client::tests::a_deterministic_schedule_that_moved_reschedules_the_row` (five databases) | done |
| `test_a_deterministic_schedule_that_agrees_changes_nothing` | `client::tests::a_deterministic_schedule_that_agrees_changes_nothing` (five databases) | done |
| `test_a_second_of_drift_is_not_a_changed_schedule` | `client::tests::a_second_of_drift_is_not_a_changed_schedule` (five databases) | done |
| `test_a_non_deterministic_schedule_only_ever_moves_earlier` | `client::tests::a_non_deterministic_schedule_only_ever_moves_earlier` (five databases) | done |
| `test_a_non_deterministic_schedule_never_moves_later` | `client::tests::a_non_deterministic_schedule_never_moves_later` (five databases) | done |
| `test_rescheduling_leaves_the_data_alone` | `client::tests::rescheduling_on_startup_leaves_the_data_alone` (five databases) | done |
| `test_it_is_absolute` | `task::helper::startup::tests::the_difference_is_absolute_and_in_whole_milliseconds` | done |

## Python `unit/test_scheduled_execution.py` (24)

| test | Rust | status |
| --- | --- | --- |
| `test_it_pairs_an_instance_with_a_decided_time` | `schedulable::tests::it_takes_a_fixed_instant` | done |
| `test_fix_execution_time_reads_the_clock_once` | `schedulable::tests::fixing_the_time_asks_the_clock_once` | done |
| `test_equality_and_repr` | `schedulable::tests::a_settled_instance_is_equal_by_instance_and_time` | done |
| `test_it_exposes_the_row` | `client::tests::it_exposes_the_row` | done |
| `test_typed_data_comes_back_typed` | `client::tests::test_data_class_type_equals` | done |
| `test_no_data_is_no_data` | `client::tests::no_data_is_no_data` | done |
| `test_data_of_the_wrong_type_is_refused` | `client::tests::test_data_class_type_not_equals` | done |
| `test_raw_data_when_the_bytes_were_never_deserialized` | `client::tests::raw_client_should_be_able_to_fetch_executions` (five databases), `it_exposes_the_row` | done - the bytes are always there |
| `test_raw_data_is_refused_once_the_data_is_typed` | - | n/a - an execution carries its stored bytes, typed or not, so there is nothing to refuse (PORTING.md) |
| `test_equality_is_the_execution` | `client::tests::test_equals`, `a_scheduled_execution_shows_as_java_s` | done |
| `test_it_round_trips_through_its_encoded_form` | `repository::tests::a_cursor_reads_back_as_the_position_it_was_made_from` | done |
| `test_microseconds_survive` | `repository::tests::a_cursor_reads_back_as_the_position_it_was_made_from` (nanoseconds too) | done |
| `test_an_id_with_a_colon_in_it_survives` | `repository::tests::a_cursor_reads_back_as_the_position_it_was_made_from` | done |
| `test_an_aware_time_encodes_as_the_same_instant` | - | n/a - Python has naive and aware datetimes; Rust's `Instant` is one kind |
| `test_the_encoded_form_is_opaque_and_url_safe_enough_to_hand_out` | `repository::tests::a_cursor_reads_back_as_the_position_it_was_made_from` (ASCII) | done |
| `test_from_an_execution` | `repository::tests::an_execution_s_position_is_its_time_and_id` | done |
| `test_nonsense_is_refused` | `repository::tests::a_cursor_that_is_not_one_is_refused` | done |
| `test_all_includes_unresolved` | `repository::tests::all_includes_the_unresolved_and_only_resolved_does_not` | done |
| `test_only_resolved_does_not` | `repository::tests::all_includes_the_unresolved_and_only_resolved_does_not` | done |
| `test_picked_is_unset_until_asked_for` | `repository::tests::all_includes_the_unresolved_and_only_resolved_does_not`, `a_filter_keeps_what_it_is_given` | done |
| `test_a_limit_must_be_positive` | `repository::tests::a_limit_of_zero_is_refused` | done |
| `test_the_cursor_goes_either_way` | `repository::tests::a_filter_keeps_what_it_is_given` | done |
| `test_it_chains` | `repository::tests::a_filter_keeps_what_it_is_given` | done |
| `test_it_carries_the_counts_an_operations_page_needs` | `repository::tests::a_summary_shows_as_java_s_record`, `jdbc::tests::summary_by_task_name` (five databases) | done |

## Python `unit/test_scheduler_loop.py` (13)

| test | Rust | status |
| --- | --- | --- |
| `test_a_shutdown_while_it_is_napping_ends_it_at_once` | `scheduler::tests::a_shutdown_while_it_is_napping_ends_it_at_once` | done |
| `test_a_shutdown_mid_body_ends_it_at_once` | `scheduler::tests::a_shutdown_mid_body_ends_it_at_once` | done |
| `test_it_does_not_run_the_body_again_after_being_stopped` | `scheduler::tests::it_does_not_run_the_body_again_after_being_stopped` | done |
| `test_a_shutdown_mid_body_needs_no_signal_at_all` | `scheduler::tests::a_shutdown_mid_body_needs_no_signal_at_all` | done |
| `test_only_a_thread_already_asleep_depends_on_the_signal` | `scheduler::tests::only_a_loop_already_asleep_depends_on_the_signal` | done |
| `test_a_body_that_raises_does_not_end_the_loop` | `scheduler::tests::a_body_that_fails_does_not_end_the_loop` | done |
| `test_and_it_is_reported` | `scheduler::tests::and_it_is_reported` | done |
| `test_even_a_base_exception_does_not_end_it` | `scheduler::tests::even_a_panic_does_not_end_it` | done |
| `test_a_paused_loop_does_not_run_the_body` | `scheduler::tests::a_paused_loop_does_not_run_the_body` | done |
| `test_and_resumes` | `scheduler::tests::and_resumes` | done |
| `test_a_paused_loop_still_stops` | `scheduler::tests::a_paused_loop_still_stops` | done |
| `test_it_swallows_and_reports` | `scheduler::tests::run_and_log_errors_swallows_and_reports` | done |
| `test_a_clean_run_reports_nothing` | `scheduler::tests::a_clean_run_reports_nothing` | done |

## Python `unit/test_schedules.py` (21)

| test | Rust | status |
| --- | --- | --- |
| `test_next_is_the_delay_after_completion` | `fixed_delay::the_next_run_is_the_delay_after_the_last_one_ended` | done |
| `test_the_first_run_is_now_not_now_plus_the_delay` | `fixed_delay::the_first_run_is_now_not_now_plus_the_delay` | done |
| `test_the_convenience_constructors_agree` | `fixed_delay::the_constructors_agree` | done |
| `test_a_non_positive_delay_is_refused` | `fixed_delay::a_zero_delay_is_refused_by_every_constructor` | done |
| `test_it_is_not_deterministic` | `fixed_delay::it_is_not_deterministic` | done |
| `test_equality_and_hashing` | `fixed_delay::equal_when_the_delays_are` | done |
| `test_empty_times_are_refused` | `daily::should_not_allow_empty_times` | done |
| `test_a_null_zone_is_refused` | - | n/a - no null in Rust: the zone is a required `ZoneId` |
| `test_next_date` | `daily::should_generate_next_date_correctly` | done |
| `test_times_are_sorted_however_they_were_given` | `daily::should_generate_next_date_correctly` (its last case) | done |
| `test_during_standard_time` | `daily::should_generate_next_date_correctly_during_standard_time` | done |
| `test_during_daylight_saving_time` | `daily::should_generate_next_date_correctly_during_daylight_saving_time` | done |
| `test_it_is_deterministic` | `daily::it_is_deterministic` | done |
| `test_equality_ignores_the_order_times_were_given_in` | `daily::equal_when_the_times_and_the_zone_are` | done |
| `test_it_reports_disabled_and_refuses_everything_else` | `disabled::it_reports_disabled_and_refuses_everything_else` | done |
| `test_recognised` | `schedules::schedules_are_recognised` | done |
| `test_the_dash_parses_to_a_disabled_schedule` | `schedules::schedules_are_recognised` | done |
| `test_unrecognised` | `schedules::strings_that_are_no_schedule_are_refused_with_the_examples` | done |
| `test_an_unknown_zone_is_refused` | `schedules::a_zone_that_does_not_exist_is_the_zone_error_not_unrecognizable` | done |
| `test_never_is_the_shared_far_future_sentinel` | `schedule::never_is_the_far_future_sentinel` | done |
| `test_the_initial_time_of_a_non_fixed_delay_schedule_comes_from_a_simulated_success` | `schedule::the_initial_time_of_a_schedule_comes_from_a_simulated_success` | done |

## Python `unit/test_serializer.py` (24)

| test | Rust | status |
| --- | --- | --- |
| `test_json_serializer_is_a_serializer` | `serializer::tests::data_round_trips` (through `&dyn Serializer`) | done |
| `test_none_survives_both_ways` | `serializer::tests::null_data_is_stored_as_null`, `serializer::tests::null_reads_back_as_unit_or_none_and_is_refused_by_other_types` | done |
| `test_repr` | `serializer::tests::it_names_itself` | done |
| `test_the_plain_json_types` | `serializer::tests::the_plain_json_types_round_trip` | done |
| `test_an_instant` | `serializer::tests::an_instant_round_trips` | done |
| `test_a_decimal_goes_as_a_string` | - | n/a - Rust's standard library has no decimal type; a decimal crate's own serde form decides (rust_decimal writes a string) |
| `test_a_uuid` | - | n/a - the uuid crate's own serde form decides (a string) |
| `test_the_bytes_are_stable` | `serializer::tests::data_round_trips` (compact, keys sorted) | done |
| `test_something_it_cannot_encode_says_so` | `serializer::tests::data_serde_cannot_write_is_refused` | done |
| `test_bytes_that_are_not_json_say_so` | `serializer::tests::bytes_that_are_not_json_are_refused` | done |
| `test_a_cron_schedule` | `task::schedule::stored::tests::a_cron_schedule_round_trips` | done |
| `test_a_cron_schedule_keeps_its_style_and_zone` | `task::schedule::stored::tests::a_cron_schedule_keeps_its_style_and_zone` | done |
| `test_daily` | `task::schedule::stored::tests::a_daily_schedule_round_trips` | done |
| `test_daily_with_several_times` | `task::schedule::stored::tests::a_daily_schedule_with_several_times_keeps_them_all` | done |
| `test_fixed_delay` | `task::schedule::stored::tests::a_fixed_delay_round_trips` | done |
| `test_the_tagged_shape_is_the_one_java_writes` | `task::schedule::stored::tests::the_tagged_shapes_are_the_ones_java_writes` | done |
| `test_fixed_delay_goes_as_milliseconds` | `task::schedule::stored::tests::a_fixed_delay_goes_as_milliseconds` | done |
| `test_plain_schedule_and_data` | `helper::schedule_and_data_tests::it_is_kept_with_any_shipped_schedule_and_its_data` | done |
| `test_plain_schedule_and_data_without_data` | `helper::schedule_and_data_tests::its_stored_shape_and_no_data_as_null` | done |
| `test_a_persistent_cron_schedule` | `task::schedule::persistent_cron::tests::it_is_stored_with_java_s_field_names_and_read_back` | done |
| `test_a_dataclass_comes_back_as_itself` | `serializer::tests::data_round_trips` | done |
| `test_without_a_data_class_it_stays_a_dict` | `serializer::tests::data_can_stay_plain_json` (as `serde_json::Value`) | done |
| `test_a_data_class_the_json_does_not_fit_says_so` | `serializer::tests::data_of_the_wrong_shape_is_refused` | done |
| `test_a_data_class_that_json_already_satisfies_is_left_alone` | - (Python objects; Rust always reads into the declared type) | n/a |

## Python `unit/test_state.py` (22)

| test | Rust | status |
| --- | --- | --- |
| `test_it_starts_stopped_and_unpaused` | `state::tests::it_starts_neither_started_nor_paused_nor_stopping` | done |
| `test_it_can_be_started_paused_and_shut_down` | `state::tests::each_flag_is_set_on_its_own` | done |
| `test_pausing_says_so_once` | `state::tests::pausing_and_resuming_is_logged_once_per_change` | done |
| `test_resuming_says_so_too` | `state::tests::pausing_and_resuming_is_logged_once_per_change` | done |
| `test_a_fresh_one_is_not_stale` | `heartbeat::tests::happy` | done |
| `test_one_missed_beat_within_the_grace_period_is_not_stale` | `heartbeat::tests::not_stale_until_tolerance_passed`, `heartbeat::tests::stale_one_millisecond_past_the_tolerance` | done |
| `test_past_the_grace_period_it_is_stale` | `heartbeat::tests::stale_one_millisecond_past_the_tolerance` | done |
| `test_the_grace_period_is_capped` | `heartbeat::tests::the_tolerance_is_at_most_ten_seconds` | done |
| `test_a_single_failure_makes_it_stale_immediately` | `heartbeat::tests::success_resets_failing`, `heartbeat::tests::a_failure_after_successes_counts_from_one` | done |
| `test_a_success_clears_the_failures` | `heartbeat::tests::success_resets_failing` | done |
| `test_fraction_dead_reaches_one_at_the_dead_threshold` | `heartbeat::tests::fraction_dead_reaches_one_at_the_dead_threshold` | done |
| `test_describe_names_the_counters` | `heartbeat::tests::it_describes_itself_as_java_s_does` | done |
| `test_it_times_the_run` | `executor::tests::a_running_execution_knows_how_long_it_has_run_and_its_heartbeats` | done |
| `test_it_exposes_the_execution_and_its_instance` | `executor::tests::a_running_execution_knows_how_long_it_has_run_and_its_heartbeats` | done |
| `test_heartbeats_reach_the_state` | `executor::tests::a_running_execution_knows_how_long_it_has_run_and_its_heartbeats` | done |
| `test_remove_and_stop_are_the_same_thing` | `operations::tests::removing_deletes_the_execution` | done (layer 3) |
| `test_a_successful_reschedule_resets_the_failure_count` | `operations::tests::a_success_records_the_success_and_zeroes_the_failures` | done (layer 3) |
| `test_a_failed_reschedule_increments_it` | `operations::tests::a_failure_records_the_failure_and_counts_it` | done (layer 3) |
| `test_new_data_is_carried_through` | `operations::tests::new_data_is_serialized` | done (layer 3) |
| `test_no_new_data_means_the_column_is_left_alone` | `operations::tests::a_success_records_the_success_and_zeroes_the_failures` | done (layer 3) - the update it writes sets no data |
| `test_rescheduling_hints_that_new_work_exists` | `operations::tests::a_success_records_the_success_and_zeroes_the_failures`, `operations::tests::replacing_fixes_the_time_from_the_clock_and_serializes_the_data` | done (layer 3) |
| `test_removing_and_scheduling_new_replaces_the_row` | `operations::tests::replacing_fixes_the_time_from_the_clock_and_serializes_the_data` | done (layer 3) - one replace, never a remove |

## Python `unit/test_task_instance.py` (26)

| test | Rust | status |
| --- | --- | --- |
| `test_the_three_constructors` | `instance::tests::the_constructors` | done |
| `test_task_and_instance` | `instance::tests::task_and_instance` | done |
| `test_the_default_priority_is_medium` | `instance::tests::the_default_priority_is_medium` | done |
| `test_equality_covers_name_id_and_priority` | `instance::tests::equality_covers_name_id_and_priority` | done |
| `test_equality_ignores_the_data` | `instance::tests::equality_ignores_the_data` | done |
| `test_hashing_matches_equality` | `instance::tests::hashing_matches_equality` | done |
| `test_the_data_supplier_is_not_called_until_the_data_is_read` | - (an instance holds its data; an `Execution` keeps the stored bytes, so only a run deserializes) | n/a |
| `test_passing_both_data_and_a_supplier_is_refused` | - (no supplier) | n/a |
| `test_repr_names_the_parts` | `instance::tests::it_reads_as_java_writes_it` | done |
| `test_to_id` | `instance::tests::it_is_its_own_instance_id` | done |
| `test_it_builds_with_data_and_priority` | `instance::tests::the_builder_builds_with_data_and_priority` | done |
| `test_a_supplier_can_be_given_instead` | - (no supplier) | n/a |
| `test_scheduled_to_fixes_the_time` | `instance::tests::scheduled_to_fixes_the_time` | done |
| `test_scheduled_according_to_data_reads_the_schedule_off_the_data` | `instance::tests::scheduled_according_to_data_reads_the_schedule_off_the_data` | done |
| `test_scheduled_according_to_data_refuses_data_that_has_no_schedule` | doc test on `TaskInstanceBuilder::scheduled_according_to_data`: does not compile (E0277) | done |
| `test_of_builds_a_plain_one` | `helper::schedule_and_data_tests::of_builds_a_plain_one` | done |
| `test_a_schedule_with_no_data` | `helper::schedule_and_data_tests::a_schedule_with_no_data` | done |
| `test_equality_and_repr` | `helper::schedule_and_data_tests::equality_and_how_it_reads` | done |
| `test_it_takes_a_fixed_instant` | `schedulable::tests::it_takes_a_fixed_instant` | done |
| `test_it_takes_a_function_of_now` | `schedulable::tests::it_takes_a_function_of_now` | done |
| `test_it_forwards_the_name_and_id` | `schedulable::tests::it_forwards_the_name_and_id` | done |
| `test_with_data` | `descriptor::tests::it_builds_instances_of_its_task_with_its_data_type` (the deprecated descriptors are not ported) | done |
| `test_without_data` | `descriptor::tests::a_task_without_data` | done |
| `test_they_are_task_descriptors` | - (deprecated in Java, not ported) | n/a |
| `test_it_holds_a_failure` | `execution::tests::a_failed_run_holds_its_failure` | done |
| `test_the_cause_is_optional` | `execution::tests::a_failed_run_holds_its_failure` | done |

## Python `unit/test_tasks.py` (39)

| test | Rust | status |
| --- | --- | --- |
| `test_it_removes_itself_when_it_completes` | `helper::tests::a_one_time_task_removes_itself_when_it_completes` | done |
| `test_its_default_priority_is_medium` | `helper::tests::a_one_time_task_s_default_priority_is_medium` | done |
| `test_it_retries_after_five_minutes_by_default` | `helper::tests::a_one_time_task_retries_after_five_minutes_by_default` | done |
| `test_it_revives_a_dead_execution_by_default` | `helper::tests::a_one_time_task_revives_a_dead_execution_by_default` | done |
| `test_its_schedulable_instance_runs_now` | `helper::tests::a_one_time_task_s_schedulable_instance_runs_when_scheduled` | done |
| `test_the_handlers_can_be_replaced` | `helper::tests::a_one_time_task_s_handlers_can_be_replaced` | done |
| `test_it_reschedules_itself_when_it_completes` | `helper::tests::a_recurring_task_reschedules_itself_when_it_completes` | done |
| `test_its_single_instance_is_called_recurring` | `helper::tests::a_recurring_task_s_single_instance_is_called_recurring` | done |
| `test_its_default_priority_is_high` | `helper::tests::a_recurring_task_s_default_priority_is_high` | done |
| `test_a_failure_leaves_the_schedule_alone` | `helper::tests::a_recurring_task_s_failure_leaves_the_schedule_alone` | done |
| `test_it_schedules_itself_on_startup` | `client::tests::a_recurring_task_schedules_itself_on_startup` (five databases) | done |
| `test_initial_data_reaches_the_scheduled_instance` | `client::tests::initial_data_reaches_the_scheduled_instance` (five databases) | done |
| `test_the_single_instance_has_a_name` | `helper::tests::a_recurring_task_s_single_instance_is_called_recurring` | done |
| `test_do_not_schedule_on_startup_does_exactly_that` | `client::tests::do_not_schedule_on_startup_does_exactly_that` (five databases) | done |
| `test_execute_stateful_carries_data_to_the_next_run` | `helper::tests::execute_stateful_carries_data_to_the_next_run` | done |
| `test_the_handler_decides_what_happens_next` | `helper::tests::a_custom_task_s_body_decides_what_happens_next` | done |
| `test_its_default_execution_time_can_be_set` | `helper::tests::a_custom_task_s_default_execution_time_can_be_set` | done |
| `test_it_can_schedule_one_execution_on_startup` | `client::tests::a_custom_task_can_schedule_one_execution_on_startup` (five databases) | done |
| `test_schedule_on_startup_can_take_a_schedule` | `client::tests::schedule_on_startup_can_take_a_schedule` (five databases) | done |
| `test_nothing_happens_on_startup_when_none_was_asked_for` | `client::tests::nothing_happens_on_startup_when_none_was_asked_for` (five databases) | done |
| `test_a_task_makes_instances_of_itself` | `helper::tests::a_task_makes_instances_of_itself` | done |
| `test_an_instance_inherits_the_task_default_priority` | `helper::tests::an_instance_inherits_the_task_s_default_priority_and_can_set_its_own` | done |
| `test_a_priority_can_be_set_per_instance` | `helper::tests::an_instance_inherits_the_task_s_default_priority_and_can_set_its_own` | done |
| `test_a_blank_name_is_refused` | - | n/a - Java takes any name, and so does this port (DECISIONS-TO-REVIEW, layer 4) |
| `test_two_tasks_are_equal_when_they_have_the_same_name` | - | n/a - Java compares tasks by identity; a Rust task has no equality, the scheduler will find tasks by name |
| `test_it_reschedules_by_the_schedule_in_its_data` | `helper::tests::it_reschedules_by_the_schedule_in_its_data` | done |
| `test_execute_stateful_reschedules_by_the_new_data_s_schedule` | `helper::tests::execute_stateful_reschedules_by_the_new_data_s_schedule` | done |
| `test_it_cannot_be_instantiated_without_data` | doc test on `RecurringTaskWithPersistentSchedule`: `instance(id)` does not compile (E0599) | done |
| `test_its_schedulable_instance_starts_at_the_data_s_first_time` | `helper::tests::its_schedulable_instance_starts_at_the_data_s_first_time` | done |
| `test_a_failure_also_goes_by_the_data_s_schedule` | `helper::tests::a_failure_also_goes_by_the_data_s_schedule` | done |
| `test_its_default_priority_matches_a_recurring_task` | `helper::tests::its_default_priority_matches_a_recurring_task` | done |
| `test_it_defaults_to_the_shipped_schedule_type` | - | n/a - the data type is the type parameter, always given; the compiler refuses a missing one |
| `test_a_custom_schedule_type_is_kept` | `helper::tests::execute_stateful_reschedules_by_the_new_data_s_schedule` (the type parameter is the data type) | done |
| `test_data_that_lost_its_type_says_what_to_do` | `helper::tests::stored_data_that_does_not_read_is_an_error_and_no_statement` | done |
| `test_data_that_is_not_a_schedule_is_refused` | doc test on `RecurringTaskWithPersistentScheduleBuilder`: data without a schedule does not compile (E0277) | done |
| `test_a_task_can_be_declared_from_a_descriptor` | `helper::tests::a_task_can_be_declared_from_a_descriptor` | done |
| `test_the_data_class_reaches_the_task` | `helper::tests::a_task_can_be_declared_from_a_descriptor` (the body reads the descriptor's data type) | done |
| `test_a_descriptor_builds_instances_and_ids` | `descriptor::tests::it_builds_instances_of_its_task_with_its_data_type`, `it_makes_instance_ids` | done |
| `test_it_is_a_has_task_name` | `descriptor::tests::a_descriptor_names_the_task` | done |

## Python `unit/test_time_kept_as_given.py` (6)

| test | Rust | status |
| --- | --- | --- |
| `test_the_system_clock_is_utc_with_no_zone_attached` | `clock::the_system_clock_reads_whole_microseconds` (UTC by its type, `DateTime<Utc>`) | done |
| `test_a_settable_clock_keeps_what_it_is_given` | `clock::a_settable_clock_moves_only_when_told` | done |
| `test_task_data_writes_a_time_as_it_is` | `serializer::tests::a_time_in_task_data_is_written_as_it_is` | done |
| `test_a_daily_schedule_answers_in_the_kind_it_was_asked_in` | - | n/a - Python has naive and aware datetimes; Rust's `Instant` is one kind |
| `test_no_conversion_in_the_persistence_path` | `jdbc::tests::the_session_time_zone_moves_no_instant` (four databases; SQLite has no session zone): Python scans its sources; here the type is UTC and the round trips are run | done |
| `test_the_allow_list_is_still_true` | - | n/a - the allow-list of Python's source scan |

## Rust only (layer 1)

| test | what it holds | status |
| --- | --- | --- |
| `tests/cron_oracle.rs` (6 suites) | 131,914 answers Java's cron-utils gave, replayed; any difference outside the written-down ones fails (PORTING.md "Cron") | done |
| `cron::` per-style rule tests (30) | fields, day numbering and names, steps, ranges, specials, `L-n`, `a \|\| b` and `a\|b`, nicknames, years, refusals, clock changes; every expected time checked against Java | done |
| `zone::` (7), `java_fmt::` (3), `error::` (2), `schedule::` (3) | zone ids and clock-change rules as Java's `ZoneId`; Java's text for durations and times; error texts | done |

## Rust only (layer 2)

| test | what it holds | status |
| --- | --- | --- |
| `instance::tests` (6 more) | other data keeps the key; the builder takes the priority before or after the data; no data gives the default; data without a default; a disabled schedule in the data gives no time | done |
| doc test on `TaskInstanceBuilder` | building without data, for data that has no default, does not compile (E0599) | done |
| `execution::tests` (8 more) | other columns don't count for equality; a new execution; picking moves the version on and keeps the rest; Java's text; success and failure; zero duration when the clock went backwards; Java's simulated success | done |
| `schedulable::tests` (4 more) | a time is a next execution time; an error working out the time comes through; fixing the time asks the clock once; a settled instance's equality and text | done |
| `descriptor::tests` (2 more), `reschedule::tests` (4), `helper::schedule_and_data_tests` (1 more), `task::tests` (3) | descriptors name the task and make ids; reschedule updates change only what they are told, can clear data, reset failures; a schedule kept in data is a schedule; priorities, names and ids | done |

## Rust only (layer 3)

| test | what it holds | status |
| --- | --- | --- |
| `operations::tests` (12) | removing; a success records the success and zeroes the failures; a failure records it and counts one more; the empty columns stay empty; new data is serialized, null data clears the column; the data is read only when asked; replacing fixes the time from the clock once and serializes the data; a time that cannot be worked out replaces nothing; a failing statement comes back and nothing is hinted; the count stops at `i32::MAX`; its text | done |
| `handler::tests` (16 more) | clearing data on reschedule; a disabled schedule gives an error and no statement; Java's text for `OnCompleteReschedule`; backoff rounds half up to the millisecond; a backoff past the latest time is an error; a doubling backoff; the listener is not told when the final handler fails; the failure count cannot overflow; the policy's text; reviving and cancelling log as Java does; data that does not read is an error and no statement (twice); a repository error comes back from every handler | done |
| doc test on `handler_fn` | a closure as a final handler compiles and builds | done |
| `serializer::tests` (8) | round trip, null as NULL both ways, refusals with their messages, plain JSON | done |
| `event::tests` (3) | each listener is told; one that panics doesn't stop the rest; a listener need not override anything | done |

## Rust only (layer 4)

| test | what it holds | status |
| --- | --- | --- |
| `helper::tests` (16 more) | a recurring task revives a dead execution and its handlers can be replaced; its instances start at the schedule's first time, at the task's priority; it takes its schedule as a value, an `Arc` or what parsing gives; Java's text for each task; a custom task's handlers; the body sees the execution; a failing body's error comes back; errors convert with `?`; a blocking body runs on a blocking thread, its error and its panic come through; the blocking and stateful forms of every builder; a shared task is a task; any type can be a task; ids line up | done |
| `persistent_cron::tests` (8) | the pattern in its zone; the machine's zone by default; data; a bad pattern refused when made and when read from a row; Java's text; stored with Java's field names and read back; equality | done |
| doc test on `Tasks` | a recurring and a one-time task, as a user writes them | done |

## Rust only (layer 5)

| test | what it holds | status |
| --- | --- | --- |
| `stored::tests` (11 more) | a fixed delay that is not whole milliseconds is refused, not changed; a `Box<dyn Schedule>` writes and reads any of the three (and what parsing gives); a schedule that cannot be kept says so; a disabled cron pattern is kept; a concrete type reads only its own kind; a missing or unknown tag is refused; a stored schedule that does not hold (bad pattern, zone, style, zero delay, no times, bad time) is refused when read; `HH:MM` reads; a fraction of a second is kept; unknown fields are ignored; the bytes on disk | done |
| `serializer::tests` (6 more) | the fallback serializer: writes with the first; reads what the first cannot, and logs it; reads an old shape of the data; when both fail, the fallback's error stands; fallbacks chain; a plain serializer has none, and the pair's text | done |
| `helper::schedule_and_data_tests` (1 more), `helper::tests` (1 more) | data that cannot be cloned still schedules by its schedule; a persistent task keeps any shipped schedule in its data, and runs | done |

## Rust only (layer 6)

The `jdbc::tests::` cases run on the five databases: PostgreSQL 17, MySQL 8.4, MySQL 26.7,
MariaDB 11.8 and SQLite 3.54 (a file in the temporary folder), each on a table of its own (`cargo test -p db-scheduler`, Docker running; `DB_SCHEDULER_CASE=<name>` runs one).

| test | what it holds | status |
| --- | --- | --- |
| `jdbc::tests::` (19 of the port's own) | microseconds kept and compared; ekbatan-rs's `TIMESTAMP(6)` columns work too; autodetection on each server; a priority outside SMALLINT refused, its limits kept; `picked_by` cut to 50 characters; a table name that is not an identifier refused; four schedulers racing (fetch then pick, and lock-and-fetch, both PostgreSQL forms at once) claim each execution exactly once; a batch past one statement written whole or not at all; a reschedule releases the claim and can clear data and failures, and leaves unnamed columns alone; `replace` writes the new priority; `get_execution` finds an unknown task's row without remembering the name; `remove_executions` counts; lock-and-fetch per database; a heartbeat finds its row though nothing changes (found rows), is refused once the execution moved on, and is retried then given up, with Java's logs; the pool replaces a connection the server closed; executions sharing a time page by id, forwards and backwards | done |
| `jdbc::data_source::tests` (5) | a URL of another database refused, the password never shown; a pool with no room refused; no connection opened until asked for; a connection that cannot be opened fails at once, not after a time-out, without the password; the database names | done |
| `jdbc::sql::tests` (3), `jdbc::schema::tests` (4) | PostgreSQL's numbered placeholders; table names; values kept in order; each database's table, Java's statements without the comments, another name renames the table and its indexes, a name that is not an identifier refused | done |
| `jdbc::customization::tests` (7 more), `jdbc::query_builder::tests` (3 more), `jdbc::execution_update::tests` (3) | each database's lock-and-fetch, names, due query, lock placement and version detection; the values follow the conditions, the unresolved filter, the paging conditions; only the columns set are written, in Java's order, no count written as 0 | done |
| `repository::tests` (7 more), `error::tests` (1 more) | the filter's parts, a limit of zero refused, an execution's position, the summary's text; the cursor's Java form, round trips (before 1970, line breaks, any id) and refusals; an execution error keeps its version | done |
| `event::tests` (2 more) | scheduler events reach every listener past one that panics; the event types show as Java's constants | done |

## Rust only (layer 7)

| test | what it holds | status |
| --- | --- | --- |
| `resolver::tests` (3 more) | two tasks with one name refused; an age counted in whole milliseconds must exceed the limit; its text lists the known and the unresolved | done |
| `any_task::tests` (2) | a type-erased task keeps its name and default priority; a shared task and tasks of different data types sit side by side | done |

## Rust only (layer 9)

The `poll::tests::` cases run on the five databases, each on a table of its own (Java tests the
poll strategies only through the scheduler, in layers 10 and 12).

| test | what it holds | status |
| --- | --- | --- |
| `poll::tests::` (15 database cases; 5 also stand for ekbatan-py rows above) | a fetch runs what is due and leaves the rest; skips what another scheduler picked first (ALREADY_PICKED); a newer fetch leaves the older one's queued executions behind (STALE); asks for the next fetch when few are left, and not when it got less than it asked for; a stopping scheduler skips what it fetched; lock-and-fetch runs what is due (MariaDB and SQLite refuse it), claims only the room left, says nothing when nothing is due, asks for more when the database had more; a failing statement comes back from the poll; a recurring task moves to its next time, a failed run is retried later, data reaches the task, an unknown task's row is left alone | done |
| `poll::tests` (2 more) | limits are whole numbers rounded down; the polling types show as Java's constants | done |
| `executor::tests` (7 more) | the failure handler sees why the run failed; an interceptor can fail the run; a completion handler for another data type is a completion error; the data reaches the body, and data of the wrong type fails the run; a stop that took longer than a long wait says so; a panic is described whatever it carried | done |
| `event::tests` (1 more), `logging::tests` (1 more) | the candidate event types show as Java's constants; the logger says how it was made | done |

## Rust only (layer 11)

| test | what it holds | status |
| --- | --- | --- |
| `stats::tests` (1 more), `stats::adapter::tests` (2 more) | the stats events show as Java's constants; the adapter counts none of the other callbacks, and is heard among other listeners | done |
| `stats::open_telemetry::tests` (10) | Java's `MicrometerStatsRegistry`, on OpenTelemetry: the expected tasks at zero from the start; a run that worked, and one that failed, counted with how long it took and when it ended; a task not expected, from its first run; the gauges show the last run, the counters and histogram add up; the histogram takes whole milliseconds as Java's timer does, the gauge every nanosecond; the scheduler's events count nothing; 4,000 runs on eight threads all counted; Java's names and descriptions; the gauges outlive the registry | done |
| `scheduler::tests` (3) | the registry counts after the listeners given to the builder and before those registered on the built scheduler, as in Java's one list; the resolver's unknown task reaches the registry and every listener, those registered after the build too (a layer 10 fix); without a registry the adapter is there and counts nothing | done |
| `scheduler::tests::cases::` (2 database cases) | a stats registry on a real scheduler hears its loops (a heartbeat only while a run runs, as in Java), what became of each fetched execution, each run as it ended and the resolver's unknown task; the OpenTelemetry registry reports each task's runs from a real scheduler | done |

## Rust only (layer 12)

| test | what it holds | status |
| --- | --- | --- |
| `executor::tests` (7) | the manual scheduler's executor holds the work until it is run, then runs it in order, each callback before the next piece; in the task that runs it; a piece that panics is logged and the next one runs; work handed over while it runs is run in the same call; it takes work after a stop, as Java's; an executor that runs tasks holds nothing, and refuses work after a stop; it needs a thread | done |
| `testhelper::tests` (9) | without a database: the clock starts where Java's does unless one is given; ticking and setting it move the clock the scheduler runs on; the heartbeat limit is Java's, the interval the one given; building writes neither the configuration line nor the pool warning (the real builder writes both); its own start marks it started, the scheduler's start is refused; stopping waits for nothing; without a customization it asks the database; a failing poll or dead-execution check is returned; it shows its time | done |
| `testhelper::tests::` (10 database cases) | the poll is reported after its runs, as in Java, and the builder's listeners and stats registry hear the runs; fetching picks each execution at its turn, lock-and-fetch picks them all before running any (not on MariaDB or SQLite); a poll fetches three times the threads; priority orders the runs when enabled; an interceptor wraps each run; the serializer given writes and reads the data; unresolved rows go after the time given; a failed run is logged at DEBUG with its chain; after a stop, fetched executions are skipped, as in Java | done |
