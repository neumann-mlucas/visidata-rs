# S-85: One argument grammar for chart and reshape commands

* **Author:** neumann-mlucas
* **Status:** Draft, revised after review
* **Date:** 2026-12-14
* **Scope:** public alpha

--------------------------------------------------------------------------------

## Overview

Six ex commands draw charts or reshape a sheet: `:line`, `:plot`, `:bar`,
`:map`, `:pivot` and `:melt` (also named `:unpivot`). Each one parses its own
arguments, in its own order. This spec gives them one grammar:

* Every argument has a name (`x=date`). A required argument can also be given
  by position. An optional argument is given by name only.
* Positional arguments come first, then named ones.
* A list is one comma-separated argument (`by=store,model`).
* Within these six commands, a name means one thing in every command that
  takes it. `on` is the one exception (see "The vocabulary").

The grammar makes three additions possible:

* grouping by several columns (`by=store,model`);
* a `top=<n>` limit on the number of series in `:line`, `:plot` and `:bar`;
* a `:pivot` with several index columns.

Two related changes get their own specs. Neither is drafted yet:

* S-86 adds live previews for these commands. It depends on S-85.
* S-87 merges `:pivot`, `W` and the Lua pivot into one pivot engine, with
  several value columns and aggregators on `:pivot`.

This spec adds S-85 and S-86 to the public-alpha requirements in S-82
([Alpha finish line](S-82-alpha-finish-line.md)). The reason: both change the
ex text that macros and sessions record, so they land before vdrs has outside
users.

Terms used below:

* `W`: VisiData's pivot key. It pivots the current column by the sheet's key
  columns, so it already takes several index columns.
* `.` and `g.`: VisiData's plot keys. They plot the current column (`.`) or
  every numeric column (`g.`) against the first numeric key column.
* The Lua pivot: `:pivot` with an aggregator that a plugin registers through
  `vd.register_aggregator`.
* A derivation: the recipe that rebuilds a derived sheet from its parent, for
  `:refresh`, sessions and `:export`.

## The Problem

* **Grouping takes one column.** To draw one line per (store, model), the
  user first builds a combined column with `:derive`, or pivots the data.
  `by=` reads a single column name.
* **Arguments are positional and differ per command.** `:line <x> <y…>`
  takes `by=` by name, but `:map <lon> <lat> [group]` takes its group by
  position. `:bar` takes its aggregator by position, after a variable number
  of value columns.
* **`:bar` guesses its aggregator.** If the last value has no matching
  column, `bar_columns_from` reads it as an aggregator. A misspelled column
  name becomes an aggregator, and a column named like an aggregator (`sum`)
  hides that aggregator.
* **`:pivot` takes one index column.** `W` pivots by several key columns, but
  it has other aggregators and other rules for counts, empty cells and hidden
  columns (Alternative I). A `W` sheet also has no ex form, so sessions and
  `:export` cannot write it as `:pivot`. A `:pivot` by two keys needs a
  combined column first.
* **The series limit is fixed.** A chart gives the 6 most frequent group
  values a series each (`TOP_GROUPS`) and merges the rest into `other`. A user
  cannot ask for fewer or more.
* **`:melt` uses a separator.** `:melt a,b -- id` marks the kept columns with
  `--`, a form that no other command uses.

## Goals

1. **One grammar.** Every argument of the six commands has a name. A required
   argument can also be given by position; an optional one is named only.
   Positional arguments come first. Technical Plan, "The parser", lists the
   rules and their error texts.
2. **One vocabulary.** Within the six commands, a name means one thing:
   `by=` is always the group columns, `agg=` is always the one aggregator,
   `top=` is always the series limit, and `index=` is always the columns kept
   as row keys. `on` is the one exception (Technical Plan, "The vocabulary").
3. **Lists.** An argument that holds several columns takes one
   comma-separated list. A list item can contain spaces if the user quotes
   it. A list item cannot contain a comma.
4. **Grouping by several columns.** `:line`, `:plot`, `:bar` and `:map` take
   `by=` with one or more columns. Each distinct combination of values is one
   group.
5. **A series limit.** `:line`, `:plot` and `:bar` take `top=<n>`, a whole
   number from 1 to 50. The `n` most frequent groups get their own series.
   The default stays 6.
6. **A `:pivot` with several index columns.** `index` becomes a list. The
   aggregators, the `count` aggregator, empty cells and hidden columns keep
   today's behaviour.
7. **Shared error rules.** One parser applies one set of grammar rules, with
   one error text per rule. One label helper builds every chart's group
   label, and one function (`group_series`) applies the series limit and the
   `other` and `#2` names for line, plot and bar charts.
8. **Round trip through ex text.** Macros, sessions and `:export` write and
   read the new forms. `Action::to_ex` writes text that the parser reads back
   to the same action. The existing round-trip test and property test cover
   the new arguments.

## Non-Goals

* **Live previews.** S-86 adds them. `:pivot` keeps its existing preview,
  switched to the new parser.
* **One pivot engine.** S-87 merges `:pivot` with `W` and the Lua path, and
  adds several values and aggregators to `:pivot`. `W` does not change here.
* **`top=` on `:map`, and `top=all`.** `:map` keeps its palette cutoff
  (6 colours). `top` stops at 50.
* **Backward compatibility.** vdrs has no outside users before the public
  alpha. The old positional forms are removed. The macros, sessions and
  golden scripts that use them are rewritten in the same change.
* **Other ex commands.** Commands such as `:addcol-agg`, `:join` and `:sort`
  keep their current arguments. `:addcol-agg` uses `by=` for the column it
  aggregates, not for groups. If it adopts this grammar later, that argument
  gets a new name.
* **Keyword arguments for Lua commands.** `vd.command` keeps its current
  argument handling.
* **New chart types or new aggregators.**
* **VisiData key changes.** `.`, `g.`, `W` and `M` keep their meanings. This
  spec changes ex text only.

## Open Questions

None.

## Critical User Journeys (CUJs)

### CUJ 1: One line per (store, model)

The user types `:line date price by=store,model top=10`. The chart draws the
10 most frequent (store, model) pairs, each named `store=A, model=x1`, and
one `other` series.

### CUJ 2: A saved macro uses an old form

A macro recorded before S-85 holds `:bar region amount sum`. Replaying it
stops at that line with `too many arguments: sum (usage: :bar <x> <y,…>
[agg=<agg>] [by=<col,…>] [top=<n>])`. The user edits the macro to
`:bar region amount agg=sum`.

### CUJ 3: A pivot by two keys

The user types `:pivot store,model month amount`. The pivot has one row per
(store, model) pair and one column per month. Both index columns are key
columns and stay editable, as one index column is today. A session saves the
sheet as the same `:pivot` line.

## Technical Plan (Architecture)

The plan has seven parts:

* **The vocabulary**: the parameters of each command.
* **Parameters in the signature**: each command declares its parameters once.
* **The parser**: one function turns ex text into parameter values.
* **Actions and origins**: the variants carry lists.
* **Grouping**: one label expression for every chart.
* **Pivot**: `index` becomes a list.
* **Docs and tests.**

```text
            ex text
               │ split_args_named (token text + "starts with name=")
               ▼
      args::bind(Signature) ── error: ExError::Bind { msg, usage }
               │
               ▼
   Action { by: Vec, top: u32, index: Vec, … }
      │                         │
      │ App::route              │ Action::to_ex ──► macros, sessions
      ▼                         │ (parsed back by the same bind)
  builders: group_label(by) ──► group_series / map_from
            pivot_from(index: &[String])
```

### The vocabulary

| Command | Positional (required) | Named only (optional) | Lists |
|---|---|---|---|
| `:line`, `:plot` | `x`, `y` | `by`, `top` | `y`, `by` |
| `:bar` | `x`, `y` | `agg`, `by`, `top` | `y`, `by` |
| `:map` | `lon`, `lat` | `by` | `by` |
| `:pivot` | `index`, `on`, `values` | `agg` | `index` |
| `:melt`, `:unpivot` | `on` | `index` | `on`, `index` |

* **Names.** `by` is the group columns. `agg` is one aggregator. `top` is the
  series limit. `index` is the columns kept as row keys. `x` is the column
  along the category axis: the x axis of `:line` and `:plot`, and the label
  of each bar in `:bar`. Both are the axis the other values are drawn
  against, so `x` is not a second exception.
* **The `on` exception.** `:pivot` and `:melt` use the names Polars uses for
  `pivot` and `unpivot`. In `:pivot`, `on` is the one column whose values
  become new columns. In `:melt`, `on` is the list of columns to melt.
* **One token per argument.** A list is one token with commas
  (`:line date price,cost`). `:line date price cost` is an error, because the
  third positional has no parameter.
* **Defaults.** `top` defaults to 6. `:pivot`'s `agg` defaults to `sum`.
  `:bar` without `agg` draws one bar per row; with `by=` and no `agg` it sums,
  as today.
* **`top=` needs `by=`.** Without groups there are no series to limit, so
  `top=` without `by=` is an error: `top needs by`.
* **`:melt` without `index=`.** No column is kept as a key, as today. Each
  output row carries the melted row's number.
* **A column in two arguments.** The chart builders reject it, as today
  (`by` holding `x`, for example). `:pivot` allows it, as today: an `index`
  item may also be `on` or `values` (golden case `pivot-index-on-null`).
* **Removed forms.**
  * Value columns separated by spaces (`:plot x y z`, `:bar label a b`)
    become one list (`:plot x y,z`, `:bar label a,b`).
  * `:melt`'s `--` separator becomes `index=`.
  * `:map`'s third positional becomes `by=`.
  * `:bar`'s trailing aggregator becomes `agg=`, and the guess is gone.
  * `:pivot`'s fourth positional becomes `agg=`.
* **Bare forms.** `:bar` and `:melt` with no argument keep their actions
  (`Bars`: the counts of a frequency table, or of the current column; `Melt`:
  melt every non-key column). `:line`, `:plot`, `:map` and `:pivot` with no
  argument return `ExError::Usage`, as today. The parser runs only when there
  is an argument.

### Parameters in the signature

`Signature` (`src/exline/signatures.rs`) keeps `args` and gains one field,
`named: &'static [(&'static str, Arg)]`:

* `args` lists the positional parameters, as today. For the six commands
  every entry in `args` is required. A list parameter has the kind
  `Arg::Columns`. None of the six uses `Arg::Rest` any more.
* `named` lists the optional parameters by name and kind:
  `("by", Columns)`, `("top", Number)`, `("agg", Aggregator)`,
  `("index", Columns)`.
* Every other command has an empty `named`. `Signature::arg(index)` and
  positional completion work as they do today.

A command uses the new parser when its arm calls `args::bind`. The usage line
stays a hand-written string. A unit test checks each signature with a
non-empty `named`: its usage has one `<…>` per entry in `args`, then one
`[name=<…>]` per entry in `named`, in table order. A mismatch fails the test.

### The parser

`split_args_named` in `src/exline.rs` becomes the one tokenizer. For each
token it returns the value with quotes removed, and the parameter name when
the raw token starts with an unquoted name and `=` (letters and `_`, then
`=`). A quote may follow the `=`. `split_args` becomes a wrapper that drops
the names, so the quote rules live in one place. Examples:

* `by=store` is named (`by`).
* `y="eating out",transport` is named (`y`). Its value is
  `eating out,transport`.
* `"by=x"` starts with a quote, so it is positional: the column `by=x`.

`args::bind` in the new `src/exline/args.rs` reads the tokens from left to
right. It checks rules 1 to 6 for each token in order, then rules 7 and 8 at
the end. It stops at the first error:

1. A named token whose name is in `named` binds to that parameter.
2. A named token with any other name is an error that suggests quoting.
3. A positional token after a named token is an error.
4. A positional token binds to the next unbound entry in `args`. If none is
   left, it is an error.
5. A parameter given twice is an error. An empty value is an error.
6. A list value splits on commas, and each item is trimmed. An empty item, or
   an item given twice, is an error.
7. A missing positional parameter is an error.
8. `top` takes a whole number from 1 to 50.

The error is the new variant
`ExError::Bind { msg: String, usage: &'static str }`. It displays on one line
as `{msg} (usage: {usage})`, so the status line and the status log show it
as they show other errors. Error texts (rule 1 binds and has no error):

| Rule | Text |
|---|---|
| 2 | `unknown argument tpo= (quote a column name that contains =)` |
| 3 | `positional argument after a named one: price` |
| 4 | `too many arguments: cost` |
| 5 | `by given twice` |
| 5 | `empty agg` |
| 6 | `empty item in by` |
| 6 | `amt listed twice in y` |
| 7 | `missing y` |
| 8 | `top takes a number from 1 to 50` |

The existing `comma_list` trims items and drops empty ones without an error.
Other commands (`:diff`, `:join`, `:lookup`, `:select-ids`) keep it. The six
commands use rule 6 instead.

The parser does not check columns or aggregators. The builders check them:

* An unknown column gives `{cmd}: no column {name}`, as today.
* A column used in two chart arguments stays an error, with today's texts.
* An unknown aggregator is an error: `unknown agg: {name}`. `:pivot` checks
  it today. `:bar` gains the check, because it no longer guesses.

`Action::to_ex` (`src/action/ex.rs`) writes required parameters by position,
then optional ones by name when they differ from their default:

* A list joins its items with `,`.
* A named parameter is written as `name=` and then the value, through
  `quote_arg`. The `name=` part is never quoted, because a token that starts
  with a quote is positional. So a value with a space is written
  `by="eating out,model"`.
* A positional value goes through `quote_arg`. It is also quoted when it
  starts with a name and `=` (`"a=b"`), so it does not read back as a named
  argument. This check is local to the six commands. `quote_arg` itself does
  not change, because other commands pass values that hold `=` through it.
* These list items have no ex form: an item that holds a comma, an item with
  spaces at either end, and an empty item. `to_ex` then returns `None`, and
  sessions and macros note "no ex form". This is a new limit for the
  arguments that become lists: today a single `by=` group or pivot index
  whose name holds a comma has an ex form. The ` -- ` limit of today's lists
  goes away with the separator.

### Actions and origins

The variants in `src/action.rs` change:

* `Plot`, `Line`: `x`, `ys`, `by: Vec<String>`, `top: u32`.
* `Map`: `lon`, `lat`, `by: Vec<String>`.
* `BarColumns`: `label`, `values`, `agg: Option<String>`, `by: Vec<String>`,
  `top: u32`.
* `Pivot`: `index: Vec<String>`, `on`, `values`, `agg`.
* `Unpivot` keeps `on` and `index`.

`top` is a plain number. `TOP_GROUPS` stays as its default, retyped to `u32`.

`Origin::Plot` (`src/sheet/origin.rs`) holds what re-binning on zoom and pan
needs, for line, plot and map charts. Its `group: Option<String>` becomes
`by: Vec<String>`, and it gains `top: u32`. A map origin holds `top = 6`,
which nothing reads. `Origin::Bars` holds no group, because a bar chart does
not re-bin. It does not change.

### Grouping

A new helper, `group_label(by: &[String]) -> Expr` in `src/sheet/plot.rs`,
builds one text column from the `by` columns:

* One column: its value as text.
* Several columns: `store=A, model=x1`.
* A null or empty part reads `(blank)` (`store=(blank), model=x1`).

A second helper, `group_name(by: &[String]) -> String`, names that column:
the `by` columns joined with `,` (`store,model`). With one `by` column the
name is that column's, as today.

The builders take `by: &[String]` and build the label themselves:

* `plot_from` and `bar_columns_from` select `group_label(by)` under
  `group_name(by)` with their other columns. Then they call `group_series` on
  that column, as they do today with the one group column.
* `group_series` takes the limit as a parameter (`top`). It keeps the `top`
  most frequent groups, the most frequent first, ties by label text. The rest
  share one series, `other`. With `top` at least the number of groups, there
  is no `other`. A series name that repeats an earlier one gets `#2`, `#3`.
* With several `y` columns, each (y, group) pair is one series, named
  `price A`, as today. `top` counts groups, so `top=3` with two `y` columns
  can draw 8 series (3 groups plus `other`, for each `y`).
* `map_from` groups by the label column, kept under `group_name(by)` in the
  map sheet. `map_points` and the chart widget find it by that name. The map
  widget still colours the first 6 groups and greys the rest as `other`.
  With one `by` column, an empty value now reads `(blank)` on a map, as on
  the other charts, where it showed an empty name before.
* Line, plot and bar colours cycle through the 6-colour palette, so series 7
  and later reuse colours. Their legend names still differ.
* The "a column appears twice" checks cover every `by` column and the label
  name, so the label cannot replace an `x`, `y`, `lon` or `lat` column.

Known limit: the grouping key is the label text. Two combinations share a
label only when a value itself contains `, model=`, and then their rows merge
into one series. Such values do not occur in practice, and a separate key
column would cost a second expression on every chart.

The chart's sheet name, built in `plot_from`, shows `by store, model`.

### Pivot

`:pivot` keeps its own path (`Sheet::pivot_from`, `Derivation::Pivot`). Only
`index` changes, from one column to a list:

* `Derivation::Pivot.index` becomes `Vec<String>`.
* `pivot_from` passes the list to `pivot_df`, which already takes a slice.
* The pivot sheet's key columns are every index column, as `W` sets its keys.
* `Derivation::reads()` returns every index column, so a hidden index column
  is still read.
* `check_writable` treats every index column as an editable key column, as it
  treats the one index column today.
* `sql_pivot` (`src/export/sql.rs`) already takes a slice. The Polars export
  writes `index=["store", "model"]`.
* `lua_pivot` (`src/app/input.rs`) groups by every index column.
* Sessions write the sheet as `:pivot` through `to_ex`, as today.
* The sheet name lists the index columns: `pivot(store,model×month→amt)`.

The aggregator table, `count`, empty cells and hidden columns keep today's
behaviour. S-87 changes them.

The `:pivot` preview (`App::refresh_pivot_preview`) switches from counting
tokens to the new parser:

* It calls `args::bind_partial`, which applies every rule except rule 7.
* A bind error shows its text in the panel (`too many arguments: bogus`).
* A complete item that is not a column shows `unknown column: x`.
* The last item, with no space or comma after it, counts as half-typed when
  a column name starts with it. It is not an error.
* While a positional parameter is unbound, the panel shows the usage and the
  next parameter, as today.
* When all three are bound, the preview runs.

### Docs and tests

* The guide's ex table is generated from `SIGNATURES` (S-80). It reads each
  signature's `usage` and `text`. The guide's examples are parsed by a test
  (`user_guide_examples_parse`), so each command's examples change in the
  same commit as the command.
* `docs/subsystems/display.md` and `docs/subsystems/analysis.md` describe the
  grammar in their existing sections for these commands.
* Golden scripts that use a removed form are rewritten. The expected output
  does not change, except where a pivot sheet name shows the index list.
* The round-trip test (`to_ex_round_trips_through_the_ex_parser`) and the
  property tests (`src/action/props.rs`) cover lists, `top`, `agg` and
  `index` (Phase 2 item 12, Phase 3 item 17).
* `tests/vd_replay.rs` builds sheets through `Sheet` methods, not ex text, so
  it does not change. The `vd_replay:` PASS count must stay the same.

## Risks and Mitigations

* **One change rewrites many callers.** 9 golden scripts, 4 scenario files,
  the generated tests and the guide examples change. A wrong rewrite can hide
  a regression.
  * Mitigation: each phase rewrites only the callers of the commands it
    switches. In a golden case, only `script` changes. An `expected.*` diff is
    allowed only for a pivot sheet name.
* **Old local sessions and macros fail to load.** A saved session with
  `:pivot a b c sum` stops at that line.
  * Mitigation: the error names the bad token and shows the new usage line
    (CUJ 2).
* **Slow tests are outside `just check-fast`.** Golden, generated and
  `vd_replay` tests run only in `just check`.
  * Mitigation: each phase also runs `just test golden`, `just test
    generated` and `just test vd_replay`.
* **Many series.** A large `top` builds one column per (y, group) and repeats
  colours.
  * Mitigation: the default stays 6, and `top` stops at 50.

## Alternatives Considered

### Alternative A: Parenthesized lists (`by=(store, model)`)

* **Pros**: Reads like a tuple. Allows nesting.
* **Cons**: The ex line needs a tokenizer that tracks nesting. Arguments that
  hold SQL already use parentheses (`:derive x = round(a, 2)`).
* **Reason for Rejection**: Nothing here needs nesting, and commas already
  form lists in `:unpivot`.

### Alternative B: Named arguments only

* **Pros**: No ordering rule.
* **Cons**: Common commands get longer: `:line x=date y=price`.
* **Reason for Rejection**: The short positional form covers the common case;
  names cover the optional parts.

### Alternative C: Keep the old positional forms

* **Pros**: Old macros, sessions and golden scripts keep working.
* **Cons**: The parser carries two grammars, and `:bar`'s trailing aggregator
  stays ambiguous.
* **Reason for Rejection**: There are no outside users to keep (Non-Goals),
  so old forms are rewritten instead.

### Alternative D: `top=` counts values of each `by` column, crossed

* **Pros**: Every frequent value of each column keeps a series.
* **Cons**: `top=6` with two columns can draw 36 series.
* **Reason for Rejection**: `top` would no longer bound the number of groups.

### Alternative E: A `top=` limit per column (`top=3,4`)

* **Pros**: The most control over which values show.
* **Cons**: A list of numbers under a grammar where lists hold columns.
* **Reason for Rejection**: A second syntax for one limit.

### Alternative F: One spec for arguments and previews

* **Pros**: One design and one review.
* **Cons**: Chart previews must bin and draw while the user types. Their
  design and cost questions would delay the argument work.
* **Reason for Rejection**: Previews move to S-86.

### Alternative G: Positions for optional arguments (Python style)

* **Pros**: Every argument has a position (`:line date price store,model 10`).
* **Cons**: A bare `10` or `sum` says little when the line is read later. A
  new optional parameter can go only at the end of the order.
* **Reason for Rejection**: Optional arguments stay named only.

### Alternative H: Unknown `name=` tokens as column names

* **Pros**: A column whose name contains `=` needs no quotes.
* **Cons**: A typo such as `tpo=10` becomes a column name, and the error says
  "no column tpo=10" instead of naming the bad argument.
* **Reason for Rejection**: Quoting already gives a column name with special
  characters, and the error suggests it.

### Alternative I: Move `:pivot` onto `W`'s path in this spec

* **Pros**: One pivot implementation; `:pivot` gains several values and
  aggregators.
* **Cons**: `:pivot` would change behaviour without notice. `W`'s aggregator
  table has no `first` or `last`, and maps an unknown name to a standard
  deviation. `count` would count non-null values, not rows. Empty cells would
  become 0, and hidden index columns would be dropped. Sessions could not
  write a `W` sheet as `:pivot`.
* **Reason for Rejection**: Each of these needs a decision. S-87 makes them.

### Alternative J: Quote-aware list splitting (`by="a, b",model`)

* **Pros**: A list item can contain a comma, so a single `by=` group or pivot
  index with a comma in its name keeps its ex form.
* **Cons**: The tokenizer returns items inside tokens, a single-value
  parameter needs one more error, `to_ex` quotes each item, and completion
  must know whether the cursor is inside a quoted item.
* **Reason for Rejection**: The cost is a "no ex form" note for a rare column
  name. That limit is stated in "The parser".

### Alternative K: `top=all`

* **Pros**: Every group gets a series.
* **Cons**: No bound on the number of series. The palette has 6 colours.
* **Reason for Rejection**: A cap of 50 covers any chart a reader can still
  tell apart.

### Alternative L: Keep space-separated value columns

* **Pros**: `:plot x y z` and `:bar label a b` keep working. The last
  required list could take every remaining positional token.
* **Cons**: Two list syntaxes (spaces and commas) and a new flag on the
  parameter. It works only for a list in the last position: `:pivot`'s
  `index` list comes first.
* **Reason for Rejection**: One list syntax for every command.

### Alternative M: A second parameter table beside `args`

* **Pros**: Each parameter carries its name and a `required` flag, so the
  usage line could be rendered from the table.
* **Cons**: Two schemas until every command moves, and every consumer
  (completion, preview, guide, `arg(index)`) checks both. No spec owns that
  move.
* **Reason for Rejection**: `args` already describes positional parameters.
  A `named` table adds only what is new.

### Alternative N: Leave multi-index `:pivot` to S-87

* **Pros**: Phase 3 shrinks to `agg=`, `index=` and the preview, and S-87
  widens `index` with no syntax change.
* **Cons**: A pivot by two keys keeps needing `W`, which sessions and
  `:export` cannot write as ex text, or a combined column.
* **Reason for Rejection**: The list grammar makes the change small, and the
  ex-text form is what macros, sessions and the guide's workflows use.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

The spec is committed first. Then the work lands in four phases on one
branch, one commit each. Phase 1 adds the parser and changes no command.
Phases 2 and 3 each switch commands and, in the same commit, rewrite their
callers, guide examples, golden scripts and subsystem docs. A last commit
deletes this spec once its content is in the subsystem docs.

### Phase 1: The parser

#### 1. `src/exline/signatures.rs` (Modify)

* Add `pub named: &'static [(&'static str, Arg)]` to `Signature`.
* `sig` sets `named: &[]`, so its call sites do not change. Add
  `const fn sig_named(names, usage, text, args, named)`.
* Add `Signature::named_kind(name) -> Option<Arg>`.
* Add the usage test from "Parameters in the signature". In Phase 1 it
  checks no signature.

#### 2. `src/exline.rs` (Modify)

* Add `pub(crate) mod args;`.
* Change `use signatures::usage_of;` to `pub(crate) use signatures::usage_of;`.
* Add `pub(crate) fn split_args_named(rest: &str, usage: &'static str) ->
  Result<Vec<(Option<String>, String)>, ExError>`. The name is set when the
  raw token starts with an unquoted `[A-Za-z_]+=`; a quote may follow the
  `=`. The value excludes `name=` and has its quotes removed. An unterminated
  quote gives `ExError::Usage(usage)`, as in `split_args`.
* Rewrite `split_args` as a wrapper that keeps only the values.
* Add `ExError::Bind { msg: String, usage: &'static str }`, displayed as
  `{msg} (usage: {usage})`.

#### 3. `src/exline/args.rs` (Create)

* `pub(crate) struct Bound`, with getters:
  * `one(&self, name) -> Option<&str>`;
  * `list(&self, name) -> &[String]`;
  * `number(&self, name) -> Option<u32>`.
* Positional parameters are named in the six arms by their place in the
  vocabulary table. `bind` takes those names:
  `pub(crate) fn bind(sig: &Signature, positional: &[&str], rest: &str) ->
  Result<Bound, ExError>`. It applies rules 1 to 8.
* `pub(crate) fn bind_partial(...)` takes the same arguments and skips
  rule 7.
* `#[cfg(test)] mod tests`: one test per row of the error table, using a test
  signature. Also: `"by=x"` binds as a positional column;
  `y="eating out",transport` gives two items; `y=a, b` gives `a` and `b`;
  the rule order for `:line date by=s price cost` gives rule 3's text.
* Until Phase 2 calls them, mark `Bound`, `bind`, `bind_partial`,
  `split_args_named` and `sig_named` with
  `#[cfg_attr(not(test), allow(dead_code))]`. Phase 2 removes the attribute,
  so `just check-fast` passes after each phase.

#### 4. `src/app/preview.rs` (Modify)

* Where the usage is shown for `ExError::Usage`, show `ExError::Bind`'s
  `usage` the same way.

### Phase 2: Charts

#### 5. `src/action.rs`, `src/exline.rs`, `src/action/ex.rs` (Modify)

* `src/action.rs`: change the `Plot`, `Line`, `Map` and `BarColumns` fields
  as "Actions and origins" lists them.
* `src/exline.rs`:
  * The `plot`/`line`, `map` and `bar` arms call `args::bind` with
    `["x", "y"]` or `["lon", "lat"]`.
  * The arms of `plot`/`line` and `map` return `ExError::Usage` when `rest`
    is empty. The `"bar" if !rest.is_empty()` guard stays, so a bare `:bar`
    still reaches `Action::from_name`.
  * The `plot`/`line` and `bar` arms return `ExError::Bind` with
    `top needs by` when `top` is given and `by` is not.
  * Delete `group_arg`.
* `src/action/ex.rs`:
  * `to_ex` for the four variants follows the `to_ex` rules in "The parser".
  * Replace the `list` closure with one that returns `None` for an item with
    a comma, spaces at either end, or no text.
  * Delete `plain_group` and `with_group`.
  * `quote_arg` does not change.

#### 6. `src/exline/signatures.rs` (Modify)

* `line`, `plot`, `bar` and `map` move to `sig_named`:
  * `:line <x> <y,…> [by=<col,…>] [top=<n>]`, args `[Column, Columns]`,
    named `[("by", Columns), ("top", Number)]` (the same for `:plot`);
  * `:bar [<x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]]`, args
    `[Column, Columns]`, named `[("agg", Aggregator), ("by", Columns),
    ("top", Number)]`;
  * `:map <lon> <lat> [by=<col,…>]`, args `[Column, Column]`, named
    `[("by", Columns)]`.
* Rewrite each `text`: "a series per combination of the `by=` columns"
  replaces "the `by=` column", and `:bar`'s text names `agg=` instead of a
  trailing aggregator.

#### 7. `src/sheet/origin.rs`, `src/app/plot.rs`, `src/widget/chart.rs` (Modify)

* `Origin::Plot`: `group: Option<String>` becomes `by: Vec<String>`, and it
  gains `top: u32`.
* `src/app/plot.rs`:
  * `App::plot(x, ys, by: Vec<String>, top: u32, style)` and
    `App::map(lon, lat, by: Vec<String>)` replace the `group` parameter.
  * `App::plot_keys` passes the first non-plottable key as a one-item `by`,
    as it picks one group today, and `TOP_GROUPS` as `top`.
  * `App::qq` passes an empty `by` and `TOP_GROUPS`.
  * `plot_dispatch` (re-binning) passes `by` and `top` from the origin back
    to the builder.
* `src/widget/chart.rs`:
  * The legend and line drawing test `!by.is_empty()` where they test
    `group.is_some()`.
  * The map passes `(!by.is_empty()).then(|| group_name(&by))` to
    `map_points`. `map_points` keeps its `group: Option<&str>` parameter.

#### 8. `src/sheet/plot.rs` (Modify)

* Add `pub fn group_label(by: &[String]) -> Expr` and
  `pub fn group_name(by: &[String]) -> String`, as "Grouping" describes.
* `group_series(lf, group, ys, keep, top: u32)`: `.limit(top + 1)` and
  `take(top)` replace `TOP_GROUPS`. `top` is at most 50, so the sum cannot
  overflow.
* New builder signatures, with the label built inside:
  * `plot_from(parent, id, x, ys, by: &[String], top: u32, style, bins,
    range)`;
  * `map_from(parent, id, lon, lat, by: &[String], dots, range)`;
  * `bar_columns_from(parent, id, label, values, agg: Option<&str>,
    by: &[String], top: u32)`.
* Each builder checks every `by` column with its existing "no column" and
  "appears twice" checks, then selects `group_label(by)` aliased to
  `group_name(by)`.
* `bar_columns_from` drops the aggregator guess. It rejects an unknown `agg`
  with `unknown agg: {name}`, using the same aggregator list as `:pivot`.
  With `by` and no `agg`, it uses `sum`, as today.
* `plot_from` names the sheet `… by store, model`.
* Update the inline tests that call `plot_from`, `map_from` and
  `bar_columns_from` with a group argument. Add tests for `group_label`: one
  column, two columns, a null part, an empty part.

#### 9. `src/app/actions.rs` (Modify)

* The `Plot`, `Line`, `Map` and `BarColumns` arms pass `by` and `top` to
  `App::plot` and `App::map`, and `agg`, `by` and `top` to
  `bar_columns_from`.

#### 10. `src/app/complete.rs` (Modify)

* When the command's signature has a non-empty `named`:
  * The argument index counts positional tokens only. Named tokens are
    skipped.
  * The word being typed completes by `args`, as today, while a positional
    parameter is unbound and no named token came before it.
  * Otherwise the candidates are the names in `named` not yet given, each
    with `=` (`by=`, `top=`).
  * After `name=`, the word completes by `named_kind(name)`, with `name=`
    kept in front. Columns complete after the last comma, as the
    `Arg::Columns` path does today.
* Add a scenario test: `:line date price ` then `Tab` lists `by=` and `top=`;
  `:line date price by=st` then `Tab` gives `by=store`.

#### 11. `docs/index.html` and docs (Modify)

* Rewrite every chart example that uses a removed form:
  * `:line week groceries "eating out" transport` becomes
    `:line week groceries,"eating out",transport`;
  * `:plot x y z` becomes `:plot x y,z`;
  * `:bar label a b` becomes `:bar label a,b`;
  * `:bar region amount sum` becomes `:bar region amount agg=sum`;
  * `:line x y [y…] [by=g]` becomes `:line x y[,y…] [by=g[,g…]] [top=n]`;
  * `:map lon lat [group]` becomes `:map lon lat [by=g[,g…]]`.
* In the `:bar` paragraph, replace the sentences about the aggregator guess
  ("A column with an aggregator's name is a column, not an aggregator") with
  `agg=`.
* Add the grammar paragraph before the chart command list in the charts
  section: positional first, named after, lists with commas, quoting, and
  `top=`.
* Run `UPDATE_GOLDEN=1 just test golden_guide_screens` to regenerate the ex
  table.
* `docs/subsystems/display.md`: the sections "Line plot: `:line` (S-71 §2)",
  "Map: `:map`" and "Bar charts: `:bar`" get the grammar and the group rules,
  with "(S-85)" added to each heading.
* `docs/subsystems/analysis.md`: the section "Plot groups" (S-77) gets
  `by=` with several columns and `top=`.

#### 12. Tests and goldens (Modify)

* `src/action/tests.rs`: add round-trip cases with:
  * several `by` columns;
  * `top=2`;
  * `agg=sum`;
  * a positional column named `a=b`;
  * a column `eating out` as a `y` item and as a `by` item.
* `src/action/props.rs`:
  * The list strategies draw 1 to 3 distinct names, because rule 6 rejects a
    repeated item.
  * `top` is 6 when `by` is empty, and 1 to 50 otherwise.
  * `agg` is `None` or a non-empty name.
  * A name with a comma or with spaces at either end gives `to_ex` = `None`.
* `src/app/scenario/display.rs`: rewrite `:plot`, `:line` and `:bar` lines
  that use spaces between value columns or a trailing aggregator. Update the
  status texts the tests compare to the one-line `Bind` form. Add `Harness`
  tests, on a sheet with 3 stores and 2 models where (A, x1) and (B, x1) are
  the two most frequent pairs:
  * `:line date price by=store,model top=2` draws 3 series (2 groups and
    `other`);
  * `:bar name sum agg=mean`, on a sheet with a column named `sum`, plots
    the column `sum`;
  * `:bar name amount agg=bogus` fails with `unknown agg: bogus`;
  * `:line date price top=3` fails with `top needs by`;
  * `:map lon lat by=a,b` colours by the combined label.
* `src/exline/tests.rs`: `user_guide_examples_parse` needs no change,
  because bare names still give `ExError::Usage`. Add a parse test for each
  removed form, with its error text.
* No golden script uses a removed chart form. `docs-wf-categories` uses
  `bar week spent by=category`, which stays valid.

### Phase 3: Pivot and melt

#### 13. `src/action.rs`, `src/exline.rs`, `src/action/ex.rs`, `src/exline/signatures.rs` (Modify)

* `Pivot.index` becomes `Vec<String>`.
* The `pivot` arm returns `ExError::Usage` when `rest` is empty, then calls
  `args::bind` with `["index", "on", "values"]`.
* The `melt`/`unpivot` arm keeps its empty-argument match, then calls
  `args::bind` with `["on"]`. Delete its `--` split.
* `to_ex` for `Pivot` and `Unpivot` follows the `to_ex` rules in "The
  parser".
* Signatures:
  * `:pivot <index,…> <on> <values> [agg=<agg>]`, args
    `[Columns, Column, Column]`, named `[("agg", Aggregator)]`;
  * `names` becomes `["melt", "unpivot"]`, so the usage and the guide's ex
    row start with `:melt`: `:melt <on,…> [index=<col,…>]`, args
    `[Columns]`, named `[("index", Columns)]`.

#### 14. `src/sheet/origin.rs`, `src/sheet/reshape.rs`, `src/sheet/edit.rs`, `src/sheet/refresh.rs`, `src/export/derived.rs`, `src/session.rs` (Modify)

* `Derivation::Pivot.index`: `String` becomes `Vec<String>`.
* `reads()` returns every index column.
* `pivot_from(parent, id, index: &[String], on, values, agg)` passes `index`
  to `pivot_df`, sets `sheet.view.keys` to every index column, and names the
  sheet `pivot(a,b×on→values)`.
* `check_writable` reads the index list instead of
  `std::slice::from_ref(index)`.
* `refresh.rs` and `export/derived.rs` pass the list. `derived.rs` passes it
  to `sql_pivot` instead of `std::slice::from_ref(index)`.
* The Polars export writes `index=["a", "b"]`.
* `session.rs` already writes `Action::Pivot` through `to_ex`. Only the field
  type changes there.

#### 15. `src/app/actions/sheets.rs`, `src/app/input.rs`, `src/app.rs`, `src/app/jobs.rs` (Modify)

* `open_pivot` takes `index: &[String]`. The Lua sheet name lists the index
  columns as `pivot_from` does.
* `lua_pivot` groups by every index column.
* `refresh_pivot_preview` follows the preview rules in "Pivot", with
  `args::bind_partial`.
* `PIVOT_USAGE` (`src/app.rs`) becomes `usage_of("pivot")`. `jobs.rs` keeps
  appending it to pivot errors.

#### 16. `docs/index.html` and docs (Modify)

* Rewrite every `pivot` and `unpivot` example with a removed form:
  * the four-positional forms in the workflow sections:
    `pivot month region revenue sum`, `pivot segment status amount sum`,
    `pivot category month amount sum`, `pivot team late ticket count`, and
    `:pivot week category spent sum`, each with `agg=`;
  * `:pivot index on values [agg]` becomes
    `:pivot index[,index…] on values [agg=a]`;
  * `:unpivot a,b -- id` becomes `:melt a,b index=id`.
* Add a two-key pivot example to the pivot paragraph.
* Rewrite the `pivot` and `melt` signature `text` if it names the old forms.
* `docs/subsystems/analysis.md`: the section "Pivot and melt (S-07, S-35 B)"
  gets `index` lists, `agg=` and `index=`, with S-85 added to its heading.
* `docs/subsystems/perf.md`: the `pivot_from` paragraph says it reads every
  index column.

#### 17. Tests and goldens (Modify)

* `src/sheet/tests.rs`: pass `&[index]` to `pivot_from`.
* `src/app/scenario/reshape.rs`, `src/app/scenario/view.rs` and
  `src/app/scenario/lua.rs`: rewrite pivot lines to `agg=`.
* `src/app/scenario/sheets.rs` (the pivot preview test): ` bogus` now shows
  `too many arguments: bogus`. Add ` agg=bogus`, which shows
  `unknown agg: bogus`, and a half-typed second index item
  (`pivot grp,na`), which shows a hint, not an error.
* New `Harness` tests:
  * `:pivot store,model month amt agg=sum`: one row per (store, model), both
    index columns are keys, and an edit to `model` is accepted;
  * `:pivot store,model month amt` with a Lua aggregator: one row per pair;
  * `:melt jan,feb index=id`.
* `src/action/tests.rs` and `src/action/props.rs`: round-trip cases and
  strategies for `Pivot` (an index list; `agg` written only when not `sum`)
  and `Unpivot` (`index=`).
* An export test: `:export` of a two-key pivot to `.py` and `.sql` gives the
  same rows as the sheet.
* `src/app/generated.rs` and `src/app/generated/relations.rs`: build `Pivot`
  with `index: vec![…]`.
* Golden scripts:
  * rewrite `pivot a b c d` to `pivot a b c agg=d` in `docs-wf-budget`,
    `docs-wf-join`, `docs-wf-tickets`, `docs-wf-report`, `pivot-sum`,
    `pivot-negative-zero` and `pivot-index-on-null`;
  * rewrite `unpivot a,b -- k` to `melt a,b index=k` in `unpivot` and
    `unpivot-mixed`;
  * `docs-pivot-prompt` keeps its script (`pivot region qty price`). It shows
    a complete pivot, not a missing parameter, so its screen does not
    change.

### Phase 4: Spec bookkeeping

#### 18. `docs/specs/S-82-alpha-finish-line.md` (Modify)

* S-82, "Public alpha (provisional)": "requires two specs" becomes "requires
  four specs (decided 2026-12-13, S-85 and S-86 added 2026-12-14)". Add:
  * S-85, one argument grammar for chart and reshape commands;
  * S-86, live previews for these commands.
* The spec commit already added the S-85 and S-86 rows to `docs/tasks.md`,
  the S-87 row under "Later", and S-86 and S-87 under "Not drafted" in
  `docs/specs/README.md`.

When S-85 ships, its content is already in `display.md` and `analysis.md`,
and a follow-up commit deletes this file.

### Verification Plan

* After each phase, these exit 0:
  * `just check-fast`;
  * `just test golden`;
  * `just test generated`;
  * `just test vd_replay --no-capture`.
* The `vd_replay:` line in that output shows the same PASS count as on
  master.
* `just test exline::args` exits 0.
* `just test to_ex` exits 0. It runs the round-trip test and the property
  test.
* `just check` exits 0 before the PR.
