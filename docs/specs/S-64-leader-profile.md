# S-64: Leader profile

* **Author:** neumann-mlucas
* **Status:** Draft, revised after review
* **Date:** 2026-12-14
* **Supersedes:** the S-64 spec draft of 2026-12-01 and its 2026-12-02
  addendum (commits `537d2a8` and `1622648`).
* **Related:** S-26 and S-63 ([keys.md](../subsystems/keys.md),
  [prompts.md](../subsystems/prompts.md)), S-85 (chart arguments, in
  progress).

--------------------------------------------------------------------------------

## Overview

vdrs uses VisiData's default keys (S-26, [keys.md](../subsystems/keys.md)).
This design adds a second, opt-in way to reach the same commands: a menu of
plain letters behind `<Space>`. The user picks a noun first (file, rows,
cells, columns, sheets, view, plot, help), then a verb. The which-key popup
(S-63, [prompts.md](../subsystems/prompts.md)) shows each step and names the
key that runs the same command outside the menu.

The user turns the menu on with `vd.option("leader", "true")`. It combines
with the default keys and with the vim profile
(`vd.option("keymap", "vim")`). No default key changes.

Two bundled changes ship in the same PR. They do not depend on the menu:

* The vim profile uses the default meanings of `q`, `u`, `U` and `R`, and
  moves macro recording to `Q`.
* A new `line_column` action draws a line chart of the current column, and
  `.` and `g.` share its column choice.

## The Problem

* **Common commands need shifted symbols.** The casts (`# % ~ @ $`), select
  by regex (`|`, `\`), rename (`^`), key (`!`), aggregate (`+`), join (`&`),
  replace (`*`) and capture (`;`) all sit on symbol keys. Each one needs
  Shift, and the symbol has no link to the command name.
* **The `z` prefix has no single meaning.** `z` means "the cell" (`zy`), "ask
  for a number" (`zH`), "the SQL form" (`z|`) and "the opposite" (`z!`).
  Other `z` chords fit none of these (`zz`, `zo`, `zn`, `zM`, `zf`).
* **The `g` prefix has no single meaning.** `g` means "all or selected", but
  it also holds motions (`gg`, `gh`, `gl`) and unrelated commands (`gS`,
  `gm`, `gq`, `gZ`, `gP`).
* **The vim profile breaks shared meanings.** In the vim profile, `q` records
  a macro, `u` undoes and `R` is unbound. In the default keys and in
  VisiData, `q` goes back, `u` unselects and `R` redoes. In less, lazygit,
  k9s and yazi, `q` quits or goes back. A user who switches profiles must
  relearn `q`, `u`, `U` and `R`.
* **Terminal multiplexers take modifier keys.** Zellij's default preset takes
  `<C-g>`, `<C-s>`, `<C-q>` and `<C-b>`; tmux takes `<C-b>` (survey of
  2026-12-02, commit `1622648`). A command bound only to such a key cannot be
  reached under those tools.

S-63 shows the key grammar on screen. It does not make the grammar shorter or
more regular. The leader menu does: every leaf is a plain letter, and case
carries scope (Goal G2).

## Goals

* **G1. Reach every default command through plain letters.** With `leader`
  on, each action of the default sheet keys is a leaf in the tree, or is on
  the [Exclusion list](#exclusion-list). This includes every default `<C-…>`
  and `<A-…>` key. A test enforces this.
* **G2. Scope by case, never by state.** A lowercase leaf runs the command on
  the current row, column or cell. An uppercase leaf runs the `g` form
  (selected rows, all columns). When the command has no `g` form, uppercase
  runs its paired command: sort descending, paste before, unkey all,
  unselect. A few lowercase leaves run a command that exists only as a `g`
  form (`c v`, `e =`, `s d`, `f p`). A leaf never changes scope because rows
  are selected.
* **G3. Teach the keys.** The which-key row of each leaf names the key that
  runs the same command outside the leader, for example
  `r  rename current column  ^`. Under the vim profile, it names the vim
  key.
* **G4. Reach the four chart types from `<Space> p`.** Points (`p p`, `p P`),
  line (`p l`), bar (`p b`) and map (`p m`).
* **G5. Align the vim profile with shared meanings.** In the vim profile, `q`
  goes back, `Q` records a macro, `u` unselects, `U` undoes and `R` redoes.
  Vim `Q` hides the default `Q` (`quit_sheet_free`), which stays an ex
  command.

## Non-Goals

* **Changing any default key.** The leader adds a path. It does not replace
  or remove a default key.
* **A per-key option** (`vd.option("leader.c", …)`). `keymap` and `leader`
  are named sets. `vd.bind` in `init.lua` changes single keys after the sets.
* **A generated tree.** Each letter is chosen by hand. A test checks
  coverage, not the letter choice.
* **Leaves for the classes in the [Exclusion list](#exclusion-list).** The
  internal clipboard (`y`, `p`, `x`) has leaves. The system clipboard (`Y`,
  `zP` and others) does not. The clipboard shape commands of VisiData's
  `experimental/clipboard_shapes.py` are not built.
* **New `<C-…>` or `<A-…>` default keys.**
* **Column heuristics for bar and map charts.** `p b` and `p m` open the ex
  prompt with `bar ` or `map ` typed.

## Open Questions

### Open

* **Q1. Should a lone `<Space>` time out to the ex prompt?** Today a pending
  chord waits for the next key with no timeout
  ([keys.md](../subsystems/keys.md), "Dispatch"). `<Space><Space>` and `:`
  open the ex prompt. A timeout would need a delay of its own, because
  `which_key_delay` defaults to 0.

### Resolved

* **Q2. Two meanings of `u` (2026-12-13).** Vim `u` unselects (Part 4), so
  `u` has one meaning in the default keys and in the vim profile.
* **Q3. Vim `0` (2026-12-13, moot after Q10).** `0` stays a default key.
* **Q4. Migration for vim-profile users (2026-12-13).** The guide names the
  old and new vim keys. The project has no release notes file.
* **Q5. Shipping (2026-12-13).** One PR on `feat/s64-leader-profile`, one
  commit per part.
* **Q6. Modifier-key leaves (2026-12-13).** `<Space> s b` previous sheet
  (`<C-^>`), `<Space> s x` cancel this sheet's jobs (`<C-c>`), `<Space> s X`
  cancel all jobs (`g <C-c>`). Redraw (`<C-l>`) and suspend (`<C-z>`) stay
  ex only.
* **Q7. `<Space> p h` (2026-12-14).** Dropped. The old draft mapped it to
  `:hist`, which vdrs does not have. A histogram is a binned `F`.
* **Q8. Departures from the old draft (2026-12-14):**
  * The leaf table does not store default keys. The code looks them up.
  * `<Space> c t F` binds `type_float_selected`, not `g %`.
  * The guide's leader table is generated, not hand-written.
* **Q9. Plot actions (2026-12-14).** One new action, `line_column`. `p b`
  and `p m` open prefilled ex prompts. The old draft's `line_numerics`,
  `bar_column` and `map_guess` are dropped.
* **Q10. Default chord tidy (2026-12-14).** Dropped. The old draft removed
  `gz|`, `D` and `0` and changed `zf`. `keys.md` rules R-b and R-e allow
  `gz|` and `D`, and the leader does not need the change.

## Critical User Journeys (CUJs)

### CUJ 1: Rename a column without symbol keys

* **Given**: `vd.option("leader", "true")` in `init.lua`, a sheet open.
* **When**: The user presses `<Space>`, then `c`, then `r`.
* **Then**: The popup at `<Space>` lists the groups by name. The popup at
  `<Space> c` has the title `columns`, and its row for `r` reads
  `r  rename current column  ^`. The rename prompt opens for the current
  column.

### CUJ 2: Cast the selected columns to float

* **Given**: `leader` on, the columns sheet open, three columns selected.
* **When**: The user presses `<Space> c t F`.
* **Then**: The three selected columns become float.

### CUJ 3: Line plot without typing column names

* **Given**: `leader` on, a sheet whose first key column holds dates, the
  cursor on a numeric column.
* **When**: The user presses `<Space> p l`.
* **Then**: A line chart opens with x = the date key column and y = the
  current column. These are the columns that `.` picks.

### CUJ 4: Vim-profile user goes back with `q`

* **Given**: `vd.option("keymap", "vim")`, a frequency sheet opened from a
  data sheet.
* **When**: The user presses `q`.
* **Then**: vdrs returns to the data sheet. `Q` starts macro recording.

### CUJ 5: Leader with the vim profile

* **Given**: `vd.option("keymap", "vim")` and `vd.option("leader", "true")`.
* **When**: The user presses `<Space> c t`.
* **Then**: The row for `i` names `z #`, the vim key for `type_cast_int`,
  because vim `#` searches.

## Technical Plan (Architecture)

The design has four parts. Each part is one commit. The key path does not
change: profiles only add chords to it.

### Data flow

```text
init.lua ──vd.option("keymap","vim")──▶ vim_profile() Lua ────┐
init.lua ──vd.option("leader","true")─▶ leader_profile() Lua ─┤ vd.bind
init.lua ──vd.bind(...)───────────────────────────────────────┤
                                                               ▼
Keymap::defaults() (default_keys) ──▶ Keymap.sheet: Vec<Chord> (last one wins)
                                                               │
key ──▶ App.pending + key ──▶ Keymap::resolve ──▶ Fire / Pending / Miss
                                                          │
                                       which-key popup ◀──┘
                                       (hints::rows, prefix_meaning)
```

### Part 1: The leader profile

The leader tree is a static table in `src/plugins/config.rs`, next to
`VIM_KEYS`. It uses the vim profile's path: a function renders the table as
`vd.bind` Lua lines, and `vd.option` runs that Lua.

```text
LEADER_GROUPS: &[(keys, name)]   e.g. ("c", "columns"), ("c t", "types")
LEADER_KEYS:   &[LeaderKey { on: "c r", action: "start_rename_col_input" }]

leader_profile() -> String
  for each leaf:  vd.bind("sheet", {"<Space>", "c", "r"},
                          "start_rename_col_input", <description>)
  plus:           vd.bind("sheet", {"<Space>", "<Space>"}, "start_ex_input", …)
  (groups bind nothing: a group is a prefix of its leaves)
```

* **Option.** `src/options.rs` gets `leader`, `Kind::Bool`, default `false`.
  The `Kind::Bool` check accepts the string `"true"`. In `vd.option`
  (`src/plugins/api.rs`), `leader` = true runs `leader_profile()`, as
  `keymap` = vim runs `vim_profile()`. Setting it twice binds the same chords
  twice. The last binding wins, so the result is the same.
* **Load-time semantics.** `leader` applies when `init.lua` loads, as
  `keymap` does. `vd.option("leader", "false")` after `true`, and
  `:set leader` at run time, change the option value but not the keys. The
  guide says so.
* **`<Space>` becomes a prefix.** `Keymap::resolve` already lets a later
  prefix chord shadow an earlier exact chord (`src/keymap.rs`, `resolve`).
  No change to `resolve` is needed. A user `vd.bind` of `<Space>` alone after
  the option wins again and turns the tree off.
* **Leaf descriptions.** Each leaf's description is the description of the
  first default chord that fires the same action. For a leaf with no default
  chord, it is the text of the action's `SIGNATURES` row, else the action
  name with `_` replaced by spaces. `label()` cuts it for the popup, as for
  any chord. The guide table uses the same text.
* **Combination with the vim profile.** The leader binds only chords that
  start with `<Space>`. `VIM_KEYS` binds no `<Space>` chord. So the two
  options do not depend on their order in `init.lua`.

### Part 2: Which-key popup

Three places in `src/app/hints.rs` assume that `g` and `z` are the only
prefixes. The leader branch below runs only when the `leader` option is on
and the pending keys start with `<Space>`. A user's own `<Space> f` bind with
`leader` off keeps today's behavior.

* **Popup title and `Prefix` rows.** `prefix_meaning` returns the meaning of
  `g`, `z` and `g z`. It also returns the group name for `<Space> c` and
  `<Space> c t`, read from `LEADER_GROUPS`. The `Prefix` row of `c` at
  `<Space>` reads `columns, 38 more…` (the count of leaves under it).
* **Group header.** `hints::rows` groups a row by VisiData's menu
  (`menu_path`). Leader chords have no menu path. Under `<Space> x`, every
  leaf row's group is the leader group name, so the popup has one header.
  Leaves keep their table order. Sub-groups (`c t`) come after the leaves.
* **The key of each leaf.** Each leaf row adds the key that runs the same
  action outside the leader: `hints::key_for` on the live sheet chords,
  without the chords whose first key is `<Space>`. `key_for` already skips
  shadowed chords, so under the vim profile it finds the vim key. For an
  action with no other key, the row shows the ex name (`:line-column`).
* **The hint line does not change.** The key goes into the popup row, which
  is on screen while the user picks the leaf. A hint after the leaf fires
  would be cleared by the next key (`src/app/input.rs`, `on_key`).

### Part 3: Coverage test

A test in `src/plugins/tests.rs` loads the leader profile and checks two
things:

1. Every leaf binds an action that `Action::NAMED` knows.
2. Every `Layer::Sheet` action in `default_keys()` is bound by a leaf or is
   in `LEADER_EXCLUDED`. The test compares `NAMED` names.

`LEADER_EXCLUDED` holds the [Exclusion list](#exclusion-list): action name
and class. A new default key with no leaf and no exclusion fails the test and
names the action.

### Part 4: Vim profile changes

These are edits to the `VIM_KEYS` table in `src/plugins/config.rs`.

* Delete the rows `u` (undo), `U` (unselect_row) and `R` (unbound), so the
  default keys apply.
* `q` → `pop_sheet`. Add `Q` → `record_macro`.
* Update the notes of `q`, `Q` and `m` (Detailed Implementation Plan, file
  3).

### Part 5: Line plot of the current column

* `plot_keys(all)` in `src/app/plot.rs` gets a style parameter:
  `plot_keys(all, style)`. `.` and `g.` pass `PlotStyle::Points`, as today.
* A new fieldless action `LineColumn` (ex name `line-column`) calls
  `plot_keys(false, PlotStyle::Line)`. It uses the x, y and group choice of
  `.`, and its toasts.
* `p b` and `p m` bind two new `NAMED` entries, `bar_prompt` =
  `ExPrompt { cmd: "bar" }` and `map_prompt` = `ExPrompt { cmd: "map" }`.
  These are existing `Action` variants.

Because `LineColumn` keeps no fields, macros and sessions record it by name.
A replay picks the columns again, as `.` does.

### Dependencies

* **S-85 (in progress)** changes the fields of `Action::Line`, which
  `plot_keys` builds. Part 5 is the last commit, so a rebase over S-85
  touches one commit.

## Risks & Mitigations

* **The habit of typing `<Space>` and a longname.** A VisiData user with the
  leader on who types `<Space>rename-col` fires `<Space> r …` leaves.
  Mitigation: the leader is opt-in. `:` and `<Space><Space>` still open the
  ex prompt (`src/keymap.rs`, `:` → `start_ex_input`). The guide says so.
* **A user's own `<Space>` bind turns the tree off** when it comes after the
  option. Mitigation: a guide note.
* **Vim-profile users lose habits.** `q` no longer records, `u` no longer
  undoes, and `Q` no longer closes the sheet for good. Mitigation: a guide
  note lists the old and new keys.
* **S-85 changes `Action::Line`.** Mitigation: Part 5 is the last commit.
* **The option applies at load time only.** Mitigation: Part 1 states it,
  and the guide says so.
* **Security.** None. The profile binds only built-in actions.

## Alternatives Considered

### Alternative A: Letters picked automatically

Build the tree from VisiData's longnames (`rename-col` → `c r`) or from its
menu paths (`src/menu.tsv`).

* **Pros**: No table to maintain. A new command gets a leaf without an edit.
* **Cons**: Many commands share a first letter (`select-*`, `sort-*`,
  `save-*`), so a generator needs a tie rule. A tie rule gives letters that
  change when a command is added. VisiData's menus group by its menu bar, not
  by noun then verb.
* **Why not chosen**: Stable letters matter more than zero upkeep. The
  coverage test catches the main risk of a hand-written table: a command with
  no leaf.

### Alternative B: Scope that follows the selection

A leaf acts on the selected rows when any are selected, else on the current
row. `<Space> r d` would delete either one row or the selection.

* **Pros**: Half as many leaves.
* **Cons**: The same keys do different things, depending on state that may
  be off screen. A forgotten selection turns a one-row delete into a
  many-row delete. VisiData keeps these apart (`d` and `gd`), so the leader
  would teach a different model from the keys its popup shows.
* **Why not chosen**: A key must not change what it acts on because of
  hidden state (G2).

### Alternative C: `keymap = "leader"` as a third choice

Add `leader` to the `keymap` choice list instead of a separate option.

* **Pros**: One option for all key profiles.
* **Cons**: `keymap` takes one value, so a user could not have both the vim
  profile and the leader. A combined `vim+leader` value would multiply with
  every new profile.
* **Why not chosen**: The leader must combine with the vim profile and with
  the default keys.

### Alternative D: One option per key

Let `init.lua` turn single leaves or single vim keys on and off with options.

* **Pros**: Fine control without writing `vd.bind` lines.
* **Cons**: One option per key makes an unbounded option list. `vd.bind`
  already changes a single key, after the sets load.
* **Why not chosen**: `vd.bind` covers the need with no new option.

### Alternative E: Store each leaf's default key in the table

The table could hold the key
(`LeaderKey { on: "c r", action: "start_rename_col_input", default: "^" }`).

* **Pros**: The guide and the popup read one field. A test can check the
  stored key against `default_keys`.
* **Cons**: The same fact lives in two tables. Each change to a default key
  needs a second edit. A stored key cannot show the vim key under the vim
  profile.
* **Why not chosen**: `hints::key_for` already finds the key that fires an
  action, so the design computes it (Part 2).

### Alternative F: Leader chords built in Rust, not through Lua

`Keymap` would append the leader chords directly when the option is on,
without rendering `vd.bind` lines.

* **Pros**: No Lua text to generate. One fewer step at startup.
* **Cons**: A second path for profiles next to the vim profile. The user
  could no longer copy the profile into `init.lua` to change it, as the vim
  profile allows (`vim_profile` doc comment).
* **Why not chosen**: With one path, both profiles load, combine and
  override the same way.

### Alternative G: Another leader key, or a `leader_key` option

Use `,` or `\` as the leader, or let the user choose the key.

* **Pros**: `<Space>` keeps its VisiData meaning (`exec-longname`).
* **Cons**: `,` selects equal cells and `\` unselects by regex, so either
  would shadow a common command with no second key. The command of
  `<Space>` also sits on `:`. A `leader_key` option is a setting no user has
  asked for.
* **Why not chosen**: `<Space>` is the only key that is easy to reach and
  whose command has a second key.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

One PR on `feat/s64-leader-profile`. The plot commit comes last, so a rebase
over S-85 touches one commit. Each commit updates the generated guide tables
and the prose that its change makes stale (CLAUDE.md, "Docs").

### Commit order

1. `feat(vim): q goes back, Q records macros, u/U/R as in the default keys`
   — verify: `q` pops the sheet, `Q` records a macro, `u` unselects, `U`
   undoes, `R` redoes (Harness tests in `vim.rs`); the plugin test asserts
   the new keys.
2. `feat(keys): leader profile behind vd.option("leader")` — verify: every
   leaf binds a known action; the coverage test passes; setting the option
   twice equals once; the order with `keymap` does not matter.
3. `feat(hints): leader group names and keys in the which-key popup` —
   verify: Harness tests for the popup at `<Space>`, at `<Space> c` and under
   the vim profile (CUJ 1, CUJ 5).
4. `feat(plot): line-column, bar and map prompts under <Space> p` — verify:
   one Harness test per `p` leaf (CUJ 3).
5. `docs: leader guide section; move S-64 into keys.md` — verify: the guide
   tests pass; the spec file is gone.

### Leaf table

The source for `LEADER_KEYS`. Leaf keys follow `<Space>`. The "Key" column
is what `key_for` returns with the default keys, for review only.
`<Space> <Space>` → `start_ex_input` is also a `LEADER_KEYS` row.

Group names (`LEADER_GROUPS`): `f` file, `r` rows, `e` cells, `c` columns,
`c t` types, `s` sheets, `v` view, `p` plot, `h` help.

| Leaf | Key | Action |
|---|---|---|
| `f o` | `o` | `open_file` |
| `f s` | `<C-s>` | `save_sheet` |
| `f S` | `g <C-s>` | `save_all` |
| `f j` | `&` | `join_sheets_top2` |
| `f J` | `g &` | `join_sheets_all` |
| `f d` | `:diff` | `start_diff_input` |
| `f n` | `A` | `open_new` |
| `f p` | `g P` | `open_syspaste` |
| `f r` | `<C-r>` | `refresh` |
| `f c` | `z <C-s>` | `commit_sheet` |
| `f q` | `q` | `pop_sheet` |
| `f Q` | `g q` | `quit` |
| `r s` | `s` | `select_row` |
| `r S` | `g s` | `select_all` |
| `r u` | `u` | `unselect_row` |
| `r U` | `g u` | `unselect_all` |
| `r t` | `t` | `toggle_select_row` |
| `r T` | `g t` | `stoggle_rows` |
| `r =` | `,` | `select_equal_cell` |
| `r m` | `\|` | `start_select_input` |
| `r M` | `g \|` | `start_select_cols_input` |
| `r n` | `\` | `start_unselect_input` |
| `r N` | `g \` | `start_unselect_cols_input` |
| `r e` | `z \|` | `start_select_expr_input` |
| `r E` | `z \` | `start_unselect_expr_input` |
| `r f` | `g z \|` | `start_filter_input` |
| `r F` | `z f` | `clear_filter` |
| `r a` | `a` | `add_row` |
| `r A` | `g a` | `start_add_rows_input` |
| `r d` | `d` | `delete_row` |
| `r D` | `g d` | `delete_selected` |
| `r x` | `x` | `cut_row` |
| `r X` | `g x` | `cut_selected` |
| `r y` | `y` | `copy_row` |
| `r Y` | `g y` | `copy_selected` |
| `r p` | `p` | `paste_after` |
| `r P` | `P` | `paste_before` |
| `r o` | `"` | `dup_selected` |
| `e e` | `e` | `start_edit_input` |
| `e E` | `g e` | `start_setcol_input` |
| `e =` | `g =` | `start_setexpr_input` |
| `e d` | `z d` | `delete_cell` |
| `e D` | `g z d` | `delete_cells` |
| `e x` | `z x` | `cut_cell` |
| `e X` | `g z x` | `cut_cells` |
| `e y` | `z y` | `copy_cell` |
| `e Y` | `g z y` | `copy_cells` |
| `e p` | `z p` | `paste_cell` |
| `e P` | `g z p` | `paste_cells` |
| `e n` | `z n` | `start_note_input` |
| `e o` | `z <CR>` | `open_cell` |
| `e O` | `z o` | `open_cell_file` |
| `c r` | `^` | `start_rename_col_input` |
| `c k` | `!` | `key_col` |
| `c K` | `z !` | `unkey_all` |
| `c h` | `-` | `hide_col` |
| `c H` | `g -` | `hide_uniform` |
| `c v` | `g v` | `unhide_all` |
| `c n` | `=` | `start_derive_input` |
| `c x` | `*` | `start_subst_input` |
| `c X` | `g *` | `start_subst_selected_input` |
| `c p` | `;` | `start_capture_input` |
| `c i` | `i` | `addcol_incr` |
| `c I` | `g i` | `setcol_incr` |
| `c f` | `f` | `setcol_fill` |
| `c a` | `+` | `start_aggregate_input` |
| `c A` | `z +` | `start_memo_aggregate_input` |
| `c e` | `(` | `expand_col` |
| `c E` | `g (` | `expand_cols` |
| `c c` | `)` | `contract_col` |
| `c u` | `z M` | `unfurl_col` |
| `c z` | `'` | `freeze_col` |
| `c w` | `_` | `resize_col_max` |
| `c W` | `g _` | `resize_cols_max` |
| `c s` | `[` | `sort_asc` |
| `c S` | `]` | `sort_desc` |
| `c +` | `<A-+>` | `precision_more` |
| `c -` | `<A-->` | `precision_less` |
| `c t i` | `#` | `type_cast_int` |
| `c t f` | `%` | `type_cast_float` |
| `c t s` | `~` | `type_cast_string` |
| `c t d` | `@` | `type_cast_date` |
| `c t c` | `$` | `type_cast_currency` |
| `c t l` | `z #` | `type_cast_len` |
| `c t I` | `g #` | `type_int_selected` |
| `c t F` | (none) | `type_float_selected` |
| `c t S` | `g ~` | `type_string_selected` |
| `c t D` | `g @` | `type_date_selected` |
| `c t C` | `g $` | `type_currency_selected` |
| `c t L` | `g z #` | `type_len_selected` |
| `s f` | `F` | `open_freq_table` |
| `s F` | `g F` | `freq_keys` |
| `s c` | `C` | `open_columns` |
| `s C` | `g C` | `open_columns_all` |
| `s i` | `I` | `describe` |
| `s p` | `W` | `pivot_current` |
| `s m` | `M` | `melt` |
| `s t` | `T` | `transpose` |
| `s l` | `S` | `open_sheet_switcher` |
| `s L` | `g S` | `open_sheets_all` |
| `s d` | `g "` | `dup_sheet` |
| `s o` | `O` | `options_global` |
| `s M` | `g m` | `macro_sheet` |
| `s b` | `<C-^>` | `jump_prev` |
| `s x` | `<C-c>` | `cancel_jobs` |
| `s X` | `g <C-c>` | `cancel_all_jobs` |
| `v s` | `Z` | `split` |
| `v S` | `g Z` | `close_pane` |
| `v w` | `<Tab>` | `focus_pane` |
| `v W` | `g <Tab>` | `swap_panes` |
| `v b` | `b` | `toggle_sidebar` |
| `v g` | `<C-g>` | `cycle_sidebar` |
| `v z` | `z z` | `scroll_middle` |
| `v v` | `V` | `visual_rows` |
| `p p` | `.` | `plot_column` |
| `p P` | `g .` | `plot_numerics` |
| `p l` | (none) | `line_column` |
| `p b` | (none) | `bar_prompt` |
| `p m` | (none) | `map_prompt` |
| `h k` | `z <C-h>` | `help_commands` |
| `h v` | `<C-v>` | `show_version` |

### Exclusion list

`LEADER_EXCLUDED` holds these 103 actions of the default sheet keys. They
have no leaf. Each class gives the reason:

* **motion:** moves the cursor.
* **search:** search keys are already plain letters or `/`.
* **range:** selects a range from the cursor.
* **width:** a width by number.
* **undo:** `U` and `R` are already plain letters.
* **system clipboard:** the leader covers the internal clipboard.
* **slides:** column slides.
* **plot view:** works only on a plot sheet.
* **macro recording:** `m` is already a plain letter.
* **system:** diagnostics, config, redraw and suspend.
* **variant:** a variant of a command that has a leaf. Reach it through its
  key or its ex name.

| Class | Count | Actions (default key) |
|---|---|---|
| motion | 25 | `cursor_down` (`j`), `cursor_up` (`k`), `cursor_left` (`h`), `cursor_right` (`l`), `page_down` (`<C-f>`), `page_up` (`<C-b>`), `goto_top` (`g g`), `goto_bottom` (`G`), `goto_leftmost` (`g h`), `goto_rightmost` (`g l`), `start_go_col_input` (`z c`), `start_go_row_input` (`z r`), `go_left_page` (`<C-Left>`), `go_right_page` (`<C-Right>`), `start_go_col_regex_input` (`c`), `prev_value` (`<`), `next_value` (`>`), `prev_null` (`z <`), `next_null` (`z >`), `prev_selected` (`{`), `next_selected` (`}`), `submit_row` (`<CR>`), `submit_selected` (`g <CR>`), `open_dir_parent` (`` ` ``), `dive_except_selected` (`g z <CR>`) |
| search | 9 | `start_search_input` (`/`), `start_searchr_input` (`?`), `start_search_all_input` (`g /`), `start_searchr_all_input` (`g ?`), `start_search_keys_input` (`r`), `start_search_expr_input` (`z /`), `start_searchr_expr_input` (`z ?`), `search_next` (`n`), `search_prev` (`N`) |
| range | 8 | `select_before` (`z s`), `select_to_next_selected` (`z }`), `select_to_prev_selected` (`z {`), `unselect_before` (`z u`), `stoggle_before` (`z t`), `select_after` (`g z s`), `unselect_after` (`g z u`), `stoggle_after` (`g z t`) |
| width | 3 | `start_width_input` (`z _`), `start_widths_input` (`g z _`), `resize_col_half` (`z -`) |
| undo | 4 | `undo` (`U`), `undo_redo_input` (`z U`), `redo` (`R`), `undo_last_quit` (`g U`) |
| system clipboard | 7 | `syspaste_cells` (`z P`), `syspaste_cells_selected` (`g z P`), `syscopy_row` (`Y`), `syscopy_selected` (`g Y`), `syscopy_cell` (`z Y`), `syscopy_cells` (`g z Y`), `sysedit_cell` (`<C-o>`) |
| slides | 6 | `slide_left` (`H`), `slide_right` (`L`), `slide_leftmost` (`g H`), `slide_rightmost` (`g L`), `start_slide_left_input` (`z H`), `start_slide_right_input` (`z L`) |
| plot view | 3 | `plot_taller` (`J`), `plot_shorter` (`K`), `graph_grid` (`v`) |
| macro recording | 1 | `macro_record` (`m`) |
| system | 11 | `splitwin_input` (`z Z`), `open_config` (`g O`), `open_statuses` (`<C-p>`), `error_recent` (`<C-e>`), `errors_all` (`g <C-e>`), `error_cell` (`z <C-e>`), `threads_all` (`<C-t>`), `quit_sheet_free` (`Q`), `reload_rows` (`z <C-r>`), `suspend` (`<C-z>`), `redraw` (`<C-l>`) |
| variant | 26 | `type_cast_floatsi` (`z %`), `start_customdate_input` (`z @`), `select_exact_cell` (`z ,`), `select_equal_row` (`g ,`), `select_exact_row` (`g z ,`), `start_addcol_input` (`z a`), `start_addcol_bulk_input` (`g z a`), `start_addcol_incr_step_input` (`z i`), `start_addcol_window_input` (`w`), `start_setcol_incr_step_input` (`g z i`), `sort_keys_asc` (`g [`), `sort_keys_desc` (`g ]`), `sort_asc_change` (`z [`), `sort_desc_change` (`z ]`), `sort_keys_asc_add` (`g z [`), `sort_keys_desc_add` (`g z ]`), `freq_summary` (`z F`), `start_aggregate_cols_input` (`g +`), `describe_all` (`g I`), `key_selected` (`g !`), `key_off_selected` (`g z !`), `setcol_precision_input` (`g %`), `start_expand_depth_input` (`z (`), `start_expand_all_depth_input` (`g z (`), `start_setcell_expr_input` (`z =`), `start_subst_all_input` (`g z *`) |

### Target Files to Create/Modify

#### 1. `src/plugins/config.rs` (Modify)

* **Type / Scope**: Rust, key profiles.
* **Proposed Changes**:
  * `VIM_KEYS` (commit 1):
    * Delete the rows `u`, `U` and `R`.
    * Change `q` to `pop_sheet` with the note
      `back, as the default keys; [Q] records macros`.
    * Add `Q` → `record_macro` with the note
      ``[Q][a] records into register a, [Q] stops; [Z][Z] or `:q` closes the sheet``.
    * Change the note of `m` to
      `[m][a] marks the cell as a; [Q] records macros`.
  * `default_init_lua()` (commit 1): in the `keymap` comment, replace
    "u undo … q macros" with "q back, Q macros, U undo".
  * `default_init_lua()` (commit 2): after the `keymap` lines, add:

    ```lua
    -- <Space> opens a menu of plain letters (group, then command).
    -- vd.option("leader", "true")
    ```

  * Commit 2:
    * Add `LeaderKey { on: &'static str, action: &'static str }`.
    * Add `LEADER_KEYS` (the leaf table, in table order),
      `LEADER_GROUPS: &[(&str, &str)]` and `LEADER_EXCLUDED: &[(&str, &str)]`
      (action name, class).
    * Add `leader_profile() -> String`, built as `vim_profile()` is, with the
      descriptions of Part 1.
    * Add `pub fn leader_group(pending: &[Key]) -> Option<&'static str>`.
      It returns the group name when `pending` is `<Space>` plus the keys of
      a `LEADER_GROUPS` entry.
    * The `p l`, `p b` and `p m` rows land in commit 4, with their actions.

#### 2. `src/plugins/api.rs` (Modify)

* **Type / Scope**: Rust, Lua API (commit 2).
* **Proposed Changes**: In `vd.option`, if `name == "leader"` and the checked
  value is `true`, run `leader_profile()`, as the `keymap` arm runs
  `vim_profile()`.

#### 3. `src/options.rs` (Modify)

* **Type / Scope**: Rust, option registry (commit 2).
* **Proposed Changes**: Add `opt("leader", Kind::Bool, "false", false,
  "<Space> opens a menu of plain letters: group, then command; applies when
  init.lua loads")` after `keymap`. `OPTIONS` is sorted by name.

#### 4. `src/app/hints.rs` (Modify)

* **Type / Scope**: Rust, which-key popup (commit 3).
* **Proposed Changes**: The leader branch runs only when the `leader` option
  is on and `pending` starts with `<Space>`.
  * `prefix_meaning`: if `leader_group(pending)` returns a name, return it.
  * `rows`: for a `Prefix` row under the leader, the text is the group name
    and the count, as today. For a leaf row, the group is
    `leader_group(pending)`. The row text is `label(desc)`, then two spaces,
    then the key: `key_for(chords without those whose first key is <Space>,
    action)` written with `keys_text`, else `:` and the action's ex name.
    Order: leaves in `LEADER_KEYS` order, then sub-groups.
  * No change to `hint_line` or `siblings`.

#### 5. `src/app/render.rs` (Modify, if needed)

* **Type / Scope**: Rust, popup title (commit 3).
* **Proposed Changes**: If the title joins the keys with no separator
  (`render.rs:425-427`), the leader title still reads `columns` from
  `prefix_meaning`. Change nothing else.

#### 6. `src/action.rs`, `src/action/ex.rs` (Modify)

* **Type / Scope**: Rust, actions (commit 4).
* **Proposed Changes**:
  * Add the fieldless variant `LineColumn`.
  * Add the `NAMED` entries `line_column` → `LineColumn`, `bar_prompt` →
    `ExPrompt { cmd: "bar" }` and `map_prompt` → `ExPrompt { cmd: "map" }`.
  * `LineColumn` is repeatable, as `PlotColumn` is (`src/action/kind.rs`).
  * `exline/props.rs` already round-trips every `NAMED` entry, so
    `to_ex_round_trips_through_the_ex_parser` needs no case.

#### 7. `src/app/plot.rs`, `src/app/actions.rs` (Modify)

* **Type / Scope**: Rust, plot (commit 4).
* **Proposed Changes**:
  * `plot_keys(all)` becomes `plot_keys(all, style: PlotStyle)` and passes
    `style` to `self.plot`.
  * The `PlotColumn` and `PlotNumerics` arms in `App::route` pass
    `PlotStyle::Points`.
  * Add the arm `Action::LineColumn => self.plot_keys(false,
    PlotStyle::Line)`.

#### 8. `src/guide.rs` (Modify)

* **Type / Scope**: Rust, generated guide tables (commit 2).
* **Proposed Changes**: Add `leader_table()` and a `generated:leader`
  section in `render_generated`. Each leaf has one row: group, leaf keys,
  label, and the key from the default keys (or the ex name).

#### 9. `src/app/scenario/leader.rs` (Create), `src/app/scenario.rs` (Modify)

* **Type / Scope**: Harness tests (commits 3 and 4).
* **Proposed Changes**: Register the module. Add these tests:
  * CUJ 1: the popup at `<Space>` lists the group names; the `<Space> c`
    popup row for `r` reads `rename current column  ^`; the rename prompt
    opens.
  * CUJ 2: `<Space> c t F` on the columns sheet types the selected columns
    float.
  * CUJ 3: `<Space> p l` draws a line chart with the columns of `.`.
  * `<Space> p b` and `<Space> p m` open the ex prompt holding `bar ` and
    `map `.
  * `<Space> <Space>` opens the ex prompt.
  * CUJ 5: with the vim profile, the `<Space> c t` row for `i` names `z #`.
  * With `leader` off, a user's `<Space> f` bind shows today's popup.

#### 10. `src/app/scenario/vim.rs` (Modify)

* **Type / Scope**: Harness tests (commit 1).
* **Proposed Changes**:
  * Change the macro-recording cases from `q` to `Q`.
  * Change the `u` cases (undo) to `U`.
  * Add CUJ 4: `q` on a frequency sheet returns to the data sheet.

#### 11. `src/plugins/tests.rs` (Modify)

* **Type / Scope**: Unit tests.
* **Proposed Changes**:
  * Commit 1: in `vim_profile_binds_known_actions_and_twice_is_once`, change
    the `u` assert (line 628) to `UnselectRow` and the `R` assert (line 630)
    to `Redo`.
  * Commit 2: add `leader_profile_binds_known_actions`,
    `leader_covers_default_keys` (the failure names the action),
    `leader_twice_is_once` and `leader_and_vim_in_either_order`.

#### 12. `docs/index.html` (Modify)

* **Type / Scope**: User guide.
* **Proposed Changes**:
  * Commit 1: in the vim profile section (`id="vim"`), list the old and new
    meanings of `q`, `Q`, `u`, `U` and `R`. Say that vim `Q` hides
    `quit_sheet_free`, which stays an ex command.
  * Commit 2: run `UPDATE_GOLDEN=1 just test golden_guide_screens` for the
    new `generated:leader` section.
  * Commit 4: add `line_column`, `bar_prompt` and `map_prompt` as
    `<code>name</code>` (`user_guide_lists_every_action_name`).
  * Commit 5: add the section `<h3 id="leader">Leader keys</h3>` right after
    the vim profile section. It holds:
    * the prose;
    * the `generated:leader` table;
    * the load-time note;
    * a note that a user bind of `<Space>` turns the tree off;
    * a note that `:` and `<Space><Space>` open the ex prompt;
    * the multiplexer note: Zellij and tmux take some `<C-…>` keys, and the
      leaf of each such key.

#### 13. `docs/subsystems/keys.md`, `docs/subsystems/prompts.md`, `docs/subsystems/display.md` (Modify)

* **Type / Scope**: Subsystem docs.
* **Proposed Changes**:
  * `keys.md`:
    * Commit 1: the vim profile changes.
    * Commit 5: an S-64 section with the tree rules (G2), the exclusion
      classes, the coverage test and the load-time semantics.
  * `prompts.md` (commit 3): the leader branch of the which-key popup.
  * `display.md` (commit 4): `line-column` under S-71.

#### 14. `docs/specs/S-64-leader-profile.md` (Delete), `docs/specs/README.md`, `docs/tasks.md` (Modify)

* **Type / Scope**: Spec lifecycle (commit 5).
* **Proposed Changes**:
  * Delete the spec (git keeps it).
  * Remove its row from "Live specs".
  * Mark S-64 done in `docs/tasks.md`.

### Verification Plan

* **Narrow, while iterating**: `just test vim` (commit 1); `just test
  leader` and `just test plugins` (from commit 2); `just test hints` (commit
  3); `just test plot` (commit 4).
* **Generated docs**: `UPDATE_GOLDEN=1 just test golden_guide_screens`.
  Review the diff.
* **Done gate per commit**: `just check-fast` exits 0. Run `prek run --files
  <changed>` before each commit.
* **`vd_replay`**: no default key changes, so the `vd_replay:` line must show
  the same pass count as on `master`.
* **Before the PR**: `just check` once.
* **Manual**: start `vdrs` with `vd.option("leader", "true")`, press
  `<Space>` and `<Space> c`, and check the popup at 80 columns.

--------------------------------------------------------------------------------

*Drafted with EGM*
