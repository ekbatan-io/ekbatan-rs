-- Money is kept as text on SQLite, every digit as written: a DECIMAL column would turn it into
-- a float past 15 digits. COLLATE decimal makes it compare and sort by value ('9.5' < '10');
-- Ekbatan's connections carry that collation.
CREATE TABLE wallets (
    id           CHAR(36)            NOT NULL PRIMARY KEY,
    version      BIGINT              NOT NULL,
    state        VARCHAR(24)         NOT NULL,
    owner_id     CHAR(36)            NOT NULL,
    currency     CHAR(3)             NOT NULL,
    balance      DECIMAL_TEXT(19, 4) NOT NULL COLLATE decimal,
    created_date TIMESTAMP           NOT NULL,
    updated_date TIMESTAMP           NOT NULL
);

CREATE INDEX idx_wallets_owner_id ON wallets(owner_id);
