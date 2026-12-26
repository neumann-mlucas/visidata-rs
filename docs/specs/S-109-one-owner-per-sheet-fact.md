# S-109: One owner for each fact about a sheet

* **Author:** neumann-mlucas
* **Status:** Phases 1–3 approved; phase 4 proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

Several modules hold their own copy of a rule about a sheet, a column or a file
format. This spec gives each rule one owner. Where the rule is a closed list,
the compiler asks for an answer when the list grows. Phases 1 and 2 do not
change behavior. Phases 3 and 4 do.

All evidence comes from reading the code at `337b34e`. Nobody reproduced the
suspected bugs.

## The Problem

| # | Fact | Where it is held |
|---|---|---|
| 1 | Which state belongs to a column | `rename_col` (`src/sheet/order.rs`), the refresh (`src/sheet/refresh.rs`), `copy_col_attrs` and the view a derived sheet inherits (`src/sheet/builders.rs`) |
| 2 | Which part of a file a sheet shows | the text of `display_name`, read back in `src/sheet/meta.rs`, `src/sheet/commit.rs` and `src/export/source.rs` |
| 3 | Which file kinds hold parts | `open_with`, `list_parts`, `is_index` (`src/reader.rs`), `src/reader/s3.rs`, `is_container` (`src/app/replay.rs`) |
| 4 | What class of sheet an `Origin` is | `close` (`src/sheet/stack.rs`), `dispatch_logged` (`src/app/cmdlog.rs`), `editable` (`src/sheet/edit.rs`) |
| 5 | Which suffixes mean a tar file or a VisiData log | `src/reader.rs`, `src/reader/codec.rs`, `src/sheet/save.rs`, `src/vdlog.rs`, `src/app/cmdlog.rs` |
| 6 | Which column names are reserved | `src/sheet/order.rs`, `src/sheet/lookup.rs`, `src/sheet/mod.rs`, `src/plugins/api.rs` |
| 7 | The column names of a lookup table, `__k` and `__v` | `src/sheet/lookup.rs`, `src/sheet/step.rs`, `src/export.rs`, `src/session.rs` |
| 8 | A column has one display format | every function that sets one, by hand |
| 9 | A sheet has no file format | `SourceKind::Csv` as a placeholder, plus guards |

The copies already differ:

* `rename_col` does not move `width_set`, `cell_scroll` or `cell_pan`. A renamed
  column loses the width that the user set.
* `copy_col_attrs` does not copy `precision`. A copied column loses its decimals.
* The refresh does not remove a filter on a column that no longer exists. The
  next query may fail.
* `:commit` on a SQLite member of a zip may read the member name as a table name.

## Goals

* A new column attribute, file kind with parts, or `Origin` does not compile
  until someone answers each question above.
* No code reads a fact back from display text.
* Phases 1 and 2 keep commands, messages, session files and exported scripts
  the same.

## Non-goals

* No merge of the undo comparison (`src/sheet/undo.rs`) with the session
  comparison (`src/session.rs`). They compare different fields on purpose.
* No merge of the read formats with the save formats. The two sets differ.
* No change to the interceptors in `App::route`. Their order matters.

## Design

### Phase 1: closed lists

**File kinds with parts.**

```rust
/// How a file of a kind shows the things it holds.
pub enum Parts {
    /// The file is one table.
    None,
    /// Xlsx, Sqlite: a list opens only for more than one part.
    Listed,
    /// Duckdb, Html, Zip, Dir, Postgres: the sheet is the list.
    Index,
}
impl SourceKind { pub fn parts(self) -> Parts; }
```

`is_index`, the guard in `open_with`, the S3 check and `is_container` use it.
`detect` never returns `Dir` or `Postgres`, so the guard accepts the same kinds.

**Classes of `Origin`.** `Origin` gains `reopens()`, `about_vdrs()` and
`editable()` in `src/sheet/origin.rs`. Each one is a `match` with no wildcard.
`Sheet::editable` keeps its messages.

**Suffixes.** `codec::is_tar(ext)` serves `detect` and the save code.
`vdlog::Format::of` serves `detect` and `src/app/cmdlog.rs`. `detect` ignores
case today, so `.VD` must still open.

**Names.** `sheet::check_column_name` replaces the four checks. It refuses only
`ROW_ID`, as today. `LOOKUP_KEY` and `LOOKUP_VALUE` replace the literals, with
a comment that session files hold these names.

### Phase 2: column state and file parts

**Column state.** `View` gains three methods:

```rust
/// Moves the state of column `old` to `new`.
fn rename_column(&mut self, old: &str, new: &str);
/// Drops the state of each column that `has` rejects.
fn retain_columns(&mut self, has: impl Fn(&str) -> bool);
/// Gives `to` the type, aggregators and format of `from`.
fn copy_column(&mut self, from: &str, to: &str);
```

Each one destructures `View` without `..`. A field that a method skips today is
bound as `field: _`, with the reason. `rename_col` keeps its refusals.
`inherit_attrs` builds its view in the same way.

**File parts.** `LoadedSource` gains `part: Option<String>`. Every place that
writes `file:part` into `display_name` sets it, archive members included.
`table_name`, `commit_plan` and the exporter read it. One function returns the
first SQLite table, as an `Option`: the callers have different messages.
`reader::split_part` replaces the four copies of the `file:part` parser.

### Phase 3: fix the differences

One commit for each fix, and a failing test first:

1. A rename moves `width_set`, `cell_scroll` and `cell_pan`.
2. A copy takes `precision`.
3. A refresh drops state, including a filter, for a column that is gone. The
   toast names a dropped filter, because more rows then show.
4. `:commit` refuses a database that came from an archive.

If a test shows that a suspected bug does not occur, drop that fix.

### Phase 4: one format per column

```rust
pub enum ColumnFormat { Precision(u8), Fmtstr(String), Enum(String) }
```

`View::column_formats: HashMap<String, ColumnFormat>` replaces `precision`,
`fmtstrs` and `enums`. The rules stay as the user sees them today:

| Event | Result |
|---|---|
| Set a format | It replaces the old one |
| Change decimals of a column with an enum | Refused, as today |
| Change decimals of a column with a number format | The number format changes, as today |
| Cast to a type that is not a date | Drops a `Fmtstr`; keeps the others, as today |

Session files keep one ex command per format, sorted by column name.

### Not proposed: `SourceKind::Memory` (row 9)

A kind for sheets without a file would remove the placeholder. It would also
touch each check for `Csv`, and the kind may show in sheet lists and in Lua.
No known bug comes from the placeholder. Do it only when one does.

## Effort and complexity cost

Line counts are estimates from the code sites, tests excluded.

| Phase | Lines changed | Files | Risk | Adds | Removes |
|---|---|---|---|---|---|
| 1 closed lists | 150 | 14 | very low | 1 enum, 6 small functions, 2 constants | 5 kind lists, 3 origin lists, 5 suffix lists, 4 name checks |
| 2 column state and parts | 250 | 10 | low to medium | 3 methods, 1 field, 2 functions | 3 scattered field lists, 3 text parsers, 4 path parsers |
| 3 fixes | 60 | 5 | low | 1 toast, 1 refusal | 4 differences |
| 4 one format | 200 | 9 | medium | 1 enum | 2 `View` fields, the clear-the-others code |

What gets worse:

* A new `Origin` variant needs three more answers. Most answers are "no".
* A new `View` field needs an answer in three methods, even if it has nothing to
  do with columns.
* `part` and `display_name` both hold the part. A loader that sets one and not
  the other makes them disagree. One constructor must set both.
* Phase 4 makes the three formats share a map, so a search for `precision` no
  longer finds all its uses.

The total size of the code stays about the same. The gain is that the compiler
finds the places to edit.

## Order

Phase 1 is independent. Phase 3 needs phase 2. Phase 4 is optional and needs
phase 2. Stop after phase 3 unless a new display format is planned.

## Test plan

* Phase 1: one test per closed list compares it with the old set. Then
  `just test app::golden app::corpus`.
* Phase 2: `Harness` tests for rename, refresh and copy exist or are added
  before the move. Test `:commit` and both exports on a part of a SQLite, a
  DuckDB and an Xlsx file, and on an archive member.
* Phase 3: one `Harness` test per fix, seen to fail first.
* Phase 4: a session round trip for each format, and the table above as tests.
* Each phase ends with `just check-fast`, and `just check` before a merge.
  Phase 1 changes `src/reader/s3.rs`, so it also needs `just test-servers`.

## Open question

* Should `check_column_name` refuse every `__vdrs_` name? A user column with
  such a name can collide with a temporary column. This changes behavior, so
  phase 1 leaves it out.
