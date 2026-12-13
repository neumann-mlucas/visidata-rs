# S-15 — Feature inventory (what `visidata-rs` actually ships)

Status: **landed 2026-10-16**; keys re-aligned with VisiData 2026-11-08 (S-26 phase 0, S-21 A) and 2026-11-14 (S-26 §0 sweep: `s t u zs zu zc zo _ g% <C-v>`); re-verified against `Keymap::defaults()` / `exline::parse` on 2026-11-05; §3.10 lists the open-features pass of that day, §3.11 the 2026-11-07 additions. Planned work: `../tasks.md` roadmap.

User-facing reference: [`docs/index.html`](../index.html) (GitHub Pages). Unit tests fail if it misses a default key binding or documents an ex command that doesn't exist. This is the authoritative list of what the `vdrs` binary and companion crate expose. Update when a user-visible surface changes.
Phase: n/a (cross-cutting documentation)
Depends on: all prior specs
Blocks: nothing — reference material

## Why this spec exists

Previous specs (S-01…S-14) describe *decisions*. This spec describes *the shipped surface*: every reader, action, keybind, exline command, Lua function, derived-sheet type, and plan-visualization. If you can't find a feature named below, it isn't shipped — regardless of what other specs say.

## 1. CLI surface

```text
vdrs <path>                  open a file
vdrs <path> <path> …         a sheet per file, the first on top (q goes to the next)
vdrs -                       read from stdin (auto-sniffed); with no file, a pipe is read too
vdrs --name value <path> …   any registry option (O) for the files after it; --name=value, --name for true; -d X = --delimiter X
vdrs <path> +row|+col:row    cursor there (row from 0) once the file's rows land
vdrs -N / -c FILE            no config files / FILE in place of init.lua
vdrs -g / -n / --            VisiData's switches, accepted and ignored / end of options
vdrs --format <fmt> <path>   override format detection (csv|tsv|parquet|arrow|jsonl|json|xlsx|sqlite|fixed|usv|lsv|jsonla|yaml|toml|html|zip)
vdrs --headless <path> …     print source, schema, and first N rows (Polars table) per file, no TUI
vdrs --head N                limit --headless row count
```

Entry point: `src/main.rs`; `src/cli.rs` walks `argv` into `Set`/`Pos`/`Open` steps before clap sees the flags (S-65 §2.3). An unknown `--name` exits 2 naming the closest option; a load option (`options::LOAD`) after the last file is a start warning. Command-line values: `from = command line` on `O`, kept across a config reload (`Plugins::cli`), never written by `z<C-s>`. A missing file fails before the TUI starts, naming the path. Every file loads before the TUI starts (`App::with_files`); a sheet under the top one materializes when `q` uncovers it.

## 2. Readers (nineteen formats + stdin, compression layers and tar)

| Format | Extensions | Backend | Behavior |
|---|---|---|---|
| CSV | `.csv` | Polars `LazyCsvReader` | first row = header; option `csv_skipinitialspace` (default on, VisiData's) strips leading blanks from names and text cells when inference saw any (`LoadedSource.csv.stripped`; export strips too; S-48); a file with blank lines inside its data drops its all-empty rows; blank lines only at the end drop just those rows (S-49) |
| TSV | `.tsv`, `.tab` | Polars (`\t` separator) | first row = header; blank lines skipped as CSV (S-49) |
| Parquet | `.parquet`, `.pq`; a directory with `-f parquet` | Polars `scan_parquet` | native lazy; `-f parquet dir/` scans `dir/*.parquet` as one table |
| Arrow IPC | `.arrow`, `.ipc`, `.feather` | Polars `scan_ipc` | native lazy |
| JSON Lines | `.jsonl`, `.ndjson` | Polars `LazyJsonLineReader` | one record per line; blank and `#` / `//` lines skipped (copied to a tempfile when present, S-42 A); a line that isn't an object becomes `{"": true}`, an error row (files up to 256 MiB; S-44 A) |
| JSON | `.json` | Polars `JsonReader` (eager) | array of records; a `.json` file holding JSON Lines is sniffed and read as JSONL |
| Excel/ODS | `.xlsx`, `.xls`, `.xlsm`, `.xlsb`, `.ods` | `calamine` → DataFrame | one worksheet (list when several; `file:Sheet`), a column whose cells are all numbers, all true/false or all dates loads with that type; a mixed column loads as text (S-24 R3); empty header names preserved |
| SQLite | `.sqlite`, `.sqlite3`, `.db` | `rusqlite` (bundled) | one table (list when several; `file:table`) ordered by `rowid`; a column holding only integers loads as integers, only numbers as floats, anything else as text, nothing lost (S-24 R3); UTF-8-lossy decode (handles invalid-unicode TEXT) |
| DuckDB | `.duckdb`, `.ddb` | the `duckdb` program (`vd.option("duckdb_cmd")`), Parquet tempfiles | always VisiData's index (name, schema_name, table_type, rows, cols, keys, source); `<CR>` / `file:schema.table` opens one, typed; `:exec-sql` runs SQL in the file (last query's rows open, index reloads); `:save x.duckdb` = `CREATE OR REPLACE TABLE <sheet>` |
| Fixed width | `.fixed`, or `--format fixed` | `reader/text.rs` (eager) | columns where the header row has text, widened to the data (VisiData's `columnize`); values keep their padding; text columns (S-42 B) |
| USV | `.usv` | `reader/text.rs` | `␟` between fields, `␞` after rows; first row = header; text columns |
| LSV | `.lsv` | `reader/text.rs` | `key: value` lines, blank line between records, a line without `:` continues the key; columns in order of first appearance; missing = empty text |
| JSON arrays | `.jsonla` | `serde_json` → Polars `JsonReader` | first line = header array, then one array per row; JSON types kept |
| YAML | `.yaml`, `.yml` | `yaml-rust2` → JSON records → Polars `JsonReader` | one list document → a row per item; one other document → one row; several documents → a row each (S-42 D) |
| TOML | `.toml` | `toml` → JSON record | one row, a column per top-level key; tables are structs, arrays lists; datetimes text |
| HTML | `.html`, `.htm` | `scraper` | always the index (VisiData's `name rows cols id classes title aria_label caption summary heading`): each `<table>` (`id`, else `table_<i>`) and `links`; `<CR>` / `file:name` opens one. Header rows (`th`, scope col) join with `_`, colspan/rowspan fill, no header → first row; a cell's `<a href>`s → `<col>_link<i>` columns; text columns; names stripped |
| Zip | `.zip` | `zip` | always the members list `directory filename ext size compressed_size date_time` (directory `.` at the top); `<CR>` / `file:member` extracts the member to a tempfile and opens it by its extension, or through a Lua loader that claims its name (S-75); deflate, zstd, bzip2 and xz members (S-67 §3.2) |
| Tar | `.tar`, `.tar.{gz,zst,bz2,xz}`, `.tgz` `.tbz2` `.txz` `.tzst` | `zip` (alias `tar`) | members list `directory filename ext size date_time type` (S-67 §3.1); read as a stream through its compression layer; `<CR>` reads up to the member; a member that is an archive (zip or tar) opens as its members list |
| XML | `.xml`, `.svg` | `quick-xml` (`reader/xml.rs`, eager) | VisiData's XmlSheet: a row per element in document order, `tag` (local name), `children` (child elements), `text` (before the first child, lxml's `text`; entities resolved), a column per attribute first seen first; no dive, no `path`/`tail`/`sourceline` columns (S-53) |
| MessagePack | `.msgpack`, `.msgpackz` | `rmp-serde` → JSON records → Polars `JsonReader`; `.msgpackz` through `brotli` | as YAML: a list → a row per item, another value one row (S-53) |
| stdin | `-` | drained to tempfile, sniffed | csvlens-style fallback |
| Text | `.txt` `.text` `.log` `.md`, no extension, `-f txt` | `reader/text.rs` | a row per line in `text` (VisiData `TextSheet`); a first line with a tab reads as TSV; a NUL in the first 8 KiB refuses it (S-75) |
| Directory | a directory | `reader/dir.rs`, `std::fs::read_dir` | the directory sheet (S-67 §4): `directory filename ext size modtime`, `abspath` `mode` hidden, newest first; `dir_depth`, `dir_hidden`; `<CR>` opens a file (directory, archive, Lua loader), `g<CR>` each selected file in one job, `zEnter` an `:open <path> ` prompt for the format, `` ` `` (`open-dir-parent`) the parent, `<C-r>` lists again; read only |
| Postgres | `postgres://` `postgresql://` URL | `postgres` crate, `tokio-postgres-rustls`, `sslmode` as libpq, VisiData's `/db/table` form (cargo feature `postgres`, off by default; `src/pg.rs`) | index `name schema_name table_type rows cols keys` (`rows` from `pg_class.reltuples`); `<CR>` / `url:schema.table` streams `COPY … TO STDOUT (FORMAT csv)`, cast by `format_type` (S-67 §6.4; `timestamptz` read in UTC); `:exec-sql` runs on the server, the last statement's rows as text; `PG*` variables and `~/.pgpass` as libpq; a URL password shows and saves as `***` (title, sessions, history); without the feature an error names it |
| S3 | `s3://bucket/key`, globs, `prefix/` | Polars `aws` (lazy Parquet / Arrow scans), `object_store` (list, get); cargo feature `s3`, off by default (`src/reader/s3.rs`) | Parquet and Arrow objects and globs scan lazily; other formats download to a tempfile and open as files (CSV, JSON Lines included, so local reading rules hold); a prefix ending in `/` is a directory sheet (`<CR>` lists a prefix, `` ` `` goes up); credentials from `AWS_*`, else the `AWS_PROFILE` / `default` section of `~/.aws/credentials` and `~/.aws/config`; options `s3_endpoint`, `s3_anon`; read only; without the feature an error names it |
| Compressed | `*.gz` `*.zst` `*.bz2` `*.xz` suffix (any case) | `flate2`, `zstd`, `bzip2`, `lzma-rust2` → tempfile (`src/reader/codec.rs`) | one layer; format from the inner extension (`.json.zst`) or `--format`; stdin by magic bytes; `:export` refuses bzip2 and xz (Polars and DuckDB don't read them) |

**Deliberately out of scope** (per direction §1): stata, hdf5, numpy, xpt, png, http. These are candidates for `vdrs-ext-<fmt>` Lua plugin crates (per S-09 extension ADR) when a user asks.

Entry: `src/reader.rs:open()`.

## 3. User-triggered Actions

Full enum: `src/action.rs`. Grouped by category:

### 3.1 Cursor / scroll (cosmetic — no re-materialize)

| Action | Default key | Semantics |
|---|---|---|
| `CursorDown`, `CursorUp` | `j`, `k` | row ±1; supports count prefix (`3j`) |
| `CursorLeft`, `CursorRight` | `h`, `l` | col ±1 |
| `PageDown`, `PageUp` | `<C-f>`/`<C-d>`/`<PgDn>`, `<C-b>`/`<C-u>`/`<PgUp>` | one screen of rows |
| `GotoTop`, `GotoBottom` | `gg`, `G` | first/last row of the whole view (G waits for the background row count) |
| `GotoLeftmost`, `GotoRightmost` | `gh` or `0`, `gl` | first/last column |
| `StartGoRowInput` / `GoRow { n }` | `zr` / `:go-row-number n` | prompt for a row number: 0-based, negative from the end, clamped with a toast (VisiData `go-row-number`, S-68) |
| `PageCols { right }` | `Ctrl+Left` / `Ctrl+Right` | one screen of columns; the cursor on the first scrolled column (VisiData go-left/right-page, S-68) |
| `StartGoColInput` | `zc` | prompt for a column number: 0-based, negative from the end, clamped with a toast (VisiData `go-col-number`) |

All vertical moves go through `App::goto_row`, which re-centres the 1024-row window when the target is outside it. The title shows `row N/total` (1-based; `?` while counting).

### 3.2 Column meta (data-affecting via `View` state, not plan mutation)

| Action | Key | Exline | Semantics |
|---|---|---|---|
| `FreezeColumn` / `UnfreezeAll` | vim profile `zs` / `zc` | `:freeze` / `:unfreeze` | pin cols up to the cursor to the left of the viewport |
| `FreezeCol` | `'` | `:freeze-col` | VisiData `freeze-col`: `<col>_frozen` after the column, a `Derive` copy with its type casts, aggregators, fmtstr and width (`Sheet::freeze_col`, S-46 A) |
| `ResizeColMax` | `_` | — | toggle the column between full width (widest loaded value, at most the screen width less 1) and default (VisiData `resize-col-max`); on a plot `_` zooms to fit |
| `ResizeColsMax` | `g_` | — | every visible column to full width; all full: back to default (VisiData `resize-cols-max`, S-61). Set widths live in `View.width_set`, so each width command is one undo step (`Sheet::keep_display_change`) |
| `SetWidth { width, all }` | `z_`, `gz_` (prompt) | `:width N`, `:widths N` | exact width of the column / every visible column, narrower than the values too (`SheetState::width_set`; VisiData `resize-col-input`, `resize-cols-input`) |
| `ResizeColHalf` | `z-` | — | halve the column's width (VisiData `resize-col-half`) |
| `HideCol` / `UnhideAll` | `-` / `gv` | `:hide` / `:unhide` | View.hidden set |
| `HideUniform` | `g-` | `:uniform` | hide columns with ≤ 1 distinct value; none found: "no uniform columns" and no undo step |
| `KeyCol` (toggle) / `UnkeyAll` | `!` / `z!` | `:key` / `:unkey` | View.keys vec (preserved order); key columns lead, stay pinned as others scroll (`View::pinned`), name bold italic in `key_fg`, `║` after them (S-75) |
| `SlideCol { by }` / `StartSlideInput { left }` / `Order { columns }` | `H` `L` / `gH` `gL` / `zH` `zL` | `:order a b c` | `View.order`: non-key columns placed first in that order (keys stay first; slides stay inside their section); `[` `]` on the columns sheet writes its row order back; sessions save `order` (S-34) |
| `StartRenameColInput` → `RenameCol { new_name }` | `^` | `:rename NEW` | plan.rename() + updates hidden/keys/casts/filter/sort refs; refuses a visible column's name, moves a hidden one aside to `<name>_1` (S-53) |
| `RenameColsFromRows { all, overwrite }` | `z^` / `g^` / `gz^` | `:rename-col-selected` `:rename-cols-row` `:rename-cols-selected` | columns named after their cells in the selected rows (else cursor row), joined by a space; `g^` only unnamed ones (empty or `column_<n>`); one undo step; the names come from a background scan (`Sheet::names_from_rows`, S-43 A) |
| `CleanNames` | — | `:clean-names` | visible column names as identifiers, one undo step (S-69) |
| Option `xlsx_meta_columns` | `vd.option`, `:set` | — | later xlsx opens add `X_fontColor`, `X_fillColor` (resolved `AARRGGBB`, null when unset) after each column; kept on `LoadedSource.xlsx_meta` (sessions set it around `:open`, `:export` refuses); the CLI file reads `init.lua`'s reader options too (S-38 D) |
| Option `postgres_schema` | `vd.option`, `:set` | — | schema of a bare Postgres table: `postgres://h/db/t` (VisiData's form) and `db:t`; default `public` (S-72) |
| Option `regex_skip` | `vd.option`, `:set` | — | later CSV/TSV opens drop lines matching `^(?i:re)` through a tempfile; `CsvRead.regex_skipped`; `:export` refuses (S-69) |
| Option `json_ensure_ascii` | `vd.option`, `:set` | — | default on: `.json`/`.jsonl` saves escape non-ASCII as `\uXXXX` (UTF-16 pairs), as Python `json.dumps` (S-69) |
| Option `header` | `vd.option`, `:set` | — | rows read as column names by later opens of CSV/TSV, xlsx (also its parts), fixed width, usv: 0 → `column_1…`, N → each column's N cells joined (VisiData's); kept on `LoadedSource.read` (part dives, sessions set it around `:open`); `reader::open_with` (S-43 A) |
| Display options | `vd.option`, `:set`, `--name value`; `zZ` | — | live, VisiData's: `disp_date_fmt` (strftime of dates without their own `fmtstr`, `@` columns too), `default_width` (autosize cap, default 40, VisiData 20), `disp_truncator` (mark of a cut cell), `disp_splitwin_pct` (second pane's percent, 0 = half; `zZ` opens `:set disp_splitwin_pct`), `scroll_incr` (wheel rows, sign ignored); `Theme::set_display` (S-65 §3.2) |
| Load options | `vd.option`, `:set`, `--name value` | — | `csv_delimiter`, `csv_quotechar` (csv), `delimiter` (tsv, `-d`), `skip` (csv/tsv lines before the header), `max_rows`, `filetype` (as `-f`), `clean_names` (VisiData's `cleanName`); `reader::ReadOpts`, kept on `LoadedSource.read`; a session sets the changed ones around `:open` and back to the defaults after; `:export` refuses a sheet read with non-defaults (S-65 §3.1) |
| `TypeCastInt/Float/String/Date/Currency` | `#` / `%` / `~` / `@` / `$` | `:type int\|float\|string\|date\|datetime\|date-only\|currency` | `View.type_casts` applied in window_plan; `TypeCastDateAs { time }` = `:type datetime` / `:type date-only` (`@` with the type named, for sessions); a number or Boolean to a date or datetime is seconds since 1970 in UTC (VisiData: `fromtimestamp`, local time); `$` (`PlanStep::Currency`) strips text to `[0-9.-]` as VisiData, and casts a column of numbers as it is, so `2.5e+20` stays; `$` and `:type decimal` drop the column's view casts (`Sheet::type_step`) and are refused while `:filter-expr` reads it |
| `TypeCastDecimal` | — | `:type decimal` | `PlanStep::Decimal{column, scale, float}`: `(x)` → `-x`, keep `[0-9.+-]`, cast `Decimal(38, scale)`; a float column casts its text whole (`2.5e+20` keeps its exponent); scale = most digits after the point in the column (a scan), at most 18; a float column counts its shortest text, so `12.50` loaded as a float gives scale 1; exports to Polars and DuckDB (S-69) |
| `TypeCastJson` | — | `:type json` | `PlanStep::Json`: `str.json_decode` with the type inferred from every value (S-22 C); export: `str.json_decode(dtype)` / DuckDB `from_json(c, structure)` |
| `TypeCastLen` | `z#` | `:type len` | VisiData type-len: a view cast to `LEN_CAST` (UInt32, picked by no other cast); `len_expr`: list items, struct fields, else characters of the text; columns sheet type `len`, `gz#` on selected columns; export `list.len` / `str.len_chars`, DuckDB `len` / `length` (S-46 B2) |
| `ExpandCol { depth }` / `StartExpandDepthInput` / `ExpandCols { depth }` | `(` / `z(` `gz(` / `g(` | `:expand-col` … | `PlanStep::Expand`: struct fields as `col.field` columns right after the struct, list items as `col[0]`… (as many as the longest list; null past a shorter one; S-53) (depth 0 = all the way; taken names get `_2`), struct hidden; one undo step; `(` on an expanded struct only shows its columns again (S-22 A) |
| `OpenColumns` / `OpenColumnsAll` | `C` / `gC` | `:columns-sheet` `:columns-all` | `Origin::Columns`, keyed on `name` (`gC`: `sheet`, `name`, as VisiData's `nKeys = 2`, S-53): a row per column (hidden too) `name width type value aggregators sortorder key` (`gC`: `sheet` first); `e` on name/width/type/value/aggregators, `d` / `g-` `gd` hide, `Enter` freq, `U`/`R` write back to the listed sheet(s), one undo step per sheet (S-25 P3) |
| `KeySelected { on }` / `TypeSelected { name }` | `g!` `gz!` / `g#` `gz#` `g%` `g~` `g@` `g$` | `:key-selected` … | columns sheet only: key / unkey / cast the selected rows' columns; elsewhere `g%` opens `:precision ` (VisiData `setcol-precision-input`) |
| `StartAggregateInput { memo, selected }` → `AggregateCol` / `MemoAggregate` / `AggregateCols` | `+` / `z+` / `g+` | — | `View.aggregators` `(column, agg)`: `F` adds `{col}_{agg}` columns in view column order and hides percent/histogram; `z+` toasts `col_agg=v` over selected (or all) rows; `g+` on the columns sheet: selected rows, or every visible non-key column; export: freq lineage emits the same aggs (S-25 P4); `p10`…`p99` (VisiData's 15 percentiles, linear, cast to the column's type) and `q3 q4 q5 q10` (expand to their percentiles; S-42 C); `skew` `kurtosis` (sample, as DuckDB) and `outliers` (Tukey 1.5 IQR count; S-76) |
| `ContractCol` | `)` | `:contract-col` | view only: hide the struct's columns, show the struct, cursor onto it |
| `UnfurlCol` | `zM` | `:unfurl-col` | derived sheet `unfurl(col): parent`, `Origin::Unfurl` / `Derivation::Unfurl`: `col_key` (position / field) + `col_value` in the column's place; empty list drops its row (kept, key and value null, under option `unfurl_empty`, `:set` live; S-42 C), null keeps it as item 0; struct values text when field types differ (S-22 B) |

### 3.3 Sort / filter / search

| Action | Key | Exline | Semantics |
|---|---|---|---|
| `SortAsc` / `SortDesc` | `[` / `]` | `:sort [+-]<col>` | adds/updates current col as a sort key (multi-col) |
| `ClearSort` | vim profile `zo` | `:unsort` | drop sort state |
| `FilterCurrentColumn { regex }` / `SetFilter { column, regex }` | `gz\|` (prompts) | `:filter <col> <regex>` | regex over the column's text (any dtype); bad regex / unknown column rejected with a toast |
| `ClearFilter` | `zf` | `:unfilter` | — |
| `SearchNext` / `SearchPrev` | `n` / `N` | — | next hit in the search's direction / against it, whole view, wrapping; the first scans the view in a job, later ones reuse its hits (`App.search_hits`) until the search, the cursor column searched, the rows (edits, filters, casts, sort) or the column order change |
| `StartSearchInput { all_columns, backward }` | `/` `?` / `g/` `g?` | — | case-insensitive regex in the cursor column (at each `n`) / every visible column (VisiData search-col / search-cols) |
| `StartSearchKeysInput` | `r` | — | the same regex over the visible key columns (the first visible column without keys), forward; `n`/`N` repeat; the cursor column stays (VisiData search-keys, S-41 C) |
| `StartSearchExprInput { backward }` | `z/` / `z?` | — | next row where a SQL predicate holds (hidden columns allowed) |

Selections key on row ids (position in the base plan), so they survive sort and filter.

### 3.4 Derived sheets

| Action | Key | Exline | Semantics |
|---|---|---|---|
| `OpenFreqTable` | `F` | — | `Sheet::freq_from()` — current col (the freq sheet's key, S-52) with `count` + `percent` cols (2 decimals, half to even as VisiData's `%.2f`: 3.125 → 3.12); `numeric_binning`: `freq_binned` ranges in a job, dive by bin index (S-35 C1) |
| `Pivot { index, on, values, agg }` | — | `:pivot <index> <on> <values> [agg]` | `sheet::pivot_df` (Polars dropped `pivot_stable`); eager |
| `Unpivot { on, index }` | — | `:unpivot <on,on> -- <idx,idx>` | `LazyFrame::unpivot`: VisiData's `Variable`/`Value`, row-major, nulls dropped, index columns as keys, S-44 error flag not melted; columns of mixed types melt as text; a hidden index column is left out (VisiData keeps it); an index column named `Variable` or `Value` is refused (S-58) |
| `Diff { path, keys }` | — | `:diff <path> [key1,key2,...]` | schema diff or full outer join flagging only_a/only_b/changed |
| `Tail { path, follow }` | — | `:tail <path> [--follow\|-f]` | 2s tick re-reads; auto-scroll when at bottom |
| `OpenCellFile` | `zo` | — | open the cursor cell's text as a path (`Open`; VisiData `open-cell-file`) |
| `OpenUrl` | — | `:open-url` | `$BROWSER` (read at start) on the cursor cell's text, from the run loop with the terminal restored; a text that starts with `-` is refused (S-69) |

### 3.5 Selection

| Action | Key | Semantics |
|---|---|---|
| `SelectRow` / `ToggleSelectRow` / `UnselectRow` | `s` / `t` / `u` | View.selected (`BTreeSet<u64>` of row ids — position in the base plan); cursor moves down after, as VisiData |
| `SelectBefore` / `UnselectBefore` | `zs` / `zu` | rows from the top to the cursor; background job |
| `SelectRows { span, op }` | `gt` `zt` `gzs` `gzu` `gzt` | toggle every row; toggle rows above the cursor; select, unselect or toggle from the cursor down; one undo step (S-68) |
| `SelectEqualRow { typed }` / `SelectExactCell` | `g,` `gz,` / `z,` | rows equal to the cursor row in every visible column, by shown text or typed value; `z,` the cursor cell by typed value (S-68) |
| `GotoSelected { forward }` | `}` / `{` | VisiData go-next/prev-selected: cursor to the next (previous) selected row, view order; `Sheet::rids_to_selected`, background job (S-50) |
| `ValueChange` / `NullChange { forward }` | `>` `<` / `z>` `z<` | VisiData go-next/prev-value, go-next/prev-null: down (up) the column to a different value / a null, loaded rows (S-50) |
| `SortChange { descending }` | `z[` / `z]` | VisiData `edit_ordering`: add the column, flip it, or drop it when the direction is the same; lower sort columns go (S-68) |
| `SortKeysAdd { descending }` | `gz[` / `gz]` | the key columns move to the end of the sort (S-68) |
| `SortKeys { descending }` | `g[` / `g]` | VisiData sort-keys-asc/desc: sort by the key columns, replacing the sort; none → toast (S-50) |
| `Melt` | `M` | VisiData melt: `Unpivot` of the visible non-key columns, keys as index (S-50); `:melt` without arguments runs it (S-81) |
| `Transpose` | `T` | VisiData transpose: `Sheet::transpose_from`, eager, refused past `MAX_CELLS` (10M, as copy); a row per visible non-key column, a column per row named by its key values (`_`-joined; row number without keys), first column = key names (`column` without keys), all text; repeated names get `_duplicated_<i>`, never another column's name (S-51) |
| `FreqKeys` | `gF` | VisiData freq-keys: `F`'s sheet (`Sheet::freq_binned`, S-52) over every shown key column, each grouped by its shown text (fmtstr, number format), then count, percent, histogram (`freq_*` when a key has one of those names) and aggregators, count desc; `<CR>`/`g<CR>` → `rows_with_keys` on that text (nulls match); exports (S-51, S-52) |
| `JoinAll { how }` | `g&` | `:join-all <how>`, VisiData join-sheets-all: `join_from` chained over the sheets below, nearest first, on the active sheet's keys; an edit goes back to every sheet behind the cell, through the inner joins (`JoinSources::inner`) (S-51, S-52) |
| `OpenCell` | `zEnter` | VisiData open-cell: `Sheet::open_cell`, list/struct/JSON text → table, one column or `key`/`value` rows (`Origin::Cell`); `<CR>` there → `open_cell_row`; mixed types → text, NaN/inf too; JSON and TOML keep source key order (S-51) |
| `DiveExcept { selected }` | `zEnter` / `gzEnter` on a freq sheet | VisiData dive-except(-selected): `Derivation::Values { except }`, the parent's rows whose key is in none of the picked bins (nulls stay unless the null bin is picked); on `gF` the complement of `rows_with_keys` (S-46 B) |
| `JoinCols` | `:join-cols` | VisiData join-cols, columns sheet only: `Sheet::join_cols`, a `Derive` of `COALESCE(CAST(c AS VARCHAR), '') \|\| value_joiner \|\| …` named with `name_joiner`, placed before the cursor row's column; options `name_joiner` (`_`), `value_joiner` (` `), `Kind::Text` keeps blanks (S-46 B3) |
| `AddColAggregate { aggs }` | `:addcol-aggregate <aggs>` | VisiData addcol-aggregate: `Sheet::addcol_aggregate`, a `PlanStep::GroupAgg` per aggregator, `agg_of(col).over(keys)`; `rank` is a dense rank within the key group, descending when the column sorts descending (S-46 B4); `cumsum`, `delta`: running total and change in the sort order as it was, `by` = the column then the sort columns (S-77 §3) |
| `AddColWindow { before, after }` | `w`, `:addcol-window <before> <after>` | VisiData addcol-window: `Sheet::addcol_window`, a `PlanStep::GroupAgg` `window:<b>:<a>`: `concat_list` of shifts, sliced at the ends, in the sort order as it was; `array_mean` of it is a moving average (S-77 §2). A list or struct column compares as its JSON text (`sheet::text_expr`, `any_text` → `py_json`); `sqlexpr::parse_on` refuses arithmetic on it, `refuse_nested` every type but `len` (S-81 §2.1) |
| `Bin { edges }` | `:bin [n \| edge…]` | `<col>_bin`: a `Derive` `CASE` of `F`'s `numeric_bins` ranges (same labels and bin per value), or the given edges, null outside, labels with two decimals or as many as an edge has (S-77 §1) |
| `AddColSource` | `:addcol-source` | VisiData addcol-source: the cursor column's last `Derive` expression, `Sheet::derive` on `origin.parent()` (the source sheet's own undo step); refused for a column not made with `=` or a sheet whose source isn't open (S-69) |
| `AddColRankSheet` | `:addcol-rank-sheet` | VisiData addcol-rank-sheet: `<sheet>_sheetrank`, the dense rank of the key tuple, sorted keys first in their direction, null lowest (S-46 B4) |
| `AddColAgg { name, agg, by, over, casts }` | `:addcol-agg` | the `GroupAgg` step spelled out; sessions replay the two above with it (S-46 B4) |
| freq dive order | `<CR>` `g<CR>` `zEnter` | rows come bin by bin in the freq sheet's order: bin order, first seen for a number or date, else the biggest bin first (VisiData `openRows`) (S-46 B) |
| `StartGoColRegexInput` | `c` | VisiData go-col-regex: next column whose name matches, wrapping (S-50) |
| `ExPrompt { cmd }` | `o` / `Ctrl+S` / `&` | VisiData open-file, save-sheet, join-sheets-top2: the ex line holding `open ` / `save ` / `join <sheet below> ` (S-50) |
| `SelectToSelected { forward }` | `z}` / `z{` | the cursor row through the next (previous) selected row, view order; none → `no selected row`; `Sheet::rids_to_selected`, background job (S-41 B) |
| `SelectAll` / `UnselectAll` | `gs` / `gu` | every row of the view (needs the row count) |
| `SelectByRegex { regex, unselect, all }` | — | regex (case-insensitive, VisiData's `regex_flags` `I`) over the current col, or any visible col (`all`); whole view; `Sheet::rids_matching_any` (S-41 A); a bad regex or no match makes no undo step |
| `StartSelectInput { unselect, all }` → prompt | `\|` `\\` `g\|` `g\\` | — |
| `SelectExpr { expr, unselect }` | `z\|` / `z\\` (prompt) | `:select <pred>` / `:unselect <pred>`: rows where a SQL predicate holds; background job; a failed or empty one makes no undo step |
| `DupSelected` | `"` | new sheet filtered to selected rows via `Sheet::dup_selected_from` |
| `CopyRow` / `CopySelected` / `CopyCell` / `CopyCells` | `y` / `gy` / `zy` / `gzy` | register (`App.register`, one per app): cursor row / selected rows in view order (every column, hidden too, typed) / cursor cell / current column of selected rows; background job; over 10M cells refused (S-18 A) |
| `SysCopyRow` / `SysCopySelected` / `SysCopyCell` / `SysCopyCells` | `Y` / `gY` / `zY` / `gzY` | same rows as text to the system clipboard: visible columns as TSV with header / raw cell / one value per line; `clipboard_copy_cmd` or OSC 52 (S-18 B) |
| `SysPasteCells` / `SysPasteCellsSelected` | `zP` / `gzP` | system clipboard (`clipboard_paste_cmd`, else the last terminal paste) as TSV lines into cells from the cursor / into selected rows, cursor column rightwards; extra lines add rows; all fit or refused; one undo (S-18 G) |
| `OpenSysPaste { format }` | `gP` / `:open-syspaste [filetype]` | VisiData open-syspaste: the clipboard's text (paste command, else the last terminal paste), trimmed, through `reader::open_bytes` as sheet `syspaste` (S-46 B6) |
| terminal paste (bracketed) | — | table: TSV/CSV → register (header line = column names, else by position; 1 column = cells); prompt: types the first line (S-18 G) |
| `PasteCell` / `PasteCells` / `CutCell` / `CutCells` | `zp` / `gzp` / `zx` / `gzx` | copied cells → cursor cell (first value) / current column of selected rows in view order, cycled (one `SetCells` step; all must fit, else refused whole); cut = copy, then null (S-18 D) |
| `DeleteCell` / `DeleteCells` | `zd` / `gzd` | null the cursor cell / current column of selected rows, register untouched (VisiData `delete-cell(s)`) |
| `AddRow` / `StartAddRowsInput` / `PasteAfter` / `PasteBefore` / `OpenNew` | `a` / `ga` / `p` / `P` / `A` | an `AddRows` step (front of the steps; rows concatenated onto the base by `rebuild_plan`, ids from `1<<62`, f64 position key = midpoint between neighbours in base order, a source row's key is its id); cursor to the first new row; paste matches columns by name (missing → null, extra → new columns, strict type cast or refused); `A` = empty in-memory sheet with column `A` (S-18 F) |
| `DeleteRow` / `DeleteSelected` / `CutRow` / `CutSelected` | `d` / `gd` / `x` / `gx` | a `DeleteRows` step: the rows are masked after all steps (row ids stay base positions); cursor stays, so the next row moves up; deleted rows leave the selection; `x`/`gx` copy (as `y`/`gy`) first (S-18 E) |

### 3.6 Sheet stack

| Action | Key | Semantics |
|---|---|---|
| `OpenSheetSwitcher` | `S` | push meta-sheet listing stack; `<CR>` on row → `SwitchToSheet` |
| `OpenSheetsAll` | `gS` | VisiData sheets-all: `<sheets_all>`, the stack then `Sheets::closed` (data sheets `q` quit, kept by `Sheets::close`); `<CR>` on a closed one → `Sheets::reopen` (S-46 B5) |
| `SwitchToSheet(id)` + `SubmitRow` | `<CR>` | pop sheet-switcher, activate selected; on a sheet with no other dive, the row as `key`/`value` rows (`open_cell_row`, VisiData open-row; S-75) |
| `QuitSheetFree` / `UndoLastQuit` | `Q` / `gU` | `q` without keeping the sheet for `gU` `gS`; the last sheet `q` closed, back on top (S-68) |
| `PopSheet` | `q` | drop active, show one below; unsaved edits → `discard N edits to x? y/N` (`:q!` skips) |
| `StartEditInput` / `StartSetColInput` | `e` / `ge` | edit cursor cell (prefilled) / `:setcol` prompt; source sheets, and pivot (key and added columns only, for every write: `e`, `ge`, `g=`, paste, `:s`; `Sheet::check_writable` against `Lineage.made`)/unpivot/unfurl/`:sql`/join/Lua sheets: the first edit copies the rows into memory (`Sheet::make_editable`; `:refresh` drops the edits, `:export` refuses; S-45 A); a join's `e` also edits the open source sheets' rows (`Sheet::source_cells`) and every join row sharing them (S-45 B) |
| `StartSetExprInput` | `g=` | `:setexpr` prompt; source sheets only (S-21 B) |
| `SetColFake { kind }`, `FakeMask { kind }` | `:setcol-fake kind`, `:fake-mask kind` | `src/fake.rs` (feature `fake`, fake-rs): a fake per distinct value, a `SetCells` step, one undo step; seeded by FNV-1a(`fake_seed`, column, value) when set; `:fake-mask` needs `fake_seed`; options `fake_seed` (kept out of the history file), `fake_locale`; Lua `vd.fake(kind, n?)` (S-70) |
| `JumpPrev` | `<C-^>` / `<C-6>` | the sheet under the active one comes to the top (VisiData `jump-prev`); twice = back (S-26 A7) |
| `HelpCommands` | `z<C-h>` / `z<F1>` / `z<BS>`, `:help` | push a `help` sheet: key, action (`to_ex`), description, menu per sheet-layer chord (S-26 A5), defaults in the user guide's key list order (S-80); menu = VisiData's menu path for a key still bound as by default (`keymap::menu_path`, `src/menu.tsv` from `scripts/gen_menu.py`, S-37 P0d) |
| Operators | vim `d` `y` `c` + `dd`/motion/`i{r,s,c,v,b}` | `App.operator: Pending`; motions `j k G gg H M L <C-d> <C-u> { }` (counts multiply) → rows → `run_ranged` (`cut-row`, `y`, `:'<,'> setcol`); `ic iv ib` act on cells; `.` = `:.,.+N cmd` (S-26 D3) |
| Registers | `:registers`; vim `"x` prefix | `App.registers`: `"0` last yank, `"1`–`"9` cut ring, `"a`–`"z`; `""` = `App.register`; `"+` routes to the system clipboard; a prefixed paste swaps the named one in for that action (S-26 D2) |
| Vim profile | `vd.option("keymap", "vim")` | `plugins::VIM_KEYS`, run as `vd.bind` patches over the defaults (`vim_profile()`; the guide table is generated from it, S-80); new actions `HalfPage`, `ScreenRow`, `ScrollTo`, `CellMotion`, `ValueChange` (loaded rows), `SearchCell` (`^value$`) (S-26 D1) |
| Marks, `q` macros | vim `m{a-z}` `'{a-z}` `q{a-z}` `@{a-z}` `@@` | `App.awaiting: Await` names the next key; `App.marks` (view positions, like the jumplist); `App.macros` (ex steps, session only) replay via `Action::Macro` (S-26 D4) |
| Prompt normal mode | vim `Esc` in a prompt | `LineEdit` normal mode: `h l w b e 0 $ x dw cw D C i a A I u`; input-layer `input_normal`; `Esc` again cancels (S-26 E) |
| Visual | `V` rows, `:visual-block` (vim profile `<C-v>`) block, `Esc`; `:reselect`; `'<,'>` | `App.visual` (anchor + cursor, view rows); verbs `s u y d x e " :` → `run_ranged` (`e`/`:` prefill `:'<,'>`); block `-` hides its columns (undoable); highlighted reverse; status line `-- VISUAL --` (S-26 C) |
| Ex ranges | `:A,B cmd` (`5`, `.`, `$`), `:% cmd`, `:g/re/cmd`, `:v/re/cmd`, `:g/col=re/`, `:g{pred}cmd`, `:A,B normal keys` | `exline::ranged` → a job resolves row ids (`rids_in_rows`, `rids_matching`, `rids_where`) → `cmd` runs with them as the selection (`DeleteRow`/`CopyRow`/`CutRow`/`SysCopyRow` → selected forms; `:d` `:y`); the user's selection comes back less what `cmd` unselected, in undo states too; no cmd = select; `:normal` types keys per row, loaded window only, 10k max (S-26 B) |
| `JumpBack` / `JumpForward` / `Jumps` | `:jump-back` `:jump-forward` `:jumps` (vim profile `<C-o>` `<C-i>`) | jumplist of (sheet, view row, column) recorded before `gg G :cursor n N <C-^> Enter F S`; back from the newest first adds the current place; a new jump drops what was ahead; 100 kept (S-26 A7) |
| mouse | `vd.option("mouse", "true")` | `EnableMouseCapture`; wheel = 3 rows; click = cell, header click = column (`widget::column_at`) (S-26 A9) |
| keyboard protocol | — | kitty `DISAMBIGUATE_ESCAPE_CODES` + `REPORT_ALTERNATE_KEYS` (Alt+Shift+`=` arrives as `<A-+>`) pushed at start / after `<C-z>`, popped on exit, suspend, panic (S-26 A6) |
| `ShowVersion` | `<C-v>` | toast `vdrs <version>` (VisiData `show-version`) |
| `Suspend` | `<C-z>` | leave raw mode + alt screen, `kill -TSTP` self, take the terminal back on `SIGCONT` (unix; full redraw without a cursor query) (S-26 A3) |

### 3.7 Plan panel

| Action | Key | Semantics |
|---|---|---|
| `TogglePlanPanel` | `:plan` (was `P`; `P` is paste-before, S-18 F) | sidebar's plan page: Off → Normal (`describe_plan`) → Optimized (`describe_optimized_plan`) |
| `ToggleSidebar` / `CycleSidebar` / `ShowSidebar` | `b` / `Ctrl+G` / `:sidebar [page]` | right-hand sidebar (35 %, starts closed): column (one `I` row for the cursor column, background job keyed by sheet/column/filters/steps), cell (full value), help (sheet-layer bindings), plan (S-23 A) |

### 3.8 Meta

| Action | Key | Semantics |
|---|---|---|
| `StartExInput` → `ExCommand(str)` | `:`, `<Space>` | — |
| `StartDeriveInput` | `=` | new column from a SQL expression, named after it; `name = expr` names it when `name` is new |
| `Save { path }` | — | `:save path.ext` — writes every row of the active sheet's `save_plan()` (`view_plan()`: casts + filter + sort + visible cols; on a sheet with error rows every cell as text, `#ERR` on those rows, S-44 A); writer by extension (csv/tsv/parquet/ipc/jsonl/json); csv/tsv write list/struct cells as Python `json.dumps` text (S-49); a one-column csv/tsv writes a null cell as `""`, as Python's csv, so the row reads back; unknown extension errors without touching the file, as does a view of no columns (every column hidden); `:w` and `:write` aliases |
| `SaveAll { path }` | `g Ctrl+S` | VisiData save-all: every stacked sheet's `save_plan()`; `dir/` → `<table_name>.tsv` each, `.duckdb` → a table each, a repeated name `_2`; another file refuses several sheets (S-46 B7) |
| `CommitSheet` | `z Ctrl+S` | macros / options sheets as before; a DuckDB or SQLite table: VisiData commit-sheet, `Sheet::commit_plan` → `commit::commit`, the diff by row id written by primary key in one transaction after a `y`, then the table read again (S-46 B8) |
| `Quit` | `gq`, `<C-q>` | exit; a macro or session writes it as `:qa` (`:quit` closes one sheet, S-81) |
| `CancelJobs` / `CancelAllJobs` | `<C-c>` / `g<C-c>` | drop the active sheet's / every background job (`working: …`); the window load and row count are not cancelled |
| `RepeatLast` | `:repeat-last` (`.` plots since S-23 C1) | capture of resolved Action (not keystrokes) |
| `ToggleMacroRecord` / `Macro` | `m` | record what `.` captures as ex text (`Action::to_ex`), bind it, save to `macros.lua`; playback waits for jobs between steps (S-19) |
| `Redraw` | `^L` | force repaint |

### 3.9 Input mode

Modal input state (`InputBuf::Search` / `Filter` / `Exline` / `Select` / `Rename`): `InputChar(c)`, `InputBackspace`, `SubmitInput`, `CancelInput`. History on exline via `$XDG_STATE_HOME/vdrs/exline_history`.

### 3.10 Added 2026-11-05 (open-features pass)

| Surface | Key / command | Semantics |
|---|---|---|
| Freq dive | `<CR>` / `g<CR>` on a freq sheet | parent's rows with the cursor's / selected values (text compare, null matches null); rows dived from a freq sheet are a freq sheet again (`Origin::Freq` kept), so `<CR>` goes on to the source |
| Describe | `I`, `:describe` | VisiData's describe sheet: per visible column `sheet` `column` `type` (sheet, type hidden), errors (failed type casts), nulls, distinct (null = one value), mode (first seen on ties); numbers: min max sum median, then `describe_aggrs` (default `mean stdev`; S-76); dates: min max, median when the count is odd (VisiData `#ERR` → empty) (background job) |
| Describe select-cell | `zs` / `zu` on the describe sheet | the parent's view rows the cursor stat describes (`Sheet::described_rids`: errors, nulls, = mode/min/max, median low/high, distinct all, else non-null); a null stat → `no <stat> for <col>`; background job, `JobDone::SelectIn` on the parent (S-41 F) |
| Pivot | `W` | keyed on the key cols (VisiData `setKeys`, so `g.` plots each value column); key cols × current col, counts (absent pair 0, null/empty value column `''`); with `+` aggregators one column per aggregator and value (`sum_Pencil`, VisiData names; S-35 B); no keys → one row |
| Pivot preview | typing `:pivot …` | right half: next argument + columns + aggs, then the pivot of the first 10k view rows (background, Lua aggs too); Enter runs the full pivot |
| Diff prompt | `D` | prompts for a path; key cols are the diff keys |
| Copy | `g"`, `:dup` | lazy copy of the view |
| Select equal | `,` | rows whose current col equals the cursor cell |
| Select first | `:select-first` | freq sheet: select the parent's first view row of each bin (S-69) |
| Select equal selected | `:select-equal-selected` | rows whose current col holds a selected row's value (S-69) |
| Undo / redo | `U` / `R`, `:undo` / `:redo` | per-sheet undo tree of (plan, view, steps) snapshots, 100 states; a change after `U` branches; `R` = child last made or come back from (S-20) |
| Revise last input | `zU`, `:redo-input` | undo, then reopen the last prompt with its text if its change is the one undone (`App::last_input`, S-69) |
| Undo history | `:earlier [n]` / `:later [n]`, `:undotree` (`open_undo_tree`) | walk states in creation order across branches; a sheet of states (id, parent, ago, change, `*` current), `Enter` restores one (S-20) |
| Join | `:join <file\|sheet\|#id> [keys] [inner\|left\|full\|merge\|extend\|append]` | same-named keys; rows in VisiData's order (keys as first seen, left then right-only, each key's rows together); inner/left/full: a non-key column on both sides is `<name>_<col>` on each (VisiData's); null keys match (`nulls_equal`, VisiData's `""`); merge = full + right non-null wins; extend = left + right non-key columns renamed `<name>_<col>` (name = file name before its first `.`); append = diagonal concat + `origin_sheet`; result collected once (background) |
| Substitute | `:s/re/rep/[g][i]`, `*` `g*` `gz*` | `PlanStep::Replace` on selected rows (none: the view's); `*` = new `<col>_re`; exported (S-28) |
| Search hits | `:hits <regex>` | sheet of (row, column, value, keys); `Enter` jumps to the cell (S-28) |
| Search highlight | option `highlight_search`, `:highlight-clear` | the last regex search marks matches in drawn cells only (`search_marks` in `widget.rs`): cursor column, all for `g/`, keys for `r`; `SearchState.unmarked` (S-69) |
| Selection stats | status line, `:stats` | sum/avg/min/max (numbers) or count/distinct of the cursor column over the selection, a background job keyed by (sheet, selection, column, revision); `:stats` copies TSV (S-30 C) |
| Cell notes | `zn`, `:note [text]`, `:notes` | per source file TSV in `$XDG_STATE_HOME/vdrs/notes/<fnv64 of path>.tsv` (header names the path), atomic write; row = key values when keys are set, else rid + size/mtime stamp (`stale?` on mismatch); `•` marker, sidebar cell page; `:notes` = hits-shaped sheet, `Enter` jumps; file sheets only (S-30 B) |
| Split panes | `Z` `:split`, `:vsplit`, `gZ`, `Tab`, `gTab` | `App.split = { other, vertical, focus_first }`: the focused pane is the active sheet (every command unchanged), the other pane shows `other` dimmed with its own title row; `Tab` raises `other`; the pane's last `q` closes the split; the other pane materializes when stale (S-23 B) |
| Plots | `.` `g.` `:plot x y… [by=g]` | `Origin::Plot`; the parent's view binned by x into 2 × screen-width bins in Polars (mean x, min/max per y), a background job; ratatui `Canvas` braille scatter (`widget/chart.rs`), legend top left; x numbers/dates (`.`: first numeric key column, VisiData's messages), y numbers (S-23 C1); `by=g` or `.` with a text key column: `group_series`, a column per (y, value) for the 6 most common values plus `other`, `Origin::Plot.group`, `PlotView.series` (S-77 §4); `v` / `:graph-grid` / option `disp_graph_grid`: dotted grid at round ticks (1, 2, 5 × 10ⁿ), a label per tick (S-75) |
| Line plot | `:line x y… [by=g]` | `Origin::Plot { style: PlotStyle::Line }`; `plot_from` adds `{y}_mean` per bin; canvas `Line` from each bin's mean to the next, a vertical `Line` min→max per bin; a null mean breaks the line; the plot keys as `:plot` (S-71 §2) |
| Map | `:map lon lat [group]` | `PlotStyle::Map`, `Origin::Plot.group`; `map_from` bins on the braille dots (2 × columns, 4 × rows) of the view: a row per (dot, group) with mean lon/lat and `count`; bounds = data + 5% inside the world, the short side grown for square dots; ratatui `canvas::Map` (Low above 90° of longitude, else High) under the points; legend = the 6 biggest groups + `other`; zoom re-bins x and y (S-71 §3) |
| Bars from columns | `:bar label value… [agg] [by=g]` | `Action::BarColumns`; a last word naming an aggregator and no column → `group_by(label)` with `agg_expr` per value (`{v}_{agg}`), sorted by the first one descending; `bar_columns_from` = the first 1000 rows, label as text, values as f64; one value: horizontal bars, more: `BarChart::grouped` with a legend; non-whole values scale to 0..10 000 and show their own text, negatives in `bool_false_fg`; labels cut to a third of the width (S-71 §4); `by=g`: `group_series` per value, `sum` unless an aggregator is given, labels in order, series named by value (S-77 §4) |
| Bars of a freq sheet | `:bar` | `Origin::Bars { label, values, horizontal }`; a freq sheet's first 1000 (value, count) rows in its order (a binned `F`: a histogram); ratatui `BarChart` (S-23 C2; `:hist` removed in S-77) |
| Plot navigation, box select | on a plot: `hjkl`, `HJKL`, `+` `-`, `zz`, `_`, `s` `u`, `Enter` | `SheetState.plot = PlotView { x, y, cursor, parent snapshot }`; VisiData's cursor-box model; zoom re-bins only the x range in view (`plot_from(.., Some(range))`); `s`/`u` = parent rids with x and any y in the box (`SelectIn` job, undoable on the parent); `Enter` = `rows_from` of them; drawn on a ratatui `Canvas` (S-23 C3/C4) |
| Refresh / link | `<C-r>` `:refresh`, `:link` / `:unlink` | replay the `Derivation` on the parent's current view, keep this sheet's view, undoable; changed ancestors first; parent closed → its snapshot; linked sheets refresh on activation when the parent's view plan text differs; title `⟳` (S-30 A) |
| Reload rows | `zCtrl+R` `:reload-rows` | reread the file; column steps and view stay, row-id steps, selection and undo go (S-69) |
| Sessions | `:mksession [path]`, `:source <path>`, `vdrs -S <file>`, autosave on quit | the stack as an ex script (S-29): `open`, steps, view, cursor; pasted cells / added rows as parquet next to it; what can't replay is a `#` comment |
| Lua hooks | `vd.on(open\|push\|save\|quit\|enter\|loaded\|tick\|reload, [opts,] fn)`, `vd.exec(cmd)`, `vd.off(id)`, `vd.augroup(name)`, `vd.clear_group`, `vd.handlers()`, `:handlers` | run on the new sheet once its window lands; commands queue like macro steps; hook-made sheets fire nothing (S-29); opts `pattern` (glob on name, or path with `/`), `once`, `group`; `enter` from `follow_link`, `loaded` after `push`, `tick` on the 2 s tail tick, `reload` after hot reload (S-40 A) |
| Column builders | `za` `:addcol`, `i` `gi`, `f`, `;` `:capture` | `za` = `Derive` of a null text column; `i` = `Derive` + `SetCells` numbering the view's rows in view order (named `A`, `B`, … per sheet, as VisiData; S-35), `gi` the selected rows; `f` fills nulls from above in view order (selection, else all); `;` = `PlanStep::Capture` struct `<col>_re` (fields: group names, else `0`, `1`…). Scans run in a job on big views (S-33). New columns (`za` `i` `;` `*` `=`, `(` fields) go right after the cursor column (S-35) (S-31) |
| Numbers by key | `:addcol-incr-key`, option `incr_base` | `i` restarting at each change of the key columns' text in view order (`Sheet::key_run_numbers`); `incr_base` (default 1) is where `i`, `gi` and it start; `:set` live (S-41 E) |
| Bulk and stepped columns | `gza` `:addcol-bulk n`, `zi` `:addcol-incr-step step`, `gzi` `:setcol-incr-step step` | `n` null text columns after the cursor as one undo step; `i` / `gi` with values `incr_base`·step, (`incr_base`+1)·step, … (VisiData `numrange`); a whole-number step only (S-68) |
| Cell expression | `z=` `:setcell-expr expr` | `g=` on the cursor row only: one `SetExpr` step with one row id (VisiData setcell-expr, S-68) |
| SI floats and custom dates | `z%` `:type floatsi`, `z@` `:type customdate fmt` | a view cast with a `View::text_parse` rule: text with an SI suffix as Float64; text parsed with a strptime format as Date (Datetime[μs] when the format holds a time), shown in that format; `:export` writes the same parse (S-68) |
| Correlation | `:corr` | `Sheet::corr_from`: Pearson over the view, pairwise null drop, key `column`; refresh, session; no export (S-76) |
| QQ plot | `:qq` | `Sheet::qq_from`: cursor column's rows with a finite value, sorted, `normal_quantile` (Acklam) and `normal_fit`, then `:plot` of both; a snapshot (S-76) |
| Summary sheets | `zF`, `gI` | `zF`: rows `Total` and `Selected` with `F`'s count, percent of all rows, histogram and aggregators (VisiData freq-summary); `gI`: `I` of each stacked sheet in one listing, `sheet` shown; no `zs`/`zu` back to the sheets (S-68); on the sheets list `gI` describes the selected sheets on the stack (VisiData describe-selected, S-78 §2) |
| Messages, errors, jobs, config | `Ctrl+P`, `Ctrl+E` `gCtrl+E`, `zCtrl+E`, `Ctrl+T`, `gO` | listings: the last 200 status messages (`App::statuses`, an error from `App::fail`), the last error or all of them, the cursor cell's text and the cast it fails, the running jobs; `gO` opens `init.lua` in `$EDITOR` from the run loop, then hot-reloads it (S-68) |
| Float precision | `Alt++` `Alt+-`, `:precision [N]`, columns sheet `fmtstr`, `vd.option("disp_float_fmt", "%.2f")` | `View.precision` (column, decimals), display only (`widget::float_digits`: the column's, else `Theme.float_digits`, else 15 significant digits); first `Alt++` = 3, as VisiData's `%.2f` + 1; one undo step each (`Sheet::format_change`; VisiData doesn't undo `fmtstr`); float columns, and dates: `Alt++`/`Alt+-` cycle VisiData's date fmtstrs `%Y` … `%S%.6f` (a date stops at `%d`; `Sheet::cycle_date_fmt`, S-36 B); in sessions and copies (S-32) |
| Runtime options | `:set numeric_binning true`, `:set histogram_bins N` | `Theme` fields for this run; sessions write them before each `F`; `init.lua` reload resets them (S-38 A) |
| Date format | columns sheet `fmtstr`, `:fmtstr [fmt]` | `View.fmtstrs` (column, strftime); display via Polars `strftime`; `F` groups and dives by the formatted text; export `dt.strftime` / `strftime` (S-35 C2) |
| Number format | columns sheet `fmtstr`, `:fmtstr {:,.2f}` | `View.fmtstrs` (column, fmtstr), `src/numfmt.rs`: Python `{:,.2f}` `{:_d}` `{:.1%}` `${:,.2f}` `{:.2f} kg` `{:e}`, C `%d` `%e`; ints too. `Alt++`/`Alt+-` change its `.N`. `F` groups and dives by the text when the user set a format or precision (K3); export `map_elements(fmt.format)` / DuckDB `format` / `printf` (S-36 B) |
| Lookup columns | `:lookup <src\|#id> key[=theirkey] [name=]col[,…]` | `PlanStep::Lookup` per column: `replace_strict` on the key as text (`lookup_key`: a whole number drops its `.0`) from a first-match table of their `view_plan()`; open sheet = live (`LookupLink` stamp = plan key + undo state, refreshed in a job when the sheet becomes active, sources of a chain first, frozen when theirs closes), file = snapshot; cycles refused; file sheets only; session = parquet sidecar snapshot; export inline (S-36 A) |
| Validation | `:validate <col> [pred]`, `:validations`, `validation` option (`refuse`/`warn`) | `View.validations` (one per column, undo, sessions, rename refused while a rule reads the column); `Sheet::check_edit` after `insert_edit` / `add_rows` on the written rows: `NOT pred` true (null passes) refuses the edit, warn mode keeps it with a toast; failing cells painted red+underline as an extra `:color`-style window column (S-36 D) |
| Aggregator footer | on by default, as VisiData; `:footer`, `disp_footer` (`vd.option`, `:set`) turn it off | a row per `+` aggregator name under the table, its value under each column, the name on the right, over the filtered view in the column's number format; `totals` job keyed by revision/filter/aggregators/formats/hidden columns (S-36 C) |
| Macros sheet | `gm`, `:macros`; `d` `e` `Enter` `z<C-s>` | a row per macro binding (keys, steps, first, source, change); marks deferred until `z<C-s>` (`commit_sheet`) unbinds/rebinds and rewrites `macros.lua`; `init.lua` macros read-only; `q` with marks asks (S-36 E) |
| Loaders (S-40 C) | `vd.register_loader { name, extensions, patterns, open }`, `-f`/`--format <kind\|loader>`, `:open path [format]`, `vd.loaders()` | last registered claiming the file wins (extension or glob); a name picks one by hand; `open` may return `{ parts = {…} }` → a `part` list (`Origin::Parts`, sources kept in `LoadedSource.parts`), `file:part` opens one; stdin refused for loaders; `open` may return `{ columns, rows?, poll }` → a live sheet, `poll` on the 2 s tail tick (S-39 B) |
| Project config | `.vdrs.lua` (cwd up to `$HOME`), `:trust [view\|off]`, `vd.reset()`, `vd.config_dirs()` | runs after `init.lua`/`options.lua`/`macros.lua` in the same VM when its bytes equal the copy in `state_path("trust/…")`, else a toast; hot reload watches it; last loader/aggregator of a name wins; `require` from `<global>/lua` and `<project>/.vdrs/lua`; `O` shows each option's `from` (S-40 B) |
| Options sheet | `O`, `:options`; `e`, `Enter`, `d`, `z<C-s>`; `:set` any option | `src/options.rs` registry (type, default, live, help) checks `vd.option` and `:set`; `e`/`Enter` flip a bool without a prompt, `d` resets to the default (`Options::unset`); `z<C-s>` writes `options.lua` (loaded after `init.lua`, before `macros.lua`), dropping the line of a reset option (S-37 P0c, S-65 §4) |
| Inherited attributes | `"` `g"` `g'` dedupe, freq dive | copies keep the parent's `type_casts`, `aggregators`, `:color` / `:scale` rules for the columns they have (S-31 C) |
| Derive | `:derive name = <SQL expr>` | Polars `sql_expr` on the base plan; validated against the schema. `src/sqlexpr.rs` owns the engine rewrites: counting functions (`length`, `strpos`, …) are cast to `BIGINT` for Polars, and a Boolean column in arithmetic to `BIGINT` for the DuckDB export |
| Histogram / sparkline column | `:addcol-histogram`, `:addcol-sparkline` | a `Derive` step: `rpad` of `■` scaled by the column's finite min and max (a scan), no bar for NaN or inf; `substr` of `▁▂▃▄▅▆▇` per numeric non-key column, scaled per row (S-69) |
| SQL | `:sql <query>` | Polars SQL; `self` = view, `s<id>` = other open sheets; result collected once (background) so row order is fixed |
| Set column | `:setcol <value>` | current col on selected rows; value must fit the displayed and base type; empty = null; placed after the column's last writer |
| Set by expression | `:setexpr <sql expr>` | `PlanStep::SetExpr`: current col on selected rows := Polars SQL expr over base columns, non-strict cast to the column's type (result type must fit: same, numeric→numeric, any→text); placed after the last writer of the column and of every column it reads; exported as `pl.when(...)` / `CASE WHEN __rid IN` |
| Predicate filter | `:filter-expr [<pred>]` | `View.filter_expr`: rows where the SQL predicate holds over the typed view (null = false), ANDed with the regex filter; no arg / `zf` / `:unfilter` clears; undoable; rename of a column it reads is refused; exported as `.filter(pl.sql_expr(..))` / `WHERE` |
| Conditional color | `:color <col\|*> <pred> <style>`, `:nocolor [col\|*]` | `View.formats`: each rule's predicate is a `__vdrs_fmt_N` Boolean column of the window plan only (never in save/export/the plan text); cell or row (`*`) style patched over the theme, under cursor and selection; undoable; rename follows a cell rule's column and is refused when a predicate reads it; derived sheets start without rules; `:mksession` writes them; `NO_COLOR` → reverse video (S-27 A) |
| Color from a column | `:color-cell-from-col <col>`, `:color-row-from-col <col>`; `:color … @<col>` | VisiData's commands (S-69): a `FormatRule` whose style is `@<col>`; its window column carries the style column's text where the predicate holds, parsed per cell (bad or empty: unpainted); a rename of the style column rewrites the rule; sessions replay it as `:color` |
| Color scale / data bar | `:scale <col> [low high]`, `:databar <col>` | `View.scales`: a job takes the column's min/max over the view, then the rule lands (undoable); cell bg interpolated in RGB (default `#2c7bb6`→`#d7191c`, text black/white by luminance) or a bar in eighth blocks (values on both sides of 0: from 0, negative left in `bool_false_fg`; all ≤ 0: from the right edge; S-75); values outside the range clamp; nulls unpainted; `:nocolor` clears; a second rule of the same kind on a column replaces the first (S-75); `:mksession` writes them (range recomputed on load) (S-27 B) |
| Lua bars | `vd.statusline(fn)`, `vd.titlebar(fn)`, `vd.titlebar(false)`, `vd.bar.statusline/titlebar(ctx)` | `plugins::bars`: `ctx` = `vd.sheet()` + mode, rows, selected, jobs, pane, message, keys, last (22, S-54); segments → spans, `ctx` carries both built-in bars (S-59); cached on the Debug text of `ctx`; error or > 5 ms → built-in bar for the session, reason toasted once; prompts, questions and toasts keep the status line; `vd.titlebar(false)`: no top row, a split keeps pane titles; `vd.statusline(false)` refused |
| Lua sidebar pages | `vd.register_page { name, render }`, `<C-g>`, `:sidebar name` | `SidebarPage::Lua(name)` (not `Copy` any more); `next` cycles built-ins then `Plugins::page_names`; `render(ctx)` = the D `ctx` + `cell` → lines of segments, last page cached on its input; an unknown name parses and is refused at dispatch with the page list |
| Styled renderers | `vd.register_renderer` `render` returns `{ text, fg, bg, bold, italic, underline, reverse }` | `widget::Rendered`; memoized like text; style patched over the theme below `:color`/`:scale`, never on cursor or selected rows; unknown colors dropped; `NO_COLOR` drops colors (S-27 C) |
| Edit cell | `:edit [value]` | cursor cell, same rules (S-18 C) |
| Edit cell in `$EDITOR` | `Ctrl+O` | VisiData sysedit-cell: the cell's text in a `tempfile`, `term::run_editor` from the run loop (`App::sysedit`), trailing newlines trimmed, a changed text dispatched as `EditCell` (S-78 §1) |
| Force quit | `:q!`, `:qa!` / `:quit!` | pop / quit without the unsaved-edits question |
| Uniform | `:uniform` | hide columns with ≤ 1 distinct value |
| Export | `:export x.py\|x.sql` | Polars script / DuckDB SQL (first line `SET preserve_insertion_order = true`: row ids and running totals read the scan's order) replaying plan steps, casts, filter, sort, projection; derived sheets (freq, copy, selected, freq dive, join, sql, pivot, `W`, unpivot, unfurl `zM`, dedupe, describe, row diff) replay from a parent snapshot (`SheetState.lineage`), one variable/CTE per sheet. Refused cases: `docs/subsystems/export.md` |
| Prompts | all prompts | Left/Right/Home/End, `<C-a>` `<C-e>` `<C-u>` `<C-w>`, `<Del>`; ex args accept `"…"`/`'…'`/`\` quoting |
| Background jobs | search, `gs`, `\|`, `,`, `"`, `I`, `W`, `:pivot`, `:save`, `:uniform`, `z\|`, `z/` | run on the blocking pool; status line shows `working: …`; `<C-c>` drops them |
| Readers | — | ISO-only CSV/TSV date inference (others stay text); integer columns with a leading-zero value (`082053`) stay text (S-24 R4); xlsx / sqlite columns typed when every value agrees (numbers, booleans, xlsx dates), else text (S-24 R3); lenient `@` (12 regex-guarded layouts, time suffix ignored); directory = the directory sheet, `-f parquet` the `*.parquet` glob; multi-sheet xlsx / multi-table sqlite open a parts list; `file:part` opens one directly (CLI, `:join`, `:diff`) |
| Tail | `:tail` | CSV/TSV/JSONL parse only appended bytes (partial last line waits; truncation reloads); unchanged file isn't re-materialized; both this and a Lua `poll` are a `source::Source` (S-39 B) |

### 3.11 Added 2026-11-07

| Surface | Semantics |
|---|---|
| freq `histogram` column | `■` × (count·38 // max count), after `percent`; exported to `.py` / `.sql` |
| `:join <src> concat` | rows stacked, columns paired by position, current sheet's names |
| hidden `origin_sheet` | `append` / `concat` add it at width 0 like VisiData (#2929); `g-` shows it |
| `dedupe_rows` (`:dedupe-rows`) | new sheet: first row per key (per distinct row with no keys), view order; exports as row ids; refused on a view of no rows (a session replays it as `"`) |
| `select_col_duplicates` (`:select-col-duplicates`) | select rows whose current-column value occurred above |
| `:<action-name>` | every `Action::NAMED` entry, kebab or snake case, no arguments |
| `:N` | go to row N |
| Prompt history | `↑` `↓` in every prompt with a history kind (S-66 §4, `app/prompts.rs` `HistoryKind`): `:` (`exline_history`), regex, expr and path (`$XDG_STATE_HOME/vdrs/history/<kind>`), values in memory only |
| Prompt help line | an empty prompt shows a dim line on what it takes; one table per prompt (label, completion, preview, help) in `app/prompts.rs` (S-66 §2) |
| `<Tab>` / `<S-Tab>` in a prompt | completes the word before the cursor; several candidates open a menu that later Tabs cycle (S-63 §5, `app/complete.rs`). `:` first word: commands (built-ins, actions, `vd.command`s), each with its help; then each argument by the command's signature (`exline/signatures.rs`, S-66 §3): options, files, aggregators, columns, comma lists, fixed words; a `vd.command`'s as its `opts` describe (`help`, `usage`, `args`, `complete`), else columns. Value prompts (`e` `ge` `/` `|` `gz|` `r`) list the column's values, most frequent first, from a background count over the view; `D` paths; `^` the current name; `:set name` its values; `+` Lua aggregators with their help (S-66 §4, §6) Expression prompts and `c` complete columns; `+` completes aggregators, each with a one-line note |
| prompt previews | a dim note after the prompt text (S-63 §6, `app/preview.rs`): searches move the cursor and count matches, selects and the filter count rows (in a job the next key cancels), `=` `g=` show values, `*` `;` the cursor cell, `:` the usage; `<Esc>`/`<CR>` restore the cursor first; S-66 §5: `:set name` value and origin, `+` over finished names (a job), `zc` moves, `zH`/`zL` landing, `^`/`za` name taken, `ge` row count, `z(` column count from the schema, `D` missing file, macro key replaced |
| `vd.command(name, fn)` | Lua ex command; `fn(args)` |
| `vd.option(name, value)` | set an option: `clipboard_copy_cmd`, `clipboard_paste_cmd`, `duckdb_cmd`; unknown name = error |
| first-run `init.lua` | written at TUI start when missing: every default commented out (`plugins::default_init_lua`) |

## 4. Keymap

Entry: `src/keymap.rs`. Model: linear vec of `Chord { on: Vec<Key>, run: Vec<Action>, desc: &'static str }` per `Layer` (`Sheet`, `Input`). Resolution: last declaration wins (so `vd.bind` shadows a default); incomplete prefix → `Dispatch::Pending(vec)`: the status bar shows `pending: g`, and the which-key popup (S-63, `app/hints.rs`) lists the next keys under VisiData's menu groups, in columns, with `<PgDn>`/`<PgUp>` pages; its title gives the prefix's meaning. Option `which_key_delay` (ms) holds it back.

**Hint line** (S-63 §3, `App::hint_line`; it and the which-key popup show `keymap::label`, a description up to its first `;`, `(` or sentence end, S-80): the status line's left side, when nothing else owns it, shows a chord's `g`/`z`/`gz` forms until the next key (not for cursor motions, not after the sheet changed), else the main keys of a freq, columns, sheets or describe sheet, a struct or list column, an empty sheet, or the first screen. Keys come from the keymap (`hints::key_for`). Option `disp_hints` turns it off. A miss names up to three near chords (`hints::no_binding`: same last key under another prefix or case, the typed prefix first).

**Count prefix**: digit-first-keystroke resolves to `App.pending_count` which is then baked into cursor/scroll Actions on next match (`3j` = 3-step `CursorDown`).

**`.` repeat**: `App.last_action: Option<Vec<Action>>` captured on every dispatch of a `repeatable()` action; `.` re-fires it with the same args.

Full default binding table lives in `Keymap::defaults()`; see source.

## 5. Ex-line

Full grammar: `src/exline.rs:parse()`; the complete list is what `:<Tab>` completes and what the guide documents (doc-sync test). The original commands below; later ones (`:join`, `:derive`, `:sql`, `:setcol`, `:export`, `:describe`, `:dup`, `:uniform`, `:undo`/`:redo`, `:N`, `:<action-name>`, `vd.command`s) in §3.10–3.11:

```text
:q / :quit                           pop sheet
:qa / :quit!                         hard exit
:filter <col> <regex>                regex filter
:unfilter / :clear-filter
:sort [+-]<col>                      asc (+) or desc (-), default asc
:unsort / :clear-sort
:ls / :sheets                        open sheet switcher
:pivot <index> <on> <values> [agg]   agg defaults to "sum"
:unpivot <on1,on2,...> [-- <idx1,idx2,...>]
:tail <path> [--follow|-f]
:diff <path> [key1,key2,...]
:hide / :unhide                      current col
:key / :unkey                        toggle key on current col / clear all
:rename <new-name>                   rename current col
:type int|float|string|str|date|datetime|date-only|currency|decimal|json
:save / :w / :write <path.ext>       persist active sheet; writer by extension
                                     (csv|tsv|parquet|pq|ipc|arrow|feather|
                                     jsonl|ndjson|json)
```

History: file-persisted, `<Up>`/`<Down>` cycle, dedup against last entry, trimmed to the last 1000 lines on load.

## 6. Derived-sheet types

Each returns a new `Sheet` with an `Origin` enum entry so the lineage is visible:

- `Origin::File` — opened via reader
- `Origin::Freq { parent, columns }` — `F` (one column) / `gF` (the key columns): count + percent per distinct value, sorted desc
- `Origin::Pivot { parent }`
- `Origin::Unpivot { parent }`
- `Origin::Diff { left, right_name }`
- `Origin::Tail { path, follow }`
- `Origin::Selected { parent }` — `"` dup of selected rows, and freq dives (a dive from a freq-of-freq keeps `Origin::Freq`)
- `Origin::Copy { parent }` — `g"` / `:dup`
- `Origin::Describe { parent }` — `I`
- `Origin::Sql { parent }` — `:sql`
- `Origin::Join { left, right_name }` — `:join`
- `Origin::Parts { path, kind }` — worksheet / table list
- `Origin::SheetSwitcher` — sheet-stack listing

Derived sheets are built from the parent's `view_plan()`: what you see (casts, filter, sort, visible columns) is what freq/pivot/unpivot/diff/dup operate on. A derived sheet also reads a hidden column that it names one by one (`Derivation::reads`, `Sheet::view_plan_keeping`): the columns sheet's Enter opens a hidden column's freq, and its dive keeps that column hidden. A hidden key is no key, as VisiData's `keyCols`: `gF`, `W` and `M` leave it out (S-58). Freq, pivot and describe counts are `Int64`, so arithmetic on them can go below 0.

Each derived sheet is a first-class entry on the stack; `q` pops back.

## 7. Lua plugin surface

VM: mlua Lua 5.4, vendored. Loaded from `$XDG_CONFIG_HOME/vdrs/init.lua` (missing file is not an error).

### 7.1 Keymap patches

```lua
vd.bind(layer, keys, action, desc)   -- layer: "sheet" | "input"
                                     -- keys: string | table of strings
                                     -- action: snake_case name per src/plugins.rs,
                                     --   ":ex command", or a Lua function (Action::Lua;
                                     --   vd.sheet() / vd.toast() inside it)
vd.unbind(layer, keys)               -- no-op patch (last-wins, doesn't remove from base)
```

Last-write wins semantics via `Keymap::append()` + reverse resolve.

**Known action names** (from `action_from_name()` in `src/plugins.rs`): all 3.1–3.9 Actions that take no args / default-arg form. Composite Actions (`Pivot`, `SetFilter`, `Save`, etc.) are bound as ex-command strings (`":pivot …"`, §7.3).

### 7.2 Loader registration

```lua
vd.register_loader {
  name = "mylog",                        -- optional
  extensions = { "mylog", "ml" },        -- string or array of strings; case-insensitive
  open = function(path)
    -- Parse `path`, write a tempfile in a format vdrs scans natively
    -- (CSV/TSV/Parquet/Arrow/Jsonl). Return the tempfile path.
    local out = os.tmpname() .. ".csv"
    -- ... convert ...
    return out
  end,
}
```

Resolution order: `plugins::open()` consults `Plugins::resolve_loader(path)` BEFORE `reader::open()`. First rule whose extensions list contains the path's extension (case-insensitive) wins; its `open(path)` is called and its string return is handed to the native reader.

**Rows from Lua (S-39 A)**: `open` may return a `{ columns, rows }` table (the `vd.push_sheet` shape, typed per column) instead of a path. The sheet is in memory (`LoadedSource::via_loader`, no path); sessions reopen the original file through the loader (path loaders too, not the tempfile they wrote); `:export` refuses with a reason. Big or heavy-dep formats belong in a `vdrs-ext-<fmt>` Rust crate per S-09.

**Live sources (S-39 B)**: `open` may return `{ columns, rows?, poll }`. `poll` returns new rows or nil. It runs on the 2 s tail tick on the active sheet, on the UI thread. Columns are matched by name and types widen; the cursor follows the bottom; edits and `U` keep the rows that came since. `source_max_rows` (default 1,000,000; 0 keeps all) drops the oldest rows with a toast. The file `:tail` and `LuaSource` implement `source::Source`.

**Scope**: CLI file open (`vdrs mylog.foo`) and `:diff` targets. `:tail` refuses loader formats: a refresh would re-scan the one-time converted file and never see new rows. A loader that has new rows returns `poll` instead (S-39 B).

### 7.3 Added 2026-11-05

```lua
vd.bind(layer, keys, ":sort -id")              -- ex-command bindings (validated at load)
vd.register_aggregator(name, fn(values) -> number|string|nil)   -- used by :pivot … <name>
vd.register_renderer { column = "x" | dtype = "f64", render = fn(v) -> string|nil }  -- memoized per value; sets widths
vd.set_theme("dark" | "light" | { base?, <Theme field> = colour, … })
vd.bind(layer, keys, function() … end, desc?)  -- runs on the key
vd.toast(msg)                                   -- status line; only inside a bound function
vd.sheet() -> { name, cursor = {row, col}, column, value, column_names }  -- 1-based; nil outside a bound function
vd.push_sheet { name?, columns = {…}, rows = { {…}, … } }  -- inside a bound function; opens after it returns.
                                                -- per column: all ints → i64, numbers → f64, all bools → bool, else str; nil = null.
                                                -- Origin::Lua; not exportable
```

`init.lua` reloads when its mtime changes (polled on the 2 s tick; no `notify` dependency). A failing `init.lua` keeps registrations made before the error and reports it. Input-layer action names: `submit_input`, `cancel_input`, `input_backspace`.

## 8. Theme

`Theme::dark()` / `Theme::light()` in `src/theme.rs` drive the table, title bar, status bar and toasts; `vd.set_theme` picks one, or patches a table of colours over one (`Theme::COLOR_KEYS`, `color_mut`; S-40 G).

Colours are 24-bit RGB when `COLORTERM` is `truecolor`/`24bit`, else each frame maps them to the nearest xterm-256 index; `NO_COLOR` (non-empty) strips colors, keeping the cursor as reverse and the selection as bold (`theme::downgrade`, S-26 A4). Numbers are right-aligned; a sorted column's header shows ▲/▼ in place of its type (with its rank under a multi-column sort); a `│` follows the pinned columns.

The title bar reads the sheet stack as crumbs (`sales.csv › freq(region)`; a file by its file name, a part of it by the part name, S-59), then what shapes the view (`filter`, `sort` of several keys, `sel`, `hidden`; each only when in use), then the cursor column and row (S-54). `vd.titlebar(false)` drops the title bar; `disp_header_rule` draws a `─` rule under the header (S-59). The status line's right side shows the last command's keys and name, as VisiData's. A spinner joins it after 150 ms of background work, and rows from a window that's still loading dim. Column headers show the short type name (`i` `f` `str` `date`), not VisiData's `#` `%` `~` `@`.

CSV and TSV files up to 1 GiB move into memory in the background after opening, unless edited first; compressed files stay on disk.

## 9. Testing

- `cargo test --lib` — unit tests over sheet/keymap/widget/exline/action/plugins, plus `app::scenario` end-to-end tests: real keymap → dispatch → background Polars tasks → TestBackend render (never touches the user's ex history)
- `just test vd_replay` — golden corpus replay (S-14). Reads the VisiData checkout at `$VDRS_VISIDATA` (`just setup` fetches it); skips cleanly without it. CI fetches it pinned at `5f67ff8a` and fails on any regression.
- Doc sync: tests fail if docs/index.html misses a default key (`keymap.rs`) or documents an unknown ex command (`exline.rs`), or if its `init.lua` example stops working (`plugins.rs`)
- `cargo clippy --all-targets` — zero warnings
- No benchmarks shipped; `hyperfine` harness is a tasks.md todo

## 10. Non-features (explicitly cut)

Enumerated here so no one re-asks:

- **No Python-expression eval** (direction §9.5): `qty*amt`, `curcol.casefold()`, `date.isocalendar()[2]`, `curcol.strip()`, `str.lower(curcol)`. Users write Lua instead; VisiData golden corpus tests encoding Python expressions are UNTESTABLE in S-14.
- **No options fallback chain** (direction §1): no 4-level default→global→class→instance resolution, no per-sheet options. Options are flat: `vd.option`, `:set`, the `O` sheet (S-37 P0c).
- **No `.vd` / `.vdj` runtime** (direction §9.5): the cmdlog format exists only in the S-14 test harness, not the `vdrs` binary.
- **No VisiData state file compat** (direction §9.5): no `~/.visidata`, no `.visidatarc` import.
- **No LLM-on-cells**.

### 10.1 Not yet supported (planned or open)

In scope but missing from the `vdrs` binary today. Tracked in `tasks.md`.

- **Macro extras**: `macro-param-*`, VisiData `.vdj` macro files (S-19 ships `m` record + `macros.lua`, S-36 E the `gm` sheet).
- **Rest of S-10** (to be drafted as S-16): `vd.frame`, `Series` methods, `vd.pop_sheet`, `vd.sandbox`, `vd.co`; `since`/`deprecate` registry + `cargo xtask check-api-versions`. Deferred until a Lua user asks (decision 2026-11-05).
- **Export** of `vd.push_sheet` sheets (the data lives only in Lua), schema diff, Lua-aggregator pivots and the other refused cases in `docs/subsystems/export.md`.
- **DuckDB backend** — replaced by Polars SQL for `:sql` / `:derive` (decision 2026-11-05). `.duckdb` *files* are read and written through the `duckdb` program (S-09, 2026-11-08); the engine stays Polars.

## 11. File map (where to look)

| Concern | File |
|---|---|
| Live sources (`trait Source`: file tail, Lua `poll`) | `src/source.rs`; `LuaSource` in `plugins/loaders.rs` |
| Sheet / View / LazyFrame plan | `src/sheet/mod.rs`; derived sheets `derive.rs`, diff `diff.rs`, tail `tail.rs`, `PlanStep` `step.rs`, undo tree `undo.rs`, tests `tests.rs` |
| Reader (every format in §2, stdin, compression) | `src/reader.rs`; html, xml, zip and tar, codecs, fixed/usv/lsv text in `src/reader/` |
| App loop, jobs, prompts | `src/app.rs`; rendering `src/app/render.rs`; unit tests `src/app/tests.rs`; `scenario` end-to-end tests `src/app/scenario.rs` |
| Action dispatch + handlers | `src/app/actions.rs` (`dispatch` checks, `route` table); longer handlers by topic in `src/app/actions/` |
| Keymap / chord resolution | `src/keymap.rs` |
| Key and mouse types, key parsing, crossterm input conversion | `src/key.rs` |
| Action enum + `affects_data()` + `repeatable()` | `src/action.rs` |
| Ex-line parser + history | `src/exline.rs` |
| Sheet widget + `clamp_view` | `src/widget.rs` |
| Lua plugin host (aggregators, renderers, hot reload) | `src/plugins.rs`; `vd.*` API `plugins/api.rs`, loaders + `plugins::open` `plugins/loaders.rs`, `vd.on` `plugins/events.rs`, config files `plugins/config.rs`, bars `plugins/bars.rs` |
| `:export` scripts | `src/export.rs`; Python `export/python.rs`, SQL `export/sql.rs`, derived sheets `export/derived.rs` |
| Theme | `src/theme.rs`; `Color` / `Style` types and their ratatui conversion `src/style.rs` |
| Binary entry | `src/main.rs` |
| Library façade (re-exports for integration tests) | `src/lib.rs` |
| Golden corpus replay harness | `tests/vd_replay.rs` |
| Quarantine list w/ per-entry reasons | `tests/vd_replay/quarantine.txt` |
