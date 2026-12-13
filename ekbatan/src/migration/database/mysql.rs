//! MySQL's and MariaDB's part of the migrator: what Flyway 13.10.3's `flyway-mysql` does that a
//! user can see. Its history table (MariaDB's without the primary key's name, as Flyway writes
//! it), the named lock (the same name, so a Flyway process and this one wait for each other),
//! and the session each file starts in. One connection does everything, as in Flyway.

use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime};
use mysql_async::prelude::Queryable;
use mysql_async::{Params, Row, Value};

use super::{Conn, Database, Executed, HistoryRow, SqlError, StatementResult, Warning, java_hash};
use crate::migration::convert::{EKBATAN_TABLE, MOVED_VERSION, OldSql, SQLX_TABLE, old_lock_key};
use crate::migration::history::NewRow;
use crate::migration::statements::{self, Script};
use crate::persistence::{DriverConnection, driver_connection};
use crate::{DataSourceConfig, Dialect, Error};

/// MySQL or MariaDB, with its connection open: Flyway's `MySQLDatabase` and `MySQLConnection`.
pub(crate) struct MySql {
    conn: mysql_async::Conn,
    mariadb: bool,
    schema: String,
    user: String,
    original_foreign_key_checks: i64,
    original_sql_safe_updates: i64,
    /// The query listing the session's user variables, when the server allows it.
    user_variables: Option<String>,
    /// MariaDB can refuse to read `information_schema.events` (event scheduler off).
    events_readable: bool,
    /// The named lock, while it is held.
    lock_name: Option<String>,
}

const NO_DATABASE: &str = "Unable to determine schema for the schema history table. Set a \
                           default schema for the connection (the database in the URL).";

fn sql_error(error: mysql_async::Error) -> SqlError {
    match error {
        mysql_async::Error::Server(server) => SqlError {
            state: Some(server.state),
            code: i32::from(server.code),
            message: server.message,
        },
        mysql_async::Error::Io(io) => SqlError {
            state: Some("08S01".to_owned()),
            code: 0,
            message: io.to_string(),
        },
        other => SqlError::other(other.to_string()),
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::NULL => None,
        Value::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        Value::Int(n) => Some(n.to_string()),
        Value::UInt(n) => Some(n.to_string()),
        Value::Float(n) => Some(n.to_string()),
        Value::Double(n) => Some(n.to_string()),
        Value::Date(..) => datetime(value).map(|d| d.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
        Value::Time(negative, days, hours, minutes, seconds, micros) => Some(format!(
            "{}{:02}:{minutes:02}:{seconds:02}.{micros:06}",
            if *negative { "-" } else { "" },
            u32::from(*hours) + days * 24
        )),
    }
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) => Some(*n),
        Value::UInt(n) => i64::try_from(*n).ok(),
        Value::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn datetime(value: &Value) -> Option<NaiveDateTime> {
    match value {
        Value::Date(year, month, day, hour, minute, second, micros) => {
            NaiveDate::from_ymd_opt(i32::from(*year), u32::from(*month), u32::from(*day))?
                .and_hms_micro_opt(
                    u32::from(*hour),
                    u32::from(*minute),
                    u32::from(*second),
                    *micros,
                )
        }
        Value::Bytes(bytes) => {
            NaiveDateTime::parse_from_str(std::str::from_utf8(bytes).ok()?, "%Y-%m-%d %H:%M:%S%.f")
                .ok()
        }
        _ => None,
    }
}

impl MySql {
    /// Connects as the app connects, and reads what Flyway reads first.
    pub(crate) async fn open(config: &DataSourceConfig) -> Result<MySql, Error> {
        let DriverConnection::MySql(mut conn) = driver_connection(config).await? else {
            return Err(Error::Config(
                "the migrator's MySQL connection came back as another database's".to_owned(),
            ));
        };
        let mariadb = config.dialect == Dialect::MariaDb;
        let row: Option<Row> = conn
            .query_first(
                "SELECT DATABASE(), SUBSTRING_INDEX(USER(),'@',1), @@foreign_key_checks, \
                 @@sql_safe_updates",
            )
            .await
            .map_err(|e| Error::Pool(sql_error(e).titled("Unable to determine current user")))?;
        let values: Vec<Value> = row.map(Row::unwrap).unwrap_or_default();
        let value = |i: usize| values.get(i).cloned().unwrap_or(Value::NULL);
        // No database in the URL: refused once Flyway's first lines are out
        // (`SchemaHistoryFactory`), as `schema_problem`.
        let schema = text(&value(0)).unwrap_or_default();
        let version = conn.server_version();
        let user_variables = if (mariadb && version < (10, 2, 0))
            || (!mariadb && version < (5, 7, 0))
        {
            tracing::debug!(
                "Disabled user variable reset as it is only available from {} onwards",
                if mariadb { "MariaDB 10.2" } else { "MySQL 5.7" }
            );
            None
        } else {
            let table = if mariadb {
                "information_schema.user_variables"
            } else {
                "performance_schema.user_variables_by_thread"
            };
            let query =
                format!("SELECT variable_name FROM {table} WHERE variable_value IS NOT NULL");
            match conn.query_drop(query.as_str()).await {
                Ok(()) => Some(query),
                Err(error) => {
                    let error = sql_error(error);
                    tracing::debug!(
                        "Disabled user variable reset as {table} cannot be queried (SQL State: {}, \
                         Error Code: {})",
                        error.state.as_deref().unwrap_or("null"),
                        error.code
                    );
                    None
                }
            }
        };
        let events_readable = !mariadb
            || conn
                .query_drop("SELECT event_name FROM information_schema.events LIMIT 1")
                .await
                .is_ok();
        Ok(MySql {
            mariadb,
            schema,
            user: text(&value(1)).unwrap_or_default(),
            original_foreign_key_checks: number(&value(2)).unwrap_or(1),
            original_sql_safe_updates: number(&value(3)).unwrap_or(0),
            user_variables,
            events_readable,
            lock_name: None,
            conn,
        })
    }

    fn table(&self, table: &str) -> String {
        self.quote(&[&self.schema, table])
    }

    async fn rows(&mut self, sql: &str, params: Params) -> Result<Vec<Row>, SqlError> {
        self.conn.exec(sql, params).await.map_err(sql_error)
    }

    async fn first(&mut self, sql: &str, params: Params) -> Result<Vec<Value>, SqlError> {
        Ok(self
            .rows(sql, params)
            .await?
            .into_iter()
            .next()
            .map(Row::unwrap)
            .unwrap_or_default())
    }

    async fn run(&mut self, sql: &str) -> Result<(), SqlError> {
        self.conn.query_drop(sql).await.map_err(sql_error)
    }
}

impl Database for MySql {
    fn quote(&self, identifiers: &[&str]) -> String {
        identifiers
            .iter()
            // As Flyway quotes: backticks around the name, nothing escaped inside (the lock's
            // name is made from this text, so it must be Flyway's).
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(".")
    }

    fn supports_ddl_transactions(&self) -> bool {
        false
    }

    fn lock_holds_transaction(&self) -> bool {
        false
    }

    fn schema(&self) -> &str {
        &self.schema
    }

    fn catalog(&self) -> Option<&str> {
        Some(&self.schema)
    }

    fn current_user(&self) -> &str {
        &self.user
    }

    fn schema_problem(&self) -> Option<&str> {
        self.schema.is_empty().then_some(NO_DATABASE)
    }

    fn jdbc_prefix(&self) -> &'static str {
        if self.mariadb {
            "jdbc:mariadb:"
        } else {
            "jdbc:mysql:"
        }
    }

    fn product(&self) -> String {
        let (major, minor, _) = self.conn.server_version();
        let name = if self.mariadb { "MariaDB" } else { "MySQL" };
        format!("{name} {major}.{minor}")
    }

    fn script(
        &self,
        text: &str,
        mixed: bool,
        conf_execute_in_transaction: Option<bool>,
        execute_in_transaction: bool,
    ) -> Result<Script, String> {
        statements::script(
            statements::split(text, true),
            mixed,
            conf_execute_in_transaction,
            execute_in_transaction,
        )
    }

    fn create_script(&self, table: &str) -> Vec<String> {
        // MariaDB's primary key goes unnamed: Flyway's `MariaDBDatabase.getConstraintName`.
        let constraint = if self.mariadb {
            String::new()
        } else {
            format!("`{table}_pk`")
        };
        let quoted = self.table(table);
        vec![
            format!(
                "CREATE TABLE {quoted} (\n    `installed_rank` INT NOT NULL,\n    \
                 `version` VARCHAR(50),\n    `description` VARCHAR(200) NOT NULL,\n    \
                 `type` VARCHAR(20) NOT NULL,\n    `script` VARCHAR(1000) NOT NULL,\n    \
                 `checksum` INT,\n    `installed_by` VARCHAR(100) NOT NULL,\n    \
                 `installed_on` TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,\n    \
                 `execution_time` INT NOT NULL,\n    `success` BOOL NOT NULL,\n    \
                 CONSTRAINT {constraint} PRIMARY KEY (`installed_rank`)\n)"
            ),
            format!("CREATE INDEX `{table}_s_idx` ON {quoted} (`success`)"),
        ]
    }

    async fn table_exists(&mut self, table: &str) -> Result<bool, SqlError> {
        let schema = self.schema.clone();
        let row = self
            .first(
                "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = ? AND \
                 table_name = ?",
                (schema, table).into(),
            )
            .await?;
        Ok(row.first().and_then(number).unwrap_or(0) > 0)
    }

    async fn schema_exists(&mut self) -> Result<bool, SqlError> {
        let schema = self.schema.clone();
        let row = self
            .first(
                "SELECT COUNT(1) FROM information_schema.schemata WHERE schema_name=? LIMIT 1",
                (schema,).into(),
            )
            .await?;
        Ok(row.first().and_then(number).unwrap_or(0) > 0)
    }

    async fn schema_empty(&mut self) -> Result<bool, SqlError> {
        let name = Value::from(self.schema.clone());
        let mut params = vec![name; 5];
        let mut sql = "SELECT SUM(found) FROM ((SELECT 1 as found FROM information_schema.tables \
                       WHERE table_schema=?) UNION ALL (SELECT 1 as found FROM \
                       information_schema.views WHERE table_schema=? LIMIT 1) UNION ALL (SELECT \
                       1 as found FROM information_schema.table_constraints WHERE \
                       table_schema=? LIMIT 1) UNION ALL (SELECT 1 as found FROM \
                       information_schema.triggers WHERE event_object_schema=?  LIMIT 1) UNION \
                       ALL (SELECT 1 as found FROM information_schema.routines WHERE \
                       routine_schema=? LIMIT 1)"
            .to_owned();
        if self.events_readable {
            sql.push_str(
                " UNION ALL (SELECT 1 as found FROM information_schema.events WHERE \
                 event_schema=? LIMIT 1)",
            );
            params.push(Value::from(self.schema.clone()));
        }
        sql.push_str(") as all_found");
        let row = self.first(&sql, Params::Positional(params)).await?;
        Ok(row.first().and_then(number).unwrap_or(0) == 0)
    }

    async fn create_schema(&mut self) -> Result<(), SqlError> {
        let sql = format!("CREATE SCHEMA {}", self.quote(&[&self.schema]));
        self.run(&sql).await
    }

    async fn select_history(
        &mut self,
        table: &str,
        after_rank: i32,
    ) -> Result<Vec<HistoryRow>, SqlError> {
        let sql = format!(
            "SELECT `installed_rank`,`version`,`description`,`type`,`script`,`checksum`,\
             `installed_on`,`installed_by`,`execution_time`,`success` FROM {} WHERE \
             `installed_rank` > ? ORDER BY `installed_rank`",
            self.table(table)
        );
        let rows = self.rows(&sql, (after_rank,).into()).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let v = row.unwrap();
                HistoryRow {
                    installed_rank: number(&v[0])
                        .and_then(|n| i32::try_from(n).ok())
                        .unwrap_or(0),
                    version: text(&v[1]),
                    description: text(&v[2]).unwrap_or_default(),
                    kind: text(&v[3]).unwrap_or_default(),
                    script: text(&v[4]).unwrap_or_default(),
                    checksum: number(&v[5]).and_then(|n| i32::try_from(n).ok()),
                    installed_on: datetime(&v[6]),
                    installed_by: text(&v[7]).unwrap_or_default(),
                    execution_time: number(&v[8])
                        .and_then(|n| i32::try_from(n).ok())
                        .unwrap_or(0),
                    success: number(&v[9]).unwrap_or(0) != 0,
                }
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
            "INSERT INTO {} (`installed_rank`, `version`, `description`, `type`, `script`, \
             `checksum`, `installed_by`, `execution_time`, `success`) VALUES (?, ?, ?, ?, ?, \
             ?, ?, ?, ?)",
            self.table(table)
        );
        let params: Params = (
            rank,
            row.version.as_ref().map(|v| v.text().to_owned()),
            row.description.clone(),
            row.kind.as_str(),
            row.script.clone(),
            row.checksum,
            installed_by,
            row.execution_time,
            row.success,
        )
            .into();
        self.conn.exec_drop(sql, params).await.map_err(sql_error)
    }

    async fn insert_row(&mut self, table: &str, row: &HistoryRow) -> Result<(), SqlError> {
        let sql = format!(
            "INSERT INTO {} (`installed_rank`, `version`, `description`, `type`, `script`, \
             `checksum`, `installed_on`, `installed_by`, `execution_time`, `success`) VALUES \
             (?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP), ?, ?, ?)",
            self.table(table)
        );
        let params: Params = vec![
            Value::from(row.installed_rank),
            Value::from(row.version.clone()),
            Value::from(row.description.clone()),
            Value::from(row.kind.clone()),
            Value::from(row.script.clone()),
            Value::from(row.checksum),
            Value::from(
                row.installed_on
                    .map(|t| t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()),
            ),
            Value::from(row.installed_by.clone()),
            Value::from(row.execution_time),
            Value::from(row.success),
        ]
        .into();
        self.conn.exec_drop(sql, params).await.map_err(sql_error)
    }

    fn old_sql(&self, moved: &str) -> OldSql {
        let sqlx = self.quote(&[&self.schema, SQLX_TABLE]);
        let ekbatan = self.quote(&[&self.schema, EKBATAN_TABLE]);
        // sqlx's lock name: its number for the database's name, in hex.
        let name = format!("{:x}", old_lock_key(&self.schema));
        OldSql {
            count_moved: format!("SELECT COUNT(*) FROM {sqlx} WHERE version = {MOVED_VERSION}"),
            select_sqlx: format!(
                "SELECT version, description, DATE_FORMAT(installed_on, '%Y-%m-%d %H:%i:%s.%f'), \
                 CASE WHEN success THEN 1 ELSE 0 END, HEX(checksum), execution_time FROM {sqlx} \
                 ORDER BY version"
            ),
            select_ekbatan: format!(
                "SELECT installed_rank, type, version, description, HEX(checksum), \
                 DATE_FORMAT(installed_on, '%Y-%m-%d %H:%i:%s.%f'), \
                 CASE WHEN success THEN 1 ELSE 0 END, execution_time FROM {ekbatan} \
                 ORDER BY installed_rank"
            ),
            lock: format!("SELECT GET_LOCK('{name}', 10)"),
            unlock: format!("SELECT RELEASE_LOCK('{name}')"),
            mark: format!(
                "INSERT INTO {sqlx} (version, description, success, checksum, execution_time) \
                 VALUES ({MOVED_VERSION}, '{}', TRUE, X'', 0)",
                moved.replace('\\', "\\\\").replace('\'', "''")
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
            "UPDATE {} SET `description`=? , `type`=? , `checksum`=? WHERE `installed_rank`=?",
            self.table(table)
        );
        self.conn
            .exec_drop(sql, (description, kind, checksum, rank))
            .await
            .map_err(sql_error)
    }

    async fn delete_failed(
        &mut self,
        table: &str,
        by_version: bool,
        filter: &str,
    ) -> Result<(), SqlError> {
        let sql = format!(
            "DELETE FROM {} WHERE `success` = 0 AND `{}` = ?",
            self.table(table),
            if by_version { "version" } else { "description" }
        );
        self.conn.exec_drop(sql, (filter,)).await.map_err(sql_error)
    }

    async fn lock_table(&mut self, table: &str) -> Result<(), SqlError> {
        let sql = format!("SELECT * FROM {} FOR UPDATE", self.table(table));
        self.run(&sql).await
    }

    async fn lock(&mut self, table: &str, _retry_count: i32) -> Result<(), String> {
        let name = format!("Flyway-{}", java_hash(&self.table(table)));
        loop {
            match self
                .first("SELECT GET_LOCK(?,10)", (name.as_str(),).into())
                .await
            {
                Ok(row) if row.first().and_then(number) == Some(1) => {
                    self.lock_name = Some(name);
                    return Ok(());
                }
                Ok(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(error) => {
                    self.lock_name = Some(name.clone());
                    let _ = self.unlock(true).await;
                    return Err(
                        error.titled(&format!("Unable to acquire MySQL named lock: {name}"))
                    );
                }
            }
        }
    }

    async fn unlock(&mut self, _failed: bool) -> Result<(), String> {
        if let Some(name) = self.lock_name.take() {
            let sql = format!("SELECT RELEASE_LOCK('{name}')");
            if let Err(error) = self.run(&sql).await {
                tracing::error!(
                    "{}",
                    error.titled(&format!("Unable to release MySQL named lock: {name}"))
                );
            }
        }
        Ok(())
    }

    async fn restore_original_state(&mut self, _conn: Conn) -> Result<(), SqlError> {
        if let Some(query) = self.user_variables.clone() {
            let names: Vec<String> = self.conn.query(query).await.map_err(sql_error)?;
            if !names.is_empty() {
                let assignments: Vec<String> = names
                    .iter()
                    .map(|name| format!("@`{}`=NULL", name.replace('`', "``")))
                    .collect();
                self.run(&format!("SET {}", assignments.join(","))).await?;
            }
        }
        let sql = format!(
            "SET foreign_key_checks={}, sql_safe_updates={}",
            self.original_foreign_key_checks, self.original_sql_safe_updates
        );
        self.run(&sql).await
    }

    async fn change_current_schema(&mut self) -> Result<(), SqlError> {
        if !self.schema_exists().await? {
            return Ok(());
        }
        let current: Option<String> = self
            .conn
            .query_first("SELECT DATABASE()")
            .await
            .map_err(sql_error)?
            .flatten();
        if current.as_deref() == Some(self.schema.as_str()) {
            return Ok(());
        }
        let sql = format!("USE {}", self.quote(&[&self.schema]));
        self.run(&sql).await
    }

    async fn begin(&mut self, _conn: Conn) -> Result<(), SqlError> {
        self.run("SET autocommit=0").await
    }

    async fn commit(&mut self, _conn: Conn) -> Result<(), SqlError> {
        self.run("COMMIT").await?;
        self.run("SET autocommit=1").await
    }

    async fn rollback(&mut self, _conn: Conn) -> Result<(), SqlError> {
        self.run("ROLLBACK").await?;
        self.run("SET autocommit=1").await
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

    async fn execute(&mut self, _conn: Conn, sql: &str) -> Result<Executed, SqlError> {
        let mut executed = Executed::default();
        {
            let mut result = self.conn.query_iter(sql).await.map_err(sql_error)?;
            // A statement gives one result; a `CALL` can give several.
            for _ in 0..10_000 {
                match result.columns().filter(|columns| !columns.is_empty()) {
                    Some(columns) => {
                        let rows: Vec<Row> = result.collect().await.map_err(sql_error)?;
                        executed.results.push(StatementResult::Rows {
                            // JDBC's `getColumnName`, as Flyway prints it: the column's own
                            // name, or the alias when it has none (`SELECT 1 AS one`).
                            columns: columns
                                .iter()
                                .map(|c| {
                                    let original = c.org_name_str();
                                    if original.is_empty() {
                                        c.name_str().into_owned()
                                    } else {
                                        original.into_owned()
                                    }
                                })
                                .collect(),
                            rows: rows
                                .into_iter()
                                .map(|row| row.unwrap().iter().map(text).collect())
                                .collect(),
                        });
                    }
                    None => {
                        executed
                            .results
                            .push(StatementResult::Count(result.affected_rows()));
                        let _: Vec<Row> = result.collect().await.map_err(sql_error)?;
                    }
                }
                if result.is_empty() {
                    break;
                }
            }
        }
        if self.conn.get_warnings() > 0 {
            let warnings: Vec<(String, i64, String)> =
                self.conn.query("SHOW WARNINGS").await.map_err(sql_error)?;
            executed.warnings = warnings
                .into_iter()
                .map(|(_level, code, message)| Warning {
                    state: String::new(),
                    code: i32::try_from(code).unwrap_or(0),
                    message,
                })
                .collect();
        }
        Ok(executed)
    }

    async fn close(self) {
        let _ = self.conn.disconnect().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_text() {
        assert_eq!(text(&Value::NULL), None);
        assert_eq!(text(&Value::Bytes(b"abc".to_vec())), Some("abc".to_owned()));
        assert_eq!(text(&Value::Int(-3)), Some("-3".to_owned()));
        assert_eq!(
            datetime(&Value::Date(2026, 12, 13, 10, 11, 12, 345_000)),
            NaiveDate::from_ymd_opt(2026, 12, 13)
                .unwrap()
                .and_hms_micro_opt(10, 11, 12, 345_000)
        );
        assert_eq!(
            datetime(&Value::Bytes(b"2026-12-13 10:11:12".to_vec())),
            NaiveDate::from_ymd_opt(2026, 12, 13)
                .unwrap()
                .and_hms_opt(10, 11, 12)
        );
        assert_eq!(number(&Value::Bytes(b"42".to_vec())), Some(42));
    }
}
