# S-107: State groups in App

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

`App` (`src/app.rs`) has 90 fields in one struct. Every method can read and write
each of them. This spec groups the fields that change together into structs that
own their rules. It starts with the requests that need the terminal.

## The Problem

* A rule about several fields has no owner. One example is the pending chord:
  `pending`, `pending_candidates`, `pending_since`, `which_key_page` and
  `which_key_pages` must reset together.
* Five fields and one flag ask the run loop for the terminal: `edit_config`,
  `edit_files`, `sysedit`, `sysedit_rows`, `launch` and `suspend`. The loop has
  six blocks that take one, run it, report the error and mark the screen dirty.
* A pair of fields holds a result and the question it answers: `sel_stats` with
  `sel_stats_asked`, and `footer` with `footer_asked`. Each pair repeats the
  same steps.
* A reader must search the whole crate to know who changes a field.

## Goals

* A group of fields with a common rule has one struct and few methods.
* No behavior change.
* Each group is one commit that can ship alone.

## Design

### 1. Terminal requests

```rust
/// Work that needs the terminal: the run loop leaves the screen, does it,
/// and draws again.
enum TerminalRequest {
    EditConfig(PathBuf),
    EditFile(PathBuf),
    EditCell(SysEdit),
    EditRows(SysEditRows),
    Launch { program: String, arg: String },
    Suspend,
}
```

* `App::terminal_requests: VecDeque<TerminalRequest>` replaces the six fields.
* The run loop has one block. It takes each request in order and calls
  `App::run_terminal_request`.
* A queue, not an `Option`, because `sysopen-row` can ask for several files, and
  because a second request must not replace the first.
* Tests take a request with a helper on `Harness`.

The types of the present fields decide the exact payloads.

### 2. Stats with their question

```rust
/// A result from a job, and the question it answers.
struct Asked<Q, A> { question: Option<Q>, answer: Option<A> }
```

`ask(q) -> bool` says whether `q` is new and a job must start.
`land(q, a)` drops an answer to an old question. The selection stats and the
footer use it. If the two do not fit one type without a special case, this step
is dropped.

### 3. Chord state

`Chord` owns the pending keys, their candidates, the start time, the which-key
pages, the hint chord and the pending count. `clear()` resets all of them.

### 4. Prompt state

`Prompt` owns the input, completion, value list, edit flag, preview, origin and
histories. This group has the most readers after the status group: `input` alone
is used in 22 files.

### 5. Replay state

`Replay` owns the macro queue, the recording, the step position, the replay
options and the failure flag. "Is a step running?" becomes one method.

### 6. Order of work

1. Terminal requests — verify: `just check-fast`.
2. Stats with their question — verify: `just check-fast`.
3. Chord — verify: `just check-fast`, and the monkey test.
4. Decide again. Continue with the prompt and the replay only if the first three
   made the code shorter or a rule clearer.

The status group (`toast`, `statuses`, `errors`) is not in this list. S-95 needs
an owner for `toast` and changes its writers, so S-95 does it.

Effort: step 1 small, steps 2 and 3 small to medium, prompt and replay medium
each. The work is mechanical.

## Risks and Mitigations

* **Conflicts with open branches.** Each step touches many lines. Merge open
  branches first, and ship one group at a time.
* **The borrow checker.** A method on a group cannot call `App::fail`. It returns
  a value or a `Result`, and the caller reports it.
* **Groups that only move names.** `app.prompt.input` is no better than
  `app.input` if everything is still public. A group must own at least one rule
  through a method; if it has none, it is not made.

## Non-Goals

* A split of the event loop or of `App::route`.
* A change to `SheetStack`.
* Fewer methods on `App`.

## Verification Plan

* The existing scenario tests pass with changes to field paths only.
* New test: two terminal requests in one step both run, in order.
* The golden screens do not change.

## Alternatives Considered

### Alternative A: Move all groups in one commit

* Pros: one period of conflicts.
* Cons: a large diff that hides a behavior change.
* Reason for rejection: no safe point to stop.

### Alternative B: Components with messages

Each part of the screen is an object with its own state and event handler.

* Pros: strong separation.
* Cons: most commands read the active sheet, the status and the prompt together.
  They would become messages between components.
* Reason for rejection: more dependencies, and harder to follow.

### Alternative C: Leave it

* Pros: no cost.
* Cons: each new feature adds a field, and the rules stay implicit.
* Reason for rejection: step 1 is small and removes repeated code. Step 4 is the
  point to stop if the rest does not pay.

## Open Questions

* None.
