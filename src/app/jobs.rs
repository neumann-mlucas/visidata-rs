//! Background work: jobs, their results, and materializing windows.

use super::*;

/// The job that reads a source into memory; the row count waits for it (S-88).
const LOAD_LABEL: &str = "load into memory";
/// The job that copies a derived sheet's rows for its first edit (S-93 §5).
const COPY_LABEL: &str = "copy rows";

/// Every row of the view is in the window: a scan or copy runs inline.
fn all_loaded(s: &Sheet) -> bool {
    s.is_loaded()
        && s.row_count().is_some_and(|n| s.window().is_some_and(|w| n <= w.height() as u64))
}

impl App {
    /// Run `work` on the blocking pool; its result lands in `on_job_done`.
    /// A selection or jump for a sheet that's gone is dropped, while a
    /// finished `PushSheet` still opens on top of whatever is active.
    /// `cancel_jobs` drops the result. A database read stops; Polars collects
    /// can't be interrupted, so that work runs on in the pool.
    pub(super) fn spawn_job(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Result<JobDone, String> + Send + 'static,
    ) {
        self.spawn_job_with(label, None, work);
    }

    /// Push the sheet `make` builds, in a job, from the active sheet and the
    /// new sheet's id.
    pub(super) fn spawn_sheet(
        &mut self,
        label: &'static str,
        make: impl FnOnce(&Sheet, SheetId) -> Result<Sheet, String> + Send + 'static,
    ) {
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        self.spawn_job(label, move || Ok(JobDone::PushSheet(Box::new(make(&parent, id)?))));
    }

    /// [`Self::spawn_job`] whose processes `kill` ends with the job.
    pub(super) fn spawn_job_with(
        &mut self,
        label: &'static str,
        kill: Option<crate::shell::KillOnDrop>,
        work: impl FnOnce() -> Result<JobDone, String> + Send + 'static,
    ) {
        let sheet_id = self.sheets.active().id;
        let tx = self.materialize_tx.clone();
        self.next_job += 1;
        let id = self.next_job;
        let (stop, job) = crate::stop::StopOnDrop::new();
        let handle = tokio::spawn(async move {
            let result = off_thread(move || job.run(work))
                .await
                .unwrap_or_else(|e| Err(format!("job crashed: {e}")));
            let _ = tx.send(MaterializeResult::Job { id, sheet_id, label, result }).await;
        });
        let started = Instant::now();
        let abort = handle.abort_handle();
        self.busy.push(Job { id, sheet_id, label, started, abort, _kill: kill, _stop: stop });
    }

    /// An edit that reads the view (S-33): `scan` runs in a job on a copy of
    /// the active sheet, `apply` on the UI thread with what it found. A
    /// result for a sheet that changed meanwhile is refused (D1). A view
    /// that's all loaded scans inline, with no job (D5).
    pub(super) fn scan_edit<T: Send + 'static>(
        &mut self,
        label: &'static str,
        scan: impl FnOnce(&Sheet) -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        let s = self.sheets.active();
        if all_loaded(s) {
            match scan(s) {
                Ok(t) => apply(self, t),
                Err(e) => self.fail(job_error(label, e)),
            }
            return;
        }
        let sheet = s.clone();
        let stamp = s.scan_stamp();
        self.spawn_job(label, move || {
            let t = scan(&sheet)?;
            Ok(JobDone::Edit { stamp, apply: Box::new(move |app| apply(app, t)) })
        });
    }

    /// `action` edits rows of a derived sheet with no copy yet (S-45 A):
    /// collect the copy in a job, and queue `action` and every later one
    /// until it lands (S-93 §5). `false`: no copy needed, or the sheet is
    /// small enough to copy inline.
    pub(super) fn copy_first(&mut self, action: &Action) -> bool {
        self.spawn_sheet_copy(|| CopyWait { actions: vec![action.clone()], ..Default::default() })
    }

    /// Start the active derived sheet's copy job, unless it needs none.
    /// `wait` runs when the copy lands.
    pub(super) fn spawn_sheet_copy(&mut self, wait: impl FnOnce() -> CopyWait) -> bool {
        let s = self.sheets.active();
        let Some(plan) = s.copy_plan() else { return false };
        if all_loaded(s) {
            return false;
        }
        let stamp = s.scan_stamp();
        // the in-memory engine, as `make_editable`: row ids follow its order
        self.spawn_job(COPY_LABEL, move || {
            let df = plan.collect().map_err(|e| e.to_string())?;
            Ok(JobDone::Copied { stamp, df })
        });
        self.copy_wait = Some(wait());
        true
    }

    /// The copy job ended: keep the copy if the sheet still matches, then
    /// run the queued actions. They are dropped, with a toast, on an error and
    /// if another sheet is active now. So are a range whose rows changed and
    /// the actions sent after it.
    fn copy_done(&mut self, sheet_id: SheetId, result: Result<JobDone, String>) {
        let CopyWait { ranged, actions } = self.copy_wait.take().unwrap_or_default();
        match result {
            Ok(JobDone::Copied { stamp, df }) => {
                let sheet = self.sheets.find_by_id_mut(sheet_id);
                let kept = match sheet.filter(|s| s.scan_stamp() == stamp) {
                    Some(s) => {
                        s.set_copy(df);
                        true
                    }
                    None => false,
                };
                let what = match ranged {
                    Some(_) => "range: the rows or the active sheet",
                    None => "the active sheet",
                };
                if self.sheets.active().id != sheet_id || ranged.is_some() && !kept {
                    let n = actions.len() + usize::from(ranged.is_some());
                    self.fail(format!("{what} changed meanwhile; {n} action(s) dropped"));
                    return;
                }
                if let Some((rids, cmd)) = ranged {
                    self.run_on_rows(rids, &cmd);
                }
                for a in actions {
                    self.dispatch(a);
                }
            }
            Ok(_) => {}
            Err(e) => self.fail(format!(
                "{}; {} action(s) dropped",
                job_error(COPY_LABEL, e),
                actions.len() + usize::from(ranged.is_some())
            )),
        }
    }

    /// `<C-c>` / `g<C-c>`: drop the active sheet's (or every) background job.
    pub(super) fn cancel_jobs(&mut self, all: bool) {
        let active = self.sheets.active().id;
        self.cancel_jobs_of(|id| all || id == active);
    }

    /// Drop the background jobs of the sheets `of` picks.
    pub(super) fn cancel_jobs_of(&mut self, of: impl Fn(SheetId) -> bool) {
        let before = self.busy.len();
        self.busy.retain(|j| {
            let drop = of(j.sheet_id);
            if drop {
                j.abort.abort();
            }
            !drop
        });
        let n = before - self.busy.len();
        // a cancelled copy drops the actions that waited for it
        if !self.busy.iter().any(|j| j.label == COPY_LABEL) {
            self.copy_wait = None;
        }
        // a cancelled load into memory no longer holds the count back
        self.spawn_count_if_stale();
        self.toast = Some(match n {
            0 => "no background jobs".into(),
            1 => "cancelled 1 job".into(),
            n => format!("cancelled {n} jobs"),
        });
    }

    pub(super) fn on_job_done(
        &mut self,
        id: u64,
        sheet_id: SheetId,
        label: &'static str,
        result: Result<JobDone, String>,
    ) {
        // Not in `busy`: cancelled (its result may have been in the channel already).
        match self.busy.iter().position(|j| j.id == id) {
            Some(i) => {
                self.busy.remove(i);
            }
            None => return, // cancelled
        }
        if label == COPY_LABEL {
            self.copy_done(sheet_id, result);
            return;
        }
        // the count waited for the load into memory (S-88): landed or failed
        if label == LOAD_LABEL && sheet_id == self.sheets.active().id {
            self.count_after_load(result);
            return;
        }
        match result {
            Err(e) => self.fail(job_error(label, e)),
            Ok(JobDone::Toast(t)) => self.toast = Some(t),
            Ok(JobDone::LuaQuery { sql, f, result, run }) => {
                self.lua_query_done(&sql, &f, result, &run)
            }
            Ok(JobDone::Values { key, items }) => self.values_done(key, items),
            Ok(JobDone::SidebarStats { key, stats }) => {
                if self.sidebar_stats.as_ref().is_some_and(|(k, _)| *k == key) {
                    self.sidebar_stats = Some((key, stats));
                }
            }
            Ok(JobDone::Preview { text, note, jump, hits }) => {
                self.on_preview_done(text, note, jump, hits)
            }
            Ok(JobDone::CommandPreview { text, result }) => self.on_command_preview(text, result),
            Ok(JobDone::Loaded(df)) => {
                if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
                    s.set_memory_base(df);
                }
            }
            Ok(JobDone::Saved { note, edits, path, rows, base }) => {
                self.saved(sheet_id, note, edits, path, rows, base)
            }
            Ok(JobDone::Committed { note, loaded, stamp }) => {
                self.committed(sheet_id, note, *loaded, stamp)
            }
            Ok(JobDone::SavedAll { note, edits, path, rows }) => {
                self.saved_all(note, edits, path, rows)
            }
            Ok(JobDone::TailSource(loaded)) => self.apply_tail_source(sheet_id, *loaded),
            Ok(JobDone::Relisted { path, source, index }) => self.relisted(&path, source, index),
            Ok(JobDone::AddAggrs { from, new, names, at }) => {
                self.aggrs_added(sheet_id, &from, *new, &names, at.as_deref())
            }
            Ok(JobDone::ReloadSelected { loaded, derived, errors }) => {
                self.reloaded_selected(loaded, derived, errors)
            }
            Ok(JobDone::ReloadRows(loaded)) => self.rows_reloaded(sheet_id, *loaded),
            Ok(JobDone::ExecSql { db, index, rows }) => self.sql_executed(&db, index, rows),
            Ok(JobDone::PushSheets(sheets, errors)) => self.push_sheets(sheets, errors),
            Ok(JobDone::ReplaceSheet { old, row, sheet }) => self.replace_sheet(old, row, *sheet),
            Ok(JobDone::PushSheet(sheet)) => self.push_sheet(*sheet),
            Ok(JobDone::Footer { key, totals }) => self.footer.land(key, totals),
            Ok(JobDone::SelStats { key, stats }) => self.sel_stats.land(key, stats),
            Ok(JobDone::Rebinned(fresh, what)) => self.rebinned(*fresh, what),
            Ok(JobDone::SelectIn { sheet, op, rids }) => self.select_in(sheet, op, &rids),
            Ok(JobDone::DeleteIn { sheet, rids, plot }) => self.delete_in(sheet, rids, plot),
            Ok(JobDone::Refreshed(r)) => self.refreshed(r),
            Ok(JobDone::PushSheetToast(sheet, toast)) => {
                self.push_sheet(*sheet);
                self.toast = Some(toast);
            }
            Ok(JobDone::Jump { row, col }) => {
                if self.sheets.active().id == sheet_id {
                    self.goto_row(row);
                    self.sheets.active_mut().view.col_cursor = col;
                }
            }
            Ok(JobDone::SearchHits { hits, jump, none }) => {
                self.search_done(sheet_id, hits, jump, none)
            }
            Ok(JobDone::Copied { .. }) => {} // `copy_done` takes it
            Ok(JobDone::Edit { stamp, apply }) => {
                let s = self.sheets.active();
                if s.id == sheet_id && s.scan_stamp() == stamp {
                    apply(self);
                } else {
                    self.fail(format!("{label}: the sheet changed while it ran; not applied"));
                }
            }
            Ok(JobDone::Shell(run)) => self.shell_done(sheet_id, *run),
            Ok(JobDone::Ranged { rids, cmd, read_at }) => {
                let s = self.sheets.active();
                if s.id == sheet_id {
                    match s.count_gen() == read_at {
                        true => self.run_on_rows(rids, &cmd),
                        // the ids may name other rows
                        false => {
                            self.fail("range: the rows changed meanwhile; run it again".into())
                        }
                    }
                }
            }
            Ok(JobDone::Scale(rule)) => self.scale_done(sheet_id, rule),
            Ok(JobDone::Lookup { steps, at, note }) => {
                self.lookups_added(sheet_id, steps, at.as_deref(), note)
            }
            Ok(JobDone::LookupRefresh(fresh)) => self.lookups_refreshed(fresh),
            Ok(JobDone::Hide(cols)) => self.hide_uniform_done(sheet_id, cols),
            Ok(JobDone::Select { rids, note, select, read_at }) => {
                self.select_done(sheet_id, &rids, note, select, read_at)
            }
            Ok(JobDone::Copy(r, to)) => self.copied(*r, to),
            Ok(JobDone::SysPaste { text, selected }) => {
                if sheet_id == self.sheets.active().id {
                    self.paste_text(&text, selected);
                }
            }
            Ok(JobDone::SysCopy { note, osc52 }) => self.sys_copied(note, osc52.as_deref()),
        }
    }

    fn values_done(&mut self, key: complete::ValuesKey, items: Vec<String>) {
        if let Some(v) = self.prompt.values.as_mut().filter(|v| v.key == key) {
            v.items = items;
            v.full = true;
        }
    }

    fn saved(
        &mut self,
        sheet_id: SheetId,
        note: String,
        edits: Vec<crate::sheet::PlanStep>,
        path: String,
        rows: usize,
        base: Option<DataFrame>,
    ) {
        if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            s.state.saved_edits = edits;
            if let Some(df) = base {
                s.keep_rows_of_replaced_file(df);
            }
        }
        self.toast = Some(note);
        self.fire_event("save", &[("path", path), ("rows", rows.to_string())]);
    }

    fn committed(
        &mut self,
        sheet_id: SheetId,
        mut note: String,
        loaded: crate::reader::LoadedSource,
        stamp: crate::sheet::ScanStamp,
    ) {
        let s = self.sheets.find_by_id_mut(sheet_id);
        if s.as_ref().is_some_and(|s| s.scan_stamp() != stamp) {
            // the edits since aren't in the table: keep them on screen
            note += "; the sheet changed while it ran: Ctrl+R reads the table again";
        } else if let Some(s) = s {
            // the table as committed; the view stays, the edits are in it now
            *s = s.reread(loaded);
        }
        self.toast = Some(note);
        self.spawn_materialize();
    }

    fn saved_all(
        &mut self,
        note: String,
        edits: Vec<(SheetId, Vec<crate::sheet::PlanStep>)>,
        path: String,
        rows: usize,
    ) {
        for (id, edits) in edits {
            if let Some(s) = self.sheets.find_by_id_mut(id) {
                s.state.saved_edits = edits;
            }
        }
        self.toast = Some(note);
        self.fire_event("save", &[("path", path), ("rows", rows.to_string())]);
    }

    fn relisted(
        &mut self,
        path: &std::path::Path,
        source: std::sync::Arc<crate::reader::LoadedSource>,
        index: DataFrame,
    ) {
        let n = index.height();
        for s in self.sheets.iter_mut() {
            if matches!(&s.origin, Origin::Parts { path: p, .. } if p == path) {
                s.source = source.clone();
                s.plan = index.clone().lazy();
                // row ids number the new listing: old ones name other files
                s.view.selected = Default::default();
                s.invalidate(crate::sheet::Reason::Plan);
            }
        }
        self.toast =
            Some(format!("{}: {n} {}s", path.display(), crate::reader::part_name(source.kind)));
        self.spawn_materialize();
    }

    fn aggrs_added(
        &mut self,
        sheet_id: SheetId,
        from: &std::sync::Arc<crate::sheet::Lineage>,
        new: crate::sheet::Lineage,
        names: &[String],
        at: Option<&str>,
    ) {
        let active = self.sheets.active().id == sheet_id;
        let Some(s) = self.sheets.find_by_id_mut(sheet_id) else { return };
        let done = s.adopt_aggrs(from, new).and_then(|()| s.place_cols(names, at));
        if let Err(e) = done {
            self.fail(format!("addcol-aggr: {e}"));
        }
        if active {
            self.goto_column(&names[0]);
            self.spawn_materialize();
        } else if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            s.state.stale = true;
        }
    }

    fn rows_reloaded(&mut self, sheet_id: SheetId, loaded: crate::reader::LoadedSource) {
        if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            match s.reloaded(loaded) {
                Ok(fresh) => {
                    *s = fresh;
                    self.toast = Some("reloaded".into());
                    self.spawn_materialize();
                }
                Err(e) => self.fail(format!("reload-rows: {e}")),
            }
        }
    }

    fn sql_executed(&mut self, db: &std::path::Path, index: DataFrame, rows: Option<Box<Sheet>>) {
        let active = self.sheets.active().id;
        for s in self.sheets.iter_mut() {
            if !matches!(&s.origin, Origin::Parts { path, .. } if path == db) {
                continue;
            }
            s.plan = index.clone().lazy();
            s.invalidate(crate::sheet::Reason::Plan);
            // a sheet under this one loads again when `q` reaches it
            s.state.stale = s.id != active;
        }
        self.toast = Some(match &rows {
            Some(_) => "exec-sql: done".into(),
            None => format!("exec-sql: done; {} reloaded", db.display()),
        });
        match rows {
            Some(sheet) => self.sheets.push(*sheet),
            None => self.replay.no_result = Some(active),
        }
        self.spawn_materialize();
    }

    fn push_sheets(&mut self, sheets: Vec<Sheet>, errors: Vec<String>) {
        let last = sheets.len().saturating_sub(1);
        for (i, mut s) in sheets.into_iter().enumerate() {
            // only the top one materializes now; the rest when popped to
            s.state.stale = i < last;
            self.sheets.push(s);
        }
        self.spawn_materialize();
        if !errors.is_empty() {
            self.fail(errors.join("; "));
        }
    }

    fn select_in(&mut self, sheet: SheetId, op: crate::action::SelOp, rids: &[u64]) {
        if let Some(s) = self.sheets.find_by_id_mut(sheet) {
            s.checkpoint();
            let sel = std::sync::Arc::make_mut(&mut s.view.selected);
            let n = rids.len();
            // one bitmap operation, not an insert per row (B21)
            match op {
                crate::action::SelOp::Select => sel.apply(rids, true),
                crate::action::SelOp::Unselect => sel.apply(rids, false),
                crate::action::SelOp::Toggle => sel.toggle(rids),
            }
            let verb = op.done();
            self.toast = Some(format!("{verb} {} rows in {}", grouped(n as u64), s.name));
        }
    }

    fn refreshed(&mut self, r: crate::sheet::Refreshed) {
        // adopted into the sheet as it is now: a sort or edit made while
        // the job ran stays
        let active = self.sheets.active().id;
        let mut notes = Vec::new();
        if r.snapshot {
            notes.push("parent closed, rebuilt from its copy".to_string());
        }
        for new in r.sheets {
            if let Some(s) = self.sheets.find_by_id_mut(new.id) {
                if let Some(dropped) = s.adopt(new) {
                    notes.push(format!("{}: {dropped}", s.name));
                }
                s.state.stale = s.id != active;
            }
        }
        if !notes.is_empty() {
            self.toast = Some(format!("refresh: {}", notes.join("; ")));
        }
        self.spawn_materialize();
    }

    fn search_done(
        &mut self,
        sheet_id: SheetId,
        hits: SearchHits,
        jump: Option<(u64, usize)>,
        none: String,
    ) {
        if self.sheets.active().id != sheet_id {
            return;
        }
        // kept only if the sheet still shows what the scan read
        let st = self.sheets.active().view.search.clone();
        if st.is_some_and(|st| self.search_key(&st) == hits.key) {
            self.search_hits = Some(hits);
        }
        match jump {
            Some((row, col)) => {
                self.goto_row(row);
                self.sheets.active_mut().view.col_cursor = col;
            }
            None => self.toast = Some(none),
        }
    }

    fn scale_done(&mut self, sheet_id: SheetId, rule: crate::sheet::ScaleRule) {
        if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            s.checkpoint();
            // again on a column: the new range replaces the old rule
            let same = |r: &crate::sheet::ScaleRule| {
                r.column == rule.column && r.colors.is_some() == rule.colors.is_some()
            };
            s.view.scales.retain(|r| !same(r));
            s.view.scales.push(rule);
        }
    }

    fn lookups_added(
        &mut self,
        sheet_id: SheetId,
        steps: Vec<crate::sheet::PlanStep>,
        at: Option<&str>,
        note: Option<String>,
    ) {
        let active = self.sheets.active().id == sheet_id;
        let Some(s) = self.sheets.find_by_id_mut(sheet_id) else {
            return;
        };
        match s.add_lookups(steps) {
            Ok(new) => {
                if let Err(e) = s.place_cols(&new, at) {
                    self.fail(e);
                }
                if let Some(n) = note {
                    self.toast = Some(n);
                }
                if active {
                    if let Some(first) = new.first() {
                        self.goto_column(first);
                    }
                    self.spawn_materialize();
                }
            }
            Err(e) => self.fail(format!("lookup: {e}")),
        }
    }

    fn lookups_refreshed(&mut self, fresh: Vec<(SheetId, Vec<crate::sheet::PlanStep>)>) {
        for (id, steps) in fresh {
            let active = self.sheets.active().id == id;
            if let Some(s) = self.sheets.find_by_id_mut(id) {
                match s.refresh_lookups(steps) {
                    Ok(()) if active => self.spawn_materialize(),
                    Ok(()) => {}
                    Err(e) => self.fail(format!("lookup: {e}")),
                }
            }
        }
    }

    fn hide_uniform_done(&mut self, sheet_id: SheetId, cols: Vec<String>) {
        if cols.is_empty() {
            self.toast = Some("no uniform columns".into());
        } else if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            self.toast = Some(format!("hid {} uniform columns", cols.len()));
            s.checkpoint();
            s.view.hidden.extend(cols);
            if s.id == self.sheets.active().id {
                self.spawn_materialize();
            }
        }
    }

    fn select_done(
        &mut self,
        sheet_id: SheetId,
        rids: &[u64],
        note: String,
        select: bool,
        read_at: u64,
    ) {
        let s = self.sheets.find_by_id_mut(sheet_id);
        if s.as_ref().is_some_and(|s| s.count_gen() != read_at) {
            // a reload or an edit landed first: the ids may name other rows
            self.fail("select: the rows changed meanwhile; select again".into());
        } else if let Some(s) = s {
            if !rids.is_empty() {
                s.checkpoint();
            }
            // one bitmap operation, not an insert per row (B21)
            std::sync::Arc::make_mut(&mut s.view.selected).apply(rids, select);
            self.toast = Some(note);
        }
    }

    fn copied(&mut self, r: Register, to: (Option<char>, bool)) {
        let (n, what) = match r.kind {
            RegisterKind::Rows => (r.df.height(), "row"),
            RegisterKind::Cells => (r.df.height() * r.df.width(), "cell"),
        };
        self.toast = Some(match n {
            0 => "nothing to copy".into(),
            1 => format!("copied 1 {what}"),
            n => format!("copied {} {what}s", grouped(n as u64)),
        });
        if n > 0 {
            self.store_register(r, to);
        }
    }

    fn sys_copied(&mut self, note: String, osc52: Option<&str>) {
        if let Some(seq) = osc52 {
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(seq.as_bytes()).and_then(|()| out.flush());
        }
        self.toast = Some(note);
    }

    pub(super) fn spawn_materialize(&mut self) {
        // every edit lands here: a warn-mode `:validate` note goes up (S-36 D)
        if let Some(n) = self.sheets.active_mut().state.validation_note.take() {
            self.toast = Some(n);
        }
        self.spawn_materialize_for(self.sheets.active().id);
        self.spawn_count_if_stale();
    }

    /// Push a sheet made on the UI thread and load it, or toast why it wasn't.
    pub(super) fn push_or_toast(&mut self, made: Result<Sheet, String>) {
        match made {
            Ok(s) => self.push_sheet(s),
            Err(e) => self.fail(e),
        }
    }

    /// Push a sheet made on the UI thread and load it.
    pub(super) fn push_sheet(&mut self, s: Sheet) {
        self.sheets.push(s);
        self.spawn_materialize();
    }

    /// [`Self::push_sheet`] of what `make` gives for the active sheet and a
    /// new id.
    pub(super) fn push_new(&mut self, make: impl FnOnce(&Sheet, SheetId) -> Sheet) {
        let id = self.sheets.alloc_id();
        let s = make(self.sheets.active(), id);
        self.push_sheet(s);
    }

    /// Materialize sheet `id`'s window (the active one, or the other pane's).
    pub(super) fn spawn_materialize_for(&mut self, id: SheetId) {
        let Some(s) = self.sheets.find_by_id_mut(id) else {
            return;
        };
        let rev = s.begin_window();
        let sheet_id = s.id;
        // One window load per sheet (B22): an abort can't stop a Polars
        // collect, so a held PgDn would stack full sorts. The newest
        // request waits and loads when the running one lands.
        if let Some(load) = self.window_loads.get_mut(&sheet_id) {
            load.again = true;
            return;
        }
        let load = s.window_job();
        let tx = self.materialize_tx.clone();
        let task = tokio::spawn(async move {
            let result = off_thread(load).await;
            let msg = match result {
                Ok(Ok(df)) => MaterializeResult::Ok { sheet_id, revision: rev, df },
                Ok(Err(e)) => {
                    MaterializeResult::Err { sheet_id, revision: rev, err: e.to_string() }
                }
                Err(join_err) => MaterializeResult::Err {
                    sheet_id,
                    revision: rev,
                    err: format!("materialize task crashed: {join_err}"),
                },
            };
            let _ = tx.send(msg).await;
        });
        self.window_loads.insert(sheet_id, WindowLoad { task, again: false });
    }

    /// Forget sheet `id`'s window load: its result won't land, so a reopened
    /// sheet loads afresh.
    pub(super) fn drop_window_load(&mut self, id: SheetId) {
        if let Some(load) = self.window_loads.remove(&id) {
            load.task.abort();
        }
    }

    /// The other pane's sheet gets a window when it has none or is stale.
    pub(super) fn feed_other_pane(&mut self) {
        let Some(id) = self.split.as_ref().map(|sp| sp.other) else {
            return;
        };
        let busy = self.window_loads.contains_key(&id);
        let Some(s) = self.sheets.find_by_id_mut(id) else {
            return;
        };
        if std::mem::take(&mut s.state.stale) || (!s.is_loaded() && !busy) {
            self.spawn_materialize_for(id);
        }
    }

    /// `Z` / `:vsplit`, `gZ`, `Tab`, `gTab` (S-23 B).
    pub(super) fn pane(&mut self, a: &Action) {
        let active = self.sheets.active().id;
        match (a, self.split.as_mut()) {
            (Action::SplitPane { vertical }, _) => {
                // the sheet under this one, VisiData's choice; alone: itself
                let n = self.sheets.len();
                let under = self.sheets.iter().nth(n.saturating_sub(2)).map_or(active, |s| s.id);
                let other = self.split.as_ref().map_or(under, |sp| sp.other);
                self.split = Some(Split { other, vertical: *vertical, focus_first: true });
            }
            (Action::ClosePane, _) => self.split = None,
            (Action::FocusPane, Some(sp)) => {
                let other = std::mem::replace(&mut sp.other, active);
                sp.focus_first = !sp.focus_first;
                self.sheets.switch_to(other);
                let s = self.sheets.active_mut();
                if std::mem::take(&mut s.state.stale) {
                    self.spawn_materialize();
                }
            }
            (Action::SwapPanes, Some(sp)) => sp.focus_first = !sp.focus_first,
            _ => self.fail("no split: Z splits".into()),
        }
    }

    /// Recount the active sheet's rows when its `count_key` changed. Not aborted on
    /// supersede (blocking work can't be); stale results are dropped by key.
    pub(super) fn spawn_count_if_stale(&mut self) {
        if self.load_pending() {
            return;
        }
        let s = self.sheets.active_mut();
        let Some(key) = s.start_count() else {
            return;
        };
        let (sheet_id, plan) = (s.id, s.count_plan());
        let tx = self.materialize_tx.clone();
        // streaming: the in-memory engine builds a derived sheet's rows to count them (S-88)
        let count = move || crate::sheet::collect_streaming(plan);
        tokio::spawn(async move {
            let total = match off_thread(count).await {
                Ok(Ok(df)) => df.columns()[0]
                    .get(0)
                    .and_then(|v| v.try_extract::<u64>())
                    .map_err(|e| e.to_string()),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(format!("count task crashed: {e}")),
            };
            let _ = tx.send(MaterializeResult::Count { sheet_id, key, total }).await;
        });
    }

    /// Drive a pending `G` as far as the current window/count allow: slide the
    /// window to the last page once the total is known, then park the cursor on
    /// the last row. Without a total the cursor parks provisionally on the
    /// window's last row and moves again when the count lands.
    pub(super) fn settle_jump_bottom(&mut self) {
        let s = self.sheets.active_mut();
        if !s.view.jump_bottom {
            return;
        }
        match s.row_count() {
            // In-window → done; otherwise the slide's window lands and settles again.
            Some(total) => {
                if total == 0 || self.goto_row(total - 1) {
                    self.sheets.active_mut().view.jump_bottom = false;
                }
            }
            None => {
                if let Some(h) = s.window().map(|df| df.height()).filter(|h| *h > 0) {
                    s.view.row_cursor = h - 1;
                }
            }
        }
    }

    /// The active sheet's load into memory is still to run or runs. Its row
    /// count waits, so a CSV is read once: the count runs on the loaded frame
    /// (S-88). A failed or cancelled load lets the count read the file.
    fn load_pending(&self) -> bool {
        let s = self.sheets.active();
        let running = || self.busy.iter().any(|j| j.sheet_id == s.id && j.label == LOAD_LABEL);
        s.state.memory_base.is_none()
            && (!s.state.load_tried || running())
            && s.memory_plan().is_some()
    }

    /// The active sheet's load into memory ended: apply it, then count.
    fn count_after_load(&mut self, result: Result<JobDone, String>) {
        match result {
            Ok(JobDone::Loaded(df)) => self.sheets.active_mut().set_memory_base(df),
            Ok(_) => {}
            Err(e) => self.fail(job_error(LOAD_LABEL, e)),
        }
        self.spawn_count_if_stale();
    }

    /// First window is up: read the source into RAM behind the user's back.
    /// Undo snapshots keep their scan plans; they stay correct, just slower.
    pub(super) fn load_into_memory(&mut self) {
        let s = self.sheets.active_mut();
        if std::mem::replace(&mut s.state.load_tried, true) {
            return;
        }
        if let Some(plan) = s.memory_plan() {
            self.spawn_job(LOAD_LABEL, move || {
                let df = crate::sheet::collect_streaming(plan).map_err(|e| e.to_string())?;
                Ok(JobDone::Loaded(df))
            });
        }
    }

    pub(super) fn on_materialize(&mut self, res: MaterializeResult) {
        // a window landed; one that waited for it loads now
        if let MaterializeResult::Ok { sheet_id, .. } | MaterializeResult::Err { sheet_id, .. } =
            &res
            && self.window_loads.remove(sheet_id).is_some_and(|load| load.again)
        {
            self.spawn_materialize_for(*sheet_id);
        }
        match res {
            MaterializeResult::Ok { sheet_id, revision, df } => {
                let Some(s) = self.sheets.find_by_id_mut(sheet_id) else {
                    return;
                };
                if !s.land_window(revision, df) {
                    return;
                }
                if sheet_id == self.sheets.active().id {
                    self.settle_jump_bottom();
                    self.load_into_memory();
                }
            }
            MaterializeResult::Job { id, sheet_id, label, result } => {
                self.on_job_done(id, sheet_id, label, result)
            }
            MaterializeResult::Count { sheet_id, key, total } => {
                let Some(s) = self.sheets.find_by_id_mut(sheet_id) else {
                    return;
                };
                if !s.land_count(&key, total.as_ref().ok().copied()) {
                    return;
                }
                match total {
                    Ok(_) => {}
                    Err(e) => {
                        s.view.jump_bottom = false; // nothing to settle on
                        self.fail(format!("row count: {e}"));
                        return;
                    }
                }
                if sheet_id == self.sheets.active().id {
                    self.settle_jump_bottom();
                }
            }
            MaterializeResult::Err { sheet_id, revision, err } => {
                let Some(s) = self.sheets.find_by_id_mut(sheet_id) else {
                    return;
                };
                if !s.land_error(revision) {
                    return;
                }
                self.fail(format!("materialize: {err}"));
            }
        }
    }
}

/// A failed job's message: `label: e`, unless `e` already starts with
/// `label: ` (`plot: s is str`). Other prefixes (`io: `) name a cause. A
/// replay's error gets the log's line and command as its prefix instead.
fn job_error(label: &str, e: String) -> String {
    if label == "replay" || e.strip_prefix(label).is_some_and(|rest| rest.starts_with(": ")) {
        e
    } else {
        format!("{label}: {e}")
    }
}

/// Run `work` off the UI thread. The web demo has one thread, so `work` runs
/// in place (S-104).
#[cfg(not(target_os = "emscripten"))]
pub(super) fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> JoinHandle<T> {
    tokio::task::spawn_blocking(work)
}
#[cfg(target_os = "emscripten")]
pub(super) async fn off_thread<T>(work: impl FnOnce() -> T) -> Result<T, tokio::task::JoinError> {
    Ok(work())
}
