# S-71 — Charts: line plot, map, bars from columns, progress bar

Status: **§2–§4 shipped 2026-12-04**; §5 (progress bar) open.
Depends on: S-23 C (`:plot`, pan, zoom, select), S-68 (`Ctrl+T` jobs sheet), S-69 (`addcol-sparkline`).

## 1. Why

vdrs draws three charts today:

- `:plot x y…` (`.`, `g.`): braille points on a ratatui `Canvas`. Each x bin keeps
  the min and max of each y.
- `:hist [bins]`: vertical bars of a number column (`BarChart`).
- `:bar` on a frequency sheet: horizontal bars, most common value first.

Missing: lines between points, points over a world map, bars from any two columns,
and a progress bar for long jobs. ratatui 0.30 has the parts: `canvas::Line`,
`canvas::Map`, `BarGroup`, `LineGauge`.

## 2. Line plot: `:line x y…`

- Same sheet as `:plot` (`Origin::Plot`) with a `style: Points | Line` field.
  Pan, zoom, `s` and `Enter` work as on `:plot`.
- The renderer draws a `canvas::Line` from each bin to the next one, per y.
- Each bin keeps its min and max (as today). The line joins the mean, and a vertical
  segment from min to max marks the bin. Spikes stay visible after binning.
- A null y breaks the line. The next bin starts a new segment.
- No key: VisiData binds `L` on `Canvas` to `resize-cursor-wider`. `:line` opens its own
  sheet; `q` and `:plot` give the points again.

Cost: 1 day.

## 3. Map: `:map lon lat [group]`

### 3.1 What the user sees

`:map Longitude Latitude Type` on an airports table draws each airport as a point over
the world coastlines. Each value of `Type` gets its own color and a legend entry
(the 6 most common, the rest in one "other" color). Pan, zoom, `s` and `Enter`
work as on `:plot`.

### 3.2 Design

- **Sheet:** `Origin::Plot` with `style: Map` and an optional group column. It reuses
  the view, the cursor box and the selection code of S-23 C.
- **Projection:** longitude is x, latitude is y (equirectangular). `canvas::Map` uses
  the same coordinates, so no conversion is needed.
- **Check at open:** both columns are numbers, longitude in −180..180, latitude in
  −90..90. If not, the command fails with `map: Longitude is not a longitude`.
- **Bounds:** the data bounds plus 5%, clamped to the world. A braille dot is about
  square, so one dot spans the same degrees in x and y. The shorter range grows to
  keep that ratio.
- **Binning:** `:plot` keeps the min and max per x bin, which drops points in the
  middle of a bin. A map needs every point. The map bins in two dimensions: one row
  per distinct (x dot, y dot, group). A table of any size gives at most
  `dots × groups` points.
- **Layers:** the coastlines in a dim color first, then `ctx.layer()`, then the points,
  then the cursor box.
- **Detail:** `MapResolution::Low` when the view spans more than 90° of longitude,
  `High` below that.

### 3.3 Open points

- The size cost of ratatui's map data in the binary. Measure with the S-67 size
  build. If it is more than 1 MiB, put `:map` behind a cargo feature.
- Country borders: ratatui's map has coastlines only.

Cost: 2 days.

## 4. Bars from columns: `:bar label value…`

- `:bar` with no argument stays as today (frequency sheet).
- `:bar label value` on any sheet draws one bar per row: the label column as text,
  the value column as length. It uses the first 1000 rows in view order.
- `:bar label v1 v2 …` draws grouped bars (`BarGroup`): one bar per value column for
  each row, colored as the legend.
- `:bar label v… agg` (added 2026-12-04): if the last word names an aggregator and no
  column, vdrs groups the rows by the label and aggregates each value column. One bar
  per label, biggest first. `count` and `distinct` also take text columns. The grouping
  is explicit: without an aggregator, a repeated label still draws one bar per row.
- Negative values: the bar starts at zero and the value shows in the bar's label.
  `BarChart` has no negative bars, so the renderer draws them in the error color.

Cost: 1 day.

## 5. Progress bar for jobs

- A `LineGauge` in the status line while a job runs, with the job kind, the percent,
  and `Ctrl+C cancels`.
- Polars `collect` reports no progress. A percent shows only where vdrs reads the bytes
  itself: the CSV pre-scan (S-49), the xlsx, sqlite and JSON readers, and the
  compressed stream position for `.gz` `.zst` `.bz2` `.xz` (S-67).
- Other jobs show a spinner and the time since start.
- The `Ctrl+T` jobs sheet (S-68) shows one gauge per job.

Cost: 1 day.

Finding 2026-12-04: no source gives a percent today.

- vdrs opens files before the TUI starts (`reader::open` in `main`), so a reader's
  progress has no status line to show on.
- Background work is Polars `collect` (materialize, plot, freq), which reports no progress.
- The status line already shows a spinner and `working: <jobs>…` while a job runs.

So §5 waits for the first background read with known size: S-67 (decompressed
streams, remote sources) or an `:open` that reads in a job. Until then, a gauge would
only repeat the spinner.

## 6. Out

- **Pie charts.** ratatui has no pie widget. A pie would be painted dot by dot on a
  `Canvas`. Terminal cells are not square, so the circle needs a correction. Readers
  compare bar lengths better than angles. `:bar` on a frequency sheet answers the same
  question. Revisit when a user asks.
- **Stacked bars.** `BarChart` has no stacked bars. Grouped bars (§4) come first.
- **A `plot_marker` option** (braille, dot, block, half-block). Braille is the
  densest. Half-block gives each half cell its own color. That fits a density map
  (color by point count), not a general option. Revisit with a density map.
- **ratatui `Chart`.** It draws axes, labels and a legend, but it has no cursor box
  and no zoom. vdrs keeps its own axes on the `Canvas`.

## 7. Plan

1. `:line`. — verify: Harness test that a two-point series draws a line between the
   points; a null breaks the line.
2. `:map`. — verify: Harness test on a 50-row airports fixture: points inside the
   bounds, the legend shows each group, `s` selects the rows in the cursor box.
3. `:bar label value…`. — verify: Harness test with grouped bars and a negative value.
4. Progress bar. — verify: Harness test with a slow reader that the status line shows
   a percent, then clears.
5. Guide and S-15 after each step. — verify: `just check`.

Estimates: 5 days.
