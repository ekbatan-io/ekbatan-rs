-- db-scheduler's table for MariaDB, with DATETIME(6) times as in db-scheduler's current
-- mariadb_tables.sql: they reach the year 9999, where a TIMESTAMP ends in 2106 (in 2038 before
-- MariaDB 11.5). That is also Ekbatan's rule for every time column on MySQL and MariaDB:
-- DATETIME(6), holding UTC.
create table scheduled_tasks (
    task_name VARCHAR(100) NOT NULL,
    task_instance VARCHAR(100) NOT NULL,
    task_data BLOB,
    execution_time DATETIME(6) NOT NULL,
    picked BOOLEAN NOT NULL,
    picked_by VARCHAR(50),
    last_success DATETIME(6) NULL,
    last_failure DATETIME(6) NULL,
    consecutive_failures INT,
    last_heartbeat DATETIME(6) NULL,
    version BIGINT NOT NULL,
    priority SMALLINT,
    PRIMARY KEY (task_name, task_instance),
    INDEX execution_time_idx (execution_time),
    INDEX last_heartbeat_idx (last_heartbeat),
    INDEX priority_execution_time_idx (priority, execution_time)
);
