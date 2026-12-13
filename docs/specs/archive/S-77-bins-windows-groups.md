# S-77 — Bins, windows, running totals, plot groups; `:hist` removed

Status: **built 2026-12-08**.
Depends on: S-35 C1 (`numeric_binning`), S-46 B4 (`:addcol-aggregate`), S-23 C (plots), S-71 (`:line`, `:bar`).

## 1. Why

A user reviewed the commands for exploring bank statements. They asked for four things:

- Assign each number to an interval, as a column.
- A moving average.
- A running total and the change from the row before.
- A plot per category without a pivot first.

`:hist` overlapped with `F` and `numeric_binning`. The two also put a value on an edge into different
bins. vdrs removes `:hist`.

## 2. `:bin` (§1)

- `:bin [n | edge edge…]` adds `<col>_bin` after the current number column.
- The column is a `:derive`: `array_get` of the label list at the bin index. A `CASE` arm per bin
  planned in quadratic time (1000 bins: 108 s; the list: 50 ms). Save, export, sessions and undo take it as is.
- With no argument, the ranges are the ones `F` counts with `numeric_binning` (`Sheet::numeric_bins`).
  `histogram_bins` sets how many; `n` overrides it. The labels and the bin of each value match `F`.
- A column of few whole numbers gets one bin per value, as `F` does.
- Given edges, a value outside them gets null. Each range includes its lower edge, the last its upper edge too.
- The labels are text, so `F` on the bin column orders by count. For a histogram in range order,
  use `F` on the number column itself.
- VisiData has no such command.

## 3. `w`, `:addcol-window` (§2)

- VisiData's `addcol-window`: `w` asks `# rows before/after window:` and adds `<col>_window`.
- Each row gets a list of the column's values from `before` rows above to `after` rows below.
  The first and last rows get shorter lists. A null value inside the window stays.
- The rows run in the sheet's sort order at the time `w` runs.
- It is a `PlanStep::GroupAgg` with the aggregator `window:<before>:<after>`. `:addcol-agg … over=g`
  takes the windows within groups.
- A moving average is `:derive ma = array_mean(<col>_window)`. The DuckDB export renames the Polars
  list functions `array_mean`, `array_sum`, `array_lower`, `array_upper` to `list_avg`, `list_sum`,
  `list_min`, `list_max`.
- The replay case `addcol_window` passes (113).

## 4. `cumsum` and `delta` (§3)

- Two more names for `:addcol-aggregate`: the running total, and the change from the row before.
- They take the rows in the sheet's sort order at the time they run (unsorted: the file's order),
  within the key column groups.
- The `PlanStep::GroupAgg` `by` list holds the column first, then the sort columns.
- A null value stays null. `cumsum` carries the total past it.
- Like the other aggregators they read every row, filtered out or not.
- Python export: `cum_sum` / `shift` with `gather`. DuckDB: window `sum` / `lag` over
  `ORDER BY <sort>, __pos`.

## 5. Plot groups (§4)

- `:plot`, `:line`: a last argument `by=<col>` splits each y by the values of that column.
- `:bar label value… [agg] by=<col>`: grouped bars per label and group value. The aggregator defaults to
  `sum`. The labels stay in order, since a grouped bar chart reads as an axis.
- On `:line` each group's series joins its own bins. The other groups' rows are not a null y,
  so they don't break it (`plot_lines` `joined`).
- `.` and `g.` follow VisiData: the first number or date key column is x, the first other key column the group.
- `group_series` adds a column per (y, group value). The 6 most common values get one, most rows first.
  The rest share `other`, as on `:map`. The empty value reads `(blank)`.
- `Origin::Plot` carries `group` (the map's group moved there from `PlotStyle::Map`).
  `PlotView.series` names the drawn columns.

## 6. `:hist` removed

- `F` with `numeric_binning`, then `:bar`, draws the same histogram with `F`'s ranges.
- Walkthroughs `docs-wf-trend` and `docs-wf-tickets` use that path.

## 7. Tests

- Harness: `bin_names_each_rows_range_as_f_counts_it`, `addcol_aggregate_cumsum_and_delta_follow_the_sort`,
  `addcol_window_lists_neighbours_for_a_moving_average`, `plot_by_group_draws_a_series_per_value`,
  `bar_by_group_aggregates_per_label_and_value`, `bar_draws_freq_tables_and_binned_histograms`.
- Golden cases `bin-column` and `running-window` check both exports. `docs-wf-categories` shows `by=`.
