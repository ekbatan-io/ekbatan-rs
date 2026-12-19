CREATE TABLE people (
    id        UUID PRIMARY KEY,
    name      VARCHAR(50) NOT NULL,
    nick      VARCHAR(50),
    owner_id  UUID,
    legacy_id VARCHAR(36),
    note      TEXT,
    created   TIMESTAMP NOT NULL,
    seen      TIMESTAMPTZ
);
CREATE TABLE pets (
    id   UUID PRIMARY KEY,
    name VARCHAR(50) NOT NULL,
    note TEXT
);
