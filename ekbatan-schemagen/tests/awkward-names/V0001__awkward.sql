-- Columns named like Rust keywords and like the names Diesel's table! defines in each module.
CREATE TABLE awkward (
    id      UUID        PRIMARY KEY,
    version BIGINT      NOT NULL,
    state   VARCHAR(24) NOT NULL,
    "table" TEXT        NOT NULL,
    "type"  TEXT        NOT NULL,
    star    TEXT
);

-- A zone-aware timestamp: Diesel's connection for all three databases has no `Timestamptz`.
ALTER TABLE awkward ADD COLUMN seen_at TIMESTAMP WITH TIME ZONE;
