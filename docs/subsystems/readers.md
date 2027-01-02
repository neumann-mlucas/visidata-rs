# Readers and sources

This subsystem turns a path, a URL, stdin or a Lua loader into a `LoadedSource`: a Polars `LazyFrame` plus what the
rest of the app needs to reread, export and restore it. It covers format detection, one reader per format, the
load options, compression layers, archives, the directory sheet, S3, Postgres and live sources that keep producing
rows.

Source specs: S-03, S-11,
S-39, S-42,
S-43, S-44,
S-48, S-49,
S-53, S-67, S-96,
S-100, S-110

## Entry point and `LoadedSource` (S-03)

- `reader::open(path, format)` and `reader::open_with(path, format, &ReadOpts)` open everything. `-` is stdin.
- `reader::open_unfinished` dispatches in this order: stdin, `postgres://` (`pg::is_url`), `s3://`
  (`reader::s3::is_url`), a directory, a `file:part` name, then `detect` or the `--format` override.
- `reader::finish` applies `clean_names` and `max_rows` to every opened source and stores the `ReadOpts`.
- `plugins::open` (`src/plugins/loaders.rs`) wraps `reader::open_with`. It runs a Lua loader first when one claims
  the file or `-f` names one.
- `reader::LoadedSource` holds:
  - `kind: SourceKind`, `display_name`, `path`, `lazy`.
  - `read: ReadOpts`: the load options it was read with, so a session reads it again the same way.
  - `csv: CsvRead`: what a CSV/TSV read changed (`stripped`, `blank_lines`, `trailing_blanks`, `regex_skipped`).
    `:export` repeats each change.
  - `via_loader`, `parts`, `live`.
  - `_tempfile`: keeps a decompressed, extracted or stdin tempfile alive while the lazy scan reads it.
- `reader::OpenError` variants: `Io`, `Remote`, `UnknownFormat`, `Polars`, `EmptyStdin`, `Xlsx`, `Sqlite`, `Duckdb`,
  `Plugin`.

Design decisions in force:

- Readers return a `LazyFrame`. Formats with a Polars `scan_*` (CSV, TSV, Parquet, Arrow IPC, JSON Lines) stay
  lazy. Other formats read eagerly into a `DataFrame` and call `.lazy()`.
- `SourceKind` is a closed enum and selects the parser. Live behaviour sits behind `trait Source` instead (see S-39).
- Detection uses the extension (`reader::detect`). Only stdin sniffs bytes.

Superseded: the `#[enum_dispatch] trait Source` over `AnySource` with an async `schema()`, the per-format
`CsvOpts` struct and the `--csv-delim` / `--csv-no-header` / `--csv-quote` flags. See `ReadOpts` below.

## Formats and detection (S-03, S-42, S-53)

`reader::detect` maps extensions, case-insensitive:

| `SourceKind` | Extensions | Reader |
|---|---|---|
| `Csv` / `Tsv` | `.csv` / `.tsv` `.tab` | `reader::scan_csv` (lazy, Polars) |
| `Parquet` | `.parquet` `.pq` | `LazyFrame::scan_parquet` |
| `Arrow` | `.arrow` `.ipc` `.feather` | `LazyFrame::scan_ipc` |
| `Jsonl` | `.jsonl` `.ndjson` | `LazyJsonLineReader` |
| `Json` | `.json` | eager `JsonReader`; a file that does not start with `[` reads as GeoJSON when its first object is one, as JSON Lines when its first line is an object, else whole (`json_document`): an object is one row, anything else fails with serde's line and column |
| `GeoJson` | `.geojson` | `reader/geojson.rs`, serde_json (S-96) |
| `Xlsx` | `.xlsx` `.xls` `.xlsm` `.xlsb` `.ods` | `reader/xlsx.rs`, calamine |
| `Sqlite` | `.sqlite` `.sqlite3` `.db` | `reader/sqlite.rs`, rusqlite |
| `Duckdb` | `.duckdb` `.ddb` | `src/duckdb.rs`, the `duckdb` program |
| `Fixed` | `.fixed`, or `-f fixed` | `reader::text::fixed` |
| `Psv` | `.psv` | the TSV reader with `\|` as its delimiter (`ReadOpts.delimiter`) |
| `Usv` / `Lsv` / `Jsonla` | `.usv` / `.lsv` / `.jsonla` | `reader/text.rs` |
| `Yaml` / `Toml` | `.yaml` `.yml` / `.toml` | `reader/text.rs`, through JSON records |
| `Html` | `.html` `.htm` | `reader/html.rs`: index of tables plus `links` |
| `Zip` | `.zip`, `.tar` and compressed tars | `reader/archive.rs` |
| `Xml` | `.xml` `.svg` | `reader/xml.rs` |
| `VdLog` | `.vd` `.vdj` `.vdx` | `vdlog.rs`: a row per command (S-103, see [core](core.md)) |
| `Msgpack` | `.msgpack` `.msgpackz` | `reader::text::msgpack`; `.msgpackz` through brotli |
| `Txt` | `.txt` `.text` `.log` `.md`, no extension | a row per line in `text` |

- An unknown extension is `OpenError::UnknownFormat`. vdrs does not fall back to text, because the extension may
  name a format VisiData reads and vdrs does not.
- A `Txt` file whose first line holds a tab reads as TSV. A NUL byte in the first 8 KiB refuses it.
- `-f` / `--format` takes any `SourceKind` value or a Lua loader name (`plugins::builtin_format`). Option
  `filetype` does the same for later opens.
- Eager text formats (fixed, usv, lsv, yaml, toml) read cells as text, as VisiData does. `@ # %` type them later.
  JSON types stay where the format has them (jsonla, yaml, toml, msgpack).

### XML and MessagePack (S-53)

- `reader::xml::elements`: VisiData's XmlSheet. One row per element in document order with `tag` (local name),
  `children`, `text` (raw whitespace kept), then one column per attribute, first seen first.
- MessagePack reads as JSON records: a list gives one row per item, another value gives one row.
- S-53 also changed sheets outside this subsystem: the `C` / `gC` sheet keys on `name` (`sheet`, `name`), `^` onto
  a hidden column's name moves that column to `<name>_1`, and `(` expands list columns into `col[0]`, `col[1]`.

### GeoJSON (S-96)

As VisiData's `loaders/geojson.py`, with `lon` and `lat` added.

- `reader/geojson.rs` reads the whole file with `serde_json`. There is no new crate:
  the `geojson` crate types geometries, but vdrs only passes them through.
- A `FeatureCollection` gives its features, a `Feature` itself, a
  `GeometryCollection` a feature per geometry, a bare geometry one feature. Several
  objects one after another (one per line) read too. Another `type` is an error.
- A `.json` file that is not an array reads as GeoJSON when its first JSON value has
  `type` `FeatureCollection` or `Feature` (`geojson::sniff`). Such a file is parsed
  twice; a `.geojson` name skips the sniff.
- Columns, in order:
  1. A column per property, in order of first appearance, typed as `vd.push_sheet`
     types its columns (`reader/cells.rs`: integers, numbers, booleans, else text).
     An object or list property is its JSON text.
  2. `geometry`: the geometry as GeoJSON text. The sheet hides it on open.
  3. `id`, when a feature has one (RFC 7946 §3.2).
  4. `lon` and `lat`, when a feature is a `Point`; null for other geometries.
- A property keeps its name. A made column that would share one gets `_` in front.
  `lon` and `lat` take the same prefix, so a property `lon` gives `_lon` and `_lat`.
- `LoadedSource.geo` (`GeoColumns`) names the made columns. `Sheet::from_shared`
  hides the geometry; the map and `:save` read the names from it.
- Geometry stays text, not a Polars struct: a struct needs one schema for all rows,
  and real files mix geometry types.
- `:save x.geojson` (`write_geojson`) writes a `FeatureCollection`. The geometry comes
  from the geometry column (`Sheet::save_parts` keeps it, though hidden), or else a
  point from `lon` and `lat`. A sheet with neither is refused. Every other visible
  column but `id` is a property; `lon` and `lat` are not.
- A `Point` whose `lon` or `lat` differs from its geometry takes `lon` and `lat`: the
  user edited them. An unchanged point keeps the file's numbers. Geometry text that
  isn't a GeoJSON object fails the save and names the row; empty text is no
  geometry. Before this fix, the save dropped such an edit (2026-12-20).
- A session of a GeoJSON sheet shows its hidden columns before the steps, as for a
  derived sheet; the view then hides the saved ones again.
- `:export` refuses a GeoJSON source: Polars has no GeoJSON reader. The Polars bump
  plan ([perf](perf.md)) checks each release for one.

### Multi-part files and indexes

- `reader::list_parts` lists worksheets (xlsx) or tables (sqlite) when a file has more than one.
- `reader::is_index` is true for `Duckdb`, `Html`, `Zip`, `Dir` and `Postgres`. Such a source is always its index
  sheet. `<CR>` opens one row through `reader::open_part_with`.
- `file:part` opens one part directly: `book.xlsx:Sheet2`, `app.db:users`, `x.duckdb:main.t`, `page.html:links`,
  `a.zip:dir/b.csv`. `open_unfinished` tries it only when the full name is not an existing file.

## Stdin

- `reader::bytes::open_stdin` copies stdin to a tempfile as it arrives, so a big pipe never sits in memory. Empty stdin is `OpenError::EmptyStdin`.
- `reader::open_bytes` also reads the clipboard text (`gP`). It decodes a compression layer by magic bytes
  (`codec::sniffed`), then sniffs the format of the first 64 KiB with `sniff_format`.
- A decompressed file or pipe has no size limit: it goes to disk, not to memory.
- `sniff_format` checks magic bytes (`PAR1`, `ARROW1`, `PK\x03\x04` as xlsx, `SQLite format 3`), then `[` (JSON),
  `{` (JSON Lines), then tabs against commas on the first line.
- `vdrs` with no file and a non-terminal stdin reads the pipe as `-` (`src/main.rs`).

## Load options (S-43, S-48)

`reader::ReadOpts` holds the options a file reads at open. `Apply::Open` marks them in `options::OPTIONS`. On the command line, each
`--name value` applies to the files after it.

| Option | Default | Applies to |
|---|---|---|
| `header` | `1` | csv, tsv, xlsx (and its parts), fixed, usv |
| `skip` | `0` | csv, tsv: lines left out before the header |
| `csv_delimiter`, `csv_quotechar` | `,`, `"` | csv |
| `csv_escapechar`, `csv_doublequote`, `csv_quoting` | empty, `true`, `0` | csv (S-98) |
| `encoding`, `encoding_errors` | `utf-8`, `replace` | text formats, not html and geojson (S-98) |
| `null_value` | empty | every format (S-98) |
| `delimiter` (`-d`) | `\t` | tsv |
| `csv_skipinitialspace` | `true` | csv only (VisiData's tsv loader does not use it) |
| `clean_names` | `false` | every format, through `reader::clean_name` |
| `max_rows` | `1000000000` | every format: `lazy.limit` in `reader::finish`; Postgres and SQLite also get a `LIMIT` (S-110) |
| `xlsx_meta_columns` | `false` | xlsx |
| `regex_skip` | empty | csv, tsv |
| `dir_depth`, `dir_hidden` | `0`, `false` | directory |
| `postgres_schema` | `public` | postgres |
| `filetype` | empty | format of later opens without `-f` |

- `ReadOpts::changed(kind)` gives the non-default values that a source of `kind` reads, as `:set` takes them.
  Sessions write them around `:open`. An archive counts as a reader of each option its members read.
- No read option is a process global (S-106 phase 1). A reload, a tail and `<CR>` on a list of parts use the
  options the sheet was opened with. `<C-r>` on a directory sheet is the exception: it uses the current `dir_depth`
  and `dir_hidden`.
- `s3_endpoint` and `s3_anon` are process globals (`plugins::set_s3_options`), because they describe the machine.
  Sessions do not record them.
- Stdin takes the same options as a file (`reader::bytes::open_stream`). `s3://` files do too.
- `ReadOpts::for_made_data` serves the clipboard and the file a Lua loader wrote. It keeps `regex_skip`,
  `csv_skipinitialspace` and `xlsx_meta_columns`, and sets the others to the defaults.

### Text data options (S-98)

`encoding` (`src/reader/encoding.rs`):

- `open_path` decompresses the file, then writes a UTF-8 copy of it to a tempfile. A UTF-8 file has no copy.
- `encoding_named` takes a WHATWG label or Python's spelling of it (`latin-1`, `utf-8-sig`). `latin-1` reads as
  windows-1252, as WHATWG defines it. Bytes 0x80 to 0x9F are control characters in Python's `latin-1`.
- WHATWG has no `cp437`, `cp850` or `utf-32`. The option refuses them when it is set.
- A UTF-16 byte order mark needs no option. The source keeps the encoding it was read in (`LoadedSource.read`), so
  `:export` refuses it and a session sets it.
- `encoding_errors` `strict` fails the open at the first byte that is not in the encoding, and names the line.
- JSON, YAML, TOML and XML readers fail on bad UTF-8. With `replace` they read a copy with `�` in its place.
- `:tail` decodes only the added lines. It refuses UTF-16, because it finds lines by the byte `\n`.

`null_value`:

- A CSV or TSV gives it to Polars before type inference, so an integer column with `NA` stays an integer column.
  A quoted `"NA"` is null too. Column names are not affected.
- `reader::finish` replaces it in the text columns of every format.
- A row that holds only null values stays. Polars can't tell it from a blank line, so a file with blank lines is
  read from a copy without them.

CSV quoting:

- Polars has none of these rules, so any value but the default reads a copy that `requote` writes. The rules are
  those of Python's `csv.reader`.
- `csv_quoting` takes `0`, `1` and `3`. `3` makes every quote text. `0` and `1` read alike.
- `:tail` reads the whole file again on each change when one of them is set.

### `header` and rename from rows (S-43)

- `header 0` names columns `column_1`, `column_2`, … (`reader::header_names`). A frame cannot hold VisiData's blank
  names twice.
- `header N` with N > 1 joins each column's N cells. Repeated names get `_duplicated_<i>` (`reader::unique_headers`).
- A source keeps the `header` it was read with. Part dives reuse it.
- `:export` refuses a sheet read with `header` ≠ 1 (`export::source`).
- Keys, from VisiData's `rename_col.py`, all `Action::RenameColsFromRows { all, overwrite }`:
  - `z^` (`rename_col_selected`): rename the current column to its cells in the selected rows, else the cursor row.
  - `g^` (`rename_cols_row`): name only unnamed columns (empty or `column_<n>`).
  - `gz^` (`rename_cols_selected`): rename every visible column.
  - Cells join with a space (VisiData: newline). Each command is one undo step.

### `csv_skipinitialspace` (S-48)

- Polars has no such setting. `csv_schema` (`src/reader/csv.rs`) reads the inferred rows as text. If a name or a text cell
  starts with a blank, `scan_csv` strips leading spaces from text columns and names (`CsvRead.stripped`).
- A column with blanks was inferred as text and stays text (`" 5"` becomes `"5"`, not `5`).
- `:export` repeats the strip: Polars `str.strip_chars_start`, DuckDB `ltrim`.

## CSV reading rules (S-49)

`reader::scan_csv` and `reader::csv_reader` set these for every CSV/TSV:

- A short row is padded with empty cells. A row longer than the header adds a text column per extra field, named `column_<n>`, as VisiData adds one. One pass over the bytes at open (`scan_fields`) finds the widest row. A file of 64 MiB or more is scanned in parallel chunks (`scan_parallel`). Each chunk starts at the first line break that the quotes before it leave outside a quoted field. A quote inside an unquoted field (`a"b`) makes that count wrong, so the scan then runs in one pass. The parallel scan took the first screen of a 610 MiB CSV from 1.27 s to 0.62 s (2026-12-21). `:export` refuses such a sheet, because Python Polars drops the extra fields.
- Bad UTF-8 is replaced (`CsvEncoding::LossyUtf8`).
- Files up to 256 MiB infer types from every row. Larger files infer from 100,000 rows.
- Only ISO dates become dates (`all_iso`, `iso_dtype`). `7/3/2018` stays text, because Polars guesses day-first.
- The scan reads date columns as text, then `parse_iso` converts them. The Polars 0.55 CSV reader parses `HH:MM:SS` values on a slow path, value by value, which tripled the load time of a 10M-row file ([polars#28561](https://github.com/pola-rs/polars/issues/28561)).
- `iso_format` gives a date column a fixed format when every sampled value has one plain shape: `2024-01-31`, `2024-01-31 09:30` or `2024-01-31T09:30:00`. A fixed format parses in about half the time of an inferred one; the bench load took 13.6% less time (2026-12-19). Values with fractions, a zone or mixed shapes keep Polars' inference: a `%.f` format is slower than inference. Past the sampled rows (`CSV_INFER_ROWS`), a value of another shape fails the load, as a late type change does.
- Integers with a leading zero (`082053`) and numbers with non-ASCII digits stay text, so no digit is lost.
  In a file over 256 MiB, the `scan_fields` pass checks every row of each integer column for a leading zero (B3).
  Non-ASCII digits are checked only in the inferred rows.
- A quoted header `"q""t"` names the column `q"t` (`unescape_header`).
- Option `regex_skip` drops matching lines into a tempfile (`skip_lines`). `:export` then refuses the sheet.
- Irregular quotes read as Python's `csv` reads them, so as in VisiData. Text after a closing quote joins the field (`"X"Z` is `XZ`).
  A quote inside an unquoted field is text (`5"`). An unclosed quote runs to the end of the file.
  Polars refuses these files or splits them wrongly. The byte pass marks them (`Scan.misquoted`, `Scan.spaced_quote`).
  Then `requote` writes a copy with regular quotes to a tempfile, and Polars reads that copy (`CsvRead.requoted`).
- In a TSV, PSV, USV or tabbed TXT every quote is text (`CsvShape.text_quotes`), as in VisiData (S-100). Polars and
  the byte pass then get no quote character (`CsvShape::quote_char`). `:export` scripts turn quotes off too
  (`quote_char=None`, `quote = ''`). A user opens a TSV that has quotes with `-f csv --csv-delimiter $'\t'`.
- Other files are not copied. `:export` refuses a requoted sheet, because the script would read the original file.

Blank lines (VisiData #3085):

- `reader::blank_lines` makes one byte pass. In a parallel scan, the chunks' quote count also finds the blank lines (`Blanks::join`). If a blank line has data after it, the scan drops rows whose cells
  are all null (`CsvRead.blank_lines`).
- Blank lines only at the end drop that many last rows (`CsvRead.trailing_blanks`), so a `,,` row stays.
- `:export` repeats the filter in Polars and DuckDB.

## Saving (S-100)

- `src/sheet/save.rs` owns the formats. `SaveFormat::of(path)` reads the format and the compression from the
  extensions. `save(sheets, path, opts)` writes one or more `SaveSheet`s. `:save`, `:save-all`, batch mode and the data
  files of a session use it.
- A save writes a new file and renames it over the old one. A failed save leaves the old file as it was. DuckDB
  and SQLite write into the existing file.
- `src/sheet/save/sqlite.rs` writes a table per sheet, all in one transaction. A table of the same name is replaced,
  as in DuckDB. VisiData adds the rows to it, so its second save doubles them. Foreign keys are off for the save, or
  `DROP TABLE` would delete the rows that refer to the old table. SQLite stores NaN as NULL.
- `src/sheet/save/xlsx.rs` writes a worksheet per sheet with `rust_xlsxwriter` in its constant-memory mode, which
  keeps the rows in temporary files. A number, boolean or date is a typed cell where Excel keeps its value. Other
  values are text: an integer past 2^53, a decimal of more than 15 digits, NaN, a date before 1900-03-01, and a
  datetime with a time zone. A sheet over a limit of Excel fails the save.
- Several sheets (`:save-all x.<format>`, `Format::holds_many`):
  - xlsx, sqlite and duckdb get a worksheet or table per sheet.
  - md, html and fixed get one table after another, each under its name, with VisiData's text between them.
  - json gets an object from each name to its rows.
  - zip gets a file per sheet (`write_zip`), as a stream, so no file sits in memory. It refuses workbooks and databases.
  - Other formats refuse a second sheet. VisiData's jsonla and lsv drop it, and its jsonl mixes the rows.
- `src/sheet/save/text.rs` holds the text formats that have no Polars writer or no quotes: tsv, psv, usv, txt, lsv, jsonla, md, html
  and fixed. It writes slices of 65,536 rows.
- Every text format writes the cell text of a csv save (`column_text`). VisiData writes the display text of typed
  columns instead. A datetime with a time zone keeps its offset (`+0000`), which Polars's csv writer drops.
- A save writes a datetime as `2024-01-31 10:00:00`, the form of most source files (`text::DATETIME`). A fraction of a second
  follows only where the value has one. A time follows the same rule (`text::TIME`).
- A separator or a line break in a cell of tsv, psv, usv, txt, lsv or fixed becomes `\x1f` or `\x1e`. `Saved.replaced`
  counts these cells for the note. VisiData writes them as they are by default, and the row breaks in two.
- In a tsv, psv or txt of one column, an empty cell is a blank line, which the reader skips. VisiData has the same
  loss. A csv writes `""` there.
- md escapes `|` and writes a line break as `<br>`, unlike VisiData, whose table breaks there. It pads to the
  longest value, not to the width on screen.
- md and fixed measure width in terminal cells. The fixed reader counts characters, so a file with wide characters
  (CJK) does not read back exactly.
- `SaveOpts` holds the save options. `Options::save_opts` builds it for each save, so no copy of an option can be stale:

  | Option | Default | Effect |
  |---|---|---|
  | `save_filetype` | `tsv` | format of `-o -`, of `:save-all folder/` and of the files in a `.zip` |
  | `save_encoding` | `utf-8` | encoding of the text formats, except html (ASCII) and geojson (UTF-8) |
  | `json_ensure_ascii` | `true` | `\u` escapes in json, jsonl and jsonla |
  | `json_indent` | empty | spaces per level in json |
  | `json_sort_keys` | `false` | columns and struct fields of json in order of name |
  | `tsv_safe_tab`, `tsv_safe_newline` | `\x1f`, `\x1e` | what replaces a separator and a line break in a cell |

- `reader::TextEncoding` writes `save_encoding`. `encoding_rs` has no UTF-16 encoder, so it has its own. A
  character that the encoding lacks fails the save. The error names the character and the first column that has it.
- An unknown extension is an error. VisiData offers `save_filetype` there.
- A text format goes through `Codec::write` when the last extension names a compression.
- `just vd-savers` writes the fixtures in `tests/vd_local/savers/` with VisiData. `sheet/tests/save.rs` compares
  bytes and lists each chosen difference.

Nested cells in text saves (VisiData #2944): a text save turns List, Array and Struct columns into JSON
text first (`nested_as_json`, `py_json`). The text uses Python's spacing and keeps non-ASCII. JSON, Parquet
and Arrow saves keep nested types.

Whole floats in text saves: a text save writes a whole float in its shortest form, `4` not `4.0`
(`short_floats`), so a float column keeps the text of its whole numbers. Other cells are written in their typed
form: `1.10` becomes `1.1`, and `TRUE` becomes `true`. VisiData keeps the source text of untyped columns.
`:export` scripts write the Polars and DuckDB defaults (`4.0`).

`:save-col` and `:save-col-keys` (S-101, `App::save_cols`) save the cursor column, alone or after the key columns, with the same
writers. The sheet's edits stay unsaved. They refuse the sheet's own file, whose other columns they would drop.

Overwrite: `:save` and `:save-all` ask `y/N` before they replace a file that exists (`Confirm::Overwrite`), as
VisiData's default `overwrite=c`. `:save-all` into a folder counts the files it would replace. Batch
mode's `-o` replaces its file without a question, as VisiData's batch save.

A sheet that scans its file lazily (Parquet, a CSV over `CSV_MEMORY_BYTES`, an edited CSV) and saves over that
file first reads its rows into memory, in the save job. `Sheet::keep_rows_of_replaced_file` makes them the base, so
the edits stay on the rows they were made on. Undo rebuilds a file sheet with rows in memory on them
(`goto_state`), because an older snapshot scans the replaced file.

Other sheets that scan the same file keep their old rows too (#40). On Unix, `reader::scan` gives Polars the open file,
not its path. The save replaces the file by rename, so the open file still holds the old rows. The disk space is free
again when the last sheet on the old file closes. These cases still scan by path, so a save over the file breaks the
other sheets that read it:

- A Parquet or Arrow file below a `key=value` folder. Polars reads the partition columns from the path.
- A folder opened with `-f parquet`. It can hold more files than a process may keep open.
- Every file on Windows, which can't replace an open file.

A save into a folder that the user can't write to changes the file in place, so it breaks the other sheets as well.

## JSON Lines comments and error rows (S-42, S-44)

`reader::clean_json_lines` rewrites a JSON or JSON Lines file to a tempfile only when it must:

- It skips blank lines and lines that start with `#` or `//` (VisiData's `regex_skip` default for JSON).
- In JSON Lines, a line that is not a JSON object becomes `{"": true}`: an error row.

Error rows (S-44 A):

- `reader::ERR_COL` is the column name `""`. A view with a boolean `""` column has error rows.
- The table renders `#ERR` in every cell of an error row.
- B13: the window plan carries `err_col(c)` per cast column `c` (`view_plan_fmt`). `land_window` keeps it as
  `window_errs`. The table renders `#ERR` in `toast_fg` where the cast failed (`Sheet::cast_failed`).
- `Sheet::err_key` makes `F` and pivot keys text, with `#ERR` on error rows.
- `Sheet::save_plan` writes every cell as text and `#ERR` on error rows, for `:save` and the replay.
- An empty JSON Lines, CSV or TSV file is an empty sheet (`blank_file`), as VisiData.

Startup and `:open` (B19):

- A path that doesn't exist opens as a new empty sheet (`LoadedSource::new_file`), as VisiData. `:save` creates the
  file.
- In the TUI, a file that fails to open is a warning (`not opened: …`), and the other files open. If no file opens,
  vdrs exits with the errors.
- `--headless`, `-b` and `-S` stop at the first file that fails.

## Compression layers (S-67)

- `reader::codec` owns the suffixes and decoders: `.gz`/`.tgz` (`flate2`), `.zst`/`.zstd`/`.tzst` (`zstd`),
  `.bz2`/`.tbz2`/`.tbz` (`bzip2`), `.xz`/`.txz` (`lzma-rust2`).
- `codec::decompress` writes the plain bytes to a tempfile that the source keeps. `reader::open_path` calls it for
  every kind except archives.
- `detect` reads the format from the inner extension: `a.csv.zst` is CSV. `-f` names it when the name does not.
- Stdin decodes by magic bytes (`Codec::sniff`).
- `:export` refuses bzip2 and xz sources, because Polars and DuckDB do not read them.
- Parquet and Arrow compress inside the format. This layer is for text formats and archives.

## Archives (S-42, S-67)

`reader/archive.rs` reads zip and tar under one `SourceKind::Zip` (`-f tar` is an alias). The first bytes decide
zip or tar, never a member's suffix.

- Zip index columns: `directory filename ext size compressed_size date_time`. Top-level members have directory `.`.
- Tar index columns: `directory filename ext size date_time type`. `type` is `file`, `directory`, `link` or `other`.
- Tar suffixes: `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`/`.tzst`, `.tar.bz2`/`.tbz2`, `.tar.xz`/`.txz`. The tar reads
  as a stream through its codec.
- The zip crate builds with `deflate`, `zstd`, `bzip2` and `xz`, so members packed with those methods open.
- `<CR>` and `file:member` call `archive::open_member`. It extracts the member to a tempfile with the member's
  extension (`extract_member`) and opens it by that extension.
- A member that is itself an archive opens as its members index.
- A Lua loader that claims the member's name reads it (`plugins::loaders::open_member`).
- Tar has no central directory: the index reads the whole archive once, and `<CR>` reads again up to the member.

## Directory sheet (S-67)

`reader/dir.rs` lists a directory with `std::fs::read_dir` as VisiData's `DirSheet`.

- Columns: `directory filename ext size modtime`, then `abspath` and `mode`, hidden (`sheet/meta.rs`).
- A directory has `ext` `/`. Rows sort newest first, then by name.
- Options `dir_depth` (default `0`: no recursion) and `dir_hidden` (default `false`).
- `vdrs dir/` and `:open dir/` open it. A directory always opens the directory sheet.
- `-f parquet dir/` keeps the old behaviour: `dir/*.parquet` as one dataset (`reader::open_parquet_dir`).
  `:tail dir/` tails that dataset.
- The sheet is read-only. It copies files, but it has no rename or delete.

Keys on a directory sheet (`App::on_dir_sheet` routes them in `src/app/actions.rs`):

| Key | Action | Behaviour |
|---|---|---|
| `<CR>` | `open_dir_rows(false)` | open the file by extension; a directory as its sheet; an archive as its index |
| `g<CR>` | `open_dir_rows(true)` | open each selected file, in one job, in view order |
| `` ` `` | `open_dir_parent` | open the parent directory |
| `z<CR>` | `open_dir_row_as` | prefill the ex line with `open <path> ` so the user types a format |
| `<C-r>` | `relist_dir` | list the directory again in a job |
| `<C-o>`, `g<C-o>` | `sysopen_files` | open the file, or each selected file, in `$EDITOR` (S-101) |
| `y`, `gy` | `start_copy_files` | copy the file, or the selected files, into a directory (S-101) |

- `:copy-row <dir>` and `:copy-selected <dir>` copy in a job (`copy_files`). A directory goes with everything in it, and a link
  stays a link. A copy never overwrites: it skips a target that exists and names it. VisiData replaces it without a question.
- The run loop opens the editor: `App.edit_files` holds the paths until the terminal is free.

On other sheets, `` ` `` is VisiData's `open-source`: the sheet it came from, else its file's directory.

## S3 (S-67)

`reader/s3.rs`, behind cargo feature `s3` (off by default: `polars/aws` plus `object_store`). Without the feature,
an `s3://` path gives an error that names the feature.

- Parquet and Arrow objects and globs of them scan lazily through Polars (`s3::lazy_kind`). Only the rows and
  columns a step needs travel.
- Other formats download to a tempfile and open through `reader::open_path`. The local CSV rules then hold, and
  `.csv.gz` still decompresses.
- An object with parts (archive, workbook, database) opens them from the tempfile. `LoadedSource.copy_of` holds its URL,
  and `z<C-s>` refuses to commit to the copy. `:exec-sql` opens the copy read-only (`duckdb::query`).
- A glob over other formats is an error.
- A URL that ends with `/` lists as a directory sheet (`SourceKind::Dir`). `<CR>` on a prefix lists it, on an
  object opens it. `` ` `` goes up one prefix (`s3::parent`).
- Credentials: `AWS_*` variables, else the `AWS_PROFILE` (or `default`) section of `~/.aws/credentials` and
  `~/.aws/config` (`s3::profile_settings`). vdrs stores no secret.
- Options `s3_endpoint` (MinIO, R2; empty is AWS) and `s3_anon` (unsigned requests).
- `just test-servers` tests against RustFS in Docker when `VDRS_S3_ENDPOINT` is set (S-72).

## Postgres (S-67)

`src/pg.rs` and `src/pg/client.rs`, design A (the `postgres` crate), behind cargo feature `postgres`, off by
default. Without the feature, every open gives an error that names it. Reason for design A: it works offline, needs
no other program and gives Postgres error text.

- `postgres://…` and `postgresql://…` open an index: `name schema_name table_type rows cols keys`. `rows` is
  `pg_class.reltuples`, so the index stays fast.
- One table: `<CR>`, `url:schema.table`, or VisiData's `postgres://h/db/table` (`pg::split_part`). A table without
  a schema uses option `postgres_schema` (default `public`).
- `pg::client::open_table` streams `COPY (SELECT …) TO STDOUT (FORMAT csv)` to a tempfile. `pg::read_copy_file` reads the file as text and casts by
  `format_type` (`pg::col_type`). Timestamps read as ISO text in UTC. A big table goes to disk (S-110).
- Type map: ints to `Int16`/`Int32`/`Int64`; `real`/`double precision` to floats; `numeric(p,s)` to `Decimal`;
  `boolean`; `date`, `timestamp`, `timestamptz` to `Date`/`Datetime`; everything else, json and arrays included,
  to `String`.
- `:exec-sql` on a Postgres sheet runs SQL on the server (`pg::client::exec`). The last statement's rows open as
  text.
- `sslmode` from the URL, else `PGSSLMODE`. `disable`, `prefer` (default), `allow` and `require` do not check the
  certificate. `verify-ca` and `verify-full` check chain and host name.
- Secrets: `pg::remember` keeps the full URL in a process map. Titles, sources, sessions and history carry
  `pg::redact`'s form `user:***@host`. `pg::redact_all` cleans history lines.
- Without a URL password, vdrs reads `PGPASSWORD`, then `~/.pgpass` (`pg::pgpass_lookup`). `PGUSER`, `PGHOST`,
  `PGPORT` and `PGDATABASE` fill what the URL leaves out.
- Read-only: `:save` writes local files only.
- `just test-servers` tests against Postgres in Docker when `VDRS_PG_URL` is set (S-72).

## SQL reads on disk (S-110)

A big Postgres or SQLite table goes through a Parquet tempfile, so the read holds a part of the table in memory, not
all of it. `reader::on_disk` writes and scans the file. `LoadedSource._tempfile` keeps it, as for DuckDB.

- **`max_rows`**: `ReadOpts::row_limit` gives it to both readers when it is below its default, and each query gets a
  `LIMIT`. The query has no `ORDER BY`, so the database chooses the rows.
- **Postgres** (`pg::read_copy_file`): a `COPY` file of at most `IN_MEMORY` (64 MiB) is read into memory. A bigger one
  goes through the streaming engine to Parquet, with the same casts (`pg::casts`). If a `numeric` is too wide for the
  Polars decimal, the reader writes the file again with floats, from the same CSV. The CSV and the Parquet file are on
  disk at the same time.
- **SQLite** (`reader::sqlite::read_table`): a table with fewer than `BATCH` (100,000) rows is read into memory. A
  bigger one gets its column classes from the first batch, then the reader writes a row group for each batch. If a
  later value does not fit its column, a query with `typeof()` finds the class of each column over all rows, and the
  write starts again. One transaction holds all the queries, so they see the same rows.
- A SQLite view can give other values in each query (`random()`). A value that does not fit its column makes that
  column text, and the write starts again.
- The web build has no real disk, so it reads each SQLite table into memory.
- **Cancel** (`src/stop.rs`): each job has a `StopOnDrop`. A read calls `interruptible` with a way to end its query:
  `CancelToken::cancel_query` for Postgres, `InterruptHandle::interrupt` for SQLite. When the job is dropped, the query
  ends, the tempfiles go and no error shows. A Polars write that already runs goes on to its end.
- The files go to `TMPDIR`, else `/tmp`. Where `/tmp` is a tmpfs, they use memory, so the read needs a `TMPDIR` on a
  disk to stay small.
- Reason for Parquet and not a scan of the CSV: each sort and `F` would parse the CSV again, and a cast error would
  show in a later step.
- Reason against an `AnonymousScan`: the streaming engine of Polars 0.55 does not run it.
- Tests read the same table both ways and compare values, types and order: `a_copy_on_disk_reads_as_in_memory`
  (`src/pg.rs`) and `sqlite_both_ways` (`src/reader/tests.rs`).

## Live sources: `trait Source` (S-11, S-39)

S-11 planned a streaming source abstraction. S-39 B built it as `src/source.rs`.

- `source::Source: Send` has `poll(&mut self) -> Result<bool, String>`, `rows()`, `first_rid()` and `take_note()`.
- `source::Live` wraps a source in `Arc<Mutex<…>>`, so a sheet and its clones share it.
- `scan`, `reopen` and `export` stay out of the trait: `LoadedSource` and `Origin` answer them.
- Two implementations:
  - `source::FileTail`: `:tail` of CSV, TSV and JSON Lines. Each poll parses only bytes past `consumed` with
    `reader::read_more_lines`. A partial last line re-parses each poll. Truncation rereads the file.
  - The first read (`reader::read_lines`) is a plain open of the complete lines, with the sheet's `ReadOpts`. New lines
    that an open would type or name otherwise (a leading zero, a wider row) make it read the file again. A new JSON
    key becomes a column.
  - `plugins::loaders::LuaSource`: calls a loader's `poll`.
- `app.rs` polls on a 2 s `tail_tick`, on the UI thread (`Sheet::poll_live`). The cursor follows the bottom.
- Parquet directories and compressed files cannot append. `Sheet::tail_needs_reopen` reopens them in a job.
- `:tail` refuses a file that a Lua loader claims.

### Lua loaders that return rows (S-39)

`vd.register_loader { name, extensions, open }`. `open(path)` returns one of:

- a path to a file in a built-in format, which `reader::open` scans;
- `{ columns, rows }`: `plugins::api::frame_from_rows` types each column; the rows live in memory;
- `{ columns, rows?, poll }`: a live source; `poll` returns a list of rows or nil.

Rules in force:

- The sheet stays `Origin::File` with `via_loader`. Sessions reopen the file the user opened, so the loader runs
  again.
- `:export` refuses rows from a Lua loader: "rows came from a Lua loader; :save them and export the file". A
  snapshot script would only replay old rows.
- `source::append` matches batch columns by name. A column with no values takes the batch's type. A type clash
  widens to the supertype (int and float give float, else text).
- Option `source_max_rows` (default `1000000`, `0`: all) caps Lua sources only. `source::cap` drops the oldest rows,
  and the status line says how many. A file tail can reread its file, so it has no cap.
- `LuaSource` holds a clone of its `Lua`. An `init.lua` reload drops the app's VM, and mlua panics on a function of
  a dropped VM.
- A Lua loader reads a file, not stdin.

## Open

- S-67 §4.2: `vdrs` with no file and a terminal should open the directory sheet of `.`. `src/main.rs` prints
  "give a file to open, pipe one in, -S <session> or -p <log>" and exits 2.
- S-67 §6.1: the title bar does not show that `max_rows` cut a sheet. No code reads `ReadOpts.max_rows` for
  display. For a database, vdrs does not know the full row count (S-110).
- S-110: the first screen of a database table waits for the whole read.
- S-67 §5.1: an S3 object that downloads opens with `ReadOpts::default()`, so `header`, `skip`, delimiters and
  `clean_names` do not apply to it.
- S-67 §5.3: no code checks `:save s3://…` or `:tail s3://…` for an error that names the reason. Not verified what
  they do.
- S-67 §5.3: `gs://`, `az://`, `https://` and `s3_version_aware` are out until a user asks. 7z and rar are out
  (§3.3).
- S-67 §4.1: no copy, rename or delete on the directory sheet; a later spec can add them behind `commit`.
- S-67 §6.4: Postgres arrays stay text; parsing them to `List` is not built.
- S-43 §3: `:export` of a sheet read with `header` ≠ 1 is refused, not translated. `:diff` and `:join`
  files open with `header 1`.
- S-44 §3: per-cell error values are not built. Sort, filters and aggregates read a failed cast as null.
  Hiding the `""` column hides `#ERR`.
  A bad line in a JSON Lines file over 256 MiB still fails the whole read.
- S-42 §3: `keymin` / `keymax` aggregators and fixed width with `header 0` named `''` are not built.
- S-53 C: XML has no dive into an element, no hidden `sourceline prefix nstag path tail` columns and no
  `dive-xml-table`.
- S-49: with a blank line inside the data, a `,,` line is dropped too (VisiData keeps an empty row).
- S-48: a stripped column stays text; vdrs does not re-infer types after the strip.
- S-03: `--ignore-errors` / `ignore_errors` were planned and are not built. Bad rows are padded or cut instead.
- Stdin: `sniff_format` takes any zip for xlsx, so a zip archive on stdin does not open as a members index.
