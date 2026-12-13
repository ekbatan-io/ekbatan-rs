//! One driver per database: the app, the migrator and schemagen all connect through ekbatan's
//! own connection code (tokio-postgres, mysql_async). No second database library comes back.

#[test]
fn no_sqlx_in_the_workspace() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock"))
        .expect("the workspace's Cargo.lock");
    let packages: Vec<&str> = lock
        .lines()
        .filter_map(|line| line.strip_prefix("name = \""))
        .map(|name| name.trim_end_matches('"'))
        .collect();
    assert!(packages.contains(&"tokio-postgres") && packages.contains(&"mysql_async"));
    let sqlx: Vec<&&str> = packages
        .iter()
        .filter(|name| **name == "sqlx" || name.starts_with("sqlx-"))
        .collect();
    assert!(sqlx.is_empty(), "sqlx is back in Cargo.lock: {sqlx:?}");
}
