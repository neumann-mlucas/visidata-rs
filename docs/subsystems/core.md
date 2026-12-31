# Core: data model, app loop, undo, jobs, derived sheets

The core holds a sheet as a Polars `LazyFrame` plan plus a view, and materializes a window of rows for display. A plain, unedited, uncompressed CSV or TSV of 1 GiB or less also loads fully into memory in the background (`Sheet::memory_plan`, see [perf](perf.md)).
One `tokio::select!` loop reads keys and background results, and draws only when the screen changed.
Every read of more than the loaded window runs in a background job.
Each sheet keeps an undo tree.
Derived sheets record how they were made, so they can refresh, take edits, and export.

Source specs: S-01, S-02, S-20, S-30, S-33, S-45, S-52

## Sheet data model (S-01)

A sheet is a plan, a view, and a cache of the view's current window.
The renderer reads only the window, the view and the schema.

- `sheet::Sheet` (`src/sheet/mod.rs`): `id`, `name`, `kind: SourceKind`, `source: Arc<LoadedSource>`, `plan: LazyFrame`, `view: View`, a private `window: Option<DataFrame>`, a private `revision`, `origin: Origin`, `state: SheetState`.
- `sheet::View` (`src/sheet/view.rs`): cursor, scroll, `frozen_left`, `window_offset`, `window_rows`, filters (`filter`, `filter_expr`), `sort`, `selected`, `hidden`, `keys`, `type_casts`, `order`, formats, aggregators, widths set by the user.
- `sheet::SheetState`: bookkeeping that the screen does not show: `steps`, `undo`, `lineage`, `memory_base`, `uncopied`, `join_sources`, `linked`, `saved_edits`, live-source state.
- `sheet::Sheets` (`src/sheet/stack.rs`): the stack (last = active, as VisiData's `vd.sheets`) and `closed`, the data sheets `q` closed.

### Row identity

- `sheet::ROW_ID` (`__vdrs_rid`) is a row's position in the sheet's base plan. `with_rids` adds it when a source opens.
- Sort, filter and casts keep it, so selections, notes and edits key on it.
- `Sheet::land_window` splits the column off into `window_rids` when a window lands. The view never shows it.

### Plans

- `Sheet::view_plan` (`src/sheet/plan.rs`): the full query of what the user sees: type casts, filters, sort, then the visible-column projection.
- `Sheet::view_plan_keeping` also keeps hidden columns that a derivation names (`Derivation::reads`). A hidden key is no key, as VisiData's `keyCols`.
- `Sheet::window_plan_with_rids`: `view_plan` plus `ROW_ID`, sliced at `window_offset` for `window_rows` rows.
- `Sheet::rebuild_plan` (`src/sheet/step.rs`): plan = base (source, `memory_base`, or live rows) plus `state.steps` (`PlanStep`). `:export` replays the same steps.
- `Sheet::memory_plan`: an unedited plain CSV/TSV of at most 1 GiB (`CSV_MEMORY_BYTES`) moves into RAM after its first window lands (`App::load_into_memory`), so deep windows and sorts don't rescan it.
- The plan panel (`:plan`, sidebar) shows `describe_plan` / `describe_optimized_plan`. It needs no other structure.

### Window, revision, count

- `DEFAULT_WINDOW_ROWS` is 1024. Moving inside the window is cosmetic. `App::goto_row` (`src/app/actions/nav.rs`) slides `window_offset` and materializes again when the target is outside.
- `Sheet::begin_window` bumps `revision`. `land_window(rev, df)` and `land_error(rev)` apply a result only when `rev` is current, so a stale result never lands.
- `Sheet::invalidate(Reason::Rows)` drops the row count. `Reason::Plan` also drops the window.
- The row count runs as its own task (`App::spawn_count_if_stale`), keyed by `Sheet::count_key`. A count for an old key is dropped.
- `View::jump_bottom` keeps a pending `G` until the window and count land (`App::settle_jump_bottom`).

Decisions in force:

- The view is cheap to change. The plan is the history. No code iterates source rows on the UI thread.
- A materialize error keeps the sheet and the previous window, and shows a toast `materialize: <error>`.

Superseded: the draft's `Column`/`ColKind`, `Source` enum and `Derived(Expr)` columns. Derived columns are `PlanStep`s; `Origin` and `Lineage` say what made a sheet.

## App loop (S-02)

`App::run` (`src/app.rs`) is one biased `tokio::select!` over:

- `term::Events` (key, mouse, paste, resize). B16: a thread does each crossterm read, because a read of a closed
  terminal never returns. The thread reads only while the loop waits, so an editor gets its own keys;
- `materialize_rx`: windows, counts and job results (`MaterializeResult`);
- a 2 s tick: live sources (`:tail`, Lua `poll`), plugin reload, the `tick` event;
- the draw arm, which runs only when `dirty` is set;
- a 16 ms tick that only drives the spinner and the which-key popup;
- B15: SIGTERM, SIGHUP and SIGINT (`term::StopSignals`). Each quits as `gq` does: the `quit` event, the session
  autosave and the terminal restore run, with no question about unsaved edits.

The select is biased, so every queued event runs before the draw arm. A held key costs one draw per burst.
After each turn the loop calls `App::advance`, as batch mode and the `Harness` do (`src/app/driver.rs`). It fires the push hooks, asks for selection stats and footer totals, follows `:link`, feeds the other split pane, and plays the next macro step when `App::idle`: the window is current, no job runs, and no `G` waits for the row count. It then runs the next remote command. It returns `true` when the screen must be drawn again.

Dispatch:

- A key resolves through `Keymap` to `Action`s. `App::dispatch` (`src/app/actions.rs`) checks arguments, takes an undo checkpoint when the action's `Effect` asks for one, then calls `App::route`.
- `Action::effect` (`src/action/kind.rs`) says what dispatch does around the action. `Effect::Query` and `Effect::Reload` materialize again. Dispatch does so only when the route did not already start a materialize.
- `App::spawn_materialize_for` aborts the sheet's previous materialize handle, then collects with the streaming engine on the blocking pool (`collect_streaming`).
- Action names come from `Action::NAMED` and `Action::to_ex` (`src/action/ex.rs`), not from serde.

Failure handling:

- A crashed materialize, count or job task becomes an error toast (`materialize task crashed: …`, `job crashed: …`). The sheet stays.
- `term::install_panic_hook` restores the terminal before the default panic hook runs.
- An open failure on the command line exits before the TUI starts.

Keys: `q` pops a sheet, `S` lists the stack, `gS` lists it with the closed sheets, `<C-l>` redraws.

Superseded: separate action and render channels, the `ErrorSheet` for a panicked task, and the 50 ms resize debounce. The loop has none of these.

### State groups (S-107)

Fields of `App` that change together are in a struct that owns their rule:

- `terminal_requests` queues what needs the terminal (`TerminalRequest` in `src/app/term.rs`): the editor, the browser,
  `<C-z>`. The run loop does each request in order, then draws again.
- `Asked` holds a job's answer and its question. It drops an answer to an older question. The selection stats and the
  footer use it.
- `PendingKeys` holds the count, the keys typed so far and the page of the which-key popup. `finish` resets all of them.

A group must own a rule through a method. The prompt fields and the replay fields have no group for this reason: their
rules need the sheets, the keymap and the status line, so a struct would only move the names.

### Facts about a sheet (S-109)

Each rule has one owner. The first three have no wildcard and no `..`, so a new variant or
field does not compile until someone answers for it.

- `SourceKind::parts` (`src/reader.rs`) says whether a file of the kind is one table, opens on a list for more than one part, or is a list itself.
- `Origin::reopens`, `about_vdrs` and `editable` (`src/sheet/origin.rs`) are the classes of sheets.
- `View::rename_column`, `retain_columns` and `copy_column` (`src/sheet/view.rs`) say what happens to each field when a column is renamed, gone or copied. A skipped field is bound as `field: _`, with the reason. `Sheet::inherit_attrs` binds each field in the same way.
- `View.column_formats` holds one `ColumnFormat` per column: `Precision`, `Fmtstr` or `Enum`. `Sheet::set_format` replaces it, so two formats on one column can't occur. A refused format leaves the old one. A cast to a type that is not a date drops only a `Fmtstr` (`View::drop_fmtstr`).
- `LoadedSource.part` is the part of the file that a sheet shows. `set_part` sets it together with `display_name`. No code reads the part back from `display_name`. It is `None` for a part that a Lua loader made.
- `LoadedSource.copy_of` is what the user opened when `path` is a temporary copy of it: an S3 object with parts, or an archive inside an archive. `copied_as` carries it to a part and to a reload. `not_in_place` says why a commit can't write to `path` and an exported script can't read it.
- `LoadedSource::reopens_as` is the name that opens a source again: a file, `file:part` or a URL. Sessions and the command log write it.
- `reader::split_part` parses `file:part`. `sqlite_first_table` is the table a SQLite file opens on.
- `codec::is_tar` and `vdlog::Format::from_ext` own the suffixes. `sheet::check_column_name` owns the reserved names: `rename`, `derive`, `lookup`, `addcol-aggregate`, `:sql`, `:exec-sql` and rows from Lua refuse a name that starts with `__vdrs_`, because it can collide with a temporary column. A file with such a column still opens, except one named `__vdrs_rid`: `reader::finish` refuses it (`OpenError::ReservedName`), and option `clean_names` renames it first. `LOOKUP_KEY` and `LOOKUP_VALUE` name the columns of a lookup table; session files hold these names.

### Facts about an action (S-108)

Four matches without a wildcard hold what the app asks about an action. A new action does not compile until each one
names it:

- `Action::effect`: what `dispatch` does around it. An action has one `Effect`: no action needs two.
- `Action::logged`: what the command log keeps.
- `Action::repeatable`: whether `.` repeats it.
- `Action::allowed_on_plot`: whether a plot lets it through.

Decisions in force:

- The four facts are not one struct. The 359 actions have 26 different sets of facts, so shared constants do not help.
- The name, the key and the help text of a command are not one table row. Of the 300 default keys, 24 run an action
  whose name is also in the ex table, and 2 of those have the same text in both. In the "Sort & summarize" group it is 2 of 20,
  with no equal text. A row would join only the name and the key, and an action would still be in the matches above.

## Background jobs and edits that scan (S-33)

Rule (D6): code in `dispatch` reads only the schema and the loaded window. Anything that reads more goes through `App::spawn_job` or the materialize path.

- `App::spawn_job(label, work)` (`src/app/jobs.rs`) runs `work` on the blocking pool. The result arrives as `MaterializeResult::Job` and `App::on_job_done` applies its `JobDone` variant.
- The status line shows `working: <label>…` with a spinner after 150 ms (`SPIN_AFTER_MS`).
- `<C-c>` (`CancelJobs`) drops the active sheet's jobs, `g<C-c>` (`CancelAllJobs`) every job. A read of a Postgres or SQLite table stops (S-110). A Polars collect can't stop, so the work runs on and its result is discarded. The window load and the row count are not cancelled.
- Macro replay waits for `App::idle` between steps.
- B20, B21: `View.selected` is a `Selection` (`src/sheet/selection.rs`), a `roaring` bitmap of row ids. A dense
  selection takes about 1 bit a row, so the undo tree's copy per `s` stays small. A select job lands as one bitmap
  operation (`Selection::apply`, `Selection::toggle`), not an insert per row.
- B23: a sorted view sorts once per `scan_stamp` key. The window job (`Sheet::window_job`, `src/sheet/view_order.rs`)
  keeps the view's row ids in view order (4 bytes a row) and reads each later window by row id, with no sort. Format
  columns then see the rows unsorted, so a rule that depends on row order may differ. An unsorted view frees the order.
- B24: a `gF` dive (`rows_with_keys`, `first_rows_with_keys`), a keyed dedupe and `:notes` read only the row ids and
  key columns of the parent's view. A dive or dedupe then reads the picked rows whole, by row id. A dedupe with no
  key columns still reads the whole view.
- B25: added rows join the base with `merge_sorted` on `POS` (`steps_base`). The base is in `POS` order already, so
  only the added rows are sorted. Before, every query sorted the whole base once a row was added.
- B22: one window load per sheet runs at a time (`App.window_loading`, cleared when its result lands, not when its
  task ends). A request while one loads goes to `App.window_pending`, and the newest window loads when the running
  one lands (`on_materialize`). An abort can't stop a Polars collect, so a held
  key used to stack full sorts.
- B14: a job that panics ends as a `job crashed: …` toast with the panic message, and the app runs on. The panic
  hook (`install_panic_hook`) restores the terminal and prints only for a panic on the UI thread.

### `scan_edit`

`App::scan_edit(label, scan, apply)` splits an edit that reads the view:

- `scan(&Sheet)` runs in a job on a copy of the sheet. `apply(&mut App, T)` runs on the UI thread.
- The job returns `JobDone::Edit { stamp, apply }`.
- Each `Sheet` method splits into a read (`view_order_rids`, `selected_in_view_order`, `fill_scan`, `json_dtype`, `view_rids`, `view_index_of`) and a write. The old combined method stays for replay and unit tests.

Callers (labels): `paste` (`gzp` `gzP`), `cursor to new row` (`a` `ga` `p` `P`), `s` (`:s` with a filter on), `rename`, `json` (`:type json`), `addcol-incr` (`i`), `setcol-incr` (`gi`), `fill` (`f`), `histogram`, `bin`, `fake`, `decimal`.

Decisions in force:

- D1, stale results are refused. `Sheet::scan_stamp` is the count key, the sort, and the selection `Arc` by pointer. Edits, undo, filters, casts, sort and selection change it. Scrolling does not. A changed sheet gives `<label>: the sheet changed while it ran; not applied`.
- D2, keys are not queued. A key pressed during a job acts on what the screen shows, as in VisiData.
- D3, `<C-c>` changes nothing, because the edit happens only at apply time.
- D4, the undo checkpoint is taken at apply time: one undo step per edit.
- D5, small views skip the job. When the window holds the whole counted view, `scan` runs inline. Small sheets and golden cases show no spinner.
- D6, a select job (`JobDone::Select`) carries the `Sheet::count_gen` that it read its row ids at. If a reload or an edit changed the value meanwhile, the job fails with `select: the rows changed meanwhile; select again`. A reload renumbers the rows, so the old ids name other rows. Select jobs check only `count_gen`, not the selection, so two selects in a row both apply. Test: `scenario::select::select_landing_after_a_reload_is_dropped`. A ranged command (`JobDone::Ranged`) has the same check and fails with `range: the rows changed meanwhile; run it again`. `Sheet::reread` raises `count_gen` for a reload and for a commit, so a value never repeats on a sheet.
- Rows from `a` `ga` `p` `P` are added at once. Only the cursor move to the new row waits for the scan.
- B17: `ga` adds at most `MAX_NEW_ROWS` (1,000,000) empty rows, and `gza` or `:addcol-bulk` at most `MAX_NEW_COLS`
  (1,000) columns. `Sheet::insert_rows` and `add_empty_cols` refuse a larger count, so no caller can exhaust memory.

Test: `src/app/scenario/jobs.rs` builds a 3000-row sheet whose every collect sleeps 1.5 s. `no_action_blocks_the_ui` runs every `Action::NAMED` and every ex command, and each must return from `dispatch` within `QUICK` (1 s).

## Undo tree (S-20)

`sheet::UndoTree` (`src/sheet/undo.rs`) holds per sheet a `BTreeMap<u64, Node>` and `current`.

- A `Snapshot` is `plan`, `view`, `steps`, `lineage`, `count_shortcut`. Snapshots are immutable clones, so a tree is cheap.
- A derived sheet's `Snapshot` also holds the copy that its first edit made (`memory_base`, `join_sources`, `uncopied`). Undo before that edit, or a refresh, leaves the sheet without a copy: `:export` and sessions then replay it from its derivation and the steps made before the copy. A source sheet keeps its live base, because `:save` may have replaced the file.
- The current node holds no snapshot: the sheet is the state. Leaving a node stores one there.
- Node ids count up, so id order is creation order.
- `Sheet::checkpoint` / `push_undo(snap)`: the state before a change becomes the parent. A change after `U` adds a sibling branch.
- `Sheet::time_travel`: `U` goes to the parent, `R` to the child last made or last come back from.
- `Sheet::time_walk(n)`: `:earlier [n]` / `:later [n]` walk all states in creation order, across branches.
- `Sheet::goto_state(id)` sets the redo child of each ancestor on the path, so `R` retraces any jump. On a live sheet it rebuilds the plan from the current rows.
- Eviction at `UNDO_MAX` (100): the oldest leaf off the current path goes first. With one line of states, the root goes.
- `Sheet::display_change` / `keep_display_change`: a change to `column_formats`, `width_set` or `row_height` makes one undo state. A failed or empty change makes none.

`:undotree` (`OpenUndoTree`, alias `:undo-tree`) pushes a meta-sheet (`Origin::UndoTree`, `Sheet::undo_tree_of`). Columns: `state`, `parent`, `current` (`*`), `ago`, `change`, indented by depth. `<CR>` pops it and calls `goto_state` on the parent sheet.

Labels are derived, not recorded. The `change` function names the first differing `PlanStep::summary`, else the view change: sort, filter, hide, keys, type, selection, freeze.

Keys: `U`, `R`. `:earlier` and `:later` have no default keys, because `g-` is unhide-all. Bind them with `vd.bind`.

Tests: golden `undo-branch`; the S-58 state-machine walk in `src/app/generated/undo.rs`.

## Command log (S-103)

`src/app/cmdlog.rs` keeps the log. `Action::logged` (`src/action/logged.rs`) decides per action, without a wildcard.

- `App::dispatch_logged` is the entry for actions from keys, prompts, scripts and macros.
  `App::dispatch` is for actions that are part of another command.
- `run_logged` adds one entry per command. Commands that run inside it add none.
- If the command shows an error at once, it adds no entry.
- A ranged command is one entry. A Lua command is an entry only if it opens a sheet.
- A command's result can come from a job. The next action settles the entry: the
  undo state it made and the sheet it opened.
- After a move in the undo tree, an entry is hidden if its state is off the current path.
  If the tree no longer holds the state, the entry keeps its last mark.
- `D` follows `Origin::parent`, or the entry that opened the sheet.
- Commands on sheets about vdrs (options, macros, memos, the undo tree, the log) are not logged.
  An option set on the options sheet is a `set` entry.
- `:save-cmdlog` writes `CommandLog::script`: a `:jump-sheet` line where the sheet changes, a
  `:cursor` line before a command that reads the cursor, then the command. It has no session
  header, so the options it sets stay set after `:source`.
- `x` and `gx` put the same lines of the shown rows in `macro_queue`. `<C-k>` clears that queue,
  so it also stops a script or a macro.

### VisiData logs

`src/vdlog.rs` parses `.vd`, `.vdj` and `.vdx`. `src/app/replay.rs` runs the steps.

- `:source` reads the file. `:open` shows it as a sheet (`SourceKind::VdLog`) with `x` and `gx`.
- `macro_queue` holds a `QueuedStep`: an action, or a VisiData step. A VisiData step runs in three phases:
  its sheet, its column and row, its command. Each phase waits until the jobs of the one before end.
- A sheet matches by name or by file name without the extension. The active sheet comes first, then the one nearest the top.
- A row of the form `キ<values>` matches the text of the key columns, in a job.
- `replay::command` maps a name: the Python names stop, then the table `NAMES`, `Action::from_name`, and the ex commands.
- If the command opens a prompt, the step's `input` answers it. Without a prompt, the replay ignores `input`.
- `App::step_at` holds the place of the running step. `pump_macro` puts it before the error.
- An option with a sheet or type scope, an unknown option and a refused value each give a warning.
- A Python command always stops, even if its text is also valid SQL. The two languages differ on `/`, `==` and
  nulls, so a silent run could give wrong data.

`vdrs -p FILE` starts a replay from the command line:

- `vdlog::read` reads the file, or stdin for `-`, before any data file opens. It also puts in the `name=value` texts.
  On a JSON line the value is escaped as JSON.
- `app::Script` is what `app::run` and `app::batch` start with: a `-S` session or a log.
- `App` needs a sheet, but a log can start with none. Without a file, `main` opens an empty sheet (`Replay::blank`).
  `App::close_blank` removes it when the log opens its first sheet. If the log opens none, a batch fails.
- Option `replay_wait` pauses before each step but the first (`App::replay_pause`). Batch mode ignores it, as VisiData does.
- Option `replay_ignore_errors` drops what is left of a failed step (`App::skip_failed_step`). Batch mode prints
  each dropped step and each option warning to stderr (`Replay::warnings`).
- In batch mode a missing file is an error. In the TUI it is a new sheet.

Not planned: writing VisiData logs (decision 16), Python (decision 18), VisiData macro files, `--preplay`,
`--interactive`, `-O`, `check-version`, the commands of VisiData's test runner, and a log that survives exit.

Known limits:

- `:jump-sheet` goes to the sheet nearest the top. If two sheets share a name, a replay can pick the other one.
- If a command starts while the job of the previous one still runs, the log does not
  link the sheet that job opens to its command.

## Derived sheets and lineage (S-30, S-45, S-52)

- `sheet::Origin` (`src/sheet/origin.rs`) names what made every sheet: `File`, `Freq`, `Pivot`, `Join`, `Sql`, meta-sheets, and others.
- `sheet::Lineage` on `SheetState::lineage` holds the parent snapshot (no window, no undo), the `Derivation`, `made` (a pivot's own columns), and `rows` (the derived plan before this sheet's steps).
- `Sheet::derived(parent, how)` records it.
- `sheet::Derivation` variants: `Copy`, `Freq`, `Rids`, `Values`, `Sql`, `Join`, `Unpivot`, `MeltRegex`, `Pivot`, `PivotCount`, `Describe`, `Transpose`, `Corr`, `Unfurl`, `Diff`.
- A derived sheet reads the parent's `view_plan`: what the user sees is what it derives from.

### Refresh and live links (S-30 A)

- `<C-r>` / `:refresh` (`Action::Refresh`) runs `sheet::refresh(id, stack)` (`src/sheet/refresh.rs`) in a job. On a directory sheet it lists the files again. On the table list of a database or a workbook it lists the tables again. On a sheet read from a file (`Sheet::rereads_file`) it runs `App::reload_rows`, as `z<C-r>`: it reads the file again and asks before it drops unsaved edits.
- `Sheet::rederive` replays the `Derivation` on the parent's current view. Chains go sources first; only the sheets above whose sources changed are rebuilt. A `:refresh` rebuilds all of them (`Above::All`). A link that follows rebuilds only linked ones (`Above::Linked`): an unlinked sheet between keeps its rows and its undo tree.
- A closed parent: refresh uses the lineage snapshot and toasts `refresh: parent closed, rebuilt from its copy`.
- `Sheet::adopt` keeps this sheet's own view for columns that still exist. `View::retain_columns` drops the state of the others: hidden, sort, keys, casts, aggregators, display formats, widths, order, and each rule or filter that reads one. The toast names a dropped filter, because more rows then show (S-109). It replays the sheet's steps on the lineage's `rows`, the rows before any step, so each step applies once. It drops the steps the new rows can't take. It takes an undo checkpoint first.
- If the new plan carries no row ids (freq, pivot, sql: rows numbered by position), `adopt` clears the selection. The same numbers can name other rows after the refresh.
- An edited derived sheet loses its edits on refresh; `U` brings them back.
- A sheet without lineage (Lua `vd.push_sheet` sheets, Lua-aggregator pivots) refuses: `not a derived sheet`.
- `:link` / `:unlink` (`Action::Link`) set `SheetState::linked`. `App::follow_link` refreshes a linked sheet when it becomes active and `Sheet::parent_changed`: the `plan_key` of a source differs (the parent, and the other sheets of a join, a diff or `:sql`), or a linked source has a changed source of its own. Sheets out of view do no work.
- `Sheet::plan_key` is the text of the view's plan, `SheetState::source_id`, the keys of the sheet's sources, the stamps of its live lookups and the addresses of the row ids or rows its steps hold (`PlanStep::held`). The text shortens a long list of row ids and shows no added row. The plan's text has no rows, so a reload, a commit, a new listing or a tail's new rows leave it as it was. Each of these gives the sheet a new `source_id`.
- The title shows `⟳` when linked, `⟳!` when the parent changed and the sheet is behind.

Test: golden `refresh-freq`.

### Edits on derived sheets (S-45)

- `Sheet::editable` (`src/sheet/edit.rs`) admits `File`, `Tail`, `Pivot`, `Unpivot`, `Unfurl`, `Sql`, `Join`, `Lua` and `Cell` sheets.
- Freq, selected-row (`"`) and copy (`g"`) sheets stay read-only. VisiData edits their source rows there; vdrs does not map them back.
- `Sheet::make_editable`: the first edit collects the plan into `memory_base`, clears the steps and rebuilds with `ROW_ID`. Later edits work as on a source sheet.
- Undo past that edit restores the derived plan; the next edit copies again.
- S-93 §5: if the sheet has more rows than its window, `App::copy_first` collects the copy in a `copy rows` job. The edit and every later action wait in `App.copy_wait`, then run in order when the copy lands. `make_editable` takes the job's copy (`Sheet::set_copy`) only while `count_key` still matches. `Ctrl+C` cancels the job and drops the waiting actions. If another sheet is active when the copy lands, `copy_done` drops them with a message. `Effect::EditRows` marks the edits that wait; another edit copies on the UI thread, as before. A ranged edit (`:1,5 d`) waits in `App.copy_wait` with its rows and runs first when the copy lands, so it acts on the range, not on the user's selection. If the sheet changed or another sheet is active by then, the range and the actions behind it are dropped, with their count in an error.
- `Sheet::check_writable`: of a pivot's own columns (`Lineage::made`), only its keys take edits. Other cells give `cannot edit readonly column <c>`.
- `:export` refuses an edited derived sheet. The quit guard counts its edits.

### Column steps on derived sheets (S-91)

W-07 (S-82) melts a file, then adds `:addcol-aggregate` columns. These columns name no rows, so they need no copy.

- `:derive`, `za` (`:addcol`), `;` (`:capture`) and the `GroupAgg` commands (`:addcol-aggregate`, `:addcol-window`, `:addcol-rank-sheet`) check `Sheet::editable` only. They do not call `make_editable`.
- `Sheet::apply_step` puts the step on top of the derived plan. `:export` writes the derivation, then the steps. A refresh replays them (`Sheet::adopt`), and so does a session.
- An edit that names rows (`e`, `d`, `a`, paste, `:setcol`) still copies the rows. Later column steps go on the copy, and `:export` refuses the sheet.
- Lookups and `:s` still copy, although they name no rows. Change them when a workflow needs it.
- Test: `edit::row_free_column_on_a_derived_sheet_exports`, golden `docs-wf-yields`.

Join write-back (S-45 B):

- On the first edit, a join re-runs from its lineage with each side's row ids (`__vdrs_lrid`, `__vdrs_rrid`). `sheet::JoinSources` keeps them.
- `e` sets the cell on every join row that shows the same source row.
- `App::edit_cell` also edits that row on the open left and right sheets (`Sheet::source_cells`, `JoinSources::cells`). Each source edit is an undo step on its own sheet.
- `g&` folds pairwise joins. `JoinSources::inner` holds the inner join's sources, so `cells` follows a left-side cell down to every joined sheet.

### One freq derivation for `F` and `gF` (S-52)

- `Origin::Freq { parent, columns }` and `Derivation::Freq { columns, bins }` serve both keys. `F` groups by the cursor column, `gF` (`FreqKeys`) by the shown key columns.
- `Sheet::freq_binned` (`src/sheet/derive.rs`) builds both. `Sheet::freq_from` is the one-column call.
- Every key groups by the text it shows: a date `fmtstr`, a number format, `#ERR` (`err_key`).
- `bins` (`numeric_binning`, `Binning`) only holds one column's bins.
- Stat columns are `count`, `percent`, `histogram`, then the freq aggregators. `freq_stat_names` prefixes them `freq_` when a key has one of those names.
- Order (`freq_keeps_order`): one numeric or date column keeps first-seen order. Otherwise count desc, ties in first-seen order.
- The grouped columns are the freq sheet's keys, so `g&` joins freq sheets.
- Dive (`<CR>`, `g<CR>`): one column gives `Derivation::Values` by value. Several columns give `Sheet::rows_with_keys`, which compares each key as the text it grouped by (nulls match) and yields `Derivation::Rids`.
- `zEnter` / `gzEnter` dive to the complement (`except`).
- `:export` writes both (`src/export/derived.rs`). Sessions replay `gF` as `FreqKeys`. `:bar` on a `gF` sheet labels bars with the values joined by `,`.

## Cell notes (S-30 B)

- `zn` (`StartNoteInput`) prompts for the cursor cell's note. `:note <text>` sets it; empty text deletes it.
- `:notes` pushes a sheet of the file's notes with a `stale?` column (`src/sheet/meta.rs`). `<CR>` jumps to the cell.
- The widget marks noted cells (`widget::Noted`). The sidebar cell page shows the note.
- Identity (`notes::Row`): the key columns' values when keys are set, else `ROW_ID`. A row-id note on a file whose size or mtime changed is stale. A key note never is.
- Storage (`src/notes.rs`): `state_path("notes")/<FNV-1a of the canonical path>.tsv`, under `$XDG_STATE_HOME/vdrs`. The header line names the source, so a hash collision reads as no notes.
- `Notes::set` writes at once, through a temp file and rename. A failed write keeps the old notes.
- Only sheets read from a file (`Origin::File`) take notes. Derived sheets show none.
- `:save` and `:export` never include notes.

Decision in force: notes never go next to the data file, which may be read-only or shared.

## Selection stats (S-30 C)

- With rows selected, the status line shows stats of the cursor column: `sel`, then `sum avg min max` for a numeric column, else `count distinct`.
- `App::ask_sel_stats` (`src/app/status.rs`) runs `Sheet::selection_stats` in a job.
- The result is cached by `StatsKey` (sheet, selection `Arc`, column, `count_key`). A result for an old key is dropped.
- B26: the footer totals key and `StatsKey` hold the `count_key`, not the window revision. Edits, filters and casts
  change it; scrolling does not, so a new window never scans the view again.
- `:stats` (`CopyStats`) copies them to the clipboard as TSV. It has no key, because `y` copies the row.

Use `:derive x = sum(col) OVER ()` for a sum in a cell. It runs on the base plan, so it spans all source rows, not the filtered view.

## Open

- S-20: `begin_group` / `end_group` to group several changes into one undo state (for macros). Not built.
- S-20: vim time arguments (`:earlier 10m`). Not built.
- S-20: Lua `vd.undo_tree()`. Not built; `:undotree` is a built-in meta-sheet.
- S-30: `<C-r>` reloads without asking when the sheet has unsaved edits. The edits stay reachable with `U`.
- S-30 C: stats over a visual range or a `:visual-block` are not built. `sel_stats_key` needs selected rows.
- S-30 C: no debounce. Each selection change starts a job, and stale results are dropped.
- S-33: `json` typed in the columns sheet (`columns_write`) still scans inline.
- S-33: search `n`/`N` rescans the view on each press.
- S-45: no write-back for `ge`, `:setcol`, paste and delete on a join; they stay on the join.
- S-45: no write-back for append and concat joins, or a join whose right side was opened from a path.
- S-45: freq, selected and copy sheets do not write edits to the parent rows.
- S-45: paste of columns-sheet rows as a new column (`issue3146-paste`).
- S-52: one `Derivation::Join` over several sheets, and folding `Origin` into `Derivation`. Deferred; nothing breaks on them.
- S-02: dormant-sheet window eviction under memory pressure. Deferred until it hurts.

## What the stack keeps per sheet (S-101)

`SheetState.on_stack` (`OnStack`) survives a new read of the sheet's data (`Sheet::reloaded`, `JobDone::Committed`).

- `entry`: the list sheet that this sheet was opened from, and its row there. `App::entry_opener` sets it for a directory
  sheet, a file of several tables, and an archive. `Sheet::entries` names the rows of such a list.
- `g>` and `g<` (`App::open_sibling`) find `entry` in the list's current order and open the row after or before it.
  `JobDone::ReplaceSheet` puts the new sheet in the old one's place and moves the list's cursor. The old sheet goes to
  `closed`. If the user closed the old sheet meanwhile, the job's result is dropped.
- `guarded`: `:guard-sheet`. `App::closing_question` asks before `q`, `Q`, `g>` and `g<`. `gq` counts guarded sheets.
- `renamed`: `:rename-sheet`. A session writes `:rename-sheet` and `:guard-sheet` lines. A rename has no undo step, as in VisiData.
