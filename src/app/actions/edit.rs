//! Selection, registers and the clipboard, and row and cell edits.

use super::*;
use crate::action::SelOp;

impl App {
    /// `z^` `g^` `gz^` (S-43 A): rename each `(old, new)`, one undo step;
    /// a rename that fails stops there (the ones before it stay).
    pub(super) fn rename_columns(&mut self, names: Vec<(String, String)>) {
        if names.is_empty() {
            self.fail("no column renamed".into());
            return;
        }
        let s = self.sheets.active_mut();
        let before = s.snapshot();
        let mut done = 0;
        let mut err = None;
        for (old, new) in &names {
            match s.rename_col(old, new) {
                Ok(()) => done += 1,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        if done > 0 {
            s.push_undo(before);
            self.spawn_materialize();
        }
        self.report(match err {
            Some(e) => Err(e),
            None => Ok(format!("renamed {done} column{}", if done == 1 { "" } else { "s" })),
        });
    }

    /// Row id under the cursor; None on an empty view.
    pub(in crate::app) fn rid_at_cursor(&self) -> Option<u64> {
        let s = self.sheets.active();
        s.window_rids().get(s.view.row_cursor).copied()
    }

    pub(super) fn toggle_select_current(&mut self) {
        let Some(rid) = self.rid_at_cursor() else {
            return;
        };
        let selected = &mut self.sheets.active_mut().view.selected;
        let selected = std::sync::Arc::make_mut(selected);
        if !selected.remove(&rid) {
            selected.insert(rid);
        }
    }

    pub(super) fn set_select_current(&mut self, select: bool) {
        let Some(rid) = self.rid_at_cursor() else {
            return;
        };
        let selected = &mut self.sheets.active_mut().view.selected;
        let selected = std::sync::Arc::make_mut(selected);
        if select {
            selected.insert(rid);
        } else {
            selected.remove(&rid);
        }
    }

    /// Select every row of the view (not just the loaded window).
    pub(super) fn select_all(&mut self) {
        let sheet = self.sheets.active().clone();
        // ponytail: one set entry per row; swap BTreeSet for a bitmap if
        // multi-million-row selections eat too much memory.
        self.spawn_job("select all", move || {
            let rids = sheet.view_rids().map_err(|e| e.to_string())?;
            let note = format!("selected {} rows", rids.len());
            Ok(JobDone::Select { rids, note, select: true, read_at: sheet.count_gen() })
        });
    }

    /// Select (or unselect) view rows whose current-column text, or (`all`)
    /// any visible column's, matches `pat` (whole view).
    pub(super) fn select_by_regex(&mut self, pat: &str, unselect: bool, all: bool) {
        if let Err(e) = regex::Regex::new(pat) {
            self.fail(format!("bad regex: {e}"));
            return;
        }
        let columns = match all {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        };
        if columns.is_empty() {
            return;
        }
        let sheet = self.sheets.active().clone();
        let pat = pat.to_string();
        self.spawn_job("select", move || {
            let rids = sheet.rids_matching_any(&columns, &pat).map_err(|e| e.to_string())?;
            let n = rids.len();
            let verb = if unselect { "unselected" } else { "selected" };
            let note = format!("{verb} {n} rows matching /{pat}");
            Ok(JobDone::Select { rids, note, select: !unselect, read_at: sheet.count_gen() })
        });
    }

    /// `zs` / `zu` on a describe sheet (VisiData select-cell / unselect-cell,
    /// S-41 F): select the rows of `parent` the cursor stat describes.
    pub(super) fn select_described(&mut self, parent: SheetId, select: bool) {
        let Some((p, column, stat)) = self.described(parent) else { return };
        self.spawn_job("select", move || {
            let rids = p.described_rids(&column, &stat)?;
            let op = if select { SelOp::Select } else { SelOp::Unselect };
            Ok(JobDone::SelectIn { sheet: p.id, op, rids })
        });
    }

    /// `z<CR>` on a describe sheet (VisiData dive-cell, S-101): the rows
    /// [`Self::select_described`] selects, as a sheet.
    pub(super) fn open_described(&mut self, parent: SheetId) {
        let Some((p, column, stat)) = self.described(parent) else { return };
        let id = self.sheets.alloc_id();
        self.spawn_job("dive", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::described_from(&p, id, &column, &stat)?)))
        });
    }

    /// The described sheet, and the column and statistic of the cursor cell.
    /// `None` after a refusal: the cell is empty, or the sheet is closed.
    fn described(&mut self, parent: SheetId) -> Option<(Sheet, String, String)> {
        let s = self.sheets.active();
        let stat = self.current_column_name().unwrap_or_default();
        let column = s.cursor_value("column").map(|v| crate::sheet::any_text(&v));
        let stat_value = s.cursor_value(&stat);
        let column = column?;
        if stat_value.as_ref().is_none_or(|v| v.is_null()) && stat != "distinct" {
            self.fail(format!("no {stat} for {column}"));
            return None;
        }
        let Some(p) = self.sheets.iter().find(|p| p.id == parent).cloned() else {
            self.fail("the described sheet is gone".into());
            return None;
        };
        Some((p, column, stat))
    }

    /// `:select` / `:unselect` / `z|` / `z\`: rows where a SQL predicate holds.
    pub(super) fn select_by_expr(&mut self, expr: String, unselect: bool) {
        let sheet = self.sheets.active().clone();
        self.spawn_job("select", move || {
            let rids = sheet.rids_where(&expr)?;
            let n = rids.len();
            let verb = if unselect { "unselected" } else { "selected" };
            let note = format!("{verb} {n} rows where {expr}");
            Ok(JobDone::Select { rids, note, select: !unselect, read_at: sheet.count_gen() })
        });
    }

    /// `y` `gy` `zy` `gzy`: the cursor row or the selected rows, every column
    /// or (`cells`) only the cursor column, into the register.
    /// `yank`: a copy, else a cut (registers `0` vs `1`–`9`). Register `+`
    /// (`"+y`) is the system clipboard.
    pub(super) fn copy(&mut self, selected: bool, cells: bool, yank: bool) -> bool {
        match self.register_prefix.take() {
            Some('+') => {
                self.spawn_copy(selected, cells, Some(self.clipboard.clone()), (None, yank))
            }
            to => self.spawn_copy(selected, cells, None, (to.filter(|c| *c != '"'), yank)),
        }
    }

    /// A copy landed: the unnamed register, `0` (yank) or the `1`–`9` ring
    /// (cut), and the named one `"x` asked for.
    pub(in crate::app) fn store_register(&mut self, r: Register, (to, yank): (Option<char>, bool)) {
        let regs = &mut self.registers;
        if yank {
            regs.insert('0', r.clone());
        } else {
            for d in (b'1'..b'9').rev() {
                if let Some(old) = regs.remove(&(d as char)) {
                    regs.insert((d + 1) as char, old);
                }
            }
            regs.insert('1', r.clone());
        }
        if let Some(c) = to {
            regs.insert(c, r.clone());
        }
        self.register = Some(r);
    }

    /// `Y` …: visible columns as TSV (rows) or one value per line (cells).
    pub(super) fn syscopy(&mut self, selected: bool, cells: bool) {
        self.spawn_copy(selected, cells, Some(self.clipboard.clone()), (None, true));
    }

    /// `:syscopy-colname` (S-101): the cursor column's name to the system clipboard.
    pub(super) fn syscopy_colname(&mut self) -> ControlFlow<()> {
        let Some(name) = self.current_column_name() else {
            return Break(());
        };
        let clip = self.clipboard.clone();
        self.spawn_job("copy", move || {
            let osc52 = clip.send(&name).map_err(|e| format!("clipboard: {e}"))?;
            Ok(JobDone::SysCopy { note: format!("copied {name} to clipboard"), osc52 })
        });
        Continue(())
    }

    /// Register copy, or with `clip` the same rows as text to the system clipboard.
    pub(super) fn spawn_copy(
        &mut self,
        selected: bool,
        cells: bool,
        clip: Option<crate::clipboard::Clipboard>,
        to: (Option<char>, bool),
    ) -> bool {
        use crate::sheet::MAX_CELLS; // the register holds the copy in memory
        let s = self.sheets.active();
        let Ok(schema) = s.view_plan().collect_schema() else {
            return false;
        };
        let rows = if selected { s.view.selected.len() } else { 1 };
        if rows == 0 {
            self.fail("no rows selected".into());
            return false;
        }
        let width = if cells { 1 } else { schema.len() };
        if rows * width > MAX_CELLS {
            self.fail(format!(
                "copy: {} cells is over the {} limit",
                grouped((rows * width) as u64),
                grouped(MAX_CELLS as u64)
            ));
            return false;
        }
        let column = match self.current_column_name() {
            Some(c) => c,
            None if cells => return false,
            None => String::new(),
        };
        let pos = (!selected).then(|| s.view.window_offset + s.view.row_cursor as u64);
        let sheet = s.clone();
        let visible: Vec<PlSmallStr> = schema.iter_names().cloned().collect();
        self.spawn_job("copy", move || {
            let mut df = sheet.copy_rows(pos, clip.is_none()).map_err(|e| e.to_string())?;
            if let Some(clip) = clip {
                let (text, n, what) = if cells {
                    let c = df.column(&column).map_err(|e| e.to_string())?;
                    (crate::clipboard::lines(c), c.len(), "cell")
                } else {
                    let df = df.select(visible).map_err(|e| e.to_string())?;
                    (crate::clipboard::tsv(&df), df.height(), "row")
                };
                if n == 0 {
                    return Ok(JobDone::Toast("nothing to copy".into()));
                }
                let osc52 = clip.send(&text).map_err(|e| format!("clipboard: {e}"))?;
                let s = if n == 1 { "" } else { "s" };
                let note = format!("copied {} {what}{s} to clipboard", grouped(n as u64));
                return Ok(JobDone::SysCopy { note, osc52 });
            }
            let kind = if cells {
                df = df.select([column.as_str()]).map_err(|e| e.to_string())?;
                RegisterKind::Cells
            } else {
                RegisterKind::Rows
            };
            Ok(JobDone::Copy(Box::new(Register { kind, df }), to))
        });
        true
    }

    /// `zp` / `gzp`: the copied cells (`zy` `gzy`) into the current column.
    /// `zP` `gzP`: read the clipboard in the background, or take the last
    /// terminal paste when there's no paste command (SSH).
    pub(super) fn syspaste(&mut self, selected: bool) {
        if let Some(argv) = self.paste_cmd.clone() {
            self.spawn_job("paste", move || {
                let text = crate::clipboard::read(&argv)?;
                Ok(JobDone::SysPaste { text, selected })
            });
        } else if let Some(text) = self.pasted.clone() {
            self.paste_text(&text, selected);
        } else {
            self.fail("nothing pasted: paste with the terminal first".into());
        }
    }

    /// Lines of `text` into the active sheet: from the cursor row down, or
    /// into the selected rows; fields from the cursor column rightwards.
    pub(in crate::app) fn paste_text(&mut self, text: &str, selected: bool) {
        let lines = crate::clipboard::fields(text);
        if lines.is_empty() {
            self.fail("nothing to paste from the clipboard".into());
            return;
        }
        let s = self.sheets.active();
        let cols: Vec<String> = self.visible_cols().into_iter().skip(s.view.col_cursor).collect();
        let rids = if selected {
            match s.selected_in_view_order() {
                Ok(r) if r.is_empty() => {
                    self.fail("no rows selected".into());
                    return;
                }
                Ok(r) => r,
                Err(e) => {
                    self.fail(format!("paste: {e}"));
                    return;
                }
            }
        } else {
            let at = s.view.window_offset + s.view.row_cursor as u64;
            s.view_rids_at(at, lines.len()).unwrap_or_default()
        };
        match self.sheets.active_mut().paste_region(&cols, rids, &lines) {
            Ok(n) => {
                let s = if n == 1 { "" } else { "s" };
                self.toast = Some(format!("pasted {} cell{s}", grouped(n as u64)));
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("paste: {e}")),
        }
    }

    pub(super) fn paste_cells(&mut self, selected: bool) {
        let Some(column) = self.current_column_name() else {
            return;
        };
        let values = match &self.register {
            Some(Register { kind: RegisterKind::Cells, df }) if df.height() > 0 => {
                df.columns()[0].clone()
            }
            Some(Register { kind: RegisterKind::Rows, .. }) => {
                self.fail("zp pastes cells: copy with zy or gzy".into());
                return;
            }
            _ => {
                self.fail("nothing copied".into());
                return;
            }
        };
        let done = if selected {
            if self.sheets.active().view.selected.is_empty() {
                self.fail("paste: no rows selected".into());
                return;
            }
            self.scan_edit(
                "paste",
                |s| s.selected_in_view_order().map_err(|e| e.to_string()),
                move |app, rids| {
                    let s = app.sheets.active_mut();
                    let done = s
                        .paste_cells_with(&column, &values, rids)
                        .map(|n| format!("pasted into {column} on {} rows", grouped(n as u64)));
                    app.edit_done(done, "paste: ");
                },
            );
            return;
        } else {
            let Some(rid) = self.rid_at_cursor() else {
                return;
            };
            let text = match values.get(0) {
                Ok(v) if !v.is_null() => crate::sheet::any_text(&v),
                _ => String::new(),
            };
            self.sheets.active_mut().edit_cell(&column, rid, &text).map(|()| String::new())
        };
        self.edit_done(done, "paste: ");
    }

    /// `zx` / `gzx` (`copy`): copy the cell(s) to the register, then null
    /// them; `zd` / `gzd`: just null them.
    pub(super) fn clear_cells(&mut self, selected: bool, copy: bool) {
        let s = self.sheets.active();
        if let Err(e) = s.editable() {
            self.fail(e);
            return;
        }
        let Some(column) = self.current_column_name() else {
            return;
        };
        if selected && s.view.selected.is_empty() {
            self.fail("no rows selected".into());
            return;
        }
        let rid = self.rid_at_cursor();
        // The copy job clones the sheet now, before the edit below; a refused
        // copy (toast says why) cuts nothing.
        if copy && !self.copy(selected, true, false) {
            return;
        }
        let s = self.sheets.active_mut();
        let done = if selected {
            s.set_col(&column, "").map(drop)
        } else {
            let Some(rid) = rid else { return };
            s.edit_cell(&column, rid, "")
        };
        match done {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(e),
        }
    }

    /// `d` `gd` `x` `gx`: the cursor row stays put, so the next row moves up
    /// under it. `cut` copies the rows first; a refused copy deletes nothing.
    pub(super) fn delete_rows(&mut self, selected: bool, cut: bool) {
        let s = self.sheets.active();
        if let Err(e) = s.editable() {
            self.fail(e);
            return;
        }
        let rids: Vec<u64> = if selected {
            s.view.selected.iter().collect()
        } else {
            self.rid_at_cursor().into_iter().collect()
        };
        if rids.is_empty() {
            self.fail(if selected { "no rows selected" } else { "no rows" }.into());
            return;
        }
        // The copy job clones the sheet now, before the delete.
        if cut && !self.copy(selected, false, false) {
            return;
        }
        match self.sheets.active_mut().delete_rows(rids) {
            Ok(n) => {
                if !cut {
                    let s = if n == 1 { "" } else { "s" };
                    self.toast = Some(format!("deleted {} row{s}", grouped(n as u64)));
                }
                self.spawn_materialize();
            }
            Err(e) => self.fail(e),
        }
    }

    /// `a` `ga` `p` `P`: rows after (or before) the cursor row; the cursor
    /// moves to the first new row.
    pub(super) fn add_rows(&mut self, n: usize, values: Option<DataFrame>, after: bool) {
        let anchor = self.rid_at_cursor();
        let s = self.sheets.active_mut();
        let ids = match s.add_rows(anchor, after, values.as_ref(), n) {
            Ok(ids) => ids,
            Err(e) => {
                self.fail(e);
                return;
            }
        };
        let k = ids.len();
        if values.is_some() {
            let s = if k == 1 { "" } else { "s" };
            self.toast = Some(format!("pasted {} row{s}", grouped(k as u64)));
        }
        self.spawn_materialize();
        let first = ids[0];
        self.scan_edit(
            "cursor to new row",
            move |s| s.view_index_of(first).map_err(|e| e.to_string()),
            |app, at| {
                if let Some(at) = at {
                    let s = app.sheets.active_mut();
                    let half = s.view.window_rows as u64 / 2;
                    s.view.window_offset = at.saturating_sub(half);
                    s.view.row_cursor = (at - s.view.window_offset) as usize;
                    app.spawn_materialize();
                }
            },
        );
    }

    pub(super) fn open_dup_selected(&mut self) {
        if self.sheets.active().view.selected.is_empty() {
            self.fail("dup: no rows selected".into());
            return;
        }
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        self.spawn_job("dup", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::dup_selected_from(&parent, id)?)))
        });
    }

    /// An edit's result: its note (if any) as the toast and a fresh window,
    /// or the error after `prefix`.
    pub(in crate::app) fn edit_done(&mut self, done: Result<String, String>, prefix: &str) {
        match done {
            Ok(note) => {
                if !note.is_empty() {
                    self.toast = Some(note);
                }
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("{prefix}{e}")),
        }
    }

    /// `:s`: the current column of the selected rows; none selected: of the
    /// view's rows (every row when nothing filters it).
    pub(super) fn substitute(&mut self, pattern: &str, replacement: &str, all: bool) {
        let Some(c) = self.current_column_name() else {
            return;
        };
        let s = self.sheets.active();
        let (rids, rows) = if !s.view.selected.is_empty() {
            let r: std::sync::Arc<[u64]> = s.view.selected.iter().collect();
            let n = format!("{} selected rows", r.len());
            (Some(r), n)
        } else if s.view.filter.is_some() || s.view.filter_expr.is_some() {
            let (p, r) = (pattern.to_string(), replacement.to_string());
            self.scan_edit(
                "s",
                |s| s.view_rids().map_err(|e| e.to_string()),
                move |app, rids| {
                    let n = format!("{} rows in view", rids.len());
                    app.replace_on(&c, &p, &r, all, Some(rids.into()), n);
                },
            );
            return;
        } else {
            (None, "every row".into())
        };
        self.replace_on(&c, pattern, replacement, all, rids, rows);
    }

    /// `:s` on `rids` (`None`: every row); `rows` names them in the toast.
    pub(super) fn replace_on(
        &mut self,
        c: &str,
        pattern: &str,
        replacement: &str,
        all: bool,
        rids: Option<std::sync::Arc<[u64]>>,
        rows: String,
    ) {
        let s = self.sheets.active_mut();
        match s.replace(c, pattern, replacement, all, rids, true) {
            Ok(()) => {
                self.toast = Some(format!("replaced /{pattern}/ in {c} on {rows}"));
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("s: {e}")),
        }
    }

    /// `*`: a new `<col>_re` column, replaced; `g*` / `gz*`: in place on the
    /// selected rows, of the current / every visible text column. One undo step.
    pub(super) fn subst_prompted(
        &mut self,
        pattern: &str,
        replacement: &str,
        mode: crate::action::SubstMode,
    ) {
        use crate::action::SubstMode;
        if let Err(e) = regex::Regex::new(pattern) {
            self.fail(format!("bad regex: {e}"));
            return;
        }
        let Some(c) = self.current_column_name() else {
            return;
        };
        let s = self.sheets.active_mut();
        let selected: std::sync::Arc<[u64]> = s.view.selected.iter().collect();
        let done = match mode {
            SubstMode::NewColumn => {
                let name = format!("{c}_re");
                let q = crate::duckdb::ident(&c);
                s.derive(&name, &format!("CAST({q} AS VARCHAR)"))
                    .and_then(|()| s.replace(&name, pattern, replacement, true, None, false))
                    .map(|()| format!("added {name}"))
            }
            _ if selected.is_empty() => Err("no rows selected".into()),
            SubstMode::Selected => s
                .replace(&c, pattern, replacement, true, Some(selected.clone()), true)
                .map(|()| format!("replaced in {c} on {} rows", selected.len())),
            SubstMode::SelectedAll => {
                // text in the data (a `~` view cast isn't), and visible
                let visible = s.view_plan().collect_schema().ok();
                let text: Vec<String> = s
                    .plan
                    .clone()
                    .collect_schema()
                    .map(|sc| {
                        sc.iter()
                            .filter(|(n, t)| {
                                **t == DataType::String
                                    && visible.as_ref().is_some_and(|v| v.contains(n))
                            })
                            .map(|(n, _)| n.to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let before = s.snapshot();
                let mut r = Ok(());
                for col in &text {
                    r = r.and_then(|()| {
                        s.replace(col, pattern, replacement, true, Some(selected.clone()), false)
                    });
                }
                match r {
                    Ok(()) => s.push_undo(before),
                    // all columns or none
                    Err(_) => s.restore(before),
                }
                r.map(|()| format!("replaced in {} columns on {} rows", text.len(), selected.len()))
            }
        };
        if done.is_ok() && matches!(mode, SubstMode::NewColumn) {
            self.place_new_column(&format!("{c}_re"), Some(&c));
        }
        match done {
            Ok(msg) => {
                self.toast = Some(msg);
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("subst: {e}")),
        }
    }

    /// New column `name` right after column `at` (VisiData
    /// `addColumnAtCursor`), with the cursor on it.
    pub(in crate::app) fn place_new_column(&mut self, name: &str, at: Option<&str>) {
        if let Err(e) = self.sheets.active_mut().place_col(name, at) {
            self.fail(e);
        }
        self.goto_column(name);
    }
}

impl App {
    pub(super) fn start_note_input(&mut self) -> ControlFlow<()> {
        if self.notes_mut().is_none() {
            self.fail("notes: only on sheets read from a file".into());
            return Break(());
        }
        let old = self.cursor_note().map(|n| n.text.clone());
        self.start_input(Prompt::Note);
        if let (Some((_, line)), Some(old)) = (self.input.as_mut(), old) {
            line.set(&old);
        }
        Continue(())
    }

    pub(super) fn set_note(&mut self, text: String) -> ControlFlow<()> {
        let Some((row, column)) = self.note_cell() else {
            self.fail("note: no cell here".into());
            return Break(());
        };
        let Some((path, notes)) = self.notes_mut() else {
            self.fail("notes: only on sheets read from a file".into());
            return Break(());
        };
        let r = match notes.set(&path, row, &column, text.trim()) {
            Err(e) => Err(format!("note: {e}")),
            Ok(()) if text.trim().is_empty() => Ok("note deleted".into()),
            Ok(()) => Ok("note saved".into()),
        };
        self.report(r);
        Continue(())
    }

    pub(super) fn notes(&mut self) -> ControlFlow<()> {
        let Some((_, notes)) = self.notes_mut() else {
            self.fail("notes: only on sheets read from a file".into());
            return Break(());
        };
        let notes = notes.clone();
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("notes", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::notes_from(&parent, id, &notes)?)))
        });
        Continue(())
    }

    pub(super) fn copy_stats(&mut self) -> ControlFlow<()> {
        let Some(stats) = self.current_sel_stats() else {
            self.fail("stats: select rows first (and wait for the stats)".into());
            return Break(());
        };
        let (h, v): (Vec<&str>, Vec<&str>) = stats.iter().map(|(k, v)| (*k, v.as_str())).unzip();
        let text = format!("{}\n{}\n", h.join("\t"), v.join("\t"));
        let clip = self.clipboard.clone();
        self.spawn_job("copy", move || {
            let osc52 = clip.send(&text).map_err(|e| format!("clipboard: {e}"))?;
            Ok(JobDone::SysCopy { note: "copied the stats to clipboard".into(), osc52 })
        });
        Continue(())
    }

    pub(super) fn paste_rows(&mut self, action: Action) -> ControlFlow<()> {
        let rows = match &self.register {
            Some(Register { kind: RegisterKind::Rows, df }) => df.clone(),
            Some(_) => {
                self.fail("p pastes rows: copy with y or gy".into());
                return Break(());
            }
            None => {
                self.fail("nothing copied".into());
                return Break(());
            }
        };
        self.add_rows(0, Some(rows), action == Action::PasteAfter);
        Continue(())
    }

    pub(super) fn start_edit_input(&mut self) -> ControlFlow<()> {
        let text = self.cell_to_edit()?;
        self.start_input(Prompt::Edit);
        if let Some((_, line)) = self.input.as_mut() {
            line.set(&text);
        }
        Continue(())
    }

    /// The cursor cell's text for `e` and `Ctrl+O` (a null: empty); `Break`
    /// on a sheet that can't be edited (said) or an empty view.
    fn cell_to_edit(&mut self) -> ControlFlow<(), String> {
        let s = self.sheets.active();
        if let Err(e) = s.editable() {
            self.fail(e);
            return Break(());
        }
        let text = self.current_column_name().and_then(|c| s.cursor_value(&c));
        match text {
            Some(v) if v.is_null() => Continue(String::new()),
            Some(v) => Continue(crate::sheet::any_text(&v)),
            None => Break(()), // empty view
        }
    }

    /// `Ctrl+O` (VisiData sysedit-cell, S-78 §1): the cursor cell's text in
    /// a temporary file, for the run loop to open in `$EDITOR`.
    pub(super) fn sysedit_cell(&mut self) -> ControlFlow<()> {
        let text = self.cell_to_edit()?;
        let file = tempfile::Builder::new()
            .prefix("vdrs-cell-")
            .suffix(".txt")
            .tempfile()
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()).map(|()| f));
        match file {
            Ok(f) => self.sysedit = Some(SysEdit { file: f.into_temp_path(), text }),
            Err(e) => self.fail(format!("sysedit-cell: {e}")),
        }
        Continue(())
    }

    /// After `$EDITOR` closes: the file's text, trailing newlines trimmed (as
    /// VisiData), edits the cursor cell when it differs from the cell's.
    pub(crate) fn sysedit_done(&mut self, edit: SysEdit) {
        match std::fs::read_to_string(&edit.file) {
            Ok(t) if t.trim_end_matches(['\n', '\r']) == edit.text => {}
            Ok(t) => {
                let value = t.trim_end_matches(['\n', '\r']).to_string();
                self.dispatch_sequence(vec![Action::EditCell { value }]);
            }
            Err(e) => self.fail(format!("sysedit-cell: {e}")),
        }
    }

    /// `g Ctrl+O` (VisiData sysedit-selected, S-101): ask for the format.
    pub(super) fn start_sysedit_rows(&mut self) {
        if let Err(e) = self.rows_to_edit() {
            return self.fail(e);
        }
        let set = self.save_opts().filetype;
        let known = crate::sheet::EDIT_FORMATS.contains(&set.as_str());
        self.start_input(Prompt::Ex);
        if let Some((_, line)) = &mut self.input {
            line.set(&format!("sysedit-selected {}", if known { &set } else { "tsv" }));
        }
    }

    /// Whether `:sysedit-selected` has rows it can edit.
    fn rows_to_edit(&self) -> Result<(), String> {
        let s = self.sheets.active();
        s.editable()?;
        match s.view.selected.is_empty() {
            true => Err("no rows selected".into()),
            false => Ok(()),
        }
    }

    /// `:sysedit-selected <format>`: the selected rows in a temporary file,
    /// for the run loop to open in `$EDITOR`.
    pub(super) fn sysedit_rows(&mut self, format: String) {
        if let Err(e) = self.rows_to_edit() {
            return self.fail(e);
        }
        let opts = self.save_opts();
        self.scan_edit(
            "sysedit-selected",
            move |s| s.rows_file(&format, &opts),
            |app, file| {
                let s = app.sheets.active();
                app.sysedit_rows = Some(SysEditRows { file, sheet: s.id, stamp: s.scan_stamp() });
            },
        );
    }

    /// After `$EDITOR` closes: set the cells that changed in the file.
    pub(crate) fn sysedit_rows_done(&mut self, edit: SysEditRows) {
        let s = self.sheets.active_mut();
        let done = match s.id == edit.sheet && s.scan_stamp() == edit.stamp {
            true => s.apply_rows_file(&edit.file),
            false => Err("the sheet changed before the editor opened; not applied".into()),
        };
        let done = done.map(|n| match n {
            0 => "no cells changed".into(),
            1 => "1 cell changed".into(),
            n => format!("{n} cells changed"),
        });
        self.edit_done(done, "sysedit-selected: ");
    }

    pub(super) fn validate(&mut self, column: String, pred: Option<String>) -> ControlFlow<()> {
        let warn = self.option_value("validation") == "warn";
        let s = self.sheets.active_mut();
        s.state.validation_warn = warn;
        self.toast = Some(match s.set_validation(&column, pred.as_deref()) {
            Ok(note) => note,
            Err(e) => {
                self.fail(format!("validate: {e}"));
                return Break(());
            }
        });
        Continue(())
    }

    pub(super) fn edit_cell(&mut self, value: String) -> ControlFlow<()> {
        let (Some(column), Some(rid)) = (self.current_column_name(), self.rid_at_cursor()) else {
            return Break(());
        };
        match self.sheets.active_mut().edit_cell(&column, rid, &value) {
            Ok(()) => {
                // a join's edit goes to its source rows too (S-45 B)
                for (id, r, c) in self.sheets.active().source_cells(rid, &column) {
                    let Some(s) = self.sheets.find_by_id_mut(id) else {
                        continue;
                    };
                    if let Err(e) = s.edit_cell(&c, r, &value) {
                        let msg = format!("{}: {e}", s.name);
                        self.fail(msg);
                    }
                }
                self.spawn_materialize();
            }
            Err(e) => self.fail(e),
        }
        Continue(())
    }
}
