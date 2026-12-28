# S-95: Agent socket: `exec`

Status: approved. Scope: post-alpha.

## Problem

A client of the agent socket can read the open sheets, but it cannot run a
command. Neovim's clients can (`nvim_command`, `nvim_exec2`). The first design
(`git show 1275613:docs/specs/S-95-agent-socket.md`) was made for one use, an
agent that works beside a user. This spec replaces it with a general method.

## What changed from the first design

| First design | Now | Reason |
|---|---|---|
| `:ask`, `wait_ask` | removed | `subscribe` covers "wait for the user"; the rest is agent workflow |
| vdrs holds the user's keys during a run | removed | keys act as they do beside any background job |
| `Esc` cancels a run, `agent: <cmd>` status | removed | the existing job cancel works; the command log shows the command |
| effect labels in `help` | removed | Neovim has none, and no code would read them |
| `timeout_ms` | removed | a timeout cannot undo a command that started |
| 230 toast writes change to `set_toast` | removed | errors already go through `App::fail` |
| `pending: "prompt"` | `mode`, in `exec` and `state` | as `nvim_get_mode`; a client can subscribe to it |

## Design

- `exec {"command": "sort amount"}` runs one ex line, with or without `:`.
- It answers when the command and its background jobs ended, so the next
  `state` or `rows` sees the result:
  `{"output": "<messages, one per line>", "mode": "normal"}`.
- If the command shows an error, the answer is error -32000 with that text.
- Commands run one at a time. A command waits until the app is idle, as a macro
  step does.
- If a prompt or a question is open, the answer is error -32006, and the
  command does not run.
- If the command opens a prompt or a question, `exec` answers at once. `mode`
  is then `input` or `confirm`, and only the user can answer it.
- `state` gets the same `mode`: `normal`, `visual`, `plot`, `input`, `confirm`.
- The command does not change `.` repeat and is not part of a macro that the
  user records. The command log has it, and `U` reverts it.
- A shell command asks the user first, as in a replayed file.

Permission: `exec` needs `vdrs --listen --allow-exec`. Without the flag it
answers error -32007. Neovim has no such flag, but in vdrs the socket was read
only first, and cells come from files that the user may not trust.

## Not included

- `input` (keys, as `nvim_input`) and Lua (`nvim_exec_lua`): add on request.

## Verify

- Harness tests: result, order, errors, prompts, permission, undo.
- A pty test: `--remote exec` with and without the flag, and `exec` of `quit`.
