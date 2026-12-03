//! Java's `WalletRepository`: `from_record` / `to_record`, and the wallet's own queries, each
//! picking its database with a selector:
//!
//! - `readonly_dbs()`: every shard's replica, for reads that may lag (scatter-gather);
//! - `tx_db_else_db(tx, key)`: the caller's transaction if given one, else the primary.
//!
//! `#[repository]` gives it its databases; `impl AbstractRepository` is the row mapping. The
//! ready-made methods (`find_by_id`, `get_by_id`, `exists_by_id`, `find_all_where`,
//! `count_where`, `add`, `update`, ...) come from `ekbatan::blocking::Repository` and
//! `ekbatan::aio::AsyncRepository` (async, used here).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use ekbatan::aio::{AsyncRepository, AsyncTransaction};
use ekbatan::{
    AbstractRepository, DbUuid, Error, Model, Persistable, ShardIdentifier, ShardedId, TableRecord,
    repository,
};
use rust_decimal::Decimal;
use sea_query::{Asterisk, Expr, ExprTrait, Func, Order, Query};
use uuid::Uuid;

use crate::model::{Wallet, WalletBuilder, WalletState};
use crate::schema::{Notifications, Wallets, WalletsRecord};

/// Java's sharded `WalletRepository`: ids name their shard (`EmbeddedBitsShardingStrategy`).
#[repository(sharding = EmbeddedBits)]
pub struct WalletRepository;

impl AbstractRepository for WalletRepository {
    type Persistable = Wallet;
    type Record = WalletsRecord;

    /// Java's `fromRecord`: the builder, field by field.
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

    /// Java's `toRecord`.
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

/// One row of `total_balance_by_currency`: a currency and its sum on one shard.
#[derive(sqlx::FromRow)]
struct CurrencyTotal {
    currency: String,
    total: Decimal,
}

impl WalletRepository {
    /// Java's `findAllByOwnerId`: from the replicas, of every shard, since an owner's wallets
    /// can be on any of them.
    pub async fn find_all_by_owner_id(&self, owner_id: Uuid) -> Result<Vec<Wallet>, Error> {
        let select = Query::select()
            .column(Asterisk)
            .from(Wallets::Table)
            .and_where(Expr::col(Wallets::OwnerId).eq(owner_id))
            .and_where(Expr::col(Wallets::State).ne(WalletState::Deleted.as_str()))
            .to_owned();
        let records = self
            .readonly_dbs()
            .fetch_all::<WalletsRecord>(&select)
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }

    /// A join: the wallets that have sent `recipient` at least one notification.
    ///
    /// `SELECT DISTINCT wallets.* FROM wallets JOIN notifications ON notifications.wallet_id =
    /// wallets.id WHERE notifications.recipient = ?`, on every shard's replica. A join only sees
    /// rows in the same database: with several shards, each shard joins its own wallets with the
    /// notifications stored there.
    pub async fn find_all_notifying(&self, recipient: &str) -> Result<Vec<Wallet>, Error> {
        let select = Query::select()
            .distinct()
            .column((Wallets::Table, Asterisk))
            .from(Wallets::Table)
            .inner_join(
                Notifications::Table,
                Expr::col((Notifications::Table, Notifications::WalletId))
                    .equals((Wallets::Table, Wallets::Id)),
            )
            .and_where(Expr::col((Notifications::Table, Notifications::Recipient)).eq(recipient))
            .and_where(
                Expr::col((Wallets::Table, Wallets::State)).ne(WalletState::Deleted.as_str()),
            )
            .to_owned();
        let records = self
            .readonly_dbs()
            .fetch_all::<WalletsRecord>(&select)
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }

    /// Java's `markAllSettled`: joins the caller's transaction when given one, else runs on its
    /// own on the primary. The wallets must share a shard: one transaction can't span two.
    pub async fn mark_all_settled(
        &self,
        tx: Option<&mut AsyncTransaction>,
        ids: &[ShardedId<Wallet>],
    ) -> Result<u64, Error> {
        let Some(first) = ids.first() else {
            return Ok(0);
        };
        if let Some(other) = ids.iter().find(|id| id.shard() != first.shard()) {
            return Err(Error::WrongShard {
                transaction: first.shard(),
                row: other.shard(),
            });
        }
        let update = Query::update()
            .table(Wallets::Table)
            .value(Wallets::State, WalletState::Settled.as_str())
            .and_where(Expr::col(Wallets::Id).is_in(ids.iter().map(ShardedId::uuid)))
            .to_owned();
        self.tx_db_else_db(tx, first)?.execute(&update).await
    }

    /// Java's `totalActiveWallets`: a count on every shard's replica, at the same time, added up.
    pub async fn total_opened_wallets(&self) -> Result<i64, Error> {
        let count = Query::select()
            .expr(Func::count(Expr::col(Asterisk)))
            .from(Wallets::Table)
            .and_where(Expr::col(Wallets::State).eq(WalletState::Opened.as_str()))
            .to_owned();
        Ok(self
            .readonly_dbs()
            .fetch_scalars::<i64>(&count)
            .await?
            .into_iter()
            .sum())
    }

    /// Java's idempotent insert: adding the same wallet twice is not an error. Returns whether a
    /// row was added. (`ON CONFLICT DO NOTHING` on PostgreSQL, `INSERT IGNORE` on the others.)
    pub async fn add_if_absent(
        &self,
        tx: Option<&mut AsyncTransaction>,
        wallet: &Wallet,
    ) -> Result<bool, Error> {
        let (columns, values): (Vec<_>, Vec<_>) =
            Self::to_record(wallet).values().into_iter().unzip();
        let insert = Query::insert()
            .into_table(Wallets::Table)
            .columns(columns)
            .values_panic(values.into_iter().map(Expr::val))
            .to_owned();
        let mut db = self.tx_db_else_db(tx, wallet.id())?;
        Ok(db.insert_ignoring_duplicates(&insert, Wallets::Id).await? > 0)
    }

    /// The money in each currency, from every shard's replica: each shard sums its own wallets
    /// (GROUP BY), and the shards' sums are added up here.
    pub async fn total_balance_by_currency(&self) -> Result<BTreeMap<String, Decimal>, Error> {
        let select = Query::select()
            .column(Wallets::Currency)
            .expr_as(Func::sum(Expr::col(Wallets::Balance)), "total")
            .from(Wallets::Table)
            .and_where(Expr::col(Wallets::State).ne(WalletState::Deleted.as_str()))
            .group_by_col(Wallets::Currency)
            .to_owned();
        let mut totals = BTreeMap::new();
        for row in self
            .readonly_dbs()
            .fetch_all::<CurrencyTotal>(&select)
            .await?
        {
            *totals.entry(row.currency).or_insert(Decimal::ZERO) += row.total;
        }
        Ok(totals)
    }

    /// The `limit` richest wallets in `currency`, over every shard: each shard sends its own top
    /// `limit` (ORDER BY ... LIMIT), and the top `limit` of those is the answer.
    pub async fn richest_wallets(
        &self,
        currency: &str,
        limit: usize,
    ) -> Result<Vec<Wallet>, Error> {
        let select = Query::select()
            .column(Asterisk)
            .from(Wallets::Table)
            .and_where(Expr::col(Wallets::Currency).eq(currency))
            .and_where(Expr::col(Wallets::State).ne(WalletState::Deleted.as_str()))
            .order_by(Wallets::Balance, Order::Desc)
            .limit(limit as u64)
            .to_owned();
        let mut wallets = self
            .readonly_dbs()
            .fetch_all::<WalletsRecord>(&select)
            .await?
            .into_iter()
            .map(Self::from_record)
            .collect::<Result<Vec<_>, _>>()?;
        wallets.sort_by_key(|wallet| Reverse(*wallet.balance()));
        wallets.truncate(limit);
        Ok(wallets)
    }

    /// Closes every opened wallet with nothing in it on one shard, in one statement. Joins the
    /// caller's transaction when given one. Raises each version itself, so a copy read before
    /// it gets `StaleRecord`. Returns how many it closed.
    pub async fn close_empty_wallets(
        &self,
        tx: Option<&mut AsyncTransaction>,
        shard: ShardIdentifier,
    ) -> Result<u64, Error> {
        let update = Query::update()
            .table(Wallets::Table)
            .value(Wallets::Version, Expr::col(Wallets::Version).add(1))
            .value(Wallets::State, WalletState::Closed.as_str())
            .and_where(Expr::col(Wallets::State).eq(WalletState::Opened.as_str()))
            .and_where(Expr::col(Wallets::Balance).eq(Decimal::ZERO))
            .to_owned();
        self.tx_db_else_db(tx, shard)?.execute(&update).await
    }
}
