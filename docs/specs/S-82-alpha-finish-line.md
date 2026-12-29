# S-82: Alpha finish line, scope and positioning

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-11
* **Scope:** decision

--------------------------------------------------------------------------------

## Overview

This spec replaces the current alpha definition of vdrs with two stages. It also
states what vdrs is for, who it is for, and which work belongs to each stage.

vdrs aims to do the job VisiData does: an interactive terminal tool for tabular
data with VisiData's default keys. It aims to differ from VisiData in three
ways:

1. Big files. A plain, uncompressed CSV of 1 GiB or less loads into memory in
   the background; a bigger file stays a lazy Polars scan. Heavy work runs off
   the UI thread.
2. Extension through a stable Lua API instead of patches to live internals.
3. Explorations that become scripts. `:export` writes the session's query as a
   Polars or DuckDB script that the user can rerun. The author aims to replace
   pandas and notebooks with it for routine analysis.

These are aims. The daily-driver gate measures the first aim only for in-memory
files. The daily-driver alpha replaces VisiData for the author on files up to
1 GiB and on the corpus workflows. It does not cover the author's main file,
about 4 GB. The 1 GiB bound is extrapolated from a 0.7 GB gate file.

The two stages are:

* **Daily-driver alpha.** vdrs replaces VisiData and routine notebook work for
  the author on files up to 1 GiB. Its exit checks are a corpus test (a frozen
  workflow corpus in which every workflow passes) and a manual big-file bench
  run.
* **Public alpha.** Other people can install and try vdrs. Its exit checks
  are in "Public alpha" below.

The primary user is the author, a daily VisiData user. The public alpha targets
terminal users who explore tables before they write a pipeline: VisiData users
who reach its size limits, and Polars or DuckDB users.

## The Problem

The current alpha has no finish line.
[direction.md §9](../research/2026-10-08-original-direction.md#9-decisions-locked-2026-10-08) decision 12
defines alpha as "every feature planned in `docs/` implemented". Specs S-65 to
S-81 arrived in about two weeks. Release, binaries and outside users all wait on
alpha. The items that tasks.md lists under "Later" (S-16, S-21 C, S-36 F) wait
for user evidence that cannot arrive before a release.

The author's routine notebook work, which the daily-driver alpha must replace,
is finance analysis: returns, volatility, drawdown, value at risk, correlation,
beta and Treasury yields. No golden case covers it today.

Four other problems exist:

* **The big-file claim is not measured.**
  S-62 benches 1M rows. That table fits
  under `CSV_MEMORY_BYTES` (1 GiB, `src/sheet/mod.rs`), so every bench number
  measures the in-memory path. A larger CSV stays a *lazy scan*: vdrs reads
  only the rows on screen, and each `F` (frequency table), sort and pivot
  parses the whole file again. No test covers that path, and this spec does
  not add one (see Open Questions).
* **VisiData parity has no ceiling.** The VisiData *replay corpus* runs
  VisiData's own test scripts against vdrs. Each new VisiData command makes more of them pass.
  Parity was useful growth, because the first feature set missed common
  VisiData workflows. But as a goal it keeps alpha open.
* **Recorded decisions disagree with the new direction.**
  [direction.md §7](../research/2026-10-08-original-direction.md#7-explicit-non-goals) rejects the "faster
  VisiData" framing. [§8](../research/2026-10-08-original-direction.md#8-risk-register) makes the VisiData
  comparison a subhead.
* **The README and the guide describe memory use wrongly.** Both say that
  vdrs loads only a window of rows. A plain, uncompressed CSV or TSV of 1 GiB
  or less loads fully into memory in the background.

## Goals

### Daily-driver alpha

1. **Every workflow in the frozen corpus passes.** A corpus case is a *golden
   case*: a folder under `tests/golden/` with keys, an expected screen and an
   expected table. Its folder has a `corpus` file that holds the workflow ID
   (`W-NN`). Workflow cases are named `docs-wf-*` and render into the user
   guide. The harness also runs each case's `:export` script in Polars and
   requires the same table. A `no-export` marker file opts a case out of that
   check. Corpus cases must not have it.
2. **The finance fixtures have redistributable licenses.** The fixtures come
   from three sources:
   * US Treasury daily par yield curve rates (a US government work);
   * six tickers from the OpenML "5-years-historical-stock-quotes" set, if the
     upstream source of its data names a license that allows redistribution;
   * synthetic prices made from DuckDB `hash()`, for multi-ticker and beta
     cases.
3. **The big-file gate passes** on the bench table at 10M rows (a CSV of about
   0.7 GB, in memory) on a 16 GB machine:
   * **G1.** The *first screen*, the first frame drawn before the row count is
     known, appears in under 1 s.
   * **G2.** The background full load (row count, and data in memory) takes
     under 30 s.
   * **G3.** After the load, `F`, sort, pivot and melt each finish in under
     3 s.
   * **G4.** Peak memory stays under 2× the file size.

   The limits above are starting values. After the first recorded run, the
   author sets each limit from the measured numbers and the fix candidates,
   and records it in a dated entry. After that, a limit changes only through
   a dated entry with a reason.
4. **A VisiData command enters scope only through a corpus workflow.**
   VisiData's default keys stay the contract for the commands vdrs has.
5. **One decision record replaces the old alpha rule.** direction.md
   decision 14 points to this spec. Every copy of the old rule changes in one
   commit.

### Public alpha

The public alpha requires four specs (decided 2026-12-13, S-85 and S-86
added 2026-12-14):

* S-16, the rest of the Lua API, with its versioning (shipped 2026-12-28);
* S-64, the leader profile (shipped 2026-12-15);
* S-85, one argument grammar for chart and reshape commands (shipped
  2026-12-15);
* S-86, live previews for these commands (shipped).

It also has four exit checks (decided 2026-12-29):

* a benchmark against VisiData is published (done 2026-12-28);
* the README states the new positioning (done 2026-12-29);
* every line in `tests/vd_replay/quarantine.txt` has a reason;
* the author finishes the audit of the repository, and the Linux release
  archive installs and runs on a clean machine.

When all four pass, the author tags `v0.1.0`. That tag marks the public alpha.

The Lua API freezes at the beta, not at the public alpha (decided 2026-12-28, S-16), so
the guide's "until beta" stays.

### Scope rule

* Before the freeze, the author adds workflows as planned items in tasks.md
  under "Alpha (S-82)".
* The freeze commit happens when each of W-01 to W-07 has a corpus case or was
  dropped with a reason in tasks.md. It records the date in S-82's "Corpus"
  section.
* After the freeze, a new workflow joins the daily-driver alpha only if it
  replaces an existing corpus case. Any other new workflow is post-alpha.
* A feature joins the daily-driver alpha only if a corpus workflow needs it.
  Its spec names that workflow in its `Scope:` line.

## Non-Goals

* **Full VisiData parity.** The replay corpus stays a regression suite.
  Its pass count is no longer a progress target.
* **Files over 1 GiB in the daily-driver alpha.** The gate does not open one.
* **UI responsiveness during a load.** The gate does not measure it.
* **Out-of-core pivot ([S-60](S-60-out-of-core-pivot.md)).** It
  matters only for files bigger than RAM.
* **Committed Yahoo Finance data.** See Alternative I.
* **Growth outside the corpus before the daily-driver alpha.** Shipped
  features stay, and open specs stay open, but neither is part of either alpha
  contract. This covers Postgres, S3, fake data (S-70), charts, mutation
  testing (S-74) and the VisiData-oracle property tests (S-81 part C). S-16
  and S-86 belong to the public alpha. S-64 and S-85 shipped on 2026-12-15.
* **A frozen contract for ex-command strings, action names and session
  files.** These stay unstable until beta.
* **Release targets.** `.github/workflows/release.yml` defines five targets,
  Windows included. The scheduled run passes on all five. A `v*` tag ships
  them all as a prerelease.
* **Lua loaders for binary formats that need C libraries.**

## Critical User Journeys (CUJs)

### CUJ 1: Freeze a workflow into the corpus

* **Given**: The author does a task in VisiData or a notebook that vdrs should
  cover. Its data is a committed fixture under `docs/fixtures/`.
* **When**: The author adds a planned item to tasks.md. Later the author
  writes the `docs-wf-<name>` golden case (keys plus `#` comments), runs
  `UPDATE_GOLDEN=1`, and adds a `corpus` file with the workflow ID.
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
  step twice, each run in its own process, and keeps the faster run. A step's
  timer stops when the driver is idle. The recipe prints wall time and peak
  memory per step, with pass or fail per gate item. The author commits the
  table to S-82 with the date, the commit and the machine.

### CUJ 4: Daily use on a mid-sized file

* **Given**: The daily-driver alpha has shipped.
* **When**: The author opens a CSV of about 0.7 GB, waits for the background
  load, then presses `F` on a column and runs `:pivot`.
* **Then**: The gate limits hold (Goals item 3).

## Technical Plan (Architecture)

This spec adds one test and a set of document changes. The big-file bench
(S-83), the finance fixtures (S-84), the feature-gap specs (§2) and the
big-file fix (§3) each have their own spec.

### 1. The decision record

* S-82 holds the two stages, the exit checks, the scope rule, the positioning,
  the freeze date and the big-file results.
* direction.md decision 14 replaces decision 12. Decision 14 keeps decision
  12's release rule for crates.io: nothing there before the public alpha.
  Prebuilt binaries ship from 2026-12-24. Decision 12's "S-25 coverage targets met" clause is retired. The
  coverage targets stay as test hygiene, not as an alpha gate.
* Decision 14 also replaces the "faster VisiData" non-goal in §7 and the
  subhead rule in §8. It replaces the "core binary ships ~10 [loaders]" line in
  §7, because vdrs ships more readers in core (S-67) and Lua loaders cover the
  rest.
* Every other copy of the old rule changes in the same commit (Phase 1).

### 2. The workflow corpus

* **Mechanism.** The corpus reuses the `docs-wf-*` golden cases. No new
  runner is needed.
* **Membership.** A golden case is in the corpus if its folder has a `corpus`
  file. Its first line is the workflow ID (`W-NN`); git records when it
  joined. Planned workflows are a list in tasks.md under "Alpha (S-82)".
* **The corpus test.** `corpus_errors_*` tests in `src/app/golden.rs` fail if
  a folder with a `corpus` file also has `no-export`, or if two folders share
  an ID. They run in `just check`, not in `just check-fast`.
* **The corpus.** The seven finance workflows W-01 to W-07 (Phase 3 item 8),
  plus the existing `docs-wf-*` cases the author picks. There are 18
  `docs-wf-*` cases today. Four of them (`trend`, `undo`, `categories`, `qq`)
  carry `no-export`, so they can join only after their export works.
* **Finance fixtures.** S-84 defines them.
* **Feature gaps.** Before the gap specs, the author runs W-01 to W-07 by hand
  against the current commands. Each real gap gets a spec with `Scope: W-NN`
  that names the command that fails. Checked on 2026-12-13:
  * no running maximum aggregator (W-03);
  * `:corr` is not exportable (W-05);
  * no `p5` percentile (W-04);
  * no covariance (W-06).

  Rolling standard deviation per group may work through `:addcol-window` plus
  `:derive`; the dry run decides.

### 3. The big-file gate

* **Measurement.** S-83 defines `just bench-big`: one gate step per process,
  time and peak memory per gate item, and a results table.
* **Checking.** The author runs the recipe by hand and commits the table to
  S-82. Nightly CI does not run it.
* **Order.** The first run happens before any other S-82 work. If any gate
  item fails, the fix gets its own spec with `Scope: big-file gate`. The
  daily-driver alpha waits for the fix. A limit changes only through a dated
  entry with a reason (Goals item 3).

### 4. The scope marking

* Every new spec has a `Scope:` line with one of these values: a workflow
  ID (`W-NN`), `big-file gate`, `public alpha`, `post-alpha`, or `decision`
  for decision records such as this one.
* tasks.md has an "Alpha (S-82)" section at the top and a "Post-alpha"
  section.

### 5. The README and the guide

* **Daily-driver alpha.** Fix the memory claims in the README and the guide
  now.
* **Public alpha.** Rewrite the README last, after the benchmark numbers
  exist.

## Open Questions

* **Files over 1 GiB.** When the daily-driver alpha passes, the author times
  one `F` and one sort on the 4 GB file and records the numbers. The
  public-alpha design decides whether that path gets a gate.
* **Status, 2026-12-22.** Both exit checks of the daily-driver alpha pass: the
  corpus cases run in `just check`, and the big-file gate passed on
  2026-12-15. The timing of the 4 GB file is still open. S-16, the
  last required spec of the public alpha, shipped on 2026-12-28.
* **Benchmark harness for the public alpha.** Answered 2026-12-20: vdrs has
  a batch mode, `vdrs -b -S <session> -o <file>` ([prompts](../subsystems/prompts.md)).
  `just bench-vd` times both tools with it ([perf](../subsystems/perf.md)).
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
  market data.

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

### Alternative N: Measure the lazy path once just over the cap, with no gate

* **Pros**: One number for the path the author uses daily.
* **Cons**: With no limit, the number decides nothing.
* **Reason for Rejection**: The Open Question schedules that measurement.

--------------------------------------------------------------------------------

## Risks and Mitigations

* **The gate fails, or its limits are wrong.** Mitigation: the Phase 0
  numbers choose the fix, which gets its own spec. The first run sets the
  limits.
* **A late type change fails the load.** A CSV over 256 MiB infers types from
  its first 100,000 rows (`CSV_INFER_ROWS`, `src/reader/csv.rs`). A different value
  later fails the background load after the first screen. The gate file has
  uniform columns, so it does not show this. Real files can.
* **The bench build is not the release build.** The bench profile has no LTO,
  so release numbers may differ. The bench profile is enough for the
  daily-driver alpha. Mitigation: record the profile with each results table,
  and run the gate on the release profile before the public alpha.
* **The upstream license check for the OpenML set fails.** Mitigation: the
  stock workflows use Treasury data and synthetic prices, and the drawdown and
  VaR cases accept synthetic-only data.
* **DuckDB `hash()` changes across versions.** Mitigation: `SOURCE.md`
  records the version, and the committed CSV, not the query, is the fixture.
* **Security.** S-82 adds no input path, network call or privilege. The new
  code is a test. Release signing and supply-chain review belong to the
  public-alpha design.

## Non-Functional Requirements

* **Performance**: the big-file gate (Goals item 3).
* **Disk**: the generated CSV takes about 0.7 GB under
  `~/.cache/vdrs/bench-big`. Each finance fixture stays under 500 KB.
* **Licensing**: every committed fixture has a `SOURCE.md` entry with its URL,
  license and origin. Data with no stated license is not committed.

--------------------------------------------------------------------------------

## Corpus

Corpus cases: the `tests/golden/*` folders that have a `corpus` file.

Freeze: 2026-12-16. Each of W-01 to W-07 has a corpus case; none was dropped.

| ID | Case | Features it needed |
|---|---|---|
| W-01 | `docs-wf-returns` | none |
| W-02 | `docs-wf-volatility` | rolling aggregators in `:addcol-aggregate` (S-90, S-94) |
| W-03 | `docs-wf-drawdown` | none |
| W-04 | `docs-wf-var` | `p5` percentile |
| W-05 | `docs-wf-corr` | `:corr` export (S-92) |
| W-06 | `docs-wf-beta` | none: `:sql` with `COVAR_SAMP` and `VAR_SAMP` |
| W-07 | `docs-wf-yields` | column steps on derived sheets (S-91) |

The author still reviews the features that these workflows added.

## Big-file results

### 2026-12-19: search steps join G3

The gate had no search step, so `g/` peaked at 2.4 GB of heap unseen. The
author added two G3 steps; `scripts/bench_big.py` holds their limits.

| Step | Limit | Measured | Reason |
|---|---|---|---|
| `search` (`/zzz` on `name`) | 2 s | 0.20 s | The G3 limit. |
| `search_all` (`g/zzz`) | 10 s | 7.35 s | `g/` reads all 7 columns as text, the datetime column at about 1.2 s. The preview scans once for `z`, then for `zzz`. |

Before the fixes of the same day: `search` 3.3 s and 2.0 GB of heap (the
value completion counted 10M distinct names), `search_all` 12.0 s and,
before `search_hits` streamed, 2.4 GB.

### 2026-12-19: the limits are set

The author set each limit from the run after S-89 (2026-12-15, `403e3ef`).
`scripts/bench_big.py` holds them.

| Gate | Limit | Was | Measured | Reason |
|---|---|---|---|---|
| G1 | 1 s | 1 s | 0.58 s | A user notices a wait over 1 s; the limit is that threshold. |
| G2 | 20 s | 30 s | 13.52 s | A slowdown of about 50% fails the gate. |
| G3 | 2 s | 3 s | 0.82 s (pivot) | The margin allows for timing noise on a laptop. |
| G4 | 2× the file size | 2× | 994 MiB of 1220 MiB | The margin is already small: the run after S-88 failed it. |

The limits are fixed numbers for the machine of the recorded runs (Intel
i5-8350U, 15 GiB RAM). A run on another machine records its own entry.

### 2026-12-15, after S-89: the gate passes

`just bench-big` at `403e3ef`, clean tree. Same machine, profile and G4
measure as the run after S-88. Each row is the faster of two runs.

| Gate | Step | Time | Limit | Heap peak | Total peak | Result |
|---|---|---|---|---|---|---|
| G1 | first_screen | 0.58 s | 1 s | 56 MiB | 126 MiB | pass |
| G2 | load | 13.52 s | 30 s | 722 MiB | 1364 MiB | pass |
| G3 | freq | 0.28 s | 3 s | 719 MiB | 1345 MiB | pass |
| G3 | sort | 0.14 s | 3 s | 785 MiB | 1368 MiB | pass |
| G3 | pivot | 0.82 s | 3 s | 994 MiB | 1359 MiB | pass |
| G3 | melt | 0.64 s | 3 s | 889 MiB | 1379 MiB | pass |
| G4 | highest heap peak (pivot) | – | 1220 MiB | 994 MiB | – | pass |

G1 to G4 pass at their starting limits. The author sets each limit from these
numbers in a dated entry (Goals item 3).

### 2026-12-15, after S-88

`just bench-big` at `d2d8ab7` (the run header shows `-dirty` for uncommitted
doc edits only). Same machine and profile as the first run. G4 now compares
the heap peak (`RssAnon`), not the total peak, which also counts the
memory-mapped CSV (S-88). Each row is the faster of two runs.

| Gate | Step | Time | Limit | Heap peak | Total peak | Result |
|---|---|---|---|---|---|---|
| G1 | first_screen | 0.59 s | 1 s | 53 MiB | 122 MiB | pass |
| G2 | load | 13.59 s | 30 s | 719 MiB | 1363 MiB | pass |
| G3 | freq | 0.27 s | 3 s | 737 MiB | 1357 MiB | pass |
| G3 | sort | 0.14 s | 3 s | 796 MiB | 1378 MiB | pass |
| G3 | pivot | 1.06 s | 3 s | 1276 MiB | 1347 MiB | pass |
| G3 | melt | 0.67 s | 3 s | 890 MiB | 1381 MiB | pass |
| G4 | highest heap peak (pivot) | – | 1220 MiB | 1276 MiB | – | fail |

* `:melt` went from 3672 MiB and 1.88 s to 890 MiB and 0.67 s.
* G4 fails on `:pivot` by 56 MiB: a heap spike of about 560 MiB for about
  0.3 s. The next step profiles it. The limit stays at 2×.

### 2026-12-15, first run

`just bench-big` at `a318cd6`. The code that ran is the same as that commit;
the run header shows `c9c13be-dirty`. Intel i5-8350U (4 cores, 8 threads),
15 GiB RAM, 610 MiB CSV, bench profile (release, `lto = false`,
`codegen-units = 16`). Each row is the faster of two runs.

| Gate | Step | Time | Limit | Peak memory | Result |
|---|---|---|---|---|---|
| G1 | first_screen | 0.59 s | 1 s | 207 MiB | pass |
| G2 | load | 14.59 s | 30 s | 1353 MiB | pass |
| G3 | freq | 0.42 s | 3 s | 1366 MiB | pass |
| G3 | sort | 0.14 s | 3 s | 1372 MiB | pass |
| G3 | pivot | 0.86 s | 3 s | 1370 MiB | pass |
| G3 | melt | 1.88 s | 3 s | 3672 MiB | pass |
| G4 | highest peak (melt) | – | 1220 MiB | 3672 MiB | fail |

G1 to G3 pass. G4 fails twice:

* The load alone peaks at 1353 MiB, 2.2× the file size.
* `:melt` peaks at 3672 MiB, 6.0× the file size. Its result has 20M rows.

The limits stay at their starting values until the author decides on the
G4 failure: a fix spec with `Scope: big-file gate`, a new limit through a
dated entry, or both.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

The work lands in five phases. Each phase is one or more commits on its own
branch, except that all Phase 1 rule edits land in one commit. Phase 0 runs
first, because its result decides whether phase 4 runs.

### Phase 0: Big-file measurement

#### 1. `docs/specs/S-83-big-file-bench.md` (Create)

* **Type / Scope**: Spec, `Scope: big-file gate`.
* **Proposed Changes**: S-83 designs `just bench-big` and must meet these
  requirements:
  * `bench-big` writes its own 10M-row bench CSV into
    `~/.cache/vdrs/bench-big` and reuses it. It does not change `bench-data`.
  * A bench target runs one gate step per process: `first_screen`, `load`,
    `freq`, `sort`, `pivot` and `melt`, with the keys of the S-62 benches
    `freq_cat`, `sort_float`, `pivot_cat_by_grp` and `melt_two_cols`.
  * Helpers shared with `benches/app.rs` take the data path as a `&Path`.
  * `Driver` gets a read-only `in_memory() -> bool` that reads the source
    sheet's `memory_base`. Every step except `first_screen` asserts it after
    the open and before the timed key. A step whose load did not land fails,
    and the bench prints the reason.
  * A script runs each step twice and keeps the faster run. It reports time
    and peak memory per gate item (G1–G4), with pass or fail, in one Markdown
    table. A header line gives the date, commit, CPU, RAM, file size and build
    profile.
  * S-83 updates `docs/subsystems/perf.md` and the `AGENTS.md` command list.

### Phase 1: The decision record (one commit for all rule edits)

#### 2. `docs/specs/S-82-alpha-finish-line.md` (Modify)

* **Type / Scope**: This spec.
* **Proposed Changes**: Set `Status: Approved`. The "Corpus" and "Big-file
  results" sections already exist.

#### 3. `docs/direction.md` (Modify)

* **Type / Scope**: Direction document.
* **Proposed Changes**:
  * Replace decision 12 with decision 14: the two stages, the release rule
    (no crates.io before the public alpha), and a link
    to S-82.
  * Delete the "Being a 'faster VisiData'" and "Core binary ships ~10" lines
    from §7, and the subhead rule from §8.
  * Point §6 "Proposed phase order" to tasks.md.

#### 4. `docs/tasks.md` (Modify)

* **Type / Scope**: Punchlist.
* **Proposed Changes**:
  * Rename `## Alpha` to `## Alpha (S-82)`. Give it two parts:
    * **Daily-driver:** the Phase 0 run, the Phase 1 docs, the corpus test,
      S-84, the planned workflows W-01 to W-07, and the gap specs.
    * **Public alpha:** S-16 and S-86 (required; S-64 and S-85 shipped
      2026-12-15); a
      benchmark against VisiData, no unexplained replay quarantine, and a
      README for the new positioning (candidates).
  * Rename `## Later` to `## Post-alpha`. Move the S-60, S-68, S-69, S-70,
    S-71, S-74 and S-81 rows and the binary-size row there.

#### 5. `docs/specs/README.md` (Modify)

* **Type / Scope**: Spec index.
* **Proposed Changes**:
  * Add one sentence under the naming rule: "From S-82 on, each spec has a
    `Scope:` line (S-82 §4)."
  * Set the S-82 row's status to approved.

#### 6. `docs/index.html` and `README.md` (Modify)

* **Type / Scope**: User guide (hand-written prose only) and readme.
* **Proposed Changes**:
  * Guide: replace the whole sentence that contains "vdrs only loads a
    1024-row window around the cursor" with: a plain, uncompressed CSV or TSV
    of 1 GiB or less loads into memory in the background; other files load a
    1024-row window around the cursor. Change nothing between the golden or
    generated markers.
  * README: in the "Big files" bullet, replace "only the visible window is
    loaded" with the same rule. In "Use", replace "only a 1024-row window is
    materialized" with the same rule. The full rewrite belongs to the public
    alpha.

#### 7. `AGENTS.md` (Modify)

* **Type / Scope**: Agent instructions. `CLAUDE.md` is a symbolic link to
  this file.
* **Proposed Changes**: Under Rules, add: "A new spec has a `Scope:` line
  (S-82). A feature joins the daily-driver alpha only if a corpus workflow
  needs it."

### Phase 2: Corpus test and finance fixtures

#### 8. `src/app/golden.rs` (Modify)

* **Type / Scope**: Test module.
* **Proposed Changes**:
  * Add `fn corpus_errors(root: &Path) -> Vec<String>`. It reuses `ROOT` and
    the folder walk of `golden_cases_are_listed`. It returns one message per
    bad folder, naming the folder and the reason. A folder is bad if:
    * it has a `corpus` file and a `no-export` file;
    * its `corpus` file is empty, or its first line is not `W-NN`;
    * it has a `corpus` file and its name does not start with `docs-wf-`;
    * its ID matches another folder's ID (the message names both folders).
  * Add the test `corpus_errors_none_in_golden`. It calls `corpus_errors` on
    `tests/golden/` and asserts that the result is empty.
  * Add unit tests `corpus_errors_*` that call `corpus_errors` on a temporary
    folder, one per rule.
  * Add `corpus` to the marker list in the module doc and in
    `docs/subsystems/testing.md`.

#### 9. `docs/specs/S-84-finance-fixtures.md` (Create)

* **Type / Scope**: Spec, `Scope: W-01…W-07`.
* **Proposed Changes**: S-84 designs the finance fixtures and must meet these
  requirements:
  * The files live at the top level of `docs/fixtures/`, because the pty
    golden test names a sheet by its full path.
  * Each workflow W-01 to W-07 names its fixture, columns, keys and rolling
    window.
  * The OpenML set is used only if the upstream source of its data names a
    license that allows redistribution. An unknown upstream fails the check.
  * Synthetic prices use DuckDB `hash()`, as `just bench-data` does, because
    seeded `random()` output changes across DuckDB versions. `SOURCE.md`
    records the DuckDB version.
  * Each file stays under 500 KB and has a `SOURCE.md` entry with its URL,
    license, origin and the command that made it.

### Phase 3: The corpus

#### 10. The finance workflows (Create)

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
  * A case gets its `corpus` file when it is written and passes. A workflow
    whose feature is missing stays planned in tasks.md, and the feature gets
    a spec with `Scope: W-NN`.
  * Each new golden case gets a `cases!` line in `src/app/golden.rs`, in
    sorted order. `golden_cases_are_listed` prints any missing line.
  * The commit that freezes the corpus records the date in S-82's "Corpus"
    section.

#### 11. `docs/index.html` (Modify)

* **Type / Scope**: User guide.
* **Proposed Changes**: Add a "Finance" `<h3>` group under
  `<h2 id="workflows">`. Each workflow section is prose around a
  `<!-- golden:docs-wf-* -->` block, in the same form as the existing
  `docs-wf-*` sections. `UPDATE_GOLDEN=1` renders the blocks.

### Phase 4: Big-file fix (only if any gate item fails)

#### 12. `docs/specs/S-NN-<fix>.md` (Create)

* **Type / Scope**: Spec, with the next free S-NN.
* **Proposed Changes**: The phase 0 numbers choose the fix. The candidates
  are faster type inference, lower peak memory, a Parquet or Arrow cache made
  on first open, or a higher in-memory cap. The spec has
  `Scope: big-file gate` and lists its own code changes.

### Verification Plan

* **Lint and fast tests**: `just check-fast` exits 0 after each phase.
* **Corpus test**: `just test corpus_errors` passes, and its unit tests cover
  each rule in item 8 plus a folder with no `corpus` file, which is ignored.
* **Docs**: `rg -in 'alpha is finished|every (feature planned|planned feature)'
  docs README.md` finds nothing outside S-82.
* **Big-file gate**: S-83's verification plan.
* **Daily-driver alpha**: the corpus has a freeze date, every planned
  workflow has a corpus case or a recorded drop, and the latest results table
  shows a pass for G1–G4.
* **Before each PR**: `just check` exits 0.

--------------------------------------------------------------------------------

*Drafted with EGM*
