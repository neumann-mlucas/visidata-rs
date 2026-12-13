# S-82: Alpha finish line, scope and positioning

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-11
* **Scope:** decision

--------------------------------------------------------------------------------

## Overview

This spec replaces the current alpha definition of vdrs with two stages. It also
states what vdrs is for, who it is for, and which work belongs to each stage.

vdrs aims to do the job VisiData does: an interactive terminal tool for tabular
data with VisiData's default keys. It aims to differ from VisiData in three
ways:

1. Big files. A CSV of 1 GiB or less loads into memory in the background; a
   bigger file stays a lazy Polars scan. Heavy work runs off the UI thread.
2. Extension through a stable Lua API instead of patches to live internals.
3. Explorations that become scripts. `:export` writes the session's query as a
   Polars or DuckDB script that the user can rerun. The author uses this to
   replace pandas and notebooks for routine analysis.

These are aims. The daily-driver gate measures the first aim only for in-memory
files (up to 1 GiB). The daily-driver alpha replaces VisiData for the author on
files of that size and on the corpus workflows.

The two stages are:

* **Daily-driver alpha.** vdrs replaces VisiData and routine notebook work for
  the author on files up to 1 GiB. Its exit checks are testable: a frozen
  workflow corpus in which every workflow passes, and a big-file gate.
* **Public alpha.** Other people can install and try vdrs. A later design
  defines the stage and its pass conditions. Candidate exit checks are tracked
  in tasks.md (see Goals).

The primary user is the author, a daily VisiData user. The public alpha targets
terminal users who explore tables before they write a pipeline: VisiData users
who reach its size limits, and Polars or DuckDB users.

## The Problem

The current alpha has no finish line.
[direction.md §9](../direction.md#9-decisions-locked-2026-10-08) decision 12
defines alpha as "every feature planned in `docs/` implemented". Specs S-65 to
S-81 arrived in about two weeks. Release, binaries and outside users all wait on
alpha. The items that tasks.md marks "evidence-gated" (S-16, S-21 C, S-36 F)
wait for user evidence that cannot arrive before a release.

The author's routine notebook work, which the daily-driver alpha must replace,
is finance analysis: returns, volatility, drawdown, value at risk, correlation,
beta and Treasury yields. No golden case covers it today.

Four other problems exist:

* **The big-file claim is not measured.**
  [S-62](archive/S-62-perf-baseline.md) benches 1M rows. That table fits
  under `CSV_MEMORY_BYTES` (1 GiB, `src/sheet/mod.rs`), so every bench number
  measures the in-memory path. A larger CSV stays a *lazy scan*: vdrs reads
  only the rows on screen, and each `F` (frequency table), sort and pivot
  parses the whole file again. The author's daily file is about 4 GB. No test
  covers that path, and this spec does not add one (see Open Questions).
* **VisiData parity has no ceiling.** The VisiData *replay corpus* runs
  VisiData's own test scripts against vdrs. `MIN_PASS` (now 113) is the
  minimum number that must pass, and it rises with each new VisiData command.
  Parity was useful growth, because the first feature set missed common
  VisiData workflows. But as a goal it keeps alpha open.
* **Recorded decisions disagree with the new direction.**
  [direction.md §7](../direction.md#7-explicit-non-goals) rejects the "faster
  VisiData" framing. [§8](../direction.md#8-risk-register) makes the VisiData
  comparison a subhead. [S-10](archive/S-10-lua-api.md), tasks.md and the
  user guide defer Lua API stability to beta.
* **The README and the guide describe memory use wrongly.** Both say that
  vdrs loads only a window of rows. A plain CSV or TSV of 1 GiB or less loads
  fully into memory in the background.

## Goals

### Daily-driver alpha

1. **Every workflow in the frozen corpus passes.** A corpus case is a *golden
   case*: a folder under `tests/golden/` with keys, an expected screen and an
   expected table. Its folder has a `corpus` file that holds the workflow ID
   (`W-NN`) and the date it joined. Workflow cases are named `docs-wf-*` and
   render into the user guide. The harness also runs each case's `:export`
   script in Polars and requires the same table. A `no-export` marker file
   opts a case out of that check. Corpus cases must not have it.
2. **The finance fixtures have redistributable licenses.** The fixtures come
   from three sources:
   * US Treasury daily par yield curve rates (a US government work);
   * six tickers from the OpenML "5-years-historical-stock-quotes" set
     (labeled CC0), if its origin checks out (see Phase 2 item 14);
   * synthetic prices made from DuckDB `hash()`, for multi-ticker and beta
     cases.
3. **The big-file gate passes** on the bench table at 10M rows (a CSV of about
   0.7 GB, in memory) on a 16 GB machine:
   1. The *first screen*, the first frame drawn before the row count is
      known, appears in under 1 s.
   2. The background full load (row count, and data in memory) takes under
      30 s.
   3. After the load, `F`, sort, pivot and melt each finish in under 3 s.
   4. Peak memory stays under 2× the file size.

   The limits above are starting values. After the first recorded run, the
   author sets each limit from the measured numbers and the fix candidates,
   and records it in a dated entry. After that, a limit changes only through
   a dated entry with a reason. Gate items 3.1 and 3.2 are expected to fail
   at first: S-62 measures full-file type inference at 0.8–1.9 s for 1M rows.
4. **VisiData's default keys stay the contract.** A VisiData command enters the
   daily-driver scope only if a corpus workflow needs it.
5. **One decision record replaces the old alpha rule.** direction.md §9
   decision 14 points to this spec. Every copy of the old rule changes in one
   commit.

### Public alpha (provisional)

Candidates for the public alpha are tracked in tasks.md: a frozen Lua API core,
prebuilt binaries, a benchmark against VisiData, no unexplained replay
quarantine, and a README for the new positioning. A later design defines the
stage and its pass conditions.

### Scope rule

* Before the freeze, the author adds workflows as planned items in tasks.md
  under "Alpha (S-82)".
* The freeze happens when the author stops adding workflows. The freeze
  commit records the date in S-82's "Corpus" section.
* After the freeze, a new workflow joins the daily-driver alpha only if it
  replaces an existing corpus case. Any other new workflow is post-alpha.
* A feature joins the daily-driver alpha only if a corpus workflow needs it.
  Its spec names that workflow in its `Scope:` line.

## Non-Goals

* **Full VisiData parity.** The replay corpus stays a regression suite.
  `MIN_PASS` is no longer a progress target.
* **Files over 1 GiB in the daily-driver alpha.** The gate does not open one.
* **Out-of-core pivot ([S-60](S-60-out-of-core-pivot.md)).** It
  matters only for files bigger than RAM.
* **Committed Yahoo Finance data.** See Alternative I.
* **Growth outside the corpus before the daily-driver alpha.** Shipped
  features stay, and open specs stay open, but neither is part of either alpha
  contract. This covers Postgres, S3, fake data (S-70), charts, the leader
  profile (S-64), mutation testing (S-74) and the VisiData-oracle property
  tests (S-81 part C).
* **A frozen contract for ex-command strings, action names and session
  files.** These stay unstable until beta.
* **Release targets.** `.github/workflows/release.yml` already builds five
  targets, Windows included. The public-alpha design decides which ones ship.
* **Lua loaders for binary formats that need C libraries.**

## Critical User Journeys (CUJs)

### CUJ 1: Freeze a workflow into the corpus

* **Given**: The author does a task in VisiData or a notebook that vdrs should
  cover. Its data is a committed fixture under `docs/fixtures/`.
* **When**: The author adds a planned item to tasks.md. Later the author
  writes the `docs-wf-<name>` golden case (keys plus `#` comments), runs
  `UPDATE_GOLDEN=1`, and adds a `corpus` file with the workflow ID and date.
* **Then**: The case renders into the user guide and runs in `just check`.
  Its export reproduces the result in Polars. The corpus test fails if a
  corpus case has a `no-export` marker or shares its ID with another case.

### CUJ 2: A corpus workflow needs a missing feature

* **Given**: A planned workflow, for example drawdown, needs a running
  maximum that vdrs does not have.
* **When**: The author writes a spec for the feature.
* **Then**: The spec's `Scope:` line names the workflow (`W-NN`). The
  feature is in the daily-driver scope. A spec with no workflow and no
  public-alpha goal gets `Scope: post-alpha` and waits.

### CUJ 3: Check the big-file gate

* **Given**: A 16 GB machine, and the DuckDB CLI on `PATH`.
* **When**: The author runs `just bench-big`.
* **Then**: The recipe writes the 10M-row bench CSV once. It times each gate
  step twice, each run in its own process, and keeps the faster run. It
  prints wall time and peak memory per step, with pass or fail per gate
  item. The author commits the table to S-82 with the date, the commit and
  the machine.

### CUJ 4: Daily use on a mid-sized file

* **Given**: The daily-driver alpha has shipped.
* **When**: The author opens a CSV of about 0.7 GB, waits for the background
  load, then presses `F` on a column and runs `:pivot`.
* **Then**: The first screen appears in under 1 s. The load finishes in under
  30 s. `F` and the pivot each finish in under 3 s.

## Technical Plan (Architecture)

This spec adds one test, one recipe, one bench target and a set of document
changes. The feature-gap specs (§2) and the big-file fix (§3) change runtime
code, and each has its own spec.

```text
   tests/golden/docs-wf-*/corpus ──► corpus test: no `no-export`, unique IDs
                     │
   tests/golden/docs-wf-* ──► golden harness: screen + table + export
   docs/fixtures/finance/ ──►    via Polars ──► docs/index.html

   just bench-big ──► bench CSV, 10M rows ──► benches/big.rs, one step
                                              per process (bench_big.py)
                                                     │
                                     time + peak memory per gate item
                                                     ▼
                                       "Big-file results" in S-82
```

### 1. The decision record

* S-82 holds the two stages, the exit checks, the scope rule, the positioning,
  the freeze date and the big-file results.
* direction.md §9 gets decision 14. It supersedes decision 12, the "faster
  VisiData" non-goal in §7, the "core binary ships ~10 [loaders]" line in §7,
  and the subhead rule in §8. Decision 12's "S-25 coverage targets met"
  clause is retired. The coverage targets stay as test hygiene, not as an
  alpha gate.
* Every other copy of the old rule changes in the same commit (Phase 1).

### 2. The workflow corpus

* **Mechanism.** The corpus reuses the `docs-wf-*` golden cases. No new
  runner is needed.
* **Membership.** A golden case is in the corpus if its folder has a `corpus`
  file. Its first line is the workflow ID (`W-NN`) and the date it joined,
  for example `W-01 2026-12-11`. Planned workflows are a list in tasks.md
  under "Alpha (S-82)".
* **The corpus test.** `corpus_cases_export` in `src/app/golden.rs` fails if
  a folder with a `corpus` file also has `no-export`, or if two folders share
  an ID. It runs in `just check`, not in `just check-fast`.
* **The corpus.** The seven finance workflows W-01 to W-07 (Phase 3 item 15),
  plus the existing `docs-wf-*` cases the author picks. There are 18
  `docs-wf-*` cases today. Four of them (`trend`, `undo`, `categories`, `qq`)
  carry `no-export`, so they can join only after their export works.
* **Finance fixtures.** The fixtures go under `docs/fixtures/finance/`, each
  with an entry in `SOURCE.md`. Synthetic prices use DuckDB `hash()`, as
  `just bench-data` does, because seeded `random()` output changes across
  DuckDB versions. `SOURCE.md` records the DuckDB version.
* **Known feature gaps.** The finance workflows need four features that vdrs
  lacks: a running maximum (W-03), `:export` of `:corr` (W-05), beta (W-06),
  and rolling standard deviation per group (W-02, W-07). Each gets a spec
  with `Scope: W-NN`.

### 3. The big-file gate

* **Data.** `just bench-big` writes the bench table at 10M rows into
  `~/.cache/vdrs/bench-big`. The recipe writes the file once and reuses it.
* **Measurement.** A new bench target, `benches/big.rs`, runs one gate step
  per process and prints its elapsed time. It does not use criterion, because
  criterion's minimum of 10 samples would reload the file 10 times per step.
  It drives the app through `Driver`, the same key path as `benches/app.rs`.
  `scripts/bench_big.py` runs each step twice, reads peak memory from
  `os.wait4` (as `scripts/bench_smoke.py` does), and prints the results table.
* **Checking.** The author runs the recipe by hand and commits the table to
  S-82. Nightly CI does not run it.
* **Order.** The first run happens before any other S-82 work. If any gate
  item fails, the fix gets its own spec with `Scope: big-file gate`. A
  type-inference spec is likely, because gate items 3.1 and 3.2 are expected
  to fail. If the fix has not passed the gate within 8 weeks of the first
  run, the author records the measured numbers as the limits for the
  daily-driver alpha, with a dated entry, and moves the fix to the public
  alpha.

### 4. The scope marking

* Every new spec has a `Scope:` line with one of these values: a workflow
  ID (`W-NN`), `big-file gate`, `public alpha`, `post-alpha`, or `decision`
  for decision records such as this one.
* tasks.md gets an "Alpha (S-82)" section at the top and a "Post-alpha"
  heading.

### 5. The README and the guide

* **Daily-driver alpha.** Fix the memory claims in the README and the guide
  now.
* **Public alpha.** Rewrite the README last, after the benchmark numbers
  exist.

## Open Questions

* **Files over 1 GiB.** The gate runs under the in-memory cap. The author's
  4 GB daily file takes the lazy-scan path. When does vdrs measure that path,
  and does a failure there block the public alpha?
* **Benchmark harness for the public alpha.** A fair comparison with VisiData
  needs a batch mode in vdrs (`vdrs -b -p <session> -o <file>`). Is the batch
  mode part of the public alpha?
* **Export version range.** Exports are tested only against Polars 2.1.0 and
  DuckDB 2.0.1. Does "rerunnable" need a stated version range?

## Alternatives Considered

### Alternative A: Keep "every planned feature" as the alpha

* **Pros**: No document changes.
* **Cons**: The target grows with every new spec.
* **Reason for Rejection**: A target that grows with each spec cannot be
  reached, so release and outside feedback never come.

### Alternative B: One alpha with all exit checks

This alternative combines the corpus, the big-file gate, the Lua freeze,
binaries, no unexplained quarantine and the README in one milestone.

* **Pros**: One milestone and one release.
* **Cons**: Work that serves other users holds back work that serves the
  author.
* **Reason for Rejection**: The slowest public-facing item (the Lua freeze)
  would delay daily use of vdrs.

### Alternative C: The replay count as the parity finish line

* **Pros**: Already measured, with VisiData's own scripts as an outside check.
* **Cons**: VisiData has hundreds of commands.
* **Reason for Rejection**: The count has no ceiling, and it rewards new
  commands more than fixes to shipped ones.

### Alternative D: Bench at 1M rows now, 10–50M rows at alpha

* **Pros**: No new data or recipe now.
* **Cons**: A 1M-row table cannot show how time and memory grow.
* **Reason for Rejection**: The scaling risk would show up only at the end.

### Alternative E: Gate on a file of about 4 GB

* **Pros**: It matches the author's daily file and measures the lazy-scan
  path over the 1 GiB cap.
* **Cons**: A run may take 30–50 minutes and need about 4 GB of disk
  (estimates). A failure there may need a cache or S-60 before the
  daily-driver alpha.
* **Reason for Rejection**: The cost and the likely fix would delay the
  daily-driver alpha. The lazy-scan path stays an open question.

### Alternative F: A failed big-file gate as a documented limitation

* **Pros**: The alpha date does not depend on the big-file fix.
* **Cons**: Big files are one of the three aims.
* **Reason for Rejection**: A documented limitation turns the gate into a
  report, so nothing forces the fix. The gate's limits can still change
  through a dated entry (Goals item 3).

### Alternative G: Out-of-core pivot (S-60) on the alpha path

* **Pros**: It handles files bigger than RAM.
* **Cons**: It waits on a Rust Polars release that vdrs does not control.
* **Reason for Rejection**: S-60 handles only files bigger than RAM. The
  daily-driver alpha covers files up to 1 GiB, and S-60 waits on an upstream
  Polars release.

### Alternative H: Check the big-file gate in nightly CI

* **Pros**: It catches regressions after the gate passes.
* **Cons**: Shared CI runners give noisy times, so time limits may pass and
  fail without code changes.
* **Reason for Rejection**: Noisy times would make the gate untrustworthy.
  The gate is a manual run with committed numbers.

### Alternative I: Commit Yahoo Finance data from yfinance

* **Pros**: Real, current prices for known tickers.
* **Cons**: The yfinance README says Yahoo's API is for personal use only, and
  Yahoo's terms bar building a database from its data.
* **Reason for Rejection**: The repo is public under GPL-3.0, so committing
  the data is redistribution.

### Alternative J: Ken French Data Library fixtures

* **Pros**: The standard source for factor and portfolio returns.
* **Cons**: It is copyrighted, built on CRSP data, and has no stated license.
* **Reason for Rejection**: No license to redistribute.

### Alternative K: Synthetic prices only

* **Pros**: No license question. Results can be checked analytically.
* **Cons**: Synthetic data has no gaps, holidays, splits or outliers.
* **Reason for Rejection**: The workflows must handle the shapes of real
  market data. If the OpenML origin check fails, the stock workflows use
  Treasury data and synthetic prices, and the drawdown and VaR cases accept
  synthetic-only data.

### Alternative L: Freeze the Lua API in the daily-driver alpha

* **Pros**: Plugin authors get a stable contract earlier.
* **Cons**: The author is the only plugin author, and no versioning machinery
  exists.
* **Reason for Rejection**: A freeze now would fix guesses about which calls
  matter.

### Alternative M: "No unexplained quarantine" in the daily-driver alpha

* **Pros**: The regression suite stays clean during daily-driver work.
* **Cons**: The meaning of "unexplained" is not defined yet.
* **Reason for Rejection**: A check with no pass condition cannot gate a
  stage.

--------------------------------------------------------------------------------

## Risks and Mitigations

* **The gate fails, or its limits are wrong.** Gate items 3.1 and 3.2 are
  expected to fail on type inference. Mitigation: the fix gets its own spec,
  the first run sets the limits, and the 8-week bound in §3 "Order" applies.
* **A faster type inference changes column types.** Sampling rows instead of
  the full file can type a column wrongly. Mitigation: the Phase 4 spec
  states how it detects and fixes a wrong type.
* **The bench build is not the release build.** The bench profile has no LTO,
  so release numbers may differ. Mitigation: record the profile with each
  results table, and run the gate on the release profile before the public
  alpha.
* **The OpenML origin check fails.** Mitigation: the Alternative K fallback.
* **DuckDB `hash()` changes across versions.** Mitigation: `SOURCE.md`
  records the version, and the committed CSV, not the query, is the fixture.
* **Security.** S-82 adds no input path, network call or privilege. The new
  code is a bench binary, a Python script and a test. Release signing and
  supply-chain review belong to the public-alpha design.

## Non-Functional Requirements

* **Performance**: the big-file gate (Goals item 3).
* **Disk**: the generated CSV takes about 0.7 GB under
  `~/.cache/vdrs/bench-big`. Each finance fixture stays under 500 KB.
* **Licensing**: every committed fixture has a `SOURCE.md` entry with its URL,
  license and origin. Data with no stated license is not committed.

### Future Improvements

* **Measure files over 1 GiB** (see Open Questions).

--------------------------------------------------------------------------------

## Corpus

Corpus cases: the `tests/golden/*` folders that have a `corpus` file.

Freeze: not yet.

## Big-file results

No run yet.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

The work lands in five phases. Each phase is one or more commits on its own
branch, except that all Phase 1 rule edits land in one commit. Phase 0 runs
first, because its result decides whether phase 4 runs.

### Phase 0: Big-file measurement

#### 1. `justfile` (Modify)

* **Type / Scope**: Build recipes.
* **Proposed Changes**:
  * `bench-data` reads `VDRS_BENCH_ROWS` (default `1000000`) and
    `VDRS_BENCH_EXTS` (default `csv parquet`). The `range(1, …)` bound uses
    `VDRS_BENCH_ROWS + 1`. The `wide` table is written only when
    `VDRS_BENCH_ROWS` is the default. Update the recipe's header comment,
    which says "`bench` (1M rows)". It reuses a cached file only if its
    line count is `VDRS_BENCH_ROWS + 1`; otherwise it writes the file again.
  * New recipe `bench-big`, with a bash body:
    1. Set `VDRS_BENCH_DATA` to `{{cache}}/bench-big`.
    2. Run `VDRS_BENCH_DATA=… VDRS_BENCH_ROWS=10000000
       VDRS_BENCH_EXTS=csv {{just_executable()}} bench-data`, then print
       the size of `bench.csv`.
    3. Build the `big` bench binary through `{{cargo}} bench --locked
       --features bench --bench big --no-run --message-format=json`, and
       take its path with `jq`, as `bench-smoke` does.
    4. Run `python3 scripts/bench_big.py <exe> <csv path>`.
  * A comment above `bench-big` says that the run is manual, that it
    measures the in-memory path only, and that its run time is an estimate
    of a few minutes.

#### 2. `src/app/driver.rs` (Modify)

* **Type / Scope**: Test and bench driver.
* **Proposed Changes**: Add `pub async fn open_first_frame(path, width,
  height) -> Result<Self>`. It calls `start`, then
  `pump_until(…, |a| a.sheets.active().is_loaded())`: the first window has
  landed, and the row count may still run. Unlike `open_screen`, it does not
  wait for the count. The `SETTLE` timeout (120 s) still applies. A timeout
  is a panic, and the bench reports it as a failed step.

#### 3. `benches/big.rs` (Create) and `Cargo.toml` (Modify)

* **Type / Scope**: Bench binary.
* **Proposed Changes**:
  * `Cargo.toml`: add `[[bench]] name = "big"`, `harness = false`,
    `required-features = ["bench"]`.
  * `benches/big.rs` has a plain `main`. Its arguments are a step name and
    the CSV path. It builds a tokio runtime like `benches/app.rs` and runs
    exactly one step:
    * `first_screen`: time `Driver::open_first_frame`.
    * `load`: time `Driver::open`, which waits until idle (count and
      load into memory).
    * `freq`, `sort`, `pivot`, `melt`: reuse `open`, `keys` and `ex`
      from `benches/app.rs`, moved to `benches/common/mod.rs` and
      included by both benches with `mod common;`. Move the cursor to
      the column outside the timer. The timer covers only the final key
      or `<CR>`. The keys match the S-62 benches `freq_cat` (`F` on
      `cat`), `sort_float` (`[` on `amt`), `pivot_cat_by_grp` (`:pivot
      cat grp amt sum`) and `melt_two_cols` (`:melt amt,grp -- id`).
  * Each step asserts that the sheet is on the in-memory path and that
    `window().is_some()`.
  * It prints one line: `<step> <milliseconds>`. After printing, it calls
    `std::process::exit(0)`, so a background load does not add to peak
    memory. It does not touch criterion's result folders.

#### 4. `scripts/bench_big.py` (Create)

* **Type / Scope**: Python script, standard library only.
* **Proposed Changes**:
  * Usage: `bench_big.py EXE CSV`.
  * For each step (`first_screen`, `load`, `freq`, `sort`, `pivot`,
    `melt`), it runs `EXE <step> CSV` twice, each run in its own process,
    and keeps the faster run. It reads the time from stdout and the peak
    memory from `os.wait4`.
  * It prints one Markdown table with these columns: gate item, step, time,
    time limit, peak memory, memory limit, and pass or fail. The limits
    are:
    * 1 s for `first_screen`;
    * 30 s for `load`;
    * 3 s for each of `freq`, `sort`, `pivot` and `melt`;
    * 2× the CSV size for the peak memory of every step.
  * Above the table it prints a header line with:
    * the date;
    * the commit, from `git rev-parse --short HEAD`;
    * the CPU model, from `/proc/cpuinfo`;
    * the RAM, from `/proc/meminfo`;
    * the file size, from `os.path.getsize`;
    * the build profile (`bench`, as set in `Cargo.toml`).
  * It exits 1 if a step fails to run or if any gate item fails.

#### 5. `docs/subsystems/perf.md` (Modify)

* **Type / Scope**: Subsystem doc.
* **Proposed Changes**: Replace the note "No 10M-row or bigger-than-memory
  table in `just bench-data`" with a description of `just bench-big` and a
  link to S-82's "Big-file results". Keep the S-62 §7 line under Open for
  the lazy-scan path.

### Phase 1: The decision record (one commit for all rule edits)

#### 6. `docs/specs/S-82-alpha-finish-line.md` (Modify)

* **Type / Scope**: This spec.
* **Proposed Changes**: Set `Status: Approved`. The "Corpus" and "Big-file
  results" sections already exist.

#### 7. `docs/direction.md` (Modify)

* **Type / Scope**: Direction document.
* **Proposed Changes**:
  * Add decision 14 under "Later decisions": the two stages, a link to S-82,
    and the retired S-25 clause (Technical Plan §1).
  * Prefix decision 12 with "Superseded by decision 14."
  * Under §7, add a note that decision 14 replaces two lines: "Being a
    'faster VisiData'", and "Core binary ships ~10".
  * Under §8, add a note that the subhead rule no longer applies.
  * Do not delete old text.

#### 8. `docs/tasks.md` (Modify)

* **Type / Scope**: Punchlist.
* **Proposed Changes**:
  * Add an "Alpha (S-82)" section directly under the `# Tasks` heading,
    with two parts:
    * **Daily-driver:** Phase 0 run, Phase 1 docs, Phase 2 corpus test
      and fixtures, the planned workflows W-01 to W-07, and the gap
      specs.
    * **Public alpha (candidates):** a frozen Lua API core, prebuilt
      binaries, a benchmark against VisiData, no unexplained replay
      quarantine, and a README for the new positioning.
  * Add a "Post-alpha" heading directly after the "Alpha (S-82)" section.
    Move these open items under it:
    * S-64, S-74 and S-81 parts B and C;
    * S-60;
    * S-68 and S-71;
    * the open S-69 and S-70 items;
    * `disp_scroll_context`;
    * binary size.

#### 9. `docs/specs/README.md` (Modify)

* **Type / Scope**: Spec index.
* **Proposed Changes**:
  * Add one sentence under the naming rule: "From S-82 on, each spec has a
    `Scope:` line (S-82 §4)."
  * Set the S-82 row's status to approved.

#### 10. `docs/index.html` (Modify)

* **Type / Scope**: User guide, hand-written prose only.
* **Proposed Changes**:
  * Replace the whole sentence that contains "vdrs only loads a 1024-row
    window around the cursor" with a sentence that says: a plain CSV or
    TSV of 1 GiB or less loads into memory in the background; other files
    load a 1024-row window around the cursor.
  * Change nothing between the golden or generated markers.

#### 11. `README.md` (Modify)

* **Type / Scope**: Readme.
* **Proposed Changes**: Fix two sentences:
  * In the "Big files" bullet, replace "only the visible window is loaded"
    with "a CSV of 1 GiB or less loads into memory in the background".
  * In "Use", replace "only a 1024-row window is materialized" with the
    same rule as the guide.

  The full rewrite belongs to the public alpha.

#### 12. `AGENTS.md` (Modify)

* **Type / Scope**: Agent instructions. `CLAUDE.md` is a symbolic link to
  this file.
* **Proposed Changes**:
  * Under Commands, add `just bench-big`: a manual run that checks the S-82
    big-file gate.
  * Under Rules, add: "A new spec has a `Scope:` line (S-82). A feature
    joins the daily-driver alpha only if a corpus workflow needs it."

### Phase 2: Corpus test and finance fixtures

#### 13. `src/app/golden.rs` (Modify)

* **Type / Scope**: Test module.
* **Proposed Changes**:
  * Add `fn corpus_errors(root: &Path) -> Vec<String>`. It walks the case
    folders under `root` and returns one message per bad folder. A folder
    is bad if it has a `corpus` file and a `no-export` file, or if its
    `corpus` ID matches another folder's ID. Each message names the folder
    and the reason.
  * Add the test `corpus_cases_export`. It calls `corpus_errors` on
    `tests/golden/` and asserts that the result is empty.
  * Add unit tests that call `corpus_errors` on a temporary folder.

#### 14. `docs/fixtures/finance/` (Create)

* **Type / Scope**: Test data. The pre-commit hooks already skip
  `docs/fixtures/`, so no hook change is needed.
* **Proposed Changes**:
  * `treasury-par-yields.csv`: Treasury daily par yield curve rates for
    2023 and 2024. The columns are `Date` plus the maturities as Treasury
    publishes them.
  * `stocks.csv`: these columns from the OpenML set: date, symbol, open,
    high, low, close and volume. It holds 6 tickers for 2019–2021, so it
    stays under 500 KB. Before committing, the author checks where the
    OpenML set's data came from. The check passes if the OpenML page or
    its upstream names a license that allows redistribution. If the check
    fails, this file is dropped (see Alternative K).
  * `synthetic-prices.sql`: a DuckDB query that writes daily prices for five
    tickers over 750 business days (Monday to Friday, no holidays) from
    2021-01-04. The noise for a ticker on a day is
    `(hash(ticker, day) % 10000 / 10000.0 - 0.5) * 0.0346`, a uniform
    value with a standard deviation of about 1%. One ticker, `INDEX`, is
    the market reference for beta, and its daily return is its noise. The
    other four tickers have betas of 0.5, 1.0, 1.5 and 2.0. Each one's
    daily return is its beta times the `INDEX` return, plus its own noise.
  * `synthetic-prices.csv`: the output of that query.
  * `SOURCE.md`: for each file, its URL (the OpenML dataset ID for
    `stocks.csv`), license, origin, download date, and the command that
    made it, with the DuckDB version.

  Each file stays under 500 KB.

### Phase 3: The corpus

#### 15. The finance workflows (Create)

* **Type / Scope**: The corpus.
* **Proposed Changes**:
  * The corpus is the seven finance workflows below, plus the existing
    `docs-wf-*` cases the author picks before the freeze.
  * The finance workflows:
    * W-01 `docs-wf-returns`: daily return per ticker. The return is
      `delta` of close, divided by the previous close.
    * W-02 `docs-wf-volatility`: rolling standard deviation of returns
      per ticker.
    * W-03 `docs-wf-drawdown`: the running maximum of close per ticker,
      and close divided by it, minus 1.
    * W-04 `docs-wf-var`: the 5th percentile of returns per ticker, and
      over all tickers.
    * W-05 `docs-wf-corr`: a correlation matrix of returns.
    * W-06 `docs-wf-beta`: the covariance of each ticker's returns with
      the `INDEX` returns, divided by the variance of the `INDEX`
      returns.
    * W-07 `docs-wf-yields`: daily changes and rolling volatility per
      Treasury maturity.
  * The commit that freezes the corpus records the date in S-82's "Corpus"
    section.

#### 16. `tests/golden/docs-wf-*/` (Create, or select existing)

* **Type / Scope**: Golden cases.
* **Proposed Changes**: A case gets its `corpus` file when it is written and
  passes. A workflow whose feature is missing stays planned in tasks.md, and
  the feature gets a spec with `Scope: W-NN`.

#### 17. `src/app/golden.rs` (Modify)

* **Type / Scope**: Test module.
* **Proposed Changes**: Add a `cases!` line for each new golden case.
  `golden_cases_are_listed` prints any missing line.

#### 18. `docs/index.html` (Modify)

* **Type / Scope**: User guide.
* **Proposed Changes**: Add a "Finance" group of workflow sections. Each
  section is prose around a `<!-- golden:docs-wf-* -->` block, in the same
  form as the existing `docs-wf-*` sections. `UPDATE_GOLDEN=1` renders the
  blocks.

### Phase 4: Big-file fix (only if any gate item fails)

#### 19. `docs/specs/S-NN-<fix>.md` (Create)

* **Type / Scope**: Spec, with the next free S-NN.
* **Proposed Changes**: The phase 0 numbers choose the fix. The candidates
  are faster type inference, a Parquet or Arrow cache made on first open, or
  a higher in-memory cap. The spec has `Scope: big-file gate` and lists its
  own code changes.

### Verification Plan

* **Lint and fast tests**: `just check-fast` exits 0 after each phase.
* **Corpus test**: `just test corpus` passes, and its unit tests cover:
  * a `corpus` folder with a `no-export` file fails;
  * two `corpus` folders with one ID fail;
  * a folder with no `corpus` file is ignored.
* **Docs**: `rg -in "every feature planned" docs README.md` finds nothing
  outside `docs/specs/S-82*` and the superseded decision 12 in
  `docs/direction.md`.
* **Big-file gate**: `just bench-big` prints the results table. Its exit code
  is 1 if any gate item fails. The table is committed under "Big-file
  results" in S-82.
* **Daily-driver alpha**: the corpus has a freeze date, every planned
  workflow has a corpus case, and the latest results table shows a pass for
  all four gate items.
* **Before each PR**: `just check` exits 0.

--------------------------------------------------------------------------------

*Drafted with EGM*
