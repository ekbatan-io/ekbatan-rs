-- SQLite has one schema per file, so the event log's tables live in the app's own file, where
-- they commit with the app's rows. The framework's SQL names them `eventlog.events` and
-- `eventlog.event_notifications`, as on the other databases; Ekbatan's SQLite connection sends
-- those names as `events` and `event_notifications`.
--
-- Types, as Ekbatan writes them on SQLite: a UUID as its 36 characters, a time as UTC text
-- (`2026-12-13 10:15:30.123456`), JSON as text (TEXT keeps it exactly as written), a boolean as
-- 0 or 1.
CREATE TABLE events (
    id              CHAR(36)     NOT NULL PRIMARY KEY,
    namespace       VARCHAR(255) NOT NULL,
    action_id       CHAR(36)     NOT NULL,
    action_name     VARCHAR(255) NOT NULL,
    action_params   TEXT         NOT NULL,
    started_date    TIMESTAMP    NOT NULL,
    completion_date TIMESTAMP    NOT NULL,
    model_id        VARCHAR(255),
    model_type      VARCHAR(255),
    event_type      VARCHAR(255),
    payload         TEXT,
    event_date      TIMESTAMP    NOT NULL,
    delivered       BOOLEAN      NOT NULL
);

CREATE INDEX idx_events_action_id ON events(action_id);

CREATE INDEX events_undelivered
    ON events (event_type, event_date)
    WHERE delivered = FALSE;

CREATE TABLE event_notifications (
    id              CHAR(36)     NOT NULL PRIMARY KEY,
    event_id        CHAR(36)     NOT NULL,
    handler_name    VARCHAR(255) NOT NULL,
    namespace       VARCHAR(255) NOT NULL,
    action_id       CHAR(36)     NOT NULL,
    action_name     VARCHAR(255) NOT NULL,
    action_params   TEXT         NOT NULL,
    started_date    TIMESTAMP    NOT NULL,
    completion_date TIMESTAMP    NOT NULL,
    model_id        VARCHAR(255),
    model_type      VARCHAR(255),
    event_type      VARCHAR(255) NOT NULL,
    payload         TEXT,
    event_date      TIMESTAMP    NOT NULL,
    state           VARCHAR(24)  NOT NULL,
    attempts        INT          NOT NULL DEFAULT 0,
    next_retry_at   TIMESTAMP    NOT NULL,
    created_date    TIMESTAMP    NOT NULL,
    updated_date    TIMESTAMP    NOT NULL,
    UNIQUE (event_id, handler_name)
);

CREATE INDEX event_notifications_due
    ON event_notifications (next_retry_at)
    WHERE state IN ('PENDING', 'FAILED');
