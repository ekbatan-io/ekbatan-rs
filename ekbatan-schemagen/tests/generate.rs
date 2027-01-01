//! The generator on real databases, from the wallet example's migrations.

use ekbatan::Dialect;
use ekbatan_schemagen::{ForcedType, Schemagen};

fn migrations(folder: &str) -> String {
    format!(
        "{}/../wallet-example/migrations/{folder}",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// The module without its first line, which names the database.
fn body(code: &str) -> &str {
    code.split_once('\n').map_or(code, |(_, rest)| rest)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_four_databases_give_the_same_module() {
    let postgres = Schemagen::new(Dialect::Postgres).migrations(migrations("postgres"));
    let mysql = Schemagen::new(Dialect::MySql).migrations(migrations("mysql"));
    let mariadb = Schemagen::new(Dialect::MariaDb).migrations(migrations("mariadb"));
    let sqlite = Schemagen::new(Dialect::Sqlite).migrations(migrations("sqlite"));
    // One after another: started together on one runtime, MySQL's container timed out (twice)
    // while alone it is ready in seconds.
    let postgres = postgres.generate_async().await.unwrap();
    let mysql = mysql.generate_async().await.unwrap();
    let mariadb = mariadb.generate_async().await.unwrap();
    let sqlite = sqlite.generate_async().await.unwrap();
    println!("{postgres}");
    assert_eq!(body(&postgres), body(&mysql), "MySQL differs");
    assert_eq!(body(&postgres), body(&mariadb), "MariaDB differs");
    assert_eq!(body(&postgres), body(&sqlite), "SQLite differs");
    assert!(postgres.contains("pub struct WalletsRecord"));
    assert!(postgres.contains("pub owner_id: ::ekbatan::DbUuid,"));
    assert!(!postgres.contains("scheduled_tasks"));
    // SQLite keeps the event log in the app's own file: it is left out as on the others
    assert!(!sqlite.contains("event_notifications"), "{sqlite}");
}

/// A migration folder of one file, written for the test; removed when dropped.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder_with(name: &str, sql: &str) -> Folder {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder =
        std::env::temp_dir().join(format!("schemagen-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("V0001__{name}.sql")), sql).unwrap();
    Folder(folder)
}

async fn generate_sqlite(folder: &Folder) -> Result<String, ekbatan::Error> {
    Schemagen::new(Dialect::Sqlite)
        .migrations(folder.0.to_str().unwrap())
        .generate_async()
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_money_must_be_exact_text_that_compares_as_a_number() {
    // DECIMAL on SQLite is a float past 15 digits: refused, saying what to write
    let plain = folder_with(
        "plain",
        "CREATE TABLE prices (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, \
         state VARCHAR(24) NOT NULL, amount DECIMAL(19,4) NOT NULL);",
    );
    let error = generate_sqlite(&plain).await.unwrap_err().to_string();
    assert!(error.contains("prices.amount is DECIMAL(19,4)"), "{error}");
    assert!(
        error.contains("DECIMAL_TEXT(p,s) COLLATE decimal"),
        "{error}"
    );
    // as text without the collation, '9.5' > '10': refused
    let text = folder_with(
        "text",
        "CREATE TABLE prices (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, \
         state VARCHAR(24) NOT NULL, amount DECIMAL_TEXT(19,4) NOT NULL);",
    );
    let error = generate_sqlite(&text).await.unwrap_err().to_string();
    assert!(error.contains("without COLLATE decimal"), "{error}");
    // written as the error says: an exact Decimal
    let exact = folder_with(
        "exact",
        "CREATE TABLE prices (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL, \
         state VARCHAR(24) NOT NULL, amount DECIMAL_TEXT(19,4) NOT NULL COLLATE decimal);",
    );
    let code = generate_sqlite(&exact).await.unwrap();
    assert!(
        code.contains("pub amount: ::rust_decimal::Decimal,"),
        "{code}"
    );
    assert!(code.contains("amount -> Numeric,"), "{code}");
    assert!(code.contains("pub id: ::ekbatan::DbUuid,"), "{code}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_leaves_ekbatan_s_tables_in_the_app_s_file_out() {
    // SQLite has no schema to keep the event log and the lock table apart from the app's
    let folder = folder_with(
        "mixed",
        &format!(
            "CREATE TABLE notes (id BIGINT PRIMARY KEY, body TEXT NOT NULL);\n{};\n\
             CREATE TABLE events (id CHAR(36) PRIMARY KEY);\n\
             CREATE TABLE event_notifications (id CHAR(36) PRIMARY KEY);",
            ekbatan::keyed_lock::SQLITE_KEYED_LOCKS_TABLE
        ),
    );
    let code = generate_sqlite(&folder).await.unwrap();
    assert!(code.contains("pub struct NotesRecord"), "{code}");
    assert!(code.contains("    notes ("), "{code}");
    for left_out in [
        "keyed_locks",
        "events",
        "event_notifications",
        "flyway_schema_history",
    ] {
        assert!(
            !code.contains(&format!("{left_out} (")),
            "{left_out}: {code}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn awkward_column_names_get_rust_names_and_keep_their_sql_names() {
    let folder = format!("{}/tests/awkward-names", env!("CARGO_MANIFEST_DIR"));
    let code = Schemagen::new(Dialect::Postgres)
        .migrations(folder)
        .generate_async()
        .await
        .unwrap();
    println!("{code}");
    // Diesel's table! defines `table` (and `star`, ...) in each module: `_column` is added.
    assert!(code.contains("#[sql_name = \"table\"]\n        table_column -> Text,"));
    assert!(code.contains("pub table_column: ::std::string::String,"));
    assert!(code.contains("#[sql_name = \"star\"]\n        star_column -> Nullable<Text>,"));
    // A Rust keyword is a raw name; Diesel drops the `r#` for its SQL name.
    assert!(code.contains("        r#type -> Text,"));
    assert!(!code.contains("#[sql_name = \"type\"]"));
    assert!(code.contains("pub r#type: ::std::string::String,"));
    assert!(code.contains("impl ::ekbatan::TableRecord for AwkwardRecord"));
    // TIMESTAMPTZ is a moment: the built-in forced type makes it an Instant, which crosses
    // Diesel as the framework's instant wrapper.
    assert!(code.contains("pub seen_at: ::core::option::Option<::ekbatan::Instant>,"));
    assert!(code.contains("seen_at -> Nullable<DbInstantSql>,"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mysql_only_type_takes_the_smallest_shared_rust_type() {
    // TINYINT is MySQL's own: an i16 holds every value it takes, on every database.
    let folder = format!("{}/tests/mysql-only-types", env!("CARGO_MANIFEST_DIR"));
    let code = Schemagen::new(Dialect::MySql)
        .migrations(folder)
        .generate_async()
        .await
        .unwrap();
    assert!(code.contains("pub level: i16,"), "{code}");
    assert!(code.contains("level -> SmallInt,"), "{code}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_type_with_no_rust_type_is_kept_as_its_text() {
    // An enum and an array: no type every database shares, so a String, read cast to text and
    // written cast to the column's type.
    let folder = folder_with(
        "other",
        "CREATE TYPE mood AS ENUM ('ok', 'sad');
         CREATE TABLE feelings (id UUID PRIMARY KEY, version BIGINT NOT NULL,
             state VARCHAR(24) NOT NULL, mood mood NOT NULL, tags TEXT[]);",
    );
    let generated = Schemagen::new(Dialect::Postgres)
        .migrations(folder.0.to_str().unwrap())
        .generate_with_warnings_async()
        .await
        .unwrap();
    let code = &generated.code;
    assert!(generated.warnings.is_empty(), "{:?}", generated.warnings);
    assert!(code.contains("pub mood: ::std::string::String,"), "{code}");
    assert!(code.contains("mood -> DbOtherSql,"), "{code}");
    assert!(
        code.contains("#[diesel(select_expression = ::ekbatan::DbAsText(feelings::mood))]"),
        "{code}"
    );
    assert!(code.contains("::ekbatan::DbCast::new("), "{code}");
    assert!(code.contains(", \"mood\")"), "{code}");
    assert!(
        code.contains("pub tags: ::core::option::Option<::std::string::String>,"),
        "{code}"
    );
    assert!(code.contains("tags -> Nullable<DbOtherSql>,"), "{code}");
    assert!(
        code.contains("impl ::ekbatan::TableRecord for FeelingsRecord"),
        "{code}"
    );

    // A converter takes the enum by its type's name, made from the text; still cast both ways.
    let code = Schemagen::new(Dialect::Postgres)
        .migrations(folder.0.to_str().unwrap())
        .forced_type(ForcedType::converter("crate::Mood").include_types("mood"))
        .generate_async()
        .await
        .unwrap();
    assert!(code.contains("pub mood: crate::Mood,"), "{code}");
    assert!(
        code.contains("<crate::Mood as ::core::convert::TryFrom<::std::string::String>>"),
        "{code}"
    );
    assert!(
        code.contains("::ekbatan::DbAsText(feelings::mood)"),
        "{code}"
    );
    assert!(code.contains(", \"mood\")"), "{code}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_view_gets_a_record_to_read_and_nothing_to_write() {
    let folder = folder_with(
        "view",
        "CREATE TABLE notes (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL,
             state VARCHAR(24) NOT NULL, note TEXT);
         CREATE VIEW live_notes AS SELECT id, note FROM notes WHERE state = 'ACTIVE';",
    );
    let generated = Schemagen::new(Dialect::Sqlite)
        .migrations(folder.0.to_str().unwrap())
        .generate_with_warnings_async()
        .await
        .unwrap();
    let code = &generated.code;
    assert!(generated.warnings.is_empty(), "{:?}", generated.warnings);
    assert!(code.contains("pub struct LiveNotesRecord"), "{code}");
    assert!(code.contains("live_notes (id) {"), "{code}");
    assert!(
        code.contains("impl ::ekbatan::TableRecord for NotesRecord"),
        "{code}"
    );
    assert!(
        !code.contains("impl ::ekbatan::TableRecord for LiveNotesRecord"),
        "{code}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_past_32_columns_is_warned_about() {
    let columns: Vec<String> = (0..30).map(|i| format!("c{i} INTEGER")).collect();
    let folder = folder_with(
        "wide",
        &format!(
            "CREATE TABLE wide (id CHAR(36) PRIMARY KEY, version BIGINT NOT NULL,
                 state VARCHAR(24) NOT NULL, {});",
            columns.join(", ")
        ),
    );
    let generated = Schemagen::new(Dialect::Sqlite)
        .migrations(folder.0.to_str().unwrap())
        .generate_with_warnings_async()
        .await
        .unwrap();
    assert_eq!(generated.warnings.len(), 1, "{:?}", generated.warnings);
    assert!(
        generated.warnings[0].contains("wide has 33 columns")
            && generated.warnings[0].contains("64-column-tables"),
        "{:?}",
        generated.warnings
    );
}

/// A table with `id`, `version` and `state` in another shape than the ready-made methods need
/// gets a warning naming the column, and a record with no `TableRecord` impl.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_shaped_table_the_ready_made_methods_cannot_use_is_warned_about() {
    let folder = folder_with(
        "misfit",
        "CREATE TABLE loose (id CHAR(36) PRIMARY KEY, version BIGINT,
             state VARCHAR(24) NOT NULL, note TEXT);",
    );
    let generated = Schemagen::new(Dialect::Sqlite)
        .migrations(folder.0.to_str().unwrap())
        .generate_with_warnings_async()
        .await
        .unwrap();
    assert_eq!(
        generated.warnings,
        [
            "loose has id, version and state, but its version is not a BIGINT that is NOT NULL: it \
          gets no TableRecord impl, so no repository can use it"
        ]
    );
    let code = &generated.code;
    assert!(code.contains("pub struct LooseRecord"), "{code}");
    assert!(
        !code.contains("impl ::ekbatan::TableRecord for LooseRecord"),
        "{code}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_migrators_own_tables_are_left_out() {
    // A repeatable migration too: the migrator records every run in `flyway_schema_history`.
    let folder = format!("{}/tests/repeatable", env!("CARGO_MANIFEST_DIR"));
    let code = Schemagen::new(Dialect::Postgres)
        .migrations(folder)
        .generate_async()
        .await
        .unwrap();
    println!("{code}");
    assert!(code.contains("pub struct NotesRecord"));
    assert!(!code.contains("flyway_schema_history"), "{code}");
    assert!(!code.contains("FlywaySchemaHistory"), "{code}");
}
