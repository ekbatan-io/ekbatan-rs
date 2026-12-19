CREATE TABLE items (
    id         UUID          PRIMARY KEY,
    version    BIGINT        NOT NULL,
    state      VARCHAR(24)   NOT NULL,
    sku        VARCHAR(16)   NOT NULL,
    title      VARCHAR(255)  NOT NULL,
    note       VARCHAR(255),
    label      TEXT          NOT NULL,
    price      DECIMAL(19,4) NOT NULL,
    created_at TIMESTAMP     NOT NULL,
    due_at     TIMESTAMP,
    local_at   TIMESTAMP     NOT NULL,
    payload    JSONB         NOT NULL,
    details    JSONB,
    parent_id  UUID
);
