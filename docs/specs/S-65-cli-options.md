# S-65 — Command line options and the options sheet

Status: **scope approved 2026-12-02**; refined 2026-12-03. §7 has one open question.
Depends on: S-37 P0c (option registry, `O`), S-18 D6 (`vd.option`), the multi-file
open (`fix/alt-keys-multi-open`).

## 1. Why

`vd` takes any option on the command line and reads piped input without `-`.
`vdrs` takes only `-f`, `-S`, `--headless` and `--head`. A semicolon CSV, a file
with a title row, or a quick `| vdrs` needs an `init.lua` edit or does not work.

The option registry has 22 options. Several vdrs behaviours have a hard-coded
value where VisiData has an option of the same meaning: the CSV separator, the
column width cap, the wheel step, the date format. This spec adds those options,
the command line that sets any option, and the options sheet commands that
VisiData has and vdrs does not.

direction.md §1 and §9 item 9 stay: options are flat and global. No `zO`, no
per-sheet values, no four-level fallback.

## 2. Command line

### 2.1 What VisiData does (`visidata/main.py`)

- `--name value`, `--name=value`; `-` in the name becomes `_`. A bool option
  never takes the next argument: `--name` alone is `true`. Any other option
  always takes the next argument, even one that starts with `-`.
- By default (`-g`), an option sets the global value and also attaches to each
  file after it as a sheet option. `--header 0 a.csv --header 1 b.csv` therefore
  reads each file with its own value. After `-n`, an option attaches to the
  files only. `filetype` never becomes global.
- An unknown name is accepted without a message (a plugin may define it later).
- `--` ends the options. `-` without piped input is an error.
- `+row`, `+col:row`, `+sheet:col:row` place the cursor in the last file named
  before it. A column is a name or an index.
- With no file and piped stdin, it reads stdin. With no file and a terminal, it
  opens the current directory.
- Short forms: `-f` filetype, `-d` delimiter, `-c` config, `-N` nothing,
  `-p` play, `-b` batch, `-o` output, `-w` replay_wait, `-r` dir_depth.

### 2.2 What vdrs adds

| Form | Meaning |
|---|---|
| `--name value`, `--name=value`, `--name` (bool) | Sets option `name` for the rest of the run. `-` in the name becomes `_`. The value is checked as `:set` checks it. |
| Order | vdrs reads the arguments left to right. It sets each option, then opens the files after it. A load option (§3.1) therefore applies per file: `vdrs --header 0 a.csv --header 1 b.csv` works as in vd. A display option applies to the whole run; its last value wins. |
| `-g`, `-n` | Accepted and ignored, so vd command lines run. The left-to-right order gives vd's default (`-g`) result. With `-n`, only a display option differs: vdrs applies it to all sheets. |
| `--` | Ends the options, as vd. |
| `-d X` | `--delimiter X`. A separator option takes one ASCII byte; `\t` means tab. |
| `+row`, `+col:row` | The cursor starts there in the file named just before. A row is a number, 0-based as in vd (decided 2026-12-02), so a vd command line lands on the same row. A column is a name or an index. Before any file, it applies to the top sheet. A lower sheet loads later (it is stale until `q` uncovers it), so vdrs stores the position and applies it after that load. `+sheet:col:row` is out: vdrs has no subsheet tree at start. |
| No file, piped stdin | Reads stdin, as `-`. |
| No file, a terminal | Error, as today. vdrs has no directory sheet (§6). |
| `-N`, `--nothing` | Loads no `init.lua`, `options.lua`, `macros.lua` or `.vdrs.lua`. For bug reports and clean runs. |
| `-c FILE`, `--config FILE` | Runs `FILE` in place of `init.lua`. `options.lua` and `macros.lua` still load from the config directory. `.vdrs.lua` still loads, with its trust check. |
| `--headless` | Takes the same options, so `--headless --csv-delimiter ';' x.csv` works. |

An unknown `--name` exits with code 2. The message names the closest option, as
the did-you-mean of S-63 does. This differs from vd on purpose: vdrs has no
plugin that defines an option after start, so an unknown name is a typo. `--help` ends with a line: "every option on the
options sheet (O) works as --name value".

Precedence, last wins: built-in default, `init.lua`, `options.lua`, `.vdrs.lua`,
the command line, `:set`. The options sheet's `from` column shows
`command line`. `z<C-s>` on the options sheet saves only values set on the sheet,
as today; a command-line value stays out of `options.lua`.

A session (`-S`) and file arguments still conflict. Options and `-S` combine.

### 2.3 Parsing

clap cannot keep the order of options among paths. `main.rs` walks `argv` once
before clap:

1. If an argument is `--name[=value]` and `name` is in `OPTIONS`, it becomes a
   `Set(name, value)` step.
2. If an argument starts with `+`, it becomes a `Pos(text)` step.
3. Other arguments go to clap. A path becomes an `Open(path)` step.

Then `run` replays the steps in order. clap keeps `--help`, `-V`, `-S`, `-f`,
`--headless`, `--head`, `-N` and `-c`.

## 3. Options to add

Rule: add an option only if vdrs already has the behaviour with a fixed value, the
name exists in VisiData with the same meaning, and the value changes a common case.
Each one gets a row in `OPTIONS`, so `O`, `:set`, `vd.option`, completion and the
command line get it at once.

### 3.1 Load options (read when a file opens)

| Option | VisiData default | vdrs today | Note |
|---|---|---|---|
| `csv_delimiter` | `,` | `,` fixed | One ASCII byte (Polars `with_separator`). Semicolon CSVs. |
| `delimiter` | `\t` | `\t` fixed | The tsv separator; `-d`. |
| `csv_quotechar` | `"` | `"` fixed | One ASCII byte (`with_quote_char`). |
| `skip` | 0 | none | Lines to skip before the header. Polars `with_skip_rows`; it combines with `header`. |
| `max_rows` | 1000000000 | none | Rows to read from a source. Same default and meaning as vd. Polars `with_n_rows`, or `limit` on the plan. |
| `filetype` | `""` | `-f` | The same as `-f`; `-f` stays. |
| `clean_names` | false | none | Column names become `a_b` identifiers on open. vdrs expressions are SQL, so names with blanks need quotes; this removes that need. |

`header` already exists. A source stores the load options it opened with, as it
stores `header` now. `C-r`, sessions and the S-08 export then read the file the
same way. A session writes the stored options before its open line, so the
session format (S-29) gets the new options in the same way as `header`.

### 3.2 Display options (live)

| Option | VisiData default | vdrs today | Note |
|---|---|---|---|
| `disp_date_fmt` | `%Y-%m-%d` | Polars text | The strftime format of date columns that have no format of their own (S-35 C2 path). Default empty: as today. |
| `default_width` | 20 | 40, the autosize cap | The widest a column autosizes to (vd `sheets.py`: `min(width, default_width)`). vdrs keeps 40; the guide names the difference. |
| `scroll_incr` | -3 | 3 fixed | Rows per wheel step. VisiData's sign means direction; vdrs takes the absolute value. |
| `disp_scroll_context` | 0 | none | Rows kept visible above and below the cursor (vim `scrolloff`). It is a new behaviour, and small. |
| `disp_splitwin_pct` | 0 | `Z` halves | The second pane's share of the screen, in percent; 0: half. |
| `disp_truncator` | `…` | `…` fixed | Mark of a cut cell (`widget.rs`). |
| `disp_column_sep` | `│` | `│` fixed | Column separator (`widget.rs`). Under the header rule, the crossing stays `┼` only for the default value; another value is drawn as is. |

### 3.3 Behaviour options

| Option | VisiData default | vdrs today | Note |
|---|---|---|---|
| `bulk_select_clear` | false | none | `\|`, `,` and the SQL selects clear the selection first. |

### 3.4 Not added

- Python, cmdlog and replay: `config` as Python, `imports`, `play`, `batch`,
  `output`, `preplay`, `replay_wait`, `rowkey_prefix`, `debug`, `profile`.
- Loaders vdrs does not have: the API tokens, `pcap_*`, `s3_*`, `zulip_*`,
  `f5log_*`, `pdf_tables`, `graphviz_*`.
- `encoding`: Polars reads UTF-8 only (lossy). An option with one value adds
  nothing.
- `quitguard`: vdrs always asks before it discards edits. VisiData's default
  does not ask. An option would only turn the guard off.
- `undo`, `confirm`, `overwrite`, `visibility`, `load_lazy`, `col_cache_size`:
  no matching vdrs behaviour, or no use case.
- `disp_sidebar`: VisiData's sidebar is the help guide. The vdrs sidebar (`b`) shows
  stats and the plan, so the meaning differs.
- `disp_keycol_sep`: vdrs draws no separate key-column separator. The option would add a behaviour, not expose one.
- `describe_aggrs`: `I` already shows mean, median and stdev (`sheet/mod.rs`).
- The `color_*` and most `disp_*` characters: `vd.set_theme` covers colours.
  Add a character option when a user asks for it.

The registry grows from 22 to 37 options (36 or 35 after §7).

## 4. The options sheet

VisiData's options sheet (`visidata/optionssheet.py`) has commands that vdrs's `O`
lacks.

| VisiData | vdrs today | Change |
|---|---|---|
| `e` and `Enter` edit | `e` only | Bind `Enter` too. On a bool, both toggle. |
| `e` on a bool toggles, no prompt | prompt | Toggle, as VisiData. `U` does not restore it: `SetOption` is not undoable today, and this spec keeps that. |
| `d` unsets (back to the default) | none | Add `d`. `from` becomes `default`. If `init.lua` or `.vdrs.lua` set the value, the toast says that file sets it again at the next start. |
| `zO` sheet options | none | Not added (§1). `zO` stays unbound. |
| `module` column (expert) | `from` column | Keep `from`. Add `command line` as a value. |
| guide text: `e`, `d`, `z<C-s>` | hint line (S-63) | The sheet's hint line becomes `e edit · d default · z^S save · q back`. |

`z<C-s>` keeps its behaviour: it writes only the options changed on the sheet.
`d` adds a removal to those changes, and `z<C-s>` then deletes that option's line
from `options.lua`. A value from `init.lua`, `.vdrs.lua` or the command line is
never written.

## 5. Guide and S-15

- Guide: a "Command line" section with §2.2, the new option rows, and the
  options sheet keys. `data-keys` rows for `Enter` and `d` on the options sheet.
- S-15: the CLI block, the option list, the options sheet row.
- The VisiData differences list: `-g`/`-n` ignored, no directory sheet, no
  `zO`, no replay flags.

## 6. Plan

1. Argument walk (§2.3): `Set`, `Pos`, `Open` steps. — verify: unit tests on
   `argv` lists (order, `=` form, bool form, unknown name, `+col:row`).
2. Piped stdin without `-`, `-N`, `-c`. — verify: `tests/pty.rs` case with a pipe;
   a plugin test that `-N` loads no config.
3. `from = command line`, precedence. — verify: Harness test that opens with a
   command-line option and checks `O`.
4. Load options §3.1, stored on the source. — verify: reader tests per option;
   a Harness test for `--csv-delimiter ';' a.csv --header 0 b.csv`; session and
   `C-r` keep them.
5. Display and behaviour options §3.2, §3.3, one commit each. — verify: a Harness
   test each.
6. Options sheet §4. — verify: Harness test for `Enter`, bool toggle, `d`, and
   `z<C-s>` after `d`.
7. Guide, S-15. — verify: `just check`.

## 7. Open questions

- Decided 2026-12-03: a load option after the last file applies to nothing, as vd. vdrs
  also shows a toast: `--csv-delimiter after the last file: no file reads it`. vd says
  nothing, and the option is then a silent typo.
- Open: `disp_scroll_context` and `bulk_select_clear` break the rule of §3. vdrs has
  neither behaviour today, so each option adds a feature. Keep them (and widen the rule),
  or move them out of S-65?
- Deferred (2026-12-02): a `group` column on `O`. The name prefixes (`csv_`, `disp_`)
  group the options for now.
- Later: a batch convert, `vdrs a.csv -b -o a.parquet`. It needs no cmdlog, only
  open and save. It fits `--headless`; a spec of its own.
- Later: a directory sheet when no file is given, as vd. vdrs opens a directory as
  one Parquet table today, so the two meanings conflict.
