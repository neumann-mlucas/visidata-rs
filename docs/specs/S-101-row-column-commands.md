# S-101: Row, column and special-sheet commands

**Author:** neumann-mlucas
**Status:** Proposed
**Date:** 2026-12-22
**Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

## 1. Overview

This spec adds the small commands of the
[parity report](../research/2026-12-22-visidata-parity.md), §4.3 and §4.4.
Each one gets VisiData's name and VisiData's key, if VisiData has a key for it.

Out of scope:

- Slide rows, and the rename or delete of files from a directory sheet. Each gets its own spec.
- `z;` (the shell column): it shipped with S-99.

### 1.1 Corrections to the report

The code already has these, so they need no work:

- `zs` and `zu` on the describe sheet.
- `Enter`, `g-` and `join-cols` on the columns sheet. `g-` hides the selected
  columns there. It hides uniform columns only on other sheets.

The report says that `z` + arrows keeps the cursor in place. It does not: VisiData moves
the cursor with the view.

## 2. Rows

| Command | Key | Meaning |
|---|---|---|
| `select-random <n>` | | select `n` random rows of the sheet; rows already selected stay selected |
| `random-rows <n>` | | open `n` random rows as the sheet `<name>_sample`, in sheet order |
| `select-around-n <n>` | | also select the `n` rows before and after each selected row, in view order |
| `select-duplicate-rows` | | select each row that repeats an earlier row: by the key columns, or by all visible columns if there are no keys |
| `select-error-col`, `select-error` | | select rows whose cast failed, in this column or in any visible column |
| `sysedit-selected` | `g<C-o>` | edit the selected rows in `$EDITOR` |

- `random-rows` stores the chosen row ids. A refresh or an export gives the same rows.
- vdrs has no error cells. A failed cast is the only error that
  `select-error` finds. VisiData also finds errors of expressions.
- `sysedit-selected` asks for a format, with `save_filetype` as the default. It
  writes the visible columns of the selected rows to a temporary file. After the
  editor closes, it matches columns by name and rows by position. It writes only
  the changed cells, as one undo step.
- If the edited file has another number of rows, `sysedit-selected` changes
  nothing and says so. VisiData pairs the rows that remain, so one deleted
  line moves values to the wrong rows.

## 3. Columns

| Command | Key | Meaning |
|---|---|---|
| `setcol-freeze` | `z'` | put a frozen copy in the column's place; the original becomes `<name>_unfrozen` and is hidden |
| `addcol-split <regex>` | | add a list column: the cell's text split at each match |
| `setcol-format-enum <k=v …>` | | show `v` for a cell whose text is `k` |
| `scroll-cells-left`, `scroll-cells-right` | `zh` `zl` | scroll the column's text by its width less 2 |
| `scroll-cells-leftmost`, `scroll-cells-rightmost` | `gzh` `gzl` | scroll the column's text to its start or end |
| `scroll-up`, `scroll-down`, `scroll-left`, `scroll-right` | `z` + arrows | move the view and the cursor by `scroll_incr` rows or columns |
| `scroll-leftmost`, `scroll-rightmost` | | put the cursor column at the left or right edge |
| `resize-col-max-all`, `resize-cols-max-all` | | widen to the longest value of all rows, not only the rows on screen |
| `save-col <file>`, `save-col-keys <file>` | | save this column, or the key columns and this column |
| `syscopy-colname` | | copy the column's name to the system clipboard |

- **Freeze.** `z'` uses the same copy as `'`, which stays live (S-46). The two
  differ from VisiData only if the user edits the original afterwards. `z'` hides
  the original, so that case is rare.
- **Split.** `:` stays the ex line, although rule R-d in
  [keys](../subsystems/keys.md) gives it to `addcol-split`. All of vdrs's ex
  commands depend on `:`. The new column is `<name>_re`, as in VisiData, and `(`
  expands it. The new option `regex_maxsplit` (default 0, no limit) caps the splits.
- **Value map.** It changes the display, not the data, as a `fmtstr` does.
  Sort, filter and save use the real value. A value that is not in the map shows
  as it is. `v` can't hold a space, as in VisiData.
- **Scroll direction.** Each arrow moves the view in its own direction. In
  VisiData, `scroll_incr` is -3 and `scroll-left` subtracts it, so its `z<Left>`
  moves right.
- The `z` arrows use the option `scroll_incr`, which the mouse wheel already
  has (default -3). vdrs ignores its sign, so it never reverses the direction.

## 4. Memos

| Command | Key | Meaning |
|---|---|---|
| `memo-cell <name>` | `<A-m>` | store the cell's typed value under a name |
| `open-memos` | `<A-S-m>` | open the sheet of memos: `name` and `value`, both editable |

A memo is useful only if an expression can read it. In VisiData, the name works
in any Python expression. In vdrs, a name in an SQL expression that matches no
column but matches a memo becomes the memo's value.

- vdrs replaces the name when the user enters the expression. The plan, the
  exported script and a macro then hold the value. A later change of the memo
  does not change old columns.
- A column always wins over a memo of the same name.
- Memos last until exit. `:mksession` does not store them.

## 5. Special sheets

### 5.1 Columns sheet

| Command | Key | Meaning |
|---|---|---|
| `join-sheets-cols` | `&` | join the sheets of the selected columns, with those columns as the join keys |
| `join-cols-<type>` | | the same, without the question for the join type |
| `type-customdate-selected` | `gz@` | set a date format on the selected columns |
| `type-floatsi-selected` | `gz%` | set the type on the selected columns |

`join-sheets-cols` pairs the columns by their order on each sheet. It refuses a
different number of columns per sheet. It does not change the sheets' own keys.

### 5.2 Sheets list

These act on the selected sheets:

| Command | Key | If no sheet is selected |
|---|---|---|
| `reload-selected` | `g<C-r>` | reload all sheets on the list |
| `columns-selected` | `gC` | say so |
| `save-selected` | `g<C-s>` | say so |
| `cancel-rows` | `gz<C-c>` | say so |
| `cancel-row` | `z<C-c>` | acts on the cursor row, not on the selection |

- `reload-selected` asks once if a sheet has unsaved edits.
- `save-selected` follows the rules of `:save-all` for several sheets (S-100).

### 5.3 Describe, directory and pivot sheets

| Sheet | Command | Key | Meaning |
|---|---|---|---|
| Describe | `dive-cell` | `z<CR>` | open the source rows that `zs` selects; an empty statistic refuses |
| Directory | `sysopen-row` | `<C-o>` | open the file in `$EDITOR` |
| Directory | `sysopen-rows` | `g<C-o>` | open the selected files in `$EDITOR` |
| Directory | `copy-row` | `y` | copy the file into a directory |
| Directory | `copy-selected` | `gy` | copy the selected files into a directory |
| Pivot | `addcol-aggr <agg>` | | add a column with another aggregator of the current column's source |

- A copy asks for the target directory, runs as a job, and shows a count.
- A copy never overwrites. If a target file exists, vdrs skips it and names it.
  VisiData replaces the file without a question.
- `y` on a directory sheet yanks the row today. `Y` still copies the row as text.

## 6. Sheet stack

| Command | Key | Meaning |
|---|---|---|
| `jump-sheet-1` … `jump-sheet-10` | `<A-1>` … `<A-0>` | go to that sheet |
| `jump-sheet <name>` | | go to a sheet by name, with completion |
| `jump-first` | `g<C-^>` | go to the bottom sheet of the stack |
| `open-source-next`, `open-source-prev` | `g>` `g<` | replace this sheet with the next or previous one of its parent list |
| `rename-sheet <name>` | | rename the sheet |
| `guard-sheet`, `guard-sheet-off` | | ask before this sheet closes, also without edits |

- A sheet's number is its place among the open sheets, in the order they were
  opened. The sheets list shows it. VisiData also counts closed sheets, so its
  numbers have gaps.
- `g>` and `g<` work under a file of several tables and under a directory sheet.
- `:rename` keeps its meaning: it renames the current column.

## 7. Non-goals

- `cache-col`, `cache-cols` (`gz'`): Polars computes each column when it needs it.
- `setcol-formatter`: its choices are Python formatters.
- `zO`, options for one sheet: [keys](../subsystems/keys.md) records it as out.
- `quitguard`: vdrs always asks about unsaved edits.
- `jump-sheet-11` to `jump-sheet-20`: `jump-sheet <name>` covers them.
- `sysopen-mailcap`: on request.

## 8. Design

- Row commands compute row ids in a job, then use the existing selection and
  `dup_selected_from` code. No new plan step is needed.
- `setcol-format-enum` is a per-column map in `View`, next to `fmtstrs`. The code
  that formats a cell for the screen reads both.
- Horizontal cell scroll is a second offset in `View`, next to `cell_scroll`.
- Commands of one sheet kind go through that sheet's dispatch, as
  `columns_dispatch` does today. Default keys on other sheets do not change.
- `sysedit-selected` uses `save.rs` to write the file, the readers to read it,
  and one `SetCells` step per changed column.

## 9. Cost

| Step | Size |
|---|---|
| 1. Rows (§2), without `sysedit-selected` | S |
| 2. Columns (§3) | M |
| 3. Sheet stack (§6) | S |
| 4. Special sheets (§5) | M |
| 5. `sysedit-selected` | S |
| 6. Memos (§4) | M |

Each step is one commit and works alone.

## 10. Open questions

1. **Does `:` stay the ex line?** Recommended: yes.
2. **Does `z'` make a live copy, as `'` does?** Recommended: yes. The
   alternative stores all values of the column, which costs memory on a big file.
3. **Do SQL expressions read memos (§4)?** Recommended: yes. Without this, drop
   memos: a stored value that nothing reads has little use.
4. **Do `y` and `gy` copy files on a directory sheet?** Recommended: yes, and
   never overwrite.
5. **Does `sysedit-selected` refuse a changed number of rows?** Recommended: yes.

## 11. Verification plan

- **Replay:** `format-enum`, `format-enum-freeze`, `gMelt`, `outer-join-1`,
  `describe-through`, `issue3223-dive` and `issue3223-nostat` get past the
  commands they stop on today. Raise `MIN_PASS` by the number that pass.
- **UI:** a `Harness` test per command, through its key or its ex line.
- **Keys:** some commands belong to one kind of sheet. A test checks that their
  keys keep today's meaning on other sheets.
- **Properties:** with nothing selected, `select-random n` selects exactly `min(n, rows)` rows.
  `select-duplicate-rows` selects the rows that `:dedupe` removes.
- **Files:** copy tests use a temporary directory. One test checks that an
  existing target keeps its content.
- **Editor:** a fake `$EDITOR` script changes one cell, no cell, and the number of rows.
