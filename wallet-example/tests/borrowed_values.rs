//! Queries take values the caller lends: `wallets::currency.eq(currency)` with `currency: &str`.
//! In a custom query, in the conditions of the `*_where` methods, in a spawned task, in an axum
//! handler and in the blocking handles, on the four databases. Until EKB-0384 every value had to
//! be owned (`currency.to_owned()`): a query that borrowed made futures Rust couldn't prove
//! `Send`, so none of this compiled.
mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use common::{GLOBAL, MEXICO, start};
use diesel::prelude::*;
use ekbatan::aio::AsyncRepository;
use ekbatan::{Clock, DbUuid, Dialect, Error, SystemClock};
use rust_decimal::Decimal;
use tower::ServiceExt;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;
use wallet_example::schema::{WalletsRecord, wallets};

/// A custom query on every shard's replica, with the currency the caller lends.
async fn in_currency(
    repo: &WalletRepository,
    owner: Uuid,
    currency: &str,
) -> Result<Vec<WalletsRecord>, Error> {
    repo.readonly_dbs()
        .load(
            wallets::table
                .filter(wallets::owner_id.eq(DbUuid(owner)))
                .filter(wallets::currency.eq(currency))
                .select(WalletsRecord::as_select()),
        )
        .await
}

/// An axum handler lending its request's currency to the query: axum needs the future `Send`.
async fn count_in(
    State((repo, owner)): State<(Arc<WalletRepository>, Uuid)>,
    Path(currency): Path<String>,
) -> String {
    let rows = in_currency(&repo, owner, &currency).await.unwrap();
    rows.len().to_string()
}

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

async fn scenario(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let repo = Arc::new(WalletRepository::new(registry.clone()));
    let owner = Uuid::new_v4();
    for (shard, currency) in [(GLOBAL, "EUR"), (MEXICO, "EUR"), (MEXICO, "JPY")] {
        let wallet =
            Wallet::create_wallet(shard, owner, currency, Decimal::ONE, SystemClock.instant())
                .build()
                .unwrap();
        repo.add(None, &wallet).await.unwrap();
    }
    let mine = || wallets::owner_id.eq(DbUuid(owner));
    // The values come from Strings made here, as a request's or a message's would.
    let (eur, jpy, usd) = (
        String::from("EUR"),
        String::from("JPY"),
        String::from("USD"),
    );

    assert_eq!(in_currency(&repo, owner, &eur).await.unwrap().len(), 2);
    // The docs' spelling, with the row type named.
    let per_shard = repo
        .readonly_dbs()
        .get_results::<i64, _>(
            wallets::table
                .filter(mine())
                .filter(wallets::currency.eq(eur.as_str()))
                .count(),
        )
        .await
        .unwrap();
    assert_eq!((per_shard.len(), per_shard.iter().sum::<i64>()), (2, 2));
    let mut db = repo.db(MEXICO).unwrap();
    let rows: Vec<WalletsRecord> = db
        .load(
            wallets::table
                .filter(mine())
                .filter(wallets::currency.eq(jpy.as_str()))
                .select(WalletsRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let count = db
        .get_result::<i64, _>(
            wallets::table
                .filter(mine())
                .filter(wallets::currency.eq(jpy.as_str()))
                .count(),
        )
        .await
        .unwrap();
    assert_eq!(count, 1);
    let none: Option<WalletsRecord> = db
        .get_optional(
            wallets::table
                .filter(mine())
                .filter(wallets::currency.eq(usd.as_str()))
                .select(WalletsRecord::as_select()),
        )
        .await
        .unwrap();
    assert!(none.is_none());
    let changed = db
        .execute(
            diesel::update(
                wallets::table
                    .filter(mine())
                    .filter(wallets::currency.eq(jpy.as_str())),
            )
            .set(wallets::currency.eq(usd.as_str())),
        )
        .await
        .unwrap();
    assert_eq!(changed, 1);
    say(
        "custom queries: load and get_results on every shard; load, get_result, get_optional, execute on one",
    );

    assert_eq!(
        repo.find_all_where(mine().and(wallets::currency.eq(eur.as_str())))
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        repo.count_where(mine().and(wallets::currency.eq(usd.as_str())))
            .await
            .unwrap(),
        1
    );
    assert!(
        repo.exists_where(mine().and(wallets::currency.eq(usd.as_str())))
            .await
            .unwrap()
    );
    assert!(
        !repo
            .exists_where(mine().and(wallets::currency.eq(jpy.as_str())))
            .await
            .unwrap()
    );
    assert!(
        repo.find_one_where(mine().and(wallets::currency.eq(usd.as_str())))
            .await
            .unwrap()
            .is_some()
    );
    say("find_all_where, count_where, exists_where, find_one_where");

    let spawned = tokio::spawn({
        let repo = repo.clone();
        async move {
            let currency = String::from("EUR");
            in_currency(&repo, owner, &currency)
                .await
                .map(|rows| rows.len())
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(spawned, 2);
    let app = Router::new()
        .route("/wallets/{currency}", get(count_in))
        .with_state((repo.clone(), owner));
    let response = app
        .oneshot(Request::get("/wallets/EUR").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64)
        .await
        .unwrap();
    assert_eq!(&body[..], b"2");
    say("a spawned task and an axum handler, each lending a String of its own");

    let blocking = registry.blocking();
    let (found, changed) = tokio::task::spawn_blocking(move || {
        let (usd, jpy) = (String::from("USD"), String::from("JPY"));
        let mine = || wallets::owner_id.eq(DbUuid(owner));
        let mut db = blocking.primary(MEXICO)?;
        let rows: Vec<WalletsRecord> = db.load(
            wallets::table
                .filter(mine())
                .filter(wallets::currency.eq(usd.as_str()))
                .select(WalletsRecord::as_select()),
        )?;
        let changed = db.execute(
            diesel::update(
                wallets::table
                    .filter(mine())
                    .filter(wallets::currency.eq(usd.as_str())),
            )
            .set(wallets::currency.eq(jpy.as_str())),
        )?;
        Ok::<_, Error>((rows.len(), changed))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!((found, changed), (1, 1));
    say("the blocking Db, from blocking code: load and execute");

    registry.close().await;
}
