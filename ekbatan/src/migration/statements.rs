//! A migration file cut into statements, which then run one at a time, as Flyway runs them.
//!
//! This is not Flyway's parser: it gives the same statements for ordinary migration files, and
//! nothing more (the user's rule, 2026-12-13: the same as Flyway on the outside, not inside). A
//! statement ends at the delimiter, `;`, except inside a string, a quoted name, a comment or
//! brackets, or on PostgreSQL inside a `$$`-quoted body. On MySQL and MariaDB a `DELIMITER` line
//! changes the delimiter until the next one, as in the `mysql` client.
//!
//! Two kinds of file are cut differently from Flyway, at every semicolon, and the database then
//! refuses them: a PostgreSQL function body written as `BEGIN ATOMIC ... END` (quote the body
//! with `$$` instead), and a MySQL or MariaDB `BEGIN ... END` body with no `DELIMITER` line
//! before it (add one, as the `mysql` client needs).

/// One statement, as it is sent: without its delimiter, and without the comments and blank
/// lines before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Statement {
    /// The line its first character is on, from 1.
    pub line: usize,
    pub sql: String,
    /// Whether it may run inside a transaction (PostgreSQL's `CREATE INDEX CONCURRENTLY` may
    /// not).
    pub transactional: bool,
    /// PostgreSQL's `COPY ... FROM STDIN`: the data, the file's lines after the statement up to
    /// the `\.` line, as Flyway reads them.
    pub copy_data: Option<String>,
}

/// A file cut into statements, and whether it runs in a transaction.
#[derive(Clone, Debug)]
pub(crate) struct Script {
    pub statements: Vec<Statement>,
    pub execute_in_transaction: bool,
}

/// Cuts `text` into statements: `mysql` for MySQL's and MariaDB's quoting, comments and
/// `DELIMITER` lines, PostgreSQL's otherwise. Each statement is `transactional` until the
/// database's own rules say otherwise.
pub(crate) fn split(text: &str, mysql: bool) -> Vec<Statement> {
    let chars: Vec<char> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .chars()
        .collect();
    let mut statements = Vec::new();
    let mut delimiter: Vec<char> = vec![';'];
    // Where the statement being read starts (its first character that isn't blank or a
    // comment), and its line.
    let mut start: Option<(usize, usize)> = None;
    let mut line = 1;
    let mut brackets = 0usize;
    let mut line_is_blank = true;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            line_is_blank = true;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if mysql && start.is_none() && line_is_blank && word_at(&chars, i, "DELIMITER") {
            let end = line_end(&chars, i);
            let rest: String = chars[i + "DELIMITER".len()..end].iter().collect();
            if let Some(new) = rest.split_whitespace().next() {
                delimiter = new.chars().collect();
            }
            i = end;
            continue;
        }
        line_is_blank = false;
        let comment_end = if at(&chars, i, "--")
            && (!mysql || chars.get(i + 2).is_none_or(|c| c.is_whitespace()))
            || (mysql && c == '#')
        {
            Some(line_end(&chars, i))
        } else if at(&chars, i, "/*") && !(mysql && at(&chars, i, "/*!")) {
            Some(block_comment_end(&chars, i, !mysql))
        } else {
            None
        };
        if let Some(end) = comment_end {
            line += count_lines(&chars[i..end]);
            i = end;
            continue;
        }
        if brackets == 0 && chars[i..].starts_with(&delimiter) {
            i += delimiter.len();
            if let Some((from, first_line)) = start.take() {
                push(
                    &mut statements,
                    &chars[from..i - delimiter.len()],
                    first_line,
                );
                if !mysql
                    && let Some(last) = statements.last_mut()
                    && is_copy_from_stdin(&last.sql)
                {
                    let (data, end, lines) = copy_data(&chars, i);
                    last.copy_data = Some(data);
                    line += lines;
                    i = end;
                }
            }
            continue;
        }
        if start.is_none() {
            start = Some((i, line));
        }
        let skip_to = match c {
            '(' => {
                brackets += 1;
                None
            }
            ')' => {
                brackets = brackets.saturating_sub(1);
                None
            }
            '\'' => Some(quoted_end(&chars, i, mysql || escape_string(&chars, i))),
            '"' => Some(quoted_end(&chars, i, mysql)),
            '`' if mysql => Some(quoted_end(&chars, i, false)),
            // MySQL's `/*! ... */` is code the server runs, part of its statement.
            '/' if mysql && at(&chars, i, "/*!") => Some(block_comment_end(&chars, i, false)),
            '$' if !mysql => dollar_quoted_end(&chars, i),
            _ => None,
        };
        match skip_to {
            Some(end) => {
                line += count_lines(&chars[i..end]);
                i = end;
            }
            None => i += 1,
        }
    }
    if let Some((from, first_line)) = start {
        push(&mut statements, &chars[from..], first_line);
    }
    statements
}

/// Decides whether the file runs in a transaction, as Flyway decides: its `.sql.conf` setting
/// first; otherwise in one when every statement may run in one and `executeInTransaction` is
/// on. Both kinds of statement in one file are refused unless `mixed` is on, with Flyway's
/// message.
pub(crate) fn script(
    statements: Vec<Statement>,
    mixed: bool,
    conf_execute_in_transaction: Option<bool>,
    execute_in_transaction: bool,
) -> Result<Script, String> {
    let mut transactional = false;
    let mut non_transactional = false;
    for statement in &statements {
        if statement.transactional {
            transactional = true;
        } else {
            non_transactional = true;
        }
        if !mixed
            && transactional
            && non_transactional
            && conf_execute_in_transaction.is_none()
            && execute_in_transaction
        {
            return Err(format!(
                "Detected both transactional and non-transactional statements within the same \
                 migration (even though mixed is false). Offending statement found at line {}: \
                 {}{}",
                statement.line,
                statement.sql,
                if statement.transactional {
                    ""
                } else {
                    " [non-transactional]"
                }
            ));
        }
    }
    Ok(Script {
        execute_in_transaction: conf_execute_in_transaction
            .unwrap_or(!non_transactional && execute_in_transaction),
        statements,
    })
}

/// The first words of a statement, upper-cased, for the databases' rules: `CREATE UNIQUE INDEX
/// CONCURRENTLY` from `create unique index concurrently ...`.
pub(crate) fn leading_words(sql: &str, count: usize) -> Vec<String> {
    sql.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .take(count)
        .map(str::to_uppercase)
        .collect()
}

fn push(statements: &mut Vec<Statement>, chars: &[char], line: usize) {
    let sql: String = chars.iter().collect();
    let sql = sql.trim_end();
    if !sql.is_empty() {
        statements.push(Statement {
            line,
            sql: sql.to_owned(),
            transactional: true,
            copy_data: None,
        });
    }
}

/// Flyway's `COPY` statement: `COPY ...` with `FROM STDIN` in it, in any case.
fn is_copy_from_stdin(sql: &str) -> bool {
    let words = sql
        .split_whitespace()
        .map(str::to_uppercase)
        .collect::<Vec<_>>();
    words.first().is_some_and(|w| w == "COPY")
        && words.windows(2).any(|pair| pair == ["FROM", "STDIN"])
}

/// Flyway's `readCopyData`: the rest of the line after the statement is skipped, then every line
/// up to the one that reads `\.` is the data. Gives the data, where reading goes on, and how
/// many lines were passed.
fn copy_data(chars: &[char], after: usize) -> (String, usize, usize) {
    let mut i = line_end(chars, after);
    let mut lines = 0;
    let mut data = String::new();
    while i < chars.len() {
        // `i` is at a `\n`: the next line starts after it.
        i += 1;
        lines += 1;
        let end = line_end(chars, i);
        let text: String = chars[i..end].iter().collect();
        if text.trim() == "\\." {
            return (data, end, lines);
        }
        data.push_str(&text);
        data.push('\n');
        i = end;
    }
    (data, chars.len(), lines)
}

fn at(chars: &[char], i: usize, text: &str) -> bool {
    text.chars()
        .enumerate()
        .all(|(k, expected)| chars.get(i + k) == Some(&expected))
}

/// `word` at `i`, in any case, followed by a blank or the end.
fn word_at(chars: &[char], i: usize, word: &str) -> bool {
    word.chars()
        .enumerate()
        .all(|(k, w)| chars.get(i + k).is_some_and(|c| c.eq_ignore_ascii_case(&w)))
        && chars
            .get(i + word.chars().count())
            .is_none_or(|c| c.is_whitespace())
}

/// Where the line holding `i` ends (at its `\n`, or the end).
fn line_end(chars: &[char], i: usize) -> usize {
    chars[i..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |n| i + n)
}

fn count_lines(chars: &[char]) -> usize {
    chars.iter().filter(|&&c| c == '\n').count()
}

/// Just past the `*/` closing the comment opened at `i` (PostgreSQL's nest), or the end.
fn block_comment_end(chars: &[char], i: usize, nested: bool) -> usize {
    let mut depth = 0;
    let mut j = i;
    while j < chars.len() {
        if at(chars, j, "/*") && (nested || depth == 0) {
            depth += 1;
            j += 2;
        } else if at(chars, j, "*/") {
            depth -= 1;
            j += 2;
            if depth == 0 {
                return j;
            }
        } else {
            j += 1;
        }
    }
    chars.len()
}

/// Just past the quote closing the one at `i` (a doubled quote stands for itself; with
/// `backslash`, so does a quote after a backslash), or the end.
fn quoted_end(chars: &[char], i: usize, backslash: bool) -> usize {
    let quote = chars[i];
    let mut j = i + 1;
    while j < chars.len() {
        let c = chars[j];
        if backslash && c == '\\' {
            j += 2;
        } else if c == quote {
            if chars.get(j + 1) == Some(&quote) {
                j += 2;
            } else {
                return j + 1;
            }
        } else {
            j += 1;
        }
    }
    chars.len()
}

/// PostgreSQL's `E'...'`, where a backslash escapes: the quote at `i` follows an `E` that
/// starts a word.
fn escape_string(chars: &[char], i: usize) -> bool {
    i >= 1 && matches!(chars[i - 1], 'E' | 'e') && (i < 2 || !is_word_char(chars[i - 2]))
}

/// A `$tag$ ... $tag$` string starting at `i`: just past its closing tag, or the end. `None`
/// when the `$` opens no such string (a `$1` parameter, a `$` inside a name).
fn dollar_quoted_end(chars: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_word_char(chars[i - 1]) {
        return None;
    }
    let mut j = i + 1;
    while j < chars.len() && chars[j] != '$' {
        let c = chars[j];
        let fits = if j == i + 1 {
            c.is_alphabetic() || c == '_'
        } else {
            c.is_alphanumeric() || c == '_'
        };
        if !fits {
            return None;
        }
        j += 1;
    }
    if j >= chars.len() {
        return None;
    }
    let tag = &chars[i..=j];
    let mut k = j + 1;
    while k + tag.len() <= chars.len() {
        if &chars[k..k + tag.len()] == tag {
            return Some(k + tag.len());
        }
        k += 1;
    }
    Some(chars.len())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sqls(text: &str, mysql: bool) -> Vec<String> {
        split(text, mysql).into_iter().map(|s| s.sql).collect()
    }

    fn lines(text: &str, mysql: bool) -> Vec<usize> {
        split(text, mysql).into_iter().map(|s| s.line).collect()
    }

    // Flyway 13.10.3's `PostgreSQLParser.readCopyData`: after `COPY ... FROM STDIN;` the lines
    // up to `\.` are the data, semicolons and all, and the next statement follows.
    #[test]
    fn copy_data_runs_to_its_end_line() {
        let text = "CREATE TABLE t (a INT, b TEXT);\ncopy t (a, b) from stdin;\n1\tone\n\
                    2\ttwo; still two\n\\.\nINSERT INTO t VALUES (3, 'x');\n";
        let found = split(text, false);
        let shape: Vec<(usize, &str, Option<&str>)> = found
            .iter()
            .map(|s| (s.line, s.sql.as_str(), s.copy_data.as_deref()))
            .collect();
        assert_eq!(
            shape,
            [
                (1, "CREATE TABLE t (a INT, b TEXT)", None),
                (
                    2,
                    "copy t (a, b) from stdin",
                    Some("1\tone\n2\ttwo; still two\n")
                ),
                (6, "INSERT INTO t VALUES (3, 'x')", None),
            ]
        );
        // A COPY from a file has no data in the migration.
        assert_eq!(
            split("COPY t FROM '/tmp/x.csv';\nSELECT 1;", false)[0].copy_data,
            None
        );
    }

    // From Flyway 4.2.0's `SqlScriptSmallTest.parseSqlStatements` and `.stripSqlComments...`:
    // statements cut at semicolons, comments between them dropped.
    #[test]
    fn statements_are_cut_at_semicolons() {
        let text = "-- a comment\nCREATE TABLE t (a INT);\n\n/* another */\nINSERT INTO t VALUES (1);\nSELECT 1";
        for mysql in [false, true] {
            assert_eq!(
                sqls(text, mysql),
                [
                    "CREATE TABLE t (a INT)",
                    "INSERT INTO t VALUES (1)",
                    "SELECT 1"
                ]
            );
            assert_eq!(lines(text, mysql), [2, 5, 6]);
        }
    }

    // From Flyway 4.2.0's `MigrationTestCase.semicolonWithinStringLiteral`.
    #[test]
    fn semicolons_in_strings_and_names_do_not_cut() {
        let text = "INSERT INTO t VALUES ('a;b', 'it''s; fine');\nCREATE TABLE \"x;y\" (a INT);";
        assert_eq!(
            sqls(text, false),
            [
                "INSERT INTO t VALUES ('a;b', 'it''s; fine')",
                "CREATE TABLE \"x;y\" (a INT)"
            ]
        );
        let text = "INSERT INTO t VALUES ('a\\';b', \"c;d\");\nCREATE TABLE `x;y` (a INT);";
        assert_eq!(
            sqls(text, true),
            [
                "INSERT INTO t VALUES ('a\\';b', \"c;d\")",
                "CREATE TABLE `x;y` (a INT)"
            ]
        );
    }

    // From Flyway 4.2.0's `PostgreSQLMigrationMediumTest.dollarQuote` and `.function`.
    #[test]
    fn dollar_quoted_bodies_keep_their_semicolons() {
        let text = "CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql;\n\
                    CREATE FUNCTION g() RETURNS int AS $body$ SELECT $x$;$x$; $body$ LANGUAGE sql;\n\
                    SELECT $1, a$b FROM t;";
        assert_eq!(
            sqls(text, false),
            [
                "CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql",
                "CREATE FUNCTION g() RETURNS int AS $body$ SELECT $x$;$x$; $body$ LANGUAGE sql",
                "SELECT $1, a$b FROM t"
            ]
        );
    }

    #[test]
    fn escape_strings_and_nested_comments_on_postgres() {
        let text = "SELECT E'it\\'s;';\n/* outer /* inner; */ still a comment; */\nSELECT 'a\\';\nSELECT 2;";
        assert_eq!(
            sqls(text, false),
            ["SELECT E'it\\'s;'", "SELECT 'a\\'", "SELECT 2"]
        );
    }

    // From Flyway 4.2.0's `MySQLMigrationTestCase.delimiter`, `.storedProcedure` and `.trigger`.
    #[test]
    fn a_delimiter_line_changes_the_delimiter_on_mysql() {
        let text = "CREATE TABLE t (a INT);\nDELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND$$\ndelimiter ;\nSELECT 3;";
        assert_eq!(
            sqls(text, true),
            [
                "CREATE TABLE t (a INT)",
                "CREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND",
                "SELECT 3"
            ]
        );
        assert_eq!(lines(text, true), [1, 3, 9]);
    }

    // From Flyway 4.2.0's `MySQLMigrationTestCase.hashComment` and
    // `MySQLSqlStatementBuilderSmallTest.isCommentDirective`.
    #[test]
    fn mysql_comments_and_code_in_comments() {
        let text = "# a comment;\nSELECT 1; -- another;\n/*!40101 SET NAMES utf8; */;\nSELECT 2 --not a comment\n;";
        assert_eq!(
            sqls(text, true),
            [
                "SELECT 1",
                "/*!40101 SET NAMES utf8; */",
                "SELECT 2 --not a comment"
            ]
        );
    }

    #[test]
    fn brackets_hold_semicolons() {
        let text = "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2));\nSELECT 1;";
        assert_eq!(
            sqls(text, false),
            [
                "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2))",
                "SELECT 1"
            ]
        );
    }

    #[test]
    fn blank_statements_line_endings_and_a_byte_order_mark() {
        let text = "\u{feff}SELECT 1;;\r\n-- only a comment\r\n;\r\n  SELECT 2  ;\r\n";
        assert_eq!(sqls(text, false), ["SELECT 1", "SELECT 2"]);
        assert_eq!(lines(text, false), [1, 4]);
        assert!(split("-- nothing but a comment\n", false).is_empty());
    }

    #[test]
    fn what_differs_from_flyway_by_design() {
        // A `BEGIN ATOMIC` body is cut at its semicolons; Flyway keeps it whole.
        let text = "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; END;";
        assert_eq!(split(text, false).len(), 2);
        // So is a MySQL body with no `DELIMITER` line.
        let text = "CREATE PROCEDURE p() BEGIN SELECT 1; END;";
        assert_eq!(split(text, true).len(), 2);
    }

    // From Flyway 13.10.3's `ParserSqlScript`: the message for both kinds in one file.
    #[test]
    fn both_kinds_in_one_file_are_refused_unless_mixed() {
        let mut statements = split("SELECT 1;\nVACUUM;", false);
        statements[1].transactional = false;
        assert_eq!(
            script(statements.clone(), false, None, true).unwrap_err(),
            "Detected both transactional and non-transactional statements within the same \
             migration (even though mixed is false). Offending statement found at line 2: VACUUM \
             [non-transactional]"
        );
        assert!(
            !script(statements.clone(), true, None, true)
                .unwrap()
                .execute_in_transaction
        );
        assert!(
            script(statements, false, Some(true), true)
                .unwrap()
                .execute_in_transaction
        );
        assert!(
            !script(split("SELECT 1;", false), false, None, false)
                .unwrap()
                .execute_in_transaction
        );
    }

    #[test]
    fn leading_words_skip_punctuation() {
        assert_eq!(
            leading_words("create unique index concurrently i on t (a)", 4),
            ["CREATE", "UNIQUE", "INDEX", "CONCURRENTLY"]
        );
        assert_eq!(
            leading_words("REINDEX (VERBOSE) DATABASE d", 3),
            ["REINDEX", "VERBOSE", "DATABASE"]
        );
    }
}
