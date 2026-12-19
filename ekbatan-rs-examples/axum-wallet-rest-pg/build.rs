//! Generates `schema.rs` (the tables, read by `ekbatan-schemagen` from a throwaway PostgreSQL
//! with `migrations/` applied), as Java's build runs jOOQ's codegen. Needs Docker. Runs again
//! when a migration changes.

use ekbatan_schemagen::{ForcedType, Schemagen};

fn main() {
    Schemagen::new(ekbatan::Dialect::Postgres)
        .migrations("migrations")
        // A forced type with a converter: every CHAR(3) column becomes the app's `Currency`
        // (`src/currency.rs`), made from the column's text and written back as text.
        .forced_type(ForcedType::converter("crate::currency::Currency").include_types(r"CHAR\(3\)"))
        .write_for_build()
        .expect("schema generated from the migrations");
}
