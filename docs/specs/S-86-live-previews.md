# S-86: Live previews for chart, reshape and aggregate-column commands

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-19
* **Scope:** public alpha

--------------------------------------------------------------------------------

## Overview

While the user types `:pivot …`, a panel on the right half of the screen
shows the pivot of the first 10,000 view rows. This spec gives the same panel
to six more commands: `:melt` (`:unpivot`), `:plot`, `:line`, `:map`, `:bar`
and `:addcol-aggregate`. The panel shows the next argument to type, an
error, or the result of the command on a sample of rows. It also gives
bar sheets a cursor bar, scrolling and zoom (§5), so every bar can be seen.

## Terms

* **Preview command:** one of the seven commands that this spec covers.
* **Panel:** the right half of the main area while the ex line is open. Today
  only `:pivot` uses it (`App::pivot_preview`, `render_pivot_preview`).
* **Sample:** the first `PREVIEW_ROWS` (10,000) rows of the active sheet's
  view, as the `:pivot` preview reads them today.
* **Hint:** the panel text while an argument is missing: the usage, the next
  parameter, and the names it can take.

## The Problem

* A chart command fails or draws the wrong chart only after `Enter`. The user
  then pops the sheet with `q` and types the command again.
* `:melt` and `:addcol-aggregate` show only the one-line usage note while the
  user types (`Preview::ExUsage`).
* `:pivot` has its own preview code (`refresh_pivot_preview`, 100 lines in
  `src/app/input.rs`). Its next-argument texts are a hard-coded list of three.
  A second command would copy it.

## Goals

1. **One panel for seven commands.** `:pivot`, `:melt`, `:plot`, `:line`,
   `:map`, `:bar` and `:addcol-aggregate` show the panel while their ex line
   is open. Every other command keeps the status-line note.
2. **The same three states for each command:**
   * **Hint:** while a required argument is missing.
   * **Error:** a bind error, an unknown column, or the builder's error
     (`map: lon is not a longitude (−180 to 180)`).
   * **Result:** the command's output on the sample. A chart command shows
     the chart, drawn as its sheet draws it.
3. **Bounded cost.** A preview reads only the sample. It runs as a job. A
   result for older text is dropped. Memory and time do not depend on the
   file size.
4. **No side effects.** A preview never pushes a sheet, adds an undo step,
   records a macro step or changes the active sheet. `Enter` runs the
   command on every row, as today.
5. **The panel title says it is a sample:** `<command> preview: first 10000
   rows (Enter = all)`.

## Non-Goals

* **Previews for other commands.** `:sort`, `:derive`, `:join` and the rest
  keep their status-line notes (S-63 §6).
* **Whole-view chart previews.** Decided 2026-12-19: the sample keeps every
  preview fast on any file size. A time series shows only its start.
* **A preview layer inside the sheet.** The panel stays a separate area.
* **Lua in previews,** except the existing `:pivot` path: a `:pivot` with a
  Lua aggregator (`vd.register_aggregator`) keeps its preview.
* **Preview for the keys `.`, `g.`, `W`, `w`.** They act in one key; `U` or
  `q` undoes them.

## Existing parts

* `App::refresh_pivot_preview` (`src/app/input.rs`): checks the command
  name, calls `args::bind_partial`, finds a half-typed last item, builds the
  hint or spawns the `preview` job.
* `PivotPreview { text, body: Result<Box<Sheet>, String> }` (`src/app.rs`),
  `JobDone::PivotPreview` (`src/app/jobs.rs`): the job result for the text it
  was made for.
* `render_pivot_preview` (`src/app/render.rs`): the block, then a
  `SheetWidget` for the result or a `Paragraph` for the hint.
* `App::draw_sheet` (`src/app/render.rs`) draws a sheet body by origin:
  `PlotWidget` for `Origin::Plot`, `BarsWidget` for `Origin::Bars`, else
  `SheetWidget`.
* Builders: `Sheet::pivot_from`, `Sheet::unpivot_from` (lazy),
  `Sheet::plot_from` (points and line), `Sheet::map_from`, `Sheet::bars_from`
  (frequency sheet), `Sheet::bar_columns_from`, `Sheet::addcol_aggregate`.
* `SIGNATURES` (`src/exline/signatures.rs`) holds each command's usage,
  positional kinds and named parameters.

## Design

### 1. One preview table

A new module `src/app/command_preview.rs` owns the panel. It replaces
`refresh_pivot_preview` and `PivotPreview`.

```rust
/// A command with a panel preview (S-86).
struct PreviewCommand {
    /// Ex names, as in `SIGNATURES` (`melt`, `unpivot`).
    names: &'static [&'static str],
    /// Names of the positional parameters, in order, for `bind_partial`.
    params: &'static [&'static str],
    /// The hint text for each positional parameter.
    next: &'static [&'static str],
    /// Builds the result from the sample and the bound arguments.
    build: fn(&Sample, &Bound, &PanelSize) -> Result<Sheet, String>,
}
```

* `PREVIEWS` lists the seven commands. The signature comes from
  `signature_of(names[0])`, so the usage text is not repeated.
* `App::refresh_command_preview` runs on every ex-line key, as
  `refresh_pivot_preview` does now:
  1. Find the command name in the ex text. No entry in `PREVIEWS`: clear the
     panel and return.
  2. Same text as the current preview: return.
  3. Bind with `bind_partial`. A bind error is the **error** state.
  4. Apply the half-typed rule of `:pivot` (S-85) to every command: the last
     positional item, with no blank or comma after it, that is a prefix of a
     valid name is not an error. Its parameter is the next one.
  5. A complete column item that the sheet lacks is the error
     `unknown column: x`.
  6. A missing positional parameter is the **hint** state.
  7. Else spawn one `preview` job that runs `build` on the sample. Keep the
     last body on screen until the job lands.
* `CommandPreview { text, body }` replaces `PivotPreview`.
  `JobDone::CommandPreview` replaces `JobDone::PivotPreview`. A job result
  whose text is not the current text is dropped.

### 2. The sample

`Sample::of(sheet)` takes the code that `:pivot` uses now: the view plan
sliced to `PREVIEW_ROWS`, the steps cleared (they are in the view plan) and a
default view. `PIVOT_PREVIEW_ROWS` becomes `PREVIEW_ROWS`.

### 3. Each command's result

| Command | `build` | The panel shows |
|---|---|---|
| `:pivot` | `pivot_from`, or `lua_pivot` for a Lua aggregator | the pivot table, as today |
| `:melt`, `:unpivot` | `unpivot_from`, collected in the job | the melted rows |
| `:plot`, `:line` | `plot_from` with `bins` = 2 × the panel's inner width | the chart, by `draw_sheet` |
| `:map` | `map_from` with the panel's dots | the map, by `draw_sheet` |
| `:bar` | `bar_columns_from`; `bars_from` with no argument, both on the sample | the bars, by `draw_sheet` |
| `:addcol-aggregate` | `addcol_aggregate` on a copy of the sample | the read columns and the new ones |

* `render_command_preview` calls `draw_sheet` for the result. So a chart in
  the panel is drawn by the same widget as the chart sheet.
* `:addcol-aggregate` shows only the columns the command reads and adds: the
  `by=` columns, the `order=` columns, `col`, then the new columns. The
  others are hidden in the preview sheet. The cursor column is the one the
  ex line opened on.
* `:melt` keeps its clash check (`Variable`, `Value`) as an error.
* A group aggregator in `:addcol-aggregate` reads the sample, so a group
  that continues past row 10,000 shows a partial value. The title says
  "first 10000 rows". This applies to `:pivot` and `:bar agg=` too.
* A bar chart in the panel shows the bars that fit, from the first. The
  panel title adds `N of M bars` when some do not fit. Decided 2026-12-19:
  `:bar` with no argument reads the sample too, as every other command does.

### 4. Hint texts

`next` holds one line per positional parameter, as the three `:pivot` lines
now. The hint lists the names that the parameter takes:

* a column parameter: the column names; a numeric parameter (`:plot`'s
  `y`, `:map`'s `lon` and `lat`): the numeric columns first;
* `:addcol-aggregate`'s aggregators: the families, as `AGG_FAMILIES`.

The panel replaces the status-line usage note for these commands, as for
`:pivot` today (`Preview::ExUsage`).

### 5. Bar chart navigation

Today a bar sheet draws bars from its first row until the area is full. The
rest are dropped with no sign. A bar sheet gets a cursor bar, a scroll offset
and a bar width, as a plot sheet has a cursor box and a view. VisiData has no
bar charts, so the keys follow vdrs's plot sheet (S-23 C3).

* `SheetState.bars: Option<BarsView { first, cursor, width }>`. `first` is
  the first bar in view, `cursor` the cursor bar, `width` the bar width in
  cells (vertical) or in rows (horizontal).
* `App::bars_dispatch` (`src/app/plot.rs`) takes these keys on a bar sheet:

| Key | Action | On a bar sheet |
|---|---|---|
| `h` `l` (vertical), `j` `k` (horizontal) | cursor moves | the cursor bar moves by one; the view scrolls to keep it in sight |
| `gh` `gl`, `gk` `gj` | first / last | the first or last bar |
| `+` | zoom in, as on a plot | the bars get wider: fewer fit |
| `-` | zoom out, as on a plot | the bars get narrower: more fit, down to width 1 |
| `_` | zoom-all, as on a plot | the width that fits every bar, at least 1 |

* The cursor bar draws in the cursor color. The status line shows its label
  and value(s), as `CCC · 812 · 3 of 120`.
* When bars are out of view, the title shows `bars 41–80 of 120`.
* The default width is today's: vertical bars share the width, at least 2
  cells; horizontal bars are 1 row.
* The bar count limit (the first 1000 rows) stays.
* Other keys keep their meaning, as on a plot sheet.
* The preview panel draws a bar sheet with the default view (`first` = 0).

### 6. Code layout

* New: `src/app/command_preview.rs` (table, refresh, sample).
* Changed: `src/app/input.rs` (remove `refresh_pivot_preview`),
  `src/app/render.rs` (rename the panel render, call `draw_sheet`),
  `src/app/jobs.rs`, `src/app.rs`, `src/app/actions/ui.rs` (calls).
* The builders do not change. A builder that needs the panel size takes it
  as an argument today (`bins`, `dots`).

## Verification Plan

* **Refactor first.** Move `:pivot` onto the table with no change in
  behaviour. `pivot_prompt_previews_live` (`src/app/scenario/sheets.rs`)
  passes without edits.
* **Harness tests,** one per command, in `src/app/scenario/preview.rs`:
  1. Type the command name: the hint names the first parameter.
  2. Type a half name: no error.
  3. Type an unknown column: `unknown column: x`.
  4. Type all required arguments: the panel shows the result. For a chart,
     the screen holds its legend or axis labels.
  5. `Esc`: the panel closes, and the sheet stack and undo list did not
     change.
  6. `Enter`: the command runs on every row, as without the preview.
* **The sample is bounded:** a Harness test on a 20,000-row sheet checks
  that the preview's row count is at most 10,000.
* **Bar navigation,** in `src/app/scenario/charts.rs` (or the file that
  holds the bar tests): on 120 bars, `l` moves the cursor bar and scrolls,
  `+` and `-` change how many bars show, `_` shows all, and the title and
  status line name the bars in view and the cursor bar.
* **Stale results:** a test types two texts quickly and checks that the panel
  shows the result of the last one.
* `just check-fast`, and the guide examples still parse.

## Risks and Mitigations

* **A sample misleads.** A chart of the first 10,000 rows can differ from
  the whole. Mitigation: the title says so, and `Enter` runs on every row.
* **A slow builder on wide data.** `addcol_aggregate` with many windows, or
  a pivot with many `on` values. Mitigation: newer text drops the old
  result, so typing never waits for a job.
* **Two jobs per key.** Fast typing can start several jobs. Each reads 10,000
  rows. Mitigation: the same as `:pivot` now; measure in the Harness if it
  shows.

## Alternatives Considered

### Alternative A: Whole-view chart previews

* **Pros:** the exact chart.
* **Cons:** a 10M-row file reads every row per key.
* **Reason for Rejection:** decided 2026-12-19 for the sample.

### Alternative B: Preview in the whole sheet area

* **Pros:** a bigger chart.
* **Cons:** the column names are out of sight while the user types them.
* **Reason for Rejection:** decided 2026-12-19 for the right half.

### Alternative C: A copy of the `:pivot` code per command

* **Pros:** no refactor of working code.
* **Cons:** seven copies of the bind, half-typed and job logic.
* **Reason for Rejection:** one table is less code and one behaviour.
