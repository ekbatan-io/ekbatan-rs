//! Generates `schema.rs` (the tables, as `ekbatan-schemagen` reads them from a database with
//! the migrations applied), as Java's build runs jOOQ's codegen before compiling. Needs Docker.
//! Runs again when a migration changes.

fn main() {
    // The tests build the MySQL, MariaDB and SQLite folders into themselves too
    // (`embed_migrations!`): a file added there is picked up only if Cargo watches the folders.
    println!("cargo:rerun-if-changed=migrations/mysql");
    println!("cargo:rerun-if-changed=migrations/mariadb");
    println!("cargo:rerun-if-changed=migrations/sqlite");
    ekbatan_schemagen::Schemagen::new(ekbatan::Dialect::Postgres)
        .migrations("migrations/postgres")
        .write_for_build()
        .expect("schema generated from the migrations");
}
