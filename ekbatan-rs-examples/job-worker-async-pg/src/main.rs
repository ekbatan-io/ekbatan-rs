//! Runs the worker until Ctrl-C or SIGTERM, configured by the file `EKBATAN_CONFIG` names
//! (`ekbatan.json`), on the async API: the app's own tokio runtime.

use ekbatan::EkbatanConfig;
use job_worker_async_pg::app::Worker;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Logs to stderr: `info` unless RUST_LOG says otherwise (RUST_LOG=ekbatan=debug, ...).
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("info,sqlx::postgres::notice=warn")
            }),
        )
        .init();
    let path = std::env::var("EKBATAN_CONFIG").unwrap_or_else(|_| "ekbatan.json".to_owned());
    let config = EkbatanConfig::load_json(&path)?;
    let worker = Worker::start(&config).await?;
    println!("worker running: wallet-report every 5s, wallet-stipend every 2s; Ctrl-C stops it");

    stop_signal().await;
    println!("stopping: running jobs finish first");
    worker.stop().await;
    Ok(())
}

/// Ctrl-C (SIGINT) or SIGTERM, whichever comes first.
async fn stop_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("a SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
