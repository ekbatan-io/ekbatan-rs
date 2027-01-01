use std::fmt;
use std::time::Duration;

use crate::{Dialect, Error};

/// The `data_source_properties` Ekbatan reads itself for PostgreSQL, by libpq's names. Every
/// other name goes to tokio-postgres, which reads it or refuses it.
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

/// The `data_source_properties` Ekbatan reads itself for MySQL and MariaDB. Every other name goes
/// to mysql_async as a URL parameter, which it reads or refuses.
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
    "target_session_attrs",
];

/// The `data_source_properties` Ekbatan reads itself for SQLite: the PRAGMAs it sets on every
/// connection anyway, and its own `statement-cache-capacity`. Every other name is a PRAGMA,
/// run as `PRAGMA name = 'value'` on each new connection; SQLite must know it. A PRAGMA's name is
/// read in any letter case, as SQLite reads it (`Cache_Size` is `cache_size`).
pub const SQLITE_PROPERTIES: &[&str] = &[
    "busy_timeout",
    "journal_mode",
    "synchronous",
    "foreign_keys",
    "cache_size",
    "statement-cache-capacity",
];

/// mysql_async's own switches that say whether TLS is used and what is checked (with
/// `built_in_roots`, its fourth TLS setting). A config gives TLS with these or with Ekbatan's
/// `sslmode`, never both: each would replace the other.
pub(crate) const MYSQL_TLS_SWITCHES: &[&str] = &["require_ssl", "verify_ca", "verify_identity"];

const SQLITE_JOURNAL_MODES: &[&str] = &["delete", "truncate", "persist", "memory", "wal", "off"];
const SQLITE_SYNCHRONOUS: &[&str] = &["off", "normal", "full", "extra", "0", "1", "2", "3"];
const SQLITE_SWITCHES: &[&str] = &["true", "false", "on", "off", "1", "0", "yes", "no"];

/// The start of a SQLite URL, before the file's path: sqlx's and Diesel's form.
/// `sqlite://wallet.db` is `wallet.db` in the working directory, `sqlite:///var/data/wallet.db`
/// the full path `/var/data/wallet.db`.
pub(crate) const SQLITE_PREFIX: &str = "sqlite://";

/// The forms of URL read, by how a URL starts, and the database each names: nothing else is read
/// (the user's decision of 2026-12-13). PostgreSQL's `key=value` connection string is read too,
/// where the dialect is given (`DataSourceConfig::new`), as tokio-postgres reads it.
const FORMS: &[(&str, Dialect)] = &[
    ("postgres://", Dialect::Postgres),
    ("postgresql://", Dialect::Postgres),
    ("mysql://", Dialect::MySql),
    ("mariadb://", Dialect::MariaDb),
    (SQLITE_PREFIX, Dialect::Sqlite),
];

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
    /// `postgres://host:port/database` (or `postgresql://`), `mysql://host:port/database` (MySQL,
    /// and MariaDB, which reads `mariadb://` too), or `sqlite://<path>` (a file, from the working
    /// directory when relative, `sqlite:///var/data/wallet.db` in full; created when missing). A
    /// PostgreSQL, MySQL or MariaDB URL may name several hosts,
    /// `postgres://db1:5432,db2:5433/database`, tried in turn; a PostgreSQL one may be libpq's
    /// `key=value` connection string (`host=db1,db2 dbname=database`). No other form is read:
    /// `validate` refuses it, a JDBC URL (Java's form) with a message of its own.
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    /// The most connections the pool opens. Java: `maximumPoolSize`.
    pub maximum_pool_size: u32,
    /// Connections kept open even while unused. Java: `minimumIdle`.
    pub minimum_idle: Option<u32>,
    /// How long an unused connection stays open. Java: `idleTimeout`.
    pub idle_timeout: Option<Duration>,
    /// How long a caller waits for a connection from the pool before failing: 30 seconds when
    /// left out, any duration above zero. HikariCP's `connectionTimeout`, Java's `poolTimeout`.
    /// Not `connect_timeout`, the driver setting that bounds one connect.
    pub pool_timeout: Option<Duration>,
    /// How old a connection may get before the pool closes it and opens a fresh one: 30 minutes
    /// when left out, any duration above zero. Java's `maxLifetime` (HikariCP's), Python's
    /// `pool_recycle`. A connection past it is never lent again, as with HikariCP; one in use is
    /// closed when it is given back, never in the middle of a query.
    pub max_lifetime: Option<Duration>,
    /// Extra settings for the connection, by the drivers' own names (`application_name`,
    /// `target_session_attrs`, `compression`, a SQLite PRAGMA, ...): Java's
    /// `dataSourceProperties`. Every value is treated as a secret and never printed. Ekbatan
    /// reads the names in `POSTGRES_PROPERTIES` / `MYSQL_PROPERTIES` / `SQLITE_PROPERTIES` itself
    /// and passes every other one to the driver as written, which reads it or refuses it; the
    /// app's connections, the migrator's and the distributed jobs' get the same. A property wins
    /// over the URL's setting of the same name. Refused, as in Java: `user` and `password` in any
    /// letter case (the login goes in `username` and `password`), and a blank name.
    pub data_source_properties: Vec<(String, String)>,
    /// Java's `leakDetectionThreshold`, any duration, zero for off. A connection held longer than
    /// this is reported with a warning showing where it was taken, as Hikari does. Java refuses
    /// less than 2 seconds because Hikari turns the alarm off below that; no Hikari runs here.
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
            pool_timeout: None,
            max_lifetime: None,
            data_source_properties: Vec::new(),
            leak_detection_threshold: None,
        }
    }

    /// From a URL, the dialect read from how it starts: `postgres://host:5432/db` (or
    /// `postgresql://`), `mysql://...`, `mariadb://...`, `sqlite://<path>`. Nothing else is read:
    /// a JDBC URL (Java's form) is refused, naming the form read here for its database. Query
    /// parameters become `data_source_properties`, their `%XX` escapes decoded. As in Java, the
    /// URL may not carry a login or a secret: a URL gets logged.
    pub fn from_url(url: &str, maximum_pool_size: u32) -> Result<Self, Error> {
        let (dialect, rest) = match form(url) {
            Form::Read(dialect, rest) => (dialect, rest),
            other => return Err(unread(url, &other, None)),
        };
        check_url(url, dialect)?;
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
    /// and when a config file is read, and the URL's form. No message repeats a value.
    pub fn validate(&self) -> Result<(), Error> {
        if self.url.trim().is_empty() {
            return Err(Error::Config("url is required".to_owned()));
        }
        // The form first, as `from_url` reads it: a URL of a form not read is refused for that,
        // whatever else it holds (no message shows more of it than its scheme).
        self.check_form()?;
        check_url(&self.url, self.dialect)?;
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
                "maximum_pool_size must be at least 1".to_owned(),
            ));
        }
        if let Some(minimum) = self.minimum_idle
            && minimum > self.maximum_pool_size
        {
            return Err(Error::Config(format!(
                "minimum_idle cannot exceed maximum_pool_size ({})",
                self.maximum_pool_size
            )));
        }
        // bb8, the pool, panics on either at zero.
        if self.idle_timeout.is_some_and(|t| t.is_zero()) {
            return Err(Error::Config(
                "idle_timeout must be more than zero (left out, it is 10 minutes); to keep idle \
                 connections open, write a long one, such as P30D"
                    .to_owned(),
            ));
        }
        if self.pool_timeout.is_some_and(|t| t.is_zero()) {
            return Err(Error::Config(
                "pool_timeout must be more than zero (left out, it is 30 seconds)".to_owned(),
            ));
        }
        // bb8 panics on it at zero too, and the pools disagree on what zero means: none for
        // HikariCP, a new connection on every use for SQLAlchemy. A long one says "no limit".
        if self.max_lifetime.is_some_and(|t| t.is_zero()) {
            return Err(Error::Config(
                "max_lifetime must be more than zero (left out, it is 30 minutes); for \
                 practically no limit, write a long one, such as P30D"
                    .to_owned(),
            ));
        }
        let (own, modes) = match self.dialect {
            Dialect::Postgres => (POSTGRES_PROPERTIES, POSTGRES_SSL_MODES),
            Dialect::MySql | Dialect::MariaDb => (MYSQL_PROPERTIES, MYSQL_SSL_MODES),
            Dialect::Sqlite => (SQLITE_PROPERTIES, &[][..]),
        };
        // What goes to mysql_async, asked about all together after the loop: it reads some
        // settings against each other (`pool_min` against `pool_max`).
        let mut to_mysql_async = Vec::new();
        for (name, value) in &self.data_source_properties {
            if name.trim().is_empty() {
                return Err(Error::Config(
                    "a data_source_properties name cannot be blank".to_owned(),
                ));
            }
            // Java's one refusal. The drivers read no other name as the login: tokio-postgres
            // reads `user` and `password`, mysql_async no login at all among its settings.
            if name.eq_ignore_ascii_case("user") || name.eq_ignore_ascii_case("password") {
                let login = if name.eq_ignore_ascii_case("user") {
                    "username"
                } else {
                    "password"
                };
                return Err(Error::Config(format!(
                    "'{name}' does not belong in data_source_properties, where it would silently \
                     win over {login}; set {login} instead"
                )));
            }
            let key = self.read_as(name);
            // Every name Ekbatan does not read itself goes to the driver as written. A name or a
            // value the driver can't read is refused here, before connecting, as the driver
            // would refuse it.
            if !own.contains(&key.as_str()) {
                match self.dialect {
                    Dialect::Postgres => postgres_property(name, value)?,
                    Dialect::MySql | Dialect::MariaDb => {
                        to_mysql_async.push((name.as_str(), value.as_str()))
                    }
                    Dialect::Sqlite => sqlite_property(name)?,
                }
                continue;
            }
            match key.as_str() {
                "sslmode" if !modes.contains(&value.to_ascii_lowercase().as_str()) => {
                    return Err(Error::Config(format!(
                        "data_source_properties 'sslmode' must be one of: {}",
                        modes.join(", ")
                    )));
                }
                "statement-cache-capacity" | "connect_timeout" | "busy_timeout" => {
                    parse::<u64>(name, value)?;
                }
                "cache_size" => {
                    parse::<i64>(name, value)?;
                }
                // MySQL's and MariaDB's (PostgreSQL's goes to tokio-postgres): whether a pool
                // over several hosts passes over a server that only reads.
                "target_session_attrs" if !matches!(value.as_str(), "any" | "read-write") => {
                    return Err(Error::Config(
                        "data_source_properties 'target_session_attrs' must be any or read-write \
                         on MySQL and MariaDB"
                            .to_owned(),
                    ));
                }
                "journal_mode" | "synchronous" | "foreign_keys" => {
                    let allowed = match key.as_str() {
                        "journal_mode" => SQLITE_JOURNAL_MODES,
                        "synchronous" => SQLITE_SYNCHRONOUS,
                        _ => SQLITE_SWITCHES,
                    };
                    if !allowed.contains(&value.trim().to_ascii_lowercase().as_str()) {
                        return Err(Error::Config(format!(
                            "data_source_properties '{name}' must be one of: {}",
                            allowed.join(", ")
                        )));
                    }
                }
                _ => {}
            }
        }
        if matches!(self.dialect, Dialect::MySql | Dialect::MariaDb) {
            mysql_properties(&self.url, &to_mysql_async)?;
            self.mysql_tls_given_once()?;
        }
        Ok(())
    }

    /// The URL is one of the forms read, for the config's dialect: one of `FORMS` that names its
    /// database (on MariaDB `mysql://` too, the driver's scheme, which `from_url` gives), or, on
    /// PostgreSQL, a `key=value` connection string.
    fn check_form(&self) -> Result<(), Error> {
        let form = form(&self.url);
        let read = match &form {
            Form::Read(database, _) => {
                *database == self.dialect
                    || (self.dialect == Dialect::MariaDb && *database == Dialect::MySql)
            }
            Form::NoScheme => self.dialect == Dialect::Postgres && conninfo_shaped(&self.url),
            Form::Jdbc | Form::Other(_) => false,
        };
        if read {
            return Ok(());
        }
        Err(unread(&self.url, &form, Some(self.dialect)))
    }

    /// The name Ekbatan reads a property by: on SQLite, a PRAGMA's name in lower case, since
    /// SQLite reads it in any letter case (`Cache_Size` is `cache_size`, `Journal_Mode` Ekbatan's
    /// own `journal_mode`); any other name as written, Ekbatan's `statement-cache-capacity`
    /// included.
    fn read_as(&self, name: &str) -> String {
        if self.dialect == Dialect::Sqlite && pragma_shaped(name) {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        }
    }

    /// MySQL and MariaDB: TLS is given by Ekbatan's `sslmode` or by mysql_async's own switches
    /// (`require_ssl`, `verify_ca`, `verify_identity`), never both. Each says whether TLS is
    /// used and what is checked, and each would replace the other, so one would be dropped in
    /// silence. `built_in_roots`, `sslca`, `sslcert` and `sslkey` go with either.
    fn mysql_tls_given_once(&self) -> Result<(), Error> {
        if self.property("sslmode").is_none() {
            return Ok(());
        }
        let in_url = url_settings(&self.url);
        let switches: Vec<String> = MYSQL_TLS_SWITCHES
            .iter()
            .filter(|switch| {
                self.property(switch).is_some() || in_url.iter().any(|(name, _)| name == *switch)
            })
            .map(|switch| format!("'{switch}'"))
            .collect();
        if switches.is_empty() {
            return Ok(());
        }
        Err(Error::Config(format!(
            "data_source_properties give TLS twice: Ekbatan's 'sslmode' and mysql_async's {}, and \
             each would replace the other. Give one: sslmode, or mysql_async's require_ssl, \
             verify_ca and verify_identity (sslca, sslcert, sslkey and built_in_roots go with \
             either)",
            switches.join(", ")
        )))
    }

    /// SQLite's own rules: a file named by `sqlite://<path>`, no login (SQLite has none, as
    /// ekbatan-py says), no in-memory database (each of the connections Ekbatan opens to one
    /// database, its pools' and the migrator's, would see an empty one of its own).
    fn validate_sqlite(&self) -> Result<(), Error> {
        let Some(path) = self.sqlite_path() else {
            return Err(unread(&self.url, &form(&self.url), Some(Dialect::Sqlite)));
        };
        if path.trim().is_empty() {
            return Err(Error::Config(
                "A SQLite URL needs the path of its database file: sqlite://<path>".to_owned(),
            ));
        }
        if path.trim() == ":memory:" {
            return Err(Error::Config(
                "The URL names an in-memory SQLite database (:memory:), which Ekbatan does not \
                 open: each connection Ekbatan opens to one database (its pools' and the \
                 migrator's) would get a database of its own. Name a file: sqlite://<path> \
                 (a temporary folder for tests)"
                    .to_owned(),
            ));
        }
        if path.starts_with("file:") {
            return Err(Error::Config(
                "The URL names a SQLite URI (file:...), which Ekbatan does not read: name the \
                 file's path, sqlite://<path>, and put its settings in data_source_properties"
                    .to_owned(),
            ));
        }
        if path.contains('?') {
            return Err(Error::Config(
                "A SQLite URL names its file only; its settings go in data_source_properties \
                 (DataSourceConfig::from_url reads them from the URL)"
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

    /// How a SQLite connection is set up: the properties given, in their order (the last value
    /// of a name wins), Ekbatan's defaults for the rest. Built in code, that is the order they
    /// were added in; read from a config file, it is the order of their names, as the file's
    /// object comes sorted (serde_json keeps no key order), so two spellings of one PRAGMA in a
    /// file end with the one whose name sorts last. A PRAGMA's name is read in any letter case,
    /// and handed over in lower case, which SQLite reads the same.
    pub(crate) fn sqlite_settings(
        &self,
    ) -> Result<crate::persistence::sqlite::SqliteSettings, Error> {
        let mut settings = crate::persistence::sqlite::SqliteSettings::default();
        for (name, value) in &self.data_source_properties {
            match self.read_as(name).as_str() {
                "statement-cache-capacity" => {}
                "busy_timeout" => {
                    settings.busy_timeout = Duration::from_millis(parse::<u64>(name, value)?);
                }
                "journal_mode" => settings.journal_mode = value.trim().to_ascii_uppercase(),
                "synchronous" => settings.synchronous = Some(value.trim().to_ascii_uppercase()),
                "foreign_keys" => {
                    settings.foreign_keys = matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "true" | "on" | "1" | "yes"
                    );
                }
                "cache_size" => settings.cache_size = Some(parse::<i64>(name, value)?),
                pragma => settings
                    .other_pragmas
                    .push((pragma.to_owned(), value.clone())),
            }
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

/// A URL, as how it starts reads.
enum Form<'a> {
    /// One of `FORMS`: the database it names, and the text after its prefix.
    Read(Dialect, &'a str),
    /// A JDBC URL, `jdbc:...`: Java's form.
    Jdbc,
    /// `scheme://...` with a scheme not read here, a plain word that may be shown.
    Other(&'a str),
    /// No `scheme://` at its start: `sqlite:wallet.db`, `db:5432/wallet`, a `key=value` string
    /// (a `://` inside a value doesn't make it a URL).
    NoScheme,
}

fn form(url: &str) -> Form<'_> {
    for (prefix, dialect) in FORMS {
        if let Some(rest) = url.strip_prefix(prefix) {
            return Form::Read(*dialect, rest);
        }
    }
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("jdbc:"))
    {
        return Form::Jdbc;
    }
    match url.split_once("://") {
        Some((scheme, _)) if scheme_word(scheme) => Form::Other(scheme),
        _ => Form::NoScheme,
    }
}

/// Whether `text` is a scheme's name, as a URL's scheme is written (`oracle`, Python's
/// `postgresql+psycopg`): a letter, then letters, digits, `+`, `-`, `.` or `_`.
fn scheme_word(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_'))
}

/// The database's name, as a message gives it.
fn database_name(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "PostgreSQL",
        Dialect::MySql => "MySQL",
        Dialect::MariaDb => "MariaDB",
        Dialect::Sqlite => "SQLite",
    }
}

const SQLITE_FORM: &str = "A SQLite URL is written sqlite://<path to the file>: sqlite://wallet.db \
                           in the working directory, sqlite:///var/data/wallet.db in full";

/// The forms read for a config of `dialect`, or for any database (`None`: `from_url` and a
/// config file, which read the dialect from the URL), as a refusal lists them.
fn forms_read(dialect: Option<Dialect>) -> &'static str {
    match dialect {
        None => {
            "A URL is written postgres://host:5432/db (or postgresql://), mysql://host:3306/db, \
             mariadb://host:3306/db or sqlite://<path to the file>, with the login in username \
             and password"
        }
        Some(Dialect::Postgres) => {
            "A PostgreSQL URL is written postgres://host:5432/db (or postgresql://), or as a \
             key=value string (host=db dbname=wallet), with the login in username and password"
        }
        Some(Dialect::MySql) => {
            "A MySQL URL is written mysql://host:3306/db, with the login in username and password"
        }
        Some(Dialect::MariaDb) => {
            "A MariaDB URL is written mariadb://host:3306/db (or mysql://), with the login in \
             username and password"
        }
        Some(Dialect::Sqlite) => SQLITE_FORM,
    }
}

/// Why `url`, of `form`, is not read by a config of `dialect` (`None`: any database). No refusal
/// repeats the URL, which can carry a password: only the scheme it starts with is shown, and
/// only when it is a plain word.
fn unread(url: &str, form: &Form, dialect: Option<Dialect>) -> Error {
    Error::Config(match form {
        Form::Jdbc => jdbc_refusal(url),
        // Only `validate` refuses a form that is read: one of another database than the config's.
        Form::Read(read, _) => format!(
            "The URL starts '{}', {}'s form, and the config's dialect is {}. {}.",
            &url[..url.find("://").map_or(0, |at| at + 3)],
            database_name(*read),
            dialect.map_or_else(String::new, |given| format!("Dialect::{given:?}")),
            forms_read(dialect)
        ),
        Form::Other(scheme) => format!(
            "The URL starts '{scheme}://', which is not read here. {}.",
            forms_read(dialect)
        ),
        Form::NoScheme
            if url.starts_with("sqlite:") && matches!(dialect, None | Some(Dialect::Sqlite)) =>
        {
            format!("The URL starts 'sqlite:' without '//'. {SQLITE_FORM}.")
        }
        Form::NoScheme => format!(
            "The URL starts with no scheme (such as postgres://) to tell the database by. {}.",
            forms_read(dialect)
        ),
    })
}

/// A JDBC URL's refusal, as Python's: Java's form, with the form read here for its database. Only
/// its scheme is shown (`jdbc:mysql:aurora://...`, `jdbc:sqlite:...`), and only when made of
/// plain words.
fn jdbc_refusal(url: &str) -> String {
    let (jdbc, after) = url.split_at(5);
    let shown = match after.split_once("://") {
        Some((scheme, _)) if scheme.split(':').all(plain_word) => {
            format!(" ({jdbc}{scheme}://...)")
        }
        _ => match after.split_once(':') {
            Some((driver, _)) if plain_word(driver) => format!(" ({jdbc}{driver}:...)"),
            _ => String::new(),
        },
    };
    let driver = after
        .split([':', '/'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let database = match driver.as_str() {
        "postgresql" => Some(Dialect::Postgres),
        "mysql" => Some(Dialect::MySql),
        "mariadb" => Some(Dialect::MariaDb),
        "sqlite" => Some(Dialect::Sqlite),
        _ => None,
    };
    let here = match database {
        Some(Dialect::Postgres) => {
            "A PostgreSQL URL is written postgres://host:5432/db, with the login in username and \
             password"
        }
        Some(Dialect::MariaDb) => {
            "A MariaDB URL is written mariadb://host:3306/db, with the login in username and \
             password"
        }
        Some(dialect) => forms_read(Some(dialect)),
        None => forms_read(None),
    };
    format!(
        "The URL is a JDBC URL{shown}, which is the Java port's form. Here {}{}.",
        here[..1].to_ascii_lowercase(),
        &here[1..]
    )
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

/// Refuses a URL whose text carries a login or a secret - a user or a password before an `@`, or
/// a setting that holds one - read where Java's `JdbcUrlCredentials` reads a URL's text, and in
/// a PostgreSQL `key=value` connection string given as the URL. Only names are read, never
/// values; each refused setting is named once.
fn check_url(url: &str, dialect: Dialect) -> Result<(), Error> {
    let mut refusals: Vec<(String, &str)> = Vec::new();
    let mut found = Found::default();
    if is_conninfo(dialect, url) {
        found.settings = conninfo_names(url);
    } else if dialect == Dialect::Sqlite && url.starts_with(SQLITE_PREFIX) {
        // A file's path, which may hold any character: SQLite has no login.
        return Ok(());
    } else {
        read_url(url, &mut found);
    }
    match (found.user, found.password) {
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
    let settings = found.settings;
    let mut named: Vec<String> = Vec::new();
    for (name, has_value) in &settings {
        // A setting with no value carries nothing.
        if !has_value {
            continue;
        }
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
    Ok(())
}

/// Whether a PostgreSQL URL is to be read as libpq's `key=value` connection string, PostgreSQL's
/// other form of URL: text that starts with no `scheme://`, as tokio-postgres reads all but a
/// `postgres://` or `postgresql://` URL that way. A `://` inside a value doesn't make a string a
/// URL. (`validate` takes it only when it starts as one, `conninfo_shaped`.)
pub(crate) fn is_conninfo(dialect: Dialect, url: &str) -> bool {
    dialect == Dialect::Postgres && matches!(form(url), Form::NoScheme)
}

/// Whether `text` reads as a libpq `key=value` connection string: it holds a `keyword=value`
/// word, the keyword made of letters, digits and `_`. One tokio-postgres can't read in full (a
/// word it stops at, an open quote) still goes to it, which refuses it with its own reason when
/// connecting.
fn conninfo_shaped(text: &str) -> bool {
    conninfo_names(text)
        .iter()
        .any(|(name, _)| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// What a URL's text carries: its settings, each name as written with whether a value follows
/// it; a user or a password before an `@`; and where each host of its host part is written.
#[derive(Default)]
struct Found {
    settings: Vec<(String, bool)>,
    user: bool,
    password: bool,
    hosts: Vec<std::ops::Range<usize>>,
}

/// Where each host of `url`'s host part is written, as Java's drivers read a host part
/// (`read_hosts`): `h1:3306,h2` names two, `(host=a,port=1)` one. None for a URL without a host
/// part after `//`.
pub(crate) fn url_hosts(url: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Found::default();
    read_url(url, &mut found);
    found.hosts
}

/// Java's `JdbcUrlCredentials.read`: a URL's text read where the drivers Java accepts read
/// settings, and nowhere else - a word such as `password` in a host name, a database name or
/// inside another setting's value is not a setting. Each URL held inside it (an SSH tunnel's
/// real URL) is read the same way, from its `jdbc:` to the next one's.
fn read_url(url: &str, found: &mut Found) {
    read_one(url, found, true);
    let mut nested = index_of_jdbc(url, 1);
    while let Some(start) = nested {
        let next = index_of_jdbc(url, start + 1);
        read_one(&url[start..next.unwrap_or(url.len())], found, false);
        nested = next;
    }
}

fn index_of_jdbc(text: &str, from: usize) -> Option<usize> {
    text.char_indices().map(|(i, _)| i).find(|&i| {
        i >= from
            && text
                .get(i..i + 5)
                .is_some_and(|s| s.eq_ignore_ascii_case("jdbc:"))
    })
}

/// One URL, read in the form it is written in, as Java reads it: with a host part after `//`, a
/// login before an `@` and MySQL's host settings in parentheses, then `;` settings right after
/// the host part, or the query after `?` (settings separated by `&`) and `;` settings in the
/// path; with settings from the start, `;` settings; otherwise the query.
fn read_one(url: &str, found: &mut Found, outer: bool) {
    let question = url.find('?');
    let semicolon = url.find(';');
    if let Some(slashes) = url.find("//")
        && question.is_none_or(|q| slashes < q)
        && semicolon.is_none_or(|s| slashes < s)
        && !url[..slashes].contains('=')
    {
        let (end, hosts) = read_hosts(url, slashes + 2, found);
        if outer {
            found.hosts = hosts;
        }
        if url[end..].starts_with(';') {
            read_semicolon_settings(&url[end + 1..], found);
            return;
        }
        let query = url[end..].find('?').map(|q| q + end);
        let path = &url[end..query.unwrap_or(url.len())];
        if let Some(at) = path.find(';') {
            read_semicolon_settings(&path[at + 1..], found);
        }
        if let Some(query) = query {
            read_query(&url[query + 1..], found);
        }
        return;
    }
    let stop = match (question, semicolon) {
        (Some(q), Some(s)) => Some(q.min(s)),
        (q, s) => q.or(s),
    };
    if url[..stop.unwrap_or(url.len())].contains('=') {
        read_semicolon_settings(url, found);
    } else if let Some(question) = question {
        read_query(&url[question + 1..], found);
    }
}

fn read_query(query: &str, found: &mut Found) {
    for piece in query.split('&') {
        add_setting(piece, found);
    }
}

fn read_semicolon_settings(settings: &str, found: &mut Found) {
    for piece in settings.split(';') {
        read_semicolon_piece(piece, true, found);
    }
}

/// The host part, read as MySQL's driver reads it: it ends at the first `/`, `?` or `#`, or at a
/// `;` or the end outside parentheses. Each host of a list (`h1,h2`) can carry its own user and
/// password before an `@`. Inside parentheses are MySQL's host settings: separated by `,` in
/// `(host=h1,user=a)`, one to each pair in `address=(host=h1)(user=a)`. Where it ends, and where
/// each host it names is written.
fn read_hosts(url: &str, start: usize, found: &mut Found) -> (usize, Vec<std::ops::Range<usize>>) {
    let mut depth = 0;
    let mut host_start = start;
    let mut at: Option<usize> = None;
    let mut parenthesis = start;
    let mut hosts = Vec::new();
    for (i, c) in url[start..].char_indices().map(|(i, c)| (i + start, c)) {
        if matches!(c, '/' | '?' | '#') || (depth == 0 && matches!(c, ';' | ',')) {
            if depth > 0 {
                // An unclosed parenthesis: what follows it is still read as settings.
                read_host_settings(url, host_start, at, &url[parenthesis..i], found);
                depth = 0;
            }
            if let Some(at) = at {
                read_user_info(&url[host_start..at], found);
            }
            hosts.push(host_start..i);
            if c != ',' {
                return (i, hosts);
            }
            host_start = i + 1;
            at = None;
        } else if c == '(' {
            if depth == 0 {
                parenthesis = i + 1;
            }
            depth += 1;
        } else if c == ')' && depth > 0 {
            depth -= 1;
            if depth == 0 {
                read_host_settings(url, host_start, at, &url[parenthesis..i], found);
            }
        } else if depth == 0 && c == '@' && at.is_none() {
            at = Some(i);
        }
    }
    if depth > 0 {
        read_host_settings(url, host_start, at, &url[parenthesis..], found);
    }
    if let Some(at) = at {
        read_user_info(&url[host_start..at], found);
    }
    hosts.push(host_start..url.len());
    (url.len(), hosts)
}

/// One pair of parentheses of a host: one setting in MySQL's `address=` form, a list in its
/// other form.
fn read_host_settings(
    url: &str,
    host_start: usize,
    at: Option<usize>,
    inside: &str,
    found: &mut Found,
) {
    let mut form = at.map_or(host_start, |at| at + 1);
    while url[form..].starts_with([' ', '[']) {
        form += 1;
    }
    if url
        .get(form..form + 8)
        .is_some_and(|s| s.eq_ignore_ascii_case("address="))
    {
        add_setting(inside, found);
    } else {
        for piece in inside.split(',') {
            add_setting(piece, found);
        }
    }
}

/// What comes before an `@`: a user before the `:`, a password after it.
fn read_user_info(user_info: &str, found: &mut Found) {
    let info = user_info.trim();
    let (user, password) = match info.split_once(':') {
        Some((user, password)) => (user, Some(password)),
        None => (info, None),
    };
    if !user.trim().is_empty() {
        found.user = true;
    }
    if password.is_some_and(|password| !password.trim().is_empty()) {
        found.password = true;
    }
}

/// One piece of `;` settings: a name before its `=`, after any `:`. A value that opens with a
/// quote or a parenthesis can hold a setting of its own (DataDirect's
/// `AlternateServers=(db2:5432;Password=x)`), read too, one level deep.
fn read_semicolon_piece(piece: &str, outer: bool, found: &mut Found) {
    let Some(equals) = piece.find('=') else {
        return;
    };
    let name = &piece[..equals];
    let name = name.rfind(':').map_or(name, |colon| &name[colon + 1..]);
    add_setting(&format!("{name}{}", &piece[equals..]), found);
    let value = piece[equals + 1..].trim_start();
    if outer && value.starts_with(['"', '\'', '(']) {
        read_semicolon_piece(&value[1..], false, found);
    }
}

/// A `name=value` piece, or a bare name: the name with its `%XX` escapes decoded and its spaces
/// trimmed. A name holding `/` is part of a path, never a setting.
fn add_setting(piece: &str, found: &mut Found) {
    let (name, value) = match piece.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (piece, None),
    };
    let name = decoded(name);
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        return;
    }
    found.settings.push((
        name.to_owned(),
        value.is_some_and(|value| !value.trim().is_empty()),
    ));
}

/// The settings a PostgreSQL `key=value` connection string carries, each with whether a value
/// follows it, read as `conninfo_pieces` reads them (a quoted value is one value, `''` none) but
/// on past what tokio-postgres would stop at or refuse - an empty name, a word with no `=`, an
/// open quote - so that a login written there is found wherever it stands in the text.
fn conninfo_names(text: &str) -> Vec<(String, bool)> {
    let mut names = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            return names;
        }
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && *c != '=') {
            name.push(c);
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&'=').is_none() {
            continue;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut has_value = false;
        if chars.next_if_eq(&'\'').is_some() {
            // Up to the closing quote, or the end; a backslash takes the character after it.
            while let Some(c) = chars.next() {
                match c {
                    '\'' => break,
                    '\\' => {
                        chars.next();
                        has_value = true;
                    }
                    _ => has_value = true,
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                has_value = true;
                if c == '\\' {
                    chars.next();
                }
            }
        }
        if !name.is_empty() {
            names.push((name, has_value));
        }
    }
}

/// `%XX` escapes decoded, as the drivers and SQLAlchemy decode a URL's settings. A `+` stays a
/// `+` (a time zone's sign), and text with a malformed escape stays as written.
pub(crate) fn decoded(text: &str) -> String {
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

/// A name Ekbatan does not read itself, for PostgreSQL: tokio-postgres is asked whether it reads
/// it with this value, as it reads a URL's settings. The value never shows in a refusal.
fn postgres_property(name: &str, value: &str) -> Result<(), Error> {
    let probe = format!(
        "postgres://localhost/ekbatan?{}={}",
        url_encoded(name),
        url_encoded(value)
    );
    let Err(error) = probe.parse::<tokio_postgres::Config>() else {
        return Ok(());
    };
    // tokio-postgres's reasons name the setting only: "unknown option `x`", "invalid value for
    // option `x`".
    let unknown = std::error::Error::source(&error)
        .is_some_and(|cause| cause.to_string().starts_with("unknown option"));
    Err(Error::Config(if unknown {
        format!(
            "data_source_properties '{name}' is not a setting read for PostgreSQL: Ekbatan reads {}, \
             and tokio-postgres (the driver) reads libpq's names, such as target_session_attrs \
             and keepalives. Names are case-sensitive.",
            POSTGRES_PROPERTIES.join(", ")
        )
    } else {
        format!(
            "data_source_properties '{name}' has a value tokio-postgres (the driver) can't read"
        )
    }))
}

/// The names Ekbatan does not read itself, for MySQL and MariaDB: mysql_async is asked whether it
/// reads them, all together after the URL's own settings, as the connection will hand them over
/// (it reads `pool_min` against `pool_max`). The value never shows in a refusal (mysql_async's
/// own message repeats it).
fn mysql_properties(url: &str, passed: &[(&str, &str)]) -> Result<(), Error> {
    let query = url
        .split_once('#')
        .map_or(url, |(url, _)| url)
        .split_once('?')
        .map_or("", |(_, query)| query);
    let probe = with_query(&format!("mysql://localhost/ekbatan?{query}"), passed);
    // Where the setting was written, for the message.
    let named = |param: &str| {
        if passed.iter().any(|(name, _)| *name == param) {
            format!("data_source_properties '{param}'")
        } else {
            format!("url's '{param}' setting")
        }
    };
    match mysql_async::Opts::from_url(&probe) {
        Ok(_) => Ok(()),
        Err(mysql_async::UrlError::UnknownParameter { param }) => Err(Error::Config(format!(
            "{} is not a setting read for MySQL and MariaDB: Ekbatan reads {}, and mysql_async \
             (the driver) reads its URL parameters, such as compression and tcp_keepalive. Names \
             are case-sensitive.",
            named(&param),
            MYSQL_PROPERTIES.join(", ")
        ))),
        Err(mysql_async::UrlError::InvalidParamValue { param, .. }) => Err(Error::Config(format!(
            "{} has a value mysql_async (the driver) can't read",
            named(&param)
        ))),
        Err(mysql_async::UrlError::InvalidPoolConstraints { .. }) => Err(Error::Config(
            "mysql_async (the driver) refuses its pool_min above its pool_max (10 and 100 unless \
             set)"
                .to_owned(),
        )),
        Err(mysql_async::UrlError::FeatureRequired { param, .. }) => Err(Error::Config(format!(
            "{} needs a part of mysql_async that Ekbatan is not built with",
            named(&param)
        ))),
        Err(_) => Err(Error::Config(
            "url's settings are not ones mysql_async (the driver) can read".to_owned(),
        )),
    }
}

/// A name Ekbatan does not read itself, for SQLite: a PRAGMA, which SQLite must know, in any
/// letter case as SQLite reads it. One it doesn't know is refused: SQLite would skip it in
/// silence, so a misspelt name would do nothing. Its value is SQLite's to read when a
/// connection opens.
fn sqlite_property(name: &str) -> Result<(), Error> {
    let pragmas = crate::persistence::sqlite::pragmas()?;
    if pragma_shaped(name)
        && pragmas
            .names
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
    {
        return Ok(());
    }
    Err(Error::Config(format!(
        "data_source_properties '{name}' is not a setting read for SQLite: Ekbatan reads \
         statement-cache-capacity, and runs any other name as a PRAGMA, which SQLite {} must know \
         (PRAGMA pragma_list lists them; any letter case). SQLite would skip one it doesn't know \
         in silence.",
        pragmas.version
    )))
}

/// Whether `name` has a PRAGMA's shape: letters and `_`.
fn pragma_shaped(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')
}

/// The settings of a URL's query, names and values `%XX`-decoded, in the order written.
pub(crate) fn url_settings(url: &str) -> Vec<(String, String)> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split_once('#').map_or(query, |(query, _)| query);
    query
        .split('&')
        .filter(|piece| !piece.is_empty())
        .map(|piece| {
            let (name, value) = piece.split_once('=').unwrap_or((piece, ""));
            (decoded(name), decoded(value))
        })
        .collect()
}

/// `url` with `settings` added after its own query, each `%XX`-escaped, before any `#`: the
/// drivers read the later of two settings of one name.
pub(crate) fn with_query(url: &str, settings: &[(&str, &str)]) -> String {
    let (url, fragment) = url
        .split_once('#')
        .map_or((url, None), |(u, f)| (u, Some(f)));
    let mut out = url.to_owned();
    for (name, value) in settings {
        let separator = match out.split_once('?') {
            None => Some('?'),
            Some((_, query)) if query.is_empty() || query.ends_with('&') => None,
            Some(_) => Some('&'),
        };
        out.extend(separator);
        out.push_str(&url_encoded(name));
        out.push('=');
        out.push_str(&url_encoded(value));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// `text` as a URL's query holds it: every byte but letters, digits and `-._~` written `%XX`.
pub(crate) fn url_encoded(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// A property's value read as a number; the error names the property, not the value.
fn parse<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, Error> {
    value.parse().map_err(|_| {
        Error::Config(format!(
            "data_source_properties '{name}' has a value that can't be read"
        ))
    })
}

impl fmt::Debug for DataSourceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataSourceConfig")
            .field("dialect", &self.dialect)
            .field(
                "url",
                &if is_conninfo(self.dialect, &self.url) {
                    redact_conninfo(&self.url)
                } else {
                    redact_url(&self.url)
                },
            )
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("maximum_pool_size", &self.maximum_pool_size)
            .field("minimum_idle", &self.minimum_idle)
            .field("idle_timeout", &self.idle_timeout)
            .field("pool_timeout", &self.pool_timeout)
            .field("max_lifetime", &self.max_lifetime)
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

/// A libpq `key=value` connection string (PostgreSQL's other form of URL) as it may be printed:
/// `host=<redacted> password=<redacted>` - every value hidden, as a URL's query values are (a
/// `password=` among them would otherwise show). One that can't be read is hidden whole.
fn redact_conninfo(conninfo: &str) -> String {
    match conninfo_pieces(conninfo) {
        Some(pieces) => pieces
            .iter()
            .map(|(keyword, _)| format!("{keyword}=<redacted>"))
            .collect::<Vec<_>>()
            .join(" "),
        None => "<redacted>".to_owned(),
    }
}

/// The `keyword = value` pieces of a libpq connection string, each with its text as written,
/// read as tokio-postgres reads them; `None` for a string it can't read.
pub(crate) fn conninfo_pieces(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut pieces = Vec::new();
    let mut chars = text.char_indices().peekable();
    let at = |chars: &mut std::iter::Peekable<std::str::CharIndices>| {
        chars.peek().map_or(text.len(), |(i, _)| *i)
    };
    loop {
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        let Some(&(start, _)) = chars.peek() else {
            return Some(pieces);
        };
        while chars
            .next_if(|(_, c)| !c.is_whitespace() && *c != '=')
            .is_some()
        {}
        let keyword = &text[start..at(&mut chars)];
        if keyword.is_empty() {
            return None;
        }
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        chars.next_if(|(_, c)| *c == '=')?;
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        if chars.next_if(|(_, c)| *c == '\'').is_some() {
            // Up to the closing quote; a backslash takes the character after it.
            loop {
                match chars.next()? {
                    (_, '\\') => {
                        chars.next()?;
                    }
                    (_, '\'') => break,
                    _ => {}
                }
            }
        } else {
            let mut empty = true;
            while let Some((_, c)) = chars.next_if(|(_, c)| !c.is_whitespace()) {
                empty = false;
                if c == '\\' {
                    chars.next();
                }
            }
            if empty {
                return None;
            }
        }
        pieces.push((keyword, &text[start..at(&mut chars)]));
    }
}

/// The URL as it may be printed: `scheme://user:<redacted>@host/db?name=<redacted>` - the
/// password before an `@` and every value of the query hidden (a value there can be a secret).
/// Settings written elsewhere, where Java's drivers read some (MySQL's host settings in
/// parentheses, `;` settings after the host part or in the path), and a `#` part are hidden
/// whole.
fn redact_url(url: &str) -> String {
    let Some(start) = url.find("://").map(|at| at + 3) else {
        return url.to_owned();
    };
    let rest = &url[start..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut shown = url[..start].to_owned();
    let hosts = |hosts: &str| {
        if hosts.contains(['(', '=', ';']) {
            "<redacted>".to_owned()
        } else {
            hosts.to_owned()
        }
    };
    match rest[..end].rsplit_once('@') {
        Some((login, after_login)) => {
            let user = login.split_once(':').map_or(login, |(user, _)| user);
            let hidden = if login.contains(':') {
                ":<redacted>"
            } else {
                ""
            };
            shown.push_str(&format!("{}{hidden}@{}", hosts(user), hosts(after_login)));
        }
        None => shown.push_str(&hosts(&rest[..end])),
    }
    let after = &rest[end..];
    let (after, fragment) = match after.split_once('#') {
        Some((before, _)) if !before.contains('?') => (before, true),
        _ => (after, false),
    };
    let path = |path: &str| match path.split_once(';') {
        Some((before, _)) => format!("{before};<redacted>"),
        None => path.to_owned(),
    };
    match after.split_once('?') {
        Some((before, query)) => {
            let pieces: Vec<String> = query
                .split('&')
                .map(|piece| match piece.split_once('=') {
                    Some((name, _)) => format!("{name}=<redacted>"),
                    None if piece.is_empty() => String::new(),
                    None => "<redacted>".to_owned(),
                })
                .collect();
            shown.push_str(&format!("{}?{}", path(before), pieces.join("&")));
        }
        None => shown.push_str(&path(after)),
    }
    if fragment {
        shown.push_str("#<redacted>");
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
    fn urls_give_the_dialect_and_properties() {
        let config =
            DataSourceConfig::from_url("mariadb://db:3306/app?charset=utf8mb4", 5).unwrap();
        assert_eq!(config.dialect, Dialect::MariaDb);
        assert_eq!(config.url, "mysql://db:3306/app");
        assert_eq!(
            config.data_source_properties,
            [("charset".to_owned(), "utf8mb4".to_owned())]
        );
        assert_eq!(
            DataSourceConfig::from_url("postgresql://h/db", 1)
                .unwrap()
                .dialect,
            Dialect::Postgres
        );
        let login = DataSourceConfig::from_url(&format!("postgres://app:{PASSWORD}@h/db"), 1)
            .unwrap_err()
            .to_string();
        assert!(!login.contains(PASSWORD), "{login}");
        assert!(DataSourceConfig::from_url("oracle://h:1521/x", 1).is_err());
    }

    /// bb8, the pool, panics on a zero idle timeout or a zero wait for a connection: each is
    /// refused by name instead. Leak detection takes any duration, zero for off: the 2-second
    /// floor is Hikari's, and no Hikari runs here.
    #[test]
    fn a_zero_pool_timeout_is_refused_by_name_and_leak_detection_takes_any_duration() {
        let base = DataSourceConfig::new(Dialect::Postgres, "postgres://h/db", 5);
        let refused = |change: fn(&mut DataSourceConfig)| {
            let mut config = base.clone();
            change(&mut config);
            config.validate().unwrap_err().to_string()
        };
        assert!(refused(|c| c.idle_timeout = Some(Duration::ZERO)).contains(
            "idle_timeout must be more than zero (left out, it is 10 minutes); to keep idle \
                           connections open, write a long one, such as P30D"
        ));
        assert!(
            refused(|c| c.pool_timeout = Some(Duration::ZERO))
                .contains("pool_timeout must be more than zero (left out, it is 30 seconds)")
        );
        let mut fine = base.clone();
        fine.idle_timeout = Some(Duration::from_nanos(1));
        fine.pool_timeout = Some(Duration::from_nanos(1));
        fine.leak_detection_threshold = Some(Duration::ZERO);
        assert!(fine.validate().is_ok());
        for threshold in [
            Duration::from_millis(1),
            Duration::from_millis(1_999),
            Duration::from_secs(2),
        ] {
            fine.leak_detection_threshold = Some(threshold);
            assert!(fine.validate().is_ok(), "{threshold:?}");
        }
    }

    /// A connection's age limit: zero is refused (bb8 panics on it, and HikariCP and SQLAlchemy
    /// read it two opposite ways), saying how to write "no limit"; any duration above zero is
    /// taken, with no floor: HikariCP's 30 seconds is HikariCP's, and no HikariCP runs here.
    #[test]
    fn a_zero_max_lifetime_is_refused_and_any_other_is_taken() {
        let mut config = DataSourceConfig::new(Dialect::Postgres, "postgres://h/db", 5);
        assert_eq!(config.max_lifetime, None);
        config.max_lifetime = Some(Duration::ZERO);
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "invalid configuration: max_lifetime must be more than zero (left out, it is 30 \
             minutes); for practically no limit, write a long one, such as P30D"
        );
        for lifetime in [
            Duration::from_nanos(1),
            Duration::from_secs(1),
            Duration::from_secs(29),
            Duration::from_secs(30 * 24 * 3600),
        ] {
            config.max_lifetime = Some(lifetime);
            assert!(config.validate().is_ok(), "{lifetime:?}");
        }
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
        assert!(refused(|c| c.maximum_pool_size = 0).contains("maximum_pool_size"));
        assert!(refused(|c| c.minimum_idle = Some(6)).contains("minimum_idle"));
        assert!(refused(|c| c.username = Some(" ".to_owned())).contains("username"));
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
        // From `from_url`: the same, and an empty login is dropped from the URL kept.
        let m =
            DataSourceConfig::from_url(&format!("mysql://db.internal/x?password={PASSWORD}"), 1)
                .unwrap_err()
                .to_string();
        assert!(
            m.contains("the login password (its 'password' setting)"),
            "{m}"
        );
        let kept = DataSourceConfig::from_url("postgresql://@db.internal:5432/x", 1).unwrap();
        assert_eq!(kept.url, "postgres://db.internal:5432/x");
    }

    /// A libpq `key=value` string given as a PostgreSQL URL: printing the config hides every
    /// value, a `password=` among them.
    #[test]
    fn debug_hides_every_value_of_a_connection_string() {
        let config = DataSourceConfig::new(
            Dialect::Postgres,
            format!("host=db dbname = 'my app' password={PASSWORD} sslmode=require"),
            5,
        );
        let shown = format!("{config:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(
            shown.contains(
                "\"host=<redacted> dbname=<redacted> password=<redacted> sslmode=<redacted>\""
            ),
            "{shown}"
        );
        let unreadable = DataSourceConfig::new(
            Dialect::Postgres,
            format!("host=db password='{PASSWORD}"),
            5,
        );
        let shown = format!("{unreadable:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains("url: \"<redacted>\""), "{shown}");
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
    fn a_urls_settings_are_decoded() {
        let config = DataSourceConfig::from_url(
            "mysql://db/x?time%3Aone=%2B05%3A30&timezone=+05:30&init_command=SET%20a%3D1&broken=%zz",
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

    /// The forms read, and nothing else (the user's decision of 2026-12-13): each loads through
    /// `from_url`, which reads the dialect from it, and through `DataSourceConfig::new` with its
    /// dialect, the checks passing. MariaDB takes `mysql://` too in code, the driver's scheme
    /// (`from_url` gives it), and PostgreSQL a `key=value` string.
    #[test]
    fn each_form_read_loads_in_code() {
        for (url, dialect, kept) in [
            (
                "postgres://db:5432/app",
                Dialect::Postgres,
                "postgres://db:5432/app",
            ),
            (
                "postgresql://db:5432/app",
                Dialect::Postgres,
                "postgres://db:5432/app",
            ),
            ("mysql://db:3306/app", Dialect::MySql, "mysql://db:3306/app"),
            (
                "mariadb://db:3306/app",
                Dialect::MariaDb,
                "mysql://db:3306/app",
            ),
            ("sqlite://wallet.db", Dialect::Sqlite, "sqlite://wallet.db"),
            (
                "sqlite:///var/data/wallet.db",
                Dialect::Sqlite,
                "sqlite:///var/data/wallet.db",
            ),
        ] {
            let config =
                DataSourceConfig::from_url(url, 5).unwrap_or_else(|e| panic!("{url}: {e}"));
            assert_eq!(
                (config.dialect, config.url.as_str()),
                (dialect, kept),
                "{url}"
            );
            config.validate().unwrap_or_else(|e| panic!("{url}: {e}"));
            DataSourceConfig::new(dialect, url, 5)
                .validate()
                .unwrap_or_else(|e| panic!("{url}: {e}"));
        }
        for (dialect, url) in [
            (Dialect::Postgres, "host=db port=5432 dbname=app"),
            (Dialect::Postgres, " dbname = app host=db"),
            (Dialect::MariaDb, "mysql://db:3306/app"),
        ] {
            DataSourceConfig::new(dialect, url, 5)
                .validate()
                .unwrap_or_else(|e| panic!("{url}: {e}"));
        }
        // The path, as SQLite is given it: relative to the working directory, or in full.
        let relative = DataSourceConfig::new(Dialect::Sqlite, "sqlite://data/wallet.db", 5);
        assert_eq!(relative.sqlite_path(), Some("data/wallet.db"));
        let full = DataSourceConfig::new(Dialect::Sqlite, "sqlite:///var/data/wallet.db", 5);
        assert_eq!(full.sqlite_path(), Some("/var/data/wallet.db"));
    }

    /// A refusal's message: what is checked, and that it shows no more of the URL than the scheme
    /// it starts with - never the password, the host or the rest.
    fn refusal(error: Error) -> String {
        let message = error.to_string();
        for hidden in [PASSWORD, "db.internal", "wallet_db", "app_user"] {
            assert!(!message.contains(hidden), "'{hidden}' is shown: {message}");
            assert!(!format!("{error:?}").contains(hidden), "{error:?}");
        }
        message
    }

    /// Java's JDBC URLs, every form of them, are refused as Python refuses them - "the Java
    /// port's form" - each naming the form read here for its database, by `from_url` and by
    /// `validate` alike. Only the scheme is shown.
    #[test]
    fn a_jdbc_url_is_refused_naming_rusts_form() {
        let rest = format!("app_user:{PASSWORD}@db.internal:4000/wallet_db?password={PASSWORD}");
        for (url, shown, form, dialect) in [
            (
                format!("jdbc:postgresql://{rest}"),
                "(jdbc:postgresql://...)",
                "Here a PostgreSQL URL is written postgres://host:5432/db, with the login in \
                 username and password.",
                Dialect::Postgres,
            ),
            (
                format!("jdbc:mysql://{rest}"),
                "(jdbc:mysql://...)",
                "Here a MySQL URL is written mysql://host:3306/db, with the login in username and \
                 password.",
                Dialect::MySql,
            ),
            (
                format!("jdbc:mariadb://{rest}"),
                "(jdbc:mariadb://...)",
                "Here a MariaDB URL is written mariadb://host:3306/db, with the login in username \
                 and password.",
                Dialect::MariaDb,
            ),
            (
                format!("jdbc:mysql:aurora://{rest}"),
                "(jdbc:mysql:aurora://...)",
                "Here a MySQL URL is written mysql://host:3306/db",
                Dialect::MySql,
            ),
            (
                format!("jdbc:mariadb:sequential://{rest}"),
                "(jdbc:mariadb:sequential://...)",
                "Here a MariaDB URL is written mariadb://host:3306/db",
                Dialect::MariaDb,
            ),
            (
                "jdbc:postgresql:wallet_db".to_owned(),
                "(jdbc:postgresql:...)",
                "Here a PostgreSQL URL is written postgres://host:5432/db",
                Dialect::Postgres,
            ),
            (
                "jdbc:sqlite:/var/db.internal/wallet_db.db".to_owned(),
                "(jdbc:sqlite:...)",
                "Here a SQLite URL is written sqlite://<path to the file>: sqlite://wallet.db in \
                 the working directory, sqlite:///var/data/wallet.db in full.",
                Dialect::Sqlite,
            ),
            (
                format!("JDBC:PostgreSQL://{rest}"),
                "(JDBC:PostgreSQL://...)",
                "Here a PostgreSQL URL is written postgres://host:5432/db",
                Dialect::Postgres,
            ),
            // A database not read here: the forms that are.
            (
                format!("jdbc:oracle:thin:app_user/{PASSWORD}@db.internal:1521:wallet_db"),
                "(jdbc:oracle:...)",
                "Here a URL is written postgres://host:5432/db (or postgresql://), \
                 mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the file>, \
                 with the login in username and password.",
                Dialect::Postgres,
            ),
            (
                format!("jdbc:sqlserver://db.internal;databaseName=wallet_db;password={PASSWORD}"),
                "(jdbc:sqlserver://...)",
                "Here a URL is written postgres://host:5432/db",
                Dialect::MySql,
            ),
            // A scheme that is no plain word is not shown.
            (
                format!("jdbc:{PASSWORD}!://db.internal/wallet_db"),
                "The URL is a JDBC URL, which",
                "Here a URL is written postgres://",
                Dialect::Postgres,
            ),
        ] {
            let expected = format!("The URL is a JDBC URL {shown}, which is the Java port's form.");
            let expected = if shown.starts_with('(') {
                expected.as_str()
            } else {
                shown
            };
            for message in [
                refusal(DataSourceConfig::from_url(&url, 5).unwrap_err()),
                refusal(
                    DataSourceConfig::new(dialect, &url, 5)
                        .validate()
                        .unwrap_err(),
                ),
            ] {
                assert!(message.contains(expected), "{url}: {message}");
                assert!(message.contains(form), "{url}: {message}");
            }
        }
    }

    /// Any other URL is refused, its message listing the forms read: a scheme not read here,
    /// named when it is a plain word (a typo, another database, Python's `postgresql+psycopg`),
    /// and a URL with no scheme. `validate` lists the forms of the config's dialect.
    #[test]
    fn any_other_url_is_refused_listing_the_forms_read() {
        const ANY: &str = "A URL is written postgres://host:5432/db (or postgresql://), \
                           mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the \
                           file>, with the login in username and password.";
        let rest = format!("app_user:{PASSWORD}@db.internal:4000/wallet_db?password={PASSWORD}");
        for (url, start) in [
            (
                format!("oracle://{rest}"),
                "The URL starts 'oracle://', which is not read here.",
            ),
            (
                format!("http://{rest}"),
                "The URL starts 'http://', which is not read here.",
            ),
            (
                format!("postgress://{rest}"),
                "The URL starts 'postgress://', which is not read here.",
            ),
            (
                format!("postgresql+psycopg://{rest}"),
                "The URL starts 'postgresql+psycopg://', which is not read here.",
            ),
            (
                format!("POSTGRES://{rest}"),
                "The URL starts 'POSTGRES://', which is not read here.",
            ),
            (
                format!("db.internal:4000/wallet_db?password={PASSWORD}"),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
            (
                format!("{PASSWORD}@db.internal/wallet_db"),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
            (
                format!("app_user:{PASSWORD}@db.internal://wallet_db"),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
            (
                "host=db.internal dbname=wallet_db".to_owned(),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
        ] {
            let message = refusal(DataSourceConfig::from_url(&url, 5).unwrap_err());
            assert_eq!(
                message,
                format!("invalid configuration: {start} {ANY}"),
                "{url}"
            );
        }
        let message = refusal(
            DataSourceConfig::from_url("sqlite:/var/db.internal/wallet_db.db", 5).unwrap_err(),
        );
        assert_eq!(
            message,
            "invalid configuration: The URL starts 'sqlite:' without '//'. A SQLite URL is written sqlite://<path to the \
             file>: sqlite://wallet.db in the working directory, sqlite:///var/data/wallet.db in \
             full."
        );

        // In code, the forms of the config's dialect.
        for (dialect, url, expected) in [
            (
                Dialect::Postgres,
                "oracle://db.internal/wallet_db".to_owned(),
                "The URL starts 'oracle://', which is not read here. A PostgreSQL URL is written \
                 postgres://host:5432/db (or postgresql://), or as a key=value string (host=db \
                 dbname=wallet), with the login in username and password.",
            ),
            (
                Dialect::Postgres,
                "db.internal:5432/wallet_db".to_owned(),
                "The URL starts with no scheme (such as postgres://) to tell the database by. A \
                 PostgreSQL URL is written postgres://",
            ),
            (
                Dialect::MySql,
                "db.internal:3306/wallet_db".to_owned(),
                "The URL starts with no scheme (such as postgres://) to tell the database by. A \
                 MySQL URL is written mysql://host:3306/db, with the login in username and \
                 password.",
            ),
            (
                Dialect::MariaDb,
                "maria://db.internal/wallet_db".to_owned(),
                "The URL starts 'maria://', which is not read here. A MariaDB URL is written \
                 mariadb://host:3306/db (or mysql://), with the login in username and password.",
            ),
            (
                Dialect::Sqlite,
                "/var/db.internal/wallet_db.db".to_owned(),
                "The URL starts with no scheme (such as postgres://) to tell the database by. A \
                 SQLite URL is written sqlite://<path to the file>",
            ),
            (
                Dialect::Sqlite,
                "sqlite:wallet_db.db".to_owned(),
                "The URL starts 'sqlite:' without '//'. A SQLite URL is written sqlite://",
            ),
        ] {
            let message = refusal(
                DataSourceConfig::new(dialect, &url, 5)
                    .validate()
                    .unwrap_err(),
            );
            assert!(message.contains(expected), "{url}: {message}");
        }
    }

    /// `DataSourceConfig::new`: a URL of a form read, but of another database than the config's
    /// dialect, is refused before connecting (the driver would refuse it), saying both.
    #[test]
    fn a_url_of_another_database_than_the_dialect_is_refused() {
        for (dialect, url, expected) in [
            (
                Dialect::Postgres,
                "mysql://db.internal/wallet_db",
                "The URL starts 'mysql://', MySQL's form, and the config's dialect is \
                 Dialect::Postgres. A PostgreSQL URL is written postgres://",
            ),
            (
                Dialect::MySql,
                "mariadb://db.internal/wallet_db",
                "The URL starts 'mariadb://', MariaDB's form, and the config's dialect is \
                 Dialect::MySql. A MySQL URL is written mysql://host:3306/db",
            ),
            (
                Dialect::MySql,
                "postgresql://db.internal/wallet_db",
                "The URL starts 'postgresql://', PostgreSQL's form, and the config's dialect is \
                 Dialect::MySql.",
            ),
            (
                Dialect::Sqlite,
                "postgres://db.internal/wallet_db",
                "The URL starts 'postgres://', PostgreSQL's form, and the config's dialect is \
                 Dialect::Sqlite. A SQLite URL is written sqlite://",
            ),
            (
                Dialect::MariaDb,
                "sqlite://wallet_db.db",
                "The URL starts 'sqlite://', SQLite's form, and the config's dialect is \
                 Dialect::MariaDb.",
            ),
        ] {
            let message = refusal(
                DataSourceConfig::new(dialect, url, 5)
                    .validate()
                    .unwrap_err(),
            );
            assert!(message.contains(expected), "{url}: {message}");
        }
    }

    /// Several hosts in one URL, in every form of URL read here, as Java's drivers accept them:
    /// PostgreSQL's and, since Ekbatan tries them in turn itself, MySQL's and MariaDB's.
    #[test]
    fn several_hosts_on_postgresql_mysql_and_mariadb() {
        for (url, kept) in [
            (
                "postgres://h1:5432,h2:5433/app",
                "postgres://h1:5432,h2:5433/app",
            ),
            (
                "postgres://h1:5432,h2:5433/app?sslmode=require",
                "postgres://h1:5432,h2:5433/app",
            ),
            (
                "postgresql://h1,[::1]:5433/app",
                "postgres://h1,[::1]:5433/app",
            ),
        ] {
            let config = DataSourceConfig::from_url(url, 5).unwrap();
            config.validate().unwrap();
            assert_eq!(config.url, kept);
        }
        for url in [
            "postgres://h1:5432,h2:5433/app",
            "postgres:///app?host=h1,h2",
            "host=h1,h2 port=5432,5433 dbname=app",
        ] {
            DataSourceConfig::new(Dialect::Postgres, url, 5)
                .validate()
                .unwrap();
        }
        for url in [
            "mysql://db1.internal:3306,db2.internal:3307/app",
            "mariadb://db1.internal,db2.internal/app",
            "mysql://db1.internal,[::1]:3307/app?sslmode=required",
        ] {
            let config = DataSourceConfig::from_url(url, 5).unwrap();
            config.validate().unwrap();
        }
        for dialect in [Dialect::MySql, Dialect::MariaDb] {
            DataSourceConfig::new(dialect, "mysql://db1.internal,db2.internal/app", 5)
                .validate()
                .unwrap();
        }
        // Why Ekbatan splits the list itself: mysql_async reads one host from a URL, `h1,h2` as
        // one name, and one with ports not at all.
        let one = mysql_async::Opts::from_url("mysql://h1,h2/app").unwrap();
        assert_eq!(one.ip_or_hostname(), "h1,h2");
        assert!(mysql_async::Opts::from_url("mysql://h1:3306,h2:3307/app").is_err());
    }

    /// A libpq `key=value` connection string given as a PostgreSQL URL: tokio-postgres reads
    /// its `user` and `password` and logged in with them. Its words are read as a URL's query
    /// settings are, so a login or a secret there is refused alike, in any letter case, pointing
    /// to username and password, never showing the value; a word with no value carries nothing.
    #[test]
    fn a_connection_string_never_carries_a_login_or_a_secret() {
        let refused = |url: String| {
            let config = DataSourceConfig::new(Dialect::Postgres, url, 5);
            let error = config.validate().unwrap_err();
            for shown in [
                error.to_string(),
                format!("{error:?}"),
                format!("{config:?}"),
            ] {
                assert!(!shown.contains(PASSWORD), "{shown}");
                assert!(
                    !shown.contains("db.internal"),
                    "the URL is repeated: {shown}"
                );
            }
            error.to_string()
        };
        let m = refused(format!(
            "host=db.internal dbname=x user=app password={PASSWORD}"
        ));
        assert!(
            m.contains(
                "The URL carries the login user (its 'user' setting) - set username instead; \
                 the login password (its 'password' setting) - set password instead: a URL is \
                 logged and repeated"
            ),
            "{m}"
        );
        let m = refused(format!(
            "host=db.internal password = '{PASSWORD} and more' dbname=x"
        ));
        assert!(
            m.contains(
                "The URL carries the login password (its 'password' setting). Set password \
                 instead"
            ),
            "{m}"
        );
        for (url, expected) in [
            (
                "host=db.internal USER=app".to_owned(),
                "the login user (its 'USER' setting). Set username instead",
            ),
            (
                format!("host=db.internal PassWord={PASSWORD}"),
                "the login password (its 'PassWord' setting). Set password instead",
            ),
            (
                format!("host=db.internal sslpassword={PASSWORD}"),
                "a secret (its 'sslpassword' setting). Remove it",
            ),
            (
                format!("host=db.internal password2={PASSWORD}"),
                "a secret (its 'password2' setting). Remove it",
            ),
        ] {
            let m = refused(url);
            assert!(m.contains(expected), "{m}");
        }
        // Found wherever it stands: after a word tokio-postgres stops reading at (it read the
        // login before one), or one it can't read, and in a string with `://` inside a value.
        for url in [
            format!("host=db.internal user=app password={PASSWORD} =x"),
            format!("=x host=db.internal password={PASSWORD}"),
            format!("host=db.internal oops password={PASSWORD}"),
            format!("host=db.internal application_name=a://b password={PASSWORD}"),
            // The value after `password=` and a space: tokio-postgres reads `{PASSWORD}` as the
            // password, as libpq does.
            format!("host=db.internal password= {PASSWORD}"),
        ] {
            let m = refused(url);
            assert!(m.contains("(its 'password' setting)"), "{m}");
        }
        // Not a login: an empty value, a watched word as a value, one inside an open quote.
        for url in [
            "host=db.internal password=''",
            "host=db.internal password=",
            "host=db.internal dbname=password application_name=user",
            "host=db.internal application_name='a password=b",
        ] {
            DataSourceConfig::new(Dialect::Postgres, url, 5)
                .validate()
                .unwrap();
        }
    }

    /// Java reads a URL's settings in more places than the query - MySQL's host settings in
    /// parentheses, `;` settings after the host part or in the path, a URL held inside another -
    /// and refuses a login or a secret there. So does Rust: no driver here reads them as the login,
    /// but `Debug` printed them. The value never shows, refused or only printed.
    #[test]
    fn a_login_is_refused_wherever_java_reads_settings() {
        for (dialect, url, expected) in [
            (
                Dialect::MySql,
                format!("mysql://address=(host=db.internal)(user=app)(password={PASSWORD})/x"),
                "the login user (its 'user' setting) - set username instead; the login password",
            ),
            (
                Dialect::MySql,
                format!("mysql://(host=db.internal,port=3306,password={PASSWORD})/x"),
                "the login password (its 'password' setting)",
            ),
            (
                Dialect::Postgres,
                format!("postgres://db.internal;password={PASSWORD}/x"),
                "the login password (its 'password' setting)",
            ),
            (
                Dialect::Postgres,
                format!("postgres://db.internal/x;sslpassword={PASSWORD}"),
                "a secret (its 'sslpassword' setting)",
            ),
            (
                Dialect::MariaDb,
                format!("mysql://db.internal/x;Password={PASSWORD}"),
                "the login password (its 'Password' setting)",
            ),
            (
                Dialect::Postgres,
                format!("postgres://db.internal/x?tunnel=jdbc:mysql://app:{PASSWORD}@h/y"),
                "a user name and a password before an '@'",
            ),
        ] {
            let config = DataSourceConfig::new(dialect, &url, 5);
            let error = config.validate().unwrap_err();
            for shown in [
                error.to_string(),
                format!("{error:?}"),
                format!("{config:?}"),
            ] {
                assert!(!shown.contains(PASSWORD), "{shown}");
            }
            assert!(error.to_string().contains(expected), "{error}");
            let error = DataSourceConfig::from_url(&url, 5).unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
        }
        // MySQL's host settings name one host, however many commas they hold.
        let one = DataSourceConfig::new(Dialect::MySql, "mysql://(host=a,port=1)/x", 5);
        one.validate().unwrap();
        // Printed, whatever is checked: a `#` part hidden too.
        for url in [
            format!("mysql://address=(host=db)(password={PASSWORD})/x"),
            format!("postgres://db/x;password={PASSWORD}?a=b"),
            format!("postgres://db/x#password={PASSWORD}"),
            format!("postgres://app:{PASSWORD}@db;password={PASSWORD}/x"),
        ] {
            let shown = format!("{:?}", DataSourceConfig::new(Dialect::MySql, url, 5));
            assert!(!shown.contains(PASSWORD), "{shown}");
            assert!(shown.contains("<redacted>"), "{shown}");
        }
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
        let config = DataSourceConfig::from_url(
            "sqlite:///data/wallets.db?busy_timeout=1000&journal_mode=wal",
            5,
        )
        .unwrap();
        assert_eq!(config.dialect, Dialect::Sqlite);
        assert_eq!(config.url, "sqlite:///data/wallets.db");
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
        let relative = DataSourceConfig::from_url("sqlite://wallets.db", 5).unwrap();
        relative.validate().unwrap();
        assert_eq!(relative.sqlite_path(), Some("wallets.db"));
        // A path may hold what a URL's host part would read as a login: SQLite has none.
        let path = DataSourceConfig::from_url("sqlite://backups/me:2026@home.db", 5).unwrap();
        path.validate().unwrap();
        assert_eq!(path.sqlite_path(), Some("backups/me:2026@home.db"));
    }

    #[test]
    fn sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login() {
        let refused = |url: &str| {
            let config = DataSourceConfig::new(Dialect::Sqlite, url, 5);
            config.validate().unwrap_err().to_string()
        };
        assert!(refused("sqlite://:memory:").contains("an in-memory SQLite database (:memory:)"));
        assert!(refused("sqlite://file:w.db?mode=memory").contains("a SQLite URI (file:...)"));
        assert!(refused("sqlite://").contains("needs the path of its database file"));
        assert!(refused("sqlite://w.db?busy_timeout=1").contains("names its file only"));
        // sqlx's other forms, without `//`, and the SQLite JDBC driver's.
        for url in ["sqlite:w.db", "sqlite::memory:", "sqlite:/data/w.db"] {
            assert!(
                refused(url).contains(
                    "The URL starts 'sqlite:' without '//'. A SQLite URL is \
                                       written sqlite://<path to the file>"
                ),
                "{url}"
            );
        }
        let jdbc = DataSourceConfig::from_url("jdbc:sqlite:/data/w.db", 5).unwrap_err();
        assert!(
            jdbc.to_string().contains(
                "The URL is a JDBC URL (jdbc:sqlite:...), which is the Java port's form. Here a \
                 SQLite URL is written sqlite://<path to the file>"
            ),
            "{jdbc}"
        );
        let mut login = DataSourceConfig::new(Dialect::Sqlite, "sqlite://w.db", 5);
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
            let mut config = DataSourceConfig::new(Dialect::Sqlite, "sqlite://w.db", 5);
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
            m.contains("'options' is not a setting read for SQLite"),
            "{m}"
        );
        assert!(
            m.contains("runs any other name as a PRAGMA, which SQLite 3."),
            "{m}"
        );
        // Ekbatan's own PRAGMAs in any letter case, as SQLite reads them: the value given wins
        // over Ekbatan's default.
        let mixed = with(&[
            ("Journal_Mode", "delete"),
            ("BUSY_TIMEOUT", "300"),
            ("Cache_Size", "77"),
        ])
        .unwrap();
        assert_eq!(mixed.journal_mode, "DELETE");
        assert_eq!(mixed.busy_timeout, Duration::from_millis(300));
        assert_eq!(mixed.cache_size, Some(77));
        assert!(mixed.other_pragmas.is_empty(), "{mixed:?}");
        assert!(refused("Journal_Mode", "fast").contains("'Journal_Mode' must be one of: delete"));
        // Ekbatan's own `statement-cache-capacity` is no PRAGMA: read as written, as on the other
        // databases.
        assert!(refused("Statement-Cache-Capacity", "0").contains("not a setting read for SQLite"));
        // SQLite's PRAGMAs are not settings of PostgreSQL's or MySQL's drivers: each refuses them.
        let mut postgres = DataSourceConfig::new(Dialect::Postgres, "postgres://db/app", 5);
        postgres.data_source_properties = vec![("busy_timeout".to_owned(), "1".to_owned())];
        assert!(postgres.validate().is_err());
        let mut mysql = DataSourceConfig::new(Dialect::MySql, "mysql://db/app", 5);
        mysql.data_source_properties = vec![("journal_mode".to_owned(), "wal".to_owned())];
        assert!(mysql.validate().is_err());
    }

    fn checked(dialect: Dialect, name: &str, value: &str) -> Result<(), String> {
        let url = match dialect {
            Dialect::Postgres => "postgres://db/app",
            Dialect::MySql | Dialect::MariaDb => "mysql://db/app",
            Dialect::Sqlite => "sqlite://app.db",
        };
        let mut config = DataSourceConfig::new(dialect, url, 5);
        config.data_source_properties = vec![(name.to_owned(), value.to_owned())];
        config.validate().map_err(|e| e.to_string())
    }

    /// Every name Ekbatan does not read itself goes to the driver, which reads it or refuses it:
    /// tokio-postgres's and mysql_async's own parsers are asked, and SQLite's list of PRAGMAs.
    #[test]
    fn every_other_name_goes_to_the_driver() {
        for (name, value) in [
            ("target_session_attrs", "read-write"),
            ("keepalives", "1"),
            ("keepalives_idle", "30"),
            ("tcp_user_timeout", "20000"),
            ("sslnegotiation", "direct"),
            ("load_balance_hosts", "random"),
        ] {
            checked(Dialect::Postgres, name, value).unwrap();
        }
        for (name, value) in [
            ("compression", "true"),
            ("tcp_keepalive", "10000"),
            ("tcp_nodelay", "false"),
            ("client_found_rows", "false"),
            ("prefer_socket", "false"),
            ("max_allowed_packet", "16777216"),
        ] {
            checked(Dialect::MySql, name, value).unwrap();
            checked(Dialect::MariaDb, name, value).unwrap();
        }
        for (name, value) in [
            ("mmap_size", "1048576"),
            ("temp_store", "memory"),
            ("trusted_schema", "false"),
            ("page_size", "8192"),
            ("auto_vacuum", "incremental"),
            ("query_only", "1"),
        ] {
            checked(Dialect::Sqlite, name, value).unwrap();
        }

        // A name the driver doesn't read: refused, naming what Ekbatan reads.
        let m = checked(Dialect::Postgres, "ApplicationName", "x").unwrap_err();
        assert!(
            m.contains("'ApplicationName' is not a setting read for PostgreSQL"),
            "{m}"
        );
        assert!(
            m.contains("application_name") && m.contains("case-sensitive"),
            "{m}"
        );
        let m = checked(Dialect::MariaDb, "sessionVariables", "x=1").unwrap_err();
        assert!(
            m.contains("'sessionVariables' is not a setting read for MySQL and MariaDB"),
            "{m}"
        );
        assert!(m.contains("init_command"), "{m}");
        let m = checked(Dialect::Sqlite, "no_such_pragma", "1").unwrap_err();
        assert!(
            m.contains("'no_such_pragma' is not a setting read for SQLite"),
            "{m}"
        );
        assert!(m.contains("SQLite would skip one it doesn't know"), "{m}");
        // SQLite reads a PRAGMA's name in any letter case, so Ekbatan does.
        checked(Dialect::Sqlite, "Mmap_Size", "1").unwrap();
        checked(Dialect::Sqlite, "TEMP_STORE", "memory").unwrap();
        // The driver's switch is 1 or 0: libpq's form (a config file's true becomes 1).
        let m = checked(Dialect::Postgres, "keepalives", "true").unwrap_err();
        assert!(
            m.contains("'keepalives' has a value tokio-postgres (the driver) can't read"),
            "{m}"
        );
    }

    /// The user's decision of 2026-12-13: Ekbatan refuses only what Java refuses. Each name it
    /// refused before on its own judgment now goes to the driver, which reads it.
    #[test]
    fn the_names_refused_before_go_to_the_driver() {
        for (name, value) in [
            ("channel_binding", "require"),
            ("dbname", "other"),
            ("host", "db2.internal"),
            ("hostaddr", "10.0.0.5"),
            ("port", "6543"),
        ] {
            checked(Dialect::Postgres, name, value).unwrap();
        }
        for (name, value) in [
            ("pool_min", "1"),
            ("pool_max", "20"),
            ("inactive_connection_ttl", "1"),
            ("ttl_check_interval", "1"),
            ("conn_ttl", "1"),
            ("abs_conn_ttl", "1"),
            ("abs_conn_ttl_jitter", "1"),
            ("reset_connection", "true"),
            ("wait_timeout", "600"),
            ("stmt_cache_size", "64"),
            ("require_ssl", "true"),
            ("verify_ca", "false"),
            ("verify_identity", "false"),
            ("built_in_roots", "false"),
        ] {
            checked(Dialect::MySql, name, value).unwrap();
            checked(Dialect::MariaDb, name, value).unwrap();
        }
        let reports = [
            "collation_list",
            "compile_options",
            "data_version",
            "database_list",
            "foreign_key_check",
            "foreign_key_list",
            "freelist_count",
            "function_list",
            "index_info",
            "index_list",
            "index_xinfo",
            "integrity_check",
            "module_list",
            "page_count",
            "pragma_list",
            "quick_check",
            "table_info",
            "table_list",
            "table_xinfo",
        ];
        for name in [
            "defer_foreign_keys",
            "read_uncommitted",
            "empty_result_callbacks",
            "full_column_names",
            "schema_version",
            "temp_store_directory",
        ]
        .into_iter()
        .chain(reports)
        {
            checked(Dialect::Sqlite, name, "1").unwrap();
        }
    }

    /// Only the login is refused, as in Java: `user` and `password` in any letter case, on every
    /// database, never showing the value. No driver here reads another name as the login:
    /// tokio-postgres reads `user` and `password`, mysql_async none among its settings.
    #[test]
    fn only_the_login_names_are_refused() {
        for dialect in [
            Dialect::Postgres,
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::Sqlite,
        ] {
            for (name, pointer) in [
                ("user", "set username instead"),
                ("USER", "set username instead"),
                ("password", "set password instead"),
                ("PassWord", "set password instead"),
            ] {
                let m = checked(dialect, name, PASSWORD).unwrap_err();
                assert!(
                    m.contains("does not belong in data_source_properties") && m.contains(pointer),
                    "{dialect:?}: {m}"
                );
                assert!(!m.contains(PASSWORD), "{m}");
            }
            let m = checked(dialect, " ", "x").unwrap_err();
            assert!(m.contains("cannot be blank"), "{m}");
        }
        // Python's `passwd` (PyMySQL's name) is no setting of these drivers: each refuses it as a
        // name it doesn't read, as it would refuse any.
        for dialect in [Dialect::Postgres, Dialect::MySql] {
            let m = checked(dialect, "passwd", PASSWORD).unwrap_err();
            assert!(m.contains("'passwd' is not a setting read for"), "{m}");
            assert!(!m.contains(PASSWORD), "{m}");
        }
    }

    /// A setting in the URL's query (a URL given to `DataSourceConfig::new` goes to the driver as
    /// it is) is the driver's too: only a login or a secret is refused there, as Java's
    /// `JdbcUrlCredentials` refuses it.
    #[test]
    fn the_urls_own_settings_go_to_the_driver_too() {
        for (dialect, url) in [
            (Dialect::MySql, "mysql://db/app?pool_max=20"),
            (
                Dialect::Postgres,
                "postgres://db/app?channel%5Fbinding=require&hostaddr=10.0.0.5",
            ),
        ] {
            DataSourceConfig::new(dialect, url, 5).validate().unwrap();
        }
        DataSourceConfig::from_url("mariadb://db/app?stmt_cache_size=64", 5)
            .unwrap()
            .validate()
            .unwrap();
        // What mysql_async can't read in the URL is refused before connecting, naming the URL.
        let m = DataSourceConfig::new(Dialect::MySql, "mysql://db/app?no_such=1", 5)
            .validate()
            .unwrap_err()
            .to_string();
        assert!(
            m.contains("url's 'no_such' setting is not a setting read for MySQL"),
            "{m}"
        );
    }

    /// mysql_async reads some of its settings against each other: its own pool's `pool_min`
    /// may not be above its `pool_max` (10 and 100 unless set). It is asked about them all
    /// together, as the connection hands them over: asked one at a time, a good pair was refused.
    #[test]
    fn mysql_async_is_asked_about_its_settings_together() {
        let with = |url: &str, properties: &[(&str, &str)]| {
            let mut config = DataSourceConfig::new(Dialect::MySql, url, 5);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            config.validate().map_err(|e| e.to_string())
        };
        with(
            "mysql://db/app",
            &[("pool_min", "200"), ("pool_max", "300")],
        )
        .unwrap();
        with("mysql://db/app", &[("pool_min", "0"), ("pool_max", "1")]).unwrap();
        for (url, properties) in [
            ("mysql://db/app", &[("pool_max", "5")][..]),
            ("mysql://db/app", &[("pool_min", "200")][..]),
            ("mysql://db/app?pool_min=50", &[("pool_max", "20")][..]),
        ] {
            let m = with(url, properties).unwrap_err();
            assert!(
                m.contains("mysql_async (the driver) refuses its pool_min above its pool_max"),
                "{m}"
            );
            for value in ["200", "50", "20"] {
                assert!(!m.contains(value), "{m}");
            }
        }
    }

    /// MySQL and MariaDB TLS is given by Ekbatan's `sslmode` or by mysql_async's own switches,
    /// never both: each would replace the other. `built_in_roots`, `sslca`, `sslcert` and
    /// `sslkey` go with either.
    #[test]
    fn mysql_tls_is_given_by_sslmode_or_by_mysql_async_not_both() {
        let with = |url: &str, properties: &[(&str, &str)]| {
            let mut config = DataSourceConfig::new(Dialect::MariaDb, url, 5);
            config.data_source_properties = properties
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect();
            config.validate().map_err(|e| e.to_string())
        };
        for properties in [
            &[("require_ssl", "true"), ("verify_identity", "false")][..],
            &[
                ("require_ssl", "true"),
                ("sslca", "/ca.pem"),
                ("built_in_roots", "false"),
            ][..],
            &[("sslmode", "verify_identity"), ("built_in_roots", "false")][..],
            &[("sslmode", "required"), ("sslca", "/ca.pem")][..],
        ] {
            with("mysql://db/app", properties).unwrap();
        }
        let m = with(
            "mysql://db/app",
            &[("sslmode", "required"), ("require_ssl", "true")],
        )
        .unwrap_err();
        assert!(
            m.contains("give TLS twice: Ekbatan's 'sslmode' and mysql_async's 'require_ssl'"),
            "{m}"
        );
        let m = with("mysql://db/app?verify_ca=false", &[("sslmode", "disabled")]).unwrap_err();
        assert!(m.contains("mysql_async's 'verify_ca'"), "{m}");
    }

    /// The drivers' own messages for a bad value can repeat it (mysql_async's does, SQLite's
    /// does): what Ekbatan says names the setting, never the value.
    #[test]
    fn a_value_never_shows_when_the_driver_refuses_it() {
        for (dialect, name) in [
            (Dialect::Postgres, "target_session_attrs"),
            (Dialect::Postgres, "keepalives_idle"),
            (Dialect::Postgres, "port"),
            (Dialect::Postgres, "hostaddr"),
            (Dialect::MySql, "compression"),
            (Dialect::MariaDb, "tcp_keepalive"),
            (Dialect::MySql, "wait_timeout"),
            (Dialect::MariaDb, "pool_max"),
            (Dialect::MySql, "require_ssl"),
        ] {
            let m = checked(dialect, name, PASSWORD).unwrap_err();
            assert!(!m.contains(PASSWORD), "{m}");
            assert!(
                m.contains(&format!("'{name}' has a value")),
                "{dialect:?}: {m}"
            );
        }
        // An unknown name with a secret-looking value: the name only.
        let m = checked(Dialect::MySql, "secret_thing", PASSWORD).unwrap_err();
        assert!(!m.contains(PASSWORD), "{m}");
    }

    /// The PRAGMAs Ekbatan doesn't read itself go to the connection, in the order written;
    /// printing the settings names them, never their values.
    #[test]
    fn sqlite_settings_carry_the_other_pragmas_in_order() {
        let mut config = DataSourceConfig::new(Dialect::Sqlite, "sqlite://w.db", 5);
        config.data_source_properties = [
            ("page_size", "8192"),
            ("synchronous", "normal"),
            ("temp_store", PASSWORD),
            ("Mmap_Size", "0"),
            ("Synchronous", "full"),
        ]
        .iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
        .collect();
        config.validate().unwrap();
        let settings = config.sqlite_settings().unwrap();
        // The last `synchronous` given, whatever its letter case.
        assert_eq!(settings.synchronous.as_deref(), Some("FULL"));
        assert_eq!(
            settings.other_pragmas,
            [
                ("page_size".to_owned(), "8192".to_owned()),
                ("temp_store".to_owned(), PASSWORD.to_owned()),
                ("mmap_size".to_owned(), "0".to_owned()),
            ]
        );
        let shown = format!("{settings:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(
            shown.contains("(\"temp_store\", \"<redacted>\")"),
            "{shown}"
        );
    }

    #[test]
    fn url_encoding_leaves_only_safe_characters() {
        assert_eq!(url_encoded("read-write_1.0~"), "read-write_1.0~");
        assert_eq!(
            url_encoded("-c search_path=a&b+c#d%\u{e9}"),
            "-c%20search_path%3Da%26b%2Bc%23d%25%C3%A9"
        );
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
