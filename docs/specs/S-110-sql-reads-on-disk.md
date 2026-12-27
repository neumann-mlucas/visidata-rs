# S-110: SQL reads on disk

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-27
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

vdrs reads a whole Postgres or SQLite table into memory before it shows a row.
This spec bounds that memory. A big table goes through a Parquet tempfile, and
the sheet scans the file. `max_rows` reaches the database, and `<C-c>` stops
the read. This spec replaces S-93 §7.

## The Problem

* **Postgres**: `pg::open_table` copies the table to a CSV tempfile. Then
  `read_copy` parses the whole file as text and casts it. The text frame and
  the typed frame are in memory at the same time.
* **SQLite**: `open_sqlite_table` keeps each cell as a `rusqlite` `Value`, then
  builds the columns. The cells and the columns are in memory at the same time.
* **`max_rows`**: `reader::finish` applies it as `lazy.limit` after the read.
  `max_rows 1000` on a table of 100M rows still reads 100M rows.
* **`<C-c>`**: `cancel_jobs` drops the result of the job. The query and the
  download continue in the background.

## Design

The parts ship in this order. Each part is useful without the next one.

### 1. `max_rows` in the query

* `open_part_with` gives `max_rows` to both readers. Each reader adds
  `LIMIT <max_rows>` to its query when the option is below its default.
* `finish` keeps its `lazy.limit`. It does nothing on a table that is already
  cut, and the other formats need it.
* The query has no `ORDER BY`, so the database chooses the rows, as now.

### 2. Postgres through Parquet

* `COPY` writes to a CSV tempfile, as now, but to a `NamedTempFile`.
* If the CSV is at most 64 MiB, `read_copy` reads it into memory, as now.
* If the CSV is bigger, `scan_csv` reads it with every column as text. The
  casts of `read_copy` run on that plan, and the streaming engine writes the
  result to a Parquet tempfile.
* The casts stay in one function that both paths call.
* If a `numeric` is too wide for the Polars decimal, the write fails. The
  reader then writes the Parquet file again, with floats for the decimals. It
  uses the same CSV, so it does not ask the server again.
* The reader deletes the CSV when the Parquet file is complete.
* `LoadedSource._tempfile` keeps the Parquet file, as for DuckDB.

### 3. SQLite through Parquet

* The reader reads up to 100,000 rows into memory, as now. If the table ends
  there, the result is the same frame as now.
* If the table is bigger, a type pass finds the storage classes of each column
  with `typeof()`, in one query over the whole table. The rules of S-24 R3 then
  give the column type: `i64`, `f64` or text.
* A second query reads the rows. The reader writes a Parquet row group for each
  100,000 rows with `ParquetWriter::batched`.
* One read transaction holds all the queries, so another process cannot change
  the types between them.
* A view can give other values in each query, for example with `random()`. If a
  value does not fit the type of its column, the reader starts the write again
  with that column as text.
* The web build has no real disk. It keeps the read into memory.

### 4. Cancel

* The job gets a handle that stops the read when the job is dropped, as
  `KillOnDrop` does for shell commands.
* Postgres: the handle sends `CancelToken::cancel_query`. This also stops a
  slow view that has not sent a row yet.
* SQLite: the handle calls `InterruptHandle::interrupt`.
* A cancelled read deletes its tempfiles and shows no error.
* Polars cannot stop the write of the Parquet file in §2. That work ends in the
  background, as the other collects do.

## Costs

* **Disk**: a big Postgres table needs space for the CSV and the Parquet file
  at the same time. If the disk is full, the open fails with the system error.
* **First screen**: it still waits for the whole table. Rows do not appear while
  the read runs.
* **SQLite time**: a big table is read twice, once for the types.
* **Sorts and `F`**: they read Parquet columns from disk, not memory. A table
  that fits in memory can be slower than now.

## Non-Goals

* Rows on the screen during the download.
* Sorts, filters and `F` that run on the server (Alternative A).
* The rows of `:exec-sql`. They stay text in memory.
* Postgres arrays as `List` (S-67 §6.4).
* A new option for the two size limits.

## Verification Plan

* §1: a unit test checks that `copy_sql` has the `LIMIT`. A reader test opens a
  SQLite table with `max_rows 2`.
* §2 and §3: the size limits are arguments of the inner functions. Tests read
  the same table with a limit of 0 and with the default. The frames are equal in
  values, types and row order.
* §2: a test on both paths reads a `numeric` that is too wide, `infinity`, a
  date before year 1, a quoted newline, and an empty text next to a null.
* §3: the tables in `sqlite_columns_typed_only_when_every_value_agrees` run on
  both paths. A column of integers with one text after row 100,000 stays text.
* §4: a server test cancels `SELECT pg_sleep(60)` in a view. The query leaves
  `pg_stat_activity`. A SQLite test cancels a recursive view.
* Memory: measure the peak on a table of 10M rows, before and after, for both
  databases. The goal is a peak below 1 GB. The results go in `perf.md`.
* `just check-fast` and `just test-servers` exit 0.

## Alternatives Considered

### Alternative A: Run each operation on the server

* **Pros**: No download. The first screen is fast on any table.
* **Cons**: Two reads can see different data, so a selection or an edit can
  point to another row. Sort order, null order and text comparison differ from
  Polars. Each plan step needs an SQL form.
* **Reason for Rejection**: Results would depend on the source of the sheet.

### Alternative B: A Polars `AnonymousScan`

* **Pros**: No tempfile. Polars asks for the columns it needs.
* **Cons**: The 0.55 streaming engine does not lower it
  (`todo!("unimplemented: AnonymousScan")`, `polars-stream` `lower_ir.rs`).
  `AnonymousScanArgs` has no offset. Each operation queries the server again.
* **Reason for Rejection**: It does not run on the engine that vdrs uses.

### Alternative C: Scan the CSV tempfile, without Parquet

* **Pros**: Less code and less disk. This was the design of S-93 §7.
* **Cons**: Each sort, `F` and pivot parses and casts the whole CSV again. A
  `numeric` that is too wide fails in the middle of a later operation.
* **Reason for Rejection**: The Parquet write finds each cast error at open.

### Alternative D: Parse the `COPY` stream in batches

* **Pros**: No CSV on disk.
* **Cons**: vdrs must split CSV records itself, with quoted newlines. A
  `numeric` that is too wide in a late batch needs a second download.
* **Reason for Rejection**: Polars already splits a CSV file in chunks.

## Open Questions

* Are 64 MiB and 100,000 rows the right limits? Measure the open time and one
  sort on both sides of each limit before this ships.
* Must the title bar show that `max_rows` cut the table (S-67 §6.1)? With §1,
  vdrs no longer knows the full row count.
