//! Plot sheets (S-23 C): keys that move and zoom the chart.

use super::*;
use crate::action::{PlotArg, PlotCmd, PlotRows};
use crate::sheet::{PlotAxis, axis_arg, axis_exact, axis_value};

/// Which rows a plot bins again.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Bins {
    /// Those in view, if the frame doesn't cover them.
    Moved,
    /// Those in view, as the source has them now.
    Again,
    /// All of them; the view then fits them.
    Fit,
}

impl App {
    /// `.` / `g.`: x is the first key column holding numbers or dates; the
    /// first other key column splits the series by its values (VisiData's
    /// rule: categorical keys pick the color). `style`: points, or a line
    /// (`:line-column`, S-64).
    pub(super) fn plot_keys(&mut self, all: bool, style: PlotStyle) {
        if style == PlotStyle::Points && self.shapes(all) {
            return;
        }
        let ys = (!all).then(|| self.current_column_name().into_iter().collect());
        self.plot_against_keys(self.sheets.active().id, ys, style);
    }

    /// Plot the columns `ys` of `sheet` against its key columns, as
    /// [`Self::plot_keys`]; `None`: each numeric column that isn't a key.
    pub(super) fn plot_against_keys(
        &mut self,
        sheet: SheetId,
        ys: Option<Vec<String>>,
        style: PlotStyle,
    ) {
        let Some(s) = self.sheets.iter().find(|s| s.id == sheet) else {
            self.fail("that sheet was closed".into());
            return;
        };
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
                self.fail("no numeric key column; set type with `#` `%` or `@`".into());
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
        let ys: Vec<String> = match ys {
            Some(ys) => ys,
            None => df
                .columns()
                .iter()
                .filter(|c| {
                    c.dtype().is_primitive_numeric() && !s.view.keys.contains(&c.name().to_string())
                })
                .map(|c| c.name().to_string())
                .collect(),
        };
        self.plot_of(s.clone(), x, ys, by, crate::sheet::TOP_GROUPS, style);
    }

    /// Commands on a plot sheet (S-23 C3/C4, S-102; VisiData's canvas). The
    /// box moves, resizes and zooms; the row commands act on the source's
    /// rows in it. A command that would act on the hidden bin table is
    /// refused. `false`: `a` means what it means on every sheet.
    pub(super) fn plot_dispatch(&mut self, a: &Action) -> bool {
        if self.plot_command(a.on_plot().as_ref().unwrap_or(a)) {
            return true;
        }
        if a.allowed_on_plot() {
            return false;
        }
        self.fail(format!("{}: not on a plot", a.command_name()));
        true
    }

    /// Run `a` if it has a meaning of its own on a plot.
    fn plot_command(&mut self, a: &Action) -> bool {
        let (cols, rows) = (f64::from(self.viewport_cols.max(1)), self.viewport_rows.max(1) as f64);
        let dots = self.map_dots();
        let s = self.sheets.active_mut();
        let is_map =
            matches!(s.origin, Origin::Plot { style: PlotStyle::Map | PlotStyle::Shapes, .. });
        let Some(v) = s.state.plot.as_mut() else { return false };
        let n = |c: &Option<usize>| c.unwrap_or(1) as f64;
        let before = [v.x, v.y];
        match a {
            Action::CursorLeft { count } => v.step(-n(count), 0.0),
            Action::CursorRight { count } => v.step(n(count), 0.0),
            Action::CursorUp { count } => v.step(0.0, n(count)),
            Action::CursorDown { count } => v.step(0.0, -n(count)),
            Action::PlotResize { wider, taller } => v.resize_cursor(*wider, *taller, cols, rows),
            // H L, as VisiData's canvas
            Action::SlideCol { by: by @ (-1 | 1) } => v.resize_cursor(*by as i8, 0, cols, rows),
            Action::OnPlot(PlotCmd::ScaleBox { wide, tall }) => {
                v.scale_cursor(*wide, *tall, cols, rows)
            }
            Action::OnPlot(PlotCmd::Nudge { right, up }) => v.nudge(*right, *up, cols, rows),
            Action::OnPlot(PlotCmd::Labels) => {
                let on = (!self.theme.graph_labels).to_string();
                let r = self.set_option("disp_graph_labels", Some(&on));
                self.report(r);
                return true;
            }
            Action::OnPlot(PlotCmd::FitY) => {
                if is_map {
                    self.fail(format!("{}: not on a map", a.command_name()));
                    return true;
                }
                v.fit_y = true;
            }
            Action::OnPlot(PlotCmd::Toggle(n)) => {
                match v.series.get(usize::from(*n).saturating_sub(1)).cloned() {
                    Some(s) if !v.hidden.remove(&s) => _ = v.hidden.insert(s),
                    Some(_) => {}
                    None => self.fail(format!("{}: no series {n}", a.command_name())),
                }
                return true;
            }
            Action::OnPlot(PlotCmd::EraseLines(axis)) => {
                if is_map {
                    self.fail(format!("{}: not on a map", a.command_name()));
                } else {
                    v.lines_mut(*axis).clear();
                }
                return true;
            }
            Action::OnPlot(PlotCmd::Rows { what, visible }) => {
                self.plot_rows(*what, *visible);
                return true;
            }
            Action::OnPlot(PlotCmd::Set { what, text }) => {
                match self.plot_set(*what, text) {
                    Ok(()) => self.bin_plot(Bins::Moved),
                    Err(e) => self.fail(format!("{}: {e}", what.name())),
                }
                return true;
            }
            Action::GotoLeftmost => v.to_edge(-1, 0),
            Action::GotoRightmost => v.to_edge(1, 0),
            Action::GotoTop => v.to_edge(0, 1),
            Action::GotoBottom => v.to_edge(0, -1),
            Action::PageDown => v.page(-1.0),
            Action::PageUp => v.page(1.0),
            Action::Refresh => {
                self.bin_plot(Bins::Again);
                return true;
            }
            Action::StartAggregateInput { .. } => v.zoom(0.5),
            Action::HideCol => v.zoom(2.0),
            // `zz` scrolls a sheet; on a plot it zooms (VisiData Canvas)
            Action::ZoomCursor | Action::ScrollTo { at: 1 } => v.zoom_to_cursor(),
            // `_`: resize-col-max on a sheet, zoom-all on a plot (VisiData)
            Action::ZoomAll | Action::ResizeColMax => {
                match v.shapes.as_ref().map(|sh| sh.fit) {
                    Some([x, y]) => v.show(x, y),
                    None => self.bin_plot(Bins::Fit),
                }
                return true;
            }
            _ => return false,
        }
        if [v.x, v.y] != before || v.fit_y {
            v.hold_aspect(dots, None);
            self.bin_plot(Bins::Moved);
        }
        true
    }

    /// Set `what` of the active plot from `text`. No text: open the ex line
    /// with what it is now.
    fn plot_set(&mut self, what: PlotArg, text: &str) -> Result<(), String> {
        let dots = self.map_dots();
        let s = self.sheets.active_mut();
        let Origin::Plot { x, style, .. } = &s.origin else { return Ok(()) };
        if matches!(style, PlotStyle::Map | PlotStyle::Shapes) {
            return Err("not on a map".into());
        }
        // y is a number on every plot
        let number = DataType::Float64;
        let xtype = s.window().and_then(|w| Some(w.column(x).ok()?.dtype().clone()));
        let xtype = xtype.unwrap_or(number.clone());
        let Some(v) = s.state.plot.as_mut() else { return Ok(()) };
        let axis_type = |axis: PlotAxis| if axis == PlotAxis::X { &xtype } else { &number };
        if text.is_empty() {
            let range = |[lo, hi]: [f64; 2], t: &DataType| {
                format!("{} {}", axis_arg(lo, t, hi - lo), axis_arg(hi, t, hi - lo))
            };
            let now = match what {
                PlotArg::RangeX => range(v.x, &xtype),
                PlotArg::RangeY => range(v.y, &number),
                PlotArg::Aspect => v.aspect.to_string(),
                PlotArg::DrawLines(axis) => {
                    let [lo, hi] = v.box_ranges()[axis as usize];
                    axis_arg((lo + hi) / 2.0, axis_type(axis), hi - lo)
                }
                PlotArg::EraseLinesAt(axis) => match v.lines_mut(axis).first() {
                    Some(at) => axis_exact(*at, axis_type(axis)),
                    None => return Err("no reference lines".into()),
                },
            };
            self.start_input(Prompt::Ex);
            if let Some((_, line)) = self.input.as_mut() {
                line.set(&format!("{} {now}", what.name()));
            }
            return Ok(());
        }
        let range = |t: &DataType| {
            let [lo, hi] = text.split_whitespace().collect::<Vec<_>>()[..] else {
                return Err("needs <min> <max>, separated by a space".into());
            };
            match (axis_value(lo, t)?, axis_value(hi, t)?) {
                (a, b) if a < b => Ok([a, b]),
                _ => Err(format!("{lo} is not less than {hi}")),
            }
        };
        let values = |t: &DataType| -> Result<Vec<f64>, String> {
            text.split_whitespace().map(|w| axis_value(w, t)).collect()
        };
        let fixed = match what {
            PlotArg::RangeX => {
                v.show_x(range(&xtype)?);
                Some(PlotAxis::X)
            }
            PlotArg::RangeY => {
                v.show_y(range(&number)?);
                Some(PlotAxis::Y)
            }
            PlotArg::Aspect => {
                let ratio = axis_value(text, &number)?;
                if ratio < 0.0 {
                    return Err("the ratio is 0 (off) or more".into());
                }
                v.aspect = ratio;
                None
            }
            PlotArg::DrawLines(axis) => {
                let at = values(axis_type(axis))?;
                let lines = v.lines_mut(axis);
                for x in at {
                    if !lines.contains(&x) {
                        lines.push(x);
                    }
                }
                return Ok(());
            }
            PlotArg::EraseLinesAt(axis) => {
                let at = values(axis_type(axis))?;
                let lines = v.lines_mut(axis);
                let missing = text.split_whitespace().zip(&at).filter(|(_, x)| !lines.contains(x));
                let missing: Vec<&str> = missing.map(|(w, _)| w).collect();
                lines.retain(|x| !at.contains(x));
                if !missing.is_empty() {
                    self.toast = Some(format!("no reference line at {}", missing.join(" ")));
                }
                return Ok(());
            }
        };
        v.hold_aspect(dots, fixed);
        Ok(())
    }

    /// Bin `what` of the active plot in the background, if its view needs it.
    /// The last view wins: a new bin job drops an older one.
    fn bin_plot(&mut self, what: Bins) {
        const LABEL: &str = "bins";
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        let dots = self.map_dots();
        let s = self.sheets.active();
        let id = s.id;
        let (Origin::Plot { parent, x, ys, by, top, style }, Some(v)) =
            (s.origin.clone(), s.state.plot.as_ref())
        else {
            return;
        };
        let needed = what != Bins::Moved || v.fit_y || v.needs_bins(&style);
        // a job in flight still lands: it may bin rows that changed, and
        // `rebinned` then asks for the view again
        if !needed {
            return;
        }
        let range = (what != Bins::Fit).then_some([v.x, v.y]);
        let shapes = v.shapes.clone();
        let p = self.sheets.iter().find(|p| p.id == parent).unwrap_or(&v.parent).clone();
        self.busy.retain(|j| {
            let older = j.sheet_id == id && j.label == LABEL;
            if older {
                j.abort.abort();
            }
            !older
        });
        self.spawn_job(LABEL, move || {
            let fresh = match (&style, shapes) {
                (PlotStyle::Map, _) => Sheet::map_from(&p, id, &x, &ys[0], &by, dots, range)?,
                (PlotStyle::Shapes, Some(sh)) => {
                    Sheet::shapes_from(&p, id, &x, sh.only, sh.label.as_deref(), &by, dots)?
                }
                (style, _) => {
                    let r = range.map(|r| r[0]);
                    Sheet::plot_from(&p, id, &x, &ys, &by, top, style.clone(), bins, r)?
                }
            };
            Ok(JobDone::Rebinned(Box::new(fresh), what))
        });
    }

    /// The bins of [`Self::bin_plot`] landed: the plot keeps its view, unless
    /// it asked to fit them.
    pub(super) fn rebinned(&mut self, fresh: Sheet, what: Bins) {
        let dots = self.map_dots();
        let id = fresh.id;
        let Some(s) = self.sheets.find_by_id_mut(id) else { return };
        let Origin::Plot { x, .. } = &s.origin else { return };
        let (Some(v), Some(new)) = (s.state.plot.as_mut(), fresh.state.plot.as_ref()) else {
            return;
        };
        v.binned = new.binned;
        v.series.clone_from(&new.series);
        v.shapes.clone_from(&new.shapes);
        v.parent.clone_from(&new.parent);
        let fit_y = std::mem::take(&mut v.fit_y);
        let mut empty = false;
        if what == Bins::Fit {
            v.show(new.x, new.y);
            v.hold_aspect(dots, None);
        } else if fit_y {
            match fresh.window().and_then(|w| v.y_in_view(w, x)) {
                Some(y) => {
                    v.show_y(y);
                    v.hold_aspect(dots, Some(PlotAxis::Y));
                }
                None => empty = true,
            }
        }
        // the window holds every bin: a map has a row per dot and group
        let rows = fresh.window().map_or(0, |w| w.height());
        s.view.window_rows = s.view.window_rows.max(u32::try_from(rows).unwrap_or(u32::MAX));
        s.plan = fresh.plan;
        s.invalidate(crate::sheet::Reason::Plan);
        self.spawn_materialize_for(id);
        if empty {
            self.fail("zoom-all-y: no points in the x range in view".into());
        }
        // an aspect changes the other axis
        if self.sheets.active().id == id {
            self.bin_plot(Bins::Moved);
        }
    }

    /// Run `what` on the source sheet's rows with a point in the cursor box, or
    /// in the view.
    fn plot_rows(&mut self, what: PlotRows, visible: bool) {
        let s = self.sheets.active();
        let plot = s.id;
        let origin = s.origin.clone();
        let (Origin::Plot { parent, .. }, Some(v)) = (&origin, s.state.plot.as_ref()) else {
            return;
        };
        let (parent, hidden) = (*parent, v.hidden.clone());
        let area = if visible { [v.x, v.y] } else { v.box_ranges() };
        // a GeoJSON map: the shapes with a point there
        let touched: Option<Vec<u64>> = (v.shapes.as_ref()).map(|sh| {
            let there = sh.shapes.iter().filter(|s| !v.is_hidden(s.group) && s.touches(area));
            there.map(|s| s.rid).collect()
        });
        let Some(p) = self.sheets.iter().find(|p| p.id == parent).cloned() else {
            self.fail("plot: its sheet was closed".into());
            return;
        };
        if let (PlotRows::Delete, Err(e)) = (what, p.editable()) {
            self.fail(e);
            return;
        }
        let new = self.sheets.alloc_id();
        self.spawn_job("plot", move || {
            let rids = match touched {
                Some(rids) => rids,
                None => Sheet::rids_in(&p, &origin, &hidden, area)?,
            };
            Ok(match what {
                PlotRows::Open => JobDone::PushSheet(Box::new(Sheet::box_from(&p, new, rids)?)),
                PlotRows::Select(op) => JobDone::SelectIn { sheet: p.id, op, rids },
                PlotRows::Delete => JobDone::DeleteIn { sheet: p.id, rids, plot },
            })
        });
    }

    /// The rows of [`PlotRows::Delete`] are known: delete them from `sheet`
    /// and bin `plot` again.
    // ponytail: a plot the user left while the rows were looked up keeps its
    // old bins until `<C-r>`
    pub(super) fn delete_in(&mut self, sheet: SheetId, rids: Vec<u64>, plot: SheetId) {
        let Some(s) = self.sheets.find_by_id_mut(sheet) else { return };
        if rids.is_empty() {
            self.fail("no rows there".into());
            return;
        }
        match s.delete_rows(rids) {
            Ok(n) => {
                let rows = if n == 1 { "row" } else { "rows" };
                self.toast = Some(format!("deleted {} {rows} in {}", grouped(n as u64), s.name));
                self.spawn_materialize_for(sheet);
                if self.sheets.active().id == plot {
                    self.bin_plot(Bins::Again);
                }
            }
            Err(e) => self.fail(e),
        }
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
        self.plot_of(self.sheets.active().clone(), x, ys, by, top, style);
    }

    /// [`Self::plot`] of the view of `parent`.
    fn plot_of(
        &mut self,
        parent: Sheet,
        x: String,
        ys: Vec<String>,
        by: Vec<String>,
        top: u32,
        style: PlotStyle,
    ) {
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

    /// The plot area in braille dots: 2 per column, 4 per row.
    fn map_dots(&self) -> [u32; 2] {
        let rows = u32::try_from(self.viewport_rows.max(4)).unwrap_or(u32::MAX);
        [u32::from(self.viewport_cols.max(10)) * 2, rows * 4]
    }
}
