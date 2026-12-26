# S-106: One store for options

* **Author:** neumann-mlucas
* **Status:** Partly shipped: phase 1 (§1 to §3). Phase 2 (§4) is proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

An option's value can live in up to four places: a text map, a typed field, a
copy in the theme, and a process global. This spec moves every option that
changes how a file is read into `ReadOpts`. It then makes the option store the
only owner of the other values.

Phase 1 is in [readers](../subsystems/readers.md) and
[prompts](../subsystems/prompts.md). The next section describes the state before it.

## The Problem

`:set regex_skip ^#` writes the value to:

1. `Options::set`, the text map that the `O` sheet shows (`src/plugins.rs`).
2. `Options::regex_skip`, the typed field.
3. `REGEX_SKIP`, the global that the reader uses (`src/reader.rs`).

Display options have a copy in `Theme` instead of a global.
`App::apply_option_live` (`src/app/actions/ui.rs`) copies each value by name,
and its last arm is `_ => {}`. An option without an arm changes nothing on the
screen and reports no error.

Two user-visible faults follow. Batch mode reproduced both on 2026-12-26, with
`regex_skip #` and a CSV that has a `#2,y` line. Phase 1 fixed both.

* **Reload reads a file in a different way.** `reload-rows` passes the sheet's
  `ReadOpts`, but the globals hold the current values. If the user clears
  `regex_skip`, a reload brings the skipped lines back.
* **A session does not record the option.** A saved session writes
  `ReadOpts::changed`, which omits `regex_skip` and `csv_skipinitialspace`. The
  restored sheet has the skipped line again. `docs/subsystems/prompts.md` lists this
  gap.

## Terms

* **Read option:** changes the rows, columns or types that a file gives.
* **Connection setting:** says how to reach a server or a program.

## Goals

* A sheet holds every read option it was read with.
* Reload, tail, session and export read those values, never the current ones.
* One place holds the value of an option.
* An option that no code applies fails a test.

## Existing parts

* `ReadOpts` (`src/reader.rs`) already holds 13 user options.
  `LoadedSource.read` keeps it for each source.
* `ReadOpts::changed` feeds the session writer and the export check.
* `LoadedSource.xlsx_meta` and `CsvRead.regex_skipped` record two read options
  outside `ReadOpts`.
* `options::OPTIONS` (`src/options.rs`) declares 67 options with kind, default
  and help.

## Design

### 1. Phase 1: read options move to `ReadOpts`

| Option | Now | After |
|---|---|---|
| `regex_skip` | `REGEX_SKIP` | `ReadOpts.regex_skip` |
| `csv_skipinitialspace` | `KEEP_INITIAL_SPACE` | `ReadOpts.skip_initial_space` |
| `xlsx_meta_columns` | `XLSX_META` | `ReadOpts.xlsx_meta` |
| `dir_depth`, `dir_hidden` | `DEPTH`, `HIDDEN` | `ReadOpts.dir_depth`, `ReadOpts.dir_hidden` |
| `postgres_schema` | `SCHEMA` | `ReadOpts.postgres_schema` |

* `Options::read_opts` fills the new fields. The setters and globals are
  removed.
* `dir::index`, `open_xlsx` and `pg::schema_table` take the value as a
  parameter.
* `ReadOpts::all` lists the new options, so a session records them with no more
  code. The special case for `xlsx_meta` in `src/session.rs` is removed.
* `options::LOAD` gets the missing names. A test checks that every name in
  `ReadOpts::all` is in `LOAD`.

`ReadOpts` holds the text of `regex_skip`, because `ReadOpts` implements `Eq`.
The reader compiles it once for each open.

### 2. Export checks

`:export` refuses a sheet whose `ReadOpts::changed` is not empty. The check gets
stricter if it sees the new options as they are:

* `regex_skip` can be set and match no line. Such a sheet exports now.
* `dir_depth` has no effect on a CSV file.

`ReadOpts::changed` therefore takes the source kind and lists only the options
that the kind reads. For `regex_skip`, export keeps its present check,
`CsvRead.regex_skipped`. The messages for `regex_skip` and `xlsx_meta_columns`
do not change.

### 3. Connection settings stay global

`s3_endpoint`, `s3_anon` and `duckdb_cmd` stay process-wide. They describe the
machine, not the file. A session must not record them: an endpoint can carry
private host names. `pg::SECRETS` also stays as it is.

### 4. Phase 2: one owner for the other options

* `Options` keeps the text map as the only stored value. A typed getter for each
  option parses it: `options.histogram_bins()`.
* The typed fields of `Options` are removed.
* Drawing code needs values for each cell, so `Theme` stays as a parsed
  snapshot. One function, `Theme::display_from(&Options)`, builds its option
  fields. Startup, config reload and `:set` all call it.
* `apply_option_live` keeps only side effects: reset the column widths, load the
  colors, choose the clipboard, set the connection settings.
* Each `OPTIONS` row says what applies it: `Read`, `Theme`, `Effect` or
  `OnUse`. `apply_option_live` matches on that value. A test sets every `Theme`
  option to a non-default value and checks that the snapshot changes.

### 5. Order of work

1. Write failing tests for the two faults — verify: both fail on `master`.
2. Move the CSV options — verify: both tests pass.
3. Move the xlsx, directory and Postgres options — verify: `just check-fast`
   and `just test-servers`.
4. Phase 2 — verify: `just check-fast`.

Effort: phase 1 medium, phase 2 medium to large. Phase 1 is useful alone.

## Risks and Mitigations

* **An open path passes `ReadOpts::default()`.** `src/reader/s3.rs` and
  `src/pg/client.rs` do so today and get the globals anyway. Each such call must
  pass the caller's options. Step 3 checks both.
* **A `:set` after the open no longer changes a reload.** This is the intended
  fix, and it matches the 13 options that `ReadOpts` holds now. The guide says
  so in the same commit.
* **Older sessions.** They hold `set` lines around `open`, which still work.

## Non-Goals

* New options.
* Options for one sheet, set by the user.

## Verification Plan

* Scenario: open with `regex_skip`, clear it, reload. The rows do not change.
* Scenario: save a session with each moved option, restore it, and compare rows
  and columns.
* Scenario: the session of a CSV sheet has no `dir_depth` line.
* `rg 'static .*(Atomic|RwLock)' src/reader src/reader.rs src/pg.rs` lists only
  connection settings and secrets.

## Alternatives Considered

### Alternative A: Record the globals in each source

Keep the globals and store a copy of them in `LoadedSource`.

* Pros: no parameter changes.
* Cons: a reload must set the globals, read, then set them back. A second job
  that opens a file at that time reads the wrong values.
* Reason for rejection: it adds a race.

### Alternative B: Generate the typed fields with a macro

* Pros: no getters by hand.
* Cons: a reader must expand the macro to find a field.
* Reason for rejection: it hides the copies and does not remove them.

## Open Questions

* None.
