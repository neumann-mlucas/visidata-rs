# S-85: One argument grammar for chart and reshape commands

* **Author:** neumann-mlucas
* **Status:** Draft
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
* Within these six commands, a name means the same thing in every command that
  takes it.

The grammar makes three additions possible:

* grouping by several columns (`by=store,model`);
* a `top=<n>` limit on the number of series in `:line`, `:plot` and `:bar`;
* a `:pivot` with several index columns.

Two related changes have their own specs:

* S-86 adds live previews for these commands. It depends on S-85.
* S-87 merges `:pivot`, `W` and the Lua pivot into one pivot engine, with
  several value columns and aggregators on `:pivot`. It is not drafted yet.

S-82 ([Alpha finish line](S-82-alpha-finish-line.md)) gets S-85 as a public
alpha requirement in Phase 4 of this spec.

## The Problem

* **Grouping takes one column.** To draw one line per (store, model), the
  user first builds a combined column with `:derive`, or pivots the data.
  `by=` reads a single column name (`exline::group_arg`).
* **Arguments are positional and differ per command.** `:line <x> <y…>`
  takes `by=` by name, but `:map <lon> <lat> [group]` takes its group by
  position. `:bar` takes its aggregator by position, after a variable number
  of value columns.
* **`:bar` guesses its aggregator.** If the last value has no matching
  column, `bar_columns_from` (`src/sheet/plot.rs`) reads it as an aggregator.
  A misspelled column name becomes an aggregator, and a column named like an
  aggregator (`sum`) hides that aggregator.
* **`:pivot` takes one index column.** A pivot by two keys needs a combined
  column first.
* **The series limit is fixed.** A chart gives the 6 most frequent group
  values a series each (`TOP_GROUPS`, `src/sheet/plot.rs`) and merges the
  rest into `other`. A user who needs 10 series cannot ask for them.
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
   number of 1 or more. The `n` most frequent groups get their own series.
   The default stays 6.
6. **A `:pivot` with several index columns.** `index` becomes a list. The
   aggregators, the count, empty cells and hidden columns keep today's
   behaviour.
7. **Consistent edge cases.** The shared parser applies one set of rules with
   one set of error texts. The builders keep their column checks, with one
   error text for an unknown column. The series rules (`(blank)`, `other`,
   `#2`) come from one function.
8. **Every path agrees.** Macros, sessions and `:export` write and read the
   new forms. `Action::to_ex` writes text that the parser reads back to the
   same action. The existing round-trip test and property test cover the new
   arguments.

## Non-Goals

* **Live previews.** S-86 adds them. `:pivot` keeps its existing preview,
  switched to the new parser.
* **One pivot engine.** S-87 merges `:pivot` with `W` and the Lua path, and
  adds several values and aggregators to `:pivot`. `W` does not change here.
* **`top=` on `:map`, and `top=all`.** `:map` keeps its palette cutoff
  (6 colours). `top=all` has no upper bound on the number of series.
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
      args::bind(Signature.params) ── error: ExError::Bind { msg, usage }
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
  series limit. `index` is the columns kept as row keys. `x` is `:bar`'s label
  column.
* **The `on` exception.** `:pivot` and `:melt` use Polars's names for
  `pivot` and `unpivot`. In `:pivot`, `on` is the one column whose values
  become new columns. In `:melt`, `on` is the list of columns to melt.
* **One token per argument.** A list is one token with commas
  (`:line date price,cost`). `:line date price cost` is an error, because the
  third positional has no parameter.
* **Defaults.** `top` defaults to 6. `:pivot`'s `agg` defaults to `sum`.
  `:bar` without `agg` draws one bar per row; with `by=` and no `agg` it sums,
  as today (`plot.rs:471`).
* **`:melt` without `index=`.** No column is kept as a key, as today. Each
  output row carries the melted row's number.
* **Removed forms.**
  * `:melt`'s `--` separator becomes `index=`.
  * `:map`'s third positional becomes `by=`.
  * `:bar`'s trailing aggregator becomes `agg=`, and the guess is gone.
  * `:pivot`'s fourth positional becomes `agg=`.
* **Bare forms.** `:bar` and `:melt` with no argument keep their actions
  (`Bars`: one bar behind each value of the current column; `Melt`: melt
  every non-key column). Their parser arms match an empty argument string
  before the parser runs, as `:melt` does today (`exline.rs:114`).

### Parameters in the signature

`Signature` (`src/exline/signatures.rs`) gains a `params` field. A parameter
has three fields: `name`, `kind` (the existing `Arg`) and `required`. A
required parameter is positional; an optional one is named only. A list
parameter has the kind `Arg::Columns`. No other flag is needed.

The six commands fill `params` and leave `args` empty. The other commands
keep `args` and leave `params` empty. This dual form is transitional: other
commands can move to `params` later. Code that asks "does this command take
arguments" checks both fields.

The usage line stays a hand-written string. A unit test renders each usage
line from `params` and compares the two, so they cannot drift. The guide's ex
table and completion read `params`.

### The parser

A new tokenizer, `split_args_named` in `src/exline.rs`, works like
`split_args`. For each token, it also reports the parameter name, when the
raw token starts with an unquoted name and `=` (letters and `_`, then `=`).
The name is decided before quotes are removed:

* `by=store` is named (`by`).
* `y="eating out",transport` is named (`y`). Its value is
  `eating out,transport`.
* `"by=x"` starts with a quote, so it is positional: the column `by=x`.

`args::bind` in the new `src/exline/args.rs` applies these rules in order and
stops at the first error:

1. A named token whose name is a parameter binds to it.
2. A named token with any other name is an error that suggests quoting.
3. A positional token binds to the next unbound positional parameter. If
   none is left, it is an error.
4. A positional token after a named token is an error.
5. A parameter given twice is an error.
6. A list value splits on commas. An empty item, or an item given twice, is
   an error.
7. A missing required parameter is an error.
8. `top` takes a whole number of 1 or more.

Each error is the new variant `ExError::Bind { msg: String, usage: &'static
str }`. It displays as `{msg}`, a newline, then `usage: {usage}`. Error texts:

| Rule | Text |
|---|---|
| 2 | `unknown argument tpo= (quote a column name that contains =)` |
| 3 | `too many arguments: cost` |
| 4 | `positional argument after a named one: price` |
| 5 | `by given twice` |
| 6 | `empty item in by`; `amt listed twice in y` |
| 7 | `missing y` |
| 8 | `top takes a number of 1 or more` |

The parser does not check columns. The builders check them, as today:

* An unknown column gives one text from one helper: `{cmd}: no column {name}`.
  Today the texts differ (`plot.rs:135`, `273`, `436`).
* A column used in two arguments (`by` holding `x`, for example) stays an
  error in the builders, with their current texts (`plot.rs:274`, `450`,
  `467`).
* An unknown aggregator stays an error from the builder: `unknown agg: {name}`.

`Action::to_ex` (`src/action/ex.rs`) writes required parameters by position,
then optional ones by name when they differ from their default:

* A list joins its items with `,`. The whole token is quoted when an item
  holds a space, a quote or `=`.
* A list item that holds a comma has no ex form. `to_ex` returns `None`, as
  it does today (`ex.rs:352-356`). Sessions and macros then note "no ex
  form".
* `quote_arg` also quotes a value that holds `=`. Without that, a positional
  column `a=b` reads back as a named argument.

### Actions and origins

The variants in `src/action.rs` change:

* `Plot`, `Line`: `x`, `ys`, `by: Vec<String>`, `top: u32`.
* `Map`: `lon`, `lat`, `by: Vec<String>`.
* `BarColumns`: `label`, `values`, `agg: Option<String>`, `by: Vec<String>`,
  `top: u32`.
* `Pivot`: `index: Vec<String>`, `on`, `values`, `agg`.
* `Unpivot` keeps `on` and `index`.

`top` is a plain number; `TOP_GROUPS` stays as its default.

`Origin::Plot` (`src/sheet/origin.rs`) holds the group for re-binning on zoom
and pan (`src/app/plot.rs`) and for the chart widget. Its
`group: Option<String>` becomes `by: Vec<String>`, and it gains `top: u32`.
`Origin::Bars` has no group and does not change.

### Grouping

A new helper, `group_label(by: &[String]) -> Expr` in `src/sheet/plot.rs`,
builds one text column from the `by` columns:

* One column: its value as text, as today.
* Several columns: `store=A, model=x1`.
* A null or empty part reads `(blank)` (`store=(blank), model=x1`).

`group_series` and `map_from` take that expression instead of one column
name. Their bodies keep grouping on one text column:

* Groups count by rows, the most frequent first. Ties sort by the raw label
  text, as today.
* `group_series` keeps the `top` most frequent groups. The rest share one
  series, `other`. With `top` at least the number of groups, there is no
  `other`.
* With several `y` columns, each (y, group) pair is one series, named
  `price A` as today (`plot.rs:566-569`). `top` counts groups, so
  `top=3` with two `y` columns can draw 8 series (3 groups plus `other`, for
  each `y`).
* A series name that repeats an earlier one gets `#2`, `#3`, as today.
* `map_from` groups by the label. The map widget still colours the first 6
  groups and greys the rest as `other` (`src/widget/chart.rs`).
* Line, plot and bar colours cycle through the 6-colour palette, so series 7
  and later reuse colours. Their legend names still differ.

Known limit: the label is text, so two combinations can share a label when a
value itself contains `, model=`. This is accepted.

The chart's sheet name, built in `plot_from`, shows `by store, model`.

### Pivot

`:pivot` keeps its own path (`Sheet::pivot_from`, `Derivation::Pivot`). Only
`index` changes, from one column to a list:

* `Derivation::Pivot.index` becomes `Vec<String>`.
* `pivot_from` passes the list to `pivot_df`, which already takes a slice
  (`reshape.rs:38`).
* `Derivation::reads()` returns every index column, so hidden index columns
  are still read.
* `sql_pivot` (`src/export/derived.rs`) already takes a slice. The Polars
  export writes `index=[…]`.
* `lua_pivot` (`src/app/input.rs`) groups by every index column.
* Sessions write the sheet as `:pivot` through `to_ex`, as today.
* The sheet name lists the index columns: `pivot(store,model×month→amt)`.

The aggregator table, `count`, empty cells and hidden columns keep today's
behaviour. S-87 changes them.

The `:pivot` preview (`App::refresh_pivot_preview`) switches from counting
tokens to `args::bind`. While a required parameter is missing, it shows the
`missing …` text as its hint.

### Docs and tests

* The guide's ex table is generated from `SIGNATURES` (S-80). The guide's
  examples are parsed by a test (`user_guide_examples_parse`), so each
  command's examples change in the same commit as the command.
* `docs/subsystems/display.md` and `docs/subsystems/analysis.md` describe the
  grammar in their existing sections for these commands.
* Golden scripts that use a removed form are rewritten. The expected output
  does not change, except where a pivot sheet name shows the index list.
* `tests/vd_replay.rs` builds sheets through `Sheet` methods
  (`pivot_current_from`, `unpivot_from`), not ex text, so it does not change.
  The `vd_replay:` PASS count must stay the same.

## Risks and Mitigations

* **One change rewrites many callers.** 9 golden scripts, 4 scenario files,
  the generated tests and the guide examples change. A wrong rewrite can hide
  a regression.
  * Mitigation: each phase rewrites only the callers of the commands it
    switches. In a golden case, only `script` changes. An `expected.*` diff is
    allowed only for a pivot sheet name.
* **Old local sessions and macros fail to load.** A saved session with
  `:pivot a b c sum` stops at that line.
  * Mitigation: the error shows the usage line with the new form. vdrs has no
    outside users before the public alpha.
* **Slow tests are outside `just check-fast`.** Golden, generated and
  `vd_replay` tests run only in `just check`.
  * Mitigation: each phase also runs `just test golden`, `just test
    generated` and `just test vd_replay`.
* **Many series.** A large `top` builds one column per (y, group) and repeats
  colours. The cost grows with `top` times the number of `y` columns.
  * Mitigation: the default stays 6, and `top=all` is not offered.

## Alternatives Considered

### A: Parenthesized lists (`by=(store, model)`)

* **Pros**: Reads like a tuple. Allows nesting.
* **Cons**: The ex line needs a tokenizer that tracks nesting. Arguments that
  hold SQL already use parentheses (`:derive x = round(a, 2)`).
* **Reason for Rejection**: Nothing here needs nesting, and commas already
  form lists in `:unpivot`.

### B: Named arguments only

* **Pros**: No ordering rule.
* **Cons**: Common commands get longer: `:line x=date y=price`.
* **Reason for Rejection**: The short positional form covers the common case;
  names cover the optional parts.

### C: Keep the old positional forms

* **Pros**: Old macros, sessions and golden scripts keep working.
* **Cons**: The parser carries two grammars, and `:bar`'s trailing aggregator
  stays ambiguous.
* **Reason for Rejection**: vdrs has no outside users before the public
  alpha, so old forms are rewritten instead.

### D: `top=` counts values of each `by` column, crossed

* **Pros**: Every frequent value of each column keeps a series.
* **Cons**: `top=6` with two columns can draw 36 series.
* **Reason for Rejection**: `top` would no longer bound the number of groups.

### E: A `top=` limit per column (`top=3,4`)

* **Pros**: The most control over which values show.
* **Cons**: A list of numbers under a grammar where lists hold columns.
* **Reason for Rejection**: A second syntax for one limit.

### F: One spec for arguments and previews

* **Pros**: One design and one review.
* **Cons**: Chart previews must bin and draw while the user types. Their
  design and cost questions would delay the argument work.
* **Reason for Rejection**: Previews move to S-86.

### G: Positions for optional arguments (Python style)

* **Pros**: Every argument has a position (`:line date price store,model 10`).
* **Cons**: A bare `10` or `sum` says little when the line is read later. A
  new optional parameter can go only at the end of the order.
* **Reason for Rejection**: Optional arguments stay named only.

### H: Unknown `name=` tokens as column names

* **Pros**: A column whose name contains `=` needs no quotes.
* **Cons**: A typo such as `tpo=10` becomes a column name, and the error says
  "no column tpo=10" instead of naming the bad argument.
* **Reason for Rejection**: Quoting already gives a column name with special
  characters, and the error suggests it.

### I: Move `:pivot` onto `W`'s path in this spec

* **Pros**: One pivot implementation; `:pivot` gains several values and
  aggregators.
* **Cons**: `:pivot` would change behaviour without notice. `W`'s aggregator
  table has no `first` or `last`, and maps an unknown name to a standard
  deviation. `count` would count non-null values, not rows. Empty cells would
  become 0, and hidden index columns would be dropped. Sessions could not
  write a `W` sheet as `:pivot`.
* **Reason for Rejection**: Each of these needs a decision. S-87 makes them.

### J: Quote-aware list splitting (`by="a, b",model`)

* **Pros**: A list item can contain a comma.
* **Cons**: The tokenizer must keep quote positions inside a token, and
  `to_ex` must quote single items.
* **Reason for Rejection**: Today a list item cannot contain a comma either
  (`to_ex` returns `None`). No case needs it.

### K: `top=all`

* **Pros**: Every group gets a series.
* **Cons**: No bound on the number of series. The palette has 6 colours.
* **Reason for Rejection**: `top=<n>` covers the stated need (10 series).

--------------------------------------------------------------------------------

## Detailed Implementation Plan

The work lands in four phases on one branch, one commit each. Phase 1 adds
the parser and changes no command. Phases 2 and 3 each switch commands and,
in the same commit, rewrite their callers, guide examples, golden scripts and
subsystem docs.

### Phase 1: Parameters and the parser

#### 1. `src/exline/signatures.rs` (Modify)

* Add `pub struct Param { name: &'static str, kind: Arg, required: bool }`
  and a `params: &'static [Param]` field on `Signature`.
* Add `const fn sig_params(names, usage, text, params)`. The existing `sig`
  sets `params: &[]`, so its call sites do not change.
* `Signature::arg(index)` reads the index-th required parameter when `params`
  is not empty.
* Add `Signature::param(name) -> Option<&Param>`, for completion after
  `name=`.
* Add `Signature::takes_args() -> bool`: `args` or `params` is not empty.
* Add `Signature::render_usage() -> String`. It renders `:cmd <p1> <p2>
  [name=<kind>]`, with `,…` after a list. A test compares it with `usage` for
  every signature with `params`.
* No command uses `sig_params` yet.

#### 2. `src/exline.rs` (Modify)

* Add `mod args;`.
* Add `split_args_named`, a sibling of `split_args`. It returns
  `(Option<&str>, String)` per token: the name when the raw token starts with
  `[A-Za-z_]+=` and no quote, and the value with quotes removed.
* Add `ExError::Bind { msg: String, usage: &'static str }`, with the display
  `{msg}\nusage: {usage}`.

#### 3. `src/exline/args.rs` (Create)

* `pub(crate) struct Bound`, with getters:
  * `one(&self, name) -> Option<&str>`;
  * `list(&self, name) -> &[String]`;
  * `number(&self, name) -> Option<u32>`.
* `pub(crate) fn bind(sig: &Signature, rest: &str) -> Result<Bound,
  ExError>`. It applies rules 1 to 8 and the error texts from the Technical
  Plan.
* `#[cfg(test)] mod tests`: one test per rule and per error text, using a
  test signature. One test checks that `"by=x"` binds as a positional column.
  One test checks that `y="eating out",transport` gives two items.

#### 4. `src/app/preview.rs` (Modify)

* At line 298, replace `!s.args.is_empty()` with `s.takes_args()`.
* At lines 319-322, show `ExError::Bind`'s `usage` the same way as `Usage`.

### Phase 2: Charts

#### 5. `src/action.rs`, `src/exline.rs`, `src/action/ex.rs` (Modify)

* `src/action.rs`: change the `Plot`, `Line`, `Map` and `BarColumns` fields
  as the Technical Plan lists them.
* `src/exline.rs`:
  * The `plot`/`line`, `map` and `bar` arms call `args::bind`.
  * Delete `group_arg`.
  * `"bar" if rest.is_empty()` stays `Bars`.
* `src/action/ex.rs`:
  * `to_ex` for the four variants follows the Technical Plan.
  * Delete `plain_group`.
  * `quote_arg` adds `=` to the characters that force quotes.

#### 6. `src/exline/signatures.rs` (Modify)

* `line`, `plot`, `bar` and `map` move to `sig_params`, with these usage
  lines:
  * `:line <x> <y,…> [by=<col,…>] [top=<n>]` (the same for `:plot`);
  * `:bar <x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]`;
  * `:map <lon> <lat> [by=<col,…>]`.

#### 7. `src/sheet/origin.rs`, `src/app/plot.rs`, `src/widget/chart.rs` (Modify)

* `Origin::Plot`: `group: Option<String>` becomes `by: Vec<String>`, and it
  gains `top: u32`.
* `src/app/plot.rs` (re-bin, about lines 55 and 121-131) passes `by` and
  `top` back to the builder.
* `src/widget/chart.rs` (about lines 132, 219 and 228) reads `!by.is_empty()`
  where it read `group.is_some()`.

#### 8. `src/sheet/plot.rs` (Modify)

* Add `group_label(by: &[String]) -> Expr`, as the Technical Plan describes.
* `group_series` takes the label `Expr` and `top: u32`.
* `map_from` takes the label `Expr`.
* `bar_columns_from` takes `agg: Option<&str>` and no longer guesses. With
  `by` and no `agg`, it uses `sum`, as today.
* `plot_from` names the sheet `… by store, model`.
* Add the helper `no_column(cmd, name) -> String`, and use it at lines 135,
  273 and 436.
* Update the inline tests (`map_points`, about line 784).

#### 9. `src/app/actions.rs` (Modify)

* Route the new fields to the builders.

#### 10. `src/app/complete.rs` (Modify)

* At a new token, after the required parameters are filled, offer the
  optional names (`by=`, `top=`, `agg=`).
* After `name=`, complete by `Signature::param(name).kind`. This reuses the
  `Arg::Pairs` path (lines 216-223).
* After a comma in an `Arg::Columns` value, complete the next column. This
  reuses lines 186-189.

#### 11. Tests and goldens (Modify)

* `src/action/tests.rs`: add round-trip cases with:
  * several `by` columns;
  * `top=2`;
  * `agg=sum`;
  * a column named `a=b`;
  * a column `eating out`.
* `src/action/props.rs`: the strategies generate lists of 1 to 3 names and
  `top` values. A name with a comma must give `to_ex` = `None`.
* `src/app/scenario/display.rs`: rewrite the old forms. Add `Harness` tests:
  * `:line date price by=store,model top=2` draws 3 series (2 groups and
    `other`);
  * `:bar name sum agg=mean`, on a sheet with a column named `sum`, plots
    the column `sum`;
  * `:map lon lat by=a,b` colours by the combined label.
* `docs/index.html`: rewrite the chart examples. Lines 555 (`:line … "eating
  out" …`), 807 (`:plot x y z`) and 811 (`:bar label a b`, `:bar region
  amount sum`) become, for example, `:line week groceries,"eating
  out",transport` and `:bar region amount agg=sum`. Add the grammar paragraph
  (positional first, named after, lists with commas, quoting).
* Run `UPDATE_GOLDEN=1 just test golden_guide_screens` to regenerate the ex
  table.
* `docs/subsystems/display.md`: the sections "Line plot: `:line` (S-71 §2)",
  "Map: `:map`" and "Bar charts: `:bar`" get the grammar and the group rules,
  with "(S-85)" added to each heading.
* `docs/subsystems/analysis.md`: the section "Plot groups" (S-77) gets
  `by=` with several columns and `top=`.

### Phase 3: Pivot and melt

#### 12. `src/action.rs`, `src/exline.rs`, `src/action/ex.rs`, `src/exline/signatures.rs` (Modify)

* `Pivot.index` becomes `Vec<String>`.
* The `pivot`, `melt` and `unpivot` arms call `args::bind`.
* Delete the `--` split.
* `"melt" if rest.is_empty()` stays `Melt`.
* `to_ex` for both commands, following the item 5 rule.
* Usage lines:
  * `:pivot <index,…> <on> <values> [agg=<agg>]`;
  * `:melt <on,…> [index=<col,…>]` (the same for `:unpivot`).

#### 13. `src/sheet/origin.rs`, `src/sheet/reshape.rs`, `src/sheet/refresh.rs`, `src/sheet/edit.rs`, `src/sheet/mod.rs`, `src/export/derived.rs`, `src/session.rs` (Modify)

* `Derivation::Pivot.index`: `String` becomes `Vec<String>`.
* `reads()` returns every index column.
* `pivot_from` passes `&index` to `pivot_df`, and names the sheet
  `pivot(a,b×on→values)`.
* `refresh.rs`, `edit.rs`, `mod.rs` and `export/derived.rs` pass the slice.
* The Polars export writes `index=[…]`.
* `session.rs` writes `Action::Pivot` through `to_ex`.

#### 14. `src/app/actions/sheets.rs`, `src/app/input.rs`, `src/app.rs`, `src/app/jobs.rs` (Modify)

* `open_pivot` takes `index: &[String]`.
* `lua_pivot` groups by every index column.
* `refresh_pivot_preview` calls `args::bind`. If the error is
  `missing <param>`, it shows that text as its hint. Otherwise it keeps its
  half-typed-column check and its run.
* `PIVOT_USAGE` (`src/app.rs`) becomes `usage_of("pivot")`. `jobs.rs:108`
  uses it.

#### 15. Tests and goldens (Modify)

* `src/sheet/tests.rs` (lines 87 and 569): pass `&[index]`.
* `src/app/scenario/reshape.rs`, `src/app/scenario/view.rs:171` and
  `src/app/scenario/lua.rs:17`: rewrite to `agg=`.
* `src/app/scenario/sheets.rs:407-425` (the pivot preview): update the hint
  text.
* New `Harness` tests:
  * `:pivot store,model month amt agg=sum`, with two index columns;
  * `:melt jan,feb index=id`.
* `src/app/generated.rs` and `src/app/generated/relations.rs`: build `Pivot`
  with `index: vec![…]`.
* Golden scripts:
  * rewrite `pivot a b c d` to `pivot a b c agg=d` in `docs-wf-budget`,
    `docs-wf-join`, `docs-wf-tickets`, `docs-wf-report`, `pivot-sum`,
    `pivot-negative-zero` and `pivot-index-on-null`;
  * rewrite `unpivot a,b -- k` to `unpivot a,b index=k` in `unpivot` and
    `unpivot-mixed`;
  * `docs-pivot-prompt` keeps its script, and its screen changes only if
    the hint text changes.
* `docs/index.html`: rewrite line 555 (`:pivot week category spent sum`) and
  line 776 (`:unpivot a,b -- id`).
* `docs/subsystems/analysis.md`: the section "Pivot and melt (S-07, S-35 B)"
  gets `index` lists, `agg=` and `index=`, with S-85 added to its heading.
* `docs/subsystems/core.md:138` and `docs/subsystems/perf.md:270`: update
  the `Derivation::Pivot` and `pivot_from` signatures.

### Phase 4: Spec bookkeeping

#### 16. `docs/specs/S-82-alpha-finish-line.md`, `docs/specs/README.md`, `docs/tasks.md` (Modify)

* S-82: add S-85 and S-86 to the public-alpha requirements.
* `docs/specs/README.md`: S-85 is already listed. Add S-86 and S-87 under
  "Not drafted".
* `docs/tasks.md`: add S-85 and S-86 rows under the public alpha, and an
  S-87 row under Later.

This spec file is committed before Phase 1. When S-85 ships, its content is
already in `display.md` and `analysis.md`, and a follow-up commit deletes the
file.

### Verification Plan

* After each phase, these exit 0:
  * `just check-fast`;
  * `just test golden`;
  * `just test generated`;
  * `just test vd_replay`.
* The `vd_replay:` line shows the same PASS count as on master.
* `just test exline::args` runs the parser tests.
* `just test to_ex` runs the round trip, with the property test.
* `just check` exits 0 before the PR.
