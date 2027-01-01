//! The docs' Rust code is real. Every ```rust block in docs/learn and docs/reference parses: as a
//! file of items, as the statements of a function body, or as an expression. And every path in
//! one that starts with `ekbatan::`, `ekbatan_test_support::`, `ekbatan_action_event::` or
//! `ekbatan_schemagen::` (in a `use`, in the code or in a comment) names something that exists.
//!
//! The blocks are not compiled whole: most are parts of a program. Only their names are. Each
//! path becomes one line of a file that `cargo rustc` compiles into this crate's lib
//! (src/lib.rs): a `use` for a module, type, trait, function, macro, constant or variant, and
//! `let _ = path;` in a function for a type's or a trait's own function or constant
//! (`ekbatan::redis::Client::open`), which a `use` can't name. Such a line may not compile alone
//! even when the name exists (a generic function needs its types); the errors that say only that
//! come once the name was found, so they count as found.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The crates whose paths are checked.
const CRATES: [&str; 4] = [
    "ekbatan",
    "ekbatan_test_support",
    "ekbatan_action_event",
    "ekbatan_schemagen",
];

/// The compiler's errors for a name it found but can't use alone: "type annotations needed"
/// (E0282, E0283), and "cannot call associated function on trait without specifying the
/// corresponding `impl` type" (E0790).
const FOUND: [&str; 3] = ["E0282", "E0283", "E0790"];

/// The file's first line names nothing, so its error shows the file was compiled.
const SENTINEL: &str = "use ekbatan::__docs_check_sentinel as _;";

/// A ```rust block: its page, the page's line of the block's first line, and the code.
struct Block {
    page: String,
    line: usize,
    code: String,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Every .md file under `dir`, in order.
fn pages(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            pages(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

/// The ```rust blocks of docs/learn and docs/reference. A fence in a list is indented; its
/// lines lose that indent.
fn rust_blocks() -> Vec<Block> {
    let root = root();
    let mut files = Vec::new();
    pages(&root.join("docs/learn"), &mut files);
    pages(&root.join("docs/reference"), &mut files);
    let mut blocks = Vec::new();
    for file in files {
        let page = file.strip_prefix(&root).unwrap().display().to_string();
        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let fence = lines[i].trim_start();
            let ticks = fence.len() - fence.trim_start_matches('`').len();
            if ticks < 3 {
                i += 1;
                continue;
            }
            let indent = lines[i].len() - fence.len();
            let language = fence[ticks..].split([',', ' ']).next().unwrap_or("");
            let closes = |line: &str| {
                let line = line.trim();
                line.len() >= ticks && line.bytes().all(|b| b == b'`')
            };
            let end = (i + 1..lines.len())
                .find(|&j| closes(lines[j]))
                .unwrap_or(lines.len());
            if language == "rust" {
                let code: Vec<&str> = lines[i + 1..end]
                    .iter()
                    .map(|line| {
                        let spaces = line.len() - line.trim_start_matches(' ').len();
                        &line[spaces.min(indent)..]
                    })
                    .collect();
                blocks.push(Block {
                    page: page.clone(),
                    line: i + 2,
                    code: code.join("\n"),
                });
            }
            i = end + 1;
        }
    }
    assert!(blocks.len() > 100, "only {} ```rust blocks", blocks.len());
    blocks
}

/// Why `code` is not Rust: it parses neither as a file of items, nor as the statements of a
/// function body, nor as an expression. The error is the function body's, with its line in the
/// block.
fn parse_error(code: &str) -> Option<(usize, syn::Error)> {
    if syn::parse_file(code).is_ok() || syn::parse_str::<syn::Expr>(code).is_ok() {
        return None;
    }
    let error = syn::parse_file(&format!("fn __doc() {{\n{code}\n}}")).err()?;
    // Line 1 is `fn __doc() {`; an error with no place (the end of the input) is put on line 1.
    let line = error.span().start().line.saturating_sub(1).max(1);
    Some((line, error))
}

#[test]
fn every_rust_block_parses() {
    let blocks = rust_blocks();
    let failures: Vec<String> = blocks
        .iter()
        .filter_map(|block| {
            let (line, error) = parse_error(&block.code)?;
            Some(format!("{}:{}: {error}", block.page, block.line + line - 1))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} ```rust blocks parse neither as items, nor as a function body's statements, \
         nor as an expression (a block that is not Rust takes another language, as ```text):\n{}",
        failures.len(),
        blocks.len(),
        failures.join("\n")
    );
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `code[i..]` past white space and comments.
fn skip_space(code: &str, mut i: usize) -> usize {
    loop {
        let rest = &code[i..];
        let trimmed = rest.trim_start();
        i += rest.len() - trimmed.len();
        if trimmed.starts_with("//") {
            i += trimmed.find('\n').unwrap_or(trimmed.len());
        } else if trimmed.starts_with("/*") {
            i += trimmed.find("*/").map_or(trimmed.len(), |n| n + 2);
        } else {
            return i;
        }
    }
}

/// Reads the path or `use` tree at `code[i..]` that follows `prefix::`, pushes each path it
/// names (`{Error, aio::AsyncDb}` names two), and returns where it ended. A path ends before
/// anything that is not `::name`: a `!`, a `(`, a `::<`.
fn tree(code: &str, i: usize, prefix: &str, out: &mut Vec<String>) -> usize {
    let i = skip_space(code, i);
    let rest = &code[i..];
    if rest.starts_with('{') {
        let mut i = i + 1;
        loop {
            i = skip_space(code, i);
            match code[i..].chars().next() {
                None => return i,
                Some('}') => return i + 1,
                Some(',') => i += 1,
                Some(_) => {
                    let next = tree(code, i, prefix, out);
                    if next == i {
                        return i;
                    }
                    i = next;
                }
            }
        }
    }
    if rest.starts_with('*') {
        out.push(format!("{prefix}::*"));
        return i + 1;
    }
    if !rest.starts_with(is_name_start) {
        return i;
    }
    let len = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
    let name = &rest[..len];
    let path = if name == "self" {
        prefix.to_string()
    } else {
        format!("{prefix}::{name}")
    };
    if let Some(next) = rest[len..].strip_prefix("::")
        && next.starts_with(|c: char| is_name_start(c) || c == '{' || c == '*')
    {
        return tree(code, i + len + 2, &path, out);
    }
    out.push(path);
    // A `use`'s `as Other`.
    let end = i + len;
    let after = skip_space(code, end);
    match code[after..].strip_prefix("as ") {
        Some(_) => {
            let other = skip_space(code, after + 2);
            let len = code[other..].find(|c: char| !is_name_char(c));
            other + len.unwrap_or(code.len() - other)
        }
        None => end,
    }
}

/// The paths in `code` that start with one of CRATES, each with its line in the code.
fn named_paths(code: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(offset) = code[i..].find(is_name_start) {
        let start = i + offset;
        let len = code[start..]
            .find(|c: char| !is_name_char(c))
            .unwrap_or(code.len() - start);
        let word = &code[start..start + len];
        i = start + len;
        let inside_a_word = code[..start].ends_with(is_name_char);
        // `other::ekbatan::...` is a path of its own, not ekbatan's.
        let after_a_path = code[..start]
            .strip_suffix("::")
            .is_some_and(|before| before.ends_with(|c: char| is_name_char(c) || c == '>'));
        if inside_a_word || after_a_path || !CRATES.contains(&word) || !code[i..].starts_with("::")
        {
            continue;
        }
        let mut found = Vec::new();
        i = tree(code, i + 2, word, &mut found).max(i);
        let line = code[..start].matches('\n').count() + 1;
        out.extend(found.into_iter().map(|path| (line, path)));
    }
    out
}

/// The line that checks `path`: a `use`, or `let _ = path;` in a function when the path is a
/// type's or trait's own function or constant (a name that is not a type's, after a type's).
fn check(path: &str, n: usize) -> String {
    let mut names = path.rsplit("::");
    let (name, owner) = (names.next().unwrap(), names.next().unwrap_or(""));
    let capital = |s: &str| s.starts_with(|c: char| c.is_ascii_uppercase());
    let type_name = |s: &str| capital(s) && s.contains(|c: char| c.is_ascii_lowercase());
    if name == "*" {
        format!("use {path};")
    } else if capital(owner) && !type_name(name) {
        format!("fn f{n}() {{ let _ = {path}; }}")
    } else {
        format!("use {path} as _;")
    }
}

/// The compiler's message, with its label and its notes and help.
fn describe(message: &Value) -> String {
    let mut text = message["message"].as_str().unwrap_or("").to_string();
    for span in message["spans"].as_array().into_iter().flatten() {
        if let Some(label) = span["label"].as_str() {
            text += &format!(" ({label})");
        }
    }
    for child in message["children"].as_array().into_iter().flatten() {
        let level = child["level"].as_str().unwrap_or("note");
        text += &format!("; {level}: {}", child["message"].as_str().unwrap_or(""));
        let suggestions: Vec<&str> = child["spans"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|span| span["suggested_replacement"].as_str())
            .collect();
        if !suggestions.is_empty() {
            text += &format!(" `{}`", suggestions.join("`, `"));
        }
    }
    text
}

#[test]
fn every_named_path_exists() {
    let mut places: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for block in rust_blocks() {
        for (line, path) in named_paths(&block.code) {
            let place = format!("{}:{}", block.page, block.line + line - 1);
            places.entry(path).or_default().push(place);
        }
    }
    assert!(places.len() > 50, "only {} paths", places.len());
    let paths: Vec<(&String, &Vec<String>)> = places.iter().collect();

    // Line 1 is the sentinel; line n + 2 checks paths[n].
    let mut file = format!("{SENTINEL}\n");
    for (n, (path, _)) in paths.iter().enumerate() {
        file += &check(path, n);
        file += "\n";
    }
    let file_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs-paths.rs");
    std::fs::write(&file_path, file).unwrap();
    let output = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
        .current_dir(root())
        .args(["rustc", "-p", "docs-check", "--lib", "--profile", "check"])
        .args(["--message-format", "json", "--", "--cfg", "docs_paths"])
        .env("EKBATAN_DOCS_PATHS", &file_path)
        .output()
        .unwrap();

    let mut compiled = false;
    let mut failures = Vec::new();
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Ok(json) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let message = &json["message"];
        if json["reason"] != "compiler-message"
            || json["target"]["name"] != "docs_check"
            || message["level"] != "error"
        {
            continue;
        }
        let spans = message["spans"].as_array().into_iter().flatten();
        let Some(span) = spans.into_iter().find(|span| span["is_primary"] == true) else {
            continue; // "aborting due to N previous errors"
        };
        let in_file = span["file_name"]
            .as_str()
            .is_some_and(|name| Path::new(name) == file_path);
        let line = span["line_start"].as_u64().unwrap_or(0) as usize;
        match (in_file, line) {
            (true, 1) => compiled = true,
            (true, line) if line >= 2 && line - 2 < paths.len() => {
                let code = message["code"]["code"].as_str().unwrap_or("");
                if !FOUND.contains(&code) {
                    let (path, places) = paths[line - 2];
                    let places = places.join(", ");
                    failures.push(format!("{places}: `{path}`: {}", describe(message)));
                }
            }
            _ => failures.push(message["rendered"].as_str().unwrap_or("").to_string()),
        }
    }
    assert!(
        compiled,
        "the paths were not compiled; `cargo rustc` said:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        failures.is_empty(),
        "{} of the {} paths the docs' ```rust blocks name don't exist:\n{}",
        failures.len(),
        paths.len(),
        failures.join("\n")
    );
}
