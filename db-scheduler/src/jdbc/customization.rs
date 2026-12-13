//! What differs between the databases: Java's `JdbcCustomization`, its PostgreSQL, MySQL (before
//! and from 8), MariaDB and SQLite implementations, and `AutodetectJdbcCustomization`.
//!
//! The difference that matters is how due executions are claimed:
//!
//! | database | claim |
//! | --- | --- |
//! | PostgreSQL | one statement: `UPDATE ... WHERE (name, id) IN (SELECT ... FOR UPDATE SKIP LOCKED) RETURNING *` |
//! | PostgreSQL, told to | `SELECT ... FOR UPDATE SKIP LOCKED` in a transaction, then an `UPDATE` per row |
//! | MySQL 8 and later | the same transaction |
//! | MySQL before 8, MariaDB, SQLite | no lock-and-fetch: fetch the due executions, then pick each by its version |
//!
//! MariaDB has `SKIP LOCKED` from 10.6; Java leaves its lock-and-fetch off ("fix syntax and enable
//! it"), and so does this port. SQLite has no row locks at all. Fetch-then-pick is correct
//! everywhere: the claim is the version check, not the row lock.
//!
//! Java's `setInstant` / `getInstant` and its `persistTimestampInUTC` have no counterpart: a time
//! here is always UTC, and is written and read as UTC on every database.

use std::fmt;

use super::data_source::{DataSource, Database, DbConnection};
use super::sql::{Statement, TextRow, database_error, load};
use crate::Error;

/// What differs between the databases: Java's `JdbcCustomization` and its implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JdbcCustomization {
    /// Java's `PostgreSqlJdbcCustomization`. Claims due executions in one statement, unless
    /// told to use the generic, transaction-based form.
    PostgreSql { use_generic_lock_and_fetch: bool },
    /// Java's `MySQLJdbcCustomization`: MySQL before 8, without `SKIP LOCKED`.
    MySql,
    /// Java's `MySQL8JdbcCustomization`: MySQL 8 and later.
    MySql8,
    /// Java's `MariaDBJdbcCustomization`.
    MariaDb,
    /// Java's `SqliteJdbcCustomization`: no lock-and-fetch, `LIMIT n`, times in UTC.
    Sqlite,
}

impl JdbcCustomization {
    /// PostgreSQL, claiming in one statement (Java's default for it).
    pub const POSTGRESQL: JdbcCustomization = JdbcCustomization::PostgreSql {
        use_generic_lock_and_fetch: false,
    };

    /// Java's `getName()`.
    pub fn name(&self) -> &'static str {
        match self {
            JdbcCustomization::PostgreSql { .. } => "PostgreSQL",
            JdbcCustomization::MySql => "MySQL < v8",
            JdbcCustomization::MySql8 => "MySQL => v8",
            JdbcCustomization::MariaDb => "MariaDB",
            JdbcCustomization::Sqlite => "SQLite",
        }
    }

    /// The database it is for.
    pub fn database(&self) -> Database {
        match self {
            JdbcCustomization::PostgreSql { .. } => Database::Postgresql,
            JdbcCustomization::MySql | JdbcCustomization::MySql8 => Database::Mysql,
            JdbcCustomization::MariaDb => Database::Mariadb,
            JdbcCustomization::Sqlite => Database::Sqlite,
        }
    }

    pub fn supports_single_statement_lock_and_fetch(&self) -> bool {
        matches!(
            self,
            JdbcCustomization::PostgreSql {
                use_generic_lock_and_fetch: false
            }
        )
    }

    pub fn supports_generic_lock_and_fetch(&self) -> bool {
        matches!(
            self,
            JdbcCustomization::PostgreSql {
                use_generic_lock_and_fetch: true
            } | JdbcCustomization::MySql8
        )
    }

    /// Whether due executions can be claimed as they are fetched (either form).
    pub fn supports_lock_and_fetch(&self) -> bool {
        self.supports_single_statement_lock_and_fetch() || self.supports_generic_lock_and_fetch()
    }

    /// Java's `getQueryLimitPart`: ` LIMIT n` on all four databases.
    pub(crate) fn query_limit_part(limit: usize) -> String {
        format!(" LIMIT {limit}")
    }

    /// Java's `Queries.ansiSqlOrderPart`.
    pub(crate) fn order_part(order_by_priority: bool) -> &'static str {
        if order_by_priority {
            " ORDER BY priority DESC, execution_time ASC "
        } else {
            " ORDER BY execution_time ASC "
        }
    }

    /// Java's `createSelectDueQuery`: the due, unpicked executions, `picked` and `now` bound
    /// first, then what `and_condition` binds.
    pub(crate) fn select_due_query(
        &self,
        table_name: &str,
        limit: usize,
        and_condition: &str,
        order_by_priority: bool,
    ) -> String {
        format!(
            "select * from {table_name} where picked = ? and execution_time <= ? \
             {and_condition}{}{}",
            Self::order_part(order_by_priority),
            Self::query_limit_part(limit)
        )
    }

    /// Java's `createGenericSelectForUpdateQuery` (`Queries.selectForUpdate`): PostgreSQL takes
    /// `FOR UPDATE SKIP LOCKED` before `LIMIT`, MySQL after it.
    pub(crate) fn generic_select_for_update_query(
        &self,
        table_name: &str,
        limit: usize,
        required_and_condition: &str,
        order_by_priority: bool,
    ) -> Result<String, Error> {
        let (before_limit, after_limit) = match self {
            JdbcCustomization::PostgreSql { .. } => (" FOR UPDATE SKIP LOCKED ", ""),
            JdbcCustomization::MySql8 => ("", " FOR UPDATE SKIP LOCKED "),
            JdbcCustomization::MySql | JdbcCustomization::MariaDb | JdbcCustomization::Sqlite => {
                return Err(Error::UnsupportedOperation(format!(
                    "{} does not support generic lock-and-fetch (SELECT FOR UPDATE .. SKIP LOCKED)",
                    self.name()
                )));
            }
        };
        Ok(format!(
            "SELECT * FROM {table_name} WHERE picked = ? AND execution_time <= ? \
             {required_and_condition}{}{before_limit}{}{after_limit}",
            Self::order_part(order_by_priority),
            Self::query_limit_part(limit)
        ))
    }

    /// The customization for a database and its version text (`SELECT VERSION()`): Java's
    /// `AutodetectJdbcCustomization`, without the round trip. A MySQL whose major version is 8
    /// or more, or can't be read (MySQL's newer, calendar-style numbers included), gets MySQL 8's;
    /// a MySQL connection to a MariaDB server gets MariaDB's.
    pub fn for_database(database: Database, version: &str) -> Self {
        match database {
            Database::Postgresql => JdbcCustomization::POSTGRESQL,
            Database::Mariadb => JdbcCustomization::MariaDb,
            Database::Sqlite => JdbcCustomization::Sqlite,
            Database::Mysql if version.contains("MariaDB") => JdbcCustomization::MariaDb,
            Database::Mysql => match major_version(version) {
                Some(major) if major < 8 => JdbcCustomization::MySql,
                _ => JdbcCustomization::MySql8,
            },
        }
    }

    /// Asks a connection of `data_source` which database it is to: Java's
    /// `AutodetectJdbcCustomization`, with its log lines. A MySQL or MariaDB connection is
    /// asked its version.
    pub async fn autodetect(data_source: &dyn DataSource) -> Result<Self, Error> {
        tracing::debug!("Detecting database...");
        let mut lent = data_source.connection().await?;
        let mut connection = lent.get();
        let database = connection.database();
        let version = match connection.reborrow() {
            DbConnection::Postgresql(_) | DbConnection::Sqlite(_) => String::new(),
            mysql_like => {
                let rows: Vec<TextRow> =
                    load(mysql_like, Statement::new("SELECT VERSION() AS text"))
                        .await
                        .map_err(database_error)?;
                rows.into_iter()
                    .next()
                    .map(|row| row.text)
                    .unwrap_or_default()
            }
        };
        let customization = Self::for_database(database, &version);
        tracing::info!("Detected database {}.", customization.database());
        match customization {
            JdbcCustomization::PostgreSql { .. } => {
                tracing::info!("Using PostgreSQL jdbc-overrides.")
            }
            JdbcCustomization::MariaDb => tracing::info!("Using MariaDB jdbc-overrides."),
            JdbcCustomization::MySql8 => tracing::info!(
                "Using MySQL jdbc-overrides version 8 and later. (v {})",
                version
            ),
            JdbcCustomization::MySql => tracing::info!(
                "Using MySQL jdbc-overrides for version older than 8. (v {})",
                version
            ),
            JdbcCustomization::Sqlite => tracing::info!("Using SQLite jdbc-overrides."),
        }
        Ok(customization)
    }
}

impl fmt::Display for JdbcCustomization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The number before the first `.` of a version text (`8.4.3`, `5.7.44-log`, `26.7.0`).
fn major_version(version: &str) -> Option<u32> {
    let digits: String = version
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [JdbcCustomization; 6] = [
        JdbcCustomization::POSTGRESQL,
        JdbcCustomization::PostgreSql {
            use_generic_lock_and_fetch: true,
        },
        JdbcCustomization::MySql,
        JdbcCustomization::MySql8,
        JdbcCustomization::MariaDb,
        JdbcCustomization::Sqlite,
    ];

    #[test]
    fn postgresql_claims_in_one_statement_unless_told_to_use_the_generic_form() {
        let single = JdbcCustomization::POSTGRESQL;
        assert!(single.supports_single_statement_lock_and_fetch());
        assert!(!single.supports_generic_lock_and_fetch());
        let generic = JdbcCustomization::PostgreSql {
            use_generic_lock_and_fetch: true,
        };
        assert!(!generic.supports_single_statement_lock_and_fetch());
        assert!(generic.supports_generic_lock_and_fetch());
        assert!(single.supports_lock_and_fetch() && generic.supports_lock_and_fetch());
    }

    #[test]
    fn mysql_8_uses_the_generic_form_and_mysql_before_8_mariadb_and_sqlite_cannot_lock_and_fetch() {
        assert!(JdbcCustomization::MySql8.supports_generic_lock_and_fetch());
        assert!(!JdbcCustomization::MySql8.supports_single_statement_lock_and_fetch());
        for none in [
            JdbcCustomization::MySql,
            JdbcCustomization::MariaDb,
            JdbcCustomization::Sqlite,
        ] {
            assert!(!none.supports_lock_and_fetch(), "{none}");
        }
    }

    #[test]
    fn the_names_are_java_s() {
        let names: Vec<_> = ALL.iter().map(JdbcCustomization::name).collect();
        assert_eq!(
            names,
            [
                "PostgreSQL",
                "PostgreSQL",
                "MySQL < v8",
                "MySQL => v8",
                "MariaDB",
                "SQLite"
            ]
        );
        assert_eq!(JdbcCustomization::MySql8.to_string(), "MySQL => v8");
    }

    #[test]
    fn each_is_for_its_database() {
        let databases: Vec<_> = ALL.iter().map(JdbcCustomization::database).collect();
        assert_eq!(
            databases,
            [
                Database::Postgresql,
                Database::Postgresql,
                Database::Mysql,
                Database::Mysql,
                Database::Mariadb,
                Database::Sqlite
            ]
        );
    }

    #[test]
    fn the_limit_is_written_as_limit_on_all_four() {
        // Java's PostgreSqlJdbcCustomizationTest
        for limit in [1, 5, 20, 100] {
            assert_eq!(
                JdbcCustomization::query_limit_part(limit),
                format!(" LIMIT {limit}")
            );
        }
    }

    #[test]
    fn the_due_query_orders_by_time_or_by_priority_then_time() {
        let customization = JdbcCustomization::MySql8;
        assert_eq!(
            customization.select_due_query("t", 10, "", false),
            "select * from t where picked = ? and execution_time <= ?  ORDER BY execution_time \
             ASC  LIMIT 10"
        );
        assert_eq!(
            customization.select_due_query("t", 5, "and task_name not in (?)", true),
            "select * from t where picked = ? and execution_time <= ? and task_name not in (?) \
             ORDER BY priority DESC, execution_time ASC  LIMIT 5"
        );
    }

    #[test]
    fn postgresql_locks_before_the_limit_and_mysql_after_it() {
        let postgresql = JdbcCustomization::PostgreSql {
            use_generic_lock_and_fetch: true,
        };
        assert_eq!(
            postgresql
                .generic_select_for_update_query("t", 3, "", false)
                .unwrap(),
            "SELECT * FROM t WHERE picked = ? AND execution_time <= ?  ORDER BY execution_time \
             ASC  FOR UPDATE SKIP LOCKED  LIMIT 3"
        );
        assert_eq!(
            JdbcCustomization::MySql8
                .generic_select_for_update_query("t", 3, "", true)
                .unwrap(),
            "SELECT * FROM t WHERE picked = ? AND execution_time <= ?  ORDER BY priority DESC, \
             execution_time ASC  LIMIT 3 FOR UPDATE SKIP LOCKED "
        );
        let refused = JdbcCustomization::MariaDb.generic_select_for_update_query("t", 3, "", false);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "MariaDB does not support generic lock-and-fetch (SELECT FOR UPDATE .. SKIP LOCKED)"
        );
        let refused = JdbcCustomization::Sqlite.generic_select_for_update_query("t", 3, "", false);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "SQLite does not support generic lock-and-fetch (SELECT FOR UPDATE .. SKIP LOCKED)"
        );
    }

    #[test]
    fn it_recognises_the_databases_and_splits_mysql_on_its_major_version() {
        use JdbcCustomization as C;
        let cases = [
            (Database::Postgresql, "", C::POSTGRESQL),
            (Database::Mariadb, "11.8.2-MariaDB-ubu2404", C::MariaDb),
            (Database::Sqlite, "", C::Sqlite),
            (Database::Mysql, "8.4.3", C::MySql8),
            (Database::Mysql, "8.0.40", C::MySql8),
            (Database::Mysql, "9.1.0", C::MySql8),
            (Database::Mysql, "5.7.44-log", C::MySql),
            (Database::Mysql, "5.6.51", C::MySql),
            // MySQL's calendar-style versions are the modern side
            (Database::Mysql, "26.7.0", C::MySql8),
            // what can't be read is assumed modern
            (Database::Mysql, "", C::MySql8),
            (Database::Mysql, "unknown", C::MySql8),
            // a MySQL connection to a MariaDB server
            (Database::Mysql, "5.5.5-10.11.6-MariaDB", C::MariaDb),
        ];
        for (database, version, expected) in cases {
            assert_eq!(
                JdbcCustomization::for_database(database, version),
                expected,
                "{database} {version}"
            );
        }
    }
}
