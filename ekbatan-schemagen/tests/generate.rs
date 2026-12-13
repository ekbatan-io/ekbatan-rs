//! The generator on real databases, from the wallet example's migrations.

use ekbatan::Dialect;
use ekbatan_schemagen::Schemagen;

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
async fn the_three_databases_give_the_same_module() {
    let postgres = Schemagen::new(Dialect::Postgres).migrations(migrations("postgres"));
    let mysql = Schemagen::new(Dialect::MySql).migrations(migrations("mysql"));
    let mariadb = Schemagen::new(Dialect::MariaDb).migrations(migrations("mariadb"));
    // One after another: started together on one runtime, MySQL's container timed out (twice)
    // while alone it is ready in seconds.
    let postgres = postgres.generate_async().await.unwrap();
    let mysql = mysql.generate_async().await.unwrap();
    let mariadb = mariadb.generate_async().await.unwrap();
    println!("{postgres}");
    assert_eq!(body(&postgres), body(&mysql), "MySQL differs");
    assert_eq!(body(&postgres), body(&mariadb), "MariaDB differs");
    assert!(postgres.contains("pub struct WalletsRecord"));
    assert!(postgres.contains("pub owner_id: ::ekbatan::DbUuid,"));
    assert!(!postgres.contains("scheduled_tasks"));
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
    // TIMESTAMPTZ goes through the framework's instant wrapper.
    assert!(code.contains("pub seen_at: ::core::option::Option<::ekbatan::DbInstant>,"));
    assert!(code.contains("seen_at -> Nullable<DbInstantSql>,"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mysql_only_type_stops_the_build_naming_the_column() {
    let folder = format!("{}/tests/mysql-only-types", env!("CARGO_MANIFEST_DIR"));
    let error = Schemagen::new(Dialect::MySql)
        .migrations(folder)
        .generate_async()
        .await
        .unwrap_err()
        .to_string();
    println!("{error}");
    assert!(error.contains("levels.level has type tinyint"), "{error}");
    assert!(error.contains("add a ForcedType"), "{error}");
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
