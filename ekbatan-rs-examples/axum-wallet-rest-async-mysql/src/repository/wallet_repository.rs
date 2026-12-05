//! Java's `WalletRepository` (`spring-boot-wallet-rest-gradle-pg`): `from_record` / `to_record`, and its own
//! queries, written with Diesel, each on the database it picks: `readonly_dbs()` asks every
//! shard's replica at the same time, `readonly_db(shard)` one shard's.
//!
//! `#[repository]` gives it its databases; `impl AbstractRepository` is the row mapping. The
//! ready-made methods (`find_by_id`, `get_by_id`, `add`, `update`, ...) come from
//! `ekbatan::aio::AsyncRepository`.

use diesel::prelude::*;
use ekbatan::aio::AsyncRepository;
use ekbatan::{
    AbstractRepository, DbUuid, Error, Model, Persistable, ShardIdentifier, ShardedId, repository,
};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::currency::Currency;
use crate::model::{Wallet, WalletBuilder, WalletState};
use crate::schema::{WalletsRecord, notifications, wallets};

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
            .currency(record.currency.0)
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
            currency: Currency(wallet.currency().clone()),
            balance: *wallet.balance(),
            created_date: wallet.created_date().naive_utc(),
            updated_date: wallet.updated_date().naive_utc(),
        }
    }
}

impl WalletRepository {
    /// Java's `findAllByOwnerId`: from every shard's replica, asked at the same time, since an
    /// owner's wallets can be on any of them.
    pub async fn find_all_by_owner_id(&self, owner_id: Uuid) -> Result<Vec<Wallet>, Error> {
        let records: Vec<WalletsRecord> = self
            .readonly_dbs()
            .load(
                wallets::table
                    .filter(wallets::owner_id.eq(DbUuid(owner_id)))
                    .filter(wallets::state.ne(WalletState::Deleted.as_str().to_owned()))
                    .select(WalletsRecord::as_select()),
            )
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }

    /// Java's `findAllOnShard`: one shard's wallets, from its replica.
    pub async fn find_all_on_shard(&self, shard: ShardIdentifier) -> Result<Vec<Wallet>, Error> {
        let records: Vec<WalletsRecord> = self
            .readonly_db(shard)?
            .load(
                wallets::table
                    .filter(wallets::state.ne(WalletState::Deleted.as_str().to_owned()))
                    .select(WalletsRecord::as_select()),
            )
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }

    /// Java's `existsOnShard`: whether one shard's database (its replica) has the wallet's row,
    /// whatever shard the id names. The test uses it to see each row landed where its id says.
    pub async fn exists_on_shard(
        &self,
        shard: ShardIdentifier,
        wallet_id: Uuid,
    ) -> Result<bool, Error> {
        let found: Option<DbUuid> = self
            .readonly_db(shard)?
            .get_optional(
                wallets::table
                    .filter(wallets::id.eq(DbUuid(wallet_id)))
                    .select(wallets::id),
            )
            .await?;
        Ok(found.is_some())
    }

    /// Java's `findOpenWithBalanceBelow`: open wallets under `threshold`, from every shard's
    /// replica.
    pub async fn find_open_with_balance_below(
        &self,
        threshold: Decimal,
    ) -> Result<Vec<Wallet>, Error> {
        let records: Vec<WalletsRecord> = self
            .readonly_dbs()
            .load(
                wallets::table
                    .filter(wallets::balance.lt(threshold))
                    .filter(wallets::state.eq(WalletState::Opened.as_str().to_owned()))
                    .select(WalletsRecord::as_select()),
            )
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }

    /// A join: the wallets that have sent `recipient` at least one notification.
    ///
    /// `SELECT DISTINCT wallets.* FROM wallets JOIN notifications ON notifications.wallet_id =
    /// wallets.id WHERE notifications.recipient = ?`, on every shard's replica. A join only sees
    /// rows in the same database: with several shards, each shard joins its own wallets with the
    /// notifications stored there. Joining two columns of different types doesn't compile.
    pub async fn find_all_notifying(&self, recipient: &str) -> Result<Vec<Wallet>, Error> {
        let records: Vec<WalletsRecord> = self
            .readonly_dbs()
            .load(
                wallets::table
                    .inner_join(notifications::table.on(notifications::wallet_id.eq(wallets::id)))
                    .filter(notifications::recipient.eq(recipient.to_owned()))
                    .filter(wallets::state.ne(WalletState::Deleted.as_str().to_owned()))
                    .select(WalletsRecord::as_select())
                    .distinct(),
            )
            .await?;
        records.into_iter().map(Self::from_record).collect()
    }
}
