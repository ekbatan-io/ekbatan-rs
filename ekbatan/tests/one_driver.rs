//! One driver per database: the app, the migrator and schemagen all connect through ekbatan's
//! own connection code (tokio-postgres, mysql_async, and SQLite's own library through Diesel's
//! `libsqlite3-sys`). No second database library comes back.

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

/// SQLite is the C library Diesel links (`libsqlite3-sys`, built from its bundled source), and
/// nothing else: no second SQLite crate. Diesel's `sqlite` feature also lists its WebAssembly
/// build (`sqlite-wasm-rs`, with `rsqlite-vfs`), which Cargo.lock carries but no native build
/// compiles (`cargo tree -i sqlite-wasm-rs` prints nothing). Only downloaded crates count: the
/// workspace's own (the SQLite examples) have no `source` in Cargo.lock.
#[test]
fn sqlite_is_diesel_s_libsqlite3_sys_alone() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock"))
        .expect("the workspace's Cargo.lock");
    let downloaded: Vec<&str> = lock
        .split("[[package]]")
        .filter(|package| package.lines().any(|line| line.starts_with("source = ")))
        .filter_map(|package| {
            package
                .lines()
                .find_map(|line| line.strip_prefix("name = \""))
                .map(|name| name.trim_end_matches('"'))
        })
        .collect();
    assert!(downloaded.contains(&"libsqlite3-sys"));
    let others: Vec<&&str> = downloaded
        .iter()
        .filter(|name| name.contains("sqlite"))
        .filter(|name| !["libsqlite3-sys", "sqlite-wasm-rs", "rsqlite-vfs"].contains(*name))
        .collect();
    assert!(others.is_empty(), "another SQLite crate: {others:?}");
}
