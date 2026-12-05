//! Row selection by value, by position, between selected rows.

use super::*;
use crate::action::{RowSpan, SelOp};

impl App {
    pub(super) fn select_col_duplicates(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let sheet = self.sheets.active().clone();
        self.spawn_job("select", move || {
            let rids = sheet.rids_col_duplicates(&column).map_err(|e| e.to_string())?;
            let note = format!("selected {} repeated {column} values", rids.len());
            Ok(JobDone::Select { rids, note, select: true })
        });
        Continue(())
    }

    pub(super) fn select_equal_cell(&mut self) -> ControlFlow<()> {
        let s = self.sheets.active();
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let Some(value) = s.cursor_value(&column).map(|v| v.into_static()) else {
            return Break(());
        };
        let sheet = s.clone();
        self.spawn_job("select", move || {
            let rids = sheet
                .rids_with_values(&column, std::slice::from_ref(&value))
                .map_err(|e| e.to_string())?;
            let text = crate::sheet::any_text(&value);
            let note = format!("selected {} rows where {column} = {text}", rids.len());
            Ok(JobDone::Select { rids, note, select: true })
        });
        Continue(())
    }

    /// Rows whose current column holds a value some selected row holds.
    pub(super) fn select_equal_selected(&mut self) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active();
        if s.view.selected.is_empty() {
            self.toast = Some("no selected rows".into());
            return Break(());
        }
        let sheet = s.clone();
        self.spawn_job("select", move || {
            let rids = sheet.rids_equal_selected(&column).map_err(|e| e.to_string())?;
            let note = format!("selected {} rows with a selected row's {column}", rids.len());
            Ok(JobDone::Select { rids, note, select: true })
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
        let s = self.sheets.active();
        let cols = match row {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        };
        let Some(df) = s.window() else { return Break(()) };
        let at = s.view.row_cursor;
        let cells: Vec<(String, AnyValue<'static>)> = cols
            .iter()
            .filter_map(|c| Some((c.clone(), df.column(c).ok()?.get(at).ok()?.into_static())))
            .collect();
        let sheet = s.clone();
        self.spawn_job("select", move || {
            let rids = sheet.rids_matching_row(&cells, typed).map_err(|e| e.to_string())?;
            let how = if typed { "values" } else { "text" };
            let of = if row { "row" } else { "cell" };
            let note = format!("selected {} rows with this {of}'s {how}", rids.len());
            Ok(JobDone::Select { rids, note, select: true })
        });
        Continue(())
    }
}
