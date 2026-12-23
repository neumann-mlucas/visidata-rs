# S-103: Command log and VisiData replay

**Author:** neumann-mlucas
**Status:** Proposed
**Date:** 2026-12-23
**Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

## 1. Overview

This spec closes §4.6 of the
[parity report](../research/2026-12-22-visidata-parity.md). It has two parts:

1. **Command log:** a sheet that lists the commands of this run. It can be saved
   as an ex script and replayed.
2. **VisiData replay:** vdrs runs a `.vd`, `.vdj` or `.vdx` file. It never writes
   one (decision 16). It stops at a Python expression (decision 18).

## 2. Today

- vdrs keeps no list of the commands that ran. A macro (`m`) records only from
  the moment it starts. A session (`:mksession`) stores the final state, not the steps.
- `tests/vd_replay.rs` replays VisiData's files, but on sheets, without `App`.
  Its translation table can't serve the program as it is.
- `D` opens a diff and `<C-d>` moves a page down. Rule R-e of
  [keys](../subsystems/keys.md) calls both keys free because the command log was
  cut. This spec ends that reason.

VisiData's test corpus shows the size of the replay. Counted on 2026-12-23, by name only:

| Steps in 240 files, without options and cursor lines | Count |
|---|---|
| All | 1510 |
| vdrs knows the command name | 1368 |
| Python, a stop by decision 18 | 80, in 44 files |
| Other names (§6) | 62 |

A known name does not prove the same result. Step 4 of §9 measures that.

## 3. Command log sheet

| Command | Key | Meaning |
|---|---|---|
| `cmdlog-sheet` | `D` | the log of this sheet, with the commands of its parent sheets |
| `cmdlog-sheet-only` | `zD` | the log of this sheet alone |
| `cmdlog-all` | `gD` | the log of every sheet since the start |
| `save-cmdlog <path>` | `<C-d>` | save the whole log as a `.vdrs` ex script |
| `replay-row` | `x` on a log sheet | run the command of the cursor row |
| `replay-all` | `gx` on a log sheet | run every command of the sheet |
| `replay-stop` | `<C-k>` | drop the steps that have not run |

**Keys that move.** Rule R-a gives a VisiData key VisiData's meaning. `:diff`
keeps its command, and `D` keeps it in the vim profile only. Page down stays on `<C-f>`.
In the vim profile, `<C-d>` stays half a page down.

**Columns:** `sheet`, `col`, `row`, `command`, `keys`. VisiData splits the
command into `longname` and `input`. Here `command` is one ex line, because an ex
line holds both. `row` counts from 0, as in VisiData.

**What the log holds:**

- One row per command, after its prompt is answered. A cancelled prompt adds nothing.
- `col` and `row` are the cursor before the command. They stay empty if the command does not read the cursor.
- Cursor moves, searches, scrolls, undo, help, the sidebar, saves of the log and
  jobs control are not logged. VisiData also skips these.
- `:set` is logged. `open` of a file is the first row of its sheet.
- Commands from a macro, a script or a Lua hook are logged as their steps.
- A command that fails at once is not logged. A command whose background job fails later stays.
- A command with no ex form gets a row that starts with `#`. A replay warns about it and goes on.
- `U` removes the command from the log, and redo puts it back.

The log lives in memory until exit. It is a snapshot when it opens; `<C-r>` reads it again.

## 4. Saved log

`save-cmdlog` writes one ex line per command. It adds `:jump-sheet` when the
sheet changes and `:cursor` when a command reads the cursor.
`:source` and `vdrs -S` run the file. The prompt suggests `<sheet>.vdrs`, or a
free name if that file exists.

A path that ends in `.vd`, `.vdj` or `.vdx` fails with `vdrs does not write VisiData logs`.

A session and a saved log differ:

| | Session | Saved log |
|---|---|---|
| Holds | the state of each open sheet | the commands in order |
| Sheets closed before the save | lost | replayed |
| Row edits by position | exact row ids | the cursor row, which can shift if the file changed |

## 5. VisiData replay

| Form | Meaning |
|---|---|
| `vdrs -p FILE` (`--play`) | replay the file in the TUI |
| `vdrs -p -` | read the file from stdin, as `.vdx` with `.vd` and `.vdj` lines allowed |
| `vdrs -b -p FILE -o OUT` | replay without a TUI and save the top sheet |
| `vdrs -p FILE name=value …` | replace `{name}` (`.vd`, `.vdx`) or `${name}` (`.vdj`, stdin) in the file |
| `:source FILE` | replay a `.vd`, `.vdj` or `.vdx` file in this run |
| `:open FILE` | open the file as a log sheet, for `x` and `gx` |

- `-p` conflicts with `-S`. With `-p`, an argument with `=` is a value, not a file.
- A relative path in the file starts at the current directory, as in VisiData.
- Two options, with VisiData's names: `replay_wait` (seconds between steps, `0`)
  and `replay_ignore_errors` (`false`).
- The status bar shows the steps left, as `12 ▶`.

**One step:**

1. Find the sheet by name. Without a name, use the active sheet.
2. Move to the row and the column. A row is a number from 0, or `キ` and the key
   values. A column is a name, or an index among the visible columns.
3. Run the command by its VisiData name. If it opens a prompt, answer it with the step's `input`.
4. Wait until the background work ends, as a script does today.

**A stop.** The first error drops the rest. In batch mode the exit code is 1 and
nothing is saved. The message names the file, the step and the command:

```text
orders.vdj:7: addcol-expr: Python expression `qty*amt.upper()`: vdrs takes SQL; 5 steps not run
```

- A Python command always stops, even if its text is also valid SQL. The two
  languages differ on `/`, `==`, nulls and strings, so a silent run could give
  wrong data.
- `replay_ignore_errors` skips a Python step like any other failed step.
- An unknown command stops with `not in vdrs`.
- An unknown option gives a warning and does not stop. Most set VisiData's display.

**Shell steps.** `addcol-shell` asks before it runs, as in a session (S-99).
Batch mode can't answer, so it stops there.

## 6. Command names

The replay uses `Action::from_name`, then a table for the names that need more than an alias:

| Names | Work |
|---|---|
| `sort-asc-add`, `sort-desc-add`, `key-col-on`, `prev-sheet`, `select-cell`, `dive-row` | alias, or a small action |
| `join-sheets` | its rows are selected on the sheets sheet first |
| `set-option`, `unset-option` | `row` is the name, `input` the value, `sheet` the scope |
| `slide-up`, `slide-down` | wait for slide rows ([tasks](../tasks.md)); stop until then |
| `allow-error`, `assert-cell`, `replay-reset` and the rest of VisiData's test runner | not in vdrs; the tests handle them |

Old files (before VisiData 2) have keystrokes and no command name. A step
without a name stops with an error.

## 7. Non-goals

- **Writing `.vd`, `.vdj` or `.vdx`** (decision 16).
- **Python**, also as a subset (decision 18).
- **VisiData macro files:** macros stay in `macros.lua` (S-19).
- **`--preplay`, `--interactive`, `-O`:** no known use here.
- **`check-version`:** the file's VisiData version does not describe vdrs.
- **A log that survives exit:** the session and `save-cmdlog` cover this.

## 8. Design

- **Recording.** `dispatch_sequence` and `run_ex` already see each resolved
  command, for macros. The log takes it at the same place. The no-wildcard method
  `Action::logged` says if an action is logged and if it reads the cursor, so a new action must choose.
- **Undo.** A log row keeps the undo state that its command made. The sheet shows a
  row if that state is on the path from the root to the current state. So undo,
  redo and `:undotree` need no code in the log. A row whose state left the tree
  (limit 100) counts as done.
- **Log sheet.** A new `Origin::CommandLog`, built as the macros sheet is. The
  same sheet shows a VisiData file, with `longname` and `input` in place of `command`.
- **Files.** `src/vdlog.rs` owns the three formats and gives one list of steps.
  Only it knows their syntax. The parsers move there from `tests/vd_replay.rs`.
- **Replay.** Steps go through `App.macro_queue`, next to ex steps. So waiting,
  stops, hooks and batch mode work as for a script. The step type knows its line in the file.
- **Prompts.** A step answers through the code that the `<CR>` key uses. A
  prompt whose text differs from VisiData's gets a conversion in the table of §6.
- **First sheet.** `App` needs a sheet at the start. `-p` opens the first
  `open-file` before the TUI starts, as `-S` does with `first_root`.

A second design would move `Replay::step` from the test into the program. It
works on sheets, without prompts, jobs or undo. The program would then have two
versions of each command, so this spec rejects it.

## 9. Cost

| Step | Size |
|---|---|
| 1. Log recording, `D` `zD` `gD`, the key moves | M |
| 2. `save-cmdlog`, `x`, `gx`, `<C-k>`, the count in the status bar | S |
| 3. File formats, `:source` and `:open` of a VisiData file, the name table | M |
| 4. The corpus through `App` as a second test, and fixes for what it finds | L |
| 5. `-p`, `name=value`, stdin, batch mode, the two options | S |

Each step is one commit or more and works alone. Step 4 is the uncertain one:
the count of §2 covers names, not results.

## 10. Open questions

1. **Do `D` and `<C-d>` take VisiData's meaning, so diff loses its default key?**
   Recommended: yes. Rule R-a asks for it, and `:diff` stays.
2. **Does `<C-d>` save an ex script, although VisiData saves `.vdj` there?**
   Recommended: yes. It is the same job in the format that vdrs writes.
3. **Does a Python command stop even if its text is valid SQL?** Recommended: yes.
   `qty*amt` would work, but `a/b` and `x == None` would differ without a message.
4. **Does `:source` take VisiData files, instead of a new `:replay` command?**
   Recommended: yes. Both run a script, and the extension tells them apart.
5. **Does an unknown option only warn?** Recommended: yes. An option that changes
   how a file is read could change data, so the warning names it.
6. **Does the sheet-level test driver stay after step 4?** Recommended: keep it
   until the `App` test passes the same files, then delete it.

## 11. Verification plan

- **UI:** a `Harness` test per command, through its key or its ex line.
- **Log round trip:** for each `tests/golden` case, save the log, replay it on a
  fresh `Harness`, and compare the view. The session tests do the same today.
- **Undo:** `U`, redo and a jump in `:undotree` change the log as §3 says.
- **Logged actions:** the property test of `Action` checks that each logged action
  has an ex form, or is on a list of exceptions.
- **Corpus:** each VisiData file runs through `App`. The test compares with the same goldens
  and has its own `MIN_PASS`. Python steps use the `PY_SQL` table, in the test only.
- **Stops:** a Python step, an unknown command, a missing sheet, row and column.
  Each checks the message, the steps left and the exit code of `-b`.
- **Formats:** property tests for the three parsers: no input may panic.
- **Shell:** a replayed `addcol-shell` runs nothing before the answer.
- **Keys:** `D` and `<C-d>` in both profiles.
