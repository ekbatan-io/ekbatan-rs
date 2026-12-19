//! Forced types: Java's jOOQ `forcedTypes`, Python's `forced-types`. A forced type picks columns,
//! by name and by type, and says what they become instead of their default mapping.

use std::fmt;

use ekbatan::{Dialect, Error};
use regex::Regex;

/// A shortcut for what a column becomes: Python's forced type `name` (`Instant`,
/// `LocalDateTime`, `json_column`, `uuid_column`, `Text`). Each fits some columns only; a forced
/// type of yours that gives one to another column stops the build, naming both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A moment, `ekbatan::Instant` (`chrono::DateTime<Utc>`). On a zone-less `TIMESTAMP` or
    /// `DATETIME` it says the digits are UTC, which they stay: nothing is shifted. On a
    /// `TIMESTAMPTZ` it is the moment PostgreSQL keeps.
    Instant,
    /// A wall-clock date and time, `chrono::NaiveDateTime`, on a zone-less `TIMESTAMP` or
    /// `DATETIME`.
    LocalDateTime,
    /// Parsed JSON, `serde_json::Value` (as `ekbatan::serde_json`), on a `JSON` or `JSONB`
    /// column; on MySQL, MariaDB and SQLite on a text column too.
    Json,
    /// A UUID, `ekbatan::DbUuid`, on a `UUID` column; on MySQL, MariaDB and SQLite on a text
    /// column (`CHAR(36)`) too.
    Uuid,
    /// Text, `String`, on a text column; on MySQL, MariaDB and SQLite on a `UUID` or `JSON`
    /// column too, which they keep as text.
    Text,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Kind::{self:?}")
    }
}

/// Which columns a forced type takes by whether they allow `NULL`: jOOQ's and Python's
/// `nullability`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Nullability {
    /// Every column (the default).
    #[default]
    All,
    /// Columns that allow `NULL`.
    Null,
    /// Columns declared `NOT NULL`.
    NotNull,
}

/// What a forced type turns its columns into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A type of yours, with its Diesel SQL type (or none: the table gets its struct only).
    Type(String),
    Kind(Kind),
    /// Your type, made from the column's own value with `TryFrom` and turned back with `Into`.
    Converter(String),
}

/// A rule giving some columns a Rust type of the project's choosing: Java's jOOQ `ForcedType`,
/// Python's `[[tool.ekbatan.schemagen.forced-types]]`.
///
/// What the columns become, one of:
///
/// - [`ForcedType::kind`]: a shortcut, such as [`Kind::Instant`] or [`Kind::Json`];
/// - [`ForcedType::converter`]: your type, made from the column's own value with `TryFrom` and
///   written back with `Into`; the column keeps its SQL type;
/// - [`ForcedType::new`] with [`ForcedType::sql_type`]: your type with its own Diesel SQL type,
///   which reads and writes it itself.
///
/// Which columns: regular expressions matching the whole text. `include_expression` is tried
/// against the column's name as `column`, `table.column` and `schema.table.column`, and case
/// matters; `include_types` against every spelling of its type (see the reference), and case
/// does not. `exclude_expression` and `exclude_types` take columns back out; `nullability`
/// keeps to columns that allow `NULL`, or to those that don't. At least one include is needed.
/// The first forced type that takes a column wins, yours before Ekbatan's built-in ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForcedType {
    pub(crate) target: Target,
    pub(crate) sql_type: Option<String>,
    pub(crate) include_expression: Option<String>,
    pub(crate) include_types: Option<String>,
    pub(crate) exclude_expression: Option<String>,
    pub(crate) exclude_types: Option<String>,
    pub(crate) nullability: Nullability,
    pub(crate) ignore_unused: bool,
    /// The built-ins' databases: the forced type takes no column of another. Empty: every one.
    pub(crate) dialects: Vec<Dialect>,
}

impl ForcedType {
    fn with(target: Target) -> Self {
        ForcedType {
            target,
            sql_type: None,
            include_expression: None,
            include_types: None,
            exclude_expression: None,
            exclude_types: None,
            nullability: Nullability::All,
            ignore_unused: false,
            dialects: Vec::new(),
        }
    }

    /// Your type, such as `crate::money::Cents`, which reads and writes itself: give its Diesel
    /// SQL type with [`ForcedType::sql_type`] (jOOQ's `userType` with a `binding`). Without
    /// one, the table gets its struct only, with no Diesel code.
    pub fn new(rust_type: &str) -> Self {
        ForcedType::with(Target::Type(rust_type.to_owned()))
    }

    /// A shortcut schemagen knows: Python's forced type `name`.
    pub fn kind(kind: Kind) -> Self {
        ForcedType::with(Target::Kind(kind))
    }

    /// Your type, such as `crate::money::Money`, made from the value the column has without this
    /// forced type: jOOQ's `converter`, Python's `from_db` and `to_db`. That value is the one
    /// the next forced type that takes the column gives (a built-in one too), else the default
    /// mapping's. Reading needs `TryFrom<that type>` for yours (a `From` gives one); writing
    /// needs `Into<that type>` (a `From` the other way gives one). The column keeps its SQL
    /// type, and `NULL` never reaches your code: a nullable column is an `Option` of yours.
    pub fn converter(rust_type: &str) -> Self {
        ForcedType::with(Target::Converter(rust_type.to_owned()))
    }

    /// The Diesel SQL type of a type of yours ([`ForcedType::new`]): a name in
    /// `diesel::sql_types` (`Text`, `BigInt`, ...) or a path.
    pub fn sql_type(mut self, sql_type: &str) -> Self {
        self.sql_type = Some(sql_type.to_owned());
        self
    }

    /// A regex for the column's name, tried as `column`, `table.column` and
    /// `schema.table.column`, matched whole. Case matters.
    pub fn include_expression(mut self, regex: &str) -> Self {
        self.include_expression = Some(regex.to_owned());
        self
    }

    /// A regex for the column's type, tried in each spelling, matched whole. Case doesn't
    /// matter.
    pub fn include_types(mut self, regex: &str) -> Self {
        self.include_types = Some(regex.to_owned());
        self
    }

    /// Columns whose name matches are left out, as `include_expression` matches.
    pub fn exclude_expression(mut self, regex: &str) -> Self {
        self.exclude_expression = Some(regex.to_owned());
        self
    }

    /// Columns whose type matches are left out, as `include_types` matches.
    pub fn exclude_types(mut self, regex: &str) -> Self {
        self.exclude_types = Some(regex.to_owned());
        self
    }

    /// Only columns that allow `NULL`, or only those that don't.
    pub fn nullability(mut self, nullability: Nullability) -> Self {
        self.nullability = nullability;
        self
    }

    /// No warning if this forced type takes no column (jOOQ's `ignoreUnused`): for a rule meant
    /// for another database, or for tables still to come.
    pub fn ignore_unused(mut self) -> Self {
        self.ignore_unused = true;
        self
    }

    fn only(mut self, dialects: &[Dialect]) -> Self {
        self.dialects = dialects.to_vec();
        self
    }

    /// How a message names what it becomes: `converter crate::Money`, `Kind::Instant`.
    fn what(&self) -> String {
        match (&self.target, &self.sql_type) {
            (Target::Type(rust_type), Some(sql_type)) => {
                format!("{rust_type}, sql_type {sql_type}")
            }
            (Target::Type(rust_type), None) => rust_type.clone(),
            (Target::Kind(kind), _) => kind.to_string(),
            (Target::Converter(rust_type), _) => format!("converter {rust_type}"),
        }
    }
}

/// Ekbatan's own forced types, tried after the project's: what each Java example's build
/// script forces, and Rust's `CHAR(36)` ids. Turned off with `default_forced_types(false)`.
/// Each takes only the columns its kind fits: a type that merely spells like a timestamp is
/// left alone, not refused.
pub(crate) fn built_ins() -> Vec<ForcedType> {
    use Dialect::{MariaDb, MySql, Postgres, Sqlite};
    vec![
        // Java's `Instant` + `InstantConverter`; Python's `Instant`.
        ForcedType::kind(Kind::Instant).include_types("TIMESTAMP|DATETIME"),
        // Java and Python say `OffsetDateTime`; PostgreSQL keeps the moment only.
        ForcedType::kind(Kind::Instant).include_types("TIMESTAMPTZ"),
        // Java's `ObjectNode` + `JSONBObjectNodeConverter`; Python's `json_column()`.
        ForcedType::kind(Kind::Json)
            .include_types("JSONB")
            .only(&[Postgres]),
        ForcedType::kind(Kind::Json)
            .include_types("JSON")
            .only(&[MySql, MariaDb, Sqlite]),
        // Java's MySQL builds' `UuidStringConverter`; Rust's own default before it was a rule.
        ForcedType::kind(Kind::Uuid)
            .include_types(r"CHAR\(36\)")
            .include_expression(r"(?i:.*\.id|.*_id)")
            .only(&[MySql, MariaDb, Sqlite]),
    ]
}

/// A forced type, checked and with its patterns built.
#[derive(Debug)]
pub(crate) struct Rule {
    pub(crate) forced: ForcedType,
    /// Its place among the project's (1, 2, ...); `None` for a built-in one.
    pub(crate) position: Option<usize>,
    include_expression: Option<Regex>,
    include_types: Option<Regex>,
    exclude_expression: Option<Regex>,
    exclude_types: Option<Regex>,
}

/// A column as the patterns see it.
pub(crate) struct Candidate<'a> {
    pub(crate) dialect: Dialect,
    /// `column`, `table.column`, `schema.table.column`.
    pub(crate) names: &'a [String],
    /// Every spelling of its type ([`spellings`]).
    pub(crate) types: &'a [String],
    pub(crate) nullable: bool,
}

impl Rule {
    /// The forced type checked before any database starts: a mistake stops the build naming it.
    pub(crate) fn new(forced: &ForcedType, position: Option<usize>) -> Result<Rule, Error> {
        let name = label(forced, position);
        let refuse = |why: String| Error::Config(format!("{name} {why}"));
        let rust_type = match &forced.target {
            Target::Type(rust_type) | Target::Converter(rust_type) => Some(rust_type),
            Target::Kind(_) => None,
        };
        if let Some(rust_type) = rust_type {
            check_type(rust_type).map_err(|why| refuse(format!("has a type that {why}")))?;
        }
        match (&forced.target, &forced.sql_type) {
            (Target::Type(_), Some(sql_type)) => {
                check_type(sql_type).map_err(|why| refuse(format!("has a sql_type that {why}")))?
            }
            (Target::Type(_), None) => {}
            (Target::Kind(_), Some(_)) => {
                return Err(refuse(
                    "has a sql_type: a kind brings its own; sql_type goes with ForcedType::new"
                        .to_owned(),
                ));
            }
            (Target::Converter(_), Some(_)) => {
                return Err(refuse(
                    "has a sql_type: a converter keeps the column's own; sql_type goes with \
                     ForcedType::new"
                        .to_owned(),
                ));
            }
            (_, None) => {}
        }
        let pattern = |label: &str, pattern: &Option<String>, ignore_case: bool| {
            let Some(pattern) = pattern else {
                return Ok(None);
            };
            if pattern.trim().is_empty() {
                // An empty pattern takes no column at all, silently: no pattern is no pattern.
                return Err(refuse(format!(
                    "has an empty {label}: leave it out, or give it a pattern"
                )));
            }
            let flags = if ignore_case { "(?i)" } else { "" };
            Regex::new(&format!("{flags}^(?:{pattern})$"))
                .map(Some)
                .map_err(|e| refuse(format!("has a bad {label} {pattern:?}: {e}")))
        };
        let rule = Rule {
            include_expression: pattern("include_expression", &forced.include_expression, false)?,
            include_types: pattern("include_types", &forced.include_types, true)?,
            exclude_expression: pattern("exclude_expression", &forced.exclude_expression, false)?,
            exclude_types: pattern("exclude_types", &forced.exclude_types, true)?,
            forced: forced.clone(),
            position,
        };
        if rule.include_expression.is_none() && rule.include_types.is_none() {
            return Err(refuse(
                "has no include_expression nor include_types: it would take every column"
                    .to_owned(),
            ));
        }
        Ok(rule)
    }

    /// How a message names it.
    pub(crate) fn name(&self) -> String {
        label(&self.forced, self.position)
    }

    /// Whether it takes this column, before its kind is asked whether it fits.
    pub(crate) fn takes(&self, column: &Candidate<'_>) -> bool {
        if !self.forced.dialects.is_empty() && !self.forced.dialects.contains(&column.dialect) {
            return false;
        }
        match self.forced.nullability {
            Nullability::Null if !column.nullable => return false,
            Nullability::NotNull if column.nullable => return false,
            _ => {}
        }
        let any = |pattern: &Regex, texts: &[String]| texts.iter().any(|t| pattern.is_match(t));
        if let Some(pattern) = &self.include_expression
            && !any(pattern, column.names)
        {
            return false;
        }
        if let Some(pattern) = &self.include_types
            && !any(pattern, column.types)
        {
            return false;
        }
        if let Some(pattern) = &self.exclude_expression
            && any(pattern, column.names)
        {
            return false;
        }
        !self
            .exclude_types
            .as_ref()
            .is_some_and(|pattern| any(pattern, column.types))
    }
}

/// How a message names a forced type: `the forced type 2 (converter crate::Money)`, `the
/// built-in forced type (Kind::Instant)`.
fn label(forced: &ForcedType, position: Option<usize>) -> String {
    match position {
        Some(n) => format!("the forced type {n} ({})", forced.what()),
        None => format!("the built-in forced type ({})", forced.what()),
    }
}

/// A Rust type as the generated file will hold it: something that can't break the file out of
/// its place in a field's type.
fn check_type(rust_type: &str) -> Result<(), &'static str> {
    if rust_type.trim().is_empty() {
        return Err("is empty");
    }
    let fits = rust_type
        .chars()
        .all(|c| c.is_alphanumeric() || " _:<>,&'[]()".contains(c));
    if !fits {
        return Err("is not a Rust type (a path such as crate::money::Money)");
    }
    Ok(())
}

/// Every spelling of a column's type an `include_types` pattern may be written against, as
/// Python's schemagen offers them: the database's own (`character varying(36)`, `tinyint(1)`,
/// `bigint(20) unsigned`, `DECIMAL_TEXT(19,4)`), each with and without its arguments, with
/// `(p,s)` and `(p, s)` as jOOQ offers both, and the short names people write: `TIMESTAMP` for
/// `timestamp without time zone`, `TIMESTAMPTZ` for the zoned one, `TIMETZ`, `VARCHAR`,
/// `CHAR`. Where SQLAlchemy names MySQL's, MariaDB's and SQLite's types otherwise, its name too:
/// `INTEGER` for `INT`, `BOOLEAN` for `BOOL`; and `JSON` for MariaDB's JSON, which it keeps as
/// `LONGTEXT`. Upper case; matching ignores case anyway.
pub(crate) fn spellings(dialect: Dialect, spelled: &str, json: bool) -> Vec<String> {
    let mut texts = vec![spelled.to_owned()];
    if json {
        texts.push("JSON".to_owned());
    }
    let mut forms: Vec<String> = Vec::new();
    let add = |forms: &mut Vec<String>, form: String| {
        let form = form.trim().to_owned();
        if !form.is_empty() && !forms.contains(&form) {
            forms.push(form);
        }
    };
    let comma = Regex::new(r"\s*,\s*").expect("a valid regex");
    let arguments = Regex::new(r"\s*\([^)]*\)").expect("a valid regex");
    for text in texts {
        let upper = text
            .to_uppercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let tight = comma.replace_all(&upper, ",").into_owned();
        let spaced = tight.replace(',', ", ");
        let bare = arguments.replace_all(&upper, "").into_owned();
        for form in [upper, tight, spaced, bare] {
            add(&mut forms, form);
        }
    }
    for form in forms.clone() {
        if let Some(short) = form.strip_suffix(" WITHOUT TIME ZONE") {
            add(&mut forms, short.to_owned());
        }
        if form.ends_with(" WITH TIME ZONE") {
            add(
                &mut forms,
                form.replace("TIMESTAMP WITH TIME ZONE", "TIMESTAMPTZ")
                    .replace("TIME WITH TIME ZONE", "TIMETZ"),
            );
        }
        if let Some(rest) = form.strip_prefix("CHARACTER VARYING") {
            add(&mut forms, format!("VARCHAR{rest}"));
        } else if let Some(rest) = form.strip_prefix("CHARACTER") {
            add(&mut forms, format!("CHAR{rest}"));
        }
        if dialect != Dialect::Postgres {
            if let Some(rest) = form.strip_prefix("INT")
                && (rest.is_empty() || rest.starts_with('(') || rest.starts_with(' '))
            {
                add(&mut forms, format!("INTEGER{rest}"));
            }
            if form == "BOOL" {
                add(&mut forms, "BOOLEAN".to_owned());
            }
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column<'a>(names: &'a [String], types: &'a [String], nullable: bool) -> Candidate<'a> {
        Candidate {
            dialect: Dialect::Postgres,
            names,
            types,
            nullable,
        }
    }

    fn names(table: &str, column: &str) -> Vec<String> {
        vec![
            column.to_owned(),
            format!("{table}.{column}"),
            format!("public.{table}.{column}"),
        ]
    }

    fn takes(forced: ForcedType, column_name: &str, types: &[&str], nullable: bool) -> bool {
        let rule = Rule::new(&forced, Some(1)).unwrap();
        let names = names("wallets", column_name);
        let types: Vec<String> = types.iter().map(|t| (*t).to_owned()).collect();
        rule.takes(&column(&names, &types, nullable))
    }

    fn refusal(forced: ForcedType) -> String {
        Rule::new(&forced, Some(2)).unwrap_err().to_string()
    }

    // Python's test_an_expression_matches_the_column_or_table_dot_column_whole: Java's
    // `.*\.id|.*_id` works unchanged, and nothing that merely contains the text.
    #[test]
    fn an_expression_matches_the_column_or_table_dot_column_whole() {
        let uuid = || ForcedType::kind(Kind::Uuid).include_expression(r".*\.id|.*_id");
        assert!(takes(uuid(), "id", &["CHAR(36)"], false));
        assert!(takes(uuid(), "owner_id", &["CHAR(36)"], false));
        assert!(!takes(uuid(), "identity", &["CHAR(36)"], false));
        assert!(!takes(uuid(), "id_card", &["CHAR(36)"], false));
    }

    // jOOQ's partially qualified names: `column`, `table.column`, `schema.table.column`.
    #[test]
    fn an_expression_is_tried_as_column_table_column_and_schema_table_column() {
        let by = |pattern: &str| ForcedType::kind(Kind::Text).include_expression(pattern);
        assert!(takes(by("note"), "note", &["TEXT"], true));
        assert!(takes(by(r"wallets\.note"), "note", &["TEXT"], true));
        assert!(takes(by(r"public\.wallets\.note"), "note", &["TEXT"], true));
        assert!(!takes(by(r"other\.note"), "note", &["TEXT"], true));
        assert!(!takes(by("not"), "note", &["TEXT"], true));
    }

    // jOOQ and Python: an expression's case matters; a type's doesn't (Python).
    #[test]
    fn an_expression_minds_case_and_a_type_does_not() {
        let by_name = ForcedType::kind(Kind::Text).include_expression("NOTE");
        assert!(!takes(by_name, "note", &["TEXT"], true));
        let by_type = ForcedType::kind(Kind::Text).include_types("text");
        assert!(takes(by_type, "note", &["TEXT"], true));
    }

    // Python's test_types_match_whole_and_ignore_case.
    #[test]
    fn types_match_whole_and_ignore_case() {
        let forced = || ForcedType::kind(Kind::Uuid).include_types(r"CHAR\(36\)");
        assert!(takes(forced(), "id", &["char(36)"], false));
        assert!(!takes(forced(), "id", &["VARCHAR(36)", "VARCHAR"], false));
    }

    // Python's test_both_includes_must_match_and_an_exclude_takes_a_column_back.
    #[test]
    fn both_includes_must_match_and_an_exclude_takes_a_column_back() {
        let forced = || {
            ForcedType::kind(Kind::Uuid)
                .include_types(r"CHAR\(36\)")
                .include_expression(".*_id")
                .exclude_expression("legacy_id")
        };
        assert!(takes(forced(), "owner_id", &["CHAR(36)"], false));
        assert!(!takes(forced(), "owner_id", &["CHAR(3)"], false));
        assert!(!takes(forced(), "legacy_id", &["CHAR(36)"], false));
    }

    // Python's test_exclude_types_takes_a_column_back_whatever_its_name.
    #[test]
    fn exclude_types_takes_a_column_back_whatever_its_name() {
        let all_but = |types: &str| {
            ForcedType::kind(Kind::Text)
                .include_expression(".*")
                .exclude_types(types)
        };
        assert!(!takes(all_but("text"), "note", &["TEXT"], true));
        assert!(takes(all_but("BLOB"), "note", &["TEXT"], true));
    }

    // Python's test_nullability_picks_by_null_and_not_null.
    #[test]
    fn nullability_picks_by_null_and_not_null() {
        for (nullability, on_null, on_not_null) in [
            (Nullability::All, true, true),
            (Nullability::Null, true, false),
            (Nullability::NotNull, false, true),
        ] {
            let forced = || {
                ForcedType::kind(Kind::Text)
                    .include_types("TEXT")
                    .nullability(nullability)
            };
            assert_eq!(takes(forced(), "note", &["TEXT"], true), on_null);
            assert_eq!(takes(forced(), "note", &["TEXT"], false), on_not_null);
        }
    }

    // Python's test_a_forced_type_for_some_databases_takes_nothing_from_the_others.
    #[test]
    fn a_forced_type_for_some_databases_takes_nothing_from_the_others() {
        let jsonb = built_ins()
            .into_iter()
            .find(|f| f.include_types.as_deref() == Some("JSONB"))
            .unwrap();
        let rule = Rule::new(&jsonb, None).unwrap();
        let names = names("t", "doc");
        let types = vec!["JSONB".to_owned()];
        let on = |dialect| {
            rule.takes(&Candidate {
                dialect,
                names: &names,
                types: &types,
                nullable: true,
            })
        };
        assert!(on(Dialect::Postgres));
        assert!(!on(Dialect::MySql));
    }

    // Python's test_a_forced_type_without_an_include_is_refused, ..._with_an_empty_key_...,
    // test_a_bad_forced_type_pattern_is_refused_naming_the_key, and the error naming which one.
    #[test]
    fn a_bad_forced_type_is_refused_naming_it() {
        let none = refusal(ForcedType::converter("crate::Money"));
        assert!(
            none.contains("the forced type 2 (converter crate::Money) has no include_expression"),
            "{none}"
        );
        assert!(
            refusal(ForcedType::converter("crate::Money").exclude_types("TEXT"))
                .contains("would take every column")
        );
        for (forced, label) in [
            (
                ForcedType::kind(Kind::Text).include_expression("("),
                "include_expression",
            ),
            (
                ForcedType::kind(Kind::Text).include_types("["),
                "include_types",
            ),
            (
                ForcedType::kind(Kind::Text)
                    .include_types("TEXT")
                    .exclude_expression(")"),
                "exclude_expression",
            ),
            (
                ForcedType::kind(Kind::Text)
                    .include_types("TEXT")
                    .exclude_types("*"),
                "exclude_types",
            ),
        ] {
            let error = refusal(forced);
            assert!(
                error.contains(&format!("(Kind::Text) has a bad {label}")),
                "{error}"
            );
        }
        let empty = refusal(ForcedType::kind(Kind::Text).include_types(" "));
        assert!(empty.contains("has an empty include_types"), "{empty}");
        let blank = refusal(ForcedType::converter("").include_types("TEXT"));
        assert!(blank.contains("has a type that is empty"), "{blank}");
        let odd = refusal(ForcedType::new("Money { }").include_types("TEXT"));
        assert!(odd.contains("is not a Rust type"), "{odd}");
        let kind_sql = refusal(
            ForcedType::kind(Kind::Json)
                .include_types("TEXT")
                .sql_type("Text"),
        );
        assert!(kind_sql.contains("a kind brings its own"), "{kind_sql}");
        let converter_sql = refusal(
            ForcedType::converter("crate::Money")
                .include_types("TEXT")
                .sql_type("Text"),
        );
        assert!(
            converter_sql.contains("a converter keeps the column's own"),
            "{converter_sql}"
        );
    }

    fn has(spelled: &str, dialect: Dialect, wanted: &[&str]) {
        let forms = spellings(dialect, spelled, false);
        for want in wanted {
            assert!(
                forms.contains(&(*want).to_owned()),
                "{spelled}: {want} not in {forms:?}"
            );
        }
    }

    // Python's test_a_type_is_offered_in_every_spelling and
    // test_each_spelling_a_pattern_may_be_written_against_is_offered; jOOQ's getMatchNames.
    #[test]
    fn a_type_is_offered_in_every_spelling() {
        use Dialect::{MySql, Postgres};
        has(
            "character varying(36)",
            Postgres,
            &[
                "CHARACTER VARYING(36)",
                "CHARACTER VARYING",
                "VARCHAR(36)",
                "VARCHAR",
            ],
        );
        has(
            "numeric(19,4)",
            Postgres,
            &["NUMERIC(19,4)", "NUMERIC(19, 4)", "NUMERIC"],
        );
        has("time with time zone", Postgres, &["TIMETZ"]);
        has(
            "character(36)",
            Postgres,
            &["CHARACTER(36)", "CHAR(36)", "CHAR"],
        );
        has("int unsigned", MySql, &["INT UNSIGNED", "INTEGER UNSIGNED"]);
        has(
            "int(11) unsigned",
            MySql,
            &[
                "INT(11) UNSIGNED",
                "INTEGER(11) UNSIGNED",
                "INTEGER UNSIGNED",
            ],
        );
        has("tinyint(1)", MySql, &["TINYINT(1)", "TINYINT"]);
        has(
            "timestamp(3) without time zone",
            Postgres,
            &[
                "TIMESTAMP(3) WITHOUT TIME ZONE",
                "TIMESTAMP(3)",
                "TIMESTAMP",
            ],
        );
        has(
            "timestamp with time zone",
            Postgres,
            &["TIMESTAMP WITH TIME ZONE", "TIMESTAMPTZ"],
        );
        has("BOOL", Dialect::Sqlite, &["BOOL", "BOOLEAN"]);
        has("DECIMAL_TEXT(19,4)", Dialect::Sqlite, &["DECIMAL_TEXT"]);
        assert_eq!(spellings(Postgres, "xml", false), ["XML"]);
        // INTEGER is SQLAlchemy's name for MySQL's INT, not for INTERVAL or TINYINT
        assert!(!spellings(MySql, "tinyint", false).contains(&"TINYINTEGER".to_owned()));
        assert_eq!(spellings(Postgres, "interval", false), ["INTERVAL"]);
        // MariaDB's JSON is LONGTEXT with a json_valid check: JSON too
        assert_eq!(
            spellings(Dialect::MariaDb, "longtext", true),
            ["LONGTEXT", "JSON"]
        );
    }

    // Python's test_the_timestamp_default_takes_zone_less_timestamps_only.
    #[test]
    fn the_timestamp_built_in_takes_zone_less_timestamps_only() {
        let rule = Rule::new(&built_ins()[0], None).unwrap();
        let names = names("t", "at");
        let on = |dialect, spelled| {
            let types = spellings(dialect, spelled, false);
            rule.takes(&Candidate {
                dialect,
                names: &names,
                types: &types,
                nullable: false,
            })
        };
        assert!(on(Dialect::Postgres, "timestamp(3) without time zone"));
        assert!(!on(Dialect::Postgres, "timestamp with time zone"));
        assert!(on(Dialect::MySql, "datetime(6)"));
        assert!(on(Dialect::MySql, "timestamp(6)"));
        assert!(on(Dialect::Sqlite, "DATETIME"));
        assert!(!on(Dialect::Sqlite, "TIMESTAMPTZ"));
    }

    // Python's test_the_built_in_forced_types_are_the_five_the_docs_list: the reference's
    // table is this one.
    #[test]
    fn the_built_in_forced_types_are_the_ones_the_reference_lists() {
        use Dialect::{MariaDb, MySql, Postgres, Sqlite};
        let types: Vec<Option<String>> = built_ins().into_iter().map(|f| f.include_types).collect();
        assert_eq!(
            types,
            [
                Some("TIMESTAMP|DATETIME".to_owned()),
                Some("TIMESTAMPTZ".to_owned()),
                Some("JSONB".to_owned()),
                Some("JSON".to_owned()),
                Some(r"CHAR\(36\)".to_owned()),
            ]
        );
        let kinds: Vec<(Target, Vec<Dialect>)> = built_ins()
            .into_iter()
            .map(|f| (f.target, f.dialects))
            .collect();
        assert_eq!(
            kinds,
            [
                (Target::Kind(Kind::Instant), vec![]),
                (Target::Kind(Kind::Instant), vec![]),
                (Target::Kind(Kind::Json), vec![Postgres]),
                (Target::Kind(Kind::Json), vec![MySql, MariaDb, Sqlite]),
                (Target::Kind(Kind::Uuid), vec![MySql, MariaDb, Sqlite]),
            ]
        );
        for forced in built_ins() {
            assert_eq!(forced.nullability, Nullability::All);
            assert!(Rule::new(&forced, None).is_ok());
        }
    }

    // The CHAR(36) built-in: `id` and `*_id`, whatever the case, as Rust's rule always was.
    #[test]
    fn the_char_36_built_in_takes_id_columns_only() {
        let rule = Rule::new(&built_ins()[4], None).unwrap();
        let types = spellings(Dialect::MySql, "char(36)", false);
        let on = |column: &str| {
            let names = vec![
                column.to_owned(),
                format!("wallets.{column}"),
                format!("test.wallets.{column}"),
            ];
            rule.takes(&Candidate {
                dialect: Dialect::MySql,
                names: &names,
                types: &types,
                nullable: false,
            })
        };
        assert!(on("id"));
        assert!(on("owner_id"));
        assert!(on("OWNER_ID"));
        assert!(!on("note"));
        assert!(!on("identity"));
    }
}
