# MySQL and MariaDB: several hosts

The user's decision of 2026-12-18 ("yes"): MySQL and MariaDB get several hosts in one URL, tried
in turn, as PostgreSQL has them (row 8 of the 2026-12-14 report: several hosts and a read-only
check). First the rules of Java's two drivers are measured, the versions Ekbatan Java uses:
MySQL Connector/J 26.10.0 and MariaDB Connector/J 4.0.0. Then the rules are built here and the
same cases run again on both sides.

Judgement calls go to DECISIONS-TO-REVIEW.md ("MySQL and MariaDB: several hosts").

## Steps

| step | what | status |
| --- | --- | --- |
| M0 | this ledger | done |
| M1 | measure Java's drivers on the cases below: MySQL 8.4 and MariaDB 11.8 (CI's images) and fake servers | done |
| M2 | the rules for Ekbatan, from M1; the URL forms; the read-only check; the messages | done |
| M3 | build: the URL's host list, one set of mysql_async options per host and per address (`resolved_ips`, the name kept for the certificate check), the walk shared with PostgreSQL's, the rules, the read-only check | done |
| M4 | tests: unit (fake servers), integration on MySQL and MariaDB (app, migrator, jobs), each host's own certificate name | done |
| M5 | the cases again, Ekbatan beside Java | done |
| M6 | docs, website, DB-CONFIG-LEDGER.md C4, DECISIONS-TO-REVIEW.md | done |
| M7 | commits: EKB-0181 code and tests, EKB-0182 docs; not pushed | done |

## Cases (M1, measured 2026-12-18)

Host 1 is the case's own; host 2 is a live server unless the case says otherwise. "next" means
the driver went on to host 2 and connected; "stop" means it gave up without trying host 2.
Connector/J 26.10.0 with `jdbc:mysql://h1,h2/db` (its failover form) on MySQL 8.4.13; MariaDB
Connector/J 4.0.0 with `jdbc:mariadb://h1,h2/db` (plain) and `jdbc:mariadb:sequential://` (its
failover form) on MariaDB 11.8.10. A connect limit of 2 s (`connectTimeout=2000`; Ekbatan's
`connect_timeout=2`) unless the case says otherwise. The last column (M5): Ekbatan for Rust with
`mysql://h1,h2/db` and `mariadb://h1,h2/db`, the same on both databases. Harness:
`HostsTwin.java`, `fake_mysql.py`, `cases.py`, `cases_rust.py` and `zz_mysql_hosts_twins.rs`
(session scratchpad, `mysqlhosts/`).

| id | host 1 | Connector/J | MariaDB plain | MariaDB sequential | Ekbatan |
| --- | --- | --- | --- | --- | --- |
| H1 | refuses the connection | next | next | next | next |
| H2 | no DNS finds it | next | next | next | next |
| H3 | takes the connection and never answers | stuck: `connectTimeout` bounds only reaching the server; with `socketTimeout=2000`, next after 2.4 s | next after 2.3 s | next after 2.3 s | next after 2.0 s |
| H4 | the same, no connect limit | stuck (cut at 15 s) | stuck (cut at 15 s) | stuck (cut at 15 s) | stuck (cut at 15 s) |
| H5 | hangs up at once | next | next | next | next |
| H6 | answers with something that is not MySQL (an SSH banner) | next | next | next | next |
| H7 | wrong password (1045) | next | next | stop | stop |
| H8 | no such database (1049) | next | next | stop | stop |
| H9 | too many connections (1040), during the login (08004) | next | next | next | next |
| H9b | too many connections, every slot taken, the admin's too: 1040 in place of the greeting, without a state (the bytes: `ff`, 1040, `Too many connections`) | next (state from its code table: 08004) | next | stop (`SQLException[HY000/1040]`) | next (state from MySQL's code table, as Connector/J) |
| H10 | only reads (`read_only=ON`) | connects to it | connects to it | connects to it | next (the read-only check) |
| H11 | offline mode (3032) | next | (MariaDB has none) | (none) | next |
| H12 | TLS required, the server has none | next | next | next | next |
| H13 | a certificate that fails the name check | next | next | next | next |
| H14 | a name whose first address never answers | stuck; with `socketTimeout`, an error: the second address not tried | an error after 2.1 s: the second address not tried | stuck (retries) | the second address after 2.0 s |
| H15 | a name whose first address gives no reply at all | an error after 2.1 s: a connect timeout ends the host | the second address after 1.3 s | the second address after 1.3 s | the second address after 2.0 s |
| H16 | a name whose first address refuses | the second address | the second address | the second address | the second address |
| H17 | a name whose first address refuses the login | an error | an error | an error | an error (the driver's own) |
| H18 | every host fails | one error, the last tried (`retriesAllDown=1`; by default 120 rounds) | the last host's error | the first host's (`retriesAllDown=1`: one try in all; by default 120 tries) | every try's reason, each host by its place |
| H19 | a random order, 20 connections | `jdbc:mysql:loadbalance://`: 8 and 12 | `loadbalance:`: 10 and 10 | `loadbalance:`: 10 and 10 | no random order: host 1, 20 times |
| H20 | after going on to host 2 | the connection is read-only (`failOverReadOnly`), writes refused by the driver | as any | as any | as any |
| H22 | shutting down (fake: 1053 in place of the greeting, its state sent too) | next | next | next | next |
| H23 | too many connections (fake: 1040 in place of the greeting, its state sent too) | next | next | next | next |
| H24 | wrong password (fake: a greeting, then 1045 after the login) | next | next | stop | stop |
| H25 | host 1 refuses the connection, host 2 refuses the login, host 3 live | stop at host 2 | next | stop at host 2 | stop at host 2 |

MariaDB Connector/J 4.0 turns TLS on by default: against the fake servers (no TLS) the MariaDB
cases ran with `sslMode=disable`, so each failed on its own error, not on TLS (H24 first ran with
TLS on and read "next" in the sequential form: the missing TLS, not the login; run again without,
it stops). MariaDB's smallest `max_connections` is 10: H9 held ten connections, H9b ten and one
admin's. The fakes of H22 and H23 send the state after the code, which a real server does not in
place of its greeting (H9b's bytes): MariaDB's `sequential:` form reads that state and goes on;
without it (H9b) it stops.

**The rules, from the drivers' source:**

- Connector/J (`FailoverConnectionProxy`): any error at host 1 starts the failover; from then on
  only a communications error or SQLSTATE `08...` goes on to the next host, any other error
  stops; a round of failures is tried again up to `retriesAllDown` (120) times, 250 ms apart.
  A connection to a host after the first is made read-only (`failOverReadOnly=true`). A host
  name's addresses (`StandardSocketFactory`): the next only after a refusal; a connect timeout
  ends the host. `connectTimeout` bounds the TCP connect alone; the greeting waits for
  `socketTimeout`, none by default.
- MariaDB plain (`NonRegisteringDriver.connect`): any error goes on to the next host; the last
  host's error is thrown. Sequential (`MultiPrimaryClient`): only a connection error
  (`SQLNonTransientConnectionException`, SQLSTATE `08...`) or a timeout goes on, any other error
  stops; a host that failed is skipped by later connections for a while (its deny list); up to
  `retriesAllDown` (120) tries. A host name's addresses (`ConnectionHelper.connectSocket`): any
  connect failure goes on to the next; one `connectTimeout` is shared among them, and the last
  address that worked is tried first next time. `connectTimeout` covers the greeting too.
- Neither asks a server whether it only reads.

## The rules for Ekbatan (M2)

Each item's reasons go to DECISIONS-TO-REVIEW.md.

1. **After a try fails** - the rule of both drivers' failover loops (Connector/J's after host 1,
   MariaDB's `sequential:` everywhere): a server not reached (refused, no address, no answer
   within `connect_timeout`) - the name's next address, then the next host; a server reached
   that fails before it answers the login (hangs up, is not MySQL, TLS fails or is missing where
   required, a certificate fails the check) - the next host; a server that answers "not now"
   (SQLSTATE `08...`: too many connections, shutting down; and MySQL's offline mode, 3032) - the
   next host; any other answer from the server (a wrong password, no such database, ...) -
   connecting stops there, the hosts after it untried.
2. **A server that only reads is passed over** (row 8's check): with several hosts, each new
   connection asks `SELECT @@global.read_only, @@global.innodb_read_only`; either on, the next
   host. On for the app's pool, the migrator and the jobs; off for a shard's `secondary_config`
   (a replica only reads). `target_session_attrs`, libpq's name as on PostgreSQL, changes it:
   `read-write` (check) or `any` (no check). With one host, no check unless `read-write`.
3. **Each address its own `connect_timeout`**, as on PostgreSQL: a host name's addresses are
   looked up by Ekbatan and tried in turn (`resolved_ips`), the name kept for the certificate
   check.
4. **Every try's reason** when no host connects, as on PostgreSQL.
5. **No retry rounds, no deny list, no remembered address**: each new connection walks the list
   from host 1, and the pool tries again for its caller until `pool_timeout`.
6. **No read-only marking** of a connection to a later host (Connector/J's `failOverReadOnly`):
   the check of item 2 instead.
7. **No random order** for MySQL and MariaDB (Java's `loadbalance:` form): not asked;
   `load_balance_hosts` stays PostgreSQL's.
8. **URL forms**: `mysql://h1:3306,h2:3307/db` and `mariadb://...`, in code and in config files;
   a host without a port is on 3306.

## Built (M3, M4, M5)

**Code** (`ekbatan/src/persistence/connect.rs`): the walk (`Setup::each_host`) is shared by
PostgreSQL and MySQL through `WalkHost`; `MysqlHost` per host of the URL (`mysql_host_urls`,
split as Ekbatan's own check reads the host part); `next_after_mysql` (item 1; an error that came
without its state takes the state of its code, `CONNECTION_EXCEPTIONS`, from Connector/J's table);
`only_reads` and `mysql_try` (item 2); a try at each address with `resolved_ips` (item 3); the
message `walk_failed` with `Rules::Java` (no "as with libpq"; the same words as PostgreSQL's
otherwise, "its server was reached but the connection failed"). The session's set-up (Ekbatan's
`SET`s, `init_command`) runs in each try, under its `connect_timeout`, as PostgreSQL's does: found
while writing the decisions, after it had first been left outside the walk, with no limit. The pool's role (`Role`): the app's
pools (`ConnectionProvider::from_config`), the migrator and the jobs write; a shard's
`secondary_config` reads (`ConnectionProvider::replica_from_config`, crate-only, from
`from_sharding_config`). `target_session_attrs` (`any` or `read-write`) checked by `validate`.
MySQL's tries are no longer under the outer timer: each address has its own `connect_timeout`.

**Measured on the way:** real servers send an error in place of the greeting without its state
(H9b); mysql_async then says HY000 (it reads that packet with no capabilities), as MariaDB
Connector/J does; Connector/J takes the state of the code. MariaDB 11.8 reads `read_only` as
`OFF`/`ON` when cast to text (the check reads 0/1 and `OFF`/`ON` alike). mysql_async's words for a
failed lookup are its own prefix twice (`Input/output error: Input/output error: failed to
lookup...`), kept.

**Tests:**

- `ekbatan` unit tests (persistence::connect): the URL split (`(host=a,port=1)` one host, an
  empty host as written), each host's own options and the read-only switch per role and per
  `target_session_attrs`, where the walk goes after each kind of failure (19 errors), the walk
  against fake MySQL servers (an error in place of the greeting, after the login, offline mode;
  the migrator's connection and the app's pool), each message exact.
- `wallet-example/tests/mysql_hosts.rs`, on two real servers of each, MySQL 8.4 and MariaDB 11.8:
  past a first host refused / not found / silent (YAML, TOML, in code; app and migrator); the jobs
  past a dead first host; the walk ended by a wrong password, an unknown database, and at host 2
  after a refused host 1; no connection to spare, during the login and in place of the greeting;
  a server that only reads passed over by the app and the migrator, taken with `any`, alone, and
  by a shard's secondary; localhost's addresses (silent, no reply, a login turned down); every
  host dead (each reason, no host name, no password in errors, `Debug` or logs); an
  `init_command` that fails ends the walk at host 1, one that sleeps is cut by
  `connect_timeout`.
- `wallet-example/tests/tls.rs`: `verify_identity` with a certificate for 127.0.0.1 alone, on
  MySQL and MariaDB: localhost alone refused by the name check; with 127.0.0.1 before or after
  it, the app and the migrations connect; a dead host then localhost, each reason.
- Broken on purpose, each caught: no state from the code (2 unit tests failed), no read-only
  check by default (1 unit test), the replica's pool as a writer's (the integration test).
