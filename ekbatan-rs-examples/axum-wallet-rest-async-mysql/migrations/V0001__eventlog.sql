-- action_params and payload are text that must be valid JSON, not MySQL's JSON type, which keeps
-- every number with a fraction as a double: 120.50 would come back as 120.5, and Debezium would
-- send 12345678.91 as 12345678.9100000001490116119384765625. Text keeps the JSON as Ekbatan
-- wrote it; utf8mb4 keeps any text, as the JSON type did. MariaDB's own JSON is this same column.
CREATE TABLE wallet_eventlog.events (
    id              CHAR(36)     CHARACTER SET ascii NOT NULL,
    namespace       VARCHAR(255) NOT NULL,
    action_id       CHAR(36)     CHARACTER SET ascii NOT NULL,
    action_name     VARCHAR(255) NOT NULL,
    action_params   LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(action_params)),
    started_date    DATETIME(6)  NOT NULL,
    completion_date DATETIME(6)  NOT NULL,
    model_id        VARCHAR(255),
    model_type      VARCHAR(255),
    event_type      VARCHAR(255),
    payload         LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin CHECK (JSON_VALID(payload)),
    event_date      DATETIME(6)  NOT NULL,
    delivered       BOOLEAN      NOT NULL,
    PRIMARY KEY (id)
);

CREATE INDEX idx_events_action_id ON wallet_eventlog.events(action_id);

-- No `WHERE delivered = FALSE` partial index — MySQL doesn't support partial indexes.
-- The polling query filters on `delivered = FALSE` at the predicate level; the small
-- selectivity loss on the index is acceptable in practice.
CREATE INDEX events_pending_fanout ON wallet_eventlog.events (delivered, event_type, event_date);

CREATE TABLE wallet_eventlog.event_notifications (
    id              CHAR(36)     CHARACTER SET ascii NOT NULL,
    event_id        CHAR(36)     CHARACTER SET ascii NOT NULL,
    handler_name    VARCHAR(255) NOT NULL,
    namespace       VARCHAR(255) NOT NULL,
    action_id       CHAR(36)     CHARACTER SET ascii NOT NULL,
    action_name     VARCHAR(255) NOT NULL,
    action_params   LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(action_params)),
    started_date    DATETIME(6)  NOT NULL,
    completion_date DATETIME(6)  NOT NULL,
    model_id        VARCHAR(255),
    model_type      VARCHAR(255),
    event_type      VARCHAR(255) NOT NULL,
    payload         LONGTEXT     CHARACTER SET utf8mb4 COLLATE utf8mb4_bin CHECK (JSON_VALID(payload)),
    event_date      DATETIME(6)  NOT NULL,
    state           VARCHAR(24)  NOT NULL,
    attempts        INT          NOT NULL DEFAULT 0,
    next_retry_at   DATETIME(6)  NOT NULL,
    created_date    DATETIME(6)  NOT NULL,
    updated_date    DATETIME(6)  NOT NULL,
    PRIMARY KEY (id),
    UNIQUE (event_id, handler_name)
);

-- `state` first: MySQL and MariaDB have no partial index, so this keeps the handling job's search
-- to the PENDING and FAILED rows instead of walking past every finished one.
CREATE INDEX event_notifications_due ON wallet_eventlog.event_notifications (state, next_retry_at);
