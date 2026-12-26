# S-105: Typed joins and aggregators

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-26
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

A join mode and an aggregator are text from the prompt to the exporters. This
spec parses each one once, at the edge, into an enum: `JoinHow` and `Agg`. The
planner and the three exporters then match on the enum. User-visible text,
sessions and exported scripts do not change.

## The Problem

* The join modes are listed in four places: `KEYED_JOINS` and `KEYLESS_JOINS`
  (`src/exline.rs`), `JOIN_MODES` (`src/exline/signatures.rs`) and `HOWS`
  (`src/app/generated.rs`).
* The rule "`append` and `concat` take no keys" is written again as text
  comparisons in `src/sheet/join.rs`, `src/export/derived.rs` and
  `src/app/actions/files.rs`.
* VisiData's name `outer` becomes `left` in three places: twice in
  `src/exline.rs` and once in `src/app/replay.rs`.
* The check for a valid column aggregator is written in four files:
  `src/sheet/columns.rs`, `src/sheet/derive.rs`, `src/sheet/plot.rs` and
  `src/app/actions/sheets.rs`.
* An unknown name can give a wrong result instead of an error. `agg_of` reads
  every unknown name as `stdev`. `sql_agg_of` and `py_agg_of` print an unknown
  name as a function call. Only the earlier checks prevent this.

The compiler finds none of these when a mode or an aggregator is added.

## Goals

* One type owns the names, aliases and properties of each concept.
* A new join mode or aggregator fails to compile until the planner, the Polars
  exporter and the SQL exporter handle it.
* No change to a command, a message, a session file or an exported script.

## Design

### 1. `JoinHow`

It lives in `src/sheet/join.rs`.

```rust
pub enum JoinHow { Inner, Left, Full, Merge, Extend, Diff, Append, Concat }

impl JoinHow {
    pub const ALL: [JoinHow; 8];
    /// The mode `name` means; `outer` is VisiData's name for `Left`.
    pub fn parse(name: &str) -> Option<Self>;
    /// The name `:join` takes and a session writes.
    pub const fn name(self) -> &'static str;
    /// Puts the rows of one sheet below the other's: takes no keys.
    pub fn stacks(self) -> bool;
    /// Shows a column both sides have twice, each named after its sheet.
    pub fn names_both_sides(self) -> bool;
}
```

* `Action::Join`, `Action::JoinAll`, `Action::JoinSheetsCols` and
  `Derivation::Join` hold a `JoinHow`.
* `src/exline.rs` and `src/app/replay.rs` call `parse`. `to_ex` calls `name`.
* `JOIN_MODES`, `HOWS`, `KEYED_JOINS` and `KEYLESS_JOINS` are removed.
  Completion and the tests read `ALL`.
* `join_plan` loses its `unknown join type` error, because the state cannot
  occur.

### 2. `Agg`

It lives in `src/sheet/columns.rs`.

```rust
/// One value for a group of values.
pub enum Agg {
    Count, Distinct, Sum, Mean, Avg, Median, Mode, Min, Max, Stdev,
    Skew, Kurtosis, Outliers,
    /// `p<n>`: n is one of [`PERCENTILES`].
    Percentile(u8),
}
```

* `Agg` has `parse`, `name`, `help`, `needs_numbers` and `zero_on_empty`.
* `Avg` stays apart from `Mean`: the name becomes part of the column name
  (`price_avg`).
* `Percentile` is built only by `parse`, so an unsupported `n` cannot occur.
* `q<n>` is not an `Agg`. A function expands it into a list of percentiles, as
  `quantile_group` does now.
* `agg_of`, `py_agg_of` and `sql_agg_of` take an `Agg` and have no wildcard arm.

### 3. `AddcolAgg`

`:addcol-aggregate` takes more families. The enum replaces `AggFamily` and
holds the parsed values.

```rust
pub enum AddcolAgg {
    Group(Agg),
    Running(Running),               // cumsum cummin cummax cummean
    Rolling { agg: RollAgg, rows: NonZeroUsize },
    Change(Change),                 // delta pct
    Rank,
    Window { before: usize, after: usize },
}
```

* `parse` returns `Result<Self, String>`. It keeps the current messages for an
  aggregator that no window takes and for a window of 0 rows.
* `PlanStep::GroupAgg` holds an `AddcolAgg`.

### 4. Lua aggregators

`vd.register_aggregator` adds names at run time, and only the app holds the
registry. The app looks a name up there first, as it does now, and parses it as
an `Agg` only if Lua does not define it. `Action` therefore keeps the text of an
aggregator. `PlanStep` and the exporters hold the enum.

### 5. Pivot

The pivot has its own list: `sum mean count max min first last`, and its
`count` counts rows, not non-null values. S-87 owns that list. This spec does
not merge it with `Agg`.

### 6. Order of work

1. `JoinHow` — verify: `just check-fast`.
2. `Agg` — verify: `just check-fast`.
3. `AddcolAgg` — verify: `just check-fast`.

Each step is one commit and can ship alone.

Effort: step 1 small to medium (about 10 files), step 2 medium, step 3 medium.

## Risks and Mitigations

* **An error message changes.** The scenario tests compare messages. Step 3 adds
  a test for each `AddcolAgg::parse` error before the change.
* **A session from an earlier version fails to load.** Sessions hold ex
  commands, and `parse` takes every name that `:join` takes now.
* **Export output changes.** The golden and generated tests run the exported
  scripts and compare them with the app.

## Non-Goals

* A new join mode or aggregator.
* One pivot engine (S-87).

## Verification Plan

* `parse(x.name()) == Some(x)` for every value of each enum.
* `to_ex_round_trips_through_the_ex_parser` covers the actions.
* `git diff --stat tests/golden` is empty after each step.
* No `how ==` comparison with text remains in `src/`.

## Alternatives Considered

### Alternative A: Shared constants only

Keep the text and share one list of names and one validity function.

* Pros: small change.
* Cons: the planner and the exporters still need a wildcard arm.
* Reason for rejection: it removes the copies but not the silent wrong result.

### Alternative B: One expression language for Polars, Python and SQL

Describe each plan step in a small internal language, and print it three times.

* Pros: a step is written once.
* Cons: the targets differ in regex dialect, null order, row ids and types. The
  language would need an escape for each difference, and each printer would
  still handle every node.
* Reason for rejection: it adds a fourth representation. The script tests
  already check that the three agree.

### Alternative C: One module for each plan step

Put the Polars, Python and SQL code of `Replace` in one file, and so on.

* Pros: a new step is one file.
* Cons: each exporter's quoting, numbering and statement state spreads over 16
  files.
* Reason for rejection: `PlanStep` matches already make the compiler name every
  place that a new step needs.

## Open Questions

* Does S-87 start first? If so, step 2 follows its aggregator type.
