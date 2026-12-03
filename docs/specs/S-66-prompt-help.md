# S-66 — One description per prompt and command: completion, help, preview

Status: **shipped 2026-12-03** (§2–§6; see §9 for what differs from the plan).
Depends on: S-63 (completion menu, previews, hint line), S-18 D6 (`vd.command`),
`fix/aggregator-footer` (the `+` completion, 7a9cb68).

## 1. Why

S-63 added completion and previews, but each prompt is described in three places:

- `app.rs`: the label (`Prompt` → `"choose aggregators: "`).
- `app/input.rs`: the completion context (`Prompt` → `Context`).
- `app/preview.rs`: the preview (`Prompt` → a preview function).

The `:` line has the same split. `exline.rs` parses each command and holds its usage
text. `app/complete.rs` `arg_kind` holds a second table of argument kinds. A command
missing from `arg_kind` completes its arguments as column names.

Result: coverage is uneven. Of 25 prompt kinds, 6 complete (7 with the `+` completion
on `fix/aggregator-footer`), 11 preview, and none shows what it takes before you type. `D` asks for a path and does not complete paths. A Lua command
(`vd.command(name, fn)`) has no help, no usage and no argument kinds. A Lua aggregator
(`vd.register_aggregator`) does not show in the `+` menu.

VisiData gives each `vd.input` a `type` (its history list), a `completer` and a `help`
text (`help=vd.help_regex`, `vd.help_aggregators`). This spec gives vdrs one description
per prompt and per command, and lets Lua describe its commands the same way.

This spec changes no key and no binding.

## 2. Prompt table (Rust)

A new module `src/app/prompts.rs` holds one function:

```rust
pub(super) struct PromptSpec {
    pub label: &'static str,
    pub complete: Option<Context>,
    pub preview: Option<Preview>,
    /// The dim line while the prompt is empty: what the prompt takes.
    pub help: &'static str,
    pub history: History,
}

pub(super) fn spec(p: Prompt) -> PromptSpec { match p { … } }
```

- The `match` has no `_` arm, so a new `Prompt` variant does not compile until it has a
  spec.
- `label`, the `input.rs` context map and the `preview.rs` dispatch read `spec`. The three
  old matches go.
- `Preview` names the preview functions that `preview.rs` has today (`Scan`, `Expr`,
  `Subst`, `Capture`, `GoCol`, `ExUsage`) and the new ones in §5.
- A test checks that every prompt has a non-empty `help`.

Step 1 of the plan moves the code and changes no behaviour.

## 3. Command signatures (Rust)

`exline.rs` gets one table, next to the parser:

```rust
pub struct Signature {
    pub name: &'static str,
    pub usage: &'static str,
    pub help: &'static str,
    pub args: &'static [Arg],
}

pub enum Arg {
    Column, Columns, Path, Source, OptionName, OptionValue, Aggregator, Expr,
    Values, Number, Text,
    /// `key=<column>` (`:addcol-agg by=`).
    Pairs(&'static [&'static str]),
    OneOf(&'static [&'static str]),
    /// The kind repeats for every later argument.
    Rest(&'static Arg),
}
```

- A `Signature` exists for each name in `COMMANDS` (the commands that take arguments).
  An action from `Action::NAMED` takes no arguments and needs none: its help is its key's
  description.
- `parse` takes the usage text from the `Signature`. An arm keeps an error of its own
  when it says more than the usage (`:diff needs a file; stdin can't be reopened`).
- `complete.rs` reads `args` and loses `arg_kind`.
- A command bound to a key takes its `help` from the key's description, so the text is
  not written twice. A command with no key writes its own `help`.
- A test checks that every name in `COMMANDS` has a `Signature`, and that no `Signature`
  names a command that `parse` rejects as unknown.

The `:` menu note becomes `key · help`, cut to the menu width. Today it shows the key only.

## 4. Shared behaviour

- **Help line.** While the prompt text is empty, the note slot (where the preview shows)
  shows `help`. On the `:` line, after the command name and a blank, it shows the usage.
  Today the usage shows only while the text fails to parse.
- **New completion kinds.**
  - `Path`: the same as `:open`.
  - `OptionValue`: `true`/`false` for a bool, the choices of `Kind::Choice`, the current
    value otherwise.
  - `OneOf`: the listed words (step 2).
  - `Source`: the sheet names on the stack, then paths. Paths only until step 4.
  - `Values`: distinct values of the cursor column over the whole view, at most 200, most
    frequent first. The loaded window holds 1024 rows, so its values would skew on a big
    file. A prompt that completes values starts a background job when it opens
    (`value_counts` on the view plan). The result stays cached per sheet revision and
    column. Until the job lands, Tab lists the window's values and the menu title says
    `(first 1024 rows)`. A regex prompt writes each value through `regex::escape`.
  - `Column` after a sign: `:sort -am<Tab>` keeps the `-`.
  - `Number`: no candidates. `:cursor` arg 1 completes columns today; it gets `Number`.
  - `Columns`: comma-separated column names. The word after the last comma completes.
- **History per kind** (step 7, decided 2026-12-03). Today only `:` has history (`↑` `↓`). VisiData
  keeps one list per input `type`. vdrs gets five kinds: `Ex`, `Regex`, `Expr`, `Path`,
  `Value`. Every kind but `Value` persists in `$XDG_STATE_HOME/vdrs/history/<kind>` (§8).

## 5. Review by command group

Columns: what Tab completes, the help line, the preview, and the history kind.
**New** marks a change from today.

### 5.1 Navigation

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `c` | columns | `regex on column names` | moves the cursor | Regex |
| `zc` | none | `column number; negative counts from the end` | **New:** moves the cursor, as `c` | none |
| `:cursor <row> [column]` | arg 2: column | usage | usage | Ex |

### 5.2 Search

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `/` `?` | **New:** values, escaped | `regex on <column>` | `match 3 of 120` | **New:** Regex |
| `g/` `g?` | none | `regex on every visible column` | `match 3 of 120` | Regex |
| `z/` `z?` | columns | `SQL predicate, e.g. amt > 100` | `match 3 of 120` | Expr |
| `r` | **New:** values of the first key column | `regex on the key columns` | **New:** `match 3 of 120` | Regex |
| `:hits <regex>` | none | usage | usage | Ex |

### 5.3 Select and filter

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `\|` `\` | **New:** values, escaped | `regex on <column>` | `would select 42` | Regex |
| `g\|` `g\` | none | `regex on any visible column` | `would select 42` | Regex |
| `z\|` `z\` | columns | `SQL predicate` | `would select 42` | Expr |
| `gz\|` | **New:** values, escaped | `regex; rows that don't match go` | `would keep 42 of 1000` | Regex |
| `:select`, `:filter`, `:select-ids` | **New:** expr (columns today); column then none; none | usage | usage | Ex |

### 5.4 Columns

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `^` rename | **New:** the current name | `new name for <column>` | **New:** `name taken` when another column has it | none |
| `za` | none | `name of the empty column` | **New:** `name taken` | none |
| `=` | columns | `SQL expression, e.g. amt * 2` | 5 values and the type | Expr |
| `;` | none | `regex with groups; a column per group` | the cursor cell's groups | Regex |
| `*` `g*` `gz*` | none | `search/replace (regex/text)` | the cursor cell before → after | Regex |
| `zH` `zL` | none | `places to slide` | **New:** `→ after <column>` | none |
| `z_` `gz_` | none | `width in characters` | none | none |
| `:type` | **New:** `OneOf` the `:type` names (step 2) | usage | usage (dropped 2026-12-03: a cast reads the source, so a preview needs a scan job; `U` undoes a wrong cast) | Ex |
| `:sort`, `:order`, `:hide` | columns | usage | usage | Ex |
| `:color`, `:scale`, `:databar`, `:precision` | column, then expr / none | usage | usage | Ex |

### 5.5 Edit cells and rows

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `e` | **New:** values; if the text is still the prefill, Tab clears it first and lists every value | `new value; Esc keeps the cell` | none | **New:** Value |
| `ge` | **New:** values | `value for <column> in N selected rows` | **New:** `would set N rows` | Value |
| `g=` | columns | `SQL expression for the selected rows` | 5 values and the type | Expr |
| `ga` | none | `number of blank rows to add` | none | none |
| `zn` | none | `note text; empty deletes the note` | none | none |
| `:setcol`, `:setexpr` | values; expr | usage | usage | Ex |

### 5.6 Aggregation

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `+` `g+` `z+` | aggregators with notes (7a9cb68); **New:** Lua aggregators too | `aggregator names, blank between` | **New:** `sum = 3,503.5 · max = 2,500.5` over the view (a scan job), only for names a blank has finished | none |
| `:aggregate`, `:addcol-aggregate` | aggregators | usage | usage | Ex |
| `:addcol-agg` | arg 2: aggregator, then `by=` `desc=` `over=` `cast=` with a column after `=` | usage | usage | Ex |
| `:pivot`, `:unpivot` | columns; `Columns` | usage | the pivot panel; usage | Ex |

### 5.7 Structure

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `z(` `gz(` | none | `levels to expand; 0: all the way` | **New:** `→ 12 new columns` (from the schema, no scan) | none |
| `:expand` | none | usage | usage | Ex |

### 5.8 Files and sheets

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `D` | **New:** paths | `file to compare with, by key columns` | **New:** `no such file` | **New:** Path |
| `:open`, `:save`, `:save-all`, `:tail`, `:source`, `:export`, `:mksession` | paths; **New:** `:open` arg 2: formats | usage | usage | Ex |
| `:diff` | paths, then `Columns` | usage | usage | Ex |
| `:join` | **New:** `Source`, then `Columns`, then `OneOf` modes | usage | usage | Ex |
| `:join-all` | **New:** `OneOf` modes | usage | usage | Ex |
| `:lookup` | **New:** `Source`, then columns | usage | usage | Ex |
| `:patch` | **New:** `OneOf(cells, rows)`, then column, path | usage | usage | Ex |
| `:sql`, `:exec-sql` | expr | usage | usage | Ex |

### 5.9 Options, config and macros

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `:set <option> [value]` | options; **New:** arg 2: OptionValue | usage | **New:** after the name: `now 40 (default 40, from init.lua) — help` | Ex |
| `:trust` | **New:** `OneOf(view, off)` | usage | usage | Ex |
| `m` macro key | none | `key for the macro, e.g. <F5>; empty discards` | **New:** `replaces the macro on <F5>` when the key has one | none |

### 5.10 Plot

| Prompt / command | Complete | Help | Preview | History |
|---|---|---|---|---|
| `:plot`, `:hist` | columns; none | usage | usage | Ex |

### 5.11 Not changed

- `g/` and `g|` match every column, so they complete no values.
- `z_`, `ga` and `zn` take a number or free text. A help line is enough.
- No prompt preview runs Lua.

## 6. Lua

### 6.1 `vd.command`

An optional third argument describes the command:

```lua
vd.command("tag", function(args) ... end, {
  help  = "tag the row with a label",
  usage = ":tag <label> [column]",
  args  = { "values", "column" },
  complete = function(word, index)
    return { { "urgent", "red" }, { "later", "" } }
  end,
})
```

- `help` shows in the `:` menu note and on the help line.
- `usage` shows on the help line after the name.
- `args` names an `Arg` kind per position, in snake case: `column`, `columns`, `path`,
  `option`, `aggregator`, `expr`, `type`, `sheet`, `values`, `number`, `text`. A table of
  strings is `OneOf`. The last kind repeats.
- `complete(word, index)` returns candidates for argument `index` (1-based). A candidate
  is a string or a `{ text, note }` pair. If both `args` and `complete` are set, the
  function wins.
- `complete` runs on the UI thread, once per Tab. An error shows as a toast and the menu
  stays closed.
- An unknown key or `args` name is an error when the config loads.
- `vd.command(name, fn)` works as today: no help, columns as arguments.

### 6.2 `vd.register_aggregator`

An optional third argument `{ help = "…" }`. The `+` menu lists Lua aggregators after
the built-in ones, with their help as the note.

### 6.3 Not added

- Lua previews: a preview runs at every key press. Add one when a plugin needs it.
- Lua changes to built-in prompt help: change the Rust table.

## 7. Plan

1. Prompt table (§2), no behaviour change. — verify: `just check`; the test that
   every prompt has help.
2. Command signatures (§3); `arg_kind` goes. — verify: the test that every command has
   a signature; the `complete.rs` tests pass unchanged.
3. Help line (§4). — verify: Harness tests: `+` shows its help before typing; `:set `
   shows the usage.
4. New completion kinds (§4) and the **New** completions of §5. — verify: a
   `complete.rs` unit test per kind; Harness tests for `D` paths, `:set keymap <Tab>`
   and `/` values.
5. The **New** previews of §5, one commit per group. — verify: a Harness test each.
6. Lua (§6). — verify: `plugins/tests.rs`: `vd.command` with `args` and with
   `complete`; a bad `args` name; a Lua aggregator in the `+` menu.
7. History per kind (§4). — verify: Harness test: `/` then `↑`
   shows the last search.
8. Guide (prompt section, Lua section), S-15. — verify: `just check`.

## 8. Decisions (2026-12-03)

- History on disk: every kind persists in `$XDG_STATE_HOME/vdrs/history/<kind>`, except
  `Value`. `Value` history holds cell contents, so it lives in memory for the session only.
- History per kind: yes (step 7).
- `e` and values: if the text is still the prefill, Tab clears it first, then lists
  every value. After an edit, Tab completes the typed text.
- The `+` preview runs only for the names before the last blank. Typing inside a name
  starts no scan.

## 9. Shipped (2026-12-03)

- Code: `app/prompts.rs` (prompt table, `HistoryKind`), `exline/signatures.rs` (command
  signatures), `app/complete.rs` (kinds, sources), `app/preview.rs` (previews),
  `plugins.rs` and `plugins/api.rs` (`vd.command` options, aggregator help).
- `Arg` differs from §3: `OptionName` (Rust's `Option` clashes), `Source` (a sheet or a
  file) in place of `Sheet`, `OneOf(TYPES)` in place of `Type`, and `Pairs` for
  `:addcol-agg`'s `by=` `desc=` `over=` `cast=`.
- `:type` has no cast preview (§5.4): the cast reads the source, so it needs a scan job,
  and `U` undoes a wrong cast.
- Steps 4 and 6 landed in one commit: they share `complete::Sources`.
- Step 5 landed in one commit, not one per group.
- Found on the way: `:aggregate` completion split names on commas, which the parser
  rejects (now blanks); six commands (`:trust`, `:validate`, `:lookup`, `:exec-sql`,
  `:macros`, `:options`) were missing from completion; a status line with a control
  character (a Lua traceback) underflowed in `plugins/bars.rs` `compose`.
