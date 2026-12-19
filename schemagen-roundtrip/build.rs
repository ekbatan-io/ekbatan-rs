//! Generates `schema.rs` from PostgreSQL with the migrations applied and the forced types of
//! `forced_types.rs`. Needs Docker. `migrations/postgres-only` adds a table only PostgreSQL has
//! (TIMESTAMPTZ, plain JSON); the tests check the other databases give the same module without
//! it.

include!("forced_types.rs");

fn main() {
    println!("cargo:rerun-if-changed=forced_types.rs");
    with_forced_types(ekbatan_schemagen::Schemagen::new(
        ekbatan::Dialect::Postgres,
    ))
    .migrations("migrations/postgres")
    .migrations("migrations/postgres-only")
    .write_for_build()
    .expect("schema generated from the migrations");
}
