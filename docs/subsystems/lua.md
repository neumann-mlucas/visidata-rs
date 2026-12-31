# Lua plugins and sessions

vdrs embeds one Lua 5.4 VM (mlua) that runs the user's config files. Lua code binds keys, adds ex commands, loaders, aggregators, renderers, event hooks, status bars and sidebar pages. Sessions save the sheet stack as a `.vdrs` ex script that `:source` and `vdrs -S` replay. The user guide (`docs/index.html`, sections `#lua`, `#recipes`, `#wf-session`) holds the full API reference.

Source specs: S-09, S-10, S-16, S-29, S-40, S-97

## Plugin host (S-09)

### What ships

- `src/plugins.rs::Plugins` owns the VM, the config paths and their mtimes, the renderer memo, the sidecar directory and the command-line options.
- `src/plugins.rs::Registry` lives in the VM's app data. It holds every registration: key patches, loaders, aggregators, renderers, callbacks, commands, handlers, bars, pages and options.
- `src/plugins/api.rs::install_api` builds the global `vd` table on a fresh VM (`Plugins::empty`).
- `Plugins::load` never fails. It returns `(Plugins, Option<String>)`. A Lua error keeps everything registered before the error, and the error comes back as a warning.
- The app shows the warning as a toast. `--headless` and `-b` print it to stderr.

### Config files and load order

All files run in one VM, in this order (`Plugins::load_from`, `Plugins::load_full`):

1. `init.lua` (`$XDG_CONFIG_HOME/vdrs/init.lua`, `config::default_config_path`).
2. `options.lua` next to `init.lua` (written by `O` then `z Ctrl-s`).
3. `macros.lua` next to `init.lua` (written by macro recording).
4. The project `.vdrs.lua`, if trusted (see "Project config").

- The first interactive start writes a commented default `init.lua` (`config::ensure_default_config`, `config::default_init_lua`). It never replaces a file.
- `vdrs -N` loads no config file. `vdrs -c FILE` runs `FILE` in place of `init.lua` (`Plugins::load_for_cli`). With `-c`, `options.lua`, `macros.lua` and `.vdrs.lua` still load.
- `package.path` gets `<global>/lua/?.lua` and `<project>/.vdrs/lua/?.lua` (`Plugins::set_dirs`). `vd.config_dirs()` returns `{ global, project }`.
- `Plugins::exec` records the running file name in `Registry.loading`. The `O` sheet shows it as each option's source.

### Hot reload

- `App::reload_plugins_if_changed` (`src/app/actions/files.rs`) runs on the 2 s tail tick and after `g O` (`OpenConfig`) closes the editor.
- `Plugins::reload_if_changed` compares the mtimes of `init.lua` and `.vdrs.lua`. It does not watch `options.lua` or `macros.lua`, because vdrs writes those itself.
- A change builds a fresh VM from the same files (`Plugins::reload`) and re-applies the command-line options.
- `App::install_plugins` swaps in the new host, rebuilds keymap and theme, applies each `Apply::Effect` option (clipboard, DuckDB command, S3, validation), toasts `init.lua reloaded` or the warning, then fires `reload`.
- Decision: reload rebuilds everything. No `vd.unregister` exists, so no registration can leak across reloads.

### Plugin shapes

| Shape | API | Consumer |
|---|---|---|
| Keymap | `vd.bind(layer, keys, action, desc?)`, `vd.unbind(layer, keys)` | `Plugins::apply_keymap` appends patches after the defaults; last declaration wins |
| Command | `vd.command(name, fn, opts?)` | `:name args`; `opts` gives `help`, `usage`, `args`, `complete` |
| Loader | `vd.register_loader { name?, extensions?, patterns?, open }` | `plugins::open` (see "Loaders") |
| Aggregator | `vd.register_aggregator(name, fn, opts?)` | `:pivot` and its live preview; `fn` gets the column values as a Lua list |
| Renderer | `vd.register_renderer { column \| dtype, render }` | grid cells via `Plugins::render`; `render` returns text or a style table |

- `vd.bind` takes an action name, a list of steps (a macro), or a Lua function (`Action::Lua(id)`).
- `vd.unbind` pushes a patch with no chord: `apply_keymap` removes every binding of the keys so far, defaults too (`Keymap::remove_all`). The keys miss, so an unbound digit counts again. Until 2026-12-19 it bound `Action::Redraw`, which showed `unbound` in the key popups.
- Every options table checks its keys (`api::check_keys`): `vd.on`, `vd.augroup`, `vd.register_aggregator`, `vd.register_renderer`, `vd.register_loader`, `vd.push_sheet`, as `vd.command` and `vd.set_theme` did. A misspelt key fails at load and lists the keys the table takes.
- Errors start with the function's name (`vd.bind: unknown layer "floppy" (sheet, input)`).
- `vd.command` refuses names outside `[a-z0-9_-]` and names of built-in commands. Same name replaces.
- Aggregators and commands of the same name replace the old one. Renderers keep first-match order, because they have no name.
- `Plugins::render` memoizes results per `(column, dtype, Debug text of value)`. It clears the memo at 100 000 entries. Renderers must be pure.

### Errors

- Config error: the warning toast described above. The previous registrations of that run stay.
- Loader error: the open fails with `OpenError::Plugin`.
- Renderer error: the cell falls back to the default display, with no message.
- `vd.on` handler error: one toast line `vd.on <event>: <message>`. Other handlers still run.
- Bar error or slow bar call: see "Status line and title bar".
- B16: Lua that runs past its budget stops with the error `stopped after <n> s: a loop that never ends?`. The error
  takes the path of that entry point above. `plugins::bounded` sets the deadline, and an instruction hook (every
  10,000 instructions) checks it. The budget is 10 s (`RUN_BUDGET`) for config, keys, events, loaders, `poll` and
  aggregators. It is 1 s (`DRAW_BUDGET`) for renderers, bars, sidebar pages and completion. A nested call keeps
  the outer deadline. One long C call (`string.rep`) can't be stopped.

### Threading

The VM runs on the UI thread, except for aggregators (`Aggregator`). Loaders, callbacks, handlers and bars are synchronous. A live loader's `poll` also runs on the UI thread (`loaders::LuaSource`).

### Where an extension belongs

Pick the lowest rung that works for a format:

1. Polars has a `scan_*` for it: use it.
2. A good Rust crate exists and the format has high value: an in-tree Cargo feature.
3. The dependency is heavy, encumbered or GPL-incompatible: a workspace `vdrs-ext-<fmt>` crate behind a feature.
4. The format's own CLI reads and writes it: an external program with Parquet tempfiles (`src/duckdb.rs`, `vd.option("duckdb_cmd")`).
5. Otherwise: a Lua loader.

Decision: no dylib plugins. Rust has no stable ABI, and Lua already covers "no recompile". Decision: one VM for all plugins, because a VM per plugin costs memory and gives no isolation gain. Decision: Lua 5.4, not Luau.

## Lua API surface (S-10, S-112)

The guide section `#lua` documents every function. The `vd` table holds:

- Registration: `register_loader`, `register_aggregator`, `register_renderer`, `register_page`, `bind`, `unbind`, `command`, `on`.
- Config: `option`, `set_theme`, `statusline`, `titlebar`, `bar.statusline`, `bar.titlebar`, `reset`, `config_dirs`.
- Events: `off`, `augroup`, `clear_group`, `handlers`.
- App (inside a callback): `sheet`, `toast`, `push_sheet`, `exec`, `query`.
- Version: `api` (S-16).
- Agent socket: `rpcnotify` (S-112), which works everywhere.
- Introspection and data: `loaders`, `fake` (S-70).

Notes:

- `vd.sheet()` returns `{ name, cursor = { row, col }, column, column_names, value }` (`Plugins::ctx_table`). A value goes to Lua as `api::to_lua` gives it: integers (a `UInt64` too, when it fits an `i64`), numbers, booleans, `nil` for null, else text.
- `vd.push_sheet { name?, columns, rows }` takes row arrays. Decision: rows, not column arrays or records, because rows keep an explicit order and are nil-safe.
- `vd.push_sheet` and `vd.exec` queue their work. The app runs it after the callback returns (`Plugins::take_output`), so a callback never re-enters dispatch.
- `vd.rpcnotify(name, data)` sends an event to the clients of the agent socket at once and returns how many listen. [prompts](prompts.md#agent-socket-s-95-s-112) describes the event.
- `vd.option(name, value)` takes text, a boolean or a number, and checks it as text with `options::check`. Options `keymap` and `leader` bind their profile when the app builds its keymap (`Plugins::apply_keymap`).
- `vd.set_theme` takes a colorscheme name or a table `{ base, <colour key> = … }` (S-97). Keys come from `Theme::COLOR_KEYS`. An unknown key or bad colour is an error that names the key.

### Versioning (S-16)

- `vd.api` is `{ level = 1, compatible = 1 }`, with the rule of the
  [agent socket](prompts.md#agent-socket-s-95-s-112). `level` grows by one in each release that changes the
  API. `compatible` is the oldest level whose configs still work.
- The two numbers are `API_LEVEL` and `API_COMPATIBLE` in `src/plugins/api.rs`. The socket has its own two, because
  the two APIs change at different times.
- `tests/api/released-lua.json` holds the function names of the last release. The test
  `the_api_level_grows_when_the_lua_functions_change` reads the names from the real `vd` table. It fails if a name
  changed and the levels did not. It cannot see a changed argument, so raise the level by hand for one.
- After a version bump, `UPDATE_GOLDEN=1 just test the_api_level` writes this file and the file of the socket.
- Level 1 is open until v0.1.0, the first alpha release.
- A deprecated function works for at least one more release. Its first call in a session shows the toast
  `vd.<name> is deprecated: use <other>`. Its removal raises `compatible`. No function is deprecated today, so no
  code shows this toast yet.
- A release that breaks a config also says so in its release notes. This is not a freeze: the API freezes at the
  beta (decided 2026-12-28).
- The names of actions and ex commands in `vd.bind` and `vd.exec` are outside the promise.

### Queries (S-16)

`vd.query(sql, fn)` reads the data of a sheet. `vd.sheet()` gives only the names and the cell at the cursor.

- `sql` goes through `Sheet::sql_plan`, as `:sql` does: `self` is the view of the active sheet, and `s<id>` is another
  open sheet.
- The call is queued in `LuaOutput::queries`. `App::lua_output` starts one job per query before it runs the sheets and
  the commands of the callback, so the query reads the sheet as the callback saw it.
- The job carries the Lua function. When it ends, `App::lua_query_done` calls the function through
  `Plugins::call_query`, with the budget and the output handling of a key binding. So `fn` can queue another query.
- A failed query is a result, not a failed job: `fn` gets `nil` and the text. If the job panics, the user sees a toast
  and `fn` is not called.
- A cancel drops the job. A config reload drops every query (`App::drop_lua_queries`), because the functions belong to
  the old Lua state.
- `QUERY_ROWS` limits a result to 40,000 rows. A larger result is an error, because a cut result looks complete. The
  job asks for one row more, so it does not collect the whole table. The UI thread builds the Lua tables: a release
  build took about 200 ms for 100,000 rows of 10 columns (half text), measured with `mlua` alone on 2026-12-28.
- An event handler cannot query. It gets the toast of `vd.push_sheet`.
- The command log has a row for the Lua command if a function of its queries opens a sheet (`cmdlog::LuaRun`). The row
  names the sheet that the command ran on, and one command makes one row.

Rejected: `vd.frame` with `Series` methods, because SQL is the one expression language
([direction](../direction.md), decision 18). A `vd.query` that waits, because it freezes the UI. A `vd.rows` as in the
agent socket, because it gives no aggregates.

## Event hooks (S-29, S-40 A)

### API

- `vd.on(event, [opts,] fn)` returns an integer handler id. `opts` takes `group`, `pattern`, `once`.
- `vd.off(id)` removes one handler and returns whether it existed.
- `vd.augroup(name, { clear = true })` returns `name`. `clear` defaults to `true`, so re-running a file replaces its handlers.
- `vd.clear_group(name)` removes every handler of the group.
- `vd.handlers()` lists `{ id, event, group, pattern, once }`. `:handlers` shows the list as a sheet (`Plugins::handler_rows`).
- `pattern` is a glob or a list of globs with `*` and `?` only (`events::glob_regex`). A glob without `/` matches the file name. A glob with `/` matches the full path (`events::glob_hit`).
- `vd.on` refuses `pattern` on events without a path (`events::PATHLESS`: `quit`, `tick`, `reload`).
- Derived sheets have no path, so a pattern never matches them.

### Events

`events::EVENTS` lists them. `App::fire_event` (`src/app/hooks.rs`) runs them on the active sheet.

| Event | Fires | Extra fields |
|---|---|---|
| `open` | a file, tail or part list sheet is on top and its first window is in | `path`, `format` |
| `push` | any new sheet is on top and its first window is in | `path`, `format`, `origin` |
| `loaded` | right after `push` | `path`, `rows` (empty while counting) |
| `save` | after a save job writes | `path`, `rows` |
| `enter` | a sheet becomes active (`App::follow_link`), the first sheet at start too | `path` |
| `tick` | the 2 s tail tick | none |
| `reload` | after hot reload or `:trust` | `paths` (the `init.lua` path) |
| `quit` | before exit, before autosave | none |

- `App::fire_push_hooks` fires `open`, `push` and `loaded` once per sheet. Sheets that hook commands create fire nothing, so hooks cannot loop.
- Each handler gets the `vd.sheet()` table plus the extra fields.
- `vd.exec` commands from a handler go to `App::macro_queue` as ex steps.
- An `open` handler that runs `:open`, `:o`, `:tail` or `:source` is skipped with a toast.
- `vd.push_sheet` in a handler is refused with a toast. It works only in `vd.bind` and `vd.command` functions.
- `once` handlers are removed before they run.

Decision: new events need a real caller. `edit`, `sort`, `filter` and `column` wait for one.

## Sessions (S-29)

A session is a `.vdrs` text file of bare ex commands. Decision: an ex script, not a Lua table, because it is readable, diffable and hand-editable. Decision: no `.vdj` compatibility.

### Writer: `:mksession [path]`

- `src/session.rs::save` writes `session::script` for the stack, bottom first. The default path is `state_path("session.vdrs")` (`session::default_path`).
- A file sheet starts with `open <abs path>` (or `tail`). A sheet that shows one part of a file opens `file:part`. A part of a temporary copy (S3) is not saved.
- A derived sheet starts with the command that derived it, run on the block above (`SheetState.lineage`). Freq dives replay as a `select` then `submit_selected`.
- Then its plan steps, then its view: casts, aggregators, filters, sort, hidden and key columns, column order, frozen columns, selection (`select-ids`), cursor.
- Pasted cells, added rows and lookup tables go to Parquet files, loaded with `patch cells|rows <file>` or `lookup <file>`. Each save makes a new folder `<session>.d/vdrs-<time>/`, and the script names it by absolute path.
- A save is all or nothing. If a data file or the script can't be written, the save fails, removes its new folder and leaves the session before it whole. When the new script is in place, the save removes the data of earlier saves and nothing else in `<session>.d/`.
- One vdrs at a time saves a session, on quit or with `:mksession` (`session::one_at_a_time`). A save holds a lock on `session.lock` in the state folder. It waits up to 5 seconds for the lock. Then `:mksession` fails with `another vdrs is saving a session`, and the save on quit is skipped. Without file locks, a save runs unlocked. The lock file stays.
- A `dedupe-rows` sheet (`Derivation::Dedupe`) replays as the command while its parent is as it was, else by row id.
- An edit of no rows (made under an empty filter) is left out: without a selection its replay would edit every row.
- Selections over 100 000 rows (`MAX_SELECTED`) are not saved.
- Anything with no ex form becomes a `# not saved: …` comment. Examples: `A` sheets, `vd.push_sheet` sheets, column and undo-tree listings.
- Sessions hold no config: no keys, no Lua.

### Reader: `:source` and `-S`

- `:source <path>` (alias `:so`) runs any ex script (`App::source`, `src/app/actions/files.rs`). Steps queue as macro steps.
- A file that starts with `session::HEADER` is a session. Its replay starts from the default load options and may `set` options. When it ends or stops, the user's options come back (`App::begin_session_options`, `App::end_session_options`). Another script keeps its `:set` changes.
- `source_steps` skips a block whose `open`/`tail` file is missing, up to the next root line. It toasts the skipped files.
- `vdrs -S <file>` / `--session` opens the first `open` file (`session::first_root`), then sources the rest. It reads that file with the options set before the `open` line (`session::first_options`). `-S` with a file argument exits with code 2. A session that starts with a `tail` is refused for `-S`.
- On quit, vdrs saves the session to the default path. It moves the session before that to `session.vdrs.old` (`session::keep_old`). If the move fails, both sessions stay and nothing is saved. If only the save fails or is killed, `session.vdrs.old` is the last session. A script whose data folder is gone never replaces it. `vd.option("session_autosave", "false")` turns that off (`Options::no_autosave`).

Tests: `src/app/golden.rs::session_case` rebuilds every `tests/golden` case from its session. `tests/cli.rs` covers `-S`.

## Lua config (S-40)

### Project config: `.vdrs.lua` (S-40 B)

- `config::find_project` walks up from the current directory to the first `.vdrs.lua`. It stops at `$HOME`, which it searches only when `$HOME` is the current directory. Tests never search.
- Trust: `config::is_trusted` compares `config::trust_bytes` with the copy in `state_path("trust/<escaped path>")`. The bytes are the file, then each `.lua` file under `.vdrs/lua/`. Any edit, and any new module, makes the project untrusted again. A linked folder in `.vdrs/lua/` can't be trusted.
- `require` searches `.vdrs/lua/` only in a trusted project. It never searches the current folder.
- An untrusted file does not run. The toast reads `<path> not trusted: :trust to run it, :trust view to read it`.
- `:trust` stores the copy and reloads. `:trust view` opens those bytes as a `line`/`text` sheet. `:trust off` deletes the copy (`App::trust`).
- Decision: compare bytes, not a hash, so no hash crate is needed. Decision: your own edits also need `:trust` again.

Merge rules, because all files run in one VM:

- `vd.option`: last write per name wins.
- `vd.bind` / `vd.unbind`: later patches win.
- `vd.on`: handlers add up. Use `vd.clear_group` to drop a global group.
- `vd.register_loader`: the last loader that claims a file wins, so a project loader beats a global one.
- Aggregators, commands, pages: same name, last wins.
- `vd.reset()` clears the whole registry back to built-in defaults (keys, options, theme, handlers, loaders). It works only at the top level of a file, not inside a callback. Decision: no `--clean` flag until someone needs it.

### Loaders (S-40 C)

`src/plugins/loaders.rs::open` picks the reader in this order:

1. A name: `--format`/`-f <name>`, `:open <path> <name>`, or the `filetype` option. A built-in kind wins over a loader of the same name. An unknown name is an error that lists both kinds.
2. A file name: the last registered loader whose `extensions` (case-insensitive) or `patterns` claim the path (`Plugins::resolve_loader`). This also applies to `file:part` and to archive members (`loaders::open_member`).
3. Otherwise the built-in readers (`reader::open_with`).

`open(path)` may return (`Plugins::call_loader`, `LoaderOutput`):

- A path string to a file vdrs scans natively (`LoaderOutput::Path`). The plugin owns the tempfile.
- `{ columns, rows }` (`LoaderOutput::Rows`): an in-memory sheet.
- `{ parts = { { name, path | columns+rows }, … } }` (`LoaderOutput::Parts`). More than one part gives an `Origin::Parts` list with one `part` column. `<CR>` opens a part, and `file.ext:part` opens one directly. One part opens at once. An empty list is an error.
- `{ columns, rows, poll }` (`LoaderOutput::Live`): a live sheet; `poll` runs on the tail tick.
- The loader runs once per open. `LoadedSource.parts` keeps the parts.
- A loader refuses stdin: `a Lua loader reads a file, not stdin`.
- `vd.loaders()` lists `{ name, extensions, patterns }`.
- Decision: content sniffing (`detect`) waits until a recurring extension-less file needs it.

### Status line and title bar (S-40 D)

- `vd.statusline(fn)` and `vd.titlebar(fn)` set a function that returns `{ left, right }` segment lists (`src/plugins/bars.rs`). A segment is a string, a number or `{ text, fg, bg, bold, italic, underline }`.
- `nil` restores the built-in bar. `vd.titlebar(false)` hides the title bar. `vd.statusline(false)` is an error, because the status line holds prompts and messages.
- `ctx` fields (`Plugins::bar_ctx`): `sheet`, `mode` (`normal`, `input`, `confirm`, `visual`, `plot`), `row`, `rows`, `column`, `selected`, `jobs`, `pane`, `message`, `keys`, `last`.
- `vd.bar.statusline(ctx)` / `vd.bar.titlebar(ctx)` return the built-in bars as segments, so a config can wrap them.
- `Plugins::bar` caches the result by the Debug text of `ctx`. An error or a call over 5 ms (1 s under `cfg!(test)`) breaks the function for the session. The built-in bar comes back, and `take_bar_error` reports the reason once.
- Prompts and toasts still own the status line while they show.
- Decision: a Lua function, not a format string, because it needs no mini-language and allows any logic. Redraws happen on keys, jobs and ticks, so one call per redraw is cheap.

### Theme colours (S-40 G)

`vd.set_theme { base = "dark", statusbar_bg = "#24283b", … }` patches colours over the scheme of option `theme`. The `theme!` macro in `theme.rs` lists the colour fields with their `dark` and `light` values (`Theme::COLOR_KEYS`, `Theme::color_mut`, `Theme::copy_colors`). Non-colour fields stay out.

### Colorschemes (S-97)

- Option `theme` (`Kind::Theme`, default `dark`, live) names the scheme. `vd.option`, `:set`, `O`, `--theme` and `options.lua` set it. VisiData has the same option.
- Built-in schemes: `dark`, `light` and 12 more in `src/theme/schemes.rs`. Each of the 12 is a `Palette` of 15 colours, and `Palette::theme` gives every colour key its colour. Stripe, header and selection backgrounds are mixes of the palette colours.
- A user scheme is `colors/<name>.lua` in the global config folder (`ConfigDirs::global`). It returns `{ base, <colour key> = … }`; `base` defaults to `dark` and may name another file. `src/plugins/colors.rs::resolve` checks every name as option `theme` does, so a `base` can't leave `colors/`. A thread-local count stops at 8 files loading inside each other: `base` links, or a file that sets the theme itself. Then it reports a loop.
- `colors::names` lists only files whose names option `theme` takes.
- Decision: no project `.vdrs/colors/`. vdrs finds `.vdrs.lua` before `:trust`, and a scheme file is code.
- Decision: a built-in name always wins over a file, so a file can't hide a scheme that a `base` link uses.
- `Registry.options.theme_patch` holds the colours of `vd.set_theme { … }`. `Plugins::theme` resolves option `theme`, then applies the patch. `vd.set_theme(name)` sets option `theme` and clears the patch, as Neovim's `:colorscheme` clears highlights. A table with `base` sets option `theme` and replaces the patch.
- `Plugins::set_option`, `Plugins::set_cli_option` and `vd.option` resolve a new `theme` value before they store it. An unknown name is an error that lists `colors::names`.
- `:set theme` applies now: `App::option_effect` copies the scheme's colours into `App.theme`; display settings stay.
- `Plugins::theme` returns the colours and the error of a scheme that no longer loads. It then falls back to `dark`. `App::install_plugins` adds the error to the reload toast. `Plugins::reload` keeps a failing `--theme` value and warns, so a later reload tries it again.
- A scheme file runs each time its name is resolved: `:set` checks it, then applies it. Scheme files should only return colours.
- Keys `fg` and `bg` colour the whole screen. `App::render` paints them first, and `SheetWidget` starts its own buffer from them. Plain cells take them in `cell_style`. Both are `default` (`Color::Reset`) in `dark` and `light`, so those schemes keep the terminal's colours.
- `theme-input` (`Action::ThemeInput`) opens `:set theme ` and the completion menu; `Kind::Theme` completes from `Sources.colorschemes`. `theme-default` (`Action::ThemeDefault`) unsets the option. VisiData binds no key to either.
- Not done: text attributes per key (bold, italic), 256-colour indexes in colour text.

### Sidebar pages (S-40 E)

- `vd.register_page { name, render }` adds a sidebar page (`SidebarPage::Lua(String)`). Built-in page names are refused. Same name replaces.
- `render(ctx)` gets the bar `ctx` plus `cell`. It returns lines; a line is a string, a segment list or one segment table.
- `<C-g>` (`CycleSidebar`) cycles built-in pages, then Lua pages in registration order. `:sidebar <name>` opens one. An unknown name is refused at dispatch with the page list.
- The last page result is cached by name, `ctx` and cell. Errors show on the page.

### Guide recipes (S-40 F)

The guide's `#recipes` section has format loaders in `<pre data-recipe="name">` blocks. Fixtures live in `docs/fixtures/`: `blocks.cvsv`, `crambin.pdb`, `sample.fasta`, `access.log`.

- `src/plugins/tests.rs::guide_recipes_open_their_fixtures` runs each loader on its fixture.
- `src/plugins/tests.rs::guide_lua_blocks_load` loads every Lua block of the guide.

## Tests

- Plugin unit tests: `src/plugins/tests.rs`, `src/plugins/bars.rs`.
- Scenario tests (`Harness`): `src/app/scenario/lua.rs` (bindings, aggregators, `vd.on`, `enter`, `loaded`, `:handlers`, `:source`, hot reload, sidebar pages).
- CLI: `tests/cli.rs` (`-S`, `--format`).

## Open

Lua runs unsandboxed. The VM is `Lua::new()`, so `os.*` and `io.*` work in `init.lua`, plugins and a trusted
project `.vdrs.lua`. This is the Neovim model: user config runs with the user's privileges, and project config
runs only after `:trust`, which stores the file's bytes (any edit needs a new `:trust`). The planned sandbox was
dropped on 2026-12-12. Revisit it if third-party plugins are ever distributed.

- S-16: no table holds the selected rows, for `:sql` or `vd.query`. A function can run `"` first and query that sheet.
  It waits for a caller.
- S-16: `rows` of a query go by position, as in `vd.push_sheet`. Records (`row.price`) read better but lose the
  column order.
- S-16: `vd.query` in event handlers, new events and a fold API for aggregators (S-93) wait for a caller.
- S-16 cut the rest of the S-10 list: `vd.frame`, `vd.pop_sheet` (`vd.exec("q")` does it) and `vd.co`.
- S-09: loader and config errors toast; no modal `Confirm`, no `catch_unwind`. Renderer errors fall back silently, with no toast.
- S-09: no `notify` watcher; vdrs polls mtimes on the 2 s tick.
- S-40 C: the column sidebar does not name the loader that opened a sheet.
- S-40 C: stdin through a loader is refused. A kept tempfile would fix it.
- S-40 C: a session keeps `open file` without the loader name. A file that a loader opened only by name reopens with the built-in reader.
- S-40 C2: content sniffing (`detect`) is deferred.
- S-40 A: `reload` fires after hot reload and `:trust`, not after `:source`. `paths` holds only the `init.lua` path.
- S-40 B4: `O` cannot write options to the project file.
