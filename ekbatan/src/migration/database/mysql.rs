//! MySQL and MariaDB, as Flyway's `flyway-mysql` module does them (MariaDB is MySQL with a few
//! differences there too).

use regex::Regex;
use std::sync::LazyLock;

use crate::migration::parser::{
    Context, Reader, Rules, StatementType, Token, TokenType, java_is_digit, java_trim,
    last_token_is, token,
};

/// Flyway's `MySQLParser`, or its `MariaDBParser` when `mariadb`.
pub(crate) struct MySqlRules {
    pub mariadb: bool,
}

const STORED_PROGRAM: StatementType = StatementType::Named("STORED_PROGRAM");
const BEGIN_NOT_ATOMIC: StatementType = StatementType::Named("BEGIN_NOT_ATOMIC");

/// Flyway's patterns, matched against a statement's leading keywords as a whole, in any case;
/// `\w` and `\s` as Java reads them (ASCII).
static STORED_PROGRAM_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i-u)^(?:CREATE[ \t\n\x0B\f\r](((DEFINER[ \t\n\x0B\f\r](\w+[ \t\n\x0B\f\r])?@[ \t\n\x0B\f\r](\w+[ \t\n\x0B\f\r])?)?(PROCEDURE|FUNCTION|EVENT))|TRIGGER))$",
    )
    .expect("pattern")
});
static BEGIN_NOT_ATOMIC_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:BEGIN[ \t\n\x0B\f\r]NOT[ \t\n\x0B\f\r]ATOMIC[ \t\n\x0B\f\r][^\n\r\u{85}\u{2028}\u{2029}]*END)$",
    )
    .expect("pattern")
});

impl Rules for MySqlRules {
    fn peek_depth(&self) -> usize {
        8
    }

    fn identifier_quote(&self) -> char {
        '`'
    }

    fn alternative_string_literal_quote(&self) -> Option<char> {
        Some('"')
    }

    /// The delimiter set by `DELIMITER` lasts until the next one.
    fn resets_delimiter(&self) -> bool {
        false
    }

    /// `DELIMITER $$`: the rest of the line (the next line with something on it) is the new
    /// delimiter.
    fn handle_keyword(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
        keyword: String,
    ) -> Result<Token, String> {
        if keyword.eq_ignore_ascii_case("DELIMITER") {
            let mut text = String::new();
            while text.is_empty() {
                // Flyway reads on forever when nothing follows; here that is an error.
                if reader.peek(1).is_none() {
                    return Err("DELIMITER without a new delimiter after it".to_owned());
                }
                text = java_trim(&reader.read_until_excluding_either('\n', '\r')).to_owned();
                reader.swallow(1);
            }
            return Ok(token(TokenType::NewDelimiter, at, text, context));
        }
        Ok(token(
            TokenType::Keyword,
            at,
            keyword.to_uppercase(),
            context,
        ))
    }

    /// `--` and, unless it is the delimiter, `#`.
    fn is_single_line_comment(&self, peek: &str, context: &Context) -> bool {
        peek.starts_with("--")
            || (peek.starts_with('#') && !peek.starts_with(context.delimiter.as_str()))
    }

    /// `'...'`, a backslash escaping the next character.
    fn handle_string_literal(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        reader.swallow(1);
        reader.swallow_until_including_with_escape('\'', true, Some('\\'));
        token(TokenType::String, at, String::new(), context)
    }

    /// `"..."` is a string too.
    fn handle_alternative_string_literal(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        reader.swallow(1);
        reader.swallow_until_including_with_escape('"', true, Some('\\'));
        token(TokenType::String, at, String::new(), context)
    }

    /// `/*!40101 ... */`: SQL that MySQL runs, kept in the statement.
    fn is_comment_directive(&self, peek: &str) -> bool {
        let chars: Vec<char> = peek.chars().collect();
        chars.len() >= 8
            && chars[0] == '/'
            && chars[1] == '*'
            && chars[2] == '!'
            && chars[3..8].iter().all(|&c| java_is_digit(c))
    }

    fn handle_comment_directive(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        reader.swallow(2);
        let text = reader.read_until_excluding_texts(&["*/"]);
        reader.swallow(2);
        token(TokenType::MultiLineCommentDirective, at, text, context)
    }

    fn detect_statement_type(&self, simplified: &str) -> StatementType {
        if self.mariadb && BEGIN_NOT_ATOMIC_PATTERN.is_match(simplified) {
            return BEGIN_NOT_ATOMIC;
        }
        if STORED_PROGRAM_PATTERN.is_match(simplified) {
            return STORED_PROGRAM;
        }
        StatementType::Unknown
    }

    /// Every token outside brackets, not only keywords.
    fn should_adjust_block_depth(
        &self,
        _context: &Context,
        _tokens: &[Token],
        token: &Token,
    ) -> bool {
        token.parens_depth == 0
    }

    /// `BEGIN ... END` in a stored program, `CASE ... END`, and on MariaDB
    /// `BEGIN NOT ATOMIC ... END`.
    fn adjust_block_depth(
        &self,
        context: &mut Context,
        tokens: &[Token],
        keyword: &Token,
    ) -> Result<(), String> {
        let text = keyword.text.as_str();
        if self.mariadb {
            if last_token_is(tokens, context.parens_depth(), "NOT")
                && text.eq_ignore_ascii_case("ATOMIC")
            {
                context.increase_block_depth("");
            }
            if context.block_depth() > 0
                && context.statement_type == BEGIN_NOT_ATOMIC
                && text.eq_ignore_ascii_case("END")
            {
                context.decrease_block_depth()?;
            }
        }
        let parens_depth = keyword.parens_depth;
        if keyword.kind == TokenType::Keyword
            && text.eq_ignore_ascii_case("BEGIN")
            && context.statement_type == STORED_PROGRAM
        {
            context.increase_block_depth("");
        }
        if keyword.kind == TokenType::Keyword
            && text.eq_ignore_ascii_case("CASE")
            && !last_token_is(tokens, parens_depth, "END")
        {
            context.increase_block_depth("");
        }
        if context.block_depth() > 0
            && last_token_is(tokens, parens_depth, "END")
            && !["IF", "LOOP", "REPEAT", "WHILE"]
                .iter()
                .any(|word| text.eq_ignore_ascii_case(word))
        {
            context.decrease_block_depth()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `MySQLSqlStatementBuilderSmallTest`, `MySQLSqlScriptSmallTest` and
    //! `MySQLMigrationTestCase` cases, as 13.10.3's parser splits them.
    use super::*;
    use crate::migration::parser::{parse, tests::sqls};

    const MYSQL: MySqlRules = MySqlRules { mariadb: false };
    const MARIADB: MySqlRules = MySqlRules { mariadb: true };

    /// `MySQLMigrationTestCase.delimiter` and `.storedProcedure`
    #[test]
    fn delimiter_changes() {
        let script =
            "DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND$$\nDELIMITER ;\nSELECT 2;";
        assert_eq!(
            sqls(script, &MYSQL),
            ["CREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND", "SELECT 2"]
        );
    }

    /// The delimiter lasts across statements.
    #[test]
    fn a_delimiter_lasts() {
        assert_eq!(
            sqls("DELIMITER //\nSELECT 1//\nSELECT 2//", &MYSQL),
            ["SELECT 1", "SELECT 2"]
        );
    }

    /// `MySQLMigrationTestCase.storedProcedure` without `DELIMITER`: `BEGIN ... END` of a stored
    /// program is one statement.
    #[test]
    fn stored_programs_without_a_delimiter() {
        let procedure = "CREATE PROCEDURE p()\nBEGIN\n  DECLARE x INT;\n  SET x = 1;\n  IF x = 1 THEN\n    SELECT 1;\n  END IF;\n  WHILE x < 3 DO\n    SET x = x + 1;\n  END WHILE;\nEND";
        assert_eq!(
            sqls(&format!("{procedure};\nSELECT 2;"), &MYSQL),
            [procedure, "SELECT 2"]
        );
        let trigger =
            "CREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW\nBEGIN\n  SET NEW.x = 1;\nEND";
        assert_eq!(
            sqls(&format!("{trigger};SELECT 3"), &MYSQL),
            [trigger, "SELECT 3"]
        );
    }

    /// `MySQLSqlStatementBuilderSmallTest.createDefiner`
    #[test]
    fn create_definer() {
        let sql = "CREATE DEFINER=`root`@`localhost` PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND";
        assert_eq!(sqls(&format!("{sql};SELECT 2;"), &MYSQL), [sql, "SELECT 2"]);
        let unquoted =
            "CREATE DEFINER=root@localhost FUNCTION f() RETURNS INT\nBEGIN\n  RETURN 1;\nEND";
        assert_eq!(
            sqls(&format!("{unquoted};SELECT 2;"), &MYSQL),
            [unquoted, "SELECT 2"]
        );
    }

    /// `MySQLSqlStatementBuilderSmallTest.case` (CASE ... END CASE inside a block)
    #[test]
    fn case_blocks() {
        let sql = "CREATE PROCEDURE p(x INT)\nBEGIN\n  CASE x\n    WHEN 1 THEN SELECT 1;\n    ELSE SELECT 2;\n  END CASE;\nEND";
        assert_eq!(sqls(&format!("{sql};SELECT 3"), &MYSQL), [sql, "SELECT 3"]);
        assert_eq!(
            sqls("SELECT CASE WHEN 1 THEN 'a;' ELSE 'b' END;SELECT 2", &MYSQL),
            ["SELECT CASE WHEN 1 THEN 'a;' ELSE 'b' END", "SELECT 2"]
        );
    }

    /// `MySQLSqlStatementBuilderSmallTest.escapedSingleQuotes`, `.stringEndingInBackslash`,
    /// `.trailingEscapedBackSlash`: a backslash escapes in MySQL strings.
    #[test]
    fn backslash_escapes() {
        assert_eq!(
            sqls("INSERT INTO t VALUES ('it\\'s; here');SELECT 2", &MYSQL),
            ["INSERT INTO t VALUES ('it\\'s; here')", "SELECT 2"]
        );
        assert_eq!(
            sqls("INSERT INTO t VALUES ('back\\\\');SELECT 2", &MYSQL),
            ["INSERT INTO t VALUES ('back\\\\')", "SELECT 2"]
        );
        assert_eq!(
            sqls("SELECT \"a\\\";b\";SELECT 2", &MYSQL),
            ["SELECT \"a\\\";b\"", "SELECT 2"]
        );
    }

    /// `MySQLMigrationTestCase.hashComment`
    #[test]
    fn hash_comments() {
        assert_eq!(
            sqls("# a comment; still\nSELECT 1;", &MYSQL),
            ["# a comment; still\nSELECT 1"]
        );
        // `#` as the delimiter is no comment.
        assert_eq!(
            sqls("DELIMITER #\nSELECT 1#SELECT 2#", &MYSQL),
            ["SELECT 1", "SELECT 2"]
        );
    }

    /// `MySQLSqlScriptSmallTest.multiLineCommentDirective`: kept and sent, as MySQL runs it.
    #[test]
    fn multi_line_comment_directive() {
        assert_eq!(
            sqls(
                "/*!40101 SET NAMES utf8 */;\n/* plain */\nSELECT 1;",
                &MYSQL
            ),
            ["/*!40101 SET NAMES utf8 */", "/* plain */\nSELECT 1"]
        );
    }

    /// `MySQLSqlStatementBuilderSmallTest.hexLiteral`, `.binaryLiteral`
    #[test]
    fn hex_and_binary_literals() {
        assert_eq!(
            sqls("SELECT X'0F', B'01', 0x1F;SELECT 2", &MYSQL),
            ["SELECT X'0F', B'01', 0x1F", "SELECT 2"]
        );
    }

    #[test]
    fn backquoted_identifiers() {
        assert_eq!(
            sqls("CREATE TABLE `a;b` (`c` INT);SELECT 1", &MYSQL),
            ["CREATE TABLE `a;b` (`c` INT)", "SELECT 1"]
        );
    }

    #[test]
    fn everything_runs_in_a_transaction_as_far_as_the_parser_knows() {
        let statements = parse(
            "CREATE TABLE t (x INT);\nCREATE INDEX i ON t (x);",
            &MYSQL,
            "f",
        )
        .unwrap();
        assert!(statements.iter().all(|s| s.can_execute_in_transaction));
    }

    /// `MariaDBParser`: `BEGIN NOT ATOMIC ... END` is one statement.
    #[test]
    fn mariadb_begin_not_atomic() {
        let sql = "BEGIN NOT ATOMIC\n  SELECT 1;\n  SELECT 2;\nEND";
        assert_eq!(
            sqls(&format!("{sql};\nSELECT 3;"), &MARIADB),
            [sql, "SELECT 3"]
        );
    }

    #[test]
    fn a_delimiter_changed_inside_a_statement() {
        let error = parse("SELECT 1\nDELIMITER $$\n", &MYSQL, "/m/V1__x.sql").unwrap_err();
        assert!(
            error.ends_with("Delimiter changed inside statement at line 1 col 1: SELECT 1\n"),
            "{error}"
        );
    }

    #[test]
    fn delimiter_with_nothing_after_it() {
        assert!(parse("DELIMITER", &MYSQL, "f").is_err());
        assert!(parse("DELIMITER \n\n", &MYSQL, "f").is_err());
    }
}
