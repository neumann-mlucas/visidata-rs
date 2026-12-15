# S-88: Big-file memory and the bench profiles

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-15
* **Scope:** big-file gate

--------------------------------------------------------------------------------

## Overview

The first big-file gate run (S-82, 2026-12-15) passed G1 to G3 and failed
G4. This spec fixes the causes that the investigation found, and it changes
the bench so that the next runs show where time and memory go.

## The Problem

The investigation sampled `RssAnon` (heap) and `RssFile` (file-backed pages)
from `/proc/<pid>/status` every 50 ms, on the 10M-row CSV (610 MiB).

* **G4 measures the wrong memory.** `ru_maxrss` adds file-backed pages to the
  heap. The CSV is memory-mapped while it is read, so up to 841 MiB of file
  pages count as memory. The kernel can drop those pages at any time. The
  load peaks at 1353 MiB in total, but its heap peaks at 705 MiB (1.16× the
  file).
* **The source CSV is read twice.** The row count reads the whole file
  (about 3.6 s). Then the load into memory reads it again.
* **The row count runs on the in-memory engine.** `spawn_count_if_stale`
  (`src/app/jobs.rs`) calls `plan.collect()`. For a derived sheet, that
  builds every row before it counts them. On `:melt`, the streaming engine
  brought the heap peak from 3509 MiB to 2478 MiB.
* **The melt plan sorts.** `Sheet::unpivot` (`src/sheet/reshape.rs`) melts
  column by column, then sorts by source row for VisiData's row order. The
  row index that the window adds after the sort makes Polars build the whole
  sorted result before it takes 1024 rows. In Python Polars 2.1, that row
  index costs 1125 MiB on the 20M-row melt. Without the sort, it costs 29 MiB.
* **No profile.** The bench records one time and one peak per step. It does
  not show where either goes.

perf.md records that a streaming row count "made no change". That test
measured time on a file scan, not memory on a derived sheet.

## Goals

1. G4 measures the peak heap (`RssAnon`) of each step. G4 passes on the
   10M-row CSV at the 2× starting limit.
2. The source CSV is read once when it loads into memory.
3. The `:melt` step stays under 1.5× the file size in heap, and under 3 s
   (G3).
4. Every `just bench-big` run writes a memory timeline per step.
5. `just profile-big <step>` records a CPU profile of one step.

## Non-Goals

* A heap profile by call stack. `heaptrack` can give it, but it is not
  installed. If the timelines cannot explain a peak, a later change adds a
  `heaptrack` recipe.
* jemalloc and its sampling heap profiler. It changes the allocator that
  vdrs ships with.
* Files over 1 GiB (S-82 Open Questions).

## Design

### 1. Row count on the streaming engine

* `spawn_count_if_stale` collects with `sheet::collect_streaming`.
* perf.md replaces the "made no change" note with the memory result.

### 2. One read of the source CSV

* If `memory_plan` is `Some`, the row count waits for the load into memory.
  The count is the height of the loaded frame.
* The first screen shows the row count as unknown until the load lands, as it
  does now while the count runs.
* If the load fails, the count runs as before.

### 3. Melt without a sort

* `Sheet::unpivot` builds `Variable` as a literal list of the melted column
  names and `Value` as `concat_list` of the melted columns. It explodes both,
  then drops the null values. The explode keeps row-major order, which is
  VisiData's order, so the plan has no sort and no `MELT_ROW` column.
* The melt's count plan is the sum of the non-null counts of the melted
  columns over the parent's view. It builds no text. A filter on the melted
  sheet uses the plan count.
* `:export` writes the same plan for Polars and DuckDB. The golden cases that
  melt prove the same rows in the same order.
* Python Polars 2.1, 20M melted rows: same first rows, window with row index
  +29 MiB, plan count 3.15 s. The non-null count avoids that time.

### 4. Bench memory timeline (amends S-83)

* `scripts/bench_big.py` samples `/proc/<pid>/status` of each run every
  20 ms: `VmRSS`, `RssAnon` and `RssFile`.
* G4 compares the highest `RssAnon` peak with 2× the file size. The table
  shows both the heap peak and the total peak.
* The runner writes each step's timeline of its faster run to
  `$VDRS_BENCH_BIG/runs/<date>-<commit>/<step>.csv` (columns `ms`, `vm_rss`,
  `rss_anon`, `rss_file`, in MiB).
* A 20 ms sample can miss a shorter peak. `ru_maxrss` stays in the table as
  the total peak, so a missed heap peak still shows there.

### 5. `just profile-big <step>`

* The recipe runs one step of `big` under `samply record` on the 10M-row CSV.
  `samply` is a sampling profiler.
* It runs outside the timed runs, so the gate numbers do not include the
  profiler's cost.
* If `samply` is missing, the recipe prints the install command, as
  `just profile` does.

## Verification Plan

* §1–3: `just check-fast` exits 0. The melt golden and scenario cases pass
  unchanged. A new scenario test checks the melt count on a column with nulls.
* §1–3: `just bench-big` on the 10M-row CSV passes G4, and `melt` passes G3.
  The author records the table in S-82 with the date.
* §4: the run folder has six timeline files.
* §5: `just profile-big melt` opens a profile in the samply viewer.

## Alternatives Considered

### Alternative A: Raise the G4 limit

* **Pros**: No code change.
* **Cons**: The failure comes from file pages and from waste that can be
  removed.
* **Reason for Rejection**: A higher limit hides both.

### Alternative B: Keep the sort, number rows before it

* **Pros**: A smaller change to the melt plan.
* **Cons**: The row id must be the melted row's position. A row index before
  the sort numbers the source rows, not the melted rows.
* **Reason for Rejection**: It gives wrong row ids.

### Alternative C: CPU profile in every run

* **Pros**: A profile is always there.
* **Cons**: The sampler costs time in the timed runs, and each profile is
  large.
* **Reason for Rejection**: The gate numbers must not include the profiler.
