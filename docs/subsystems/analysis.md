# Data analysis and editing

This subsystem changes and summarizes the data of a sheet. It edits cells and rows, copies and pastes through a register and the system clipboard, and adds expression, lookup, bin, window and aggregate columns. It also reshapes sheets (pivot, melt, unfurl, diff), formats numbers and dates, validates edits, and computes statistics. Most changes are `PlanStep`s in the sheet's plan, so undo, sessions, `:tail` and `:export` handle them with no extra code. The user guide (`docs/index.html`, sections `change`, `columns`, `sheets`, `select`, `plot`) documents each command.

Source specs: S-07, S-12, S-18, S-21, S-22, S-35, S-36, S-69, S-70, S-76, S-77, S-88, S-89, S-90.

## Edit model (S-18)

### Edits are plan steps

Each edit is a variant of `sheet::step::PlanStep`. `PlanStep::apply` is the one place a step changes the plan.

| Step | Made by | Effect |
|---|---|---|
| `SetCol { column, value, dtype, rids }` | `e`, `:edit`, `ge`, `:setcol` | one value on a set of rows |
| `SetExpr { column, expr, dtype, rids }` | `g=`, `:setexpr` | a SQL expression on a set of rows (S-21) |
| `SetCells { column, patch }` | `gzp`, `zP`, `gzP`, `f`, fakes, merged edits | a value per row: `patch` holds `__vdrs_rid` and `__vdrs_v`, applied as one left join |
| `DeleteRows { rids }` | `d`, `gd`, `x`, `gx` | rows gone |
| `AddRows { rows }` | `a`, `ga`, `p`, `P`, paste past the last row | new rows with their own ids and positions |

- `rids` and `patch` live behind `Arc`, so up to 100 undo snapshots share them.
- Consecutive literal edits of one column merge into one `SetCells` (`PlanStep::merged` in `Sheet::insert_edit`). Reason: one join per edit overflowed the stack at about 200 edits.

### Placement: after the column's last writer

- `sheet::step::insert_point` puts an edit right after the last step that writes its column (`Derive`, `Rename`, `Currency`, an earlier edit, or the `Expand` that made it). With no writer, the edit goes first.
- `Sheet::insert_edit` also places an expression edit after the last writer of each column it reads. Then it rebuilds the plan with `Sheet::rebuild_plan` (`src/sheet/step.rs`).
- Effect: a `:derive` that reads the edited column comes later and sees the edit. Derived columns follow edits live.
- Editing a cell of a derived column pins that value: the edit sits after its `Derive`.

### Row ids and row order

- Source sheets carry a hidden `ROW_ID` column (`__vdrs_rid`, u64): the row's position in the source. `filtered_plan` drops it unless asked.
- `SetCol`, `SetExpr` and `SetCells` match rows by id, so an edit follows its row through sort and filter.
- `DeleteRows` is not applied in the step chain. `Sheet::steps_base` drops the deleted ids before the steps run, so no id renumbers, and aggregate, rank and window columns do not count deleted rows.
- `AddRows` steps stay at the front of the step list. `rebuild_plan` concatenates their rows onto the base with a position key (`__vdrs_pos`), sorts once and drops the key. Added rows sit between their neighbours in base order. `Sheet::respace_added` respaces positions when a gap runs out of f64 room.
- Added row ids start at `ADDED_RID`, so they never meet source ids after `:tail` growth.

### Types

- `Sheet::edit_value`: the typed text must fit the column as displayed (after `#`, `%`, `~`, `@`) and its base type. The value is stored in the base type. Empty input is null.
- A value that does not fit refuses the whole edit and changes nothing. Bool columns take `true`/`false`.
- `f` (`Sheet::fill_scan`) looks for nulls in the values the view shows, so a value that fails the view type counts as null. It copies the stored values by row id, in the base type.

### Which sheets take edits

- `Sheet::editable` (`src/sheet/edit.rs`) decides from `Origin`: file, `:tail`, pivot, unpivot, unfurl, `:sql`, join, Lua and cell sheets. Freq, selected-rows, copies and meta sheets refuse with `read-only: <name> is derived from <parent>`.
- A derived sheet's first edit that names rows copies its rows into memory (`Sheet::make_editable`, `SheetState.memory_base`). A new column, such as `:derive`, goes on the derived plan (S-91). The edit rules for these sheets are S-45's (see [core](core.md)).
- Copy keys work on every sheet.

### Quit guard

`q`, `:q`, `gq` and `Ctrl+Q` ask `y/N` when the sheet has edit steps that `:save` has not written (`SheetState.saved_edits`). `:q!`, `:qa!` and `:quit!` do not ask.

### Export

`:export` writes edits as literal data: Polars frames joined or concatenated, DuckDB `VALUES` lists, deletes as `is_in` / `NOT IN` on a row index. A large paste makes a large script.

### Rows in `$EDITOR` (S-101)

`g<C-o>` prefills `:sysedit-selected <format>` with `save_filetype`, or with `tsv` if an editor can't change that format.

1. `Sheet::rows_file` (`src/sheet/sysedit.rs`) saves the visible columns of the selected rows to a temporary file.
   It uses `save.rs`, always in UTF-8. Only the rows that the view shows go to the file, in view order.
2. It reads the file back at once, as the baseline. A tsv has no place for a tab, so the sheet is not a safe baseline.
3. The run loop opens the file in `$EDITOR`.
4. `Sheet::apply_rows_file` reads the file again and compares it with the baseline. It adds one `SetCells` step per
   changed column, and one undo step for all.

- Both reads give text (`ReadOpts::as_text` for csv, tsv and psv). With inferred types, one edited cell changes the type
  of a column, and then the text of every other cell.
- Rows match by position, columns by name. A column that the user removed stays as it is.
- A file with another number of rows changes nothing. A text that doesn't fit the type of its column refuses the whole edit.
- An empty cell is null, as for `e`.
- The formats are tsv, csv, psv, json and jsonl. VisiData accepts every format it can save.
- If the sheet changed before the editor opened, the edit is refused.

## Copy, paste and the clipboard (S-18)

### Register

- `App.register: Option<Register>`, with `Register { kind: RegisterKind::Rows | Cells, df }` (`src/app.rs`). One register per app, so a copy on one sheet pastes on another.
- Keys: `y` row, `gy` selected rows, `zy` cell, `gzy` current column of selected rows.
- Rows paste by column name, through the sheet's renames back to base names. A missing column is null. A column the sheet lacks is added. A type mismatch refuses the whole paste.
- The steps compute a derived column again for a pasted row, so its cells follow their formula. `Sheet::keep_copied_edits` compares each column that has edited cells with the copied values. A copied value that the steps do not give becomes a `SetCells` on the new row, next to the column's last edit. The paste stays one undo step.
- `p` / `P` paste rows after / before the cursor row. `a` adds a blank row, `ga` asks how many. `A` opens an empty editable sheet (`Sheet::open_new`).
- `zp` pastes the first register cell into the cursor cell. `gzp` cycles the register's cells over the selected rows in view order (VisiData `setcol-clipboard`).
- `zx` / `gzx` copy then null cells. `zd` / `gzd` null cells. `d` / `gd` delete rows; `x` / `gx` copy then delete.

### System clipboard out

- `src/clipboard.rs` follows VisiData's `clipboard.py`: it pipes text to a copy command. `Clipboard::pick` chooses it.
- Option `clipboard_copy_cmd` (split on spaces) or `osc52`. Defaults: OSC 52 over `$SSH_TTY`; else `clip.exe`, `pbcopy`, `wl-copy` or `xclip -selection clipboard -filter`.
- `Y` / `gY` send visible columns as TSV with a header. `zY` sends the raw cell. `gzY` sends one value per line.
- Tabs and newlines inside a value become U+001F / U+001E; nulls are empty.
- The copy runs as a job. The UI thread writes OSC 52 bytes, so they cannot interleave with a frame.
- Reason for a command, not a clipboard crate: VisiData's approach, and it works over SSH.

### System clipboard in

- Bracketed paste is on. In the table, `App::on_paste` parses TSV (CSV when no line has a tab) into the register. A first line of column names is a header. One column gives a cells register, more give a rows register.
- In a prompt, a paste inserts text.
- `zP` / `gzP` run `clipboard_paste_cmd` (no default over SSH: the last terminal paste is used). They write tab-separated lines from the cursor cell down, or into the selected rows. Lines past the last row add rows. `Sheet::paste_region` makes one `SetCells` per column, all or nothing, one undo step.
- `gP` / `:open-syspaste [filetype]` opens the clipboard text as a new sheet `syspaste`.
- Tests never touch the real clipboard: `Clipboard::Memory` under `cfg(test)`.

## Expression columns and selection (S-21)

Expressions are Polars SQL (`sql_expr`). There is no Python runtime.

| Key | Command | Effect |
|---|---|---|
| `=` | `:derive name = expr` | new column; `PlanStep::Derive` |
| `g=` | `:setexpr expr` | current column of selected rows; `PlanStep::SetExpr`. A number or time result must widen into the column's type (`edit::widens`): a float into an int column, a wider int, or a datetime into a date is refused, so no value is cut or nulled |
| `z=` | `:setcell-expr expr` | the cursor cell (S-68) |
| `z/` `z?` | — | next / previous row where a predicate holds |
| `z\|` `z\` | `:select` / `:unselect` | select or unselect rows by predicate |
| — | `:filter-expr [pred]` | predicate filter in `View.filter_expr`; no argument clears it |

- `=` names the column with the expression text, as VisiData. A leading `name=` names it `name` only when `name` is not an existing column (`derive_input` in `src/app/input.rs`). Reason: `qty = 5` must not replace `qty`.
- The regex column filter is `gz|` and `:filter`, because VisiData binds `z|` to select-expr.
- The filter ignores case, as `|` does (VisiData's `regex_flags` default `I`). `FilterState::pattern` adds `(?i)` for the view plan and both exported scripts. Before 2026-12-20 the filter kept case, so `|` then `"` and `:filter` gave different rows (nightly `rel_01`).
- Validation runs before anything changes: `collect_schema()` on the new plan. A predicate must be Boolean.
- `:derive` and `:setexpr` read base columns. `:select` and `:filter-expr` read the typed view.
- Window functions work (`sum(x) OVER (PARTITION BY g)`). They run on the base plan, so `OVER ()` spans all source rows, not the filtered view.
- `SetExpr` exports as `pl.when(...)` / `CASE WHEN rid IN (...)`. `:select` changes only the view.

### Memos (S-101)

`<A-m>` prefills `:memo-cell <name>`, which stores the cell's typed value in `App.memos` (`src/memos.rs`). `<A-S-m>`
(`:open-memos`) opens the memos sheet, `Origin::Memos` (`src/app/memos.rs`): `e` edits a name or a value, `d` removes a memo.

- `App::bind_memos` replaces the names in an expression at the top of `dispatch_sequence`, before the macro recorder and `.`
  see the action. The plan, an export and a macro hold the value. `run_ranged`, `z/` and the prompt previews call it
  or `App::with_memos` themselves.
- A column wins over a memo of the same name.
- `sqlexpr::literal` writes a value as SQL that Polars and DuckDB read alike. A type without a literal (list, struct,
  duration, time, time stamp with a zone) can't be a memo.
- A typed value takes its type by the rules of a CSV file (`reader::inferred_type`, `reader::iso_value`). A text memo stays text.
- Memos last until exit. A session does not store them. VisiData's memos are read by Python expressions; its sheet has no `d`.

## Nested data (S-22)

Polars JSON, JSONL, Parquet and Arrow readers give native `struct` and `list` columns. Code: `src/sheet/nested.rs`.

### Expand and contract

- `(` expands one level, `z(` N levels (0: all), `g(` every visible struct or list column, `gz(` every one N levels.
- `PlanStep::Expand { column, fields, after }`: `fields` holds a path into the struct and the new name `parent.field`. A `[i]` in a path is list item `i`. `after` lists the columns that followed, so Polars, Python and DuckDB place the new columns the same way.
- `(` on a struct expanded before only shows its columns again.
- `)` (`Sheet::contract`) is view-only: it hides the children and shows the parent. `z)` and `:contract N` fold N levels (0: all), `g)` folds every expanded column, and `gz)` does so N levels.

### Unfurl

- `zM` (`:unfurl-col`) pushes a derived sheet `unfurl(col): parent` (`Sheet::unfurl_from`, `Origin::Unfurl`, `Derivation::Unfurl`). The column becomes `<col>_key` (position or field) and `<col>_value`.
- An empty list drops its row, as VisiData. Option `unfurl_empty` keeps it with empty key and value. A null keeps one row, key 0. A scalar unfurls as a one-item list.
- Struct values share one column: their type when the fields agree, else text. Fields of different nested types are refused.
- Export: `explode` / DuckDB `UNNEST`.

### JSON text and cells

- `:type json` adds `PlanStep::Json { column, dtype }`. `dtype` is inferred from every value when the step is made, so exports name it.
- Cells show `{name: ann, geo: {…}}` and `[a, b] (2)` (first 10 items). The type badge is `struct` or `list`.
- `z Enter` opens a cell's list or struct as a sheet (`Sheet::open_cell`).
- Text formats save list and struct cells as JSON text (`src/sheet/write.rs`).

## New columns and names (S-35 A)

- A new column goes right after the cursor column. On a key column, it goes first among the non-key columns. `Sheet::place_cols` (`src/sheet/order.rs`) writes the shortest `View.order` prefix that does it.
- Callers: `za` / `:addcol`, `i`, `;`, `*`, `=` (new name only), `(`.
- An unnamed column takes the next letter `A`, `B`, … `AA` (`Sheet::next_colname`, counter `View.colname_ctr`, so undo restores it). Taken letters are skipped. Reason: Polars allows no duplicate names.
- A session of a sheet with steps always writes its `order` line.

## Pivot and melt (S-07, S-35 B, S-85)

Code: `src/sheet/reshape.rs`.

### `:pivot` (S-89)

- `:pivot <index,…> <on> <values> [agg=<agg>]` → `Sheet::pivot_from`, `Origin::Pivot`, `Derivation::Pivot`. Eager: it collects the needed columns, then pivots (`pivot_df`).
  - S-89: text `index` columns pivot as categoricals of private categories (`Categories::random`), then become text again. On the 10M-row bench CSV the heap peak fell from 1276 MiB to about 1000 MiB.
  - Rejected: a group-by before the pivot. On the streaming engine its float sums changed between runs (`docs-wf-join` failed 2 of 6), and on the in-memory engine it peaked at 1520 MiB.
- `index` is a list (S-85): a row per combination of its columns' values. Every index column is a key column and takes edits (`check_writable`).
  An index column may also be `on` or `values`.
- The sheet is named `pivot(a,b×on→values)`. The Polars export writes `index=["a", "b"]`; `sql_pivot` groups by every index column.
- Aggregators, `agg=`: `sum` (default), `mean`, `count`, `min`, `max`, `first`, `last`, or a Lua aggregator (`lua_pivot` in `src/app/input.rs`, run in the background).
- Typing `:pivot …` shows a live preview: the next argument, then the pivot of the first 10k view rows (the preview panel, S-86, in [prompts](prompts.md)).
  It binds with `args::bind_partial`: a grammar error or an unknown column shows in the panel. A half-typed last column is not an error.

### `W`

- `W` → `Sheet::pivot_current_from`: rows keyed by the key columns, a column per value of the cursor column, in first-seen order. No keys: one row.
- With no `+` aggregators, it counts. A missing pair counts 0.
- With `+` aggregators on visible columns, `pivot_aggs` groups once, then pivots once per aggregate. Aggregators on key columns and on the pivot column are left out.
- Names: one column and one aggregator → `<value>`; several aggregators → `<agg>_<value>`; several columns → `<col>_<agg>_<value>`.
- A missing pair gives 0 for `sum` and `count`, empty for the others.
- The SQL export cross-joins keys × values, then PIVOT, then renames with `COLUMNS(...)`.

### `:addcol-aggr` (S-101)

- `:addcol-aggr <agg> [column]` adds a column to a pivot: the aggregator over the row's whole group of the parent.
  `Lineage::aggregated` finds the parent's column that a pivot column shows.
- `Sheet::add_aggrs` groups the parent by the pivot's keys and joins the result onto `Lineage.rows` in a job. It does not
  build the pivot again. `Sheet::adopt_aggrs` applies the sheet's steps to the new rows, as one undo step. If the sheet's
  lineage changed meanwhile, the result is dropped.
- `Lineage.added` holds the columns, so a refresh, `:export` and a session make them again.
- An edited pivot refuses it: the edit copied the pivot's rows into memory and dropped its steps. So does the pivot of a Lua
  aggregator, which has no lineage.

### Melt (S-88)

- `M` (and `:melt` with no argument) melts the visible non-key columns, keys as index.
- `:melt <on,…> [index=<col,…>]` (also `:unpivot`) → `Sheet::unpivot_from`: VisiData's `Variable` / `Value`, row-major, nulls dropped. Mixed types melt as text.
  - S-88: each row repeats once per melted column, and its position picks that column's name and value. The explode keeps row-major order with no sort, so the window and the row count stream: on the 20M-row melt of the 10M-row bench CSV, a sort made Polars build every melted row first.
  - Up to `MELT_PICK_MAX` (8) melted columns, the melt builds no lists (`concat_list`). The streaming engine melts about 1M rows before a window's slice stops it, and building lists made the window 3x slower. List and struct columns melt the same way, one value per row.
  - A pick is a `when`/`then` chain one level per column, so its cost grows with the square of the column count. The pick took 7.3 GB on 300 columns of 10k rows (nightly `melt_wide`, 2026-12-16).
  - With more than 8 columns, the size of the melt picks the plan. Up to `MAX_CELLS` (10M) rows times melted columns, it sorts Polars' `unpivot`, which is about twice as fast. Above that, or while the parent's row count is not known, it builds a list of names and a list of values per row and explodes them. On 1M rows of 100 columns the sort peaked at 6.8 GB and the lists at 3.9 GB. Test: `sheet::tests::wide_unpivot_sorts_only_when_small`.
  - A wide melt of list or struct columns goes to Polars' `unpivot`, because `concat_list` would join their lists. Test: `sheet::tests::unpivot_of_same_type_lists_keeps_each_list`.
  - `:export` still writes the sorted unpivot. It gives the same rows in the same order.
  - The row count sums the melted columns' non-null counts over the parent (`SheetState::count_shortcut`), so it builds no text. A step, filter or `:filter-expr` on the melt counts its rows instead.

### Melt by regex

- `gM` and `:melt-regex <regex>` melt the non-key columns whose name matches (VisiData `melt-regex`). Code: `Sheet::melt_regex_from`, `Derivation::MeltRegex`.
- The last capture group names the value column. The groups before it give the `Variable` columns. `(.*)_(.*)` turns `unit_cost` and `total_cost` into rows `unit` and `total` with a column `cost`.
- `MeltGroups::of` maps the column names to output rows. The Polars plan, the export and the session all use it.
- Each output column is one list per row, and all lists explode together. The row order needs no sort.
- A row whose values are all null is dropped.

## Joins

Code: `src/sheet/join.rs`; `:join`, `&`, `:join-all`, `g&`.

- Types with keys: `inner` (default), `left` (VisiData's `outer`), `full`, `merge`, `extend`, `diff`. Types without keys: `append`, `concat`. `exline::KEYED_JOINS` and `KEYLESS_JOINS` hold the names.
- `diff` keeps the rows of each sheet that have no match in the other. `:join-all diff` takes exactly two sheets.
- Key columns of two different types join by a common type (`join_key_casts`): two number types as numbers, any other pair as the text they show. The exports write the same casts.
- `JoinShape` decides the name of each side's columns in the join. The join, its edits and the exports read the names there.
- If both sheets have the same name, their shared columns also get the same name (`a_x`). The right column then becomes `a_x_right`. The second `extend` with one sheet does the same.
- Rows follow the order in which each key is first seen, as in VisiData.
- The join keys are the key columns of a keyed join, as in VisiData (S-103).
- `origin_sheet` holds `Sheet::short_name`: a file's name without folder and extension.
- `:join-sheets-cols <how>` (S-101; `&` on the columns sheet, or `:join-cols-<how>`) joins the sheets of the selected columns on
  those columns. It pairs them by their order on each sheet, and refuses a different number per sheet.
  `Derivation::Join.right_keys` holds the right side's names. The sheets keep their own keys.

## Frame diff (S-12)

Code: `src/sheet/diff.rs`; action `App::open_diff` (`src/app/actions/files.rs`), run as a job.

- `D` prompts for a path; the key columns are the diff keys. `:diff <path> [key1,key2,...]` does the same.
- No keys: `Sheet::schema_diff_from` lists each column with `dtype_a`, `dtype_b` and `status` (`same`, `dtype_mismatch`, `only_a`, `only_b`).
- Keys: `Sheet::row_diff_from` makes a full outer join on the keys. A `__diff` column tags each row `only_a`, `only_b` or `changed`. Equal rows are left out; null against a value counts as a change.
- The row diff is collected once, because a full join has no fixed row order.
- `:export` replays the row diff (`Derivation::Diff`). It refuses the schema diff.

## Freq groups: binning and `fmtstr` (S-35 C)

### Numeric binning

- Options `numeric_binning` (default off) and `histogram_bins` (default 0: `⌊√rows⌋` bins).
- `F` on a number column counts equal ranges from min to max (`Sheet::numeric_bins`, `Binning::Ranges { min, width, n }`). Labels are `lo - hi`, two decimals. Empty bins count 0; the null row is last.
- Ints with fewer values than bins, and ranges exactly 1 wide, give one bin per value (`Binning::Values`).
- A value goes in bin `⌊(v − min) / width⌋`, capped at the last bin.
- `width` is a value per row in the Polars expressions. Reason: the in-memory engine multiplies by the inverse of a constant divisor, which puts a value on an edge into the bin below. DuckDB divides.
- The dive computes each row's bin with the same expression (`DiveKey::Bin`, `Sheet::rows_with_keys`), so a float on an edge lands where the count put it.

### `fmtstr`

- `:fmtstr [fmt]` or the columns sheet's `fmtstr` column sets a column format. `Sheet::set_fmtstr` (`src/sheet/builders.rs`) routes it by type.
- `:setcol-format-enum value=text …` (S-101) shows a text for each value. `ColumnFormat::Enum` holds the raw text, and
  `CellFmt::Enum` draws it. A column has one format, so the map replaces another one, and `set_fmtstr` replaces the map. Sort, filter, save and export use the value. A session keeps the map.
- A float's `%.Nf` is a `ColumnFormat::Precision`. A date or number format is a `ColumnFormat::Fmtstr`. Empty clears it. A format is checked on one value when set.
- Date formats use Polars `dt.strftime` (`CellFmt::Strftime`), so cell text, freq groups and the export agree.
- `F` on a formatted date groups by the text (`DiveKey::Fmt`). `%Y-%m` counts months.
- Display only: data, `:save` and copies keep raw values.

## Excel gaps (S-36)

Scope: features that work per column or per sheet, never per cell address.

### Number formats (S-36 B)

- `src/numfmt.rs` implements VisiData's `numericFormatter` subset: C style `%.2f`, `%d`, `%e`; Python style `{:,.2f}`, `{:_d}`, `{:.1%}`, `${:,.2f}`, `{:.2f} kg`.
- Supported: one field, optional `,` / `_` grouping, `.N`, types `f` `d` `e` `%`. Other forms are refused when set. Ints take `d` and `%`.
- Rounding matches Python's `format` (exact, ties to even).
- Cells use `CellFmt::Number`. `F` groups by the text through `NumFmt::text_expr`; the dive uses `DiveKey::Num`.
- `Alt++` / `Alt+-` change `.N` of a rich format. On a date column they cycle the format coarser or finer (`Sheet::cycle_date_fmt`).
- Decision K3: `F` groups by text only when the user set a format on the column. Reason: least surprise; unformatted columns keep raw counts.
- Decision K6: each format change is one undo step.
- Not covered: negatives in parentheses or colour. `:color` covers colour.

### Totals footer (S-36 C)

- A row per `+` aggregator name shows under the table as soon as a visible column has one. Option `disp_footer` (default true, as VisiData) and `:footer` turn it off and on.
- `Sheet::footer_totals` (`src/sheet/columns.rs`) aggregates over `view_plan()` in a `totals` job keyed by sheet, revision, filter, aggregators and formats. Stale values show dim while the job runs.
- Values use the column's format. Lua aggregators do not show.

### Lookup columns (S-36 A)

- `:lookup <sheet|file> <key>[=<theirkey>] [<name>=]<col>[,…]` adds another sheet's columns by key, XLOOKUP style. Code: `src/sheet/lookup.rs` (tables and steps) and `src/app/actions/lookup.rs` (the command, the refresh and the job results).
- One `PlanStep::Lookup { name, key, table, link }` per column. `table` holds `__k` (their key as text, nulls dropped, first match) and `__v`. It applies as `replace_strict`, not a join.
- `lookup_key` compares keys as text, with a whole number's `.0` dropped, so `1` finds `1.0`.
- Every row stays; no match gives null.
- Live, as `:link` (decision K1): `App::follow_lookups` refreshes stale tables when the sheet becomes active. The stamp is their `plan_key()` plus their undo state. A chain refreshes its sources first.
- File sheets only. Sessions write the table to a parquet sidecar and restore a snapshot without the link.
- Export: the inline table (Polars `replace_strict`, DuckDB `LEFT JOIN (VALUES …)`).

### Validation (S-36 D)

- `:validate <col> <sql predicate>` stores a rule in `View.validations`. `:validate <col>` clears it; `:validations` lists them. Code: `src/sheet/validate.rs`.
- `Sheet::check_edit` runs inside `insert_edit` and `add_rows`, after the rebuild, on the edited rows only. It checks `NOT (pred)`; null passes. A failure puts the steps back.
- Option `validation`: `refuse` (default, decision K4) or `warn`. In `warn`, the edit lands and a toast counts failing cells.
- Failing cells are painted always, existing data included.
- A rename of a column a rule reads is refused.

### Macros sheet (S-36 E)

- `gm` / `:macros` lists macro bindings (`src/app/macros.rs`). `source` is `macros.lua` or `init.lua` (read-only).
- `d` marks a macro for deletion; `e` on `keys` rebinds. Nothing changes until `z Ctrl+S` (decision K5, as VisiData `commit-sheet`). `plugins::remove_macro` and `save_macro` rewrite the file.
- `Enter` lists the steps read-only.

## VisiData v3 features (S-69)

| Feature | vdrs |
|---|---|
| `zU`, `:redo-input` | `App::redo_input`: undo, then reopen the last prompt with its text when the undo state matches. One input kept, not one per undo state |
| `name=expr` in `=` | see Expression columns |
| `highlight_search` | marks matches in drawn cells only; `:highlight-clear` stops the marks |
| `:select-equal-selected` | compares values as text, as `,`; nulls match nulls |
| `:clean-names` | VisiData's `cleanName`; one undo step. Option `clean_names` runs it at open |
| `:type decimal` | `PlanStep::Decimal`: scale = most digits after the point in any row, also a filtered one, at most 18; `(12.34)` is −12.34 |
| `:open-url` | runs `$BROWSER` through `sh -c`; no `xdg-open` fallback, as VisiData |
| `:select-first` | on a freq sheet: the first source row of each bin, in view order |
| `z Ctrl+R` (`reload-rows`) | `App::reload_rows`: reads the file again; column steps stay, row-id steps, selection and undo go. With unsaved edits it asks `y/N` first (`Confirm::Reload`), as VisiData. The row count starts again. Derived sheets refuse |
| `:addcol-histogram` | `Derive` of `■` bars, 20 at the largest value, none at the smallest; bounds read once |
| `:addcol-sparkline` | `Derive` named `sparkline` over the visible non-key number columns |
| `:color … @<column>` | style from another column's text |
| `:addcol-source` | copies an `=` column to the open parent sheet (`App::addcol_source`) |
| `regex_skip` | CSV and TSV opens skip matching lines. A reload and a session keep the regex the sheet was opened with; `:export` refuses such a sheet |
| `json_ensure_ascii` | default true; JSON saves escape non-ASCII. The other save options are in `readers.md` (S-100) |
| `setcol-fake` | see Fake data |

- Not added: `rename_cascade`. Reason: steps apply in order, so a `Derive` made before a rename still reads the old name.
- Not added: `type-url`. Its only VisiData effect is a mouse click.

## Fake data (S-70)

- `src/fake.rs` holds `KINDS` (`name`, `email`, `uuid`, `date`, `int`, `float`, …), `LOCALES`, `column`, `mask` and `seed_of` (64-bit FNV-1a). Kinds without a fake-rs faker come from the seeded RNG.
- It needs the cargo feature `fake` (off by default). Without it, each command reports `fake: build with --features fake`. `just test` and `just check-fast` build with it; `just lint` runs clippy without and with it.
- Options: `fake_seed` (empty: a new seed each run), `fake_locale` (default `en`).
- `:setcol-fake <kind>` sets the selected rows. `:fake-mask <kind>` sets every row and needs `fake_seed`.
- Both run `App::fake_cells`: a job reads the values, makes the fakes, and writes one `SetCells` step. So undo and export work as for `gzp`. Text goes through the column's type, so a wrong kind fails as an edit would.
- With `fake_seed` set, a value's fake depends on (`fake_seed`, column name, value). Equal values get equal fakes, so `F` counts stay and a join on two masked columns of the same name still matches. The guide warns that counts are kept.
- Rows added after a `:fake-mask` keep their values: it is an edit, not a plan step over distinct values.
- Lua `vd.fake(kind [, n])` returns one value or a table. Call `i` uses seed (`fake_seed`, `i`).

## Statistics (S-76)

- Aggregators `skew` (sample skewness), `kurtosis` (sample excess kurtosis) and `outliers` (Tukey: beyond 1.5 IQR from the quartiles) are in `columns::AGGREGATORS`. So `+`, the footer, `F`, `W`, `:bar … agg` and both exports get them. Quartiles interpolate linearly, as `p25` / `p75`.
- Percentile `p5` is a vdrs addition to VisiData's `p<n>` list, for a 95% value at risk (W-04).
- Option `describe_aggrs` (default `mean stdev`) sets the describe sheet's (`I`) aggregator columns. `Derivation::Describe` keeps the list, so refresh and export match.
- `:corr` (`Sheet::corr_from`): Pearson correlation of each pair of visible number columns over the rows in view. A pair skips rows with a null. `:scale` colors it as a heatmap. `Ctrl+R` and sessions run it again; `:export` writes it (S-92).
- `:qq` (`Sheet::qq_from`, `src/sheet/plot.rs`): rows with a finite number, sorted, plus `normal_quantile` at `(i − 0.5) / n` and `normal_fit` (`mean + stdev · x`), then a plot. It is a snapshot: no refresh, session or export.
- `normal_quantile` uses Acklam's approximation (relative error < 1.2e-9).
- No keys for `:corr` and `:qq`: VisiData has neither command.

## Bins, windows, running totals and plot groups (S-77)

### `:bin`

- `:bin [n | edge edge…]` adds `<col>_bin` after the current number column (`App::add_col_bin`). It is a `:derive`, so save, export, sessions and undo take it.
- No argument: `F`'s `numeric_binning` ranges. `n` overrides `histogram_bins`. Labels and bin membership match `F`.
- The labels are text; no type for ranges exists. A sort orders them by lower bound (`Sheet::has_range_labels`, `RANGE_LABEL`), and so do both exports. `Binning` (`src/sheet/origin.rs`) writes the SQL of `:bin`, and `gives_range_labels` knows only that SQL: a `CASE` that a user types sorts as text. The order covers the bins of `F`, a `:bin` column, `F` on that column, and copies of these sheets. Other derived sheets (pivot, join, `:sql`) and `w` sort the labels as text.
- Given edges, a value outside gets null. Each range includes its lower edge; the last also its upper edge.
- The label pick is a CASE tree that halves the range at each level (`label_tree`), ⌈log₂ n⌉ deep. Reason: a flat CASE arm per bin planned in quadratic time.
- `:hist` is removed. `F` with `numeric_binning`, then `:bar`, draws the same histogram.

### Windows and running totals

- `w` / `:addcol-window <before> <after>` adds `<col>_window`: a list of values from `before` rows above to `after` rows below, in the sheet's sort order at that time. `Sheet::addcol_window`.
- `:derive ma = array_mean(<col>_window)` is a moving average. The DuckDB export renames `array_mean`, `array_sum`, `array_lower`, `array_upper` to `list_avg`, `list_sum`, `list_min`, `list_max`.
- `w` ignores the key columns, as VisiData's `addcol_window` (`sheet.rows[a:b]`, no groups). `:addcol-aggregate window:1:0 by=<col>` keeps a window inside each group.
- `PlanStep::GroupAgg` holds every aggregate column, `w` included. Its columns read every row, filtered out or not.

### One aggregate-column command (S-94)

`:addcol-aggregate <agg> … [col=<col>] [by=<col,…>] [order=<col,-col,…>] [name=<name>] [cast=<col:type,…>]` adds one column per aggregator. The aggregators are positional; the other parameters are named, as in S-85. It replaced `:addcol-agg` (S-46 B4), which gave `by=` three meanings and wrote a list as repeated parameters.

| Parameter | Meaning | Sheet form (no `col=`) | Explicit form (`col=`) |
|---|---|---|---|
| `col=` | the column the aggregator reads | the cursor column | given |
| `by=` | the groups, by their cast values; a window never crosses a group | the key columns | none: one group |
| `order=` | the row order; `-col` is descending, `+col` ascending, one sign stripped as `:sort` does (`+-x` is column `-x`) | the sheet's sort; none: the row order | none: the row order |
| `name=` | the new column's name; one aggregator only | `<col>_<agg>` | `<col>_<agg>` |
| `cast=` | a type to read a column as: `int`, `float`, `str` (or `string`, as `:type`) | the view's type casts | none |

- The explicit form reads nothing from the sheet. Sessions and `:export` write it, so a replay gives the same column (`session.rs`, `PlanStep::GroupAgg`).
- With no named parameter, the command is VisiData's `addcol-aggregate`; the replay of a VisiData log passes the sheet form.
- `Sheet::addcol_aggregate` resolves the defaults, then adds one step per aggregator (`group_agg_step`). The new columns go after `col`, and the cursor moves to the first one.
- Errors: a `col=`, `by=` or `order=` column the sheet lacks, an unknown aggregator (the message lists the families, `AGG_FAMILIES`), `name=` with more than one new column (`q4` makes three), an `order=` given with a group aggregator, and `rank` in the sheet form with no key column and no `by=`. An empty `by=` is an S-85 error. The default order is no error: group aggregators do not read it.
- The parser is `args::bind`; a last `Rest` parameter there takes every positional token. Completion offers the aggregators and the parameter names (`Arg::ColumnAggregator`).

Families (`columns::agg_family`):

| Family | Aggregators | Reads `order=` | Each row holds |
|---|---|---|---|
| group | `count`, `distinct`, `sum`, `mean`, `avg`, `median`, `mode`, `min`, `max`, `stdev`, `skew`, `kurtosis`, `outliers`, `p<n>`, `q<n>` | no | the group's value |
| running | `cumsum`, `cummin`, `cummax`, `cummean` | yes | the value over the group's rows up to this row |
| rolling | `sum:<n>`, `mean:<n>`, `min:<n>`, `max:<n>`, `stdev:<n>` | yes | the value over this row and the `n - 1` rows above it |
| change | `delta`, `pct` | yes | the change from the row above |
| rank | `rank` | yes | the row's dense rank in `order=` |
| window | `window:<before>:<after>` | yes | a list of values (VisiData's `addcol-window`) |

- Null in, null out: a row with a null value gets null from every running, rolling and change aggregator. A running value carries past a null, and a window leaves nulls out. To fill nulls first, use `:derive v2 = coalesce(v, 0)` or `f`.
- `cummean` is the mean of the non-null values so far: `cum_sum / cum_count`.
- `pct` is `value / previous - 1`. A null or 0 previous value gives null; both engines test it, so neither gives an infinite value. `delta` and `pct` are null on a group's first row.
- `rank` with no `order=` ranks by `col`, descending when the sheet sorts `col` descending (VisiData). Ties share a rank. `:addcol-rank-sheet` records `rank col=<first key> order=<key columns>`.
- Names: `<col>_<agg>`; a rolling one drops the `:` (`close_pct_stdev20`), because a name with `:` needs quotes in every expression; a window is `<col>_window<before>_<after>` (`v_window2_0`), so two windows on one column don't clash. `w` keeps VisiData's `<col>_window`.
- Engines (`step::running`; `export/python.rs`, `export/sql.rs`): `cum_min`/`cum_max` and DuckDB `min`/`max(x) OVER (…)`; `cummean` as DuckDB `avg(x) OVER (…)`; `pct` as `when(prev != 0)` and `CASE WHEN lag(x) OVER (…) <> 0`. The DuckDB window orders by the `order=` columns, then the row position, so no two rows tie.
- The corpus workflows W-01 to W-05 and W-07 use it: `pct` for the return, `cummax` for the peak, `stdev:20` for volatility, `delta` for a yield change. W-03 keeps one `:derive` (`close / close_cummax - 1`), and W-06 its `:sql` join. W-07 dropped `round(…, 2)`: its volatility moved by at most 9e-16.
- Not done: `cumstdev` (Polars has no expanding standard deviation; add it when a workflow needs it), windows of time (`20d`), and a lag of more than one row (`pct:5`).
- Tests: `scenario/columns.rs` (`addcol_aggregate_*`), golden `addcol-aggregate-running`, `to_ex_round_trips_through_the_ex_parser`.

### Rolling aggregators (S-90)

- `<agg>:<n>` adds `agg` over a window of `n` rows: the row and the `n - 1` rows above it. `agg` is `sum`, `mean`, `min`, `max` or `stdev` (`ROLLING`, `columns::rolling`).
- `order=` gives the row order, as for `cumsum` and `delta`. With none, the rows keep the sheet's row order. A window counts rows, not time.
- A window skips nulls, and the first rows of a group get shorter windows. A row with a null value, or with no value in its window, gets null (S-94; before, a null row got its window's value). `stdev` is the sample standard deviation, so one value gives null, as DuckDB's `stddev_samp`.
- Engines: vdrs uses Polars `rolling_<agg>` with `min_periods = 1` (`step::rolling_agg`; the `rolling_window` feature). The Polars script uses `rolling_<agg>(n, min_samples=1)`. The DuckDB script uses `<agg>(v) OVER (… ROWS BETWEEN n - 1 PRECEDING AND CURRENT ROW)`. Each wraps it in a test for a null value.
- Another `agg`, or `n` = 0, is an error that names the five.
- It is vdrs's own: VisiData has `addcol-window` and Python over the list. A rolling column stores one value per row, not a list of `n`.
- Changed from the spec: the spec had `<agg>:<before>:<after>`. One Polars rolling call cannot give a window with rows below the current one without wrong values at a group edge, and no corpus workflow needs one. So the window ends at its row.
- Rejected: `array_std(<col>_window)` in SQL. Polars SQL has no list standard deviation and takes no new functions, and the list costs memory.

### Plot groups (S-77, S-85)

- `:plot`, `:line`, `:map` and `:bar` take `by=<col,…>`; `:bar label value,… [agg=<agg>] by=<col,…>` draws grouped bars (agg default `sum`).
- `group_label` (`src/sheet/plot.rs`) turns the `by` columns into one text column: one column's value, or `store=A, model=x1` with several.
  A null or empty part reads `(blank)`. Two combinations share a label only when a value itself holds `, model=`.
- `group_series` adds a column per (y, group). The `top` most common groups (`top=<n>`, default 6) get one each; the rest share `other`.
  Ties sort by label text. `top` counts groups, so two y columns with `top=3` draw up to 8 series.
- `.` and `g.` take the first number or date key column as x and the first other key column as the group.

## Shell column (S-99)

`z;` (`:addcol-shell [delay=<seconds>] <command>`) adds a column that a shell command computes.
It is VisiData's `addcol-shell`, and the way out for a value that SQL can't compute (decision 18).

Command text (`Template::parse`, `src/shell.rs`):

- `$name` and `${two words}` name a column. vdrs replaces them with `"${N}"` and runs
  `sh -c <script> sh <values…>`. A value is an argument and never joins the command text.
- The parser tracks quotes. In double quotes and `$(( ))` it writes `${N}` without quotes. A wrong
  guess can split a value into words. It cannot run the value.
- Single quotes keep `$name` as it is, so `awk '{print $1}'` works.
- A name that is no column stays for the shell if it is an environment variable. Any other name is
  an error before a command starts.
- A null cell is an empty argument.
- The program can still misread a value. A value that starts with `-` can act as an option: write
  `--` before it. Shell arithmetic evaluates its text, so do not put untrusted cells in `$(( ))`.

Run (`Running::run`):

- One `sh` per row, ten at a time, in a job. `delay=` sets the least time between two starts.
- Each command leads its own process group. The job owns a `KillOnDrop`: `Ctrl-c`, a closed job and
  a quit drop it, which kills every group.
- The output becomes text without its last line break. A failed command gives a null cell. The
  status line shows the count and the first line of standard error. VisiData adds a `_stderr` column.
- vdrs asks above 100 rows, and before the row count is known. It always asks when a script, a
  session, a macro or a hook runs the command (`App::replaying`). Any key but `y` stops the script.

Result (`App::shell_done`):

- The column is an empty `Derive` plus a `SetCells` step, so it holds values. Undo removes both.
  A session and `:export` write the values and run nothing. A reload or a tail runs nothing.
- It is an edit (S-45 A). A frequency table, a copy of rows and a meta sheet refuse it. On another
  derived sheet the rows go into memory first, and `:export` refuses the sheet after that.
- The name is `<command>_stdout`, as in VisiData, with a number if it is taken.
- A sort or another sheet during the run is fine. An edit of the rows or a filter refuses the
  result, because the row ids or the set of rows may differ.

VisiData runs a command when its row comes on screen. vdrs runs every row, because a sort, a
filter or a save needs every value. One `sh` takes about 2.4 ms and one `python3` about 20 ms
(2026-12-22).

## Open

- S-36 A5: lookups on several key columns; one key only today.
- S-36 C: no debounce of footer jobs on `:tail` growth.
- S-36 D: `check_edit` runs on the UI thread, not in a job. A `:s` on a big column may stall.
- S-36 D5: completing allowed values from an `IN (…)` list.
- S-36 E: editing and deleting single macro steps; macro parameters (E5).
- S-36 F: named views (`:view save`, `:view`, `:views`), evidence-gated.
- S-69: `type-ipaddr`, `type-ipnet`, `select-supernets`; `highlight-col`, `highlight-sheet`.
- S-70: seeded fake test fixtures, a `fake_text()` proptest strategy, the `text` bench table.
- S-70: `docs/fixtures/demo.csv` demo dataset. The binary size with `fake` is not measured.
