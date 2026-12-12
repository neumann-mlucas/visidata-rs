# S-69 — VisiData v3.x features

Status: **partly built 2026-12-05**: tier 1, the options and `type-decimal`, `open-url`, `select-first`, `reload-rows`, `addcol-histogram`, `addcol-sparkline` (§6). §7: `addcol-source` and colour from a column built 2026-12-11, `rename_cascade` not needed; IP types not built.
Depends on: S-27 (`:color`, `:databar`), S-36 B (number formats, `fmtstr`), S-63 (prompts), S-65
(options, `clean_names`), S-66 (prompt history), S-68 (key rules).

## 1. Why

VisiData v3.0–v3.5 (2023-12 → 2026-10) added commands and options that vdrs does not
have (`docs/visidata-parity.md` §2.2). This spec checks each one against VisiData
`develop` @ `68d8ac31` and gives each a vdrs design and a cost.

Already in vdrs, so not in this spec:

- Input history per prompt (3.4): S-66.
- Tab completion of paths in open and save prompts (3.5): S-63, S-66.
- `resize-col-max-all`: `g_` (S-61).
- `memo-aggregate`: `z+`.
- `type-datetime`: `@` keeps the time (golden `date-keeps-time`).
- A data bar in a cell: `:databar` (S-27 B).

## 2. Rules

As S-68 §2. Most of these commands have no default key in VisiData. They get an ex
name (the longname) and a row in the command palette, no key.

## 3. Commands

Cost is in days, with the test, the guide row and the replay translation.

### 3.1 Tier 1: high value

| Longname | Version | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `undo-redo-input` (`zU`), `redo-input` | 3.5 | Undoes the last command and opens its prompt again with the old input, so a typo is fixed without retyping. | The undo tree keeps each step's `Action`. `zU` undoes, then opens the prompt of that action with `to_ex` input. | 0.5 |
| `name=expr` in `=` | 3.4 | `=` with `total=qty*amt` names the new column. | In the `=` prompt, a leading `name=` that parses as an identifier becomes the name. `:derive` already takes `name = expr`. | 0.25 |
| `highlight_search` option | 3.4 | Shows every match of the last `/` search on screen. | The renderer marks matches in the drawn cells only (window, not file). Default on, as VisiData. | 1 |
| `select-equal-selected` | 3.x | Selects every row whose value in the current column appears in an already selected row. | `is_in` over the selected rows' distinct values. | 0.5 |
| `clean-names` | 3.x | Turns every column name into an identifier: `First Name` → `first_name`. | One `RenameCol` per column, one undo step. S-65's `clean_names` option runs it at open. | 0.25 |

### 3.2 Tier 2: types

| Longname | Version | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `type-decimal` | 3.5 | Exact decimal numbers. Reads accounting negatives: `(12.34)` → −12.34, and `$`. | Polars `Decimal` with scale from the data. A text pre-pass maps `(x)` to `-x`. VisiData PR #3273 (open) fixes `$(12.34)`; match that. | 1 |
| `type-url`, `open-url` | 3.x | Marks a column as links; opens the cursor value in `$BROWSER`. | `open-url` reuses `zo` (`OpenCellFile`) with `xdg-open` / `open`. `type-url` styles the column. | 0.5 |
| `type-ipaddr`, `type-ipnet`, `select-supernets` | 3.x | IP address and network types that sort and compare as numbers. Selects rows whose network holds an address. | No Polars IP type. Store as text; sort by a hidden key (`u128` of the address). `select-supernets` as a Rust predicate over the column. | 1.5 |

### 3.3 Tier 3: display and helpers

| Longname | Version | What it does | vdrs design | Cost |
|---|---|---|---|---|
| `addcol-histogram` | 3.x | Adds a column of `*` bars, as long as the value. | `:databar` draws a bar in the cell already. Add the column form as text (`disp_histogram` char), so it saves and exports. | 0.25 |
| `addcol-sparkline` | 3.x | Adds a column with a sparkline over the numeric columns of each row (`▁▂▃▄▅▆▇`). | `concat_list` of the numeric columns, then a Rust map to the bar characters. | 0.5 |
| `color-cell-from-col`, `color-row-from-col` | 3.5 | Colors a cell or the whole row with the color name held in another column. | A new `:color` source: the style comes from a column, not a constant. Same `View.formats` path (S-27 A). | 1 |
| `addcol-source` | 3.x | Copies the current column to the source sheet. | Only for derived sheets with a source plan (freq, pivot, join). Adds the column's expression to the parent. | 0.5 |
| `select-first` | 3.x | On a freq sheet: selects the first source row of each bin. | The bin's row ids are known (S-52); take the minimum per bin. | 0.25 |
| `reload-rows` (`zCtrl+R`) | 3.x | Reloads the rows and keeps the columns as they are (types, widths, added columns). | `<C-r>` already keeps the plan. Bind the alias. | 0.1 |
| `setcol-fake` | 3.x | Replaces the selected cells of the current column with fake data of a type: name, email, address, phone. | §4. | 1 |

### 3.4 Options

| Option | What it does | vdrs design | Cost |
|---|---|---|---|
| `regex_skip` | Skips the lines that match a regex in text sources (`#` comment lines). | A pre-pass like the blank-line scan (S-49), only when set. | 0.5 |
| `rename_cascade` | A rename also renames the column inside expressions that use it. | `sqlparser` already rewrites expressions for `:export`. Use the same visitor on `Derive` and filter steps. | 1 |
| `json_ensure_ascii` | `\u` escapes for non-ASCII text in saved JSON. | `serde_json` writer with an escaping formatter. Default true, as VisiData. | 0.25 |

### 3.5 Out

- `sort-selected-asc/desc`: in VisiData's `experimental/` directory, not a default feature.
- `s3_version_aware`, the API loaders, `pcap_*`: see S-67 and S-15 §2.

## 4. `setcol-fake`

VisiData calls the Python `faker` library with a provider name (`name`, `email`,
`address`, …) for each selected row.

Options for vdrs:

- **A. The `fake` crate** (fake-rs). It has the common generators (names, emails,
  addresses, phone numbers, company names, lorem text, dates, UUIDs) and locales. It
  needs `rand`. A seed option (`fake_seed`) makes the output repeatable for tests.
  Behind a cargo feature `fake` that is off by default, so the base binary does not
  grow.
- **B. Lua only.** A guide recipe: a `vd.command` that fills the column from a Lua
  table of names. No dependency, but every user writes the generators.

Recommendation: A behind the feature. The prompt completes the generator names.

## 5. Plan

1. Tier 1. — verify: a Harness test per command; `zU` after a `|` with a typo.
2. Options §3.4. — verify: reader test for `regex_skip`; an undo test for a cascaded
   rename; a golden save for `json_ensure_ascii`.
3. Tier 2. — verify: golden cases for decimal and IP sort order.
4. Tier 3 and §4. — verify: Harness tests; `setcol-fake` with a fixed seed.
5. Guide and S-15 after each step. — verify: `just check`.

Estimates: tier 1, 2.5 days; options, 1.75 days; tier 2, 3 days; tier 3 and §4, 3.5 days.

## 6. As built

- `name=expr` in `=`: already in vdrs before this spec (`derive_input`). A name that is
  already a column keeps the whole text as the expression.
- `select-equal-selected`: compares values as text, as `,` does. Nulls match nulls.
- `clean-names`: VisiData's `cleanName`. `\w` is Unicode in Python; vdrs keeps letters and
  digits of any script. A cleaned name that is already a column stops the renames there.
- `reload-rows` (`zCtrl+R`): reads the file again. Steps on columns stay. Steps on rows by
  id go: cell edits, added and deleted rows, row-scoped replaces. The selection and the
  undo history go too. A derived sheet refuses it: `Ctrl+R` refreshes those.
- `zU` and `redo-input`: the app keeps the last prompt submitted, its text, and the undo
  state before it ran. If that state is current after the undo, the prompt opens with the
  text. Otherwise a toast says the change didn't come from a prompt. vdrs keeps one input,
  not one per undo state.
- `select-first`: per bin, the first row of the source sheet in its view order. The bins
  are the freq sheet's rows in its view, so a filter on the freq sheet limits them.
- `addcol-histogram` and `addcol-sparkline` add `Derive` steps, so they save, replay and
  export. The histogram is 20 bars wide at the column's largest value and empty at its
  smallest (VisiData divides the value, not its distance from the smallest, by the range).
  The bounds are read once: a later edit doesn't rescale it. A sparkline cell is empty for
  a null; a row of equal values is all `▁`.
- `regex_skip` applies to CSV and TSV opens. vdrs writes the kept lines to a tempfile and
  reads that. The regex is Rust syntax, anchored at the line start, case ignored (VisiData's
  default `regex_flags` is `I`). A quoted cell's inner line can match. `:export` refuses a
  sheet read this way. JSON and JSON Lines already skip `#` and `//` lines.
- `json_ensure_ascii` is on by default, as VisiData. A save escapes every non-ASCII
  character in the JSON text that Polars writes.
- `open-url` runs `$BROWSER` through `sh -c`, so the variable may hold arguments. vdrs
  reads `$BROWSER` at start. It doesn't fall back to `xdg-open`, as VisiData doesn't.
  `type-url` is not built: its only effect in VisiData is a mouse click that opens the URL.
- `highlight_search` marks matches in the drawn cells only. A `/` search marks the cursor
  column, which `n` searches in vdrs; VisiData marks the column the search started in.
  `highlight-clear` stops the marks and keeps `n`. `highlight-col` and `highlight-sheet`
  (a regex to mark without a search) are not built.
- `type-decimal` is `:type decimal`, a plan step. The scale is the most digits after the
  point in the column when the step is made, at most 18; a longer fraction rounds. It
  matches VisiData #3273 for `$(12.34)`: only `[0-9.+-()]` stays, then parentheses
  around the rest make it negative. No default key, as VisiData.

## 7. Not built yet

- `type-ipaddr`, `type-ipnet`, `select-supernets` (1.5 days): a hidden sort key and a Rust
  predicate, and both exports need them.
- ~~`color-cell-from-col`, `color-row-from-col`~~: built 2026-12-11. A `:color` rule
  whose style is `@<column>`; the window carries that column's text as each row's style.
- ~~`addcol-source`~~: built 2026-12-11. It copies an expression column (`=`) of any
  sheet with an open source sheet. VisiData copies any column object; vdrs has
  only the expression to copy.
- `rename_cascade`: not added (2026-12-11). VisiData evaluates an expression column
  against the column names of now, so a rename breaks it unless the option rewrites it.
  vdrs applies plan steps in order: a `Derive` made before a rename still reads the old
  name, and the view, `:mksession` and `:export` all keep working (checked with a
  Harness probe: `derive c = a + 1`, rename `a` to `z`).
- ~~The `clean_names` option at open~~: built in S-65 §3.1 (merged 2026-12-08).
- `setcol-fake` (§4): built with S-70 on its own branch.
- `type-url`: see §6.
