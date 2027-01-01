//! MySQL's own `JSON` type rewrites an app's numbers: it keeps a number with a fraction as a
//! double, so `120.50` reads back as `120.5` and the digits past about 17 are gone. A text column
//! with a JSON check (`LONGTEXT CHECK (JSON_VALID(...))`, what the event tables use on MySQL)
//! keeps the text as written. MariaDB's `JSON` is such a text column already. The docs' MySQL
//! page says so ("MySQL's `JSON` type rewrites numbers").

mod common;

use common::{GLOBAL, start};
use ekbatan::Dialect;

const WRITTEN: &str = r#"{"amount": 120.50, "big": 12345678901234567890.123456789, "count": 7}"#;

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    let (json, text) = round_trip(Dialect::MySql).await;
    println!("MySQL, JSON column:  {json}");
    println!("MySQL, text column:  {text}");
    // Keys sorted by length, then by name; the fraction's numbers as doubles.
    assert_eq!(
        json,
        r#"{"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}"#
    );
    assert_eq!(text, WRITTEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    let (json, text) = round_trip(Dialect::MariaDb).await;
    println!("MariaDB, JSON column: {json}");
    assert_eq!(json, WRITTEN);
    assert_eq!(text, WRITTEN);
}

/// What the `JSON` column and the checked text column give back for `WRITTEN`.
async fn round_trip(dialect: Dialect) -> (String, String) {
    let cluster = start(dialect).await;
    let shard = cluster.shard(GLOBAL);
    let session = shard.server.session(&shard.database).await;
    session
        .run(
            "CREATE TABLE notes (id BIGINT PRIMARY KEY, body JSON NOT NULL, \
             body_text LONGTEXT NOT NULL CHECK (JSON_VALID(body_text)))",
        )
        .await;
    session
        .run(&format!(
            "INSERT INTO notes VALUES (1, '{WRITTEN}', '{WRITTEN}')"
        ))
        .await;
    let json = session
        .texts("SELECT CAST(body AS CHAR) FROM notes")
        .await
        .remove(0);
    let text = session.texts("SELECT body_text FROM notes").await.remove(0);
    (json, text)
}
