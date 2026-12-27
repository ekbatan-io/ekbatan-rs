//! The schema the event tables live in: `eventlog` unless the app names another
//! (`sharding.eventlog_schema`, `with_eventlog_schema`).
//!
//! The tables are Diesel `table!`s (`tables.rs`), and Diesel writes their schema into the type,
//! so the name can't be a value there. Instead, each of Ekbatan's own queries on the two tables
//! is wrapped in [`InSchema`], which writes the query's SQL as usual and then names the tables in
//! the other schema: `"eventlog"."events"` becomes `"orders_eventlog"."events"`. Only these exact
//! names change (with their quotes, so `"eventlog"."events_archive"` is left alone), and only in
//! Ekbatan's queries: the app's own, on the same connection, run as written. On SQLite the tables
//! are plain `events` and `event_notifications` in the app's file whatever the name (its
//! connection drops the `eventlog.`), so the setting changes nothing there.

use diesel::QueryResult;
use diesel::backend::Backend;
use diesel::internal::derives::multiconnection::AstPassHelper;
use diesel::mariadb::Mariadb;
use diesel::mysql::Mysql;
use diesel::pg::Pg;
use diesel::query_builder::{AstPass, Query, QueryBuilder, QueryFragment, QueryId};
use diesel::query_dsl::RunQueryDslSupport;
use diesel::sqlite::Sqlite;

use diesel_async::methods::{ExecuteDsl, LoadQuery};
use diesel_async::{AsyncConnectionCore, RunQueryDsl};

use crate::aio::AsyncDb;
use crate::{AnyConnection, Error, MultiBackend};

/// The event tables' schema when the app names none.
pub const DEFAULT_EVENTLOG_SCHEMA: &str = "eventlog";

/// The event tables, as Ekbatan's queries name them in `eventlog`.
const TABLES: [&str; 2] = ["events", "event_notifications"];

/// The name rule, the same in Java and Python: 1 to 63 lowercase letters, digits and `_`, not
/// starting with a digit (63 is PostgreSQL's limit; MySQL's is 64). The migrations write the name
/// unquoted and Ekbatan's queries quoted, so `Orders` would be created as `orders` on PostgreSQL
/// and then not found.
pub(crate) fn check_eventlog_schema(name: &str) -> Result<(), Error> {
    if is_schema_name(name) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not \
             starting with a digit; got '{name}'"
        )))
    }
}

/// Whether `name` keeps the name rule above: 1 to 63 lowercase letters, digits and `_`, not
/// starting with a digit. The jobs table's schema (`jobs.schema`) keeps the same rule.
pub(crate) fn is_schema_name(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !name.as_bytes()[0].is_ascii_digit()
}

/// One of Ekbatan's queries on the event tables, with the tables in `schema`.
#[derive(Clone, Debug)]
pub(crate) struct InSchema<Q> {
    query: Q,
    schema: String,
}

impl<Q> InSchema<Q> {
    pub(crate) fn new(query: Q, schema: &str) -> Self {
        InSchema {
            query,
            schema: schema.to_owned(),
        }
    }
}

/// What `InSchema` needs of a backend: a query builder of its own, to write the query's SQL
/// apart, and the quote its identifiers take; `None` where the name changes nothing (SQLite).
pub(crate) trait EventlogBackend: Backend {
    fn new_query_builder(&self) -> Self::QueryBuilder;
    fn identifier_quote(&self) -> Option<char>;
}

impl EventlogBackend for Pg {
    fn new_query_builder(&self) -> Self::QueryBuilder {
        Default::default()
    }
    fn identifier_quote(&self) -> Option<char> {
        Some('"')
    }
}

impl EventlogBackend for Mysql {
    fn new_query_builder(&self) -> Self::QueryBuilder {
        Default::default()
    }
    fn identifier_quote(&self) -> Option<char> {
        Some('`')
    }
}

impl EventlogBackend for Mariadb {
    fn new_query_builder(&self) -> Self::QueryBuilder {
        Default::default()
    }
    fn identifier_quote(&self) -> Option<char> {
        Some('`')
    }
}

impl EventlogBackend for Sqlite {
    fn new_query_builder(&self) -> Self::QueryBuilder {
        Default::default()
    }
    fn identifier_quote(&self) -> Option<char> {
        None
    }
}

impl EventlogBackend for MultiBackend {
    fn new_query_builder(&self) -> Self::QueryBuilder {
        type Builder = <MultiBackend as Backend>::QueryBuilder;
        match self {
            MultiBackend::Postgresql(_) => Builder::Postgresql(Default::default()),
            MultiBackend::Mysql(_) => Builder::Mysql(Default::default()),
            MultiBackend::Mariadb(_) => Builder::Mariadb(Default::default()),
            MultiBackend::Sqlite(_) => Builder::Sqlite(Default::default()),
        }
    }
    fn identifier_quote(&self) -> Option<char> {
        match self {
            MultiBackend::Postgresql(backend) => backend.identifier_quote(),
            MultiBackend::Mysql(backend) => backend.identifier_quote(),
            MultiBackend::Mariadb(backend) => backend.identifier_quote(),
            MultiBackend::Sqlite(backend) => backend.identifier_quote(),
        }
    }
}

/// `sql` with the event tables named in `schema` instead of `eventlog`.
fn renamed(sql: &str, quote: char, schema: &str) -> String {
    let mut sql = sql.to_owned();
    for table in TABLES {
        sql = sql.replace(
            &format!("{quote}{DEFAULT_EVENTLOG_SCHEMA}{quote}.{quote}{table}{quote}"),
            &format!("{quote}{schema}{quote}.{quote}{table}{quote}"),
        );
    }
    sql
}

impl<Q, DB> QueryFragment<DB> for InSchema<Q>
where
    DB: EventlogBackend,
    Q: QueryFragment<DB>,
{
    fn walk_ast<'b>(&'b self, mut pass: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        // The binds, as the query has them; and a query that runs nothing (no rows to insert),
        // as it is, so it still runs nothing.
        if pass.bind_collector().is_some()
            || pass.debug_binds().is_some()
            || pass.count_binds().is_some()
            || self.query.is_noop(pass.backend())?
        {
            return self.query.walk_ast(pass);
        }
        let Some(quote) = pass.backend().identifier_quote() else {
            return self.query.walk_ast(pass);
        };
        // The SQL: the query's own, written apart, then renamed. The query is the whole
        // statement, so PostgreSQL's `$1`, `$2`, ... come out as they would have.
        let (sql, safe_to_cache) = {
            let backend = pass.backend();
            let mut builder = backend.new_query_builder();
            self.query.to_sql(&mut builder, backend)?;
            (
                renamed(&builder.finish(), quote, &self.schema),
                self.query.is_safe_to_cache_prepared(backend)?,
            )
        };
        pass.push_sql(&sql);
        if !safe_to_cache {
            pass.unsafe_to_cache_prepared();
        }
        Ok(())
    }
}

// The SQL depends on the name, a value, so the query has no static id: Diesel's statement caches
// key it by its SQL.
impl<Q> QueryId for InSchema<Q> {
    type QueryId = ();
    const HAS_STATIC_QUERY_ID: bool = false;
}

impl<Q: Query> Query for InSchema<Q> {
    type SqlType = Q::SqlType;
}

impl<Q> RunQueryDslSupport for InSchema<Q> {}

/// Ekbatan's event queries, run with the event tables in the db's `eventlog_schema`. With the
/// default name they run exactly as written, unwrapped.
impl AsyncDb<'_> {
    /// The schema to name the tables in, when it is not `eventlog`.
    pub(crate) fn renamed_eventlog(&self) -> Option<String> {
        let schema = self.eventlog_schema();
        (schema != DEFAULT_EVENTLOG_SCHEMA).then(|| schema.to_owned())
    }

    /// `load`, on the event tables.
    pub(crate) async fn load_eventlog<R, Q>(&mut self, query: Q) -> Result<Vec<R>, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        InSchema<Q>:
            for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        match self.renamed_eventlog() {
            None => self.load(query).await,
            Some(schema) => self.load(InSchema::new(query, &schema)).await,
        }
    }

    /// `get_result`, on the event tables.
    pub(crate) async fn get_result_eventlog<R, Q>(&mut self, query: Q) -> Result<R, Error>
    where
        Q: for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        InSchema<Q>:
            for<'q> LoadQuery<'q, AnyConnection, R> + RunQueryDsl<AnyConnection> + Send + 'static,
        R: Send + 'static,
    {
        match self.renamed_eventlog() {
            None => self.get_result(query).await,
            Some(schema) => self.get_result(InSchema::new(query, &schema)).await,
        }
    }

    /// `execute`, on the event tables.
    pub(crate) async fn execute_eventlog<Q>(&mut self, query: Q) -> Result<usize, Error>
    where
        Q: ExecuteDsl<AnyConnection> + RunQueryDsl<AnyConnection> + Send + 'static,
        InSchema<Q>: ExecuteDsl<AnyConnection> + RunQueryDsl<AnyConnection> + Send + 'static,
    {
        match self.renamed_eventlog() {
            None => self.execute(query).await,
            Some(schema) => self.execute(InSchema::new(query, &schema)).await,
        }
    }
}

/// An event statement run on one database's own connection (a multi-row INSERT, which the
/// multi-connection can't write), with the event tables in `schema` when one is given.
pub(crate) async fn execute_eventlog_on<C, Q>(
    connection: &mut C,
    query: Q,
    schema: Option<&str>,
) -> QueryResult<usize>
where
    C: AsyncConnectionCore + Send,
    C::Backend: EventlogBackend,
    Q: QueryFragment<C::Backend> + QueryId + Send + 'static,
{
    match schema {
        None => ExecuteDsl::execute(query, connection).await,
        Some(schema) => ExecuteDsl::execute(InSchema::new(query, schema), connection).await,
    }
}

#[cfg(test)]
mod tests {
    use diesel::prelude::*;

    use super::*;
    use crate::DbUuid;
    use crate::persistence::tables::{event_notifications, events};

    fn sql<DB, Q>(backend: DB, query: &Q) -> String
    where
        DB: EventlogBackend,
        Q: QueryFragment<DB>,
    {
        let mut builder = backend.new_query_builder();
        query.to_sql(&mut builder, &backend).unwrap();
        builder.finish()
    }

    #[test]
    fn the_name_rule() {
        for good in ["eventlog", "orders_eventlog", "_x", "a1", &"a".repeat(63)] {
            check_eventlog_schema(good).unwrap();
        }
        for bad in [
            "Orders",
            "orders-log",
            "1x",
            "",
            &"a".repeat(64),
            "ord\u{e9}rs",
            "a b",
        ] {
            let message = check_eventlog_schema(bad).unwrap_err().to_string();
            assert!(message.contains(&format!("got '{bad}'")), "{message}");
        }
        assert_eq!(
            check_eventlog_schema("Orders").unwrap_err().to_string(),
            "invalid configuration: eventlog_schema must be 1 to 63 lowercase letters, digits \
             or underscores, not starting with a digit; got 'Orders'"
        );
    }

    #[test]
    fn only_the_two_tables_are_renamed() {
        let text = "SELECT \"eventlog\".\"events\".\"id\" FROM \"eventlog\".\"events\" JOIN \
                    \"eventlog\".\"events_archive\" JOIN \"eventlog\".\"event_notifications\" \
                    JOIN \"eventlog\".\"event_notifications_x\" JOIN \"my_eventlog\".\"events\"";
        assert_eq!(
            renamed(text, '"', "orders_eventlog"),
            "SELECT \"orders_eventlog\".\"events\".\"id\" FROM \"orders_eventlog\".\"events\" \
             JOIN \"eventlog\".\"events_archive\" JOIN \"orders_eventlog\".\"event_notifications\" \
             JOIN \"eventlog\".\"event_notifications_x\" JOIN \"my_eventlog\".\"events\""
        );
    }

    #[test]
    fn every_backend_renames_but_sqlite() {
        let query = || {
            InSchema::new(
                events::table
                    .filter(events::delivered.eq(false))
                    .filter(events::id.eq(DbUuid(uuid::Uuid::nil())))
                    .select(events::id),
                "orders_eventlog",
            )
        };
        let pg = sql(MultiBackend::Postgresql(Pg), &query());
        assert!(pg.contains("FROM \"orders_eventlog\".\"events\""), "{pg}");
        assert!(
            pg.contains("\"orders_eventlog\".\"events\".\"id\" = $2"),
            "{pg}"
        );
        assert!(!pg.contains("\"eventlog\""), "{pg}");
        assert_eq!(pg, sql(Pg, &query()));
        for (multi, own) in [
            (
                sql(MultiBackend::Mysql(Mysql), &query()),
                sql(Mysql, &query()),
            ),
            (
                sql(MultiBackend::Mariadb(Mariadb), &query()),
                sql(Mariadb, &query()),
            ),
        ] {
            assert!(multi.contains("FROM `orders_eventlog`.`events`"), "{multi}");
            assert!(!multi.contains("`eventlog`"), "{multi}");
            assert_eq!(multi, own);
        }
        let sqlite = sql(MultiBackend::Sqlite(Sqlite), &query());
        assert!(sqlite.contains("FROM `eventlog`.`events`"), "{sqlite}");
        let update = InSchema::new(
            diesel::update(
                event_notifications::table
                    .filter(event_notifications::id.eq_any(vec![DbUuid(uuid::Uuid::nil())])),
            )
            .set(event_notifications::state.eq("SUCCEEDED".to_owned())),
            "orders_eventlog",
        );
        let pg = sql(MultiBackend::Postgresql(Pg), &update);
        assert!(
            pg.starts_with("UPDATE \"orders_eventlog\".\"event_notifications\""),
            "{pg}"
        );
    }
}
