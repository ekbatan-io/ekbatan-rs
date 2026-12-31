-- Declared types by SQLite's affinity rules, odd names, views, keys, generated columns and
-- foreign keys: what jOOQ's code generator reads, for schemagen to read too.

CREATE TABLE sl_types (
    id CHAR(36) PRIMARY KEY NOT NULL,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    s_tinyint TINYINT,
    s_int8 INT8,
    s_ubig UNSIGNED BIG INT,
    s_mediumint MEDIUMINT,
    s_varchar2 VARCHAR2(10),
    s_nvarchar NVARCHAR(10),
    s_clob CLOB,
    s_float8 FLOAT8,
    s_double DOUBLE PRECISION,
    s_mediumblob MEDIUMBLOB,
    s_none,
    s_money MONEY,
    s_datetime2 DATETIME2,
    s_bool BOOLEAN,
    s_decimal DECIMAL_TEXT(19, 4) COLLATE decimal
);

-- Names Rust can't take as they are (SQLite's names ignore letter case).
CREATE TABLE odd_columns (
    id CHAR(36) PRIMARY KEY NOT NULL,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    "type" TEXT,
    "self" TEXT,
    "crate" TEXT,
    "super" TEXT,
    "final" TEXT,
    "try" TEXT,
    "2fa" TEXT,
    "a b" TEXT,
    "a_b" TEXT,
    "a-b" TEXT,
    "naïve" TEXT,
    "日本" TEXT,
    "😀" TEXT,
    "_" TEXT,
    "odd_columns" TEXT,
    "table" TEXT,
    "star" TEXT,
    "say ""hi""" TEXT
);

CREATE TABLE "type" (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "2fa" (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "Order Items" (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE wallets (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
-- A module named `diesel` would hide the crate from Diesel's derives; `table` gives `TableRecord`, ekbatan's trait's name.
CREATE TABLE diesel (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "table" (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);

-- A view: read like a table.
CREATE VIEW live_wallets AS SELECT id, version, state, note FROM wallets WHERE state <> 'DELETED';

-- Keys other than an id.
CREATE TABLE pk_code (name TEXT NOT NULL, code VARCHAR(8) PRIMARY KEY NOT NULL);
CREATE TABLE pk_pair (a INTEGER NOT NULL, b INTEGER NOT NULL, note TEXT, PRIMARY KEY (a, b));
CREATE TABLE no_pk (note TEXT, n INTEGER);

-- Columns the database fills: generated ones.
CREATE TABLE computed (
    id CHAR(36) PRIMARY KEY NOT NULL,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    qty INTEGER NOT NULL,
    doubled INTEGER GENERATED ALWAYS AS (qty * 2) STORED,
    tripled INTEGER GENERATED ALWAYS AS (qty * 3) VIRTUAL
);

-- Foreign keys: one Diesel can join on; two onto one table, one onto its own table and one of
-- two columns, which it can't.
CREATE TABLE parents (id CHAR(36) PRIMARY KEY NOT NULL, note TEXT);
CREATE TABLE children (id CHAR(36) PRIMARY KEY NOT NULL, parent_id CHAR(36) NOT NULL REFERENCES parents (id), note TEXT);
CREATE TABLE pets (
    id CHAR(36) PRIMARY KEY NOT NULL,
    owner_id CHAR(36) REFERENCES parents (id),
    sitter_id CHAR(36) REFERENCES parents (id)
);
CREATE TABLE nodes (id CHAR(36) PRIMARY KEY NOT NULL, parent_id CHAR(36) REFERENCES nodes (id));
CREATE TABLE pair_refs (a INTEGER, b INTEGER, FOREIGN KEY (a, b) REFERENCES pk_pair (a, b));

-- A view over a decimal, a uuid, JSON and bytes: read as its table's columns are.
CREATE TABLE typed (id CHAR(36) PRIMARY KEY NOT NULL, version BIGINT NOT NULL, state TEXT NOT NULL, amount DECIMAL_TEXT(19,4) COLLATE decimal, ref_id CHAR(36), doc JSON, data BLOB);
CREATE VIEW typed_view AS SELECT id, amount, ref_id, doc, data FROM typed;
