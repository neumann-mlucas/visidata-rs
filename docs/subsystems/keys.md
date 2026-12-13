# Keys and commands

This subsystem turns key presses into `Action`s. It holds the keymap model with prefix chords,
counts and `.` repeat. It sets the default-key policy: VisiData's keys by default, vim meanings
only in an opt-in profile. It also covers the vim grammar and the VisiData commands that vdrs
added key by key: column builders, column order and width, and other sheet commands.

Source specs: [S-04](../specs/archive/S-04-keybindings.md), [S-19](../specs/archive/S-19-macros.md),
[S-26](../specs/archive/S-26-vim-grammar-tui-conventions.md),
[S-31](../specs/archive/S-31-column-builders-inherited-attrs.md),
[S-34](../specs/archive/S-34-column-order.md),
[S-41](../specs/archive/S-41-replay-parity-commands.md),
[S-46](../specs/archive/S-46-more-commands.md),
[S-50](../specs/archive/S-50-visidata-default-keys.md),
[S-51](../specs/archive/S-51-transpose-freqkeys-opencell-joinall.md),
[S-61](../specs/archive/S-61-column-widths.md),
[S-64](../specs/S-64-leader-profile.md) (draft),
[S-68](../specs/archive/S-68-missing-visidata-keys.md),
[S-78](../specs/archive/S-78-sysedit-describe-selected.md).

The full key list is in the user guide (`docs/index.html`, section "Key list"). The guide
generates it from `keymap::default_keys`, and the vim table from `plugins::VIM_KEYS`. This doc
does not repeat those tables.

## Keymap model (S-04)

- `src/key.rs`: `Key` (`KeyCode` plus `ctrl`, `shift`, `alt`). `Key::from_str` parses `a`, `A`,
  `<C-a>`, `<A-x>`, `<CR>`, `<Space>`, `<F1>`. A lone `<` parses as a key.
- Modifier normalization: `A` and `<S-a>` are the same key. A shifted symbol (`!`, `)`) has no
  shift flag.
- `src/keymap.rs`: `Keymap` holds one `Vec<Chord>` per `Layer` (`Sheet`, `Input`).
  A `Chord` is `on: Vec<Key>`, `run: Vec<Action>`, `desc`.
- `Keymap::resolve(layer, pending, next)` returns `Dispatch::Fire`, `Dispatch::Pending` or
  `Dispatch::Miss`. It scans the layer linearly. A layer has a few hundred chords, so a trie
  gives no gain.
- Last declaration wins. This also applies between an exact chord and a longer chord that it
  prefixes. So `vd.bind("sheet", "<Space> f", …)` makes `<Space>` a prefix again.
- `Keymap::defaults` builds the `Sheet` layer from `keymap::default_keys` and a small `Input`
  layer (`<CR>`, `<Esc>`, `<BS>`).
- `Keymap::append` and `Keymap::remove_last` back the Lua API. `vd.bind(layer, keys, action, desc)`
  appends a chord. `vd.unbind(layer, keys)` removes the winning chord, so the default wins again.
  Layers are `"sheet"` and `"input"` (`src/plugins/api.rs`).
- Superseded: the TOML keymap file of S-04, see `vd.bind` in `init.lua`.

### Dispatch, counts and repeat

`App::on_key` (`src/app/input.rs`) runs in this order:

1. A pending confirm (`y` or not) takes the key.
2. An open prompt takes the key (`on_input_key`, `Layer::Input`).
3. A pending vim operator or an awaited key (register, mark) takes the key.
4. A digit adds to `App.pending_count` if no chord is pending and the digit is unbound.
   A bound digit (`0`) fires, unless a count is already underway. So `0` goes left and `30j`
   moves 30 rows.
5. Else `Keymap::resolve` runs on `App.pending` plus the key.

- `Fire`: `inject_count` gives the count to the first action only (`Action::with_count`), as
  Neovim's `3dd`. `dispatch_sequence` then runs the actions.
- `Pending`: the key joins `App.pending`. The which-key popup shows after `which_key_delay`
  milliseconds (option, default 0; S-63). `<PgDn>` / `<PgUp>` turn its pages. A pending chord has
  no timeout: it waits for the next key.
- `Miss`: the pending keys clear and the toast comes from `hints::no_binding`.
- `.` repeat stores the resolved `Vec<Action>` in `App.last_action`, not keystrokes. A rebind
  does not change what `.` repeats. `Action::repeatable` (`src/action/kind.rs`) lists the
  actions that `.` skips (quit, undo, save, prompts and others). There is no wildcard, so each
  new action must say.
- Superseded: the S-04 1000 ms which-key timeout, see `which_key_delay`.

### Default key table and guide (S-04)

- `keymap::default_keys` returns `DefaultKey { chord, group, text }` in guide order. `text` is
  guide markup (`` `x` `` code, `[x]` key). `keymap::plain` strips it for `Chord.desc`.
- `keymap::label` gives the popup label: the text before the first `;`, `(` or sentence end.
- The groups are the guide's key-list headings: Move; Columns & types; Search & filter; Select;
  Copies of the sheet; Build columns; Sort & summarize; Columns sheet; Nested data;
  Sheets & panes; Copy, paste & delete; Edit & undo; Sidebar & commands; Derive & replace;
  Plot & slide; Macros, quit & the rest.
- `keymap::menu_path` maps a key to VisiData's menu path and longname (`src/menu.tsv`, from
  `scripts/gen_menu.py`). The help sheet (`z<C-h>`, `z<F1>`, `:help`) shows it per key.
- Every action has a name in `Action::NAMED` (`src/action/ex.rs`), so `:<name>` runs it.
  `-` and `_` are the same in names.
- Tests: `keymap` unit tests (`default_groups_are_blocks`, `default_order_decides_no_binding`,
  `menu_paths_name_parseable_keys`); `user_guide_lists_every_action_name`; the monkey walk in
  `src/app/monkey.rs` for both profiles.

## Default-key policy (S-26 §0)

The default keymap is VisiData's. The rules (R-a to R-e) apply to every new command:

- **R-a**: if VisiData binds a key to a command that vdrs has, the key has VisiData's meaning.
- **R-b**: if VisiData leaves a key free, vdrs can bind a new feature to it. Examples: `V`
  visual, `gz|` filter, `zn` notes.
- **R-c**: a vdrs meaning that differs from VisiData's goes in the vim profile only.
- **R-d**: if vdrs lacks the VisiData command, the key keeps its vdrs meaning until the command
  ships. The shipping commit moves the old meaning to the vim profile. No key goes dead.
- **R-e**: a VisiData key whose command vdrs cuts on purpose (cmdlog, `.vdj`) counts as free:
  `D` diff (VisiData `cmdlog-sheet`), `<C-d>` page down (VisiData `save-cmdlog`).
- Every command is also reachable as `:<name>` in both profiles.

Reason: the default must feel like VisiData from the first keystroke (`docs/direction.md` §9.2,
§9.7). Before a new binding, check `$VDRS_VISIDATA/visidata/**/*.py` (`addCommand`, `bindkey`).

Results of the policy that a reader can meet:

- `Space` opens the `:` line (VisiData `exec-longname`).
- `$` is the currency cast. `gh` / `gl` are first / last column. `0` stays first column.
- `.` is plot-column. Repeat is `:repeat-last` (vim profile `.`).
- `/` `?` search the current column, `g/` `g?` all columns, case-insensitive regex.
- `<C-c>` cancels the sheet's jobs, `g<C-c>` all jobs. `gq` and `<C-q>` quit.
- `<C-r>` is `:refresh`. `<C-v>` shows the version; the cell block is `:visual-block`.
- `zs` `zu` `zt` are select / unselect / toggle before the cursor. `zc` is go-col-number. `zo`
  opens the file in the cell. Freeze, unfreeze and unsort are `:freeze`, `:unfreeze`, `:unsort`.
- `s` `t` `u` act on the row, then move the cursor down.
- `J` `K` act on plots only. Rows do not slide (S-34).
- `:` stays the ex line and `D` stays diff (R-d, R-e).

## TUI conventions (S-26 A)

- Quit guard: `q`, `:q`, `gq` and `<C-q>` ask before they drop unsaved edits. `:q!`
  (`ForcePopSheet`) and `:qa!` skip the question. `<C-c>` cancels jobs and never asks.
- `<C-z>` suspends (`:suspend`). `<C-l>` redraws (`:redraw`).
- Colors fall back from 24-bit to 256 colors without `COLORTERM`. `NO_COLOR` turns colors off
  (`src/theme.rs`).
- `src/app/term.rs` pushes `DISAMBIGUATE_ESCAPE_CODES`, so `<C-i>` and `Tab` differ where the
  terminal supports it.
- Jumplist: `:jumps` lists big jumps. `<C-^>` (also `<C-6>`) goes to the previous sheet.
  `<C-o>` / `<C-i>` walk the jumplist in the vim profile only.
- Mouse: `vd.option("mouse", "true")`. It is off by default, so terminal text selection works.

## Vim grammar (S-26 B, C, D, E)

### Ex ranges and `:normal`

- `src/exline/range.rs`: `Addr` (`N`, `.`, `.+N`, `$`, `'<`, `'>`) and `Rows` (`Span`, `%`,
  `g/re/`, `v/re/`, `g{sql}`). A range runs its command as if those rows were selected.
- `:5,20 normal <keys>` types the keys on each row (`App::normal_on_rows`). It runs on loaded
  rows only and refuses more than 10,000 rows.

### Visual mode

- `V` starts a row range in the default keymap (R-b). `:visual-block` (vim `<C-v>`) starts a cell
  block. Motions and counts extend the range.
- On a range the `g` verbs apply: `s` `u` `y` `d` `x` `e` `"`; `-` hides a block's columns; `:`
  starts `:'<,'>`.
- A range is view rows. A sort, filter or row-count change closes it.
- `:reselect` opens the last range again (vim profile `gv`).

### Vim profile

- `vd.option("keymap", "vim")` (option `keymap`, `src/options.rs`) runs
  `plugins::config::vim_profile`. It turns each `VimKey` of `plugins::VIM_KEYS` into a `vd.bind`
  or `vd.unbind` patch, and binds `<Esc>` in prompts to `input_normal`.
- The profile is Lua text, so a user can copy it into `init.lua`. Applying it twice equals once
  (`vim_profile_binds_known_actions_and_twice_is_once`).
- It rebinds only the keys where vim and VisiData disagree. Groups:
  - §0 keys: `.` repeat, `$`, `<C-d>` / `<C-u>` half page, `<C-r>` redo, `<C-o>` / `<C-i>`,
    `gv` reselect, `<C-v>` cell block, `zs` `zc` `zo` freeze / unfreeze / unsort.
  - Undo: `u` undo, `U` unselect, `R` unbound.
  - Motions: `H` `M` `L` screen rows, `zt` `zb`, `w` `b` `e` cell motions, `{` `}` value changes,
    `*` `#` cell search.
  - Edit and casts: `i` edits, `x` cuts the cell, `z#` int cast, `z@` date cast.
  - Splits: `<C-w>` `s` `v` `w` `o` `q`. `ZZ` pops the sheet.
  - Operators `d` `y` `c` with motions and text objects (`ir` row, `ic` column, `is` selection,
    `iv` equal values, `ib` non-null block). Counts multiply (`2d3j`).
  - Registers on `"` (`"0`, `"1`–`"9`, `"a`–`"z`, `"+` clipboard; `:registers`). `:dupsel` opens
    the selected rows there.
  - Marks on `m` / `'`. Macros on `q{a-z}` / `@{a-z}` / `@@`.
- Operators and text objects live in `src/app/actions/vim.rs`.
- Prompts get vim normal mode on `<Esc>` (`src/lineedit.rs`). A second `<Esc>` cancels.

## Column builders (S-31)

Every builder is made of existing plan steps, so undo, `:save`, `:export`, sessions and macros
work unchanged. Code: `src/sheet/builders.rs`.

| Key | Longname | Builder |
|---|---|---|
| `za` | `addcol-new` | `Sheet::add_empty_col`: a `Derive` of `CAST(NULL AS VARCHAR)`; refuses a taken name |
| `i` | `addcol-incr` | `Sheet::add_incr_col`: numbers in view order from `incr_base` |
| `gi` | `setcol-incr` | `Sheet::set_incr`: numbers the selected rows of the column |
| `f` | `setcol-fill` | `Sheet::fill_down`: fills null cells with the last non-null above |
| `;` | `addcol-capture` | `Sheet::capture`: `PlanStep::Capture`, a struct column `<col>_re` of regex groups |

- `i`, `gi`, `f` freeze the numbers in view order at the time of the command. A later sort does
  not renumber them (VisiData's semantics).
- New columns take VisiData's letter names (`A`, `B`, …, `Sheet::next_colname`) and go after the
  cursor column (`Sheet::place_col`, S-35).
- Inherited attributes: `Sheet::inherit_attrs` gives copies the parent's casts, aggregators,
  precision, fmtstrs, formats, scales, column order and widths. It keeps only the columns the
  copy still has. Copies are `"`, `g"`, `g'` (`freeze-sheet`), dedupe and freq dives. Freq,
  pivot, describe, join, `:sql` and the columns sheet start fresh: their columns mean other things.

## More column and sheet commands (S-41, S-46, S-50, S-51)

### Selection and search (S-41 A–C, F)

- `|` `\` select / unselect by regex on the column. `g|` `g\` match any visible column
  (`Sheet::rids_matching_any`). All four ignore case, as VisiData.
- `z}` `z{` select to the next / previous selected row (a background job).
- `r` searches the key columns and keeps the cursor column.
- `zs` / `zu` on a describe sheet select the parent's rows that the cursor stat describes.

### Builders and casts (S-41 D–E, S-46)

- `'` `freeze-col`: `Sheet::freeze_col` adds `<col>_frozen`, a `Derive` copy with the column's
  casts, aggregators and fmtstr. Its width floor is the source width.
- `:addcol-incr-key`: `i`, restarting at each change of the key values (`Sheet::key_run_numbers`).
  Option `incr_base` (default 1) also feeds `i` and `gi`.
- `z#` / `:type len`: a view cast to `LEN_CAST` (list items, struct fields, else characters).
- `:join-cols` on the columns sheet: `Sheet::join_cols`, a `Derive` that joins the selected columns
  with `value_joiner` and names it with `name_joiner`.
- `:addcol-aggregate <aggs>` and `:addcol-rank-sheet`: `PlanStep::GroupAgg` per new column, within
  the key groups. `rank` is a dense rank (`dense_rank` in `src/sheet/step.rs`).

### Sheets (S-46, S-51)

- `q` closes a sheet with `Sheets::close`. A data sheet goes to the closed list. `gS` lists the
  stack and the closed sheets. `<CR>` there reopens one (`Sheets::reopen`).
- `zEnter` on a freq sheet is `dive-except`. `gzEnter` dives every row outside the selected bins.
- `gP` opens `open-syspaste tsv` on the ex line. `g<C-s>` opens `save-all`.
- `z<C-s>` commits a DuckDB or SQLite table (`Sheet::commit_plan`). It asks first and matches rows
  by primary key.
- `T` transpose: `Sheet::transpose_from`. Every cell is text, the sheet is read-only, up to
  10,000,000 cells.
- `gF`: a freq sheet over all visible key columns (`Sheet::freq_binned`; S-52 made it `F`'s sheet).
- `zEnter` elsewhere: `Sheet::open_cell` opens a list, struct or JSON text as a sheet.
- `g&` puts `join-all ` on the ex line. `:join-all <how>` joins with every sheet below, nearest first.

### VisiData default keys (S-50)

- `o`, `<C-s>`, `&`, `g&`, `gP`, `g<C-s>` and `zZ` open the ex line with the command filled in
  (`Action::ExPrompt`, `App::ex_prompt`). `&` also fills the name of the sheet below.
  Reason: vdrs commands take their arguments on the ex line.
- `M` melt, `{` `}` go to the previous / next selected row, `<` `>` value changes, `z<` `z>`
  nulls, `c` go to a column by regex, `g[` `g]` sort by the keys.
- Tests: `visidata_motion_sort_and_prompt_keys`, `freq_keys_transpose_join_all_and_open_cell`.

## Column order (S-34)

- Order is a view attribute, not a plan step: `View.order` (`src/sheet/view.rs`). Reason: order
  is how the sheet looks, not what it computes. A plan step would deepen the plan and move the
  places where edits go.
- Projection rule (`Sheet::display_order`, `view_plan`): keys first, then the columns in
  `order`, then every other column in plan order. A hidden column keeps its place. Rendering,
  `:export`, `vd.sheet().column_names` and copies follow from this one place.
- Keys: `H` `L` slide one place, `gH` `gL` to the end of the section, `zH` `zL` N places
  (`Sheet::slide_col`, `src/sheet/order.rs`). A key column moves among the keys only. A move past
  an edge does nothing. Each move is one undo step.
- Ex names: `:slide-left`, `:slide-right`, `:slide-leftmost`, `:slide-rightmost`.
- `:order col…` sets an absolute order; with no columns it goes back to file order. Sessions write
  it, because relative slides break once columns change.
- On a plot, `H` `L` resize the cursor box (`src/app/plot.rs`). `J` `K` stay plot-only.
- Columns sheet: `[` / `]` sort it, then write its row order back to the source
  (`App::columns_reorder`), one undo step per source sheet.
- `rename_col` renames the entry in `order`. A dropped column stays in `order` with no effect.
- The vim profile keeps `H` `L` for screen rows; the slides stay reachable by ex name.

## Column widths (S-61)

| Key | Longname | Does |
|---|---|---|
| `_` | `resize-col-max` | toggles the column between full and default width |
| `g_` | `resize-cols-max` | every visible column full; if all are full, back to default |
| `z_` | `resize-col-input` | sets the column to N (`:width N`) |
| `gz_` | `resize-cols-input` | sets every visible column to N (`:widths N`) |
| `z-` | `resize-col-half` | halves the column width |

- Code: `App::resize_col_max`, `resize_cols_max`, `resize_col_half`, `set_width`
  (`src/app/actions/cols.rs`); applied in `widget::refresh_widths`.
- `View.width_set` holds exact widths per column name. It wins over the measured width and
  `SheetState.width_floor`, so it can also shrink a column. It is in `View`, so undo snapshots
  carry it. Each width command that changes a width is one undo step.
- Full width is capped at the sheet area's width minus 1, as VisiData's `getMaxWidth`.
- Full width is measured on the loaded window, not only the rows on screen. Reason: a width
  measured on screen is wrong after a scroll.
- Default width is vdrs's automatic width (up to 40). vdrs has no `default_width` option.
- Width 0 is refused. Use `-` to hide a column.
- Copies keep `width_set` and `width_floor` (`inherit_attrs`). Sessions do not save widths.

## VisiData default keys added later (S-68, S-78)

S-68 bound VisiData table-sheet keys that vdrs had left free. Each has VisiData's longname as
its ex name. Groups:

- Motion: `zr` go-row-number (0-based, negative from the end), `<C-Left>` `<C-Right>` scroll
  one screen of columns.
- Sort: `z[` `z]` change one sort level (VisiData `edit_ordering`), `gz[` `gz]` append the keys.
- Select: `gt`, `zt`, `gzs`, `gzu`, `gzt` (`SelectRows { span, op }`), `g,` and `gz,` row
  equality, `z,` typed cell equality.
- Sheets: `Q` closes a sheet and frees it, `gU` reopens the last closed sheet, `zZ` split size.
- Columns: `gza` N empty columns, `zi` / `gzi` numbers by a whole-number step, `z=` sets one cell
  by SQL, `z@` custom date format, `z%` SI-suffix floats. `w` (`addcol-window`) came with S-77.
- Listings: `zF` freq summary, `gI` describe-all, `<C-p>` status history (last 200), `<C-e>` /
  `g<C-e>` errors, `z<C-e>` the error of a cell, `<C-t>` jobs, `gO` edit `init.lua`.
- `z%` and `z@` are view casts with a parse rule (`TypeCast::parse`). Both work on text only.
- Out by decision: `gz=` setcol-iter (no Python), `z~` type-any, `zO` per-sheet options,
  `z;` addcol-shell (slow, runs cell text as shell input).

S-78:

- `<C-o>` sysedit-cell: `App::sysedit_cell` writes the cell to a temp file and runs `$VISUAL`,
  `$EDITOR` or `vi`. A changed text dispatches `EditCell`, so it undoes and replays as `e`.
  Unchanged text adds no undo step.
- `gI` on the sheets list (`S`, `gS`) describes the selected sheets still on the stack. Elsewhere
  `gI` is describe-all.

## Macros (S-19)

- `m` (`ToggleMacroRecord`, VisiData `macro-record`) starts recording. `m` again stops and asks
  for a key. An empty key discards the recording.
- `App::record` (`src/app/hooks.rs`) records each resolved, repeatable `Action` as text. An
  action without a payload is stored as its name. Otherwise it is stored as its ex form
  (`Action::to_ex`), for example `:filter region ^n`.
- An action with a payload and no ex form is refused. The toast names the refused actions.
- Decision M1: cursor moves record as relative actions (`cursor_right`), as VisiData does.
- Decision M2: a macro played while recording is recorded as its steps, not as its key.
- `App::finish_macro` binds the steps and saves them to `macros.lua` next to `init.lua`
  (`plugins::config::macros_path`, `save_macro`). Each macro is one line:
  `vd.bind("sheet", {keys}, {steps}, "macro")`. A new macro on the same keys replaces the old
  line. Hand edits stay.
- Playback (`macro_actions` in `src/app.rs`) queues the steps in `App.macro_queue`. The next
  step runs only when the app is idle, so `F` then `<CR>` lands on the freq sheet.
- In the vim profile, `q` followed by a letter records into that register.
- The macros sheet (`gm`) lists, rebinds and deletes macros. See [analysis](analysis.md) (S-36 E).
- VisiData's `.vd` / `.vdj` macro files are not read (direction §9.5).

## Open

### Leader profile draft (S-64)

- S-64 leader profile ([draft](../specs/S-64-leader-profile.md)) waits for review. It
  proposes `vd.option("leader", "true")`: a `<Space>` which-key tree of plain letters, noun then
  verb, with uppercase for the `g` form. Also proposed:
  - §3.3: four plot actions without default keys (`LineColumn`, `LineNumerics`, `BarColumn`,
    `MapGuess`).
  - §4: remove `gz|` and `D`, make `zf` open the filter prompt, move `0` to the vim profile.
  - §5: group titles in the which-key popup.
  - §8.1: vim profile `q` back, `Q` records macros, `u` / `U` / `R` as the defaults, `go` home.
  - None of it is built: `gz|`, `zf` (clear filter), `D` and `0` keep their current meanings.

### Other open items

- S-68 §3.3: `v` toggle-multiline, `zv` and `gzv` row heights are not built. They need rows of
  more than one line in the widget and the window maths. Default `v` today toggles plot grid
  lines.
- S-68 §6: `z%` shows plain floats; VisiData shows the SI suffix again.
- S-78 §1: `g<C-o>` (`sysedit-selected`) is not built.
- S-26 §0 / R-d: `:` waits for `addcol-split`; until then it stays the ex line.
- S-26 D2: uppercase register append (`"A`) is not built.
- S-34 A3: rows do not slide (`J` `K` `gJ` `gK` stay unbound on data sheets).
- S-46 A: `'` is a live `Derive`, so an edit of the source placed before it shows in the copy.
  VisiData's copy keeps the old values.
- S-46 B5: a closed sheet keeps its memory until exit (`Q` frees it).

### Spec/code mismatches

- S-61 §3 says `_` and `g_` clear `width_set`. The code stores the full width in
  `View.width_set` and removes it when the toggle goes back to default.
- S-26 A5 says `<F1>` opens help. Only `z<F1>` (VisiData's key), `z<C-h>`, `z<BS>` and `:help`
  are bound.
- S-46 A says `'` copies the column's width. The code sets a width floor (`width_floor`), not an
  exact width.
- `docs/tasks.md` and `docs/specs/README.md` list S-41 D (`'`) as deferred. S-46 A built it.
- `docs/specs/README.md` lists `zZ` as open for S-68. It is bound (`zZ`, S-65).
