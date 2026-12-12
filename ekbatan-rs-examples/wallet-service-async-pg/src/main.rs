//! `cargo run -p wallet-service-async-pg`: one wallet's life, told step by step.
//!
//! The settings are the example's `ekbatan.toml` (or the file `EKBATAN_CONFIG` names). With
//! `DATABASE_URL` set (a `jdbc:postgresql://` URL, with `DATABASE_USER` and `DATABASE_PASSWORD`),
//! the file is read as it is and the story runs on that database. Without it, a throwaway
//! PostgreSQL starts in Docker, fills the file's three placeholders, and is removed at the end.

use ekbatan::EkbatanConfig;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

/// The example's own config file, wherever `cargo run` is started from.
const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekbatan.toml");

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("EKBATAN_CONFIG").unwrap_or_else(|_| CONFIG.to_owned());
    // Held to the end of `main`: dropping it removes the throwaway database.
    let mut _throwaway = None;
    let config = if std::env::var_os("DATABASE_URL").is_some() {
        EkbatanConfig::load(&path)?
    } else {
        println!("no DATABASE_URL: starting a throwaway PostgreSQL in Docker");
        let container = Postgres::default().with_tag("17-alpine").start().await?;
        let port = container.get_host_port_ipv4(5432).await?;
        _throwaway = Some(container);
        // The throwaway's address and login fill the file's placeholders through the lookup,
        // not the environment; any other variable the file names still comes from it.
        let url = format!("jdbc:postgresql://127.0.0.1:{port}/postgres");
        EkbatanConfig::load_with_env(&path, &|name| match name {
            "DATABASE_URL" => Some(url.clone()),
            "DATABASE_USER" | "DATABASE_PASSWORD" => Some("postgres".to_owned()),
            _ => std::env::var(name).ok(),
        })?
    };
    wallet_service_async_pg::story::run(&config, |line| println!("{line}")).await?;
    Ok(())
}
