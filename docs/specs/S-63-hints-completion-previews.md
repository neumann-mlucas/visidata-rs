# S-63 — Hints, completion and prompt previews

Status: **shipped 2026-11-30** (§2–§6).
Depends on: S-04 (keymap), S-37 P0d (`menu.tsv`), S-40 D (bars), S-07 (`:pivot` preview).

## 1. Why

The default keys are VisiData's and stay so (S-26 §0). Most of them follow a grammar:
the prefix sets the scope, and the letter sets the verb. The screen does not teach that grammar:

- After `g`, the which-key popup lists 61 chords in one unsorted box, 44 cells wide. The
  terminal cuts the box at its height, so most chords never show.
- The status line is empty in normal use. Only visual mode and plot mode show key hints.
- An unbound key says `no binding: x` and nothing more.
- `:` completes command names only. The candidates show in one dim line, at most 12.
- Prompts show a bare label. Only `:pivot` shows what Enter will do.

This spec changes what the screen shows. It adds no default key and changes no binding.

## 2. Which-key popup (A)

- **Groups.** Each candidate goes under the first segment of its VisiData menu path
  (`keymap::menu_path`): File, Edit, View, Column, Row, Data, Plot, System, Help. A chord
  without a menu path goes under `Other`. Groups keep the menu order.
- **One row per next key.** The popup shows the chord that wins (the last declaration).
  If the next key only starts longer chords, its row reads `z → +3 more` (a sub-prefix).
- **Columns and pages.** The popup takes up to the full width of the sheet area and up to
  two thirds of its height. Groups flow down, then into the next column. If they do not fit,
  `<PgDn>` and `<PgUp>` turn the page. The footer shows `page 1/2`.
- **Title.** The keys typed so far and what the prefix means:
  `g = all / selected rows`, `z = cell, or ask for a number`, `gz = column of selected rows`.
- **Delay.** Option `which_key_delay` (milliseconds, default 0) holds the popup back. A key
  typed before the delay ends skips the popup.

## 3. Hint line (B, C)

The left side of the status line shows a hint when nothing else owns it: no prompt, no toast,
no count, no pending key, no job, no visual or plot mode, no selection stats. Option
`disp_hints` (default `true`) turns hints off.

- **Siblings (B).** After a chord that has `g`, `z` or `gz` forms, the line names them. After
  `y`: `y row · gy selected · zy cell · gzy column of selected`. The hint lasts until the
  next key.
- **Context (C).** Otherwise the line shows the 4–5 keys that matter for the sheet kind
  and the cursor:

| Where | Hint |
|---|---|
| freq sheet | `Enter rows of bin · gEnter rows of selected · zEnter rows outside · q back` |
| columns sheet | `s select · g! key selected · g# int · g~ text · g@ date · q back` |
| sheets list | `Enter open · q back` |
| describe sheet | `zs select the cell's rows · q back` |
| struct or list column | `( expand · z( depth · zM unfurl` |
| empty sheet | `a add row · o open · zC-h keys` |
| first screen, before any command | `F freq · [ sort · / search · s select · = new column · zC-h keys` |

Other sheets show no hint after the first command: S-54 removed a fixed hint from every
screen, and the selection stats own the line while rows are selected. Siblings do not
show after a cursor motion, or after a command that opened or closed a sheet: that sheet's
hint shows instead.

The key text comes from the keymap, not from fixed strings. If a user rebinds a key, the
hint shows the new key. If nothing binds the action, the hint drops it.

## 4. Did you mean (D)

A miss names up to three bound chords near the typed sequence: the same last key under
another prefix, then the same keys with a different case.
`no binding: g X — did you mean gx, X? (z F1: all keys)`.

## 5. Completion (E)

- **Popup.** Tab in the `:` prompt opens a menu above the status line: one row per candidate
  with its key and description. `<Tab>` and `<S-Tab>` move through it and write the
  candidate into the line. Any other key closes the menu and edits the line.
- **Arguments.** The word under the cursor after the command name completes by kind:

| Kind | Commands | Candidates |
|---|---|---|
| option | `:set` (first argument) | option names |
| path | `:open` `:save` `:w` `:write` `:tail` `:diff` `:source` `:export` `:save-all` `:mksession` | files in the typed directory |
| expression | `:derive` `:filter-expr` `:setexpr` `:sql` | the identifier before the cursor, as columns |
| aggregator | `:aggregate` | aggregator names |
| column | any other argument | the active sheet's visible columns |

- **Expression prompts.** Tab in `=`, `g=`, `z|`, `z\`, `z/`, `z?` and `:filter-expr`
  completes the column name under the cursor. A name that is not a plain identifier gets
  double quotes, as SQL wants.
- **Column prompts.** Tab in `c` (column by regex) completes a column name.
- **Aggregator prompt.** Tab in `+`, `g+` and `z+` completes the aggregator name after
  the last blank. Each menu row says what the aggregator gives (added 2026-12-02).

## 6. Prompt previews (F)

A preview never changes the sheet's data and never adds an undo step or a jump. The
preview shows as a dim note after the prompt text. A search and `c` move the cursor;
`<Esc>` and `<CR>` put it back where the prompt opened first, so `<CR>` lands on the
match the preview showed. A scan of the whole view runs as a background job. A cancelled
job's scan still runs to its end, so at most one scan runs: a key typed meanwhile
waits for it, then the scan for the latest text starts. Until the job lands, the note shows `…`. `app/preview.rs` holds it.

| Prompt | Preview |
|---|---|
| `/` `?` `g/` `g?` `z/` `z?` | the cursor moves to the first match after the origin; `match 3 of 120` |
| `\|` `\` `g\|` `g\` `z\|` `z\` | `would select 42` (`would unselect 42`) |
| `gz\|` (filter) | `would keep 42 of 1000` |
| `=` `g=` | `→ 3, 6, 9, 12, 15, … (i)`: the values for five rows from the cursor, and the type |
| `*` `g*` `gz*` | the cursor cell: `name_1 → N_1` |
| `;` | the cursor cell's groups: `→ name \| 1` |
| `c` | the cursor moves to the first column that matches |
| `:` | the usage of the typed command while it doesn't parse: `:addcol <name>` |

A bad regex or expression shows its error in place of the note.

Changed from the draft (2026-11-30): previews are notes on the status line. Ghost
columns, row marks and `old → new` on every cell need a preview layer in `SheetWidget`;
the notes give the same answer for less code. `ge` (a literal value) has no preview.

## 7. Plan

1. Which-key: groups, one row per next key, sub-prefixes, columns, pages, title,
   `which_key_delay`. — verify: Harness test after `g` on a 24-row screen shows every
   group header and `page 1/2`; a unit test for grouping and shadowed chords.
2. Hint line: siblings and context; `disp_hints`. — verify: Harness tests for `y`, a freq
   sheet, the columns sheet, a rebound key, `disp_hints false`.
3. Did you mean. — verify: Harness test for `gX`.
4. Completion popup and argument kinds. — verify: Harness tests for `:sort <Tab>`,
   `:set dis<Tab>`, `:open docs/fix<Tab>`, `= "a b"`.
5. Previews, one commit per row of §6. — verify: a Harness test each; `<Esc>` restores
   the cursor and the undo depth stays the same.
6. Guide prose and S-15 rows in the same commit as each part. — verify: `just check`.

## 8. Out of scope

- A mnemonic leader profile (`<Space>` tree). The user reviews the mapping design first.
- Live previews of `zH` `zL` slides and `z_` widths: these already apply in one key and undo.
- A which-key popup in the input layer.
- A text filter inside the which-key popup: every printable key after `g` or `z` is a
  chord (`g/` searches), so the popup has no free key for it. `:` with Tab finds commands by name.
