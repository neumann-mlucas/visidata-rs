//! How the view looks: sort, filter, colors, precision.

use super::*;

impl App {
    pub(super) fn set_sort(&mut self, column: String, descending: bool) {
        let s = self.sheets.active_mut();
        let order = if descending { SortOrder::Desc } else { SortOrder::Asc };
        if let Some(k) = s.view.sort.iter_mut().find(|k| k.column == column) {
            k.order = order;
        } else {
            s.view.sort.push(SortKey { column, order });
        }
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
    }

    pub(super) fn sort_keys(&mut self, descending: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if s.view.keys.is_empty() {
            self.fail("no key columns to sort by".into());
            return Break(());
        }
        let order = if descending { SortOrder::Desc } else { SortOrder::Asc };
        s.view.sort = (s.view.keys.iter()).map(|k| SortKey { column: k.clone(), order }).collect();
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
        Continue(())
    }

    pub(super) fn precision(&mut self, action: Action) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let (set, delta) = match action {
            Action::PrecisionMore => (None, 1),
            Action::PrecisionLess => (None, -1),
            Action::SetPrecision { digits } => (digits, 0),
            _ => return Break(()),
        };
        let s = self.sheets.active_mut();
        let dated = s
            .view_dtype(&column)
            .is_some_and(|d| matches!(d, DataType::Date | DataType::Datetime(..)));
        if dated && set.is_none() && delta != 0 {
            let t = s.display_change(|s| s.cycle_date_fmt(&column, delta));
            self.report(t);
            return Continue(());
        }
        // VisiData starts from its default `{:.2f}`
        let start = self.theme.float_digits.unwrap_or(2);
        let s = self.sheets.active_mut();
        self.toast =
            Some(match s.display_change(|s| s.set_precision(&column, set, delta, start)) {
                Ok(Some(1)) => format!("{column}: 1 decimal"),
                Ok(Some(d)) => format!("{column}: {d} decimals"),
                Ok(None) => format!("{column}: default precision"),
                Err(e) => e,
            });
        Continue(())
    }

    pub(super) fn color(&mut self, column: Option<String>, pred: String, style: String) {
        self.sheets.active_mut().view.formats.push(crate::sheet::FormatRule { column, pred, style })
    }

    /// `:color-cell-from-col`, `:color-row-from-col` (S-69): a rule that holds
    /// everywhere, its style `@from`. The schema checks `from`; no row is read.
    pub(super) fn color_from_col(&mut self, row: bool, from: String) {
        let column = if row { None } else { self.current_column_name() };
        if !self.sheets.active().has_column(&from) {
            self.fail(format!("color: no column: {from}"));
            return;
        }
        self.color(column, "true".into(), format!("@{from}"));
    }

    pub(super) fn no_color(&mut self, column: Option<String>) {
        let s = self.sheets.active_mut();
        let v = &mut s.view;
        let before = v.formats.len() + v.scales.len();
        v.formats.retain(|r| match column.as_deref() {
            None => false,
            Some("*") => r.column.is_some(),
            Some(c) => r.column.as_deref() != Some(c),
        });
        v.scales.retain(|r| column.as_deref().is_some_and(|c| r.column != c));
        let n = before - v.formats.len() - v.scales.len();
        self.toast = Some(format!("{n} color rule{} cleared", if n == 1 { "" } else { "s" }));
    }

    pub(super) fn set_filter_expr(&mut self, expr: Option<String>) {
        let s = self.sheets.active_mut();
        match s.set_filter_expr(expr.as_deref()) {
            // `affects_data`: dispatch re-materializes.
            Ok(()) => (s.view.window_offset, s.view.row_cursor, s.view.row_offset) = (0, 0, 0),
            Err(e) => self.fail(format!("filter-expr: {e}")),
        }
    }

    pub(super) fn push_type_cast(&mut self, dt: DataType) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to type-cast".into());
            return;
        };
        match self.sheets.active_mut().set_type_cast(name, dt) {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(format!("type: {e}")),
        }
    }

    /// `z~`: the cursor column without its type cast.
    pub(super) fn type_any(&mut self) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to type-cast".into());
            return;
        };
        match self.sheets.active_mut().cast_column(&name, "") {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(format!("type: {e}")),
        }
    }

    /// `z%` `z@`: a cast that reads the cursor column's text as `parse` says.
    pub(super) fn push_text_parse(&mut self, parse: crate::sheet::TextParse) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to type-cast".into());
            return;
        };
        match self.sheets.active_mut().set_text_parse(name, parse) {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(format!("type: {e}")),
        }
    }

    /// VisiData `$` currency cast: strip `[^0-9.\-]` then cast to float.
    /// Done as a `with_columns` on the base plan so filter/sort see the clean float.
    pub(super) fn push_currency_cast(&mut self) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to type-cast".into());
            return;
        };
        let s = self.sheets.active_mut();
        if let Err(e) = s.type_step(&name, false).and_then(|step| s.apply_type_step(&name, step)) {
            self.fail(format!("currency: {e}"));
            return;
        }
        self.spawn_materialize();
    }

    /// `z[` / `z]` (VisiData `edit_ordering`): flip the cursor column's
    /// direction, drop it when the direction is the same, or add it last; sort
    /// columns after it go.
    pub(super) fn sort_change(&mut self, descending: bool) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to sort".into());
            return;
        };
        let order = if descending { SortOrder::Desc } else { SortOrder::Asc };
        let s = self.sheets.active_mut();
        match s.view.sort.iter().position(|k| k.column == name) {
            Some(i) => {
                let same = s.view.sort[i].order == order;
                s.view.sort.truncate(i + 1);
                match same {
                    true => drop(s.view.sort.pop()),
                    false => s.view.sort[i].order = order,
                }
            }
            None => s.view.sort.push(SortKey { column: name, order }),
        }
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
    }

    /// `gz[` / `gz]`: each key column moves to the end of the sort.
    pub(super) fn sort_keys_add(&mut self, descending: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if s.view.keys.is_empty() {
            self.fail("no key columns to sort by".into());
            return Break(());
        }
        let order = if descending { SortOrder::Desc } else { SortOrder::Asc };
        let keys = s.view.keys.clone();
        s.view.sort.retain(|k| !keys.contains(&k.column));
        s.view.sort.extend(keys.into_iter().map(|column| SortKey { column, order }));
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
        Continue(())
    }

    /// The cursor column joins the end of the sort; one already in it keeps its
    /// place and takes the new direction.
    pub(in crate::app) fn sort_add(&mut self, descending: bool) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to sort".into());
            return;
        };
        let order = if descending { SortOrder::Desc } else { SortOrder::Asc };
        let s = self.sheets.active_mut();
        match s.view.sort.iter_mut().find(|k| k.column == name) {
            Some(k) => k.order = order,
            None => s.view.sort.push(SortKey { column: name, order }),
        }
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
    }

    /// The cursor column becomes the whole sort.
    pub(in crate::app) fn sort_current_column(&mut self, order: SortOrder) {
        let Some(name) = self.current_column_name() else {
            self.fail("no column to sort".into());
            return;
        };
        let s = self.sheets.active_mut();
        s.view.sort = vec![SortKey { column: name, order }];
        s.view.window_offset = 0;
        s.view.row_cursor = 0;
        s.view.row_offset = 0;
    }

    /// `(` `z(` on the cursor column; `g(` `gz(` (`all`): every struct and
    /// list column.
    pub(super) fn expand(&mut self, depth: usize, all: bool) {
        let done = match all {
            // the cursor stays put: on the first new column, the struct hidden
            false => match self.current_column_name() {
                Some(c) => self.sheets.active_mut().expand(&c, depth),
                None => return,
            },
            true => self.sheets.active_mut().expand_all(depth).map(|n| {
                self.toast = Some(format!("expanded {n} column{}", if n == 1 { "" } else { "s" }));
            }),
        };
        match done {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(e),
        }
    }

    /// `)` `z)` on the cursor column; `g)` `gz)` (`all`): every expanded column.
    pub(super) fn contract(&mut self, depth: usize, all: bool) {
        let columns = match all {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        };
        match self.sheets.active_mut().contract(&columns, depth) {
            Ok(shown) => {
                self.spawn_materialize();
                match shown.as_slice() {
                    [c] => self.goto_column(c),
                    _ => self.toast = Some(format!("contracted into {} columns", shown.len())),
                }
            }
            Err(e) => self.fail(e),
        }
    }

    /// The active sheet's visible columns, in screen order.
    pub(in crate::app) fn visible_cols(&self) -> Vec<String> {
        let s = self.sheets.active();
        s.view_plan()
            .collect_schema()
            .map(|sc| sc.iter_names().map(|n| n.to_string()).collect())
            .unwrap_or_default()
    }

    /// `:scale` (`colors`) / `:databar` (`None`): the column's range comes
    /// from a job; the rule lands with it (S-27 B).
    pub(super) fn scale(&mut self, column: String, colors: Option<(String, String)>) {
        if let Some((lo, hi)) = &colors
            && let Err(e) = crate::theme::parse_color(lo).and(crate::theme::parse_color(hi))
        {
            self.fail(format!("scale: {e}"));
            return;
        }
        let sheet = self.sheets.active().clone();
        self.spawn_job("scale", move || {
            let range = sheet.column_range(&column)?;
            Ok(JobDone::Scale(crate::sheet::ScaleRule { column, colors, range }))
        });
    }
}
