-- Runs as root when the container is first created, after the image has made the named user
-- (`wallet`) and given it its own database. The first migration creates the event tables' own
-- database, wallet_eventlog, and writes tables into it, so the user gets that database too, and
-- nothing more. Java's examples grant the same.
GRANT ALL PRIVILEGES ON wallet_eventlog.* TO 'wallet'@'%';
FLUSH PRIVILEGES;
