# S-89: Pivot memory

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-15
* **Scope:** big-file gate

--------------------------------------------------------------------------------

## Overview

`:pivot` fails G4 of the big-file gate (S-82) by 56 MiB: its heap peaks at
1276 MiB on the 10M-row CSV of 610 MiB. This spec makes `:pivot` aggregate
before it pivots, on the streaming engine.

## The Problem

`Sheet::pivot_from` (`src/sheet/reshape.rs`) collects the `index`, `on` and
`values` columns of every row on the in-memory engine. Then `pivot_df` runs
an eager Polars pivot over those rows. On the 10M-row CSV, the heap rises by
about 560 MiB for about 0.3 s.

Python Polars 2.1, `:pivot cat grp amt agg=sum` on the loaded 10M-row CSV:

| Form | Time | Heap during the pivot |
|---|---|---|
| eager pivot of every row | 0.41 s | +228 MiB |
| group-by, in-memory engine, then pivot | 0.66 s | +831 MiB |
| group-by, streaming engine, then pivot | 0.25 s | +132 MiB |

All three give the same rows in the same first-seen order. The sums differ
in their last float digits between all three forms.

## Goals

1. `:pivot` passes G4 at 2× the file size, and stays under 3 s (G3).
2. The pivot sheet keeps its rows, columns and order.

## Non-Goals

* `W` and the Lua pivot. S-87 merges the three pivot paths. `W` already
  groups before it pivots.
* Exact float digits. A sum over another order of additions can differ in
  its last digits. No engine gives a fixed order today.

## Design

* `pivot_from` groups the parent's view by `index` and `on` with
  `group_by_stable`, so the groups keep first-seen order. It aggregates
  `values` with `agg` into a column of a private name. It collects with
  `collect_streaming`.
* `pivot_df` pivots that frame with `first`: each pair has one row, and a
  missing pair stays null, as before.
* The aggregate of each `agg` name:
  * `sum`, `mean`, `min`, `max`, `first`, `last`: the same Polars aggregate
    of `values`;
  * `count`: the row count of the group, as `Int64`.
* The private name keeps a `values` column that is also in `index` or is
  `on` from clashing with the aggregate.

## Verification Plan

* `just check-fast` exits 0. The pivot golden and scenario cases pass
  unchanged.
* A unit test pivots a table with a missing pair, a null value and a null
  key, and compares each aggregate with the eager pivot.
* `just bench-big` passes G4, and `pivot` passes G3. The author records the
  table in S-82.

## Alternatives Considered

### Alternative A: Group on the in-memory engine

* **Pros**: The same engine as before.
* **Cons**: +831 MiB, more than the eager pivot.
* **Reason for Rejection**: It makes the peak worse.

### Alternative B: Wait for S-87

* **Pros**: One change for all three pivot paths.
* **Cons**: S-87 has no spec yet, and the gate fails now.
* **Reason for Rejection**: The gate fix is small. S-87 can reuse it.
