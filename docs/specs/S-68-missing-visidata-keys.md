# S-68 — VisiData default keys that vdrs leaves unbound

Status: **tiers 1 and 2 built 2026-12-05**; `w` built in S-77 (2026-12-08); tier 3 built except `v`, `zv`, `gzv` (§5–§7); `zZ` built with S-65 §3.2 (2026-12-11).
Depends on: S-04 (keymap), S-26 §0 (default keys are VisiData's), S-65 (`disp_splitwin_pct`),
S-67 (directory sheet, for `` ` ``).

## 1. Why

`docs/visidata-parity.md` §2.1 compares VisiData's `addCommand` keys with `Keymap::defaults`.
A recheck on 2026-12-04 against VisiData `develop` @ `68d8ac31` finds the keys below still
unbound on a table sheet. S-46, S-50, S-51 and S-61 bound the rest of that list
(`g Ctrl+S`, `gS`, `z#`, `g_`, `z_`, `gz_`, `z-`, `zEnter`, `gzEnter`, `gF`).

Keys that VisiData binds only on a canvas, a text sheet or a Python-object sheet are
left out: `gt`/`zt` on `TextCanvas`, `v`/`zj`/`zk`/`zh`/`zl` on `Canvas`, `zv` on
`PyobjSheet`. VisiData's table-sheet `gt`, `zt`, `v`, `zv` and `gzv` are in this spec.

## 2. Rules

- Each key gets VisiData's key and longname. The longname becomes the ex name (`:go-row-number`).
- Each command follows "Adding a command" in `CLAUDE.md`: action, ex form, route, keymap,
  Harness test, guide row, S-15 row, `vd_replay` longname.
- A command that VisiData runs over Python rows runs over the Polars plan or the
  materialized window, as its neighbours in vdrs do.

## 3. Commands

Cost is in days. It includes the test, the guide row and the replay translation.

### 3.1 Tier 1: cheap, used often

| Key | Longname | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `zr` | go-row-number | Moves the cursor to row N. 0-based; a negative N counts from the end. | As `zc` (`StartGoColInput`). | 0.25 |
| `z[` `z]` | sort-asc-change, sort-desc-change | Changes the sort level of the current column. Higher sort levels stay. | Replace the column's entry in `View.sort`, or append it. | 0.25 |
| `gz[` `gz]` | sort-keys-asc-add, sort-keys-desc-add | Adds all key columns to the current sort. | As `g[`, appending. | 0.25 |
| `gt` | stoggle-rows | Toggles the selection of every row. | Selection set difference over the view's row ids. | 0.25 |
| `zt` `gzs` `gzu` `gzt` | stoggle-before, select-after, unselect-after, stoggle-after | Toggles the rows above the cursor. Selects, unselects or toggles the rows from the cursor to the bottom. | As `zs` / `zu` (`SelectBefore`). | 0.5 |
| `g,` | select-equal-row | Selects rows whose shown values equal the current row in every shown column. | As `,` over all shown columns: one Polars filter on display text. | 0.5 |
| `z,` `gz,` | select-exact-cell, select-exact-row | As `,` and `g,`, but compares typed values, not shown text. | The `,` filter on the typed column. | 0.25 |
| `Ctrl+Left` `Ctrl+Right` | go-left-page, go-right-page | Scrolls one screen of columns. | As `<` `>` over the column window. | 0.25 |
| `Q` | quit-sheet-free | Closes the sheet and frees its memory. | `q`, and the sheet leaves the closed list, so `gU` and `gS` no longer offer it (VisiData removes it from `allSheets`). | 0.1 |
| `gU` | undo-last-quit | Opens the last closed sheet again. | `gS` already keeps closed sheets; push the newest back. | 0.25 |

### 3.2 Tier 2: columns and types

| Key | Longname | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `gza` | addcol-bulk | Adds N empty columns. | `za` N times as one undo step. | 0.25 |
| `zi` | addcol-incr-step | Adds a row-number column with step N. | `i` with a step (`int_range * step + base`). | 0.25 |
| `gzi` | setcol-incr-step | Sets the current column of the selected rows to a sequence with step N. | `gi` with a step. | 0.25 |
| `z=` | setcell-expr | Sets the current cell from an expression on its row. | `g=` limited to the cursor row id. | 0.5 |
| `z@` | type-customdate | Sets a date type with a parse format. | `str.to_date(format)` / `to_datetime`; the format also becomes the column's `fmtstr`. | 0.5 |
| `z%` | type-floatsi | Reads numbers with SI suffixes: `1.2k`, `3M`, `5u`. | A Polars expression: split the suffix, multiply by its power of ten. Displays back with the suffix. | 0.5 |
| `w` | addcol-window | Adds a list column: N rows before, the row, and M rows after. | `concat_list` of `shift(k)` for k in −M..N, in view order. Works with `(` and aggregators. | 1 |
| `zF` | freq-summary | Opens one row: total row count and selected row count. | A one-row sheet from the view height and the selection size. | 0.5 |
| `gI` | describe-all | Opens a describe sheet for every column of every sheet on the stack. | `I` per sheet, concatenated, with a `sheet` column. | 0.5 |

### 3.3 Tier 3: meta sheets and layout

| Key | Longname | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `Ctrl+P` | open-statuses | Opens the history of status messages. | Keep the toasts in a ring of 200; show them as a sheet (time, sheet, text). | 0.5 |
| `Ctrl+E` `gCtrl+E` | error-recent, errors-all | Opens the last error, or all errors. | The same ring, errors only. vdrs has no traceback: the error text and the command that failed. | 0.25 |
| `zCtrl+E` | error-cell | Opens the error of the current cell. | The `#ERR` text of the cell (S-44). | 0.25 |
| `Ctrl+T` | threads-all | Opens the running background jobs. | A sheet of `jobs.rs` entries: kind, sheet, start time, progress. `Ctrl+C` there cancels one. | 0.5 |
| `zZ` | splitwin-input | Asks for the size of the split pane in percent. | Sets `disp_splitwin_pct` (S-65 §3.2). | 0.25 |
| `gO` | open-config | Opens the config file. | Opens `init.lua` in `$EDITOR`, then reloads it, as hot reload does. | 0.25 |
| `v` | toggle-multiline | Shows every cell on as many lines as its text needs. | The widget draws rows of variable height. The window maths (`clamp_view`, page keys) change. | 2 |
| `zv` `gzv` | resize-height-input, resize-height-max | Sets a fixed row height, or the height of the tallest cell. | Needs `v` first. | 0.5 |

### 3.4 Out

| Key | Longname | Why |
|---|---|---|
| `gz=` | setcol-iter | Fills a column from a Python iterator. No Python runtime (direction §9.5). Lua: `vd.command` that sets values. |
| `z~` | type-any | Polars columns have one type. `~` (text) is the nearest. |
| `zO` | options-sheet | Per-sheet options: cut (direction §1, S-65 §1). |
| `z;` | addcol-shell | Runs a shell command per row. It is slow on large views and runs cell text as shell input. Lua `io.popen` covers the rare case. Revisit when a user asks. |
| `` ` `` | open-dir-parent | Belongs to the directory sheet: S-67 §4.2. |

## 4. Plan

1. Tier 1, one commit per row. — verify: a Harness test per key; `vd_replay` longnames
   translated, quarantine checked, `MIN_PASS` raised where a file starts to pass.
2. Tier 2. — verify: as step 1; a golden case for `z%` and `z@` values.
3. Tier 3 without `v`. — verify: Harness tests for each sheet.
4. `v`, `zv`, `gzv`. — verify: Harness test with a long cell; the layout property tests
   (S-57) with multi-line rows.
5. Guide and S-15 after each step. — verify: `just check`.

## 5. Tier 1 as built

- `z[` `z]` follow VisiData's `edit_ordering`. A sort column with the same direction leaves the
  sort. Sort columns after the edited one also leave. With no sort left, vdrs shows file order.
  VisiData keeps its rows in the last sorted order, because it sorts in place.
- `tests/vd_replay.rs` emulates that in-place sort: the sort columns that leave stay on as
  tie-breakers. `pr2688a`, `pr2688b` and `sortorder` pass.
- `Ctrl+Right` makes the rightmost fully shown column the first scrolled one. `Ctrl+Left` makes
  the first scrolled column the rightmost shown one. The cursor goes to the first scrolled column.
- `zr` also has an ex form with an argument: `:go-row-number -1`.
- No corpus file uses the other tier-1 longnames, so `vd_replay` has no translation for them.

Estimates: tier 1, 3 days; tier 2, 4 days; tier 3, 2.5 days plus 2.5 for multi-line rows.

## 6. Tier 2 as built

- `gza` `zi` `gzi` take their number at a prompt, or as an ex argument:
  `:addcol-bulk 2`, `:addcol-incr-step 5`, `:setcol-incr-step 5`.
- The `zi` / `gzi` step is a whole number. VisiData also takes a float step; vdrs numbers rows
  with an integer column.
- `gza` names its columns as `i` does (`A`, `B`, …). VisiData leaves them unnamed.
- `z=` sets the cursor cell through the same `SetExpr` step as `g=`, with one row id.
- `z%` and `z@` are view casts with a parse rule (`TypeCast::parse`). A later cast of the column
  replaces the rule. Both work on text columns only.
- `z%` shows plain floats. VisiData shows them with the SI suffix again; vdrs has no SI number
  format yet.
- `z@` makes a datetime when the format holds a time (`%H`, `%M`, …). The format also becomes
  the column's `fmtstr`, as in VisiData.
- `zF` and `gI` open listings: `Enter` doesn't dive from them, and `gI` has no `zs` / `zu`.
  VisiData's `gI` rows still know their sheet.
- `w` (addcol-window) is not built. Its list follows the view's row order, so it needs a plan
  step that both exports can write. A `SetCells` patch of lists would not export.

## 7. Tier 3 as built

- `Ctrl+P` keeps the last 200 messages. An error is a message that `App::fail` shows; a job
  error is one too. Other failure toasts count as plain messages.
- `Ctrl+E` and `gCtrl+E` show the error text. vdrs has no traceback.
- `zCtrl+E` explains a cell that a view cast turns into null: its text and the cast type.
- `Ctrl+T` lists the jobs. It doesn't cancel one: `Ctrl+C` cancels the active sheet's jobs.
- `gO` runs `$VISUAL`, then `$EDITOR`, then `vi`, through `sh -c`, then reloads `init.lua`.
- Not built: `zZ` needs S-65's `disp_splitwin_pct`. `v`, `zv` and `gzv` need rows of more
  than one line in the widget and the window maths.
