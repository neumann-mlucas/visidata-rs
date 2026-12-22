# S-98: Text data options

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-22
* **Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

--------------------------------------------------------------------------------

## Overview

This spec adds six options for reading text files: `encoding`,
`encoding_errors`, `null_value`, `csv_escapechar`, `csv_doublequote` and
`csv_quoting`. It also makes stdin follow the options of a file read.

## Terms

* **Load option:** a field of `reader::ReadOpts`. A file reads it at open.
* **Copy:** a tempfile that vdrs writes and Polars then reads.
* **Null value:** the text that `null_value` names, such as `NA`.

## The Problem

Results of the dev build on 2026-12-22:

* A Latin-1 CSV shows `n�e` for `née`. No option names the encoding.
* A UTF-16 CSV reads as garbage.
* A column with `NA` cells is text. Sums and charts need a cast first.
* The field `"x\"y"` reads as `x\y"""`. VisiData reads `x"y` with
  `csv_escapechar` set to `\`.
* `cat semi.csv | vdrs --csv-delimiter ';' -f csv -` reads one column.
  The same option works on a file. VisiData also reads one column here.

## Goals

* The options have VisiData's names. A difference in meaning is in this spec.
* A UTF-8 file with default options reads as fast as today, with no copy.
* A session and `:export` treat the new options as they treat `skip`.

## Existing parts

* `ReadOpts` (`src/reader.rs`). `changed()` gives the non-default values.
  Sessions write them around `:open`, and `:export` refuses them.
* `open_path` decompresses a file, applies `regex_skip`, then calls `scan`.
  The first two steps already write a copy when they need one.
* `csv_scan::requote` writes a copy with regular quotes.
  `CsvShape::text_quotes` keeps every quote as text.
* `options::OPTIONS` and `options::LOAD` list the options.
* `encoding_rs` is in `Cargo.lock` through `calamine` and `quick-xml`.

## Design

### 1. `encoding` (default `utf-8`)

* `open_path` decodes the file to a UTF-8 copy after it decompresses it.
  It does this only if the encoding is not UTF-8.
* Text formats only. HTML and GeoJSON stay UTF-8, as in VisiData.
* A file that starts with a UTF-16 byte order mark is decoded as UTF-16 with
  no option. VisiData needs the option. A UTF-8 file cannot start this way.
* `encoding_rs` does the work, as a direct dependency. vdrs also accepts
  Python's spellings `latin-1` and `latin_1`.
* `encoding_rs` reads `latin-1` as windows-1252. The two differ only in the
  bytes 0x80 to 0x9F, which are control codes in Latin-1.
* An unknown name is an error when the option is set. This includes `cp437`,
  `cp850` and `utf-32`, which `encoding_rs` does not have.

### 2. `encoding_errors` (default `replace`)

* `replace` shows `�` for a bad byte, as today. `strict` fails the open.
* VisiData's default is `surrogateescape`, which saves the bad byte
  unchanged. Polars text is UTF-8 and cannot hold that byte.

### 3. `null_value` (default: none)

* A text cell equal to the null value becomes a real null at open. For CSV
  and TSV, Polars does this before it infers types, so `1`, `NA`, `3` is an
  integer column. For other formats, `reader::finish` replaces the cells.
* A quoted `"NA"` is null too. VisiData also compares the text only.
* VisiData keeps the cell `NA` and counts it as null. In vdrs the cell shows
  as empty, and a save writes an empty cell.
* `zd` clears a cell to null. VisiData sets it to the null value.

### 4. `csv_escapechar`, `csv_doublequote`, `csv_quoting`

* Defaults: none, `true`, `0`. They apply to CSV only, as in VisiData.
* `requote` learns the three rules of Python's `csv.reader`: the escape
  character makes the next character text, `""` is a quote only if
  `csv_doublequote` is on, and quoting `3` makes every quote text.
* A non-default value always writes the copy. The parallel scan and Polars
  need no change.
* `csv_quoting` takes `0`, `1` and `3`. For a reader, `1` equals `0`. The
  value `2` turns bare fields into floats, which type inference covers.

### 5. Stdin and the clipboard

* `bytes::open_stream` takes a `ReadOpts`. Stdin passes the options of its
  place on the command line. The clipboard passes the defaults.

### 6. `:tail`

* `:tail` decodes the appended lines. It refuses UTF-16, because it finds
  lines by the byte `\n`.
* A tail with a non-default CSV rule reads the whole file on each change, as
  it does now for irregular quotes.

## Non-Goals

* **Save options:** `save_encoding`, `csv_lineterminator`, `tsv_safe_newline`,
  `tsv_safe_tab`, `json_indent`, `json_sort_keys`, and `csv_delimiter` on a
  save. The savers spec owns them. The replay file `invalid_unicode_sqlite`
  waits for it.
* `csv_dialect`: it only sets the other options.
* `row_delimiter`: `lsv` and `usv` cover the known cases.
* Detection of an encoding with no byte order mark.

## Verification Plan

1. Reader tests: one file per encoding (Latin-1, windows-1252, Shift JIS,
   UTF-16 both ways), plain and gzipped. Each reads as its UTF-8 twin.
2. A table test for §4. Its expected cells come from Python's `csv.reader`.
3. `null_value` on CSV, TSV and JSON: types, null count, `:describe`.
4. Stdin with each load option reads as the file does.
5. A session with each option reopens the same sheet. `:export` refuses it.
6. Replay: `issue3223-distinct` passes, and `MIN_PASS` rises.
7. `just bench-big`: the first screen and the load do not change.

## Alternatives Considered

### Alternative A: `null_value` counts as null and the cell keeps its text

This is VisiData's meaning, and a save keeps `NA`. But every aggregate, sort,
join and filter needs a special case, and the column stays text. A Polars
null already works in all of them.

### Alternative B: Decode while Polars reads

It needs no copy. But the CSV scan is lazy and reads the file many times, and
Polars takes a path. A copy costs one pass and only for these files.

### Alternative C: Polars `with_quote_char(None)` for `csv_quoting` 3

It needs no copy. But the byte scan, `:tail` and the header reader each need
the same rule. `requote` holds it once.

## Open Questions

1. `null_value`: a real null (§3, recommended) or VisiData's meaning
   (Alternative A)?
2. A TSV with regular quotes loses them today (`"x"` shows as `x`). VisiData
   shows them. Recommended: change it in the savers spec, together with
   `tsv_safe_tab`, because `:save` quotes a TSV cell that holds a tab.
