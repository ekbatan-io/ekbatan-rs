use std::fmt;
use std::time::Duration;

use crate::{Dialect, Error};

/// The `data_source_properties` read for PostgreSQL, by libpq's names.
pub const POSTGRES_PROPERTIES: &[&str] = &[
    "sslmode",
    "sslrootcert",
    "sslcert",
    "sslkey",
    "statement-cache-capacity",
    "application_name",
    "options",
    "connect_timeout",
];

/// The `data_source_properties` read for MySQL and MariaDB.
pub const MYSQL_PROPERTIES: &[&str] = &[
    "sslmode",
    "sslca",
    "sslcert",
    "sslkey",
    "charset",
    "collation",
    "statement-cache-capacity",
    "socket",
    "timezone",
    "init_command",
    "connect_timeout",
];

/// The `data_source_properties` read for SQLite, by the SQLite JDBC driver's names (its PRAGMAs),
/// plus Ekbatan's `statement-cache-capacity`.
pub const SQLITE_PROPERTIES: &[&str] = &[
    "busy_timeout",
    "journal_mode",
    "synchronous",
    "foreign_keys",
    "cache_size",
    "statement-cache-capacity",
];

const SQLITE_JOURNAL_MODES: &[&str] = &["delete", "truncate", "persist", "memory", "wal", "off"];
const SQLITE_SYNCHRONOUS: &[&str] = &["off", "normal", "full", "extra", "0", "1", "2", "3"];
const SQLITE_SWITCHES: &[&str] = &["true", "false", "on", "off", "1", "0", "yes", "no"];

/// The start of a SQLite URL: the SQLite JDBC driver's form, which Flyway reads too.
pub(crate) const SQLITE_PREFIX: &str = "jdbc:sqlite:";

pub(crate) const POSTGRES_SSL_MODES: &[&str] = &[
    "disable",
    "allow",
    "prefer",
    "require",
    "verify-ca",
    "verify-full",
];
const MYSQL_SSL_MODES: &[&str] = &[
    "disabled",
    "preferred",
    "required",
    "verify_ca",
    "verify_identity",
];

/// How to reach one database and how big its pool may grow: Java's `DataSourceConfig`.
/// Login details go in `username` / `password`, never in the URL: `validate` refuses a URL that
/// carries a login or a secret, however the config was made. `Debug` never prints the password,
/// a property's value, or a value from the URL's query.
#[derive(Clone)]
pub struct DataSourceConfig {
    pub dialect: Dialect,
    /// `postgres://host:port/database`, `mysql://host:port/database`, or `jdbc:sqlite:path` (a
    /// file, from the working directory when relative; created when missing).
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    /// The most connections the pool opens. Java: `maximumPoolSize`.
    pub maximum_pool_size: u32,
    /// Connections kept open even while unused. Java: `minimumIdle`.
    pub minimum_idle: Option<u32>,
    /// How long an unused connection stays open. Java: `idleTimeout`.
    pub idle_timeout: Option<Duration>,
    /// How long to wait for a free connection before failing. Hikari: `connectionTimeout`.
    pub connection_timeout: Option<Duration>,
    /// Extra settings for the connection, by the drivers' own names (`application_name`,
    /// `sslmode`, ...): Java's `dataSourceProperties`. Every value is treated as a secret and
    /// never printed. Only the names in `POSTGRES_PROPERTIES` / `MYSQL_PROPERTIES` are accepted,
    /// each read the same by the app's connections and the migrator's; `user` and `password`
    /// never, as in Java.
    pub data_source_properties: Vec<(String, String)>,
    /// Java's `leakDetectionThreshold`: 0 (off) or at least 2s, as Hikari accepts. A connection
    /// held longer than this is reported with a warning showing where it was taken, as Hikari
    /// does.
    pub leak_detection_threshold: Option<Duration>,
}

impl DataSourceConfig {
    /// The settings every pool needs; the rest keep their defaults.
    pub fn new(dialect: Dialect, url: impl Into<String>, maximum_pool_size: u32) -> Self {
        DataSourceConfig {
            dialect,
            url: url.into(),
            username: None,
            password: None,
            maximum_pool_size,
            minimum_idle: None,
            idle_timeout: None,
            connection_timeout: None,
            data_source_properties: Vec::new(),
            leak_detection_threshold: None,
        }
    }

    /// From Java's JDBC URL: `jdbc:postgresql://host:5432/db`, `jdbc:mysql://...`,
    /// `jdbc:mariadb://...` (`postgres://` and `mysql://` too), `jdbc:sqlite:path`. The dialect
    /// comes from the scheme; query parameters become `data_source_properties`, their `%XX`
    /// escapes decoded. As in Java, the URL may not carry a login or a secret: a URL gets logged.
    pub fn from_jdbc_url(jdbc_url: &str, maximum_pool_size: u32) -> Result<Self, Error> {
        let (dialect, rest) = dialect_of(jdbc_url)?;
        check_url(jdbc_url)?;
        if dialect == Dialect::Sqlite {
            let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
            let mut config =
                DataSourceConfig::new(dialect, format!("{SQLITE_PREFIX}{path}"), maximum_pool_size);
            for pair in query.split('&').filter(|p| !p.is_empty()) {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                config
                    .data_source_properties
                    .push((decoded(name), decoded(value)));
            }
            return Ok(config);
        }
        let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
        let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = address.split_at(address.find('/').unwrap_or(address.len()));
        // What is left before an `@` is an empty login (`//@host`): no login, so dropped.
        let hosts = authority
            .rsplit_once('@')
            .map_or(authority, |(_, hosts)| hosts);
        let scheme = match dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql | Dialect::MariaDb => "mysql",
            Dialect::Sqlite => unreachable!("read above"),
        };
        let mut config = DataSourceConfig::new(
            dialect,
            format!("{scheme}://{hosts}{path}"),
            maximum_pool_size,
        );
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            config
                .data_source_properties
                .push((decoded(name), decoded(value)));
        }
        Ok(config)
    }

    /// Java's checks, made when a pool is built from the config, when the migrator connects,
    /// and when a config file is read. No message repeats a value.
    pub fn validate(&self) -> Result<(), Error> {
        if self.url.trim().is_empty() {
            return Err(Error::Config("jdbcUrl is required".to_owned()));
        }
        check_url(&self.url)?;
        if self.dialect == Dialect::Sqlite {
            self.validate_sqlite()?;
        }
        if self
            .username
            .as_deref()
            .is_some_and(|u| u.trim().is_empty())
        {
            return Err(Error::Config(
                "username cannot be empty; leave it out when the driver supplies the user"
                    .to_owned(),
            ));
        }
        if self.maximum_pool_size == 0 {
            return Err(Error::Config(
                "maximumPoolSize must be at least 1".to_owned(),
            ));
        }
        if let Some(minimum) = self.minimum_idle
            && minimum > self.maximum_pool_size
        {
            return Err(Error::Config(format!(
                "minimumIdle cannot exceed maximumPoolSize ({})",
                self.maximum_pool_size
            )));
        }
        if let Some(threshold) = self.leak_detection_threshold
            && !threshold.is_zero()
            && threshold < Duration::from_secs(2)
        {
            return Err(Error::Config(
                "leakDetectionThreshold must be 0 (disabled) or at least 2000 ms; Hikari \
                 disables anything smaller"
                    .to_owned(),
            ));
        }
        let (known, modes, database) = match self.dialect {
            Dialect::Postgres => (POSTGRES_PROPERTIES, POSTGRES_SSL_MODES, "PostgreSQL"),
            Dialect::MySql | Dialect::MariaDb => {
                (MYSQL_PROPERTIES, MYSQL_SSL_MODES, "MySQL and MariaDB")
            }
            Dialect::Sqlite => (SQLITE_PROPERTIES, &[][..], "SQLite"),
        };
        for (name, value) in &self.data_source_properties {
            if name.trim().is_empty() {
                return Err(Error::Config(
                    "a dataSourceProperties name cannot be blank".to_owned(),
                ));
            }
            if name.eq_ignore_ascii_case("user") || name.eq_ignore_ascii_case("password") {
                let login = if name.eq_ignore_ascii_case("user") {
                    "username"
                } else {
                    "password"
                };
                return Err(Error::Config(format!(
                    "'{name}' does not belong in dataSourceProperties, where it would silently \
                     win over {login}; set {login} instead"
                )));
            }
            if !known.contains(&name.as_str()) {
                return Err(Error::Config(format!(
                    "dataSourceProperties '{name}' is not a setting read for {database}; the \
                     ones read: {}",
                    known.join(", ")
                )));
            }
            match name.as_str() {
                "sslmode" if !modes.contains(&value.to_ascii_lowercase().as_str()) => {
                    return Err(Error::Config(format!(
                        "dataSourceProperties 'sslmode' must be one of: {}",
                        modes.join(", ")
                    )));
                }
                "statement-cache-capacity" | "connect_timeout" | "busy_timeout" => {
                    parse::<u64>(name, value)?;
                }
                "cache_size" => {
                    parse::<i64>(name, value)?;
                }
                "journal_mode" | "synchronous" | "foreign_keys" => {
                    let allowed = match name.as_str() {
                        "journal_mode" => SQLITE_JOURNAL_MODES,
                        "synchronous" => SQLITE_SYNCHRONOUS,
                        _ => SQLITE_SWITCHES,
                    };
                    if !allowed.contains(&value.trim().to_ascii_lowercase().as_str()) {
                        return Err(Error::Config(format!(
                            "dataSourceProperties '{name}' must be one of: {}",
                            allowed.join(", ")
                        )));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// SQLite's own rules: a file named by `jdbc:sqlite:`, no login (SQLite has none, as
    /// ekbatan-py says), no in-memory database (each of the connections Ekbatan opens to one
    /// database, its pools' and the migrator's, would see an empty one of its own).
    fn validate_sqlite(&self) -> Result<(), Error> {
        let Some(path) = self.url.strip_prefix(SQLITE_PREFIX) else {
            return Err(Error::Config(
                "A SQLite URL is written jdbc:sqlite:<path to the database file>".to_owned(),
            ));
        };
        if path.trim().is_empty() {
            return Err(Error::Config(
                "A SQLite URL needs the path of its database file: jdbc:sqlite:<path>".to_owned(),
            ));
        }
        if path.trim() == ":memory:" {
            return Err(Error::Config(
                "The URL names an in-memory SQLite database (:memory:), which Ekbatan does not \
                 open: each connection Ekbatan opens to one database (its pools' and the \
                 migrator's) would get a database of its own. Name a file: jdbc:sqlite:<path> \
                 (a temporary folder for tests)"
                    .to_owned(),
            ));
        }
        if path.starts_with("file:") {
            return Err(Error::Config(
                "The URL names a SQLite URI (file:...), which Ekbatan does not read: name the \
                 file's path, jdbc:sqlite:<path>, and put its settings in dataSourceProperties"
                    .to_owned(),
            ));
        }
        if path.contains('?') {
            return Err(Error::Config(
                "A SQLite URL names its file only; its settings go in dataSourceProperties \
                 (DataSourceConfig::from_jdbc_url reads them from the URL)"
                    .to_owned(),
            ));
        }
        if self.username.is_some() || self.password.is_some() {
            return Err(Error::Config(
                "SQLite has no login: leave username and password out of a SQLite data source"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// The SQLite file's path, for a SQLite config.
    pub(crate) fn sqlite_path(&self) -> Option<&str> {
        self.url.strip_prefix(SQLITE_PREFIX)
    }

    /// How a SQLite connection is set up: the properties given, Ekbatan's defaults for the rest.
    pub(crate) fn sqlite_settings(
        &self,
    ) -> Result<crate::persistence::sqlite::SqliteSettings, Error> {
        let mut settings = crate::persistence::sqlite::SqliteSettings::default();
        if let Some(value) = self.property("busy_timeout") {
            settings.busy_timeout = Duration::from_millis(parse::<u64>("busy_timeout", value)?);
        }
        if let Some(value) = self.property("journal_mode") {
            settings.journal_mode = value.trim().to_ascii_uppercase();
        }
        if let Some(value) = self.property("synchronous") {
            settings.synchronous = Some(value.trim().to_ascii_uppercase());
        }
        if let Some(value) = self.property("foreign_keys") {
            settings.foreign_keys = matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "true" | "on" | "1" | "yes"
            );
        }
        if let Some(value) = self.property("cache_size") {
            settings.cache_size = Some(parse::<i64>("cache_size", value)?);
        }
        Ok(settings)
    }

    /// The last value given for a property, if any.
    pub(crate) fn property(&self, name: &str) -> Option<&str> {
        self.data_source_properties
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, value)| value.as_str())
    }

    /// `connect_timeout`: how long one attempt to connect may take, in whole seconds as libpq
    /// reads it; 0 or none is no limit.
    pub(crate) fn connect_timeout(&self) -> Result<Option<Duration>, Error> {
        match self.property("connect_timeout") {
            None => Ok(None),
            Some(value) => Ok(
                Some(Duration::from_secs(parse::<u64>("connect_timeout", value)?))
                    .filter(|timeout| !timeout.is_zero()),
            ),
        }
    }

    /// Java's warning when no username is configured: who the drivers log in as then.
    pub(crate) fn warn_without_username(&self) {
        if self.username.is_none() {
            match self.dialect {
                Dialect::Postgres => tracing::warn!(
                    "No username is configured: the driver logs in as PGUSER, or as the \
                     operating-system user"
                ),
                Dialect::MySql | Dialect::MariaDb => tracing::warn!(
                    "No username is configured: the driver logs in as the operating-system user"
                ),
                // SQLite has no login.
                Dialect::Sqlite => {}
            }
        }
    }
}

/// The operating-system user: who libpq, PyMySQL and the `mysql` client log in as when no user
/// is given.
pub(crate) fn os_user() -> String {
    whoami::username().unwrap_or_default()
}

/// The dialect a URL names, and the URL after its `scheme://`. No refusal repeats the URL, which
/// can carry a password; a scheme is named only when it is a plain word.
fn dialect_of(url: &str) -> Result<(Dialect, &str), Error> {
    const FORMS: &[(&str, Dialect)] = &[
        ("jdbc:postgresql://", Dialect::Postgres),
        ("jdbc:mysql://", Dialect::MySql),
        ("jdbc:mariadb://", Dialect::MariaDb),
        ("postgres://", Dialect::Postgres),
        ("postgresql://", Dialect::Postgres),
        ("mysql://", Dialect::MySql),
        ("mariadb://", Dialect::MariaDb),
        (SQLITE_PREFIX, Dialect::Sqlite),
    ];
    for (prefix, dialect) in FORMS {
        if let Some(rest) = url.strip_prefix(prefix) {
            return Ok((*dialect, rest));
        }
    }
    // A Java driver's other forms of the three: `jdbc:mysql:aurora://`, `jdbc:mariadb:sequential://`
    // (failover across hosts), pgjdbc's `jdbc:postgresql:database`.
    for (prefix, database) in [
        ("jdbc:postgresql:", "PostgreSQL"),
        ("jdbc:mysql:", "MySQL"),
        ("jdbc:mariadb:", "MariaDB"),
    ] {
        if let Some(rest) = url.strip_prefix(prefix) {
            let named = match rest.split_once("://") {
                Some((form, _)) if plain_word(form) => format!(" ({prefix}{form}://...)"),
                _ => String::new(),
            };
            return Err(Error::Config(format!(
                "The URL is a form of Java's {database} driver{named} that is not read here: \
                 Ekbatan for Rust connects to one host, written {prefix}//host:port/database"
            )));
        }
    }
    if url.starts_with("sqlite:") {
        return Err(Error::Config(
            "A SQLite URL is written jdbc:sqlite:<path to the database file>, as the SQLite JDBC \
             driver and Flyway read it"
                .to_owned(),
        ));
    }
    let scheme = match url.strip_prefix("jdbc:") {
        Some(rest) => rest.split(':').next(),
        None => url.split_once("://").map(|(scheme, _)| scheme),
    };
    // "Can't tell" and "told, but not supported" are different mistakes with different fixes.
    Err(Error::Config(match scheme.filter(|s| plain_word(s)) {
        Some(scheme) => format!(
            "The URL names '{scheme}', which Ekbatan does not support. Supported: PostgreSQL, \
             MySQL, MariaDB, SQLite."
        ),
        None => "Cannot determine the database dialect from the URL. A JDBC URL looks like \
                 jdbc:postgresql://host:5432/db or jdbc:sqlite:path; PostgreSQL, MySQL, \
                 MariaDB and SQLite are supported."
            .to_owned(),
    }))
}

fn plain_word(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// What a setting in a URL's query holds, when it is a login or a secret: Java's
/// `JdbcUrlCredentials` and Python's `_credentials` names, for the drivers read here and the
/// Java and Python drivers a copied URL comes from. `name` is lower-cased, without spaces.
fn secret_kind(name: &str) -> Option<Secret> {
    match name {
        "user" => Some(Secret::LoginUser),
        "password" | "passwd" => Some(Secret::LoginPassword),
        "sslpassword"
        | "ssl_key_password"
        | "keystorepassword"
        | "truststorepassword"
        | "keypassword"
        | "secretkey"
        | "clientcertificatekeystorepassword"
        | "trustcertificatekeystorepassword"
        | "oauth_client_secret"
        | "scram_client_key"
        | "scram_server_key" => Some(Secret::Other),
        // MySQL's multi-factor passwords, MariaDB's PAM ones.
        _ if name
            .strip_prefix("password")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(Secret::Other)
        }
        _ => None,
    }
}

enum Secret {
    LoginUser,
    LoginPassword,
    Other,
}

const WHY: &str = ": a URL is logged and repeated where user names and secrets must never be. \
                   The URL is not repeated here.";

/// Refuses a URL whose text carries a login or a secret - a user or a password before an `@`,
/// or a setting in its query that holds one - as Java's `JdbcUrlCredentials` does, and one naming
/// several hosts. Only names are read, never values; each refused setting is named once.
fn check_url(url: &str) -> Result<(), Error> {
    let Some(start) = url.find("://").map(|at| at + 3) else {
        return Ok(());
    };
    let rest = &url[start..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (login, hosts) = match rest[..end].rsplit_once('@') {
        Some((login, hosts)) => (Some(login), hosts),
        None => (None, &rest[..end]),
    };
    let mut refusals: Vec<(String, &str)> = Vec::new();
    if let Some(login) = login {
        let (user, password) = login.split_once(':').unwrap_or((login, ""));
        match (!user.trim().is_empty(), !password.trim().is_empty()) {
            (true, true) => refusals.push((
                "a user name and a password before an '@'".to_owned(),
                "set username and password instead",
            )),
            (true, false) => refusals.push((
                "a user name before an '@'".to_owned(),
                "set username instead",
            )),
            (false, true) => refusals.push((
                "a password before an '@'".to_owned(),
                "set password instead",
            )),
            (false, false) => {}
        }
    }
    let query = rest[end..].split_once('?').map_or("", |(_, query)| query);
    let query = query.split_once('#').map_or(query, |(query, _)| query);
    let mut named: Vec<String> = Vec::new();
    for piece in query.split('&') {
        let (name, value) = piece.split_once('=').unwrap_or((piece, ""));
        // A setting with no value carries nothing.
        if value.trim().is_empty() {
            continue;
        }
        let name = decoded(name);
        let name = name.trim();
        let key: String = name
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let Some(kind) = secret_kind(&key) else {
            continue;
        };
        if named.contains(&key) {
            continue;
        }
        named.push(key);
        refusals.push(match kind {
            Secret::LoginUser => (
                format!("the login user (its '{name}' setting)"),
                "set username instead",
            ),
            Secret::LoginPassword => (
                format!("the login password (its '{name}' setting)"),
                "set password instead",
            ),
            Secret::Other => (format!("a secret (its '{name}' setting)"), "remove it"),
        });
    }
    if let [(what, how)] = refusals.as_slice() {
        let how = format!("{}{}", how[..1].to_ascii_uppercase(), &how[1..]);
        return Err(Error::Config(format!("The URL carries {what}. {how}{WHY}")));
    }
    if !refusals.is_empty() {
        let listed: Vec<String> = refusals
            .iter()
            .map(|(what, how)| format!("{what} - {how}"))
            .collect();
        return Err(Error::Config(format!(
            "The URL carries {}{WHY}",
            listed.join("; ")
        )));
    }
    if hosts.contains(',') {
        return Err(Error::Config(
            "The URL names several hosts: Ekbatan for Rust connects to one; moving to another \
             host when one is down is not built. The URL is not repeated here."
                .to_owned(),
        ));
    }
    Ok(())
}

/// `%XX` escapes decoded, as the drivers and SQLAlchemy decode a URL's settings. A `+` stays a
/// `+` (a time zone's sign), and text with a malformed escape stays as written.
fn decoded(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let hex = |byte: Option<&u8>| byte.and_then(|b| (*b as char).to_digit(16));
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// A property's value read as a number; the error names the property, not the value.
fn parse<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, Error> {
    value.parse().map_err(|_| {
        Error::Config(format!(
            "dataSourceProperties '{name}' has a value that can't be read"
        ))
    })
}

impl fmt::Debug for DataSourceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataSourceConfig")
            .field("dialect", &self.dialect)
            .field("url", &redact_url(&self.url))
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("maximum_pool_size", &self.maximum_pool_size)
            .field("minimum_idle", &self.minimum_idle)
            .field("idle_timeout", &self.idle_timeout)
            .field("connection_timeout", &self.connection_timeout)
            .field(
                "data_source_properties",
                &self
                    .data_source_properties
                    .iter()
                    .map(|(name, _)| (name.as_str(), "<redacted>"))
                    .collect::<Vec<_>>(),
            )
            .field("leak_detection_threshold", &self.leak_detection_threshold)
            .finish()
    }
}

/// The URL as it may be printed: `scheme://user:<redacted>@host/db?name=<redacted>` - the
/// password before an `@` and every value of the query hidden (a value there can be a secret).
fn redact_url(url: &str) -> String {
    let Some(start) = url.find("://").map(|at| at + 3) else {
        return url.to_owned();
    };
    let rest = &url[start..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut shown = url[..start].to_owned();
    match rest[..end].rsplit_once('@') {
        Some((login, hosts)) => {
            let user = login.split_once(':').map_or(login, |(user, _)| user);
            let hidden = if login.contains(':') {
                ":<redacted>"
            } else {
                ""
            };
            shown.push_str(&format!("{user}{hidden}@{hosts}"));
        }
        None => shown.push_str(&rest[..end]),
    }
    let after = &rest[end..];
    match after.split_once('?') {
        Some((path, query)) => {
            let pieces: Vec<String> = query
                .split('&')
                .map(|piece| match piece.split_once('=') {
                    Some((name, _)) => format!("{name}=<redacted>"),
                    None if piece.is_empty() => String::new(),
                    None => "<redacted>".to_owned(),
                })
                .collect();
            shown.push_str(&format!("{path}?{}", pieces.join("&")));
        }
        None => shown.push_str(after),
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "Wallet-Secret-77";

    #[test]
    fn debug_never_shows_the_password() {
        let mut config = DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallets", 5);
        config.username = Some("app".to_owned());
        config.password = Some(PASSWORD.to_owned());
        let shown = format!("{config:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }

    #[test]
    fn debug_shows_property_names_never_values() {
        let mut config = DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallets", 5);
        config
            .data_source_properties
            .push(("sslkey".to_owned(), PASSWORD.to_owned()));
        let shown = format!("{config:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains("sslkey"), "{shown}");
    }

    #[test]
    fn jdbc_urls_give_the_dialect_and_properties() {
        let config =
            DataSourceConfig::from_jdbc_url("jdbc:mariadb://db:3306/app?charset=utf8mb4", 5)
                .unwrap();
        assert_eq!(config.dialect, Dialect::MariaDb);
        assert_eq!(config.url, "mysql://db:3306/app");
        assert_eq!(
            config.data_source_properties,
            [("charset".to_owned(), "utf8mb4".to_owned())]
        );
        assert_eq!(
            DataSourceConfig::from_jdbc_url("jdbc:postgresql://h/db", 1)
                .unwrap()
                .dialect,
            Dialect::Postgres
        );
        let login =
            DataSourceConfig::from_jdbc_url(&format!("jdbc:postgresql://app:{PASSWORD}@h/db"), 1)
                .unwrap_err()
                .to_string();
        assert!(!login.contains(PASSWORD), "{login}");
        assert!(DataSourceConfig::from_jdbc_url("jdbc:oracle:thin:@h:1521:x", 1).is_err());
    }

    #[test]
    fn java_checks_refuse_bad_settings_by_name() {
        let base = DataSourceConfig::new(Dialect::Postgres, "postgres://h/db", 5);
        assert!(base.validate().is_ok());
        let refused = |change: fn(&mut DataSourceConfig)| {
            let mut config = base.clone();
            change(&mut config);
            config.validate().unwrap_err().to_string()
        };
        assert!(refused(|c| c.maximum_pool_size = 0).contains("maximumPoolSize"));
        assert!(refused(|c| c.minimum_idle = Some(6)).contains("minimumIdle"));
        assert!(refused(|c| c.username = Some(" ".to_owned())).contains("username"));
        assert!(
            refused(|c| c.leak_detection_threshold = Some(Duration::from_millis(500)))
                .contains("leakDetectionThreshold")
        );
        let message = refused(|c| {
            c.data_source_properties
                .push(("PASSWORD".to_owned(), "Wallet-Secret-77".to_owned()))
        });
        assert!(message.contains("set password instead") && !message.contains("Wallet-Secret-77"));
        assert!(
            refused(|c| c
                .data_source_properties
                .push(("ApplicationName".to_owned(), "x".to_owned())))
            .contains("application_name")
        );
    }

    /// Java's `JdbcUrlCredentials`, for every URL however the config was made: a login or a
    /// secret is refused, named once, never shown; a setting with no value carries nothing.
    #[test]
    fn a_url_never_carries_a_login_or_a_secret() {
        let refused = |url: &str| {
            let config = DataSourceConfig::new(Dialect::Postgres, url, 5);
            let message = config.validate().unwrap_err().to_string();
            assert!(!message.contains(PASSWORD), "{message}");
            assert!(
                !message.contains("db.internal"),
                "the URL is repeated: {message}"
            );
            message
        };
        let m = refused(&format!("postgres://app:{PASSWORD}@db.internal/x"));
        assert!(
            m.contains("a user name and a password before an '@'"),
            "{m}"
        );
        assert!(m.contains("Set username and password instead"), "{m}");
        let m = refused(&format!("postgres://:{PASSWORD}@db.internal/x"));
        assert!(m.contains("a password before an '@'"), "{m}");
        let m = refused(&format!(
            "postgres://db.internal/x?sslmode=require&PassWord={PASSWORD}"
        ));
        assert!(
            m.contains("the login password (its 'PassWord' setting). Set password instead"),
            "{m}"
        );
        let m = refused(&format!(
            "postgres://db.internal/x?user=app&password={PASSWORD}&password={PASSWORD}&ssl%70assword={PASSWORD}"
        ));
        assert!(
            m.contains(
                "the login user (its 'user' setting) - set username instead; the login \
                        password (its 'password' setting) - set password instead; a secret (its \
                        'sslpassword' setting) - remove it"
            ),
            "{m}"
        );
        assert_eq!(m.matches("'password'").count(), 1, "{m}");
        let m = refused(&format!("postgres://db.internal/x?password2={PASSWORD}"));
        assert!(m.contains("a secret (its 'password2' setting)"), "{m}");
        // Not a login: an empty one before an '@', a setting with no value, a watched word in a
        // value or in the database's name.
        for url in [
            "postgres://@db.internal/x",
            "postgres://db.internal/password?password=",
            "postgres://db.internal/x?application_name=password",
        ] {
            assert!(
                DataSourceConfig::new(Dialect::Postgres, url, 5)
                    .validate()
                    .is_ok(),
                "{url}"
            );
        }
        // From a JDBC URL: the same, and an empty login is dropped from the URL kept.
        let m = DataSourceConfig::from_jdbc_url(
            &format!("jdbc:mysql://db.internal/x?password={PASSWORD}"),
            1,
        )
        .unwrap_err()
        .to_string();
        assert!(
            m.contains("the login password (its 'password' setting)"),
            "{m}"
        );
        let kept =
            DataSourceConfig::from_jdbc_url("jdbc:postgresql://@db.internal:5432/x", 1).unwrap();
        assert_eq!(kept.url, "postgres://db.internal:5432/x");
    }

    #[test]
    fn debug_hides_every_value_of_the_urls_query() {
        let config = DataSourceConfig::new(
            Dialect::Postgres,
            format!("postgres://db:5432/x?sslmode=require&password={PASSWORD}&flag"),
            5,
        );
        let shown = format!("{config:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(
            shown
                .contains("postgres://db:5432/x?sslmode=<redacted>&password=<redacted>&<redacted>"),
            "{shown}"
        );
    }

    #[test]
    fn a_jdbc_urls_settings_are_decoded() {
        let config = DataSourceConfig::from_jdbc_url(
            "jdbc:mysql://db/x?time%3Aone=%2B05%3A30&timezone=+05:30&init_command=SET%20a%3D1&broken=%zz",
            1,
        )
        .unwrap();
        assert_eq!(
            config.data_source_properties,
            [
                ("time:one".to_owned(), "+05:30".to_owned()),
                ("timezone".to_owned(), "+05:30".to_owned()),
                ("init_command".to_owned(), "SET a=1".to_owned()),
                ("broken".to_owned(), "%zz".to_owned()),
            ]
        );
    }

    /// Java's two refusals: a URL nothing can be read from, and a database that is named but not
    /// supported; Java's driver forms are named; several hosts are refused. No URL is repeated.
    #[test]
    fn a_url_that_is_not_read_says_why() {
        let message = |url: &str| {
            let message = DataSourceConfig::from_jdbc_url(url, 1)
                .unwrap_err()
                .to_string();
            assert!(!message.contains(PASSWORD), "{message}");
            message
        };
        let m = message(&format!("jdbc:oracle:thin:app/{PASSWORD}@h:1521:x"));
        assert!(
            m.contains("names 'oracle', which Ekbatan does not support"),
            "{m}"
        );
        assert!(
            m.contains("Supported: PostgreSQL, MySQL, MariaDB, SQLite."),
            "{m}"
        );
        let m = message("no-scheme-at-all");
        assert!(
            m.contains("jdbc:sqlite:path; PostgreSQL, MySQL, MariaDB and SQLite are supported"),
            "{m}"
        );
        let m = message("jdbc:sqlserver://h;databaseName=x");
        assert!(m.contains("names 'sqlserver'"), "{m}");
        let m = message("jdbc:mysql:aurora://h/x");
        assert!(
            m.contains("Java's MySQL driver (jdbc:mysql:aurora://...)"),
            "{m}"
        );
        assert!(m.contains("jdbc:mysql://host:port/database"), "{m}");
        let m = message("jdbc:postgresql:wallets");
        assert!(
            m.contains("Java's PostgreSQL driver that is not read here"),
            "{m}"
        );
        let m = message(PASSWORD);
        assert!(m.contains("Cannot determine the database dialect"), "{m}");
        let m = message("jdbc:postgresql://h1:5432,h2:5432/x");
        assert!(m.contains("several hosts"), "{m}");
    }

    #[test]
    fn the_new_settings_are_checked_by_database() {
        let with = |dialect: Dialect, name: &str, value: &str| {
            let mut config = DataSourceConfig::new(dialect, "postgres://h/x", 5);
            if dialect != Dialect::Postgres {
                config.url = "mysql://h/x".to_owned();
            }
            config
                .data_source_properties
                .push((name.to_owned(), value.to_owned()));
            config.validate().map_err(|e| e.to_string())
        };
        assert!(with(Dialect::Postgres, "connect_timeout", "5").is_ok());
        assert!(with(Dialect::MySql, "connect_timeout", "0").is_ok());
        assert!(with(Dialect::Postgres, "options", "-c search_path=app").is_ok());
        assert!(
            with(
                Dialect::MariaDb,
                "init_command",
                "SET SESSION wait_timeout = 600"
            )
            .is_ok()
        );
        let m = with(Dialect::Postgres, "connect_timeout", "5s").unwrap_err();
        assert!(
            m.contains("'connect_timeout' has a value that can't be read"),
            "{m}"
        );
        let m = with(Dialect::Postgres, "sslmode", "sometimes").unwrap_err();
        assert!(m.contains("must be one of: disable, allow"), "{m}");
        assert!(with(Dialect::MySql, "sslmode", "VERIFY_IDENTITY").is_ok());
        let m = with(Dialect::MySql, "options", "-c x=1").unwrap_err();
        assert!(
            m.contains("not a setting read for MySQL and MariaDB"),
            "{m}"
        );
        let m = with(Dialect::Postgres, "init_command", "SET x = 1").unwrap_err();
        assert!(m.contains("not a setting read for PostgreSQL"), "{m}");
    }

    #[test]
    fn a_sqlite_url_names_a_file_and_may_carry_its_settings() {
        let config = DataSourceConfig::from_jdbc_url(
            "jdbc:sqlite:/data/wallets.db?busy_timeout=1000&journal_mode=wal",
            5,
        )
        .unwrap();
        assert_eq!(config.dialect, Dialect::Sqlite);
        assert_eq!(config.url, "jdbc:sqlite:/data/wallets.db");
        assert_eq!(config.sqlite_path(), Some("/data/wallets.db"));
        assert_eq!(
            config.data_source_properties,
            [
                ("busy_timeout".to_owned(), "1000".to_owned()),
                ("journal_mode".to_owned(), "wal".to_owned())
            ]
        );
        config.validate().unwrap();
        // A path relative to the working directory, as SQLite reads it.
        DataSourceConfig::from_jdbc_url("jdbc:sqlite:wallets.db", 5)
            .unwrap()
            .validate()
            .unwrap();
    }

    #[test]
    fn sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login() {
        let refused = |url: &str| {
            let config = DataSourceConfig::new(Dialect::Sqlite, url, 5);
            config.validate().unwrap_err().to_string()
        };
        assert!(
            refused("jdbc:sqlite::memory:").contains("an in-memory SQLite database (:memory:)")
        );
        assert!(refused("jdbc:sqlite:file:w.db?mode=memory").contains("a SQLite URI (file:...)"));
        assert!(refused("jdbc:sqlite:").contains("needs the path of its database file"));
        assert!(refused("jdbc:sqlite:w.db?busy_timeout=1").contains("names its file only"));
        let sqlx = DataSourceConfig::from_jdbc_url("sqlite:///data/w.db", 5).unwrap_err();
        assert!(
            sqlx.to_string()
                .contains("written jdbc:sqlite:<path to the database file>"),
            "{sqlx}"
        );
        let mut login = DataSourceConfig::new(Dialect::Sqlite, "jdbc:sqlite:w.db", 5);
        login.password = Some(PASSWORD.to_owned());
        let error = login.validate().unwrap_err();
        for shown in [
            error.to_string(),
            format!("{error:?}"),
            format!("{login:?}"),
        ] {
            assert!(!shown.contains(PASSWORD), "{shown}");
        }
        assert!(error.to_string().contains("SQLite has no login"));
        login.password = None;
        login.username = Some("app".to_owned());
        assert!(
            login
                .validate()
                .unwrap_err()
                .to_string()
                .contains("SQLite has no login")
        );
    }

    #[test]
    fn sqlite_settings_are_checked_by_name_and_read_with_defaults() {
        let with = |properties: &[(&str, &str)]| {
            let mut config = DataSourceConfig::new(Dialect::Sqlite, "jdbc:sqlite:w.db", 5);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            config
                .validate()
                .map(|()| config.sqlite_settings().unwrap())
        };
        let defaults = with(&[]).unwrap();
        assert_eq!(defaults.busy_timeout, Duration::from_secs(5));
        assert_eq!(defaults.journal_mode, "WAL");
        assert!(defaults.foreign_keys);
        assert_eq!((defaults.synchronous, defaults.cache_size), (None, None));
        let set = with(&[
            ("busy_timeout", "250"),
            ("journal_mode", "delete"),
            ("synchronous", "normal"),
            ("foreign_keys", "off"),
            ("cache_size", "-4000"),
        ])
        .unwrap();
        assert_eq!(set.busy_timeout, Duration::from_millis(250));
        assert_eq!(set.journal_mode, "DELETE");
        assert_eq!(set.synchronous.as_deref(), Some("NORMAL"));
        assert!(!set.foreign_keys);
        assert_eq!(set.cache_size, Some(-4000));
        let refused = |name: &str, value: &str| with(&[(name, value)]).unwrap_err().to_string();
        assert!(
            refused("busy_timeout", "5s").contains("'busy_timeout' has a value that can't be read")
        );
        assert!(refused("journal_mode", "fast").contains("must be one of: delete, truncate"));
        assert!(refused("synchronous", "always").contains("must be one of: off, normal"));
        assert!(refused("foreign_keys", "maybe").contains("must be one of: true, false"));
        let m = refused("options", "-c x=1");
        assert!(
            m.contains("not a setting read for SQLite; the ones read: busy_timeout"),
            "{m}"
        );
        // The PostgreSQL and MySQL lists are untouched: SQLite's settings are refused there.
        let mut postgres = DataSourceConfig::new(Dialect::Postgres, "postgres://db/app", 5);
        postgres.data_source_properties = vec![("busy_timeout".to_owned(), "1".to_owned())];
        assert!(postgres.validate().is_err());
        let mut mysql = DataSourceConfig::new(Dialect::MySql, "mysql://db/app", 5);
        mysql.data_source_properties = vec![("journal_mode".to_owned(), "wal".to_owned())];
        assert!(mysql.validate().is_err());
    }

    #[test]
    fn debug_hides_a_password_put_in_the_url() {
        let config = DataSourceConfig::new(
            Dialect::MySql,
            format!("mysql://app:{PASSWORD}@db:3306/wallets"),
            5,
        );
        let shown = format!("{config:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(
            shown.contains("mysql://app:<redacted>@db:3306/wallets"),
            "{shown}"
        );
    }
}
