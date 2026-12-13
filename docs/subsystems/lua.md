# Lua plugins and sessions

vdrs embeds one Lua 5.4 VM (mlua) that runs the user's config files. Lua code binds keys, adds ex commands, loaders, aggregators, renderers, event hooks, status bars and sidebar pages. Sessions save the sheet stack as a `.vdrs` ex script that `:source` and `vdrs -S` replay. The user guide (`docs/index.html`, sections `#lua`, `#recipes`, `#wf-session`) holds the full API reference.

Source specs: S-09, S-10, S-16, S-29, S-40

## Plugin host (S-09)

### What ships

- `src/plugins.rs::Plugins` owns the VM, the config paths and their mtimes, the renderer memo, the sidecar directory and the command-line options.
- `src/plugins.rs::Registry` lives in the VM's app data. It holds every registration: key patches, loaders, aggregators, renderers, callbacks, commands, handlers, bars, pages and options.
- `src/plugins/api.rs::install_api` builds the global `vd` table on a fresh VM (`Plugins::empty`).
- `Plugins::load` never fails. It returns `(Plugins, Option<String>)`. A Lua error keeps everything registered before the error, and the error comes back as a warning.
- The app shows the warning as a toast. `--headless` prints it to stderr.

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
- `App::install_plugins` swaps in the new host, rebuilds keymap, theme, clipboard and DuckDB command, toasts `init.lua reloaded` or the warning, then fires `reload`.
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
- `vd.unbind` pushes a chord that runs `Action::Redraw` with the description `unbound`. Last-wins resolution hides the default.
- `vd.command` refuses names outside `[a-z0-9_-]` and names of built-in commands. Same name replaces.
- Aggregators and commands of the same name replace the old one. Renderers keep first-match order, because they have no name.
- `Plugins::render` memoizes results per `(column, dtype, Debug text of value)`. It clears the memo at 100 000 entries. Renderers must be pure.

### Errors

- Config error: the warning toast described above. The previous registrations of that run stay.
- Loader error: the open fails with `OpenError::Plugin`.
- Renderer error: the cell falls back to the default display, with no message.
- `vd.on` handler error: one toast line `vd.on <event>: <message>`. Other handlers still run.
- Bar error or slow bar call: see "Status line and title bar".

### Threading

The VM runs on the UI thread only. Loaders, callbacks, handlers and bars are synchronous. A live loader's `poll` also runs on the UI thread (`loaders::LuaSource`).

### Where an extension belongs

Pick the lowest rung that works for a format:

1. Polars has a `scan_*` for it: use it.
2. A good Rust crate exists and the format has high value: an in-tree Cargo feature.
3. The dependency is heavy, encumbered or GPL-incompatible: a workspace `vdrs-ext-<fmt>` crate behind a feature.
4. The format's own CLI reads and writes it: an external program with Parquet tempfiles (`src/duckdb.rs`, `vd.option("duckdb_cmd")`).
5. Otherwise: a Lua loader.

Decision: no dylib plugins. Rust has no stable ABI, and Lua already covers "no recompile". Decision: one VM for all plugins, because a VM per plugin costs memory and gives no isolation gain. Decision: Lua 5.4, not Luau.

## Lua API surface (S-10)

The guide section `#lua` documents every function. The `vd` table holds:

- Registration: `register_loader`, `register_aggregator`, `register_renderer`, `register_page`, `bind`, `unbind`, `command`, `on`.
- Config: `option`, `set_theme`, `statusline`, `titlebar`, `bar.statusline`, `bar.titlebar`, `reset`, `config_dirs`.
- Events: `off`, `augroup`, `clear_group`, `handlers`.
- App (inside a callback): `sheet`, `toast`, `push_sheet`, `exec`.
- Introspection and data: `loaders`, `fake` (S-70).

Notes:

- `vd.sheet()` returns `{ name, cursor = { row, col }, column, column_names, value }` (`Plugins::ctx_table`).
- `vd.push_sheet { name?, columns, rows }` takes row arrays. Decision: rows, not column arrays or records, because rows keep an explicit order and are nil-safe.
- `vd.push_sheet` and `vd.exec` queue their work. The app runs it after the callback returns (`Plugins::take_output`), so a callback never re-enters dispatch.
- `vd.option(name, value)` checks the value with `options::check`. `vd.option("keymap", "vim")` also runs `config::vim_profile`.
- `vd.set_theme` takes `"dark"`, `"light"` or a table `{ base, <colour key> = … }`. Keys come from `Theme::COLOR_KEYS`. An unknown key or bad colour is an error that names the key.

### Versioning (S-16)

Until beta, vdrs changes the Lua API freely and keeps no version number. `vd.api_version` does not exist. The `since`/`deprecate` registry is planned for beta under S-16 (see "Open").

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
- A file sheet starts with `open <abs path>` (or `tail`). A loader part keeps `file:part`.
- A derived sheet starts with the command that derived it, run on the block above (`SheetState.lineage`). Freq dives replay as a `select` then `submit_selected`.
- Then its plan steps, then its view: casts, aggregators, filters, sort, hidden and key columns, column order, frozen columns, selection (`select-ids`), cursor.
- Pasted cells and added rows go to Parquet files in `<session>.d/`, loaded with `patch cells|rows <file>`.
- Selections over 100 000 rows (`MAX_SELECTED`) are not saved.
- Anything with no ex form becomes a `# not saved: …` comment. Examples: `A` sheets, `vd.push_sheet` sheets, column and undo-tree listings.
- Sessions hold no config: no keys, no Lua.

### Reader: `:source` and `-S`

- `:source <path>` (alias `:so`) runs any ex script (`App::source`, `src/app/actions/files.rs`). Steps queue as macro steps.
- `source_steps` skips a block whose `open`/`tail` file is missing, up to the next root line. It toasts the skipped files.
- `vdrs -S <file>` / `--session` opens the first `open` file (`session::first_root`), then sources the rest. `-S` with a file argument exits with code 2. A session that starts with a `tail` is refused for `-S`.
- On quit, vdrs saves the session to the default path. `vd.option("session_autosave", "false")` turns that off (`Options::no_autosave`).

Tests: `src/app/golden.rs::session_case` rebuilds every `tests/golden` case from its session. `tests/cli.rs` covers `-S`.

## Lua config (S-40)

### Project config: `.vdrs.lua` (S-40 B)

- `config::find_project` walks up from the current directory to the first `.vdrs.lua`. It stops at `$HOME`, which it searches only when `$HOME` is the current directory. Tests never search.
- Trust: `config::is_trusted` compares the file's bytes with the copy in `state_path("trust/<escaped path>")`. Any edit makes the file untrusted again.
- An untrusted file does not run. The toast reads `<path> not trusted: :trust to run it, :trust view to read it`.
- `:trust` stores the copy and reloads. `:trust view` opens the file as a `line`/`text` sheet. `:trust off` deletes the copy (`App::trust`).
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

`vd.set_theme { base = "dark", statusbar_bg = "#24283b", … }` patches colours over a base theme. `theme.rs` lists the fields with `color_fields!` (`Theme::COLOR_KEYS`, `Theme::color_mut`). Non-colour fields stay out.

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
runs only after `:trust`, which stores the file's bytes (any edit needs a new `:trust`). S-09 planned a sandbox on
by default; it was dropped on 2026-12-12. Revisit it if third-party plugins are ever distributed.

- S-16 (not drafted; row in `docs/specs/README.md`), the rest of the S-10 API:
  - `vd.frame { columns }`, `Frame:column`, `Series` methods (`sum`, `mean`, `count`, `min`, `max`, `std`, `collect`).
  - `vd.pop_sheet()`, `vd.co(fn)` coroutines.
  - S-10 "`since` and `deprecate`": the `since`/`deprecate` registry, `docs/api-versions.json` and `cargo xtask check-api-versions`. Deferred until beta.
- S-09 "Error surfacing": loader and config errors toast; no modal `Confirm`, no `catch_unwind`. Renderer errors fall back silently, with no toast.
- S-09 "Hot-reload": no `notify` watcher; vdrs polls mtimes on the 2 s tick.
- S-40 C: the column sidebar does not name the loader that opened a sheet.
- S-40 C: stdin through a loader is refused. A kept tempfile would fix it.
- S-40 C: a session keeps `open file` without the loader name. A file that a loader opened only by name reopens with the built-in reader.
- S-40 C2 step 3: content sniffing (`detect`) is deferred.
- S-40 A: `reload` fires after hot reload and `:trust`, not after `:source`. `paths` holds only the `init.lua` path.
- S-40 B4: `O` cannot write options to the project file.
- S-29 §2 unblocked the S-20 `vd.undo_tree()` example. It is not built.

Spec/code mismatches found:

- S-09 says a missing `init.lua` means no Lua. The first interactive start writes a commented default `init.lua` (`config::ensure_default_config`).
- S-09 says `vd.unbind` pushes `Action::Noop`. The code pushes `Action::Redraw` with desc `unbound` (`api::unbind_fn`).
- S-40 A refuses `pattern` on `quit` and `tick`. The code also refuses it on `reload` (`events::PATHLESS`).
- S-40 B3 lists `macros.lua` before `options.lua`. The code runs `options.lua` first.
- S-40 A–G each bump `vd.api_version`. That function no longer exists.
- Stale code comments in `src/plugins/`: `api::register_loader_fn` says `name` is unused; `Plugins::resolve_loader` says "First match wins" (the code takes the last); the `LoaderRule` doc says `open` returns only a path.
