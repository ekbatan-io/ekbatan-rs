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

Config files (`tests/config.rs`):

- `java_sharded.yml`: Java's `spring-boot-wallet-rest-gradle-sharded-pg` `application.yml`, with
  two changes named at its top (`application_name` for Java's driver's `ApplicationName`, and
  `${DB_PASSWORD}` for the password).
- `java_sharded.toml`: the same settings written in TOML.

Both keep Java's datasources as Java writes them, on purpose: the URL's key `jdbcUrl` (Ekbatan's is
`url`), its JDBC URLs (`jdbc:postgresql://`; Ekbatan's is `postgres://`) and `driverClassName`
(which means nothing here). The test reads each file as it is and expects it refused, then reads
it with all three changed.
