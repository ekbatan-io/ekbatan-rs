//! Generates `schema.rs` (the tables, read by `ekbatan-schemagen` from a throwaway PostgreSQL
//! with `migrations/` applied), as Java's build runs jOOQ's codegen. Needs Docker. Runs again
//! when a migration changes.

use ekbatan_schemagen::{ForcedType, Schemagen};

fn main() {
    Schemagen::new(ekbatan::Dialect::Postgres)
        .migrations("migrations")
        // A forced type: every CHAR(3) column becomes the app's `Currency` (`src/currency.rs`).
        // PostgreSQL names the type `character`, MySQL and MariaDB `char(3)`.
        .forced_type(
            ForcedType::new("crate::currency::Currency")
                .include_types(r"character|char\(3\)")
                .sql_type("Text"),
        )
        .write_for_build()
        .expect("schema generated from the migrations");
}
