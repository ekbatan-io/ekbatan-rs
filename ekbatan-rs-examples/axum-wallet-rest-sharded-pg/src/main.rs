//! Serves the wallet API on `PORT` (8080), configured by the file `EKBATAN_CONFIG` names
//! (`ekbatan.json`). A plain `fn main`: the app is built on the blocking API first, then axum
//! serves it on a runtime of its own. Ctrl-C or SIGTERM (what Docker and Kubernetes send) stops
//! it: requests in flight finish, jobs stop, pools close.

use axum_wallet_rest_sharded_pg::app::App;
use ekbatan::EkbatanConfig;

fn main() -> Result<(), Box<dyn std::error::Error>> {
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
    let app = App::start(&config)?;

    // axum is async: it gets a runtime of its own, and each request's work runs off that
    // runtime's threads (`spawn_blocking`, in `web`).
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".to_owned());
    let http = tokio::runtime::Runtime::new()?;
    http.block_on(async {
        let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
        println!("wallet API on http://localhost:{port}/wallets");
        axum::serve(listener, app.router.clone())
            .with_graceful_shutdown(stop_signal())
            .await
    })?;

    app.stop();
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
