//! Flyway's SQL parser, shared by every database: `Parser`, `PeekingReader`, `ParserContext`,
//! `PositionTracker` and `Recorder`, ported line by line so a migration splits into the same
//! statements, each sent on its own, and each known to be allowed in a transaction or not.
//!
//! What differs between databases (quotes, comments, `DELIMITER`, blocks, the statements that
//! can't run in a transaction) is a [`Rules`], one per database in `database/`.

use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

/// Flyway's link in a parse error.
pub(crate) const KNOWN_PARSER_LIMITATIONS: &str = "https://help.red-gate.com/help/flyway-cli13/\
help_10.aspx?topic=learn-more-about-flyway/troubleshooting/known-parser-limitations";

/// How many leading keywords Flyway looks at to tell a statement's kind.
const TRANSACTIONAL_DETECTION_CUTOFF: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenType {
    Keyword,
    Identifier,
    Numeric,
    String,
    Comment,
    MultiLineCommentDirective,
    Delimiter,
    NewDelimiter,
    Symbol,
    BlankLines,
    Eof,
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub kind: TokenType,
    pub pos: usize,
    pub line: usize,
    pub col: usize,
    /// Keywords upper-cased, as Flyway keeps them.
    pub text: String,
    pub parens_depth: i32,
}

/// Flyway's `StatementType`: unknown until a statement's first keywords tell, or one a
/// database's rules name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatementType {
    Unknown,
    Generic,
    Named(&'static str),
}

/// Flyway's `ParserContext`: what lasts across tokens, and the delimiter across statements.
#[derive(Debug)]
pub(crate) struct Context {
    parens_depth: i32,
    block_depth: i32,
    block_initiators: Vec<String>,
    pub delimiter: String,
    pub statement_type: StatementType,
}

impl Context {
    pub(crate) fn parens_depth(&self) -> i32 {
        self.parens_depth
    }

    pub(crate) fn block_depth(&self) -> i32 {
        self.block_depth
    }

    pub(crate) fn increase_block_depth(&mut self, initiator: &str) {
        self.block_initiators.push(initiator.to_owned());
        self.block_depth += 1;
    }

    pub(crate) fn decrease_block_depth(&mut self) -> Result<(), String> {
        if self.block_depth == 0 {
            return Err("Parsing failed: unable to decrease block depth below 0".to_owned());
        }
        self.block_depth -= 1;
        self.block_initiators.pop();
        Ok(())
    }

    /// The innermost open block's first keyword, or "".
    pub(crate) fn block_initiator(&self) -> &str {
        self.block_initiators
            .last()
            .map(String::as_str)
            .unwrap_or("")
    }
}

/// The text being split, read a character at a time as Flyway's reader chain reads it: where
/// it is (line and column from 1), and what it has read since the statement began.
pub(crate) struct Reader {
    chars: Vec<char>,
    next: usize,
    pos: usize,
    line: usize,
    col: usize,
    col_ignoring_whitespace: usize,
    recording: Option<String>,
    confirmed: usize,
}

impl Reader {
    fn new(text: &str) -> Reader {
        Reader {
            chars: text.chars().collect(),
            next: 0,
            pos: 0,
            line: 1,
            col: 1,
            col_ignoring_whitespace: 1,
            recording: None,
            confirmed: 0,
        }
    }

    pub(crate) fn read(&mut self) -> Option<char> {
        let c = *self.chars.get(self.next)?;
        self.next += 1;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
            self.col_ignoring_whitespace = 1;
        } else if c == '\r' {
            self.col = 1;
            self.col_ignoring_whitespace = 1;
        } else {
            if !java_is_whitespace(c) {
                self.col_ignoring_whitespace += 1;
            }
            self.col += 1;
        }
        if let Some(recording) = &mut self.recording {
            recording.push(c);
        }
        Some(c)
    }

    pub(crate) fn swallow(&mut self, n: usize) {
        for _ in 0..n {
            self.read();
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.chars.get(self.next).copied()
    }

    pub(crate) fn peek_is(&self, c: char) -> bool {
        self.peek_char() == Some(c)
    }

    fn peek_either(&self, c1: char, c2: char) -> bool {
        self.peek_char().is_some_and(|c| c == c1 || c == c2)
    }

    /// Up to `n` characters ahead, ending after a line break; `None` at the end.
    pub(crate) fn peek(&self, n: usize) -> Option<String> {
        let mut result = String::new();
        let mut previous = None;
        for &c in self.chars[self.next..].iter().take(n) {
            if previous == Some('\n') {
                break;
            }
            result.push(c);
            previous = Some(c);
        }
        (!result.is_empty()).then_some(result)
    }

    /// Flyway's `peek(String)`: the next characters are exactly `text` (not past a line break).
    pub(crate) fn peek_text(&self, text: &str) -> bool {
        self.peek(text.chars().count()).as_deref() == Some(text)
    }

    pub(crate) fn read_until_excluding_either(&mut self, c1: char, c2: char) -> String {
        let mut result = String::new();
        while !self.peek_either(c1, c2) {
            match self.read() {
                Some(c) => result.push(c),
                None => break,
            }
        }
        result
    }

    pub(crate) fn swallow_until_excluding_text(&mut self, text: &str) {
        while !self.peek_text(text) {
            if self.read().is_none() {
                break;
            }
        }
    }

    pub(crate) fn read_until_excluding_texts(&mut self, texts: &[&str]) -> String {
        let mut result = String::new();
        loop {
            if texts.iter().any(|text| self.peek_text(text)) {
                return result;
            }
            match self.read() {
                Some(c) => result.push(c),
                None => return result,
            }
        }
    }

    pub(crate) fn swallow_until_including_with_escape(
        &mut self,
        delimiter: char,
        self_escape: bool,
        escape: Option<char>,
    ) {
        while let Some(c) = self.read() {
            if Some(c) == escape {
                self.swallow(1);
                continue;
            }
            if c == delimiter {
                if self_escape && self.peek_is(delimiter) {
                    self.swallow(1);
                    continue;
                }
                break;
            }
        }
    }

    fn read_until_excluding_with_escape(&mut self, delimiter: char, self_escape: bool) -> String {
        let mut result = String::new();
        while let Some(c) = self.read() {
            if c == delimiter {
                if self_escape && self.peek_is(delimiter) {
                    result.push(delimiter);
                    result.push(delimiter);
                    self.read();
                    continue;
                }
                break;
            }
            result.push(c);
        }
        result
    }

    pub(crate) fn read_until_including(&mut self, delimiter: char) -> String {
        let mut result = String::new();
        while let Some(c) = self.read() {
            result.push(c);
            if c == delimiter {
                break;
            }
        }
        result
    }

    fn read_keyword_part(&mut self, delimiter: &str) -> String {
        let mut result = String::new();
        loop {
            let is_delimiter = self.peek_text(delimiter);
            let keyword_part = self
                .peek_char()
                .is_some_and(|c| c == '_' || c == '$' || java_is_letter_or_digit(c));
            if is_delimiter || !keyword_part {
                return result;
            }
            if let Some(c) = self.read() {
                result.push(c);
            }
        }
    }

    fn read_numeric(&mut self) -> String {
        let mut result = String::new();
        while self.peek_char().is_some_and(|c| c.is_ascii_digit()) {
            if let Some(c) = self.read() {
                result.push(c);
            }
        }
        result
    }

    fn read_whitespace(&mut self) -> String {
        let mut result = String::new();
        while self.peek_char().is_some_and(java_is_whitespace) {
            if let Some(c) = self.read() {
                result.push(c);
            }
        }
        result
    }

    fn start_recording(&mut self) {
        self.recording = Some(String::new());
        self.confirmed = 0;
    }

    fn confirm(&mut self) {
        self.confirmed = self.recording.as_ref().map_or(0, String::len);
    }

    fn stop_recording(&mut self) -> String {
        let mut recording = self.recording.take().unwrap_or_default();
        recording.truncate(self.confirmed);
        recording
    }

    pub(crate) fn line(&self) -> usize {
        self.line
    }
}

/// What a database's parser does differently from Flyway's base `Parser`. Each method is the
/// Flyway method of the same name; the defaults are the base parser's.
pub(crate) trait Rules {
    /// How far the reader looks ahead (Flyway's `peekDepth`).
    fn peek_depth(&self) -> usize;

    fn identifier_quote(&self) -> char {
        '"'
    }

    fn alternative_string_literal_quote(&self) -> Option<char> {
        None
    }

    /// Whether every statement starts with `;` as its delimiter again (MySQL keeps the last
    /// `DELIMITER`).
    fn resets_delimiter(&self) -> bool {
        true
    }

    fn handle_keyword(
        &self,
        _reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
        keyword: String,
    ) -> Result<Token, String> {
        Ok(token(
            TokenType::Keyword,
            at,
            keyword.to_uppercase(),
            context,
        ))
    }

    fn is_single_line_comment(&self, peek: &str, _context: &Context) -> bool {
        peek.starts_with("--")
    }

    fn handle_string_literal(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        reader.swallow(1);
        reader.swallow_until_including_with_escape('\'', true, None);
        token(TokenType::String, at, String::new(), context)
    }

    fn handle_alternative_string_literal(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        let _ = reader;
        token(TokenType::String, at, String::new(), context)
    }

    fn is_comment_directive(&self, _peek: &str) -> bool {
        false
    }

    fn handle_comment_directive(
        &self,
        reader: &mut Reader,
        context: &Context,
        at: (usize, usize, usize),
    ) -> Token {
        let _ = reader;
        token(TokenType::Comment, at, String::new(), context)
    }

    fn detect_statement_type(&self, _simplified: &str) -> StatementType {
        StatementType::Unknown
    }

    fn should_adjust_block_depth(
        &self,
        _context: &Context,
        _tokens: &[Token],
        token: &Token,
    ) -> bool {
        token.kind == TokenType::Keyword && token.parens_depth == 0
    }

    fn adjust_block_depth(
        &self,
        _context: &mut Context,
        _tokens: &[Token],
        _token: &Token,
    ) -> Result<(), String> {
        Ok(())
    }

    /// `Some(false)` for a statement that can't run in a transaction, `Some(true)` for one that
    /// can, `None` to look at more keywords first.
    fn detect_can_execute_in_transaction(
        &self,
        _simplified: &str,
        _keywords: &[Token],
    ) -> Option<bool> {
        Some(true)
    }

    /// A statement of a kind this port doesn't run, refused with the reason (PostgreSQL's
    /// `COPY ... FROM STDIN`).
    fn refuse(&self, _statement_type: StatementType) -> Option<String> {
        None
    }
}

pub(crate) fn token(
    kind: TokenType,
    at: (usize, usize, usize),
    text: String,
    context: &Context,
) -> Token {
    Token {
        kind,
        pos: at.0,
        line: at.1,
        col: at.2,
        text,
        parens_depth: context.parens_depth,
    }
}

/// Flyway's `lastTokenIs`: the token before, at this depth, comments and blank lines skipped,
/// is `text`.
pub(crate) fn last_token_is(tokens: &[Token], parens_depth: i32, text: &str) -> bool {
    previous_token(tokens, parens_depth).is_some_and(|token| token.text == text)
}

fn previous_token(tokens: &[Token], parens_depth: i32) -> Option<&Token> {
    for token in tokens.iter().rev() {
        if token.parens_depth < parens_depth {
            return None;
        }
        if token.parens_depth != parens_depth {
            continue;
        }
        if matches!(token.kind, TokenType::Comment | TokenType::BlankLines) {
            continue;
        }
        return Some(token);
    }
    None
}

/// One statement as Flyway sends it: trimmed, without its delimiter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Statement {
    pub line: usize,
    pub col: usize,
    pub sql: String,
    pub can_execute_in_transaction: bool,
}

/// A migration split into statements (Flyway's `ParserSqlScript`).
#[derive(Debug)]
pub(crate) struct Script {
    pub statements: Vec<Statement>,
    /// Flyway's `executeInTransaction()`: the file's `.sql.conf` setting, else whether every
    /// statement may run in a transaction and `executeInTransaction` is on.
    pub execute_in_transaction: bool,
}

/// Splits a migration (placeholders already filled in) into statements, as Flyway's
/// `ParserSqlScript.parse` does; `path` names the file in errors.
pub(crate) fn parse_script(
    text: &str,
    rules: &dyn Rules,
    path: &str,
    mixed: bool,
    conf_execute_in_transaction: Option<bool>,
    execute_in_transaction: bool,
) -> Result<Script, String> {
    let statements = parse(text, rules, path)?;
    let mut transactional = false;
    let mut non_transactional = false;
    for statement in &statements {
        if statement.can_execute_in_transaction {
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
                if statement.can_execute_in_transaction {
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

/// Splits text into statements; `path` names the file in errors.
pub(crate) fn parse(text: &str, rules: &dyn Rules, path: &str) -> Result<Vec<Statement>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader::new(text);
    let mut context = Context {
        parens_depth: 0,
        block_depth: 0,
        block_initiators: Vec::new(),
        delimiter: ";".to_owned(),
        statement_type: StatementType::Unknown,
    };
    let mut statements = Vec::new();
    while let Some(statement) = next_statement(&mut reader, &mut context, rules, path)? {
        statements.push(statement);
    }
    Ok(statements)
}

/// Flyway's `getNextStatement`.
fn next_statement(
    reader: &mut Reader,
    context: &mut Context,
    rules: &dyn Rules,
    path: &str,
) -> Result<Option<Statement>, String> {
    if rules.resets_delimiter() {
        context.delimiter = ";".to_owned();
    }
    context.statement_type = StatementType::Unknown;
    let mut statement_line = reader.line;
    let mut statement_col = reader.col;
    let wrap = |line: usize, col: usize, message: String| {
        format!(
            "Unable to parse statement in {path} at line {line} col {col}. See \
             {KNOWN_PARSER_LIMITATIONS} for more information. {message}"
        )
    };
    let mut tokens: Vec<Token> = Vec::new();
    let mut keywords: Vec<Token> = Vec::new();
    reader.start_recording();
    let mut non_comment_part_seen = false;
    let mut statement_type = StatementType::Unknown;
    let mut can_execute_in_transaction: Option<bool> = None;
    let mut simplified = String::new();
    loop {
        let token = read_token(reader, context, rules)
            .map_err(|message| wrap(statement_line, statement_col, message))?;
        let Some(token) = token else {
            if tokens.is_empty() {
                reader.start_recording();
                statement_line = reader.line;
                statement_col = reader.col;
                simplified.clear();
            } else {
                reader.confirm();
            }
            continue;
        };
        if token.kind == TokenType::NewDelimiter {
            if !tokens.is_empty() && non_comment_part_seen {
                let sql = reader.stop_recording();
                return Err(wrap(
                    statement_line,
                    statement_col,
                    format!(
                        "Delimiter changed inside statement at line {statement_line} col \
                         {statement_col}: {sql}"
                    ),
                ));
            }
            context.delimiter = token.text;
            tokens.clear();
            reader.start_recording();
            statement_line = reader.line;
            statement_col = reader.col;
            simplified.clear();
            continue;
        }
        if token.kind == TokenType::Delimiter && !non_comment_part_seen {
            tokens.clear();
            reader.start_recording();
            statement_line = reader.line;
            statement_col = reader.col;
            simplified.clear();
            continue;
        }
        if rules.should_adjust_block_depth(context, &tokens, &token) {
            if token.kind == TokenType::Keyword {
                keywords.push(token.clone());
            }
            rules
                .adjust_block_depth(context, &tokens, &token)
                .map_err(|message| wrap(statement_line, statement_col, message))?;
        }
        let parens_depth = token.parens_depth;
        let block_depth = context.block_depth;
        if token.kind == TokenType::Eof
            || (token.kind == TokenType::Delimiter && parens_depth == 0 && block_depth == 0)
        {
            let sql = reader.stop_recording();
            if token.kind == TokenType::Eof
                && (java_trim(&sql).is_empty() || tokens.is_empty() || !non_comment_part_seen)
            {
                return Ok(None);
            }
            let can_execute_in_transaction = match can_execute_in_transaction {
                Some(value) => value,
                None => {
                    determine_can_execute_in_transaction(rules, &simplified, &keywords, Some(true))
                        .unwrap_or(true)
                }
            };
            if token.kind == TokenType::Eof && (parens_depth > 0 || block_depth > 0) {
                return Err(wrap(
                    statement_line,
                    statement_col,
                    format!(
                        "Incomplete statement at line {statement_line} col {statement_col}: {sql}"
                    ),
                ));
            }
            if let Some(reason) = rules.refuse(statement_type) {
                return Err(wrap(statement_line, statement_col, reason));
            }
            return Ok(Some(Statement {
                line: statement_line,
                col: statement_col,
                sql: java_trim(&sql).to_owned(),
                can_execute_in_transaction,
            }));
        }
        if tokens
            .iter()
            .all(|t| matches!(t.kind, TokenType::BlankLines | TokenType::Comment))
        {
            non_comment_part_seen = false;
            statement_line = token.line;
            statement_col = token.col;
        }
        let kind = token.kind;
        let text = token.text.clone();
        tokens.push(token);
        reader.confirm();
        if !non_comment_part_seen
            && !matches!(
                kind,
                TokenType::Comment | TokenType::Delimiter | TokenType::BlankLines
            )
        {
            non_comment_part_seen = true;
        }
        if keywords.len() <= TRANSACTIONAL_DETECTION_CUTOFF
            && (kind == TokenType::Keyword || text == "@")
            && parens_depth == 0
            && (statement_type == StatementType::Unknown || can_execute_in_transaction.is_none())
        {
            if !simplified.is_empty() {
                simplified.push(' ');
            }
            simplified.push_str(&text.to_uppercase());
            if statement_type == StatementType::Unknown {
                statement_type = rules.detect_statement_type(&simplified);
                context.statement_type = statement_type;
            }
            if can_execute_in_transaction.is_none() {
                can_execute_in_transaction =
                    determine_can_execute_in_transaction(rules, &simplified, &keywords, None);
            }
        }
    }
}

fn determine_can_execute_in_transaction(
    rules: &dyn Rules,
    simplified: &str,
    keywords: &[Token],
    default: Option<bool>,
) -> Option<bool> {
    if keywords.len() > TRANSACTIONAL_DETECTION_CUTOFF {
        return Some(true);
    }
    rules
        .detect_can_execute_in_transaction(simplified, keywords)
        .or(default)
}

/// Flyway's `readToken`: the next token, or `None` for what is no token (spaces, a bracket).
fn read_token(
    reader: &mut Reader,
    context: &mut Context,
    rules: &dyn Rules,
) -> Result<Option<Token>, String> {
    let at = (reader.pos, reader.line, reader.col);
    let Some(peek) = reader.peek(rules.peek_depth()) else {
        return Ok(Some(token(TokenType::Eof, at, String::new(), context)));
    };
    let c = peek.chars().next().unwrap_or_default();
    if rules.alternative_string_literal_quote() == Some(c) {
        return Ok(Some(
            rules.handle_alternative_string_literal(reader, context, at),
        ));
    }
    if c == '\'' {
        return Ok(Some(rules.handle_string_literal(reader, context, at)));
    }
    if c == '(' {
        context.parens_depth += 1;
        reader.swallow(1);
        return Ok(None);
    }
    if c == ')' {
        context.parens_depth -= 1;
        reader.swallow(1);
        return Ok(None);
    }
    let quote = rules.identifier_quote();
    if c == quote {
        reader.swallow(1);
        let mut text = reader.read_until_excluding_with_escape(c, true);
        if reader.peek_is('.') {
            // Flyway keeps only the parts after the first here.
            text = read_additional_identifier_parts(reader, c, &context.delimiter);
        }
        return Ok(Some(token(TokenType::Identifier, at, text, context)));
    }
    if rules.is_comment_directive(&peek) {
        return Ok(Some(rules.handle_comment_directive(reader, context, at)));
    }
    if rules.is_single_line_comment(&peek, context) {
        let text = reader.read_until_excluding_either('\n', '\r');
        return Ok(Some(token(TokenType::Comment, at, text, context)));
    }
    if peek.starts_with("/*") {
        return Ok(Some(handle_multiline_comment(reader, context, at)));
    }
    // Java's `Character.isDigit` starts a number, which then reads ASCII digits only. Flyway
    // loops forever on another script's digit (it reads nothing); here it is a symbol.
    if c.is_ascii_digit() {
        let text = reader.read_numeric();
        return Ok(Some(token(TokenType::Numeric, at, text, context)));
    }
    if peek.starts_with("B'") || peek.starts_with("E'") || peek.starts_with("X'") {
        reader.swallow(2);
        reader.swallow_until_including_with_escape('\'', true, Some('\\'));
        return Ok(Some(token(TokenType::String, at, String::new(), context)));
    }
    if peek.starts_with("U&'") {
        reader.swallow(3);
        reader.swallow_until_including_with_escape('\'', true, None);
        return Ok(Some(token(TokenType::String, at, String::new(), context)));
    }
    if peek.starts_with(context.delimiter.as_str()) {
        let delimiter = context.delimiter.clone();
        reader.swallow(delimiter.chars().count());
        return Ok(Some(token(TokenType::Delimiter, at, delimiter, context)));
    }
    if c == '_' || java_is_letter(c) {
        let mut text = String::new();
        if let Some(first) = reader.read() {
            text.push(first);
        }
        text.push_str(&reader.read_keyword_part(&context.delimiter));
        if reader.peek_is('.') {
            text.push_str(&read_additional_identifier_parts(
                reader,
                quote,
                &context.delimiter,
            ));
        }
        if !text.chars().all(|c| java_is_letter(c) || c == '_') {
            return Ok(Some(token(TokenType::Identifier, at, text, context)));
        }
        return rules.handle_keyword(reader, context, at, text).map(Some);
    }
    if c == ' ' || c == '\r' || c == '\u{a0}' {
        reader.swallow(1);
        return Ok(None);
    }
    if java_is_whitespace(c) {
        let text = reader.read_whitespace();
        if text.chars().filter(|&c| c == '\n').count() >= 2 {
            return Ok(Some(token(TokenType::BlankLines, at, text, context)));
        }
        return Ok(None);
    }
    let text = reader.read().map(String::from).unwrap_or_default();
    Ok(Some(token(TokenType::Symbol, at, text, context)))
}

fn read_additional_identifier_parts(reader: &mut Reader, quote: char, delimiter: &str) -> String {
    let mut result = String::new();
    reader.swallow(1);
    result.push('.');
    if reader.peek_is(quote) {
        reader.swallow(1);
        result.push_str(&reader.read_until_excluding_with_escape(quote, true));
    } else {
        result.push_str(&reader.read_keyword_part(delimiter));
    }
    if reader.peek_is('.') {
        reader.swallow(1);
        result.push('.');
        if reader.peek_is(quote) {
            reader.swallow(1);
            result.push_str(&reader.read_until_excluding_with_escape(quote, true));
        } else {
            result.push_str(&reader.read_keyword_part(delimiter));
        }
    }
    result
}

fn handle_multiline_comment(
    reader: &mut Reader,
    context: &Context,
    at: (usize, usize, usize),
) -> Token {
    let mut depth = 0;
    reader.swallow(2);
    let mut text = reader.read_until_excluding_texts(&["*/", "/*"]);
    while reader.peek_text("/*") || depth > 0 {
        if reader.peek_text("/*") {
            depth += 1;
        } else {
            depth -= 1;
        }
        reader.swallow(2);
        text.push_str(&reader.read_until_excluding_texts(&["*/", "/*"]));
    }
    reader.swallow(2);
    token(TokenType::Comment, at, text, context)
}

/// Java's `String.trim`: drops characters up to U+0020 at both ends.
pub(crate) fn java_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c <= ' ')
}

/// Java's `Character.isWhitespace`: space separators other than no-break spaces, and the
/// control characters `\t \n \u000B \f \r \u001C-\u001F`.
pub(crate) fn java_is_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{0B}'
            | '\u{0C}'
            | '\r'
            | '\u{1C}'..='\u{1F}'
            | ' '
            | '\u{1680}'
            | '\u{2000}'..='\u{2006}'
            | '\u{2008}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

/// Java's `Character.isLetter(char)`: a letter of the Basic Multilingual Plane (Java reads a
/// character above it as two halves, neither a letter).
pub(crate) fn java_is_letter(c: char) -> bool {
    (c as u32) <= 0xFFFF && c.general_category_group() == GeneralCategoryGroup::Letter
}

/// Java's `Character.isDigit(char)`: a decimal digit of any script, in the Basic Multilingual
/// Plane.
pub(crate) fn java_is_digit(c: char) -> bool {
    (c as u32) <= 0xFFFF && c.general_category() == GeneralCategory::DecimalNumber
}

/// Java's `Character.isLetterOrDigit(char)`.
pub(crate) fn java_is_letter_or_digit(c: char) -> bool {
    java_is_letter(c) || java_is_digit(c)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The base parser alone, as Flyway's `Parser` with no database's changes.
    pub(crate) struct Base;

    impl Rules for Base {
        fn peek_depth(&self) -> usize {
            3
        }
    }

    pub(crate) fn sqls(text: &str, rules: &dyn Rules) -> Vec<String> {
        parse(text, rules, "V1__test.sql")
            .unwrap()
            .into_iter()
            .map(|s| s.sql)
            .collect()
    }

    #[test]
    fn statements_split_at_semicolons() {
        assert_eq!(
            sqls("SELECT 1;\nSELECT 2;\n", &Base),
            ["SELECT 1", "SELECT 2"]
        );
        // The last one needs no delimiter.
        assert_eq!(sqls("SELECT 1;\nSELECT 2", &Base), ["SELECT 1", "SELECT 2"]);
        assert!(sqls("", &Base).is_empty());
        assert!(sqls("  \n\n  ", &Base).is_empty());
        assert!(sqls(";;\n;", &Base).is_empty());
    }

    /// Flyway 4.2.0's `MigrationTestCase.semicolonWithinStringLiteral`: a `;` and a line break
    /// in a string stay in it.
    #[test]
    fn semicolon_within_string_literal() {
        assert_eq!(
            sqls(
                "INSERT INTO t VALUES ('Mr. Semicolon+Linebreak;\nanother line');\nSELECT 1;",
                &Base
            ),
            [
                "INSERT INTO t VALUES ('Mr. Semicolon+Linebreak;\nanother line')",
                "SELECT 1"
            ]
        );
        assert_eq!(
            sqls("SELECT 'it''s; here';SELECT 2", &Base),
            ["SELECT 'it''s; here'", "SELECT 2"]
        );
    }

    /// Comments stay with the statement after them; a comment alone is no statement.
    #[test]
    fn comments() {
        assert_eq!(
            sqls(
                "-- first\nSELECT 1; -- after\n/* block; */ SELECT 2;\n-- the end\n",
                &Base
            ),
            ["-- first\nSELECT 1", "-- after\n/* block; */ SELECT 2"]
        );
        assert_eq!(
            sqls("/* a /* nested; */ comment */ SELECT 1;", &Base),
            ["/* a /* nested; */ comment */ SELECT 1"]
        );
        assert!(sqls("-- only a comment\n/* and; another */\n", &Base).is_empty());
    }

    #[test]
    fn a_statement_s_line_is_its_first_line_that_is_not_a_comment() {
        let statements = parse("SELECT 1;\n\n-- note\n\nSELECT\n2;", &Base, "f").unwrap();
        assert_eq!(statements[0].line, 1);
        assert_eq!(statements[1].line, 5);
        assert_eq!(statements[1].sql, "-- note\n\nSELECT\n2");
    }

    #[test]
    fn quoted_identifiers_hold_delimiters() {
        assert_eq!(
            sqls("CREATE TABLE \"a;b\" (\"c\"\"d;\" INT);SELECT 1", &Base),
            ["CREATE TABLE \"a;b\" (\"c\"\"d;\" INT)", "SELECT 1"]
        );
    }

    #[test]
    fn a_delimiter_inside_brackets_does_not_end_a_statement() {
        assert_eq!(
            sqls("SELECT (1;2);SELECT 3", &Base),
            ["SELECT (1;2)", "SELECT 3"]
        );
    }

    #[test]
    fn line_endings() {
        assert_eq!(
            sqls("SELECT 1;\r\nSELECT 2;\r\n", &Base),
            ["SELECT 1", "SELECT 2"]
        );
        let statements = parse("SELECT 1;\r\n\r\nSELECT 2;", &Base, "f").unwrap();
        assert_eq!(statements[1].line, 3);
    }

    #[test]
    fn a_byte_order_mark_is_dropped() {
        assert_eq!(sqls("\u{feff}SELECT 1;", &Base), ["SELECT 1"]);
    }

    #[test]
    fn an_open_bracket_at_the_end_is_an_incomplete_statement() {
        let error = parse("SELECT 1;\nSELECT (2;", &Base, "/m/V1__x.sql").unwrap_err();
        assert_eq!(
            error,
            format!(
                "Unable to parse statement in /m/V1__x.sql at line 2 col 1. See \
                 {KNOWN_PARSER_LIMITATIONS} for more information. Incomplete statement at line \
                 2 col 1: SELECT (2;"
            )
        );
    }

    /// Flyway drops a bracket that opens a statement (its recorder starts again after it); the
    /// statement then fails in the database, as under Flyway.
    #[test]
    fn a_bracket_opening_a_statement_is_dropped_as_flyway_drops_it() {
        assert_eq!(sqls("(SELECT 1);", &Base), ["SELECT 1)"]);
    }

    #[test]
    fn whitespace_as_java_reads_it() {
        assert!(java_is_whitespace(' '));
        assert!(java_is_whitespace('\u{1F}'));
        assert!(java_is_whitespace('\u{3000}'));
        assert!(!java_is_whitespace('\u{a0}'));
        assert!(!java_is_whitespace('\u{2007}'));
        assert!(!java_is_whitespace('\u{85}'));
        assert_eq!(java_trim("\u{1} a \u{20}"), "a");
    }

    #[test]
    fn letters_as_java_reads_them() {
        assert!(java_is_letter('a'));
        assert!(java_is_letter('é'));
        assert!(java_is_letter('ب'));
        assert!(!java_is_letter('_'));
        assert!(!java_is_letter('1'));
        // A letter number (Roman numeral) is no letter to Java.
        assert!(!java_is_letter('\u{2160}'));
        // Above the Basic Multilingual Plane Java sees two halves, no letter.
        assert!(!java_is_letter('\u{1D400}'));
        assert!(java_is_letter_or_digit('\u{0661}'));
    }

    #[test]
    fn mixed_statements_are_refused_unless_allowed() {
        struct NoTransaction;
        impl Rules for NoTransaction {
            fn peek_depth(&self) -> usize {
                3
            }
            fn detect_can_execute_in_transaction(
                &self,
                simplified: &str,
                _: &[Token],
            ) -> Option<bool> {
                (simplified == "VACUUM").then_some(false)
            }
        }
        let text = "SELECT 1;\nVACUUM;";
        assert_eq!(
            parse_script(text, &NoTransaction, "f", false, None, true).unwrap_err(),
            "Detected both transactional and non-transactional statements within the same \
             migration (even though mixed is false). Offending statement found at line 2: VACUUM \
             [non-transactional]"
        );
        let script = parse_script(text, &NoTransaction, "f", true, None, true).unwrap();
        assert!(!script.execute_in_transaction);
        let script = parse_script(text, &NoTransaction, "f", false, Some(true), true).unwrap();
        assert!(script.execute_in_transaction);
        let script = parse_script("VACUUM;", &NoTransaction, "f", false, None, true).unwrap();
        assert!(!script.execute_in_transaction);
        let script = parse_script("SELECT 1;", &NoTransaction, "f", false, None, false).unwrap();
        assert!(!script.execute_in_transaction);
    }
}
