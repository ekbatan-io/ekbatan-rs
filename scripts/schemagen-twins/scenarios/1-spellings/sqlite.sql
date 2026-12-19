CREATE TABLE kinds (
    id       CHAR(36) PRIMARY KEY,
    vc       VARCHAR(36) NOT NULL,
    ch       CHAR(3) NOT NULL,
    ts       TIMESTAMP NOT NULL,
    ts_plain DATETIME,
    js       JSON,
    txt      TEXT,
    i4       INT NOT NULL,
    i8       BIGINT NOT NULL,
    i2       SMALLINT,
    b        BOOLEAN,
    dbl      DOUBLE,
    r4       REAL,
    bin      BLOB,
    d        DATE,
    t        TIME,
    owner_id CHAR(36)
);
