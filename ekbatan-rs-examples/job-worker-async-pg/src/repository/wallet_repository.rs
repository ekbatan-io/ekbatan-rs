//! The repositories: how a wallet and a notification become rows and back, and the one query the
//! stipend job asks. Everything here is async, on `ekbatan::aio`.

use diesel::prelude::*;
use ekbatan::aio::AsyncRepository;
use ekbatan::{AbstractRepository, DbUuid, Error, Model, Persistable, ShardedId, repository};
use rust_decimal::Decimal;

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

impl WalletRepository {
    /// Java's `findOpenWithBalanceBelow`: open wallets under `threshold`, from every shard's
    /// replica. Async, as the job that asks is.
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
}
