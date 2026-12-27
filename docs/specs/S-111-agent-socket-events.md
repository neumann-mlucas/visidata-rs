# S-111: Agent socket: child programs, API level, events

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-27
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec extends the agent socket (S-95) in three steps, each on the Neovim
model:

1. Programs that vdrs starts get the address of its socket.
2. `help` describes the methods as data, with an API level.
3. A client subscribes to changes and gets a message for each one.

All methods still only read. `exec` is not part of this spec.

## The Problem

* **Child programs**: `--remote` reads `$VDRS_SOCKET`, but vdrs never sets it.
  If several vdrs listen, a script that one of them starts cannot find its
  parent.
* **API**: `help` describes parameters in one prose string per method. A client
  cannot check whether a method or a parameter exists. The method list is also
  written twice: in `rpc_help` and in the `no method` error.
* **Changes**: a client that wants to follow the user must call `state` again
  and again.

## Existing parts

* `Listener::bind` runs in `main`, before vdrs reads files. `Listener::serve`
  starts one `converse` task per client (`src/remote/socket.rs`).
* `App::run` answers requests after the draw. `App::on_rpc` calls `rpc_state`,
  which builds the whole `state` answer (`src/app/remote.rs`).
* `$EDITOR` and `$BROWSER` run inside `term::outside`. `App::run` waits until
  they exit, and requests wait with it.
* `Sheet::count_gen` grows at each `Sheet::invalidate`.
* The crate forbids `unsafe` code, so vdrs cannot call `std::env::set_var`.

## Design

### 1. `VDRS_SOCKET` for child programs

* `Listener::bind` stores the absolute socket path in a `OnceLock` in
  `src/remote.rs`.
* New function `remote::command(program) -> Command`. It adds `VDRS_SOCKET`
  if this vdrs listens. Without `--listen` it changes nothing, so a child
  inherits the variable of an outer vdrs.
* Each place that starts a program that the user names calls it:
  * `run_in_shell` in `src/app/term.rs` (`$EDITOR`, `$BROWSER`)
  * `run_one` in `src/shell.rs`
  * the copy and paste commands in `src/clipboard.rs`
  * `run_with` in `src/duckdb.rs`
* The `kill` helpers keep `Command::new`.
* Lua `os.execute` and `io.popen` do not get the variable. They start programs
  outside vdrs code.

**No deadlock.** While `$EDITOR` runs, `App` cannot answer. A script in the
editor that calls `vdrs --remote state` would wait for the editor, and the
editor would wait for the script.

* `term::outside` sets a flag before it starts the program, and clears it after.
* While the flag is set, each connection task answers with the new error
  -32005, `another program has the terminal`. This includes requests that wait
  already.
* A program that runs in the background, such as a shell column, gets normal
  answers.

### 2. API level and method table

* One table, `METHODS` in `src/app/remote.rs`, describes each method. `help`,
  the `no method` error and the parameter checks read it.
* `help` without a topic gives:

```json
{"version": "0.2.1",
 "api": {"level": 2, "compatible": 1},
 "methods": {
   "rows": {"since": 1, "text": "cells as the screen shows them, null when empty",
            "params": {"limit": {"type": "integer", "default": 50, "max": 1000,
                                 "since": 1, "text": "rows to read"}}}}}
```

* The other keys of the answer (`guide`, `text`, `commands`, `actions`,
  `options`) do not change.
* `api.level` grows by one in each release that changes the methods.
  `api.compatible` is the oldest level that a client can still be written for.
  Neovim has the same two numbers (`api_level`, `api_compatible`).
* The shipped methods are level 1. This spec adds level 2.
* New methods, parameters and answer keys keep `compatible`. A client must
  ignore keys that it does not know. A removed or changed one raises it.
* `methods.<name>` changes from a string to an object. This is the one
  incompatible change, and it affects only the text of `help`. `compatible`
  stays 1 because level 1 had no number to check.

### 3. `subscribe`

A client sends one request on a connection that it keeps open:

```json
{"jsonrpc": "2.0", "id": 1, "method": "subscribe", "params": {"only": ["selected", "data"]}}
```

* The answer is the full `state`, so no change is lost between a `state` call
  and the subscription.
* After that, vdrs sends a notification for each change:

```json
{"jsonrpc": "2.0", "method": "changed", "params": {"active": {"id": 4, "selected": 12}}}
```

* `params` has the shape of `state`, with only the keys that changed and their
  new values. `active.id` is always there. If another sheet becomes active, the
  notification holds the whole `active` object.
* `state` gets one new key, `active.data`. This number changes when rows or
  cells may have changed: it is `Sheet::count_gen`, which `U` also raises. A
  client reads the cells with `rows`. Notifications never hold cells.

| Parameter | Type | Meaning |
|---|---|---|
| `only` | list of names | the keys of `state` and of `active` to watch; default: all |
| `count` | integer from 1 | close the connection after that many notifications |

* `count` lets an agent wait for the user with one command that ends:
  `vdrs --remote subscribe '{"only": ["selected"], "count": 1}'`.
* `only` limits the changes that cause a notification, and the keys in it. The
  first answer is always the full state. An unknown name is an error.
* A second `subscribe` on a connection replaces the first. To unsubscribe, the
  client closes the connection. vdrs closes it when it quits.

**In `App`:**

* `App` holds a `watch::Sender` of the last state. The `converse` tasks hold
  the receivers. A `watch` keeps only the newest value, so a slow client skips
  states and never fills memory.
* `App` builds the state only if a client is subscribed, after a draw, and at
  most every 100 ms. The 16 ms tick sends the last state of a burst.
* Each task compares the new state with the one it sent last. `App` does not
  know what a client watches.

**In `converse`:**

* The task waits for the next request, the next state and the quit at the same
  time. A notification can stop a half-read line, so the line buffer must
  outlive one wait.
* The task writes whole lines, so a notification never splits an answer.
* Notifications wait while a `rows` request runs on the same connection. They
  then hold everything that changed.

**In the client:** `--remote subscribe` prints the first answer, then the
`params` of each notification, one line each. It exits with code 0 when vdrs
closes the connection.

## Security

* `VDRS_SOCKET` gives no new access. A program of the same user can find the
  socket file already.
* `subscribe` shows what `state` shows. The names of hidden columns and the
  filter text are in both.

## Alternatives

* **Named events** (`cursor_moved`, `sheet_pushed`), as Neovim autocommands:
  each event needs a call at each place that causes it, and a missed place is a
  silent bug. A comparison of two states cannot miss one.
* **A queue of notifications** for each client: a client that stops reading
  fills memory, or loses events. The newest state is all that a client needs.
* **JSON Schema** for parameters: more text for an agent to read. The table
  has the same facts.

## Plan

Each step is one commit, with the guide and `docs/subsystems/prompts.md`.

1. `VDRS_SOCKET` and -32005 — verify:
   * a unit test checks the environment of `remote::command`, with and without
     a socket
   * a test sets the flag and gets -32005 for a new and for a waiting request
   * a pty test sets `$EDITOR` to a script that calls `--remote state`; the
     script ends
2. `METHODS` and `api` — verify:
   * a test calls each method with each parameter of the table, and none is
     unknown
   * a test calls each method with an unknown parameter and gets -32602
3. `subscribe` — verify:
   * `Harness` tests: a cursor move, a selection, an edit, `U`, a filter, a
     sort, a new sheet and `q` each give the right keys
   * `active.data` changes at each edit, at `U`, and when a `:tail` file grows
   * socket tests: a request sent in two halves around a notification gets its
     answer; a client that does not read does not stop vdrs or its quit;
     `count` closes the connection
   * with 1,000 columns and a held `j`, the draws per second with one
     subscriber stay within 5% of those without

## Open questions

* Is `only` with flat names enough, or does a client need events of one sheet
  that is not active? This spec covers the active sheet only.
* Does the 100 ms limit suit a client that mirrors the cursor? Change it if a
  real client needs it.
