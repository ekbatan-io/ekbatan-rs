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
//! 1. starts a throwaway database in Docker (Testcontainers): PostgreSQL 17, MySQL 8.4 or
//!    MariaDB 11.8, or the image tag given;
//! 2. runs the migrations into it with ekbatan's `Migrator`, the same code an app runs;
//! 3. reads every table of the default schema from `information_schema` (ekbatan's own,
//!    `scheduled_tasks` and the migration history, are left out);
//! 4. maps each column to a Rust type (forced types first, as Java's `forcedTypes`);
//! 5. writes, per table, the sea-query `Iden` enum (jOOQ's table and fields), the `Table`
//!    impl when it has `id`, `version` and `state`, and the row struct (jOOQ's `Record`);
//! 6. and the Diesel schema (the move onto Diesel, docs/DIESEL-REWRITE.md): each table's
//!    `table!`, Diesel's derives on the row struct, and for a table with `id`, `version` and
//!    `state` its `DieselTable` impl, the ready-made methods' code for that table. A crate using
//!    the schema depends on `diesel`, `diesel-async` and `uuid`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ekbatan::migration::{MigrationLocation, Migrator};
use ekbatan::{DataSourceConfig, Dialect, Error};
use heck::{ToSnakeCase, ToUpperCamelCase};
use regex::Regex;
use sqlx::Connection;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

/// Tables that are ekbatan's or a tool's, never the app's.
const FRAMEWORK_TABLES: [&str; 3] = [
    "_sqlx_migrations",
    "scheduled_tasks",
    "flyway_schema_history",
];

/// A column's Rust type chosen by the project: Java's jOOQ `ForcedType`. Matches on
/// `table.column` (`include_expression`) and on the database type as `information_schema`
/// gives it, such as `char(36)` or `numeric` (`include_types`); both must match. The type must
/// read with sqlx and convert into a sea-query `Value`.
#[derive(Clone, Debug)]
pub struct ForcedType {
    pub rust_type: String,
    pub include_expression: Regex,
    pub include_types: Regex,
    /// The column's Diesel SQL type (`Text`, `BigInt`, ...), for the Diesel schema.
    pub sql_type: Option<String>,
}

impl ForcedType {
    pub fn new(rust_type: &str) -> Self {
        ForcedType {
            rust_type: rust_type.to_owned(),
            include_expression: Regex::new(".*").expect("a valid regex"),
            include_types: Regex::new(".*").expect("a valid regex"),
            sql_type: None,
        }
    }

    /// The column's Diesel SQL type, such as `Text` or `BigInt` (a name in `diesel::sql_types`,
    /// or a path): the Diesel schema needs it for a forced type.
    pub fn sql_type(mut self, sql_type: &str) -> Self {
        self.sql_type = Some(sql_type.to_owned());
        self
    }

    /// A regex for `table.column`, matched whole (case-insensitive).
    pub fn include_expression(mut self, regex: &str) -> Self {
        self.include_expression = whole(regex);
        self
    }

    /// A regex for the database type, matched whole (case-insensitive).
    pub fn include_types(mut self, regex: &str) -> Self {
        self.include_types = whole(regex);
        self
    }

    fn matches(&self, table: &str, column: &str, db_type: &str) -> bool {
        self.include_expression
            .is_match(&format!("{table}.{column}"))
            && self.include_types.is_match(db_type)
    }
}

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
    includes: Option<Regex>,
    excludes: Option<Regex>,
}

impl Schemagen {
    pub fn new(dialect: Dialect) -> Self {
        Schemagen {
            dialect,
            locations: Vec::new(),
            image_tag: None,
            forced_types: Vec::new(),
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

    pub fn forced_type(mut self, forced_type: ForcedType) -> Self {
        self.forced_types.push(forced_type);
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

    /// From `build.rs`: writes `$OUT_DIR/schema.rs` (for `ekbatan::include_schema!()`) and
    /// tells cargo to run again when a migration folder changes.
    pub fn write_for_build(&self) -> Result<PathBuf, Error> {
        for location in &self.locations {
            if let MigrationLocation::Dir(dir) = location {
                println!("cargo:rerun-if-changed={}", dir.display());
            }
        }
        let out_dir = std::env::var("OUT_DIR")
            .map_err(|_| Error::Config("OUT_DIR is not set: call this from build.rs".to_owned()))?;
        let path = Path::new(&out_dir).join("schema.rs");
        self.write_to(&path)?;
        Ok(path)
    }

    /// Writes the generated module to `path`.
    pub fn write_to(&self, path: &Path) -> Result<(), Error> {
        let code = self.generate()?;
        std::fs::write(path, code)
            .map_err(|e| Error::Config(format!("can't write {}: {e}", path.display())))
    }

    /// The generated module, as text. Blocks: it runs its own async runtime.
    pub fn generate(&self) -> Result<String, Error> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::Config(format!("can't start a runtime: {e}")))?
            .block_on(self.generate_async())
    }

    /// The generated module, as text.
    pub async fn generate_async(&self) -> Result<String, Error> {
        if self.locations.is_empty() {
            return Err(Error::Config(
                "schemagen needs a migration location".to_owned(),
            ));
        }
        let database = TestDatabase::start(self.dialect, self.image_tag.as_deref()).await?;
        Migrator::builder()
            .with_data_source(database.config())
            .locations(self.locations.clone())
            .migrate()
            .await?;
        let columns = database.columns().await?;
        let tables = self.tables(columns)?;
        Ok(render(self.dialect, &tables))
    }

    fn tables(&self, columns: Vec<ColumnRow>) -> Result<Vec<GenTable>, Error> {
        let mut tables: Vec<GenTable> = Vec::new();
        for row in columns {
            if FRAMEWORK_TABLES.contains(&row.table.as_str())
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
            let rust_type = self.rust_type(&row)?;
            let column = GenColumn {
                name: row.column.clone(),
                rust_type,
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
        Ok(tables)
    }

    /// The Rust type of a column: a forced type, Java's UUID-in-`CHAR(36)` rule, or the type
    /// table below.
    fn rust_type(&self, row: &ColumnRow) -> Result<RustType, Error> {
        if let Some(forced) = self
            .forced_types
            .iter()
            .find(|f| f.matches(&row.table, &row.column, &row.db_type))
        {
            return Ok(RustType::Custom(
                forced.rust_type.clone(),
                forced.sql_type.clone(),
            ));
        }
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
                "numeric" => RustType::Copy("::rust_decimal::Decimal"),
                "timestamp without time zone" => RustType::Copy("::chrono::NaiveDateTime"),
                "timestamp with time zone" => RustType::Copy("::chrono::DateTime<::chrono::Utc>"),
                "date" => RustType::Copy("::chrono::NaiveDate"),
                "time without time zone" => RustType::Copy("::chrono::NaiveTime"),
                "double precision" => RustType::Copy("f64"),
                "real" => RustType::Copy("f32"),
                "bytea" => RustType::Bytes,
                _ => return Err(unsupported(row)),
            },
            Dialect::MySql | Dialect::MariaDb => match base {
                // Java's MySQL build: CHAR(36) is a UUID on `id` and `*_id` columns only.
                "char" if db_type.starts_with("char(36)") && is_id_column(&row.column) => {
                    RustType::Uuid
                }
                "uuid" => RustType::Uuid,
                "bigint" if unsigned => RustType::Copy("u64"),
                "bigint" => RustType::Copy("i64"),
                "int" | "integer" if unsigned => RustType::Copy("u32"),
                "int" | "integer" => RustType::Copy("i32"),
                "smallint" if unsigned => RustType::Copy("u16"),
                "smallint" => RustType::Copy("i16"),
                "tinyint" if db_type.starts_with("tinyint(1)") => RustType::Copy("bool"),
                "tinyint" if unsigned => RustType::Copy("u8"),
                "tinyint" => RustType::Copy("i8"),
                "varchar" | "char" | "text" | "tinytext" | "mediumtext" | "longtext" | "enum" => {
                    RustType::Text
                }
                "decimal" => RustType::Copy("::rust_decimal::Decimal"),
                "datetime" | "timestamp" => RustType::Copy("::chrono::NaiveDateTime"),
                "date" => RustType::Copy("::chrono::NaiveDate"),
                "time" => RustType::Copy("::chrono::NaiveTime"),
                "double" => RustType::Copy("f64"),
                "float" => RustType::Copy("f32"),
                "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" => {
                    RustType::Bytes
                }
                _ => return Err(unsupported(row)),
            },
        };
        Ok(ty)
    }
}

fn is_id_column(column: &str) -> bool {
    let column = column.to_lowercase();
    column == "id" || column.ends_with("_id")
}

fn unsupported(row: &ColumnRow) -> Error {
    Error::Config(format!(
        "{}.{} has type {}, which schemagen has no Rust type for: add a ForcedType for it",
        row.table, row.column, row.db_type
    ))
}

/// One column as `information_schema` describes it.
struct ColumnRow {
    table: String,
    column: String,
    /// PostgreSQL's `data_type`; MySQL's and MariaDB's `column_type` (`char(36)`,
    /// `bigint(20) unsigned`, ...).
    db_type: String,
    nullable: bool,
}

#[derive(Clone, Debug)]
enum RustType {
    Uuid,
    Text,
    Bytes,
    Copy(&'static str),
    /// A forced type, and its Diesel SQL type if given.
    Custom(String, Option<String>),
}

impl RustType {
    fn name(&self) -> String {
        match self {
            RustType::Uuid => "::ekbatan::DbUuid".to_owned(),
            RustType::Text => "::std::string::String".to_owned(),
            RustType::Bytes => "::std::vec::Vec<u8>".to_owned(),
            RustType::Copy(name) => (*name).to_owned(),
            RustType::Custom(name, _) => name.clone(),
        }
    }

    /// The column's Diesel SQL type, without `Nullable`.
    fn sql_type(&self) -> Option<String> {
        Some(match self {
            RustType::Uuid => "DbUuidSql".to_owned(),
            RustType::Text => "Text".to_owned(),
            RustType::Bytes => "Binary".to_owned(),
            RustType::Copy(name) => match *name {
                "i64" => "BigInt",
                "i32" => "Integer",
                "i16" => "SmallInt",
                "i8" => "TinyInt",
                "u64" => "Unsigned<BigInt>",
                "u32" => "Unsigned<Integer>",
                "u16" => "Unsigned<SmallInt>",
                "u8" => "Unsigned<TinyInt>",
                "bool" => "Bool",
                "f64" => "Double",
                "f32" => "Float",
                "::rust_decimal::Decimal" => "Numeric",
                "::chrono::NaiveDateTime" => "Timestamp",
                "::chrono::DateTime<::chrono::Utc>" => "Timestamptz",
                "::chrono::NaiveDate" => "Date",
                "::chrono::NaiveTime" => "Time",
                _ => return None,
            }
            .to_owned(),
            RustType::Custom(_, sql_type) => return sql_type.clone(),
        })
    }

    fn is_decimal(&self) -> bool {
        matches!(self, RustType::Copy("::rust_decimal::Decimal"))
    }

    fn is_copy(&self) -> bool {
        matches!(self, RustType::Uuid | RustType::Copy(_))
    }

    /// The expression turning `self.<field>` into a sea-query `Value`.
    fn value(&self, field: &str, nullable: bool) -> String {
        match (self, nullable) {
            (RustType::Uuid, false) => format!("self.{field}.0.into()"),
            (RustType::Uuid, true) => format!("self.{field}.map(|v| v.0).into()"),
            (RustType::Copy(_), _) => format!("self.{field}.into()"),
            (RustType::Custom(..), _) => format!("self.{field}.clone().into()"),
            _ => format!("self.{field}.clone().into()"),
        }
    }
}

struct GenColumn {
    name: String,
    rust_type: RustType,
    nullable: bool,
}

struct GenTable {
    name: String,
    columns: Vec<GenColumn>,
}

impl GenTable {
    /// Every column has a Diesel SQL type (a forced type without one has none).
    fn diesel_ready(&self) -> bool {
        self.columns
            .iter()
            .all(|c| c.rust_type.sql_type().is_some())
    }

    fn has(&self, column: &str) -> bool {
        self.columns.iter().any(|c| c.name == column)
    }
}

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
        } else if name == "DbUuidSql" {
            out.push_str("::ekbatan::DbUuidSql");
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
    /// In the `table!` (short names).
    sql: String,
    /// Outside it (full paths).
    sql_path: String,
    /// The Rust type a write binds: a DECIMAL as `DbDecimal`.
    bound: String,
    /// What a `RETURNING` reads it as (a DECIMAL as `DbDecimal`).
    returned: String,
    decimal: bool,
    nullable: bool,
    copy: bool,
}

impl DieselColumn {
    fn new(column: &GenColumn) -> Self {
        let sql = column
            .rust_type
            .sql_type()
            .expect("checked by diesel_ready");
        let sql = if column.nullable {
            format!("Nullable<{sql}>")
        } else {
            sql
        };
        let decimal = column.rust_type.is_decimal();
        let base = if decimal {
            "::ekbatan::DbDecimal".to_owned()
        } else {
            column.rust_type.name()
        };
        let bound = if column.nullable {
            format!("::core::option::Option<{base}>")
        } else {
            base
        };
        DieselColumn {
            field: field_name(&column.name),
            sql_path: sql_path(&sql),
            sql,
            returned: bound.clone(),
            bound,
            decimal,
            nullable: column.nullable,
            copy: column.rust_type.is_copy(),
        }
    }

    /// The value a write binds, from `owner` (`self` or `record`).
    fn value(&self, owner: &str) -> String {
        let field = format!("{owner}.{}", self.field);
        match (self.decimal, self.nullable, self.copy) {
            (true, false, _) => format!("::ekbatan::DbDecimal({field})"),
            (true, true, _) => format!("{field}.map(::ekbatan::DbDecimal)"),
            (false, _, true) => field,
            (false, _, false) => format!("{field}.clone()"),
        }
    }

    /// The record's field, from the `index`th value of a `RETURNING` row.
    fn field_from_returned(&self, index: usize) -> String {
        match (self.decimal, self.nullable) {
            (true, false) => format!("row.{index}.0"),
            (true, true) => format!("row.{index}.map(|decimal| decimal.0)"),
            _ => format!("row.{index}"),
        }
    }
}

const KEYWORDS: [&str; 38] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while", "gen",
];

fn field_name(column: &str) -> String {
    let name = column.to_snake_case();
    if KEYWORDS.contains(&name.as_str()) {
        format!("r#{name}")
    } else {
        name
    }
}

fn variant_name(column: &str) -> String {
    let name = column.to_upper_camel_case();
    if name == "Table" {
        "TableColumn".to_owned()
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
    let enum_name = table.name.to_upper_camel_case();
    let record = format!("{enum_name}Record");
    let variants: Vec<(String, &GenColumn)> = table
        .columns
        .iter()
        .map(|c| (variant_name(&c.name), c))
        .collect();
    let _ = writeln!(
        out,
        "/// The `{}` table and its columns, for building SQL: jOOQ's table and fields.",
        table.name
    );
    let _ = writeln!(
        out,
        "#[derive(::sea_query::Iden, Clone, Copy, Debug, PartialEq, Eq)]"
    );
    let _ = writeln!(out, "pub enum {enum_name} {{");
    let _ = writeln!(out, "    #[iden = \"{}\"]\n    Table,", table.name);
    for (variant, column) in &variants {
        let _ = writeln!(out, "    #[iden = \"{}\"]\n    {variant},", column.name);
    }
    let _ = writeln!(out, "}}\n");

    let has = |name: &str| variants.iter().find(|(_, c)| c.name == name);
    if let (Some(id), Some(version), Some(state)) = (has("id"), has("version"), has("state")) {
        let _ = writeln!(out, "impl ::ekbatan::Table for {enum_name} {{");
        let _ = writeln!(out, "    const TABLE: Self = {enum_name}::Table;");
        let _ = writeln!(out, "    const ID: Self = {enum_name}::{};", id.0);
        let _ = writeln!(out, "    const VERSION: Self = {enum_name}::{};", version.0);
        let _ = writeln!(out, "    const STATE: Self = {enum_name}::{};", state.0);
        let _ = writeln!(out, "    const COLUMNS: &'static [Self] = &[");
        for (variant, _) in &variants {
            let _ = writeln!(out, "        {enum_name}::{variant},");
        }
        let _ = writeln!(out, "    ];\n}}\n");
    }

    let _ = writeln!(out, "/// One `{}` row: jOOQ's record.", table.name);
    if table.diesel_ready() {
        let _ = writeln!(
            out,
            "#[derive(\n    Clone,\n    Debug,\n    PartialEq,\n    ::sqlx::FromRow,\n    ::diesel::prelude::Queryable,\n    \
             ::diesel::prelude::Selectable,\n    ::diesel::prelude::QueryableByName,\n)]"
        );
        let _ = writeln!(out, "#[diesel(table_name = {})]", table.name);
    } else {
        let _ = writeln!(out, "#[derive(Clone, Debug, PartialEq, ::sqlx::FromRow)]");
    }
    let _ = writeln!(out, "pub struct {record} {{");
    for column in &table.columns {
        let field = field_name(&column.name);
        if field.trim_start_matches("r#") != column.name {
            let _ = writeln!(out, "    #[sqlx(rename = \"{}\")]", column.name);
        }
        let ty = column.rust_type.name();
        let ty = if column.nullable {
            format!("::core::option::Option<{ty}>")
        } else {
            ty
        };
        let _ = writeln!(out, "    pub {field}: {ty},");
    }
    let _ = writeln!(out, "}}\n");

    if has("id").is_some() && has("version").is_some() && has("state").is_some() {
        let _ = writeln!(out, "impl ::ekbatan::TableRecord for {record} {{");
        let _ = writeln!(out, "    type Table = {enum_name};\n");
        let _ = writeln!(
            out,
            "    fn values(&self) -> ::std::vec::Vec<({enum_name}, ::sea_query::Value)> {{"
        );
        let _ = writeln!(out, "        ::std::vec![");
        for (variant, column) in &variants {
            let field = field_name(&column.name);
            let value = column.rust_type.value(&field, column.nullable);
            let _ = writeln!(out, "            ({enum_name}::{variant}, {value}),");
        }
        let _ = writeln!(out, "        ]\n    }}\n}}\n");
    }
}

/// The throwaway database, in a container that stops when this is dropped.
struct TestDatabase {
    dialect: Dialect,
    url: String,
    username: &'static str,
    password: Option<&'static str>,
    _postgres: Option<ContainerAsync<Postgres>>,
    _mysql: Option<ContainerAsync<Mysql>>,
    _mariadb: Option<ContainerAsync<Mariadb>>,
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
        }
        Ok(database)
    }

    fn config(&self) -> DataSourceConfig {
        DataSourceConfig {
            username: Some(self.username.to_owned()),
            password: self.password.map(str::to_owned),
            ..DataSourceConfig::new(self.dialect, self.url.clone(), 1)
        }
    }

    fn login_url(&self) -> String {
        let login = match self.password {
            Some(password) => format!("{}:{password}@", self.username),
            None => format!("{}@", self.username),
        };
        self.url.replacen("://", &format!("://{login}"), 1)
    }

    /// Every column of every base table in the default schema, in table and column order.
    async fn columns(&self) -> Result<Vec<ColumnRow>, Error> {
        let rows: Vec<(String, String, String, String)> = match self.dialect {
            Dialect::Postgres => {
                let mut connection = sqlx::PgConnection::connect(&self.login_url()).await?;
                sqlx::query_as(
                    "SELECT c.table_name::text, c.column_name::text, c.data_type::text, \
                     c.is_nullable::text \
                     FROM information_schema.columns c \
                     JOIN information_schema.tables t \
                       ON t.table_schema = c.table_schema AND t.table_name = c.table_name \
                     WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE' \
                     ORDER BY c.table_name, c.ordinal_position",
                )
                .fetch_all(&mut connection)
                .await?
            }
            Dialect::MySql | Dialect::MariaDb => {
                let mut connection = sqlx::MySqlConnection::connect(&self.login_url()).await?;
                sqlx::query_as(
                    "SELECT CAST(c.TABLE_NAME AS CHAR), CAST(c.COLUMN_NAME AS CHAR), \
                     CAST(c.COLUMN_TYPE AS CHAR), CAST(c.IS_NULLABLE AS CHAR) \
                     FROM information_schema.COLUMNS c \
                     JOIN information_schema.TABLES t \
                       ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
                     WHERE c.TABLE_SCHEMA = DATABASE() AND t.TABLE_TYPE = 'BASE TABLE' \
                     ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION",
                )
                .fetch_all(&mut connection)
                .await?
            }
        };
        Ok(rows
            .into_iter()
            .map(|(table, column, db_type, nullable)| ColumnRow {
                table,
                column,
                db_type,
                nullable: nullable == "YES",
            })
            .collect())
    }
}

/// The Diesel schema of one table: its `table!`, and for a table with `id`, `version` and `state`
/// the `DieselTable` impl (the ready-made methods' code for this table).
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
    if columns.iter().any(|(c, _)| c.sql.contains("DbUuidSql")) {
        let _ = writeln!(out, "    use ::ekbatan::DbUuidSql;");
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

    if !(table.has("id") && table.has("version") && table.has("state")) {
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

    let returned_types: Vec<&str> = columns.iter().map(|(c, _)| c.returned.as_str()).collect();
    let column_list: Vec<String> = columns
        .iter()
        .map(|(c, _)| format!("{module}::{}", c.field))
        .collect();
    let from_returned: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(i, (c, _))| format!("            {}: {},", c.field, c.field_from_returned(i)))
        .collect();
    let value_types: Vec<String> = columns
        .iter()
        .map(|(c, _)| {
            format!(
                "        ::diesel::dsl::Eq<{module}::{}, {}>,",
                c.field, c.bound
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
            c.field, c.bound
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

    let code = DIESEL_TABLE_TEMPLATE
        .replace("@RECORD@", &record)
        .replace("@TABLE@", module)
        .replace("@ID@", &id.field)
        .replace("@VERSION@", &version.field)
        .replace("@STATE@", &state.field)
        .replace("@RETURNED_TYPES@", &returned_types.join(", "))
        .replace("@COLUMN_TYPES@", &column_list.join(", "))
        .replace("@COLUMNS@", &column_list.join(", "))
        .replace("@FROM_RETURNED@", &from_returned.join("\n"))
        .replace("@VALUE_TYPES@", &value_types.join("\n"))
        .replace("@VALUES@", &values.join("\n"))
        .replace("@CHANGE_TYPES@", &change_types.join("\n"))
        .replace("@CHANGES@", &changes.join("\n"))
        .replace("@ALL_COLUMNS@", &all_columns.join(", "))
        .replace("@BINDS@", &binds.join("\n"));
    out.push_str(&code);
}

/// The `DieselTable` impl of one table. Its shape was settled on a hand-written impl first
/// (EKB-0041); wallet-example's `diesel_repository.rs` test drives every method of it.
const DIESEL_TABLE_TEMPLATE: &str = r#"#[allow(clippy::type_complexity)]
impl @RECORD@ {
    /// Every column, in a `RETURNING`'s order.
    #[doc(hidden)]
    pub fn __diesel_columns() -> (@COLUMN_TYPES@) {
        (@COLUMNS@)
    }

    /// A `RETURNING` row as the record (DECIMALs come back as `DbDecimal`).
    #[doc(hidden)]
    pub fn __diesel_from_returned(row: (@RETURNED_TYPES@)) -> Self {
        @RECORD@ {
@FROM_RETURNED@
        }
    }

    /// Every column's value, for an INSERT (DECIMALs bound as `DbDecimal`).
    #[doc(hidden)]
    pub fn __diesel_values(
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

#[allow(clippy::type_complexity)]
impl ::ekbatan::DieselTable for @RECORD@ {
    const TABLE: &'static str = "@TABLE@";
    type Table = @TABLE@::table;

    async fn insert(
        db: &mut ::ekbatan::aio::DieselDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<usize, ::ekbatan::Error> {
        use ::diesel_async::RunQueryDsl;
        // A multi-row INSERT runs on each database's own connection: the multi-connection
        // can't write one.
        let rows: ::std::vec::Vec<_> = records.iter().map(@RECORD@::__diesel_values).collect();
        let insert = ::diesel::insert_into(@TABLE@::table).values(rows);
        db.with_connection(async move |connection| match connection {
            ::ekbatan::AnyConnection::Postgresql(connection) => Ok(insert.execute(connection).await?),
            ::ekbatan::AnyConnection::Mysql(connection) => Ok(insert.execute(connection).await?),
            ::ekbatan::AnyConnection::Mariadb(connection) => Ok(insert.execute(connection).await?),
        })
        .await
    }

    async fn insert_returning(
        db: &mut ::ekbatan::aio::DieselDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel_async::RunQueryDsl;
        let rows: ::std::vec::Vec<_> = records.iter().map(@RECORD@::__diesel_values).collect();
        let insert = ::diesel::insert_into(@TABLE@::table).values(rows);
        let returned: ::std::vec::Vec<(@RETURNED_TYPES@)> = db
            .with_connection(async move |connection| match connection {
                ::ekbatan::AnyConnection::Postgresql(connection) => Ok(insert
                    .returning(@RECORD@::__diesel_columns())
                    .get_results(connection)
                    .await?),
                ::ekbatan::AnyConnection::Mariadb(connection) => Ok(insert
                    .returning(@RECORD@::__diesel_columns())
                    .get_results(connection)
                    .await?),
                ::ekbatan::AnyConnection::Mysql(_) => Err(::ekbatan::Error::Unexpected(
                    "MySQL has no RETURNING; insert, then use the model as given".to_owned(),
                )),
            })
            .await?;
        Ok(returned.into_iter().map(@RECORD@::__diesel_from_returned).collect())
    }

    async fn update(
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
                .returning(@RECORD@::__diesel_columns())
                .get_result::<(@RETURNED_TYPES@)>(connection)
                .await
                .optional()?
                .map(@RECORD@::__diesel_from_returned)),
            _ => Err(::ekbatan::Error::Unexpected(
                "only PostgreSQL's UPDATE has RETURNING".to_owned(),
            )),
        })
        .await
    }

    async fn update_all(
        db: &mut ::ekbatan::aio::DieselDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<usize, ::ekbatan::Error> {
        let sql = ::ekbatan::repository::update_all_sql(
            db.dialect(),
            "@TABLE@",
            &[@ALL_COLUMNS@],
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
        records: &[Self],
    ) -> ::core::result::Result<::std::vec::Vec<Self>, ::ekbatan::Error> {
        use ::diesel_async::RunQueryDsl;
        let sql = ::ekbatan::repository::update_all_sql(
            db.dialect(),
            "@TABLE@",
            &[@ALL_COLUMNS@],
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
        db: &mut ::ekbatan::aio::DieselDb<'_>,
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
