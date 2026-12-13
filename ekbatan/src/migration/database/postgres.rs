//! PostgreSQL, as Flyway's `flyway-database-postgresql` module does it.

use regex::Regex;
use std::sync::LazyLock;

use crate::migration::parser::{
    Context, Reader, Rules, StatementType, Token, TokenType, last_token_is, token,
};

/// Flyway's `PostgreSQLParser`. `version` is the server's major version, when known: before
/// PostgreSQL 12, `ALTER TYPE ... ADD VALUE` can't run in a transaction.
pub(crate) struct PostgresRules {
    pub major_version: Option<u32>,
}

const COPY: StatementType = StatementType::Named("COPY");

/// Flyway's patterns, matched against a statement's leading keywords as a whole (`matches()`).
static COPY_FROM_STDIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:COPY( .*)? FROM STDIN)$").expect("pattern"));
static NON_TRANSACTIONAL: LazyLock<[Regex; 6]> = LazyLock::new(|| {
    [
        r"^(?:(CREATE|DROP) (DATABASE|TABLESPACE|SUBSCRIPTION))$",
        r"^(?:ALTER SYSTEM)$",
        r"^(?:(CREATE|DROP)( UNIQUE)? INDEX CONCURRENTLY)$",
        r"^(?:REINDEX( VERBOSE)? (SCHEMA|DATABASE|SYSTEM))$",
        r"^(?:VACUUM)$",
        r"^(?:DISCARD ALL)$",
    ]
    .map(|pattern| Regex::new(pattern).expect("pattern"))
});
static ALTER_TYPE_ADD_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:ALTER TYPE( .*)? ADD VALUE)$").expect("pattern"));

impl Rules for PostgresRules {
    fn peek_depth(&self) -> usize {
        3
    }

    fn alternative_string_literal_quote(&self) -> Option<char> {
        Some('$')
    }

    /// A dollar-quoted string: `$tag$ ... $tag$`.
    fn handle_alternative_string_literal(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        let mut dollar_quote = String::new();
        if let Some(c) = reader.read() {
            dollar_quote.push(c);
        }
        dollar_quote.push_str(&reader.read_until_including('$'));
        reader.swallow_until_excluding_text(&dollar_quote);
        reader.swallow(dollar_quote.chars().count());
        token(TokenType::String, at, String::new(), context)
    }

    fn detect_statement_type(&self, simplified: &str) -> StatementType {
        if COPY_FROM_STDIN.is_match(simplified) {
            return COPY;
        }
        StatementType::Unknown
    }

    /// `BEGIN ATOMIC ... END` (SQL-standard function bodies) and the `CASE ... END` inside them.
    fn adjust_block_depth(
        &self,
        context: &mut Context,
        tokens: &[Token],
        keyword: &Token,
    ) -> Result<(), String> {
        let text = keyword.text.as_str();
        if last_token_is(tokens, context.parens_depth(), "BEGIN")
            && text.eq_ignore_ascii_case("ATOMIC")
        {
            context.increase_block_depth("ATOMIC");
        }
        if text.eq_ignore_ascii_case("CASE") && context.block_initiator() == "ATOMIC" {
            context.increase_block_depth("CASE");
        }
        if context.block_depth() > 0
            && text.eq_ignore_ascii_case("END")
            && matches!(context.block_initiator(), "ATOMIC" | "CASE")
        {
            context.decrease_block_depth()?;
        }
        Ok(())
    }

    fn detect_can_execute_in_transaction(
        &self,
        simplified: &str,
        _keywords: &[Token],
    ) -> Option<bool> {
        if NON_TRANSACTIONAL
            .iter()
            .any(|pattern| pattern.is_match(simplified))
        {
            return Some(false);
        }
        // Flyway takes a server it can't read the version of as older than 12.
        let before_12 = self.major_version.is_none_or(|major| major < 12);
        if before_12 && ALTER_TYPE_ADD_VALUE.is_match(simplified) {
            return Some(false);
        }
        None
    }

    fn refuse(&self, statement_type: StatementType) -> Option<String> {
        (statement_type == COPY).then(|| {
            "COPY ... FROM STDIN is not supported: ekbatan-rs's migrator sends statements only, \
             no COPY data. Use INSERT statements instead."
                .to_owned()
        })
    }
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `PostgreSQLSqlStatementBuilderSmallTest` and `PostgreSQLSqlScriptSmallTest`
    //! cases, as 13.10.3's parser splits them.
    use super::*;
    use crate::migration::parser::{parse, parse_script, tests::sqls};

    const PG: PostgresRules = PostgresRules {
        major_version: Some(17),
    };

    /// `PostgreSQLSqlStatementBuilderSmallTest.multilineDollar` and `.dollarQuoteRegex`
    #[test]
    fn dollar_quoted_bodies_hold_semicolons() {
        let body = "CREATE FUNCTION f() RETURNS trigger AS $$\nBEGIN\n  UPDATE t SET x = 1;\n  RETURN NEW;\nEND;\n$$ LANGUAGE plpgsql";
        assert_eq!(
            sqls(&format!("{body};\nSELECT 1;"), &PG),
            [body, "SELECT 1"]
        );
        let tagged = "DO $body$ BEGIN PERFORM 1; END $body$";
        assert_eq!(sqls(&format!("{tagged};"), &PG), [tagged]);
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.multilineDollarNestedQuotes`
    #[test]
    fn nested_dollar_quotes() {
        let sql = "CREATE FUNCTION f() RETURNS void AS $outer$\nBEGIN\n  EXECUTE $inner$SELECT 1;$inner$;\nEND\n$outer$ LANGUAGE plpgsql";
        assert_eq!(sqls(&format!("{sql};SELECT 2"), &PG), [sql, "SELECT 2"]);
    }

    /// `PostgreSQLSqlScriptSmallTest.parseSqlStatementsDo`
    #[test]
    fn parse_sql_statements_do() {
        let script = "DO $$\nBEGIN\nIF NOT EXISTS (\n    SELECT 1 FROM pg_type WHERE typname = 'x'\n) THEN\n    CREATE TYPE x AS ENUM ('a', 'b');\nEND IF;\nEND\n$$;\nSELECT 1;";
        assert_eq!(sqls(script, &PG).len(), 2);
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.multilineStringLiteralWithSemicolons`
    #[test]
    fn multiline_string_literal_with_semicolons() {
        let sql = "INSERT INTO address VALUES (1, '1. first;\n2. second;\n3. third;')";
        assert_eq!(sqls(&format!("{sql};"), &PG), [sql]);
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.eString`
    #[test]
    fn escape_strings() {
        let sql = "SELECT E'Mr. Semicolon\\'s ; quote'";
        assert_eq!(sqls(&format!("{sql};SELECT 2"), &PG), [sql, "SELECT 2"]);
        // A plain string doesn't read the backslash as an escape.
        assert_eq!(
            sqls("SELECT 'a\\';SELECT 2", &PG),
            ["SELECT 'a\\'", "SELECT 2"]
        );
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.function` and SQL-standard bodies (PG 14+)
    #[test]
    fn begin_atomic_bodies() {
        let sql = "CREATE FUNCTION add(a integer, b integer) RETURNS integer\nLANGUAGE SQL\nBEGIN ATOMIC\n  SELECT CASE WHEN a > 0 THEN a ELSE b END;\n  SELECT a + b;\nEND";
        assert_eq!(sqls(&format!("{sql};\nSELECT 1;"), &PG), [sql, "SELECT 1"]);
    }

    /// `PostgreSQLMigrationMediumTest.index` and `.vacuum`: statements PostgreSQL refuses to run
    /// in a transaction.
    #[test]
    fn non_transactional_statements() {
        for (sql, transactional) in [
            ("CREATE INDEX CONCURRENTLY i ON t (x)", false),
            (
                "CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS i ON t (x)",
                false,
            ),
            ("DROP INDEX CONCURRENTLY i", false),
            ("CREATE INDEX i ON t (x)", true),
            ("VACUUM t", false),
            ("VACUUM", false),
            ("CREATE DATABASE d", false),
            ("DROP TABLESPACE s", false),
            ("CREATE SUBSCRIPTION s CONNECTION 'c' PUBLICATION p", false),
            ("ALTER SYSTEM SET work_mem = '1MB'", false),
            ("REINDEX SCHEMA s", false),
            ("REINDEX VERBOSE DATABASE d", false),
            ("REINDEX TABLE t", true),
            ("DISCARD ALL", false),
            ("ALTER TYPE mood ADD VALUE 'x'", true),
            ("CREATE TABLE t (x INT)", true),
        ] {
            let statements = parse(&format!("{sql};"), &PG, "f").unwrap();
            assert_eq!(
                statements[0].can_execute_in_transaction, transactional,
                "{sql}"
            );
        }
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.alterTypeAddValue`: before PostgreSQL 12 (or with
    /// the version unknown, as Flyway takes it) `ALTER TYPE ... ADD VALUE` can't run in a
    /// transaction.
    #[test]
    fn alter_type_add_value_before_12() {
        for major_version in [Some(11), None] {
            let rules = PostgresRules { major_version };
            let statements = parse("ALTER TYPE mood ADD VALUE 'x';", &rules, "f").unwrap();
            assert!(!statements[0].can_execute_in_transaction);
        }
    }

    #[test]
    fn a_file_with_a_non_transactional_statement_runs_outside_a_transaction() {
        let script = parse_script(
            "CREATE INDEX CONCURRENTLY i ON t (x);",
            &PG,
            "f",
            false,
            None,
            true,
        )
        .unwrap();
        assert!(!script.execute_in_transaction);
        let error = parse_script(
            "CREATE TABLE t (x INT);\nCREATE INDEX CONCURRENTLY i ON t (x);",
            &PG,
            "f",
            false,
            None,
            true,
        )
        .unwrap_err();
        assert!(
            error.contains("Offending statement found at line 2"),
            "{error}"
        );
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.copy`: Flyway sends the rows after `COPY ... FROM
    /// STDIN` itself; this port refuses the statement.
    #[test]
    fn copy_from_stdin_is_refused() {
        let error = parse(
            "COPY t (a, b) FROM STDIN;\n1\t2\n\\.\n",
            &PG,
            "/m/V1__copy.sql",
        )
        .unwrap_err();
        assert!(error.starts_with("Unable to parse statement in /m/V1__copy.sql at line 1 col 1."));
        assert!(error.ends_with("Use INSERT statements instead."), "{error}");
        // COPY to a file is a plain statement.
        assert_eq!(
            sqls("COPY t TO '/tmp/x.csv';", &PG),
            ["COPY t TO '/tmp/x.csv'"]
        );
    }

    /// `PostgreSQLSqlStatementBuilderSmallTest.columnColumnText`, `.regclass`, `.ts`: casts and
    /// odd words are no statement ends.
    #[test]
    fn casts() {
        let sql = "SELECT 'x'::text, 't'::regclass, now()::timestamp";
        assert_eq!(sqls(&format!("{sql};"), &PG), [sql]);
    }

    /// `U&'...'` strings and bit strings.
    #[test]
    fn unicode_and_bit_strings() {
        assert_eq!(
            sqls("SELECT U&'d;\\0061t', B'101', X'1F';SELECT 2", &PG),
            ["SELECT U&'d;\\0061t', B'101', X'1F'", "SELECT 2"]
        );
    }
}
