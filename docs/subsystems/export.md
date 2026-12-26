# Plan and export

Each sheet is a Polars `LazyFrame` plan. The plan panel shows that plan, before and after the
Polars optimizer. `:export` writes a script that rebuilds the current view from the source
files: a Polars `.py` script or a DuckDB `.sql` script. The golden tests run both scripts and
compare their output with the view, so the exports also act as a test oracle.

Source specs: S-08 (no spec file; its row is in `docs/specs/README.md`).

## How a session becomes a plan

A sheet holds a base plan, a list of plan steps and view state. The view plan is built in
this order:

1. `sheet::tail::Sheet::rebuild_plan` applies `state.steps` to the base: tail rows, an
   in-memory copy (`state.memory_base`), or the source scan. `AddRows` rows join the base first.
2. `sheet::step::apply_steps` batches runs of column steps into one `with_columns`.
   Reason: about 30 chained `with_column` calls overflow a 2 MiB stack in debug builds.
3. `sheet::plan::Sheet::filtered_plan` drops deleted row ids, applies type casts, then the
   regex filter and the `:filter-expr` predicate.
4. `sheet::plan::Sheet::sorted_plan` sorts stably. Nulls come first ascending and last
   descending, as in VisiData.
5. `sheet::plan::Sheet::view_plan_fmt` projects the visible columns: keys first, then
   `View.order`, then schema order, without hidden columns.
6. `sheet::Sheet::window_plan` slices the view plan to the screen window.

Plan steps are `sheet::step::PlanStep` variants: `Rename`, `Currency`, `Decimal`, `Derive`,
`SetCol`, `SetExpr`, `SetCells`, `DeleteRows`, `AddRows`, `Replace`, `Json`, `Expand`,
`Capture`, `Lookup` and `GroupAgg`. Row ids (`__vdrs_rid`) are base positions. Every other step
keeps rows. Deleted rows leave the base before the steps run (`Sheet::steps_base`), so an
aggregate, rank or window column does not count them.

A derived sheet keeps its parent in `state.lineage` (`sheet::origin::Lineage`). The lineage
holds a parent snapshot, a `Derivation` and the derived rows before the sheet's own steps.
`:export` reads the lineage. A live plan reference is not used.

## Plan panel (S-08)

The plan panel is a page of the right-hand sidebar. `app::render::App::render_sidebar` draws it:

- `SidebarPage::Plan` shows `describe_plan()` of `window_plan()`, titled `plan`.
- `SidebarPage::PlanOpt` shows `describe_optimized_plan()` of `window_plan()`, titled `plan (opt)`.
- A Polars error shows as `<error>: <message>`.

Keys and commands:

| Input | Action | Effect |
|---|---|---|
| `:plan` | `TogglePlanPanel` | plan page, then optimized page, then sidebar closed |
| `:sidebar plan`, `:sidebar plan-opt` | `ShowSidebar { page }` | opens that page |
| `b` | `ToggleSidebar` | opens or closes the sidebar on its last page |
| `<C-g>` | `CycleSidebar` | column, cell, help, plan, then Lua pages |

`App::route` in `src/app/actions.rs` handles `TogglePlanPanel`. From any other page, `:plan`
opens the plan page. `<C-g>` skips the optimized page. `SidebarPage::next` in `src/action.rs`
sets the cycle order.

Design decisions:

- `:plan` replaced the old `P` key. `P` is paste-before (S-18 F), as in VisiData.
- The panel shows the window plan, with the slice. It does not show `:color` rule columns,
  because `window_plan` does not add them. Only `window_plan_with_rids` adds them.

## Export command (S-08)

`:export <path.py|path.sql>` parses to `Action::Export { path }` (`src/exline.rs`).
`app::actions::files::App::export` calls `export::script_for` and writes the file.
It shows `exported → <path>` or the error text as a toast.
`export::script_for` picks the language from the extension. Another extension gives
`export: use a .py or .sql path, not "<path>"`.

Modules:

- `src/export.rs`: `to_python`, `to_sql`, the `Script` builder, `Script::base`.
- `src/export/source.rs`: `Script::source`, the read call for the source file.
- `src/export/python.rs`: `Script::py_view`, `py_step`.
- `src/export/sql.rs`: `Script::view_query`, `sql_step`.
- `src/export/derived.rs`: `Script::derive`, one arm per `Derivation`.
- `src/export/join.rs`: `Join`, the two sides of a `:join` or a diff, with one method for Polars and one for SQL.

Each sheet in the lineage becomes one name: a Python variable or a SQL CTE (`t1`, `t2`, …).
`Script::bind` makes the name. Per sheet, the script follows the `view_plan` order:
source or derivation, added and deleted rows, plan steps, type casts, filter, sort, projection.

Python script (`export::to_python`):

- It starts with `import polars as pl` and extra imports that sources need (`sqlite3`, `duckdb`).
- Text-to-date casts add the helpers `lenient_date` and `lenient_datetime`.
- `:filter-expr`, `:derive` and `:setexpr` text passes through `sqlexpr::for_polars`.
- It ends with `print(<view>.collect())`.

SQL script (`export::to_sql`):

- The first line is `SET preserve_insertion_order = true;`. Reason: row ids, first-seen
  order and running totals read the scan order through `row_number() OVER ()`.
- The body is one `WITH` query. A script with a data-driven `PIVOT` uses
  `CREATE OR REPLACE TEMP TABLE` per step. Reason: in DuckDB 2.0 such a `PIVOT` can't see
  CTEs.
- Expressions pass through `sqlexpr::for_duckdb` with the schema each step sees
  (`Sheet::step_schemas`).
- `__rid` breaks sort ties, because the DuckDB sort is not stable. If the sheet has added rows,
  the row's place (`__place`) breaks them.
- `sql::sql_text` turns a value into text as Polars does: `1.5e-7`, and a datetime with the
  digits of its unit. `CAST(... AS VARCHAR)` gives `1.5e-07` and drops trailing zeros, so a
  filter or a freq dive would find other rows. A script that needs it defines the macro
  `float_text`. A datetime in a zone other than UTC still takes DuckDB's text.
- `export::re2_pattern` writes `\w`, `\d` and `\s` as Unicode classes, because RE2 knows only
  their ASCII form. `\b`, `\B`, and `\W` or `\S` inside brackets stay ASCII.

Design decisions in force:

- Edits address rows by id. If a sheet has an edit step (`PlanStep::is_edit`), its script
  carries `__rid` from the source (`export::carries_rid`).
- Added rows are written inline as literal frames or `VALUES` and merged by position (`__pos`).
- If the sheets of an `append`, `concat` or `merge` join have different types in a column,
  the DuckDB script casts each side to the app's type (`sql::sql_supertype`). DuckDB's own
  choice differs: a date and an integer make a date, and the integer does not convert.
- `SetCells` patches and `Lookup` tables are written inline. The script does not read sidecars.
- A pattern without ASCII punctuation replaces as plain text, as in the app
  (`export::literal_replace`). `$1` and `$name` replacements become RE2 `\1` (`export::re2_replacement`).
- A freq sheet over a date `fmtstr` or a number format groups by the shown text in both scripts.
- CSV sources name date and text columns. Reason: only ISO dates load as dates, and `082053`
  must stay text.

## Join types and aggregators (S-105)

A join type and an aggregator are text only at the edge. The code parses each one once, and the planner and both exporters match
on an enum with no wildcard arm. A new value does not compile until all three handle it.

- `JoinHow` (`src/sheet/join.rs`): the join types. `parse` also reads `outer`, VisiData's name for `left`.
- `Agg` (`src/sheet/columns.rs`): one value for a group. `Agg::expand` also reads `q<n>`, which gives percentiles.
- The SQL median, percentiles and quartiles read the column as `DOUBLE` (`sql_agg_of`). On a `DECIMAL`, DuckDB rounds them to the scale of the column.
- `AddcolAgg` (`src/sheet/columns.rs`): an aggregator of `:addcol-aggregate`. `Display` writes the text that `parse` reads.
- `Action` keeps the text of an aggregator, because `vd.register_aggregator` adds names at run time.
- `:pivot` has its own list: its `count` counts rows, not values. S-87 owns that list.

## What exports

Sources, by `SourceKind`:

| Kind | Python | DuckDB |
|---|---|---|
| CSV, TSV | `pl.scan_csv`; `pl.read_csv(...).lazy()` when gzip or zstd | `read_csv_auto` with Polars' names |
| Parquet | `pl.scan_parquet` | `read_parquet` |
| Arrow | `pl.scan_ipc` | `read_arrow` (`nanoarrow` community extension) |
| JSON, JSONL | `pl.read_json`, `pl.scan_ndjson(…, infer_schema_length=None)` | `read_json_auto` |
| xlsx | `pl.read_excel` plus casts | `read_xlsx` (`excel` extension) plus casts |
| SQLite | `pl.read_database` over `sqlite3` | `sqlite_scan` |
| DuckDB | `duckdb.connect(...).sql(...).pl()` | `ATTACH ... (READ_ONLY)` |
| new sheet (`A`) | empty `pl.DataFrame` with schema | `SELECT ... WHERE false` |

Plan steps: every `PlanStep` variant has an arm in `py_step` and `sql_step`.

View state: type casts (also `len`, SI floats, custom dates), regex filter, `:filter-expr`,
sort, hidden columns, key columns and column order.

Derived sheets (`Derivation`): `Copy` (`g"`, `:dup`), `Freq` (`F`, `gF`, with bins and
aggregators), `Rids` (`"`, dedupe), `Values` (freq dive, `dive-except`), `Sql` (`:sql`),
`Join`, `Diff` (row diff), `Describe` (`I`), `Unfurl` (`zM`), `PivotCount` (`W`),
`Unpivot`, `Pivot` and `Corr` (`:corr`). Tail sheets export from their file.

## Correlation export (S-92)

W-05 needs `:corr` in its exports.

- `Sheet::corr_columns` picks the input columns and the headers. `corr_from` and `corr_code` both call it, so the app and the exports agree.
- Each input column is one row: a `select` (Polars) or `SELECT … UNION ALL` (DuckDB) over the parent's view.
- A cell is `pl.corr` or DuckDB `corr` of the pair, cast to `Float64`. A pair leaves out rows with a null in either column.
- A non-finite result, such as a constant column's, is null, as in the app.
- The golden case `corr-export` checks nulls and a constant column.

## What does not export

Each refusal is an `Err` that starts with `export:`. The toast shows it.

| Case | Error text (verified in `src/export/`) |
|---|---|
| sheet without file or lineage: schema diff, `:bar`, plots, `:hits`, `:undotree`, columns sheet, listings, options, macros, parts, Lua `vd.push_sheet` | `export: can't rebuild "<name>"` |
| transpose (`T`) | `export: a transposed sheet has no script` |
| pivot with a Lua aggregator | `export: Lua aggregator "<name>" can't be exported` |
| melt of a list or struct column | `export: melt of a list or struct column isn't exported` |
| `zM` under `unfurl_empty` | `export: zM under unfurl_empty isn't exported` |
| edited derived sheet (S-45 A) | `export: "<name>" was edited; :save it and export the file` |
| rows from a Lua loader | `export: rows came from a Lua loader; ...` |
| a member of an archive | `export: <member> is inside an archive; extract it and open that file` |
| a workbook or database from S3 | `export: <url> is a temporary copy here; download it first` |
| stdin | `export: stdin can't be re-read` |
| option `regex_skip` | `export: option regex_skip left out lines of <path>; ...` |
| a CSV row longer than its header | `export: a row of <path> has more fields than its header; ...` |
| a CSV with irregular quotes | `export: <path> has irregular quotes, ...` |
| option `xlsx_meta_columns` | `export: read with xlsx_meta_columns; ...` |
| `header` other than 1 | `export: read with header <n>; ...` |
| other non-default read options | `export: read with <name> <value>; exports read with the defaults` |
| bzip2 or xz file | `export: Polars and DuckDB can't read <codec> files` |
| fixed, USV, LSV, JSONLA, YAML, TOML, HTML, zip, directory, Postgres, XML, msgpack, text | `export: Polars has no <kind> reader` / `export: DuckDB has no <kind> reader` |
| `:exec-sql` result | `export: an :exec-sql result can't be re-read` |
| describe (`I`) of a view with no columns | `export: nothing to describe` |

SQL only:

- Columns that differ only by case: `export: DuckDB can't hold columns differing only by case: "<name>"`.
  Reason: DuckDB folds the case of quoted identifiers too.
- Every column hidden: `export: every column is hidden; nothing left to export`.
  Reason: DuckDB has no `SELECT` of no columns.

## Export as a test oracle

`app::golden::golden_case` runs each `tests/golden/<case>/` script, then calls
`app::golden::roundtrip` on the final view. `roundtrip` does these steps:

1. It runs `export::to_sql` through `duckdb -csv -c ".read export.sql"` (`duckdb_csv`).
2. It runs `export::to_python` with `$VDRS_PYTHON` (default `python3`). `polars_csv` changes
   the last `print` to `write_csv`.
3. It normalizes both outputs and the view with `app::golden::table`: floats to 9 digits,
   `NULL` to empty, booleans to lower case, timestamps to one form.
4. It sorts the rows, unless the case is `ordered`, and compares them.

Marker files in a case folder:

| File | Effect |
|---|---|
| `no-export` | skips both scripts; the file says why (7 cases) |
| `no-sql` | skips the DuckDB script only; the file says why (10 cases) |
| `ordered` | compares rows in view order (8 cases) |
| `export-py` | `docs-*` only: the guide shows the Python script instead of the screen |

If DuckDB or Polars is missing, the step is skipped. If `VDRS_REQUIRE_TOOLS` is set, a missing
tool fails the test. `just` sets it.

The generated cases (`app::generated`, proptest) call the same `roundtrip`. They drop
failures that contain `: export: `, so a documented refusal passes.
Unit tests in `src/export/tests.rs` check script shape and refusals (`schema_diff_from`, `.txt`).

## Open

- `tests/golden/latin1/no-export` gives a DuckDB reason only ("DuckDB rejects invalid UTF-8").
  A `no-sql` marker would also run the Python script. Not verified that Polars reads the file.
- The plan panel shows the window plan with its slice, not the full view plan.
- Not built: transpose export (a `ponytail` comment proposes Polars `transpose`), `zM` under
  `unfurl_empty`, melt of nested columns, Lua-aggregator pivots.
