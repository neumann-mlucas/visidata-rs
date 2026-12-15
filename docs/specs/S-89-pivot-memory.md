# S-89: Pivot memory

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-15
* **Scope:** big-file gate

--------------------------------------------------------------------------------

## Overview

`:pivot` fails G4 of the big-file gate (S-82) by 56 MiB: its heap peaks at
1276 MiB on the 10M-row CSV of 610 MiB. This spec makes `:pivot` hash its
text `index` columns as categoricals.

## The Problem

`Sheet::pivot_from` (`src/sheet/reshape.rs`) collects the `index`, `on` and
`values` columns of every row. Then `pivot_df` runs an eager Polars pivot. On
the 10M-row CSV, the heap rises by about 540 MiB for about 0.3 s. The cost is
in the pivot itself:

| Form (vdrs, 10M rows) | Heap peak | Result |
|---|---|---|
| eager pivot, as now | 1276 MiB | |
| collect on the streaming engine, then pivot | 1280 MiB | no change |
| plain aggregate, no `when(len() > 0)` | 1260 MiB | a missing pair reads 0 |
| group-by on the in-memory engine, then pivot | 1520 MiB | worse |
| group-by on the streaming engine, then pivot | about 850 MiB (Python) | sums change between runs |
| text `index` columns as categoricals | 986–1008 MiB | same table |

The streaming group-by adds floats in an order that changes from run to run:
`docs-wf-join` failed 2 of 6 identical runs. A table that changes when the
user opens the same file again is worse than the memory it saves.

## Goals

1. `:pivot` passes G4 at 2× the file size, and stays under 3 s (G3).
2. The pivot sheet keeps its rows, columns, order and values.

## Non-Goals

* `W` and the Lua pivot. S-87 merges the three pivot paths.
* A group-by before the pivot. It needs a deterministic float sum first.

## Design

* `pivot_from` casts each text `index` column that is not `on` or `values` to
  a categorical before the pivot. The pivot hashes 32-bit category ids, not
  strings.
* After the pivot, those columns become text again, so the sheet shows and
  exports the same table.
* The categories are private to the pivot (`Categories::random`). Polars frees
  them with the pivot. The global string cache would keep every category for
  the whole session.

## Verification Plan

* `just check-fast` exits 0. The pivot golden and scenario cases pass
  unchanged, six runs in a row.
* A unit test compares the categorical pivot with the text pivot for every
  aggregate, with a missing pair, a null value and a null key.
* `just bench-big` passes G4, and `pivot` passes G3. The author records the
  table in S-82.
