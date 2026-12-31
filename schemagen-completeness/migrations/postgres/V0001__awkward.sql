-- Every column type PostgreSQL has, odd names, views, keys, generated columns and foreign keys:
-- what jOOQ's code generator reads, for schemagen to read too.

CREATE EXTENSION citext;
CREATE EXTENSION hstore;
CREATE TYPE wallet_kind AS ENUM ('PERSONAL', 'BUSINESS');
CREATE TYPE address AS (street TEXT, city TEXT);
CREATE DOMAIN posint AS INTEGER CHECK (VALUE > 0);
-- A domain over a domain: the type at the bottom, NOT NULL from the one below.
CREATE DOMAIN small_posint AS posint CHECK (VALUE < 1000);
CREATE DOMAIN required_code AS VARCHAR(8) NOT NULL;
CREATE DOMAIN team_code AS required_code;
CREATE DOMAIN code3 AS VARCHAR(3);
CREATE DOMAIN tags AS TEXT[];

-- Types, by kind; each table a model's (id, version, state), so the ready-made methods write
-- and read every type.
CREATE TABLE pg_numbers (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    n_smallint SMALLINT,
    n_int INTEGER,
    n_bigint BIGINT,
    n_numeric NUMERIC(30, 10),
    n_real REAL,
    n_double DOUBLE PRECISION,
    n_money MONEY,
    n_domain posint,
    n_code code3,
    n_small small_posint,
    n_oid OID
);

CREATE TABLE pg_texts (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    t_varchar VARCHAR(10),
    t_char CHAR(5),
    t_text TEXT,
    t_citext CITEXT,
    t_char1 "char",
    t_name NAME,
    t_xml XML,
    t_tsvector TSVECTOR,
    t_tsquery TSQUERY,
    t_jsonpath JSONPATH,
    t_json JSON,
    t_jsonb JSONB,
    t_hstore HSTORE,
    t_enum wallet_kind,
    t_composite address,
    t_bit BIT(3),
    t_varbit BIT VARYING,
    t_bytea BYTEA,
    t_bool BOOLEAN,
    t_uuid UUID
);

CREATE TABLE pg_times (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    t_date DATE,
    t_time TIME,
    t_timetz TIME WITH TIME ZONE,
    t_timestamp TIMESTAMP,
    t_timestamp3 TIMESTAMP(3),
    t_timestamptz TIMESTAMPTZ,
    t_interval INTERVAL,
    t_tstzrange TSTZRANGE,
    t_daterange DATERANGE
);

CREATE TABLE pg_places (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    p_inet INET,
    p_cidr CIDR,
    p_macaddr MACADDR,
    p_macaddr8 MACADDR8,
    p_point POINT,
    p_line LINE,
    p_lseg LSEG,
    p_box BOX,
    p_path PATH,
    p_polygon POLYGON,
    p_circle CIRCLE,
    p_pg_lsn PG_LSN,
    p_txid TXID_SNAPSHOT,
    p_regclass REGCLASS,
    p_int4range INT4RANGE,
    p_int4multirange INT4MULTIRANGE
);

CREATE TABLE pg_arrays (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    a_int INTEGER[],
    a_text TEXT[],
    a_enum wallet_kind[],
    a_int_2d INTEGER[][],
    a_uuid UUID[],
    a_numeric NUMERIC(10, 2)[],
    a_varchar VARCHAR(5)[],
    a_tags tags
);

-- A column of a type schemagen keeps as text, NOT NULL: written and read without Option.
CREATE TABLE pg_required (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    kind wallet_kind NOT NULL,
    amounts INTEGER[] NOT NULL,
    team team_code
);

-- Names Rust can't take as they are.
CREATE TABLE odd_columns (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    "type" TEXT,
    "self" TEXT,
    "Self" TEXT,
    "crate" TEXT,
    "super" TEXT,
    "final" TEXT,
    "try" TEXT,
    "2fa" TEXT,
    "Name" TEXT,
    "name" TEXT,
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

CREATE TABLE "type" (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "2fa" (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "Order Items" (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "Wallets" (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE wallets (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
-- A module named `diesel` would hide the crate from Diesel's derives; `table` gives `TableRecord`, ekbatan's trait's name.
CREATE TABLE diesel (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);
CREATE TABLE "table" (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, note TEXT);

-- Views: read like tables.
CREATE VIEW live_wallets AS SELECT id, version, state, note FROM wallets WHERE state <> 'DELETED';
CREATE MATERIALIZED VIEW wallet_counts AS SELECT state, count(*) AS n FROM wallets GROUP BY state;

-- Keys other than an id.
CREATE TABLE pk_code (name TEXT NOT NULL, code VARCHAR(8) PRIMARY KEY);
CREATE TABLE pk_pair (a INTEGER NOT NULL, b INTEGER NOT NULL, note TEXT, PRIMARY KEY (a, b));
CREATE TABLE no_pk (note TEXT, n INTEGER);

-- Columns the database fills: generated, and identity.
CREATE TABLE computed (
    id UUID PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    qty INTEGER NOT NULL,
    doubled INTEGER GENERATED ALWAYS AS (qty * 2) STORED,
    seq BIGINT GENERATED ALWAYS AS IDENTITY,
    given BIGINT GENERATED BY DEFAULT AS IDENTITY
);

-- Foreign keys: one Diesel can join on; two onto one table, one onto its own table and one of
-- two columns, which it can't.
CREATE TABLE parents (id UUID PRIMARY KEY, note TEXT);
COMMENT ON TABLE parents IS 'A parent row';
COMMENT ON COLUMN parents.note IS 'Free text about the parent';
CREATE TABLE children (id UUID PRIMARY KEY, parent_id UUID NOT NULL REFERENCES parents (id), note TEXT);
CREATE TABLE pets (
    id UUID PRIMARY KEY,
    owner_id UUID REFERENCES parents (id),
    sitter_id UUID REFERENCES parents (id)
);
CREATE TABLE nodes (id UUID PRIMARY KEY, parent_id UUID REFERENCES nodes (id));
CREATE TABLE pair_refs (a INTEGER, b INTEGER, FOREIGN KEY (a, b) REFERENCES pk_pair (a, b));

-- A partitioned table and its partition: each a table, as jOOQ gives them.
CREATE TABLE measures (id INTEGER NOT NULL, at DATE NOT NULL, v INTEGER) PARTITION BY RANGE (at);
CREATE TABLE measures_2026 PARTITION OF measures FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');

-- A view over a decimal, a uuid, JSON and bytes: read as its table's columns are.
CREATE TABLE typed (id UUID PRIMARY KEY, version BIGINT NOT NULL, state TEXT NOT NULL, amount NUMERIC(19,4), ref_id UUID, doc JSONB, data BYTEA);
CREATE VIEW typed_view AS SELECT id, amount, ref_id, doc, data FROM typed;
