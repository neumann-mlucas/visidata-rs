# S-64 — Leader profile and vdrs-own default keys

Status: **draft 2026-12-01**. Waits for the user's review of §3.
Depends on: S-04 (keymap), S-26 (vim profile), S-63 (which-key groups and titles).

## 1. Why

The default keys are VisiData's (S-26 §0). They have three ergonomic costs:

- Many common commands sit on shifted symbols: the casts `# % ~ @ $`, `| \` (select by
  regex), `^` (rename), `!` (key), `+` (aggregate), `&` (join), `*` (replace), `;` (capture).
- `z` has at least four meanings: the cell (`zy`), ask for a number (`zH`), the SQL form
  (`z|`), and the opposite (`z!`). Other `z` chords fit none of these (`zz zo zn zM zf`).
- `g` means "all or selected", but it also holds motions (`gg gh gl`) and unrelated
  commands (`gS gm gq gZ gP`).

S-63 shows the grammar on screen. This spec adds a second way in: a menu of plain
letters behind `<Space>`, noun first, then verb. It also tidies the few default chords
that vdrs added and VisiData does not bind.

## 2. Decisions (2026-12-01, with the user)

- **Hand-written tree.** We choose each letter. A test checks that every default chord's
  action is in the tree or on a named exclusion list (§3.4).
- **Explicit scope.** A lowercase leaf runs the base command on the current row, column
  or cell. Its uppercase leaf runs the `g` form (selected rows, all columns) if one
  exists, else the nearest twin (sort descending, unselect). A leaf never changes scope
  because rows are selected.
- **Separate option.** `vd.option("leader", "true")` turns the profile on. It combines with
  `vd.option("keymap", "vim")` and with the default keys.
- **Tidy vdrs-own chords.** The chords that VisiData does not bind can move (§4).

## 3. The tree

`<Space>` opens the which-key popup with the groups below. `<Space><Space>` opens the
ex prompt, VisiData's meaning of `<Space>`. Each row names the default key of the same
command, so the guide and the tests can check it.

### 3.1 Groups

| Key | Group | Leaves (leaf, command, default key) |
|---|---|---|
| `f` | file | `o` open `o` · `s` save `C-s` · `S` save all `gC-s` · `d` diff `:diff` · `j` join `&` · `J` join all `g&` · `n` new sheet `A` · `p` clipboard as sheet `gP` · `r` refresh `C-r` · `c` commit `zC-s` · `q` close sheet `q` · `Q` quit all `gq` |
| `r` | rows | `s` select `s` · `S` select all `gs` · `u` unselect `u` · `U` unselect all `gu` · `t` toggle `t` · `m` select by regex `\|` · `M` select by regex, any column `g\|` · `n` unselect by regex `\` · `N` unselect by regex, any column `g\` · `e` select by SQL `z\|` · `E` unselect by SQL `z\` · `=` select equal cells `,` · `f` filter `zf` · `a` add row `a` · `A` add N rows `ga` · `d` delete `d` · `D` delete selected `gd` · `x` cut `x` · `X` cut selected `gx` · `y` copy `y` · `Y` copy selected `gy` · `p` paste after `p` · `P` paste before `P` · `o` selected rows as a sheet `"` |
| `e` | cells | `e` edit `e` · `E` set column of selected `ge` · `=` set column of selected by SQL `g=` · `d` empty cell `zd` · `D` empty column of selected `gzd` · `x` cut cell `zx` · `X` cut column of selected `gzx` · `y` copy cell `zy` · `Y` copy column of selected `gzy` · `p` paste cell `zp` · `P` paste into column of selected `gzp` · `n` note `zn` · `o` open cell as a sheet `zEnter` · `O` open the cell's file `zo` |
| `c` | columns | `r` rename `^` · `k` key `!` · `K` unkey all `z!` · `h` hide `-` · `H` hide uniform `g-` · `v` unhide all `gv` · `n` new from SQL `=` · `x` replace by regex `*` · `X` replace in selected rows `g*` · `p` capture `;` · `i` row numbers `i` · `I` number selected rows `gi` · `f` fill down `f` · `a` aggregate `+` · `A` aggregate in the status line `z+` · `e` expand `(` · `E` expand all `g(` · `c` contract `)` · `u` unfurl `zM` · `z` frozen copy `'` · `w` full width `_` · `W` all full width `g_` · `s` sort ascending `[` · `S` sort descending `]` · `t` type → §3.2 · `+` more precision `A-+` · `-` less precision `A--` |
| `s` | sheets | `f` freq `F` · `F` freq of the key columns `gF` · `c` columns `C` · `C` columns of all sheets `gC` · `i` describe `I` · `p` pivot `W` · `m` melt `M` · `t` transpose `T` · `l` sheets list `S` · `L` sheets list with closed `gS` · `d` duplicate `g'` · `o` options `O` · `M` macros `gm` |
| `v` | view | `s` split `Z` · `S` close split `gZ` · `w` other pane `Tab` · `W` swap panes `gTab` · `b` sidebar `b` · `g` next sidebar page `C-g` · `z` center the cursor row `zz` · `v` visual mode `V` |
| `p` | plot | `p` plot column `.` · `P` plot numeric columns `g.` · `l` line plot of the column `:line` · `L` line plot of the numeric columns `:line` · `h` histogram `:hist` · `b` bars `:bar` · `m` map `:map` → §3.3 |
| `h` | help | `k` all keys `zC-h` · `v` version `C-v` |

### 3.2 Types (`<Space> c t`)

`i` int `#` · `f` float `%` · `s` text `~` · `d` date `@` · `c` currency `$` · `l` length `z#`.
Uppercase sets the type of the columns selected on the columns sheet (`g#` and so on).

### 3.3 Plot leaves without a default key

`<Space> p l`, `L`, `b` and `m` need four new actions. Each one picks its columns as
`.` and `g.` do (S-23 C1) and then runs the S-71 command.

| Leaf | Action | Columns |
|---|---|---|
| `l` | `LineColumn` | x = the first key column with numbers or dates; y = the current column. |
| `L` | `LineNumerics` | x as `l`; y = every visible numeric column that is not a key. |
| `b` | `BarColumn` | On a frequency sheet: `:bar`. Else label = the first key column, value = the current column. |
| `m` | `MapGuess` | lon = the first column named `lon`, `lng`, `long` or `longitude`; lat = the first named `lat` or `latitude` (case ignored). Group = the current column if it holds text. If a name is missing, the leaf opens the ex prompt with `map `. |

Each action gets an ex name (`line-column`, `line-numerics`, `bar-column`, `map-guess`)
and no default key. The messages for a missing key column are those of `.`.

Cost: 0.5 day.

### 3.4 Not in the tree

These stay on their keys only. The coverage test names each one.

- Motions and scrolling: `hjkl`, arrows, pages, `gg G gh gl`, `< > z< z>`, `{ }`, `zc c`.
- Search: `/ ? g/ g? z/ z? n N r`. These keys are already plain.
- Undo and redo `U R`, macro recording `m`, slides `H L gH gL zH zL`.
- Width by number `z_ gz_`, half width `z-`, expand by depth `z( gz(`, the `zs zu z{ z}` ranges.
- System clipboard `Y gY zY gzY zP gzP`, jobs `C-c gC-c`, redraw `C-l`, suspend `C-z`.

## 4. vdrs-own default chords

A scan of `$VDRS_VISIDATA` (`addCommand`, `bindkey`, `globalCommand`) finds these
default chords that VisiData does not bind, or binds to something else:

| Chord | Today | Change |
|---|---|---|
| `gz\|` | filter by regex | Remove. `zf` opens the filter prompt. |
| `zf` | clear the filter | Opens the filter prompt with the current regex. `<CR>` on an empty line clears the filter. |
| `D` | diff with a file | Remove. VisiData's `D` is `cmdlog-sheet`. `:diff` and `<Space> f d` stay. |
| `0` | leftmost column | Move to the vim profile. It is a vim meaning; VisiData has `gh`. |
| `V`, `zn`, `gP`, `C-q`, `C-6` | visual, note, clipboard sheet, quit, previous sheet | Keep. |

## 5. Which-key and hints

- The popup title names the group: `<Space> c = columns`.
- The `Prefix` rows of `<Space>` show the group name: `c → columns, 31 more…`.
- The hint line names a leaf's default key after the leaf fires: `<Space> c r rename
  (default ^)`. This teaches the VisiData keys to leader users.

## 6. Plan

1. §4 default chords. — verify: Harness tests for `zf` (prompt, prefill, empty clears);
   `D` and `gz|` give `no binding`; `0` moves left only in the vim profile.
2. `LEADER_PROFILE` in `plugins/config.rs`, the `leader` option. — verify: plugin test
   that binds every leaf to a known action, twice is once.
3. Coverage test: every default chord's action is in the tree or in §3.4.
4. Which-key titles and the hint line (§5). — verify: Harness test for `<Space> c`.
4a. The plot actions of §3.3. — verify: a Harness test per leaf; `m` on a sheet without
   a latitude column opens the prompt with `map `.
5. Guide: a leader section with the tree (a `data-keys` row per leaf), `docs/subsystems/keys.md`,
   `vd_replay` unchanged. — verify: `just check`.

## 7. Open questions

- Should `<Space>` alone (no second key within the which-key delay) still open the
  ex prompt? This spec says no: `<Space><Space>` does.
- `u` in rows means unselect. A vim user with both profiles has `u` = undo at the top
  level. The leaf has no conflict, but two meanings of `u` can confuse.

## 8. Addendum 2026-12-02: vim profile, modifier keys

Decided with the user after the TUI keymap survey (Neovim, Helix, Zellij, lazygit,
yazi, VisiData #3008 and `visidata/experimental/`).

### 8.1 Vim profile changes

| Key | Vim profile today | Change |
|---|---|---|
| `q` | record a macro | Back (`pop_sheet`), as the default keys. `q` means back in VisiData, less, lazygit, k9s and yazi. |
| `Q` | — | Record a macro. `@` plays it, as today. `ZZ` and `:q` stay. |
| `m` | set a mark | No change. |
| `u` | undo | Unselect the row, as the default keys. |
| `U` | unselect the row | Undo, as the default keys. |
| `R` | unbound | Redo, as the default keys. `<C-r>` also redoes, as today. |
| `go` | — | The first row and the first column (VisiData `go-home`, from `experimental/vimcompat.py`). |
| `0` | — (S-64 §4 moves it here) | Open: the leftmost column, the pair of `$`. The user decides. |
| `y`, `p` shapes | — | Wait. `experimental/clipboard_shapes.py` is not taken; the leader tree covers the clipboard. |

`vimcompat.py` also binds `<C-d>` and `<C-u>` to half pages. The vim profile
already has both.

### 8.2 Modifier keys

- No new default binds a `<C-…>` or `<A-…>` key. VisiData's own stay.
- Every default `<A-…>` key has a leader leaf: `<Space> c +` and `<Space> c -`
  (precision).
- Every default `<C-…>` key has a leader leaf or an ex command, so a key that a
  terminal or a multiplexer takes still has a way in. Leaves to add: previous
  sheet (`<C-6>`), cancel jobs (`<C-c>`, `g<C-c>`). Redraw (`<C-l>`) and suspend
  (`<C-z>`) stay ex only (`:redraw`, `:suspend`).
- Guide note: a multiplexer takes its keys before vdrs. Zellij's default preset
  takes many `<C-…>` keys, among them `<C-g>`, `<C-s>`, `<C-q>` and `<C-b>`. Its
  `unlock-first` preset takes only `<C-g>`. tmux takes `<C-b>` as its prefix. The
  note names the leader leaf or the ex command of each.

### 8.3 Sets and single keys

`keymap` stays a named set, and `leader` is a second set. `vd.bind` in `init.lua`
changes single keys after the sets. No option per key.
