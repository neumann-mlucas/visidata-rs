# Prompts and command line

This subsystem turns typed text into actions. It covers the `:` ex line and its
commands, `:s` substitute and the search-hit sheet, and every other prompt
(`/`, `=`, `+`, `e` …). Each prompt and command has one description: label,
completion, preview, help line and history kind. The subsystem also shows key
hints (which-key popup, hint line, did-you-mean). It parses the `vdrs` command
line and owns the option registry and the options sheet `O`. It also answers
programs that ask a running vdrs what is open (the agent socket).

Source specs: S-06,
S-28,
S-63,
S-65,
S-66,
S-95,
S-111.

## Ex line (S-06)

S-06 has no spec file. The grammar is the hand-written parser in `src/exline.rs`.

- `exline::parse` takes `:cmd args` and returns `Vec<Action>`. It strips a
  leading `:` and blanks.
- `:42` goes to row 42 (`GotoTop` then `CursorDown`).
- `:s…` goes to `exline::substitute` first (see S-28 below).
- `exline::command` has one `match` arm per built-in command.
- Any other name falls back to `Action::from_name`: every named action runs as
  `:kebab-name` (`:select-all`). Input-layer actions are refused.
  Cursor and slide actions take a count (`:cursor-down 3` = `3j`); macros record
  counts this way.
- Errors are `exline::ExError`: `Usage`, `Unknown`, `Empty`, `NoArgs`.
- Arguments split with `exline::split_args`: blanks separate, `"…"` and
  `'…'` group, `\` escapes. An unterminated quote is a usage error.
- A file argument of `-` is refused for `:tail` and `:diff`: the TUI cannot
  reopen stdin.

Ranges (`:5,20 cmd`, `:%`, `:g/re/cmd`, `g{sql}`) parse in
`src/exline/range.rs` (`exline::ranged`, `exline::Rows`). They belong to S-26 B.
`App::run_ranged` collects the row ids in a job, then runs the command as if
those rows were selected.

### Command signatures (S-66 §3)

`src/exline/signatures.rs` holds `exline::SIGNATURES`: one `Signature` per
built-in command.

- `Signature { names, usage, text, args }`. `names[0]` is the name; the rest
  are aliases.
- `text` is the description in guide markup. `Signature::help` is its first
  clause (`keymap::label`).
- `args: &[Arg]` gives the argument kinds for completion. `Arg::Rest(k)`
  repeats `k` for every later argument.
- `Arg` kinds: `Column`, `Columns` (comma list), `Path`, `Source` (sheet or
  file), `OptionName`, `OptionValue`, `Aggregator`, `Expr`, `Values`, `Number`,
  `Text`, `OneOf(words)`, `Pairs(keys)` (`key=<column>`), `Rest(kind)`.
- `parse` reads its usage texts through `exline::usage_of` in a `const`. A
  command without a signature therefore fails the build.
- `exline::commands` and `exline::command_names` list what `:` completes:
  built-ins, then named actions.

Decisions in force:

- One table feeds the parser's usage, completion, the `:` menu note and the
  user guide. Reason: no second list can drift.
- The guide's ex table is generated from `SIGNATURES` (`src/guide.rs`, S-80).
  This doc does not repeat it; see the user guide, section `#extable`.

Tests in `src/exline/tests.rs`:

- `every_parsed_command_has_a_signature` checks each `command` arm.
- `listed_commands_exist` checks that each listed name parses.
- `user_guide_commands_exist` and `user_guide_examples_parse` check the guide.

## Substitute and search hits (S-28)

### `:s`

`:[range]s/<regex>/<replacement>/[g][i]`. Any ASCII punctuation after `s` is
the delimiter, except `- _ \ " '`.

- `\<delim>` is the delimiter itself.
- `g` replaces every match in a cell; without it only the first. `i` prefixes
  `(?i)`.
- The replacement takes Rust `regex` syntax (`$1`, `${name}`).
  `exline::vim_backrefs` rewrites `\1` to `${1}` and `\\` to `\`.
- Rows, in this order: a range; else the selection; else the filtered view's
  rows (a scan job, `App::substitute`); else every row.
- Scope: the current column only.
- `Sheet::replace` (`src/sheet/edit.rs`) adds `PlanStep::Replace { column,
  pattern, replacement, all, rids }` and one undo step.
- A non-text column is refused: `<col> is <type> in the data: replace works on
  text (* makes a text copy)`.
- A read-only sheet refuses it (`make_editable`).
- `:save`, sessions and `:export` replay the step. Polars and DuckDB exports
  live in `src/export/python.rs` and `src/export/sql.rs`.

Decision S1: no range and no selection means every row of the view. The toast
names the rows, and `U` undoes.

### `*`, `g*`, `gz*`

These keys open the `Prompt::Subst` prompt. It takes `search/replace`.
`input.rs` adds `(?i)`, because VisiData's `regex_flags` default is `I`. Every
`$` in the replacement is literal (Python `re.sub`).

- `*` (`SubstMode::NewColumn`): a new column `<col>_re` after the current
  one, a text copy with every match replaced.
- `g*` (`SubstMode::Selected`): in place on the selected rows.
- `gz*` (`SubstMode::SelectedAll`): in place on the selected rows of every
  visible text column. One undo step covers all columns; one failure restores
  all.

`App::subst_prompted` (`src/app/actions/edit.rs`) runs all three.

### `:hits`

`:hits <regex>` pushes a hit sheet. No default key opens it, because `g/` is
VisiData's search of all columns.

- `Sheet::hits_from` (`src/sheet/meta.rs`) builds it from `Sheet::search_hits`
  in a job (`src/app/actions/nav.rs`).
- Columns: `row` (from 1), `column`, `value`, then the key columns.
- Cap: 100,000 hits. The toast then says `100000+ hits (capped)`.
- `Origin::Hits { parent }`: a derived, read-only sheet.
- `Enter` switches to the parent, with the cursor on that cell. The hit sheet
  stays on the stack; `S` returns to it.
- Decision S2: the hit sheet is not exported. `export::source` refuses every
  origin except files and tails.
- No `]q`/`[q`: `n` and `N` on the parent walk the same hits.

## Prompt table (S-66)

`src/app/prompts.rs` describes every `Prompt` (enum in `src/app.rs`).
`Prompt::spec` returns a `PromptSpec`:

- `label`: the prompt text.
- `complete: Option<complete::Context>`: what Tab completes.
- `preview: Option<prompts::Preview>`: what the preview shows.
- `help`: the dim line while the text is empty.
- `history: Option<HistoryKind>`.

The `match` has no `_` arm, so a new `Prompt` variant does not compile until
it has a spec. A test checks that each label and help is not empty. Input,
render and preview code read the spec; no other table maps prompts.

### Help line (S-66 §4)

- An empty prompt shows `PromptSpec::help` after the label (`src/app/render.rs`).
- On the `:` line, a command that takes arguments shows its help in the
  [command panel](#command-panel-s-86-s-113-s-114). A Lua command shows its own
  `usage` and `help` after the prompt text.
- `:set <name>` shows `now "40" (default "40", from init.lua) — <help>`.
- Otherwise the `:` line shows the usage while the text fails to parse
  (`Preview::ExUsage`). The command panel shows the usage of a
  built-in command instead.

### History per kind (S-66 §4, §8)

`↑` and `↓` walk one history per `prompts::HistoryKind`. `prompts::Histories`
holds them; `exline::History` is one list.

- `Ex`: the `:` line, in `$XDG_STATE_HOME/vdrs/exline_history`.
- `Regex`, `Expr`, `Path`: in `$XDG_STATE_HOME/vdrs/history/<kind>`.
- `Value`: memory only, for the session. Reason: it holds cell contents.
- A file keeps the newest 1000 lines. A push skips a repeat of the last line.
- A Postgres password is redacted before a push (`pg::redact_all`).
  `:set fake_seed` stays in memory only.
- `crate::state_path` points to a per-process temp dir under `cfg!(test)`.

## Completion (S-63 §5, S-66 §4, S-114)

`src/app/complete.rs` lists candidates; `App::tab_complete`
(`src/app/input.rs`) applies them.

- Tab completes the word before the cursor, only with the cursor at the end.
- One candidate replaces the word. Several write their common prefix and open
  a menu above the status line: one row per candidate, with a note.
- Later `<Tab>` and `<S-Tab>` cycle the menu. Any other key closes it and edits
  the line.

The command menu (S-114):

- While a command name is typed on the `:` line, the menu opens without a key
  (`App::refresh_command_menu`, `Menu::auto`). `command_menu` set to `false`
  opens it only after Tab. A line number or a range opens no menu.
- `<CR>` runs the text of the line, never the first row of the menu.
- `complete::command_menu` ranks the commands. Names that start with the word
  come first.
- From three letters (`MEANING_MIN`) on, the commands that the word describes
  follow: a word of the name, of the menu note, then of the whole description
  starts with it. `SYNONYMS` adds the word that vdrs uses for what people type
  (`average` → `aggregat`).
- If nothing matches, the letters in order do (`subsequence`).
- The description of a command is its text in `SIGNATURES`, its key's
  description, its text in `src/action/about.rs`, or the help of a `vd.command`.
  The test `every_command_says_what_it_does` fails on a command without one.

What each `complete::Context` lists:

- `Ex`: first the command name. Its note is `key · help`, or the help alone.
  Then each argument by `Signature::arg`, or by the Lua command's spec.
- `Expr`: the identifier before the cursor, as a column. A name that is not a
  plain identifier gets double quotes.
- `ColumnRegex` (`c`): column names, regex-escaped.
- `Aggregators` (`+` `g+` `z+`): the name after the last blank, with a note.
  Lua aggregators follow the built-in ones.
- `Path` (`D`): files in the typed directory.
- `Values { regex }` (`e`, `ge`, `/`, `?`, `|`, `\`, `gz|`, `r`): the column's
  values, most frequent first, at most `VALUES_MAX` (200). `regex` escapes each.
- `CurrentName` (`^`): the current column name.

Value completion:

- A background `value_counts` over the view's first `VALUES_ROWS` (100,000) rows
  fills `App::values`. It is cached by sheet, `ScanStamp` and column. Counted
  whole, a column of 10M distinct values took 2 GB and seconds (2026-12-19); the
  menu lists only the 200 most frequent, which a sample finds.
- Until the job lands, the loaded window's values show, titled `(first 1024
  rows)`.
- `r` uses the first key column.
- On `e`, Tab on the untouched prefill clears it and lists every value.

Argument kinds on the `:` line:

- `OptionValue`: `true`/`false` for a bool, a `Kind::Choice` list, else the
  current value.
- `Source`: sheets on the stack, then paths.
- `Column` keeps a leading sign (`:sort -am<Tab>`).
- `Columns` completes the word after the last comma.
- `Number` and `Text` list nothing.

## Prompt previews (S-63 §6, S-66 §5)

`src/app/preview.rs` shows what `<CR>` would do as a dim note after the prompt
text (`PromptPreview`).

- A preview never changes data and never adds an undo step or a jump.
- Searches and `c` move the cursor. `<Esc>` and `<CR>` first restore the cursor
  where the prompt opened (`restore_prompt_origin`).
- A scan of the view runs as a job; the note shows `…` until it lands. A
  cancelled scan still runs to its end. A newer text waits, so at most one scan
  runs.
- A search preview's hits fill the search cache (`App::search_hits`), under the
  key `<CR>` gives the search. `<CR>` and `n` then jump without a scan. If `<CR>`
  comes while the preview still scans the same text, that scan is the search
  (`App::search_from_preview`): `n` waits for it, and its hits make the jump.
- A bad regex or expression shows its error as the note. `sqlexpr::explain` writes an expression's error in one
  line: it names the real columns, not the `__vdrs_*` ones, and shows how SQL says it.
- `render::scroll_prompt` cuts the start of a text that would push the cursor off the line.
- No preview runs Lua.

`Preview` kinds and what they show:

- `Scan`: `match 3 of 120` (searches), `would select 42` / `would unselect 42`,
  `would keep 42 of 1000` (`gz|`).
- `Expr` (`=` `g=`): five values from the cursor row and the type.
- `Subst` (`*` `g*` `gz*`): the cursor cell, before → after.
- `Capture` (`;`): the cursor cell's groups.
- `GoCol` (`c`), `GoColNumber` (`zc`): move the cursor.
- `NameTaken` (`^` `za`), `Slide` (`zH` `zL`): `→ after <column>`.
- `SetCount` (`ge`): `would set N rows`.
- `Aggregate` (`+`): results over the view, a job. Only names that a blank has
  finished count, so typing inside a name starts no scan.
- `ExpandCount` (`z(` `gz(`): `→ N columns`, from the schema.
- `PathExists` (`D`): `no such file`.
- `MacroKey` (`m`): `replaces <action> on <key>`.
- `ExUsage` (`:`): see the help line above.

Decisions in force:

- Previews are notes on the status line, not a preview layer in the sheet.
  Reason: same answer for less code.
- `:type` has no cast preview. Reason: a cast reads the source, so it needs a
  scan job, and `U` undoes a wrong cast.
- `ge` with a literal value and `zH`/`zL`/`z_` apply in one key and undo; no
  live preview of the slide or width itself.

## Command panel (S-86, S-113, S-114)

`src/app/command_preview.rs` owns a panel on the right half of the main area. It shows
while the ex line holds a command, and explains it (`explained`). While the line holds only
the start of a name, the panel explains the first command of the menu. For seven commands it also checks the line and previews the result:
`:pivot`, `:melt` (`:unpivot`), `:plot`, `:line`, `:map`, `:bar` and `:addcol-aggregate`.

The help (`Help`, `src/app/command_preview/help.rs`), from top to bottom:

- What is wrong with the line, if something is.
- The usage and the description of the command. The guide shows the same text.
- For the seven commands, a line per parameter (`PREVIEWS`). `▸` marks the next one to type,
  with every column or aggregator it takes. A given parameter shows its value.
- For another command that takes a column or an expression: the columns of the sheet.
- For the seven commands, examples on the columns of the sheet, and the keys of the result.
  An example that needs a column the sheet lacks is left out.

A panel too small for all of it drops parts: first the text after its first clause, then
the examples and keys, then all but the usage and the next parameter. If there are no
parameter lines, only the text is cut.

With `command_menu` off, a command without a preview gets its panel at the blank after its
name, because many names start with another name. A wrong argument shows after the prompt text, not in the panel.

The preview:

- `App::refresh_command_preview` runs on every ex-line key and on a paste. Same text: no
  work.
- States, in order:
  1. A bind error (`args::bind_partial`): the error, then the help. A last word that only
     names a parameter (`by=`, `b`) is no error: that parameter is next.
  2. Half typed: the last item, with no blank or comma after it, that a column name (or
     an aggregator name) starts with. Its parameter is next; no
     error. `order=` items lose their sign first; `cast=` items are not columns.
  3. A complete column item the sheet lacks: `unknown column: x`.
  4. A missing positional parameter: the help.
  5. Else `exline::parse`, and one `preview` job runs the command's builder on the
     sample. The last body stays on screen until the job lands.
- `:bar` alone previews the bars of a frequency sheet; on another sheet it waits for
  `<x>`. `:melt` alone melts the visible non-key columns, as `Enter` does.
- The sample: the first `PREVIEW_ROWS` (10,000) rows of `view_plan()`, with the steps
  cleared and a default view. `:addcol-aggregate` keeps the keys, sort and type casts,
  because its sheet form reads them.
- `:addcol-aggregate` shows only the `by=` and `order=` columns, `col`, and the new ones.
- A chart in the panel is drawn by `draw_sheet`, as its sheet. Bins and dots come from
  half the sheet area. A bar chart that doesn't fit adds `N of M bars` to the title.
- `JobDone::CommandPreview` carries the text it was made for; a result for other text
  is dropped.
- No side effects: no sheet push, no undo step, no macro step.
- The panel doesn't change the table's scroll or `viewport_cols`: both use the width
  without the panel, so the table and a chart made on `Enter` look as without it.
- Decided 2026-12-19: the sample for every command, charts included (a chart of the
  whole view reads every row per key); the right half, not the whole sheet area.

## Key hints (S-63)

`src/app/hints.rs` owns the which-key rows, the hint line and did-you-mean.
Key text always comes from the keymap (`hints::key_for`). A rebound key shows
its new key; an unbound action drops out.

### Which-key popup

- It shows after a prefix (`Dispatch::Pending`). `hints::rows` gives one row
  per next key, from the winning chord (the last declaration).
- A next key that only starts longer chords shows as a `Prefix` row.
- Rows group by the first segment of `keymap::menu_path`: Prefix, File, Edit,
  View, Column, Row, Data, Plot, System, Help, Other.
- The popup uses the sheet width and up to two thirds of its height. Groups
  flow into columns. `<PgDn>` and `<PgUp>` turn pages (`page 1/2 · PgDn PgUp`).
- The title gives the keys typed and `hints::prefix_meaning`: `g = all /
  selected rows`, `z = cell, or ask for a number`, `gz = column of selected rows`.
- With option `leader` on (S-64), a popup under `<Space>` follows the leader tree
  (`hints::leader_rows`):
  - The title and each sub-group row name the group (`leader_group`): `<Space>c = columns`.
  - The leaves share one header, the group name, in `LEADER_KEYS` order. Sub-groups come after
    them, under `groups`.
  - Each leaf row ends with the key that runs the same action outside the leader:
    `rename current column  ^`. `key_for` reads the live chords without the `<Space>` ones, so
    under the vim profile it names the vim key. An action with no such key shows its ex name.
  - With `leader` off, a user's own `<Space>` chord shows the usual popup.
- Option `which_key_delay` (ms, default 0) holds the popup back.
- Not built on purpose: a text filter inside the popup. Every printable key
  after `g` or `z` is a chord, so no key is free.

### Hint line

`App::hint_line` fills the status line's left side when nothing else owns it.
Option `disp_hints` (default `true`) turns it off.

- Siblings: after a chord with `g`, `z` or `gz` forms, `hints::siblings` names
  them until the next key. Not after a cursor motion, and not after the active
  sheet changed.
- Context, by sheet: freq, columns, sheets list, options, describe, a struct or
  list column, an empty sheet.
- The first screen, before any command, shows `F freq · [ sort · / search · s
  select · = new column · zC-h keys`. Other sheets show nothing after the first
  command (S-54).

### Did you mean

`hints::no_binding` builds the message for an unbound sequence. It names up to
three bound chords: the same last key under another prefix (`g`, `z`, `gz`,
none), then with the other case. The typed prefix sorts first.
Example: `no binding: gX — did you mean gx, X? (zC-h: all keys)`.

## Lua command descriptions (S-66 §6)

- `vd.command(name, fn, opts)` takes an optional `opts` table:
  `help`, `usage`, `args`, `complete` (`plugins::api::command_spec`).
- `args` names a kind per position: `column`, `columns`, `path`, `sheet`,
  `option`, `aggregator`, `expr`, `type`, `values`, `number`, `text`. A table of
  strings is a fixed word list. The last kind repeats.
- `complete(word, index)` returns strings or `{ text, note }` pairs. It wins
  over `args`. It runs on the UI thread once per Tab.
- An unknown key or kind is an error at config load.
- `help` shows in the `:` menu note and the help line; `usage` on the help line.
- `vd.register_aggregator(name, fn, { help = … })`: the `+` menu lists it with
  its help as the note.
- Not added: Lua previews, and Lua changes to built-in prompt help.

## Command line (S-65 §2)

`src/cli.rs` walks `argv` before clap, because clap cannot keep options in
their place among paths. `cli::walk` returns `cli::Step`s and the clap flags.
`main.rs` `run` replays the steps left to right.

- `--name value`, `--name=value`, `--name` (bool = `true`). `-` in the name
  becomes `_`. A non-bool option always takes the next argument.
- `options::check` validates the value, as `:set` does.
- Order: each option is set, then the files after it open. A load option thus
  applies per file: `vdrs --header 0 a.csv --header 1 b.csv`. A display option
  applies to the whole run; its last value wins.
- An unknown `--name` exits with code 2 and names the closest option (prefix,
  else Levenshtein distance). Reason: vdrs has no plugin that defines an option
  after start, so an unknown name is a typo. vd accepts it silently.
- A load option (`options::is_load`) after the last file gives a start warning:
  `--<name> after the last file: no file reads it`.
- `-g` and `-n` are accepted and ignored. `--` ends the options.
- `-d X` is `--delimiter X`. `-w X` is `--replay-wait X`.
- `+row` and `+col:row` place the cursor in the file named just before. Before
  any file, they apply to the top sheet. The row counts from 0, as in vd. The
  column is a name or an index. `App::start_at` stores it; it applies when the
  rows land. `+sheet:col:row` is not supported.
- No file and piped stdin: reads stdin, as `-`. No file and a terminal: exit
  code 2, `give a file to open, pipe one in, -S <session> or -p <log>`.
- clap flags: `-f`/`--format`, `-S`/`--session`, `-p`/`--play`, `--headless`, `--head`,
  `-b`/`--batch`, `-o`/`--output`, `-N`/`--nothing`, `-c`/`--config`, `--listen`,
  `--allow-exec`, `--remote`, `--server`
  ([agent socket](#agent-socket-s-95-s-112)), `-h`, `-V`.
- `-N` loads no `init.lua`, `options.lua`, `macros.lua` or `.vdrs.lua`.
- `-c FILE` runs `FILE` in place of `init.lua`. `options.lua`, `macros.lua`
  and `.vdrs.lua` (with its trust check) still load. It conflicts with `-N`.
- `-p LOG` replays a VisiData log ([core](core.md#visidata-logs)). It conflicts with `-S` and `--headless`.
  After it, `name=value` is a value for the log (`cli::Walk::values`), as in VisiData. After `--` it is a file.
- `-S` with a file argument exits 2. Options and `-S` combine.
- `--headless` takes the same options.
- Batch mode, as VisiData's `vd -b -p script -o FILE`:
  1. `vdrs -b -S session.vdrs -o out.csv` opens the files, replays the session
     and saves the top sheet to `out.csv`, as `:save` does. Then it exits.
  2. `vdrs -b in.csv -o out.parquet` converts a file.
  3. `vdrs -b in.csv -o -` writes to stdout in the format of option
     `save_filetype` (default TSV). `app::batch` saves into a temp directory and copies
     the file, because savers replace the file they write.
  4. `-b` needs `-o`, and `-o` needs `-b`. `-b` conflicts with `--headless`.
- `app::batch` runs the app with no terminal. It draws into an off-screen
  200x50 screen and waits on `driver::pump_unlimited`. That is the loop of the
  scenario `Harness` without its time limit, so a slow save can end.
- Batch mode starts the load into memory with the first window. The TUI
  starts it after the first window lands, so the screen comes first. On 1M
  rows this saves 0.17 s (2026-12-20).
- A step that fails stops the batch. vdrs prints the first error status
  (as `Ctrl+E` lists it) and exits 1, and it saves nothing. A step that opens
  a prompt or a confirm also exits 1.
- A step fails when it calls `App::fail`. As in VisiData, where `vd.fail`
  stops a replay, these steps fail:
  - bad input: a bad regex, number, column or predicate;
  - a command that can't run here: no rows selected, nothing to undo, a
    closed sheet, a command for another sheet type;
  - an I/O error.
- These steps only set a toast and do not stop a replay, as VisiData's
  `vd.status`: a move or search that finds nothing, a row or column number
  clamped to the table, a note. `App::report` takes an `Ok` note or an
  `Err` error. Test: `scenario::lua::source_stops_at_a_refused_step`.
- `just bench-vd` uses batch mode to time vdrs against VisiData
  ([perf](perf.md)).
- `--help` ends with `Every option on the options sheet (O) works as --name value`.

Precedence, last wins: built-in default, `init.lua`, `options.lua`,
`.vdrs.lua`, the command line, `:set`. `Plugins::set_cli_option` records
`from = command line`. `Plugins::reload` applies command-line values again
after a config reload.

## Agent socket (S-95, S-112)

The socket is experimental: its methods, answers and flags can change or go away in any release.
The guide and `vdrs --help` say so. The [API level](#api-level-s-111) tells a client what changed.

`vdrs --listen` lets a program of the same user, such as a coding agent, read
the open sheets. The program runs `vdrs --remote <method> [params]`. All
methods except `exec` and `input` only read, and these two need `--allow-exec`.
`src/remote.rs` owns the messages and
`src/remote/socket.rs` the socket. `src/app/remote.rs` owns the methods.

### Socket

- `--listen` uses `$XDG_RUNTIME_DIR/vdrs/<pid>.sock`. `--listen=<path>` names
  another file. Without `XDG_RUNTIME_DIR` a path is required.
- vdrs opens the socket before it opens files. If it cannot, it exits with
  code 2.
- vdrs replaces a socket file that refuses connections, because a killed vdrs
  leaves one. It never removes a file that is not a socket. A socket that
  another process answers on is an error.
- The socket file has mode 0600. vdrs also compares the user id of each client
  with the owner of the socket file, and closes the connection if they differ.
- The start shows `listening on <path>`. A quit removes the file.
- Unix only. Other platforms, and the browser build, exit with `unix only`.

### Messages

- JSON-RPC 2.0, one message per line, at most 1 MiB. A longer line gets error
  -32600, and vdrs closes the connection.
- A connection stays open after other errors.
- `App` gets the requests of a connection in order. Each answer goes out when it
  is ready, so a client matches answers by `id`. `state` answers while an `exec`
  runs.
- A connection has at most 16 requests without an answer (`OPEN_MAX`). At the
  limit, vdrs reads the next one after an answer.
- If a client closes the connection, vdrs drops its open requests. A client that
  closes only its sending side (`nc -N`) still gets its answers, and then vdrs
  closes the connection. A full close sets `EPOLLHUP` and a half close does not
  (`hung_up`). The tests of both cases also pass on macOS.
- A request needs an `id`. Batches are refused.
- The connection task sends each request to `App::run` over a channel. Only
  `App` reads its own state.
- While another program has the terminal, such as `$EDITOR`, `App` waits for it.
  The connection tasks then answer each request with -32005, also one that
  waits already (`remote::while_away`). Without this, a program that asks from
  inside the editor and the editor wait for each other.
- Error codes: the standard ones, -32000 (Polars failed), -32002 (unknown
  sheet), -32003 (timeout), -32004 (vdrs quit before it answered), -32005 (another
  program has the terminal), -32006 (a prompt or a question waits for the user),
  -32007 (`exec` or `input` without `--allow-exec`) and -32008 (`exec` for a sheet that is
  not active). A command that got -32004, -32005, -32006 or -32008 did not run. `exec` uses -32000 for a command
  that shows an error.

### Methods

- `help`: how to use the socket, the API level, each method with its
  parameters, and the names of all commands, actions and options. `{"topic": "sort"}` gives usage, text and keys. A topic is a name,
  a key, or a word to search for. The answer comes from the running app, so it
  has the user's keys, option values and Lua commands. It never shows the value
  of `fake_seed`, because the seed undoes the masks.
- `state`: the mode (`App::mode`, as `ctx.mode` in Lua); the sheet stack; the columns, cursor, filter, sort and number of
  selected rows of the active sheet; the running jobs; the last 10 messages.
  `cursor.row` counts from 1, as the title bar. `active.data` is
  `Sheet::count_gen`: it changes when rows or cells may have changed, also at
  `U`. Each message has `n`, which grows by one and never repeats.
- `state {"sheet": 3}` also gives the key `sheet`, which describes that sheet as
  `active` describes the active one.
- `rows`: cells as the grid shows them. A null cell is JSON null, and an error
  is `#ERR`. Parameters: `sheet`, `offset` (from 0), `limit` (50, at most
  1000), `columns`, `selected` and `timeout_ms` (30000). A hidden column is an
  error, so a column that the user hides stays private.
- `rows` runs on a copy of the sheet in a background task (`Sheet::reader`).
  It does not move the view. It shares the row order of a sorted view.
- An unknown parameter is an error, so a misspelled one does not go unseen.
  A number past its limit is an error too.

### Commands: `exec`

`exec {"command": "sort amount"}` runs one ex line, with or without the `:`. It
follows `nvim_exec2` and `nvim_get_mode` of Neovim.

- It answers when the command and its background jobs ended:
  `{"output": "<messages, one per line>", "sheet": 4, "mode": "normal", "done": true}`.
  `sheet` is the active sheet after the command, such as the one that `:freq-col` opened. The next `rows`
  sees the result. The row count may still run, so `state` can give `rows` as null.
- The command acts on the active sheet, which the user can change at any time. With
  `"sheet": 3`, the command runs only if sheet 3 is active when it starts. If
  not, the answer is error -32008 with the active sheet.
- `command` is one line. A client that wants two commands sends two requests.
- If the command shows an error, the answer is error -32000 with that text.
- `App::pump_execs` runs one command at a time, in the order of the requests. A
  command waits until the jobs and macro steps before it end.
- A message of a command that the user runs meanwhile is part of the output.
- If a prompt or a question is open, the answer is error -32006, and the command
  does not run.
- If the command opens a prompt or a question, `exec` answers at once. `mode` is
  then `input` or `confirm`, and `output` has the question. The user answers it, or
  the client does with `input`. To wait for the user, a client subscribes to `mode`.
- If the client closes the connection, a command that still waits does not run. A
  command that runs goes on.
- The command does not change `.` repeat and is not part of a macro that the user
  records. The command log has it. `U` reverts a change to a sheet.
- A command that quits or starts `$EDITOR` gets its answer first. The connection
  task prefers an answer that is ready to -32004 and -32005.
- If the user quits or starts `$EDITOR` while the command runs, `exec` answers
  with `"done": false`. The command ran and its jobs did not end, so the client
  must not send it again.

### Keys: `input`

`input {"keys": "y"}` types keys, as `nvim_input` of Neovim.

- The key text is the one of `:normal` (`normal_keys`): `<CR>` and `<C-c>` name a
  key, and any other character is itself.
- The keys go to `App::on_key` in one batch, so they do what the keys of the user
  do. They change `.` repeat and go into a macro that the user records.
- It answers at once with `{"mode": "normal"}`, the mode after the keys. It does
  not wait for jobs. To wait, a client sends an `exec` or subscribes to `busy`.
- It does not wait behind an `exec`. `<C-c>` cancels the job of a running one, and
  `y` answers its question.
- A bad key name is error -32602, and then vdrs types no key.
- `help` tells the client to prefer `exec`, because keys depend on the bindings of
  the user and on the mode.

### Changes (S-111)

`subscribe` answers with the full `state`. After that, vdrs sends a
notification for each change on the same connection:

```json
{"jsonrpc": "2.0", "method": "changed", "params": {"active": {"id": 4, "selected": 12}}}
```

- `params` has the shape of `state`, with only the keys that changed and their
  new values. `active.id` is always there.
- If another sheet becomes active, all watched keys of `active` are in the
  notification.
- A notification never holds cells. If `active.data` changed, the client reads
  the cells with `rows`.
- `only` lists the keys of `state` and of `active` to watch. `active` stands
  for all its keys. An unknown key is an error. The first answer is always the
  full state.
- A client that watches a key of `active` also hears of another active sheet,
  because the key then has the value of that sheet.
- `count` closes the connection after that many notifications. With it, an agent
  can wait for the user with one command that ends:
  `vdrs --remote subscribe '{"only": ["selected"], "count": 1}'`.
- A second `subscribe` on a connection replaces the first. To unsubscribe, the
  client closes the connection. vdrs closes it when it quits.

How it works:

- `App::draw` and the 16 ms tick call `App::publish_state`. It builds the state
  only if a client is subscribed and the screen was drawn since the last one,
  and at most every 100 ms. The tick sends the last state of a burst.
- A `watch` channel holds the newest state. A slow client skips states, so it
  never fills memory and never stops `App`.
- Each connection task compares the new state with the last one it took
  (`remote::Subscription`). `App` does not know what a client watches. A
  comparison cannot miss a change, as named events with a call at each place
  could.
- Notifications do not wait for the requests of the connection.

### Events from Lua: `vd.rpcnotify`

`vd.rpcnotify(name, data)` sends an event to clients, as `rpcnotify` of Neovim. A
client asks for events by name with `subscribe {"events": ["review"]}`:

```json
{"jsonrpc": "2.0", "method": "event", "params": {"name": "review", "data": {"row": 4}}}
```

- `events` works with `only` and `count`. With `events` and without `only`, the
  client gets no `changed`. The first answer is the full state in both cases.
- `vd.rpcnotify` returns the number of clients that asked for the name. A binding
  can tell the user that nobody listens. Without `--listen` the number is 0.
- `data` is a value that JSON can hold (`api::to_json`). A function, a table with
  holes or that contains itself, NaN and text that is not UTF-8 are Lua errors. An
  empty table is an object.
- Any Lua function can call it, not only a binding.
- States can be merged, but events cannot. A connection holds 64 events
  (`EVENTS_MAX`). If a slow client falls behind more, vdrs drops the oldest and
  sends `{"missed": <n>}` as the `params` before the next event.
- `remote::send_event` finds the clients in a static list, because the Lua VM has
  no way to `App` while it runs. A subscription that ends leaves the list.

### API level (S-111)

- `METHODS` in `src/app/remote.rs` is the one list of methods and parameters.
  `help`, the parameter checks and the `no method` error read it.
- `help` gives each parameter its type, limits, default and text, so a client
  can check that a method or a parameter exists.
- `help` gives `"api": {"level": 1, "compatible": 1}`, as Neovim does with
  `api_level` and `api_compatible`.
- `API_LEVEL` grows by one in each release that changes the methods.
- `API_COMPATIBLE` is the oldest level whose clients still work. A new method,
  parameter or answer key keeps it. A removed or changed one raises it.
- A client must ignore answer keys that it does not know.
- `tests/api/released.json` holds the methods of the last release. The test
  `the_api_level_grows_when_the_methods_change` fails if a method changed and the
  two levels did not. It cannot see a changed answer key, so raise the level by hand
  for one.
- After a version bump in `Cargo.toml` the same test fails until
  `UPDATE_GOLDEN=1 just test the_api_level` writes the file, and the file of the Lua API (S-16). Level 1 is open until
  v0.1.0, the first alpha release.

### Client

- `--remote` takes the rest of the command line. It opens no file and loads no
  config.
- It asks `--server=<path>`, else `$VDRS_SOCKET`, else the only live socket in
  `$XDG_RUNTIME_DIR/vdrs/`. If several are live, it lists them.
- `PARAMS` is a JSON object. If the method needs exactly one text, that text works
  too: `vdrs --remote exec 'sort amount'` and `vdrs --remote input '<C-c>'`. A text
  that starts with `{` is JSON (`plain_param`).
- It prints the result as one line of JSON. `subscribe` then prints the
  `params` of each notification, one line each, until vdrs closes the
  connection. The exit code is then 0.
- Exit code 0 is a result. Code 1 is
  an error from vdrs, printed on stderr. Code 2 means that no vdrs got the
  request.

### Child programs (S-111)

- `remote::command` starts the programs that the user names, with the absolute
  socket path in `VDRS_SOCKET`: `$EDITOR`, `$BROWSER`, the commands of
  `:addcol-shell`, the clipboard commands and DuckDB.
- `$VDRS_SOCKET` in an `:addcol-shell` command is that variable, unless a
  column has its name.
- A vdrs without `--listen` changes nothing, so its programs inherit the
  variable of an outer vdrs.
- Lua `os.execute` and `io.popen` do not get the variable, because they start
  programs outside vdrs code.

### Security

- An agent sends what it reads to its model provider. The guide says so, and
  `--listen` is off by default.
- A cell can hold text that reads as an instruction to the agent. `help` tells
  the agent not to follow it. That is advice, not a barrier, so a client can
  only read by default. Neovim has no such limit.
- `--allow-exec` lets a client do what the user can do in vdrs. This is no sandbox.
  `:addcol-shell` and a save onto a file that exists ask first, but a client can
  answer the question with `input`. `help` tells it to leave the answer to the user.
- `rows` refuses a hidden column, but a client with `--allow-exec` can show the
  column first.

## Options and the options sheet (S-65 §3, §4)

`options::OPTIONS` (`src/options.rs`) is the flat, global registry. Each
`options::Opt` has `name`, `kind`, `default`, `apply` and `help`. `O`, `:set`,
`vd.option`, completion and the command line all read it. No per-sheet values
and no `zO`.

Rule for a new option: vdrs already has the behaviour with a fixed value, and
VisiData has the name with the same meaning.

### One store for option values (S-106)

`options::Options` holds each value once, as checked text. `Options::value` gives
the set value or the default. `App::option_value`, `App::option_count` and
`Options::is_on` read it at the moment of use. No typed copy exists in `Options`.

`Opt.apply` says who follows a change. `App::apply_option_live` matches on it:

- `Open`: the next open reads it into `ReadOpts`. `filetype` is not in `ReadOpts`.
- `Theme`: `Theme::set_display` parses it into the snapshot that drawing reads.
- `Cells`: as `Theme`. The column widths are also measured again.
- `Effect`: `App::option_effect` updates something outside the store: the clipboard,
  the DuckDB command, the S3 client, the scheme colours or the validation mode.
- `OnUse`: nothing to do.
- `Start`: the value applies from the next start.

`Theme::display_from` builds the snapshot at startup and on a config reload. A
reload also runs `App::option_effect` for each `Effect` option.
`every_theme_option_changes_the_theme` (`src/theme.rs`) fails if a `Theme` or
`Cells` option has no arm, or if its default differs from the palette's.
`option_effect` panics on an `Effect` option without an arm, and each reload test
runs all of them.

### Load options (S-65 §3.1)

The options with `Apply::Open` are the ones a file reads when it opens: `clean_names`,
`csv_delimiter`, `csv_doublequote`, `csv_escapechar`, `csv_quotechar`,
`csv_quoting`, `csv_skipinitialspace`, `delimiter`, `dir_depth`, `dir_hidden`,
`encoding`, `encoding_errors`, `filetype`, `header`, `max_rows`, `null_value`,
`postgres_schema`, `regex_skip`, `skip`, `xlsx_meta_columns`.

- `reader::ReadOpts` holds them, except `filetype`. A source keeps the `ReadOpts` it opened
  with (`LoadedSource.read`).
- `ReadOpts::changed` lists the non-default ones that the source's format reads. A session writes them around
  its `:open` line (`src/session.rs`).
- `:export` refuses a sheet read with non-default `ReadOpts`
  (`src/export/source.rs`).
- A separator option (`Kind::Byte`) takes one ASCII byte; `\t` is a tab.
- `:set <option> ""` sets an option to empty text (S-98). A session needs it to
  set `null_value` and `csv_escapechar` back.

### Display options (S-65 §3.2)

`Theme::set_display` (`src/theme.rs`) applies them live:

- `disp_date_fmt`: strftime format of date columns without a format of their own.
- `default_width`: the autosize cap. Default 40; VisiData's is 20.
- `scroll_incr`: rows per wheel step, and rows or columns per `z` + arrow (S-101). VisiData's sign is ignored.
- `regex_maxsplit` (`OnUse`): splits `:addcol-split` makes at most in a cell (S-101). Default 0: no limit.
- `disp_splitwin_pct`: the second pane's percent; 0 is half. `zZ` opens
  `:set disp_splitwin_pct `.
- `disp_truncator`: the mark of a cut cell.
- `disp_multiline_focus`: with `v`, only the cursor row is tall; false: every row
  ([display](display.md), S-68).
- `disp_scroll_context` (vim `scrolloff`, VisiData's option): rows kept on screen
  above and below the cursor. `widget::clamp_view` scrolls for it. Default 0.
  - The value stops at half the screen, so a big value keeps the cursor in the middle.
  - At the first and the last row the cursor reaches the screen's edge. The view
    never scrolls past the last row.
  - `:screen-top` and `:screen-bottom` (`H` `L` in the vim profile) stop that many
    rows from the screen's edge, as vim's, unless the edge is the table's first
    or last row.
  - `goto_row` moves the loaded window (1,024 rows) before the context rows leave
    it, so the context holds across window edges.
  - Not built: VisiData's alias `disp_scrolloff` and its `toggle-scrollfix`.

### Options sheet

`O` (`:options`) opens `App::open_options` (`src/app/optsheet.rs`). Columns:
`option`, `value`, `from`, `default`, `description`. `App::options_dispatch`
handles its keys.

- `e` on `value`, or `Enter`: edit the value. On a bool, both flip it without
  a prompt.
- `d`: back to the default. If a config file set the value, the toast says
  that file sets it again at the next start.
- `z<C-s>`: write the options changed on this sheet to `options.lua`. A `d`
  deletes that option's line. Values from `init.lua`, `.vdrs.lua` or the
  command line are never written.
- `SetOption` is not undoable, so `U` does not restore a value.
- The hint line shows `e edit · d default · z^S save · q back`.

## Open

- `disp_column_sep`, `bulk_select_clear`: not added. Add on request.
- A `group` column on `O`: deferred.
- Agent socket: `subscribe` covers the active sheet only. A client may need the
  changes of another sheet.
- Agent socket: a client that mirrors the cursor may need states more often than
  every 100 ms.
- Agent socket: a method that runs Lua, as `nvim_exec_lua`. It waits for a caller.
  Until then, a client can `exec` a command that the user defined with
  `vd.command`.
- Agent socket: typed cells in `rows`. It waits for a client that has to parse the
  text. Until then, a client can export with `:save`.
- Agent socket, not planned: TCP, Windows pipes, an MCP server, and `exec` on a sheet
  that is not active. Jobs, prompts and messages belong to the active sheet, and a
  command on another one would act where the user does not look.
