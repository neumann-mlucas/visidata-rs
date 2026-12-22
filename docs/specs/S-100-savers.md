# S-100: Savers

**Author:** neumann-mlucas
**Status:** Proposed
**Date:** 2026-12-22
**Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

## 1. Overview

vdrs saves csv, tsv, Parquet, Arrow, JSON, JSON Lines, GeoJSON and DuckDB.
Every other extension fails with `save: unknown extension`.

This spec adds:

- eight text formats: `psv`, `usv`, `lsv`, `jsonla`, `txt`, `md`, `html`, `fixed`;
- two binary formats: `xlsx` and `sqlite`;
- the `psv` reader;
- compressed saves: `.gz`, `.bz2`, `.zst`, `.xz`;
- several sheets in one file, for the formats that hold them;
- six save options.

It also decides how a TSV treats quotes (§3).

Out of scope:

- `rec`, `org`, `xml`, `jira`, `npy`, `dot`, `png`, `svg`, `dta`, and the table
  styles of Python's `tabulate`: on request.
- `xls`: Excel reads `xlsx`.
- `vds`: it stores Python state.
- `save-col`, `save-selected` and `save-source`: the commands spec owns them.

## 2. Formats

### 2.1 Cell values

Every text format writes the text that `:save x.csv` writes today:

- typed values, without display precision;
- a whole float as `2`, not `2.0`;
- a nested value as JSON text;
- null as empty text.

VisiData writes the display text of a typed column instead. The current csv
save already differs in this way, so all vdrs text formats agree with each other.

`jsonla` writes JSON values, as `jsonl` does. `xlsx` and `sqlite` write typed
values (§2.3, §2.4).

### 2.2 Text formats

| Format | Output |
|---|---|
| `psv` | TSV with a pipe character between fields |
| `usv` | TSV with `␟` between fields and `␞` after each row |
| `txt` | one visible column: one value per line, no header. More columns: TSV |
| `lsv` | `name: value` per line, and a blank line after each row |
| `jsonla` | a JSON array of the names, then one array per row |
| `md` | a pipe table; numeric columns have a right-align mark |
| `html` | `<h2>` with the sheet name, then one `<table>` with the sheet name as `id` |
| `fixed` | columns as wide as their longest value; numbers align right |

Details:

- `html` is ASCII. Other characters become `&#233;`, as in VisiData. `.htm` is the same format.
- `md` escapes the characters that VisiData escapes. It also escapes `|` and
  writes a line break as `<br>`, because VisiData's output breaks the table there.
- `md` joins a column `x` and its column `x_href` into one link, as VisiData does.
- `md` pads a column to its longest value. VisiData pads to the column width on
  screen, so the padding differs. The rendered table is the same.
- `fixed` and `md` measure width in terminal cells, not in characters.

### 2.3 xlsx

- One worksheet per sheet, with the names in the first row.
- Numbers, booleans, dates and datetimes are typed cells. Null is an empty cell.
  Other values are text.
- An integer above 2^53 is text, because Excel would round it.
- A date before 1900-03-01 is text, because Excel's calendar is wrong there.
- NaN and infinity are text.
- A worksheet name follows VisiData: `:[]*?/\` become `_`, and 31 characters at
  most. The note names a sheet whose name changed.
- Excel holds 1,048,576 rows, 16,384 columns, and 32,767 characters in a cell.
  A sheet over a limit fails the save. The error names the limit. Nothing is cut.
- A save replaces the whole file, after the usual question.

### 2.4 sqlite

- Extensions: `.sqlite`, `.sqlite3`, `.db`.
- The sheet becomes one table, in one transaction. The file's other tables stay.
- Column types: `INTEGER`, `REAL`, `DATE`, `TEXT`. A boolean is `INTEGER`.
- A table of that name is replaced, as in `:save x.duckdb`. VisiData adds the
  rows to the old table, so its second save doubles them.
- An integer that does not fit 64 bits signed fails the save, as in `commit-sheet`.
- SQLite compares column names without case. A sheet with `a` and `A` fails with
  SQLite's error.

### 2.5 Compressed files

`x.csv.gz` saves a csv through gzip. The last extension names the compression
and the one before it names the format, as on open. This applies to every text
format. `parquet`, `arrow`, `xlsx`, `sqlite` and `duckdb` refuse it.

### 2.6 Several sheets in one file

`:save-all x.<format>` depends on the format:

| Format | Result |
|---|---|
| `xlsx`, `sqlite`, `duckdb` | one worksheet or table per sheet |
| `md`, `html`, `fixed` | one table after another, each with its sheet name |
| `json` | one object: sheet name to array of rows |
| `zip` | one `<sheet>.<save_filetype>` file per sheet |
| others | refused, as today |

VisiData's `jsonla` and `lsv` save only the first sheet, and its `jsonl` mixes
the rows of all sheets. vdrs refuses instead, because rows would be lost or mixed.

## 3. Quotes in TSV

VisiData has no quotes in TSV. `"x"` in a file is a value with two quote
characters, and a save writes it back unchanged.

vdrs today:

- reads `"x"` as `x`, but keeps quotes as text when the file's quotes are irregular;
- writes a cell with a quote, tab or line break in quotes, so `x "q" y` is saved
  as `"x ""q"" y"`.

So one stray quote changes how the whole file reads. VisiData and `cut` also see
extra quotes in a file that vdrs saved.

Decision proposed: a quote in `tsv`, `psv`, `usv` and `txt` is text, on read and
on save.

A cell can still hold a character that the format uses as structure. VisiData
writes it as it is by default, and the row breaks in two. With its option
`safety_first`, VisiData replaces the character. vdrs always replaces it:

- a field separator becomes `tsv_safe_tab` (default `\x1f`);
- a line break becomes `tsv_safe_newline` (default `\x1e`). `\r\n` counts as one.

This also applies to line breaks in `lsv` and `fixed`. The save note counts the
changed cells: `saved 10 rows → x.tsv (2 cells had tabs or line breaks replaced)`.

A user with a quoted TSV opens it with `-f csv --csv-delimiter $'\t'`. This works today.

Cost: 13 golden files in `tests/` have a quoted cell and may change. A TSV that
an earlier vdrs saved with quotes shows them on open.

## 4. Options

| Option | Default | Effect |
|---|---|---|
| `save_filetype` | `tsv` | format of `-o -`, of `:save-all folder/` and of `:save-all x.zip` |
| `save_encoding` | `utf-8` | encoding of the text formats, except `html` |
| `json_indent` | empty | spaces per level in `.json` |
| `json_sort_keys` | `false` | keys of `.json` in order of name |
| `tsv_safe_tab` | `\x1f` | §3 |
| `tsv_safe_newline` | `\x1e` | §3 |

- All six names and defaults are VisiData's.
- `save_encoding` takes the names that `encoding` takes, plus `utf-8-sig` for a
  file that Excel opens. UTF-16 needs its own encoder: `encoding_rs` has none.
- A character that the encoding lacks fails the save. The error names the
  character and the column.
- An unknown extension stays an error. VisiData offers `save_filetype` there. A
  file named `.foo` with TSV inside helps nobody.

## 5. Design

- A new module `src/sheet/save.rs` owns the formats. `SaveFormat::of(path)` gives
  the format and the compression. It replaces three extension checks: the
  match in `save_df`, the `duckdb::is_db` calls in `files.rs`, and the one in
  `Sheet::save_parts`.
- The module has one entry: `save(sheets, target, options)`. `sheets` is a list
  of name, frame and GeoJSON columns. `:save` passes one sheet. `:save-all`,
  batch mode and the session's data files use the same entry.
- The replace-by-rename code in `save_df` stays and covers every file format.
  `sqlite` and `duckdb` write into the existing file, in a transaction.
- Text formats share one step: frame to text columns. `short_floats` and
  `nested_as_json` do this today. Each format then writes rows from text columns.
- `sqlite` uses the value conversion of `commit::sqlite`.
- The `psv` reader is the TSV reader with another separator.
- Text rows go to a buffered writer, never to one string for the whole file.

New dependency: `rust_xlsxwriter` 0.107 (MIT or Apache-2.0, Rust 1.88), with its
feature `constant_memory`. It needs only `zip` 9 and `tempfile`, and vdrs has
both. Alternative: write the XML by hand over `zip`. That is less to download,
but vdrs would own Excel's date, escape and style rules.

The feature `encoder` of `lzma-rust2` moves from the tests to the build, for `.xz`.

## 6. Cost

| Step | Size |
|---|---|
| 1. `save.rs`, text formats, `psv` reader, compression | M |
| 2. TSV quotes (§3) and its goldens | S |
| 3. Options (§4) | S |
| 4. `sqlite` | S |
| 5. `xlsx` | M |
| 6. Several sheets in one file | S |

Each step is one commit and works alone.

## 7. Open questions

1. **Quotes in TSV are text (§3)?** Recommended: yes. The alternative keeps
   today's rule and its two readings of one format.
2. **Replace tabs and line breaks in TSV cells, with a note?** Recommended: yes.
   The alternatives are VisiData's default, which breaks the row, or a refusal.
3. **A second `sqlite` save replaces the table?** Recommended: yes, as for
   DuckDB. VisiData adds the rows again.
4. **Add `rust_xlsxwriter`?** Recommended: yes.
5. **All six options now?** Recommended: yes. If not, drop `save_encoding`
   first: it costs the most.

## 8. Verification plan

- **Against VisiData:** a script runs VisiData 3.5.1 on one small file with
  quotes, tabs, line breaks, nulls and non-ASCII text. It saves each text format.
  The outputs are committed as fixtures. A test compares bytes, and lists the
  differences this spec chose (§2.1, §2.2, §3).
- **Replay:** the driver compares `usv`, `jsonla`, `lsv`, `txt`, `html`, `md`
  and `fixed` goldens. `save-usv` and `save-jsonla` leave `NO_GOLDEN`, and
  `sqlite-commit` gets past its save. Raise `MIN_PASS`.
- **Round trip:** a property test saves a frame and opens it again, for every
  format that vdrs reads. It covers `xlsx` through `calamine` and each compression.
- **Failures:** a save over an Excel limit, an integer too big for SQLite and an
  unencodable character each leave the old file untouched.
- **UI:** `Harness` tests for `:save x.md`, `:save-all x.xlsx`, `:save-all x.sqlite`
  and the replaced-cells note.
- **Batch:** `vdrs -b in.csv --save-filetype md -o -` prints a pipe table.
- **Memory:** save 1M rows as `md` and `xlsx`. Record the peak in `perf.md`.
