CREATE TABLE people (
    id        CHAR(36) PRIMARY KEY,
    name      VARCHAR(50) NOT NULL,
    nick      VARCHAR(50),
    owner_id  CHAR(36),
    legacy_id VARCHAR(36),
    note      TEXT,
    created   TIMESTAMP NOT NULL
);
CREATE TABLE pets (
    id   CHAR(36) PRIMARY KEY,
    name VARCHAR(50) NOT NULL,
    note TEXT
);
