# Fixtures

Recorded from Java Ekbatan's default Jackson 3 mapper, by the ekbatan-py parity probe
(`ekbatan-py/parity-probes/G-domain-model/`, `JsonFormatsParityProbeTest.java` and
`JsonParityProbeTest.java`), and copied here unchanged except for trimming:

- `java_formats.txt`: `kind<TAB>input<TAB>what Jackson wrote`, one value per line.
  - `dbl`: a double, by its IEEE bits in hex (6000 of the probe's 20009).
  - `bd`: a BigDecimal as `unscaled,scale` (only those `rust_decimal` can hold: scale 0..=28,
    under 2^96).
  - `instant`: an Instant as `epochSeconds,micros` (years 1..9999).
- `java_event.json`: one event, every kind of field, as Jackson wrote it.

Config files (`tests/config.rs`):

- `java_sharded.yml`: Java's `spring-boot-wallet-rest-gradle-sharded-pg` `application.yml`, with
  two changes named at its top (`application_name` for Java's driver's `ApplicationName`, and
  `${DB_PASSWORD}` for the password).
- `java_sharded.toml`: the same settings written in TOML.

Both keep Java's URL key, `jdbcUrl`, on purpose: Ekbatan's is `url`, so the test reads each file
as it is and expects it refused, then reads it with that key renamed.
