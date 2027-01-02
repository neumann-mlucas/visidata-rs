# Display and layout

This subsystem decides what the screen shows around and inside the table.
It covers the title bar and status line, the sidebar, split panes, plots and bar charts, conditional formatting, float precision, key-column pinning and display options.
It also holds the frontend-neutral groundwork for a possible native GUI: own key and style types, the options registry and the command catalog.

Source specs: S-23, S-27, S-32, S-37, S-38, S-54, S-59, S-71, S-75, S-96

## Screen layout

`App::render` (`src/app/render.rs`) splits the screen into the title bar, the main area and the status line.
The main area holds one table, or two panes, plus an optional right-hand sidebar.
`widget::SheetWidget` draws a table; `widget::chart::PlotWidget` and `widget::chart::BarsWidget` draw chart sheets.

### Title bar and status line (S-54)

- The title bar starts with the sheet stack as crumbs: `sales.csv › freq(region) › region=north` (`render::crumbs`).
- Each crumb drops the `: parent` suffix that its command appended. The head of the crumbs gives way first when space is short.
- After the crumbs come chips for what shapes the view: `filter`, `sel`, `hidden`, and `sort` only for several keys.
  One sort key shows as the header's arrow instead.
- The position chip reads `row N/total`, with no percent.
- The status line follows VisiData's layout.
  - Left: messages, selection stats and prompts. It is empty otherwise; there is no key hint.
  - Right, dim: the last command's keys and name (`]  sort_desc`), from `App.last_cmd`.
  - A spinner and `working: <jobs>…` join it while background work runs.
  - Prompts and questions take the whole line.
- Column headers show the short type name from `sheet::dtype_badge` (`i`, `f`, `str`, `date`).
  The columns sheet and Lua `dtype` use the same names.

Superseded: VisiData's header type icons `#` `%` `@` `~`. vdrs reverted to the short names.

### Bar layout and Lua bars (S-59)

- Lua replaces either bar with `vd.statusline(fn)` and `vd.titlebar(fn)` (`src/plugins/bars.rs`). `nil` restores the built-in bar.
- `vd.titlebar(false)` removes the title row. The table then starts on row 0.
- A `Z` split keeps one title row per pane, so the panes stay named.
- `vd.statusline(false)` is an error, because prompts, questions and messages need that line.
- Every bar `ctx` carries both built-in bars.
  `vd.bar.titlebar(ctx)` and `vd.bar.statusline(ctx)` work in either bar function and in a `vd.register_page` render.
- `ctx.last` holds the last command text; `vd.bar.statusline(ctx).right` holds the right segment.
- In a `vd.statusline` ctx, the built-in title fits the room that the right side leaves. The active sheet's crumb stays visible.
- A file crumb shows the file name, not the full path.
  A part of a file the stack already names shows the part alone: `book.xlsx: sheets › Sheet2 › freq(region)`.
- Option `disp_header_rule` (default `false`) draws a `─` rule under the header row (`Theme.header_rule`).
  The rule crosses dividers as `┼` and `╫`.
  Page moves, the mouse and cursor clamps count the rule as part of the header (`widget.rs` header row count).
- Decision: bar configuration stays in Lua functions. There are no format-string options, because `false` on the existing functions covers the need.

### Key columns pinned and marked (S-75)

- `View::pinned` returns the larger of the frozen count and the shown key count. Those columns stay on screen while others scroll.
- A `║` divider follows the key columns (VisiData `disp_keycol_sep`).
  The `zs` divider `│` follows the frozen columns when there are more of them.
- A key column's name shows bold italic in theme color `key_fg` (VisiData `color_key_col`). Its cells keep their type colors.

## Sidebar (S-23 A, S-114)

- `App.sidebar: Option<SidebarPage>` (`src/action.rs`). Pages: `Column`, `Cell`, `Help`, `Plan`, `PlanOpt`, `Lua(name)`.
- Keys: `b` toggles the sidebar (it starts closed, as in VisiData). `Ctrl+G` cycles column → cell → help → plan → Lua pages.
- Ex: `:sidebar [column|cell|help|plan|plan-opt|<lua page>]`. `:plan` cycles plan → optimized plan → closed.
- The sidebar takes 35 % of the width. Its border names the pages, with the one shown in bold, and the key for the next page. If they do not fit, it names only the page shown (`App::sidebar_title`).
- The column and cell pages start with the name of the column.
- The column page (`src/app/column_page.rs`) runs `Sheet::describe_from` on a copy that shows only the cursor column.
  It leaves out the statistics that the column does not have, and rounds numbers to about five digits. A whole number stays exact.
- Under the statistics, a number, date or time column shows a histogram of at most 24 equal ranges. On whole numbers, each range holds the same count of them.
  Any other column shows its 10 most frequent values with their rows, counted in the first 100,000 rows.
  It runs as a background job keyed by sheet, column, filters, casts, steps and undo count.
- The cell page shows the full cursor value, wrapped. Nested values print in full.
- The help page lists the sheet layer's chords in keymap order. It does not scroll.
- Lua adds pages with `vd.register_page` (S-40 E).

## Split panes (S-23 B)

- `App.split: Option<Split { other, vertical, focus_first }>` (`src/app.rs`). The sheet stack stays global.
- The focused pane always shows `sheets.active()`, so commands need no pane awareness.
  The other pane shows `other`, dimmed, with its own title row.
- Keys (VisiData): `Z` / `:split` splits top and bottom with the sheet under the active one.
  `:vsplit` splits side by side. `gZ` closes the split.
  `Tab` focuses the other pane: it raises `other` and makes the old active sheet `other`. `gTab` swaps the panes.
- `zZ` opens the ex line with `set disp_splitwin_pct `. The option sets the second pane's share in percent; `0` means half (S-65 §3.2).
- `q` closes the split when the next sheet is the other pane's sheet. Closing `other` also closes the split.
- One sheet in both panes shares cursor and scroll, as in VisiData.
- Vim profile only: `<C-w>s`, `<C-w>v`, `<C-w>w`, `<C-w>o` (`plugins::VIM_KEYS` in `src/plugins/config.rs`).

## Plots and charts

### Plot sheets (S-23 C)

- A plot is a derived sheet: `Origin::Plot { parent, x, ys, group, style }` (`src/sheet/origin.rs`).
  It lives on the stack; `q` pops it and `S` lists it.
- `PlotStyle` is `Points` (`:plot`), `Line` (`:line`) or `Map` (`:map`).
- `Sheet::plot_from` (`src/sheet/plot.rs`) bins the parent's `view_plan()` lazily in Polars by x.
  Bins are 2 × the screen width. Each bin keeps the min and max of each y, so spikes survive.
- Memory stays O(screen) for any row count, because the binning never collects raw rows.
- x must hold numbers, dates or datetimes. y must hold numbers. Other types fail with the column and dtype.
- Keys: `.` plots the cursor column against the first numeric key column. `g.` plots every numeric column.
  The first non-numeric key column splits the series (`App::plot_keys` in `src/app/plot.rs`).
- Ex: `:plot <x> <y…> [by=<group>]`. `by=` (S-77 §4) gives a series per value: the 6 most common values (`TOP_GROUPS`) plus `other`.
- `PlotWidget` draws braille points on a ratatui `Canvas`, with vdrs's own axes and a legend.

Decision L3: `.` and `g.` plot, as in VisiData. The vim profile binds `.` to `repeat_last`.

### Plot navigation, rows and series (S-23 C3/C4, S-102)

`App::plot_dispatch` (`src/app/plot.rs`) follows VisiData's canvas model.
`SheetState.plot` holds the `PlotView`: view box, cursor box and a parent snapshot.

- `hjkl` move the cursor box by its size. The view pans to follow.
- `HJKL` resize the cursor box by one cell.
- S-102: `zh` `zj` `zk` `zl` move the box by one screen cell (`go-left-small`…). `gh` `gj` `gk` `gl`, `gg` and `G` move it to an edge of the view.
  `gH` `gL` halve and double its width, `gJ` `gK` its height (`resize-cursor-halfwide`…). A side is at least one cell.
  `<C-f>` `<C-b>` move the view and the box by one view height. `<C-r>` bins the source's rows again and keeps the view;
  a GeoJSON map parses its shapes again.
- S-102: `Action::OnPlot(PlotCmd)` (`src/action/plot.rs`) holds the commands that only a plot has. Another sheet refuses them (`<command>: only on a plot`).
  A key shared with a table command stays bound to that command, and `App::plot_command` gives it the plot meaning.
- S-102: `Action::on_plot` (`src/action/plot.rs`) maps a table action to the plot command of its key: `cut-row` (`x`) to `resize-x-input`.
  `dispatch_sequence` applies it before it records, so a macro and the status line hold the plot command.
- S-102: `x` and `y` (`:resize-x-input`, `:resize-y-input <min> <max>`) set a range. Without text the command opens the ex line with the range in view.
  `axis_value` reads a value and `axis_arg` writes it, both in the type of the axis. A date axis refuses a bare number. A bad range leaves the view.
- S-102: `g_` (`:zoom-all-y`) sets `PlotView.fit_y` and bins the view again. The landing (`App::rebinned`) fits y to the new bins, plus 5% at each end.
- S-102: `z_` (`:set-aspect <ratio>`) sets `PlotView.aspect`: one x unit is as long as `ratio` y units. `hold_aspect` applies it after each view change.
  A typed range keeps its axis and changes the other one. After any other change the shorter side grows.
- A map refuses these four commands and the reference lines, because it draws both axes at one scale.
- S-102: reference lines, on `:plot` and `:line` only. `PlotView.reflines` holds the x values and the y values. A new bin job keeps them.
  - `gx` `gy` (`:draw-refline-x`, `:draw-refline-y <value …>`) add lines. Without text the ex line opens with the middle of the cursor box.
  - `zx` `zy` (`:erase-refline-x`, `:erase-refline-y <value …>`) remove the lines at these values. Without text the ex line opens with the first line.
    `axis_exact` writes that value in full, so it matches. A value without a line gives a warning.
  - `gzx` `gzy` (`erase-reflines-x`, `erase-reflines-y`) remove all lines of one axis.
  - `PlotWidget` draws the lines in view in a canvas layer under the points.
- S-102: `1`…`9` (`:toggle-1`…, `PlotCmd::Toggle`) hide or show a series. `PlotView.hidden` holds the names, so a new bin job keeps them.
  - The legend numbers the series (`■ 1:price`) and keeps a hidden one, dim, as `□ 1:price`.
  - The row commands and `g_` skip hidden points. With `by=`, `Sheet::rids_in` makes the groups as the bin job does (`group_series`).
  - `App::on_key` gives an unbound digit to the plot. A plot has no counts. A digit bound with `vd.bind` keeps its command.
- S-102: option `plot_colors` lists the series colours of plots, maps and bars. Empty means six colours of the theme (`chart::palette`).
  Each next colour is the one farthest from those before it and from the cursor box, because some themes use one colour for two jobs.
  The `other` series takes the null colour and draws first, under the rest (`chart::series_colors`).
- S-102: `g.` on the columns sheet (`plot-source-selected`) plots the selected columns against the key columns of their sheet (`App::columns_plot`).
- `+` and `-` zoom ×½ and ×2 around the cursor box. `zz` zooms to the box. `_` fits all (VisiData `zoom-all`).
- S-102: `PlotView::needs_bins` compares the view with `PlotView.binned`, the ranges of the frame. A zoom or a pan that changes the
  view calls `App::bin_plot`, which bins the visible x range (a map: both axes) in a background job (`JobDone::Rebinned`).
  The last view wins: `bin_plot` drops an older bin job of the same plot.
- NaN and ±inf count as null on a plot and a map (`finite`): they have no place on an axis.
- An axis label takes the decimals that its range needs (`axis_num`): two, or more for a range below 1.
- B18: a date or datetime axis label past chrono's range (a plot zoomed far out) shows as a number (`in_dates`).
  Polars panics on an out-of-range date.
- S-102: `PlotCmd::Rows` acts on the rows of the source sheet that have a point in the cursor box, or in the view:
  x in range and any y in range (`Sheet::rids_in`, in a background job).
  - `s` `u` `t` select, unselect and toggle the rows in the box. `gs` `gu` `gt` do it for the rows in view (`JobDone::SelectIn`).
  - `Enter` and `g<CR>` open the rows as a new sheet (`Sheet::box_from`).
  - `d` and `gd` delete the rows from the source sheet as one undo step there. `App::delete_in` then bins the plot again.
    A read-only source refuses the delete. `U` on the plot does not restore the rows.
  - If the source sheet is closed, all of them fail.
- S-102: `App::plot_command` holds each command with its own meaning on a plot. `plot_dispatch` refuses every other command that
  reads or changes rows or columns (`<command>: not on a plot`), because it would act on the hidden bin table.
  `Action::allowed_on_plot` lists what passes. It has no wildcard, so a new action must say.
- On other sheets the keys keep their table meaning: `H` `L` slide the column, `_` toggles the column width, `zz` centres the cursor row.

Not planned for plots (S-102):

- Mouse drag, wheel zoom and move: they belong to a mouse spec.
- SVG save: VisiData calls matplotlib. S-23 C5 defers plot export until someone asks.
- Seaborn commands (`*-ext`): Python, out by decision 18.
- `color-cycle` and the palettes: `plot_colors` replaces them.
- `disp_zoom_incr` and the character options of VisiData's canvas: the zoom factor is 2, and ratatui draws the plot.

### Plot grid (S-75)

- Option `disp_graph_grid` (default `false`). `:graph-grid` toggles it.
- S-102: option `disp_graph_labels` (default `true`). `v` on a plot (`:visibility`) toggles it. Without labels the plot takes the whole area.
- `chart::ticks` picks round ticks: steps of 1, 2 or 5 × 10ⁿ, about one per 4 rows and per 14 columns. Each tick has a label. Date axes label ticks as dates.
- `chart::grid` draws dim dotted lines only on blank cells, so points and the cursor box stay on top.
- On other sheets `v` is VisiData's multi-line rows (S-68).

### Multi-line rows (S-68)

VisiData's `v` (toggle-multiline), `zv` (resize-height-input), `gzv`
(resize-height-max) and `zj` `zk` `gzj` `gzk` (scroll-cells-down, -up, -bottom,
-top). `:height N` is the ex form of `zv`.

- `View.row_height` holds the height in lines, one per sheet. VisiData keeps a
  height per column, but its three commands set every visible column alike.
- Only the cursor row is tall, as VisiData's default `disp_multiline_focus`.
  The rows below it move down. Other rows keep one line.
- `disp_multiline_focus` false (`Theme::multiline_focus`): every row takes
  `row_height` lines. VisiData draws a row only as tall as its cells need; vdrs
  gives each row the full height, so the window maths stay uniform.
- `v` switches between 1 and `DEFAULT_ROW_HEIGHT` (4, VisiData `default_height`).
- `gzv` sets the lines the cursor row's widest cell needs, at most the table's height.
- `widget::wrap_cell` wraps a cell at spaces and cuts a longer word. Each `↵`
  (a line break in the value) starts a new line. Past the last line, the rest
  joins the last line, which ends in the truncator (VisiData `_splitcell`).
- `widget::cursor_lines`, `body_rows` and `row_at` hold the window maths.
  `clamp_view`, paging and mouse clicks use them. The last two take the focus flag.
- `View.cell_scroll` holds the lines each column's tall cells start down (VisiData's
  column `voffset`). `widget::cell_lines` draws from there, at most the cell's
  last lines; `usize::MAX` (`gzj`) shows the last lines.
- `zj` stops at the cursor cell's last lines (`cursor_cell_lines`). On one-line
  rows `zj` `zk` `gzj` `gzk` fail: `rows are one line: v makes them tall`
  (VisiData: `multiline column needed for scrolling`).
- `U` does not take a cell scroll back, as VisiData's `voffset`.
- The height is in `View`, so `U` takes it back and a copy keeps it.

### Chart arguments (S-85)

`:plot`, `:line`, `:map` and `:bar` share one argument grammar with `:pivot` and `:melt`.
`args::bind` (`src/exline/args.rs`) applies it; `Signature.named` declares the optional parameters.

- Required parameters come first, by position. A required parameter can also be named (`x=date`).
- Optional parameters follow, by name only: `by=`, `top=`, `agg=`.
- A list is one comma-separated token (`price,cost`). Items are trimmed. An empty or repeated item is an error.
- A token that starts with a quote is positional, so `"a=b"` is a column.
- Each error names the bad token and shows the usage on one line, as `too many arguments: z (usage: …)`.
- `top=<n>` takes 1 to 50 and needs `by=`. The default is `TOP_GROUPS` (6).
- `Action::to_ex` writes required arguments by position and optional ones by name, when they differ from the default.
  A list item with a comma, blanks at an end or no text has no ex form.

Removed forms: value columns separated by spaces (`:plot x y z`), `:bar`'s trailing aggregator, `:map`'s third positional.

### Line plot: `:line` (S-71 §2, S-85)

- `:line <x> <y,…> [by=<col,…>] [top=<n>]` makes an `Origin::Plot` with `PlotStyle::Line`. The plot keys work as on `:plot`.
- Rows that share an x become their average before binning, per series. So a bin's range is the range of those averages.
  The cursor box and the row commands still take the source rows by their own values.
- Zoomed, the view keeps the nearest point on each side of its x range (`beside`), so a line to a point out of view still draws.
- `plot_from` adds a `{y}_mean` per bin. The canvas draws a `Line` from each bin's mean to the next, plus a vertical segment from min to max.
- A null mean breaks the line.
- No key: VisiData binds `L` on a canvas to `resize-cursor-wider`.
- `:line-column` (S-64, leader `<Space>pl`) is `.` with `PlotStyle::Line`: `plot_keys` takes the style.
  No default key.

### Map: `:map` (S-71 §3, S-85)

- `:map <lon> <lat> [by=<col,…>]` makes an `Origin::Plot` with `PlotStyle::Map`. The plot keys work as on `:plot`.
- The projection is equirectangular: longitude is x, latitude is y.
- `Sheet::map_from` checks the ranges first: `map: <col> is not a longitude (−180 to 180)`, and the same for latitude.
- It bins in two dimensions: one row per (x dot, y dot, group), with mean lon/lat and `count`. Every point stays visible.
- Bounds are the data bounds plus 5 %, clamped to the world. The shorter range grows so one dot spans equal degrees in x and y.
- Layers: coastlines (`canvas::Map`) in the border color, dimmer than the `other` points, then the points and the cursor box. A layer of its own would make the box blank the points in its cells.
- Detail is `MapResolution::Low` above 90° of longitude in view, else `High`.
- The legend shows the 6 biggest groups of the whole view plus `other`. They are `PlotView.series`, so a zoom keeps their numbers and colours.
  Zoom re-bins x and y.
- The group is the `group_label` of the `by` columns, in a column named `group_name` (the names joined by `,`).
  An empty value reads `(blank)`. `:map` has no `top=`: the palette has 6 colours.

### GeoJSON shapes: `.` `g.` (S-96)

As VisiData's `GeoJSONMap` (`plot-row`, `plot-rows`).

- On a sheet whose source has a geometry column ([readers](readers.md)), `.` and
  `g.` push a map of the cursor row's geometry or of every row's
  (`App::shapes`). On other sheets the keys keep their plot meaning.
- `Sheet::shapes_from` reads the geometry, the label and the group, at most
  `GEO_MAX` (10,000) rows. The title says how many more it leaves out.
- It parses each geometry once into a `Shape`: lines (polygon rings too), points, a
  bounding box and the parent row id. `PlotView.shapes` holds them; the frame draws
  them each time.
- The style is `PlotStyle::Shapes`: dim coastlines, then each shape's lines and
  points, then the cursor box. Polygons are not filled.
- A label shows the cursor column's value at the middle of each shape's bounding box.
- The first key column gives the colours, as `by=` on `:map`: the 6 biggest groups
  get a colour, the rest one dim colour.
- Bounds are those of `:map` (`map_bounds`). Coordinates outside ±180 / ±90 are
  refused: `map: <col> is not longitude and latitude`.
- A zoom only moves the view: the shapes are in memory. `_` goes back to the
  first view. `s` `u` `Enter` take the rows whose shape has a point in the box.

### Bar charts: `:bar` (S-23 C2, S-71 §4, S-85)

- `Origin::Bars { parent, label, values, rest, horizontal }`, drawn by `BarsWidget`. `rest` names the `other` series.
  ratatui's `BarChart` has no negative bars, so `BarsWidget` draws the cells itself (`BarScale`).
- `:bar` with no argument on a frequency sheet draws its first 1000 (value, count) rows in order, horizontally (`Sheet::bars_from`).
  A binned `F` gives a histogram.
- `:bar label value` on any sheet draws one bar per row from the first 1000 rows in view order (`Sheet::bar_columns_from`).
- `:bar label v1,v2` draws grouped bars with a legend.
- `:bar label v… agg=<agg>` groups rows by the label. Bars sort biggest first.
  Any `+` aggregator works; another name fails with `unknown agg: <name>`.
  `count` and `distinct` also take text columns. Without `agg=`, a repeated label still gets one bar per row.
- `by=<col,…>` gives a bar per label and group (S-77 §4), with `sum` unless `agg=` says otherwise. `top=` limits the groups.
  A label with no value in a group has a null there, not 0.
- With a negative value, a zero line shares the area between both sides, on one scale. Negative bars go left, or down in grouped bars.
  A single series draws them in the error color (`bool_false_fg`). Grouped bars keep the color of their series.
- A null has no bar and no number.
- `Enter` opens the rows of the source sheet that have the cursor bar's label (`App::dive_bar`).
  On a bar of a frequency table it opens the rows of that bin, as `Enter` on the table does. If the source sheet is closed, it fails.
- Upright bars show each label whole, or cut at a third of the width. A label that would touch another is left out. The cursor bar's label always shows.

Superseded: `:hist`, removed by S-77. Use `F` with `numeric_binning`, then `:bar`.

### Bar navigation (S-86 §5)

A bar sheet used to draw bars from its first row until the area was full, and drop the
rest with no sign. VisiData has no bar charts, so the keys follow the plot sheet.

- The cursor bar is the sheet's row cursor; the first bar in view is its row offset.
  `SheetState.bar_width` is the zoom: each bar's size in cells (upright bars) or rows
  (horizontal bars). `None` shares the area among the bars, at least 2 cells or 1 row.
- `widget::bars_fit` gives the width, how many bars fit, and the first bar in view: the
  row offset, moved so the cursor bar shows and the view stays full at the last bar.
  `BarsWidget`, `App::bars_dispatch`, the status line and the preview title all use it.
- `App::bars_dispatch` (`src/app/plot.rs`):

| Key | Horizontal bars | Upright (grouped) bars |
|---|---|---|
| `j` `k` | next / previous bar | next / previous bar too: the row cursor is the cursor bar |
| `h` `l` | the table's meaning | previous / next bar |
| `gg` `G` | first / last bar | first / last bar too |
| `gh` `gl` | the table's meaning | first / last bar |
| `+` `-` | wider / narrower bars, at least 1 | the same |
| `_` | the default width again | the same |

- The cursor bar's label shows in the header-cursor colors; a single-value bar also in
  the cell-cursor color.
- The status line: `<label> · <values> · 3 of 120 · bars 41–80 of 120`, then the keys.
- A bar sheet holds at most 1000 bars (`BARS_MAX`). Past that, its name ends with `(first 1,000 of 4,250)`.

Decisions (S-71 §6):

- No pie charts: ratatui has no pie widget, and readers compare lengths better than angles.
- No stacked bars: grouped bars come first.
- No `plot_marker` option: braille is the densest marker. Half-block fits a density map, not a general option.
- No ratatui `Chart`: it has no cursor box and no zoom, so vdrs keeps its own axes on the `Canvas`.

## Conditional formatting (S-27)

All rules are per sheet, display only and undoable. Derived sheets start without rules (decision F1).
`:export` and `:save` ignore them. `:mksession` writes them.

### Predicate colors (S-27 A)

- `:color <col|*> <sql predicate> <style>` pushes a `FormatRule { column, pred, style }` onto `View.formats` (`src/sheet/view.rs`).
- Each predicate becomes a `__vdrs_fmt_N` Boolean column of the window plan only (`FMT_PREFIX`). Polars computes it with the window, so cost is O(window).
  These columns never reach saves, exports or the plan text.
- `*` paints the whole row; a column name paints the cell.
- `<style>`: `red`, `bold`, `fg=#ff8800`, `bg=yellow,bold` (`theme::parse_style`, `theme::parse_color`). Named colors map through the theme.
- `@<column>` takes each row's style from that column's text (S-69). `:color-cell-from-col` and `:color-row-from-col` build such rules.
- Precedence: cursor > selection > rules (last wins) > Lua renderer style > base theme. Selected rows keep a visible marker.
- Renaming a column moves a cell rule to the new name. The rename is refused when a predicate reads the column.
- `:nocolor [col|*]` clears a column's rules, the row rules, or all rules.
- With `NO_COLOR`, colors become reverse video.

### Color scales and data bars (S-27 B)

- `:scale <col> [low high]` and `:databar <col>` push a `ScaleRule { column, colors, range }` onto `View.scales`.
- A background job computes the range with `Sheet::column_range` over the view. The rule lands with the job (`JobDone::Scale`).
- Values outside the range clamp. Nulls stay unpainted.
- A scale interpolates the cell background in RGB (`widget.rs`). Text turns black or white by luminance.
- A data bar fills the cell in eighth blocks (`▏` … `█`).
- A second rule of the same kind on one column replaces the first.
- Decision F2: data bars are `:databar`, because `:bar` is the bar chart.

### Data bars with negative values (S-75)

`widget::bar_span` places each bar:

- All values ≥ 0: from the left edge.
- Values on both sides of 0: from 0. Negative bars grow left in `bool_false_fg`; positive bars grow right in `num_fg`.
- All values ≤ 0: the mirror of the first case, red, from the right edge.
- A right-anchored part cell rounds to `▕` or `▐`, the only right-edge block glyphs.

### Lua renderer styles (S-27 C)

- A `vd.register_renderer` `render` returns a string, or a table `{ text, fg, bg, bold, italic, underline, reverse }` (`plugins::api::styled`).
- The result is a `widget::Rendered`, memoized per value like plain text.
- The style patches the theme under `:color` and `:scale`. Cursor and selected rows never take it. Unknown colors drop.

## Float precision (S-32)

- `ColumnFormat::Precision` in `View.column_formats` holds the decimals of a float column. It follows renames, sessions (`:precision col N`) and `"` copies.
- `widget::float_digits` picks the column's precision, else `Theme.float_digits` from `disp_float_fmt`, else the 15-significant-digit text (`widget::float_text`).
- `disp_float_fmt` accepts `%.Nf` and `{:.Nf}`. Other text is a load error.
- Keys: `Alt++` and `Alt+-` (`App::precision` in `src/app/actions/view.rs`, `Sheet::set_precision`).
  Unset starts at 2 ± 1, as VisiData's `{:.2f}`. Then ±1, clamped to 0..=15. The toast reads `col: 3 decimals`.
- A column with a rich number `fmtstr` (S-36 B) changes that format's decimals instead.
- Other non-float columns refuse: `precision: Total is str (float columns only)`.
- On a date or datetime column, `Alt++` and `Alt+-` cycle VisiData's date formats `%Y` … `%S%.6f` (`Sheet::cycle_date_fmt`). A date stops at `%d`.
- `:precision [N]` sets the cursor column; no `N` clears it.
- The columns sheet `fmtstr` shows `%.Nf` and writes back `%.Nf`, `{:.Nf}` or empty.
- Each change is one undo step (`Sheet::display_change`). VisiData does not undo `fmtstr`.
- The aggregator footer and selection stats follow the column's precision.

Decisions:

- P1: precision changes the display only. `:save`, `:export`, `y` and `Y` keep every digit, because VisiData's rounding on save loses data.
- P3: the default stays the 15-digit text. VisiData's 2 decimals is one `disp_float_fmt` line away.

## Data options, widths, dates and xlsx colours (S-38)

### `:set` (S-38 A)

- `:set <option> [value]` changes any registry option for this run. No value shows the current value. `init.lua` is never written.
- Values go through `options::check`, the same parser as `vd.option`.
- Sessions write `:set numeric_binning …` and `:set histogram_bins N` before each `F` that used them. The user's values come back after the restore (`lua.md`, Sessions). VisiData keeps the replayed ones.
- An `init.lua` hot reload and `:trust` keep them (`Plugins::reload`).

### Copies keep widths (S-38 B)

- `Sheet::copy_from` and `Sheet::dup_selected_from` (`"`, `g"`) seed `SheetState.width_floor` from the parent's measured widths.
- `refresh_widths` never goes below a floor. Freq, pivot and other derived sheets do not inherit floors, because their columns are new.

### `@` keeps the time (S-38 C)

- `@` casts a text column to `Datetime[μs]` when the loaded rows hold a time, else to `Date` (`src/sheet/cast.rs`).
  Deciding from the loaded window keeps dispatch scan-free; `@` warns when not all rows were loaded.
- `cast::TIME_OF_DAY` reads `H:MM[:SS][.fff][ ]a|p`. Fractions and zones are ignored.
- `@` on a datetime column keeps it. Sessions write the type picked (`:type datetime` or `:type date-only`).
- A datetime column made by `@` shows `%Y-%m-%d`. A date `fmtstr` overrides it.
- Sort and `describe` use the full value. `F` groups by the shown text, so it still counts days.

### xlsx colour columns (S-38 D)

- Option `xlsx_meta_columns` (default `false`). The xlsx reader adds `X_fontColor` and `X_fillColor` after each column `X` (`src/reader/xlsx.rs`).
- Values are resolved `AARRGGBB` text from calamine's `worksheet_style`, null when the cell sets no colour. A fill counts only with a pattern.
- Styles key on worksheet position, so a table that starts past A1 still lines up.
- Only `.xlsx` has styles. xls, xlsb and ods give null colour columns.
- `ReadOpts.xlsx_meta` records the read. Sessions set the option around `:open`. `:export` refuses the sheet.
- Decision D5: vdrs shows the resolved colour, not openpyxl's raw theme index. VisiData parity is not a goal, and ARGB is easier to filter.

## Row view, text files, archive loaders (S-75)

These S-75 items are outside display; they are listed here so the spec ID resolves.

- Row view: `<CR>` on a sheet with no other dive opens the cursor row as `key`/`value` rows (`Sheet::open_cell_row`, VisiData `open-row`).
- Text files: `SourceKind::Txt` reads a row per line into a `text` column (`src/reader.rs`, `reader/text.rs`).
  `detect` picks it for `.txt` `.text` `.log` `.md` and names without an extension. `--format txt` forces it.
  A first line with a tab reads as TSV. A NUL in the first 8 KiB refuses the file as binary.
  Decision: unknown extensions do not fall back to text, because VisiData reads them with their own loaders.
- Archive members: `<CR>` on a member that a Lua loader claims copies it to a tempfile and runs the loader (`plugins::loaders::open_member`). The sheet keeps the tempfile.

## Native GUI groundwork (S-37)

The TUI stays the main frontend and the test reference. P0 ships because it helps the TUI alone. Decision K1 picked egui for a later GUI.

### P0a: own input types

- `src/key.rs` owns `KeyCode`, `Mouse` and `MouseKind` (`Click`, `ScrollUp`, `ScrollDown`).
- `Key::from_event` and `Mouse::from_event` are the crossterm edge. They return `None` for key releases, keys without a `KeyCode` and other mouse events. The app loop drops those.

### P0b: own style type

- `src/style.rs` has `Color`, `Modifier` and `Style` with ratatui's builder names.
- The theme, `parse_style`, `parse_color`, `:color` rules and `Rendered.style` use them. Render code converts at buffer writes with `into()`.
- `theme::downgrade` still works on the ratatui buffer. `Color::from_ratatui` reads a built-in bar span back for Lua.

### P0c: options registry and options sheet

- `options::OPTIONS` lists each `Opt { name, kind, default, apply, help }` (`src/options.rs`). `options::check` validates and normalizes.
- `vd.option` and `:set` both check through it. `Apply::Start` options (`keymap`, `leader`, `mouse`) apply from the next start.
- `O` / `:options` opens the options sheet (`src/app/optsheet.rs`). `e` or `Enter` sets a value; a bool flips. `d` resets to the default.
- `z<C-s>` writes `options.lua` next to `init.lua`. It loads after `init.lua` and before `macros.lua`.
- Every option is global. There is no scope column.

### P0d: command catalog

- No new registry type. The longname comes from `Action::NAMED` and `to_ex`, the help from the chord's `desc`, the keys from the live keymap.
- `keymap::menu_path` reads VisiData's menu paths from `src/menu.tsv`. `scripts/gen_menu.py` builds that file from VisiData's `addMenuItems`; rerun it when VisiData's menus change.
- The help sheet (`z<C-h>`) shows the menu path while a key keeps its default action.

## Open

- S-23 A: `vd.option("sidebar_width")` is not built; the sidebar is fixed at 35 %. The help page does not scroll.
- S-23 B: per-pane cursors on one sheet; build only if asked.
- S-23 C5: `:export` of a plot as a Polars or vega-lite snippet; build only if asked.
- S-37 P0c: `zO` per-sheet options waits for a per-sheet option.
- S-37 P1–P4 (core/frontend split, GUI shell, GUI plots): gated on a GUI decision. None of `GridModel`, `Effect` or a `gui` feature exists.
- S-37 P0b leftover: bars and Lua sidebar pages keep ratatui `Span`/`Line` as data (`plugins::Segments`) until P1.
- S-38 C4: VisiData shows `#ERR` for a date column's sum, mean and stdev. vdrs leaves them empty, so replay case `describe` stays quarantined.
- S-38 D3: replay cases `xlsx-color-cells` and `issue2988` stay quarantined over raw-versus-resolved colours.
- S-54, S-59: column separators (VisiData pads each column and draws `│`) are not built. A `vd.bars.top` table API and hiding the title bar on an empty result are not built.
- S-71: the binary-size cost of ratatui's map data is not measured, and `:map` is not behind a cargo feature. Country borders are missing.
- S-71: the job progress bar (`LineGauge`) is not built. No source reports a percent yet; it waits for a background read with known size. The status line shows a spinner instead.
