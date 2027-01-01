//! going-to-production's "Cap the load", run: a burst of requests bigger than the pool. Without a
//! cap every request waits for a connection, and those that get none fail only after
//! `pool_timeout`. With tower's `GlobalConcurrencyLimitLayer` in front, and `LoadShedLayer` so a
//! request past the cap is refused rather than queued, the requests past the cap get a 503 at
//! once, never touching the pool. A full pool (`Error::Pool`) is a 503 with `Retry-After` too.
//!
//! The pool is the bottleneck here, not the database, so the same holds on all four.

mod common;

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::error_handling::HandleErrorLayer;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use common::{Cluster, GLOBAL, start};
use diesel::sql_types::Text;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};
use tower::limit::GlobalConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower::{BoxError, ServiceBuilder, ServiceExt};

const POOL: u32 = 2;
const CAP: usize = 4;
const BURST: usize = 10;
const POOL_TIMEOUT: Duration = Duration::from_secs(2);

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    scenario(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    scenario(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    scenario(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    scenario(Dialect::Sqlite).await;
}

/// The app's error as a response: a full pool is the one worth a retry.
struct AppError(Error);

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self.0 {
            Error::Pool(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::RETRY_AFTER, "1")],
            )
                .into_response(),
            _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

/// Two endpoints that each need a connection for a moment, as a service's endpoints do. There are
/// two so the burst shows that one cap counts the requests of every route: axum puts a layer on
/// each route separately, which is why the page names `GlobalConcurrencyLimitLayer`.
fn router(provider: ConnectionProvider) -> Router {
    let read = move || {
        let provider = provider.clone();
        async move {
            provider
                .db()
                .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>("'ok'")))
                .await
                .map_err(AppError)
        }
    };
    Router::new()
        .route("/a", get(read.clone()))
        .route("/b", get(read))
}

/// The cap, as the page shows it.
fn capped(router: Router, cap: usize) -> Router {
    router.layer(
        ServiceBuilder::new()
            .layer(HandleErrorLayer::new(|_: BoxError| async {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(header::RETRY_AFTER, "1")],
                )
            }))
            .layer(LoadShedLayer::new())
            .layer(GlobalConcurrencyLimitLayer::new(cap)),
    )
}

async fn scenario(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");

    let answers = burst(&cluster, router).await;
    assert!(
        answers
            .iter()
            .all(|(status, _)| *status == StatusCode::SERVICE_UNAVAILABLE)
    );
    assert!(
        answers.iter().all(|(_, took)| *took >= POOL_TIMEOUT),
        "without a cap, every request waits for the pool: {answers:?}"
    );
    say("no cap: all 10 requests waited pool_timeout (2 s) for the pool, then a 503");

    let answers = burst(&cluster, |provider| capped(router(provider), CAP)).await;
    let fast: Vec<_> = answers
        .iter()
        .filter(|(_, took)| *took < Duration::from_millis(500))
        .collect();
    assert_eq!(fast.len(), BURST - CAP, "{answers:?}");
    assert!(
        fast.iter()
            .all(|(status, _)| *status == StatusCode::SERVICE_UNAVAILABLE)
    );
    assert!(
        answers
            .iter()
            .filter(|(_, took)| *took >= POOL_TIMEOUT)
            .count()
            == CAP,
        "{answers:?}"
    );
    say("cap of 4 over two routes: 6 requests refused at once (503), 4 waited for the pool");
}

/// Both of the pool's connections held for longer than `pool_timeout`, then `BURST` requests at
/// once: each one's status and how long it took.
async fn burst(
    cluster: &Cluster,
    app: impl Fn(ConnectionProvider) -> Router,
) -> Vec<(StatusCode, Duration)> {
    let provider = ConnectionProvider::from_config(&DataSourceConfig {
        maximum_pool_size: POOL,
        pool_timeout: Some(POOL_TIMEOUT),
        ..cluster.config(GLOBAL)
    })
    .unwrap();
    let mut holders = Vec::new();
    for _ in 0..POOL {
        let provider = provider.clone();
        holders.push(tokio::spawn(async move {
            provider
                .db()
                .with_connection(async |_| {
                    tokio::time::sleep(POOL_TIMEOUT + Duration::from_secs(1)).await;
                    Ok(())
                })
                .await
                .unwrap();
        }));
    }
    while provider.size() < POOL || provider.idle() > 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let router = app(provider.clone());
    let mut requests = Vec::new();
    for n in 0..BURST {
        let router = router.clone();
        let path = if n % 2 == 0 { "/a" } else { "/b" };
        requests.push(tokio::spawn(async move {
            let started = Instant::now();
            let response = router
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            if response.status() == StatusCode::SERVICE_UNAVAILABLE {
                assert_eq!(response.headers()[header::RETRY_AFTER], "1");
            }
            (response.status(), started.elapsed())
        }));
    }
    let mut answers = Vec::new();
    for request in requests {
        answers.push(request.await.unwrap());
    }
    for holder in holders {
        holder.await.unwrap();
    }
    provider.close().await;
    answers
}
