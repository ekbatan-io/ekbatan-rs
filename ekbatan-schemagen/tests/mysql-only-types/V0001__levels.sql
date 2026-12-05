-- A TINYINT: MySQL's only, so schemagen asks for a ForcedType instead of writing code that can't compile.
CREATE TABLE levels (
    id      CHAR(36)    PRIMARY KEY,
    version BIGINT      NOT NULL,
    state   VARCHAR(24) NOT NULL,
    level   TINYINT     NOT NULL
);
