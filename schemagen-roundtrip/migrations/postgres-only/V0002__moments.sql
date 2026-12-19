-- PostgreSQL's own types: a moment (TIMESTAMPTZ) and plain JSON.
CREATE TABLE moments (
    id        UUID        PRIMARY KEY,
    version   BIGINT      NOT NULL,
    state     VARCHAR(24) NOT NULL,
    at        TIMESTAMPTZ NOT NULL,
    maybe_at  TIMESTAMPTZ,
    deadline  TIMESTAMPTZ,
    doc       JSON        NOT NULL,
    doc_value JSON
);
