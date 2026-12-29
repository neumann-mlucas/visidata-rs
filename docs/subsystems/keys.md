# Keys and commands

This subsystem turns key presses into `Action`s. It holds the keymap model with prefix chords,
counts and `.` repeat. It sets the default-key policy: VisiData's keys by default, vim meanings
only in an opt-in profile. It also covers the vim grammar and the VisiData commands that vdrs
added key by key: column builders, column order and width, and other sheet commands.

Source specs: S-04, S-19,
S-26,
S-31,
S-34,
S-41,
S-46,
S-50,
S-51,
S-61,
S-64,
S-68,
S-78,
S-101.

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
- `Keymap::append` and `Keymap::remove_all` back the Lua API. `vd.bind(layer, keys, action, desc)`
  appends a chord. `vd.unbind(layer, keys)` removes every chord on `keys` so far, the default
  too, so the keys miss. `Keymap::remove_last` backs macro rebinding.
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
- **R-e**: a VisiData key whose command vdrs cuts on purpose counts as free. No key uses
  this rule now: `D` opens the command log (S-103), and diff is on `D` in the vim profile.
- Every command is also reachable as `:<name>` in both profiles.

Reason: the default must feel like VisiData from the first keystroke (`docs/direction.md`,
decisions 2 and 7). Before a new binding, check `$VDRS_VISIDATA/visidata/**/*.py` (`addCommand`, `bindkey`).

Results of the policy that a reader can meet:

- `Space` opens the `:` line (VisiData `exec-longname`).
- `$` is the currency cast. `gh` / `gl` are first / last column. `0` stays first column.
- `.` is plot-column. Repeat is `:repeat-last` (vim profile `.`).
- `/` `?` search the current column, `g/` `g?` all columns, case-insensitive regex.
- `<C-c>` cancels an open prompt, else the sheet's jobs, `g<C-c>` all jobs. `gq` and `<C-q>` quit.
- `<C-r>` is `:refresh`. On a sheet read from a file it reads the file again, as `z<C-r>`. `<C-v>` shows the version; the cell block is `:visual-block`.
- `zs` `zu` `zt` are select / unselect / toggle before the cursor. `zc` is go-col-number. `zo`
  opens the file in the cell. Freeze, unfreeze and unsort are `:freeze`, `:unfreeze`, `:unsort`.
- `s` `t` `u` act on the row, then move the cursor down.
- `J` `K` `gJ` `gK` act on plots only. Rows do not slide (S-34): on a data sheet the two keys say so.
- `z!` unsets the current key column, as VisiData's `key-col-off`. `:unkey` unsets all keys.
- `:` stays the ex line (R-d). `<C-d>` saves the command log (S-103); in the vim profile it is half a page down. `addcol-split` has no key (S-101).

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
- Jumps between sheets (S-101): `<A-1>` … `<A-0>` go to a sheet by number, `:jump-sheet` by name, and `g<C-^>` to
  the bottom of the stack. `Sheets::numbers` orders the open sheets by id, which is the order they were opened in.
  VisiData also counts closed sheets, so its numbers have gaps.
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

- With option `keymap` = `vim` (`vd.option` or `--keymap vim`), `Plugins::apply_keymap` runs
  `plugins::config::vim_profile` in a Lua VM of its own. It turns each `VimKey` of `plugins::VIM_KEYS` into a `vd.bind`
  or `vd.unbind` patch, and binds `<Esc>` in prompts to `input_normal`.
- The profile is Lua text, so a user can copy it into `init.lua`. Applying it twice equals once
  (`vim_profile_binds_known_actions_and_twice_is_once`).
- It rebinds only the keys where vim and VisiData disagree. Groups:
  - §0 keys: `.` repeat, `$`, `<C-d>` / `<C-u>` half page, `<C-r>` redo, `<C-o>` / `<C-i>`,
    `gv` reselect, `<C-v>` cell block, `zs` `zc` `zo` freeze / unfreeze / unsort.
  - Sort: `[` / `]` add the column to the sort (`sort_asc_add`, `sort_desc_add`). The default
    keys replace the sort, as VisiData's do.
  - `q`, `u`, `U` and `R` keep the default meanings (S-64 G5): back, unselect, undo, redo.
    The table still lists `q`, so the guide shows that macros moved to `Q`.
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
| `gi` | `setcol-incr` | `Sheet::set_incr_with`: numbers the selected rows of the column |
| `f` | `setcol-fill` | `Sheet::fill_scan` and `fill_apply`: fills null cells with the last non-null above |
| `;` | `addcol-capture` | `Sheet::capture`: `PlanStep::Capture`, a struct column `<col>_re` of regex groups |
| | `addcol-split` | `Sheet::split`: `PlanStep::Split`, a list column `<col>_re` of the text split at a regex, at most `regex_maxsplit` times (S-101) |

- `i`, `gi`, `f` freeze the numbers in view order at the time of the command. A later sort does
  not renumber them (VisiData's semantics).
- New columns take VisiData's letter names (`A`, `B`, …, `Sheet::next_colname`) and go after the
  cursor column (`Sheet::place_col`, S-35).
- Inherited attributes: `Sheet::inherit_attrs` gives copies the parent's casts, aggregators,
  column formats, color rules, scales, keys, column order and widths. It keeps only the columns the
  copy still has. Copies are `"`, `g"`, `g'` (`freeze-sheet`), dedupe and freq dives. Freq,
  pivot, describe, join, `:sql` and the columns sheet start fresh: their columns mean other things.

## More column and sheet commands (S-41, S-46, S-50, S-51)

### Selection and search (S-41 A–C, F)

- `|` `\` select / unselect by regex on the column. `g|` `g\` match any visible column
  (`Sheet::rids_matching_any`). All four ignore case, as VisiData.
- `z}` `z{` select to the next / previous selected row (a background job).
- `r` searches the key columns and keeps the cursor column.
- `zs` / `zu` on a describe sheet select the parent's rows that the cursor stat describes.

### Row picks (S-101)

- `:select-duplicate-rows` selects the rows that `:dedupe-rows` leaves out
  (`Sheet::rids_distinct_rows` holds the key rule for both).
- `:select-error-col` and `:select-error` select the rows whose cast failed. vdrs has no other
  error cells. VisiData also finds errors of expressions.
- `:select-random <n>` keeps the rows that were selected before. `:random-rows <n>` opens
  `<name>_sample`, a `Derivation::Rids` sheet, so a refresh or an export gives the same rows.
- `:select-around-n <n>` counts rows in view order.

### Builders and casts (S-41 D–E, S-46)

- `z'` `setcol-freeze` (S-101): `Sheet::setcol_freeze` makes the same copy, renames the original to
  `<col>_unfrozen` and hides it, and gives the copy its name, place and key mark. One undo step. The
  copy stays live (S-46), so it differs from VisiData's only if the user edits the original later.
- `'` `freeze-col`: `Sheet::freeze_col` adds `<col>_frozen`, a `Derive` copy with the column's
  casts, aggregators, display format, decimals and set width (S-109). Its width floor is the
  source width.
- `:addcol-incr-key`: `i`, restarting at each change of the key values (`Sheet::key_run_numbers`).
  Option `incr_base` (default 1) also feeds `i` and `gi`.
- `z#` / `:type len`: a view cast to `LEN_CAST` (list items, struct fields, else characters).
- `:join-cols` on the columns sheet: `Sheet::join_cols`, a `Derive` that joins the selected columns
  with `value_joiner` and names it with `name_joiner`.
- `:addcol-aggregate <aggs>` and `:addcol-rank-sheet`: `PlanStep::GroupAgg` per new column, within
  the key groups. `rank` is a dense rank (`dense_rank` in `src/sheet/step.rs`). The grammar and
  the aggregator families: [analysis](analysis.md#one-aggregate-column-command-s-94).
- `:addcol-aggregate` refuses an aggregator name it doesn't know (`columns::agg_family`). Before,
  `agg_of` read an unknown name as `stdev`, and the column held standard deviations.

### Sheets (S-46, S-51)

- `q` closes a sheet with `Sheets::close`. A data sheet goes to the closed list. `gS` lists the
  stack and the closed sheets. `<CR>` there reopens one (`Sheets::reopen`).
- `zEnter` on a freq sheet is `dive-except`. `gzEnter` dives every row outside the selected bins.
- `gP` opens `open-syspaste tsv` on the ex line. `g<C-s>` opens `save-all`.
- `z<C-s>` commits a DuckDB or SQLite table (`Sheet::commit_plan`). It asks first and matches rows
  by primary key. Each deleted or changed row must match one table row, else the transaction rolls back
  (`commit::MOVED`). SQLite rows can trade keys: a row whose key another row takes is parked on a spare key first.
  DuckDB refuses such a swap with its own constraint error.
- A database inside an archive is refused, because `path` is the archive. A database from S3 is refused, because
  `path` is a temporary copy and the commit would be lost (`LoadedSource::not_in_place`). The rows of an
  `:exec-sql` have no table, so there is nothing to commit (S-109).
- `T` transpose: `Sheet::transpose_from`. Every cell is text, the sheet is read-only, up to
  10,000,000 cells.
- `gF`: a freq sheet over all visible key columns (`Sheet::freq_binned`; S-52 made it `F`'s sheet).
- `zEnter` elsewhere: `Sheet::open_cell` opens a list, struct or JSON text as a sheet.
- `g&` puts `join-all ` on the ex line. `:join-all <how>` joins with every sheet below, nearest first.
  On the sheets list, `&` and `g&` join the selected sheets, the most recently used first.

### Sheets list and describe sheet (S-101)

- On the sheets list, `g<C-r>`, `gC`, `:save-selected` and `gz<C-c>` act on the selected sheets. `z<C-c>` acts on the cursor row's
  sheet. If no sheet is selected, `g<C-r>` reads every sheet again and the others say so.
- At most one `S` list and one `gS` list are open (S-103). If the list is open, the key goes to it and brings its rows up to
  date. The list keeps its selection.
- `gC` lists the columns of the last opened sheet first, as VisiData does (S-103).
- `:jump-sheet` takes a sheet's name, or a file's name without folder and extension (`App::sheet_named`, S-103).
- `g<C-r>` asks once if a sheet has unsaved edits. `:save-selected` follows the rules of `:save-all`.
- `z<CR>` on a describe sheet opens the source rows that `zs` selects (`Sheet::described_from`, `Derivation::Rids`).
  A statistic with no rows behind it refuses.
- `gz@` and `gz%` on the columns sheet set `customdate` and `floatsi` on the selected columns.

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
| | `resize-col-max-all`, `resize-cols-max-all` | as `_` and `g_`, by every row (S-101) |

- Code: `App::resize_col_max`, `resize_cols_max`, `resize_col_half`, `set_width`
  (`src/app/actions/cols.rs`); applied in `widget::refresh_widths`.
- `View.width_set` holds exact widths per column name. It wins over the measured width and
  `SheetState.width_floor`, so it can also shrink a column. It is in `View`, so undo snapshots
  carry it. Each width command that changes a width is one undo step.
- A rename moves the column's width and its cell scroll to the new name (S-109).
- Full width is capped at the sheet area's width minus 1, as VisiData's `getMaxWidth`.
- Full width is measured on the loaded window, not only the rows on screen. Reason: a width
  measured on screen is wrong after a scroll.
- Default width is vdrs's automatic width (up to 40). vdrs has no `default_width` option.
- Width 0 is refused. Use `-` to hide a column.
- Copies keep `width_set` and `width_floor` (`inherit_attrs`). Sessions do not save widths.
- **Every row (S-101).** `:resize-col-max-all` and `:resize-cols-max-all` measure every row in a job (`App::resize_max_all`).
  The job collects one column at a time. It does not measure the text of a Lua renderer.

## Sideways and view scrolling (S-101)

| Key | Longname | Does |
|---|---|---|
| `zh` `zl` | `scroll-cells-left`, `-right` | scrolls the column's one-line cells by its width less 2 |
| `gzh` `gzl` | `scroll-cells-leftmost`, `-rightmost` | shows the start or the end of the cells |
| `z` + arrow | `scroll-up`, `-down`, `-left`, `-right` | moves view and cursor by `scroll_incr` rows or columns |
| | `scroll-leftmost`, `-rightmost` | puts the cursor column at the left or right edge |

- `View.cell_pan` holds the offset per column name. `usize::MAX` means the end. `panned` (`src/widget.rs`) clamps it per cell, and draws
  `disp_truncator` where the left side hides text.
- Each arrow scrolls in its own direction. VisiData's `scroll_incr` is -3 and `scroll-left` subtracts it, so its `z<Left>` moves right.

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
- Display: `v` multi-line rows, `zv` and `gzv` the row height, `zj` `zk` `gzj` `gzk`
  scroll tall cells (see [display](display.md)).
- `z~` type-any drops the column's view cast (`Action::TypeAny`). `gz~` does it for the selected
  columns on the columns sheet.
- `z)` `g)` `gz)` contract N levels, every column, and every column N levels. `gM` melts by a regex
  (see [analysis](analysis.md)).
- Second keys as in VisiData: `gk` `gj`, `Home` `End`, `Del`, `S-Left` `S-Right`, `z"`, `gz"`,
  `F1`, `<C-h>` and `BS`. The guide's key list has all of them.
- `z%` and `z@` are view casts with a parse rule (`TypeCast::parse`). Both work on text only.
- Out by decision: `gz=` setcol-iter (no Python), `zO` per-sheet options.
- Not built (S-101):
  - `cache-col`, `cache-cols` (`gz'`): Polars computes each column when it needs it.
  - `setcol-formatter`: its choices are Python formatters.
  - `quitguard`: vdrs always asks about unsaved edits.
  - `jump-sheet-11` to `jump-sheet-20`: `:jump-sheet <name>` covers them.
  - `sysopen-mailcap`: on request.
- `<A-m>` memo-cell and `<A-S-m>` open-memos: see [analysis](analysis.md) (S-101).
- `z;` opens the ex line with `addcol-shell ` (S-99, see [analysis](analysis.md)).

S-78:

- `<C-o>` sysedit-cell: `App::sysedit_cell` writes the cell to a temp file and runs `$VISUAL`,
  `$EDITOR` or `vi`. A changed text dispatches `EditCell`, so it undoes and replays as `e`.
  Unchanged text adds no undo step.
- `g<C-o>` sysedit-selected edits the selected rows as a file (S-101, see [analysis](analysis.md)).
- `gI` on the sheets list (`S`, `gS`) describes the selected sheets still on the stack. Elsewhere
  `gI` is describe-all.

### VisiData longnames

- `Action::NAMED` (`src/action/ex.rs`) names each action once. `to_ex`, macros and sessions write these names.
- `Action::LONGNAMES` maps VisiData longnames to the same actions, so `:addcol-expr` runs `=`.
  Only `Action::from_name` and the completion of `:` read it. vdrs never writes these names.
- `:join-selected-<how>` and `:join-sheets-all-<how>` are longnames with an argument, so
  `exline::command` parses them.

## Leader profile (S-64)

`vd.option("leader", "true")` or `--leader` binds a `<Space>` tree of plain letters: a group (the noun), then
a verb. The tree is a static table in `src/plugins/config.rs`, as `VIM_KEYS` is.

- `LEADER_GROUPS` names the groups: `f` file, `r` rows, `e` cells, `c` columns, `c t` types,
  `s` sheets, `v` view, `p` plot, `h` help. `LEADER_KEYS` lists the leaves; each letter is
  chosen by hand. `<Space><Space>` opens the ex line.
- `leader_profile()` renders the leaves as `vd.bind` Lua lines, and `Plugins::apply_keymap` runs them, as
  it runs `vim_profile()`. A leaf's description is the first default key's
  description for its action, else its `SIGNATURES` text, else its name.
- Scope comes from case, never from the selection (G2):
  - A lowercase leaf acts on the cursor's row, column or cell.
  - An uppercase leaf runs the `g` form. Without a `g` form, it runs the pair: sort
    descending, paste before, unkey all, unselect.
  - A few lowercase leaves run a command that exists only as a `g` form: `c v`, `e =`,
    `s d`, `f p`.
- The keys apply when the app builds its keymap: at start and at a config reload. The profiles go
  first, so a `vd.bind` of the user wins wherever the option is set.
- The tree binds only `<Space>` chords and `VIM_KEYS` none, so the two options work in either
  order. A `vd.bind` of `<Space>` alone turns the tree off.
- Coverage (G1): `leader_covers_default_keys` fails on a default sheet action with no leaf
  and no row in `LEADER_EXCLUDED`. The exclusion classes are motions, prefixes, plot-canvas
  keys, the system clipboard, `z` variants and the rest given there.
- Modifier keys: `s b` previous sheet (`<C-^>`), `s x` cancel the sheet's jobs (`<C-c>`),
  `s X` cancel all jobs. Redraw and suspend stay ex only.
- Plot leaves (G4): `p p`/`p P` points, `p l` line (`:line-column`), `p b` and `p m` open the
  ex line on `bar` and `map`. There are no column heuristics for bar or map.
- A lone `<Space>` waits for the next key with no timeout, as every pending chord does.
- The first-run `init.lua` (`default_init_lua`) has the option commented out. Under it, an
  indented example `vd.bind` adds a leaf (`<Space> c m`). The indent keeps the example out of
  `default_init_lua_spells_out_the_defaults`, and `init_lua_leader_example_binds_a_leaf` runs it.
- The which-key popup under `<Space>` is in [prompts](prompts.md) (key hints).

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
- In the vim profile, `Q` followed by a letter records into that register (S-64 G5; it was `q`).
  Vim `Q` hides the default `Q` (`quit_sheet_free`), which stays an ex command.
- The macros sheet (`gm`) lists, rebinds and deletes macros. See [analysis](analysis.md) (S-36 E).
- VisiData's `.vd` / `.vdj` macro files are not read (direction decision 5).

## Open

- S-68: `z%` shows plain floats; VisiData shows the SI suffix again.
- S-26 R-d: `:` stays the ex line, although `:addcol-split` exists (S-101). Every ex command depends on `:`.
- S-26 D2: uppercase register append (`"A`) is not built.
- S-34 A3: rows do not slide (`J` `K` only say so on data sheets, `gJ` `gK` stay unbound).
- S-46 A: `'` is a live `Derive`, so an edit of the source placed before it shows in the copy.
  VisiData's copy keeps the old values.
- S-46 B5: a closed sheet keeps its memory until exit (`Q` frees it).
