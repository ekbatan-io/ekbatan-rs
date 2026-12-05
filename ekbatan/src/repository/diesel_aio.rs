//! `AsyncDieselRepository`: every repository's selectors and ready-made methods on Diesel, waited
//! on with `.await`. Same behaviour as `AsyncRepository`; it takes over that trait (and its name)
//! at the switch (docs/DIESEL-REWRITE.md, step 7).

use std::collections::BTreeSet;
use std::future::Future;

use opentelemetry::KeyValue;
use uuid::Uuid;

use crate::aio::{DieselDb, DieselDbs, DieselTransaction};
use crate::repository::IdOf;
use crate::repository::diesel_table::{Condition, DieselTable};
use crate::telemetry::Span;
use crate::{
    AbstractRepository, Dialect, Error, ModelId, Persistable, ShardIdentifier, ShardKey,
    ShardingStrategy,
};

type TableOf<R> = <<R as AbstractRepository>::Record as DieselTable>::Table;

/// Every repository's async selectors and ready-made methods on Diesel: the twin of
/// `AsyncRepository`, for records that implement `DieselTable`.
pub trait AsyncDieselRepository: AbstractRepository<Record: DieselTable> {
    // ---- The database selectors. Each takes a shard key: `DefaultShard`, a `ShardIdentifier`,
    // ---- or an id, which covers Java's overloads.

    /// The primary: for writes, and reads that must be current. Java's `db(...)`.
    fn diesel_db(&self, key: impl ShardKey) -> Result<DieselDb<'_>, Error> {
        self.database_registry()
            .as_async()
            .diesel_primary(self.effective_shard(key)?)
    }

    /// Every shard's primary; only the default shard's under `NoSharding`. Java's `dbs()`.
    fn diesel_dbs(&self) -> DieselDbs<'_> {
        let registry = self.database_registry().as_async();
        match self.sharding_strategy() {
            ShardingStrategy::NoSharding => DieselDbs(
                registry
                    .diesel_primary(registry.default_shard())
                    .into_iter()
                    .collect(),
            ),
            ShardingStrategy::EmbeddedBits => registry.diesel_primaries(),
        }
    }

    /// The replica: for reads that may lag. Java's `readonlyDb(...)`.
    fn diesel_readonly_db(&self, key: impl ShardKey) -> Result<DieselDb<'_>, Error> {
        self.database_registry()
            .as_async()
            .diesel_secondary(self.effective_shard(key)?)
    }

    /// Every shard's replica; only the default shard's under `NoSharding`. Java's
    /// `readonlyDbs()`.
    fn diesel_readonly_dbs(&self) -> DieselDbs<'_> {
        let registry = self.database_registry().as_async();
        match self.sharding_strategy() {
            ShardingStrategy::NoSharding => DieselDbs(
                registry
                    .diesel_secondary(registry.default_shard())
                    .into_iter()
                    .collect(),
            ),
            ShardingStrategy::EmbeddedBits => registry.diesel_secondaries(),
        }
    }

    /// The caller's transaction, refused if it is on another shard than the key. Java's
    /// `txDb(...)`.
    fn diesel_tx_db<'a>(
        &'a self,
        tx: &'a mut DieselTransaction,
        key: impl ShardKey,
    ) -> Result<DieselDb<'a>, Error> {
        let shard = self.effective_shard(key)?;
        if tx.shard() != shard {
            return Err(Error::WrongShard {
                transaction: tx.shard(),
                row: shard,
            });
        }
        Ok(tx.db())
    }

    /// The caller's transaction if given one, else the primary. Java's `txDbElseDb(...)`.
    fn diesel_tx_db_else_db<'a>(
        &'a self,
        tx: Option<&'a mut DieselTransaction>,
        key: impl ShardKey,
    ) -> Result<DieselDb<'a>, Error> {
        match tx {
            Some(tx) => self.diesel_tx_db(tx, key),
            None => self.diesel_db(key),
        }
    }

    // ---- Writes. Each joins `tx` when given one, as Java's do through `txDbElseDb`.

    /// INSERT, giving back the row as the database wrote it (`RETURNING`); on MySQL, which has
    /// no `RETURNING`, the model as given. Java's `add`.
    fn add(
        &self,
        tx: Option<&mut DieselTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<Self::Persistable, Error>> + Send {
        async move {
            let records = [Self::to_record(model)];
            let mut db = self.diesel_tx_db_else_db(tx, model.id())?;
            if db.dialect() == Dialect::MySql {
                Self::Record::insert(&mut db, &records).await?;
                return Ok(model.clone());
            }
            let mut returned = Self::Record::insert_returning(&mut db, &records).await?;
            match returned.pop() {
                Some(record) if returned.is_empty() => Self::from_record(record),
                _ => Err(Error::Unexpected(format!(
                    "Failed to insert {} with ID: {}",
                    Self::Record::TABLE,
                    model.id().uuid()
                ))),
            }
        }
    }

    /// INSERT, giving back nothing. Java's `addNoResult`.
    fn add_no_result(
        &self,
        tx: Option<&mut DieselTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            let records = [Self::to_record(model)];
            let mut db = self.diesel_tx_db_else_db(tx, model.id())?;
            Self::Record::insert(&mut db, &records).await?;
            Ok(())
        }
    }

    /// One multi-row INSERT for every model, all on one shard. Java's `addAll`.
    fn add_all(
        &self,
        tx: Option<&mut DieselTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            match models {
                [] => return Ok(Vec::new()),
                [model] => return Ok(vec![self.add(tx, model).await?]),
                _ => {}
            }
            let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
            let shard = self.shard_of_all(models)?;
            let mut db = self.diesel_tx_db_else_db(tx, shard)?;
            if db.dialect() == Dialect::MySql {
                Self::Record::insert(&mut db, &records).await?;
                return Ok(models.to_vec());
            }
            let returned = Self::Record::insert_returning(&mut db, &records).await?;
            if returned.len() != models.len() {
                return Err(Error::Unexpected(format!(
                    "{} {} were queried for insert, while {} rows were inserted",
                    models.len(),
                    Self::Record::TABLE,
                    returned.len()
                )));
            }
            returned.into_iter().map(Self::from_record).collect()
        }
    }

    /// One multi-row INSERT, giving back nothing. Java's `addAllNoResult`.
    fn add_all_no_result(
        &self,
        tx: Option<&mut DieselTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            if models.is_empty() {
                return Ok(());
            }
            let span = batch_span::<Self>("BATCH_INSERT", models.len());
            let written = async {
                let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
                let shard = self.shard_of_all(models)?;
                let mut db = self.diesel_tx_db_else_db(tx, shard)?;
                Self::Record::insert(&mut db, &records).await?;
                Ok(())
            }
            .await;
            span.finish(written)
        }
    }

    /// UPDATE of every column, raising the version, only if the row is still at the model's
    /// version (Java's optimistic lock). Gives back the row as the database wrote it
    /// (`RETURNING`); where UPDATE has no `RETURNING` (MySQL, MariaDB), the model's next version.
    /// Java's `update`.
    fn update(
        &self,
        tx: Option<&mut DieselTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<Self::Persistable, Error>> + Send {
        async move {
            let stale = || Error::StaleRecord {
                table: Self::Record::TABLE.to_owned(),
                id: model.id().uuid().to_string(),
                version: model.version(),
            };
            let record = Self::to_record(model);
            let mut db = self.diesel_tx_db_else_db(tx, model.id())?;
            if db.dialect() == Dialect::Postgres {
                let returned = Self::Record::update_returning(
                    &mut db,
                    &record,
                    model.id().uuid(),
                    model.version(),
                )
                .await?;
                return returned.map_or_else(|| Err(stale()), Self::from_record);
            }
            if Self::Record::update(&mut db, &record, model.id().uuid(), model.version()).await?
                == 0
            {
                return Err(stale());
            }
            Ok(model.next_version())
        }
    }

    /// UPDATE with the version check, giving back nothing. Java's `updateNoResult`.
    fn update_no_result(
        &self,
        tx: Option<&mut DieselTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            let record = Self::to_record(model);
            let mut db = self.diesel_tx_db_else_db(tx, model.id())?;
            match Self::Record::update(&mut db, &record, model.id().uuid(), model.version()).await?
            {
                1 => Ok(()),
                0 => Err(Error::StaleRecord {
                    table: Self::Record::TABLE.to_owned(),
                    id: model.id().uuid().to_string(),
                    version: model.version(),
                }),
                _ => Err(Error::Unexpected(
                    "More than one row was updated, which was not expected".to_owned(),
                )),
            }
        }
    }

    /// One UPDATE for every model, all on one shard, each matched on its id and version. If
    /// fewer rows matched than models, some were saved by someone else first. Java's `updateAll`.
    fn update_all(
        &self,
        tx: Option<&mut DieselTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            match models {
                [] => return Ok(Vec::new()),
                [model] => return Ok(vec![self.update(tx, model).await?]),
                _ => {}
            }
            let stale = |updated: usize| Error::StaleRecords {
                table: Self::Record::TABLE.to_owned(),
                expected: models.len(),
                updated,
            };
            let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
            let shard = self.shard_of_all(models)?;
            let mut db = self.diesel_tx_db_else_db(tx, shard)?;
            if db.dialect() == Dialect::Postgres {
                let returned = Self::Record::update_all_returning(&mut db, &records).await?;
                if returned.len() != models.len() {
                    return Err(stale(returned.len()));
                }
                return returned.into_iter().map(Self::from_record).collect();
            }
            let affected = Self::Record::update_all(&mut db, &records).await?;
            if affected < models.len() {
                return Err(stale(affected));
            }
            Ok(models.iter().map(Persistable::next_version).collect())
        }
    }

    /// One UPDATE for every model, giving back nothing. Java's `updateAllNoResult`.
    fn update_all_no_result(
        &self,
        tx: Option<&mut DieselTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            if models.is_empty() {
                return Ok(());
            }
            let span = batch_span::<Self>("BATCH_UPDATE", models.len());
            let written = async {
                if let [model] = models {
                    return self.update_no_result(tx, model).await;
                }
                let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
                let shard = self.shard_of_all(models)?;
                let mut db = self.diesel_tx_db_else_db(tx, shard)?;
                let affected = Self::Record::update_all(&mut db, &records).await?;
                if affected != models.len() {
                    return Err(Error::StaleRecords {
                        table: Self::Record::TABLE.to_owned(),
                        expected: models.len(),
                        updated: affected,
                    });
                }
                Ok(())
            }
            .await;
            span.finish(written)
        }
    }

    // ---- Reads. Each skips soft-deleted rows; by id on the id's shard, otherwise every shard
    // ---- in turn, as Java's do.

    /// Java's `findById`.
    fn find_by_id(
        &self,
        id: &IdOf<Self>,
    ) -> impl Future<Output = Result<Option<Self::Persistable>, Error>> + Send {
        async move {
            let mut db = self.diesel_db(id)?;
            let record = Self::Record::find_by_id(&mut db, id.uuid()).await?;
            record.map(Self::from_record).transpose()
        }
    }

    /// `find_by_id`, failing when there is none: Java's `getById`.
    fn get_by_id(
        &self,
        id: &IdOf<Self>,
    ) -> impl Future<Output = Result<Self::Persistable, Error>> + Send {
        async move {
            self.find_by_id(id).await?.ok_or_else(|| Error::NotFound {
                table: Self::Record::TABLE.to_owned(),
                id: id.uuid().to_string(),
            })
        }
    }

    /// The ids grouped by shard, one query per shard. Java's `findAllByIds`.
    fn find_all_by_ids(
        &self,
        ids: &[IdOf<Self>],
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            let mut seen = BTreeSet::new();
            let mut by_shard: Vec<(ShardIdentifier, Vec<Uuid>)> = Vec::new();
            for id in ids {
                if !seen.insert(id.uuid()) {
                    continue;
                }
                let shard = self.effective_shard(id)?;
                match by_shard.iter_mut().find(|(known, _)| *known == shard) {
                    Some((_, uuids)) => uuids.push(id.uuid()),
                    None => by_shard.push((shard, vec![id.uuid()])),
                }
            }
            let mut models = Vec::new();
            for (shard, uuids) in by_shard {
                let mut db = self.diesel_db(shard)?;
                for record in Self::Record::find_by_ids(&mut db, uuids).await? {
                    models.push(Self::from_record(record)?);
                }
            }
            Ok(models)
        }
    }

    /// Every row of every shard. Java's `findAll`.
    fn find_all(&self) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            let mut models = Vec::new();
            for mut db in self.diesel_dbs().into_vec() {
                for record in Self::Record::find_all(&mut db).await? {
                    models.push(Self::from_record(record)?);
                }
            }
            Ok(models)
        }
    }

    /// `SELECT EXISTS(... WHERE id = ?)` on the id's shard. Java's `existsById`.
    fn exists_by_id(&self, id: &IdOf<Self>) -> impl Future<Output = Result<bool, Error>> + Send {
        async move {
            let mut db = self.diesel_db(id)?;
            Self::Record::exists_by_id(&mut db, id.uuid()).await
        }
    }

    /// Rows on every shard, added up. Java's `count`.
    fn count(&self) -> impl Future<Output = Result<i64, Error>> + Send {
        async move {
            let mut total = 0;
            for mut db in self.diesel_dbs().into_vec() {
                total += Self::Record::count_all(&mut db).await?;
            }
            Ok(total)
        }
    }

    /// Matching rows on every shard, added up. Java's `countWhere`.
    fn count_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<i64, Error>> + Send {
        async move {
            let mut total = 0;
            for mut db in self.diesel_dbs().into_vec() {
                total += Self::Record::count_where(&mut db, condition.clone()).await?;
            }
            Ok(total)
        }
    }

    /// The matching row of the first shard that has one; more than one on a shard is an error,
    /// as jOOQ's `fetchOne` makes it. Java's `findOneWhere`.
    fn find_one_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<Option<Self::Persistable>, Error>> + Send {
        async move {
            for mut db in self.diesel_dbs().into_vec() {
                let mut records = Self::Record::find_where(&mut db, condition.clone()).await?;
                if records.len() > 1 {
                    return Err(Error::TooManyRows {
                        table: Self::Record::TABLE.to_owned(),
                    });
                }
                if let Some(record) = records.pop() {
                    return Self::from_record(record).map(Some);
                }
            }
            Ok(None)
        }
    }

    /// Matching rows of every shard. Java's `findAllWhere`.
    fn find_all_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            let mut models = Vec::new();
            for mut db in self.diesel_dbs().into_vec() {
                for record in Self::Record::find_where(&mut db, condition.clone()).await? {
                    models.push(Self::from_record(record)?);
                }
            }
            Ok(models)
        }
    }

    /// Whether any shard has a matching row, stopping at the first. Java's `existsWhere`.
    fn exists_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<bool, Error>> + Send {
        async move {
            for mut db in self.diesel_dbs().into_vec() {
                if Self::Record::exists_where(&mut db, condition.clone()).await? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

impl<R: AbstractRepository<Record: DieselTable> + ?Sized> AsyncDieselRepository for R {}

/// `ekbatan.repository`, for a batch write: Java's span on `addAllNoResult` / `updateAllNoResult`.
fn batch_span<R: AbstractRepository + ?Sized>(operation: &'static str, size: usize) -> Span {
    Span::start(
        "ekbatan.repository",
        vec![
            KeyValue::new("db.operation.name", operation),
            KeyValue::new(
                "ekbatan.entity.type",
                <R::Persistable as Persistable>::model_name(),
            ),
            KeyValue::new("ekbatan.batch.size", size as i64),
        ],
    )
}
