# S-102: Plot commands

**Author:** neumann-mlucas
**Status:** Proposed
**Date:** 2026-12-23
**Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

## 1. Overview

This spec closes the plot gaps of the
[parity report](../research/2026-12-22-visidata-parity.md), §4.5. It first fixes
the keys that act on the wrong rows. It then adds reference lines, axis ranges,
finer cursor steps, and commands for everything in view.

It applies to `:plot`, `:line`, `:map` and the GeoJSON maps. A table notes each
exception. Bar sheets do not change: VisiData has none.

## 2. Defects today

A probe pressed 40 keys on a plot of 400 rows (2026-12-23).

| Input | Today | Expected |
|---|---|---|
| `t` | selects the rows in the box | toggles them |
| `gs` `gt` | selects the 200 bins of the plot sheet and says `selected 200 rows` | acts on the source rows in view |
| `y` | copies a bin and says `copied 1 row` | sets the y range (§4) |
| `'` | adds a column to the hidden bin table | refused |
| `d` `x` | refused as read-only; no data is lost | §4, §5 |
| `+`, then `l` past the edge | the view moves, but the new part stays blank | the plot bins the new range |

The last row is not in the report. A zoom bins only the x range in view, and a
cursor move that pans the view does not bin again. The plot then hides points that exist.

**Rule for other keys.** A plot refuses each command that reads or changes the
rows or columns of a sheet, unless this spec gives it a meaning. The message is
`<command>: not on a plot`. These commands stay: sheet stack, options, help, ex
line, `:save` and `g"`. The last two give the bins as a table.

## 3. Cursor and view

| Command | Key | Meaning |
|---|---|---|
| `go-left-small`, `go-right-small`, `go-down-small`, `go-up-small` | `zh` `zl` `zj` `zk` | move the box by one screen cell |
| `resize-cursor-halfwide`, `resize-cursor-doublewide` | `gH` `gL` | halve or double the box width |
| `resize-cursor-halfheight`, `resize-cursor-doubleheight` | `gJ` `gK` | halve or double the box height |
| `go-leftmost`, `go-rightmost`, `go-top`, `go-bottom` | `gh` `gl` `gk` `gj`, and `gg` `G` | move the box to that edge of the view |
| `go-pagedown`, `go-pageup` | `<C-f>` `<C-b>` | move the view and the box by one view height |
| `reload-sheet` | `<C-r>` | bin the source again and keep the view |

`J` makes the box taller and `gJ` halves its height. The pair looks wrong, but
these are VisiData's keys.

## 4. Axes

| Command | Key | Meaning |
|---|---|---|
| `resize-x-input <min> <max>` | `x` | set the x range; not on a map |
| `resize-y-input <min> <max>` | `y` | set the y range; not on a map |
| `zoom-all-y` | `g_` | fit y to the points in the x range in view, plus 5 % at each end; not on a map |
| `set-aspect <ratio>` | `z_` | draw one x unit as long as `ratio` y units; `0` turns it off; not on a map |
| `visibility` | `v` | show or hide the axis labels and the legend (new option `disp_graph_labels`, default `true`) |

- The values use the type of the axis. A date axis takes `2024-01-31` or
  `2024-01-31T10:00`. A space separates two values.
- `min` must be less than `max`. Otherwise the command fails and the view stays.
- A map already draws both axes at one scale, so it refuses these four commands.
- `v` turns the grid on and off today (S-75). `:graph-grid` keeps that meaning
  and has no default key after this spec.

## 5. Source rows

| Command | Key | Meaning |
|---|---|---|
| `stoggle-cursor` | `t` | toggle the selection of the rows in the box |
| `select-visible`, `stoggle-visible`, `unselect-visible` | `gs` `gt` `gu` | the same three actions for all rows in view |
| `dive-visible` | `g<CR>` | open the rows in view as a sheet |
| `delete-cursor` | `d` | delete the rows in the box from the source sheet |
| `delete-visible` | `gd` | delete the rows in view from the source sheet |

- A delete is one undo step of the source sheet. The message gives the count and
  names that sheet. The plot then bins again and keeps its view.
- `U` on the plot does not restore the rows. The user goes back to the source
  sheet and presses `U` there.
- A read-only source refuses the delete, as `d` does on that sheet.
- If the source sheet is closed, these commands fail and say so, as `s` does today.
- A row counts as visible if one of its points on a series that is not hidden (§6) is in the area.

## 6. Series

| Command | Key | Meaning |
|---|---|---|
| `toggle-1` … `toggle-9` | `1` … `9` | hide or show that series of the legend |

- The legend shows the number of each series, as `1:price`. A hidden series stays
  in the legend, in a dim colour.
- The commands of §5 skip the points of a hidden series.
- `zoom-all-y` ignores a hidden series.
- On a map, a number acts on one group. The groups past the sixth share one
  entry, `other`.
- Digits are counts on other sheets (`3j`). On a plot they are not.
- The new option `plot_colors` is a list of colours for the series. Its default
  is empty: the theme's six colours, as today. It replaces VisiData's
  `color-cycle` command and its palettes.

`g.` on the columns sheet (`plot-source-selected`) plots the selected columns
of the source sheet against its key columns.

## 7. Reference lines

| Command | Key | Meaning |
|---|---|---|
| `draw-refline-x <value …>`, `draw-refline-y <value …>` | `gx` `gy` | draw a vertical or horizontal line at each value |
| `erase-refline-x <value …>`, `erase-refline-y <value …>` | `zx` `zy` | remove the lines at these values |
| `erase-reflines-x`, `erase-reflines-y` | `gzx` `gzy` | remove all vertical or all horizontal lines |

- They work on `:plot` and `:line`, as VisiData's work only on a graph.
- Values use the rules of §4.
- `gx` and `gy` suggest the middle of the cursor box. VisiData suggests the
  median, which here needs a job over all rows before the prompt can open.
- `zx` and `zy` suggest the first line. A value with no line gives a warning.
- Points and the cursor box stay on top of a line. A line outside the view is not drawn.
- The lines stay through a zoom, `_` and `<C-r>`. They close with the plot.

## 8. Non-goals

- **Mouse on a plot:** drag, wheel zoom and move go into the mouse spec with the
  other mouse gaps (report §4).
- **SVG save:** VisiData calls matplotlib. S-23 C5 already defers plot export until someone asks.
- **Seaborn commands** (`*-ext`): Python, out by decision 18.
- **Character options** (`disp_canvas_charset`, the reference line charsets, `disp_graph_tick_x`,
  `disp_graph_pixel_random`): vdrs draws through ratatui and has no use for them.
- **`disp_zoom_incr`:** the factor stays 2, VisiData's default.
- **`TextCanvas`:** VisiData uses it for drawings, not for plots.

## 9. Design

- `plot_dispatch` becomes the only way in: a sheet command that it does not take
  is refused. A method on `Action` lists what may pass. It has no wildcard, so
  each new action must say (as `Action::repeatable`).
- `PlotView` gets `hidden`, `reflines` and `aspect`. A new bin job replaces the
  frame and the ranges, and keeps these three.
- One method decides if the view left the binned range. Every command that moves
  the view calls it, so pan, page, zoom and typed ranges bin by the same rule.
  Repeated moves start one job: the last one wins.
- `rids_in_box` takes any rectangle, so the box and the view share it. It also
  takes the hidden series. With `by=`, it computes each row's group, as the bin plan does.
- A delete uses the existing delete of the source sheet, with row ids from `rids_in_box`.
- `App` reads a digit as a count only if the active sheet is not a plot.

## 10. Cost

| Step | Size |
|---|---|
| 1. Defects (§2): `t`, refused commands, bins after a pan | S |
| 2. Cursor and view (§3) | S |
| 3. Axes (§4) | M |
| 4. Source rows (§5) | S |
| 5. Reference lines (§7) | S |
| 6. Series (§6) | M |

Each step is one commit and works alone.

## 11. Open questions

1. **Does `v` toggle the labels, and the grid lose its key?** Recommended: yes.
   The key policy gives a VisiData key VisiData's meaning.
2. **Do digits toggle series on a plot, so `3l` no longer moves three boxes?**
   Recommended: yes. `L` and `gL` widen the box, which covers long moves.
3. **Do `d` and `gd` delete source rows without a question?** Recommended: yes.
   `d` on a table does not ask, and undo restores the rows.
4. **Does a plot refuse all other row and column commands?** Recommended: yes.
   This also stops `F` and `I` on a plot, which describe the bins and not the data.
5. **Does SVG save stay out?** Recommended: yes. A small writer without
   matplotlib is possible later, as its own spec.

## 12. Verification plan

- **UI:** a `Harness` test per command, through its key or its ex line.
- **Blank pan:** zoom twice, move past the right edge, and check that the bins cover the view.
- **Rows:** compare the rows of `gs`, `gt`, `gu`, `gd` and `g<CR>` with a direct
  filter of the source, with and without a hidden series and `by=`.
- **Refused commands:** press every default key on a plot. The bin table and its
  selection must not change.
- **Other sheets:** `x`, `y`, `v`, `d`, `zh` and the digits keep today's meaning on a table and on a bar sheet.
- **Types:** ranges and reference lines on an integer, a float, a date and a datetime axis.
- **Goldens:** one plot with reference lines and a hidden series.
- **Replay:** no gain. The three graph files in VisiData's tests have no golden.
