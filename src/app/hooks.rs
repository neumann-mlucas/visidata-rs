//! Lua calls and events, and macro recording.

use super::cmdlog::LuaRun;
use super::*;

/// The job of a `vd.query`.
const QUERY_LABEL: &str = "vd.query";

impl App {
    /// `vd.sheet()` of the active sheet, for a Lua callback.
    pub(super) fn with_ctx<R>(
        &self,
        f: impl FnOnce(&crate::plugins::Plugins, &crate::plugins::SheetCtx) -> R,
    ) -> Option<R> {
        let p = self.plugins.as_ref()?;
        Some(f(p, &sheet_ctx(self.sheets.active())))
    }

    /// `ctx` of a `vd.statusline` / `vd.titlebar` function drawing `s` in a
    /// bar `width` cells wide; both built-in bars as segments (S-59).
    pub(super) fn bar_ctx<'a>(
        &'a self,
        s: &'a Sheet,
        pane: u8,
        width: u16,
    ) -> crate::plugins::BarCtx<'a> {
        crate::plugins::BarCtx {
            sheet: sheet_ctx(s),
            mode: self.mode(s),
            rows: s.row_count(),
            selected: s.view.selected.len(),
            jobs: self.busy.iter().map(|j| j.label).collect(),
            pane,
            message: self.toast.as_deref(),
            keys: self.pending.text(" "),
            last: &self.last_cmd,
            title: self.title_segments(s, width),
            status: self.status_segments(),
        }
    }

    /// Run `event`'s `vd.on` handlers on the active sheet; their `vd.exec`
    /// commands queue as macro steps, their messages go to the status line.
    pub(super) fn fire_event(&mut self, event: &str, extra: &[(&str, String)]) {
        if !self.plugins.as_ref().is_some_and(|p| p.handles(event)) {
            return;
        }
        let Some((out, errors)) = self.with_ctx(|p, ctx| p.fire(event, ctx, extra)) else {
            return;
        };
        let mut msgs = errors;
        for cmd in out.execs {
            let name = cmd.split_whitespace().next().unwrap_or_default();
            if event == "open" && matches!(name, "open" | "o" | "tail" | "source") {
                msgs.push(format!("vd.on open: :{name} would open again; skipped"));
                continue;
            }
            self.macro_queue.push_back(super::replay::QueuedStep::Run {
                action: Action::ExCommand(cmd),
                hook: true,
            });
        }
        msgs.extend(out.toasts);
        for (asked, name) in
            [(!out.sheets.is_empty(), "push_sheet"), (!out.queries.is_empty(), "query")]
        {
            if asked {
                msgs.push(format!("vd.{name} works in vd.bind / vd.command functions"));
            }
        }
        if !msgs.is_empty() {
            self.toast = Some(msgs.join(" · "));
        }
    }

    /// `open` / `push` for a new sheet on top, once its first window is in
    /// (so `vd.sheet()` has columns). Sheets hook commands made fire nothing.
    pub(super) fn fire_push_hooks(&mut self) -> bool {
        let s = self.sheets.active();
        if self.hooked.is_some_and(|h| s.id <= h) || !s.is_loaded() {
            return false;
        }
        self.hooked = Some(s.id);
        if self.hook_born.iter().any(|r| r.contains(&s.id)) {
            return false;
        }
        let origin = s.origin.name();
        let path = s.source.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let format = format!("{:?}", s.kind).to_lowercase();
        let rows = s.row_count().map(|n| n.to_string()).unwrap_or_default();
        if matches!(s.origin, Origin::File | Origin::Tail { .. } | Origin::Parts { .. }) {
            self.fire_event("open", &[("path", path.clone()), ("format", format.clone())]);
        }
        self.fire_event(
            "push",
            &[("path", path.clone()), ("format", format), ("origin", origin.into())],
        );
        self.fire_event("loaded", &[("path", path), ("rows", rows)]);
        true
    }

    /// Record what a key or prompt resolved to (S-19); `None` = recorded,
    /// else the refused action, named.
    pub(super) fn record(&mut self, a: &Action) -> Option<String> {
        self.recording.as_ref()?;
        if let Action::Macro(steps) = a {
            // M2: a macro played while recording is recorded as its steps.
            let mut refused = None;
            for s in steps.clone() {
                refused = self.record(&s).or(refused);
            }
            return refused;
        }
        if !a.repeatable() {
            return None;
        }
        let rec = self.recording.as_mut()?;
        match a.to_ex() {
            Some(ex) if Action::from_name(&ex).is_some() => rec.steps.push(ex),
            Some(ex) => rec.steps.push(format!(":{ex}")),
            None => {
                let name = format!("{a:?}");
                let end = name.find([' ', '(', '{']).unwrap_or(name.len());
                rec.refused.push(name[..end].to_string());
                return Some(name[..end].to_string());
            }
        }
        None
    }

    /// `m` stopped: bind the recording to `keys` and save it to `macros.lua`.
    pub(super) fn finish_macro(&mut self, text: &str) {
        let Some(Recording { steps, refused, .. }) = self.recording.take() else {
            return;
        };
        if text.trim().is_empty() || steps.is_empty() {
            self.toast = Some("macro discarded".into());
            return;
        }
        let keys: Result<Vec<Key>, _> = text.split_whitespace().map(str::parse::<Key>).collect();
        let keys = match keys {
            Ok(k) => k,
            Err(e) => {
                self.fail(format!("bad key: {e}; m to try again"));
                self.recording = Some(Recording { steps, refused, into: None });
                return;
            }
        };
        let run = macro_actions(&steps);
        self.keymap.append(
            Layer::Sheet,
            Chord { on: keys.clone(), run: vec![Action::Macro(run)], desc: "macro".into() },
        );
        let saved = crate::plugins::macros_path()
            .ok_or_else(|| "no config dir".to_string())
            .and_then(|p| crate::plugins::save_macro(&p, &keys, &steps).map_err(|e| e.to_string()));
        let mut msg = format!("macro on {}: {} steps", text.trim(), steps.len());
        if !refused.is_empty() {
            msg += &format!(", not recorded: {}", refused.join(", "));
        }
        self.report(match saved {
            Ok(()) => Ok(msg + "; saved"),
            Err(e) => Err(msg + &format!("; not saved: {e}")),
        });
    }

    /// The key after `"` `m` `'` `q` `@` (S-26 D2/D4).
    pub(super) fn awaited_key(&mut self, what: Await, key: Key) {
        let c = match key.code {
            KeyCode::Char(c) if !key.ctrl => c,
            _ => {
                self.fail(format!("not a register or mark: {key}"));
                return;
            }
        };
        match (what, c) {
            (Await::Register, 'a'..='z' | '0'..='9' | '"' | '+') => {
                self.registers.prefix = Some(c);
                self.toast = Some(format!("register \"{c}"));
            }
            (Await::SetMark, 'a'..='z') => {
                self.vim.marks.insert(c, self.here());
                self.toast = Some(format!("mark {c}"));
            }
            (Await::GoMark, 'a'..='z') => match self.vim.marks.get(&c).cloned() {
                Some(j) => {
                    self.record_jump();
                    self.go_to(j);
                }
                None => self.fail(format!("no mark {c}")),
            },
            (Await::Record, 'a'..='z') => {
                self.recording = Some(Recording { into: Some(c), ..Default::default() });
                self.toast = Some(format!("recording @{c}; q to stop"));
            }
            (Await::Play, 'a'..='z' | '@') => {
                let Some(c) = (if c == '@' { self.vim.last_macro } else { Some(c) }) else {
                    self.fail("no macro played yet".into());
                    return;
                };
                match self.vim.macros.get(&c) {
                    Some(steps) => {
                        self.vim.last_macro = Some(c);
                        let run = macro_actions(steps);
                        self.dispatch(Action::Macro(run));
                    }
                    None => self.fail(format!("register {c} holds no macro")),
                }
            }
            _ => self.fail(format!("not a register or mark: {key}")),
        }
    }

    /// A Lua callback (`vd.bind`, or `vd.command` with `args`): `vd.sheet()`
    /// describes the active sheet's cursor.
    pub(super) fn run_lua(&mut self, id: usize, args: Option<&str>) {
        let run = self.take_lua_run();
        match self.with_ctx(|p, ctx| p.call(id, ctx, args)) {
            None => {}
            Some(Ok(out)) => self.lua_output(out, &run),
            Some(Err(e)) => self.fail(format!("{e}")),
        }
    }

    /// The query of a `vd.query` ended: call its function.
    pub(super) fn lua_query_done(
        &mut self,
        sql: &str,
        f: &mlua::Function,
        result: Result<DataFrame, String>,
        run: &LuaRun,
    ) {
        let name = format!("sql: {sql}");
        match self.with_ctx(|p, ctx| p.call_query(f, ctx, &name, result)) {
            None => {}
            Some(Ok(out)) if out.sheets.is_empty() => self.lua_output(out, run),
            Some(Ok(out)) => self.log_lua(run, |app| app.lua_output(out, run)),
            Some(Err(e)) => self.fail(format!("{e}")),
        }
    }

    /// Forget the running `vd.query` jobs: their functions belong to a Lua
    /// state that goes away.
    pub(super) fn drop_lua_queries(&mut self) {
        self.busy.retain(|j| {
            if j.label == QUERY_LABEL {
                j.abort.abort();
            }
            j.label != QUERY_LABEL
        });
    }

    /// What a callback of `run` asked for. The queries come first: they read
    /// the active sheet as the callback saw it.
    fn lua_output(&mut self, out: crate::plugins::LuaOutput, run: &LuaRun) {
        for (sql, f) in out.queries {
            let (sheet, others) = (self.sheets.active().clone(), self.other_sheets());
            let run = run.clone();
            self.spawn_job(QUERY_LABEL, move || {
                let result = lua_query(&sheet, &sql, &others);
                Ok(JobDone::LuaQuery { sql, f, result, run })
            });
        }
        if !out.execs.is_empty() {
            run.ran_lines();
        }
        let parent = self.sheets.active().id;
        for (name, df) in out.sheets {
            let origin = Origin::Lua { parent };
            self.push_new(|active, id| Sheet::child(active, id, name, df.lazy(), origin));
        }
        for cmd in out.execs {
            self.macro_queue.push_back(Action::ExCommand(cmd).into());
        }
        if !out.toasts.is_empty() {
            self.toast = Some(out.toasts.join(" · "));
        }
    }

    /// `+row` or `+col:row` (S-65): move the active sheet's cursor once its
    /// rows have landed. A row is 0-based, as VisiData's; a column is a name
    /// or an index from 0. `true`: it moved (draw again).
    pub(super) fn apply_start_at(&mut self) -> bool {
        let s = self.sheets.active();
        if s.state.start_at.is_none() || !s.is_loaded() {
            return false;
        }
        let Some(at) = self.sheets.active_mut().state.start_at.take() else { return false };
        let (col, row) = match at.rsplit_once(':') {
            Some((c, r)) => (Some(c.to_string()), r),
            None => (None, at.as_str()),
        };
        let Ok(row) = row.parse::<usize>() else {
            self.fail(format!("+{at}: the row is a number from 0"));
            return true;
        };
        if let Some(c) = col {
            let names = self.column_names();
            match names.iter().position(|n| *n == c).or_else(|| c.parse().ok()) {
                Some(i) if i < names.len() => self.sheets.active_mut().view.col_cursor = i,
                _ => self.fail(format!("+{at}: no column {c}")),
            }
        }
        self.dispatch(Action::GotoTop);
        if row > 0 {
            self.dispatch(Action::CursorDown { count: Some(row) });
        }
        true
    }
}

/// `vd.sheet()` of `s`.
/// The rows of `sql`, or an error if they are too many for Lua.
fn lua_query(sheet: &Sheet, sql: &str, others: &[Sheet]) -> Result<DataFrame, String> {
    let max = crate::plugins::QUERY_ROWS;
    // one row more shows that the result is too large, without all of it
    let plan = Sheet::sql_plan(sheet, sql, others)?.limit(max + 1);
    let df = crate::sheet::collect_streaming(plan).map_err(|e| e.to_string())?;
    if df.height() > max as usize {
        let max = grouped(max.into());
        return Err(format!("the result has more than {max} rows: add a LIMIT to the query"));
    }
    Ok(df)
}

fn sheet_ctx(s: &Sheet) -> crate::plugins::SheetCtx<'_> {
    let v = &s.view;
    let df = s.window();
    crate::plugins::SheetCtx {
        name: &s.name,
        row: v.window_offset + v.row_cursor as u64 + 1,
        col: v.col_cursor + 1,
        column_names: df.map_or_else(Vec::new, |df| {
            df.get_column_names().iter().map(|n| n.to_string()).collect()
        }),
        value: df
            .and_then(|df| df.columns().get(v.col_cursor)?.get(v.row_cursor).ok())
            .unwrap_or(AnyValue::Null),
    }
}
