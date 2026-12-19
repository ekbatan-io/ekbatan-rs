//! Table definitions generated from the database your migrations produce: Java's jOOQ codegen
//! step (a container, Flyway into it, jOOQ reads it), for the same reason - the schema is the
//! database's, not a hand-copy of it, so the two can't drift.
//!
//! Run from the app's `build.rs`, so a build always matches its migrations, as Gradle's does:
//!
//! ```ignore
//! // build.rs
//! fn main() {
//!     ekbatan_schemagen::Schemagen::new(ekbatan::Dialect::Postgres)
//!         .migrations("migrations/postgres")
//!         .write_for_build()
//!         .expect("schema generated");
//! }
//!
//! // src/schema.rs
//! ekbatan::include_schema!();
//! ```
//!
//! What it does:
//!
//! 1. checks the forced types: a mistake stops it before any database starts;
//! 2. starts a throwaway database in Docker (Testcontainers): PostgreSQL 17, MySQL 8.4 or
//!    MariaDB 11.8, or the image tag given; for SQLite, a throwaway file (no Docker);
//! 3. runs the migrations into it with ekbatan's `Migrator`, the same code an app runs;
//! 4. reads every table of the default schema from `information_schema` (SQLite's own catalog
//!    on SQLite; ekbatan's tables, `scheduled_tasks`, the migration history, and on SQLite the
//!    event log and `keyed_locks`, are left out);
//! 5. maps each column to a Rust type: the project's forced types first, then Ekbatan's built-in
//!    ones, as Java's `forcedTypes`, then the default mapping;
//! 6. writes, per table, Diesel's `table!` (jOOQ's table and fields), the row struct (jOOQ's
//!    `Record`) with Diesel's `Selectable` and its reading impls, and for a table whose `id`,
//!    `version` and `state` are a `NOT NULL` UUID, `BIGINT` and text its `TableRecord` impl: the
//!    ready-made methods' code for that table. A crate using the schema depends on `diesel`,
//!    `diesel-async`, `uuid`, `chrono` and `rust_decimal`;
//! 7. warns about a forced type of the project's that took no column, and a table with `id`,
//!    `version` and `state` that can't have its `TableRecord`.

mod forced;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use diesel::sql_types::Text;
use ekbatan::migration::{MigrationLocation, Migrator};
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};
use forced::{Candidate, Rule, Target};
pub use forced::{ForcedType, Kind, Nullability};
use heck::{ToSnakeCase, ToUpperCamelCase};
use regex::Regex;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

/// Tables that are ekbatan's or a tool's, never the app's.
const FRAMEWORK_TABLES: [&str; 4] = [
    "_sqlx_migrations",
    "_ekbatan_migrations",
    "scheduled_tasks",
    "flyway_schema_history",
];

/// Ekbatan's tables in a SQLite file, which has no schema to keep them apart: the event log
/// (its own schema or database elsewhere) and the keyed locks' table.
const SQLITE_FRAMEWORK_TABLES: [&str; 3] = ["events", "event_notifications", "keyed_locks"];

fn whole(regex: &str) -> Regex {
    Regex::new(&format!("(?i)^(?:{regex})$")).expect("a valid regex")
}

/// The generator's settings.
#[derive(Clone, Debug)]
pub struct Schemagen {
    dialect: Dialect,
    locations: Vec<MigrationLocation>,
    image_tag: Option<String>,
    forced_types: Vec<ForcedType>,
    default_forced_types: bool,
    includes: Option<Regex>,
    excludes: Option<Regex>,
}

/// A generated module, and what the run has to say about it: a forced type of the project's
/// that took no column, a table with `id`, `version` and `state` that gets no `TableRecord`.
#[derive(Clone, Debug)]
pub struct Generated {
    pub code: String,
    pub warnings: Vec<String>,
}

impl Schemagen {
    pub fn new(dialect: Dialect) -> Self {
        Schemagen {
            dialect,
            locations: Vec::new(),
            image_tag: None,
            forced_types: Vec::new(),
            default_forced_types: true,
            includes: None,
            excludes: None,
        }
    }

    /// A migration folder (or embedded files), relative to the crate. Several are applied
    /// together, as `Migrator::locations`.
    pub fn migrations(mut self, location: impl Into<MigrationLocation>) -> Self {
        self.locations.push(location.into());
        self
    }

    /// The database image's tag: `17-alpine`, `8.4`, `11.8` by default.
    pub fn image_tag(mut self, tag: &str) -> Self {
        self.image_tag = Some(tag.to_owned());
        self
    }

    /// A forced type: tried in the order given, before Ekbatan's built-in ones.
    pub fn forced_type(mut self, forced_type: ForcedType) -> Self {
        self.forced_types.push(forced_type);
        self
    }

    /// Ekbatan's built-in forced types, on unless this says `false` (Python's
    /// `default-forced-types`): zone-less timestamps and `TIMESTAMPTZ` as `ekbatan::Instant`,
    /// `JSON` and `JSONB` as `serde_json::Value`, `CHAR(36)` named `id` or `*_id` as `DbUuid`.
    /// Off, those columns get the default mapping.
    pub fn default_forced_types(mut self, on: bool) -> Self {
        self.default_forced_types = on;
        self
    }

    /// Only tables whose name matches (whole, case-insensitive).
    pub fn includes(mut self, regex: &str) -> Self {
        self.includes = Some(whole(regex));
        self
    }

    /// Not tables whose name matches (whole, case-insensitive).
    pub fn excludes(mut self, regex: &str) -> Self {
        self.excludes = Some(whole(regex));
        self
    }

    /// From `build.rs`: writes `$OUT_DIR/schema.rs` (for `ekbatan::include_schema!()`), tells
    /// cargo to run again when a migration folder changes, and has cargo show each warning.
    pub fn write_for_build(&self) -> Result<PathBuf, Error> {
        for location in &self.locations {
            if let MigrationLocation::Dir(dir) = location {
                println!("cargo:rerun-if-changed={}", dir.display());
            }
        }
        let out_dir = std::env::var("OUT_DIR")
            .map_err(|_| Error::Config("OUT_DIR is not set: call this from build.rs".to_owned()))?;
        let path = Path::new(&out_dir).join("schema.rs");
        let generated = self.generate_with_warnings()?;
        for warning in &generated.warnings {
            println!("cargo:warning={warning}");
        }
        write(&path, &generated.code)?;
        Ok(path)
    }

    /// Writes the generated module to `path`, each warning to stderr.
    pub fn write_to(&self, path: &Path) -> Result<(), Error> {
        let code = self.generate()?;
        write(path, &code)
    }

    /// The generated module, as text, each warning to stderr. Blocks: it runs its own async
    /// runtime.
    pub fn generate(&self) -> Result<String, Error> {
        runtime()?.block_on(self.generate_async())
    }

    /// The generated module, as text, each warning to stderr.
    pub async fn generate_async(&self) -> Result<String, Error> {
        let generated = self.generate_with_warnings_async().await?;
        for warning in &generated.warnings {
            eprintln!("warning: {warning}");
        }
        Ok(generated.code)
    }

    /// The generated module and its warnings. Blocks: it runs its own async runtime.
    pub fn generate_with_warnings(&self) -> Result<Generated, Error> {
        runtime()?.block_on(self.generate_with_warnings_async())
    }

    /// The generated module and its warnings.
    pub async fn generate_with_warnings_async(&self) -> Result<Generated, Error> {
        if self.locations.is_empty() {
            return Err(Error::Config(
                "schemagen needs a migration location".to_owned(),
            ));
        }
        let rules = self.rules()?;
        let database = TestDatabase::start(self.dialect, self.image_tag.as_deref()).await?;
        Migrator::builder()
            .with_data_source(database.config())
            .locations(self.locations.clone())
            .migrate()
            .await?;
        let columns = database.columns().await?;
        let (tables, warnings) = self.tables(&rules, columns)?;
        Ok(Generated {
            code: render(self.dialect, &tables),
            warnings,
        })
    }

    /// The forced types in the order they are tried, each checked: the project's, then
    /// Ekbatan's.
    fn rules(&self) -> Result<Vec<Rule>, Error> {
        let mut rules = Vec::new();
        for (i, forced) in self.forced_types.iter().enumerate() {
            rules.push(Rule::new(forced, Some(i + 1))?);
        }
        if self.default_forced_types {
            for forced in forced::built_ins() {
                rules.push(Rule::new(&forced, None)?);
            }
        }
        Ok(rules)
    }

    fn tables(
        &self,
        rules: &[Rule],
        columns: Vec<ColumnRow>,
    ) -> Result<(Vec<GenTable>, Vec<String>), Error> {
        let mut tables: Vec<GenTable> = Vec::new();
        let mut used = vec![false; rules.len()];
        for row in columns {
            if FRAMEWORK_TABLES.contains(&row.table.as_str())
                || (self.dialect == Dialect::Sqlite
                    && SQLITE_FRAMEWORK_TABLES.contains(&row.table.as_str()))
                || self
                    .includes
                    .as_ref()
                    .is_some_and(|r| !r.is_match(&row.table))
                || self
                    .excludes
                    .as_ref()
                    .is_some_and(|r| r.is_match(&row.table))
            {
                continue;
            }
            let mapping = self.mapping(&row, rules, &mut used)?;
            let column = GenColumn {
                name: row.column.clone(),
                mapping,
                nullable: row.nullable,
            };
            match tables.iter_mut().find(|t| t.name == row.table) {
                Some(table) => table.columns.push(column),
                None => tables.push(GenTable {
                    name: row.table,
                    columns: vec![column],
                }),
            }
        }
        // jOOQ's "Unused configuration elements": a forced type of the project's that took no
        // column. Ekbatan's own never warn: most projects lack some of their columns.
        let mut warnings: Vec<String> = rules
            .iter()
            .zip(&used)
            .filter(|(rule, used)| !**used && rule.position.is_some() && !rule.forced.ignore_unused)
            .map(|(rule, _)| {
                format!(
                    "{} took no column: check its patterns against the columns, or mark it \
                     .ignore_unused()",
                    rule.name()
                )
            })
            .collect();
        // A table that looks like a model's but can't have the ready-made methods: said, or the
        // first sign would be a repository that doesn't compile.
        for table in &tables {
            if let (true, Some(why)) = (table.diesel_ready(), table.record_misfit()) {
                warnings.push(format!(
                    "{} has id, version and state, but {why}: it gets no TableRecord impl, so no \
                     repository can use it",
                    table.name
                ));
            }
        }
        Ok((tables, warnings))
    }

    /// What a column becomes: the first forced type that takes it (a built-in one only where
    /// its kind fits), else the default mapping. A converter wraps what the column would be
    /// without it: the next forced type that takes it and is not a converter, else the default
    /// mapping (Python's rule).
    fn mapping(
        &self,
        row: &ColumnRow,
        rules: &[Rule],
        used: &mut [bool],
    ) -> Result<Mapping, Error> {
        let names = [
            row.column.clone(),
            format!("{}.{}", row.table, row.column),
            format!("{}.{}.{}", row.schema, row.table, row.column),
        ];
        let types = forced::spellings(self.dialect, &row.spelled, row.json);
        let candidate = Candidate {
            dialect: self.dialect,
            names: &names,
            types: &types,
            nullable: row.nullable,
        };
        let base = self.default_type(row);
        let taking: Vec<usize> = rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.takes(&candidate))
            .filter(|(_, rule)| match (&rule.forced.target, rule.position) {
                // Ekbatan's own kinds take only the columns they fit: a type that merely
                // spells like one is left to the default mapping.
                (Target::Kind(kind), None) => base
                    .as_ref()
                    .is_ok_and(|base| kind_mapping(*kind, base, self.dialect).is_some()),
                _ => true,
            })
            .map(|(i, _)| i)
            .collect();
        let Some(&first) = taking.first() else {
            return Ok(base?.mapping());
        };
        used[first] = true;
        let Target::Converter(user_type) = &rules[first].forced.target else {
            return self.applied(&rules[first], row, &base);
        };
        let inner = taking
            .iter()
            .skip(1)
            .copied()
            .find(|&i| !matches!(rules[i].forced.target, Target::Converter(_)));
        let own = match inner {
            Some(i) => {
                used[i] = true;
                self.applied(&rules[i], row, &base)?
            }
            None => base
                .map_err(|why| {
                    let why = match why {
                        Error::Config(why) => why,
                        other => other.to_string(),
                    };
                    Error::Config(format!(
                        "{} takes {}.{}, which has no Rust type of its own to convert from: {why}",
                        rules[first].name(),
                        row.table,
                        row.column
                    ))
                })?
                .mapping(),
        };
        Ok(own.converted(user_type))
    }

    /// What a forced type that is not a converter makes of a column.
    fn applied(
        &self,
        rule: &Rule,
        row: &ColumnRow,
        base: &Result<RustType, Error>,
    ) -> Result<Mapping, Error> {
        match &rule.forced.target {
            Target::Type(rust_type) => Ok(Mapping::plain(
                rust_type,
                rule.forced.sql_type.as_deref(),
                false,
            )),
            Target::Kind(kind) => base
                .as_ref()
                .ok()
                .and_then(|base| kind_mapping(*kind, base, self.dialect))
                .ok_or_else(|| misfit(rule, row, *kind)),
            Target::Converter(_) => unreachable!("a converter is applied around another"),
        }
    }

    /// The default mapping: the type table below. Ekbatan's built-in forced types change some
    /// of these columns (timestamps, JSON, `CHAR(36)` ids) before it is asked.
    fn default_type(&self, row: &ColumnRow) -> Result<RustType, Error> {
        let db_type = row.db_type.to_lowercase();
        let base = db_type.split('(').next().unwrap_or("").trim();
        let unsigned = db_type.contains("unsigned");
        let ty = match self.dialect {
            Dialect::Postgres => match base {
                "uuid" => RustType::Uuid,
                "bigint" => RustType::Copy("i64"),
                "integer" => RustType::Copy("i32"),
                "smallint" => RustType::Copy("i16"),
                "boolean" => RustType::Copy("bool"),
                "character varying" | "character" | "text" => RustType::Text,
                "numeric" => RustType::Copy(DECIMAL),
                "timestamp without time zone" => RustType::Copy(NAIVE_DATE_TIME),
                // `ekbatan::MultiBackend`, the connection type every query runs on, has no
                // `Timestamptz`: the framework's instant wrapper carries it (as on its own tables).
                "timestamp with time zone" => RustType::Zoned,
                "date" => RustType::Copy("::chrono::NaiveDate"),
                "time without time zone" => RustType::Copy("::chrono::NaiveTime"),
                "double precision" => RustType::Copy("f64"),
                "real" => RustType::Copy("f32"),
                "bytea" => RustType::Bytes,
                // jOOQ's `JSONB` / `JSON` wrapper: the JSON's text.
                "jsonb" | "json" => RustType::Json,
                _ => return Err(unsupported(row)),
            },
            Dialect::MySql | Dialect::MariaDb => match base {
                "uuid" => RustType::Uuid,
                // Unsigned integers and TINYINT are MySQL's and MariaDB's only:
                // `ekbatan::MultiBackend`, the connection type every query runs on, has no
                // SQL type for them.
                "bigint" | "int" | "integer" | "smallint" | "tinyint" if unsigned => {
                    return Err(not_shared(row));
                }
                "bigint" => RustType::Copy("i64"),
                "int" | "integer" => RustType::Copy("i32"),
                "smallint" => RustType::Copy("i16"),
                "tinyint" if db_type.starts_with("tinyint(1)") => RustType::Copy("bool"),
                "tinyint" => return Err(not_shared(row)),
                "json" => RustType::Json,
                // MariaDB's JSON: `LONGTEXT` with a `json_valid` check.
                "longtext" if row.json => RustType::Json,
                "varchar" | "char" | "text" | "tinytext" | "mediumtext" | "longtext" | "enum" => {
                    RustType::Text
                }
                "decimal" => RustType::Copy(DECIMAL),
                "datetime" | "timestamp" => RustType::Copy(NAIVE_DATE_TIME),
                "date" => RustType::Copy("::chrono::NaiveDate"),
                "time" => RustType::Copy("::chrono::NaiveTime"),
                "double" => RustType::Copy("f64"),
                "float" => RustType::Copy("f32"),
                "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => {
                    RustType::Bytes
                }
                _ => return Err(unsupported(row)),
            },
            // The declared type, as the migration wrote it: SQLite keeps it as text and stores
            // by its affinity.
            Dialect::Sqlite => match base {
                "uuid" => RustType::Uuid,
                "bigint" => RustType::Copy("i64"),
                "integer" | "int" => RustType::Copy("i32"),
                "smallint" => RustType::Copy("i16"),
                "boolean" | "bool" => RustType::Copy("bool"),
                "text" | "varchar" | "character varying" | "char" | "character" | "clob"
                | "nvarchar" | "nchar" => RustType::Text,
                "json" => RustType::Json,
                "decimal_text" => {
                    if row.collation.as_deref().map(str::to_lowercase).as_deref() != Some("decimal")
                    {
                        return Err(Error::Config(format!(
                            "{}.{} keeps decimals as text without COLLATE decimal: SQLite would \
                             compare them as text ('9.5' > '10'); declare it {} COLLATE decimal",
                            row.table, row.column, row.db_type
                        )));
                    }
                    RustType::Copy(DECIMAL)
                }
                "decimal" | "numeric" => {
                    return Err(Error::Config(format!(
                        "{}.{} is {}: SQLite keeps such a column as a float past 15 digits, so \
                         money would lose cents; declare it DECIMAL_TEXT(p,s) COLLATE decimal, \
                         which SQLite keeps as text and ekbatan reads as an exact Decimal",
                        row.table, row.column, row.db_type
                    )));
                }
                "timestamp" | "datetime" => RustType::Copy(NAIVE_DATE_TIME),
                "timestamp with time zone" | "timestamptz" => RustType::Zoned,
                "date" => RustType::Copy("::chrono::NaiveDate"),
                "time" => RustType::Copy("::chrono::NaiveTime"),
                "double" | "double precision" => RustType::Copy("f64"),
                "real" | "float" => RustType::Copy("f32"),
                "blob" | "bytea" | "binary" | "varbinary" => RustType::Bytes,
                _ => return Err(unsupported(row)),
            },
        };
        Ok(ty)
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Config(format!("can't start a runtime: {e}")))
}

fn write(path: &Path, code: &str) -> Result<(), Error> {
    std::fs::write(path, code)
        .map_err(|e| Error::Config(format!("can't write {}: {e}", path.display())))
}

const DECIMAL: &str = "::rust_decimal::Decimal";
const NAIVE_DATE_TIME: &str = "::chrono::NaiveDateTime";
const JSON_VALUE: &str = "::ekbatan::serde_json::Value";

/// What a kind makes of a column whose default mapping is `base`; `None` where it doesn't fit.
/// MySQL, MariaDB and SQLite keep a UUID and JSON as text, so there a text column can be either;
/// PostgreSQL sends `uuid` and `jsonb` in their own binary forms.
fn kind_mapping(kind: Kind, base: &RustType, dialect: Dialect) -> Option<Mapping> {
    let as_text = dialect != Dialect::Postgres;
    Some(match (kind, base) {
        (Kind::Instant, RustType::Copy(NAIVE_DATE_TIME)) => Mapping::coded(
            "::ekbatan::Instant",
            "Timestamp",
            NAIVE_DATE_TIME,
            ("@V@.and_utc()", "@V@.naive_utc()"),
            true,
        ),
        (Kind::Instant, RustType::Zoned) => Mapping::coded(
            "::ekbatan::Instant",
            "DbInstantSql",
            "::ekbatan::DbInstant",
            ("@V@.0", "::ekbatan::DbInstant(@V@)"),
            true,
        ),
        (Kind::LocalDateTime, RustType::Copy(NAIVE_DATE_TIME)) => base.mapping(),
        (Kind::Json, RustType::Json) => Mapping::coded(
            JSON_VALUE,
            "DbJsonSql",
            "::ekbatan::DbJson",
            (
                "::ekbatan::serde_json::from_str::<::ekbatan::serde_json::Value>(&@V@.0)?",
                "::ekbatan::DbJson(@V@.to_string())",
            ),
            false,
        ),
        (Kind::Json, RustType::Text) if as_text => Mapping::coded(
            JSON_VALUE,
            "Text",
            "::std::string::String",
            (
                "::ekbatan::serde_json::from_str::<::ekbatan::serde_json::Value>(&@V@)?",
                "@V@.to_string()",
            ),
            false,
        ),
        (Kind::Uuid, RustType::Uuid) => base.mapping(),
        (Kind::Uuid, RustType::Text) if as_text => RustType::Uuid.mapping(),
        (Kind::Text, RustType::Text) => base.mapping(),
        (Kind::Text, RustType::Uuid | RustType::Json) if as_text => RustType::Text.mapping(),
        _ => return None,
    })
}

/// A forced type of the project's whose kind doesn't fit a column it takes.
fn misfit(rule: &Rule, row: &ColumnRow, kind: Kind) -> Error {
    let fits = match kind {
        Kind::Instant => "a timestamp column (TIMESTAMP, DATETIME, TIMESTAMPTZ)",
        Kind::LocalDateTime => {
            "a zone-less timestamp column (TIMESTAMP, DATETIME); a TIMESTAMPTZ holds a moment, \
             Kind::Instant"
        }
        Kind::Json => "a JSON or JSONB column, and on MySQL, MariaDB and SQLite a text column",
        Kind::Uuid => "a UUID column, and on MySQL, MariaDB and SQLite a text column",
        Kind::Text => "a text column, and on MySQL, MariaDB and SQLite a UUID or JSON column",
    };
    Error::Config(format!(
        "{} takes {}.{}, which is {}: {kind} fits {fits} only; narrow its include_expression or \
         include_types",
        rule.name(),
        row.table,
        row.column,
        row.spelled
    ))
}

/// A type only MySQL and MariaDB have, which `ekbatan::MultiBackend` has no SQL type for.
fn not_shared(row: &ColumnRow) -> Error {
    Error::Config(format!(
        "{}.{} has type {}, which only MySQL and MariaDB have, and ekbatan::MultiBackend (the \
         connection type every query runs on) has no SQL type for it: add a ForcedType for it",
        row.table, row.column, row.db_type
    ))
}

fn unsupported(row: &ColumnRow) -> Error {
    Error::Config(format!(
        "{}.{} has type {}, which schemagen has no Rust type for: add a ForcedType for it",
        row.table, row.column, row.db_type
    ))
}

/// One column as the catalog gives it, every value as text.
#[derive(diesel::QueryableByName)]
struct CatalogRow {
    #[diesel(sql_type = Text)]
    table_schema: String,
    #[diesel(sql_type = Text)]
    table_name: String,
    #[diesel(sql_type = Text)]
    column_name: String,
    #[diesel(sql_type = Text)]
    db_type: String,
    #[diesel(sql_type = Text)]
    spelled: String,
    #[diesel(sql_type = Text)]
    is_nullable: String,
}

/// A MariaDB column-level check, from `information_schema.CHECK_CONSTRAINTS`.
#[derive(diesel::QueryableByName)]
struct CheckRow {
    #[diesel(sql_type = Text)]
    table_name: String,
    #[diesel(sql_type = Text)]
    column_name: String,
    #[diesel(sql_type = Text)]
    clause: String,
}

/// One column as the catalog describes it.
struct ColumnRow {
    /// PostgreSQL's `current_schema()`, MySQL's and MariaDB's `DATABASE()`, SQLite's `main`.
    schema: String,
    table: String,
    column: String,
    /// PostgreSQL's `data_type`; MySQL's and MariaDB's `column_type` (`char(36)`,
    /// `bigint(20) unsigned`, ...); SQLite's declared type (`DECIMAL_TEXT(19,4)`).
    db_type: String,
    /// The type as the database spells it in full, for `include_types`: PostgreSQL's
    /// `format_type` (`character varying(36)`, `numeric(19,4)`); `db_type` elsewhere.
    spelled: String,
    nullable: bool,
    /// MariaDB's: a `LONGTEXT` with a `json_valid` check, which is how it keeps `JSON`.
    json: bool,
    /// SQLite's: the column's collation (`decimal`), when it names one.
    collation: Option<String>,
}

/// A column's type in the default mapping.
#[derive(Clone, Debug, PartialEq)]
enum RustType {
    Uuid,
    Text,
    Bytes,
    /// JSON's text: `DbJson`.
    Json,
    /// A `TIMESTAMPTZ`: `DbInstant`.
    Zoned,
    Copy(&'static str),
}

impl RustType {
    fn mapping(&self) -> Mapping {
        match self {
            RustType::Uuid => Mapping::plain("::ekbatan::DbUuid", Some("DbUuidSql"), true),
            RustType::Text => Mapping::plain("::std::string::String", Some("Text"), false),
            RustType::Bytes => Mapping::plain("::std::vec::Vec<u8>", Some("Binary"), false),
            RustType::Json => Mapping::plain("::ekbatan::DbJson", Some("DbJsonSql"), false),
            RustType::Zoned => Mapping::plain("::ekbatan::DbInstant", Some("DbInstantSql"), true),
            // A decimal crosses Diesel as `DbDecimal`, which every database's connection reads
            // and writes; the record keeps a plain `Decimal`.
            RustType::Copy(DECIMAL) => Mapping::coded(
                DECIMAL,
                "Numeric",
                "::ekbatan::DbDecimal",
                ("@V@.0", "::ekbatan::DbDecimal(@V@)"),
                true,
            ),
            RustType::Copy(name) => {
                let sql = match *name {
                    "i64" => "BigInt",
                    "i32" => "Integer",
                    "i16" => "SmallInt",
                    "bool" => "Bool",
                    "f64" => "Double",
                    "f32" => "Float",
                    NAIVE_DATE_TIME => "Timestamp",
                    "::chrono::NaiveDate" => "Date",
                    "::chrono::NaiveTime" => "Time",
                    other => unreachable!("no SQL type for {other}"),
                };
                Mapping::plain(name, Some(sql), true)
            }
        }
    }
}

/// What a column is in the generated code: the record's type, and how its values cross Diesel.
#[derive(Clone, Debug)]
struct Mapping {
    /// The record's field type (without `Option`).
    rust: String,
    /// Its Diesel SQL type for the `table!` (without `Nullable`); `None`: the struct only.
    sql: Option<String>,
    /// The type Diesel reads and binds: `rust` itself, or what `steps` turn into it.
    wire: String,
    /// From `wire` to `rust`, in order, for reads; writes take them backwards.
    steps: Vec<Step>,
    /// `rust` is `Copy`: written without `.clone()`.
    copy: bool,
}

#[derive(Clone, Debug)]
enum Step {
    /// Ekbatan's own code, the value as `@V@`: a read (`?` where it can fail), a write.
    Code {
        read: &'static str,
        write: &'static str,
    },
    /// The project's converter: `TryFrom<from>` for `to` reads, `Into<from>` writes.
    Converter { from: String, to: String },
}

impl Mapping {
    fn plain(rust: &str, sql: Option<&str>, copy: bool) -> Self {
        Mapping {
            rust: rust.to_owned(),
            sql: sql.map(str::to_owned),
            wire: rust.to_owned(),
            steps: Vec::new(),
            copy,
        }
    }

    fn coded(
        rust: &str,
        sql: &str,
        wire: &str,
        (read, write): (&'static str, &'static str),
        copy: bool,
    ) -> Self {
        Mapping {
            rust: rust.to_owned(),
            sql: Some(sql.to_owned()),
            wire: wire.to_owned(),
            steps: vec![Step::Code { read, write }],
            copy,
        }
    }

    /// This, with the project's converter to `user_type` around it.
    fn converted(mut self, user_type: &str) -> Self {
        self.steps.push(Step::Converter {
            from: std::mem::replace(&mut self.rust, user_type.to_owned()),
            to: user_type.to_owned(),
        });
        self.copy = false;
        self
    }

    /// The record's value from a wire value; `?` where a step can fail.
    fn read(&self, value: &str) -> String {
        self.steps
            .iter()
            .fold(value.to_owned(), |value, step| match step {
                Step::Code { read, .. } => read.replace("@V@", &value),
                Step::Converter { from, to } => {
                    format!("<{to} as ::core::convert::TryFrom<{from}>>::try_from({value})?")
                }
            })
    }

    /// The wire value from the record's (owned) value.
    fn write(&self, value: &str) -> String {
        self.steps
            .iter()
            .rev()
            .fold(value.to_owned(), |value, step| match step {
                Step::Code { write, .. } => write.replace("@V@", &value),
                Step::Converter { from, .. } => {
                    format!("::core::convert::Into::<{from}>::into({value})")
                }
            })
    }
}

struct GenColumn {
    name: String,
    mapping: Mapping,
    nullable: bool,
}

struct GenTable {
    name: String,
    columns: Vec<GenColumn>,
}

impl GenTable {
    /// Every column has a Diesel SQL type (a forced type without one has none).
    fn diesel_ready(&self) -> bool {
        self.columns.iter().all(|c| c.mapping.sql.is_some())
    }

    fn has(&self, column: &str) -> bool {
        self.columns.iter().any(|c| c.name == column)
    }

    /// Whether it gets the `TableRecord` impl: an `id`, `version` and `state` the ready-made
    /// methods can query (a UUID, a BIGINT, text, none of them NULL).
    fn is_record(&self) -> bool {
        self.has("id") && self.has("version") && self.has("state") && self.record_misfit().is_none()
    }

    /// Why a table with `id`, `version` and `state` can't have the ready-made methods.
    fn record_misfit(&self) -> Option<String> {
        if !(self.has("id") && self.has("version") && self.has("state")) {
            return None;
        }
        [
            ("id", "DbUuidSql", "a UUID column (DbUuidSql)"),
            ("version", "BigInt", "a BIGINT"),
            ("state", "Text", "text"),
        ]
        .into_iter()
        .find_map(|(name, sql, what)| {
            let column = self.columns.iter().find(|c| c.name == name)?;
            (column.nullable || column.mapping.sql.as_deref() != Some(sql))
                .then(|| format!("its {name} is not {what} that is NOT NULL"))
        })
    }
}

/// Ekbatan's Diesel SQL types, written `::ekbatan::...` outside the `table!`.
const EKBATAN_SQL_TYPES: [&str; 4] = ["DbUuidSql", "DbInstantSql", "DbJsonSql", "DbDecimalSql"];

/// A Diesel SQL type with its names written out in full (`DbUuidSql` -> `::ekbatan::DbUuidSql`,
/// `Text` -> `::diesel::sql_types::Text`), for code outside the `table!`.
fn sql_path(sql: &str) -> String {
    let mut out = String::new();
    let mut name = String::new();
    let flush = |name: &mut String, out: &mut String| {
        if name.is_empty() {
            return;
        }
        if name.contains("::") {
            out.push_str(name);
        } else if EKBATAN_SQL_TYPES.contains(&name.as_str()) {
            out.push_str("::ekbatan::");
            out.push_str(name);
        } else {
            out.push_str("::diesel::sql_types::");
            out.push_str(name);
        }
        name.clear();
    };
    for c in sql.chars() {
        if c == '<' || c == '>' || c == ',' || c == ' ' {
            flush(&mut name, &mut out);
            out.push(c);
        } else {
            name.push(c);
        }
    }
    flush(&mut name, &mut out);
    out
}

/// One column's Diesel pieces.
struct DieselColumn {
    field: String,
    /// The column's name in the database.
    sql_name: String,
    /// In the `table!` (short names).
    sql: String,
    /// Outside it (full paths).
    sql_path: String,
    /// The type Diesel reads and binds, `Option` for a nullable column.
    wire: String,
    nullable: bool,
    mapping: Mapping,
}

impl DieselColumn {
    fn new(column: &GenColumn) -> Self {
        let mapping = column.mapping.clone();
        let sql = mapping.sql.clone().expect("checked by diesel_ready");
        let (sql, wire) = if column.nullable {
            (
                format!("Nullable<{sql}>"),
                format!("::core::option::Option<{}>", mapping.wire),
            )
        } else {
            (sql, mapping.wire.clone())
        };
        DieselColumn {
            field: field_name(&column.name),
            sql_name: column.name.clone(),
            sql_path: sql_path(&sql),
            sql,
            wire,
            nullable: column.nullable,
            mapping,
        }
    }

    /// The value a write binds, from `owner` (`self` or `record`).
    fn value(&self, owner: &str) -> String {
        let field = format!("{owner}.{}", self.field);
        let owned = if self.mapping.copy {
            field
        } else {
            format!("{field}.clone()")
        };
        if self.mapping.steps.is_empty() {
            owned
        } else if self.nullable {
            format!("{owned}.map(|value| {})", self.mapping.write("value"))
        } else {
            self.mapping.write(&owned)
        }
    }

    /// The record's field from `value`, the wire value read (inside a function giving
    /// `diesel::deserialize::Result`).
    fn read(&self, value: &str) -> String {
        if self.mapping.steps.is_empty() {
            value.to_owned()
        } else if self.nullable {
            format!(
                "match {value} {{\n                ::core::option::Option::Some(value) => \
                 ::core::option::Option::Some({}),\n                \
                 ::core::option::Option::None => ::core::option::Option::None,\n            }}",
                self.mapping.read("value")
            )
        } else {
            self.mapping.read(value)
        }
    }
}

const KEYWORDS: [&str; 38] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while", "gen",
];

/// Names Diesel's `table!` defines inside each table's module: a column named like one gets
/// `_column` added (its SQL name stays the real one).
const DIESEL_NAMES: [&str; 5] = ["table", "star", "columns", "dsl", "all_columns"];

fn field_name(column: &str) -> String {
    let name = column.to_snake_case();
    if KEYWORDS.contains(&name.as_str()) {
        format!("r#{name}")
    } else if DIESEL_NAMES.contains(&name.as_str()) {
        format!("{name}_column")
    } else {
        name
    }
}

fn render(dialect: Dialect, tables: &[GenTable]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by ekbatan-schemagen from {dialect:?} with the migrations applied. Do not \
         edit:\n// change a migration and build again.\n"
    );
    for table in tables {
        render_table(&mut out, table);
    }
    let diesel: Vec<&GenTable> = tables.iter().filter(|t| t.diesel_ready()).collect();
    for table in &diesel {
        render_diesel(&mut out, table);
    }
    if diesel.len() > 1 {
        let names: Vec<&str> = diesel.iter().map(|t| t.name.as_str()).collect();
        let _ = writeln!(
            out,
            "::diesel::allow_tables_to_appear_in_same_query!({});\n",
            names.join(", ")
        );
    }
    out
}

fn render_table(out: &mut String, table: &GenTable) {
    let record = format!("{}Record", table.name.to_upper_camel_case());
    let _ = writeln!(out, "/// One `{}` row: jOOQ's record.", table.name);
    if table.diesel_ready() {
        let _ = writeln!(
            out,
            "#[derive(Clone, Debug, PartialEq, ::diesel::prelude::Selectable)]"
        );
        let _ = writeln!(out, "#[diesel(table_name = {})]", table.name);
    } else {
        let _ = writeln!(out, "#[derive(Clone, Debug, PartialEq)]");
    }
    let _ = writeln!(out, "pub struct {record} {{");
    for column in &table.columns {
        let field = field_name(&column.name);
        let ty = &column.mapping.rust;
        let ty = if column.nullable {
            format!("::core::option::Option<{ty}>")
        } else {
            ty.clone()
        };
        let _ = writeln!(out, "    pub {field}: {ty},");
    }
    let _ = writeln!(out, "}}\n");
}

/// The throwaway database, in a container that stops when this is dropped (SQLite's: a file,
/// deleted when this is dropped).
struct TestDatabase {
    dialect: Dialect,
    url: String,
    username: &'static str,
    password: Option<&'static str>,
    _postgres: Option<ContainerAsync<Postgres>>,
    _mysql: Option<ContainerAsync<Mysql>>,
    _mariadb: Option<ContainerAsync<Mariadb>>,
    sqlite_file: Option<PathBuf>,
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        if let Some(file) = &self.sqlite_file {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let mut path = file.clone().into_os_string();
                path.push(suffix);
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

impl TestDatabase {
    async fn start(dialect: Dialect, tag: Option<&str>) -> Result<Self, Error> {
        let failed = |e: &dyn std::fmt::Display| {
            Error::Config(format!(
                "can't start the database (is Docker running?): {e}"
            ))
        };
        let mut database = TestDatabase {
            dialect,
            url: String::new(),
            username: "root",
            password: None,
            _postgres: None,
            _mysql: None,
            _mariadb: None,
            sqlite_file: None,
        };
        match dialect {
            Dialect::Postgres => {
                let container = Postgres::default()
                    .with_tag(tag.unwrap_or("17-alpine"))
                    .start()
                    .await
                    .map_err(|e| failed(&e))?;
                let port = container
                    .get_host_port_ipv4(5432)
                    .await
                    .map_err(|e| failed(&e))?;
                database.url = format!("postgres://127.0.0.1:{port}/postgres");
                database.username = "postgres";
                database.password = Some("postgres");
                database._postgres = Some(container);
            }
            Dialect::MySql => {
                let container = Mysql::default()
                    .with_tag(tag.unwrap_or("8.4"))
                    .start()
                    .await
                    .map_err(|e| failed(&e))?;
                let port = container
                    .get_host_port_ipv4(3306)
                    .await
                    .map_err(|e| failed(&e))?;
                database.url = format!("mysql://127.0.0.1:{port}/test");
                database._mysql = Some(container);
            }
            Dialect::MariaDb => {
                let container = Mariadb::default()
                    .with_tag(tag.unwrap_or("11.8"))
                    .start()
                    .await
                    .map_err(|e| failed(&e))?;
                let port = container
                    .get_host_port_ipv4(3306)
                    .await
                    .map_err(|e| failed(&e))?;
                database.url = format!("mysql://127.0.0.1:{port}/test");
                database._mariadb = Some(container);
            }
            Dialect::Sqlite => {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default();
                let file = std::env::temp_dir().join(format!(
                    "ekbatan-schemagen-{}-{nanos}.db",
                    std::process::id()
                ));
                database.url = format!("sqlite://{}", file.display());
                database.sqlite_file = Some(file);
            }
        }
        Ok(database)
    }

    fn config(&self) -> DataSourceConfig {
        if self.dialect == Dialect::Sqlite {
            // No login: a file.
            return DataSourceConfig::new(self.dialect, self.url.clone(), 1);
        }
        DataSourceConfig {
            username: Some(self.username.to_owned()),
            password: self.password.map(str::to_owned),
            ..DataSourceConfig::new(self.dialect, self.url.clone(), 1)
        }
    }

    /// Every column of every base table in the default schema, in table and column order, read
    /// through ekbatan's own connection, as the app reads its tables.
    async fn columns(&self) -> Result<Vec<ColumnRow>, Error> {
        let sql = match self.dialect {
            Dialect::Postgres => {
                "SELECT c.table_schema::text AS table_schema, c.table_name::text AS table_name, \
                 c.column_name::text AS column_name, c.data_type::text AS db_type, \
                 format_type(a.atttypid, a.atttypmod) AS spelled, \
                 c.is_nullable::text AS is_nullable \
                 FROM information_schema.columns c \
                 JOIN information_schema.tables t \
                   ON t.table_schema = c.table_schema AND t.table_name = c.table_name \
                 JOIN pg_catalog.pg_namespace n ON n.nspname = c.table_schema \
                 JOIN pg_catalog.pg_class k ON k.relnamespace = n.oid AND k.relname = c.table_name \
                 JOIN pg_catalog.pg_attribute a \
                   ON a.attrelid = k.oid AND a.attname = c.column_name \
                 WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE' \
                 ORDER BY c.table_name, c.ordinal_position"
            }
            Dialect::MySql | Dialect::MariaDb => {
                "SELECT CAST(c.TABLE_SCHEMA AS CHAR) AS table_schema, \
                 CAST(c.TABLE_NAME AS CHAR) AS table_name, \
                 CAST(c.COLUMN_NAME AS CHAR) AS column_name, \
                 CAST(c.COLUMN_TYPE AS CHAR) AS db_type, \
                 CAST(c.COLUMN_TYPE AS CHAR) AS spelled, \
                 CAST(c.IS_NULLABLE AS CHAR) AS is_nullable \
                 FROM information_schema.COLUMNS c \
                 JOIN information_schema.TABLES t \
                   ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
                 WHERE c.TABLE_SCHEMA = DATABASE() AND t.TABLE_TYPE = 'BASE TABLE' \
                 ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
            }
            Dialect::Sqlite => {
                let path = self
                    .sqlite_file
                    .clone()
                    .expect("a SQLite database has its file");
                return tokio::task::spawn_blocking(move || sqlite_columns(&path))
                    .await
                    .map_err(|e| Error::Config(format!("can't read SQLite's tables: {e}")))?;
            }
        };
        let provider = ConnectionProvider::from_config(&self.config())?;
        let rows: Result<Vec<CatalogRow>, Error> = provider.db().load(diesel::sql_query(sql)).await;
        // MariaDB keeps JSON as LONGTEXT with a column-level `json_valid` check.
        let checks: Result<Vec<CheckRow>, Error> = if self.dialect == Dialect::MariaDb {
            provider
                .db()
                .load(diesel::sql_query(
                    "SELECT CAST(TABLE_NAME AS CHAR) AS table_name, \
                     CAST(CONSTRAINT_NAME AS CHAR) AS column_name, \
                     CAST(CHECK_CLAUSE AS CHAR) AS clause \
                     FROM information_schema.CHECK_CONSTRAINTS \
                     WHERE CONSTRAINT_SCHEMA = DATABASE() AND LEVEL = 'Column'",
                ))
                .await
        } else {
            Ok(Vec::new())
        };
        provider.close().await;
        let checks = checks?;
        let json_valid = Regex::new(r"(?i)^json_valid\(`?([^`)]+)`?\)$").expect("a valid regex");
        let json = |table: &str, column: &str| {
            checks.iter().any(|check| {
                check.table_name == table
                    && check.column_name == column
                    && json_valid
                        .captures(check.clause.trim())
                        .is_some_and(|found| &found[1] == column)
            })
        };
        Ok(rows?
            .into_iter()
            .map(|row| ColumnRow {
                json: row.spelled.eq_ignore_ascii_case("longtext")
                    && json(&row.table_name, &row.column_name),
                schema: row.table_schema,
                table: row.table_name,
                column: row.column_name,
                db_type: row.db_type,
                spelled: row.spelled,
                nullable: row.is_nullable == "YES",
                collation: None,
            })
            .collect())
    }
}

/// SQLite's tables and columns, from its own catalog (`sqlite_schema`, `table_info`), and each
/// column's collation, which only SQLite's C call `sqlite3_table_column_metadata` gives. A
/// primary key column is taken as NOT NULL, as on the other databases (SQLite lets a NULL into
/// one that isn't an INTEGER PRIMARY KEY, unless it says NOT NULL).
fn sqlite_columns(path: &Path) -> Result<Vec<ColumnRow>, Error> {
    use diesel::{Connection, RunQueryDsl};
    let path = path.to_string_lossy().into_owned();
    let mut connection = diesel::SqliteConnection::establish(&path)
        .map_err(|e| Error::Config(format!("can't open {path}: {e}")))?;
    let rows: Vec<CatalogRow> = diesel::sql_query(
        "SELECT 'main' AS table_schema, m.name AS table_name, p.name AS column_name, \
             p.type AS db_type, p.type AS spelled, \
             CASE WHEN p.\"notnull\" = 0 AND p.pk = 0 THEN 'YES' ELSE 'NO' END AS is_nullable \
             FROM sqlite_schema m JOIN pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY m.name, p.cid",
    )
    .load(&mut connection)
    .map_err(|e| Error::Config(format!("can't read SQLite's tables: {e}")))?;
    let mut columns = Vec::with_capacity(rows.len());
    for row in rows {
        let collation = sqlite_collation(&mut connection, &row.table_name, &row.column_name)?;
        columns.push(ColumnRow {
            schema: row.table_schema,
            table: row.table_name,
            column: row.column_name,
            db_type: row.db_type,
            spelled: row.spelled,
            nullable: row.is_nullable == "YES",
            json: false,
            collation,
        });
    }
    Ok(columns)
}

/// A SQLite column's collation, when it names one (SQLite reports `BINARY` for one that
/// doesn't).
fn sqlite_collation(
    connection: &mut diesel::SqliteConnection,
    table: &str,
    column: &str,
) -> Result<Option<String>, Error> {
    use std::ffi::{CStr, CString};
    let failed = |what: &str| Error::Config(format!("can't read {table}.{column}'s {what}"));
    let table_c = CString::new(table).map_err(|_| failed("name"))?;
    let column_c = CString::new(column).map_err(|_| failed("name"))?;
    // SAFETY: the handle is the open connection's, used only for this call, on this thread;
    // the names are NUL-terminated and live through it; SQLite's out-pointers are read before
    // any other call on the connection, as its documentation asks.
    let collation = unsafe {
        connection.with_raw_connection(|db| {
            let mut declared: *const std::os::raw::c_char = std::ptr::null();
            let mut collation: *const std::os::raw::c_char = std::ptr::null();
            let (mut not_null, mut primary_key, mut autoincrement) = (0, 0, 0);
            let code = libsqlite3_sys::sqlite3_table_column_metadata(
                db,
                c"main".as_ptr(),
                table_c.as_ptr(),
                column_c.as_ptr(),
                &mut declared,
                &mut collation,
                &mut not_null,
                &mut primary_key,
                &mut autoincrement,
            );
            if code != libsqlite3_sys::SQLITE_OK || collation.is_null() {
                return None;
            }
            Some(CStr::from_ptr(collation).to_string_lossy().into_owned())
        })
    };
    match collation {
        None => Err(failed("collation")),
        Some(name) if name.eq_ignore_ascii_case("binary") => Ok(None),
        Some(name) => Ok(Some(name)),
    }
}

/// `(a, b)`, or `(a,)` for one.
fn tuple(items: &[String]) -> String {
    if items.len() == 1 {
        format!("({},)", items[0])
    } else {
        format!("({})", items.join(", "))
    }
}

/// The Diesel schema of one table: its `table!`, the record's reading impls, and for a table
/// with `id`, `version` and `state` the `TableRecord` impl (the ready-made methods' code for this
/// table).
fn render_diesel(out: &mut String, table: &GenTable) {
    let module = table.name.as_str();
    let record = format!("{}Record", table.name.to_upper_camel_case());
    let columns: Vec<(DieselColumn, &GenColumn)> = table
        .columns
        .iter()
        .map(|c| (DieselColumn::new(c), c))
        .collect();
    let key = if table.has("id") {
        "id".to_owned()
    } else {
        columns[0].0.field.clone()
    };

    let _ = writeln!(out, "::diesel::table! {{");
    let _ = writeln!(out, "    use ::diesel::sql_types::*;");
    for ekbatan_type in ["DbUuidSql", "DbInstantSql", "DbJsonSql"] {
        if columns.iter().any(|(c, _)| c.sql.contains(ekbatan_type)) {
            let _ = writeln!(out, "    use ::ekbatan::{ekbatan_type};");
        }
    }
    let _ = writeln!(out, "\n    /// The `{module}` table, for Diesel queries.");
    let _ = writeln!(out, "    {module} ({key}) {{");
    for (column, source) in &columns {
        if column.field.trim_start_matches("r#") != source.name {
            let _ = writeln!(out, "        #[sql_name = \"{}\"]", source.name);
        }
        let _ = writeln!(out, "        {} -> {},", column.field, column.sql);
    }
    let _ = writeln!(out, "    }}\n}}\n");

    render_reads(out, &record, &columns);

    if !table.is_record() {
        return;
    }
    let by_name = |name: &str| {
        columns
            .iter()
            .find(|(_, source)| source.name == name)
            .map(|(c, _)| c)
            .expect("checked above")
    };
    // The bulk UPDATE's order: id, version, then the rest.
    let mut ordered: Vec<(&DieselColumn, &GenColumn)> = Vec::new();
    for name in ["id", "version"] {
        let found = columns
            .iter()
            .find(|(_, s)| s.name == name)
            .expect("checked above");
        ordered.push((&found.0, found.1));
    }
    for (column, source) in &columns {
        if source.name != "id" && source.name != "version" {
            ordered.push((column, *source));
        }
    }
    let state = by_name("state");
    let id = by_name("id");
    let version = by_name("version");

    let value_types: Vec<String> = columns
        .iter()
        .map(|(c, _)| {
            format!(
                "        ::diesel::dsl::Eq<{module}::{}, {}>,",
                c.field, c.wire
            )
        })
        .collect();
    let values: Vec<String> = columns
        .iter()
        .map(|(c, _)| format!("            {module}::{}.eq({}),", c.field, c.value("self")))
        .collect();
    let others: Vec<&(DieselColumn, &GenColumn)> = columns
        .iter()
        .filter(|(_, s)| s.name != "id" && s.name != "version")
        .collect();
    let mut change_types = vec![format!(
        "        ::diesel::dsl::Eq<{module}::{}, i64>,",
        version.field
    )];
    change_types.extend(others.iter().map(|(c, _)| {
        format!(
            "        ::diesel::dsl::Eq<{module}::{}, {}>,",
            c.field, c.wire
        )
    }));
    let mut changes = vec![format!(
        "            {module}::{}.eq(current_version + 1),",
        version.field
    )];
    changes.extend(
        others
            .iter()
            .map(|(c, _)| format!("            {module}::{}.eq({}),", c.field, c.value("self"))),
    );
    let all_columns: Vec<String> = ordered
        .iter()
        .map(|(_, s)| format!("\"{}\"", s.name))
        .collect();
    let binds: Vec<String> = ordered
        .iter()
        .map(|(c, _)| {
            format!(
                "                .bind::<{}, _>({})",
                c.sql_path,
                c.value("record")
            )
        })
        .collect();
    // MySQL keeps only the whole seconds of a bulk UPDATE's time values once a row's is NULL,
    // unless each is cast to its type with microseconds.
    let casts: Vec<String> = ordered
        .iter()
        .filter_map(|(c, s)| {
            let sql_type = match c.mapping.sql.as_deref() {
                Some("Timestamp" | "DbInstantSql") => "DATETIME(6)",
                Some("Time") => "TIME(6)",
                _ => return None,
            };
            Some(format!("(\"{}\", \"{sql_type}\")", s.name))
        })
        .collect();

    let code = DIESEL_TABLE_TEMPLATE
        .replace("@ALLOWS@", ALLOWS)
        .replace("@RECORD@", &record)
        .replace("@TABLE@", module)
        .replace("@COLUMN_COUNT@", &table.columns.len().to_string())
        .replace("@ID@", &id.field)
        .replace("@VERSION@", &version.field)
        .replace("@STATE@", &state.field)
        .replace("@VALUE_TYPES@", &value_types.join("\n"))
        .replace("@VALUES@", &values.join("\n"))
        .replace("@CHANGE_TYPES@", &change_types.join("\n"))
        .replace("@CHANGES@", &changes.join("\n"))
        .replace("@ALL_COLUMNS@", &all_columns.join(", "))
        .replace("@CASTS@", &casts.join(", "))
        .replace("@BINDS@", &binds.join("\n"));
    out.push_str(&code);
}

/// The clippy lints generated code trips by its shape, which a project can't change: on every
/// generated impl, so the project's own clippy stays quiet. A converter's `TryFrom` is called
/// as such though the project's type may have an infallible `From`; a converter may convert to
/// the very type it is given; a nullable column's value is matched where a `?` may follow.
const ALLOWS: &str = "#[allow(clippy::type_complexity, clippy::clone_on_copy, \
                      clippy::redundant_closure, clippy::unnecessary_fallible_conversions, \
                      clippy::useless_conversion, clippy::manual_map)]";

/// The record's `Queryable` and `QueryableByName` impls, as Diesel's derives write them, but
/// reading each column as the type Diesel reads (`DbDecimal` for a `Decimal`, a converter's
/// column type) and turning it into the record's: a converter's `TryFrom` may fail, which
/// Diesel's derives can't let it (`QueryableByName`'s takes `Into` only) nor do for an `Option`.
fn render_reads(out: &mut String, record: &str, columns: &[(DieselColumn, &GenColumn)]) {
    let sql_types: Vec<String> = (0..columns.len()).map(|i| format!("__ST{i}")).collect();
    let wires: Vec<String> = columns.iter().map(|(c, _)| c.wire.clone()).collect();
    let _ = writeln!(
        out,
        "{ALLOWS}\nimpl<__DB, {}> ::diesel::deserialize::Queryable<{}, __DB> for {record}\nwhere\n \
            __DB: ::diesel::backend::Backend,\n    {}: ::diesel::deserialize::FromStaticSqlRow<{}, \
         __DB>,\n{{\n    type Row = {};\n\n    fn build(row: Self::Row) -> \
         ::diesel::deserialize::Result<Self> {{\n        ::core::result::Result::Ok({record} {{",
        sql_types.join(", "),
        tuple(&sql_types),
        tuple(&wires),
        tuple(&sql_types),
        tuple(&wires),
    );
    for (i, (column, _)) in columns.iter().enumerate() {
        let _ = writeln!(
            out,
            "            {}: {},",
            column.field,
            column.read(&format!("row.{i}"))
        );
    }
    let _ = writeln!(out, "        }})\n    }}\n}}\n");

    let _ = writeln!(
        out,
        "{ALLOWS}\nimpl<__DB> ::diesel::deserialize::QueryableByName<__DB> for {record}\nwhere\n \
            __DB: ::diesel::backend::Backend,"
    );
    for (column, _) in columns {
        let _ = writeln!(
            out,
            "    {}: ::diesel::deserialize::FromSql<{}, __DB>,",
            column.wire, column.sql_path
        );
    }
    let _ = writeln!(
        out,
        "{{\n    fn build<'__a>(\n        row: &impl ::diesel::row::NamedRow<'__a, __DB>,\n    ) \
         -> ::diesel::deserialize::Result<Self> {{\n        ::core::result::Result::Ok({record} \
         {{"
    );
    for (column, _) in columns {
        let get = format!(
            "::diesel::row::NamedRow::get::<{}, {}>(row, \"{}\")?",
            column.sql_path, column.wire, column.sql_name
        );
        if column.mapping.steps.is_empty() {
            let _ = writeln!(out, "            {}: {get},", column.field);
        } else {
            let _ = writeln!(
                out,
                "            {}: {{\n                let value = {get};\n                {}\n            \
                 }},",
                column.field,
                column.read("value")
            );
        }
    }
    let _ = writeln!(out, "        }})\n    }}\n}}\n");
}

/// The `TableRecord` impl of one table. Its shape was settled on a hand-written impl first
/// (EKB-0041); wallet-example's `diesel_repository.rs` test drives every method of it.
const DIESEL_TABLE_TEMPLATE: &str = r#"@ALLOWS@
impl @RECORD@ {
    /// Every column's value, as Diesel binds it (a DECIMAL as `DbDecimal`, a converted column as
    /// its column's own type), for a Diesel INSERT of this row:
    /// `diesel::insert_into(table).values(record.insert_values())`.
    pub fn insert_values(
        &self,
    ) -> (
@VALUE_TYPES@
    ) {
        use ::diesel::prelude::*;
        (
@VALUES@
        )
    }

    /// Every column but the id, the version raised: an UPDATE's SET.
    #[doc(hidden)]
    pub fn __diesel_changes(
        &self,
        current_version: i64,
    ) -> (
@CHANGE_TYPES@
    ) {
        use ::diesel::prelude::*;
        (
@CHANGES@
        )
    }
}

@ALLOWS@
impl ::ekbatan::TableRecord for @RECORD@ {
    const TABLE: &'static str = "@TABLE@";
    const COLUMNS: usize = @COLUMN_COUNT@;
    type Table = @TABLE@::table;

    async fn insert(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<usize, ::ekbatan::Error> {
        use ::diesel_async::RunQueryDsl;
        if db.dialect() == ::ekbatan::Dialect::Sqlite {
            // SQLite's as text, its values bound through the multi-connection, which binds a
            // decimal as SQLite's text (Diesel's own would bind a float).
            let sql = ::ekbatan::repository::insert_all_sql(
                db.dialect(),
                "@TABLE@",
                &[@ALL_COLUMNS@],
                records.len(),
            );
            let mut query = ::diesel::sql_query(sql).into_boxed::<::ekbatan::MultiBackend>();
            for record in records {
                query = query
@BINDS@;
            }
            return db.execute(query).await;
        }
        // A multi-row INSERT runs on each database's own connection: the multi-connection
        // can't write one.
        let rows: ::std::vec::Vec<_> = records.iter().map(@RECORD@::insert_values).collect();
        let insert = ::diesel::insert_into(@TABLE@::table).values(rows);
        db.with_connection(async move |connection| match connection {
            ::ekbatan::AnyConnection::Postgresql(connection) => Ok(insert.execute(connection).await?),
            ::ekbatan::AnyConnection::Mysql(connection) => Ok(insert.execute(connection).await?),
            ::ekbatan::AnyConnection::Mariadb(connection) => Ok(insert.execute(connection).await?),
            ::ekbatan::AnyConnection::Sqlite(_) => Err(::ekbatan::Error::Unexpected(
                "SQLite's INSERT is written as text".to_owned(),
            )),
        })
        .await
    }

    async fn insert_returning(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        use ::diesel_async::RunQueryDsl;
        let rows: ::std::vec::Vec<_> = records.iter().map(@RECORD@::insert_values).collect();
        let insert = ::diesel::insert_into(@TABLE@::table).values(rows);
        db.with_connection(async move |connection| match connection {
            ::ekbatan::AnyConnection::Postgresql(connection) => Ok(insert
                .returning(@RECORD@::as_select())
                .get_results::<@RECORD@>(connection)
                .await?),
            ::ekbatan::AnyConnection::Mariadb(connection) => Ok(insert
                .returning(@RECORD@::as_select())
                .get_results::<@RECORD@>(connection)
                .await?),
            ::ekbatan::AnyConnection::Mysql(_) => Err(::ekbatan::Error::Unexpected(
                "MySQL has no RETURNING; insert, then use the model as given".to_owned(),
            )),
            ::ekbatan::AnyConnection::Sqlite(_) => Err(::ekbatan::Error::Unexpected(
                "SQLite writes every value as bound; insert, then use the model as given"
                    .to_owned(),
            )),
        })
        .await
    }

    async fn update(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        record: &Self,
        id: ::uuid::Uuid,
        current_version: i64,
    ) -> ::core::result::Result<usize, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.execute(
            ::diesel::update(
                @TABLE@::table
                    .filter(@TABLE@::@ID@.eq(::ekbatan::DbUuid(id)))
                    .filter(@TABLE@::@VERSION@.eq(current_version)),
            )
            .set(record.__diesel_changes(current_version)),
        )
        .await
    }

    async fn update_returning(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        record: &Self,
        id: ::uuid::Uuid,
        current_version: i64,
    ) -> ::core::result::Result<::core::option::Option<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        use ::diesel_async::RunQueryDsl;
        let update = ::diesel::update(
            @TABLE@::table
                .filter(@TABLE@::@ID@.eq(::ekbatan::DbUuid(id)))
                .filter(@TABLE@::@VERSION@.eq(current_version)),
        )
        .set(record.__diesel_changes(current_version));
        db.with_connection(async move |connection| match connection {
            ::ekbatan::AnyConnection::Postgresql(connection) => Ok(update
                .returning(@RECORD@::as_select())
                .get_result::<@RECORD@>(connection)
                .await
                .optional()?),
            _ => Err(::ekbatan::Error::Unexpected(
                "only PostgreSQL's UPDATE has RETURNING".to_owned(),
            )),
        })
        .await
    }

    async fn update_all(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<usize, ::ekbatan::Error> {
        let sql = ::ekbatan::repository::update_all_sql(
            db.dialect(),
            "@TABLE@",
            &[@ALL_COLUMNS@],
            &[@CASTS@],
            records.len(),
            false,
        );
        let mut query = ::diesel::sql_query(sql).into_boxed::<::ekbatan::MultiBackend>();
        for record in records {
            query = query
@BINDS@;
        }
        db.execute(query).await
    }

    async fn update_all_returning(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel_async::RunQueryDsl;
        let sql = ::ekbatan::repository::update_all_sql(
            db.dialect(),
            "@TABLE@",
            &[@ALL_COLUMNS@],
            &[@CASTS@],
            records.len(),
            true,
        );
        let mut query = ::diesel::sql_query(sql).into_boxed::<::diesel::pg::Pg>();
        for record in records {
            query = query
@BINDS@;
        }
        db.with_connection(async move |connection| match connection {
            ::ekbatan::AnyConnection::Postgresql(connection) => {
                Ok(query.load::<@RECORD@>(connection).await?)
            }
            _ => Err(::ekbatan::Error::Unexpected(
                "only PostgreSQL's UPDATE has RETURNING".to_owned(),
            )),
        })
        .await
    }

    async fn find_by_id(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        id: ::uuid::Uuid,
    ) -> ::core::result::Result<::core::option::Option<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.get_optional(
            @TABLE@::table
                .filter(@TABLE@::@ID@.eq(::ekbatan::DbUuid(id)))
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .select(@RECORD@::as_select()),
        )
        .await
    }

    async fn find_by_ids(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        ids: ::std::vec::Vec<::uuid::Uuid>,
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        let ids: ::std::vec::Vec<::ekbatan::DbUuid> = ids.into_iter().map(::ekbatan::DbUuid).collect();
        db.load(
            @TABLE@::table
                .filter(@TABLE@::@ID@.eq_any(ids))
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .select(@RECORD@::as_select()),
        )
        .await
    }

    async fn exists_by_id(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        id: ::uuid::Uuid,
    ) -> ::core::result::Result<bool, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.get_result(::diesel::select(::diesel::dsl::exists(
            @TABLE@::table
                .filter(@TABLE@::@ID@.eq(::ekbatan::DbUuid(id)))
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED"))),
        )))
        .await
    }

    async fn find_all(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.load(
            @TABLE@::table
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .select(@RECORD@::as_select()),
        )
        .await
    }

    async fn count_all(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
    ) -> ::core::result::Result<i64, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.get_result(
            @TABLE@::table
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .count(),
        )
        .await
    }

    async fn find_where<P: ::ekbatan::Condition<Self::Table>>(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        condition: P,
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.load(
            @TABLE@::table
                .filter(condition)
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .select(@RECORD@::as_select()),
        )
        .await
    }

    async fn count_where<P: ::ekbatan::Condition<Self::Table>>(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        condition: P,
    ) -> ::core::result::Result<i64, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        db.get_result(
            @TABLE@::table
                .filter(condition)
                .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                .count(),
        )
        .await
    }

    async fn exists_where<P: ::ekbatan::Condition<Self::Table>>(
        db: &mut ::ekbatan::aio::AsyncDb<'_>,
        condition: P,
    ) -> ::core::result::Result<bool, ::ekbatan::Error> {
        use ::diesel::prelude::*;
        // `SELECT 1 ... LIMIT 1`: the answer of Java's `fetchExists`, stopping at the first row.
        let first = db
            .get_optional::<i32, _>(
                @TABLE@::table
                    .filter(condition)
                    .filter(@TABLE@::@STATE@.ne(::std::string::String::from("DELETED")))
                    .select(::diesel::dsl::sql::<::diesel::sql_types::Integer>("1"))
                    .limit(1),
            )
            .await?;
        Ok(first.is_some())
    }
}

"#;
