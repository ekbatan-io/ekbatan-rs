//! Forced types on real databases: what each database's catalog gives a rule to match, the
//! built-in forced types and their switch, the kinds and where they fit, converters, refusals
//! and the warnings. The generated code itself is compiled and run in `schemagen-roundtrip`.

use std::path::PathBuf;

use ekbatan::{Dialect, Error};
use ekbatan_schemagen::{ForcedType, Generated, Kind, Nullability, Schemagen};

/// A migration folder of one file, written for the test; removed when dropped.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder_with(sql: &str) -> Folder {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder =
        std::env::temp_dir().join(format!("schemagen-forced-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("V0001__tables.sql"), sql).unwrap();
    Folder(folder)
}

async fn generate(
    dialect: Dialect,
    sql: &str,
    rules: impl FnOnce(Schemagen) -> Schemagen,
) -> Result<Generated, Error> {
    let folder = folder_with(sql);
    rules(Schemagen::new(dialect).migrations(folder.0.to_str().unwrap()))
        .generate_with_warnings_async()
        .await
}

/// The type of the record's field `name`, as the module declares it.
fn field<'a>(code: &'a str, name: &str) -> &'a str {
    let start = format!("    pub {name}: ");
    code.lines()
        .find_map(|line| line.strip_prefix(&start))
        .and_then(|rest| rest.strip_suffix(','))
        .unwrap_or_else(|| panic!("no field {name} in:\n{code}"))
}

fn option(ty: &str) -> String {
    format!("::core::option::Option<{ty}>")
}

/// A label for what a rule took: `R<n>`, a type with no SQL type (the table gets its struct).
fn label(n: usize) -> ForcedType {
    ForcedType::new(&format!("R{n}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_offers_each_spelling_and_the_schema() {
    let sql = "CREATE TABLE things (
        id     UUID PRIMARY KEY,
        name   VARCHAR(36) NOT NULL,
        code   CHAR(3) NOT NULL,
        amount NUMERIC(19,4) NOT NULL,
        at     TIMESTAMP(3) NOT NULL,
        at_tz  TIMESTAMPTZ,
        doc    JSONB NOT NULL,
        raw    JSON,
        note   TEXT,
        ref_id VARCHAR(36)
    );";
    let generated = generate(Dialect::Postgres, sql, |s| {
        s.forced_type(
            label(1)
                .include_types(r"VARCHAR\(36\)")
                .include_expression("name"),
        )
        .forced_type(label(2).include_types(r"CHAR\(3\)"))
        .forced_type(label(3).include_types(r"NUMERIC\(19, 4\)"))
        .forced_type(label(4).include_types(r"TIMESTAMP\(3\)"))
        .forced_type(label(5).include_types("TIMESTAMPTZ"))
        .forced_type(label(6).include_expression(r"public\.things\.note"))
        .forced_type(
            label(7)
                .include_expression("ref_id")
                .nullability(Nullability::NotNull),
        )
        .forced_type(label(8).include_types("JSONB?").exclude_expression("raw"))
    })
    .await
    .unwrap();
    let code = &generated.code;
    assert_eq!(field(code, "id"), "::ekbatan::DbUuid");
    assert_eq!(field(code, "name"), "R1");
    assert_eq!(field(code, "code"), "R2");
    assert_eq!(field(code, "amount"), "R3");
    assert_eq!(field(code, "at"), "R4");
    assert_eq!(field(code, "at_tz"), option("R5"));
    assert_eq!(field(code, "note"), option("R6"));
    // R7 wants NOT NULL; ref_id allows NULL: left to the default mapping
    assert_eq!(field(code, "ref_id"), option("::std::string::String"));
    assert_eq!(field(code, "doc"), "R8");
    // PostgreSQL's plain JSON has no built-in: the default mapping's text, as jOOQ's JSON
    assert_eq!(field(code, "raw"), option("::ekbatan::DbJson"));
    assert_eq!(
        generated.warnings,
        [
            "the forced type 7 (R7) took no column: check its patterns against the columns, or \
          mark it .ignore_unused()"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_offers_each_spelling_and_the_schema() {
    let sql = "CREATE TABLE things (
        id     CHAR(36) PRIMARY KEY,
        name   VARCHAR(36) NOT NULL,
        code   CHAR(3) NOT NULL,
        amount DECIMAL(19,4) NOT NULL,
        at     DATETIME(3) NOT NULL,
        flag   TINYINT(1) NOT NULL,
        big    BIGINT UNSIGNED NOT NULL,
        n      INT NOT NULL,
        doc    JSON NOT NULL,
        note   TEXT,
        ref_id CHAR(36),
        other  CHAR(36)
    );";
    let generated = generate(Dialect::MySql, sql, |s| {
        s.forced_type(label(1).include_types(r"VARCHAR\(36\)"))
            .forced_type(label(2).include_types(r"CHAR\(3\)"))
            .forced_type(label(3).include_types(r"DECIMAL\(19, 4\)"))
            .forced_type(label(4).include_types(r"DATETIME\(3\)"))
            .forced_type(label(5).include_types(r"TINYINT\(1\)"))
            // a type the default mapping refuses, taken by a forced type
            .forced_type(label(6).include_types("BIGINT UNSIGNED"))
            .forced_type(label(7).include_types("INTEGER"))
            .forced_type(label(8).include_expression(r"test\.things\.note"))
    })
    .await
    .unwrap();
    let code = &generated.code;
    for (name, want) in [
        ("name", "R1"),
        ("code", "R2"),
        ("amount", "R3"),
        ("at", "R4"),
        ("flag", "R5"),
        ("big", "R6"),
        ("n", "R7"),
    ] {
        assert_eq!(field(code, name), want, "{name}");
    }
    assert_eq!(field(code, "note"), option("R8"));
    // the built-ins: CHAR(36) ids are UUIDs, other CHAR(36) text; JSON a value
    assert_eq!(field(code, "id"), "::ekbatan::DbUuid");
    assert_eq!(field(code, "ref_id"), option("::ekbatan::DbUuid"));
    assert_eq!(field(code, "other"), option("::std::string::String"));
    assert_eq!(field(code, "doc"), "::ekbatan::serde_json::Value");
    assert!(generated.warnings.is_empty(), "{:?}", generated.warnings);
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_finds_its_json_by_the_check() {
    let sql = "CREATE TABLE things (
        id      CHAR(36) PRIMARY KEY,
        big     BIGINT UNSIGNED NOT NULL,
        n       INT NOT NULL,
        doc     JSON NOT NULL,
        checked LONGTEXT CHECK (json_valid(checked)),
        raw     LONGTEXT,
        note    TEXT
    );";
    let generated = generate(Dialect::MariaDb, sql, |s| {
        s.forced_type(label(1).include_types("BIGINT UNSIGNED"))
            .forced_type(label(2).include_types(r"INTEGER\(11\)"))
            .forced_type(label(3).include_expression(r"test\.things\.note"))
    })
    .await
    .unwrap();
    let code = &generated.code;
    assert_eq!(field(code, "big"), "R1");
    assert_eq!(field(code, "n"), "R2");
    assert_eq!(field(code, "note"), option("R3"));
    // MariaDB keeps JSON as LONGTEXT with a json_valid check: JSON all the same
    assert_eq!(field(code, "doc"), "::ekbatan::serde_json::Value");
    assert_eq!(
        field(code, "checked"),
        option("::ekbatan::serde_json::Value")
    );
    assert_eq!(field(code, "raw"), option("::std::string::String"));
    // a rule of yours can name it JSON too
    let generated = generate(Dialect::MariaDb, sql, |s| {
        s.forced_type(label(1).include_types("JSON")).forced_type(
            label(2)
                .include_types("BIGINT UNSIGNED|INT.*")
                .ignore_unused(),
        )
    })
    .await
    .unwrap();
    assert_eq!(field(&generated.code, "doc"), "R1");
    assert_eq!(field(&generated.code, "checked"), option("R1"));
    assert_eq!(
        field(&generated.code, "raw"),
        option("::std::string::String")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_offers_each_spelling_and_the_schema() {
    let sql = "CREATE TABLE things (
        id     CHAR(36) PRIMARY KEY,
        name   VARCHAR(36) NOT NULL,
        amount DECIMAL_TEXT(19,4) NOT NULL COLLATE decimal,
        at     TIMESTAMP NOT NULL,
        at_tz  TIMESTAMPTZ,
        flag   BOOL NOT NULL,
        doc    JSON NOT NULL,
        note   TEXT,
        ref_id CHAR(36)
    );";
    let generated = generate(Dialect::Sqlite, sql, |s| {
        s.forced_type(label(1).include_types(r"VARCHAR\(36\)"))
            .forced_type(label(2).include_types(r"DECIMAL_TEXT\(19, 4\)"))
            .forced_type(label(3).include_types("BOOLEAN"))
            .forced_type(label(4).include_expression(r"main\.things\.note"))
    })
    .await
    .unwrap();
    let code = &generated.code;
    assert_eq!(field(code, "name"), "R1");
    assert_eq!(field(code, "amount"), "R2");
    assert_eq!(field(code, "flag"), "R3");
    assert_eq!(field(code, "note"), option("R4"));
    assert_eq!(field(code, "id"), "::ekbatan::DbUuid");
    assert_eq!(field(code, "ref_id"), option("::ekbatan::DbUuid"));
    assert_eq!(field(code, "at"), "::ekbatan::Instant");
    assert_eq!(field(code, "at_tz"), option("::ekbatan::Instant"));
    assert_eq!(field(code, "doc"), "::ekbatan::serde_json::Value");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_built_ins_turned_off_leave_the_default_mapping() {
    let postgres = "CREATE TABLE things (
        id    UUID PRIMARY KEY,
        at    TIMESTAMP NOT NULL,
        at_tz TIMESTAMPTZ NOT NULL,
        doc   JSONB NOT NULL
    );";
    let on = generate(Dialect::Postgres, postgres, |s| s)
        .await
        .unwrap()
        .code;
    assert_eq!(field(&on, "at"), "::ekbatan::Instant");
    assert_eq!(field(&on, "at_tz"), "::ekbatan::Instant");
    assert_eq!(field(&on, "doc"), "::ekbatan::serde_json::Value");
    let off = generate(Dialect::Postgres, postgres, |s| {
        s.default_forced_types(false)
    })
    .await
    .unwrap()
    .code;
    assert_eq!(field(&off, "id"), "::ekbatan::DbUuid");
    assert_eq!(field(&off, "at"), "::chrono::NaiveDateTime");
    assert_eq!(field(&off, "at_tz"), "::ekbatan::DbInstant");
    assert_eq!(field(&off, "doc"), "::ekbatan::DbJson");

    // Off on SQLite: the CHAR(36) id is text, so the model's table loses its ready-made methods,
    // and says so.
    let sqlite = "CREATE TABLE things (
        id      CHAR(36) PRIMARY KEY,
        version BIGINT NOT NULL,
        state   VARCHAR(24) NOT NULL,
        at      DATETIME NOT NULL,
        doc     JSON NOT NULL
    );";
    let off = generate(Dialect::Sqlite, sqlite, |s| s.default_forced_types(false))
        .await
        .unwrap();
    assert_eq!(field(&off.code, "id"), "::std::string::String");
    assert_eq!(field(&off.code, "at"), "::chrono::NaiveDateTime");
    assert_eq!(field(&off.code, "doc"), "::ekbatan::DbJson");
    assert!(
        !off.code.contains("TableRecord for ThingsRecord"),
        "{}",
        off.code
    );
    assert_eq!(
        off.warnings,
        [
            "things has id, version and state, but its id is not a UUID column (DbUuidSql) that \
          is NOT NULL: it gets no TableRecord impl, so no repository can use it"
        ]
    );
    // a rule of yours gives it back
    let back = generate(Dialect::Sqlite, sqlite, |s| {
        s.default_forced_types(false)
            .forced_type(ForcedType::kind(Kind::Uuid).include_expression("id"))
    })
    .await
    .unwrap();
    assert_eq!(field(&back.code, "id"), "::ekbatan::DbUuid");
    assert!(back.code.contains("TableRecord for ThingsRecord"));
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
}

#[tokio::test(flavor = "multi_thread")]
async fn kinds_take_the_columns_they_fit() {
    let sql = "CREATE TABLE things (
        id       CHAR(36) PRIMARY KEY,
        token    VARCHAR(36) NOT NULL,
        meta     TEXT,
        owner_id CHAR(36) NOT NULL,
        doc      JSON NOT NULL,
        at       TIMESTAMP NOT NULL
    );";
    let generated = generate(Dialect::Sqlite, sql, |s| {
        s.forced_type(ForcedType::kind(Kind::Uuid).include_expression("token"))
            .forced_type(ForcedType::kind(Kind::Json).include_expression("meta"))
            // a way out of the built-in CHAR(36) rule
            .forced_type(ForcedType::kind(Kind::Text).include_expression("owner_id|doc"))
            .forced_type(ForcedType::kind(Kind::LocalDateTime).include_types("TIMESTAMP"))
    })
    .await
    .unwrap();
    let code = &generated.code;
    assert_eq!(field(code, "token"), "::ekbatan::DbUuid");
    assert!(code.contains("token -> DbUuidSql,"), "{code}");
    assert_eq!(field(code, "meta"), option("::ekbatan::serde_json::Value"));
    assert!(code.contains("meta -> Nullable<Text>,"), "{code}");
    assert_eq!(field(code, "owner_id"), "::std::string::String");
    assert_eq!(field(code, "doc"), "::std::string::String");
    assert_eq!(field(code, "at"), "::chrono::NaiveDateTime");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kind_of_yours_on_a_column_it_does_not_fit_stops_the_build() {
    let sqlite = "CREATE TABLE things (
        id    CHAR(36) PRIMARY KEY,
        title TEXT NOT NULL,
        n     BIGINT NOT NULL,
        at_tz TIMESTAMPTZ NOT NULL
    );";
    for (rule, words) in [
        (
            ForcedType::kind(Kind::Instant).include_expression("title"),
            "the forced type 1 (Kind::Instant) takes things.title, which is TEXT: Kind::Instant \
             fits a timestamp column",
        ),
        (
            ForcedType::kind(Kind::LocalDateTime).include_expression("at_tz"),
            "the forced type 1 (Kind::LocalDateTime) takes things.at_tz, which is TIMESTAMPTZ: \
             Kind::LocalDateTime fits a zone-less timestamp column",
        ),
        (
            ForcedType::kind(Kind::Json).include_types("BIGINT"),
            "the forced type 1 (Kind::Json) takes things.n, which is BIGINT",
        ),
    ] {
        let error = generate(Dialect::Sqlite, sqlite, |s| s.forced_type(rule))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(words), "{error}");
        assert!(
            error.contains("narrow its include_expression or include_types"),
            "{error}"
        );
    }
    // PostgreSQL sends UUIDs and JSON in their own forms: text can't hold them
    let postgres = "CREATE TABLE things (id UUID PRIMARY KEY, token VARCHAR(36), meta TEXT);";
    for (rule, words) in [
        (
            ForcedType::kind(Kind::Uuid).include_expression("token"),
            "takes things.token, which is character varying(36): Kind::Uuid fits a UUID column",
        ),
        (
            ForcedType::kind(Kind::Json).include_expression("meta"),
            "takes things.meta, which is text: Kind::Json fits a JSON or JSONB column",
        ),
    ] {
        let error = generate(Dialect::Postgres, postgres, |s| s.forced_type(rule))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(words), "{error}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_converter_wraps_what_the_column_is_without_it() {
    let sql = "CREATE TABLE things (
        id    CHAR(36) PRIMARY KEY,
        title TEXT NOT NULL,
        tag   TEXT NOT NULL,
        at    TIMESTAMP,
        doc   JSON NOT NULL
    );";
    let generated = generate(Dialect::Sqlite, sql, |s| {
        s.forced_type(ForcedType::converter("crate::Title").include_expression("title"))
            // over a type of yours
            .forced_type(ForcedType::converter("crate::Tag").include_expression("tag"))
            .forced_type(
                ForcedType::new("crate::RawTag")
                    .sql_type("Text")
                    .include_expression("tag"),
            )
            // over the built-ins
            .forced_type(ForcedType::converter("crate::Due").include_expression("at"))
            .forced_type(ForcedType::converter("crate::Doc").include_expression("doc"))
            // only the first converter applies; this one takes nothing of its own
            .forced_type(
                ForcedType::converter("crate::Never")
                    .include_expression("title")
                    .ignore_unused(),
            )
    })
    .await
    .unwrap();
    let code = &generated.code;
    assert_eq!(field(code, "title"), "crate::Title");
    assert!(code.contains("title -> Text,"), "{code}");
    assert!(
        code.contains(
            "<crate::Title as ::core::convert::TryFrom<::std::string::String>>::try_from(row.1)?"
        ),
        "{code}"
    );
    assert_eq!(field(code, "tag"), "crate::Tag");
    assert!(
        code.contains("<crate::Tag as ::core::convert::TryFrom<crate::RawTag>>::try_from(row.2)?"),
        "{code}"
    );
    assert_eq!(field(code, "at"), option("crate::Due"));
    assert!(
        code.contains(
            "::core::option::Option::Some(<crate::Due as \
             ::core::convert::TryFrom<::ekbatan::Instant>>::try_from(value.and_utc())?)"
        ),
        "{code}"
    );
    assert_eq!(field(code, "doc"), "crate::Doc");
    assert!(generated.warnings.is_empty(), "{:?}", generated.warnings);

    // TINYINT, MySQL's own, converts from the i16 that holds it
    let folder = format!("{}/tests/mysql-only-types", env!("CARGO_MANIFEST_DIR"));
    let code = Schemagen::new(Dialect::MySql)
        .migrations(folder)
        .forced_type(ForcedType::converter("crate::Level").include_expression("level"))
        .generate_async()
        .await
        .unwrap();
    assert_eq!(field(&code, "level"), "crate::Level");
    assert!(
        code.contains("<crate::Level as ::core::convert::TryFrom<i16>>::try_from(row.3)?"),
        "{code}"
    );

    // A column with no Rust type of its own can't be converted from: SQLite's DECIMAL
    let error = generate(
        Dialect::Sqlite,
        "CREATE TABLE levels (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL,
             state VARCHAR(24) NOT NULL, level DECIMAL(19,4) NOT NULL);",
        |s| s.forced_type(ForcedType::converter("crate::Level").include_expression("level")),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.contains(
            "the forced type 1 (converter crate::Level) takes levels.level, which has no Rust \
             type of its own to convert from: levels.level is DECIMAL(19,4)"
        ),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_rule_stops_the_build_before_any_database_starts() {
    // An image that doesn't exist and a folder that doesn't either: the rule is refused first.
    let error = Schemagen::new(Dialect::Postgres)
        .image_tag("no-such-tag-for-ekbatan")
        .migrations("/no/such/folder")
        .forced_type(ForcedType::kind(Kind::Text).include_types("TEXT"))
        .forced_type(ForcedType::converter("crate::Money").include_types("("))
        .generate_with_warnings_async()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(r#"the forced type 2 (converter crate::Money) has a bad include_types "(""#),
        "{error}"
    );
    let error = Schemagen::new(Dialect::Postgres)
        .image_tag("no-such-tag-for-ekbatan")
        .migrations("/no/such/folder")
        .forced_type(ForcedType::converter("crate::Money"))
        .generate_with_warnings_async()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("has no include_expression nor include_types"),
        "{error}"
    );
}
