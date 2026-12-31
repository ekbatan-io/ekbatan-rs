-- A TINYINT: MySQL's own; schemagen reads it as an i16, the smallest type every database shares that holds each value.
CREATE TABLE levels (
    id      CHAR(36)    PRIMARY KEY,
    version BIGINT      NOT NULL,
    state   VARCHAR(24) NOT NULL,
    level   TINYINT     NOT NULL
);
