# S-75 — Key columns, archive loaders, text files, row view, plot grid, data bars

Status: **built 2026-12-07**.
Depends on: S-27 B (`:databar`), S-40 C (Lua loaders), S-42 D (archives), S-67 §4 (directory sheet), S-71 (plots).

## 1. Why

A user's pass found these gaps:

- Key columns look like any other column once they move to the left.
- `<CR>` on an archive member skips the Lua loaders in `init.lua`.
- A `.txt` file (and any unknown file) has no reader, so the directory sheet can't open it.
- `<CR>` on a plain table does nothing. VisiData opens the row.
- Plots have no grid.
- `:databar` measures from the column's min, so with negative values 0 draws as a bar.

## 2. Design

### 2.1 Key columns

- Key columns are pinned: they stay on screen while the other columns scroll.
  `View::pinned` is the larger of the frozen count and the shown key count.
- A `║` divider follows the key columns (VisiData `disp_keycol_sep`). The `zs`
  divider `│` follows the frozen columns when there are more of them.
- A key column's name is bold italic in theme color `key_fg` (VisiData `color_key_col`).
  The cells keep their type colors.

### 2.2 Archive members through Lua loaders

- If a Lua loader claims the member's name, `<CR>` copies the member to a tempfile and
  runs that loader on it (`plugins::open_member`), on the UI thread, as `:open` does.
- The member's sheet keeps the tempfile.
- The built-in path passes the list's `header` option, as other parts do.

### 2.3 Text files

- `SourceKind::Txt`: a row per line in a `text` column (VisiData `TextSheet`).
- `detect` gives `Txt` for `.txt` `.text` `.log` `.md` and a name without extension.
  `--format txt` reads any file this way.
- VisiData falls back to `open_txt` for every unknown extension. vdrs doesn't: an
  unknown extension (`.conllu`, `.fec`) is a format VisiData reads with its own loader,
  so a text sheet would be wrong, and replay would compare it as a failure.
- A first line with a tab reads as TSV (VisiData `open_txt`).
- A NUL byte in the first 8 KiB refuses the file as binary.

### 2.4 Row view

- `<CR>` on a sheet with no other dive opens the cursor row as `key`/`value` rows,
  one per column, named `sheet[rowkey]` (VisiData `open-row` on a table).
  It reuses `Sheet::open_cell_row`.

### 2.5 Plot grid

- Option `disp_graph_grid` (default false), toggled by `v` on a plot and `:graph-grid`.
  VisiData's `v` on a plot toggles its labels; vdrs has no label toggle. On other sheets
  `v` stays free for VisiData's multi-line rows (S-68).
- Ticks are round numbers: steps of 1, 2 or 5 times a power of 10, about one per
  4 rows and per 14 columns. Each tick has a label. Date axes label ticks as dates.
- Grid lines are dotted and dim. They draw only on blank cells, so points and the
  cursor box stay on top.

### 2.6 Data bars with negative values

- All values ≥ 0: as before, from the left edge, `lo` empty.
- Values on both sides of 0: the bar grows from 0, left for a negative value, right for a
  positive one. Negative bars use `bool_false_fg` (red), positive ones `num_fg` (blue).
- All values ≤ 0: the mirror of the first case, red, from the right edge.
- A right-anchored part cell rounds to `▕` or `▐`: no other right-edge block glyphs exist.

## 3. Out

- `regexp_replace` in SQL expressions: `:subst` covers the column case.
- A QQ plot: see S-76 if it is written.

## 4. Plan

1. Key columns. — verify: Harness test: `║` after the key, key stays on screen after scrolling.
2. Archive loader. — verify: Harness test: a zip member through a Lua loader.
3. Text files. — verify: Harness test: `.txt` opens as lines, a tab line as TSV.
4. Row view. — verify: Harness test: `<CR>` gives `key`/`value` rows.
5. Plot grid. — verify: Harness test: `v` draws `┊`, again removes it; unit test for `ticks`.
6. Data bars. — verify: unit test for `bar_span`; Harness test of a mixed column.
7. Guide and S-15. — verify: `just check`.
