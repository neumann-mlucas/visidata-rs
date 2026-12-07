# S-74 — Mutation testing (deferred)

Status: **deferred 2026-12-06**. Draft the details when the work starts.
Depends on: S-57 (property tests), `just cov`.

## 1. Why

Line coverage shows which code runs. It doesn't show whether a test checks the result.
`cargo-mutants` changes one operator or return value at a time and runs the tests. A
mutant that survives marks a weak assertion or dead code.

## 2. Cost, measured 2026-12-06

- `cargo mutants --list` finds 7,827 mutants in the crate and 218 in `src/exline.rs`.
- An incremental test build after one edit takes about 40 s.
- `cargo nextest run --lib` takes 175–260 s. By default, cargo-mutants runs the full
  suite for each mutant, so a full run takes days.
- With a nextest filter for the module's own tests, one mutant takes about 50 s. Then
  `src/exline.rs` takes about 3 h serial, or about 1 h with `-j 3`.
- Each parallel job builds its own copy of the tree. The first build takes about 3.5 min.

## 3. Plan

1. Add `.cargo/mutants.toml`. Exclude `Display` impls, render and layout code, and
   logging. Use the features that `just test` uses: the fake generators (S-70) are off
   in a plain build, and two scenario tests fail without them.
2. Add `just mutants FILE`. It runs the mutants of one file with a nextest filter.
3. Run it nightly in GitHub Actions, not in `just check`. The repository is public,
   so standard runners have no minute limit. One job may run 6 h, so use one matrix
   job per module.
4. Start with `src/exline.rs`, `src/sheet/derive.rs` and `src/export/derived.rs`.
5. For each surviving mutant, add a test or remove the dead code.

Check the config keys and filter flags in the cargo-mutants documentation before step 1.
