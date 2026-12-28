//! The command log (S-103): each command that ran, as an ex line, with the
//! sheet and the cursor it ran on. `D` `zD` `gD` show it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::*;
use crate::action::Logged;
use crate::sheet::LogScope;

/// One command that ran.
struct Entry {
    /// `None`: the command needs no sheet (`:set`), so it counts for each.
    sheet: Option<SheetId>,
    /// The sheet it ran on: `sheet`, or the columns sheet of `sheet`.
    on: Option<SheetId>,
    /// The sheet it opened.
    opened: Option<SheetId>,
    /// The names and the cursor at that time.
    name: String,
    col: String,
    row: String,
    /// An ex line, or a `#` comment for a command without an ex form.
    command: String,
    keys: String,
    /// The undo state it made on `sheet`, if it changed the sheet.
    made: Option<u64>,
    /// `U` went back past `made`.
    undone: bool,
}

/// What the last entry's command leaves to look up once its jobs end.
struct Unsettled {
    /// `sheet`'s undo state before the command.
    undo: Option<u64>,
    /// Sheets it opens get ids from here.
    next_id: SheetId,
}

/// A Lua command: the sheet it ran on and its line, until the log has them.
/// A function of `vd.query` can open the sheet that makes it a row (S-16).
#[derive(Clone, Default)]
pub(super) struct LuaRun(Arc<Mutex<Option<(SheetId, String)>>>);

impl LuaRun {
    fn row(&self) -> MutexGuard<'_, Option<(SheetId, String)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The command ran ex lines, which are rows. A replay runs these, so not
    /// the command again.
    pub(super) fn ran_lines(&self) {
        if let Some((_, command)) = self.row().as_mut().filter(|(_, c)| !c.starts_with('#')) {
            command.insert_str(0, "# ");
        }
    }
}

#[derive(Default)]
pub(super) struct CommandLog {
    entries: Vec<Entry>,
    unsettled: Option<Unsettled>,
    /// A logged command runs: what it dispatches is part of it.
    running: bool,
    /// The Lua command that [`App::run_lua`] is about to run.
    lua: LuaRun,
    /// The keys that opened the prompt a command is submitted from.
    prompt_keys: String,
}

impl CommandLog {
    /// `sheet` was opened from the command line.
    pub(super) fn opened(&mut self, sheet: &Sheet) {
        let command = (sheet.source.reopens_as())
            .and_then(|path| Action::Open { path, format: None }.to_ex())
            .unwrap_or_else(|| format!("# open {}", sheet.name));
        self.entries.push(Entry {
            sheet: None,
            on: None,
            opened: Some(sheet.id),
            name: String::new(),
            col: String::new(),
            row: String::new(),
            command,
            keys: String::new(),
            made: None,
            undone: false,
        });
    }
}

impl CommandLog {
    /// The log as an ex script, and its number of commands.
    fn script(&self) -> (String, usize) {
        let mut out = String::from("# vdrs command log: :source this file, or vdrs -S <file>\n");
        // the sheet a replay is on
        let mut at = None;
        let mut commands = 0;
        for e in self.entries.iter().filter(|e| !e.undone) {
            let comment = e.command.starts_with('#');
            if !comment {
                let to = jump(&e.name).filter(|_| e.on.is_some() && e.on != at);
                for line in to.into_iter().chain(cursor(&e.col, &e.row)) {
                    out += &line;
                    out.push('\n');
                }
                commands += 1;
                at = e.on.or(at);
            }
            out += &e.command;
            out.push('\n');
            // a comment opens nothing: the next command names its sheet
            at = if comment { at } else { e.opened.or(at) };
        }
        (out, commands)
    }
}

/// The sheet whose log has the commands of `s`: a columns sheet of one sheet
/// edits, and undoes on, that sheet.
fn owner(s: &Sheet) -> SheetId {
    match &s.origin {
        Origin::Columns { cols, .. } => match cols.first() {
            Some((id, _)) if cols.iter().all(|(i, _)| i == id) => *id,
            _ => s.id,
        },
        _ => s.id,
    }
}

impl App {
    /// [`Self::dispatch`] for an action a key, a prompt or a script gave: the
    /// command log takes it.
    pub(super) fn dispatch_logged(&mut self, a: Action) {
        if let Action::Lua(_) = a {
            return self.run_lua_logged(a, None);
        }
        let s = self.sheets.active();
        // these move the cursor to a row or a sheet
        let jumps = a == Action::SubmitRow
            && matches!(s.origin, Origin::SheetSwitcher { .. } | Origin::Hits { .. });
        // a rows command in visual mode runs as a range, logged there
        let ranged = self.vim.visual.is_some()
            && matches!(
                a,
                Action::ToggleSelectRow
                    | Action::SelectRow
                    | Action::UnselectRow
                    | Action::CopyRow
                    | Action::DeleteRow
                    | Action::CutRow
                    | Action::DupSelected
            );
        let how = match a.logged() {
            Logged::Global => Logged::Global,
            _ if s.origin.about_vdrs() || jumps || ranged => Logged::No,
            how => how,
        };
        if how == Logged::No {
            let undoes = matches!(
                a,
                Action::Undo | Action::Redo | Action::RedoInput { .. } | Action::TimeWalk { .. }
            ) || matches!(s.origin, Origin::UndoTree { .. });
            if undoes || self.busy.is_empty() {
                self.settle_log();
            }
            self.dispatch(a);
            if undoes {
                self.mark_undone();
            }
            return;
        }
        let block = self.vim.visual.as_ref().is_some_and(|v| v.block);
        let command = match a.to_ex() {
            _ if block && a == Action::HideCol => "# hide-col: the columns of a block".into(),
            Some(ex) => ex,
            None => format!("# {}", a.command_name()),
        };
        self.run_logged(command, how, |app| app.dispatch(a));
    }

    /// A Lua binding, or command (`ex`: its line). Its `vd.exec` lines are
    /// logged when they run, so it is a row itself only if it opened a sheet.
    pub(super) fn run_lua_logged(&mut self, a: Action, ex: Option<&str>) {
        let keys = &self.log.prompt_keys;
        let command = ex.map_or_else(|| format!("# Lua: {keys}"), String::from);
        let row = (!self.log.running).then(|| (self.sheets.active().id, command));
        let run = LuaRun(Arc::new(Mutex::new(row)));
        self.log.lua = run.clone();
        self.log_lua(&run, |app| app.dispatch(a));
    }

    /// The command of the Lua function that runs now, for its queries.
    pub(super) fn take_lua_run(&mut self) -> LuaRun {
        std::mem::take(&mut self.log.lua)
    }

    /// `go` is a part of `run`: log `run` if `go` opens its first sheet.
    pub(super) fn log_lua(&mut self, run: &LuaRun, go: impl FnOnce(&mut Self)) {
        let Some((sheet, command)) = run.row().clone() else { return go(self) };
        let (next_id, queued) = (self.sheets.next_id(), self.macro_queue.len());
        let logged = self.log.entries.len();
        self.run_logged_on(sheet, command, Logged::Sheet, go);
        if self.log.entries.len() == logged {
            return;
        }
        if self.sheets.next_id() == next_id {
            self.log.entries.pop();
            self.log.unsettled = None;
            return;
        }
        *run.row() = None;
        if self.macro_queue.len() > queued
            && let Some(e) = self.log.entries.last_mut()
            && !e.command.starts_with('#')
        {
            // a replay runs the lines below, so not the command again
            e.command.insert_str(0, "# ");
        }
    }

    /// Run `command`, which `run` does, and log it unless it fails at once.
    pub(super) fn run_logged(&mut self, command: String, how: Logged, run: impl FnOnce(&mut Self)) {
        self.run_logged_on(self.sheets.active().id, command, how, run);
    }

    /// [`Self::run_logged`] for a command of sheet `on`.
    fn run_logged_on(
        &mut self,
        on: SheetId,
        command: String,
        how: Logged,
        run: impl FnOnce(&mut Self),
    ) {
        if self.log.running {
            return run(self);
        }
        self.settle_log();
        let s = self.sheets.find_any(on).unwrap_or_else(|| self.sheets.active());
        let sheet = (how != Logged::Global).then(|| owner(s));
        let at = (how == Logged::Cursor && s.state.plot.is_none())
            .then(|| (self.current_column_name().unwrap_or_default(), self.cursor_row()));
        let (col, row) = at.map_or_else(Default::default, |(c, r)| (c, r.to_string()));
        let entry = Entry {
            sheet,
            on: sheet.map(|_| s.id),
            opened: None,
            name: sheet.map(|_| s.name.clone()).unwrap_or_default(),
            col,
            row,
            command,
            keys: self.log.prompt_keys.clone(),
            made: None,
            undone: false,
        };
        let before = Unsettled {
            undo: sheet.and_then(|id| self.sheets.find_any(id)).map(Sheet::undo_mark),
            next_id: self.sheets.next_id(),
        };
        let errors = self.errors;
        self.log_quietly(run);
        if self.errors == errors {
            self.log.entries.push(entry);
            self.log.unsettled = Some(before);
        }
    }

    /// `run` is part of a command that is in the log already.
    pub(super) fn log_quietly(&mut self, run: impl FnOnce(&mut Self)) {
        let running = std::mem::replace(&mut self.log.running, true);
        run(self);
        self.log.running = running;
    }

    /// The keys of the next logged command: `keys`, or for a submitted
    /// prompt the ones that opened it.
    pub(super) fn log_keys(&mut self, keys: &str) {
        if !self.prompt.submitting {
            self.log.prompt_keys = keys.to_string();
        }
    }

    /// The last command's jobs ended, or another command comes: what it made.
    fn settle_log(&mut self) {
        let Some(before) = self.log.unsettled.take() else { return };
        let active = self.sheets.active();
        let Some(e) = self.log.entries.last_mut() else { return };
        if active.id >= before.next_id && !e.command.starts_with("set ") {
            e.opened = Some(active.id);
        }
        let now = e.sheet.and_then(|id| self.sheets.find_any(id)).map(Sheet::undo_mark);
        e.made = now.filter(|_| now != before.undo);
    }

    /// After a move in an undo history: which entries it took back. An
    /// entry keeps its mark when its state left the history.
    fn mark_undone(&mut self) {
        for e in &mut self.log.entries {
            let sheet = e.sheet.and_then(|id| self.sheets.find_any(id));
            if let (Some(s), Some(made)) = (sheet, e.made)
                && let Some(applied) = s.undo_applied(made)
            {
                e.undone = !applied;
            }
        }
    }

    /// `id` and the sheets it was made from.
    fn log_chain(&self, id: SheetId) -> Vec<SheetId> {
        let mut chain = vec![id];
        let mut at = id;
        loop {
            let parent = self.sheets.find_any(at).and_then(|s| s.origin.parent());
            let from = || self.log.entries.iter().find(|e| e.opened == Some(at))?.sheet;
            match parent.or_else(from) {
                Some(p) if !chain.contains(&p) => {
                    chain.push(p);
                    at = p;
                }
                _ => return chain,
            }
        }
    }

    /// `D` `zD` `gD`: the log as a sheet. On a log sheet it is built again.
    pub(super) fn open_command_log(&mut self, scope: LogScope) {
        self.settle_log();
        let s = self.sheets.active();
        let (of, refresh) = match s.origin {
            Origin::CommandLog { of, .. } => (of, Some((s.view.row_cursor, s.view.col_cursor))),
            _ => (owner(s), None),
        };
        let of_name = self.sheets.find_any(of).map_or(String::new(), |s| s.name.clone());
        let chain = match scope {
            LogScope::Sheet => self.log_chain(of),
            LogScope::SheetOnly | LogScope::All => vec![of],
        };
        let shown = |e: &&Entry| {
            let on = |id: Option<SheetId>| id.is_some_and(|id| chain.contains(&id));
            !e.undone
                && match scope {
                    LogScope::All => true,
                    // an option, or a file opened as one of the sheets
                    LogScope::Sheet if e.sheet.is_none() => e.opened.is_none() || on(e.opened),
                    LogScope::SheetOnly if e.sheet.is_none() => on(e.opened),
                    LogScope::Sheet | LogScope::SheetOnly => on(e.sheet) || on(e.opened),
                }
        };
        let rows: Vec<Vec<String>> = (self.log.entries.iter().filter(shown))
            .map(|e| [&e.name, &e.col, &e.row, &e.command, &e.keys].map(String::clone).to_vec())
            .collect();
        let name = match scope {
            LogScope::All => "cmdlog".to_string(),
            LogScope::Sheet | LogScope::SheetOnly => format!("{of_name}_cmdlog"),
        };
        let columns = ["sheet", "col", "row", "command", "keys"];
        self.show_listing(Origin::CommandLog { of, scope }, &name, &columns, &rows, refresh);
    }

    /// On a log sheet: `true` when `action` was one of its own.
    pub(super) fn command_log_dispatch(&mut self, action: &Action) -> bool {
        let s = self.sheets.active();
        if s.kind == crate::reader::SourceKind::VdLog && matches!(s.origin, Origin::File) {
            match action {
                Action::CutRow | Action::CutCell | Action::ReplayRow => {
                    self.replay_visidata_rows(false)
                }
                Action::CutSelected | Action::ReplayAll => self.replay_visidata_rows(true),
                _ => return false,
            }
            return true;
        }
        match (action, &s.origin) {
            (Action::Refresh, Origin::CommandLog { scope, .. }) => {
                let scope = *scope;
                self.open_command_log(scope);
                true
            }
            (Action::CutRow | Action::CutCell | Action::ReplayRow, Origin::CommandLog { .. }) => {
                self.replay_row();
                true
            }
            (Action::CutSelected | Action::ReplayAll, Origin::CommandLog { .. }) => {
                self.replay_all();
                true
            }
            _ => false,
        }
    }

    /// The path `<C-d>` suggests: the bottom sheet's name, a free one.
    pub(super) fn command_log_path(&self) -> String {
        let name = self.sheets.iter().next().map_or("cmdlog", |s| s.name.as_str());
        let stem = std::path::Path::new(name).file_stem().and_then(|s| s.to_str());
        let stem = stem.unwrap_or("cmdlog");
        (1..)
            .map(|n| match n {
                1 => format!("{stem}.vdrs"),
                n => format!("{stem}_{n}.vdrs"),
            })
            .find(|p| !std::path::Path::new(p).exists())
            .unwrap_or_default()
    }

    /// `:save-cmdlog`. Without `force`, a file that exists asks first.
    pub(super) fn save_command_log(&mut self, path: &str, force: bool) {
        let file = std::path::Path::new(path);
        if crate::vdlog::Format::of(file).is_some() {
            return self.fail("save-cmdlog: vdrs does not write VisiData logs; use .vdrs".into());
        }
        if !force && file.exists() {
            return self.ask_overwrite(path, SaveWhat::CommandLog);
        }
        self.settle_log();
        let (text, commands) = self.log.script();
        let r = crate::write_atomic(file, text.as_bytes())
            .map(|()| format!("saved {commands} commands → {path}"))
            .map_err(|e| format!("save-cmdlog {path}: {e}"));
        self.report(r);
    }

    /// `x` on a log sheet: the command of the cursor row, on its sheet.
    fn replay_row(&mut self) {
        let s = self.sheets.active();
        let cell = |c| match s.cursor_value(c) {
            Some(AnyValue::Null) | None => String::new(),
            Some(v) => v.str_value().to_string(),
        };
        let [sheet, col, row, command] = ["sheet", "col", "row", "command"].map(cell);
        if command.is_empty() {
            return;
        }
        if command.starts_with('#') {
            return self.fail(format!("replay: no ex form: {command}"));
        }
        self.run_macro(ex_steps(&steps(&sheet, &col, &row, &command)));
    }

    /// `gx` on a log sheet: its rows from the first, in the order shown.
    fn replay_all(&mut self) {
        let s = self.sheets.active();
        let rows = s.view_plan().collect().map_err(|e| e.to_string()).and_then(|df| {
            let cols = ["sheet", "col", "row", "command"].map(|c| {
                let c = df.column(c).map_err(|e| e.to_string())?;
                c.cast(&DataType::String).map_err(|e| e.to_string())
            });
            let [sheet, col, row, command] = cols;
            let cols = [sheet?, col?, row?, command?];
            let cell = |c: usize, i: usize| match cols[c].get(i) {
                Ok(AnyValue::Null) | Err(_) => String::new(),
                Ok(v) => v.str_value().to_string(),
            };
            Ok((0..df.height()).map(|i| [0, 1, 2, 3].map(|c| cell(c, i))).collect::<Vec<_>>())
        });
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => return self.fail(format!("replay: {e}")),
        };
        let (skipped, rows): (Vec<_>, Vec<_>) =
            rows.into_iter().filter(|r| !r[3].is_empty()).partition(|r| r[3].starts_with('#'));
        let lines = rows.iter().flat_map(|[s, c, r, x]| steps(s, c, r, x)).collect::<Vec<_>>();
        if !skipped.is_empty() {
            self.toast = Some(format!("replay: skips {} without an ex form", skipped.len()));
        }
        self.run_macro(ex_steps(&lines));
    }

    /// `<C-k>`: also a script's and a macro's steps.
    pub(super) fn replay_stop(&mut self) {
        let left = self.macro_queue.len();
        if left == 0 {
            return self.fail("no replay is running".into());
        }
        self.macro_queue.clear();
        self.end_session_options();
        self.toast = Some(format!("replay stopped, {left} steps not run"));
    }
}

fn jump(sheet: &str) -> Option<String> {
    Action::JumpSheetNamed { name: sheet.to_string() }.to_ex()
}

/// `row` counts from 0, as the log shows it.
fn cursor(col: &str, row: &str) -> Option<String> {
    let row = row.parse::<u64>().ok()?;
    let column = (!col.is_empty()).then(|| col.to_string());
    Action::SetCursor { row: row + 1, column }.to_ex()
}

/// The ex lines that run a log row: to its sheet, to its cursor, the command.
fn steps(sheet: &str, col: &str, row: &str, command: &str) -> Vec<String> {
    let to = [jump(sheet), cursor(col, row)];
    to.into_iter().flatten().chain([command.to_string()]).collect()
}

fn ex_steps(lines: &[String]) -> Vec<Action> {
    lines.iter().cloned().map(Action::ExCommand).collect()
}
