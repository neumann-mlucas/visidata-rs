# S-93: Out-of-core inventory

* **Author:** neumann-mlucas
* **Status:** Partly shipped: §3 for `W`, §4 and §5. The rest is proposed
* **Date:** 2026-12-16
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec lists each place where vdrs reads a whole table into memory, or
does slow work on the UI thread. It ranks the items and proposes a fix for
each. Each fix ships as its own commit or spec. S-60 (out-of-core pivot)
stays a separate spec.

## The Problem

* S-82 limits the daily-driver alpha to files up to 1 GiB. The author's main
  file is about 4 GB. S-82 Open Questions schedules one `F` and one sort on
  it after the alpha.
* No corpus workflow (W-01 to W-07) reads a file over 1 GiB. The corpus
  cannot rank these items. This spec ranks them by the 4 GB file instead.
* A CSV over `CSV_MEMORY_BYTES` (1 GiB) stays a lazy scan. Scroll and the row
  count stream. Each sort, `F` and pivot parses the whole CSV again.
* Some code collects a plan on the in-memory engine. On a lazy scan, that
  engine reads every needed column into memory first.
* A newer Rust `polars` with disk spill (S-60) fixes only the Polars engine
  limits. It does not change the code that collects a plan itself.

## Inventory

Rank 1 hurts the 4 GB file most. "Inherent" says whether the operation must
hold all its input in memory.

| Rank | Item | Code | Inherent | Fix |
|---|---|---|---|---|
| 1 | A CSV over 1 GiB parses the whole file per sort, `F` and pivot | `Sheet::memory_plan`, `scan_csv` | No | Columnar cache (§1) |
| 2 | The 1 GiB cap does not read free memory | `CSV_MEMORY_BYTES` | No | Cap from `MemAvailable` (§2) |
| 3 | `W` collects its group-by on the in-memory engine | `pivot_current_from`, `pivot_aggs` | No | `collect_streaming` (§3) |
| 4 | `I` (describe) collects its aggregates on the in-memory engine | `describe_with` | Partly: `median`, `mode`, `distinct` need each value | `collect_streaming` (§3) |
| 5 | `"` collects the whole parent, then filters | `dup_selected_from`, `rows_from` | No: only the result is a copy | Filter before the collect (§4) |
| 6 | The first edit of a derived sheet collects it on the UI thread | `make_editable` | Yes for edits that name rows | S-91, then a job (§5) |
| 7 | `:pivot` collects its needed columns | `pivot_from` | No: only the `on` values and the result | S-60 |
| 8 | The Lua pivot builds a value list per cell | `lua_pivot` | Yes: Lua reduces whole lists | None (§6) |
| 9 | Postgres reads a whole table | `pg::open_table` | No | Tempfile scan (§7) |
| 10 | SQLite reads a whole table | `open_sqlite_table` | No | Tempfile scan (§7) |
| 11 | A JSON array file reads whole | `reader::scan`, `SourceKind::Json` | No | JSONL tempfile (§8) |
| 12 | UI-thread work | see §9 | No | Jobs (§9) |

Out of scope: xlsx, fixed, usv, lsv, yaml, toml and HTML read whole. Files in
these formats are small, so they stay as they are.

## Design

### 1. Columnar cache for a CSV over the cap

* If a plain CSV or TSV is over the cap, a background job writes it to a
  Parquet tempfile with the streaming engine (`sink_parquet`).
* When the job ends, the source plan scans the Parquet file. Sorts, `F` and
  pivots then read only their columns.
* Until the job ends, the sheet uses the lazy CSV scan, as now.
* The cache follows the `src/duckdb.rs` pattern: a `NamedTempFile` held by
  the source.
* Open question: the disk cost and the write time on the 4 GB file. Measure
  both before this ships.

### 2. Cap from free memory

* The cap is the smaller of 1 GiB and a share of `MemAvailable` in
  `/proc/meminfo`. The G4 limit (heap peak at most 2× the file) sets the
  share: the file size must be at most half of `MemAvailable`.
* On a platform without `/proc/meminfo`, the cap stays 1 GiB.
* Open question: raise the 1 GiB bound on a machine with free memory.

### 3. Streaming collects for `W` and `I`

* `pivot_current_from` and `pivot_aggs` collect their group-by with
  `collect_streaming`. The result is small, so the pivot after it stays
  eager.
* `describe_with` collects its aggregate row with `collect_streaming`.
* `W` and `"` (§4) ship in branch `fix/streaming-w-dup`.
* Float sums: on 3M rows, a `W` sum changes between runs by a few ULPs
  (about 1e-8 on 3.7e5). The in-memory engine on master drifts by the same
  amount, so the streaming engine does not make it worse.
* `I` already runs in a background job. Only its engine changes.

### 4. `"` filters before the collect

* `dup_selected_from` filters the parent plan by the selected row ids
  (`is_in`), then collects with `collect_streaming`.
* The result stays a copy (VisiData semantics). Memory falls from the whole
  parent to the selected rows.

### 5. First edit of a derived sheet

* S-91 removes the copy for edits that name no rows.
* An edit that names rows still copies. The copy must run in a background
  job, so the UI does not freeze.
* `Action::edits_rows` names the edits that copy. Any other edit copies
  inline, as before. Edits from the Lua API copy inline.
* The job follows the S-33 `scan_edit` pattern. The job collects the copy
  on the in-memory engine, so the row order stays the same.
* While the job runs, the status line shows `copy rows`. The app queues
  each action, except `<C-c>`, `g<C-c>` and force quit.
* When the job ends, the UI thread installs the copy and replays the queue.
* If the sheet changed while the job ran, the UI thread drops the copy.
  The replayed edit then starts a new copy job.
* If the job fails, a toast names the error and the count of dropped
  actions. If `<C-c>` cancels the job, the app drops the queue.
* Shipped in branch `fix/streaming-w-dup`.

### 6. Pivot engines

* One primitive, `sheet::pivot_df`, does every pivot on a `DataFrame`.
* Three callers build that frame in three ways: `:pivot`, `W` and the Lua
  pivot. S-87 plans one engine for all three.
* The Lua pivot keeps its value lists. A Lua aggregator gets the whole list
  of a cell, so the input must be in memory. A fold API (one value per call)
  would remove that, but it changes the Lua API (S-16).

### 7. Postgres and SQLite through a tempfile

* Postgres: `COPY … TO STDOUT` streams into a CSV tempfile, then
  `scan_csv` reads it. The download still reads the whole table, but memory
  stays bounded. `max_rows` becomes a `LIMIT` in the `COPY` query.
* SQLite: rows go to a Parquet tempfile in batches, then
  `scan_parquet` reads it.
* Rejected: a Polars `AnonymousScan`. The 0.55 streaming engine does not
  lower it (`todo!("unimplemented: AnonymousScan")`, `polars-stream`
  `lower_ir.rs`), and `AnonymousScanArgs` has no offset.

### 8. JSON arrays through a JSONL tempfile

* A `serde_json` sequence visitor reads one array element at a time and
  writes it as one JSONL line. `LazyJsonLineReader` then scans the tempfile.
* The ponytail comment in `reader::scan` proposes the same fix.

### 9. UI-thread work

Rule: each job kind keeps at most one job per sheet. A new job of that kind
aborts the old one, as `spawn_materialize_for` does. Work that fires on each
key press (selection stats) waits for a short pause before it starts.

Each item moves into a background job, or reads a bounded sample:

* `check_edit` (`src/sheet/validate.rs`): `:s` on every row scans the column.
* The `decimal` type reads the column for its scale (`src/sheet/columns.rs`).
* A rebuild of a sheet with added rows sorts every row (`src/sheet/tail.rs`).
* The notes file is read on first draw (`src/app/render.rs`).

## Non-Goals

* Disk spill for pivot, `F` and join. S-60 owns it.
* A DuckDB backend.
* Lazy readers for xlsx and the text formats.

## Verification Plan

* `just bench-big` gets a second table of 20M rows (about 1.4 GB), over the
  cap. Steps `first_screen`, `freq` and `sort` run on it before and after §1.
  The results go in a dated entry here.
* §2: a unit test with a fake `MemAvailable` checks the cap.
* §3 and §4: the heap peak of `W`, `I` and `"` on the 20M-row table falls.
  The goldens for `W` and `I` pass unchanged.
* §5: a `Harness` test deletes a row of a melt larger than its window. The rows match
  the inline copy, and undo restores the melt.
* §7 and §8: the reader tests open each format as before. The
  `just test-servers` run covers Postgres.
* `just check-fast` exits 0.

## Alternatives Considered

### Alternative A: Wait for S-60

* **Pros**: No work now.
* **Cons**: S-60 fixes only the Polars engine limits. Items 1 to 6 and 9 to
  12 stay.
* **Reason for Rejection**: Most items are in vdrs code, not in Polars.

### Alternative B: Raise the 1 GiB cap to 4 GiB

* **Pros**: One constant.
* **Cons**: The 4 GB file then needs about 8 GiB of heap (G4 ratio). A
  smaller machine fails the load.
* **Reason for Rejection**: §2 adapts to the machine instead.

## Open Questions

* §1: Is the cache worth its complexity? Time one `F` and one sort on the
  4 GB file first (S-82 Open Questions). Build the cache only if they are
  too slow.
* §1: Parquet or Arrow IPC for the cache? IPC writes faster; Parquet is
  smaller on disk.
* §1: Should the cache stay between runs, keyed by path, size and mtime?
