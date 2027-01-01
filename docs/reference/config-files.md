# Config files

The ekbatan section: shards, pools, jobs and the event handler, from one YAML, TOML or JSON file. You get the same objects you would build in code, with environment variables filled in, and no error ever shows a data source's values or a variable's.

`EkbatanConfig::load(path)` reads the `ekbatan` section of a config file and returns an
`EkbatanConfig`. The file's extension says the format: `.yaml` or `.yml`, `.toml`, or `.json`.

```rust
use ekbatan::{DatabaseRegistry, EkbatanConfig, Error};

let path = std::env::var("EKBATAN_CONFIG").unwrap_or_else(|_| "ekbatan.yaml".to_owned());
let config = EkbatanConfig::load(&path)?;
let sharding = config
    .sharding
    .as_ref()
    .ok_or_else(|| Error::Config("ekbatan.sharding is required".to_owned()))?;
let registry = DatabaseRegistry::from_sharding_config(sharding)?;   // AsyncDatabaseRegistry in async code
```

The examples in `ekbatan-rs-examples` start the same way, from an `ekbatan.toml` beside their
`Cargo.toml`; `axum-wallet-rest-sharded-pg` reads the same settings from an `ekbatan.yaml`,
laid out as Java's `application.yml`. `EkbatanConfig::load_json(path)` is the JSON reader,
whatever the file's name.

The section's layout and key names are Ekbatan for Java's `ekbatan:` section, written here in
snake_case (Java's camelCase is read too: see [Key spellings](#key-spellings)), with three
differences. A datasource's URL is under `url`, in Rust's forms (`postgres://`, `mysql://`,
`mariadb://`, `sqlite://`), as in Ekbatan for Python, which reads its own forms: Java's
`jdbcUrl`, its JDBC URLs and its `driverClassName` are refused. So in a Java service's
`application.yml`, rename `jdbcUrl` to `url`, write each URL in Rust's form
(`jdbc:postgresql://db:5432/wallet` is `postgres://db:5432/wallet`), and drop
`driverClassName`. And the driver settings in `data_source_properties` are named as the Rust
drivers name them (see [YAML](#yaml)). Anything outside `ekbatan` is left alone, so the file can hold your own
settings too.

A file gets the same checks as code. A URL with a login or a secret in it, a blank username, or a
driver setting named `password` is refused exactly as it is when you build the config in code.

## Formats

| extension | format | read with |
| --- | --- | --- |
| `.yaml`, `.yml` | YAML 1.2 | the `serde-saphyr` crate |
| `.toml` | TOML 1.1 | the `toml` crate |
| `.json` | JSON | the `serde_json` crate |

The extension's letter case does not matter: `APP.YML` is YAML. Any other extension, or none, is
refused before the file is opened:

```
invalid configuration: config/app.ini: cannot tell the format from the extension; use .yaml, .yml, .toml or .json
```

Each format is turned into the same tree, so everything below - the keys, their checks, the
environment variables, the errors - is the same in all three. For a format not in the table,
parse the file into a `serde_json::Value` yourself and hand it to
`EkbatanConfig::from_tree(&tree)`.

### YAML

- **Merge keys work**, as in Spring: write the shared part once under an anchor, and merge it
  with `<<: *name`. A key written beside the merge wins over the merged one.
- **One document per file.** A file of two, split by `---`, is refused. An empty file, or one of
  comments only, has no `ekbatan` section.
- **A key written twice is refused**, with its line.
- **Only `true` and `false` are booleans, and a number with a leading zero is text.** `yes`,
  `no`, `on`, `off` and `0123` keep the text written, where a YAML 1.1 reader would take `yes`
  as true and `0123` as the number 83. So `enabled: yes` is refused ("must be true or false"),
  and `password: 0123` is the password `0123`.
- **Quote a password**, and any text that could be read as something else. `12.50` and `0x1F`
  are numbers, and come back as the text `12.5` and `31`. A `#` after a space starts a comment,
  so `password: abc #1` is the password `abc`.
- **Quote a placeholder inside `{ }`**: `{ password: "${DB_PASSWORD}" }`. Outside braces it needs
  no quotes.
- **Driver settings are named as the Rust drivers name them**: `application_name`, where a Java
  file has pgJDBC's `ApplicationName`. Every name goes to the driver, which reads it or refuses
  it; only `user` and `password` are refused, as in Java. Some do nothing here or can hurt: see
  [Settings to know about](/reference/connecting/#settings-to-know-about).

### TOML

- **Text is always quoted, placeholders too**: `password = "${DB_PASSWORD}"`. Unquoted, it is not
  TOML, and the file is refused with its line.
- **A number or a flag from a variable is quoted as well**, and read as the key's type once
  filled in: `maximum_pool_size = "${POOL:-20}"` is the pool size 20, `enabled = "${HANDLING:-true}"`
  is true. A value that is not one is refused by the key's path (`...primary_config.maximum_pool_size
  must be a whole number`), without the value.
- **Groups and members are arrays of tables.** Each `[[ekbatan.sharding.groups]]` starts a group,
  and the `[[ekbatan.sharding.groups.members]]` after it adds a member to that group. The
  member's datasources are tables under it, such as
  `[ekbatan.sharding.groups.members.configs.primary_config]`.
- **A date or a time is read as its text.**

## The whole section

In YAML, laid out as a Java service's `application.yml`, with what the three pools share written
once:

```yaml
# Merged into each pool below with <<.
x-database: &database
  url: ${DATABASE_URL:-postgres://localhost:5432/wallet}
  username: ${DATABASE_USER:-wallet}
  password: ${DATABASE_PASSWORD}

ekbatan:
  namespace: example.wallet
  sharding:
    default_shard:
      group: 0
      member: 0
    unknown_shard_policy: FAIL
    groups:
      - group: 0
        name: global
        members:
          - member: 0
            name: global
            configs:
              primary_config:
                <<: *database
                data_source_properties:
                  application_name: wallet-service
                maximum_pool_size: 20
              jobs_config:
                <<: *database
                maximum_pool_size: 5
              lock_config:
                <<: *database
                maximum_pool_size: 30
  jobs:
    polling_interval: PT1S
  local_event_handler:
    handling:
      enabled: true
```

The same in TOML:

```toml
[ekbatan]
namespace = "example.wallet"

[ekbatan.sharding]
default_shard = { group = 0, member = 0 }
unknown_shard_policy = "FAIL"

[[ekbatan.sharding.groups]]
group = 0
name = "global"

[[ekbatan.sharding.groups.members]]
member = 0
name = "global"

[ekbatan.sharding.groups.members.configs.primary_config]
url = "${DATABASE_URL:-postgres://localhost:5432/wallet}"
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD}"
data_source_properties = { application_name = "wallet-service" }
maximum_pool_size = 20

[ekbatan.sharding.groups.members.configs.jobs_config]
url = "${DATABASE_URL:-postgres://localhost:5432/wallet}"
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD}"
maximum_pool_size = 5

[ekbatan.sharding.groups.members.configs.lock_config]
url = "${DATABASE_URL:-postgres://localhost:5432/wallet}"
username = "${DATABASE_USER:-wallet}"
password = "${DATABASE_PASSWORD}"
maximum_pool_size = 30

[ekbatan.jobs]
polling_interval = "PT1S"

[ekbatan.local_event_handler.handling]
enabled = true
```

And in JSON:

```json
{
  "ekbatan": {
    "namespace": "example.wallet",
    "sharding": {
      "default_shard": { "group": 0, "member": 0 },
      "unknown_shard_policy": "FAIL",
      "groups": [
        {
          "group": 0,
          "name": "global",
          "members": [
            {
              "member": 0,
              "name": "global",
              "configs": {
                "primary_config": {
                  "url": "${DATABASE_URL:-postgres://localhost:5432/wallet}",
                  "username": "${DATABASE_USER:-wallet}",
                  "password": "${DATABASE_PASSWORD}",
                  "data_source_properties": { "application_name": "wallet-service" },
                  "maximum_pool_size": 20
                },
                "jobs_config": {
                  "url": "${DATABASE_URL:-postgres://localhost:5432/wallet}",
                  "username": "${DATABASE_USER:-wallet}",
                  "password": "${DATABASE_PASSWORD}",
                  "maximum_pool_size": 5
                },
                "lock_config": {
                  "url": "${DATABASE_URL:-postgres://localhost:5432/wallet}",
                  "username": "${DATABASE_USER:-wallet}",
                  "password": "${DATABASE_PASSWORD}",
                  "maximum_pool_size": 30
                }
              }
            }
          ]
        }
      ]
    },
    "jobs": { "polling_interval": "PT1S" },
    "local_event_handler": { "handling": { "enabled": true } }
  }
}
```

| key | becomes | when the file has none |
| --- | --- | --- |
| `namespace` | `config.namespace: String` | `"default"`, as in Java and Python |
| `sharding` | `config.sharding: Option<ShardingConfig>` | `None`: the app decides, as the examples do by refusing to start |
| `jobs` | `config.jobs: Option<serde_json::Value>`, read with `JobsConfig::from_value` | `None`: the job registry's defaults |
| `local_event_handler` | `config.local_event_handler: Option<serde_json::Value>`, read with `LocalEventHandlerConfig::from_value` | `None`: the jobs' defaults, and handling off |

**One `ekbatan` section is one app.** A file holds one section, for one app: one namespace, one
layout, one set of jobs. There is no list of apps and no nesting (`orders:` and `inventory:`
keys, each with its own section). A second app reads a file of its own, in a process of its own,
so the two configs can't get mixed. Modules that share one database are one app: one executor
runs all their actions, under one namespace. Modules that need a database or a namespace of their
own are two services, so two processes. Nothing checks this: it is how Ekbatan is meant to be
used, not a rule it enforces.

`jobs` and `local_event_handler` are kept as a `serde_json::Value`, whatever the file's format,
with their environment variables filled in.
The app turns them into settings when it builds the jobs:

```rust
let jobs_config = match &config.jobs {
    Some(section) => JobsConfig::from_value(section)?,
    None => JobsConfig::default(),
};
let handler_config = match &config.local_event_handler {
    Some(section) => LocalEventHandlerConfig::from_value(section)?,
    None => LocalEventHandlerConfig::default(),
};
```

So a mistake inside those two sections is caught when the app reads them, not when the file is
loaded; only a placeholder there that can't be filled (an unset variable) stops the load, as
anywhere.

## Key spellings

These pages write every key in snake_case: `default_shard`, `maximum_pool_size`. camelCase, as
Java's files write it, and kebab-case are the same key, so `default_shard`, `defaultShard` and
`default-shard` are one key. The names you give your own configs work the same way: a config
written `lock-config` or `lockConfig` is found with `member.config_for("lock_config")`.

The one exception is inside `data_source_properties`. Those names are the driver's own and are kept
exactly as written.

**A key that means nothing is refused**, with its path and the keys that do mean something:

```
invalid configuration: ekbatan.shardng means nothing here; known keys: namespace, sharding, jobs, local_event_handler
```

So a misspelt key fails at startup instead of being silently ignored.

**One key written twice, in two spellings, is refused** - `default_shard` beside `default-shard`,
or two configs named `primary_config` and `primary-config` - rather than one of the two winning
without a word:

```
invalid configuration: ekbatan.sharding: 'default-shard' and 'default_shard' are one key, written twice; keep one
```

A blank config name is refused too.

## `sharding`

| key | required | |
| --- | --- | --- |
| `default_shard` | yes | `{ "group": 0, "member": 0 }` |
| `unknown_shard_policy` | no | `USE_DEFAULT_SHARD` (the default) or `FAIL`. Case, `_` and `-` do not matter; blank is the default. See [Sharding](/reference/sharding/#shards-this-deployment-does-not-have) |
| `eventlog_schema` | no | the schema of the framework's event tables; `eventlog` when left out. 1 to 63 lowercase letters, digits or underscores, not starting with a digit. On MySQL and MariaDB give each service on a server its own; no effect on SQLite. See [Another schema name](/reference/tables/#another-schema-name) |
| `groups` | yes | a list. At least one |
| `groups[].group` | no | 0 to 255; 0 when left out |
| `groups[].name` | yes | |
| `groups[].members` | yes | a list. At least one |
| `members[].member` | no | 0 to 63; 0 when left out |
| `members[].name` | no | names the member in migration logs |
| `members[].configs` | yes | a map of name to datasource. `primary_config` is required |

The checks of [Sharding](/reference/sharding/#the-layout) apply: no group twice, no member twice
in a group, and the default shard must be one of the configured ones.

## A datasource

Each entry of `configs` is one `DataSourceConfig` (see [Connecting](/reference/connecting/)).
Each key fills the field of the same name, and the keys are Ekbatan for Java's, but `url` for the
URL:

| key | required | |
| --- | --- | --- |
| `url` | yes | the dialect and the URL, read by `DataSourceConfig::from_url`: `postgres://` (or `postgresql://`), `mysql://`, `mariadb://` or `sqlite://<path>`, and no other form - a JDBC URL is refused, naming the form for its database. Its query parameters become `data_source_properties`. No login in it |
| `username` | no | refused on SQLite, which has no login |
| `password` | no | refused on SQLite |
| `maximum_pool_size` | no | **10** when left out |
| `minimum_idle` | no | connections kept open even while unused |
| `idle_timeout` | no | an ISO-8601 duration such as `PT10M`, more than zero |
| `pool_timeout` | no | an ISO-8601 duration such as `PT30S`, more than zero |
| `max_lifetime` | no | an ISO-8601 duration such as `PT30M`, more than zero. See [Connection age](/reference/connecting/#connection-age) |
| `data_source_properties` | no | a map of single values, each going to the driver. Numbers and `true`/`false` are turned into text, as the driver writes them: `true` is `1` on PostgreSQL, as libpq writes it, and `true` on the others |
| `leak_detection_threshold` | no | an ISO-8601 duration; `PT0S` is off. See [Leak detection](/reference/connecting/#leak-detection) |

Java's `jdbcUrl` and `driverClassName` are not keys here: each is refused, as any unknown key is.
The URL picks the driver.

The pool's wait was `connection_timeout` until 2026-12-16, HikariCP's name for it. That key is
refused in any spelling, naming the one to use:

```
invalid configuration: ekbatan.sharding.groups[0].members[0].configs.primary_config.connection_timeout means nothing here; rename it to pool_timeout, the wait for a connection from the pool
```

A number may be written as a number or as text: `"maximum_pool_size": 20` and
`"maximum_pool_size": "${POOL:-20}"` both work. A map or a list inside `data_source_properties` is
refused, since no driver setting holds one.

A file's `data_source_properties` are read in the order of their names, whatever order they are
written in (any in `url`'s query come first). Order matters only for a few SQLite PRAGMAs,
and Ekbatan runs those in the order SQLite needs: `page_size`, `encoding`, `auto_vacuum` first.

## `jobs`

Read by `JobsConfig::from_value`, applied with `JobRegistry::builder().jobs_config(&jobs_config)`.

| key | default | |
| --- | --- | --- |
| `polling_interval` | `PT10S` | how often each instance asks for due jobs. Not zero |
| `heartbeat_interval` | `PT10S` | how often a running job stamps its heartbeat. Not zero |
| `shutdown_max_wait` | `PT30M` | how long `stop()` waits for running jobs, in each of its two steps. Zero is allowed |
| `schema` | none | the schema (a database on MySQL and MariaDB) that holds `scheduled_tasks`, for services sharing one database; named without a schema when left out. The rule of `eventlog_schema`; no effect on SQLite. See [Services sharing one database](/reference/tables/scheduled-tasks/#services-sharing-one-database) |

See [Distributed jobs](/reference/jobs/distributed-jobs/).

## `local_event_handler`

Read by `LocalEventHandlerConfig::from_value`.

| key | default | |
| --- | --- | --- |
| `fanout_poll_delay` | `PT1S` | the fan-out job's wait when there was nothing to do |
| `fanout_batch_size` | 200 | events read per shard per round |
| `handling_poll_delay` | `PT1S` | the handling job's wait when there was nothing to do |
| `handling_batch_size` | 100 | notifications read per shard per round |
| `handling_max_backoff_cap` | `PT5M` | the longest wait between two tries |
| `handling_retention_window` | `P7D` | how long after its event a notification is still tried |
| `handling_handler_timeout` | `PT1M` | how long one handler call may run; a handler's own `timeout()` wins. Not zero |
| `handling_handler_timeout_enabled` | `true` | `false` switches every limit off, the handlers' own included |
| `handling.enabled` | `false` | your wiring's switch: the examples register the two jobs only when it is `true` |

Durations must be positive; batch sizes are whole numbers above 0. A batch size may be written
as text, and `handling.enabled` and `handling_handler_timeout_enabled` as `"true"` or `"false"`
(`"True"` and `"TRUE"` too, as Java reads them), so they can come from a variable:
`"handling": { "enabled": "${HANDLING:-false}" }`. See
[Local event handler](/reference/events/local-event-handler/#configuration).

### Durations

Every duration Ekbatan reads from a file is **ISO-8601 text**: `PT30S` (30 seconds), `PT10M`
(10 minutes), `P7D` (7 days), `PT0.5S`, `PT1M30S`, `P1DT2H` (1 day and 2 hours). That is the
datasource's `idle_timeout`, `pool_timeout`, `max_lifetime` and `leak_detection_threshold`,
the `jobs` intervals and the `local_event_handler` delays, window and handler time limit: the
same rule in every Ekbatan port.

- It is read exactly as Java's `Duration.parse` reads it: letters in either case, a sign
  allowed, only the seconds taking a fraction (up to nine digits, after `.` or `,`), and no
  weeks, months or years. The space around a value is ignored.
- **A bare number is refused**, written as a number or as text (`600000`, `"600000"`): is it
  seconds or milliseconds? So is a short form such as `10s` or `500ms`, and a negative
  duration. A datasource's messages never show the value.
- **Driver settings keep the driver's own unit**: what is in `data_source_properties` goes to the
  driver as written, so `connect_timeout` is whole seconds and SQLite's `busy_timeout` whole
  milliseconds.
- In code, `DataSourceConfig`, `JobsConfig` and `LocalEventHandlerConfig` hold a
  `std::time::Duration`, as before.

**A file written before 2026-12-15** wrote the datasource's three timeouts in whole
milliseconds. Each is now refused, with a message saying what the number meant; write it as
ISO-8601 instead: `600000` is `PT10M`, `30000` is `PT30S`, `5000` is `PT5S`, and `0` (leak
detection off) is `PT0S`. Its `connection_timeout` is `pool_timeout` now (see
[A datasource](#a-datasource)).

## Environment variables

Anywhere under `ekbatan` - `namespace`, `sharding`, `jobs` and `local_event_handler` - any text
value may name environment variables, in the shell's form, as Docker Compose reads it:

| written | becomes |
| --- | --- |
| `${DB_PASSWORD}` | the variable's value. If it is not set, the load stops, naming the variable |
| `${DB_PORT:-5432}` | the variable's value, or `5432` when it is not set or empty |
| `${DB_PASSWORD:-}` | the variable's value, or the empty string |
| `$$` | one literal `$`: `pa$$word` is `pa$word`, and `$${HOST}` is the text `${HOST}` |

- **The fallback is used when the variable is not set or is empty**, as in the shell. `${NAME}`
  alone keeps an empty value.
- **Only these forms.** Spring's `${NAME:fallback}`, which Ekbatan for Java reads, is refused,
  with a message saying to write `${NAME:-fallback}`. So are the shell's other forms
  (`${NAME-x}`, `${NAME:?x}`, `${NAME:+x}`, `${NAME:=x}`) and a name that is not letters, digits
  and `_`. No message shows the fallback, which may be a secret.
- **A fallback that starts with `-`** keeps it after the `:-`, as in the shell:
  `${PG_OPTIONS:--c statement_timeout=5000}`.
- **A filled-in value is used as it is** and never read again, so a password holding `$`, `$$`
  or `{` works.
- **Several in one value** work: `postgres://${HOST}:${PORT:-5432}/wallet`.
- **A placeholder may sit inside a fallback**, as in Compose, the shell and Spring:
  `${A:-${B:-x}}` is `A`'s value, else `B`'s, else `x`. The fallback is filled only when it is
  used, so an unset variable inside an unused one stops nothing; `$$` in it is one `$`.
- **Only values.** A key cannot come from a variable.
- **In TOML, and inside `{ }` in YAML, a placeholder is quoted**, as any text is there.
- To fill variables from somewhere other than the process environment - a test, a secrets
  store - use `EkbatanConfig::from_tree_with_env(&tree, &|name| lookup(name))`.

## Errors

Every error names the key's path, or the variable's name. It never shows a data source's values -
its URL, login or driver settings - nor a variable's; a schema name or a jobs setting the rules
refuse is shown (`got 'Orders'`). Read from a file, an error names the file first:

```
invalid configuration: config/ekbatan.yaml: ekbatan.sharding.groups[1].members[0].configs.primary_config: maximum_pool_size must be at least 1
invalid configuration: config/ekbatan.yaml: ekbatan.sharding.groups[1].members[0].configs.primary_config.url uses ${HOST}, which is not set and has no fallback (${HOST:-fallback})
```

The path names each key in snake_case, however the file spells it.

A file that is not valid YAML, TOML or JSON is reported by its line and column only, never the
text there, since that line may hold a secret:

```
invalid configuration: config/ekbatan.yaml is not valid YAML (line 25, column 17)
invalid configuration: config/ekbatan.toml is not valid TOML (line 19, column 13)
invalid configuration: config/ekbatan.json is not valid JSON (line 22, column 17)
```

## See also

- [Connecting](/reference/connecting/) - what each datasource setting does
- [Sharding](/reference/sharding/) - the layout, and what is checked
- [Distributed jobs](/reference/jobs/distributed-jobs/) · [Local event handler](/reference/events/local-event-handler/)
