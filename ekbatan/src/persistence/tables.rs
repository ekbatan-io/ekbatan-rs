//! The framework's own tables, for its Diesel queries: the event log (`eventlog` is a schema on
//! PostgreSQL, a database of its own on MySQL and MariaDB) and the scheduler's `scheduled_tasks`
//! (db-scheduler's layout).

diesel::table! {
    use diesel::sql_types::*;
    use crate::persistence::{DbJsonSql, DbUuidSql};

    eventlog.events (id) {
        id -> DbUuidSql,
        namespace -> Text,
        action_id -> DbUuidSql,
        action_name -> Text,
        action_params -> DbJsonSql,
        started_date -> Timestamp,
        completion_date -> Timestamp,
        model_id -> Nullable<Text>,
        model_type -> Nullable<Text>,
        event_type -> Nullable<Text>,
        payload -> Nullable<DbJsonSql>,
        event_date -> Timestamp,
        delivered -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use crate::persistence::{DbJsonSql, DbUuidSql};

    eventlog.event_notifications (id) {
        id -> DbUuidSql,
        event_id -> DbUuidSql,
        handler_name -> Text,
        namespace -> Text,
        action_id -> DbUuidSql,
        action_name -> Text,
        action_params -> DbJsonSql,
        started_date -> Timestamp,
        completion_date -> Timestamp,
        model_id -> Nullable<Text>,
        model_type -> Nullable<Text>,
        event_type -> Text,
        payload -> Nullable<DbJsonSql>,
        event_date -> Timestamp,
        state -> Text,
        attempts -> Integer,
        next_retry_at -> Timestamp,
        created_date -> Timestamp,
        updated_date -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use crate::persistence::DbInstantSql;

    scheduled_tasks (task_name, task_instance) {
        task_name -> Text,
        task_instance -> Text,
        task_data -> Nullable<Binary>,
        execution_time -> DbInstantSql,
        picked -> Bool,
        picked_by -> Nullable<Text>,
        last_success -> Nullable<DbInstantSql>,
        last_failure -> Nullable<DbInstantSql>,
        consecutive_failures -> Nullable<Integer>,
        last_heartbeat -> Nullable<DbInstantSql>,
        version -> BigInt,
        priority -> Nullable<SmallInt>,
    }
}
