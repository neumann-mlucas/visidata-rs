//! How the view looks: sort, filter, colors, precision.

use super::*;

/// `:scale`'s colors when none are given.
const SCALE_LOW: &str = "#2c7bb6";
const SCALE_HIGH: &str = "#d7191c";

impl App {
    pub(super) fn clear_sort(&mut self) {
        let s = self.sheets.active_mut();
        if !s.view.sort.is_empty() {
            s.view.sort.clear();
        }
    }

    /// Keep the search, drop its marks.
    pub(super) fn highlight_clear(&mut self) {
        if let Some(st) = self.sheets.active_mut().view.search.as_mut() {
            st.unmarked = true;
        }
    }

    pub(super) fn toggle_multiline(&mut self) {
        let h = self.sheets.active().view.row_height;
        self.set_row_height(if h == 1 { crate::sheet::DEFAULT_ROW_HEIGHT } else { 1 });
    }

    pub(super) fn color_scale(&mut self, column: String, colors: Option<(String, String)>) {
        let colors = colors.unwrap_or_else(|| (SCALE_LOW.into(), SCALE_HIGH.into()));
        self.scale(column, Some(colors))
    }

    pub(super) fn set_filter(&mut self, column: String, regex: String) {
        let s = self.sheets.active_mut();
        s.view.filter = Some(FilterState { column, regex });
        s.view.to_top();
    }

    /// Drop the regex filter and the expression filter.
    pub(super) fn clear_filter(&mut self) {
        let s = self.sheets.active_mut();
        let had = s.view.filter.take().is_some() | s.view.filter_expr.take().is_some();
        s.invalidate(crate::sheet::Reason::Rows);
        if had {
            self.spawn_materialize();
        }
    }

    pub(super) fn set_sort(&mut self, column: String, descending: bool) {
        let s = self.sheets.active_mut();
        let order = SortOrder::of(descending);
        if let Some(k) = s.view.sort.iter_mut().find(|k| k.column == column) {
            k.order = order;
        } else {
            s.view.sort.push(SortKey { column, order });
        }
        s.view.to_top();
    }

    pub(super) fn sort_keys(&mut self, descending: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if s.view.keys.is_empty() {
            self.fail("no key columns to sort by".into());
            return Break(());
        }
        let order = SortOrder::of(descending);
        s.view.sort = (s.view.keys.iter()).map(|k| SortKey { column: k.clone(), order }).collect();
        s.view.to_top();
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
        let dated = s.view_dtype(&column).is_some_and(|d| crate::reader::is_date(&d));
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
            Ok(()) => s.view.to_top(),
            Err(e) => self.fail(format!("filter-expr: {e}")),
        }
    }

    pub(super) fn push_type_cast(&mut self, dt: DataType) {
        let Some(name) = self.column_to("type-cast") else { return };
        let done = self.sheets.active_mut().set_type_cast(name, dt);
        self.edit_done(done.map(|()| String::new()), "type: ");
    }

    /// `z~`: the cursor column without its type cast.
    pub(super) fn type_any(&mut self) {
        let Some(name) = self.column_to("type-cast") else { return };
        let done = self.sheets.active_mut().cast_column(&name, "");
        self.edit_done(done.map(|()| String::new()), "type: ");
    }

    /// `z%` `z@`: a cast that reads the cursor column's text as `parse` says.
    pub(super) fn push_text_parse(&mut self, parse: crate::sheet::TextParse) {
        let Some(name) = self.column_to("type-cast") else { return };
        let done = self.sheets.active_mut().set_text_parse(name, parse);
        self.edit_done(done.map(|()| String::new()), "type: ");
    }

    /// VisiData `$` currency cast: strip `[^0-9.\-]` then cast to float.
    /// Done as a `with_columns` on the base plan so filter/sort see the clean float.
    pub(super) fn push_currency_cast(&mut self) {
        let Some(name) = self.column_to("type-cast") else { return };
        let s = self.sheets.active_mut();
        let done = s.type_step(&name, false).and_then(|step| s.apply_type_step(&name, step));
        self.edit_done(done.map(|()| String::new()), "currency: ");
    }

    /// `z[` / `z]` (VisiData `edit_ordering`): flip the cursor column's
    /// direction, drop it when the direction is the same, or add it last; sort
    /// columns after it go.
    pub(super) fn sort_change(&mut self, descending: bool) {
        let Some(name) = self.column_to("sort") else { return };
        let order = SortOrder::of(descending);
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
        s.view.to_top();
    }

    /// `gz[` / `gz]`: each key column moves to the end of the sort.
    pub(super) fn sort_keys_add(&mut self, descending: bool) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if s.view.keys.is_empty() {
            self.fail("no key columns to sort by".into());
            return Break(());
        }
        let order = SortOrder::of(descending);
        let keys = s.view.keys.clone();
        s.view.sort.retain(|k| !keys.contains(&k.column));
        s.view.sort.extend(keys.into_iter().map(|column| SortKey { column, order }));
        s.view.to_top();
        Continue(())
    }

    /// The cursor column joins the end of the sort; one already in it keeps its
    /// place and takes the new direction.
    pub(in crate::app) fn sort_add(&mut self, descending: bool) {
        let Some(name) = self.column_to("sort") else { return };
        self.set_sort(name, descending);
    }

    /// The cursor column becomes the whole sort.
    pub(in crate::app) fn sort_current_column(&mut self, order: SortOrder) {
        let Some(name) = self.column_to("sort") else { return };
        let s = self.sheets.active_mut();
        s.view.sort = vec![SortKey { column: name, order }];
        s.view.to_top();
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
        let columns = self.target_cols(all);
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

    /// The current column, or a toast that there is none to `what`.
    fn column_to(&mut self, what: &str) -> Option<String> {
        let name = self.current_column_name();
        if name.is_none() {
            self.fail(format!("no column to {what}"));
        }
        name
    }

    /// Every visible column (`all`), else the current one.
    pub(in crate::app) fn target_cols(&self, all: bool) -> Vec<String> {
        match all {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        }
    }

    /// The active sheet's visible columns, in screen order.
    pub(in crate::app) fn visible_cols(&self) -> Vec<String> {
        crate::sheet::column_names(&mut self.sheets.active().view_plan()).unwrap_or_default()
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
