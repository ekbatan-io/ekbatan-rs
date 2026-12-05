//! The ready-made methods on Diesel (docs/DIESEL-REWRITE.md, step 5), on each database: every
//! method of `AsyncDieselRepository` against the wallets table, through a `DieselTable` impl
//! written here the way schemagen will generate it.

mod common;

use chrono::NaiveDateTime;
use common::{GLOBAL, MEXICO, start};
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Numeric, Text, Timestamp};
use diesel_async::RunQueryDsl;
use ekbatan::aio::{AsyncDieselRepository, DieselDb};
use ekbatan::repository::update_all_sql;
use ekbatan::{
    AbstractRepository, AnyConnection, Clock, Condition, DbDecimal, DbUuid, DbUuidSql, Dialect,
    DieselTable, Error, Model, MultiBackend, Persistable, ShardIdentifier, ShardedId, SystemClock,
    repository,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Wallet, WalletBuilder, WalletState};

// ---- What schemagen will generate for the wallets table. ----

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::DbUuidSql;

    wallets (id) {
        id -> DbUuidSql,
        version -> BigInt,
        state -> Text,
        owner_id -> DbUuidSql,
        currency -> Text,
        balance -> Numeric,
        created_date -> Timestamp,
        updated_date -> Timestamp,
    }
}

#[derive(Clone, Debug, PartialEq, Queryable, Selectable, QueryableByName)]
#[diesel(table_name = wallets)]
pub struct WalletsRecord {
    pub id: DbUuid,
    pub version: i64,
    pub state: String,
    pub owner_id: DbUuid,
    pub currency: String,
    pub balance: Decimal,
    pub created_date: NaiveDateTime,
    pub updated_date: NaiveDateTime,
}

/// Every column, as a `RETURNING` reads it: DECIMAL as `DbDecimal`, which each database's
/// connection can read (rust_decimal can't on MariaDB's).
type Returned = (
    DbUuid,
    i64,
    String,
    DbUuid,
    String,
    DbDecimal,
    NaiveDateTime,
    NaiveDateTime,
);

const COLUMNS: (
    wallets::id,
    wallets::version,
    wallets::state,
    wallets::owner_id,
    wallets::currency,
    wallets::balance,
    wallets::created_date,
    wallets::updated_date,
) = (
    wallets::id,
    wallets::version,
    wallets::state,
    wallets::owner_id,
    wallets::currency,
    wallets::balance,
    wallets::created_date,
    wallets::updated_date,
);

impl WalletsRecord {
    fn from_returned(row: Returned) -> Self {
        WalletsRecord {
            id: row.0,
            version: row.1,
            state: row.2,
            owner_id: row.3,
            currency: row.4,
            balance: row.5.0,
            created_date: row.6,
            updated_date: row.7,
        }
    }

    /// Every column's value, DECIMAL bound as `DbDecimal`.
    #[allow(clippy::type_complexity)]
    fn values(
        &self,
    ) -> (
        diesel::dsl::Eq<wallets::id, DbUuid>,
        diesel::dsl::Eq<wallets::version, i64>,
        diesel::dsl::Eq<wallets::state, String>,
        diesel::dsl::Eq<wallets::owner_id, DbUuid>,
        diesel::dsl::Eq<wallets::currency, String>,
        diesel::dsl::Eq<wallets::balance, DbDecimal>,
        diesel::dsl::Eq<wallets::created_date, NaiveDateTime>,
        diesel::dsl::Eq<wallets::updated_date, NaiveDateTime>,
    ) {
        (
            wallets::id.eq(self.id),
            wallets::version.eq(self.version),
            wallets::state.eq(self.state.clone()),
            wallets::owner_id.eq(self.owner_id),
            wallets::currency.eq(self.currency.clone()),
            wallets::balance.eq(DbDecimal(self.balance)),
            wallets::created_date.eq(self.created_date),
            wallets::updated_date.eq(self.updated_date),
        )
    }

    /// Every column but `id`, the version raised: an UPDATE's SET.
    #[allow(clippy::type_complexity)]
    fn changes(
        &self,
        current_version: i64,
    ) -> (
        diesel::dsl::Eq<wallets::version, i64>,
        diesel::dsl::Eq<wallets::state, String>,
        diesel::dsl::Eq<wallets::owner_id, DbUuid>,
        diesel::dsl::Eq<wallets::currency, String>,
        diesel::dsl::Eq<wallets::balance, DbDecimal>,
        diesel::dsl::Eq<wallets::created_date, NaiveDateTime>,
        diesel::dsl::Eq<wallets::updated_date, NaiveDateTime>,
    ) {
        (
            wallets::version.eq(current_version + 1),
            wallets::state.eq(self.state.clone()),
            wallets::owner_id.eq(self.owner_id),
            wallets::currency.eq(self.currency.clone()),
            wallets::balance.eq(DbDecimal(self.balance)),
            wallets::created_date.eq(self.created_date),
            wallets::updated_date.eq(self.updated_date),
        )
    }
}

const ALL_COLUMNS: &[&str] = &[
    "id",
    "version",
    "state",
    "owner_id",
    "currency",
    "balance",
    "created_date",
    "updated_date",
];

impl DieselTable for WalletsRecord {
    const TABLE: &'static str = "wallets";
    type Table = wallets::table;

    async fn insert(db: &mut DieselDb<'_>, records: &[Self]) -> Result<usize, Error> {
        // A multi-row INSERT runs on each database's own connection: the multi-connection can't
        // write one (its DEFAULT-keyword handling differs between them).
        let rows: Vec<_> = records.iter().map(WalletsRecord::values).collect();
        let insert = diesel::insert_into(wallets::table).values(rows);
        db.with_connection(async move |connection| match connection {
            AnyConnection::Postgresql(connection) => Ok(insert.execute(connection).await?),
            AnyConnection::Mysql(connection) => Ok(insert.execute(connection).await?),
            AnyConnection::Mariadb(connection) => Ok(insert.execute(connection).await?),
        })
        .await
    }

    async fn insert_returning(db: &mut DieselDb<'_>, records: &[Self]) -> Result<Vec<Self>, Error> {
        let rows: Vec<_> = records.iter().map(WalletsRecord::values).collect();
        let insert = diesel::insert_into(wallets::table).values(rows);
        let returned: Vec<Returned> = db
            .with_connection(async move |connection| match connection {
                AnyConnection::Postgresql(connection) => {
                    Ok(insert.returning(COLUMNS).get_results(connection).await?)
                }
                AnyConnection::Mariadb(connection) => {
                    Ok(insert.returning(COLUMNS).get_results(connection).await?)
                }
                AnyConnection::Mysql(_) => Err(Error::Unexpected(
                    "MySQL has no RETURNING; insert, then use the model as given".to_owned(),
                )),
            })
            .await?;
        Ok(returned
            .into_iter()
            .map(WalletsRecord::from_returned)
            .collect())
    }

    async fn update(
        db: &mut DieselDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> Result<usize, Error> {
        db.execute(
            diesel::update(
                wallets::table
                    .filter(wallets::id.eq(DbUuid(id)))
                    .filter(wallets::version.eq(current_version)),
            )
            .set(record.changes(current_version)),
        )
        .await
    }

    async fn update_returning(
        db: &mut DieselDb<'_>,
        record: &Self,
        id: Uuid,
        current_version: i64,
    ) -> Result<Option<Self>, Error> {
        let update = diesel::update(
            wallets::table
                .filter(wallets::id.eq(DbUuid(id)))
                .filter(wallets::version.eq(current_version)),
        )
        .set(record.changes(current_version));
        db.with_connection(async move |connection| match connection {
            AnyConnection::Postgresql(connection) => Ok(update
                .returning(COLUMNS)
                .get_result::<Returned>(connection)
                .await
                .optional()?
                .map(WalletsRecord::from_returned)),
            _ => Err(Error::Unexpected(
                "only PostgreSQL's UPDATE has RETURNING".to_owned(),
            )),
        })
        .await
    }

    async fn update_all(db: &mut DieselDb<'_>, records: &[Self]) -> Result<usize, Error> {
        let sql = update_all_sql(db.dialect(), "wallets", ALL_COLUMNS, records.len(), false);
        let mut query = diesel::sql_query(sql).into_boxed::<MultiBackend>();
        for record in records {
            query = query
                .bind::<DbUuidSql, _>(record.id)
                .bind::<BigInt, _>(record.version)
                .bind::<Text, _>(record.state.clone())
                .bind::<DbUuidSql, _>(record.owner_id)
                .bind::<Text, _>(record.currency.clone())
                .bind::<Numeric, _>(DbDecimal(record.balance))
                .bind::<Timestamp, _>(record.created_date)
                .bind::<Timestamp, _>(record.updated_date);
        }
        db.execute(query).await
    }

    async fn update_all_returning(
        db: &mut DieselDb<'_>,
        records: &[Self],
    ) -> Result<Vec<Self>, Error> {
        let sql = update_all_sql(db.dialect(), "wallets", ALL_COLUMNS, records.len(), true);
        let mut query = diesel::sql_query(sql).into_boxed::<diesel::pg::Pg>();
        for record in records {
            query = query
                .bind::<DbUuidSql, _>(record.id)
                .bind::<BigInt, _>(record.version)
                .bind::<Text, _>(record.state.clone())
                .bind::<DbUuidSql, _>(record.owner_id)
                .bind::<Text, _>(record.currency.clone())
                .bind::<Numeric, _>(DbDecimal(record.balance))
                .bind::<Timestamp, _>(record.created_date)
                .bind::<Timestamp, _>(record.updated_date);
        }
        db.with_connection(async move |connection| match connection {
            AnyConnection::Postgresql(connection) => {
                Ok(query.load::<WalletsRecord>(connection).await?)
            }
            _ => Err(Error::Unexpected(
                "only PostgreSQL's UPDATE has RETURNING".to_owned(),
            )),
        })
        .await
    }

    async fn find_by_id(db: &mut DieselDb<'_>, id: Uuid) -> Result<Option<Self>, Error> {
        db.get_optional(
            wallets::table
                .filter(wallets::id.eq(DbUuid(id)))
                .filter(wallets::state.ne(String::from("DELETED")))
                .select(WalletsRecord::as_select()),
        )
        .await
    }

    async fn find_by_ids(db: &mut DieselDb<'_>, ids: Vec<Uuid>) -> Result<Vec<Self>, Error> {
        let ids: Vec<DbUuid> = ids.into_iter().map(DbUuid).collect();
        db.load(
            wallets::table
                .filter(wallets::id.eq_any(ids))
                .filter(wallets::state.ne(String::from("DELETED")))
                .select(WalletsRecord::as_select()),
        )
        .await
    }

    async fn exists_by_id(db: &mut DieselDb<'_>, id: Uuid) -> Result<bool, Error> {
        db.get_result(diesel::select(diesel::dsl::exists(
            wallets::table
                .filter(wallets::id.eq(DbUuid(id)))
                .filter(wallets::state.ne(String::from("DELETED"))),
        )))
        .await
    }

    async fn find_all(db: &mut DieselDb<'_>) -> Result<Vec<Self>, Error> {
        db.load(
            wallets::table
                .filter(wallets::state.ne(String::from("DELETED")))
                .select(WalletsRecord::as_select()),
        )
        .await
    }

    async fn count_all(db: &mut DieselDb<'_>) -> Result<i64, Error> {
        db.get_result(
            wallets::table
                .filter(wallets::state.ne(String::from("DELETED")))
                .count(),
        )
        .await
    }

    async fn find_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> Result<Vec<Self>, Error> {
        db.load(
            wallets::table
                .filter(condition)
                .filter(wallets::state.ne(String::from("DELETED")))
                .select(WalletsRecord::as_select()),
        )
        .await
    }

    async fn count_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> Result<i64, Error> {
        db.get_result(
            wallets::table
                .filter(condition)
                .filter(wallets::state.ne(String::from("DELETED")))
                .count(),
        )
        .await
    }

    async fn exists_where<P: Condition<Self::Table>>(
        db: &mut DieselDb<'_>,
        condition: P,
    ) -> Result<bool, Error> {
        // `SELECT 1 ... LIMIT 1`: the answer of Java's `fetchExists`, stopping at the first row.
        let first = db
            .get_optional::<i32, _>(
                wallets::table
                    .filter(condition)
                    .filter(wallets::state.ne(String::from("DELETED")))
                    .select(diesel::dsl::sql::<diesel::sql_types::Integer>("1"))
                    .limit(1),
            )
            .await?;
        Ok(first.is_some())
    }
}

// ---- The repository, as an app writes it. ----

#[repository(sharding = EmbeddedBits)]
pub struct WalletRepository;

impl AbstractRepository for WalletRepository {
    type Persistable = Wallet;
    type Record = WalletsRecord;

    fn from_record(record: WalletsRecord) -> Result<Wallet, Error> {
        let state = WalletState::parse(&record.state)
            .ok_or_else(|| Error::Mapping(format!("unknown wallet state {:?}", record.state)))?;
        WalletBuilder::new()
            .id(ShardedId::from_uuid(record.id.0))
            .version(record.version)
            .state(state)
            .owner_id(record.owner_id.0)
            .currency(record.currency)
            .balance(record.balance)
            .created_date(record.created_date.and_utc())
            .updated_date(record.updated_date.and_utc())
            .build()
    }

    fn to_record(wallet: &Wallet) -> WalletsRecord {
        WalletsRecord {
            id: DbUuid(wallet.id().uuid()),
            version: wallet.version(),
            state: wallet.state().as_str().to_owned(),
            owner_id: DbUuid(*wallet.owner_id()),
            currency: wallet.currency().clone(),
            balance: *wallet.balance(),
            created_date: wallet.created_date().naive_utc(),
            updated_date: wallet.updated_date().naive_utc(),
        }
    }
}

// ---- The scenario. ----

fn open(shard: ShardIdentifier, owner: Uuid, balance: i64) -> Wallet {
    Wallet::create_wallet(
        shard,
        owner,
        "EUR",
        Decimal::new(balance, 0),
        SystemClock.instant(),
    )
    .build()
    .unwrap()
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

async fn scenario(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = WalletRepository::new(registry.clone());
    let owner = Uuid::new_v4();
    let mine = || wallets::owner_id.eq(DbUuid(owner));

    // add / get_by_id
    let global = open(GLOBAL, owner, 100);
    assert_eq!(wallets.add(None, &global).await.unwrap(), global);
    assert_eq!(wallets.get_by_id(global.id()).await.unwrap(), global);
    say("add + get_by_id: the wallet reads back equal");

    // add_all on one shard, add_all_no_result / add_no_result
    let (a, b) = (open(MEXICO, owner, 10), open(MEXICO, owner, 20));
    let added = wallets
        .add_all(None, &[a.clone(), b.clone()])
        .await
        .unwrap();
    assert_eq!(added, [a.clone(), b.clone()]);
    let c = open(MEXICO, owner, 30);
    wallets.add_no_result(None, &c).await.unwrap();
    let (d, e) = (open(GLOBAL, owner, 40), open(GLOBAL, owner, 50));
    wallets
        .add_all_no_result(None, &[d.clone(), e.clone()])
        .await
        .unwrap();
    let mixed = wallets
        .add_all(None, &[open(GLOBAL, owner, 1), open(MEXICO, owner, 1)])
        .await
        .unwrap_err();
    assert!(matches!(mixed, Error::CrossShard { .. }), "{mixed}");
    say("add_all, add_no_result, add_all_no_result; models on two shards refused (CrossShard)");

    // reads across shards
    let mut found = wallets
        .find_all_by_ids(&[*a.id(), *global.id(), *d.id(), *a.id()])
        .await
        .unwrap();
    found.sort_by_key(|w| *w.balance());
    assert_eq!(found, [a.clone(), d.clone(), global.clone()]);
    assert!(wallets.exists_by_id(c.id()).await.unwrap());
    assert!(
        !wallets
            .exists_by_id(&ShardedId::generate(GLOBAL))
            .await
            .unwrap()
    );
    assert_eq!(wallets.count_where(mine()).await.unwrap(), 6);
    assert!(wallets.count().await.unwrap() >= 6);
    say("find_all_by_ids (two shards, a repeat id), exists_by_id, count_where = 6, count");

    // typed conditions
    let rich = wallets
        .find_all_where(mine().and(wallets::balance.ge(Decimal::new(40, 0))))
        .await
        .unwrap();
    assert_eq!(rich.len(), 3);
    let one = wallets
        .find_one_where(mine().and(wallets::balance.eq(Decimal::new(30, 0))))
        .await
        .unwrap();
    assert_eq!(one, Some(c.clone()));
    let too_many = wallets.find_one_where(mine()).await.unwrap_err();
    assert!(matches!(too_many, Error::TooManyRows { .. }), "{too_many}");
    assert!(
        wallets
            .exists_where(mine().and(wallets::currency.eq("EUR")))
            .await
            .unwrap()
    );
    assert!(
        !wallets
            .exists_where(mine().and(wallets::currency.eq("JPY")))
            .await
            .unwrap()
    );
    say("find_all_where (balance >= 40: 3), find_one_where, TooManyRows, exists_where");

    // update with the version check
    let deposited = global.deposit(Decimal::new(5, 0)).unwrap();
    let saved = wallets.update(None, &deposited).await.unwrap();
    assert_eq!(saved.version(), global.version() + 1);
    assert_eq!(*saved.balance(), Decimal::new(105, 0));
    assert_eq!(wallets.get_by_id(global.id()).await.unwrap(), saved);
    let stale = wallets.update(None, &deposited).await.unwrap_err();
    assert!(matches!(stale, Error::StaleRecord { .. }), "{stale}");
    let stale = wallets
        .update_no_result(None, &deposited)
        .await
        .unwrap_err();
    assert!(matches!(stale, Error::StaleRecord { .. }), "{stale}");
    wallets
        .update_no_result(None, &saved.deposit(Decimal::new(1, 0)).unwrap())
        .await
        .unwrap();
    say(
        "update raises the version; a stale copy is refused (StaleRecord), also by update_no_result",
    );

    // update_all with the version check
    let updates = [
        a.deposit(Decimal::new(1, 0)).unwrap(),
        b.deposit(Decimal::new(2, 0)).unwrap(),
    ];
    let saved_all = wallets.update_all(None, &updates).await.unwrap();
    assert_eq!(
        saved_all
            .iter()
            .map(|w| (w.version(), *w.balance()))
            .collect::<Vec<_>>(),
        [
            (a.version() + 1, Decimal::new(11, 0)),
            (b.version() + 1, Decimal::new(22, 0))
        ]
    );
    let stale_all = wallets.update_all(None, &updates).await.unwrap_err();
    assert!(
        matches!(stale_all, Error::StaleRecords { updated: 0, .. }),
        "{stale_all}"
    );
    wallets
        .update_all_no_result(
            None,
            &[
                saved_all[0].deposit(Decimal::new(1, 0)).unwrap(),
                saved_all[1].clone(),
            ],
        )
        .await
        .unwrap();
    let half_stale = wallets
        .update_all_no_result(
            None,
            &[saved_all[0].clone(), c.deposit(Decimal::new(1, 0)).unwrap()],
        )
        .await
        .unwrap_err();
    assert!(
        matches!(half_stale, Error::StaleRecords { updated: 1, .. }),
        "{half_stale}"
    );
    say("update_all raises both versions; stale copies refused (StaleRecords), also partly stale");

    // soft delete
    let current = wallets.get_by_id(c.id()).await.unwrap();
    wallets
        .update(
            None,
            &current.copy().state(WalletState::Deleted).build().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wallets.find_by_id(c.id()).await.unwrap(), None);
    assert!(!wallets.exists_by_id(c.id()).await.unwrap());
    assert_eq!(wallets.count_where(mine()).await.unwrap(), 5);
    say("soft delete: a DELETED wallet is no longer found, counted or reported as existing");

    // inside a transaction
    let manager = registry.as_async().transaction_manager(GLOBAL).unwrap();
    let in_tx = open(GLOBAL, owner, 7);
    let failed = manager
        .in_diesel_transaction(async |tx| {
            wallets.add(Some(tx), &in_tx).await?;
            assert!(wallets.diesel_tx_db(tx, in_tx.id()).is_ok());
            Err::<(), _>(Error::Invalid("roll it back".to_owned()))
        })
        .await
        .unwrap_err();
    assert!(matches!(failed, Error::Invalid(_)));
    assert_eq!(wallets.find_by_id(in_tx.id()).await.unwrap(), None);
    let wrong = manager
        .in_diesel_transaction(async |tx| {
            wallets
                .add(Some(tx), &open(MEXICO, owner, 1))
                .await
                .map(|_| ())
        })
        .await
        .unwrap_err();
    assert!(matches!(wrong, Error::WrongShard { .. }), "{wrong}");
    say(
        "in a transaction: add rolled back with the block; a row of another shard refused (WrongShard)",
    );
}
