//! Java's `ShardingConfig`, `ShardGroupConfig` and `ShardMemberConfig`, and the `ekbatan:`
//! section of an app's config, read the way Java reads it: Java's keys, but for a datasource's
//! URL, which is `url` as in Python, in Rust's forms (`postgres://`, `mysql://`, `mariadb://`,
//! `sqlite://`), and no `driverClassName`; kebab-case or camelCase (Java's
//! `PropertyKeyNormalizer`); `${NAME}` / `${NAME:-fallback}` from the environment, in the
//! shell's form as Docker Compose reads it, not Spring's `${NAME:fallback}` (`$$` is a literal
//! `$`).
//!
//! The section is read from a parsed tree (`serde_json::Value`): a YAML, TOML or JSON file with
//! `EkbatanConfig::load` (`files.rs`), or any format parsed into that tree.
//!
//! No error repeats a value - each names the key's path, or the variable.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};

use super::files::{self, Format};
use crate::distributed_jobs::{iso_nanos, non_negative};
use crate::persistence::eventlog::check_eventlog_schema;
use crate::{DataSourceConfig, Error, ShardIdentifier, UnknownShardPolicy};

/// One shard's databases, by name: `primary_config` (required), `secondary_config` (a replica),
/// and any others the app names (the examples' `jobs_config` and `lock_config`). Java's
/// `ShardMemberConfig`.
#[derive(Clone, Debug)]
pub struct ShardMemberConfig {
    pub member: u8,
    pub name: Option<String>,
    pub configs: Vec<(String, DataSourceConfig)>,
}

impl ShardMemberConfig {
    pub const PRIMARY_CONFIG: &'static str = "primaryConfig";
    pub const SECONDARY_CONFIG: &'static str = "secondaryConfig";

    pub fn primary_config(&self) -> &DataSourceConfig {
        self.config_for(Self::PRIMARY_CONFIG)
            .expect("checked when built: configs.primary_config is required")
    }

    pub fn secondary_config(&self) -> Option<&DataSourceConfig> {
        self.config_for(Self::SECONDARY_CONFIG)
    }

    /// The config of that name, in any spelling: `lock_config`, `lock-config` and `lockConfig`
    /// are one name, as they are one key in a config file.
    pub fn config_for(&self, name: &str) -> Option<&DataSourceConfig> {
        let name = canonical_key(name);
        self.configs
            .iter()
            .find(|(n, _)| canonical_key(n) == name)
            .map(|(_, config)| config)
    }

    /// `configs.primary_config` is required and no config name is blank (Java's checks); no name
    /// is given twice (Python's).
    pub fn validate(&self) -> Result<(), Error> {
        if self.config_for(Self::PRIMARY_CONFIG).is_none() {
            return Err(Error::Config(
                "configs.primary_config is required".to_owned(),
            ));
        }
        for (index, (name, config)) in self.configs.iter().enumerate() {
            if name.trim().is_empty() {
                return Err(Error::Config("a config name cannot be blank".to_owned()));
            }
            if self.configs[..index]
                .iter()
                .any(|(n, _)| canonical_key(n) == canonical_key(name))
            {
                return Err(Error::Config(format!(
                    "configs.{} is given twice",
                    snake_key(name)
                )));
            }
            config.validate()?;
        }
        Ok(())
    }
}

/// A group of shards: Java's `ShardGroupConfig`.
#[derive(Clone, Debug)]
pub struct ShardGroupConfig {
    pub group: u8,
    pub name: String,
    pub members: Vec<ShardMemberConfig>,
}

impl ShardGroupConfig {
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Config("name is required".to_owned()));
        }
        if self.members.is_empty() {
            return Err(Error::Config("at least one member is required".to_owned()));
        }
        for (index, member) in self.members.iter().enumerate() {
            if self.members[..index]
                .iter()
                .any(|m| m.member == member.member)
            {
                return Err(Error::Config(format!(
                    "member {} appears twice in group {}",
                    member.member, self.group
                )));
            }
            member.validate()?;
        }
        Ok(())
    }
}

/// Every shard and its databases: Java's `ShardingConfig`.
#[derive(Clone, Debug)]
pub struct ShardingConfig {
    pub default_shard: ShardIdentifier,
    pub groups: Vec<ShardGroupConfig>,
    pub unknown_shard_policy: UnknownShardPolicy,
    /// The schema the event tables live in (`sharding.eventlog_schema` in a config file):
    /// `eventlog` unless named ([`ShardingConfig::DEFAULT_EVENTLOG_SCHEMA`]). On MySQL and
    /// MariaDB it is a database of its own beside the app's, so apps on one server each need
    /// their own. No effect on SQLite.
    pub eventlog_schema: String,
}

impl ShardingConfig {
    /// One database as the only shard, the default one.
    pub fn single(primary: DataSourceConfig) -> ShardingConfig {
        ShardingConfig {
            default_shard: ShardIdentifier::DEFAULT,
            groups: vec![ShardGroupConfig {
                group: 0,
                name: "default".to_owned(),
                members: vec![ShardMemberConfig {
                    member: 0,
                    name: None,
                    configs: vec![(ShardMemberConfig::PRIMARY_CONFIG.to_owned(), primary)],
                }],
            }],
            unknown_shard_policy: UnknownShardPolicy::UseDefaultShard,
            eventlog_schema: Self::DEFAULT_EVENTLOG_SCHEMA.to_owned(),
        }
    }

    /// The event tables' schema when none is named: `eventlog`.
    pub const DEFAULT_EVENTLOG_SCHEMA: &'static str = crate::persistence::DEFAULT_EVENTLOG_SCHEMA;

    /// Java's checks, plus: the default shard must be one of the configured ones, no group or
    /// member twice, and `eventlog_schema` 1 to 63 lowercase letters, digits or underscores, not
    /// starting with a digit (as in Java and Python).
    pub fn validate(&self) -> Result<(), Error> {
        check_eventlog_schema(&self.eventlog_schema)?;
        if self.groups.is_empty() {
            return Err(Error::Config("at least one group is required".to_owned()));
        }
        for (index, group) in self.groups.iter().enumerate() {
            if self.groups[..index].iter().any(|g| g.group == group.group) {
                return Err(Error::Config(format!(
                    "group {} appears twice",
                    group.group
                )));
            }
            group.validate()?;
        }
        if self.member(self.default_shard).is_none() {
            return Err(Error::Config(format!(
                "default_shard {} is not one of the configured shards",
                self.default_shard
            )));
        }
        Ok(())
    }

    /// Every shard with its member config, in the order configured.
    pub fn shards(
        &self,
    ) -> impl Iterator<Item = (ShardIdentifier, &ShardGroupConfig, &ShardMemberConfig)> {
        self.groups.iter().flat_map(|group| {
            group.members.iter().map(move |member| {
                (
                    ShardIdentifier::new(group.group, member.member),
                    group,
                    member,
                )
            })
        })
    }

    pub fn member(&self, shard: ShardIdentifier) -> Option<&ShardMemberConfig> {
        self.shards()
            .find(|(s, _, _)| *s == shard)
            .map(|(_, _, member)| member)
    }
}

/// The namespace a config gets when its file names none, as in Java's and Python's.
const DEFAULT_NAMESPACE: &str = "default";

/// The `ekbatan:` section of an app's config: Java's `EkbatanProperties`. `jobs` and
/// `local_event_handler` are kept as read until their parts of ekbatan read them.
#[derive(Clone, Debug)]
pub struct EkbatanConfig {
    /// Recorded on every event; `"default"` when the file names none, as in Java and Python.
    pub namespace: String,
    pub sharding: Option<ShardingConfig>,
    pub jobs: Option<Value>,
    pub local_event_handler: Option<Value>,
}

impl EkbatanConfig {
    /// Reads `ekbatan` from a JSON file, whatever its extension. Every error names the file.
    /// [`EkbatanConfig::load`] reads YAML and TOML too, by the extension.
    pub fn load_json(path: impl AsRef<Path>) -> Result<EkbatanConfig, Error> {
        files::read(path.as_ref(), Format::Json, &|name| {
            std::env::var(name).ok()
        })
    }

    /// Reads `ekbatan` from a parsed config tree, filling in `${VAR}` from the environment.
    pub fn from_tree(root: &Value) -> Result<EkbatanConfig, Error> {
        EkbatanConfig::from_tree_with_env(root, &|name| std::env::var(name).ok())
    }

    /// As `from_tree`, with the environment given (for tests).
    pub fn from_tree_with_env(
        root: &Value,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<EkbatanConfig, Error> {
        let root = object(root, "")?;
        let Some(section) = get(root, "ekbatan") else {
            return Err(Error::Config(
                "the config has no ekbatan section".to_owned(),
            ));
        };
        let reader = Reader { env };
        let section = object(section, "ekbatan")?;
        reader.refuse_unknown(
            section,
            "ekbatan",
            &["namespace", "sharding", "jobs", "localEventHandler"],
        )?;
        Ok(EkbatanConfig {
            namespace: get(section, "namespace")
                .map(|v| reader.text(v, "ekbatan.namespace"))
                .transpose()?
                .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned()),
            sharding: get(section, "sharding")
                .map(|v| reader.sharding(v, "ekbatan.sharding"))
                .transpose()?,
            jobs: get(section, "jobs")
                .map(|v| reader.filled(v, "ekbatan.jobs"))
                .transpose()?,
            local_event_handler: get(section, "localEventHandler")
                .map(|v| reader.filled(v, "ekbatan.local_event_handler"))
                .transpose()?,
        })
    }
}

/// Java's `PropertyKeyNormalizer.kebabToCamel`, and snake_case too: `default-shard`,
/// `default_shard` and `defaultShard` are one key.
pub fn canonical_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for (index, c) in key.chars().enumerate() {
        if (c == '-' || c == '_') && index > 0 {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A key as the docs and messages write it, in snake_case: `maximumPoolSize` and
/// `maximum-pool-size` are shown as `maximum_pool_size`.
pub(crate) fn snake_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for (index, c) in key.chars().enumerate() {
        if c == '-' {
            out.push('_');
        } else if c.is_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn get<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.iter()
        .find(|(k, _)| canonical_key(k) == key)
        .map(|(_, v)| v)
}

fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, Error> {
    value.as_object().ok_or_else(|| {
        Error::Config(format!(
            "{} must be a map",
            if path.is_empty() { "the config" } else { path }
        ))
    })
}

struct Reader<'e> {
    env: &'e dyn Fn(&str) -> Option<String>,
}

impl Reader<'_> {
    /// Every key known, and none written twice in two spellings (`default_shard` beside
    /// `default-shard`): which one would win is no reason to guess.
    fn refuse_unknown(
        &self,
        map: &Map<String, Value>,
        path: &str,
        known: &[&str],
    ) -> Result<(), Error> {
        let mut seen: Vec<(String, &str)> = Vec::new();
        for key in map.keys() {
            let canonical = canonical_key(key);
            if !known.contains(&canonical.as_str()) {
                return Err(Error::Config(format!(
                    "{path}.{key} means nothing here; known keys: {}",
                    known
                        .iter()
                        .map(|known| snake_key(known))
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            if let Some((_, other)) = seen.iter().find(|(c, _)| *c == canonical) {
                return Err(Error::Config(format!(
                    "{path}: '{other}' and '{key}' are one key, written twice; keep one"
                )));
            }
            seen.push((canonical, key));
        }
        Ok(())
    }

    /// A section kept as it was read (`jobs`, `local_event_handler`), with its placeholders filled
    /// in.
    fn filled(&self, value: &Value, path: &str) -> Result<Value, Error> {
        Ok(match value {
            Value::String(text) => Value::String(self.fill(text, path)?),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| self.filled(item, &format!("{path}[{i}]")))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| {
                        Ok((
                            key.clone(),
                            self.filled(item, &format!("{path}.{}", snake_key(key)))?,
                        ))
                    })
                    .collect::<Result<_, Error>>()?,
            ),
            other => other.clone(),
        })
    }

    /// Text, with `${NAME}` / `${NAME:-fallback}` filled in. Numbers and booleans are written as
    /// their text, as a driver reads its settings.
    fn text(&self, value: &Value, path: &str) -> Result<String, Error> {
        match value {
            Value::String(text) => self.fill(text, path),
            Value::Number(number) => Ok(number.to_string()),
            Value::Bool(flag) => Ok(flag.to_string()),
            _ => Err(Error::Config(format!("{path} must be a text value"))),
        }
    }

    fn whole_number(&self, value: &Value, path: &str) -> Result<u64, Error> {
        let text = match value {
            Value::Number(number) => number.to_string(),
            Value::String(_) => self.text(value, path)?,
            _ => String::new(),
        };
        text.trim()
            .parse()
            .map_err(|_| Error::Config(format!("{path} must be a whole number")))
    }

    fn small(&self, value: &Value, path: &str, max: u64) -> Result<u8, Error> {
        let number = self.whole_number(value, path)?;
        if number > max {
            return Err(Error::Config(format!("{path} must be between 0 and {max}")));
        }
        Ok(number as u8)
    }

    /// A count of connections: a number past a `u32` is refused, not cut to its low 32 bits
    /// (4294967297 would be a pool of 1).
    fn count(&self, value: &Value, path: &str) -> Result<u32, Error> {
        let number = self.whole_number(value, path)?;
        u32::try_from(number)
            .map_err(|_| Error::Config(format!("{path} must be between 0 and {}", u32::MAX)))
    }

    /// A datasource's duration, ISO-8601 text as every Ekbatan duration (`PT30S`, `PT10M`), read
    /// exactly as Java's `Duration.parse` reads it (`parse_iso_duration`). A number is refused,
    /// never read in some unit. The older ones were whole milliseconds until 2026-12-15, so the
    /// message says so, with `old` (that many milliseconds is `such_as`); a newer one, `old`
    /// `None`, never took a number, and its message says only that one is refused. Other text
    /// that is not a duration, and a negative one, are refused too. No message shows the value.
    fn duration(
        &self,
        value: &Value,
        path: &str,
        such_as: &str,
        old: Option<&str>,
    ) -> Result<Duration, Error> {
        let not_iso = format!("{path} must be an ISO-8601 duration such as {such_as}");
        let text = match value {
            Value::Number(_) => None,
            Value::String(_) => Some(self.text(value, path)?),
            _ => return Err(Error::Config(not_iso)),
        };
        if text.as_deref().is_none_or(is_bare_number) {
            return Err(Error::Config(match old {
                Some(old) => format!(
                    "{not_iso}; a bare number is refused (it used to mean milliseconds: {old})"
                ),
                None => format!("{not_iso}; a bare number is refused"),
            }));
        }
        let nanos =
            iso_nanos(text.as_deref().unwrap_or_default()).ok_or_else(|| Error::Config(not_iso))?;
        non_negative(nanos).ok_or_else(|| Error::Config(format!("{path} cannot be negative")))
    }

    /// Placeholders in the shell's form, as Docker Compose reads them: `${NAME}` is the
    /// environment variable `NAME`, and an unset one stops the load, naming it; `${NAME:-fallback}`
    /// is `fallback` when `NAME` is unset or empty. Spring's `${NAME:fallback}`, the shell's other
    /// forms (`${NAME-x}`, `${NAME:?x}`, ...) and a name that is not letters, digits and `_` are
    /// refused, naming the variable but never the fallback, which may be a secret. `$$` is one
    /// literal `$`, as in Compose and OpenTelemetry's config files. A placeholder may sit inside a
    /// fallback, `${A:-${B:-x}}`, as the shell reads it: the braces are matched, and the fallback
    /// is filled when it is used (only then, so an unset variable in an unused one stops nothing).
    /// A variable's value is used as it is and never read again.
    fn fill(&self, text: &str, path: &str) -> Result<String, Error> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at..];
            if let Some(literal) = after.strip_prefix("$$") {
                out.push('$');
                rest = literal;
            } else if let Some(open) = after.strip_prefix("${") {
                let Some(close) = closing_brace(open) else {
                    return Err(Error::Config(format!(
                        "{path} has a ${{ with no closing }}"
                    )));
                };
                let inner = &open[..close];
                let end = inner
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(inner.len());
                let (name, form) = inner.split_at(end);
                let named = name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
                let fallback = match form.strip_prefix(":-") {
                    _ if !named => {
                        return Err(Error::Config(format!(
                            "{path} has a placeholder whose name is not letters, digits and _ \
                             (starting with a letter or _): a placeholder is ${{NAME}}, or \
                             ${{NAME:-fallback}} for a value to use when NAME is unset or empty"
                        )));
                    }
                    Some(fallback) => Some(fallback),
                    None if form.is_empty() => None,
                    None if form.starts_with(':')
                        && !form.starts_with(":?")
                        && !form.starts_with(":+")
                        && !form.starts_with(":=") =>
                    {
                        return Err(Error::Config(format!(
                            "{path} uses ${{{name}:...}}, Spring's form, which is not read here: \
                             write ${{{name}:-...}} for a value to use when {name} is unset or \
                             empty, as the shell and Docker Compose read it"
                        )));
                    }
                    None => {
                        return Err(Error::Config(format!(
                            "{path} uses ${{{name}...}}, a form not read here: a placeholder is \
                             ${{{name}}}, or ${{{name}:-fallback}} for a value to use when {name} \
                             is unset or empty"
                        )));
                    }
                };
                let value =
                    (self.env)(name).filter(|value| fallback.is_none() || !value.is_empty());
                match (value, fallback) {
                    (Some(value), _) => out.push_str(&value),
                    (None, Some(fallback)) => out.push_str(&self.fill(fallback, path)?),
                    (None, None) => {
                        return Err(Error::Config(format!(
                            "{path} uses ${{{name}}}, which is not set and has no fallback \
                             (${{{name}:-fallback}})"
                        )));
                    }
                }
                rest = &open[close + 1..];
            } else {
                out.push('$');
                rest = &after[1..];
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    fn sharding(&self, value: &Value, path: &str) -> Result<ShardingConfig, Error> {
        let map = object(value, path)?;
        self.refuse_unknown(
            map,
            path,
            &[
                "defaultShard",
                "groups",
                "unknownShardPolicy",
                "eventlogSchema",
            ],
        )?;
        let default_shard = match get(map, "defaultShard") {
            Some(shard) => self.shard(shard, &format!("{path}.default_shard"))?,
            None => return Err(Error::Config(format!("{path}.default_shard is required"))),
        };
        let unknown_shard_policy = match get(map, "unknownShardPolicy") {
            None => UnknownShardPolicy::UseDefaultShard,
            Some(policy) => {
                let policy_path = format!("{path}.unknown_shard_policy");
                self.text(policy, &policy_path)?
                    .parse::<UnknownShardPolicy>()
                    .map_err(|_| {
                        Error::Config(format!("{policy_path} must be USE_DEFAULT_SHARD or FAIL"))
                    })?
            }
        };
        let groups_path = format!("{path}.groups");
        let groups = match get(map, "groups") {
            Some(Value::Array(groups)) => groups
                .iter()
                .enumerate()
                .map(|(i, g)| self.group(g, &format!("{groups_path}[{i}]")))
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err(Error::Config(format!("{groups_path} must be a list"))),
            None => Vec::new(),
        };
        let eventlog_schema = match get(map, "eventlogSchema") {
            None => ShardingConfig::DEFAULT_EVENTLOG_SCHEMA.to_owned(),
            Some(schema) => self.text(schema, &format!("{path}.eventlog_schema"))?,
        };
        let config = ShardingConfig {
            default_shard,
            groups,
            unknown_shard_policy,
            eventlog_schema,
        };
        config
            .validate()
            .map_err(|e| Error::Config(format!("{path}: {}", message(e))))?;
        Ok(config)
    }

    fn shard(&self, value: &Value, path: &str) -> Result<ShardIdentifier, Error> {
        let map = object(value, path)?;
        self.refuse_unknown(map, path, &["group", "member"])?;
        let group =
            get(map, "group").ok_or_else(|| Error::Config(format!("{path}.group is required")))?;
        let member = get(map, "member")
            .ok_or_else(|| Error::Config(format!("{path}.member is required")))?;
        Ok(ShardIdentifier::new(
            self.small(group, &format!("{path}.group"), 255)?,
            self.small(member, &format!("{path}.member"), 63)?,
        ))
    }

    fn group(&self, value: &Value, path: &str) -> Result<ShardGroupConfig, Error> {
        let map = object(value, path)?;
        self.refuse_unknown(map, path, &["group", "name", "members"])?;
        let group = match get(map, "group") {
            Some(g) => self.small(g, &format!("{path}.group"), 255)?,
            None => 0,
        };
        let name = match get(map, "name") {
            Some(n) => self.text(n, &format!("{path}.name"))?,
            None => return Err(Error::Config(format!("{path}.name is required"))),
        };
        let members_path = format!("{path}.members");
        let members = match get(map, "members") {
            Some(Value::Array(members)) => members
                .iter()
                .enumerate()
                .map(|(i, m)| self.member(m, &format!("{members_path}[{i}]")))
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err(Error::Config(format!("{members_path} must be a list"))),
            None => Vec::new(),
        };
        let config = ShardGroupConfig {
            group,
            name,
            members,
        };
        config
            .validate()
            .map_err(|e| Error::Config(format!("{path}: {}", message(e))))?;
        Ok(config)
    }

    fn member(&self, value: &Value, path: &str) -> Result<ShardMemberConfig, Error> {
        let map = object(value, path)?;
        self.refuse_unknown(map, path, &["member", "name", "configs"])?;
        let member = match get(map, "member") {
            Some(m) => self.small(m, &format!("{path}.member"), 63)?,
            None => 0,
        };
        let name = get(map, "name")
            .map(|n| self.text(n, &format!("{path}.name")))
            .transpose()?;
        let configs_path = format!("{path}.configs");
        let mut configs: Vec<(String, DataSourceConfig)> = Vec::new();
        if let Some(value) = get(map, "configs") {
            let mut written: Vec<&str> = Vec::new();
            for (key, config) in object(value, &configs_path)? {
                if key.trim().is_empty() {
                    return Err(Error::Config(format!(
                        "{configs_path}: a config name cannot be blank"
                    )));
                }
                let name = canonical_key(key);
                if let Some(index) = configs.iter().position(|(n, _)| *n == name) {
                    return Err(Error::Config(format!(
                        "{configs_path}: '{}' and '{key}' name one config, written twice; keep one",
                        written[index]
                    )));
                }
                let config_path = format!("{configs_path}.{}", snake_key(&name));
                configs.push((name, self.data_source(config, &config_path)?));
                written.push(key);
            }
        }
        let config = ShardMemberConfig {
            member,
            name,
            configs,
        };
        config
            .validate()
            .map_err(|e| Error::Config(format!("{path}: {}", message(e))))?;
        Ok(config)
    }

    /// A datasource, by Java's keys but for the URL's, `url`, as in Python, read in Rust's forms
    /// (`DataSourceConfig::from_url`). Java's `driverClassName` means nothing here, as in Python:
    /// the URL picks the driver.
    fn data_source(&self, value: &Value, path: &str) -> Result<DataSourceConfig, Error> {
        let map = object(value, path)?;
        // The pool's wait was `connection_timeout` until 2026-12-16, HikariCP's name for it; it
        // is `pool_timeout`, as in Python (Java's `poolTimeout`). The old key is refused naming
        // the new one, also beside it, so an old file or a Hikari habit is never ignored.
        if let Some(old) = map
            .keys()
            .find(|key| canonical_key(key) == "connectionTimeout")
        {
            return Err(Error::Config(format!(
                "{path}.{old} means nothing here; rename it to pool_timeout, the wait for a \
                 connection from the pool"
            )));
        }
        self.refuse_unknown(
            map,
            path,
            &[
                "url",
                "username",
                "password",
                "dataSourceProperties",
                "maximumPoolSize",
                "minimumIdle",
                "idleTimeout",
                "poolTimeout",
                "maxLifetime",
                "leakDetectionThreshold",
            ],
        )?;
        let url = match get(map, "url") {
            Some(url) => self.text(url, &format!("{path}.url"))?,
            None => return Err(Error::Config(format!("{path}.url is required"))),
        };
        let maximum_pool_size = match get(map, "maximumPoolSize") {
            Some(size) => self.count(size, &format!("{path}.maximum_pool_size"))?,
            None => 10,
        };
        let at = |e: Error| Error::Config(format!("{path}.url: {}", message(e)));
        let mut config = DataSourceConfig::from_url(&url, maximum_pool_size).map_err(at)?;
        if let Some(username) = get(map, "username") {
            config.username = Some(self.text(username, &format!("{path}.username"))?);
        }
        if let Some(password) = get(map, "password") {
            config.password = Some(self.text(password, &format!("{path}.password"))?);
        }
        if let Some(minimum) = get(map, "minimumIdle") {
            config.minimum_idle = Some(self.count(minimum, &format!("{path}.minimum_idle"))?);
        }
        if let Some(idle) = get(map, "idleTimeout") {
            config.idle_timeout = Some(self.duration(
                idle,
                &format!("{path}.idle_timeout"),
                "PT10M",
                Some("600000 is PT10M"),
            )?);
        }
        if let Some(timeout) = get(map, "poolTimeout") {
            config.pool_timeout = Some(self.duration(
                timeout,
                &format!("{path}.pool_timeout"),
                "PT30S",
                Some("30000 is PT30S"),
            )?);
        }
        // New on 2026-12-18, so a number never meant anything here.
        if let Some(lifetime) = get(map, "maxLifetime") {
            config.max_lifetime =
                Some(self.duration(lifetime, &format!("{path}.max_lifetime"), "PT30M", None)?);
        }
        if let Some(threshold) = get(map, "leakDetectionThreshold") {
            config.leak_detection_threshold = Some(self.duration(
                threshold,
                &format!("{path}.leak_detection_threshold"),
                "PT30S, or PT0S for off",
                Some("30000 is PT30S"),
            )?);
        }
        if let Some(properties) = get(map, "dataSourceProperties") {
            let properties_path = format!("{path}.data_source_properties");
            // A driver's own names, kept exactly as written.
            for (name, value) in object(properties, &properties_path)? {
                let value_path = format!("{properties_path}.{name}");
                if value.is_object() || value.is_array() {
                    return Err(Error::Config(format!(
                        "{value_path} must be a single value: no driver setting holds a map or a \
                         list (a dotted name split by mistake?)"
                    )));
                }
                // As the driver writes the value: libpq's and tokio-postgres's switches are 1 and
                // 0 (`keepalives`), mysql_async's and SQLite's read true and false.
                let text = match value {
                    Value::Bool(flag) if config.dialect == crate::Dialect::Postgres => {
                        if *flag { "1" } else { "0" }.to_owned()
                    }
                    _ => self.text(value, &value_path)?,
                };
                config.data_source_properties.push((name.clone(), text));
            }
        }
        config
            .validate()
            .map_err(|e| Error::Config(format!("{path}: {}", message(e))))?;
        Ok(config)
    }
}

/// A number written as text: digits, with a sign or a decimal point at most (`600000`, `-5`,
/// `1.5`, `.5`), the space around it stripped. Text such as `5s` or `10m` is not one: it gets the
/// plain "must be an ISO-8601 duration", with no word about numbers.
fn is_bare_number(text: &str) -> bool {
    let text = text.trim();
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty())
}

pub(super) fn message(error: Error) -> String {
    match error {
        Error::Config(message) => message,
        other => other.to_string(),
    }
}

/// Where the `}` closing a placeholder is in `open`, the text after its `${`: a `${` inside opens
/// one more, which its own `}` closes, and `$$` is a literal `$`, as the shell matches them.
fn closing_brace(open: &str) -> Option<usize> {
    let bytes = open.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1)) {
            (b'$', Some(b'$')) => i += 1,
            (b'$', Some(b'{')) => {
                depth += 1;
                i += 1;
            }
            (b'}', _) if depth == 0 => return Some(i),
            (b'}', _) => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}
