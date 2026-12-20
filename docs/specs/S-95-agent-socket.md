# S-95: Agent socket

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-18
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec adds a local socket to a running vdrs, on the Neovim `--listen`
model. A client program connects to the socket. It reads the app state,
reads rows and runs ex commands. The user asks an agent a question with
`:ask`.

## Terms

* **Client:** a program that connects to the socket. Usually the
  `vdrs --remote` command (§6).
* **Agent:** a coding agent, such as Claude Code, that runs the client.
* **Request:** one JSON-RPC call from a client.
* **Agent run:** the work that one `exec` request starts, from its dispatch
  to its reply. `App::agent_run` holds its state.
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
* The user sees each agent command. The user's keys wait during a run and
  play after it. They never answer a prompt that the user did not see.
* The user sends an ask from inside vdrs. An agent that waits gets it.
* An agent with a shell needs no library: one CLI flag covers every method.
* An agent learns the commands, their effects and the options from vdrs
  itself, with no doc outside the binary.

## Existing parts

* `Action::ExCommand(String)` (`src/action.rs`) holds raw ex text.
  `App::run_ex` (`src/app/input.rs`) parses it at dispatch, including ranges
  and Lua `vd.command`s.
* `vd.exec` and `vd.on` hooks push `ExCommand` steps on `macro_queue`
  (`src/app/hooks.rs`). They do not dispatch them.
* `App::run` (`src/app.rs`) is one `biased` `tokio::select!` loop. A new
  channel is one more arm.
* `App::pump_macro` plays queued steps only while `App::idle` holds. It
  pauses on a prompt. On a failed step it clears the whole `macro_queue`.
* `App::fail` sets `App::failed` when a replay runs or `macro_queue` is not
  empty. It also calls `App::note_status`.
* Many error paths set `App::toast` directly and do not call `fail`, for
  example `no column:` and `bad regex:` in `App::dispatch`.
* `App::toast` has about 230 direct writes in 19 files.
* `App::note_status` appends to `App::statuses`. It runs from `fail`, and
  once per frame from the draw code for a new toast. A toast that a second
  toast replaces before the next draw is never noted.
* `App::dispatch_sequence` sets `last_action` (the `.` repeat) and records
  into an active macro recording, unless `App::replaying` is set.
* `Sheet::id` (`SheetId`, a `u32`) is unique per sheet. Sheet names are not
  unique.
* The guide's reference tables come from code (S-80): `exline::SIGNATURES`
  for ex commands, `Action::NAMED` and `keymap::default_keys` for keys,
  `options::OPTIONS` for options. `keymap::menu_path` gives VisiData's menu
  path (S-37 P0d).
* `Plugins::command_names` and `Plugins::command_help` list the Lua
  `vd.command`s with their usage and help.
* The user guide (`docs/index.html`) is not in the binary. Only tests read it
  with `include_str!`. It is published at
  <https://neumann-mlucas.github.io/visidata-rs/>.
* `release.yml` builds a Windows target (`x86_64-pc-windows-msvc`).

## Design

### 1. Listener

* The socket code compiles only under `cfg(unix)`. On other platforms,
  `--listen` and `--remote` exit with code 2 and `unix only`.
* `vdrs --listen=<path> <files>` opens a Unix socket at `<path>`.
* `vdrs --listen <files>` uses `$XDG_RUNTIME_DIR/vdrs/<pid>.sock`. If
  `XDG_RUNTIME_DIR` is unset, vdrs exits with an error that asks for
  `--listen=<path>`.
* The path is always `--listen=<path>`, never `--listen <path>`. A separate
  argument after `--listen` is a file to open. `cli::walk` gets the entry
  `("--listen", false)` and reads the value after `=`.
* Without `--listen`, vdrs opens no socket.
* At start, vdrs shows `listening on <path>` in the status bar.
* vdrs creates the `vdrs/` directory with mode 0700 and the socket with mode
  0600.
* A Unix socket path has a platform limit: 107 bytes on Linux, 103 on macOS.
  If the path is longer, vdrs exits with an error that names the limit.

Stale sockets:

* If the socket file exists at start, vdrs tries to connect for 200 ms.
* If no process answers, vdrs replaces the file. This also covers a file
  left by a vdrs that was killed with `SIGKILL`.
* If a process answers, vdrs exits with an error.
* vdrs removes the socket file when it exits normally.

### 2. Peer check and child processes

* For each connection, vdrs reads the peer uid with tokio
  `UnixStream::peer_cred`. vdrs closes the connection if the peer uid is
  not `libc::geteuid()`.
* `libc` becomes a direct dependency. It is in `Cargo.lock` already.
* vdrs passes `VDRS_SOCKET=<path>` to each child process with
  `Command::env`. The child processes are `$EDITOR` and the program runner
  (`src/app/term.rs`), the clipboard commands (`src/clipboard.rs`) and the
  DuckDB CLI (`src/duckdb.rs`).
* Lua `os.execute` and `io.popen` children do not get `VDRS_SOCKET`.
* vdrs never calls `std::env::set_var`. It is `unsafe` in edition 2024 while
  other threads run.
* While `$EDITOR` or another foreground program runs, or while vdrs is
  suspended with `Ctrl-Z`, the `select!` loop waits. Requests wait with it.

### 3. Protocol

* JSON-RPC 2.0. Each message is one line of UTF-8 JSON, ended by `\n`.
* A line holds at most 1 MiB. vdrs closes the connection on a longer line.
* The reply echoes the request `id`. A request without `id` (a
  notification) and a batch array get `-32600`.
* Each connection is a tokio task. The task reads a line and sends
  `(Request, oneshot::Sender<Reply>)` on an mpsc channel to `App::run`.
* `App::run` handles the request in a new `select!` arm, placed before the
  `tick` arm. Only `App` touches app state, so the design needs no lock.
* The arm keeps reading the channel while an agent run, a `rows` load or a
  `wait_ask` waits. Those requests keep their reply sender in `App` until
  they finish.
* vdrs handles one request at a time per connection.
* If a client disconnects while its request runs, the request still runs to
  its end. vdrs drops the reply.
* When the user quits, vdrs replies to each open request with `-32004`.
  vdrs waits up to 200 ms for the connection tasks to write these replies
  before it exits.

A request and its reply, one line each:

```json
{"jsonrpc": "2.0", "id": 1, "method": "exec", "params": {"cmd": "sort -count"}}
{"jsonrpc": "2.0", "id": 1, "result": {"statuses": ["sorted"], "sheet": 4}}
```

An error reply:

```json
{"jsonrpc": "2.0", "id": 2, "error": {"code": -32001, "message": "run failed",
 "data": {"statuses": ["no column: cuont"], "sheet": 4}}}
```

Errors use the JSON-RPC `error` object. vdrs uses these codes:

| Code | Name | When |
|---|---|---|
| -32700 | parse error | the line is not JSON |
| -32600 | invalid request | not a JSON-RPC request, a notification or a batch |
| -32601 | method not found | the method is not in §4 |
| -32602 | invalid params | a param is missing, has the wrong type or is out of range |
| -32000 | busy | the user is busy (§4 `exec`), a run lasts, or a client waits |
| -32001 | run failed | a step called `App::fail` (`reason: failed`), or `Esc` cancelled the run (`reason: cancelled`) |
| -32002 | unknown sheet | no sheet has the given `sheet` id |
| -32003 | timeout | the request did not finish within `timeout_ms` |
| -32004 | quit | vdrs quit while the request ran |

* `data` of `-32001` and `-32003` holds `statuses` and `sheet`, as the
  `exec` result does.
* `data.reason` of `-32000` names the cause: `prompt`, `run`, `waiter` or
  `copy`. An open ex line and a half-typed key chord count as `prompt`.
* The connection stays open after each error.

`timeout_ms` is a param of `rows`, `exec` and `wait_ask`. It must be a
positive integer. A zero, negative or non-integer value gets `-32602`.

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
 "errors": [{"code": -32000, "name": "busy"}],
 "commands": [{"names": ["sort"], "usage": ":sort [+|-]<col>",
               "help": "sort by a column; ...", "args": ["column"],
               "effects": ["undoable"]}],
 "actions": [{"name": "freq-col", "keys": ["F"], "help": "...",
              "menu": "Data > Frequency table", "effects": ["new_sheet"]}],
 "options": [{"name": "keymap", "kind": "choice", "default": "vd",
              "live": false, "help": "..."}],
 "lua_commands": [{"name": "dedupe", "usage": "...", "help": "..."}]}
```

The values in the example are placeholders, not real output.

* `primer` is a short fixed text in the binary. It states the workflow
  (`state`, then `exec`, then read `statuses`), the row cap and the risks
  in Risks and Mitigations.
* `commands` comes from `exline::SIGNATURES`: names and aliases, usage,
  help text, argument kinds and `effects`.
* `actions` comes from `Action::NAMED` and the live keymap: longname, keys,
  help text, menu path and `effects`.
* `options` comes from `options::OPTIONS`.
* `lua_commands` comes from `Plugins::command_names` and
  `Plugins::command_help`. Lua commands have no `effects`.
* `guide` is the URL of the published guide. `help` does not return the
  guide text.

`effects` is a hand-written list of `Effect` values. `Signature` gets an
`effects: &'static [Effect]` field. `Action::NAMED` stays a
`(&str, Action)` list, because about 10 call sites read it. A new
`Action::effects(name) -> &'static [Effect]` gives the list for a longname.
The values are:

| Effect | Meaning |
|---|---|
| `changes_data` | changes cell values, rows or columns of a sheet |
| `undoable` | `U` reverts it |
| `new_sheet` | pushes a sheet |
| `writes_files` | writes or overwrites a file |
| `runs_program` | starts a child process |

* The list is curated, not derived from `src/action/kind.rs`. Those methods
  answer other questions: `affects_data` means "re-materialize the window",
  and `undoable` is false for actions that checkpoint themselves.
* A unit test parses each signature with a sample argument. It checks the
  curated list against the parsed actions. For a parse that gives several
  actions, the test merges their effects. The test knows the few actions
  that checkpoint themselves (rename, `:derive`, `:setcol`).

#### `state`

No params. vdrs replies at once, also while an agent run lasts. The reply
shows the state at that moment.

```json
{"sheets": [{"id": 1, "name": "sales", "rows": 120000},
            {"id": 4, "name": "sales_region_freq", "rows": 12}],
 "active": {"id": 4, "name": "sales_region_freq", "rows": 12,
            "cursor": {"row": 3, "col": 1},
            "columns": [{"name": "region", "dtype": "str", "hidden": false},
                        {"name": "count", "dtype": "u32", "hidden": false}],
            "selected": 0, "sort": [{"column": "count", "desc": true}]},
 "busy": [],
 "running": null,
 "statuses": ["12 groups"]}
```

* `sheets` is the stack, the top sheet last.
* `rows` is `null` while vdrs counts the rows.
* `cursor` is 1-based, as the status bar shows it. `col` counts visible
  columns only.
* `dtype` is the Polars dtype as the columns sheet (`C`) shows it.
* `selected` is a count of selected rows.
* `sort` lists the sort keys in order, from the sheet's sort state. It is
  empty if the sheet is not sorted.
* `busy` lists the labels of running jobs, from `App::busy`.
* `running` is the `cmd` of the current agent run, or `null`.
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
* An unknown or hidden name in `columns` gets `-32602`.
* An `offset` at or past `total` gives an empty `rows`.
* `rows` never moves the user's view. Each sheet has one loaded window
  (`view.window_offset`, `window_rows`), so `rows` does not use it.
* vdrs starts a read-only job on the sheet's view plan, sliced to `offset`
  and `limit`. This works for any sheet in the stack.
* vdrs replies when the job ends, or with `-32003` at `timeout_ms`.
* `total` is `null` while vdrs counts the rows.

#### `exec`

Params: `cmd` (ex text, without the `:`), `timeout_ms` (default 30000).

```json
{"statuses": ["sorted"], "sheet": 4}
```

Start:

* vdrs refuses the request with `-32000` if the user is busy (`reason:
  prompt`): a prompt, a confirm or the ex line is open
  (`App::input`, `App::confirm`), or a key chord is half typed.
* vdrs refuses it with `-32000` (`reason: copy`) while a copy job runs
  (`App::copy_wait` is set).
* vdrs refuses it with `-32000` (`reason: run`) if `App::agent_run` is set,
  queued or running.
* If `macro_queue` holds steps, vdrs sets `App::agent_run` to an
  `AgentRun` in state `Queued`. It does not hold keys yet. When the queue
  is empty, vdrs runs the busy checks above again. If one fails, the run
  ends with that `-32000`. At `timeout_ms` a queued run ends with `-32003`.
* When the run starts, `AgentRun` changes to state `Running`. It records
  the `cmd`, the job ids in `App::busy` (the **start jobs**), the deadline
  and the reply sender. `macro_queue` is empty at this point.
* vdrs shows `agent: <cmd>` in the status bar.
* vdrs dispatches one `Action::ExCommand(cmd)` with `App::replaying` set.
  So the run does not change `.` repeat and is not recorded into a macro.

During the run:

* Every step that enters `macro_queue` belongs to the run. This covers Lua
  `vd.exec`, `@` macros, `:source` and `vd.on` hooks that the run fires.
  `pump_macro` plays them as it does today.
* `pump_macro` saves `App::replaying` and restores it after each step, so a
  nested pump does not clear the run's flag.
* `App::set_toast` and `App::fail` are the only places that write
  `App::toast`. While a run lasts, both also append to
  `AgentRun::statuses`.
* `App::fail` sets `AgentRun::failed`. vdrs then clears `macro_queue`,
  which holds only the run's steps.
* vdrs holds each key, mouse event and paste in `AgentRun::held_input`.
  `Esc` is not held: it cancels the run. The status bar shows
  `agent running; Esc cancels`.

End:

* `App::agent_tick(now)` checks the end and the deadline. `App::run` calls
  it after each `select!` arm. `driver::pump_until` calls it too, and wakes
  at the earliest deadline instead of after 120 s.
* The run succeeds when all of these hold:
  * `macro_queue` is empty and `App::copy_wait` is `None`;
  * the active sheet is loaded and does not count rows;
  * the other pane (`split.other`) is loaded;
  * every job in `App::busy` is a start job.
* On success, vdrs replies with `statuses` and `sheet`. `sheet` is the id of
  the active sheet after the run.
* If `AgentRun::failed` is set, vdrs replies with `-32001`.
* `Esc` cancels the run. vdrs clears `macro_queue` and aborts the jobs that
  are not start jobs, with a new `App::cancel_jobs_except(start)`.
  `Action::CancelJobs` aborts every job on the sheet, so the run does not
  use it. vdrs replies with `-32001` and `data.reason: "cancelled"`.
* At the deadline, vdrs cancels the run as `Esc` does and replies with
  `-32003`.
* If a step opens a prompt or a confirm, vdrs replies at once with a
  result: `{"pending": "prompt", "text": "<prompt text>", "statuses": [...],
  "sheet": 4}`. Steps still in `macro_queue` stay there. `pump_macro` plays
  them after the user answers, as for any macro. The agent calls `state`
  later to see the outcome.
* `App::agent_run` becomes `None` at every reply. A later `fail` acts as it
  does without a run.
* After the reply, vdrs plays the held input in order. After a
  `pending: prompt` reply, vdrs drops the held input instead and shows
  `<n> keys dropped`. Held input must never answer a prompt that the user
  did not see.

Toast writes:

* The code has about 230 direct `self.toast =` writes in 19 files. P2
  replaces each one with `App::set_toast` (information) or `App::fail`
  (error). The errors already call `App::fail` or `App::report`
  (2026-12-20); the information writes are left.
* Error paths outside `dispatch` and `run_ex` also change. Examples are
  `src/app/actions/nav.rs`, `edit.rs`, `cols.rs`, `view.rs`,
  `src/app/hooks.rs` and the job results in `src/app/jobs.rs`.
* A clippy `disallowed` rule is not possible for a field write. A unit test
  greps `src/` and fails on a `self.toast =` outside `set_toast` and
  `fail`.
* Side effect: more errors call `fail`, so a user macro stops on more
  errors than today. VisiData also stops a replay on an error.
* A test runs a list of bad commands: an unknown column in `:sort`, a bad
  regex in `|` and `:derive` with a bad expression.
  It expects `-32001` for each one.

#### `wait_ask`

Params: `timeout_ms` (default none: wait without end).

```json
{"id": 7, "text": "why are 12 rows null in price?"}
```

* Only one client can wait at a time. A second `wait_ask` gets `-32000`
  with `data.reason: "waiter"`.
* If the current waiter's connection is closed
  (`oneshot::Sender::is_closed`), a new `wait_ask` replaces it. A dead
  waiter never holds the slot.
* `id` is a counter that starts at 1 for each vdrs process.
* If the ask queue holds an ask, vdrs replies at once with the oldest ask.
* Else vdrs keeps the request open until the user types `:ask`.
* vdrs removes the ask from the queue when it hands the ask to the reply
  sender.
* If the oneshot send fails because the connection closed, vdrs shows
  `ask not delivered`. The user types the ask again. A write that fails
  after the send is not detected.
* At `timeout_ms`, vdrs replies with `-32003`. The queue does not change.
* The ask queue holds at most 20 asks. If it is full, `:ask` fails with
  `ask queue full`.
* The ask queue does not survive exit.

### 5. `:ask`

* `:ask <text>` adds an ask to the ask queue.
* Without `--listen`, or on a platform without Unix sockets, `:ask` fails
  with `no socket; start vdrs with --listen`. Nothing is queued.
* If a client waits and its connection is open, vdrs shows
  `asked: <text>`. Else it shows `no client waiting; ask kept`.
* `ask` is not a VisiData longname. A check of `$VDRS_VISIDATA`
  `addCommand` and `bindkey` finds no command named `ask`.
* `:ask` gets no default key.
* The Rust handler is `App::queue_ask`, because `App::ask` already exists
  (`src/app/actions/ui.rs`).

`:ask` follows the CLAUDE.md "Adding a command" steps:

1. A line in `docs/tasks.md` (this spec adds it).
2. An `Action::Ask(String)` variant and a `to_ex` arm.
3. A case in `to_ex_round_trips_through_the_ex_parser`.
4. A one-line arm in `App::route`.
5. An `exline::command` arm and a `SIGNATURES` entry, with `effects`.
6. A `Harness` test in `src/app/scenario/remote.rs`.
7. Guide prose, and the generated ex row from `UPDATE_GOLDEN=1`.
8. A `tests/vd_replay.rs` check. `:ask` has no VisiData longname, so
   `MIN_PASS` stays.
9. `just check-fast`.

### 6. CLI client

The vdrs binary is also the client, as `nvim --server` is.

```sh
vdrs --remote help
vdrs --remote state
vdrs --remote rows '{"offset": 0, "limit": 20}'
vdrs --remote exec '{"cmd": "sort -count"}'
vdrs --remote wait_ask
```

* `--remote` ends the flag walk in `cli::walk`. A new `Walk::remote` field
  gets every later argument: the method first, then the params.
* `FLAGS` only forwards flags to clap. The `Cli` struct (`src/main.rs`)
  gets `listen: Option<Option<PathBuf>>` (`num_args = 0..=1`,
  `require_equals = true`) and `server: Option<PathBuf>`.
* `params` is one JSON object. Without it, vdrs sends `{}`.
* `--server=<path>` goes before `--remote`. It joins `cli::walk` `FLAGS`.
* `main` branches to client mode before it opens files or reads stdin.
* The client prints the `result` as one line of JSON on stdout.

Socket path, in this order:

1. `--server=<path>`.
2. `VDRS_SOCKET`.
3. The only socket under `$XDG_RUNTIME_DIR/vdrs/`. If the directory holds
   several, the client exits with code 2 and lists them.

Exit codes:

* 0: the reply is a `result`.
* 1: the reply is an `error`. The client prints the `error` object on
  stderr.
* 2: no socket path, the connect failed, the method is missing, or the
  params are not one JSON object. The client prints the cause on stderr.

An agent with a shell needs nothing else. An agent can run
`vdrs --remote wait_ask` as a background command and act when it exits.
Claude Code starts a new agent turn when a background command exits. Other
agents may not.

### 7. Code layout and phases

New files:

* `src/remote.rs`: listener, peer check, JSON-RPC types, the client.
  `cfg(unix)`.
* `src/app/remote.rs`: `App::on_rpc(req, reply: oneshot::Sender<Reply>)`,
  the method bodies, `AgentRun`, `App::agent_tick`.
* `src/app/scenario/remote.rs`: the Harness tests.
* `tests/remote.rs`: the pty tests.

Changed files:

* `src/main.rs`: client mode, the listener start.
* `src/cli.rs`: `--listen`, `--server`, `--remote` in `FLAGS`.
* `src/app.rs`: `agent_run`, the `select!` arm, the `fail` and toast
  changes, held steps in `pump_macro`.
* The 19 files that write `App::toast`: `App::set_toast` or `App::fail`.
* `src/app/jobs.rs`: `App::cancel_jobs_except`, the read-only `rows` job.
* `src/app/driver.rs`: `pump_until` calls `agent_tick` and wakes at the
  earliest deadline. `Harness::rpc(req) -> oneshot::Receiver<Reply>`.
* `src/action.rs`, `src/action/ex.rs`, `src/action/tests.rs`: `Action::Ask`,
  the `Effect` enum and `Action::effects`.
* `src/exline.rs`, `src/exline/signatures.rs`: `:ask` and `effects` on
  `Signature`.
* `src/app/term.rs`, `src/clipboard.rs`, `src/duckdb.rs`:
  `Command::env("VDRS_SOCKET", …)`.
* `Cargo.toml`: the tokio features `net` and `io-util`, and `libc`.
  `serde_json` is a direct dependency already. The JSON types use
  `serde_json::Value`, so no `serde` derive is needed.
* Docs: the guide gets a section on the socket and a row for `:ask`. The
  owning subsystem doc is [prompts](../subsystems/prompts.md), which holds
  the CLI options.

Phases, each its own commit:

1. P1: listener, peer check, protocol, `help` with `effects`, `state`,
   `rows`, the client.
   Verify: the pty tests read `help` and `state` from a running vdrs, and
   `cargo check --target x86_64-pc-windows-msvc` passes.
2. P2: error toasts through `App::fail`, then `exec` with `AgentRun`.
   Verify: the Harness tests for `exec` pass.
3. P3: `:ask` and `wait_ask`.
   Verify: the pty test gets an ask from a background
   `vdrs --remote wait_ask`.

## Risks and Mitigations

* **Shell and file writes.** `exec` can run any ex command. Some commands
  save over files or start programs.
  * Mitigation: the socket has mode 0600, and vdrs checks the peer uid.
  * A client has the same rights as the user. The guide states this risk
    next to `--listen`.
* **Prompt injection.** Cell text that `rows` returns reaches the agent. A
  crafted file can tell the agent to run a destructive `exec`.
  * Mitigation: the guide warns about it, and `help` shows `writes_files`
    and `runs_program`.
  * A `--listen-readonly` mode is an Open Question.
* **Children inherit the socket.** Each child process gets `VDRS_SOCKET`.
  Mitigation: the children are the user's own programs, under the same uid.
* **The user's keys wait.** Keys wait while a run lasts. Mitigation: `Esc`
  cancels, and the held keys play after the run.
* **Two starts on one path.** Two vdrs that start on one path at the same
  time can both pass the stale check. The second bind fails, and that vdrs
  exits with an error. No `flock` in v1.

## Non-Goals

* An MCP server. A later spec can add `vdrs mcp` as a bridge to the socket.
* TCP, remote hosts and Windows named pipes.
* A Lua API for the socket.
* Raw Polars values or Arrow transfer in `rows`.
* A `keys` method. Every action has an ex form or a longname.
* Agent replies shown in vdrs (`say`). A later spec can add them.
* A command log in `state`. No sheet keeps one in ex form today.
* Several `wait_ask` clients with delivery acks.

## Verification Plan

Unit tests:

* JSON-RPC parse and encode, each error code, the 1 MiB line cap.
* The path-length check.
* `Signature::effects` and `Action::effects` against the parsed actions.
* No `self.toast =` outside `App::set_toast` and `App::fail`.

Harness tests call `Harness::rpc`, which calls `App::on_rpc`, because
`Harness` drives `driver::pump` and not the `select!` loop. One test per case:

* `exec` that sorts, then `state` shows the sort.
* `exec` while a prompt is open gets `-32000`. A second `exec` during a run
  gets `-32000`.
* `exec` of each bad command in the list gets `-32001`.
* `exec` while `macro_queue` holds a hook step waits in state `Queued`,
  then runs after the step.
* A `vd.on` hook that the run fires belongs to the run: the reply waits for
  it, and its failure gives `-32001`.
* `exec` of a Lua `vd.command` that calls `vd.exec` replies after the
  queued steps run.
* `exec` that opens a confirm gets `pending: prompt`. A key pressed during
  the run is dropped, not sent to the confirm.
* Keys pressed during a run play after it.
* `Esc` cancels the run, and a user job started before the run keeps
  running.
* `exec` past `timeout_ms` gets `-32003`.
* `rows` past the loaded window waits for its job, and the user's view does
  not move. `limit` caps at 1000.
  An unknown column gets `-32602`. An unknown sheet gets `-32002`.
* `:ask` with no waiting client keeps the ask. `wait_ask` then gets it.
* A second `wait_ask` gets `-32000`. A `wait_ask` after the first client
  closed replaces it. A full ask queue refuses `:ask`.
* `:ask` without `--listen` fails with the hint.
* A Lua `vd.command` appears in `help`.
* Quit with an open `wait_ask` gives `-32004`.

pty tests (`tests/remote.rs`) start `vdrs --listen=<tmp>/s.sock`. They are
the only tests of the `select!` arm:

* Each `vdrs --remote` method, and the client exit codes 0, 1 and 2.
* A stale socket file is replaced. A live socket makes the second vdrs exit.
* `XDG_RUNTIME_DIR` unset with a bare `--listen` gives the error.
* `--remote` finds the only socket in a temporary `XDG_RUNTIME_DIR`.
* A peer with another uid cannot be made in a test. A unit test covers the
  uid compare instead.

Tests set a temporary `XDG_RUNTIME_DIR`. They never use the user's runtime
directory.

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
* Cons: MCP over stdio starts vdrs as the agent's child. That vdrs is not
  the one that the user runs, so it still needs a socket to reach it.
* Reason for rejection: the socket comes first either way. MCP becomes a
  bridge on top of it (Non-Goals).

## Open Questions

* Should one `exec` take one undo checkpoint, so one `U` undoes one
  request? `App::dispatch` takes a checkpoint per undoable action today.
* Should `--listen-readonly` allow only `help`, `state`, `rows` and
  `wait_ask`, for files from untrusted sources?
* Should a flag run vdrs with no terminal, on the `driver.rs` loop, for an
  agent alone? `--headless` already prints the head of a file, so it needs
  another name. `driver.rs` compiles only under a `cfg` gate.
