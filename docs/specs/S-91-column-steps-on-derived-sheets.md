# S-91: Column steps on derived sheets

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-15
* **Scope:** W-07

--------------------------------------------------------------------------------

## Overview

W-07 of the daily-driver corpus (S-82) melts the Treasury file, then adds
two columns to the melted sheet: `:derive` and `:addcol-agg`. `:export`
refuses the result: `export: "<name>" was edited; :save it and export the
file`. This spec lets a derived sheet take an edit that adds or changes a
column for every row without copying its rows, so `:export`, sessions and
refresh keep working.

## The Problem

* `Sheet::make_editable` (S-45 A) runs before every edit on a derived sheet.
  It collects the sheet into memory (`memory_base`), clears the steps, and
  rebuilds with `ROW_ID`. The edits then name rows by id.
* `:export` refuses a sheet with `memory_base`, because the copy has no
  script. Sessions do the same. Refresh drops the edits.
* Most column edits name no rows. `:derive chg = …` computes a value from
  each row's own values. It does not need the copy.
* The other parts exist already:
  * `Sheet::apply_step` puts a step on top of the plan when the sheet has no
    row ids.
  * `:export` writes the derivation, then the steps
    (`Sheet::step_schemas` reads a derived sheet's steps).
  * `Sheet::adopt` replays the steps after a refresh.

## Goals

1. On a derived sheet, a row-free edit (list below) adds a step on top of
   the derived plan. It does not copy the rows.
2. `:export`, `:mksession` and refresh keep such a sheet: the script and the
   session rebuild it, and a refresh replays the steps.
3. W-07 becomes a corpus case.

## Non-Goals

* Exporting an edit that names rows (`e`, `d`, `a`, `gzp`). It still copies
  the rows, and `:export` still refuses the sheet.
* Freq and selected-row sheets. They stay read-only (S-45).

## Design

### Row-free steps

`PlanStep::names_rows` says whether a step names rows by id:

| Names rows | Row-free |
|---|---|
| `SetCol`, `SetExpr`, `SetCells`, `DeleteRows`, `AddRows`, `Replace` with `rids` | `Derive`, `GroupAgg`, `Rename`, `Currency`, `Decimal`, `Json`, `Expand`, `Capture`, `Lookup`, `Replace` on every row |

* An edit checks `Sheet::editable` (unchanged). If its step names rows, it
  calls `make_editable` first, as now. If not, it applies the step on the
  derived plan.
* After the first edit that names rows, the sheet is a copy, as now. Later
  row-free steps go on the copy.
* `U` undoes a row-free step as any step: the snapshot holds the plan and
  the steps.

### What stays the same

* `:export` and sessions refuse a sheet with `memory_base`, with the same
  message.
* A pivot's own columns stay read-only (`check_writable`). A `:derive` that
  reads them is not an edit of them.

## Verification Plan

* A `Harness` test on a melted sheet:
  * `:derive` adds the column, and `memory_base` stays empty.
  * `:export` writes a script.
  * `e` on a cell then copies the rows, and `:export` refuses, as now.
* A `Harness` test: a refresh of the parent replays the row-free steps.
* Golden case `docs-wf-yields` (W-07), with a `corpus` file. Its DuckDB and
  Polars exports print the same table as vdrs, and its session replay
  rebuilds it.
* `just check-fast` exits 0.

## Alternatives Considered

### Alternative A: Export the copy as data

* **Pros**: Every edit becomes exportable.
* **Cons**: The script embeds the whole sheet. It no longer reruns on new
  data, which is the reason to export a script.
* **Reason for Rejection**: It defeats the purpose of `:export`.

### Alternative B: Save, then open the file

* **Pros**: Works today.
* **Cons**: The exported script starts from the saved file, not from the
  source. W-07 would lose the melt.
* **Reason for Rejection**: Not a daily-driver workflow.
