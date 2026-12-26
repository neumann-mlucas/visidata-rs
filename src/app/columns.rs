//! Columns sheet write-back (S-25 P3): keys and edits on a `C` sheet change
//! the sheet(s) its rows describe; the columns sheet is then rebuilt.

use super::*;
use crate::sheet::TextParse;

impl App {
    /// `C` (`all = false`) / `gC`.
    pub(super) fn open_columns(&mut self) {
        let id = self.sheets.alloc_id();
        self.sheets.push(Sheet::columns_of(self.sheets.active(), id));
        self.spawn_materialize();
    }

    /// `gC`: the columns of every sheet; on the sheets list, of the selected
    /// ones (VisiData columns-selected, S-101).
    pub(super) fn open_columns_all(&mut self) {
        let Some(mut data) = self.picked_sheets("columns-selected") else { return };
        data.retain(|s| !matches!(s.origin, Origin::Columns { .. }));
        data.reverse(); // the last sheet first, as VisiData
        let id = self.sheets.alloc_id();
        self.sheets.push(Sheet::columns_all(&data.iter().collect::<Vec<_>>(), id));
        self.spawn_materialize();
    }

    /// On a columns sheet: `true` when `action` was one of its own.
    pub(super) fn columns_dispatch(&mut self, action: &Action) -> bool {
        let selected = match action {
            Action::DeleteRow => false, // d: hide, as VisiData drops it
            Action::HideUniform | Action::DeleteSelected => true, // g- gd
            Action::KeySelected { .. } | Action::TypeSelected { .. } => true,
            Action::TypeFloatSiSelected | Action::TypeCustomDateSelected { .. } => true,
            // VisiData's ColumnsSheet g%; `.` repeats the cast
            Action::SetcolPrecisionInput => {
                self.dispatch_sequence(vec![Action::TypeSelected { name: "float" }]);
                return true;
            }
            Action::StartAggregateInput { memo, selected } => {
                self.start_input(Prompt::Aggregate { memo: *memo, selected: *selected });
                return true;
            }
            Action::AggregateCols { names } => {
                let names = names.clone();
                let mut targets = self.columns_targets(true);
                if targets.is_empty() {
                    targets = self.columns_visible_nonkey();
                }
                self.columns_write(targets, None, |s, c| s.add_aggregators(c, &names));
                return true;
            }
            Action::StartEditInput => {
                self.columns_start_edit();
                return true;
            }
            Action::JoinCols => {
                self.join_cols();
                return true;
            }
            Action::JoinSheetsCols { how } => {
                self.join_sheets_cols(*how);
                return true;
            }
            // VisiData: the columns sheet's rows are its sheet's columns, so
            // sorting them reorders the sheet (S-34 A4)
            Action::SortAsc | Action::SortDesc => {
                let order = match action {
                    Action::SortAsc => SortOrder::Asc,
                    _ => SortOrder::Desc,
                };
                self.sort_current_column(order);
                self.columns_reorder();
                return true;
            }
            Action::SortAdd { descending } => {
                self.sort_add(*descending);
                self.columns_reorder();
                return true;
            }
            Action::EditCell { value } => {
                let value = value.clone();
                self.columns_edit(&value, false);
                return true;
            }
            Action::StartSetColInput => {
                if self.columns_editable_field().is_some() {
                    self.start_input(Prompt::SetCol);
                }
                return true;
            }
            Action::SetCol { value } => {
                let value = value.clone();
                self.columns_edit(&value, true);
                return true;
            }
            Action::SubmitRow => {
                self.columns_freq();
                return true;
            }
            Action::PlotNumerics => {
                self.columns_plot();
                return true;
            }
            Action::Undo | Action::Redo => {
                self.columns_undo(matches!(action, Action::Undo));
                return true;
            }
            _ => return false,
        };
        let action = action.clone();
        let targets = self.columns_targets(selected);
        self.columns_write(targets, None, move |s, c| {
            match &action {
                Action::KeySelected { on: true } if !s.view.keys.iter().any(|k| k == c) => {
                    s.view.keys.push(c.into())
                }
                Action::KeySelected { on: true } => {}
                Action::KeySelected { on: false } => s.view.keys.retain(|k| k != c),
                Action::TypeSelected { name } => return s.cast_column(c, name),
                Action::TypeFloatSiSelected => return s.set_text_parse(c.into(), TextParse::Si),
                Action::TypeCustomDateSelected { fmt } => {
                    return s.set_text_parse(c.into(), TextParse::Date(fmt.clone()));
                }
                _ => {
                    s.view.hidden.insert(c.into());
                }
            }
            Ok(())
        });
        true
    }

    /// The sheets and columns the cursor row (or the selected rows) stand for.
    fn columns_targets(&self, selected: bool) -> Vec<(SheetId, String)> {
        let s = self.sheets.active();
        let Origin::Columns { cols, .. } = &s.origin else {
            return Vec::new();
        };
        self.picked_rids(selected).iter().filter_map(|r| cols.get(*r as usize).cloned()).collect()
    }

    /// The listed columns their sheet shows and doesn't key (`g+` with no
    /// rows selected, VisiData's `nonKeyVisibleCols`).
    fn columns_visible_nonkey(&self) -> Vec<(SheetId, String)> {
        let Origin::Columns { cols, .. } = &self.sheets.active().origin else {
            return Vec::new();
        };
        cols.iter()
            .filter(|(id, c)| {
                self.sheets
                    .iter()
                    .any(|s| s.id == *id && !s.view.hidden.contains(c) && !s.view.keys.contains(c))
            })
            .cloned()
            .collect()
    }

    /// `f` on each target column's sheet, one undo step per sheet; on an
    /// error that sheet is left as it was. Then the columns sheet is rebuilt.
    /// `renamed`: the cursor column's new name, when `f` renames it.
    fn columns_write(
        &mut self,
        targets: Vec<(SheetId, String)>,
        renamed: Option<&str>,
        mut f: impl FnMut(&mut Sheet, &str) -> Result<(), String>,
    ) {
        if targets.is_empty() {
            self.fail("no rows selected".into());
            return;
        }
        let mut ids: Vec<SheetId> = targets.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        for id in ids {
            let Some(s) = self.sheets.find_by_id_mut(id) else {
                self.fail("that sheet was closed".into());
                continue;
            };
            let (snap, at) = (s.snapshot(), s.state.undo.current());
            let res = targets.iter().filter(|(i, _)| *i == id).try_for_each(|(_, c)| f(s, c));
            // `value` and `type json` edits make their own undo states
            let made = s.state.undo.current() != at;
            let err = match res {
                Ok(()) if !made => {
                    s.push_undo(snap);
                    None
                }
                Ok(()) => None,
                Err(e) => {
                    match made {
                        true => drop(s.goto_state(at)), // what it made stays as a branch
                        false => s.restore(snap),
                    }
                    Some(e)
                }
            };
            s.invalidate(crate::sheet::Reason::Rows);
            s.state.stale = true;
            if let Some(e) = err {
                self.fail(e);
            }
        }
        self.rebuild_columns(renamed);
    }

    /// `:join-cols` (VisiData join-cols): [`Sheet::join_cols`] of the selected
    /// columns, before the cursor row's column, as VisiData adds it.
    fn join_cols(&mut self) {
        let targets = self.columns_targets(true);
        let Some(id) = targets.first().map(|(id, _)| *id) else {
            self.fail("no rows selected".into());
            return;
        };
        if targets.iter().any(|(i, _)| *i != id) {
            self.fail("join-cols: the columns must come from one sheet".into());
            return;
        }
        let columns: Vec<String> = targets.iter().map(|(_, c)| c.clone()).collect();
        let joiners = (self.option_value("name_joiner"), self.option_value("value_joiner"));
        let s = self.sheets.active();
        let above = s.view.row_cursor.checked_sub(1);
        let after = match (&s.origin, above.and_then(|r| s.window_rids().get(r).copied())) {
            (Origin::Columns { cols, .. }, Some(rid)) => {
                (cols.get(rid as usize)).filter(|(i, _)| *i == id).map(|(_, c)| c.clone())
            }
            _ => None,
        };
        let target = vec![(id, String::new())];
        self.columns_write(target, None, |s, _| {
            let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
            let joiners = (joiners.0.as_str(), joiners.1.as_str());
            s.join_cols(&columns, joiners, after.as_deref()).map(drop)
        });
    }

    /// `&`: join the sheets of the selected columns, those columns as keys,
    /// paired by their order on each sheet (VisiData join-sheets-cols, S-101).
    fn join_sheets_cols(&mut self, how: JoinHow) {
        let mut by_sheet: Vec<(SheetId, Vec<String>)> = Vec::new();
        for (id, c) in self.columns_targets(true) {
            match by_sheet.iter_mut().find(|(i, _)| *i == id) {
                Some((_, cols)) => cols.push(c),
                None => by_sheet.push((id, vec![c])),
            }
        }
        let n = by_sheet.first().map_or(0, |(_, c)| c.len());
        if by_sheet.len() < 2 {
            return self.fail("join-sheets-cols: select columns of two or more sheets (s)".into());
        }
        if by_sheet.iter().any(|(_, c)| c.len() != n) {
            let counts: Vec<String> = by_sheet.iter().map(|(_, c)| c.len().to_string()).collect();
            return self.fail(format!(
                "join-sheets-cols: select the same number of columns on each sheet, not {}",
                counts.join(" and ")
            ));
        }
        let mut sheets = Vec::new();
        for (id, cols) in by_sheet {
            let Some(s) = self.sheets.iter().find(|s| s.id == id).cloned() else {
                return self.fail("join-sheets-cols: a sheet is closed".into());
            };
            sheets.push((s, cols));
        }
        let (left, keys) = sheets.remove(0);
        self.join_stack("join-sheets-cols", left, sheets, &keys, how);
    }

    /// The columns sheet's rows in view order become its sheets' column order,
    /// one undo step per sheet; key columns keep their place.
    fn columns_reorder(&mut self) {
        let s = self.sheets.active();
        let Origin::Columns { cols, .. } = &s.origin else {
            return;
        };
        let targets: Vec<(SheetId, String)> = match s.view_order_rids() {
            Ok(rids) => rids.iter().filter_map(|r| cols.get(*r as usize).cloned()).collect(),
            Err(e) => {
                self.fail(e);
                return;
            }
        };
        self.columns_write(targets, None, |s, c| {
            if !s.view.keys.iter().any(|k| k == c) {
                // `c` last
                let mut first: Vec<String> =
                    s.view.order.iter().filter(|o| *o != c).cloned().collect();
                first.push(c.to_string());
                s.set_order(&first);
            }
            Ok(())
        });
    }

    /// `U` / `R` on a columns sheet: on the sheet of the cursor row (`gC`
    /// lists several; the others keep their changes).
    fn columns_undo(&mut self, undo: bool) {
        let mut moved = false;
        for (id, _) in self.columns_targets(false) {
            if let Some(s) = self.sheets.find_by_id_mut(id)
                && s.time_travel(undo)
            {
                s.state.stale = true;
                moved = true;
            }
        }
        if !moved {
            self.fail(format!("nothing to {}", if undo { "undo" } else { "redo" }));
        }
        self.rebuild_columns(None);
    }

    fn columns_sheet_ids(&self) -> Vec<SheetId> {
        let Origin::Columns { cols, .. } = &self.sheets.active().origin else {
            return Vec::new();
        };
        let mut ids: Vec<SheetId> = cols.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        ids
    }

    /// The columns sheet again from its sheets; cursor and selection stay on
    /// the same columns (keying moves rows), `renamed` = the cursor column's
    /// new name.
    fn rebuild_columns(&mut self, renamed: Option<&str>) {
        let ids = self.columns_sheet_ids();
        let mut cur = self.columns_targets(false);
        let sel = self.columns_targets(true);
        if let (Some(c), Some(n)) = (cur.first_mut(), renamed) {
            c.1 = n.to_string();
        }
        let s = self.sheets.active();
        let (id, mut view, all) =
            (s.id, s.view.clone(), matches!(s.origin, Origin::Columns { all: true, .. }));
        let on_stack = s.state.on_stack.clone();
        let name = on_stack.renamed.then(|| s.name.clone());
        let open = |id: &SheetId| self.sheets.iter().find(|s| s.id == *id);
        let data: Vec<&Sheet> = ids.iter().filter_map(open).collect();
        let mut new = match (all, data.first()) {
            (true, _) => Sheet::columns_all(&data, id),
            (false, Some(one)) => Sheet::columns_of(one, id),
            (false, None) => return,
        };
        new.name = name.unwrap_or(new.name);
        new.state.on_stack = on_stack;
        let mut rid = None;
        if let Origin::Columns { cols, .. } = &new.origin {
            let at = |t: &(SheetId, String)| cols.iter().position(|c| c == t);
            rid = cur.first().and_then(at);
            view.selected =
                std::sync::Arc::new(sel.iter().filter_map(at).map(|i| i as u64).collect());
        }
        new.view = view;
        // row ids are base positions; a sorted view puts them elsewhere
        if let Some(r) = rid {
            let i = if new.view.sort.is_empty() {
                Some(r as u64)
            } else {
                new.view_index_of(r as u64).ok().flatten()
            };
            if let Some(i) = i {
                new.view.row_cursor = i.saturating_sub(new.view.window_offset) as usize;
            }
        }
        *self.sheets.active_mut() = new;
        self.spawn_materialize();
    }

    /// `e` on a columns sheet: the cell, for `name width type value aggregators`.
    fn columns_start_edit(&mut self) {
        let Some(field) = self.columns_editable_field() else {
            return;
        };
        let s = self.sheets.active();
        let text = s
            .cursor_value(&field)
            .map(|v| if v.is_null() { String::new() } else { crate::sheet::any_text(&v) })
            .unwrap_or_default();
        self.start_input_with(Prompt::Edit, &text);
    }

    /// The current column, when `e` / `ge` may write it: toasts otherwise.
    fn columns_editable_field(&mut self) -> Option<String> {
        let field = self.current_column_name()?;
        if !matches!(field.as_str(), "name" | "width" | "type" | "fmtstr" | "value" | "aggregators")
        {
            self.fail(format!("{field}: not editable here"));
            return None;
        }
        Some(field)
    }

    /// `e` (the cursor row) / `ge` (`selected` rows): the typed `text` for
    /// the current field, written to each row's sheet.
    fn columns_edit(&mut self, text: &str, selected: bool) {
        let Some(field) = self.columns_editable_field() else {
            return;
        };
        let text = text.trim().to_string();
        let renamed = (field == "name" && !selected).then_some(text.as_str());
        let targets = self.columns_targets(selected);
        self.columns_write(targets, renamed, |s, c| match field.as_str() {
            "name" => s.rename_col(c, &text),
            "width" => match text.parse::<u32>() {
                Ok(0) => {
                    s.view.hidden.insert(c.into());
                    Ok(())
                }
                Ok(_) => {
                    s.view.hidden.remove(c);
                    Ok(())
                }
                Err(_) => Err(format!("width: {text:?} isn't a number")),
            },
            "type" => s.cast_column(c, &text),
            "value" => {
                let rid = s.window_rids().get(s.view.row_cursor).copied();
                let rid = rid.ok_or("value: no row under the sheet's cursor")?;
                s.editable()?;
                s.edit_cell(c, rid, &text)
            }
            "aggregators" => s.set_aggregators(c, &text),
            "fmtstr" => s.set_fmtstr(c, &text).map(|_| ()),
            other => Err(format!("{other}: not editable here")),
        });
    }

    /// `Enter` on a columns sheet: the frequency table of that column.
    fn columns_freq(&mut self) {
        let Some((sid, c)) = self.columns_targets(false).pop() else {
            return;
        };
        let id = self.sheets.alloc_id();
        let Some(parent) = self.sheets.iter().find(|s| s.id == sid) else {
            self.fail("that sheet was closed".into());
            return;
        };
        let freq = Sheet::freq_from(parent, id, &c);
        self.sheets.push(freq);
        self.spawn_materialize();
    }

    /// `g.` (VisiData plot-source-selected, S-102): the selected columns of the
    /// source sheet against its key columns.
    fn columns_plot(&mut self) {
        let targets = self.columns_targets(true);
        let Some(sheet) = targets.first().map(|(id, _)| *id) else {
            self.fail("plot-source-selected: select columns first (s)".into());
            return;
        };
        if targets.iter().any(|(id, _)| *id != sheet) {
            self.fail("plot-source-selected: the selected columns are of several sheets".into());
            return;
        }
        let keys = self.sheets.iter().find(|s| s.id == sheet).map(|s| s.view.keys.clone());
        let keys = keys.unwrap_or_default();
        let ys = targets.into_iter().map(|(_, c)| c).filter(|c| !keys.contains(c)).collect();
        self.plot_against_keys(sheet, Some(ys), PlotStyle::Points);
    }
}
