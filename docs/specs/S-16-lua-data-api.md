# S-16: Lua data API and versioning

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-28
* **Scope:** public alpha

--------------------------------------------------------------------------------

## Overview

S-16 closes the Lua API for the public alpha (S-82). It adds two things:

1. `vd.query(sql, fn)`: a Lua function reads the data of a sheet.
2. An API level, a list of the released functions, and a rule for deprecation.

It cuts the rest of the old S-16 list. The current API is in
[lua](../subsystems/lua.md#lua-api-surface-s-10-s-112).

## The Problem

* **A Lua function sees one cell.** `vd.sheet()` gives the names, the cursor and
  the value under it. A function cannot read a column, a second row or a sum.
  Only a loader, a renderer and an aggregator get other values.
* **A config cannot check the API.** No version number exists. The guide tells
  users to read the error after an update.
* **Nothing notices a break.** No test fails if a release removes a `vd` function.
* **The old list is older than the app.** `:sql`, `vd.exec` and the agent socket
  now do much of what the list was for.

## Goals

1. A `vd.bind` or `vd.command` function reads any rows, columns or aggregates of
   the active sheet.
2. The read runs in the background, so the UI does not freeze.
3. A config or plugin can check which API it has.
4. A test fails if a function of the last release disappears and the API level
   does not say so.

## Non-Goals

| Old item | Why it is cut |
|---|---|
| `vd.frame`, `Frame:column`, `Series` methods | SQL already has each method (`SUM`, `AVG`, `STDDEV`). A second expression language needs its own docs and tests. |
| `vd.pop_sheet()` | `vd.exec("q")` closes the sheet, and asks first if it has unsaved edits. |
| `vd.co(fn)` | Only the read needs to wait, and `vd.query` takes a function for that. |
| Sandbox | Dropped on 2026-12-12: config runs with the user's privileges, as in Neovim. |
| `cargo xtask check-api-versions` | A normal test does the check, as S-112 does for the agent socket. |

These wait for a real caller:

* A method of the agent socket that runs Lua.
* A fold API for Lua aggregators (S-93 §6).
* New events.
* `vd.query` in event handlers.

## Critical User Journeys (CUJs)

### CUJ 1: A command that reads a column

```lua
vd.command("share", function()
  local c = vd.sheet().column
  vd.query('SELECT SUM("' .. c .. '") FROM self', function(r, err)
    if err then return vd.toast(err) end
    vd.toast(c .. " = " .. tostring(r.rows[1][1]))
  end)
end)
```

* **Given**: A sheet of 10M rows, and the cursor on a number column.
* **When**: The user runs `:share`.
* **Then**: The UI stays live while the query runs. Then the toast shows the sum.

### CUJ 2: Change rows in Lua and show them

* **Given**: A function that calls `vd.query("SELECT * FROM self LIMIT 100", fn)`.
* **When**: `fn` changes `r.rows` and calls `vd.push_sheet(r)`.
* **Then**: The rows open as a new sheet. The result has the shape that
  `vd.push_sheet` takes.

### CUJ 3: A plugin that needs a newer vdrs

* **Given**: A shared plugin that uses `vd.query`.
* **When**: The user runs it in a vdrs without that function.
* **Then**: The plugin tests `vd.query == nil`, or compares `vd.api.level`, and
  says what it needs.

## Technical Plan (Architecture)

### 1. `vd.query(sql, fn)`

* `sql` is a query as `:sql` takes it: `self` is the active sheet as its view
  shows it, and `s<id>` is another open sheet.
* It works inside a `vd.bind` or `vd.command` function, and inside `fn`. Elsewhere it
  is an error, as `vd.push_sheet` is.
* It returns nothing. The query is queued with the other output of the callback
  (`LuaOutput`), so a callback never re-enters dispatch.
* `App::run_lua` builds the query with `Sheet::sql_from` and collects it in a
  background job. `<C-c>` cancels it, as any job.
* When the job ends, vdrs calls `fn(result, err)` through the path of
  `Plugins::call`: the same budget (10 s) and the same handling of toasts, sheets
  and commands.
* `result` is `{ name, columns, rows }`. A null is `nil`, and other values go
  through `api::to_lua`.
* If the query fails, `result` is `nil` and `err` is the text of the error.
* If the user cancels it, or a reload replaced the Lua state, `fn` is not called.
* In `fn`, `vd.sheet()` gives the sheet that is active at that time.

**Limit.** A result holds at most 100,000 rows. A larger one gives an error that
says so and names `LIMIT`. vdrs does not cut the result, because a cut result
looks complete. The job asks for one row more than the limit, so it does not
collect the whole table to find out. The number is a guess: phase 1 measures how
long the UI thread takes to build the tables, and lowers it if that takes over
100 ms on a table of 10 columns.

**Order.** `vd.exec` commands of the same callback run after the callback returns.
The query reads the sheet before them. To read what a command made, call
`vd.query` in a second function.

### 2. API level

* `vd.api` is `{ level = 1, compatible = 1 }`, with the rule of the agent socket
  (S-112): `level` grows by one in each release that changes the API. `compatible`
  is the oldest level whose configs still work.
* The two numbers are separate from those of the socket. The two APIs change at
  different times.
* One list in `src/plugins/api.rs` holds each `vd` function: name, `since` level,
  and an optional deprecation (level, and what to use).
* A test compares the list with the keys of the real `vd` table, `vd.bar`
  included. A function without a line fails it.
* `tests/api/released-lua.json` holds the list of the last release. A test fails if
  a function changed and the level did not. It shares the comparison and the
  `UPDATE_GOLDEN=1` step with `the_api_level_grows_when_the_methods_change`.
* The test sees names, not arguments. If an argument changes, the author raises the
  level by hand.

### 3. Deprecation

* A deprecated function works for at least one more release.
* Its first call in a session shows a toast: `vd.<name> is deprecated: use <other>`.
* Removal raises `compatible`.
* No function is deprecated today. Phase 2 writes the list field and the toast only
  if a function needs it. Otherwise it writes the rule in the docs.

### 4. What the level promises

* From the public alpha on, a release that breaks a config says so in
  `compatible` and in the release notes.
* This is not a freeze. S-82 lets a break happen until the beta.
* The names of actions and ex commands inside `vd.bind` and `vd.exec` are outside
  the promise (S-82 Non-Goals).

## Open Questions

1. **Selected rows.** `:sql` has no table for the selection. A function can run `"`
   first and query that sheet. Should `selected` become a table for `:sql` and
   `vd.query` both? Proposal: wait for a caller.
2. **The freeze.** S-82 leaves open whether the Lua freeze moves from the beta to
   the public alpha. Proposal: no. The author is still the only known plugin
   author, so a freeze would fix guesses.
3. **Row shape.** `rows` go by position, as in `vd.push_sheet`. Records
   (`row.price`) read better, but they lose the column order. Proposal: position.

## Alternatives Considered

### Alternative A: `vd.frame` and `Series` methods

* **Pros**: Reads like Lua. No SQL in strings, so no quoting.
* **Cons**: Each method needs a Polars mapping, docs and tests. The list grows with
  each request (filter, group, sort).
* **Reason for Rejection**: vdrs chose SQL as its one expression language
  (direction.md, decision 18).

### Alternative B: `vd.query` waits and returns the rows

* **Pros**: The simplest call. No function argument.
* **Cons**: Lua runs on the UI thread, so a query on a big file freezes the screen.
* **Reason for Rejection**: It breaks the rule that heavy work runs off the UI
  thread (S-82). Coroutines would hide the wait, but a `vd.co` can still be written in Lua on
  top of `vd.query`.

### Alternative C: `vd.rows { columns, offset, limit }`, as the socket's `rows`

* **Pros**: No SQL for the common case. One shape for both APIs.
* **Cons**: It gives no aggregates, so a sum needs every row in Lua.
* **Reason for Rejection**: `SELECT … LIMIT … OFFSET …` does the same.

### Alternative D: One API level for Lua and the socket

* **Pros**: One number.
* **Cons**: A new socket method would raise the level that Lua configs check.
* **Reason for Rejection**: The number would say little about either API.

## Risks and Mitigations

* **SQL built from column names.** A name with a `"` breaks the query. Mitigation:
  the guide shows how to double the quote. Add a helper if configs repeat it.
* **A callback after the user moved on.** The user may have opened another sheet
  when `fn` runs, and `vd.exec` in it then acts there. Mitigation: the guide says to
  compare `vd.sheet().name`.
* **Memory.** The row limit bounds the Lua tables. Wide text cells can still be
  large.
* **Security.** No new privilege: Lua already runs with the user's rights.

## Implementation plan

1. `vd.query`: verify with `Harness` tests in `src/app/scenario/`:
   * a sum
   * a round trip through `vd.push_sheet`
   * a bad query
   * a result over the limit
   * a cancel
   * a reload while the query runs

   Record the time to build the tables, and set the limit from it.
2. `vd.api`, the list and the test: verify that removing a function from the
   list, or a `vd` function without a line, fails the test.
3. Docs: the guide section `#lua` and its alpha note, `docs/subsystems/lua.md`
   ("Versioning" and "Open"). Then delete this file and the line in `docs/tasks.md`.
