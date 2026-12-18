# S-94: Agent socket

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-17
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec adds a local socket to a running vdrs, on the Neovim `--listen`
model. A client program connects to the socket. It reads the app state,
reads rows and runs ex commands. The user sends a request to an agent with
`:ask`.

## Terms

* **Client:** a program that connects to the socket. Usually the
  `vdrs --remote` command (§5).
* **Agent:** a coding agent, such as Claude Code, that runs the client.
* **Request:** one JSON-RPC call from a client.
* **Ask:** the text that the user types after `:ask`. Asks wait in the
  **ask queue** until a client takes them.

## The Problem

* A coding agent that helps with a data task cannot see what the user sees.
  The user copies cell values, column names and row counts by hand.
* The agent cannot act on the open sheets. It writes a command for the user
  to type, or it writes a separate Polars script.
* The user cannot hand a question to the agent from inside vdrs. The user
  switches to the agent's terminal and describes the sheet again.
* Neovim solves the same problem with `--listen`, `$NVIM` and
  `nvim --server <addr> --remote-expr`.

## Goals

* An agent reads the active sheet, the sheet stack and a window of rows.
* An agent runs ex commands. The commands take the same path as typed
  commands, so undo, hooks and redraw behave the same.
* The user sees each agent command, and the user's typing always wins.
* The user sends an ask from inside vdrs. An agent that waits gets it.
* An agent with a shell needs no library: one CLI flag covers every method.
* An agent learns the commands, their effects and the options from vdrs
  itself, with no doc outside the binary.

## Existing parts

* `Action::ExCommand(String)` (`src/action.rs`) holds raw ex text.
  `App::run_ex` parses it at dispatch, including ranges and Lua
  `vd.command`s. `vd.exec` uses the same action (`src/app/hooks.rs`).
* `App::run` (`src/app.rs`) is one `tokio::select!` loop. A new channel is
  one more arm.
* `App::pump_macro` plays queued steps only while `App::idle` holds. It
  pauses on a prompt. On a failed step it clears the whole `macro_queue`.
* `App::settled` says that no background work is left. It compiles only
  under `cfg(any(test, feature = "bench"))`.
* `App::note_status` appends each status message to `App::statuses`.
  `App::toast` keeps only the last one.
* `Sheet::id` (`SheetId`) is unique per sheet. Sheet names are not unique.
* The guide's reference tables come from code (S-80): `exline::SIGNATURES`
  for ex commands, `keymap::default_keys` for keys, `options::OPTIONS` for
  options. `keymap::menu_path` gives VisiData's menu path (S-37 P0d).
* `Action::affects_data`, `Action::undoable` and `Action::edits_rows`
  (`src/action/kind.rs`) describe the effect of an action.
* `plugins::CommandSpec` holds the help, usage and arguments of each Lua
  `vd.command`.
* The user guide (`docs/index.html`) is not in the binary. Only tests read it
  with `include_str!`. It is published at
  <https://neumann-mlucas.github.io/visidata-rs/>.
* `plugins::SheetCtx` describes the active sheet for Lua: name, cursor,
  column names and the current value. It has no dtypes, sort or filter.

## Design

### 1. Listener

* `vdrs --listen=<path> <files>` opens a Unix socket at `<path>`.
* `vdrs --listen <files>` uses `$XDG_RUNTIME_DIR/vdrs/<pid>.sock`. If
  `XDG_RUNTIME_DIR` is unset, vdrs exits with an error that asks for
  `--listen=<path>`.
* The path is always `--listen=<path>`, never `--listen <path>`. A separate
  argument after `--listen` is a file to open.
* Without `--listen`, vdrs opens no socket.
* vdrs creates the `vdrs/` directory with mode 0700 and the socket with mode
  0600.
* A Unix socket path has a platform limit: 107 bytes on Linux, 103 on macOS.
  If the path is longer, vdrs exits with an error that names the limit.
* If the socket file exists at start, vdrs connects to it. If no process
  answers, vdrs replaces the file. If a process answers, vdrs exits with an
  error.
* vdrs removes the socket file when it exits.
* vdrs opens no TCP port.

### 2. Peer check and child processes

* For each connection, vdrs reads the peer uid with tokio
  `UnixStream::peer_cred`. vdrs closes the connection if the peer uid
  differs from the owner of the socket file.
* vdrs passes `VDRS_SOCKET=<path>` to each child process with
  `Command::env`. The child processes are `$EDITOR` and the program runner
  (`src/app/term.rs`), the clipboard commands (`src/clipboard.rs`) and the
  DuckDB CLI (`src/duckdb.rs`).
* vdrs never calls `std::env::set_var`. It is `unsafe` in edition 2024 while
  other threads run.
* While `$EDITOR` or another foreground program runs, the `select!` loop
  waits. Requests wait with it.

### 3. Protocol

* JSON-RPC 2.0. Each message is one line of UTF-8 JSON, ended by `\n`.
* Each connection is a tokio task. The task reads a line and sends
  `(Request, oneshot::Sender<Reply>)` on an mpsc channel to `App::run`.
* `App::run` handles the request in a new `select!` arm. Only `App` touches
  app state, so the design needs no lock.
* vdrs handles one request at a time per connection. Requests from several
  connections queue in the channel in arrival order.
* If a client disconnects while its request runs, the request still runs to
  its end. vdrs drops the reply.
* When the user quits, vdrs replies to each open request with error
  `-32004 quit`.

Errors use the JSON-RPC `error` object. vdrs uses these codes:

| Code | Name | When |
|---|---|---|
| -32700 | parse error | the line is not JSON |
| -32600 | invalid request | the JSON is not a JSON-RPC request |
| -32601 | method not found | the method is not in §4 |
| -32602 | invalid params | a param is missing or has the wrong type |
| -32000 | user busy | a prompt or the ex line is open, or a macro plays |
| -32001 | command failed | an ex command failed; `data.status` has the error text |
| -32002 | unknown sheet | no sheet has the given `sheet` id |
| -32003 | timeout | the request did not finish within `timeout_ms` |
| -32004 | quit | vdrs quit while the request ran |

The connection stays open after each error.

### 4. Methods

v1 has five methods: `help`, `state`, `rows`, `exec` and `wait_ask`.

#### `help`

No params. vdrs replies at once. vdrs builds the result at each call, so it
includes the user's own Lua commands and key bindings.

```json
{"version": "0.9.0",
 "guide": "https://neumann-mlucas.github.io/visidata-rs/",
 "primer": "Call state first. Run one ex command per exec ...",
 "methods": [{"name": "exec", "params": {"cmd": "string", "timeout_ms": "int"}}],
 "errors": [{"code": -32000, "name": "user busy"}],
 "commands": [{"names": ["sort"], "usage": ":sort [+|-]<col>",
               "text": "sort by a column; ...", "args": ["column"],
               "effects": {"data": false, "undoable": true, "edits_rows": false}}],
 "actions": [{"name": "freq-col", "keys": ["F"], "text": "...",
              "menu": "Data > Frequency table",
              "effects": {"data": false, "undoable": false, "edits_rows": false}}],
 "options": [{"name": "keymap", "kind": "choice", "default": "vd",
              "live": false, "help": "..."}],
 "lua_commands": [{"name": "dedupe", "usage": "...", "help": "..."}]}
```

* `primer` is a short fixed text in the binary: the workflow (`state`, then
  `exec`, then read `statuses`), the row cap and the risks in Risks and
  Mitigations. It tells an agent what to do before its first call.
* `commands` comes from `exline::SIGNATURES`: names and aliases, usage,
  description and argument kinds.
* `actions` comes from `Action::NAMED` and the live keymap: longname, keys,
  description and menu path.
* `options` comes from `options::OPTIONS`.
* `lua_commands` comes from `plugins::CommandSpec`. Lua commands have no
  `effects`.
* `guide` is the URL of the published guide. `help` does not return the
  guide text.
* The values in the example are placeholders, not real output.

`effects`:

* For an entry in `Action::NAMED`, `effects` comes from the `Action`
  methods in `src/action/kind.rs`.
* An ex command with arguments becomes an `Action` only at parse time. This
  spec adds an `effects` field to `Signature`.
* A unit test parses each signature with a sample argument. It checks that
  the `effects` field matches the parsed `Action`.

#### `state`

No params. vdrs replies at once. Example result:

```json
{"sheets": [{"id": 1, "name": "sales", "rows": 120000},
            {"id": 4, "name": "sales_region_freq", "rows": 12}],
 "active": {"id": 4, "name": "sales_region_freq", "rows": 12,
            "cursor": {"row": 3, "col": 1},
            "columns": [{"name": "region", "dtype": "str", "hidden": false},
                        {"name": "count", "dtype": "u32", "hidden": false}],
            "selected": 0, "sort": [{"column": "count", "desc": true}]},
 "busy": [],
 "statuses": ["12 groups"]}
```

* `sheets` is the stack, the top sheet last.
* `rows` is `null` while vdrs counts the rows.
* `cursor` is 1-based, as the status bar shows it.
* `selected` is a count of selected rows.
* `sort` lists the sort keys in order. It is empty if the sheet is not
  sorted.
* `busy` lists the labels of running jobs.
* `statuses` holds the last 10 entries of `App::statuses`, oldest first.

#### `rows`

Params: `sheet` (id, default the active sheet), `offset` (0-based, default
0), `limit` (default 50), `columns` (array of names, default the visible
columns), `timeout_ms` (default 30000).

```json
{"columns": ["region", "count"],
 "rows": [["north", "48210"], ["south", "31877"]],
 "offset": 0, "total": 12}
```

* vdrs caps `limit` at 1000 rows.
* Values are the display strings that the grid shows, not raw values. A null
  cell is JSON `null`.
* If the rows are outside the loaded window, vdrs loads them first. It
  replies when the load ends, or with error `-32003` at `timeout_ms`.
* `total` is `null` while vdrs counts the rows.

#### `exec`

Params: `cmd` (ex text, without the `:`), `timeout_ms` (default 30000).

```json
{"statuses": ["sorted by count desc"], "sheet": 4}
```

* vdrs refuses the request with `-32000` if a prompt or the ex line is open,
  or if `macro_queue` is not empty.
* vdrs dispatches one `Action::ExCommand(cmd)`, as `vd.exec` does. vdrs
  marks the dispatch as an agent run, so that `App::fail` stops only this
  request.
* While the run lasts, vdrs holds each key the user presses. The status bar
  shows `agent running; Esc cancels`. `Esc` cancels the run and the pending
  jobs. vdrs then replies with `-32001` and `data.status: "cancelled"`.
* vdrs replies when the active sheet is idle, as `App::settled` checks.
  This spec removes the `cfg` gate from `settled`.
* If a step opens a prompt or a confirm, vdrs replies at once with
  `{"pending": "prompt", "text": "<prompt text>"}`. The user answers the
  prompt. The run ends there.
* If a step fails, vdrs replies with `-32001`. `data.status` has the error
  text.
* The result `statuses` holds every status message that the run added,
  oldest first. `sheet` is the id of the active sheet after the run.
* vdrs shows `agent: <cmd>` in the status bar when the run starts.
* After the run, vdrs plays the held keys in order.
* `vd.on` hooks that the run fires push to `macro_queue` as before. They
  play after the run ends and are not part of the reply.

#### `wait_ask`

Params: `timeout_ms` (default none: wait without end).

```json
{"id": 7, "text": "why are 12 rows null in price?"}
```

* `id` is a counter that starts at 1 for each vdrs process.
* If the ask queue holds an ask, vdrs replies at once with the oldest ask.
* Else vdrs keeps the request open until the user types `:ask`.
* Several clients can wait. vdrs gives each ask to the client that waited
  longest.
* vdrs removes the ask from the queue only after the reply write succeeds.
  If the write fails, the ask goes back to the front of the queue.
* The ask queue holds at most 20 asks. If it is full, `:ask` fails with
  `ask queue full`.
* The ask queue does not survive exit.

### 5. `:ask`

* `:ask <text>` adds an ask to the ask queue.
* If a client waits, vdrs shows `asked: <text>`. Else it shows
  `no client waiting; ask kept`.
* `ask` is not a VisiData longname. A check of `$VDRS_VISIDATA`
  `addCommand` and `bindkey` finds no command named `ask`.
* `:ask` gets no default key.
* The Rust handler takes another name, because `App::ask` already exists
  (`src/app/actions/ui.rs`). This spec uses `App::queue_ask`.
* `:ask` follows the CLAUDE.md "Adding a command" steps: an `Action::Ask`
  variant, a `to_ex` arm, an `exline::command` arm, a `SIGNATURES` entry, a
  scenario test and a `vd_replay` translation note.

### 6. CLI client

The vdrs binary is also the client, as `nvim --server` is.

```sh
vdrs --remote state
vdrs --remote rows '{"offset": 0, "limit": 20}'
vdrs --remote exec '{"cmd": "sort -count"}'
vdrs --remote wait_ask
```

* `vdrs --remote <method> [params]` sends one request and prints the
  `result` as one line of JSON.
* `params` is a JSON object. Without it, vdrs sends `{}`.
* The client reads the socket path from `--server=<path>`, else from
  `VDRS_SOCKET`. If neither is set, the client exits with code 2.
* If the reply is an error, the client prints the `error` object to stderr
  and exits with code 1.
* `vdrs --remote` and `vdrs --server` go into `cli::walk` `FLAGS`. `main`
  branches to client mode before it opens files or reads stdin.

An agent with a shell needs nothing else. An agent can run
`vdrs --remote wait_ask` as a background command and act when it exits.
Claude Code starts a new agent turn when a background command exits.

### 7. Code layout and phases

* `src/remote.rs`: listener, peer check, JSON-RPC types, the client.
* `src/app/remote.rs`: `App::on_rpc`, the method bodies, the agent run.
* `Cargo.toml`: add the tokio features `net` and `io-util`. `serde_json` is
  a direct dependency already.
* Docs: the guide gets a section on the socket and a row for `:ask`. The
  owning subsystem doc is [prompts](../subsystems/prompts.md), which holds
  the CLI options.

Phases, each its own commit:

1. P1: listener, peer check, protocol, `help`, `state` and `rows`, the
   client flag. Verify: the pty test reads `help` and `state` from a running
   vdrs.
2. P2: `exec` with the agent run, held keys and `Esc`. Verify: the Harness
   tests for `exec` pass.
3. P3: `:ask` and `wait_ask`. Verify: the pty test gets an ask from a
   background `vdrs --remote wait_ask`.

## Risks and Mitigations

* **Shell and file writes.** `exec` can run any ex command, including
  commands that save over files or start programs. Mitigation: the socket
  is mode 0600 and vdrs checks the peer uid. A client has the same rights
  as the user. The guide states this risk next to `--listen`.
* **Prompt injection.** Cell text that `rows` returns reaches the agent. A
  crafted file can tell the agent to run a destructive `exec`. Mitigation:
  the guide warns about it. A `--listen-readonly` mode is an Open Question.
* **Children inherit the socket.** Each child process gets `VDRS_SOCKET`.
  Mitigation: the children are the user's own programs, under the same uid.
* **The user loses keys.** Keys wait while a run lasts. Mitigation: `Esc`
  cancels, and the held keys play after the run.

## Non-Goals

* An MCP server. A later spec can add `vdrs mcp` as a bridge to the socket.
* TCP, remote hosts and Windows named pipes.
* A Lua API for the socket.
* Raw Polars values or Arrow transfer in `rows`.
* A `keys` method. Every action has an ex form or a longname.
* Agent replies shown in vdrs (`say`). A later spec can add them.
* A command log in `state`. No sheet keeps one in ex form today.

## Verification Plan

* Unit tests: JSON-RPC parse and encode, each error code, the path-length
  check.
* A unit test checks `Signature.effects` against the parsed `Action` (§4
  `help`).
* A Harness test registers a Lua `vd.command` and finds it in `help`.
* Harness tests call `App::on_rpc` directly, because `Harness` drives
  `driver::pump` and not the `select!` loop. One test per case:
  * `exec` that sorts, then `state` shows the sort.
  * `exec` while a prompt is open gets `-32000`.
  * `exec` with a failing command gets `-32001`. A user macro queued after
    the run still plays.
  * `exec` that opens a confirm gets `pending: prompt`.
  * keys pressed during a run play after it. `Esc` cancels the run.
  * `rows` past the loaded window waits for the load. `limit` caps at 1000.
  * `:ask` with no waiting client keeps the ask. `wait_ask` then gets it.
* A pty integration test starts `vdrs --listen=<tmp>/s.sock`. It runs each
  `vdrs --remote` method and checks the output. It is the only test of the
  `select!` arm.
* Tests set a temporary `XDG_RUNTIME_DIR`. They never use the user's
  runtime directory.

## Alternatives Considered

### Alternative A: Type into the agent's terminal

`:ask` runs `tmux send-keys` into the agent's pane.

* Pros: no ask queue; the ask arrives as a normal prompt.
* Cons: needs tmux, and vdrs must know which pane holds the agent. The agent
  still needs the socket to read state.
* Reason for rejection: it covers only `:ask`, and it depends on the
  terminal setup.

### Alternative B: vdrs starts the agent per ask

`:ask` runs `claude -p <text> --resume <session>` and shows the reply.

* Pros: no long-lived agent.
* Cons: ties vdrs to one agent CLI and its flags. Each ask starts a new
  process.
* Reason for rejection: vdrs must stay agent-neutral.

### Alternative C: msgpack-RPC, as Neovim uses

* Pros: smaller messages.
* Cons: the user and the agent cannot read or write messages with `jq` and
  `socat`.
* Reason for rejection: message size does not matter at the row cap.

### Alternative D: MCP server first

`vdrs mcp` speaks MCP over stdio to the agent.

* Pros: agents list the tools without a guide.
* Cons: MCP over stdio starts vdrs as the agent's child, so it cannot reach
  the vdrs that the user runs. It still needs a socket to that vdrs.
* Reason for rejection: the socket comes first either way. MCP becomes a
  bridge on top of it (Non-Goals).

## Open Questions

* Should one `exec` take one undo checkpoint, so one `U` undoes one
  request? `App::dispatch` takes a checkpoint per undoable action today.
* Should `--listen-readonly` allow only `state`, `rows` and `wait_ask`, for
  files from untrusted sources?
* Should a flag run vdrs with no terminal, on the `driver.rs` loop, for an
  agent alone? `--headless` already prints the head of a file, so it needs
  another name. `driver.rs` compiles only under a `cfg` gate.
