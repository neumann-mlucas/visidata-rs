//! Plot sheets (S-23 C): keys that move and zoom the chart.

use super::*;

impl App {
    /// `.` / `g.`: x is the first key column holding numbers or dates; the
    /// first other key column splits the series by its values (VisiData's
    /// rule: categorical keys pick the color). `style`: points, or a line
    /// (`:line-column`, S-64).
    pub(super) fn plot_keys(&mut self, all: bool, style: PlotStyle) {
        if style == PlotStyle::Points && self.shapes(all) {
            return;
        }
        let s = self.sheets.active();
        let Some(df) = s.window() else { return };
        let plottable = |c: &str| {
            df.column(c).is_ok_and(|c| {
                let t = c.dtype();
                t.is_primitive_numeric() || matches!(t, DataType::Date | DataType::Datetime(..))
            })
        };
        let x = match s.view.keys.iter().find(|k| plottable(k)) {
            Some(x) => x.clone(),
            None if s.view.keys.is_empty() => {
                self.toast =
                    Some("no key columns; press `!` on a numeric column to set x-axis".into());
                return;
            }
            None => {
                self.toast = Some("no numeric key column; set type with `#` `%` or `@`".into());
                return;
            }
        };
        let by: Vec<String> = s
            .view
            .keys
            .iter()
            .find(|k| !plottable(k) && df.column(k).is_ok())
            .cloned()
            .into_iter()
            .collect();
        let ys: Vec<String> = match all {
            false => self.current_column_name().into_iter().collect(),
            true => df
                .columns()
                .iter()
                .filter(|c| {
                    c.dtype().is_primitive_numeric() && !s.view.keys.contains(&c.name().to_string())
                })
                .map(|c| c.name().to_string())
                .collect(),
        };
        self.plot(x, ys, by, crate::sheet::TOP_GROUPS, style);
    }

    /// Keys on a plot sheet (S-23 C3/C4, VisiData's canvas): `hjkl` move the
    /// cursor box by its size, `HJKL` resize it, `+` `-` zoom around it, `_`
    /// fits, `zz` zooms to it; `s` `u` (un)select the parent's rows in it,
    /// `Enter` opens them. `false`: not a plot key.
    pub(super) fn plot_dispatch(&mut self, a: &Action) -> bool {
        let (cols, rows) = (f64::from(self.viewport_cols.max(1)), self.viewport_rows.max(1) as f64);
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        let dots = self.map_dots();
        let s = self.sheets.active_mut();
        let id = s.id;
        let (Origin::Plot { parent, x, ys, by, top, style }, Some(v)) =
            (s.origin.clone(), s.state.plot.as_mut())
        else {
            return false;
        };
        let n = |c: &Option<usize>| c.unwrap_or(1) as f64;
        // Some: bin again, `None` inside: fit all; the x range (a map: and y)
        let mut range: Option<Option<[[f64; 2]; 2]>> = None;
        match a {
            Action::CursorLeft { count } => v.step(-n(count), 0.0),
            Action::CursorRight { count } => v.step(n(count), 0.0),
            Action::CursorUp { count } => v.step(0.0, n(count)),
            Action::CursorDown { count } => v.step(0.0, -n(count)),
            Action::PlotResize { wider, taller } => v.resize_cursor(*wider, *taller, cols, rows),
            // H L, as VisiData's canvas
            Action::SlideCol { by: by @ (-1 | 1) } => v.resize_cursor(*by as i8, 0, cols, rows),
            Action::StartAggregateInput { .. } => {
                v.zoom(0.5);
                range = Some(Some([v.x, v.y]));
            }
            Action::HideCol => {
                v.zoom(2.0);
                range = Some(Some([v.x, v.y]));
            }
            // `zz` scrolls a sheet; on a plot it zooms (VisiData Canvas)
            Action::ZoomCursor | Action::ScrollTo { at: 1 } => {
                v.zoom_to_cursor();
                range = Some(Some([v.x, v.y]));
            }
            // `_`: resize-col-max on a sheet, zoom-all on a plot (VisiData)
            Action::ZoomAll | Action::ResizeColMax => range = Some(None),
            Action::ToggleSelectRow
            | Action::SelectRow
            | Action::UnselectRow
            | Action::SubmitRow => {
                let cursor = v.cursor;
                // a GeoJSON map: the shapes with a point in the box
                let touched: Option<Vec<u64>> = (v.shapes.as_ref()).map(|sh| {
                    sh.shapes.iter().filter(|s| s.touches(cursor)).map(|s| s.rid).collect()
                });
                let Some(p) = self.sheets.iter().find(|p| p.id == parent).cloned() else {
                    self.toast = Some("plot: its sheet was closed".into());
                    return true;
                };
                let a = a.clone();
                let new = self.sheets.alloc_id();
                self.spawn_job("plot", move || {
                    let rids = match touched {
                        Some(rids) => rids,
                        None => Sheet::rids_in_box(&p, &x, &ys, cursor)?,
                    };
                    Ok(match a {
                        Action::SubmitRow => {
                            JobDone::PushSheet(Box::new(Sheet::box_from(&p, new, rids)?))
                        }
                        a => JobDone::SelectIn {
                            sheet: p.id,
                            op: match a {
                                Action::UnselectRow => crate::action::SelOp::Unselect,
                                _ => crate::action::SelOp::Select,
                            },
                            rids,
                        },
                    })
                });
                return true;
            }
            _ => return false,
        }
        // a GeoJSON map holds its shapes: a zoom only moves the view
        if let (Some(range), Some(sh)) = (range, &v.shapes) {
            if range.is_none() {
                let [x, y] = sh.fit;
                let (w, h) = ((x[1] - x[0]) / 8.0, (y[1] - y[0]) / 8.0);
                (v.x, v.y, v.cursor) = (x, y, [x[0] + 3.5 * w, y[0] + 3.5 * h, w, h]);
            }
            return true;
        }
        if let Some(range) = range {
            let snapshot = (*v.parent).clone();
            let p = self.sheets.iter().find(|p| p.id == parent).cloned();
            let p = p.unwrap_or(snapshot);
            self.spawn_job(style.cmd(), move || {
                let fresh = match &style {
                    PlotStyle::Map => Sheet::map_from(&p, id, &x, &ys[0], &by, dots, range)?,
                    PlotStyle::Shapes => unreachable!("a GeoJSON map doesn't bin again"),
                    style => {
                        let r = range.map(|r| r[0]);
                        Sheet::plot_from(&p, id, &x, &ys, &by, top, style.clone(), bins, r)?
                    }
                };
                Ok(JobDone::Rebinned(Box::new(fresh), range.is_none()))
            });
        }
        true
    }

    /// `:plot`, `:line`: bin the view in the background, push the plot sheet.
    pub(super) fn plot(
        &mut self,
        x: String,
        ys: Vec<String>,
        by: Vec<String>,
        top: u32,
        style: PlotStyle,
    ) {
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        self.spawn_job(style.cmd(), move || {
            let s = Sheet::plot_from(&parent, id, &x, &ys, &by, top, style, bins, None)?;
            Ok(JobDone::PushSheet(Box::new(s)))
        });
    }

    /// Keys on a bar sheet (S-86 §5): the cursor bar moves along the bars
    /// and the view follows it; `+` `-` zoom, `_` fits the bars again.
    /// Whether it took `a`.
    pub(super) fn bars_dispatch(&mut self, a: &Action) -> bool {
        let area = self.sheet_area;
        let s = self.sheets.active_mut();
        let Origin::Bars { horizontal, .. } = s.origin else { return false };
        let Some(fit) = crate::widget::bars_fit(s, area) else { return false };
        let last = fit.n.saturating_sub(1);
        let by = |count: &Option<usize>| count.unwrap_or(1);
        let cursor = s.view.row_cursor;
        let cursor = match (a, horizontal) {
            (Action::CursorLeft { count }, false) | (Action::CursorUp { count }, true) => {
                cursor.saturating_sub(by(count))
            }
            (Action::CursorRight { count }, false) | (Action::CursorDown { count }, true) => {
                (cursor + by(count)).min(last)
            }
            (Action::GotoLeftmost, false) | (Action::GotoTop, true) => 0,
            (Action::GotoRightmost, false) | (Action::GotoBottom, true) => last,
            // `+` `-` `_`, as on a plot
            (Action::StartAggregateInput { .. }, _) => {
                s.state.bar_width = Some(fit.width.saturating_add(1));
                cursor
            }
            (Action::HideCol, _) => {
                s.state.bar_width = Some(fit.width.saturating_sub(1).max(1));
                cursor
            }
            (Action::ResizeColMax | Action::ZoomAll, _) => {
                s.state.bar_width = None;
                cursor
            }
            _ => return false,
        };
        s.view.row_cursor = cursor;
        if let Some(fit) = crate::widget::bars_fit(s, area) {
            s.view.row_offset = fit.first;
        }
        true
    }

    /// The status line on a bar sheet: the cursor bar, its values, and the
    /// bars in view.
    pub(super) fn bars_status(&self) -> Option<String> {
        let s = self.sheets.active();
        let Origin::Bars { label, values, horizontal, .. } = &s.origin else { return None };
        let fit = crate::widget::bars_fit(s, self.sheet_area)?;
        let df = s.window()?;
        let i = s.view.row_cursor.min(fit.n.saturating_sub(1));
        let cell = |c: &str| {
            let v = df.column(c).ok().and_then(|c| c.get(i).ok());
            v.map_or_else(String::new, |v| crate::sheet::any_text(&v))
        };
        let mut parts = vec![cell(label)];
        parts.extend(values.iter().map(|v| cell(v)));
        let keys = if *horizontal { "j k" } else { "h l" };
        let last = (fit.first + fit.fit).min(fit.n);
        Some(format!(
            " {} · {} of {} · bars {}–{last} of {} · {keys} move · + - zoom · _ fit",
            parts.join(" · "),
            i + 1,
            fit.n,
            fit.first + 1,
            fit.n
        ))
    }

    /// `:qq` (S-76): the cursor column's QQ table, and its plot on top.
    pub(super) fn qq(&mut self) {
        let Some(column) = self.current_column_name() else { return };
        let parent = self.sheets.active().clone();
        let (table, plot) = (self.sheets.alloc_id(), self.sheets.alloc_id());
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        self.spawn_job("qq", move || {
            let t = Sheet::qq_from(&parent, table, &column)?;
            let ys = [column, crate::sheet::QQ_FIT.to_string()];
            let (x, style) = (crate::sheet::QQ_X, PlotStyle::Points);
            let top = crate::sheet::TOP_GROUPS;
            let p = Sheet::plot_from(&t, plot, x, &ys, &[], top, style, bins, None)?;
            Ok(JobDone::PushSheets(vec![t, p], Vec::new()))
        });
    }

    /// `:map` (S-71 §3): bin the view on the screen's braille dots, push the map.
    pub(super) fn map(&mut self, lon: String, lat: String, by: Vec<String>) {
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        let dots = self.map_dots();
        self.spawn_job("map", move || {
            let s = Sheet::map_from(&parent, id, &lon, &lat, &by, dots, None)?;
            Ok(JobDone::PushSheet(Box::new(s)))
        });
    }

    /// The plot area in braille dots: 2 per column, 4 per row.
    /// `.` / `g.` on a GeoJSON sheet (S-96): a map of the cursor row's
    /// geometry, or of every row's; the cursor column labels each shape, the
    /// first key column colours them. `false`: not a GeoJSON sheet.
    fn shapes(&mut self, all: bool) -> bool {
        let s = self.sheets.active();
        let Some(geometry) =
            (s.source.geo.as_ref()).and_then(|g| g.geometry.clone()).filter(|g| s.has_column(g))
        else {
            return false;
        };
        let only = match all {
            true => None,
            false => match s.window_rids().get(s.view.row_cursor) {
                Some(rid) => Some(*rid),
                None => return true,
            },
        };
        let label = self.current_column_name().filter(|c| *c != geometry);
        let by: Vec<String> = s.view.keys.iter().take(1).cloned().collect();
        let parent = s.clone();
        let id = self.sheets.alloc_id();
        let dots = self.map_dots();
        self.spawn_job("map", move || {
            let m = Sheet::shapes_from(&parent, id, &geometry, only, label.as_deref(), &by, dots)?;
            Ok(JobDone::PushSheet(Box::new(m)))
        });
        true
    }

    fn map_dots(&self) -> [u32; 2] {
        let rows = u32::try_from(self.viewport_rows.max(4)).unwrap_or(u32::MAX);
        [u32::from(self.viewport_cols.max(10)) * 2, rows * 4]
    }
}
