//! What `add` and `update` give back on each database (docs/reference/multi-database.md, "What the
//! framework does differently per database", and each dialect page's `RETURNING` row): the row as
//! the database stored it where the framework reads it back with `RETURNING` - PostgreSQL's
//! inserts and updates, MariaDB's inserts - and elsewhere the model as given (`add`) or the
//! model's next version (`update`). A trigger that changes the row on its way in shows which: it
//! writes its own currency, which only a row read back can carry.

use ekbatan::aio::AsyncRepository;
use ekbatan::{Clock, Dialect, Model, Persistable, ShardIdentifier, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

mod common;

use common::{MEXICO, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

/// Triggers that store `INS` as the currency of an inserted wallet and `UPD` as that of an
/// updated one, whatever the statement wrote.
fn triggers(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => {
            "CREATE FUNCTION rewrite_currency() RETURNS trigger AS $$ BEGIN \
               NEW.currency := CASE WHEN TG_OP = 'INSERT' THEN 'INS' ELSE 'UPD' END; \
               RETURN NEW; \
             END $$ LANGUAGE plpgsql; \
             CREATE TRIGGER rewrite_currency BEFORE INSERT OR UPDATE ON wallets \
               FOR EACH ROW EXECUTE FUNCTION rewrite_currency();"
        }
        Dialect::MySql | Dialect::MariaDb => {
            "CREATE TRIGGER wallets_inserted BEFORE INSERT ON wallets \
               FOR EACH ROW SET NEW.currency = 'INS'; \
             CREATE TRIGGER wallets_updated BEFORE UPDATE ON wallets \
               FOR EACH ROW SET NEW.currency = 'UPD';"
        }
        // SQLite's triggers can't change the row on its way in: one after it, in the same
        // statement, changes it instead.
        Dialect::Sqlite => {
            "CREATE TRIGGER wallets_inserted AFTER INSERT ON wallets BEGIN \
               UPDATE wallets SET currency = 'INS' WHERE id = NEW.id; END; \
             CREATE TRIGGER wallets_updated AFTER UPDATE OF balance ON wallets BEGIN \
               UPDATE wallets SET currency = 'UPD' WHERE id = NEW.id; END;"
        }
    }
}

fn open(shard: ShardIdentifier, balance: Decimal) -> Wallet {
    Wallet::create_wallet(shard, Uuid::new_v4(), "MXN", balance, SystemClock.instant())
        .build()
        .expect("a valid wallet")
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    cluster.run_sql(MEXICO, triggers(dialect)).await;
    let wallets = WalletRepository::new(registry);
    let inserts_return_the_row = matches!(dialect, Dialect::Postgres | Dialect::MariaDb);
    let updates_return_the_row = dialect == Dialect::Postgres;

    // add
    let given = open(MEXICO, Decimal::ONE);
    let added = wallets.add(None, &given).await.expect("adds");
    let stored = wallets.get_by_id(given.id()).await.expect("reads");
    assert_eq!(stored.currency(), "INS", "the trigger ran");
    if inserts_return_the_row {
        assert_eq!(added, stored, "add gives back the row as stored");
    } else {
        assert_eq!(added, given, "add gives back the model as given");
    }

    // add_all
    let batch = vec![open(MEXICO, Decimal::TWO), open(MEXICO, Decimal::TEN)];
    let mut added_all = wallets.add_all(None, &batch).await.expect("adds");
    added_all.sort_by_key(|wallet| *wallet.balance());
    let expected: Vec<&str> = if inserts_return_the_row {
        vec!["INS", "INS"]
    } else {
        vec!["MXN", "MXN"]
    };
    assert_eq!(
        added_all
            .iter()
            .map(|w| w.currency().as_str())
            .collect::<Vec<_>>(),
        expected
    );

    // update
    let richer = stored
        .copy()
        .balance(Decimal::new(150, 0))
        .build()
        .expect("a valid wallet");
    let updated = wallets.update(None, &richer).await.expect("updates");
    let stored = wallets.get_by_id(given.id()).await.expect("reads");
    assert_eq!(stored.currency(), "UPD", "the trigger ran");
    if updates_return_the_row {
        assert_eq!(updated, stored, "update gives back the row as stored");
    } else {
        assert_eq!(
            updated,
            richer.next_version(),
            "update gives back the model's next version"
        );
    }

    // update_all
    let mut read: Vec<Wallet> = Vec::new();
    for wallet in &batch {
        read.push(wallets.get_by_id(wallet.id()).await.expect("reads"));
    }
    let doubled: Vec<Wallet> = read
        .iter()
        .map(|w| {
            w.copy()
                .balance(*w.balance() * Decimal::TWO)
                .build()
                .expect("a valid wallet")
        })
        .collect();
    let updated_all = wallets.update_all(None, &doubled).await.expect("updates");
    let expected = if updates_return_the_row { "UPD" } else { "INS" };
    assert!(
        updated_all.iter().all(|w| w.currency() == expected),
        "{dialect:?}: {:?}",
        updated_all.iter().map(|w| w.currency()).collect::<Vec<_>>()
    );
    println!(
        "[{dialect:?}] add gives back {}, update {}",
        if inserts_return_the_row {
            "the row as stored"
        } else {
            "the model as given"
        },
        if updates_return_the_row {
            "the row as stored"
        } else {
            "the model's next version"
        }
    );
}
