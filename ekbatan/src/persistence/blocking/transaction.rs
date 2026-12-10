//! `Transaction`, and `TransactionManager`'s `begin` / `in_transaction`: the blocking ones.
//! `aio::AsyncTransaction` and `aio::AsyncTransactionManager` are the async twins.

use crate::aio::AsyncTransaction;
use crate::blocking::{Db, block_on, runtime};
use crate::telemetry::transaction_span;
use crate::{Error, ShardIdentifier, TransactionManager};

impl TransactionManager {
    /// Takes a primary connection and opens a transaction on it. End it with `commit()` or
    /// `rollback()`; a transaction dropped without either has its connection closed.
    pub fn begin(&self) -> Result<Transaction, Error> {
        block_on(self.as_async().begin()).map(Transaction::new)
    }

    /// Java's `inTransaction(block)`: commits if the block returns `Ok`, rolls back if it
    /// returns `Err`, keeping the block's error as Java does.
    pub fn in_transaction<R>(
        &self,
        block: impl FnOnce(&mut Transaction) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let span = transaction_span(self.shard_identifier());
        let attached = span.context().attach();
        let result = (|| {
            let mut transaction = self.begin()?;
            match block(&mut transaction) {
                Ok(value) => {
                    transaction.commit()?;
                    Ok(value)
                }
                Err(error) => {
                    transaction.roll_back_after(&error);
                    Err(error)
                }
            }
        })();
        drop(attached);
        span.finish(result)
    }
}

/// A connection with a transaction open on it: Java's `Transaction`. Its async twin is
/// `AsyncTransaction`. End it with `commit()` or `rollback()`; one
/// dropped without either has its connection closed, and the database rolls it back.
pub struct Transaction {
    /// `None` only once `commit` or `rollback` took it.
    inner: Option<AsyncTransaction>,
}

impl Transaction {
    pub fn new(transaction: AsyncTransaction) -> Self {
        Transaction {
            inner: Some(transaction),
        }
    }

    fn inner(&mut self) -> &mut AsyncTransaction {
        self.inner
            .as_mut()
            .expect("a transaction is only taken when it ends")
    }

    pub fn shard(&self) -> ShardIdentifier {
        self.inner
            .as_ref()
            .expect("a transaction is only taken when it ends")
            .shard()
    }

    /// Statements inside the transaction.
    pub fn db(&mut self) -> Db<'_> {
        Db::new(self.inner().db())
    }

    /// The async transaction underneath, for an async call that takes one.
    pub fn as_async(&mut self) -> &mut AsyncTransaction {
        self.inner()
    }

    pub fn commit(mut self) -> Result<(), Error> {
        let transaction = self.inner.take().expect("taken only here");
        block_on(transaction.commit())
    }

    pub fn rollback(mut self) -> Result<(), Error> {
        let transaction = self.inner.take().expect("taken only here");
        block_on(transaction.rollback())
    }

    fn roll_back_after(mut self, cause: &Error) {
        let transaction = self.inner.take().expect("taken only here");
        block_on(transaction.roll_back_after(cause));
    }
}

impl Drop for Transaction {
    /// The pooled connection hands itself back (or closes) on the runtime it came from, which
    /// must be current when it is dropped.
    fn drop(&mut self) {
        if let Some(transaction) = self.inner.take() {
            let _inside = runtime().enter();
            drop(transaction);
        }
    }
}
