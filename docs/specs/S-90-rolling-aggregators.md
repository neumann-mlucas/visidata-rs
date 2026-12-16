# S-90: Rolling aggregators

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-15
* **Scope:** W-02, W-07

--------------------------------------------------------------------------------

## Overview

W-02 and W-07 of the daily-driver corpus (S-82) need a rolling standard
deviation: each row's standard deviation over the 20 rows up to it, within
its ticker or maturity. vdrs has no way to compute it. This spec adds rolling
aggregators to `:addcol-agg`: `:addcol-agg vol stdev:19:0 by=ret over=ticker`.

## The Problem

* `:addcol-agg w window:19:0 by=ret over=ticker` (S-77 §2) gives each row a
  list of 20 values. Polars SQL has `array_mean` and `array_sum`, but no
  standard deviation of a list.
* A list column holds the window once per row. On 10M rows, a window of 20
  floats is about 1.6 GB.

## Goals

1. `:addcol-agg <name> <agg>:<before>:<after> by=<col> [over=<col> …]` adds a
   column of `agg` over a sliding window of rows.
2. `:export` rebuilds the column in the Polars and the DuckDB script.
3. W-02 and W-07 become corpus cases.

## Non-Goals

* Windows of time (`20d`). A window counts rows.
* A key or a prompt. VisiData has no rolling aggregator; `:addcol-agg` is
  vdrs's own command (S-46 B4).
* `:addcol-aggregate` and `+`. Their column names come from the aggregator
  (`ret_stdev`), and `ret_stdev:19:0` is not a useful name.
* Other aggregators over a window (`median`, `p<n>`, `mode`). They come when
  a workflow needs them.

## Design

### The aggregator

* `<agg>:<before>:<after>`, as `window:<before>:<after>`. `agg` is one of
  `sum`, `mean`, `min`, `max` and `stdev`. Any other `agg` is an error that
  names the five.
* The window of a row holds the values from `before` rows above it to
  `after` rows below it, the row itself included: `stdev:19:0` is 20 rows.
* The rows are in the sheet's sort order when the column is made, as for
  `cumsum`, `delta` and `window:`. Unsorted, they are in file order.
* `over=` columns split the rows into groups. A window never crosses a group.

### Edges and nulls

* A window skips null values. At the first and last rows of a group, the
  window is shorter, because the rows past the end count as nulls.
* A window with no values gives null. `stdev` of one value gives null, as
  DuckDB's `stddev_samp`.
* `stdev` is the sample standard deviation (`ddof = 1`), as the `stdev`
  aggregator.

### Engines

| Engine | `stdev:19:0` |
|---|---|
| vdrs (Polars) | `v.shift(-after).rolling_std(before + after + 1, min_periods = 1)` |
| Polars script | `v.shift(-after).rolling_std(before + after + 1, min_samples=1)` |
| DuckDB script | `stddev_samp(v) OVER (… ROWS BETWEEN before PRECEDING AND after FOLLOWING)` |

* The shift moves the window's last row onto the current row. The rows past
  the end become nulls, and `min_periods = 1` skips them.
* The sort order and the groups go through the same code as `cumsum` and
  `delta` (`in_order`, `within`; `__pos` in the DuckDB script).
* vdrs enables the Polars `rolling_window` feature.

### The guide

* The `:addcol-agg` row names the five rolling aggregators, and says that a
  window counts rows, not time.
* The moving-average recipe (`array_mean(col_window)`) gets
  `:addcol-agg ma mean:19:0 by=close` next to it.

## Verification Plan

* Unit tests in `src/sheet/tests`: each of the five aggregators on a column
  with a null, two groups, and a window with `after` above 0, against values
  worked out by hand.
* A `Harness` test: `:addcol-agg` with a rolling aggregator adds the column,
  and `U` removes it.
* An unknown aggregator (`median:3:0`) gives an error that names the five.
* W-02 (`docs-wf-volatility`) and W-07 (`docs-wf-yields`) are corpus cases.
  Their DuckDB and Polars exports print the same table as vdrs.
* `just check-fast` exits 0.

## Alternatives Considered

### Alternative A: `array_std` in SQL

* **Pros**: It stays close to VisiData: a window list, then a computation.
* **Cons**: Polars SQL has no list standard deviation, and its `sql_expr`
  takes no new functions. vdrs would rewrite the parsed expression, and the
  Python export would need a path outside SQL. The list column stays.
* **Reason for Rejection**: More code in the SQL layer, and the memory cost
  of the list.

### Alternative B: Empty until the window is full

* **Pros**: Pandas does this by default. The first values are not noisy.
* **Cons**: It differs from `window:`, which gives shorter lists at the ends.
* **Reason for Rejection**: One rule for windows. `:filter-expr` can drop the
  first rows of each group.
