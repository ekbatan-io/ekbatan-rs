# Fixtures

Recorded from Java Ekbatan's default Jackson 3 mapper, by the ekbatan-py parity probe
(`ekbatan-py/parity-probes/G-domain-model/`, `JsonFormatsParityProbeTest.java` and
`JsonParityProbeTest.java`), and copied here unchanged except for trimming:

- `java_formats.txt`: `kind<TAB>input<TAB>what Jackson wrote`, one value per line.
  - `dbl`: a double, by its IEEE bits in hex (6000 of the probe's 20009).
  - `bd`: a BigDecimal as `unscaled,scale` (only those `rust_decimal` can hold: scale 0..=28,
    under 2^96).
  - `instant`: an Instant as `epochSeconds,micros` (years 1..9999).
- `java_times_bytes.txt`: the same, from a fresh run of `JsonFormatsParityProbeTest.java` on Java
  1.3.2 (2026-12-20), 1500 lines of each kind:
  - `ldt`: a LocalDateTime as `epochSeconds,micros`;
  - `odt`: an OffsetDateTime as `epochSeconds,micros,offsetSeconds` (offsets with seconds
    included);
  - `lt`: a LocalTime as nanos of the day;
  - `bytes`: a `byte[]` as hex (empty included).
- `java_event.json`: one event, every kind of field, as Jackson wrote it.
- `java.durations.txt`: from `scripts/durations-twins/run.sh --record` (Java Ekbatan af8bc16,
  1.3.2, its default Jackson 3 mapper), read by `tests/java_durations.rs`:
  - `write`: a `Duration` as `seconds,nanos`, and the JSON Jackson wrote for it (2,029 values);
  - `read`: an input of `scripts/durations-twins/inputs.txt`, and what Jackson read from it into a
    `Duration` field, by `readValue` and by the event handler's way (`treeToValue` on a tree read
    with `USE_BIG_DECIMAL_FOR_FLOATS`): `seconds,nanos`, `NULL`, or `REFUSED`;
  - `rust`: a duration as `seconds,nanos`, the text this port wrote for it, and what Java read
    from that text.
- `python.durations.txt`: the same run: what ekbatan-py read from this port's text, as its
  handler reads an event, in microseconds.
- `java.floats.txt`: from `scripts/floats-twins/run.sh --record` (Java Ekbatan af8bc16), read by
  `tests/java_floats.rs`: what Jackson wrote for a `double`, `Double`, `float` and `Float` (NaN and
  the infinities among them, and 4,000 values by their bits), what it read from
  `scripts/floats-twins/inputs.txt`, and what it read from this port's text.
- `python.floats.txt`: the same run: what ekbatan-py wrote for its doubles, and read from this
  port's text.
- `java.numbers.txt`: from `scripts/numbers-twins/run.sh --record` (Java Ekbatan af8bc16, Jackson
  3.1.8, JDK 25.0.1), read by `tests/java_numbers.rs`: `PROBE <field> <value> <result>`, what
  Jackson read from each value of `scripts/numbers-twins/inputs.txt` into each of Java's 14
  number types, the way Ekbatan's handler reads an event; `WHY` lines give each refusal's
  exception; `DIGITS` lines the Unicode digits Java's `Character.digit` reads.
- `python.jackson-numbers.txt`: ekbatan-py's `tests/fixtures/number_text/java.out` (EKB-0646,
  commit f1721112), copied unchanged: Jackson 3.1.8 reading its 54 values into `long`, `Long`,
  `double`, `Double` and `BigDecimal`, recorded by ekbatan-py's own probe.

Config files (`tests/config.rs`):

- `java_sharded.yml`: Java's `spring-boot-wallet-rest-gradle-sharded-pg` `application.yml`, with
  two changes named at its top (`application_name` for Java's driver's `ApplicationName`, and
  `${DB_PASSWORD}` for the password).
- `java_sharded.toml`: the same settings written in TOML.

Both keep Java's datasources as Java writes them, on purpose: the URL's key `jdbcUrl` (Ekbatan's is
`url`), its JDBC URLs (`jdbc:postgresql://`; Ekbatan's is `postgres://`) and `driverClassName`
(which means nothing here). The test reads each file as it is and expects it refused, then reads
it with all three changed.
