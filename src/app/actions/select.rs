//! Row selection by value, by position, between selected rows.

use super::*;
use crate::action::{RowSpan, SelOp};
use crate::sheet::CellKey;

impl App {
    /// VisiData's `t`: the cursor moves down after.
    pub(super) fn toggle_select_row(&mut self) {
        self.toggle_select_current();
        self.move_cursor_rows(1);
    }

    /// VisiData's `s` / `u`: the cursor moves down after.
    pub(super) fn select_row(&mut self, select: bool) {
        self.set_select_current(select);
        self.move_cursor_rows(1);
    }

    pub(super) fn select_ids(&mut self, ids: Vec<u64>) {
        let s = self.sheets.active_mut();
        let mut sel = (*s.view.selected).clone();
        sel.extend(ids);
        s.view.selected = std::sync::Arc::new(sel);
    }

    pub(super) fn select_col_duplicates(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        self.select_job(move |s| {
            let rids = s.rids_col_duplicates(&column)?;
            let note = format!("selected {} repeated {column} values", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    pub(super) fn select_duplicate_rows(&mut self) {
        self.select_job(|s| {
            let rids = s.rids_duplicate_rows()?;
            let note = format!("selected {} repeated rows", rids.len());
            Ok((rids, note))
        });
    }

    /// Rows whose cast failed in the current column, or in any visible one.
    pub(super) fn select_errors(&mut self, all: bool) -> ControlFlow<()> {
        let cols = self.target_cols(all);
        if cols.is_empty() {
            return Break(());
        }
        self.select_job(move |s| {
            let rids = s.rids_cast_failed(&cols)?;
            let note = format!("selected {} rows with a failed cast", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    pub(super) fn select_random(&mut self, n: usize) {
        let seed = crate::fake::fresh_seed();
        self.select_job(move |s| {
            let rids = s.rids_random(n, seed)?;
            let note = format!("selected {} random rows", rids.len());
            Ok((rids, note))
        });
    }

    pub(super) fn select_around(&mut self, n: usize) -> ControlFlow<()> {
        if self.sheets.active().view.selected.is_empty() {
            self.fail("no selected rows".into());
            return Break(());
        }
        self.select_job(move |s| {
            let rids = s.rids_around_selected(n)?;
            let note = format!("selected {} more rows", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    /// Add the rows `find` gives to the selection, in a job, and show its note.
    fn select_job(
        &mut self,
        find: impl FnOnce(&Sheet) -> PolarsResult<(Vec<u64>, String)> + Send + 'static,
    ) {
        self.select_job_as(true, move |s| find(s).map_err(|e| e.to_string()));
    }

    /// [`Self::select_job`]; `select` false takes the rows out of the selection.
    pub(super) fn select_job_as(
        &mut self,
        select: bool,
        find: impl FnOnce(&Sheet) -> Result<(Vec<u64>, String), String> + Send + 'static,
    ) {
        let sheet = self.sheets.active().clone();
        self.spawn_job("select", move || {
            let (rids, note) = find(&sheet)?;
            Ok(JobDone::Select { rids, note, select, read_at: sheet.count_gen() })
        });
    }

    pub(super) fn select_equal_cell(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let Some((_, key)) =
            self.cursor_keys(std::slice::from_ref(&column), false).and_then(|mut k| k.pop())
        else {
            return Break(());
        };
        let text = match &key {
            CellKey::Shown { text: Some(t), .. } => t.clone(),
            _ => "·".into(),
        };
        self.select_job(move |s| {
            let rids = s.rids_matching_row(&[(column.clone(), key)])?;
            let note = format!("selected {} rows where {column} = {text}", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    /// Rows whose current column holds a value some selected row holds.
    pub(super) fn select_equal_selected(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        if self.sheets.active().view.selected.is_empty() {
            self.fail("no selected rows".into());
            return Break(());
        }
        self.select_job(move |s| {
            let rids = s.rids_equal_selected(&column)?;
            let note = format!("selected {} rows with a selected row's {column}", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    pub(super) fn select_to_selected(&mut self, forward: bool) {
        let at = self.cursor_row();
        let sheet = self.sheets.active().clone();
        self.spawn_job("select", move || {
            let (_, rids) = sheet
                .rids_to_selected(at, forward)
                .map_err(|e| e.to_string())?
                .ok_or("no selected row")?;
            Ok(JobDone::SelectIn { sheet: sheet.id, op: SelOp::Select, rids })
        });
    }

    pub(super) fn select_before(&mut self, action: Action) {
        let op = match action {
            Action::SelectBefore => SelOp::Select,
            _ => SelOp::Unselect,
        };
        self.select_rows(RowSpan::Before, op);
    }

    /// `gt` `zt` `gzs` `gzu` `gzt` (and `zs` `zu`): `op` on the rows of `span`.
    pub(super) fn select_rows(&mut self, span: RowSpan, op: SelOp) {
        let at = self.cursor_row();
        let sheet = self.sheets.active().clone();
        self.spawn_job("select", move || {
            let rids = match span {
                RowSpan::All => sheet.view_rids(),
                RowSpan::Before => sheet.view_rids_at(0, at as usize),
                RowSpan::After => sheet.view_rids_at(at, usize::MAX),
            };
            let rids = rids.map_err(|e| e.to_string())?;
            Ok(JobDone::SelectIn { sheet: sheet.id, op, rids })
        });
    }

    /// `g,` / `gz,`: rows equal to the cursor row in every visible column, by
    /// shown text (`g,`) or typed value (`gz,`).
    pub(super) fn select_equal_row(&mut self, typed: bool, row: bool) -> ControlFlow<()> {
        let cols = self.target_cols(row);
        let Some(cells) = self.cursor_keys(&cols, typed) else { return Break(()) };
        self.select_job(move |s| {
            let rids = s.rids_matching_row(&cells)?;
            let how = if typed { "values" } else { "text" };
            let of = if row { "row" } else { "cell" };
            let note = format!("selected {} rows with this {of}'s {how}", rids.len());
            Ok((rids, note))
        });
        Continue(())
    }

    /// The cursor row's cell in each of `cols`, as typed values or as the
    /// text the sheet shows. `None` before the window loads.
    fn cursor_keys(&self, cols: &[String], typed: bool) -> Option<Vec<(String, CellKey)>> {
        let s = self.sheets.active();
        let df = s.window()?;
        let at = s.view.row_cursor;
        if at >= df.height() {
            return None;
        }
        let key = |c: &String| -> Option<CellKey> {
            if typed {
                return Some(CellKey::Typed(df.column(c).ok()?.get(at).ok()?.into_static()));
            }
            let digits = crate::widget::float_digits(&s.view, &self.theme, c);
            let text = s.shown_text(df, c, at, digits).ok()?;
            Some(CellKey::Shown { text, digits })
        };
        cols.iter().map(|c| Some((c.clone(), key(c)?))).collect()
    }
}
