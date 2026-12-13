-- The keyed locks' table: SQLite has no lock a session holds, so a held lock is a row here (the
-- key's hash, its holder, and when it runs out, in milliseconds since 1970, UTC). Ekbatan's
-- `keyed_lock::SQLITE_KEYED_LOCKS_TABLE`, as it is.
CREATE TABLE keyed_locks (
    lock_key INTEGER NOT NULL PRIMARY KEY,
    owner INTEGER NOT NULL,
    locked_until INTEGER NOT NULL
);
