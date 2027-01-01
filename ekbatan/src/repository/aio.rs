//! `AsyncRepository`: every repository's selectors and ready-made methods, waited on with
//! `.await`. `blocking::Repository` is its blocking twin; both are given to every
//! `AbstractRepository`.

use std::collections::BTreeSet;
use std::future::Future;

use futures_util::StreamExt;
use futures_util::future::try_join_all;
use futures_util::stream::FuturesOrdered;
use opentelemetry::KeyValue;
use tracing::warn;
use uuid::Uuid;

use crate::aio::{AsyncDb, AsyncDbs, AsyncTransaction};
use crate::domain::check_next_version;
use crate::repository::IdOf;
use crate::repository::{Condition, TableRecord, rows_per_statement};
use crate::telemetry::Span;
use crate::{
    AbstractRepository, Dialect, Error, ModelId, Persistable, ShardIdentifier, ShardKey,
    ShardingStrategy,
};

pub(crate) type TableOf<R> = <<R as AbstractRepository>::Record as TableRecord>::Table;

/// Every repository's async selectors and ready-made methods, waited on with `.await`: the
/// async twin of `Repository` (Python's `AsyncRepository`), with the same SQL. Implemented for
/// every `AbstractRepository`; a module that imports both traits must say which one it means.
pub trait AsyncRepository: AbstractRepository {
    // ---- The database selectors. Each takes a shard key: `DefaultShard`, a `ShardIdentifier`,
    // ---- or an id, which covers Java's overloads.

    /// The primary: for writes, and reads that must be current. Java's `db(...)`.
    fn db(&self, key: impl ShardKey) -> Result<AsyncDb<'_>, Error> {
        self.database_registry().primary(self.effective_shard(key)?)
    }

    /// Every shard's primary; only the default shard's under `NoSharding`. Java's `dbs()`.
    fn dbs(&self) -> AsyncDbs<'_> {
        let registry = self.database_registry();
        match self.sharding_strategy() {
            ShardingStrategy::NoSharding => AsyncDbs(
                registry
                    .primary(registry.default_shard())
                    .into_iter()
                    .collect(),
            ),
            ShardingStrategy::EmbeddedBits => registry.primaries(),
        }
    }

    /// The replica: for reads that may lag. Java's `readonlyDb(...)`.
    fn readonly_db(&self, key: impl ShardKey) -> Result<AsyncDb<'_>, Error> {
        self.database_registry()
            .secondary(self.effective_shard(key)?)
    }

    /// Every shard's replica; only the default shard's under `NoSharding`. Java's
    /// `readonlyDbs()`.
    fn readonly_dbs(&self) -> AsyncDbs<'_> {
        let registry = self.database_registry();
        match self.sharding_strategy() {
            ShardingStrategy::NoSharding => AsyncDbs(
                registry
                    .secondary(registry.default_shard())
                    .into_iter()
                    .collect(),
            ),
            ShardingStrategy::EmbeddedBits => registry.secondaries(),
        }
    }

    /// The caller's transaction, refused if it is on another shard than the key. Java's
    /// `txDb(...)`.
    fn tx_db<'a>(
        &'a self,
        tx: &'a mut AsyncTransaction,
        key: impl ShardKey,
    ) -> Result<AsyncDb<'a>, Error> {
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
    fn tx_db_else_db<'a>(
        &'a self,
        tx: Option<&'a mut AsyncTransaction>,
        key: impl ShardKey,
    ) -> Result<AsyncDb<'a>, Error> {
        match tx {
            Some(tx) => self.tx_db(tx, key),
            None => self.db(key),
        }
    }

    // ---- Writes. Each joins `tx` when given one, as Java's do through `txDbElseDb`.

    /// INSERT, giving back the row as the database wrote it (`RETURNING`); on MySQL, which has
    /// no `RETURNING`, the model as given, and on SQLite too, which stores every value as bound
    /// (a decimal's digits and a time's text as written), so the row it wrote is the model.
    /// Java's `add`.
    fn add(
        &self,
        tx: Option<&mut AsyncTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<Self::Persistable, Error>> + Send {
        async move {
            let records = [Self::to_record(model)];
            let mut db = self.tx_db_else_db(tx, model.id())?;
            if matches!(db.dialect(), Dialect::MySql | Dialect::Sqlite) {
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
        tx: Option<&mut AsyncTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            let records = [Self::to_record(model)];
            let mut db = self.tx_db_else_db(tx, model.id())?;
            Self::Record::insert(&mut db, &records).await?;
            Ok(())
        }
    }

    /// One multi-row INSERT for every model, all on one shard. Java's `addAll`.
    fn add_all(
        &self,
        tx: Option<&mut AsyncTransaction>,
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
            let mut db = self.tx_db_else_db(tx, shard)?;
            if matches!(db.dialect(), Dialect::MySql | Dialect::Sqlite) {
                insert_records(&mut db, &records).await?;
                return Ok(models.to_vec());
            }
            let returned = insert_records_returning(&mut db, &records).await?;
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
        tx: Option<&mut AsyncTransaction>,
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
                let mut db = self.tx_db_else_db(tx, shard)?;
                insert_records(&mut db, &records).await?;
                Ok(())
            }
            .await;
            span.finish(written)
        }
    }

    /// UPDATE of every column, raising the version, only if the row is still at the model's
    /// version (Java's optimistic lock). Gives back the row as the database wrote it
    /// (`RETURNING`) on PostgreSQL; elsewhere the model's next version: MySQL's and MariaDB's
    /// UPDATE has no `RETURNING`, and SQLite stores every value as bound.
    /// Java's `update`.
    fn update(
        &self,
        tx: Option<&mut AsyncTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<Self::Persistable, Error>> + Send {
        async move {
            check_next_version(model)?;
            let stale = || Error::StaleRecord {
                table: Self::Record::TABLE.to_owned(),
                id: model.id().uuid().to_string(),
                version: model.version(),
            };
            let record = Self::to_record(model);
            let mut db = self.tx_db_else_db(tx, model.id())?;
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
        tx: Option<&mut AsyncTransaction>,
        model: &Self::Persistable,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            check_next_version(model)?;
            let record = Self::to_record(model);
            let mut db = self.tx_db_else_db(tx, model.id())?;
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
        tx: Option<&mut AsyncTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            match models {
                [] => return Ok(Vec::new()),
                [model] => return Ok(vec![self.update(tx, model).await?]),
                _ => {}
            }
            models.iter().try_for_each(check_next_version)?;
            let stale = |updated: usize| Error::StaleRecords {
                table: Self::Record::TABLE.to_owned(),
                expected: models.len(),
                updated,
            };
            let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
            let shard = self.shard_of_all(models)?;
            let mut db = self.tx_db_else_db(tx, shard)?;
            if db.dialect() == Dialect::Postgres {
                let returned = update_records_returning(&mut db, &records).await?;
                if returned.len() != models.len() {
                    return Err(stale(returned.len()));
                }
                return returned.into_iter().map(Self::from_record).collect();
            }
            let affected = update_records(&mut db, &records).await?;
            if affected < models.len() {
                return Err(stale(affected));
            }
            Ok(models.iter().map(Persistable::next_version).collect())
        }
    }

    /// One UPDATE for every model, giving back nothing. Java's `updateAllNoResult`.
    fn update_all_no_result(
        &self,
        tx: Option<&mut AsyncTransaction>,
        models: &[Self::Persistable],
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async move {
            if models.is_empty() {
                return Ok(());
            }
            models.iter().try_for_each(check_next_version)?;
            let span = batch_span::<Self>("BATCH_UPDATE", models.len());
            let written = async {
                if let [model] = models {
                    return self.update_no_result(tx, model).await;
                }
                let records: Vec<Self::Record> = models.iter().map(Self::to_record).collect();
                let shard = self.shard_of_all(models)?;
                let mut db = self.tx_db_else_db(tx, shard)?;
                let affected = update_records(&mut db, &records).await?;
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

    // ---- Reads. Each skips soft-deleted rows; by id on the id's shard, otherwise every shard at
    // ---- the same time (Java's go one shard after another), the answers in shard order.

    /// Java's `findById`.
    fn find_by_id(
        &self,
        id: &IdOf<Self>,
    ) -> impl Future<Output = Result<Option<Self::Persistable>, Error>> + Send {
        async move {
            let mut db = self.db(id)?;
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
            let mut dbs = Vec::with_capacity(by_shard.len());
            for (shard, uuids) in by_shard {
                dbs.push((shard, (self.db(shard)?, uuids)));
            }
            let per_shard = on_each(Self::Record::TABLE, dbs, |(mut db, uuids)| async move {
                Self::Record::find_by_ids(&mut db, uuids).await
            })
            .await?;
            per_shard
                .into_iter()
                .flatten()
                .map(Self::from_record)
                .collect()
        }
    }

    /// Every row of every shard. Java's `findAll`.
    fn find_all(&self) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            let per_shard = on_each(Self::Record::TABLE, shard_dbs(self), |mut db| async move {
                Self::Record::find_all(&mut db).await
            })
            .await?;
            per_shard
                .into_iter()
                .flatten()
                .map(Self::from_record)
                .collect()
        }
    }

    /// `SELECT EXISTS(... WHERE id = ?)` on the id's shard. Java's `existsById`.
    fn exists_by_id(&self, id: &IdOf<Self>) -> impl Future<Output = Result<bool, Error>> + Send {
        async move {
            let mut db = self.db(id)?;
            Self::Record::exists_by_id(&mut db, id.uuid()).await
        }
    }

    /// Rows on every shard, added up. Java's `count`.
    fn count(&self) -> impl Future<Output = Result<i64, Error>> + Send {
        async move {
            let per_shard = on_each(Self::Record::TABLE, shard_dbs(self), |mut db| async move {
                Self::Record::count_all(&mut db).await
            })
            .await?;
            Ok(per_shard.into_iter().sum())
        }
    }

    /// Matching rows on every shard, added up. Java's `countWhere`.
    fn count_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<i64, Error>> + Send {
        async move {
            let per_shard = on_each(Self::Record::TABLE, shard_dbs(self), |mut db| {
                let condition = condition.clone();
                async move { Self::Record::count_where(&mut db, condition).await }
            })
            .await?;
            Ok(per_shard.into_iter().sum())
        }
    }

    /// The matching row of the first shard, in shard order, that has one; more than one on a
    /// shard is an error, as jOOQ's `fetchOne` makes it. Java's `findOneWhere`. Every shard is
    /// asked at once, and the answer is the one a shard-by-shard read gives: a shard after the
    /// one that has the row is not waited for, and its failure fails nothing.
    fn find_one_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<Option<Self::Persistable>, Error>> + Send {
        async move {
            let found = first_answer(Self::Record::TABLE, shard_dbs(self), |mut db| {
                let condition = condition.clone();
                async move {
                    let mut records = Self::Record::find_where(&mut db, condition).await?;
                    if records.len() > 1 {
                        return Err(Error::TooManyRows {
                            table: Self::Record::TABLE.to_owned(),
                        });
                    }
                    Ok(records.pop())
                }
            })
            .await?;
            found.map(Self::from_record).transpose()
        }
    }

    /// Matching rows of every shard. Java's `findAllWhere`.
    fn find_all_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<Vec<Self::Persistable>, Error>> + Send {
        async move {
            let per_shard = on_each(Self::Record::TABLE, shard_dbs(self), |mut db| {
                let condition = condition.clone();
                async move { Self::Record::find_where(&mut db, condition).await }
            })
            .await?;
            per_shard
                .into_iter()
                .flatten()
                .map(Self::from_record)
                .collect()
        }
    }

    /// Whether any shard has a matching row. Java's `existsWhere`. Every shard is asked at once,
    /// and the answer is the one a shard-by-shard read gives, as in `find_one_where`.
    fn exists_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> impl Future<Output = Result<bool, Error>> + Send {
        async move {
            let found = first_answer(Self::Record::TABLE, shard_dbs(self), |mut db| {
                let condition = condition.clone();
                async move {
                    let exists = Self::Record::exists_where(&mut db, condition).await?;
                    Ok(exists.then_some(()))
                }
            })
            .await?;
            Ok(found.is_some())
        }
    }
}

impl<R: AbstractRepository + ?Sized> AsyncRepository for R {}

/// Each shard a read across shards goes to, with its primary: the default shard alone under
/// `NoSharding`, as `dbs()`; every shard, in the registry's order, otherwise.
fn shard_dbs<R: AbstractRepository + ?Sized>(
    repository: &R,
) -> Vec<(ShardIdentifier, AsyncDb<'_>)> {
    let registry = repository.database_registry();
    match repository.sharding_strategy() {
        ShardingStrategy::NoSharding => {
            let shard = registry.default_shard();
            registry
                .primary(shard)
                .into_iter()
                .map(|db| (shard, db))
                .collect()
        }
        ShardingStrategy::EmbeddedBits => registry
            .shards()
            .into_iter()
            .zip(registry.primaries().into_vec())
            .collect(),
    }
}

/// `read` on every shard at the same time, the answers in shard order: a read across sixteen
/// shards costs about one shard's round trip. All or nothing, as a shard-by-shard read is: when a
/// shard fails, the reads still running are dropped and that shard's own error is returned (the
/// error a single-shard read gives), the shard named in a WARN line.
async fn on_each<I, T, F>(
    table: &str,
    shards: Vec<(ShardIdentifier, I)>,
    read: impl Fn(I) -> F,
) -> Result<Vec<T>, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    let reads = shards.into_iter().map(|(shard, on)| {
        let answer = read(on);
        async move { answer.await.map_err(|error| (shard, error)) }
    });
    try_join_all(reads)
        .await
        .map_err(|(shard, error)| failed(table, shard, error))
}

/// `read` on every shard at the same time, answered as a shard-by-shard read answers: the answers
/// are taken in shard order, the first shard with one wins and the reads after it are dropped, and
/// a shard's failure fails the read only when every shard before it answered `None` ("not here"),
/// when a shard-by-shard read would have reached it.
async fn first_answer<I, T, F>(
    table: &str,
    shards: Vec<(ShardIdentifier, I)>,
    read: impl Fn(I) -> F,
) -> Result<Option<T>, Error>
where
    F: Future<Output = Result<Option<T>, Error>>,
{
    let mut answers: FuturesOrdered<_> = shards
        .into_iter()
        .map(|(shard, on)| {
            let answer = read(on);
            async move { (shard, answer.await) }
        })
        .collect();
    while let Some((shard, answer)) = answers.next().await {
        match answer {
            Ok(None) => {}
            Ok(found) => return Ok(found),
            Err(error) => return Err(failed(table, shard, error)),
        }
    }
    Ok(None)
}

/// The WARN line naming the shard a read across shards failed on; the error goes back as it is.
fn failed(table: &str, shard: ShardIdentifier, error: Error) -> Error {
    warn!(
        "Reading {table} failed on one shard, so the read across shards failed [shard=({},{})]: \
         {error}",
        shard.group, shard.member
    );
    error
}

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

// ---- A batch past one statement's limit on values (`max_values_per_statement`) is written in
// ---- statements of `rows_per_statement(dialect, R::COLUMNS)` rows, one after another in the rows' order,
// ---- on the db it was given. No transaction or savepoint is opened for them: inside the
// ---- caller's transaction they join it; with none open each statement is saved as it runs, so a
// ---- failed one leaves the ones before it saved.

/// `R::insert` of every record. Returns how many rows were written.
async fn insert_records<R: TableRecord>(
    db: &mut AsyncDb<'_>,
    records: &[R],
) -> Result<usize, Error> {
    let mut written = 0;
    for chunk in records.chunks(rows_per_statement(db.dialect(), R::COLUMNS)) {
        written += R::insert(db, chunk).await?;
    }
    Ok(written)
}

/// `R::insert_returning` of every record: the rows as written, in the records' order.
async fn insert_records_returning<R: TableRecord>(
    db: &mut AsyncDb<'_>,
    records: &[R],
) -> Result<Vec<R>, Error> {
    let mut returned = Vec::with_capacity(records.len());
    for chunk in records.chunks(rows_per_statement(db.dialect(), R::COLUMNS)) {
        returned.extend(R::insert_returning(db, chunk).await?);
    }
    Ok(returned)
}

/// `R::update_all` of every record. Returns how many rows changed, over all its statements.
async fn update_records<R: TableRecord>(
    db: &mut AsyncDb<'_>,
    records: &[R],
) -> Result<usize, Error> {
    let mut changed = 0;
    for chunk in records.chunks(rows_per_statement(db.dialect(), R::COLUMNS)) {
        changed += R::update_all(db, chunk).await?;
    }
    Ok(changed)
}

/// `R::update_all_returning` of every record: the rows as written.
async fn update_records_returning<R: TableRecord>(
    db: &mut AsyncDb<'_>,
    records: &[R],
) -> Result<Vec<R>, Error> {
    let mut returned = Vec::with_capacity(records.len());
    for chunk in records.chunks(rows_per_statement(db.dialect(), R::COLUMNS)) {
        returned.extend(R::update_all_returning(db, chunk).await?);
    }
    Ok(returned)
}
