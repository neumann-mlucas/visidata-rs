# S-112: Agent socket, second pass

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-28
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

S-95 and S-111 gave vdrs a socket with `help`, `state`, `rows`, `subscribe` and
`exec`. This spec lists what a review of commit `8424730` found, and proposes the
fixes in four steps. Each step ships as its own commit. The model stays the
Neovim API: general methods, not methods for one kind of client.
[prompts](../subsystems/prompts.md) describes the current behavior.

## The Problem

### Bugs

| | Bug | Evidence |
|---|---|---|
| B1 | A client closes its connection while its `exec` waits. The command still runs. `prompts.md` says that it does not. | Reproduced with the real binary: `hide c` of a closed client ran after the job before it. |
| B2 | The user starts `$EDITOR` while the job of an `exec` runs. The client gets a success before the job ends. | Reproduced: the answer came after 0.3 s, and `busy` still had `dedupe`. |
| B3 | Two failures set `App::toast` and do not call `App::fail`, so `exec` answers a success. | Read in the code, not reproduced: `json_decode_as` and `add_incr_col_with` in `src/app/actions/cols.rs`. |

The cause of B1 is `converse` in `src/remote/socket.rs`. It does not read the
socket while a request runs. The test `exec_of_a_client_that_left_does_not_run`
drops the reply channel itself, so it does not cover the socket.

The cause of B2 is `App::exec_ended`. It ends a command if a program is about to
take the terminal, because vdrs answers nothing after that. The answer does not
say that jobs still run.

### Gaps against Neovim

| | Neovim | vdrs now |
|---|---|---|
| G1 | A client sends requests at any time. An answer has the id of its request. | One request at a time on a connection. A client cannot read `state` while its `exec` runs. |
| G2 | `nvim_input` types keys, also while Neovim waits for input. | Only the user can answer a prompt that `exec` opened, or cancel a job. |
| G3 | Most calls name a buffer. | `exec` acts on the active sheet. The user can change it after the client read `state`. |
| G4 | Each buffer can be described. | `state` has details of the active sheet only. |
| G5 | `nvim_exec2` takes several lines. | `exec` takes one line. A second line gives a misleading error: `usage: :sort [+\|-]<col>`. |
| G6 | `rpcnotify` sends an event from a key or a script to clients. | A client hears only state changes. The user cannot bind a key that calls the agent. |
| G7 | A test compares the API with the one of the last release. | Nothing checks that `API_LEVEL` grows. |
| G8 | `--remote-send` takes plain text. | `--remote exec` needs JSON inside shell quotes. |

One gap is not about Neovim. G9: `statuses` in `state` has no number, so a client
cannot tell a repeated message from an old one.

## Proposal

### Step 1: correct answers (B1, B2, B3, G1)

**Requests run at the same time.** `converse` always reads the socket. It sends
each request to `App` in the order of arrival, and writes each answer when it is
ready.

* `help`, `state`, `subscribe` and `input` answer at once, as the `api-fast`
  functions of Neovim. `rows` answers when its job ends. `exec` keeps its queue.
* Answers can come in another order than the requests, so a client matches them
  by `id`.
* A connection has at most 16 requests without an answer. At the limit, vdrs
  stops reading until one ends. It still sees a closed connection.
* Notifications no longer wait for a request.

**A closed connection drops its requests.** If the client closes the connection,
`converse` drops the reply channels. `pump_execs` already skips a command whose
channel is closed. A command that runs goes on.

* A client that closes only its sending side (`nc -N`) still gets the answers to
  its open requests. vdrs then closes the connection.
* On Linux, `epoll` tells the two apart: a full close sets `EPOLLHUP`, a half
  close sets only `EPOLLRDHUP`. In tokio this is `Ready::is_write_closed`. This
  is not verified on macOS. If macOS cannot tell them apart, both cases drop the
  commands that wait.

**`exec` says what still runs.** The answer gets the key `busy`, with the job
names as in `state`. It is empty when the command is complete. If it is not
empty, the command ran, and its result is not there yet. The client must not send
the command again. This covers a user who starts `$EDITOR` and a user who quits.

* Error -32005 (another program has the terminal), -32006 (a prompt waits) and
  -32004 (vdrs quit) always mean that the command did not run. The docs say so,
  and tests hold it.

**Failures use `App::fail`.** The two places of B3 change. A search that finds
nothing stays a message in `output`, because the command did what it could.

### Step 2: act on the right sheet (G3, G4, G5, G9)

* `exec` gets `sheet`, an id from `state`. If that sheet is not active when the
  command starts, the answer is error -32008 with the name of the active sheet,
  and the command does not run. Without `sheet`, `exec` works as now.
* The answer of `exec` gets `sheet`, the id of the active sheet after the
  command. A client then reads the result of `:freq` with
  `rows {"sheet": <id>}` and no `state` in between.
* `state` gets `sheet`. The answer then also has a key `sheet`, with the shape of
  `active`. `active` stays the active sheet.
* `exec` refuses a `command` with a line break: error -32602, `one command per
  request`. A client sends several requests instead. They run in order (step 1),
  and each has its own answer. If one must depend on the one before it, the client
  waits for that answer.
* Each entry of `statuses` gets `n`, a number that grows by one with each
  message and never repeats.

### Step 3: `input` (G2, G8)

`input {"keys": "y"}` types keys, as `nvim_input`. It needs `--allow-exec`.

* The key text is the one of `:normal` (`normal_keys` in
  `src/app/actions/vim.rs`): `<CR>` and `<C-c>` name a key, and any other
  character is itself.
* The keys go to `App::on_key` in one batch, so they do what the same keys of the
  user do. They change `.` repeat and go into a macro that the user records.
* It answers at once with `{"mode": "…"}`, the mode after the keys. It does not
  wait for jobs. To wait, the client sends `exec`, or subscribes to `busy`.
* It does not queue behind `exec`. `<C-c>` can cancel the job of an `exec` that
  runs, and `y` can answer its question.
* A bad key name is error -32602, and no key is typed.
* `help` tells the client to prefer `exec`: keys depend on the user's bindings
  and on the mode.

`input` removes a limit that exists now: a client can answer the question that
`:addcol-shell` or an overwrite asks. The Security section of `prompts.md` and the
guide must say so. `--allow-exec` was no sandbox before.

**Plain text on the command line.** If a method has exactly one required
parameter of type text, `--remote` takes its value without JSON:

```sh
vdrs --remote exec 'sort amount'
vdrs --remote input '<C-c>'
```

An argument that starts with `{` is JSON. No ex command and no key text for
`input` needs to start with `{`, and JSON still works for one that does. The
client process reads `METHODS`, so it needs no request to know the parameter.

### Step 4: events from Lua (G6)

`vd.rpcnotify(name, data)` sends an event to clients, as `rpcnotify(0, …)`. It
replaces the removed `:ask` with something general:

```lua
vd.bind("ga", function() vd.rpcnotify("review", { sheet = vd.sheet().name }) end)
```

* A client asks for events by name: `subscribe {"events": ["review"]}`. `events`
  works with `only` and `count`. With `events` and without `only`, the client
  gets no `changed`.
* The notification is
  `{"method": "event", "params": {"name": "review", "data": {"sheet": "s.csv"}}}`.
* `data` is a value that JSON can hold. A function or a table that contains
  itself is a Lua error.
* `vd.rpcnotify` returns the number of clients that listen, so a binding can tell
  the user that nobody does. Without `--listen` that is 0.
* States can be merged, but events cannot. A connection holds 64 events. If a
  slow client passes that, vdrs drops the oldest ones and sends
  `{"method": "event", "params": {"missed": <n>}}` before the next one.

### API level (G7)

`tests/api/level-<n>.json` holds the `methods` part of `help` at the last release.
A test compares it with `METHODS`:

* Nothing changed: `API_LEVEL` is `<n>`.
* Something was added: `API_LEVEL` is `<n> + 1`.
* Something was removed, or changed its type or its limits: `API_COMPATIBLE` is
  also `<n> + 1`.

The release steps write the new file. Release v0.2.1 has no socket, so level 1 is
still open. Steps 1 to 4 change level 1 freely if they ship before the next
release.

## Not included

* **`exec_lua`.** The Lua data API is not there yet (S-16). A client can call a
  command that the user defined with `vd.command`. Trigger: S-16 ships.
* **Typed cells in `rows`.** The screen text is enough for the clients so far. A
  client that needs values can export with `:save`. Trigger: a client that parses
  the text.
* **`exec` on a sheet that is not active.** Jobs, prompts and messages belong to
  the active sheet. A command on another one would act where the user does not
  look.
* **`subscribe` to another sheet, and states faster than every 100 ms.** They stay
  in the Open list of `prompts.md`.
* **Hidden columns.** `rows` refuses them, but a client with `--allow-exec` can
  show them first. `prompts.md` gets one line about it.
* **TCP, Windows pipes, MCP.** Not planned, as before.

## Verification

| Step | Test |
|---|---|
| 1 | `socket.rs`: a client closes while its request waits, and the reply channel closes. A half-closed client gets its answer. Two requests answer out of order. The 17th request waits. |
| 1 | `tests/remote.rs`: the B1 case with the real binary. |
| 1 | `scenario/remote.rs`: the B2 case answers with `busy: ["…"]`. Each of -32004, -32005 and -32006 leaves the sheet as it was. A failed `:addcol-incr` or JSON decode is an error, if a test can cause one. |
| 2 | `exec` with the id of another sheet runs nothing. `:freq` answers with the id of the new sheet. A line break is refused. The same message twice has two numbers. |
| 3 | `exec` opens a question, and `input` answers it. `<C-c>` ends a running `exec`. Without `--allow-exec`, `input` gets -32007. `--remote exec 'sort a'` equals the JSON form. |
| 4 | A bound key sends an event to a client that asked for it, and to no other. 65 events without a reader give `missed`. |
| API | The level test fails if a method changes and the level does not. |

Each step ends with `just check-fast`, and updates `prompts.md` (step 4: also
`lua.md`) and the guide in the same commit.

## Open Questions

1. Is step 4 wanted now? `lua.md` says that new Lua events need a real caller.
   Steps 1 to 3 do not depend on it.
2. Does `input` need its own switch, or is `--allow-exec` enough? The spec takes
   `--allow-exec`, because `exec` can already start programs through
   `:set clipboard_copy_cmd`.
