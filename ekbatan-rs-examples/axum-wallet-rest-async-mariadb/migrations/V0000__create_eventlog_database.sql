-- In MariaDB / MySQL, "schema" and "database" are synonyms, so what Postgres calls a schema is a
-- database here, and it belongs to the server, not to the app: every service on the server would
-- share one called eventlog. So the framework's event tables go in a database named after this
-- service, wallet_eventlog: the name ekbatan.toml gives ([ekbatan.sharding] eventlog_schema),
-- written the same here and in V0001. Created from the main DB connection - only works because
-- the connecting user has a grant on wallet_eventlog (set up via init.sql in the compose /
-- Testcontainers setup; the codegen container connects as root so it doesn't need it).
CREATE DATABASE IF NOT EXISTS wallet_eventlog;
