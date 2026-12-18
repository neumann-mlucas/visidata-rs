# S-94: One aggregate-column command

* **Author:** neumann-mlucas
* **Status:** Draft
* **Date:** 2026-12-18
* **Scope:** W-01, W-02, W-03 (also W-04, W-05, W-06, W-07: their `ret` column)

--------------------------------------------------------------------------------

## Overview

Six of the seven corpus workflows start with a SQL window expression for the
daily return. W-03 needs a second one for a running maximum. This spec
replaces those expressions with aggregators. It also merges `:addcol-agg`
into `:addcol-aggregate`, so one command with one grammar adds every
aggregate column.

## The Problem

* W-01 computes a return with
  `:derive ret = close / LAG(close) OVER (PARTITION BY ticker ORDER BY date) - 1`.
  W-02, W-04, W-05, W-06 and W-07 repeat that expression or one like it.
* W-03 computes a running maximum with
  `:derive peak = MAX(close) OVER (PARTITION BY ticker ORDER BY date)`.
* Two commands build the same `PlanStep::GroupAgg`:
  * `:addcol-aggregate <aggs>` (VisiData) reads the cursor column, the key
    columns and the sheet's sort.
  * `:addcol-agg <name> <agg> by=… over=…` (vdrs, S-46 B4) spells them out.
    Sessions and `:export` write this form.
* The two commands accept different aggregators. `stdev:20` (S-90) works
  only in `:addcol-agg`.
* `:addcol-agg` gives `by=` three meanings. The first `by=` is the value
  column. The other `by=` columns give the row order. `desc=` gives a
  descending column. In `:plot`, `:line`, `:map` and `:bar` (S-85), `by=`
  gives the groups.
* `:addcol-agg` repeats a parameter for a list (`by=a by=b`). S-85 writes a
  list as one comma-separated token (`by=a,b`).
* `:addcol-agg` is the only command name that abbreviates `aggregate`.
* The aggregator families have gaps: `cumsum` exists, but `cummax` does not.
  `sum:20` exists, but there is no ratio change (`pct`).

## Goals

1. `:addcol-aggregate` is the only command that adds an aggregate column.
   `:addcol-agg` is removed.
2. Named parameters override what the command reads from the sheet. Sessions
   and `:export` write every parameter, so a replay does not depend on the
   cursor, the key columns or the sort.
3. `by=` means groups, as in S-85. `order=` gives the row order.
4. The aggregator families are symmetric. Each of `sum`, `mean`, `min` and
   `max` has a running and a rolling form. `stdev` has only a rolling form
   (see Non-Goals).
5. New aggregators: `cummin`, `cummax`, `cummean` and `pct`.
6. W-01, W-02 and W-03 run with no SQL expression. W-03 keeps one short
   `:derive` (`close / close_cummax - 1`).

## Non-Goals

* A default key. VisiData binds no key to `addcol-aggregate`. The default
  keys stay VisiData's.
* A leader key. The author decided on none for now (2026-12-18).
* A running standard deviation (`cumstdev`). See Open Questions.
* Windows of time (`20d`). A window counts rows, as in S-90.
* A lag of more than one row (`delta:5`, `pct:5`). No corpus workflow needs
  it.
* W-06 without SQL. Its covariance needs a join of each ticker with `INDEX`.
* More list functions for `w` columns. See Open Questions.
* A migration for sessions that use `:addcol-agg`. vdrs is pre-alpha.

## Design

### The command

```text
:addcol-aggregate <agg> [<agg> …] [col=<col>] [by=<col,…>] [order=<col,-col,…>] [name=<name>] [cast=<col>:<type>,…]
```

The aggregators are positional. Each one adds one column. All other
parameters are named, as in S-85.

| Parameter | Meaning | If you leave it out |
|---|---|---|
| `col=` | the column that the aggregator reads | the cursor column |
| `by=` | the group columns; a window never crosses a group | the key columns |
| `order=` | the row order; `-col` is descending, as in `:sort -vol` | the sheet's sort columns; with no sort, the row order |
| `name=` | the new column's name | `<col>_<agg>` (see Names) |
| `cast=` | a type to read a column as (`int`, `float`, `str`) | the view's type casts |

* An empty value means "none": `by=` gives one group, and `order=` gives the
  row order. This is the only place where an empty list is valid. S-85 still
  refuses an empty item inside a list (`by=a,,b`).
* `name=` with more than one aggregator is an error.
* An `order=` that you give, with a group aggregator (`sum`, `p5`), is an
  error. The command does not ignore a parameter silently. The default order
  (the sheet's sort) is not an error: group aggregators do not read it.
* The new column goes after `col`, and the cursor moves to the first new
  column.
* With no named parameter, the command behaves as VisiData's
  `addcol-aggregate`. `tests/vd_replay.rs` keeps passing.

### Aggregator families

| Family | Aggregators | Reads `order=` | Result per row |
|---|---|---|---|
| group | `count`, `distinct`, `sum`, `mean`, `avg`, `median`, `mode`, `min`, `max`, `stdev`, `skew`, `kurtosis`, `outliers`, `p<n>` | no | the group's value |
| running | `cumsum`, `cummin`, `cummax`, `cummean` | yes | the value over the group's rows up to this row |
| rolling | `sum:<n>`, `mean:<n>`, `min:<n>`, `max:<n>`, `stdev:<n>` | yes | the value over this row and the `n - 1` rows above it |
| change | `delta`, `pct` | yes | the change from the row above |
| rank | `rank` | yes | the row's dense rank in `order=` |
| window | `window:<before>:<after>` | yes | a list of values, VisiData's `addcol-window` |

* An unknown aggregator is an error. The message lists the families and
  their aggregators.
* Nulls today (see Open Questions):
  * running: a row with a null value gets null. The total carries past it
    (`cumsum`; the DuckDB script needs `CASE WHEN x IS NOT NULL`).
  * rolling (S-90): the window skips nulls. A row with a null value gets the
    value of the other rows in its window.
  * change: a null value, or a null value in the row above, gives null.
* `cummean` is the mean of the non-null values so far.
* `pct` is `value / previous - 1`. A null or zero previous value gives null.
  Both engines compute it with an explicit condition, so neither engine
  returns an infinite value.
* `delta` and `pct` give null on the first row of a group.

### `rank`

`rank` ranks the rows by `order=`, within each `by=` group. Ties share a
rank (dense, as today).

* With no `order=`, `rank` ranks by `col`, descending if the sheet sorts
  `col` descending. This keeps VisiData's `addcol-aggregate rank`.
* `rank` does not read `col` when `order=` is given.
* `:addcol-rank-sheet` stays (VisiData). It records
  `:addcol-aggregate rank by= order=<key columns> name=<sheet>_sheetrank`.

### Names

* `<col>_<agg>` for the group, running, change and rank aggregators:
  `close_cummax`, `close_pct`.
* `<col>_<agg><n>` for a rolling aggregator: `close_pct_stdev20`. The name
  drops the `:`, because a column name with `:` needs quotes in every
  expression.
* `<col>_window` for `window:<before>:<after>`, as VisiData names it.

### Engines

All aggregators stay one `PlanStep::GroupAgg`. The app, `:export` to Polars
and `:export` to DuckDB build the same column from it.

| Aggregator | vdrs and the Polars script | DuckDB script |
|---|---|---|
| `cummin`, `cummax` | `cum_min`, `cum_max` | `min(x) OVER (… ROWS UNBOUNDED PRECEDING)`, `max(…)` |
| `cummean` | `cum_sum / cum_count` of the non-null values | `avg(x) OVER (… ROWS UNBOUNDED PRECEDING)` |
| `pct` | `when(prev != 0).then(x / prev - 1)`, `prev = x.shift(1)` | `CASE WHEN lag(x) OVER (…) <> 0 THEN x / lag(x) OVER (…) - 1 END` |

`PlanStep::GroupAgg` changes its fields to match the grammar:
`col: String`, `by: Vec<String>` (groups), `order: Vec<(String, bool)>`.
Today `by` holds the value column and the order columns, and `over` holds
the groups.

### `w` and `:addcol-window`

`w` keeps VisiData's behavior: it ignores the key columns. VisiData's
`addcol_window` takes `sheet.rows[a:b]` with no groups. A window that
respects groups is `:addcol-aggregate window:1:0 by=ticker`.

## Workflows after this spec

The cases record the explicit form, so the golden scripts do not depend on
the cursor. The interactive steps are for the guide.

* **W-01** (`quotes.csv`): `!` on `ticker`. `[` on `date`. On `close`:
  `:addcol-aggregate pct`. `[` on `close_pct`.
  Recorded: `:addcol-aggregate pct col=close by=ticker order=date`.
* **W-02**: W-01 to `close_pct`. On `close_pct`:
  `:addcol-aggregate stdev:20`. `]` on `close_pct_stdev20`.
* **W-03**: `!` on `ticker`. `[` on `date`. On `close`:
  `:addcol-aggregate cummax`.
  `:derive drawdown = close / close_cummax - 1`. On `drawdown`:
  `:aggregate min`. On `ticker`: `F`. `[` on `drawdown_min`.
* **W-04**: W-01 to `close_pct`. On `close_pct`: `:aggregate p5`. On
  `ticker`: `F`. `[` on `close_pct_p5`.
* **W-05**: W-01 to `close_pct`. `:pivot date ticker close_pct agg=first`.
  `:corr`.
* **W-06**: W-01 to `close_pct`. `:sql` as today, with `close_pct` for
  `ret`.
* **W-07** (`treasury.csv`): `@` on `Date`. `!` on `Date`. `M`. `!` on
  `Date` (unkey). `!` on `Variable`. `[` on `Date`. On `Value`:
  `:addcol-aggregate delta`. On `Value_delta`:
  `:addcol-aggregate stdev:20`. `]` on `Value_delta_stdev20`.

W-07 drops `round(…, 2)`. Without it, a change can show float noise
(`0.030000000000000027`). The standard deviation may change in its last
digits; the golden case shows by how much. W-07 assumes that `M` keeps
`Date` as a key column, as `docs/subsystems/analysis.md` says ("keys as
index"). The implementation checks this.

## Callers

| File | Change |
|---|---|
| `src/action.rs`, `src/action/kind.rs` | Remove `AddColAgg`. `AddColAggregate` takes the named parameters. |
| `src/exline.rs`, `src/exline/signatures.rs` | Parse the new grammar with the S-85 parser (`sig_named`). Remove `addcol-agg`. |
| `src/action/ex.rs`, `src/action/tests.rs` | `to_ex` writes every parameter. Add round-trip cases. |
| `src/session.rs` | Replay `GroupAgg` as `:addcol-aggregate` with every parameter. |
| `src/app/actions.rs`, `src/app/actions/cols.rs` | One `addcol_aggregate` method. Remove `addcol_agg`. |
| `src/sheet/builders.rs` | `addcol_aggregate` resolves the defaults, then calls `group_agg_step`. `addcol_window` and `addcol_rank_sheet` build the new fields. |
| `src/sheet/step.rs`, `src/sheet/columns.rs` | New `GroupAgg` fields, also in `reads` and the plan panel text. `cummin`, `cummax`, `cummean`, `pct`. |
| `src/exline/args.rs` | Accept an empty `by=` and `order=` for this command (see Open Questions). |
| `src/app/generated/relations.rs` | The new `GroupAgg` fields. |
| `src/export/python.rs`, `src/export/sql.rs` | The new aggregators. |
| `src/app/complete.rs` | Complete aggregators and the parameter names. |
| `src/app/scenario/columns.rs`, `src/app/scenario/edit.rs` | Move the `:addcol-agg` tests to the new grammar. |
| `tests/vd_replay.rs` | No change expected. Read the `vd_replay:` line. |
| `tests/golden/docs-wf-*/script` | Rewrite W-01 to W-07 as above. Regenerate with `UPDATE_GOLDEN=1`. |
| `docs/index.html` | Six `:addcol-agg` mentions, the prose for the new aggregators, the workflows. |
| `docs/subsystems/analysis.md` | Move this spec into "Windows and running totals" (S-94 heading). |

## Tests

1. Harness: each new aggregator, with groups, nulls, a zero for `pct`, and
   `U`.
2. Harness: each named parameter overrides its default. An empty `by=`
   gives one group.
3. Harness: the errors: `name=` with two aggregators, `order=` with `sum`,
   an unknown aggregator.
4. `to_ex_round_trips_through_the_ex_parser`: the new grammar.
5. Golden `corr-export`-style case: `:export` of each new aggregator matches
   the app in Polars and DuckDB.
6. The corpus cases W-01 to W-07 pass with the new scripts.
7. `just check-fast` exits 0.

## Open Questions

1. `cumstdev`. Polars has no expanding standard deviation. A rolling window
   as long as the sheet gives one, but the window size must be known when
   the plan is built. Add it when a workflow needs it.
2. More list functions for `w` columns. Polars SQL has 11 `array_*`
   functions. The guide documents four, and `sqlexpr::LIST_FNS` renames five
   for DuckDB. `array_get`, `array_contains`, `array_length`,
   `array_reverse`, `array_unique` and `array_to_string` exist in Polars
   SQL. Nobody has checked them in `:derive` or in the DuckDB export. This is a separate, post-alpha
   item.
3. An empty `by=` or `order=`. S-85 refuses an empty value
   (`src/exline/args.rs`: "empty by"). The recorded form needs a way to say
   "no groups". The two choices:
   * An empty value means none, for this command only.
   * `col=` selects the explicit form. With `col=`, the command reads nothing
     from the sheet: a missing `by=` or `order=` means none. Without `col=`,
     each missing parameter comes from the sheet.
4. One null rule for the row-wise families. Today a null row gets null from
   `cumsum` but a value from `stdev:20`. pandas has the same mismatch. The
   proposal: a row with a null value gets null from every running, rolling
   and change aggregator. This changes S-90.
5. `rank` with no `by=`. VisiData's `addcol-aggregate rank` needs a key
   column ("ranking requires one or more key columns"). `:addcol-rank-sheet`
   ranks with no groups. The proposal: the explicit form allows no groups;
   the form with no named parameter keeps VisiData's error.
