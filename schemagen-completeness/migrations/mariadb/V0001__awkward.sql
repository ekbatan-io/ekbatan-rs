-- Every column type MariaDB has, odd names, views, keys, generated columns and foreign keys: what
-- jOOQ's code generator reads, for schemagen to read too.

-- Types, by kind; each table a model's (id, version, state), so the ready-made methods write
-- and read every type.
CREATE TABLE my_numbers (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    n_tinyint TINYINT,
    n_tinyint_u TINYINT UNSIGNED,
    n_bool BOOL,
    n_smallint SMALLINT,
    n_smallint_u SMALLINT UNSIGNED,
    n_mediumint MEDIUMINT,
    n_mediumint_u MEDIUMINT UNSIGNED,
    n_int INT,
    n_int_u INT UNSIGNED,
    n_zerofill INT ZEROFILL,
    n_bigint BIGINT,
    n_bigint_u BIGINT UNSIGNED,
    n_decimal DECIMAL(30, 10),
    n_float FLOAT,
    n_double DOUBLE,
    n_bit1 BIT(1),
    n_bit BIT(10),
    n_year YEAR
);

CREATE TABLE my_texts (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    t_char CHAR(5),
    t_varchar VARCHAR(10),
    t_tinytext TINYTEXT,
    t_text TEXT,
    t_mediumtext MEDIUMTEXT,
    t_longtext LONGTEXT,
    t_enum ENUM('a', 'b'),
    t_set SET('a', 'b', 'c'),
    t_binary BINARY(4),
    t_varbinary VARBINARY(10),
    t_tinyblob TINYBLOB,
    t_blob BLOB,
    t_mediumblob MEDIUMBLOB,
    t_longblob LONGBLOB,
    t_json JSON
);

CREATE TABLE my_times (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    t_date DATE,
    t_time TIME(6),
    t_datetime DATETIME(6),
    t_timestamp TIMESTAMP(6) NULL
);

-- MariaDB's own types.
CREATE TABLE ma_types (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    m_inet4 INET4,
    m_inet6 INET6,
    m_uuid UUID,
    m_vector VECTOR(3)
);

CREATE TABLE my_spatial (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    g_geometry GEOMETRY,
    g_point POINT,
    g_linestring LINESTRING,
    g_polygon POLYGON,
    g_multipoint MULTIPOINT,
    g_collection GEOMETRYCOLLECTION
);

-- Names Rust can't take as they are (MariaDB's names ignore letter case, and hold no emoji).
CREATE TABLE odd_columns (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    `type` TEXT,
    `self` TEXT,
    `crate` TEXT,
    `super` TEXT,
    `final` TEXT,
    `try` TEXT,
    `2fa` TEXT,
    `a b` TEXT,
    `a_b` TEXT,
    `a-b` TEXT,
    `naïve` TEXT,
    `日本` TEXT,
    `_` TEXT,
    `odd_columns` TEXT,
    `table` TEXT,
    `star` TEXT,
    `tick``ed` TEXT
);

CREATE TABLE `type` (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
CREATE TABLE `2fa` (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
CREATE TABLE `Order Items` (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
CREATE TABLE `Wallets` (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
CREATE TABLE wallets (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
-- A module named `diesel` would hide the crate from Diesel's derives; `table` gives `TableRecord`, ekbatan's trait's name.
CREATE TABLE diesel (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
CREATE TABLE `table` (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT);
-- An INVISIBLE column: SELECT * leaves it out; the generated code names it.
CREATE TABLE invisible (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, note TEXT INVISIBLE);

-- A view: read like a table.
CREATE VIEW live_wallets AS SELECT id, version, state, note FROM wallets WHERE state <> 'DELETED';

-- Keys other than an id.
CREATE TABLE pk_code (name TEXT NOT NULL, code VARCHAR(8) PRIMARY KEY);
CREATE TABLE pk_pair (a INT NOT NULL, b INT NOT NULL, note TEXT, PRIMARY KEY (a, b));
CREATE TABLE no_pk (note TEXT, n INT);

-- Columns the database fills: generated ones; an AUTO_INCREMENT takes a value too.
CREATE TABLE computed (
    id CHAR(36) PRIMARY KEY,
    version BIGINT NOT NULL,
    state VARCHAR(24) NOT NULL,
    qty INT NOT NULL,
    doubled INT AS (qty * 2) STORED,
    tripled INT AS (qty * 3) VIRTUAL,
    given BIGINT NOT NULL AUTO_INCREMENT UNIQUE
);

-- Foreign keys: one Diesel can join on; two onto one table, one onto its own table and one of
-- two columns, which it can't.
CREATE TABLE parents (id CHAR(36) PRIMARY KEY, note TEXT COMMENT 'Free text about the parent') COMMENT 'A parent row';
CREATE TABLE children (id CHAR(36) PRIMARY KEY, parent_id CHAR(36) NOT NULL, note TEXT, FOREIGN KEY (parent_id) REFERENCES parents (id));
CREATE TABLE pets (
    id CHAR(36) PRIMARY KEY,
    owner_id CHAR(36),
    sitter_id CHAR(36),
    FOREIGN KEY (owner_id) REFERENCES parents (id),
    FOREIGN KEY (sitter_id) REFERENCES parents (id)
);
CREATE TABLE nodes (id CHAR(36) PRIMARY KEY, parent_id CHAR(36), FOREIGN KEY (parent_id) REFERENCES nodes (id));
CREATE TABLE pair_refs (a INT, b INT, FOREIGN KEY (a, b) REFERENCES pk_pair (a, b));

-- A view over a decimal, a uuid, JSON and bytes: read as its table's columns are.
CREATE TABLE typed (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, state VARCHAR(24) NOT NULL, amount DECIMAL(19,4), ref_id UUID, doc JSON, data VARBINARY(16));
CREATE VIEW typed_view AS SELECT id, amount, ref_id, doc, data FROM typed;
