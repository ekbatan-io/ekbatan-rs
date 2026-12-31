//! Rust's side of the schemagen twin run (`scripts/schemagen-twins/run.sh`): each scenario's
//! migrations through this schemagen with the scenario's forced types, written in Python's TOML,
//! on each database, and per column what took it: rule N (a forced type `name =
//! "String(10NN)"`, here the type `RN`), a built-in kind, or the default mapping.

use std::path::{Path, PathBuf};

use ekbatan::Dialect;
use ekbatan_schemagen::{ForcedType, Kind, Nullability, Schemagen};

const DATABASES: [(&str, Dialect); 4] = [
    ("postgres", Dialect::Postgres),
    ("mysql", Dialect::MySql),
    ("mariadb", Dialect::MariaDb),
    ("sqlite", Dialect::Sqlite),
];

/// One `[[tool.ekbatan.schemagen.forced-types]]` entry as Rust's forced type.
fn forced_type(entry: &toml::Table) -> ForcedType {
    let text = |key: &str| entry.get(key).map(|v| v.as_str().expect("a string"));
    let name = text("name").expect("the twin scenarios use name only");
    let mut forced = if let Some(n) = name
        .strip_prefix("String(10")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        ForcedType::new(&format!("R{}", n.parse::<u32>().expect("String(10NN)")))
    } else {
        ForcedType::kind(match name {
            "Instant" => Kind::Instant,
            "LocalDateTime" => Kind::LocalDateTime,
            "json_column" => Kind::Json,
            "uuid_column" => Kind::Uuid,
            "Text" => Kind::Text,
            other => panic!("no Rust twin for name {other:?}"),
        })
    };
    if let Some(pattern) = text("include-expression") {
        forced = forced.include_expression(pattern);
    }
    if let Some(pattern) = text("include-types") {
        forced = forced.include_types(pattern);
    }
    if let Some(pattern) = text("exclude-expression") {
        forced = forced.exclude_expression(pattern);
    }
    if let Some(pattern) = text("exclude-types") {
        forced = forced.exclude_types(pattern);
    }
    forced.nullability(match text("nullability").unwrap_or("ALL") {
        "ALL" => Nullability::All,
        "NULL" => Nullability::Null,
        "NOT_NULL" => Nullability::NotNull,
        other => panic!("nullability {other:?}"),
    })
}

/// What a record field's type says took the column.
fn label(ty: &str, built_ins: bool) -> String {
    let ty = ty
        .strip_prefix("::core::option::Option<")
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or(ty);
    if ty
        .strip_prefix('R')
        .is_some_and(|n| n.parse::<u32>().is_ok())
    {
        return ty.to_owned();
    }
    match ty {
        "::ekbatan::Instant" => "Kind::Instant",
        "::ekbatan::serde_json::Value" => "Kind::Json",
        // PostgreSQL's UUID: the built-in's on, the default mapping's off (both DbUuid)
        "::ekbatan::DbUuid" if built_ins => "Kind::Uuid",
        _ => "default",
    }
    .to_owned()
}

/// `table.column label`, in the module's order.
fn labels(code: &str, built_ins: bool) -> Vec<String> {
    let mut table = "";
    let mut out = Vec::new();
    for line in code.lines() {
        if let Some(rest) = line.strip_prefix("/// A row of the `") {
            table = rest.split('`').next().unwrap_or("");
        } else if let Some(rest) = line.strip_prefix("    pub ")
            && let Some((field, ty)) = rest.split_once(": ")
        {
            let ty = ty.trim_end_matches(',');
            out.push(format!("{table}.{field} {}", label(ty, built_ins)));
        }
    }
    out
}

fn directory(name: &str) -> PathBuf {
    PathBuf::from(
        std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: run.sh sets it")),
    )
}

fn sorted_dirs(path: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the twin run's Rust side: scripts/schemagen-twins/run.sh"]
async fn twin_labels() {
    let scenarios = directory("SCHEMAGEN_TWINS_SCENARIOS");
    let out = directory("SCHEMAGEN_TWINS_OUT");
    std::fs::create_dir_all(&out).unwrap();
    for scenario in sorted_dirs(&scenarios) {
        let rules: toml::Table = std::fs::read_to_string(scenario.join("rules.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let settings = rules["tool"]["ekbatan"]["schemagen"].as_table().unwrap();
        let built_ins = settings
            .get("default-forced-types")
            .is_none_or(|v| v.as_bool().unwrap());
        let forced_types: Vec<ForcedType> = settings
            .get("forced-types")
            .map(|v| v.as_array().unwrap().as_slice())
            .unwrap_or_default()
            .iter()
            .map(|entry| forced_type(entry.as_table().unwrap()))
            .collect();
        let name = scenario.file_name().unwrap().to_str().unwrap();
        for (database, dialect) in DATABASES {
            let sql = scenario.join(format!("{database}.sql"));
            if !sql.exists() {
                continue;
            }
            let folder = out.join(format!("migrations-{name}-{database}"));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::copy(&sql, folder.join("V0001__tables.sql")).unwrap();
            let mut schemagen = Schemagen::new(dialect)
                .migrations(folder.to_str().unwrap())
                .default_forced_types(built_ins);
            for forced in &forced_types {
                schemagen = schemagen.forced_type(forced.clone());
            }
            let generated = schemagen.generate_with_warnings_async().await.unwrap();
            std::fs::remove_dir_all(&folder).unwrap();
            let lines = labels(&generated.code, built_ins);
            std::fs::write(
                out.join(format!("{name}-{database}.txt")),
                lines.join("\n") + "\n",
            )
            .unwrap();
            println!("rust: {name} on {database}: {} columns", lines.len());
        }
    }
}
