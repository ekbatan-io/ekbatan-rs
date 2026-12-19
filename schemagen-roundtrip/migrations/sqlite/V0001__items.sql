CREATE TABLE items (
    id         CHAR(36)          PRIMARY KEY,
    version    BIGINT            NOT NULL,
    state      VARCHAR(24)       NOT NULL,
    sku        VARCHAR(16)       NOT NULL,
    title      VARCHAR(255)      NOT NULL,
    note       VARCHAR(255),
    label      TEXT              NOT NULL,
    price      DECIMAL_TEXT(19,4) NOT NULL COLLATE decimal,
    created_at TIMESTAMP         NOT NULL,
    due_at     TIMESTAMP,
    local_at   TIMESTAMP         NOT NULL,
    payload    JSON              NOT NULL,
    details    JSON,
    parent_id  CHAR(36)
);
