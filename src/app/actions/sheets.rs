//! Commands that open derived sheets or move between sheet states.

use super::*;
use crate::app::input::lua_pivot;

impl App {
    pub(super) fn ask_pop_sheet(&mut self) {
        let s = self.sheets.active();
        let pending = match s.origin {
            Origin::Macros => self.macro_edits.len(),
            _ => 0,
        };
        match s.unsaved_edits() + pending {
            0 => self.pop_sheet(),
            n => {
                let q = format!("discard {} to {}?", edits(n), s.name);
                self.ask(Confirm::Pop, q);
            }
        }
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
            self.toast = Some("there are no key columns to group by".into());
            return Break(());
        }
        let id = self.sheets.alloc_id();
        let freq = Sheet::freq_binned(self.sheets.active(), id, &keys, None);
        self.sheets.push(freq);
        self.spawn_materialize();
        Continue(())
    }

    pub(super) fn hist(&mut self, bins: Option<u32>) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("hist", move || {
            let s = Sheet::hist_from(&parent, id, &column, bins.unwrap_or(20))?;
            Ok(JobDone::PushSheet(Box::new(s)))
        });
        Continue(())
    }

    pub(super) fn link(&mut self, on: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if on && s.state.lineage.is_none() {
            self.toast = Some("link: not a derived sheet".into());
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

    pub(super) fn describe(&mut self) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        self.spawn_job("describe", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::describe_from(&parent, id)?)))
        });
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

    pub(super) fn time_walk(&mut self, n: i64) {
        if self.sheets.active_mut().time_walk(n) {
            let at = self.sheets.active().state.undo.current();
            self.toast = Some(format!("at state {at}"));
            self.spawn_materialize();
        } else {
            self.toast = Some(format!("at the {} state", if n > 0 { "oldest" } else { "newest" }));
        }
    }

    pub(super) fn open_pivot(&mut self, index: &str, on: &str, values: &str, agg: &str) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active().clone();
        let (index, on, values, agg) =
            (index.to_string(), on.to_string(), values.to_string(), agg.to_string());
        let lua = self.plugins.as_ref().and_then(|p| p.aggregator(&agg));
        self.spawn_job("pivot", move || {
            let child = match &lua {
                Some(a) => {
                    let df = lua_pivot(a, &parent, &index, &on, &values)?;
                    let name = format!("pivot({index}×{on}→{agg}({values})): {}", parent.name);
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
                    self.toast = Some("undotree: that sheet was closed".into());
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
                    self.toast = Some("hits: that sheet was closed".into());
                    return;
                }
                self.goto_column(&column);
                self.goto_row(row - 1);
                self.spawn_materialize();
            }
            Origin::Parts { .. } if !self.sheets.active().source.parts.is_empty() => {
                let s = self.sheets.active();
                let name = s.cursor_value("part").and_then(|v| v.get_str().map(String::from));
                let part = s.source.parts.iter().find(|(n, _)| Some(n) == name.as_ref());
                let Some(src) = part.map(|(_, src)| src.clone()) else {
                    return;
                };
                let id = self.sheets.alloc_id();
                let child = Sheet::from_shared(id, src);
                self.sheets.push(child);
                self.spawn_materialize();
            }
            Origin::Parts { path, kind } => {
                let (path, kind) = (path.clone(), *kind);
                let s = self.sheets.active();
                let part = s.window().and_then(|df| {
                    let at =
                        |c: &Column| c.get(s.view.row_cursor).ok()?.get_str().map(String::from);
                    let name = at(df.columns().first()?)?;
                    match kind {
                        crate::reader::SourceKind::Duckdb => {
                            Some(format!("{}.{name}", at(df.column("schema_name").ok()?)?))
                        }
                        crate::reader::SourceKind::Zip => Some(crate::reader::member_name(
                            &name,
                            &at(df.column("filename").ok()?)?,
                        )),
                        _ => Some(name),
                    }
                });
                let Some(part) = part else { return };
                // the list's own `header`: the one the file was opened with
                let header = self.sheets.active().source.header;
                let id = self.sheets.alloc_id();
                self.spawn_job("open", move || {
                    let loaded = crate::reader::open_part_with(&path, kind, &part, header)
                        .map_err(|e| format!("{part}: {e}"))?;
                    Ok(JobDone::PushSheet(Box::new(Sheet::from_source(id, loaded))))
                });
            }
            _ => self.toast = Some("<CR>: nothing to open here".into()),
        }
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
            self.toast = Some(format!("no sheet with id {id}"));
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
            Ok(JobDone::SelectIn { sheet: parent.id, select: true, rids })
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
            true => s.view.selected.iter().copied().collect(),
            false => self.rid_at_cursor().into_iter().collect(),
        };
        if rids.is_empty() {
            self.toast = Some("no rows selected".into());
            return;
        }
        let plan = s.plan.clone();
        let Some(parent) = self.sheets.find_any(parent).cloned() else {
            self.toast = Some("dive: parent sheet was closed".into());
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
                self.toast = Some(format!("{key}: only on a frequency sheet"));
                return;
            }
        };
        let rids: Vec<u64> = if selected {
            s.view.selected.iter().copied().collect()
        } else {
            self.rid_at_cursor().into_iter().collect()
        };
        if rids.is_empty() {
            self.toast = Some("no rows selected".into());
            return;
        }
        let plan = s.plan.clone();
        let key = s.freq_dive_key();
        let own_rids = s.is_freq();
        use crate::sheet::{Binning, DiveKey};
        let Some(parent) = self.sheets.find_any(parent).cloned() else {
            self.toast = Some("dive: parent sheet was closed".into());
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

    pub(in crate::app) fn pop_sheet(&mut self) {
        let popped_id = self.sheets.active().id;
        if matches!(self.sheets.active().origin, Origin::Macros) {
            self.macro_edits.clear(); // not committed: dropped
        }
        if self.sheets.close() {
            // the pane's last sheet: the other pane fills the screen
            if self.split.as_ref().is_some_and(|sp| sp.other == self.sheets.active().id) {
                self.split = None;
            }
            if let Some(h) = self.materialize_handles.remove(&popped_id) {
                h.abort();
            }
            let s = self.sheets.active_mut();
            if std::mem::take(&mut s.state.stale) {
                self.spawn_materialize();
            }
        } else {
            self.quit = true;
        }
    }

    /// `S`; `all`: `gS`, the quit sheets too (S-46 B5).
    pub(super) fn open_sheet_switcher(&mut self, all: bool) {
        let summaries: Vec<_> = self
            .sheets
            .summaries(all)
            .map(|(id, name, kind)| (id, name.to_string(), kind))
            .collect();
        let id = self.sheets.alloc_id();
        let mut child = Sheet::sheet_switcher(id, summaries);
        if all {
            child.name = "<sheets_all>".into();
        }
        self.sheets.push(child);
        // sheet_switcher ships window pre-materialized; still fire once so revision is nudged
        self.spawn_materialize();
    }

    pub(super) fn open_freq_table(&mut self) {
        let Some(col_name) = self.current_column_name() else {
            self.toast = Some("no column to freq".into());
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
}
