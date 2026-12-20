//! Column commands: rename, cast, key, add, fill, slide, aggregate, resize.

use super::*;

impl App {
    pub(super) fn freeze_col(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        let done = self.sheets.active_mut().freeze_col(&c).map(|name| {
            self.place_new_column(&name, Some(&c));
            format!("added {name}")
        });
        self.edit_done(done, "freeze-col: ");
        Continue(())
    }

    /// `:addcol-aggregate` (S-46 B4, S-94): the cursor goes to the first new
    /// column.
    pub(super) fn addcol_aggregate(&mut self, aggs: &[String], params: &crate::sheet::AggParams) {
        let c = self.current_column_name().unwrap_or_default();
        let done = self.sheets.active_mut().addcol_aggregate(&c, aggs, params).map(|names| {
            self.goto_column(&names[0]);
            format!("added {}", names.join(", "))
        });
        self.edit_done(done, "addcol-aggregate: ");
    }

    /// `:addcol-rank-sheet` (S-46 B4): after the cursor column.
    pub(super) fn addcol_rank_sheet(&mut self) {
        let c = self.current_column_name();
        let done = (self.sheets.active_mut().addcol_rank_sheet(c.as_deref())).map(|name| {
            self.goto_column(&name);
            format!("added {name}")
        });
        self.edit_done(done, "addcol-rank-sheet: ");
    }

    /// `:addcol-source` (S-69): the cursor column's expression (`=`) as a
    /// new last column of the sheet this one was made from, the same name.
    /// That sheet's own undo takes it back.
    pub(super) fn addcol_source(&mut self) {
        let Some(name) = self.current_column_name() else { return };
        let s = self.sheets.active();
        let expr = s.state.steps.iter().rev().find_map(|step| match step {
            crate::sheet::PlanStep::Derive { name: n, expr, .. } if *n == name => {
                Some(expr.clone())
            }
            _ => None,
        });
        let parent = s.origin.parent().and_then(|id| self.sheets.find_by_id_mut(id));
        let done = match (expr, parent) {
            (None, _) => Err(format!("{name} isn't a column made with = (an expression)")),
            (_, None) => Err("the sheet this one was made from isn't open".into()),
            (Some(expr), Some(p)) => {
                p.derive(&name, &expr).map(|()| format!("added {name} to {}", p.name))
            }
        };
        match done {
            Ok(note) => self.toast = Some(note),
            Err(e) => self.fail(format!("addcol-source: {e}")),
        }
    }

    /// `w` (S-77 §2): the cursor column's window column; the cursor goes there.
    pub(super) fn addcol_window(&mut self, before: usize, after: usize) {
        let Some(c) = self.current_column_name() else { return };
        let done = self.sheets.active_mut().addcol_window(&c, (before, after)).map(|name| {
            self.goto_column(&name);
            format!("added {name}")
        });
        self.edit_done(done, "addcol-window: ");
    }

    pub(super) fn key_col(&mut self) {
        if let Some(c) = self.current_column_name() {
            let s = self.sheets.active_mut();
            let keys = &mut s.view.keys;
            if let Some(i) = keys.iter().position(|k| k == &c) {
                keys.remove(i);
            } else {
                keys.push(c.clone());
            }
            // Keying reorders columns; keep the cursor on the same column.
            self.goto_column(&c);
            self.spawn_materialize();
        }
    }

    pub(super) fn rename_col(&mut self, new_name: String) -> ControlFlow<()> {
        let Some(old) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active_mut();
        let before = s.snapshot();
        match s.rename_col(&old, &new_name) {
            Ok(()) => {
                s.push_undo(before);
                self.spawn_materialize();
            }
            Err(e) => self.fail(e),
        }
        Continue(())
    }

    pub(super) fn rename_cols_from_rows(&mut self, all: bool, overwrite: bool) {
        let columns = match all {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        };
        let selected: Vec<u64> = self.sheets.active().view.selected.iter().copied().collect();
        let rids = match selected.is_empty() {
            true => self.rid_at_cursor().into_iter().collect(),
            false => selected,
        };
        self.scan_edit(
            "rename",
            move |s| s.names_from_rows(&rids, &columns, overwrite),
            |app, names| app.rename_columns(names),
        );
    }

    pub(super) fn type_cast_date(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            {
                self.push_type_cast(DataType::Date);
                return Break(());
            }
        };
        let s = self.sheets.active();
        let dt = crate::sheet::date_cast_type(s, &c);
        let all = s.row_count().zip(s.window()).is_some_and(|(n, w)| n <= w.height() as u64);
        self.push_type_cast(dt.clone());
        if dt == DataType::Date && !all {
            self.toast = Some(format!(
                "{c}: no time in the loaded rows, cast to date; `:type datetime` keeps later times"
            ));
        }
        Continue(())
    }

    pub(super) fn type_cast_json(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        let c2 = c.clone();
        self.scan_edit(
            "json",
            move |s| s.json_dtype(&c2),
            move |app, dt| match app.sheets.active_mut().json_decode_as(&c, dt) {
                Ok(()) => app.spawn_materialize(),
                Err(e) => app.toast = Some(e),
            },
        );
        Continue(())
    }

    pub(super) fn start_add_col_input(&mut self, action: Action) {
        match self.sheets.active().editable() {
            Err(e) => self.fail(e),
            Ok(()) if matches!(action, Action::StartAddColInput) => {
                self.start_input(Prompt::AddCol)
            }
            Ok(()) => self.start_input(Prompt::Capture),
        }
    }

    pub(super) fn slide_col(&mut self, by: i64) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active_mut();
        let snap = s.snapshot();
        match s.slide_col(&column, by) {
            Ok(Some(at)) => {
                s.push_undo(snap);
                s.view.col_cursor = at;
                self.spawn_materialize();
            }
            Ok(None) => {}
            Err(e) => self.fail(e),
        }
        Continue(())
    }

    pub(super) fn order(&mut self, columns: Vec<String>) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        if let Some(c) = columns.iter().find(|c| !s.has_column(c)) {
            self.toast = Some(format!("no column: {c}"));
            return Break(());
        }
        let snap = s.snapshot();
        // bare `:order`: back to plan order
        if s.set_order(&columns) {
            s.push_undo(snap);
            self.spawn_materialize();
        }
        Continue(())
    }

    pub(super) fn add_col(&mut self, name: String) {
        let at = self.current_column_name();
        match self.sheets.active_mut().add_empty_col(&name) {
            Ok(()) => {
                self.place_new_column(&name, at.as_deref());
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("addcol: {e}")),
        }
    }

    /// `n` empty columns after the cursor, named as `i`'s, one undo step.
    pub(super) fn add_cols_bulk(&mut self, n: usize) {
        let mut at = self.current_column_name();
        match self.sheets.active_mut().add_empty_cols(n) {
            Ok(names) => {
                for name in names {
                    self.place_new_column(&name, at.as_deref());
                    at = Some(name);
                }
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("addcol-bulk: {e}")),
        }
    }

    /// `i` (`step` 1), `zi`, and `:addcol-incr-key` (`by_key`).
    pub(super) fn add_col_incr(&mut self, by_key: bool, step: i64) {
        let at = self.current_column_name();
        let base = self.theme.incr_base;
        self.scan_edit(
            "addcol-incr",
            move |s| match by_key {
                true => s.key_run_numbers(base),
                false => s.view_order_rids().map(|r| {
                    let n = r.len();
                    (r, crate::sheet::counting(base, n, step))
                }),
            },
            move |app, (rids, nums)| match app.sheets.active_mut().add_incr_col_with(rids, nums) {
                Ok(name) => {
                    app.place_new_column(&name, at.as_deref());
                    app.spawn_materialize();
                }
                Err(e) => app.toast = Some(format!("addcol-incr: {e}")),
            },
        );
    }

    pub(super) fn set_col_fill(&mut self, action: Action) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let base = self.theme.incr_base;
        match &action {
            Action::SetColIncr | Action::SetColIncrStep { .. }
                if self.sheets.active().view.selected.is_empty() =>
            {
                self.toast = Some("no rows selected".into());
            }
            Action::SetColIncr | Action::SetColIncrStep { .. } => {
                let step = match action {
                    Action::SetColIncrStep { step } => step,
                    _ => 1,
                };
                self.scan_edit(
                    "setcol-incr",
                    |s| s.selected_in_view_order().map_err(|e| e.to_string()),
                    move |app, rids| {
                        let s = app.sheets.active_mut();
                        let done = s.set_incr_with(&column, rids, base, step).map(|n| {
                            let last = (base as i64 + n as i64 - 1).saturating_mul(step);
                            format!("set {column} to {}…{last}", (base as i64).saturating_mul(step))
                        });
                        app.edit_done(done, "");
                    },
                )
            }
            Action::SetColFill => {
                let c = column.clone();
                self.scan_edit(
                    "fill",
                    move |s| s.fill_scan(&c),
                    move |app, (ids, vals)| {
                        let s = app.sheets.active_mut();
                        let done =
                            s.fill_apply(&column, ids, vals).map(|n| format!("filled {n} values"));
                        app.edit_done(done, "");
                    },
                );
            }
            Action::Capture { pattern } => {
                let done = self.sheets.active_mut().capture(&column, pattern);
                let done = done.map(|name| {
                    self.place_new_column(&name, Some(&column));
                    format!("added {name}; ( expands it")
                });
                self.edit_done(done, "");
            }
            _ => {}
        }
        Continue(())
    }

    pub(super) fn derive(&mut self, name: String, expr: String) {
        let at = self.current_column_name();
        let s = self.sheets.active_mut();
        let new = !s.has_column(&name);
        match s.derive(&name, &expr) {
            Ok(()) => {
                if new {
                    self.place_new_column(&name, at.as_deref());
                }
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("derive: {e}")),
        }
    }

    /// `z=`: the cursor cell := `expr` over its row.
    pub(super) fn set_cell_expr(&mut self, expr: String) -> ControlFlow<()> {
        let (Some(column), Some(rid)) = (self.current_column_name(), self.rid_at_cursor()) else {
            return Break(());
        };
        match self.sheets.active_mut().set_expr_rows(&column, &expr, [rid].into()) {
            Ok(_) => self.spawn_materialize(),
            Err(e) => self.fail(format!("setcell-expr: {e}")),
        }
        Continue(())
    }

    pub(super) fn set_expr(&mut self, expr: String) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        match self.sheets.active_mut().set_expr(&column, &expr) {
            Ok(n) => {
                self.toast = Some(format!("set {column} on {n} rows"));
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("setexpr: {e}")),
        }
        Continue(())
    }

    pub(super) fn set_col(&mut self, value: String) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        match self.sheets.active_mut().set_col(&column, &value) {
            Ok(n) => {
                self.toast = Some(format!("set {column} on {n} rows"));
                self.spawn_materialize();
            }
            Err(e) => self.fail(format!("setcol: {e}")),
        }
        Continue(())
    }

    pub(super) fn aggregate_col(&mut self, names: String) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        // undo step only once the names are checked
        let s = self.sheets.active_mut();
        let before = s.snapshot();
        match s.add_aggregators(&c, &names) {
            Ok(()) => s.push_undo(before),
            Err(e) => self.fail(e),
        }
        Continue(())
    }

    pub(super) fn unfurl_col(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        let id = self.sheets.alloc_id();
        let empty = self.theme.unfurl_empty;
        match Sheet::unfurl_from(self.sheets.active(), id, &c, empty) {
            Ok(s) => {
                self.sheets.push(s);
                self.spawn_materialize();
                self.goto_column(&format!("{c}_value"));
            }
            Err(e) => self.fail(e),
        }
        Continue(())
    }

    pub(super) fn contract_col(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        match self.sheets.active_mut().contract(&c) {
            Ok(parent) => {
                self.spawn_materialize();
                self.goto_column(&parent);
            }
            Err(e) => self.fail(e),
        }
        Continue(())
    }

    /// Full width of each of `cols` as drawn, from the loaded window, capped
    /// at the sheet area's width less 1 (VisiData's `getMaxWidth`): `(column,
    /// index in the window, width)`. None while the window loads.
    fn full_widths(&mut self, key: &str, cols: &[String]) -> Option<Vec<(String, usize, u16)>> {
        let lua_render = self.plugins.as_ref().filter(|p| p.has_renderers());
        let render_cell = |c: &str, d: &polars::prelude::DataType, v: &AnyValue| {
            lua_render.and_then(|p| p.render(c, d, v))
        };
        let render = lua_render.map(|_| &render_cell as crate::widget::CellRenderer);
        let cap = self.viewport_cols.saturating_sub(1).max(1);
        let s = self.sheets.active();
        let out = s.window().filter(|_| s.is_loaded()).map(|df| {
            cols.iter()
                .filter_map(|c| {
                    let at = df.get_column_index(c)?;
                    let fmt = crate::widget::cell_fmt(&s.view, &self.theme, &df[at]);
                    let w =
                        crate::widget::SheetWidget::full_width(df.height(), &df[at], render, fmt);
                    Some((c.clone(), at, w.min(cap)))
                })
                .collect()
        });
        if out.is_none() {
            self.toast = Some(format!("{key}: still loading"));
        }
        out
    }

    /// `_`: full width, or back to the default (VisiData's toggleWidth).
    pub(super) fn resize_col_max(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        let full = self.full_widths("_", std::slice::from_ref(&c));
        let Some(&[(_, at, full)]) = full.as_deref() else {
            return Break(());
        };
        let s = self.sheets.active_mut();
        if s.state.widths.get(at) == Some(&full) {
            s.view.width_set.remove(&c);
        } else {
            s.view.width_set.insert(c, full);
        }
        s.reset_widths();
        Continue(())
    }

    /// `g_` (S-61): every visible column to full width; when all are full
    /// already, back to default (VisiData's resize_cols_max).
    pub(super) fn resize_cols_max(&mut self) -> ControlFlow<()> {
        let cols = self.visible_cols();
        let Some(full) = self.full_widths("g_", &cols) else {
            return Break(());
        };
        let s = self.sheets.active_mut();
        let all_full = full.iter().all(|(_, at, w)| s.state.widths.get(*at) == Some(w));
        for (c, _, w) in full {
            match all_full {
                true => s.view.width_set.remove(&c),
                false => s.view.width_set.insert(c, w),
            };
        }
        s.reset_widths();
        Continue(())
    }

    /// `z-` (S-61): half the column's width as drawn, at least 1.
    pub(super) fn resize_col_half(&mut self) -> ControlFlow<()> {
        let Some(c) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active_mut();
        let at = s.window().and_then(|df| df.get_column_index(&c));
        let Some(&w) = at.and_then(|at| s.state.widths.get(at)) else {
            self.toast = Some("z-: still loading".into());
            return Break(());
        };
        s.view.width_set.insert(c, (w / 2).max(1));
        s.reset_widths();
        Continue(())
    }

    /// `:width N` / `:widths N` (S-61): the current column's width, or every
    /// visible column's.
    pub(super) fn set_width(&mut self, width: u16, all: bool) -> ControlFlow<()> {
        let cols = match all {
            true => self.visible_cols(),
            false => self.current_column_name().into_iter().collect(),
        };
        let s = self.sheets.active_mut();
        for c in cols {
            s.view.width_set.insert(c, width);
        }
        s.reset_widths();
        Continue(())
    }

    /// `v` `:height N` (S-68): the cursor row's height in lines; `U` takes it back.
    pub(super) fn set_row_height(&mut self, height: u16) {
        let s = self.sheets.active_mut();
        let before = s.snapshot();
        s.view.row_height = height.max(1);
        s.keep_display_change(before);
    }

    /// `gzv` (VisiData resize-height-max): the lines the cursor row's widest
    /// cell wraps to, at most the table's height.
    pub(super) fn row_height_max(&mut self) {
        let head = crate::widget::header_rows(&self.theme);
        let area = self.sheet_area;
        let most = area.height.saturating_sub(head).max(1);
        let need = crate::widget::lines_needed(self.sheets.active(), &self.theme, area);
        let h = u16::try_from(need).unwrap_or(u16::MAX).clamp(1, most);
        self.set_row_height(h);
        self.toast = Some(format!("set height for all columns to {h}"));
    }

    /// `zj` `zk` (VisiData scroll-cells-down/up): the cursor column's tall
    /// cells one line down or up, within the cursor cell's lines.
    pub(super) fn scroll_cells(&mut self, down: bool) {
        let Some(name) = self.tall_column() else { return };
        let head = crate::widget::header_rows(&self.theme);
        let area = self.sheet_area;
        let s = self.sheets.active();
        let lines = crate::widget::cursor_cell_lines(s, &self.theme, area);
        let data_rows = usize::from(area.height.saturating_sub(head));
        let shown = crate::widget::cursor_lines(&s.view, data_rows);
        let most = lines.saturating_sub(shown);
        let scroll = &mut self.sheets.active_mut().view.cell_scroll;
        let at = scroll.get(&name).copied().unwrap_or(0).min(most);
        let to = if down { (at + 1).min(most) } else { at.saturating_sub(1) };
        scroll.insert(name, to);
    }

    /// `gzj` `gzk` (VisiData scroll-cells-bottom/top): the cursor column's
    /// tall cells show their last lines, or their first.
    pub(super) fn scroll_cells_end(&mut self, bottom: bool) {
        let Some(name) = self.tall_column() else { return };
        let scroll = &mut self.sheets.active_mut().view.cell_scroll;
        match bottom {
            true => scroll.insert(name, usize::MAX),
            false => scroll.remove(&name),
        };
    }

    /// The cursor column's name, when rows are tall; else the error, as
    /// VisiData's `multiline column needed for scrolling`.
    fn tall_column(&mut self) -> Option<String> {
        if self.sheets.active().view.row_height == 1 {
            self.fail("rows are one line: v makes them tall".into());
            return None;
        }
        self.current_column_name()
    }

    /// addcol-histogram: `■` × the value's place between the column's
    /// minimum (no bar) and maximum ([`HISTOGRAM_WIDTH`] bars).
    pub(super) fn add_col_histogram(&mut self) {
        let Some(column) = self.current_column_name() else { return };
        let c = column.clone();
        self.scan_edit(
            "histogram",
            move |s| {
                let x = col(c.as_str()).cast(DataType::Float64);
                let x = x.clone().filter(x.is_finite()); // NaN and inf get no bar
                let df = (s.view_plan().select([x.clone().min().alias("lo"), x.max().alias("hi")]))
                    .collect()
                    .map_err(|e| e.to_string())?;
                let get = |n: &str| df.column(n).ok()?.f64().ok()?.get(0);
                Ok(get("lo").zip(get("hi")))
            },
            move |app, bounds| {
                let Some((lo, hi)) = bounds else {
                    return app.fail(format!("addcol-histogram: no numbers in {column}"));
                };
                let span = if hi > lo { hi - lo } else { 1.0 };
                // `1e300` and `inf` aren't SQL literals; text casts read both
                let num = |v: f64| format!("CAST('{v:?}' AS DOUBLE)");
                let (lo, span) = (num(lo), num(span));
                let x = format!("TRY_CAST({} AS DOUBLE)", crate::duckdb::ident(&column));
                // `x - x = 0` only for a finite x. Polars computes both branches over the column,
                // so the cast is TRY_CAST; the bar stays within the width
                // when `x - lo` overflows
                let expr = format!(
                    "CASE WHEN {x} - {x} = 0 THEN rpad('', TRY_CAST(least(floor(({x} - {lo}) / {span} * \
                     {HISTOGRAM_WIDTH}), {HISTOGRAM_WIDTH}) AS INT), '■') END"
                );
                let name = format!("{column}_histogram");
                app.dispatch_sequence(vec![Action::Derive { name, expr }]);
            },
        );
    }

    /// `:bin` (S-77 §1): `<col>_bin`, each row's range as text, a `:derive`
    /// so it saves, exports and replays. With no edges the ranges are the
    /// ones `F` counts with `numeric_binning` ([`Sheet::numeric_bins`]), the
    /// same labels and the same bin for every value; a column of few ints
    /// gets its values. Given edges, a value outside them gets null.
    pub(super) fn add_col_bin(&mut self, edges: Vec<String>) {
        let Some(column) = self.current_column_name() else { return };
        let hist_bins = match edges.as_slice() {
            [n] => n.parse().unwrap_or(0),
            _ => self.theme.histogram_bins,
        };
        let c = column.clone();
        let auto = edges.len() < 2;
        self.scan_edit(
            "bin",
            move |s| {
                let schema = s.view_plan().collect_schema().map_err(|e| e.to_string())?;
                match (schema.get(&c).is_some_and(DataType::is_primitive_numeric), auto) {
                    (false, _) => Ok(None),
                    (true, true) => Sheet::numeric_bins(s, &c, hist_bins),
                    (true, false) => Ok(Some(crate::sheet::Binning::Values { hist_bins })),
                }
            },
            move |app, bins| {
                let x = format!("TRY_CAST({} AS DOUBLE)", crate::duckdb::ident(&column));
                // `1e300` and `inf` aren't SQL literals; text casts read both
                let num = |v: f64| format!("CAST('{v:?}' AS DOUBLE)");
                let expr = match (bins, auto) {
                    (None, _) => return app.fail(format!("bin: {column} is not numeric")),
                    (Some(crate::sheet::Binning::Ranges { min, width, n }), _) => {
                        // `Binning::index`: ⌊(x − min) / width⌋ within 0 … n−1.
                        // A balanced CASE tree picks the label: a flat arm per
                        // bin plans in quadratic time (1000 bins took minutes),
                        // and a list of the labels is built for every row
                        // (1M rows by 1000 bins ran out of memory).
                        let i = format!(
                            "least(greatest(floor(({x} - {}) / {}), 0), {})",
                            num(min),
                            num(width),
                            n - 1
                        );
                        let labels: Vec<String> = (crate::sheet::Binning::labels(min, width, n))
                            .iter()
                            .map(|l| crate::duckdb::lit(l))
                            .collect();
                        format!("CASE WHEN {x} - {x} = 0 THEN {} END", label_tree(&i, &labels, 0))
                    }
                    (Some(crate::sheet::Binning::Values { .. }), true) => {
                        format!("CAST({} AS VARCHAR)", crate::duckdb::ident(&column))
                    }
                    (Some(_), false) => {
                        let e: Vec<f64> = edges.iter().filter_map(|e| e.parse().ok()).collect();
                        let last = e.len() - 2;
                        // two decimals, as `F`'s ranges, or as many as an edge
                        // needs: `:bin 0.001 0.002` keeps its edges apart
                        let places = (e.iter())
                            .map(|v| v.to_string().split_once('.').map_or(0, |(_, f)| f.len()))
                            .fold(2, usize::max)
                            .min(15);
                        let label = |lo: f64, hi: f64| {
                            crate::duckdb::lit(&format!("{lo:.places$} - {hi:.places$}"))
                        };
                        let arms: String = (e.windows(2).enumerate())
                            .map(|(k, w)| {
                                let below = if k == last { "<=" } else { "<" };
                                format!(
                                    " WHEN {x} >= {} AND {x} {below} {} THEN {}",
                                    num(w[0]),
                                    num(w[1]),
                                    label(w[0], w[1])
                                )
                            })
                            .collect();
                        format!("CASE{arms} END")
                    }
                };
                let name = format!("{column}_bin");
                app.dispatch_sequence(vec![Action::Derive { name, expr }]);
            },
        );
    }

    /// addcol-sparkline: per numeric visible non-key column, a `▁`…`▇` for
    /// its value between the row's minimum and maximum; nothing for a null.
    pub(super) fn add_col_sparkline(&mut self) {
        let s = self.sheets.active();
        let Ok(schema) = s.view_plan().collect_schema() else { return };
        let numeric: Vec<String> = (self.visible_cols().into_iter())
            .filter(|c| !s.view.keys.contains(c))
            .filter(|c| schema.get(c).is_some_and(|t| t.is_primitive_numeric()))
            .map(|c| crate::duckdb::ident(&c))
            .collect();
        if numeric.is_empty() {
            return self.fail("addcol-sparkline: no numeric columns".into());
        }
        let all = numeric.join(", ");
        let (lo, hi) = (format!("least({all})"), format!("greatest({all})"));
        let cell = |c: &String| {
            format!(
                "CASE WHEN {c} IS NULL THEN '' WHEN {hi} = {lo} THEN '▁' \
                 ELSE substr('▁▂▃▄▅▆▇', CAST(least(floor(({c} - {lo}) * 7 / ({hi} - {lo})), 6) AS INT) + 1, 1) END"
            )
        };
        let expr = numeric.iter().map(cell).collect::<Vec<_>>().join(" || ");
        self.dispatch_sequence(vec![Action::Derive { name: "sparkline".into(), expr }]);
    }

    /// `setcol-fake` (the selected rows, hidden ones too) and `:fake-mask`
    /// (`mask`: every row, filtered or not; `fake_seed` required) on the
    /// current column (S-70). Fakes replace the base values, before view casts.
    pub(super) fn fake_cells(&mut self, kind: String, mask: bool) {
        let Some(column) = self.current_column_name() else { return };
        let seed = crate::fake::option_seed(&self.option_value("fake_seed"));
        let locale = self.option_value("fake_locale");
        if let Err(e) = crate::fake::check(&kind, &locale) {
            return self.fail(e);
        }
        if mask && seed.is_none() {
            return self.fail(
                "fake-mask: set fake_seed first (:set fake_seed <text>), so the mask repeats"
                    .into(),
            );
        }
        let c = column.clone();
        self.scan_edit(
            "fake",
            move |s| {
                let picked = match mask {
                    true => None,
                    false => Some(s.selected_in_view_order().map_err(|e| e.to_string())?),
                };
                if picked.as_ref().is_some_and(|r| r.is_empty()) {
                    return Err("no rows selected".into());
                }
                let (rids, texts) =
                    s.base_texts(&c, picked.as_deref()).map_err(|e| e.to_string())?;
                Ok((rids, crate::fake::mask(&texts, &kind, &locale, &c, seed)?))
            },
            move |app, (rids, fakes)| match app
                .sheets
                .active_mut()
                .set_cells_text(&column, rids, &fakes)
            {
                Ok(n) => {
                    app.toast =
                        Some(format!("{column}: {} fake values", crate::sheet::grouped(n as u64)));
                    app.spawn_materialize();
                }
                Err(e) => app.fail(e),
            },
        );
    }
}

/// addcol-histogram: bars for the column's largest value.
const HISTOGRAM_WIDTH: usize = 20;

/// SQL that picks `labels[i]` for the bin index `i` (from `first`): a CASE
/// tree that halves the range at each level, so it is ⌈log₂ n⌉ deep.
fn label_tree(i: &str, labels: &[String], first: usize) -> String {
    match labels {
        [one] => one.clone(),
        _ => {
            let (low, high) = labels.split_at(labels.len() / 2);
            let mid = first + low.len();
            format!(
                "CASE WHEN {i} < {mid} THEN {} ELSE {} END",
                label_tree(i, low, first),
                label_tree(i, high, mid)
            )
        }
    }
}
