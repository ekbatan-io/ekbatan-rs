//! `Repository`: every repository's selectors and ready-made methods, waited on.
//! `aio::AsyncRepository` is the async twin; both are given to every `AbstractRepository`.

use crate::aio::AsyncRepository;
use crate::blocking::{Db, Dbs, Transaction, block_on};
use crate::repository::aio::TableOf;
use crate::repository::{Condition, IdOf};
use crate::{AbstractRepository, Error, ShardKey};

/// Every repository's selectors and ready-made methods, with Java's SQL: Java's
/// `AbstractRepository` methods. Implemented for every `AbstractRepository`; the async twin is
/// `AsyncRepository`. A module that imports both traits must say which one it means.
pub trait Repository: AbstractRepository {
    // ---- The database selectors, for code that is not async (the async ones are on
    // ---- `AsyncRepository`). Each takes a shard key: `DefaultShard`, a `ShardIdentifier`, or
    // ---- an id, which covers Java's overloads.

    /// The primary: for writes, and reads that must be current. Java's `db(...)`.
    fn db(&self, key: impl ShardKey) -> Result<Db<'_>, Error> {
        AsyncRepository::db(self, key).map(Db::new)
    }

    /// Every shard's primary; only the default shard's under `NoSharding`. Java's `dbs()`.
    fn dbs(&self) -> Dbs<'_> {
        Dbs::new(AsyncRepository::dbs(self))
    }

    /// The replica: for reads that may lag. Java's `readonlyDb(...)`.
    fn readonly_db(&self, key: impl ShardKey) -> Result<Db<'_>, Error> {
        AsyncRepository::readonly_db(self, key).map(Db::new)
    }

    /// Every shard's replica. Java's `readonlyDbs()`.
    fn readonly_dbs(&self) -> Dbs<'_> {
        Dbs::new(AsyncRepository::readonly_dbs(self))
    }

    /// The caller's transaction, refused if it is on another shard than the key. Java's
    /// `txDb(...)`.
    fn tx_db<'a>(&'a self, tx: &'a mut Transaction, key: impl ShardKey) -> Result<Db<'a>, Error> {
        AsyncRepository::tx_db(self, tx.as_async(), key).map(Db::new)
    }

    /// The caller's transaction if given one, else the primary. Java's `txDbElseDb(...)`.
    fn tx_db_else_db<'a>(
        &'a self,
        tx: Option<&'a mut Transaction>,
        key: impl ShardKey,
    ) -> Result<Db<'a>, Error> {
        AsyncRepository::tx_db_else_db(self, tx.map(Transaction::as_async), key).map(Db::new)
    }

    // ---- Writes. Each joins `tx` when given one.

    /// Java's `add`.
    fn add(
        &self,
        tx: Option<&mut Transaction>,
        model: &Self::Persistable,
    ) -> Result<Self::Persistable, Error> {
        block_on(AsyncRepository::add(
            self,
            tx.map(Transaction::as_async),
            model,
        ))
    }

    /// Java's `addNoResult`.
    fn add_no_result(
        &self,
        tx: Option<&mut Transaction>,
        model: &Self::Persistable,
    ) -> Result<(), Error> {
        block_on(AsyncRepository::add_no_result(
            self,
            tx.map(Transaction::as_async),
            model,
        ))
    }

    /// Java's `addAll`.
    fn add_all(
        &self,
        tx: Option<&mut Transaction>,
        models: &[Self::Persistable],
    ) -> Result<Vec<Self::Persistable>, Error> {
        block_on(AsyncRepository::add_all(
            self,
            tx.map(Transaction::as_async),
            models,
        ))
    }

    /// Java's `addAllNoResult`.
    fn add_all_no_result(
        &self,
        tx: Option<&mut Transaction>,
        models: &[Self::Persistable],
    ) -> Result<(), Error> {
        block_on(AsyncRepository::add_all_no_result(
            self,
            tx.map(Transaction::as_async),
            models,
        ))
    }

    /// Java's `update`.
    fn update(
        &self,
        tx: Option<&mut Transaction>,
        model: &Self::Persistable,
    ) -> Result<Self::Persistable, Error> {
        block_on(AsyncRepository::update(
            self,
            tx.map(Transaction::as_async),
            model,
        ))
    }

    /// Java's `updateNoResult`.
    fn update_no_result(
        &self,
        tx: Option<&mut Transaction>,
        model: &Self::Persistable,
    ) -> Result<(), Error> {
        block_on(AsyncRepository::update_no_result(
            self,
            tx.map(Transaction::as_async),
            model,
        ))
    }

    /// Java's `updateAll`.
    fn update_all(
        &self,
        tx: Option<&mut Transaction>,
        models: &[Self::Persistable],
    ) -> Result<Vec<Self::Persistable>, Error> {
        block_on(AsyncRepository::update_all(
            self,
            tx.map(Transaction::as_async),
            models,
        ))
    }

    /// Java's `updateAllNoResult`.
    fn update_all_no_result(
        &self,
        tx: Option<&mut Transaction>,
        models: &[Self::Persistable],
    ) -> Result<(), Error> {
        block_on(AsyncRepository::update_all_no_result(
            self,
            tx.map(Transaction::as_async),
            models,
        ))
    }

    // ---- Reads. Each skips soft-deleted rows.

    /// Java's `findById`.
    fn find_by_id(&self, id: &IdOf<Self>) -> Result<Option<Self::Persistable>, Error> {
        block_on(AsyncRepository::find_by_id(self, id))
    }

    /// Java's `getById`.
    fn get_by_id(&self, id: &IdOf<Self>) -> Result<Self::Persistable, Error> {
        block_on(AsyncRepository::get_by_id(self, id))
    }

    /// Java's `findAllByIds`.
    fn find_all_by_ids(&self, ids: &[IdOf<Self>]) -> Result<Vec<Self::Persistable>, Error> {
        block_on(AsyncRepository::find_all_by_ids(self, ids))
    }

    /// Java's `findAll`.
    fn find_all(&self) -> Result<Vec<Self::Persistable>, Error> {
        block_on(AsyncRepository::find_all(self))
    }

    /// Java's `existsById`.
    fn exists_by_id(&self, id: &IdOf<Self>) -> Result<bool, Error> {
        block_on(AsyncRepository::exists_by_id(self, id))
    }

    /// Java's `count`.
    fn count(&self) -> Result<i64, Error> {
        block_on(AsyncRepository::count(self))
    }

    /// Java's `countWhere`: `condition` is a Diesel expression on this repository's table.
    fn count_where<P: Condition<TableOf<Self>>>(&self, condition: P) -> Result<i64, Error> {
        block_on(AsyncRepository::count_where(self, condition))
    }

    /// Java's `findOneWhere`.
    fn find_one_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> Result<Option<Self::Persistable>, Error> {
        block_on(AsyncRepository::find_one_where(self, condition))
    }

    /// Java's `findAllWhere`.
    fn find_all_where<P: Condition<TableOf<Self>>>(
        &self,
        condition: P,
    ) -> Result<Vec<Self::Persistable>, Error> {
        block_on(AsyncRepository::find_all_where(self, condition))
    }

    /// Java's `existsWhere`.
    fn exists_where<P: Condition<TableOf<Self>>>(&self, condition: P) -> Result<bool, Error> {
        block_on(AsyncRepository::exists_where(self, condition))
    }
}

impl<R: AbstractRepository + ?Sized> Repository for R {}
