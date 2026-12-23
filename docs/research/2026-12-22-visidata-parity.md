# Parity with VisiData 3.5.1

Date: 2026-12-22. This report replaces the one of 2026-11-16 (git keeps it).

- **Reference:** VisiData v3.5.1 (`1ae5da7a`, tagged 2026-12-14) and `develop` at `f5ac1019`. There is no 3.5.2 release.
- **vdrs:** `4351c2c` plus the fix for CSV files with irregular quotes.
- **Method:** VisiData's own registries (commands, keys, options, loaders), compared by name with vdrs. Then a check of each gap in the code, and probes with the dev build.
- "Not verified" marks a point that nobody ran.

## 1. Where vdrs stands

| Area | vdrs | VisiData | Note |
|---|---|---|---|
| Default keys on table sheets | 254 | 318 | 80 % |
| Core command names | 277 | 544 | 55 more exist under another name, 14 make no sense in vdrs: see §2 |
| Options with the same name | 36 | 281 | 138 of VisiData's are colors and display settings |
| Files of `sample_data` that open | 49 | 73 | |
| Replay corpus | 113 pass | 243 files | 25 known failures, 70 skipped, 10 untestable (8 of them need Python), 25 have no golden file |

Of the 267 command names that vdrs lacks, 198 are real gaps:

| Group | Commands | With a default key |
|---|---|---|
| Navigation and display | 44 | 19 |
| Plots | 42 | 35 |
| Columns, index, describe and directory sheets | 31 | 16 |
| Columns | 17 | 9 |
| Python | 14 | 7 |
| Rows | 13 | 7 |
| System | 10 | 1 |
| Menus | 9 | 9 |
| Command log | 8 | 6 |
| Types | 6 | 0 |
| Mouse | 4 | 1 |

VisiData's own tests use few of them. The most frequent are
`reload-selected` (6 uses), `columns-selected` (5), `slide-up` (4) and
`setcol-iter` (4).

## 2. What the count hides

**Covered under another name (55).** These need no feature work:

- The 24 `join-selected-*`, `join-sheets-all-*` and `join-sheets-top2-*` names: `&`, `g&` and `:join` take the join type.
- `color-cell`, `color-col`, `color-row`: `:color` with an SQL condition.
- `sort-asc-add`, `sort-desc-add`: `z[`, `z]`.
- `normalize-col-names`: `:clean-names`. `define-command`: Lua `vd.command`.
- Plot cursor moves, resizes and zooms.
- `edit-option`, `unset-option`: keys on the options sheet.

**No meaning in vdrs (14).** Examples: `cache-col` (Polars evaluates once),
`allow-error` (a test helper), `open-python-packages`, `no-op`.

**Same key, other meaning.** `:` opens the ex line (VisiData: split a column).
`D` and `Ctrl-d` do not open the command log. `zZ` asks for a split percent.

## 3. The 3.5.1 release

| Change in 3.5.1 | vdrs |
|---|---|
| Code execution from `.vds` files; new `allow_code` option | does not apply: vdrs has no `.vds` and no Python |
| Path traversal when it extracts a zip | does not apply: vdrs has no extract command. A member named `../evil.csv` opens as a sheet (probe) |
| Excel files open from inside an archive (#2557) | works (probe) |
| `-o` to a bad path exits with an error (#3276) | works: exit code 1 (probe) |
| `-o -` writes to stdout | works |
| `-f` with a remote URL | missing: no HTTP reader (§4.7) |
| `Ctrl+D` in `vimcompat` | page down in vdrs |

The replay corpus is still pinned to `5f67ff8a`, 19 commits before v3.5.1.
The new corpus gives the same result (113 pass), so the pin can move.

## 4. The missing feature sets

Size: S is under a day of focused human work, M is a few days, L is a week or more.
These are rough guesses.

### 4.1 Reading and writing text data — highest value

A user gets wrong or unreadable data here, so this comes before new keys.

| Gap | Effect today | Size |
|---|---|---|
| `encoding`, `encoding_errors` | A Latin-1 CSV shows `n�e` for `née`. A UTF-16 CSV reads as garbage. No option corrects it. | M |
| `null_value` | No way to say that `NA` or `-` means null | S |
| `csv_doublequote`, `csv_escapechar`, `csv_quoting`, `csv_dialect`, `csv_lineterminator` | A CSV with `\"` escapes can't be described | M |
| `row_delimiter` | No records split by another character | S |
| `save_encoding`, `json_indent`, `json_sort_keys`, `tsv_safe_*`, `save_filetype` | Fixed output form | S |
| `regex_flags`, `regex_maxsplit` | Fixed regex behavior | S |

`encoding` fits in one place: decode to a UTF-8 tempfile before Polars reads.
The big-file path stays as it is for UTF-8 files.

### 4.2 Saving to more formats

vdrs refuses `psv`, `txt`, `md`, `html`, `xlsx`, `sqlite`, `fixed`, `usv`,
`lsv`, `jsonla`, `xml`, `rec` and `org` with "unknown extension".
VisiData has 44 savers.

- **Cheap (S together):** `psv`, `usv`, `lsv`, `jsonla`, `txt`, `md`, `html`, `fixed`. All are text from the frame.
- **Useful (M each):** `xlsx` needs a new crate. `sqlite` reuses the commit code. `sqlite` also unblocks one replay file.
- **On request:** `rec`, `org`, `xml`, `jira`, `npy`, `dot`, `png`, `svg`.
- **Out:** `vds` and `xd`. They store Python and VisiData state.

### 4.3 Rows and columns

| Command set | VisiData keys | Size | Note |
|---|---|---|---|
| Slide rows | `J` `K` `gJ` `gK` `zJ` `zK` | M | S-34 A3 left it out: a lazy frame has no row position to swap. It needs an explicit order column |
| Random and context selection | none (`select-random`, `random-rows`, `select-around-n`, `select-duplicate-rows`) | S | |
| Select error rows | none | M | needs per-cell errors, which vdrs does not model |
| Freeze to values | `z'` | S | vdrs's `'` stays live |
| Split a column | `:` | S | vdrs binds `:` to the ex line; only the command is missing |
| Shell column | `z;` | M | runs a command for each row; needs a confirm rule |
| Scroll inside a cell | `zh` `zl` `gzh` `gzl` | S | |
| Scroll the view and the cursor (corrected by S-101) | `z` + arrows | S | |
| Memos | `Alt+m`, `Alt+M` | S | |
| Value map for display (`setcol-format-enum`) | none | S | unblocks 2 replay files |
| Edit selected rows in `$EDITOR` | `g^O` | S | |
| Save one column, copy its name, widen to the longest value | none | S | |

### 4.4 Special sheets

- **Columns sheet:** `Enter` (frequency of the column), `g-` on the selected rows, `&` (join columns), `gz@`, `gz%`. S-101 found that `Enter`, `g-` and `join-cols` already worked there; `g-` hides uniform columns only on other sheets.
- **Index sheet:** `g^R`, `z^C`, `gz^C`, `g^S` on the selected sheets. `gC` opens the columns of all sheets; whether it can take only the selected ones is not verified.
- **Describe sheet:** `zs`, `zu` select the rows behind a cell (S-101 found that both already worked).
- **Directory sheet:** `^O`, `g^O`, `y`, `gy`, and commit of a rename or delete.
- **Pivot sheet:** `addcol-aggr`.
- **Sheet stack:** `Alt+0`–`Alt+9`, jump by name, `g^^`, `g>`, `g<`, `rename-sheet`, `guard-sheet` with `quitguard`, options for one sheet (`zO`).

Size: M in total, except the directory commit. That one changes the user's files
and needs its own spec.

### 4.5 Plots

vdrs has the move, resize, zoom, grid and select keys. Two defects first:

1. `t` on a plot selects. It should toggle (`plot_dispatch`, `src/app/plot.rs`).
2. `plot_dispatch` passes each key it does not know to the sheet actions. `d` or `x` on a plot can then act on the plot's own sheet. The effect is not verified.

Missing:

- reference lines (`gx` `gy` `zx` `zy` `gzx` `gzy`);
- typed axis ranges (`x` `y`), aspect (`z_`) and fit of y (`g_`);
- small and doubling cursor steps (`zh`… and `gH`…);
- select and open for everything visible (`gs` `gt` `gu` `gEnter`);
- delete points, hide a series (`1`–`9`), palettes, mouse zoom and drag;
- SVG save, and the seaborn `*-ext` commands (Python, out).

Size: M.

### 4.6 Command log and replay

VisiData records each command. It shows them (`D`, `gD`, `zD`), saves them
(`Ctrl+D`) and replays a `.vd`, `.vdj` or `.vdx` file (`-p`, `Ctrl+K`).
vdrs has ex scripts, `:export` and macros for the same job.

- **A command log sheet:** M. vdrs can already write its actions as ex lines.
- **Replay of `.vdj` files:** M. `tests/vd_replay.rs` translates VisiData's command names today, and could move into the program. A file with a Python expression would stop with an error.
- **Save as `.vdj`:** M. Each vdrs command needs its VisiData name, and SQL expressions have none.

Decision 5 in `direction.md` forbids `.vdj`. See §6.

### 4.7 Loaders

The number is VisiData's line count, as a size hint.

| Class | Formats |
|---|---|
| Core, cheap | `psv` 19, `.arrows`, GeoArrow Parquet to CSV |
| Core, worth a spec | HTTP and HTTPS 131 (also REST pages) |
| Rust crate exists or is likely (not verified) | `dta`/`sav`/`xpt` 49, `npy` 129, `hdf5` 89, `shp` 109, `dbf`, `mysql` 140 |
| Lua loader fits | `vcf` 43, `eml` 64, `mailbox` 43, `jrnl` 57, `rec` 146, `conllu` 64, `orgmode` 432, `f5log` 1209, `fec` 301, frictionless 14, `grep` 124 |
| Low value here | `pcap` 417, `ttf` 106, `png` 97, `pdf` 46, `mbtiles` 139, `xword` 112, `imap` 75, git, airtable, bigquery, reddit, matrix, zulip |
| Out | `vds`, `pickle`: a pickle file can run code |

VisiData's separate apps, `vdsql` and `vgit`, are not counted.

### 4.8 Types

`ipaddr`, `ipnet` with `select-supernets` (S-69), `url`, `datedelta`,
`floatlocale`. None has a default key. Size: S each, M for the IP types.

### 4.9 Interface

- **Menus** (`Alt+F` and 8 more): M. The keymap already has the guide groups and labels.
- **Mouse:** vdrs has wheel and click, off by default. Missing: header drag, right click, plots, and on/off while running.
- **Themes:** 65 `color_*` and 73 `disp_*` options, and column separators. M: vdrs has theme colors, but not one option per part.
- **Sidebar and preview:** `gb`, `open-preview` on the frequency and directory sheets.
- **In-app guides:** 25 pages and a tutorial. vdrs has one HTML guide.
- **Start with no file:** VisiData opens the current directory. vdrs prints a hint and exits with code 2. S.

### 4.10 System

`reload-every`, `save-source`, `set-envvar`, process, CPU and memory sheets, `ping`.
Low value, S each. `reload-every` is the useful one: `:tail -f` covers only growth.

### 4.11 Python

The largest gap in kind, and the only one that no amount of work closes as is:

- expressions in `=`, `g=`, `z=`, `|`, `z|`: vdrs uses SQL;
- `gz=` with an iterator, `exec-python`, `import-python`, the Python prompt;
- the Python object sheets (`Ctrl+X`, `Ctrl+Y` with `g` and `z`);
- `.visidatarc` and Python plugins.

Expressions matter most: they are in daily use, and at least 9 replay
files stop on Python. Options:

| Option | Gives | Cost |
|---|---|---|
| A. Stay with SQL | no change | parity stops here |
| B. Translate a Python subset to SQL (S-21 C) | common forms: arithmetic, comparisons, `.upper()`, slices, `if`/`else` | M to L; edge semantics differ |
| C. Send rows to an external `python3` | nearly all expressions | L; slow on big files, a new dependency, and code execution from a script |
| D. Embed Python | everything, except VisiData's own objects | L; heavy build, against §9.5 |

**Decided on 2026-12-22: A.** VisiData's Python commands are a non-goal
(decision 18 in `direction.md`). The shell column (§4.3, S-99) covers a value
that SQL can't compute. This report had recommended B.

## 5. Proposed order

1. **Correct data:** `encoding`, `null_value`, CSV options; the two plot defects.
2. **Savers:** the cheap text group, then `xlsx` and `sqlite`; the `psv` reader.
3. **Small commands:** §4.3 and §4.4, without slide rows, the shell column and the directory commit.
4. **Plots:** reference lines, axis ranges, visible-range commands.
5. **Command log sheet and `.vdj` replay.**
6. **Shell column** (S-99).
7. **HTTP reader**, then slide rows and the directory commit.
8. **Types, themes, menus, mouse.**
9. **Remaining loaders**, as Lua loaders where one fits.

Steps 1 to 4 need no decision. Each step starts with a spec.

## 6. Decisions for the user

Answered on 2026-12-22: item 1 is A, SQL only. Item 2 is replay only. Item 3 is
Polars first, then Lua. Decisions 16 to 18 in `direction.md` record them. Item 4
is open.

1. **Python expressions:** A, B, C or D in §4.11. Decision 10 allows B "if the corpus or users justify it".
2. **`.vdj` files:** replay only (recommended), replay and save, or neither. This changes decision 5.
3. **Loaders:** is a Lua loader enough for parity, or must core read the format?
4. **Alpha:** does parity gate it? This report assumes no: S-82 keeps its scope rule and exit checks.

## 7. Differences that remain by design

Polars columns have one type and unique names. These follow from it, and
`tests/vd_replay/quarantine.txt` lists the files they fail:

- A column can't mix types: `1` and `1.0` in one JSONL column are one float column.
- Two columns can't share a name: vdrs renames one, or `=` replaces the first (S-73).
- vdrs reads a CSV `""` as null. VisiData counts it as a value.
- An error is not a cell value: sort, group and describe treat it as text or null.
- Blanks at the start of a quoted CSV field are removed (S-48).

vdrs keeps two advantages: joins and describe read the whole plan, not only the
loaded rows, and a save goes through a tempfile and a rename.

Not verified since the report of 2026-11-16: null text after a derived column
(#2476), footer totals after an edit (#3003), commit of hidden-column edits
(#3122), and NaN in a JSON save. A replay probe for each belongs in step 1.
