# S-108: Command facts in one place

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

The facts about one command are in up to ten places. This spec reduces them in
two phases. Phase 1 puts every yes/no fact in one exhaustive match. Phase 2
tries one table row for the name, key and help text of a command, on one group
of commands, and stops if the row is not simpler.

## The Problem

`transpose` takes no argument and has one key. It is written in:

| Place | Fact |
|---|---|
| `Action` (`src/action.rs`) | variant |
| `NAMED` (`src/action/ex.rs`) | name |
| `src/action/kind.rs` | repeatable, allowed on a plot |
| `src/action/logged.rs` | logged |
| `default_keys` (`src/keymap.rs`) | key, description |
| `App::route` (`src/app/actions.rs`) | handler |

A command with arguments also needs an arm in `exline::command` and in `to_ex`,
and a row with usage and text in `SIGNATURES` (`src/exline/signatures.rs`).
A VisiData name can need a row in `LONGNAMES` or `NAMES` (`src/app/replay.rs`).

The compiler or a test finds most omissions. It does not find these:
`affects_data`, `undoable`, `edits_rows`, `is_jump` and `is_input_layer` use
`matches!`. A new action that is not listed gets `false`. A new edit command
without undo then compiles and passes the tests that do not check undo.

## Goals

* A new action does not compile until it states every fact.
* The name, key and help text of a command are together, if the prototype shows
  that this is simpler.
* No change to a key, a name, a log or the guide.

## Design

### 1. Phase 1: one match for the facts

```rust
/// What the app asks about an action.
pub struct Facts {
    pub logged: Logged,
    /// `U` can go back to before it.
    pub undo: Undo,
    pub affects_data: bool,
    pub edits_rows: bool,
    pub jump: bool,
    pub repeatable: bool,
    pub on_plot: bool,
    pub input_layer: bool,
}

pub enum Undo {
    /// It changes nothing to undo.
    None,
    /// `dispatch` makes the checkpoint before it.
    Before,
    /// It makes its own checkpoint after it checks its input.
    Own,
}
```

* `Action::facts(&self) -> Facts` is one match without a wildcard.
* Constants name the common sets, for example `MOVE`, `VIEW`, `EDIT` and
  `PROMPT`. An arm lists the actions that share a set, or changes one field:
  `Facts { jump: true, ..MOVE }`.
* The present methods (`undoable`, `is_jump`, ...) stay and read `facts()`, so
  callers do not change.
* `Undo::Own` states a rule that is only in a comment now.

The match groups actions by behavior. If the number of different sets is over
about 25, the constants do not help. In that case the methods stay separate, and
each `matches!` becomes a match without a wildcard.

### 2. Phase 2: prototype of one table

```rust
pub struct Command {
    /// The first is the name a log writes; the others are aliases.
    pub names: &'static [&'static str],
    pub make: Make,
    pub keys: &'static [&'static str],
    pub usage: &'static str,
    pub text: &'static str,
    pub args: &'static [Arg],
}

pub enum Make {
    Plain(Action),
    Args(fn(&str) -> Result<Action, String>),
}
```

* `NAMED`, `LONGNAMES`, `SIGNATURES` and `default_keys` become views of the
  table. Their readers (the guide, hints, completion, the vim profile) do not
  change.
* The prototype moves one guide group, the reshape commands, which has both
  kinds of `make`.

The table does not hold the handler: `App::route` stays a match, because a
handler takes typed fields and the compiler checks that none is missing.
`to_ex` also stays a match, for the same reason.

### 3. The gate

Continue with the other groups only if all of these are true for the prototype:

* A command without arguments needs three places: variant, row, handler.
* The key text and the ex text can share one `text`, or the row shows clearly
  why they differ. Today they are often different on purpose.
* The order of the guide's key list does not need an extra sort field for most
  rows.
* The diff removes more lines than it adds.

If one is false, delete the prototype, record the result here and close phase 2.

### 4. Order of work

1. A test records each fact of each action from the present methods — verify: it
   passes on `master`.
2. `facts()` — verify: the test passes, then remove it.
3. Prototype — verify: the generated guide has no diff.
4. Gate.

Effort: phase 1 medium (359 actions to classify, two files). Phase 2 prototype
medium; the full move is large, 412 names in `NAMED` and about 300 keys.

## Risks and Mitigations

* **A fact changes in the move.** Step 1 compares every action before and after.
  `src/action/props.rs` can build actions with arguments.
* **A 360-arm match is hard to read.** `logged()` has the same form and groups
  its arms by topic with a comment.
* **Two systems during phase 2.** The views join the old lists and the table.
  A test fails if a name is in both.

## Non-Goals

* New commands or keys.
* Commands that Lua registers.
* The handler in the table.

## Verification Plan

* The step 1 test.
* `user_guide_lists_every_action_name`, `user_guide_commands_exist` and
  `to_ex_round_trips_through_the_ex_parser`.
* `UPDATE_GOLDEN=1 just test golden_guide_screens` gives no diff.

## Alternatives Considered

### Alternative A: A derive macro on `Action`

`#[command(name = "transpose", key = "T", undo)]` on each variant.

* Pros: all facts are at the variant.
* Cons: a macro crate to maintain, slower builds, and errors that point at
  generated code. Several names map to one variant with different field values
  (`scroll_top`, `scroll_middle`), which an attribute expresses badly.
* Reason for rejection: more obscure than the present lists.

### Alternative B: One type for each command, with a trait

* Pros: everything about a command is in one file, the handler too.
* Cons: about 360 types. A macro step, a key binding and a session line all hold
  an `Action` that can be compared, cloned and printed. Trait objects lose that.
* Reason for rejection: many shallow modules.

### Alternative C: Phase 1 only

* Pros: it removes the silent failures, which are the real risk.
* Cons: a new command still needs six or more places.
* Reason for rejection: not rejected. This is the result if the gate fails.

## Open Questions

* None.
