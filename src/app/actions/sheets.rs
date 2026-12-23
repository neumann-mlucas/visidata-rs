//! Commands that open derived sheets or move between sheet states.

use super::*;
use crate::app::input::lua_pivot;

/// The ids of the sheets selected on `list`, a sheets list.
fn selected_ids(list: &Sheet) -> Vec<SheetId> {
    let ids = list.selected_rows(&["id"]).ok().and_then(|df| {
        let ids = df.column("id").ok()?.i64().ok()?.clone();
        Some(ids.into_no_null_iter().map(|i| i as SheetId).collect())
    });
    ids.unwrap_or_default()
}

impl App {
    /// `q`; `Q` (`free`): the sheet is not kept for `gU` and `gS`.
    pub(super) fn ask_pop_sheet(&mut self, free: bool) {
        match self.closing_question() {
            None => self.pop_sheet(free),
            Some(q) => self.ask(Confirm::Pop { free }, q),
        }
    }

    /// What to ask before the active sheet closes. `None`: nothing to lose.
    fn closing_question(&self) -> Option<String> {
        let s = self.sheets.active();
        let pending = match s.origin {
            Origin::Macros => self.macro_edits.len(),
            _ => 0,
        };
        match s.unsaved_edits() + pending {
            0 => s.state.on_stack.guarded.then(|| format!("close guarded sheet {}?", s.name)),
            n => Some(format!("discard {} to {}?", edits(n), s.name)),
        }
    }

    /// `<A-1>` …: the sheet with number `n` ([`crate::sheet::Sheets::numbered`]).
    pub(super) fn jump_sheet(&mut self, n: usize) {
        match self.sheets.numbered(n) {
            Some(id) => self.jump_to_sheet(id),
            None => self.fail(format!("no sheet {n}")),
        }
    }

    /// `:jump-sheet`: by the sheet's name, or its short one (`data` of
    /// `dir/data.csv`), as VisiData names it.
    pub(super) fn jump_sheet_named(&mut self, name: &str) {
        match self.sheet_named(name) {
            Some(id) => self.jump_to_sheet(id),
            None => self.fail(format!("jump-sheet: no sheet {name}")),
        }
    }

    pub(super) fn jump_first(&mut self) {
        let first = self.sheets.iter().next().map(|s| s.id);
        if let Some(id) = first {
            self.jump_to_sheet(id);
        }
    }

    /// Bring open sheet `id` to the top. A sheets list closes, as on `<CR>`.
    pub(in crate::app) fn jump_to_sheet(&mut self, id: SheetId) {
        let s = self.sheets.active();
        if s.id != id && matches!(s.origin, Origin::SheetSwitcher) {
            self.sheets.pop();
        }
        self.sheets.switch_to(id);
        self.spawn_materialize();
    }

    /// `g>` `g<`: [`Self::open_sibling`], after a question if this sheet has
    /// something to lose.
    pub(super) fn ask_open_sibling(&mut self, next: bool) {
        match self.closing_question() {
            None => self.open_sibling(next),
            Some(q) => self.ask(Confirm::Sibling { next }, q),
        }
    }

    /// Open the entry after (before) this sheet's on the list it came from,
    /// in the list's order now, in place of this sheet.
    pub(in crate::app) fn open_sibling(&mut self, next: bool) {
        let s = self.sheets.active();
        let (old, entry) = (s.id, s.state.on_stack.entry.clone());
        let Some((list, name)) = entry else {
            return self.fail("this sheet was not opened from a list of files or tables".into());
        };
        let Some(list) = self.sheets.find_any(list).cloned() else {
            return self.fail("the list this sheet was opened from is gone".into());
        };
        // a list is in memory, so its plan runs here
        let entries = match list.view_entries() {
            Ok(e) => e,
            Err(e) => return self.fail(e),
        };
        let Some(at) = entries.iter().position(|e| *e == name) else {
            return self.fail(format!("{name} is not in {}", list.name));
        };
        let to = if next { Some(at + 1) } else { at.checked_sub(1) };
        let Some((row, entry)) = to.and_then(|i| Some((i, entries.get(i)?))) else {
            let end = if next { "last" } else { "first" };
            return self.fail(format!("{name} is the {end} of {}", list.name));
        };
        if let Some(open) = self.entry_opener(&list, entry) {
            self.spawn_job("open", move || {
                Ok(JobDone::ReplaceSheet { old, row: row as u64, sheet: Box::new(open()?) })
            });
        }
    }

    /// [`Self::open_sibling`]'s sheet is read: it takes `old`'s place, and
    /// the list's cursor goes to its row.
    pub(in crate::app) fn replace_sheet(&mut self, old: SheetId, row: u64, sheet: Sheet) {
        let (new, list) = (sheet.id, sheet.state.on_stack.entry.as_ref().map(|(l, _)| *l));
        if !self.sheets.replace(old, sheet) {
            return; // closed, or replaced, while the file was read
        }
        if let Some(h) = self.materialize_handles.remove(&old) {
            h.abort();
        }
        self.window_loads.remove(&old);
        if let Some(sp) = self.split.as_mut().filter(|sp| sp.other == old) {
            sp.other = new;
        }
        if let Some(s) = list.and_then(|l| self.sheets.find_by_id_mut(l)) {
            let v = &mut s.view;
            let rows = u64::from(v.window_rows);
            if !(v.window_offset..v.window_offset + rows).contains(&row) {
                v.window_offset = row.saturating_sub(rows / 2);
                s.state.stale = true;
            }
            s.view.row_cursor = (row - s.view.window_offset) as usize;
        }
        self.spawn_materialize();
    }

    /// The read of `entry` of list sheet `list` ([`Sheet::entries`]), to run
    /// in a job. `None`: it can't open (said).
    pub(super) fn entry_opener(
        &mut self,
        list: &Sheet,
        entry: &str,
    ) -> Option<Box<dyn FnOnce() -> Result<Sheet, String> + Send>> {
        use crate::reader::SourceKind;
        let Origin::Parts { path, kind } = &list.origin else { return None };
        let (path, kind, part) = (path.clone(), *kind, entry.to_string());
        let open: Box<dyn FnOnce() -> Result<Sheet, String> + Send> =
            if !list.source.parts.is_empty() {
                let src = list.source.parts.iter().find(|(n, _)| n == entry)?.1.clone();
                let id = self.sheets.alloc_id();
                Box::new(move || Ok(Sheet::from_shared(id, src)))
            } else if kind == SourceKind::Dir {
                Box::new(self.opener(entry, None)?)
            } else if let Some(opened) = (kind == SourceKind::Zip)
                .then(|| crate::plugins::open_member(self.plugins.as_ref(), &path, entry))
                .flatten()
            {
                // a Lua loader that claims the member ran here, on the VM's thread
                let id = self.sheets.alloc_id();
                Box::new(move || match opened {
                    Ok(loaded) => Ok(Sheet::opened(id, loaded)),
                    Err(e) => Err(format!("{part}: {e}")),
                })
            } else {
                let id = self.sheets.alloc_id();
                // the list's own `header`: the one the file was opened with
                let read = list.source.read.clone();
                Box::new(move || {
                    let loaded = crate::reader::open_part_with(&path, kind, &part, &read)
                        .map_err(|e| format!("{part}: {e}"))?;
                    // An archive inside an archive is its own members list.
                    let nested = crate::reader::is_index(loaded.kind)
                        && loaded.path.as_deref() != Some(path.as_path());
                    Ok(match nested {
                        true => Sheet::opened(id, loaded),
                        false => Sheet::from_source(id, loaded),
                    })
                })
            };
        let from = (list.id, entry.to_string());
        Some(Box::new(move || {
            let mut sheet = open()?;
            sheet.state.on_stack.entry = Some(from);
            Ok(sheet)
        }))
    }

    pub(super) fn transpose(&mut self) {
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("transpose", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::transpose_from(&parent, id)?)))
        });
    }

    pub(super) fn open_cell(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active();
        let Some(v) = s.cursor_value(&column).map(|v| v.into_static()) else {
            return Break(());
        };
        // VisiData's `name[rowkey].column`
        let key = (s.window())
            .map_or(String::new(), |w| s.row_key(w, s.view.row_cursor, self.cursor_row()));
        let name = format!("{}[{key}].{column}", s.name);
        let id = self.sheets.alloc_id();
        self.push_or_toast(Sheet::open_cell(id, name, &v));
        Continue(())
    }

    pub(super) fn freq_keys(&mut self) -> ControlFlow<()> {
        // a hidden key is no key (VisiData `keyCols`)
        let v = &self.sheets.active().view;
        let keys: Vec<String> =
            (v.keys.iter()).filter(|k| !v.hidden.contains(*k)).cloned().collect();
        if keys.is_empty() {
            self.fail("there are no key columns to group by".into());
            return Break(());
        }
        let id = self.sheets.alloc_id();
        let freq = Sheet::freq_binned(self.sheets.active(), id, &keys, None);
        self.sheets.push(freq);
        self.spawn_materialize();
        Continue(())
    }

    pub(super) fn link(&mut self, on: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if on && s.state.lineage.is_none() {
            self.fail("link: not a derived sheet".into());
            return Break(());
        }
        s.state.linked = on;
        self.toast =
            Some(if on { "linked: refreshes when its parent changes" } else { "unlinked" }.into());
        Continue(())
    }

    pub(super) fn dedupe_rows(&mut self) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        self.spawn_job("dedupe", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::dedupe_from(&parent, id)?)))
        });
    }

    pub(super) fn random_rows(&mut self, n: usize) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        let seed = crate::fake::fresh_seed();
        self.spawn_job("random-rows", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::random_rows_from(&parent, id, n, seed)?)))
        });
    }

    pub(super) fn describe(&mut self) {
        let Some(aggs) = self.describe_aggrs() else { return };
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        self.spawn_job("describe", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::describe_with(&parent, id, &aggs)?)))
        });
    }

    /// Option `describe_aggrs` (S-76) as names, each an aggregator; `None`
    /// after a toast naming the one that isn't.
    pub(super) fn describe_aggrs(&mut self) -> Option<Vec<String>> {
        let v = self.option_value("describe_aggrs");
        let aggs: Vec<String> = v.split_whitespace().map(String::from).collect();
        let known = |a: &str| {
            crate::sheet::AGGREGATORS.contains(&a) || crate::sheet::columns::percentile(a).is_some()
        };
        match aggs.iter().find(|a| !known(a)) {
            Some(a) => {
                self.fail(format!("describe_aggrs: no aggregator {a}"));
                None
            }
            None => Some(aggs),
        }
    }

    pub(super) fn pivot_current(&mut self) -> ControlFlow<()> {
        let Some(on) = self.current_column_name() else {
            return Break(());
        };
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        let keys = parent.view.keys.clone();
        let aggs = crate::sheet::columns::freq_aggregators(&parent);
        self.spawn_job("pivot", move || {
            let child = Sheet::pivot_current_from(&parent, id, &keys, &on, &aggs)?;
            Ok(JobDone::PushSheet(Box::new(child)))
        });
        Continue(())
    }

    /// `:addcol-aggr` (VisiData addcol-aggr, S-101).
    pub(super) fn addcol_aggr(&mut self, agg: &str, column: Option<String>) {
        let at = self.current_column_name();
        let s = self.sheets.active();
        let from = s.state.lineage.clone().filter(|l| {
            matches!(
                l.how,
                crate::sheet::Derivation::Pivot { .. }
                    | crate::sheet::Derivation::PivotCount { .. }
            )
        });
        let Some(from) = from else {
            return self.fail("addcol-aggr: only on a pivot sheet (W)".into());
        };
        // an edit copied the pivot's rows into memory and dropped its steps;
        // the undo of that edit keeps the copy
        if s.has_rids() {
            return self.fail("addcol-aggr: not after an edit of the pivot".into());
        }
        let column = column.or_else(|| at.clone()).unwrap_or_default();
        let Some(source) = from.aggregated(&column) else {
            return self.fail(format!("addcol-aggr: {column} is not an aggregation column"));
        };
        let aggs = match from.parent.aggregator_names(&source, agg) {
            Ok(a) if !a.is_empty() => a,
            Ok(_) => return self.fail("addcol-aggr: which aggregator?".into()),
            Err(e) => return self.fail(format!("addcol-aggr: {e}")),
        };
        let s = s.clone();
        self.spawn_job("addcol-aggr", move || {
            let (new, names) = s.add_aggrs(&source, &aggs)?;
            Ok(JobDone::AddAggrs { from, new: Box::new(new), names, at })
        });
    }

    pub(super) fn time_walk(&mut self, n: i64) {
        if self.sheets.active_mut().time_walk(n) {
            let at = self.sheets.active().state.undo.current();
            self.toast = Some(format!("at state {at}"));
            self.spawn_materialize();
        } else {
            self.fail(format!("at the {} state", if n > 0 { "oldest" } else { "newest" }));
        }
    }

    pub(super) fn open_pivot(&mut self, index: &[String], on: &str, values: &str, agg: &str) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        let (index, on, values, agg) =
            (index.to_vec(), on.to_string(), values.to_string(), agg.to_string());
        let lua = self.plugins.as_ref().and_then(|p| p.aggregator(&agg));
        self.spawn_job("pivot", move || {
            let child = match &lua {
                Some(a) => {
                    let df = lua_pivot(a, &parent, &index, &on, &values)?;
                    let name =
                        format!("pivot({}×{on}→{agg}({values})): {}", index.join(","), parent.name);
                    let origin = Origin::Pivot { parent: parent.id };
                    Sheet::child(&parent, id, name, df.lazy(), origin)
                }
                None => Sheet::pivot_from(&parent, id, &index, &on, &values, &agg)?,
            };
            Ok(JobDone::PushSheet(Box::new(child)))
        });
    }

    pub(super) fn submit_row(&mut self) {
        match &self.sheets.active().origin {
            Origin::SheetSwitcher => self.switch_to_row_sheet(),
            Origin::UndoTree { parent } => {
                let parent = *parent;
                let s = self.sheets.active();
                let state = s.cursor_value("state").and_then(|v| v.try_extract::<u64>().ok());
                let Some(state) = state else { return };
                self.sheets.pop();
                if !self.sheets.switch_to(parent) {
                    self.fail("undotree: that sheet was closed".into());
                    return;
                }
                if self.sheets.active_mut().goto_state(state) {
                    self.toast = Some(format!("at state {state}"));
                    self.spawn_materialize();
                }
            }
            Origin::Freq { .. } => self.dive_freq(false, false),
            Origin::Cell => {
                let row = self.cursor_row();
                let id = self.sheets.alloc_id();
                self.push_or_toast(self.sheets.active().open_cell_row(id, row));
            }
            Origin::Hits { parent } => {
                let parent = *parent;
                let s = self.sheets.active();
                let row = s.cursor_value("row").and_then(|v| v.try_extract::<u64>().ok());
                let column = s.cursor_value("column");
                let cell = row.zip(column.as_ref().and_then(|v| v.get_str()).map(String::from));
                let Some((row, column)) = cell else { return };
                if !self.sheets.switch_to(parent) {
                    self.fail("hits: that sheet was closed".into());
                    return;
                }
                self.goto_column(&column);
                self.goto_row(row - 1);
                self.spawn_materialize();
            }
            Origin::Parts { kind: crate::reader::SourceKind::Dir, .. } => self.open_dir_rows(false),
            Origin::Parts { .. } => {
                let list = self.sheets.active().clone();
                let Some(entry) = list.cursor_entry() else { return };
                if let Some(open) = self.entry_opener(&list, &entry) {
                    self.spawn_job("open", move || Ok(JobDone::PushSheet(Box::new(open()?))));
                }
            }
            // VisiData open-row on a plain table: the row as `key`/`value` rows
            // (in a job: the row comes from the whole view plan)
            _ if self.sheets.active().window().is_some_and(|df| df.height() > 0) => {
                let (row, id) = (self.cursor_row(), self.sheets.alloc_id());
                let parent = self.sheets.active().clone();
                self.spawn_job("open-row", move || {
                    Ok(JobDone::PushSheet(Box::new(parent.open_cell_row(id, row)?)))
                });
            }
            _ => self.fail("<CR>: nothing to open here".into()),
        }
    }

    /// `gI` `g&`: every sheet on the stack, bottom first; on the sheets list,
    /// the selected ones on the stack (VisiData describe-selected, S-78 §2).
    /// `None`: none selected (said, as `cmd`).
    pub(in crate::app) fn picked_sheets(&mut self, cmd: &str) -> Option<Vec<Sheet>> {
        let s = self.sheets.active();
        if !matches!(s.origin, Origin::SheetSwitcher) {
            return Some(self.sheets.iter().cloned().collect());
        }
        let ids = selected_ids(s);
        let picked: Vec<Sheet> =
            (self.sheets.iter()).filter(|s| ids.contains(&s.id)).cloned().collect();
        if picked.is_empty() {
            self.fail(format!("{cmd}: select sheets on the stack first (s)"));
            return None;
        }
        Some(picked)
    }

    /// [`Self::picked_sheets`], for a command of the sheets list only.
    pub(super) fn listed_sheets(&mut self, cmd: &str) -> Option<Vec<Sheet>> {
        if !matches!(self.sheets.active().origin, Origin::SheetSwitcher) {
            self.fail(format!("{cmd}: only on the sheets list (S)"));
            return None;
        }
        self.picked_sheets(cmd)
    }

    /// `gz<C-c>` / `z<C-c>` on the sheets list: drop the jobs of the selected
    /// sheets, or of the cursor row's (VisiData cancel-rows, cancel-row).
    pub(super) fn cancel_rows(&mut self, selected: bool) {
        let ids: Vec<SheetId> = if selected {
            match self.listed_sheets("cancel-rows") {
                Some(s) => s.iter().map(|s| s.id).collect(),
                None => return,
            }
        } else if matches!(self.sheets.active().origin, Origin::SheetSwitcher) {
            let id = self.sheets.active().cursor_value("id");
            id.and_then(|v| v.extract::<i64>()).map(|i| i as SheetId).into_iter().collect()
        } else {
            return self.fail("cancel-row: only on the sheets list (S)".into());
        };
        self.cancel_jobs_of(|id| ids.contains(&id));
    }

    /// Sheet list: pull the row's `id` and raise that sheet.
    pub(super) fn switch_to_row_sheet(&mut self) {
        let s = self.sheets.active();
        let Some(df) = s.window() else { return };
        let ri = s.view.row_cursor;
        let Ok(av) = df.column("id").and_then(|c| c.get(ri)) else {
            return;
        };
        let id = match av.try_extract::<i64>() {
            Ok(x) => x as u32,
            Err(_) => return,
        };
        // pop the switcher, then raise the chosen sheet, or open a quit one again
        self.sheets.pop();
        if self.sheets.reopen(id) {
            self.spawn_materialize();
        } else if !self.sheets.switch_to(id) {
            self.fail(format!("no sheet with id {id}"));
        }
    }

    /// Freq sheet: select the parent's first row (view order) of each bin.
    pub(super) fn select_first(&mut self) {
        let s = self.sheets.active();
        let Origin::Freq { parent, columns } = s.origin.clone() else {
            return self.fail("select-first: only on a frequency sheet".into());
        };
        let l = s.state.lineage.as_deref();
        let keys: Vec<_> = (columns.iter())
            .map(|c| (c.clone(), l.map_or(crate::sheet::DiveKey::Value, |l| l.parent.dive_key(c))))
            .collect();
        let bins =
            s.view_plan().select(columns.iter().map(|c| col(c.as_str())).collect::<Vec<_>>());
        let Some(parent) = self.sheets.find_any(parent).cloned() else {
            return self.fail("select-first: parent sheet was closed".into());
        };
        self.spawn_job("select", move || {
            let wanted = bins.collect().map_err(|e| e.to_string())?;
            let rids = Sheet::first_rows_with_keys(&parent, &keys, wanted)?;
            Ok(JobDone::SelectIn { sheet: parent.id, op: crate::action::SelOp::Select, rids })
        });
    }

    /// `gF` sheet: the parent's rows whose key values are the cursor row's
    /// (`<CR>`) or any selected row's (`g<CR>`); `except`: the other rows.
    pub(super) fn dive_freq_keys(&mut self, selected: bool, except: bool) {
        let s = self.sheets.active();
        let Origin::Freq { parent, columns } = s.origin.clone() else {
            return;
        };
        // compared as the freq sheet grouped them (the parent's formats then)
        let keys: Vec<_> = (columns.iter())
            .map(|c| {
                let l = s.state.lineage.as_deref();
                (c.clone(), l.map_or(crate::sheet::DiveKey::Value, |l| l.parent.dive_key(c)))
            })
            .collect();
        let rids: Vec<u64> = match selected {
            true => s.view.selected.iter().collect(),
            false => self.rid_at_cursor().into_iter().collect(),
        };
        if rids.is_empty() {
            self.fail("no rows selected".into());
            return;
        }
        let plan = s.plan.clone();
        let Some(parent) = self.sheets.find_any(parent).cloned() else {
            self.fail("dive: parent sheet was closed".into());
            return;
        };
        let id = self.sheets.alloc_id();
        self.spawn_job("dive", move || {
            // row ids are positions in the freq sheet's plan
            use crate::sheet::{ROW_ID, rid_in};
            let wanted = (plan.with_row_index(ROW_ID, None))
                .filter(rid_in(&rids))
                .select(columns.iter().map(|c| col(c.as_str())).collect::<Vec<_>>())
                .collect()
                .map_err(|e| e.to_string())?;
            let name = format!("{}_{}", parent.name, columns.join("_"));
            let child = Sheet::rows_with_keys(&parent, id, &keys, wanted, name, except)?;
            Ok(JobDone::PushSheet(Box::new(child)))
        });
    }

    /// Freq sheet: open the parent's rows whose value is the cursor row's
    /// (`<CR>`) or any selected row's (`g<CR>`) value. `except`
    /// (`zEnter` / `gzEnter`): the parent's other rows.
    pub(super) fn dive_freq(&mut self, selected: bool, except: bool) {
        let s = self.sheets.active();
        let (parent, column) = match &s.origin {
            Origin::Freq { columns, .. } if columns.len() > 1 => {
                return self.dive_freq_keys(selected, except);
            }
            Origin::Freq { parent, columns } => (*parent, columns.concat()),
            _ => {
                let key = if except { "gz<CR>" } else { "g<CR>" };
                self.fail(format!("{key}: only on a frequency sheet"));
                return;
            }
        };
        let rids: Vec<u64> = if selected {
            s.view.selected.iter().collect()
        } else {
            self.rid_at_cursor().into_iter().collect()
        };
        if rids.is_empty() {
            self.fail("no rows selected".into());
            return;
        }
        let plan = s.plan.clone();
        let key = s.freq_dive_key();
        let own_rids = s.is_freq();
        use crate::sheet::{Binning, DiveKey};
        let Some(parent) = self.sheets.find_any(parent).cloned() else {
            self.fail("dive: parent sheet was closed".into());
            return;
        };
        let id = self.sheets.alloc_id();
        self.spawn_job("dive", move || {
            // Values by row id = position in the freq sheet's base plan; the
            // value column is first even if renamed here. `column` names it in
            // the parent.
            // a bin's row id is its index, labels may repeat (`Binning::Ranges`)
            let picked: Vec<Option<String>> = match key {
                DiveKey::Bin { n, .. } if own_rids => {
                    rids.iter().map(|r| (*r < n as u64).then(|| r.to_string())).collect()
                }
                _ => {
                    let values =
                        plan.select([nth(0).as_expr()]).collect().map_err(|e| e.to_string())?;
                    let vals = &values.columns()[0];
                    let texts = rids
                        .iter()
                        .filter_map(|r| vals.get(*r as usize).ok())
                        .map(|v| (!v.is_null()).then(|| crate::sheet::any_text(&v)));
                    match &key {
                        // ponytail: a repeated label (narrow bins) picks its first bin;
                        // dive by bin index instead of label if narrow bins matter
                        DiveKey::Bin { min, width, n } => {
                            let labels = Binning::labels(*min, *width, *n);
                            texts
                                .map(|t| {
                                    let i = labels.iter().position(|l| Some(l) == t.as_ref());
                                    i.map(|i| i.to_string())
                                })
                                .collect()
                        }
                        _ => texts.collect(),
                    }
                }
            };
            let child = Sheet::rows_with_values(&parent, id, &column, key, picked, except);
            Ok(JobDone::PushSheet(Box::new(child)))
        });
    }

    pub(in crate::app) fn pop_sheet(&mut self, free: bool) {
        let popped_id = self.sheets.active().id;
        if matches!(self.sheets.active().origin, Origin::Macros) {
            self.macro_edits.clear(); // not committed: dropped
        }
        if self.sheets.close() {
            if free {
                self.sheets.forget_closed(popped_id);
            }
            // the pane's last sheet: the other pane fills the screen
            if self.split.as_ref().is_some_and(|sp| sp.other == self.sheets.active().id) {
                self.split = None;
            }
            if let Some(h) = self.materialize_handles.remove(&popped_id) {
                h.abort();
            }
            // its load won't land now: a reopened sheet loads afresh
            self.window_loads.remove(&popped_id);
            let s = self.sheets.active_mut();
            if std::mem::take(&mut s.state.stale) {
                self.spawn_materialize();
            }
        } else {
            self.quit = true;
        }
    }

    /// `S`; `all`: `gS`, the quit sheets too (S-46 B5).
    /// `S` `gS`: the list of the sheets. One of each is open at most, as in
    /// VisiData: a list opened before comes up to date, with its selection.
    pub(super) fn open_sheet_switcher(&mut self, all: bool) {
        let name = if all { "<sheets_all>" } else { "<sheets>" };
        let before = (self.sheets.iter())
            .find(|s| matches!(s.origin, Origin::SheetSwitcher) && s.name == name)
            .map(|s| (s.id, selected_ids(s)));
        if let Some((id, _)) = before {
            self.sheets.switch_to(id);
            self.sheets.pop();
        }
        let summaries: Vec<_> = self
            .sheets
            .summaries(all)
            .map(|(id, name, kind)| (id, name.to_string(), kind))
            .collect();
        let (id, selected) = before.unwrap_or_else(|| (self.sheets.alloc_id(), Vec::new()));
        let rows = summaries.iter().zip(0..).filter(|((id, ..), _)| selected.contains(id));
        let selected = rows.map(|(_, row)| row).collect();
        let mut child = Sheet::sheet_switcher(id, summaries, &self.sheets.numbers());
        child.name = name.into();
        child.view.selected = std::sync::Arc::new(selected);
        self.sheets.push(child);
        // sheet_switcher ships window pre-materialized; still fire once so revision is nudged
        self.spawn_materialize();
    }

    pub(super) fn open_freq_table(&mut self) {
        let Some(col_name) = self.current_column_name() else {
            self.fail("no column to freq".into());
            return;
        };
        let id = self.sheets.alloc_id();
        if self.theme.numeric_binning {
            let hist_bins = self.theme.histogram_bins;
            // the bins need the column's min and max
            let parent = self.sheets.active().clone();
            self.spawn_job("freq", move || {
                let bins = Sheet::numeric_bins(&parent, &col_name, hist_bins)?;
                let child = Sheet::freq_binned(&parent, id, &[col_name], bins);
                Ok(JobDone::PushSheet(Box::new(child)))
            });
            return;
        }
        let child = {
            let parent = self.sheets.active();
            Sheet::freq_from(parent, id, &col_name)
        };
        self.sheets.push(child);
        self.spawn_materialize();
    }

    /// `Ctrl+P` (all messages), `Ctrl+E` (`errors`, `last`: the newest one),
    /// `gCtrl+E` (`errors`): a listing of time, sheet and text.
    pub(super) fn open_statuses(&mut self, errors: bool, last: bool) {
        let mut picked: Vec<&Status> =
            self.statuses.iter().filter(|s| !errors || s.error).collect();
        if last {
            picked = picked.into_iter().last().into_iter().collect();
        }
        if picked.is_empty() {
            self.toast = Some(if errors { "no errors" } else { "no status messages" }.into());
            return;
        }
        let ms: Vec<i64> = picked.iter().map(|s| s.at_ms).collect();
        let ms = Column::new("time".into(), ms);
        let Ok(time) = ms.cast(&DataType::Datetime(TimeUnit::Milliseconds, None)) else { return };
        let sheet: Vec<&str> = picked.iter().map(|s| s.sheet.as_str()).collect();
        let text: Vec<&str> = picked.iter().map(|s| s.text.as_str()).collect();
        let mut cols = vec![time, Column::new("sheet".into(), sheet)];
        if !errors {
            let kind: Vec<&str> =
                picked.iter().map(|s| if s.error { "error" } else { "status" }).collect();
            cols.push(Column::new("kind".into(), kind));
        }
        cols.push(Column::new("text".into(), text));
        let Ok(df) = DataFrame::new_infer_height(cols) else { return };
        let name = match (errors, last) {
            (false, _) => "statuses",
            (true, true) => "error",
            (true, false) => "errors",
        };
        let id = self.sheets.alloc_id();
        self.sheets.push(Sheet::listing_df(id, name, df));
        self.spawn_materialize();
    }

    /// `zCtrl+E`: the cursor cell's text and the cast it doesn't read as.
    pub(super) fn error_cell(&mut self) -> ControlFlow<()> {
        let (Some(column), Some(rid)) = (self.current_column_name(), self.rid_at_cursor()) else {
            return Break(());
        };
        let s = self.sheets.active();
        let at = s.view.row_cursor;
        let shown = s.window().and_then(|w| w.column(&column).ok()?.get(at).ok());
        let cast =
            (s.view.type_casts.iter().rev()).find(|(c, _)| *c == column).map(|(_, t)| &t.dtype);
        let (Some(dt), true) = (cast.cloned(), shown.is_some_and(|v| v.is_null())) else {
            self.fail("no error in this cell".into());
            return Break(());
        };
        let sheet = s.clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("error-cell", move || {
            let Some(text) = sheet.base_text(&column, rid).map_err(|e| e.to_string())? else {
                return Ok(JobDone::Toast("no error in this cell".into()));
            };
            let badge = crate::widget::dtype_badge(&dt);
            let why = format!("{text:?} doesn't read as {badge}");
            let rows = [vec![column, text, dt.to_string(), why]];
            let names = ["column", "value", "type", "error"];
            Ok(JobDone::PushSheet(Box::new(Sheet::listing(id, "error-cell", &names, &rows))))
        });
        Continue(())
    }

    /// `Ctrl+T`: a row per background job: id, sheet, what it does, seconds so far.
    pub(super) fn open_jobs(&mut self) {
        let name_of = |id: SheetId| self.sheets.find_any(id).map_or("", |s| s.name.as_str());
        let ids: Vec<u64> = self.busy.iter().map(|j| j.id).collect();
        let sheets: Vec<&str> = self.busy.iter().map(|j| name_of(j.sheet_id)).collect();
        let labels: Vec<&str> = self.busy.iter().map(|j| j.label).collect();
        let secs: Vec<f64> = self.busy.iter().map(|j| j.started.elapsed().as_secs_f64()).collect();
        let cols = vec![
            Column::new("id".into(), ids),
            Column::new("sheet".into(), sheets),
            Column::new("job".into(), labels),
            Column::new("seconds".into(), secs),
        ];
        let Ok(df) = DataFrame::new_infer_height(cols) else { return };
        let id = self.sheets.alloc_id();
        self.sheets.push(Sheet::listing_df(id, "jobs", df));
        self.spawn_materialize();
    }
}
