//! Each database's part of the migrator, one file per database as Flyway has one module per
//! database: its history table, its lock, which statements run outside a transaction, the
//! session each file starts in, and how its errors and warnings read. MySQL and MariaDB share one
//! file, as in Flyway's `flyway-mysql`; SQLite has its own, as Flyway has its SQLite classes in
//! its core.
//!
//! The runner reaches them through [`Database`]. It is not Flyway's JDBC layer: each database
//! does what a Flyway user can see, with its own driver and plain `BEGIN` / `COMMIT`.

use std::future::Future;

use chrono::NaiveDateTime;

use super::convert::OldSql;
use super::history::NewRow;
use super::names::java_length;
use super::statements::Script;

pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;

/// Which of the two connections a step uses: the main one holds the lock and reads and writes
/// the history; the migration one runs the files. On MySQL, MariaDB and SQLite, and on
/// PostgreSQL without the transactional lock, they are one connection, as in Flyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Conn {
    Main,
    Migration,
}

/// A notice or warning the database sent with a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Warning {
    /// The SQL state: PostgreSQL's notice code; empty on MySQL and MariaDB, whose warnings come
    /// without one.
    pub state: String,
    pub code: i32,
    pub message: String,
}

/// A statement's failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SqlError {
    pub state: Option<String>,
    /// MySQL's and MariaDB's error number; 0 on PostgreSQL.
    pub code: i32,
    pub message: String,
}

impl SqlError {
    /// An error with no SQL state: a lost connection, a driver's own failure.
    pub(crate) fn other(message: impl Into<String>) -> SqlError {
        SqlError {
            state: None,
            code: 0,
            message: message.into(),
        }
    }

    /// Flyway's lines for an SQL error.
    pub(crate) fn details(&self) -> String {
        format!(
            "SQL State  : {}\nError Code : {}\nMessage    : {}\n",
            self.state.as_deref().unwrap_or("null"),
            self.code,
            self.message.trim()
        )
    }

    /// Flyway's message for a step that failed on an SQL error: the title, underlined, then the
    /// details.
    pub(crate) fn titled(&self, title: &str) -> String {
        format!(
            "{title}\n{}\n{}",
            "-".repeat(java_length(title)),
            self.details()
        )
    }
}

/// Flyway's `LOG.error(title, exception)`, for a failure it logs and goes on from ("Unable to
/// rollback transaction"): the line is the title alone, word for word, and the SQL error goes
/// with it as fields (`sql_state`, `error_code`, `error`), as Flyway's exception goes with its
/// line. A macro, so the line keeps the target of the module that logs it.
macro_rules! log_sql_error {
    ($title:expr, $error:expr) => {{
        let error: &$crate::migration::database::SqlError = &$error;
        tracing::error!(
            sql_state = error.state.as_deref().unwrap_or("null"),
            error_code = error.code,
            error = %error.message.trim(),
            "{}",
            $title
        )
    }};
}
pub(crate) use log_sql_error;

/// What one statement of a migration gave back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Executed {
    pub warnings: Vec<Warning>,
    pub results: Vec<StatementResult>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StatementResult {
    /// Rows changed (0 for DDL).
    Count(u64),
    /// A query's rows, as text (`None` for NULL).
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
    },
}

/// A history row as the table holds it.
#[derive(Clone, Debug)]
pub(crate) struct HistoryRow {
    pub installed_rank: i32,
    pub version: Option<String>,
    pub description: String,
    pub kind: String,
    pub script: String,
    pub checksum: Option<i32>,
    pub installed_on: Option<NaiveDateTime>,
    pub installed_by: String,
    pub execution_time: i32,
    pub success: bool,
}

/// Java's `String.hashCode`, which Flyway's lock names and numbers are made from.
pub(crate) fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// One database's part, with its connections open.
pub(crate) trait Database: Send + Sized {
    /// The identifiers quoted and joined with dots, as Flyway writes a table's name.
    fn quote(&self, identifiers: &[&str]) -> String;

    /// Whether DDL runs inside a transaction, so a failed file leaves nothing behind.
    fn supports_ddl_transactions(&self) -> bool;

    /// Whether the lock lives in a transaction on the main connection (PostgreSQL's
    /// transactional lock, SQLite's), so the history's changes under it are made in that
    /// transaction.
    fn lock_holds_transaction(&self) -> bool;

    /// Whether a release before this one could have kept a history here (`convert`): not on
    /// SQLite, which none of them ran on.
    fn kept_old_history(&self) -> bool {
        true
    }

    /// The schema the history lives in, unquoted: PostgreSQL's current schema, MySQL's and
    /// MariaDB's current database, SQLite's `main`.
    fn schema(&self) -> &str;

    /// The database's name (`${flyway:database}`); none on SQLite, whose driver gives none.
    fn catalog(&self) -> Option<&str>;

    /// The user the connection logged in as (`installed_by`, `${flyway:user}`).
    fn current_user(&self) -> &str;

    /// Why no schema could be found for the history (PostgreSQL's `search_path` empty, no
    /// database in a MySQL URL): Flyway's refusal, made once its first lines are logged.
    fn schema_problem(&self) -> Option<&str>;

    /// The scheme of the database's URL in Rust's form (`postgres://`), all the `Database:` line
    /// shows of a URL: it comes from the dialect, never from the URL's text.
    fn url_scheme(&self) -> &'static str;

    /// The product and its major and minor version, as Java's driver reports them and Flyway
    /// logs them (`PostgreSQL 17.12`, `MySQL 8.4`, `MariaDB 11.8`).
    fn product(&self) -> String;

    /// A file cut into statements, each marked for whether it can run in a transaction;
    /// statements this database's migrator doesn't run are refused.
    fn script(
        &self,
        text: &str,
        mixed: bool,
        conf_execute_in_transaction: Option<bool>,
        execute_in_transaction: bool,
    ) -> Result<Script, String>;

    /// The history table's statements, `table` being its unquoted name: Flyway's text.
    fn create_script(&self, table: &str) -> Vec<String>;

    /// Whether the history table exists.
    fn table_exists(&mut self, table: &str) -> impl Future<Output = Result<bool, SqlError>> + Send;

    /// Whether the history's schema exists.
    fn schema_exists(&mut self) -> impl Future<Output = Result<bool, SqlError>> + Send;

    /// Whether the history's schema holds no objects.
    fn schema_empty(&mut self) -> impl Future<Output = Result<bool, SqlError>> + Send;

    /// Creates the history's schema.
    fn create_schema(&mut self) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// The history rows after `after_rank`, by rank.
    fn select_history(
        &mut self,
        table: &str,
        after_rank: i32,
    ) -> impl Future<Output = Result<Vec<HistoryRow>, SqlError>> + Send;

    /// Adds a history row.
    fn insert_history(
        &mut self,
        table: &str,
        rank: i32,
        row: &NewRow,
        installed_by: &str,
    ) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// Writes a whole row as given, its time included: a row moved from the history the
    /// releases before this one kept.
    fn insert_row(
        &mut self,
        table: &str,
        row: &HistoryRow,
    ) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// The SQL that reads the history the releases before this one kept, takes their lock and
    /// marks the history moved (`convert`); `moved` is the mark's description.
    fn old_sql(&self, moved: &str) -> OldSql;

    /// Sets a row's description, type and checksum.
    fn update_history(
        &mut self,
        table: &str,
        rank: i32,
        description: &str,
        kind: &str,
        checksum: Option<i32>,
    ) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// Deletes the failed rows of a version, or of a repeatable's description.
    fn delete_failed(
        &mut self,
        table: &str,
        by_version: bool,
        filter: &str,
    ) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// `SELECT * FROM <table> FOR UPDATE`, before a row is written where DDL commits on its own.
    fn lock_table(&mut self, table: &str) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// Takes the migration lock for `table`, waiting for it as Flyway waits.
    fn lock(
        &mut self,
        table: &str,
        retry_count: i32,
    ) -> impl Future<Output = Result<(), String>> + Send;

    /// Gives the lock back. `failed`: what ran under it failed, and PostgreSQL's transactional
    /// lock rolls the main connection's work back, as Flyway's does.
    fn unlock(&mut self, failed: bool) -> impl Future<Output = Result<(), String>> + Send;

    /// What a migration may have changed in the session, put back, as Flyway does before each
    /// file and each history write.
    fn restore_original_state(
        &mut self,
        conn: Conn,
    ) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// Points the migration connection at the history's schema before a file, as Flyway does.
    fn change_current_schema(&mut self) -> impl Future<Output = Result<(), SqlError>> + Send;

    fn begin(&mut self, conn: Conn) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// JDBC's `setAutoCommit`, which Flyway calls around a migration that runs outside a
    /// transaction on a database with one connection whose lock holds a transaction (SQLite):
    /// on, the lock's transaction is committed first; off, a new one is begun.
    fn autocommit(&mut self, on: bool) -> impl Future<Output = Result<(), SqlError>> + Send {
        let _ = on;
        async { Ok(()) }
    }

    fn commit(&mut self, conn: Conn) -> impl Future<Output = Result<(), SqlError>> + Send;

    fn rollback(&mut self, conn: Conn) -> impl Future<Output = Result<(), SqlError>> + Send;

    /// Runs one statement of a migration as it is written.
    fn execute(
        &mut self,
        conn: Conn,
        sql: &str,
    ) -> impl Future<Output = Result<Executed, SqlError>> + Send;

    /// Runs PostgreSQL's `COPY ... FROM STDIN` with the data the file gives it, as Flyway's
    /// `CopyManager.copyIn` does; the count is the rows copied.
    fn copy_in(
        &mut self,
        conn: Conn,
        sql: &str,
        data: &str,
    ) -> impl Future<Output = Result<Executed, SqlError>> + Send;

    /// Closes the connections.
    fn close(self) -> impl Future<Output = ()> + Send;
}

/// A string as a PostgreSQL literal: `E'...'` reads the same whatever
/// `standard_conforming_strings` says.
pub(crate) fn pg_literal(text: &str) -> String {
    format!("E'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_hash_is_string_hash_code() {
        // Values Java's "...".hashCode() gives.
        assert_eq!(java_hash(""), 0);
        assert_eq!(java_hash("a"), 97);
        assert_eq!(java_hash("hello"), 99_162_322);
        // Wraps as Java's int does.
        assert_eq!(java_hash("polygenelubricants"), i32::MIN);
    }

    #[test]
    fn a_sql_error_reads_as_flyway_writes_it() {
        let error = SqlError {
            state: Some("42P01".to_owned()),
            code: 0,
            message: "ERROR: relation \"x\" does not exist\n  Position: 15 ".to_owned(),
        };
        assert_eq!(
            error.titled("Unable to insert row"),
            "Unable to insert row\n--------------------\nSQL State  : 42P01\nError Code : 0\n\
             Message    : ERROR: relation \"x\" does not exist\n  Position: 15\n"
        );
        assert_eq!(
            SqlError::other("closed").details(),
            "SQL State  : null\nError Code : 0\nMessage    : closed\n"
        );
    }

    #[test]
    fn literals_escape_quotes_and_backslashes() {
        assert_eq!(pg_literal("it's a \\ test"), "E'it''s a \\\\ test'");
    }
}
