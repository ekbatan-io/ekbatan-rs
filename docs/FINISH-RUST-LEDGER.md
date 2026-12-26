# Finishing the open items: the Rust part

The user approved group 1 of `docs/OPEN-ITEMS.md` on 2026-12-26 ("do as you said"). This ledger
covers the Rust items of that group: 2, 4, 8, 9, 11, 14 and 21. Items 3, 7 and 15 are the user's to
decide afterwards and are not touched here; where a page describes them, it says what happens
today. Each row is settled by a run.

| # | Item | Status | Proof | Commit |
|---|---|---|---|---|
| 11 | serde off the withdrawn 1.0.229 | done | see below | EKB-0260 |
| 2 | NaN and Infinity as Java writes them | | | |
| 4 | a payload read into the app's own type, exactly | | | |
| 8 | "Types across ports" page | | | |
| 9 | delete the one upgrading note | | | |
| 14 | Pulsar: expected to work, not tested | | | |
| 21 | worry 5 marked fixed | | | |

Item 11 was done first: it changes the lockfile, so every later run builds on it once.

## 11. Withdrawn versions in Cargo.lock

- Every registry package in `Cargo.lock` (421) checked against the crates.io index: two were
  withdrawn, `serde` 1.0.229 (with `serde_core` and `serde_derive`, published together) and
  `pin-project-lite` 0.2.17 (0.2.15 to 0.2.18 are all withdrawn).
- Moved to `serde` 1.0.230 (the root `Cargo.toml` pinned 1.0.229 as its minimum) and
  `pin-project-lite` 0.2.19, the newest of each that is not withdrawn. Nothing else changed.
- Checked: the same index check finds none withdrawn; `cargo clippy --workspace --all-targets
  -- -D warnings` passes; the library's, the macros' and the event reader's own tests pass, and the
  Java-shape tests (`java_json`, `java_shapes`, `java_durations`).
