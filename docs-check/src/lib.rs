//! Empty in a normal build. `tests/docs_code.rs` compiles it once more with `--cfg docs_paths`,
//! and then it holds one line for each path the docs' Rust code names, from the file the test
//! writes (`EKBATAN_DOCS_PATHS`): a name these crates don't have fails that compile.

#[cfg(docs_paths)]
#[allow(unused_imports, dead_code)]
mod paths {
    include!(env!("EKBATAN_DOCS_PATHS"));
}
