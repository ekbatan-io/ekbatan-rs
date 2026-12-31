//! Generates a module from each database with its awkward schema applied, in parallel (one
//! container each). Needs Docker.

use std::path::Path;
use std::thread;

use ekbatan::Dialect;
use ekbatan_schemagen::{ForcedType, Schemagen};

fn main() {
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR from cargo");
    let runs: Vec<_> = [
        ("postgres", Dialect::Postgres),
        ("mysql", Dialect::MySql),
        ("mariadb", Dialect::MariaDb),
        ("sqlite", Dialect::Sqlite),
    ]
    .into_iter()
    .map(|(name, dialect)| {
        let out = Path::new(&out_dir).join(format!("{name}.rs"));
        println!("cargo:rerun-if-changed=migrations/{name}");
        thread::spawn(move || {
            let mut schemagen = Schemagen::new(dialect).migrations(format!("migrations/{name}"));
            if dialect == Dialect::Postgres {
                // A type of the app's own, made from an enum's text.
                schemagen = schemagen.forced_type(
                    ForcedType::converter("crate::WalletKind")
                        .include_expression(r"pg_required\.kind"),
                );
            }
            let generated = schemagen
                .generate_with_warnings()
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            for warning in &generated.warnings {
                println!("cargo:warning={name}: {warning}");
            }
            std::fs::write(&out, &generated.code).expect("the module written");
        })
    })
    .collect();
    for run in runs {
        run.join().expect("generated");
    }
}
