//! Java's `WalletRepository`: `from_record` / `to_record`, and the wallet's own queries, in
//! Diesel's typed DSL, each picking its database with a selector:
//!
//! - `readonly_dbs()`: every shard's replica, for reads that may lag (scatter-gather);
//! - `tx_db_else_db(tx, key)`: the caller's transaction if given one, else the primary.
//!
//! `#[repository]` gives it its databases; `impl AbstractRepository` is the row mapping. The
//! ready-made methods (`find_by_id`, `get_by_id`, `exists_by_id`, `find_all_where`,
//! `count_where`, `add`, `update`, ...) come from `ekbatan::blocking::Repository` and
//! `ekbatan::aio::AsyncRepository` (async, used here). A query owns its values (`String`, not
//! `&str`).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text, Timestamp};
use diesel_async::RunQueryDsl;
use ekbatan::aio::{AsyncRepository, AsyncTransaction};
use ekbatan::{
    AbstractRepository, AnyConnection, DbDecimal, DbDecimalSql, DbUuid, DbUuidSql, Dialect, Error,
    Model, Persistable, ShardIdentifier, ShardedId, repository,
};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::model::{Wallet, WalletBuilder, WalletState};
use crate::schema::{WalletsRecord, wallets};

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

fn state(state: WalletState) -> String {
    state.as_str().to_owned()
}

impl WalletRepository {
    /// Java's `findAllByOwnerId`: from the replicas, of every shard, since an owner's wallets
    /// can be on any of them.
    pub async fn find_all_by_owner_id(&self, owner_id: Uuid) -> Result<Vec<Wallet>, Error> {
        let records: Vec<WalletsRecord> = self
            .readonly_dbs()
            .load(
                wallets::table
                    .filter(wallets::owner_id.eq(DbUuid(owner_id)))
                    .filter(wallets::state.ne(state(WalletState::Deleted)))
                    .select(WalletsRecord::as_select()),
            )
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
        let ids: Vec<DbUuid> = ids.iter().map(|id| DbUuid(id.uuid())).collect();
        let changed = self
            .tx_db_else_db(tx, first)?
            .execute(
                diesel::update(wallets::table.filter(wallets::id.eq_any(ids)))
                    .set(wallets::state.eq(state(WalletState::Settled))),
            )
            .await?;
        Ok(changed as u64)
    }

    /// Java's `totalActiveWallets`: a count on every shard's replica, at the same time, added up.
    pub async fn total_opened_wallets(&self) -> Result<i64, Error> {
        let per_shard: Vec<i64> = self
            .readonly_dbs()
            .get_results(
                wallets::table
                    .filter(wallets::state.eq(state(WalletState::Opened)))
                    .count(),
            )
            .await?;
        Ok(per_shard.into_iter().sum())
    }

    /// Java's idempotent insert: adding the same wallet twice is not an error. Returns whether a
    /// row was added. (`ON CONFLICT (id) DO NOTHING` on PostgreSQL, `INSERT IGNORE` on the
    /// others.)
    pub async fn add_if_absent(
        &self,
        tx: Option<&mut AsyncTransaction>,
        wallet: &Wallet,
    ) -> Result<bool, Error> {
        let record = Self::to_record(wallet);
        let values = record.insert_values();
        let added =
            self.tx_db_else_db(tx, wallet.id())?
                .with_connection(async move |connection| {
                    Ok(match connection {
                        AnyConnection::Postgresql(connection) => {
                            diesel::insert_into(wallets::table)
                                .values(values)
                                .on_conflict(wallets::id)
                                .do_nothing()
                                .execute(connection)
                                .await?
                        }
                        AnyConnection::Mysql(connection) => {
                            diesel::insert_or_ignore_into(wallets::table)
                                .values(values)
                                .execute(connection)
                                .await?
                        }
                        AnyConnection::Mariadb(connection) => {
                            diesel::insert_or_ignore_into(wallets::table)
                                .values(values)
                                .execute(connection)
                                .await?
                        }
                        // SQLite's upsert is PostgreSQL's. Written out, so the balance is bound as
                        // SQLite's decimal text (`DbDecimalSql`); Diesel's `Numeric` is a float there.
                        AnyConnection::Sqlite(connection) => diesel::sql_query(
                            "INSERT INTO wallets (id, version, state, owner_id, currency, balance, \
                             created_date, updated_date) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
                             ON CONFLICT (id) DO NOTHING",
                        )
                        .bind::<DbUuidSql, _>(record.id)
                        .bind::<BigInt, _>(record.version)
                        .bind::<Text, _>(record.state)
                        .bind::<DbUuidSql, _>(record.owner_id)
                        .bind::<Text, _>(record.currency)
                        .bind::<DbDecimalSql, _>(DbDecimal(record.balance))
                        .bind::<Timestamp, _>(record.created_date)
                        .bind::<Timestamp, _>(record.updated_date)
                        .execute(connection)
                        .await?,
                    })
                })
                .await?;
        Ok(added > 0)
    }

    /// The money in each currency, from every shard's replica: each shard sums its own wallets
    /// (GROUP BY), and the shards' sums are added up here.
    pub async fn total_balance_by_currency(&self) -> Result<BTreeMap<String, Decimal>, Error> {
        let dbs = self.readonly_dbs();
        // SQLite adds up in floats, which would lose cents: there each wallet's balance is read
        // and they are added up here, exactly.
        if dbs
            .0
            .first()
            .is_some_and(|db| db.dialect() == Dialect::Sqlite)
        {
            let rows: Vec<(String, Decimal)> = dbs
                .load(
                    wallets::table
                        .filter(wallets::state.ne(state(WalletState::Deleted)))
                        .select((wallets::currency, wallets::balance)),
                )
                .await?;
            let mut totals = BTreeMap::new();
            for (currency, balance) in rows {
                *totals.entry(currency).or_insert(Decimal::ZERO) += balance;
            }
            return Ok(totals);
        }
        let rows: Vec<(String, Option<Decimal>)> = dbs
            .load(
                wallets::table
                    .filter(wallets::state.ne(state(WalletState::Deleted)))
                    .group_by(wallets::currency)
                    .select((wallets::currency, diesel::dsl::sum(wallets::balance))),
            )
            .await?;
        let mut totals = BTreeMap::new();
        for (currency, total) in rows {
            *totals.entry(currency).or_insert(Decimal::ZERO) += total.unwrap_or_default();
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
        let records: Vec<WalletsRecord> = self
            .readonly_dbs()
            .load(
                wallets::table
                    .filter(wallets::currency.eq(currency.to_owned()))
                    .filter(wallets::state.ne(state(WalletState::Deleted)))
                    .order(wallets::balance.desc())
                    .limit(limit as i64)
                    .select(WalletsRecord::as_select()),
            )
            .await?;
        let mut wallets = records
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
        let changed = self
            .tx_db_else_db(tx, shard)?
            .execute(
                diesel::update(
                    wallets::table
                        .filter(wallets::state.eq(state(WalletState::Opened)))
                        .filter(wallets::balance.eq(Decimal::ZERO)),
                )
                .set((
                    wallets::version.eq(wallets::version + 1),
                    wallets::state.eq(state(WalletState::Closed)),
                )),
            )
            .await?;
        Ok(changed as u64)
    }
}
