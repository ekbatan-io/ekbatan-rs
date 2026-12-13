//! PostgreSQL's part of the migrator: what Flyway 13.10.3's `flyway-database-postgresql` does
//! that a user can see. Its history table, the advisory lock (the same number, so a Flyway
//! process and this one wait for each other), the statements that run outside a transaction,
//! and the session each file starts in.

use std::time::Duration;

use chrono::NaiveDateTime;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_postgres::error::{DbError, ErrorPosition};
use tokio_postgres::{Client, SimpleQueryMessage};

use super::{
    Conn, Database, Executed, HistoryRow, SqlError, StatementResult, Warning, java_hash, pg_literal,
};
use crate::migration::convert::{EKBATAN_TABLE, MOVED_VERSION, OldSql, SQLX_TABLE, old_lock_key};
use crate::migration::history::NewRow;
use crate::migration::info::help_link;
use crate::migration::statements::{self, Script, leading_words};
use crate::persistence::{DriverConnection, driver_connection};
use crate::{DataSourceConfig, Error};

/// A query's rows, each value as text (`None` for NULL).
type Rows = Vec<Vec<Option<String>>>;

/// Flyway's `LOCK_MAGIC_NUM`, "Flyway" in ASCII; the table's hash is added to it.
const LOCK_MAGIC: i64 =
    (0x46 << 40) + (0x6C << 32) + (0x79 << 24) + (0x77 << 16) + (0x61 << 8) + 0x79;

/// One connection, and what it was when it opened (Flyway's `PostgreSQLConnection`).
struct PgConn {
    client: Client,
    notices: UnboundedReceiver<DbError>,
    /// `CURRENT_USER` when it opened: `SET ROLE` back to it before each file.
    original_role: String,
    /// `search_path` when it opened.
    original_search_path: String,
}

impl PgConn {
    async fn open(config: &DataSourceConfig) -> Result<PgConn, Error> {
        let DriverConnection::Postgres { client, notices } = driver_connection(config).await?
        else {
            return Err(Error::Config(
                "the migrator's PostgreSQL connection came back as another database's".to_owned(),
            ));
        };
        let mut conn = PgConn {
            client,
            notices,
            original_role: String::new(),
            original_search_path: String::new(),
        };
        let row = conn
            .row("SELECT CURRENT_USER, current_setting('search_path')")
            .await
            .map_err(|e| Error::Pool(e.titled("Unable to determine current user")))?;
        conn.original_role = row.first().cloned().flatten().unwrap_or_default();
        conn.original_search_path = row.get(1).cloned().flatten().unwrap_or_default();
        Ok(conn)
    }

    /// The notices received so far.
    fn take_notices(&mut self) -> Vec<Warning> {
        let mut warnings = Vec::new();
        while let Ok(notice) = self.notices.try_recv() {
            warnings.push(Warning {
                state: notice.code().code().to_owned(),
                code: 0,
                message: notice.message().to_owned(),
            });
        }
        warnings
    }

    /// The rows of one of the migrator's own queries, as text; its notices are dropped.
    ///
    /// Sent as plain text (`simple_query`) on purpose: keep it so. A SELECT sent the prepared
    /// way (`query`) leaves its result open until the next query, holding a view of the data.
    /// Under the transactional lock, whose transaction stays open while a file runs, a `CREATE
    /// INDEX CONCURRENTLY` on the other connection would then wait for that view forever, as it
    /// does under real Flyway, whose driver sends every query the prepared way (FLYWAY-LEDGER
    /// L10).
    async fn rows(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, SqlError> {
        let result = self.client.simple_query(sql).await;
        self.take_notices();
        Ok(result
            .map_err(|e| sql_error(&e))?
            .into_iter()
            .filter_map(|message| match message {
                SimpleQueryMessage::Row(row) => Some(
                    (0..row.len())
                        .map(|i| row.get(i).map(str::to_owned))
                        .collect(),
                ),
                _ => None,
            })
            .collect())
    }

    async fn row(&mut self, sql: &str) -> Result<Vec<Option<String>>, SqlError> {
        Ok(self.rows(sql).await?.into_iter().next().unwrap_or_default())
    }

    async fn run(&mut self, sql: &str) -> Result<(), SqlError> {
        self.rows(sql).await.map(|_| ())
    }
}

/// PostgreSQL, with its connections open: Flyway's `PostgreSQLDatabase`.
pub(crate) struct Postgres {
    config: DataSourceConfig,
    main: PgConn,
    /// The connection the files run on, when the lock is transactional (Flyway's default).
    migration: Option<PgConn>,
    transactional_lock: bool,
    schema: String,
    catalog: String,
    user: String,
    version: (u32, u32),
    /// The advisory lock's number, while it is held.
    lock_number: Option<i64>,
}

impl Postgres {
    /// Connects as the app connects, and reads what Flyway reads first. With the transactional
    /// lock (`transactional_lock`, Flyway's default) the files run on a second connection.
    pub(crate) async fn open(
        config: &DataSourceConfig,
        transactional_lock: bool,
    ) -> Result<Postgres, Error> {
        let mut main = PgConn::open(config).await?;
        let row = main
            .row(
                "SELECT current_schema, current_database(), \
                 current_setting('server_version_num')",
            )
            .await
            .map_err(|e| Error::Pool(e.titled("Unable to determine the current schema")))?;
        let current_schema = row.first().cloned().flatten().unwrap_or_default();
        let catalog = row.get(1).cloned().flatten().unwrap_or_default();
        let number: u32 = row
            .get(2)
            .cloned()
            .flatten()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let version = if number >= 100_000 {
            (number / 10_000, number % 10_000)
        } else {
            (number / 10_000, (number / 100) % 100)
        };
        // Flyway's `doGetCurrentSchema`: the current schema, else the whole search path; with
        // neither, refused once Flyway's first lines are out, as `schema_problem`.
        let schema = if !current_schema.trim().is_empty() {
            current_schema
        } else if !main.original_search_path.trim().is_empty() {
            main.original_search_path.clone()
        } else {
            String::new()
        };
        let migration = if transactional_lock {
            Some(PgConn::open(config).await?)
        } else {
            None
        };
        Ok(Postgres {
            config: config.clone(),
            user: main.original_role.clone(),
            main,
            migration,
            transactional_lock,
            schema,
            catalog,
            version,
            lock_number: None,
        })
    }

    fn conn(&mut self, conn: Conn) -> &mut PgConn {
        match (conn, self.migration.as_mut()) {
            (Conn::Migration, Some(migration)) => migration,
            _ => &mut self.main,
        }
    }

    fn table(&self, table: &str) -> String {
        self.quote(&[&self.schema, table])
    }
}

/// Flyway's rule for a statement on PostgreSQL `major`: whether it can run in a transaction,
/// read from its first words.
fn transactional(sql: &str, major: u32) -> bool {
    let words = leading_words(sql, 12);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    let non_transactional = match word(0) {
        "CREATE" | "DROP" => {
            matches!(word(1), "DATABASE" | "TABLESPACE" | "SUBSCRIPTION")
                || (word(1) == "INDEX" && word(2) == "CONCURRENTLY")
                || (word(1) == "UNIQUE" && word(2) == "INDEX" && word(3) == "CONCURRENTLY")
        }
        "ALTER" => {
            word(1) == "SYSTEM"
                // Before PostgreSQL 12, a value can't be added to an enum in a transaction.
                || (word(1) == "TYPE"
                    && major < 12
                    && words.windows(2).any(|w| w[0] == "ADD" && w[1] == "VALUE"))
        }
        "REINDEX" => {
            let next = if word(1) == "VERBOSE" {
                word(2)
            } else {
                word(1)
            };
            matches!(next, "SCHEMA" | "DATABASE" | "SYSTEM")
        }
        "VACUUM" => true,
        "DISCARD" => word(1) == "ALL",
        _ => false,
    };
    !non_transactional
}

/// An error as PostgreSQL's JDBC driver words it (`ERROR: ...`, then its detail, hint, position
/// and context), which Flyway's messages carry.
fn sql_error(error: &tokio_postgres::Error) -> SqlError {
    match error.as_db_error() {
        Some(db) => {
            let mut message = format!("{}: {}", db.severity(), db.message());
            if let Some(detail) = db.detail() {
                message.push_str(&format!("\n  Detail: {detail}"));
            }
            if let Some(hint) = db.hint() {
                message.push_str(&format!("\n  Hint: {hint}"));
            }
            if let Some(ErrorPosition::Original(position)) = db.position() {
                message.push_str(&format!("\n  Position: {position}"));
            }
            if let Some(context) = db.where_() {
                message.push_str(&format!("\n  Where: {context}"));
            }
            SqlError {
                state: Some(db.code().code().to_owned()),
                code: 0,
                message,
            }
        }
        None => SqlError {
            state: error.is_closed().then(|| "08006".to_owned()),
            code: 0,
            message: error.to_string(),
        },
    }
}

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

fn number(value: &Option<String>) -> Option<i32> {
    value.as_deref().and_then(|n| n.trim().parse().ok())
}

impl Database for Postgres {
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
        self.transactional_lock
    }

    fn schema(&self) -> &str {
        &self.schema
    }

    fn catalog(&self) -> Option<&str> {
        Some(&self.catalog)
    }

    fn current_user(&self) -> &str {
        &self.user
    }

    fn schema_problem(&self) -> Option<&str> {
        self.schema.is_empty().then_some(
            "Unable to determine current schema as search_path is empty. Set the current schema \
             in the connection's search_path.",
        )
    }

    fn jdbc_prefix(&self) -> &'static str {
        "jdbc:postgresql:"
    }

    fn product(&self) -> String {
        format!("PostgreSQL {}.{}", self.version.0, self.version.1)
    }

    fn script(
        &self,
        text: &str,
        mixed: bool,
        conf_execute_in_transaction: Option<bool>,
        execute_in_transaction: bool,
    ) -> Result<Script, String> {
        let mut found = statements::split(text, false);
        for statement in &mut found {
            statement.transactional = transactional(&statement.sql, self.version.0);
        }
        statements::script(
            found,
            mixed,
            conf_execute_in_transaction,
            execute_in_transaction,
        )
    }

    fn create_script(&self, table: &str) -> Vec<String> {
        let quoted = self.table(table);
        vec![
            format!(
                "CREATE TABLE {quoted} (\n    \"installed_rank\" INT NOT NULL,\n    \
                 \"version\" VARCHAR(50),\n    \"description\" VARCHAR(200) NOT NULL,\n    \
                 \"type\" VARCHAR(20) NOT NULL,\n    \"script\" VARCHAR(1000) NOT NULL,\n    \
                 \"checksum\" INTEGER,\n    \"installed_by\" VARCHAR(100) NOT NULL,\n    \
                 \"installed_on\" TIMESTAMP NOT NULL DEFAULT now(),\n    \
                 \"execution_time\" INTEGER NOT NULL,\n    \"success\" BOOLEAN NOT NULL\n)"
            ),
            format!(
                "ALTER TABLE {quoted} ADD CONSTRAINT {} PRIMARY KEY (\"installed_rank\")",
                // Flyway writes the constraint's and the index's names in quotes as they are.
                format!("\"{table}_pk\"")
            ),
            format!(
                "CREATE INDEX {} ON {quoted} (\"success\")",
                format!("\"{table}_s_idx\"")
            ),
        ]
    }

    async fn table_exists(&mut self, table: &str) -> Result<bool, SqlError> {
        let sql = format!(
            "SELECT EXISTS (\n  SELECT 1\n  FROM   pg_catalog.pg_class c\n  JOIN   \
             pg_catalog.pg_namespace n ON n.oid = c.relnamespace\n  WHERE  n.nspname = {}\n  \
             AND    c.relname = {}\n  AND    c.relkind = 'r'\n)",
            pg_literal(&self.schema),
            pg_literal(table)
        );
        Ok(self
            .main
            .row(&sql)
            .await?
            .first()
            .cloned()
            .flatten()
            .as_deref()
            == Some("t"))
    }

    async fn schema_exists(&mut self) -> Result<bool, SqlError> {
        let sql = format!(
            "SELECT COUNT(*) FROM pg_namespace WHERE nspname={}",
            pg_literal(&self.schema)
        );
        Ok(number(&self.main.row(&sql).await?.first().cloned().flatten()).unwrap_or(0) > 0)
    }

    async fn schema_empty(&mut self) -> Result<bool, SqlError> {
        let name = pg_literal(&self.schema);
        let sql = format!(
            "SELECT EXISTS (\n    SELECT c.oid FROM pg_catalog.pg_class c\n    JOIN \
             pg_catalog.pg_namespace n ON n.oid = c.relnamespace\n    LEFT JOIN \
             pg_catalog.pg_depend d ON d.objid = c.oid AND d.deptype = 'e'\n    WHERE  \
             n.nspname = {name} AND d.objid IS NULL AND c.relkind IN ('r', 'v', 'S', 't')\n  \
             UNION ALL\n    SELECT t.oid FROM pg_catalog.pg_type t\n    JOIN \
             pg_catalog.pg_namespace n ON n.oid = t.typnamespace\n    LEFT JOIN \
             pg_catalog.pg_depend d ON d.objid = t.oid AND d.deptype = 'e'\n    WHERE \
             n.nspname = {name} AND d.objid IS NULL AND t.typcategory NOT IN ('A', 'C')\n  \
             UNION ALL\n    SELECT p.oid FROM pg_catalog.pg_proc p\n    JOIN \
             pg_catalog.pg_namespace n ON n.oid = p.pronamespace\n    LEFT JOIN \
             pg_catalog.pg_depend d ON d.objid = p.oid AND d.deptype = 'e'\n    WHERE \
             n.nspname = {name} AND d.objid IS NULL\n)"
        );
        Ok(self
            .main
            .row(&sql)
            .await?
            .first()
            .cloned()
            .flatten()
            .as_deref()
            != Some("t"))
    }

    async fn create_schema(&mut self) -> Result<(), SqlError> {
        let sql = format!("CREATE SCHEMA {}", self.quote(&[&self.schema]));
        self.main.run(&sql).await
    }

    async fn select_history(
        &mut self,
        table: &str,
        after_rank: i32,
    ) -> Result<Vec<HistoryRow>, SqlError> {
        let sql = format!(
            "SELECT \"installed_rank\",\"version\",\"description\",\"type\",\"script\",\
             \"checksum\",to_char(\"installed_on\", 'YYYY-MM-DD HH24:MI:SS.US'),\
             \"installed_by\",\"execution_time\",\"success\" FROM {} WHERE \"installed_rank\" > \
             {after_rank} ORDER BY \"installed_rank\"",
            self.table(table)
        );
        let rows = self.main.rows(&sql).await?;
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
                success: row[9].as_deref() == Some("t"),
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
                .map_or("NULL".to_owned(), |v| pg_literal(v.text())),
            pg_literal(&row.description),
            pg_literal(row.kind.as_str()),
            pg_literal(&row.script),
            row.checksum.map_or("NULL".to_owned(), |c| c.to_string()),
            pg_literal(installed_by),
            row.execution_time,
            if row.success { "TRUE" } else { "FALSE" }
        );
        self.main.run(&sql).await
    }

    async fn insert_row(&mut self, table: &str, row: &HistoryRow) -> Result<(), SqlError> {
        let sql = format!(
            "INSERT INTO {} (\"installed_rank\", \"version\", \"description\", \"type\", \
             \"script\", \"checksum\", \"installed_on\", \"installed_by\", \
             \"execution_time\", \"success\") VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
            self.table(table),
            row.installed_rank,
            row.version.as_deref().map_or("NULL".to_owned(), pg_literal),
            pg_literal(&row.description),
            pg_literal(&row.kind),
            pg_literal(&row.script),
            row.checksum.map_or("NULL".to_owned(), |c| c.to_string()),
            row.installed_on.map_or("now()".to_owned(), |t| {
                pg_literal(&t.format("%Y-%m-%d %H:%M:%S%.6f").to_string())
            }),
            pg_literal(&row.installed_by),
            row.execution_time,
            if row.success { "TRUE" } else { "FALSE" }
        );
        self.main.run(&sql).await
    }

    fn old_sql(&self, moved: &str) -> OldSql {
        let sqlx = self.quote(&[&self.schema, SQLX_TABLE]);
        let ekbatan = self.quote(&[&self.schema, EKBATAN_TABLE]);
        // sqlx took its lock on the database's name, as `current_database()` gives it.
        let key = old_lock_key(&self.catalog);
        OldSql {
            count_moved: format!("SELECT COUNT(*) FROM {sqlx} WHERE version = {MOVED_VERSION}"),
            select_sqlx: format!(
                "SELECT version, description, to_char(installed_on AT TIME ZONE 'UTC', \
                 'YYYY-MM-DD HH24:MI:SS.US'), CASE WHEN success THEN 1 ELSE 0 END, \
                 encode(checksum, 'hex'), execution_time FROM {sqlx} ORDER BY version"
            ),
            select_ekbatan: format!(
                "SELECT installed_rank, type, version, description, encode(checksum, 'hex'), \
                 to_char(installed_on, 'YYYY-MM-DD HH24:MI:SS.US'), \
                 CASE WHEN success THEN 1 ELSE 0 END, execution_time FROM {ekbatan} \
                 ORDER BY installed_rank"
            ),
            lock: format!("SELECT pg_advisory_lock({key})"),
            unlock: format!("SELECT pg_advisory_unlock({key})"),
            mark: format!(
                "INSERT INTO {sqlx} (version, description, success, checksum, execution_time) \
                 VALUES ({MOVED_VERSION}, {}, TRUE, decode('', 'hex'), 0)",
                pg_literal(moved)
            ),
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
            pg_literal(description),
            pg_literal(kind),
            checksum.map_or("NULL".to_owned(), |c| c.to_string()),
        );
        self.main.run(&sql).await
    }

    async fn delete_failed(
        &mut self,
        table: &str,
        by_version: bool,
        filter: &str,
    ) -> Result<(), SqlError> {
        let sql = format!(
            "DELETE FROM {} WHERE \"success\" = FALSE AND \"{}\" = {}",
            self.table(table),
            if by_version { "version" } else { "description" },
            pg_literal(filter)
        );
        self.main.run(&sql).await
    }

    async fn lock_table(&mut self, table: &str) -> Result<(), SqlError> {
        let sql = format!("SELECT * FROM {} FOR UPDATE", self.table(table));
        self.main.run(&sql).await
    }

    async fn lock(&mut self, table: &str, retry_count: i32) -> Result<(), String> {
        let number = LOCK_MAGIC + i64::from(java_hash(&self.table(table)));
        let function = if self.transactional_lock {
            // The lock lives as long as the main connection's transaction, which must not keep
            // a view of the data open, or a CREATE INDEX CONCURRENTLY waits for it forever:
            // see `PgConn::rows`.
            self.main
                .run("BEGIN")
                .await
                .map_err(|e| e.titled("Unable to acquire PostgreSQL advisory lock"))?;
            "pg_try_advisory_xact_lock"
        } else {
            "pg_try_advisory_lock"
        };
        let mut retries = retry_count;
        let taken: Result<(), String> = loop {
            match self.main.row(&format!("SELECT {function}({number})")).await {
                Ok(row) if row.first().cloned().flatten().as_deref() == Some("t") => break Ok(()),
                Ok(_) => {}
                Err(error) => break Err(error.titled("Unable to acquire PostgreSQL advisory lock")),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            if retry_count >= 0 && retries <= 0 {
                break Err(format!(
                    "Number of retries exceeded while attempting to acquire PostgreSQL advisory \
                     lock. Configure the number of retries with the 'lockRetryCount' \
                     configuration option: {}",
                    help_link!(
                        "reference/configuration/flyway-namespace/flyway-lock-retry-count-setting"
                    )
                ));
            }
            retries -= 1;
        };
        match taken {
            Ok(()) => {
                self.lock_number = Some(number);
                Ok(())
            }
            Err(error) => {
                if self.transactional_lock {
                    let _ = self.main.run("ROLLBACK").await;
                } else {
                    self.lock_number = Some(number);
                    let _ = self.unlock(true).await;
                }
                Err(error)
            }
        }
    }

    async fn unlock(&mut self, failed: bool) -> Result<(), String> {
        let Some(number) = self.lock_number.take() else {
            return Ok(());
        };
        if self.transactional_lock {
            if failed {
                let _ = self.main.run("ROLLBACK").await;
                return Ok(());
            }
            if let Err(error) = self.main.run("COMMIT").await {
                let _ = self.main.run("ROLLBACK").await;
                return Err(error.titled("Unable to commit transaction"));
            }
            return Ok(());
        }
        let released = self
            .main
            .row(&format!("SELECT pg_advisory_unlock({number})"))
            .await;
        let problem = match released {
            Ok(row) if row.first().cloned().flatten().as_deref() == Some("t") => return Ok(()),
            Ok(_) => "Unable to release PostgreSQL advisory lock".to_owned(),
            Err(error) => error.titled("Unable to release PostgreSQL advisory lock"),
        };
        if failed {
            tracing::error!("{problem}");
            Ok(())
        } else {
            Err(problem)
        }
    }

    async fn restore_original_state(&mut self, conn: Conn) -> Result<(), SqlError> {
        let c = self.conn(conn);
        let sql = format!("SET ROLE {}", pg_literal(&c.original_role));
        c.run(&sql).await
    }

    async fn change_current_schema(&mut self) -> Result<(), SqlError> {
        let schema = self.schema.clone();
        let quoted = self.quote(&[&schema]);
        let original = self.conn(Conn::Migration).original_search_path.clone();
        if schema == original
            || original.starts_with(&format!("{schema},"))
            || !self.schema_exists().await?
        {
            return Ok(());
        }
        let path = if original.trim().is_empty() {
            quoted
        } else {
            format!("{quoted},{original}")
        };
        self.conn(Conn::Migration)
            .run(&format!(
                "SELECT set_config('search_path', {}, false)",
                pg_literal(&path)
            ))
            .await
    }

    async fn begin(&mut self, conn: Conn) -> Result<(), SqlError> {
        self.conn(conn).run("BEGIN").await
    }

    async fn commit(&mut self, conn: Conn) -> Result<(), SqlError> {
        self.conn(conn).run("COMMIT").await
    }

    async fn rollback(&mut self, conn: Conn) -> Result<(), SqlError> {
        self.conn(conn).run("ROLLBACK").await
    }

    async fn execute(&mut self, conn: Conn, sql: &str) -> Result<Executed, SqlError> {
        let c = self.conn(conn);
        let result = c.client.simple_query(sql).await;
        let warnings = c.take_notices();
        let messages = result.map_err(|e| sql_error(&e))?;
        let mut executed = Executed {
            warnings,
            results: Vec::new(),
        };
        // The columns and rows of the query whose rows are coming in.
        let mut query: Option<(Vec<String>, Rows)> = None;
        for message in messages {
            match message {
                SimpleQueryMessage::RowDescription(columns) => {
                    query = Some((
                        columns.iter().map(|c| c.name().to_owned()).collect(),
                        Vec::new(),
                    ));
                }
                SimpleQueryMessage::Row(row) => {
                    let values = (0..row.len())
                        .map(|i| row.get(i).map(str::to_owned))
                        .collect();
                    match query.as_mut() {
                        Some((_, rows)) => rows.push(values),
                        None => {
                            let columns = row.columns().iter().map(|c| c.name().to_owned());
                            query = Some((columns.collect(), vec![values]));
                        }
                    }
                }
                SimpleQueryMessage::CommandComplete(count) => match query.take() {
                    Some((columns, rows)) => executed
                        .results
                        .push(StatementResult::Rows { columns, rows }),
                    None => executed.results.push(StatementResult::Count(count)),
                },
                _ => {}
            }
        }
        Ok(executed)
    }

    async fn copy_in(&mut self, conn: Conn, sql: &str, data: &str) -> Result<Executed, SqlError> {
        use futures_util::SinkExt;
        let c = self.conn(conn);
        let copied = async {
            let sink = c.client.copy_in::<_, std::io::Cursor<Vec<u8>>>(sql).await?;
            futures_util::pin_mut!(sink);
            sink.send(std::io::Cursor::new(data.as_bytes().to_vec()))
                .await?;
            sink.finish().await
        }
        .await;
        let warnings = c.take_notices();
        let count = copied.map_err(|e| sql_error(&e))?;
        Ok(Executed {
            warnings,
            results: vec![StatementResult::Count(count)],
        })
    }

    async fn close(self) {
        drop(self.migration);
        drop(self.main);
        let _ = &self.config;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_number_is_flyways() {
        // Flyway 13.10.3 on PostgreSQL: 0x466C79776179 plus the Java hash of the quoted table.
        assert_eq!(LOCK_MAGIC, 0x466C_7977_6179);
        let table = "\"public\".\"flyway_schema_history\"";
        assert_eq!(
            LOCK_MAGIC + i64::from(java_hash(table)),
            0x466C_7977_6179 + i64::from(java_hash(table))
        );
    }

    fn rules(major: u32) -> impl Fn(&str) -> bool {
        move |sql: &str| transactional(sql, major)
    }

    // Flyway 13.10.3's `PostgreSQLParser` list of statements that can't run in a transaction.
    #[test]
    fn statements_that_run_outside_a_transaction() {
        let check = rules(17);
        for sql in [
            "CREATE INDEX CONCURRENTLY i ON t (a)",
            "create unique index concurrently i on t (a)",
            "DROP INDEX CONCURRENTLY i",
            "CREATE DATABASE d",
            "DROP TABLESPACE s",
            "CREATE SUBSCRIPTION s CONNECTION 'x' PUBLICATION p",
            "ALTER SYSTEM SET work_mem = '4MB'",
            "REINDEX DATABASE d",
            "REINDEX VERBOSE SCHEMA s",
            "VACUUM",
            "VACUUM FULL t",
            "DISCARD ALL",
        ] {
            assert!(!check(sql), "{sql}");
        }
        for sql in [
            "CREATE INDEX i ON t (a)",
            "CREATE TABLE concurrently (a INT)",
            "REINDEX TABLE t",
            "DISCARD PLANS",
            "ALTER TYPE mood ADD VALUE 'happy'",
        ] {
            assert!(check(sql), "{sql}");
        }
        // Before PostgreSQL 12 a value can't be added to an enum in a transaction.
        assert!(!rules(11)("ALTER TYPE mood ADD VALUE 'happy'"));
        assert!(check("COPY t FROM STDIN"));
        assert!(check("COPY t FROM '/tmp/x.csv'"));
    }
}
