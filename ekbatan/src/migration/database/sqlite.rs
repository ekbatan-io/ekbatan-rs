//! SQLite's part of the migrator: what Flyway 13.10.3's `SQLiteDatabase`, `SQLiteConnection`,
//! `SQLiteSchema`, `SQLiteTable` and `SQLiteParser` do that a user can see. Flyway's history
//! table, its own text (`installed_on` is UTC text with milliseconds), the schema `main`, no
//! user (`installed_by` is empty, and `${flyway:database}` has no value), one connection for
//! everything, and no lock: Flyway logs that SQLite can't lock, and runs each migration inside
//! the transaction it opens for the lock.
//!
//! Two things differ, on purpose:
//! - That transaction starts `BEGIN IMMEDIATE`, as every transaction on the framework's SQLite
//!   connections does, so a second migrator waits for the first (up to `busy_timeout`) instead
//!   of failing part way through.
//! - A `_sqlx_migrations` table is never taken for the history the releases before this one
//!   kept: none of them ran on SQLite.
//!
//! Statements run through SQLite's own calls on a blocking thread, as the xerial driver runs
//! them, and an error reads as that driver writes it: `[SQLITE_ERROR] SQL error or missing
//! database (no such table: t)`, SQLite's primary result code as the error code, no SQL state.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::NaiveDateTime;
use libsqlite3_sys as ffi;
use tracing::{debug, info};

use super::{Conn, Database, Executed, HistoryRow, SqlError, StatementResult, log_sql_error};
use crate::migration::convert::OldSql;
use crate::migration::history::NewRow;
use crate::migration::statements::{self, Script, Syntax};
use crate::persistence::sqlite::SqliteConnection;
use crate::persistence::{DriverConnection, driver_connection};
use crate::{DataSourceConfig, Error};

/// The schema SQLite's file is, as Flyway's `SQLiteConnection` names it.
const MAIN: &str = "main";

/// What Flyway's `SQLiteSchema.doEmpty` doesn't count.
const SYSTEM_TABLES: [&str; 2] = ["android_metadata", "sqlite_sequence"];

/// SQLite, with its file open: Flyway's `SQLiteDatabase` and `SQLiteConnection`.
pub(crate) struct Sqlite {
    conn: Arc<Mutex<SqliteConnection>>,
    /// The library's major and minor version, as the driver reports them.
    version: (u32, u32),
    /// The lock's transaction is open (Flyway's `TransactionalExecutionTemplate` around it):
    /// a migration's own commit starts the next transaction at once, as JDBC does with
    /// auto-commit off.
    locked: bool,
}

/// The rows a query gave, as text.
type Rows = Vec<Vec<Option<String>>>;

impl Sqlite {
    /// Opens the file as the app opens it (its pragmas, the `decimal` collation).
    pub(crate) async fn open(config: &DataSourceConfig) -> Result<Sqlite, Error> {
        let DriverConnection::Sqlite(conn) = driver_connection(config).await? else {
            return Err(Error::Config(
                "the migrator's SQLite connection came back as another database's".to_owned(),
            ));
        };
        Ok(Sqlite {
            conn: Arc::new(Mutex::new(conn)),
            version: library_version(),
            locked: false,
        })
    }

    /// Runs `call` on the connection, on a blocking thread.
    async fn with<R, F>(&self, call: F) -> Result<R, SqlError>
    where
        R: Send + 'static,
        F: FnOnce(*mut ffi::sqlite3) -> Result<R, SqlError> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
            // SAFETY: the pointer is used only inside `call`, while the connection is borrowed
            // and nothing else uses it.
            unsafe { conn.diesel().with_raw_connection(call) }
        })
        .await
        .map_err(|e| SqlError::other(format!("the SQLite call stopped: {e}")))?
    }

    async fn run(&self, sql: &str) -> Result<Vec<StatementResult>, SqlError> {
        let sql = sql.to_owned();
        // SAFETY: `db` is the open connection `with` lends.
        self.with(move |db| unsafe { run(db, &sql) }).await
    }

    /// The first query's rows.
    async fn rows(&self, sql: &str) -> Result<Rows, SqlError> {
        Ok(self
            .run(sql)
            .await?
            .into_iter()
            .find_map(|result| match result {
                StatementResult::Rows { rows, .. } => Some(rows),
                StatementResult::Count(_) => None,
            })
            .unwrap_or_default())
    }

    /// Whether a transaction is open on the connection, as SQLite itself tells.
    async fn in_transaction(&self) -> Result<bool, SqlError> {
        // SAFETY: `db` is the open connection `with` lends.
        self.with(|db| Ok(unsafe { ffi::sqlite3_get_autocommit(db) } == 0))
            .await
    }

    fn table(&self, table: &str) -> String {
        self.quote(&[MAIN, table])
    }

    /// Flyway's `SQLiteTable.doLock`, where Flyway's `Table.lock` calls it.
    /// `BEGIN IMMEDIATE`, tried again while another connection writes: each try waits
    /// `busy_timeout`, then 100 ms more before the next, as Flyway waits for MySQL's lock.
    async fn write_lock(&mut self) -> Result<(), SqlError> {
        loop {
            match self.run("BEGIN IMMEDIATE").await {
                Ok(_) => return Ok(()),
                Err(e) if e.code == SQLITE_BUSY => {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Where Flyway logs "Unable to lock TABLE as SQLite does not support locking. No
    /// concurrent migration supported.": here the file's write lock is held, and a second
    /// migrator waits for it.
    fn log_locked(&self, table: &str) {
        debug!(
            "Locked {} with SQLite's write lock on the file (BEGIN IMMEDIATE): a concurrent \
             migration waits for it.",
            self.table(table)
        );
    }
}

/// SQLite's version, from the library linked in: `3.54.1` gives `(3, 54)`.
fn library_version() -> (u32, u32) {
    // SAFETY: SQLite gives a static, NUL-terminated string.
    let text = unsafe { CStr::from_ptr(ffi::sqlite3_libversion()) }.to_string_lossy();
    let mut parts = text.split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// A string as an SQLite literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

fn number(value: &Option<String>) -> Option<i32> {
    value.as_deref().and_then(|n| n.trim().parse().ok())
}

/// Runs each statement of `sql` in turn: a query's rows as text, or the rows the statement
/// changed, as the driver counts them (SQLite's `changes()`).
///
/// # Safety
/// `db` must be an open connection that nothing else uses meanwhile.
unsafe fn run(db: *mut ffi::sqlite3, sql: &str) -> Result<Vec<StatementResult>, SqlError> {
    let text =
        CString::new(sql).map_err(|_| SqlError::other("the statement holds a NUL character"))?;
    let mut rest: *const c_char = text.as_ptr();
    let mut results = Vec::new();
    loop {
        let mut statement: *mut ffi::sqlite3_stmt = std::ptr::null_mut();
        let mut next: *const c_char = std::ptr::null();
        // SAFETY: `rest` points into `text`, which outlives the call; the out-pointers are
        // locals.
        let code = unsafe { ffi::sqlite3_prepare_v2(db, rest, -1, &mut statement, &mut next) };
        if code != ffi::SQLITE_OK {
            // SAFETY: `db` is open.
            return Err(unsafe { last_error(db) });
        }
        if statement.is_null() {
            // only blanks and comments were left
            break;
        }
        // SAFETY: `statement` was just prepared on `db`, and is finalized right after.
        let result = unsafe { step_all(db, statement) };
        // SAFETY: as above; it is not used again.
        unsafe { ffi::sqlite3_finalize(statement) };
        results.push(result?);
        // SAFETY: SQLite sets `next` inside `text`, at its NUL at the latest.
        if next.is_null() || unsafe { *next } == 0 {
            break;
        }
        rest = next;
    }
    Ok(results)
}

/// # Safety
/// `statement` must be a prepared statement of `db`, not yet finalized.
unsafe fn step_all(
    db: *mut ffi::sqlite3,
    statement: *mut ffi::sqlite3_stmt,
) -> Result<StatementResult, SqlError> {
    // SAFETY: as the function asks.
    let count = unsafe { ffi::sqlite3_column_count(statement) };
    let columns: Vec<String> = (0..count)
        .map(|i| {
            // SAFETY: `i` is a column of `statement`; SQLite's name lives until the next call.
            let name = unsafe { ffi::sqlite3_column_name(statement, i) };
            if name.is_null() {
                String::new()
            } else {
                // SAFETY: a NUL-terminated string SQLite gave.
                unsafe { CStr::from_ptr(name) }
                    .to_string_lossy()
                    .into_owned()
            }
        })
        .collect();
    let mut rows = Vec::new();
    loop {
        // SAFETY: as the function asks.
        match unsafe { ffi::sqlite3_step(statement) } {
            ffi::SQLITE_ROW => rows.push(
                (0..count)
                    // SAFETY: a row is ready and `i` is one of its columns.
                    .map(|i| unsafe { column(statement, i) })
                    .collect(),
            ),
            ffi::SQLITE_DONE => break,
            // SAFETY: `db` is open.
            _ => return Err(unsafe { last_error(db) }),
        }
    }
    Ok(if count > 0 {
        StatementResult::Rows { columns, rows }
    } else {
        // SAFETY: `db` is open.
        StatementResult::Count(u64::try_from(unsafe { ffi::sqlite3_changes64(db) }).unwrap_or(0))
    })
}

/// # Safety
/// A row of `statement` must be ready, and `i` one of its columns.
unsafe fn column(statement: *mut ffi::sqlite3_stmt, i: i32) -> Option<String> {
    // SAFETY: as the function asks; the text is read before the next call on the statement.
    unsafe {
        if ffi::sqlite3_column_type(statement, i) == ffi::SQLITE_NULL {
            return None;
        }
        let text = ffi::sqlite3_column_text(statement, i);
        let length = usize::try_from(ffi::sqlite3_column_bytes(statement, i)).unwrap_or(0);
        if text.is_null() {
            return Some(String::new());
        }
        Some(String::from_utf8_lossy(std::slice::from_raw_parts(text, length)).into_owned())
    }
}

/// # Safety
/// `db` must be open, with the failed call the last one made on it.
unsafe fn last_error(db: *mut ffi::sqlite3) -> SqlError {
    // SAFETY: as the function asks; the message is copied before any other call.
    let (code, message) = unsafe {
        (
            ffi::sqlite3_extended_errcode(db),
            CStr::from_ptr(ffi::sqlite3_errmsg(db))
                .to_string_lossy()
                .into_owned(),
        )
    };
    driver_error(code, &message)
}

/// An SQLite error as the xerial driver (`org.xerial:sqlite-jdbc`) gives it to Flyway: its
/// `SQLiteErrorCode`'s name and meaning, then SQLite's message; the primary result code as the
/// error code, and no SQL state.
/// SQLite's "database is locked": another connection writes.
const SQLITE_BUSY: i32 = 5;

pub(crate) fn driver_error(code: i32, message: &str) -> SqlError {
    let (name, meaning) = error_code(code)
        .or_else(|| error_code(code & 0xff))
        .unwrap_or(("UNKNOWN_ERROR", "unknown error"));
    SqlError {
        state: None,
        code: code & 0xff,
        message: format!("[{name}] {meaning} ({message})"),
    }
}

/// The xerial driver's `SQLiteErrorCode`, for the codes a migration meets.
fn error_code(code: i32) -> Option<(&'static str, &'static str)> {
    Some(match code {
        1 => ("SQLITE_ERROR", "SQL error or missing database"),
        2 => ("SQLITE_INTERNAL", "Internal logic error in SQLite"),
        3 => ("SQLITE_PERM", "Access permission denied"),
        4 => ("SQLITE_ABORT", "Callback routine requested an abort"),
        5 => ("SQLITE_BUSY", "The database file is locked"),
        6 => ("SQLITE_LOCKED", "A table in the database is locked"),
        7 => ("SQLITE_NOMEM", "A malloc() failed"),
        8 => ("SQLITE_READONLY", "Attempt to write a readonly database"),
        9 => (
            "SQLITE_INTERRUPT",
            "Operation terminated by sqlite3_interrupt()",
        ),
        10 => ("SQLITE_IOERR", "Some kind of disk I/O error occurred"),
        11 => ("SQLITE_CORRUPT", "The database disk image is malformed"),
        12 => ("SQLITE_NOTFOUND", "NOT USED. Table or record not found"),
        13 => ("SQLITE_FULL", "Insertion failed because database is full"),
        14 => ("SQLITE_CANTOPEN", "Unable to open the database file"),
        15 => ("SQLITE_PROTOCOL", "NOT USED. Database lock protocol error"),
        16 => ("SQLITE_EMPTY", "Database is empty"),
        17 => ("SQLITE_SCHEMA", "The database schema changed"),
        18 => ("SQLITE_TOOBIG", "String or BLOB exceeds size limit"),
        19 => ("SQLITE_CONSTRAINT", "Abort due to constraint violation"),
        20 => ("SQLITE_MISMATCH", "Data type mismatch"),
        21 => ("SQLITE_MISUSE", "Library used incorrectly"),
        22 => ("SQLITE_NOLFS", "Uses OS features not supported on host"),
        23 => ("SQLITE_AUTH", "Authorization denied"),
        24 => ("SQLITE_FORMAT", "Auxiliary database format error"),
        25 => ("SQLITE_RANGE", "2nd parameter to sqlite3_bind out of range"),
        26 => ("SQLITE_NOTADB", "File opened that is not a database file"),
        275 => ("SQLITE_CONSTRAINT_CHECK", "A CHECK constraint failed"),
        787 => (
            "SQLITE_CONSTRAINT_FOREIGNKEY",
            "A foreign key constraint failed",
        ),
        1299 => ("SQLITE_CONSTRAINT_NOTNULL", "A NOT NULL constraint failed"),
        1555 => (
            "SQLITE_CONSTRAINT_PRIMARYKEY",
            "A PRIMARY KEY constraint failed",
        ),
        1811 => (
            "SQLITE_CONSTRAINT_TRIGGER",
            "A RAISE function within a trigger fired, causing the SQL statement to abort",
        ),
        2067 => ("SQLITE_CONSTRAINT_UNIQUE", "A UNIQUE constraint failed"),
        _ => return None,
    })
}

impl Database for Sqlite {
    fn quote(&self, identifiers: &[&str]) -> String {
        identifiers
            .iter()
            .map(|id| format!("\"{}\"", id.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(".")
    }

    fn supports_ddl_transactions(&self) -> bool {
        true
    }

    fn lock_holds_transaction(&self) -> bool {
        true
    }

    fn kept_old_history(&self) -> bool {
        false
    }

    fn schema(&self) -> &str {
        MAIN
    }

    fn catalog(&self) -> Option<&str> {
        // The driver's `getCatalog()` gives null.
        None
    }

    fn current_user(&self) -> &str {
        // Flyway's `SQLiteDatabase.doGetCurrentUser`.
        ""
    }

    fn schema_problem(&self) -> Option<&str> {
        None
    }

    fn url_scheme(&self) -> &'static str {
        "sqlite://"
    }

    fn product(&self) -> String {
        format!("SQLite {}.{}", self.version.0, self.version.1)
    }

    fn script(
        &self,
        text: &str,
        mixed: bool,
        conf_execute_in_transaction: Option<bool>,
        execute_in_transaction: bool,
    ) -> Result<Script, String> {
        let mut found = statements::cut(text, Syntax::Sqlite);
        for statement in &mut found {
            statement.transactional = !statements::is_sqlite_foreign_keys_pragma(&statement.sql);
        }
        statements::script(
            found,
            mixed,
            conf_execute_in_transaction,
            execute_in_transaction,
        )
    }

    fn create_script(&self, table: &str) -> Vec<String> {
        // Flyway's `SQLiteDatabase.getRawCreateScript`, names and all.
        vec![
            format!(
                "CREATE TABLE {} (\n    \"installed_rank\" INT NOT NULL PRIMARY KEY,\n    \
                 \"version\" VARCHAR(50),\n    \"description\" VARCHAR(200) NOT NULL,\n    \
                 \"type\" VARCHAR(20) NOT NULL,\n    \"script\" VARCHAR(1000) NOT NULL,\n    \
                 \"checksum\" INT,\n    \"installed_by\" VARCHAR(100) NOT NULL,\n    \
                 \"installed_on\" TEXT NOT NULL DEFAULT \
                 (strftime('%Y-%m-%d %H:%M:%f','now')),\n    \
                 \"execution_time\" INT NOT NULL,\n    \"success\" BOOLEAN NOT NULL\n)",
                self.table(table)
            ),
            format!("CREATE INDEX \"{MAIN}\".\"{table}_s_idx\" ON \"{table}\" (\"success\")"),
        ]
    }

    async fn table_exists(&mut self, table: &str) -> Result<bool, SqlError> {
        let sql = format!(
            "SELECT count(tbl_name) FROM {}.sqlite_master WHERE type='table' AND tbl_name={}",
            self.quote(&[MAIN]),
            literal(table)
        );
        let rows = self.rows(&sql).await?;
        Ok(rows
            .first()
            .and_then(|row| row.first())
            .and_then(number)
            .unwrap_or(0)
            > 0)
    }

    async fn schema_exists(&mut self) -> Result<bool, SqlError> {
        // Flyway's `SQLiteSchema.doExists`: the schema exists when its tables can be listed.
        let sql = format!(
            "SELECT tbl_name FROM {}.sqlite_master WHERE type='table'",
            self.quote(&[MAIN])
        );
        Ok(self.rows(&sql).await.is_ok())
    }

    async fn schema_empty(&mut self) -> Result<bool, SqlError> {
        let sql = format!(
            "SELECT tbl_name FROM {}.sqlite_master WHERE type='table'",
            self.quote(&[MAIN])
        );
        let rows = self.rows(&sql).await?;
        Ok(rows
            .iter()
            .filter_map(|row| row.first().cloned().flatten())
            .all(|name| SYSTEM_TABLES.contains(&name.as_str())))
    }

    async fn create_schema(&mut self) -> Result<(), SqlError> {
        info!("SQLite does not support creating schemas. Schema not created: {MAIN}");
        Ok(())
    }

    async fn select_history(
        &mut self,
        table: &str,
        after_rank: i32,
    ) -> Result<Vec<HistoryRow>, SqlError> {
        let sql = format!(
            "SELECT \"installed_rank\",\"version\",\"description\",\"type\",\"script\",\
             \"checksum\",\"installed_on\",\"installed_by\",\"execution_time\",\"success\" FROM \
             {} WHERE \"installed_rank\" > {after_rank} ORDER BY \"installed_rank\"",
            self.table(table)
        );
        let rows = self.rows(&sql).await?;
        Ok(rows
            .iter()
            .map(|row| HistoryRow {
                installed_rank: number(&row[0]).unwrap_or(0),
                version: row[1].clone(),
                description: text(&row[2]),
                kind: text(&row[3]),
                script: text(&row[4]),
                checksum: number(&row[5]),
                installed_on: row[6]
                    .as_deref()
                    .and_then(|on| NaiveDateTime::parse_from_str(on, "%Y-%m-%d %H:%M:%S%.f").ok()),
                installed_by: text(&row[7]),
                execution_time: number(&row[8]).unwrap_or(0),
                success: number(&row[9]).unwrap_or(0) != 0,
            })
            .collect())
    }

    async fn insert_history(
        &mut self,
        table: &str,
        rank: i32,
        row: &NewRow,
        installed_by: &str,
    ) -> Result<(), SqlError> {
        let sql = format!(
            "INSERT INTO {} (\"installed_rank\", \"version\", \"description\", \"type\", \
             \"script\", \"checksum\", \"installed_by\", \"execution_time\", \"success\") VALUES \
             ({rank}, {}, {}, {}, {}, {}, {}, {}, {})",
            self.table(table),
            row.version
                .as_ref()
                .map_or("NULL".to_owned(), |v| literal(v.text())),
            literal(&row.description),
            literal(row.kind.as_str()),
            literal(&row.script),
            row.checksum.map_or("NULL".to_owned(), |c| c.to_string()),
            literal(installed_by),
            row.execution_time,
            // Flyway's `SQLiteDatabase.getBooleanTrue` and `getBooleanFalse`.
            if row.success { 1 } else { 0 }
        );
        self.run(&sql).await.map(drop)
    }

    async fn insert_row(&mut self, table: &str, row: &HistoryRow) -> Result<(), SqlError> {
        let sql = format!(
            "INSERT INTO {} (\"installed_rank\", \"version\", \"description\", \"type\", \
             \"script\", \"checksum\", \"installed_on\", \"installed_by\", \
             \"execution_time\", \"success\") VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
            self.table(table),
            row.installed_rank,
            row.version.as_deref().map_or("NULL".to_owned(), literal),
            literal(&row.description),
            literal(&row.kind),
            literal(&row.script),
            row.checksum.map_or("NULL".to_owned(), |c| c.to_string()),
            row.installed_on
                .map_or("strftime('%Y-%m-%d %H:%M:%f','now')".to_owned(), |t| {
                    literal(&t.format("%Y-%m-%d %H:%M:%S%.3f").to_string())
                }),
            literal(&row.installed_by),
            row.execution_time,
            if row.success { 1 } else { 0 }
        );
        self.run(&sql).await.map(drop)
    }

    fn old_sql(&self, _moved: &str) -> OldSql {
        // Never run: `kept_old_history` is false, as no release before this one ran on SQLite.
        OldSql {
            count_moved: String::new(),
            select_sqlx: String::new(),
            select_ekbatan: String::new(),
            lock: String::new(),
            unlock: String::new(),
            mark: String::new(),
        }
    }

    async fn update_history(
        &mut self,
        table: &str,
        rank: i32,
        description: &str,
        kind: &str,
        checksum: Option<i32>,
    ) -> Result<(), SqlError> {
        let sql = format!(
            "UPDATE {} SET \"description\"={} , \"type\"={} , \"checksum\"={} WHERE \
             \"installed_rank\"={rank}",
            self.table(table),
            literal(description),
            literal(kind),
            checksum.map_or("NULL".to_owned(), |c| c.to_string()),
        );
        self.run(&sql).await.map(drop)
    }

    async fn delete_failed(
        &mut self,
        table: &str,
        by_version: bool,
        filter: &str,
    ) -> Result<(), SqlError> {
        let sql = format!(
            "DELETE FROM {} WHERE \"success\" = 0 AND \"{}\" = {}",
            self.table(table),
            if by_version { "version" } else { "description" },
            literal(filter)
        );
        self.run(&sql).await.map(drop)
    }

    async fn lock_table(&mut self, table: &str) -> Result<(), SqlError> {
        // Not called: SQLite runs DDL in transactions. Flyway's `doLock` would log this.
        self.log_locked(table);
        Ok(())
    }

    async fn lock(&mut self, table: &str, _retry_count: i32) -> Result<(), String> {
        // Flyway's default `Connection.lock`: a transaction, then `Table.lock`, which looks for
        // the table and, when it is there, logs that SQLite can't lock it. Flyway's transaction
        // takes no lock; this one is the file's write lock, waited for as long as it takes, as
        // Flyway waits for MySQL's named lock: a second migrator waits for the first.
        self.write_lock()
            .await
            .map_err(|e| e.titled("Unable to commit transaction"))?;
        self.locked = true;
        match self.table_exists(table).await {
            Ok(true) => {
                self.log_locked(table);
                Ok(())
            }
            Ok(false) => Ok(()),
            Err(error) => {
                let _ = self.unlock(true).await;
                Err(error.titled(&format!(
                    "Unable to check whether table {} exists",
                    self.table(table)
                )))
            }
        }
    }

    async fn unlock(&mut self, failed: bool) -> Result<(), String> {
        if !std::mem::take(&mut self.locked) {
            return Ok(());
        }
        let open = self.in_transaction().await.unwrap_or(false);
        if failed {
            debug!("Rolling back transaction...");
            // After a failed migration that ran outside a transaction, the driver is in
            // auto-commit mode and refuses to roll back; Flyway logs that.
            let rolled_back = if open {
                self.run("ROLLBACK").await.map(drop)
            } else {
                Err(SqlError::other("database in auto-commit mode"))
            };
            match rolled_back {
                Ok(()) => debug!("Transaction rolled back"),
                Err(e) => log_sql_error!("Unable to rollback transaction", e),
            }
            return Ok(());
        }
        if open && let Err(e) = self.run("COMMIT").await {
            let _ = self.run("ROLLBACK").await;
            return Err(e.titled("Unable to commit transaction"));
        }
        Ok(())
    }

    async fn restore_original_state(&mut self, _conn: Conn) -> Result<(), SqlError> {
        // Flyway's `SQLiteConnection` keeps nothing to put back.
        Ok(())
    }

    async fn change_current_schema(&mut self) -> Result<(), SqlError> {
        // There is one schema, `main`, always the current one.
        Ok(())
    }

    async fn begin(&mut self, _conn: Conn) -> Result<(), SqlError> {
        // Inside the lock's transaction this is JDBC's `setAutoCommit(false)` with auto-commit
        // already off: nothing.
        if self.in_transaction().await? {
            return Ok(());
        }
        self.run("BEGIN IMMEDIATE").await.map(drop)
    }

    // Under the lock, a commit or a rollback opens the next transaction at once, as xerial's
    // driver does (`commit; begin;`): a plain BEGIN, which waits for nothing, since nothing is
    // written after it before the lock is given back (the history row goes in with the file).
    async fn commit(&mut self, _conn: Conn) -> Result<(), SqlError> {
        self.run("COMMIT").await?;
        if self.locked {
            self.run("BEGIN").await?;
        }
        Ok(())
    }

    async fn rollback(&mut self, _conn: Conn) -> Result<(), SqlError> {
        self.run("ROLLBACK").await?;
        if self.locked {
            self.run("BEGIN").await?;
        }
        Ok(())
    }

    async fn autocommit(&mut self, on: bool) -> Result<(), SqlError> {
        let open = self.in_transaction().await?;
        if on && open {
            self.run("COMMIT").await?;
        } else if !on && !open && self.locked {
            // The history row comes next: the write lock again, waited for.
            self.write_lock().await?;
        }
        Ok(())
    }

    async fn execute(&mut self, _conn: Conn, sql: &str) -> Result<Executed, SqlError> {
        Ok(Executed {
            warnings: Vec::new(),
            results: self.run(sql).await?,
        })
    }

    async fn copy_in(
        &mut self,
        _conn: Conn,
        _sql: &str,
        _data: &str,
    ) -> Result<Executed, SqlError> {
        // The splitter finds COPY data only in PostgreSQL's files.
        Err(SqlError::other("COPY ... FROM STDIN is PostgreSQL's"))
    }

    async fn close(self) {
        let conn = self.conn;
        // Closing the file may checkpoint its write-ahead log: a blocking thread's work.
        let _ = tokio::task::spawn_blocking(move || drop(conn)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_the_xerial_driver_writes_them() {
        let error = driver_error(1, "no such table: t");
        assert_eq!(error.state, None);
        assert_eq!(error.code, 1);
        assert_eq!(
            error.message,
            "[SQLITE_ERROR] SQL error or missing database (no such table: t)"
        );
        // An extended code keeps its own name; the error code is the primary one.
        let error = driver_error(2067, "UNIQUE constraint failed: t.a");
        assert_eq!(error.code, 19);
        assert_eq!(
            error.message,
            "[SQLITE_CONSTRAINT_UNIQUE] A UNIQUE constraint failed (UNIQUE constraint failed: \
             t.a)"
        );
        // One it doesn't name reads as its primary code.
        assert_eq!(
            driver_error(517, "database is locked").message,
            "[SQLITE_BUSY] The database file is locked (database is locked)"
        );
    }

    #[test]
    fn the_version_is_the_library_s() {
        assert_eq!(library_version(), (3, 54));
    }

    #[test]
    fn literals_double_their_quotes() {
        assert_eq!(literal("it's \\ fine"), "'it''s \\ fine'");
    }
}
