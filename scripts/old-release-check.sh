#!/usr/bin/env bash
# Runs wallet-example's old_history test with the release before Flyway's history table
# (EKB-0102, commit e49cf37) writing the old migration history itself, and starting again after
# the move, as an instance of it would during a rolling deploy. Without this, the test writes the
# old tables itself, as that release leaves them. Needs Docker, as the test does.
#
#   scripts/old-release-check.sh
#   CARGO_NET_OFFLINE=true scripts/old-release-check.sh    # from cargo's cache only
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
work=$(mktemp -d "${TMPDIR:-/tmp}/ekbatan-old-release.XXXXXX")
trap 'rm -rf "$work"' EXIT

git -C "$repo" archive e49cf37 | tar -x -C "$work"

# A command-line runner for that release, printing its log lines.
perl -0pi -e 's/\[dev-dependencies\]\ntokio = \{ workspace = true \}/[dev-dependencies]\ntokio = { workspace = true }\ntracing-subscriber = { workspace = true }/' \
    "$work/ekbatan/Cargo.toml"
mkdir -p "$work/ekbatan/examples"
cat > "$work/ekbatan/examples/old_runner.rs" <<'RUST'
//! `old_runner <migrate|repair> <postgres|mysql|mariadb> <url> <user> <password> <folder>`:
//! prints `OK <result>` or `ERR <error>`; the log goes to stderr.

use ekbatan::migration::Migrator;
use ekbatan::{DataSourceConfig, Dialect, ShardIdentifier};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter("info")
        .init();
    let args: Vec<String> = std::env::args().collect();
    let dialect = match args[2].as_str() {
        "postgres" => Dialect::Postgres,
        "mysql" => Dialect::MySql,
        "mariadb" => Dialect::MariaDb,
        other => panic!("unknown dialect {other}"),
    };
    let mut config = DataSourceConfig::new(dialect, args[3].clone(), 1);
    config.username = Some(args[4].clone());
    config.password = (!args[5].is_empty()).then(|| args[5].clone());
    let builder = Migrator::builder()
        .with_target(Migrator::target(ShardIdentifier::new(0, 0), config))
        .locations([args[6].as_str()]);
    let outcome = match args[1].as_str() {
        "migrate" => builder.migrate().await.map(|r| format!("{r:?}")),
        "repair" => builder.repair().await.map(|r| format!("{r:?}")),
        other => panic!("unknown command {other}"),
    };
    match outcome {
        Ok(result) => println!("OK {result}"),
        Err(error) => {
            println!("ERR {error}");
            std::process::exit(1);
        }
    }
}
RUST

(cd "$work" && cargo build -p ekbatan --example old_runner)
EKBATAN_OLD_RELEASE="$work/target/debug/examples/old_runner" \
    cargo test --manifest-path "$repo/Cargo.toml" -p wallet-example --test old_history
