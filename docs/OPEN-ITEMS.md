# Open items (Java, Python, Rust)

Written 2026-12-26 at the user's request, updated 2026-12-27 after group 1 was done: every open problem in one place, each with enough detail to
decide it on its own. The numbers are the ones in the table printed in the conversation; keep them.

Each item says **who is wrong and what is lost** first, then how we know, the options and a
recommendation. "Proven by a run" means we ran it; "by reading" means we only read the code.

Where the runs came from:
- **The types check** (2026-12-26): 91 awkward values written by each port's real event writer into
  PostgreSQL and MySQL, turned into Kafka messages by Java's real Debezium transforms (JSON, Avro,
  Protobuf) and read by each port's real reader, in all 9 writer-to-reader directions (9,990
  comparisons, run twice). Its scripts and full report lived in a temporary folder that has since
  been cleared; the results below are the ones reported at the time.
- **The long-decimal run** (2026-12-26): the same check with 300- and 1,200-digit decimals added.

## Summary

| # | Port | Problem | Status |
|---|---|---|---|
| 1 | Rust | Durations were written as `[seconds, nanos]`, not `PT1.5S` | **Done** (EKB-0253..0258, not pushed) |
| 2 | Rust | NaN and Infinity quietly become null | **Done** (Rust EKB-0261..0263) |
| 3 | Rust | Decimals longer than 28 digits are quietly rounded | **Done** (2026-12-30, delegated): (a) refused, plus `BigInt`/`BigDecimal` as the app's choice (EVENT-FIELDS-LEDGER.md) |
| 4 | Rust | Reading an event into your own type refuses big whole numbers | **Done** (Rust `tree_to_value`, EKB-0264) |
| 5 | Java | Java loses the time offset when reading (`+03:30` becomes UTC) | **Done**: proven by a run (offset lost in Java's handler too); docs note; no library change |
| 6 | Java | The Protobuf transform's error says only "null" | **Done** (Java, uncommitted) |
| 7 | Java | Numbers over 1,000 digits: Java writes them, its own reader refuses them | Open (user's call) |
| 8 | all 3 | No single docs page lists what is lost between ports | **Done** in all 3 |
| 9 | all 3 | "Upgrading" notes sit inside pages new users read | **Done** in all 3 |
| 10 | Python | The typed reader accepts text in a number field | **Done**: Python and Rust read text in number fields as Jackson does |
| 11 | Rust | serde 1.0.229, locked in the workspace, was withdrawn from crates.io | **Done** (serde 1.0.230, pin-project-lite 0.2.19) |
| 12 | Python | Bug 15: four kinds of cron pattern run differently from Java | **Done**: every cron style read as cron-utils reads it (Python EKB-0650) |
| 13 | Java, Python | MySQL may lose fractions of a second in a multi-row update (fixed in Rust) | **Checked**: no bug in Java or Python; the tests stay |
| 14 | all 3 | Pulsar is offered in the docs but never run | **Done** in all 3 |
| 15 | all 3 | Code or config file: which wins differs per port | Open (user's call) |
| 16 | Python | Examples log in as the database's root user | **Done**: examples and the setup guide log in as `wallet` |
| 17 | Java | Maven examples leave a database container running after `./mvnw test` | **Done** (18 Maven examples) |
| 18 | Java | A renamed event schema in a native image | **Done**: native run passed, nothing needed changing |
| 19 | Java | Debezium end to end with a renamed event schema | **Done**: real Debezium run passed; script in `scripts/java-checks/` |
| 20 | Java | Quarkus and Micronaut: "your own bean wins over the key" | **Done** with a library fix (the starters' beans clashed) |
| 21 | all 3 | `WORRIES.md` still calls worry 5 "not started" | **Done** |
| 22 | Java | All recent Java work is uncommitted | The user's to commit |
| 23 | Python, Rust | Commits not pushed | Waiting for "push" (Python 20, Rust 47) |
| 24 | Java, Python | The next release | To decide |
| 25 | Java | 1.3.2 waits on Sonatype | The user's to publish |
| 26 | Java, Python | Time zone names never travel | **Done** as a docs line (types pages) |
| 27 | Java | Quarkus and Micronaut: the other starter beans clash with an app's own bean | **Done** (user's yes 2026-12-27), except Quarkus's two event jobs, documented |
| 28 | Java | The Avro transform refuses any event holding NaN or Infinity, Java's own too | **Done** (Java, uncommitted): takes `"NaN"`, `"Infinity"`, `"-Infinity"` as Protobuf does |
| 29 | Java | The Protobuf transform writes `0.0` for a number that is missing | **Done** as docs: `optional` or `DoubleValue` keeps it missing (run); no code change |
| 30 | Java | One PostgreSQL time-zone test fails now and then (539 vs 540 minutes) | Open (found 2026-12-27) |
| 31 | Python | Cron days that depend on leap years are not found after 2099 (croniter's years end there) | Documented (found 2026-12-27) |
| 32 | Java | The Avro transform cuts `1.5` to `1` in an `int` or `long` field, without an error; Protobuf refuses it | **Done** (2026-12-27, Java uncommitted): refused, naming the field |
| 33 | Rust | Daily and cron schedules ignored `TZ` (they took `/etc/localtime` only) | **Done** (2026-12-31, EKB-0291/0292, not pushed): `TZ` first, as in Java |
| 34 | Python | `TZ=:America/New_York` and `posix/America/New_York` give the system's zone, not New York | Open (found 2026-12-31) |

Decided and therefore not in the list: worry 4 (nothing deletes old event rows) is left as it is
(user, 2026-12-25); the jobs do not filter by `namespace` (user chose docs only, 2026-12-26);
Avro's `string` field takes a number's text, like Protobuf (user, 2026-12-27; built, see
`AVRO-FOLLOWS-PROTOBUF-LEDGER.md`).

---

## 1. Rust writes durations in its own shape

- **Who is wrong / what is lost:** Rust. A duration in a Rust event is written as `[1, 500000000]`
  (seconds, nanoseconds). Java and Python write `PT1.5S`. Each side refuses the other's, and Java's
  Avro and Protobuf transforms refuse Rust's, so an event with a duration can't leave a Rust service
  through Kafka at all.
- **How we know:** proven by a run (types check): every direction to or from Rust was refused.
- **Fix:** Rust writes exactly Java's text (`PT0S`, `PT1.5S`, `PT-1.5S`, `PT26H3M4.000005S`) and
  reads what Java reads, for chrono's `TimeDelta` and Rust's own `std::time::Duration`, attached by
  `#[model_event]` / `#[action_params]` automatically, like the other Java-shaped types.
- **Status: done** (2026-12-26, EKB-0253..0258, not pushed). Rust writes Java's exact text and
  reads what Jackson reads. Proven by runs: Rust matches 2,029 Java-written durations; Java read all
  516 Rust-written ones; Python read 389 to the microsecond and refused 127 past its 999,999,999-day
  limit; Java's Avro and Protobuf transforms took Rust's rows on PostgreSQL, MySQL and MariaDB; with
  the new code switched off, all of these fail. Re-runnable: `scripts/durations-twins/run.sh`,
  `scripts/events-twins/streaming/run.sh`. Differences kept on purpose: a `std::time::Duration`
  longer than Java's limit is refused when writing; `1e30` seconds is refused where Jackson silently
  gives a wrong value.

## 2. Rust turns NaN and Infinity into null

- **Who is wrong / what is lost:** Rust. A `f64` holding NaN, Infinity or -Infinity is written as
  `null`, with no warning: the value is lost. Java and Python write the text `"NaN"`, `"Infinity"`,
  `"-Infinity"`; Rust's reader refuses that text, so Java's and Python's NaN can't be read in Rust.
- **How we know:** proven by a run (types check): Rust to Java and Rust to Python arrive as null;
  Java to Rust and Python to Rust are refused.
- **Options:** (a) write and read the text the way Java does; (b) refuse NaN and Infinity when
  writing, with a message naming the field.
- **Recommendation:** (a), so all three ports agree and nothing is lost.
- **Size:** small (Rust's JSON writer and reader, tests, docs).

## 3. Rust rounds decimals longer than 28 digits

- **Who is wrong / what is lost:** Rust. Rust's decimal type holds at most 28 significant digits.
  A longer number is rounded silently:
  `0.123456789012345678901234567890...` (300 digits) becomes `0.1234567890123456789012345679`, and
  `-987654321.0987654321...` becomes `-987654321.0987654321098765432`. Java and Python keep all 300
  digits. A Rust service can't even create such a value, so as a writer it never sends one; as a
  reader it quietly changes what Java or Python sent.
- **How we know:** proven by a run (the long-decimal run), in JSON, Avro and Protobuf.
- **Options:** (a) refuse a decimal Rust can't hold, with a message naming the field; (b) keep
  rounding and document it (the Rust docs already mention the 28-digit limit); (c) switch Rust to an
  unlimited-precision decimal type (big change, every app's types change).
- **Recommendation:** (a). It matches how Avro and the rest of Ekbatan behave: refuse rather than
  change a number. The user's call.
- **Done (2026-12-30, in the delegated event-fields work; see `EVENT-FIELDS-LEDGER.md`):** (a),
  and (c) as the app's choice rather than a switch. Ekbatan's reader (`ekbatan::json::number`,
  which `#[model_event]` and `#[action_params]` put on a `Decimal`) refuses a number a `Decimal`
  can't hold exactly; zeros at the end past the 28th place are dropped, which changes no number.
  An app that needs every digit uses bigdecimal's `BigDecimal` (or num-bigint's `BigInt` for whole
  numbers past `i128`): the macros give those `ekbatan::json::big_number`, which writes them as
  JSON numbers, every digit, in Java's `BigDecimal.toString()` form. Ekbatan depends on neither
  crate. rust_decimal's own serde, in a consumer's type without Ekbatan's module, still rounds:
  documented, with the module that refuses instead.

## 4. Rust: reading an event into your own type refuses big whole numbers

- **Who is wrong / what is lost:** Rust. When a Rust consumer turns the event's JSON object into its
  own type (`serde_json::from_value`), a whole decimal above about 18 billion billion (2^64) is
  refused: "invalid type: integer `12345678901234567890123456790` as u128, expected a Decimal". This
  happens even with a number Rust itself wrote.
- **How we know:** proven by a run (types check, Rust to Rust).
- **Fix:** a method on Rust's reader that turns the payload into your type straight from the text,
  so no number goes through a limited integer on the way.
- **Recommendation:** do it. Small.

## 5. Java loses the time offset when reading

- **Who is wrong / what is lost:** Java. A time with an offset, such as `2026-03-14T14:00+03:30`,
  comes back in Java as `2026-03-14T10:30Z`: the same moment, but the offset is gone. Python and Rust
  keep `+03:30`. The cause is a Jackson setting that is on by default
  (`DateTimeFeature.ADJUST_DATES_TO_CONTEXT_TIME_ZONE`).
- **How we know:**
  - Kafka readers: proven by a run (types check): JSON messages read in Java lose the offset (Python
    to Java and Rust to Java); turning the setting off in the reader keeps `+03:30` (run).
  - Java's own local event handler: **by reading only**. The handler turns an event back into your
    class with the Jackson mapper of your Spring, Quarkus or Micronaut app, which has the same default.
    So a Java handler in the same service probably loses the offset too. Not run yet.
- **Why it matters:** an app that stores the user's local offset (a booking at 14:00 Tehran time)
  gets it back as 10:30 UTC in Java only.
- **Options:** (a) docs only: tell Kafka consumers to turn the setting off; (b) also make Ekbatan
  keep the offset where it reads events itself (the local event handler), without changing the app's
  own mapper; (c) leave it and document.
- **Recommendation:** prove the local-handler case by a run first; if it loses the offset, (b).

## 6. Java's Protobuf transform gives an error without the field

- **Who is wrong / what is lost:** Java. When the Protobuf transform can't convert a value, the
  error is only `InvalidProtocolBufferException: null`: nothing says which event or field. The Avro
  transform already names the field ("Field '...bigDecimal' has value ..., which does not fit scale
  18 without rounding").
- **How we know:** proven by a run (types check: Rust's durations hit it).
- **Why it matters:** a refused message stops the Debezium connector by default; without the field
  name the user has to guess what broke.
- **Recommendation:** name the event type and field, as the Avro transform does. Small.

## 7. Java writes numbers its own reader refuses

- **Who is wrong / what is lost:** Java. A decimal with more than 1,000 characters is saved fine
  by Java's writer (PostgreSQL and MySQL keep every digit), but Java's own JSON reader and the Avro
  transform refuse it: "Number value length (1200) exceeds the maximum allowed (1000, from
  `StreamReadConstraints.getMaxNumberLength()`)". Jackson has this limit to protect against slow
  parsing of huge numbers. Python reads it; Protobuf (number as text) carries it Java to Java.
- **How we know:** proven by a run (the long-decimal run, 1,200 digits).
- **Options:** (a) raise the limit in Ekbatan's own readers and transforms, so what Java writes Java
  reads (the event data comes from the app's own database); (b) refuse such numbers when writing, so
  nothing is saved that can't be read; (c) document the limit.
- **Recommendation:** the user's call; (a) or (b) both give one consistent rule, (c) leaves the trap.

## 8. No single docs page lists what is lost between ports

- **What is missing:** the limits are known (from the runs) but written down nowhere for users:
  - Python keeps microseconds only (nanoseconds are cut without warning) and years up to 9999
    (year 10000 is refused);
  - Rust: 28-digit decimals (item 3), whole numbers up to 128 bits, no time zone names;
  - time zone names never travel (item 26);
  - Avro: times keep microseconds only (Java to Java too); decimals come back at the schema's scale
    (`120.50` becomes `120.500000000000000000`, the same number); a decimal that doesn't fit the
    schema is refused;
  - Protobuf: an empty list and a missing list look the same;
  - PostgreSQL: text containing the zero character (`\u0000`) is refused, so the whole action fails,
    in every port; `-0.0` comes back as `0.0`;
  - for unlimited precision, carry the number as text: text arrives unchanged in every port and
    format, at any length (see item 3 and the long-decimal run).
- **Recommendation:** one "Types across ports" page in each port's docs and website, written for
  new users.

## 9. "Upgrading" notes inside pages new users read

- **What is wrong:** the user's rule (2026-12-26) is new users first, but the main pages still carry
  notes for people upgrading from older versions:
  - Java (8): `events/event-streaming.md` (two "Changed in 1.0.0" notes, two "Upgrading from 1.0.0"
    notes), `events/local-event-handler.md` (handler time limit), `database/connecting.md` (from
    1.2.0: timeouts were milliseconds), `database/tables/events.md` (MySQL `JSON` columns),
    `database/tables/scheduled-tasks.md` (`TIMESTAMP(6)` table);
  - Python (4): `events/local-event-handler.md` (time limit), `database/tables/events.md` (existing
    MySQL database), `database/tables.md` (two "Tables already in ..." sections);
  - Rust (1): `reference/events/local-event-handler.md` (time limit). Rust was never published, so
    nobody can be upgrading.
- **Recommendation:** move them into one "Upgrading" page per port (by version, with a short link
  from the place they were), and delete Rust's.

## 10. Python's typed reader accepts text in a number field

- **Who is wrong / what is lost:** Python is too lenient: a field declared as a number accepts
  `"5"` without complaint.
- **How we know:** seen in the types check.
- **Recommendation:** low priority. First check what Java's reader does with the same input, then
  match Java (Java's Jackson may accept it too, in which case nothing changes).

## 11. Rust's workspace locks a withdrawn serde version

- **What is wrong:** `Cargo.lock` holds serde 1.0.229, which has been withdrawn ("yanked") from
  crates.io. Existing builds keep working, but a withdrawn version is a warning sign and new
  dependency resolution avoids it.
- **Recommendation:** update serde to the newest version that isn't withdrawn, run the checks.
  Small.

## 12. Python bug 15: cron patterns differ from Java

- **Who is wrong:** Python. Four cron styles are handed to the croniter library as written (SPRING53,
  SPRING, UNIX, CRON4J) and differ from Java's cron-utils on four kinds of pattern:
  - `6/1` in the day-of-week field: Saturday and Sunday in Java, Saturday only in Python;
  - `1#0` and `1#7`: Java takes them (and they never run), Python refuses them;
  - `L` in SPRING (not SPRING53): Java refuses it, Python takes it;
  - `7` in a CRON4J day-of-week: Java refuses it, Python takes it.
  QUARTZ is not affected.
- **How we know:** proven by a twin run (2026-12-15): of 272 edge cases, 224 match Java on croniter 7.
- **Why it matters:** a distributed job scheduled with one of these patterns runs on different days
  in Python than in Java.
- **Recommendation:** match Java for these four (translate or refuse before handing to croniter),
  with the 272-case twin run as the test.

## 13. MySQL fractions of a second in a multi-row update (Java, Python unchecked)

- **What we know:** Rust had a bug: on MySQL, updating several rows in one statement lost the
  fractions of a second of `DATETIME(6)` / `TIME(6)` columns in **all** rows when one row's value was
  empty (NULL). It was found and fixed in Rust (2026-12-19). Java and Python have never been checked
  for the same thing.
- **Why it matters:** if they have it, times are silently cut to whole seconds.
- **Recommendation:** check it by a run in Java and Python on MySQL and MariaDB; fix only if found.

## 14. Pulsar is offered but never run (worry 6)

- **What is wrong:** the streaming docs name Debezium Server with a Pulsar sink, and Pulsar IO, as
  options ("the SMTs and the `ActionEvent` schemas are broker-agnostic"). Nothing has ever run it.
- **Options:** (a) run it once end to end; (b) say in the docs that it is expected to work but not
  tested; (c) remove it from the docs.
- **Recommendation:** (b) now; (a) belongs to the cross-port standard project idea, if it is started.

## 15. Code or config file: which wins differs per port

- **What is wrong:** when an app sets a handling setting both in code and in the config file:
  - Python: the code wins;
  - Rust: the app applies the file with `LocalEventHandlerConfig::handling_job(job)`, so whatever the
    app does last wins (the file can override what the code set);
  - Java: the starters build the job from the config, and an app's own job bean replaces it (code
    wins).
  This was there before the handler time limit; the time limit just showed it.
- **Options:** (a) one rule everywhere: code wins over the file, the file over the default (Rust
  changes); (b) leave it and document each port's rule.
- **Recommendation:** (a). The user's call.

## 16. Python's examples log in as root

- **What is wrong:** the 12 Python MySQL/MariaDB examples log in as the database's root user. The
  docs, and the Java and Rust examples, use an app user (`wallet`) allowed only its own database and
  `wallet_eventlog`.
- **Why it matters:** people copy examples; root hides missing grants until production.
- **Recommendation:** use an app user with the narrow grant, like Java and Rust; run one MySQL and one
  MariaDB example.

## 17. Java's Maven examples leave a container running

- **What is wrong:** in the Maven examples, `./mvnw test` starts a database container for code
  generation and leaves it running: the pom stops it only at `prepare-package`, which `test` never
  reaches. It was like this before the recent changes.
- **Recommendation:** stop it in a phase `test` reaches (right after code generation). Small.

## 18. A renamed event schema in a Java native image is untested

- **What is missing:** the schema setting works in Java by rendering queries through a copy of jOOQ's
  settings (a rename mapping). Native images can break code like that (reflection), and compiling it
  already prints three harmless warnings about jOOQ's settings classes. Nobody has run a native image
  with a renamed schema.
- **Recommendation:** run one native example once with `eventlog-schema` set (e.g. the MySQL native
  example, which now uses `wallet_eventlog`).

## 19. Debezium end to end with a renamed event schema is untested

- **What is missing:** the docs explain the include lists and topic names for a renamed schema
  (`<prefix>.orders_eventlog.events`), but no real Debezium has been run against it.
- **Recommendation:** one real run; fits the cross-port standard project if it is started.

## 20. Quarkus and Micronaut: "your own bean wins" untested

- **What is missing:** that an app's own `ShardingConfig` / `DatabaseRegistry` bean replaces the
  config key is tested in Spring only. Quarkus's and Micronaut's tests stop at reading the key (their
  test setups have no PostgreSQL driver).
- **Recommendation:** add the two tests.

## 21. `WORRIES.md` still calls worry 5 "not started"

- **What is wrong:** worry 5 (a handler that never returns stops all handling) is fixed: the handler
  time limit is built in all three ports (Java uncommitted, Python EKB-0637/0638, Rust
  EKB-0237..0240). The worry list still says "fix or document still to choose / not started". The
  user had said not to add the time limit to the worry list, so it was left untouched.
- **Recommendation:** mark worry 5 fixed, pointing at `docs/HANDLER-TIMEOUT-LEDGER.md`.

## 22. Java: the recent work is uncommitted

- **What it is:** everything since 1.3.2 sits uncommitted in the Java working tree (Java commits are
  the user's):
  - MySQL event columns as checked text (library + migrations + docs);
  - exact numbers on every step (`ExactJsonMapper`, the JSON converters, readers, Avro transform);
  - the MySQL/MariaDB handling index `(state, next_retry_at)`;
  - the handler time limit, and the "please stop" (interrupt) fix in both jobs;
  - the corrected retention-window javadoc;
  - the event tables' schema setting (`eventlog-schema`);
  - docs: one app per process, "nothing deletes old rows", new users first;
  - the 24 MySQL/MariaDB examples on `wallet_eventlog` with narrowed grants.
- **Recommendation:** one commit per topic above, in that order. The user commits.

## 23. Python and Rust: commits not pushed

- **What it is:** Python has 12 commits not pushed (EKB-0633..0644); Rust has 29 (EKB-0224..0252),
  plus item 1's commits when they land.
- **Recommendation:** push when the user says; watch CI.

## 24. The next release

- **Proposed:** Java 1.4.0 and Python 0.4.0. The middle number because behaviour changes: Java's JSON
  converters now give exact decimals for the app's own JSON columns too, `-0.0` in a `double` field
  comes back as `0.0`, MySQL event tables change from `JSON` to text (existing tables need the
  upgrade step), and handler calls now stop after one minute by default.
- **Order:** push, CI and the heavy verification green, then tag and publish.
- **Sonatype limit:** Sonatype's free plan allows about 1,000 files a month and one Java release is
  about 510 files, so only one Java release fits per month. Java 1.3.2 is already waiting for January
  (item 25). Publishing 1.4.0 in the same month needs Sonatype's open-source limit review (the user's
  to request), or 1.3.2 is skipped and 1.4.0 (which contains everything in 1.3.2) goes out instead.
- **Rust:** not published anywhere yet; whether and when is a separate decision.

## 25. Java 1.3.2 waits on Sonatype

- **What it is:** Java 1.3.2 (pool timeout and connection max lifetime) is built and waiting. It
  could not go out in December because Sonatype's monthly file limit was used up; usage resets on
  2027-01-01. Then the release workflow is re-run for the tag and the user presses Publish on
  central.sonatype.com (that click is the user's only).
- **Also open from before:** the live site and README still name a version that is not on Maven
  Central; asked earlier whether to point them back at 1.3.0 until the release.
- **Decision needed:** publish 1.3.2 in January, or skip it in favour of 1.4.0 (item 24).

## 26. Time zone names never travel

- **Who is wrong / what is lost:** Java and Python (by design of their defaults). A time with a zone
  name, such as `2026-03-14T15:09:26+03:30[Asia/Tehran]`, is written with the offset only
  (`+03:30`); the name `Asia/Tehran` is lost, and with it the daylight-saving rules. Java reading it
  back then also loses the offset (item 5). Rust has no zone names at all (it would need the
  chrono-tz library).
- **How we know:** proven by a run (types check): zone names arrive in no direction.
- **Options:** (a) carry the name (Jackson can write `[Asia/Tehran]`; Python and Rust readers would
  have to read it, Rust would need chrono-tz); (b) document "offsets only" and advise storing the
  zone name in its own text field when it matters.
- **Recommendation:** (b), simple and honest; the user's call.

---

## Group 1 done (2026-12-27)

The user approved group 1 on 2026-12-26 (items 2, 4, 5, 6, 8 to 14, 16 to 21, 26). Each was settled
by a run; the proof per item is in the ledgers: `docs/FINISH-JAVA-LEDGER.md` (Java, uncommitted in
the Java repo), `ekbatan-py/docs/FINISH-LEDGER.md` (EKB-0645..0652) and
`docs/FINISH-RUST-LEDGER.md` (EKB-0260..0269). Items 3, 7 and 15 are left for the user.

## 27. Quarkus and Micronaut: the other starter beans clash with an app's own bean

- **Who is wrong:** Java's Quarkus and Micronaut starters. Item 20's run showed an app's own
  `ShardingConfig` or `DatabaseRegistry` bean clashed with the starter's (Micronaut: "Multiple
  possible bean candidates"; Quarkus would not build). Those two are fixed (`@Secondary`,
  `@DefaultBean`). The starters' other beans (Clock, JsonMapper, ActionExecutor, the jobs
  connection and others) still clash; Spring's give way.
- **Recommendation:** the same one-line change on each, with a test each.
- **Done 2026-12-27** (user said yes; Java, uncommitted). A run first proved every clash: Micronaut
  12 of 12 ("Multiple possible bean candidates"), Quarkus 12 of 12 (app won't build). Now Micronaut
  lets an app replace all 12 (10 `@Secondary`, the two event jobs `@Requires(missingBeans=...)` so the
  replaced one disappears, as in Spring). Quarkus lets an app replace 10 (`@DefaultBean`). Its two
  event jobs are kept as they were: with `@DefaultBean`, any job of the app's own made Quarkus drop
  both from the job list and no events were handled (run). A test guards it and the Quarkus page says
  so. Tests: Micronaut 78/78, Quarkus 69/69, Spring 53/53, DI integration 8/8, 20/20, 32/32; Quarkus and
  Micronaut examples 5/5 each. Docs: step "Replace one of Ekbatan's beans" on both wiring pages.

## 28. Java's Avro transform refuses events holding NaN or Infinity

- **Who is wrong / what is lost:** Java's Avro transform refuses any event with a `double` holding
  NaN or Infinity, Java's own rows included, so such an event can't go through Avro at all.
  Protobuf carries them. Found by the Rust helper's run (item 2).
- **Recommendation:** check whether Avro's `double` can carry them (it can hold NaN as a binary
  value) and make the transform pass them; otherwise document it on the types page.
- **Done 2026-12-27** (user: "follow the protobuf model"; Java, uncommitted). The Avro transform
  takes exactly the texts Protobuf takes in a `double` or `float`: `"NaN"`, `"Infinity"`,
  `"-Infinity"`. Other spellings (`"nan"`, `"+Infinity"`, `"Inf"`, ...) are refused by both (run:
  `scripts/java-checks/avro-follows-protobuf/run.sh`). Proven end to end in the real Debezium test
  and by the Python and Rust readers (EKB-0659, EKB-0278). Docs in all three ports say it arrives
  with Java's next release. Ledger: `AVRO-FOLLOWS-PROTOBUF-LEDGER.md`.

## 29. Java's Protobuf transform writes `0.0` for a missing number

- **Who is wrong / what is lost:** with a number field set to `null` in the row, Java's Protobuf
  transform quietly wrote `0.0`. A missing value becomes a real-looking zero. Found by the Rust
  helper's run. It may come from Protobuf itself (a plain `double` field has no "missing").
- **Recommendation:** check by a run with `optional double` in the schema; if that keeps it
  missing, say so in the docs; if not, fix the transform.
- **Done 2026-12-27, docs only.** Run (twin check cases 29.1-29.9): with `optional double` and
  with `google.protobuf.DoubleValue`, a `null` and a left-out field both arrive as not set; a set
  `0` stays set. Only a plain `double` turns `null` into `0.0`, proto3's own rule for a field
  without presence. The Protobuf docs in all three ports now say: a number that can be null needs
  `optional` (or a wrapper type). No change to the transform.

## 30. A Java PostgreSQL time-zone test fails now and then

- **What:** an unchanged PostgreSQL time-zone test failed once (539 vs 540 minutes) and passed 3 of
  3 on rerun. Probably a timing edge in the test.
- **Recommendation:** find the cause and make the test steady.

## 31. Python cron: leap-year days after 2099

- **What:** a February day that depends on leap years (`L`, the last day) is not found after 2099,
  because croniter's years stop there. Java goes on. Documented in `PORTING.md`.
- **Recommendation:** leave it documented.

## 32. Java's Avro transform cuts a fraction off in a whole-number field

- **Who is wrong / what is lost:** Java's Avro transform. A payload number with a fraction in an
  Avro `int` or `long` field is cut without an error: `1.5` arrives as `1`, `2.5` as `2`. The
  Protobuf transform refuses it ("Not an int32 value: 1.5"). Jackson's `canConvertToInt` checks
  only the range, and `intValue()` then drops the fraction. `1.0` and `1e2` are whole and fine in
  both.
- **How we know:** the twin check's survey, cases S.6 and S.7
  (`scripts/java-checks/avro-follows-protobuf/run.sh`, `AVRO-FOLLOWS-PROTOBUF-LEDGER.md`).
  Ekbatan's writers never put a fraction in a whole-number field of the same event, so it needs a
  schema that disagrees with the event class.
- **Options:** (a) refuse it, naming the field, as Protobuf does and as the transform already
  refuses a number too big for the field; (b) leave it and document it.
- **Recommendation:** (a): the transform's own rule is that a value that doesn't fit fails.
- **Done (2026-12-27, Java uncommitted):** (a), under the transform's own rule that a value that
  doesn't fit fails. A fraction in an `int`, `long`, timestamp or date, or a number past the range,
  is refused naming the field; `1.0` and `1e2` pass. The same check caught one more silent change: a
  number past a `double`'s or `float`'s range (`1e400`, `3.5e38`) turned into Infinity, and is now
  refused too, as in Protobuf. A fraction in a union of `int` and `double` now goes to the `double`.
  Tests: Avro transform module 101 of 101; twin check 89 of 89 (S.6, S.7, S.11, S.12 now refused by
  both, new case 32.1). Docs: Java's streaming page and its website copy.

## 33. Rust: daily and cron schedules ignored `TZ`

- **Who is wrong / what is lost:** Rust. A daily or cron schedule given no zone takes the
  machine's, and Rust asked only the system's setting, which on Linux never reads `TZ`. In a
  container started with `TZ=America/New_York` (most images say UTC in `/etc/localtime`), a job
  set for 02:00 ran at 02:00 UTC, where Java and Python run it at 02:00 in New York. The clock and
  every stored time are UTC and were never affected.
- **How we know:** a run in a Linux container: Java 25 said `America/New_York`, `date` said EST,
  Rust said `Etc/UTC`.
- **Done (2026-12-31, EKB-0291/0292, not pushed):** `TZ` first, as in Java, then the system's
  setting, then UTC; the same run now gives Java's answer for every `TZ` that names a zone. A
  `TZ` that names no zone gets a warning and the system's setting, as in Python. A new CI job runs
  the scheduler's tests and the jobs tests with `TZ=America/New_York`. Decisions:
  DECISIONS-TO-REVIEW.md, "The machine's zone reads `TZ` first".

## 34. Python passes over neither `:` nor `posix/` in `TZ`

- **Who is wrong / what is lost:** Python. Java reads `TZ=:America/New_York` and
  `TZ=posix/America/New_York` as New York (the C library takes the first form too). Python's
  `system_default_zone()` warns "TZ names a zone this platform does not have" and takes the
  system's zone, so a daily or cron job runs in that zone instead.
- **How we know:** a run of Python's `system_default_zone()` (2026-12-31): both gave the Mac's own
  zone, with the warning. Java's answers come from item 33's container run; Rust now gives Java's.
- **Recommendation:** pass over a leading `:` and then `posix/`, as Java and Rust do, with tests.
