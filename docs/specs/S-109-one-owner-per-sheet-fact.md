# S-109: One owner for each fact about a sheet

* **Author:** neumann-mlucas
* **Status:** Phases 1–3 shipped (`docs/subsystems/core.md`, S-109); phase 4 proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

Phases 1 to 3 gave each rule about a sheet, a column or a file format one owner.
Phase 4 remains: a column has one display format, but `View` holds three lists
(`precision`, `fmtstrs`, `enums`). Every function that sets a format clears the
other two by hand.

## Goals

* The type of the state makes two formats on one column impossible.
* Commands, messages, session files and exported scripts stay the same.

## Non-goals

* No merge of the undo comparison (`src/sheet/undo.rs`) with the session
  comparison (`src/session.rs`). They compare different fields on purpose.
* No merge of the read formats with the save formats. The two sets differ.
* No change to the interceptors in `App::route`. Their order matters.

## Design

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

### Not proposed: `SourceKind::Memory`

A kind for sheets without a file would remove the placeholder. It would also
touch each check for `Csv`, and the kind may show in sheet lists and in Lua.
No known bug comes from the placeholder. Do it only when one does.

## Effort and complexity cost

An estimate from the code sites, tests excluded: 200 lines in 9 files, medium
risk. It adds one enum. It removes two `View` fields and the code that clears
the other formats.

The three formats then share a map, so a search for `precision` no longer finds
all its uses. Do this only when a new display format is planned.

## Test plan

A session round trip for each format, and the table above as tests. Then
`just check`.

## Open question

* Should `check_column_name` refuse every `__vdrs_` name? A user column with
  such a name can collide with a temporary column. This changes behavior, so
  phase 1 left it out.
