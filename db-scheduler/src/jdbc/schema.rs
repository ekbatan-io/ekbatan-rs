//! The table the repository works on, as Java ships it (`postgresql_tables.sql`,
//! `mysql_tables.sql`, `mariadb_tables.sql`, `sqlite_tables.sql`): one `CREATE TABLE`, with its
//! indexes, per database, for the application's migrations. The time columns are `timestamp with
//! time zone` on PostgreSQL and `DATETIME(6)` on MySQL and MariaDB (a `TIMESTAMP` stops at 2038 on
//! MySQL, at 2106 on MariaDB 11.5+); SQLite's `TIMESTAMP` columns hold the time as text.

use super::JdbcTaskRepository;
use super::data_source::Database;
use super::sql::is_table_name;
use crate::Error;

/// PostgreSQL's table (Java's `postgresql_tables.sql`).
pub const POSTGRESQL: &str = include_str!("../../schema/postgresql_tables.sql");

/// MySQL's table (Java's `mysql_tables.sql`, without its `test.` database).
pub const MYSQL: &str = include_str!("../../schema/mysql_tables.sql");

/// MariaDB's table (Java's `mariadb_tables.sql`, without its `test.` database).
pub const MARIADB: &str = include_str!("../../schema/mariadb_tables.sql");

/// SQLite's table (Java's `sqlite_tables.sql`).
pub const SQLITE: &str = include_str!("../../schema/sqlite_tables.sql");

/// The table definition for a database.
pub fn for_database(database: Database) -> &'static str {
    match database {
        Database::Postgresql => POSTGRESQL,
        Database::Mysql => MYSQL,
        Database::Mariadb => MARIADB,
        Database::Sqlite => SQLITE,
    }
}

/// The statements that create the table under another name, one statement each (comments
/// dropped). Its indexes are renamed too, after the table, since PostgreSQL wants index names
/// unique in a schema: `<table>_execution_time_idx`, ... With the default name, the statements
/// are Java's.
pub fn statements(database: Database, table_name: &str) -> Result<Vec<String>, Error> {
    if !is_table_name(table_name) {
        return Err(Error::illegal_argument(format!(
            "'{table_name}' is not a table name: letters, digits and '_', perhaps with a schema \
             ('schema.table')"
        )));
    }
    let default = JdbcTaskRepository::DEFAULT_TABLE_NAME;
    let index_prefix = table_name.rsplit('.').next().unwrap_or(table_name);
    let mut statements = Vec::new();
    for statement in for_database(database).split(';') {
        let code: Vec<&str> = statement
            .lines()
            .filter(|line| !line.trim_start().starts_with("--"))
            .collect();
        let code = code.join("\n").trim().to_owned();
        if code.is_empty() {
            continue;
        }
        let mut renamed = code.replace(&format!(" {default} "), &format!(" {table_name} "));
        if table_name != default {
            for index in [
                "priority_execution_time_idx",
                "execution_time_idx",
                "last_heartbeat_idx",
            ] {
                renamed =
                    renamed.replace(&format!(" {index} "), &format!(" {index_prefix}_{index} "));
            }
        }
        statements.push(renamed);
    }
    Ok(statements)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_statements_are_java_s_without_the_comments() {
        let postgresql = statements(Database::Postgresql, "scheduled_tasks").unwrap();
        assert_eq!(postgresql.len(), 4);
        assert!(postgresql[0].starts_with("create table scheduled_tasks ("));
        assert_eq!(
            postgresql[1],
            "CREATE INDEX execution_time_idx ON scheduled_tasks (execution_time)"
        );
        assert_eq!(
            postgresql[3],
            "CREATE INDEX priority_execution_time_idx on scheduled_tasks (priority desc, \
             execution_time asc)"
        );
        for database in [Database::Mysql, Database::Mariadb] {
            let mysql_like = statements(database, "scheduled_tasks").unwrap();
            assert_eq!(mysql_like.len(), 1, "{database}");
            assert!(mysql_like[0].starts_with("create table scheduled_tasks ("));
            assert!(mysql_like[0].contains("execution_time datetime(6) not null"));
            assert!(mysql_like[0].contains("INDEX priority_execution_time_idx (priority desc"));
        }
    }

    #[test]
    fn another_name_renames_the_table_and_its_indexes() {
        let postgresql = statements(Database::Postgresql, "app.jobs").unwrap();
        assert!(postgresql[0].starts_with("create table app.jobs ("));
        assert_eq!(
            postgresql[1],
            "CREATE INDEX jobs_execution_time_idx ON app.jobs (execution_time)"
        );
        assert_eq!(
            postgresql[2],
            "CREATE INDEX jobs_last_heartbeat_idx ON app.jobs (last_heartbeat)"
        );
        assert_eq!(
            postgresql[3],
            "CREATE INDEX jobs_priority_execution_time_idx on app.jobs (priority desc, \
             execution_time asc)"
        );
        let mysql = statements(Database::Mysql, "jobs").unwrap();
        assert!(mysql[0].contains("INDEX jobs_execution_time_idx (execution_time)"));
        assert!(mysql[0].contains("INDEX jobs_priority_execution_time_idx (priority desc"));
    }

    #[test]
    fn a_name_that_is_not_an_identifier_is_refused() {
        let refused = statements(Database::Mysql, "jobs; drop table x");
        assert_eq!(
            refused.unwrap_err().to_string(),
            "'jobs; drop table x' is not a table name: letters, digits and '_', perhaps with a \
             schema ('schema.table')"
        );
    }

    #[test]
    fn each_database_has_its_table() {
        assert_eq!(for_database(Database::Postgresql), POSTGRESQL);
        assert_eq!(for_database(Database::Mysql), MYSQL);
        assert_eq!(for_database(Database::Mariadb), MARIADB);
        assert_eq!(for_database(Database::Sqlite), SQLITE);
        assert!(POSTGRESQL.contains("execution_time timestamp with time zone not null"));
        // Java's SQLite table, as it is: TIMESTAMP columns, which SQLite keeps as text
        assert!(SQLITE.contains("execution_time TIMESTAMP,"));
        assert_eq!(
            statements(Database::Sqlite, "scheduled_tasks")
                .unwrap()
                .len(),
            4
        );
    }
}
