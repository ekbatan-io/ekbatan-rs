# Database configs: as good as Java's and Python's (ledger)

Asked by the user on 2026-12-12: "the database configs and their capabilities that both java and
python have some good things on it, i want us to have similar good things for rust as well".

Since A2 (2026-12-13, `docs/FLYWAY-LEDGER.md`) the migrator connects through the app's own
connection code and sqlx is gone: where a row below names sqlx, it describes the state before.

How: every config source and test file of the three ports was listed and read whole, then each
capability was set side by side. A lead was checked by a run (`ekbatan/tests/zz_probe.rs`, P1-P12,
deleted after) before it became a row; "P" in a row names that probe.

Read:

| port | sources | tests |
| --- | --- | --- |
| Java | `ekbatan-core/.../config/`: DataSourceConfig, JdbcUrlCredentials, PropertyKeyNormalizer, ShardGroupConfig, ShardingConfig, ShardMemberConfig (6 files, 1360 lines); how they are fed: `persistence/DataSources`, `ConnectionProvider`, `shard/DatabaseRegistry`, Spring's `EkbatanCoreConfiguration` | 12 files in `ekbatan-core/src/test/.../config/` (2187 lines) |
| Python | `src/ekbatan/config.py`, `config_files.py` (1305 lines), with `_credentials.py`, `_redact.py` | `test_config.py`, `test_config_files.py`, `test_ekbatan_config_file.py`, `test_data_source_login.py`, `test_data_source.py`, `test_documented_defaults.py`, integration `test_config_files_connect.py`, `test_data_source_properties.py`, `test_secrets_stay_secret.py` |
| Rust | `ekbatan/src/config/` (mod, data_source, sharding: 991 lines), `persistence/connect.rs` (the Diesel connections), `migration.rs` `Conn::open` (the migrator's sqlx connection), `distributed_jobs/config.rs`, `local_event_handler/config.rs` | `ekbatan/tests/config.rs`, `wallet-example/tests/`: config_file, connection_provider, connections, tls, diesel_tls, pool_health (1598 lines) |

Count the rows with:

```sh
awk -F'|' '/^\| C[0-9]+ /{gsub(/^ +| +$/,"",$7); n++; s[$7]++} END{print n" capabilities"; for(k in s) print k": "s[k]}' docs/DB-CONFIG-LEDGER.md
```

Status: `same` (Rust already had it), `built` (a gap closed here, the test that shows it in the row), `kept` (a difference left
on purpose, the reason in the row), `waits` (on the user), `not built` (the reason in the row). C67 was found while building,
not in the first read.

## A datasource

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | the URL is required and names the database | jOOQ reads the scheme | SQLAlchemy's scheme | jdbc: and plain schemes | same | the forms read are Rust's alone since 2026-12-13 (C86) |
| C86 | the forms of URL read | JDBC URLs: `jdbc:postgresql://`, `jdbc:mysql://`, `jdbc:mariadb://`, `jdbc:sqlite:` and the drivers' other forms | its own forms only; a JDBC URL is refused as "the Java port's form" | Rust's and Java's: `postgres://`, `postgresql://`, `mysql://`, `mariadb://`, `jdbc:sqlite:<path>`, and `jdbc:postgresql://`, `jdbc:mysql://`, `jdbc:mariadb://` | built | the user's decisions of 2026-12-13 ("we are in rust"), Python as the model: an allow-list, in code and in files - `postgres://`, `postgresql://`, `mysql://`, `mariadb://`, `sqlite://<path>` (sqlx's and Diesel's form: `sqlite://wallet.db` relative, `sqlite:///var/data/wallet.db` in full), and PostgreSQL's `key=value` string where the dialect is given (`DataSourceConfig::new`). Anything else is refused, the message listing the forms read and showing nothing of the URL past its scheme; a JDBC URL gets Python's message, naming Rust's form for its database. `DataSourceConfig::new` refuses a URL of another database than its dialect (MariaDB takes `mysql://` too). `from_jdbc_url` is renamed `from_url` (`each_form_read_loads_in_code`, `a_jdbc_url_is_refused_naming_rusts_form`, `any_other_url_is_refused_listing_the_forms_read`, `a_url_of_another_database_than_the_dialect_is_refused`, `a_mariadb_url_reaches_mysql_async_as_its_own`; `config.rs`: `a_datasources_url_is_read_from_url_in_every_format`, `a_jdbc_url_in_a_file_is_refused_naming_rusts_form`, `any_other_url_in_a_file_is_refused_listing_the_forms_read`; `sqlite.rs`: `sqlite_relative_is_the_working_directory_s_file_and_three_slashes_a_full_path`; `wallet-example`: `config_file.rs` `javas_jdbc_urls_are_refused_in_each_format`, `driver_settings.rs` on MariaDB with `mariadb://`) |
| C2 | "unsupported database" and "can't read the URL" are two messages; the scheme named only when it is a plain word | yes | yes | one message for both (P10) | built | Java's two messages at first. Since 2026-12-13 (C86), as Python: a scheme not read ("The URL starts 'oracle://', which is not read here") and no scheme at all are told apart, each listing the forms read; a JDBC URL has a message of its own; the scheme is shown only when it is a plain word (`any_other_url_is_refused_listing_the_forms_read`, `a_jdbc_url_is_refused_naming_rusts_form`) |
| C3 | Java's driver forms (`jdbc:mysql:aurora:`, `jdbc:mariadb:sequential:` ...) | read as MySQL / MariaDB, with the driver's failover | - | "cannot determine" (P10) | built | refused by name, pointing to the form that is read. Since 2026-12-13 (C86) refused as every JDBC URL is, as the Java port's form, naming Rust's form for the database: `mysql://host:3306/db` for `jdbc:mysql:aurora://`, `mariadb://host:3306/db` for `jdbc:mariadb:sequential://` (`a_jdbc_url_is_refused_naming_rusts_form`) |
| C4 | several hosts in one URL (failover) | pgjdbc, `targetServerType` | libpq, `target_session_attrs` | the app connects (tokio-postgres reads several hosts), migrations fail on the URL (P10) | built | refused at first, by `validate` too. Since 2026-12-13 (the user's decision, "Several hosts" in DECISIONS-TO-REVIEW.md): PostgreSQL accepts several in every form read - `postgres://h1:p1,h2:p2/db` (Java's `jdbc:postgresql://` too, until C86), a `key=value` string, a URL's `host=h1,h2`, the `host` setting (C78) - and the app, the migrator and the distributed jobs try each in turn, as libpq: each host with its own port and address, its own name for the certificate check, its own `.pgpass` line, `connect_timeout` bounding each host's try; every host failing, the message gives each one's reason; `target_session_attrs` and `load_balance_hosts` as tokio-postgres reads them. MySQL and MariaDB still refuse, saying why: mysql_async reads one host (`h1,h2` as one name, `h1:3306,h2:3307` not at all) (`several_hosts_on_postgresql_one_on_mysql`, `several_hosts_each_get_a_config_of_their_own`; `connection_urls.rs`: past a first host that refuses, that no DNS finds, that never answers, in each form, app and migrator, and the jobs; `tls.rs`: each host's own certificate name; `pg_environment.rs`: each host's own `.pgpass` line). Since EKB-0179 (2026-12-18, the user's "yes"; "Several hosts: connecting goes where libpq's goes" in DECISIONS-TO-REVIEW.md): a host name's addresses are each tried, `connect_timeout` bounding each address's try; connecting goes where libpq 18's goes, run side by side in 28 cases: a server reached where connecting then fails (a wrong password, no such database, too many clients, no TLS where required, a certificate failing the check, a hang-up) ends it, the hosts after it untried; one starting up or of the wrong kind sends it to the next host (`connect.rs`: `the_walk_ends_at_a_server_where_the_connection_fails`, `each_address_of_a_name_gets_its_own_try`, `a_walk_without_a_connection_gives_each_trys_reason`; `connection_urls.rs`: `each_address_of_a_name_gets_its_own_try`, `the_walk_goes_where_libpqs_goes`; `tls.rs`: a name failing the certificate check stops it) Since EKB-0181 (2026-12-18, the user's "yes"; "MySQL and MariaDB: several hosts" in DECISIONS-TO-REVIEW.md, measured in MYSQL-HOSTS-LEDGER.md): MySQL and MariaDB take several hosts too, `mysql://h1:p1,h2:p2/db` and `mariadb://...`: Ekbatan reads the list and gives mysql_async one host at a time, each address with its own `connect_timeout`, the name kept for the certificate check; the walk goes where Java's drivers go when they fail over (a login turned down stops it, "not now" goes on); a pool that writes passes over a server that only reads, a shard's secondary takes it, `target_session_attrs` (`any`, `read-write`) says otherwise (`mysql_hosts.rs`, `tls.rs`, the `connect` unit tests) |
| C5 | no error repeats the URL | yes | yes | yes | same | |
| C6 | username optional; a blank one refused | yes | yes | yes | same | |
| C7 | password optional; the empty string is a valid one | yes | yes | yes | same | |
| C8 | a warning when no username is configured | yes (`DataSources`) | no | no | built | WARN from each pool and the migrator as they start (`wallet-example/tests/warnings.rs`, 3 databases) |
| C67 | with no username, the app and the migrator log in as the same user | the driver's default | libpq: `PGUSER`, else the OS user; PyMySQL: the OS user | PostgreSQL: alike; MySQL and MariaDB: the app sent an empty user, the migrator `root` (found while building C8) | built | the OS user on both (PostgreSQL: `PGUSER` first), as the `mysql` client and PyMySQL (`driver_settings.rs` step 3: both log in as the same user, 3 databases) |
| C9 | `driverClassName` | picks the driver; blank is none | - | accepted, unused | kept | the URL picks the driver. Since 2026-12-13 (the user's decision) refused as any unknown key is, as in Python (`javas_driver_class_name_is_refused_as_any_unknown_key`) |

## The pool

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C10 | most connections, at least 1, default 10 | `maximumPoolSize` | `pool_size` + `max_overflow` | `maximumPoolSize` | same | |
| C11 | connections kept open, not above the most | `minimumIdle` | - | `minimumIdle` | same | |
| C12 | how long an unused connection stays open | `idleTimeout` | - | `idleTimeout` | same | |
| C13 | how long a caller waits for a free connection | Hikari's 30 s, not configurable | `pool_timeout` | `connectionTimeout` | same | |
| C14 | a connection's longest life | Hikari's 30 min; `maxLifetime` in Ekbatan's config from 2026-12-18 | `pool_recycle` | bb8's 30 min, not configurable | built | `max_lifetime` (2026-12-18, EKB-0175): an ISO-8601 duration above zero, 30 minutes when left out, zero refused; no 30-second floor and no random shortening, as bb8 has neither; never lent past it, HikariCP's rule, in the check before lending (EKB-0177). `wallet-example/tests/max_lifetime.rs` on the four databases |
| C15 | a connection checked before lending | Hikari's half-second rule | `pool_pre_ping` | Java's rule | same | |
| C16 | the pool opens nothing until first used | `initializationFailTimeout = -1` | yes | yes | same | |
| C17 | leak detection: a connection held too long is reported, with where it was taken | Hikari's WARN with the stack | - | `leakDetectionThreshold` checked, then ignored | built | Hikari's: one WARN with a backtrace of where it was taken, an INFO "(unleaked)" when given back; nothing is closed (`warnings.rs`, 3 databases) |

## Driver settings

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C18 | names kept exactly as written | yes | yes | yes | same | |
| C19 | `user` and `password` refused, in any case | yes | yes (+ `passwd`) | yes | same | |
| C20 | one value each; a map or a list refused | yes | groups allowed (PyMySQL's `ssl`) | yes | same | as Java |
| C21 | values as text | yes | typed (Python's drivers need it) | text | same | as Java |
| C22 | values never printed | yes | yes | yes | same | |
| C23 | any setting the driver reads | yes | yes | a fixed list, the rest refused | built | replaced 2026-12-13, once A2 left one driver: every name Ekbatan doesn't read goes to tokio-postgres, mysql_async or SQLite (as a PRAGMA), which reads it or refuses it; since the user's decision later that day only `user` and `password` are refused, as in Java (C68) (`driver_properties.rs`: on each database, settings refused before take effect in the app's and the migrator's sessions, from a YAML and a TOML file) |
| C24 | a connect timeout | pgjdbc `connectTimeout` | `connect_timeout` (libpq, PyMySQL) | none: a migration could wait forever on a dead host | built | `connect_timeout`, whole seconds, all three databases, app and migrator: bounds TCP, TLS and login, each host's on its own when there are several (C4) (`driver_settings.rs` step 2: a silent server given up on after 1.0s by both). Since EKB-0179: on PostgreSQL also read from the URL, as libpq reads it - a setting wins, `0` too (tokio-postgres had read the URL's as a limit on reaching the server alone, so a server that never answered was waited on for good) - and each address's try bounded on its own (`connect_timeout_is_the_propertys_else_the_urls`; `connection_urls.rs`: `connect_timeout_written_in_the_url_bounds_each_try`) |
| C25 | PostgreSQL startup options (`search_path`, `statement_timeout` ...) | `options` | `options` | none | built | `options`, as libpq writes it, after `PGOPTIONS` and the URL's (`driver_settings.rs` step 1, `config_file.rs`: the app's and the migrator's sessions both see it) |
| C26 | a statement run on each new MySQL / MariaDB session | `sessionVariables` | `init_command` | none | built | `init_command`, run after the session settings, app and migrator (`driver_settings.rs` step 1, `config_file.rs`) |
| C27 | `%XX` escapes in the URL's settings decoded | the drivers decode | SQLAlchemy decodes | kept as written (P4) | built | `%XX` decoded; `+` kept, as Connector/J keeps it (`timezone=+05:30`) (`a_jdbc_urls_settings_are_decoded`) |
| C28 | messages name the setting's real reader | - | - | "sqlx's driver" for every setting (P12) | built | "has a value that can't be read", "is not a setting read for PostgreSQL" (`the_new_settings_are_checked_by_database`) |
| C29 | an encrypted client key and its password (`sslpassword`) | pgjdbc | libpq | none | not built | rustls reads no encrypted key; it needs a new crate, which needs the user |
| C30 | `statement-cache-capacity` | - | - | Diesel's cache is on or off: 0 turns it off | kept | documented already |
| C31 | libpq's environment (`PGUSER`, `PGPASSWORD`, `PGSSLMODE` ...) and `~/.pgpass` fill what the config leaves out | `.pgpass` only | both (libpq) | the migrator reads both (sqlx does), the app neither: the two could connect differently | built | the app reads them as sqlx does, so both connect alike; the config and the URL win (`pg_environment.rs`: PGPASSWORD, PGAPPNAME, `.pgpass` right and wrong, PGSSLMODE, each for app and migrator) |
| C68 | only Java's refusals: `user` and `password` in any letter case, a blank name | `user`, `password` only | `user`, `password`, `passwd` only | - (the fixed list) | built | first built as 27 more names refused for doing nothing or working against Ekbatan; replaced by the user's decision of 2026-12-13 ("i really don't like you to overstep your powers"): each goes to the driver, and where one can hurt `connecting.md` warns, from runs ("Settings to know about"). No other name is read as the login: tokio-postgres reads `user` and `password`, mysql_async none (`only_the_login_names_are_refused`, `the_names_refused_before_go_to_the_driver`, `the_urls_own_settings_go_to_the_driver_too`; `driver_properties.rs` and `tls.rs`: what each does, on each database) |
| C69 | a name or value the driver can't read refused before connecting, never showing the value | by the driver, at connect | by the driver, at connect | Ekbatan's own checks | built | the driver parses a URL holding the setting, with no connection; SQLite reads its values at connect, the message naming the PRAGMA only (`a_value_never_shows_when_the_driver_refuses_it`; `driver_properties.rs`, with a secret-looking value) |
| C70 | the migrator gets the driver's settings too | yes | yes | - | built | the same connection code (`driver_properties.rs`: each setting read back in the app's and the migrator's sessions) |
| C71 | a file's `true` and `false` written as the driver reads them | `true`/`false` | typed | `true`/`false` | built | `1`/`0` on PostgreSQL, as libpq (tokio-postgres refuses `keepalives=true`) (`driver_properties.rs`: `keepalives: true`) |
| C72 | SQLite: any PRAGMA | sqlite-jdbc's list | `sqlite3.connect`'s arguments | five names | built | any PRAGMA of `PRAGMA pragma_list`, in any letter case as SQLite reads it (lower case only until the user's decision of 2026-12-13), one SQLite doesn't know refused, since SQLite would skip it; `page_size`, `encoding`, `auto_vacuum` first, so a new file takes them (`driver_properties.rs`: a new file's page size 8192; `Cache_Size`, `Journal_Mode`, `SYNCHRONOUS` taken, Ekbatan's WAL default given way) |
| C73 | mysql_async's statement cache off | - | - | on, 32 a connection: it closed statements Diesel's cache still held | built | EKB-0122 (`mysql_runs_more_statements_than_mysql_async_caches`, `mariadb_...`: failed without the fix). Since 2026-12-13 a `stmt_cache_size` given wins, and brings the failure back: `connecting.md` warns (`driver_properties.rs`: with 2, the first statement fails after three) |
| C74 | every `sslmode`, and the certificate files, in a PostgreSQL URL | yes | yes | three modes and no file: "not a PostgreSQL URL" | built | read from the URL as libpq reads them, a property winning (`a_urls_tls_settings_count_for_every_mode`, failed without the fix; `tls.rs`: `verify-full` in the URL, app and migrations) |
| C75 | PostgreSQL 17's direct TLS (`sslnegotiation=direct`) | - | - | refused by the list | built | ALPN `postgresql`, as libpq 17 sends it (`tls.rs`: from a YAML and a TOML file, app and migrations encrypted; "connection closed" without ALPN) |
| C76 | channel binding (`channel_binding`) | - | - | refused by the list | not built | tokio-postgres-rustls gives nothing to bind the login to: `require` failed every connection, while psql bound against the same server. It needs tokio-rustls directly, a new crate, which needs the user. Refused, saying so, until the user's decision of 2026-12-13; now it goes to tokio-postgres, which refuses every login with `require` ("server did not use channel binding"), and Ekbatan's message adds why (`tls.rs` with TLS on, `driver_properties.rs` without; app and migrations) |
| C77 | the config's `client_found_rows` wins (MySQL, MariaDB) | - | `client_flag` wins | a URL's was overridden | built | Ekbatan's `true` unless the config says otherwise (`driver_properties.rs`: an UPDATE of the same value counts 0 with `false`, 1 by default) |
| C78 | PostgreSQL: a property's `host`, `hostaddr`, `port`, `dbname` win over the URL's | pgjdbc's own names (`PGHOST`, `PGPORT`, `PGDBNAME`) accepted | libpq's, given beside the URL, win | refused (C68) | built | each replaces the URL's (tokio-postgres alone adds a second host and port after the URL's, a wrong port then failing "invalid number of ports"); the URL's address moves into the query when a property gives `host` or `port`; `host` may list several hosts, as libpq's (`a_propertys_host_port_and_hostaddr_replace_the_urls`, `a_propertys_host_replaces_a_connection_strings`; `driver_properties.rs`: the app and the migrator reach the property's server and database past a URL host that doesn't exist and a wrong port) |
| C79 | MySQL, MariaDB: TLS by mysql_async's own switches | Connector/J's `sslMode` | PyMySQL's `ssl` | refused (C68) | built | `require_ssl`, `verify_ca`, `verify_identity` read as mysql_async reads them, `sslca`, `sslcert`, `sslkey`, `built_in_roots` added; with `sslmode`, refused: each would replace the other (`mysql_tls_is_given_by_sslmode_or_by_mysql_async_not_both`, `mysql_async_settings_win_over_ekbatans_own`; `tls.rs` on MySQL 8.4 and MariaDB 11.8, app and migrations) |
| C80 | a setting given wins over what Ekbatan sets itself | - | - | Ekbatan's builder calls came last | built | `stmt_cache_size`, `client_found_rows` (C77) and `prefer_socket` beside `socket` are Ekbatan's only when none is given, in a property or the URL (`mysql_async_settings_win_over_ekbatans_own`) |
| C81 | mysql_async's settings checked together | at connect | at connect | one at a time | built | `pool_min` is read against `pool_max` (10 and 100 unless set): asked one at a time, a good pair was refused (`mysql_async_is_asked_about_its_settings_together`) |

## The login and secrets in the URL

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C32 | a user or password before an `@` refused, however the config was made | yes | yes | only through `from_jdbc_url`; `DataSourceConfig::new` took it (P2) | built | checked by `validate`, which every pool and the migrator run (`a_url_never_carries_a_login_or_a_secret`) |
| C33 | an empty user before an `@` (`//@host`) is no login | accepted | accepted | refused (P3) | built | as Java; dropped from the URL kept (same test) |
| C34 | login and secret settings in the URL's query refused, saying where each goes | yes | yes | a URL in `new` kept them and tokio-postgres read them (P1); from `from_jdbc_url` a generic message (P11) | built | Java's message and names, several in one message, each named once, never the value (same test); a PostgreSQL `key=value` string's words alike since 2026-12-13 (C82) |
| C35 | printing a config hides the URL's query values | - (refused before) | secret-looking ones | shown (P1: a password printed) | built | every query value hidden, as every property value (`debug_hides_every_value_of_the_urls_query`); 2026-12-13: a PostgreSQL `key=value` connection string given as the URL was printed whole by `Debug`, a `password=` in it included (found by a run); its values are now hidden as a URL's query values are (`debug_hides_every_value_of_a_connection_string`); later that day: such a string with `://` inside a value was printed as a URL, its values shown, and settings in a URL's host part or after a `;` were shown - now told apart as tokio-postgres tells them, and hidden (`a_login_is_refused_wherever_java_reads_settings`) |
| C36 | printing a config hides the password and every property value | yes | yes | yes | same | |
| C37 | connect errors never show the password | yes | yes | yes (tls.rs, diesel_tls.rs) | same | |
| C82 | a login or a secret in a PostgreSQL `key=value` connection string refused | - (JDBC has no such form; a login in the URL's text refused) | libpq's string, `user=` and `password=` read | passed: tokio-postgres read its `user` and `password` and logged in with them (run) | built | the words read as a URL's query settings, with Java's names and message: `user`, `password` in any letter case, the secrets (`sslpassword`, `password2` ...); a word with no value (`password=''`) carries nothing; never the value (`a_connection_string_never_carries_a_login_or_a_secret`; `connection_urls.rs`: refused before connecting by the app and the migrator, the password in no error, `Debug` or log line) |
| C83 | an `@` after a PostgreSQL URL's host part belongs to its value (`?application_name=me@work`) | pgjdbc reads it as the value | libpq reads it as the value | tokio-postgres ended a login at the first `@` anywhere: the text before it read as user and password, the rest as the host (`work`) (run) | built | an `@` after the host part goes to tokio-postgres as `%40`, which it reads back as `@` (`an_at_after_the_host_is_no_login`; `connection_urls.rs`: the app's and the migrator's sessions named `me@work`, on the URL's host) |
| C84 | a login or a secret where Java's drivers read settings outside the query: MySQL's host settings in parentheses, `;` settings after the host or in the path, a URL held inside another | refused (`JdbcUrlCredentials.read`) | - | passed, and `Debug` printed the value (run: `jdbc:mysql://address=(host=db)(password=...)/x`, `postgres://db/x;password=...`) | built | Java's reader ported: read in the same places, refused with the same message; no driver here reads them as the login (mysql_async took `address=(...)` as a host's name), so it is only the text; a key=value string's words are read on past a word tokio-postgres stops at (it reads the login before it) (`a_login_is_refused_wherever_java_reads_settings`, `a_connection_string_never_carries_a_login_or_a_secret`) |

## The layout

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C38 | `defaultShard` required | yes | yes | yes | same | |
| C39 | at least one group and member; `primaryConfig` required | yes | yes | yes | same | |
| C40 | the default shard must be configured | no | yes | yes | same | |
| C41 | a shard configured twice refused | no | yes | yes (a group number or a member twice) | same | |
| C42 | a blank config name refused | yes | yes | accepted (P7) | built | refused (`ekbatan/tests/config.rs` `a_key_or_a_config_given_twice_is_refused`) |
| C43 | two names for one config (`primary-config`, `primaryConfig`) refused | - | yes | both kept, the first found (P6) | built | refused, naming both spellings (same test) |
| C44 | `config_for` of a blank name refused | yes | yes | finds nothing | kept | Rust's `Option` says it |
| C45 | read replica (`secondaryConfig`), named configs | yes | yes | yes | same | |
| C46 | every shard the same database | no | yes | no | kept | as Java: each Rust shard carries its own dialect |
| C47 | `unknownShardPolicy`: any case or separator, blank is the default | yes | yes | yes (P8) | same | |
| C48 | group 0-255, member 0-63 | yes | yes | yes | same | |

## Files, keys and placeholders

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C49 | file formats | YAML and properties (its DI frameworks) | YAML, TOML, JSON, INI | JSON | built | the user chose YAML and TOML: `serde-saphyr` and `toml`, each turned into the JSON tree, so every check is shared. Java's sharded `application.yml` reads as its JSON twin once its datasources are Rust's: `url` for `jdbcUrl` (C85), Rust's URLs (C86), no `driverClassName` (C9); each of the three is refused on its own (`javas_sharded_file_reads_the_same_in_yaml_toml_and_json_once_its_datasources_are_rusts`); one app runs from a YAML, a TOML and a JSON file on all three databases (`wallet-example/tests/config_file.rs`). INI and properties not built: not asked |
| C50 | the format picked by the file's extension, an unknown one refused | - | yes | - | built | `EkbatanConfig::load`: `.yaml`, `.yml`, `.toml`, `.json`, any letter case; another refused naming the file, before it is read (`a_file_whose_extension_names_no_format_is_refused`) |
| C51 | a file that does not parse: line and column, never the text | yes | yes | yes | same | YAML and TOML the same: their readers' quoted lines are left out (`no_error_shows_the_password_in_any_format`) |
| C52 | errors name the file | - | yes | no | built | `load` and `load_json` put the path first (`a_files_errors_name_the_file`) |
| C53 | `ekbatan.sharding` required | the DI modules | yes | `Option`, the app decides | kept | the docs show the one-line check |
| C54 | an unknown key refused with its path and the known keys | yes | yes | yes | same | |
| C55 | one key written in two spellings refused | the last wins | refused | the first in byte order wins (P5) | built | as Python, naming both spellings (`a_key_or_a_config_given_twice_is_refused`) |
| C56 | keys in kebab-case and camelCase | yes | yes (+ snake_case for a datasource) | all three, everywhere | same | |
| C57 | driver setting names never folded | yes | yes | yes | same | |
| C58 | placeholders: a variable, a fallback, `$$` | Spring's `${VAR}`, `${VAR:default}`, `$${` | the same as Java | the same as Java | built | the user's decision of 2026-12-14 ("change to the standard way for rust"): the shell's form, as Docker Compose reads it - `${NAME}`, and `${NAME:-fallback}` with the fallback used when the variable is unset or empty. Spring's `${NAME:fallback}`, the shell's other forms and a name that is not letters, digits and `_` are refused by the key's path, naming the variable, never the fallback; `$$` is one literal `$`, as in Compose and OpenTelemetry's config files (`a_fallback_is_used_when_the_variable_is_unset_or_empty`, `springs_form_and_the_other_forms_are_refused_without_showing_the_fallback`, `a_double_dollar_is_one_literal_dollar`) |
| C59 | an unset variable without a default stops the load, naming it | yes | yes | yes | same | |
| C60 | a variable set but empty is used as given; a filled value is never read again | yes | yes | yes | same | |
| C61 | placeholders in `jobs` and `local-event-handler` | yes | yes | not filled (P9) | built | filled when the file is read; a batch size or `handling.enabled` may then be text (`placeholders_fill_in_jobs_and_the_event_handler_too`) |
| C62 | the environment can be swapped for a test | - | `environ=` | `from_tree_with_env` | same | |
| C85 | a datasource's URL key | `jdbcUrl` | `url` | `jdbcUrl` in any spelling; `url` refused | built | the user's decision of 2026-12-13, "only url, like python": `url`, as in Python. `jdbcUrl`, `jdbc-url` and `jdbc_url` are refused as any unknown key is, the message listing `url` among the keys; no URL is `...url is required`. Every URL form was read as before, Java's `jdbc:` ones included, until the same day's later decision: Rust's forms alone (C86). A Java file loads once its datasources are Rust's (`a_datasources_url_is_read_from_url_in_every_format`, `javas_jdbc_url_key_is_refused_in_every_spelling_and_format`, `a_datasource_without_a_url_is_refused_naming_url`, `javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts`) |

## TLS

| ID | capability | Java | Python | Rust before | status | how / why |
| --- | --- | --- | --- | --- | --- | --- |
| C63 | PostgreSQL's six `sslmode`s, MySQL's five | yes | yes | yes (tls.rs) | same | |
| C64 | a CA file, a client certificate | yes | yes | yes | same | |
| C65 | `sslmode` in a PostgreSQL URL | yes | yes | yes | same | |
| C66 | migrations connect with the same TLS | yes | yes | yes | same | |

## Result (2026-12-12)

67 rows: 37 the same before, 23 built, 6 kept, 1 not built (`sslpassword`). Code and tests in
EKB-0095, docs, website and this ledger in EKB-0096. The file formats (C49, C50) followed the
user's choice of YAML and TOML: code and tests in EKB-0097, docs in EKB-0098. The judgement
calls are in `docs/DECISIONS-TO-REVIEW.md`, "Database configs like Java's and Python's" and
"Config files in YAML and TOML".

The tests that show the built rows, on PostgreSQL 17, MySQL 8.4 and MariaDB 11.8 where a
database is involved:

| test | rows |
| --- | --- |
| `ekbatan/src/config/data_source.rs` unit tests (5 new) | C2-C4, C24 checks, C27, C28, C32-C35 |
| `ekbatan/tests/config.rs` (4 new) | C42, C43, C52, C55, C61 |
| `wallet-example/tests/driver_settings.rs` (new) | C24, C25, C26, C67 |
| `wallet-example/tests/pg_environment.rs` (new) | C31 |
| `wallet-example/tests/warnings.rs` (new) | C8, C17 |
| `wallet-example/tests/config_file.rs` (extended) | C25, C26 and `connect_timeout` from a file, with a placeholder |
| `ekbatan/src/config/files.rs` unit tests (2 new) | C50; a TOML error's line and column |
| `ekbatan/tests/config.rs` (6 more) | C49, C50, C51 for YAML and TOML; a TOML placeholder read as its key's type |
| `wallet-example/tests/config_file.rs` (rewritten) | C49: the app from a YAML, a TOML and a JSON file, read the same; a wrong password in each refused by the database and shown nowhere |
| each example's test (14) | C49, C26, C62: the example's own `ekbatan.toml` (`ekbatan.yaml` in `axum-wallet-rest-sharded-pg`), read as `main` reads it with the containers' addresses given through `load_with_env`; its driver setting (`application_name`, or `init_command` on MySQL and MariaDB) read back on a live connection |

The twelve probes, re-run on the new code before they were deleted: P1 and P11 refused with
Java's message, P2 refused, P3 `postgres://h/db`, P4 `wallet service`, P5-P7 refused naming both
spellings or the blank name, P8 unchanged (it was a `same` row), P10 four distinct messages, P12
refused as a secret; the password appeared in none of the output. P9 called
`JobsConfig::from_value` directly, which still sees `${...}` as written: the filling happens when
the file is read (`placeholders_fill_in_jobs_and_the_event_handler_too`).

## Result (2026-12-13): driver settings go to the driver

C23 replaced (`kept` to `built`), C68-C77 added: 9 built, 1 not built (C76, channel binding:
a new crate). 77 rows now: 37 the same before, 33 built, 5 kept, 2 not built. Code and
tests in EKB-0122 (C73), EKB-0123 (C23, C68-C72, C75, C77) and EKB-0124 (C74); docs, website and
this ledger in EKB-0125. The judgement calls are in `docs/DECISIONS-TO-REVIEW.md`, "Driver
settings go to the driver".

| test | rows |
| --- | --- |
| `ekbatan/src/config/data_source.rs` unit tests (6 new, 1 changed) | C68, C69, C72 |
| `ekbatan/src/persistence/connect.rs` unit tests (3 new) | C23, C74 |
| `wallet-example/tests/driver_properties.rs` (new: 6 tests, PostgreSQL 17, MySQL 8.4, MariaDB 11.8, SQLite) | C23, C68-C73, C77 |
| `wallet-example/tests/tls.rs` (extended) | C74, C75 |

## Result (2026-12-13, later): only Java's refusals

The user, on the 27 names refused on Ekbatan's own judgment: "i really don't like you to
overstep your powers". Decided the same day: Rust refuses only what Java refuses (`user` and
`password` in any letter case, a blank name); every other name goes to the driver, or runs as a
PRAGMA on SQLite, in any letter case there; where a setting can hurt, the docs warn instead,
from runs. The checks that only repeat the driver's own refusal stay. C68, C72, C73 and C76
changed; C78-C81 added: 81 rows now, 37 the same before, 37 built, 5 kept, 2 not built. The
judgement calls are in `docs/DECISIONS-TO-REVIEW.md`, "Only Java's refusals".

| test | rows |
| --- | --- |
| `ekbatan/src/config/data_source.rs` unit tests (6 new, three of them in place of the two refusal tests; 4 changed) | C35 (a connection string's values hidden), C68, C72, C79, C81 |
| `ekbatan/src/persistence/connect.rs` unit tests (3 new) | C78, C79, C80 |
| `wallet-example/tests/driver_properties.rs` (rewritten sections 3-5) | C68, C72, C73, C76, C78 |
| `wallet-example/tests/tls.rs` (extended) | C76, C79 |


## Result (2026-12-13, later still): several hosts, and no login in a connection string

The user's decisions, on the two points "Only Java's refusals" left open: a PostgreSQL URL may
name several hosts, as Java's accepts them, each tried in turn (C4 changed); MySQL and MariaDB
keep refusing them, with mysql_async's reason. A login or a secret in a PostgreSQL `key=value`
string is refused as a URL's is (C82). Found while building: an `@` after a URL's host part
broke the URL for tokio-postgres (C83); and Java reads settings in more places than Rust did,
where a login passed and `Debug` printed it (C84). C3, C24, C34 and C35 reworded. 84 rows now,
37 the same before, 40 built, 5 kept, 2 not built. The judgement calls are in
`docs/DECISIONS-TO-REVIEW.md`, "Several hosts, and no login in a connection string".

| test | rows |
| --- | --- |
| `ekbatan/src/config/data_source.rs` unit tests (3 new, 1 changed) | C3, C4, C35, C82, C84 |
| `ekbatan/src/persistence/connect.rs` unit tests (5 new, 3 changed) | C4, C83 |
| `wallet-example/tests/connection_urls.rs` (new: 7 tests, PostgreSQL 17; one needs no database) | C4, C24, C82, C83 |
| `wallet-example/tests/tls.rs` (1 new test) | C4 |
| `wallet-example/tests/pg_environment.rs` (1 new step) | C4 |

## Result (2026-12-13, last): the URL's key is `url`

The user's decision: "only url, like python". C85 added, C49 reworded. 85 rows now, 37 the same
before, 41 built, 5 kept, 2 not built. Code and tests in EKB-0138, the examples in EKB-0139, docs,
website and this ledger in EKB-0140. The judgement calls are in `docs/DECISIONS-TO-REVIEW.md`,
"The URL's key is `url`".

| test | rows |
| --- | --- |
| `ekbatan/tests/config.rs` (3 new, 2 changed: Java's file refused as it is, read once renamed) | C49, C85 |
| each example's test (16) | C85: the example's own file, its URL under `url` in Rust's form (`jdbc:sqlite:` on SQLite) |

## Result (2026-12-13, final): only Rust's URL forms

The user's decisions ("we are in rust"): only Rust's URL forms are read, an allow-list, in code
and in files; SQLite's form is `sqlite://<path>`; `from_jdbc_url` is renamed `from_url`; and
`driverClassName` is refused as any unknown key is, as in Python. They overturn the previous
result's "every URL form is read as before, Java's `jdbc:` ones included". C86 added; C1, C2, C3,
C4, C9, C49 and C85 reworded. 86 rows now, 37 the same before, 42 built, 5 kept, 2 not built.
Code and tests in EKB-0141, the examples in EKB-0142, docs, website and this ledger in EKB-0143.
The judgement calls are in `docs/DECISIONS-TO-REVIEW.md`, "Only Rust's URL forms".

| test | rows |
| --- | --- |
| `ekbatan/src/config/data_source.rs` unit tests (4 new in place of `a_url_that_is_not_read_says_why`; 2 renamed, `urls_give_the_dialect_and_properties` and `a_urls_settings_are_decoded`; 8 moved to Rust's forms) | C2, C3, C86 |
| `ekbatan/src/persistence/connect.rs` unit tests (1 new: `mariadb://` reaches mysql_async as `mysql://`) | C86 |
| `ekbatan/tests/config.rs` (3 new; Java's file refused for each of its three Java things, read once all three change; 2 new cases of a URL refused without its password) | C9, C49, C85, C86 |
| `ekbatan/tests/sqlite.rs` (1 new: `sqlite://relative.db` and `sqlite:///full/path.db`, from a child process in a folder of its own) | C86 |
| `wallet-example/tests/config_file.rs` (1 new: Java's JDBC URLs refused in YAML, TOML and JSON, for each database; the files in Rust's forms) | C86 |
| `wallet-example/tests/driver_settings.rs` (MariaDB's step 1 in `mariadb://`, the app's and the migrator's connections) | C86 |
| each SQLite example's test (2) | C86: the example's own file, its URL `sqlite://` |

## Result (2026-12-14): placeholders in the shell's form

The user's decision: "if the second one is the standard way, then change to the standard way for
rust". A Rust developer writes the shell's `${NAME:-fallback}`, which Spring's reading took as a
fallback starting with `-` (a password `-` loaded without an error). C58 changed. 86 rows now,
36 the same before, 43 built, 5 kept, 2 not built. Code and tests in EKB-0148, the examples in
EKB-0149, docs, website and this ledger in EKB-0150. The judgement calls are in
`docs/DECISIONS-TO-REVIEW.md`, "Placeholders in the shell's form". Checked the same day against
the shell, Docker Compose, OpenTelemetry's config spec, Vector, Quickwit and the Rust and Python
libraries (item 8 there): `$$` became one literal `$`, as everywhere else (EKB-0151; docs in
EKB-0152); the rest held.

| test | rows |
| --- | --- |
| `ekbatan/tests/config.rs` (2 new: a fallback used when the variable is unset or empty; Spring's form, the shell's other forms and bad names refused without the fallback; 4 moved to `${NAME:-fallback}`) | C58 |
| `wallet-example/tests/config_file.rs` (its `${STATEMENT_TIMEOUT:-1234}` in YAML, TOML and JSON) | C58 |
| `ekbatan/tests/config.rs` (1 new, EKB-0151: `$$` is one `$`, in the OpenTelemetry spec's cases; a `$$` in a variable's value or a fallback stays; no nesting) | C58 |
| each example's test (16 files, read with their fallbacks) | C58 |
