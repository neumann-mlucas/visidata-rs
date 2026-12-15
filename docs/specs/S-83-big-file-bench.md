# S-83: Big-file bench

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-15
* **Scope:** big-file gate

--------------------------------------------------------------------------------

## Overview

`just bench-big` measures the big-file gate of
[S-82](S-82-alpha-finish-line.md) (Goals item 3, G1 to G4) on a 10M-row CSV
of about 0.7 GB. It prints one Markdown table that the author commits to
S-82's "Big-file results" section.

## Goals

1. One command writes the data, builds the bench, runs every gate step and
   prints the table.
2. Each gate step runs in its own process, so the peak memory of a step is the
   peak of its process.
3. A step that measures the in-memory path fails if the load into memory did
   not land, and it prints the reason.
4. The S-62 benches and this bench share their open and prompt helpers.

## Non-Goals

* A CI run. S-82 Alternative H rejects it.
* A lazy-scan step above `CSV_MEMORY_BYTES`. S-82 Open Questions schedules it.
* Criterion statistics. Two runs per step and the faster one are enough for a
  gate with limits in seconds.
* A Parquet case. The gate covers the CSV path only.

## Design

### Data

* `just bench-big` writes `$VDRS_BENCH_BIG/bench.csv` (default
  `~/.cache/vdrs/bench-big`). It uses the `just bench-data` query with
  `range(1, 10000001)`, so the columns are the same as the S-62 `bench` table.
* The recipe skips the file if it exists. `just bench-data` does not change.

### Bench target `benches/big.rs`

* A plain binary (`harness = false`, `required-features = ["bench"]`), not
  criterion.
* Usage: `big <step> <csv>`. It runs one step and prints the time of the step
  in milliseconds as the last line of stdout.
* Steps. The keys are the keys of the S-62 benches.

| Step | Gate | Untimed setup | Timed part |
|---|---|---|---|
| `first_screen` | G1 | none | `Driver::open_first_frame` |
| `load` | G2 | none | `Driver::open` (open until idle) |
| `freq` | G3 | open, `l l l` | `F` (`freq_cat`) |
| `sort` | G3 | open, `l l l l` | `[` (`sort_float`) |
| `pivot` | G3 | open, type `:pivot cat grp amt sum` | Enter (`pivot_cat_by_grp`) |
| `melt` | G3 | open, type `:melt amt,grp -- id` | Enter (`melt_two_cols`) |

* Every step except `first_screen` calls `Driver::in_memory` after the open
  and before the timed part. If it returns an error, the step panics with that
  error.
* A timer stops when the driver is idle: every background job landed.

### `Driver` changes (`src/app/driver.rs`)

* `open_first_frame(path, width, height)`: open `path` and return when the
  first window is drawn. The row count and the load into memory may still
  run. G1 times this.
* `in_memory(&self) -> Result<()>`: `Ok` if the source sheet (the bottom of
  the stack) has a `memory_base`. Otherwise the error says why: the sheet has
  no memory plan (not a plain CSV or TSV of 1 GiB or less), or the load
  failed, with the last toast.

### Shared helpers `benches/common/mod.rs`

* `open(rt, path: &Path, setup) -> Driver`, `prompt(rt, driver, line)` (type
  an ex line without Enter) and `timed(rt, driver, keys) -> Duration`.
* `benches/app.rs` keeps its `table(name, format)` and calls these helpers.
* The folder form keeps Cargo from finding the file as a bench target.

### Runner `scripts/bench_big.py`

* Usage: `bench_big.py EXE CSV`.
* It runs each step twice, each run in its own process, and keeps the faster
  run. It reads the peak resident memory of the run from `os.wait4`.
* It prints a header line and one Markdown table:
  * header: date, commit, CPU, RAM, file size, build profile;
  * one row per step: gate item, time, limit, peak memory, pass or fail;
  * one G4 row: the highest peak of all steps against 2× the file size.
* The limits are constants in the script. A limit changes only through a dated
  entry in S-82 (S-82 Goals item 3).
* It exits 1 if a step fails or a gate item fails, after it prints the table.

## Verification Plan

* `just lint` builds `benches/big.rs` with `--features bench`.
* `just check-fast` exits 0.
* `just bench-smoke` still runs only `app` and `core`.
* A run of `just bench-big` prints the table with six step rows and one G4
  row.
* A run on a file above 1 GiB fails each in-memory step with the
  `in_memory` reason (checked by hand once).

## Alternatives Considered

### Alternative A: Criterion with a 10M-row group in `benches/app.rs`

* **Pros**: One bench target and criterion statistics.
* **Cons**: Criterion runs all iterations in one process, so the peak memory
  of one step is not measured. Ten samples of a 30 s load take 5 minutes per
  step.
* **Reason for Rejection**: G4 needs a peak per process.

### Alternative B: Time the vdrs binary in a pty

* **Pros**: Measures the shipped binary.
* **Cons**: The time until a screen is idle is not visible from outside the
  process.
* **Reason for Rejection**: The `Driver` already knows when the app is idle.
