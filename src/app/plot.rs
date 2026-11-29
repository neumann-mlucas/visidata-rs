//! Plot sheets (S-23 C): keys that move and zoom the chart.

use super::*;

impl App {
    /// `.` / `g.`: x is the first key column holding numbers or dates (VisiData's rule).
    pub(super) fn plot_keys(&mut self, all: bool) {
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
        self.plot(x, ys);
    }

    /// Keys on a plot sheet (S-23 C3/C4, VisiData's canvas): `hjkl` move the
    /// cursor box by its size, `HJKL` resize it, `+` `-` zoom around it, `_`
    /// fits, `zz` zooms to it; `s` `u` (un)select the parent's rows in it,
    /// `Enter` opens them. `false`: not a plot key.
    pub(super) fn plot_dispatch(&mut self, a: &Action) -> bool {
        let (cols, rows) = (f64::from(self.viewport_cols.max(1)), self.viewport_rows.max(1) as f64);
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        let s = self.sheets.active_mut();
        let id = s.id;
        let (Origin::Plot { parent, x, ys }, Some(v)) = (s.origin.clone(), s.state.plot.as_mut())
        else {
            return false;
        };
        let n = |c: &Option<usize>| c.unwrap_or(1) as f64;
        let mut range = None; // Some: bin again, `None` inside: fit all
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
                range = Some(Some(v.x));
            }
            Action::HideCol => {
                v.zoom(2.0);
                range = Some(Some(v.x));
            }
            // `zz` scrolls a sheet; on a plot it zooms (VisiData Canvas)
            Action::ZoomCursor | Action::ScrollTo { at: 1 } => {
                v.zoom_to_cursor();
                range = Some(Some(v.x));
            }
            // `_`: resize-col-max on a sheet, zoom-all on a plot (VisiData)
            Action::ZoomAll | Action::ResizeColMax => range = Some(None),
            Action::ToggleSelectRow
            | Action::SelectRow
            | Action::UnselectRow
            | Action::SubmitRow => {
                let cursor = v.cursor;
                let Some(p) = self.sheets.iter().find(|p| p.id == parent).cloned() else {
                    self.toast = Some("plot: its sheet was closed".into());
                    return true;
                };
                let a = a.clone();
                let new = self.sheets.alloc_id();
                self.spawn_job("plot", move || {
                    let rids = Sheet::rids_in_box(&p, &x, &ys, cursor)?;
                    Ok(match a {
                        Action::SubmitRow => {
                            JobDone::PushSheet(Box::new(Sheet::box_from(&p, new, rids)?))
                        }
                        a => JobDone::SelectIn {
                            sheet: p.id,
                            select: !matches!(a, Action::UnselectRow),
                            rids,
                        },
                    })
                });
                return true;
            }
            _ => return false,
        }
        if let Some(range) = range {
            let snapshot = (*v.parent).clone();
            let p = self.sheets.iter().find(|p| p.id == parent).cloned();
            let p = p.unwrap_or(snapshot);
            self.spawn_job("plot", move || {
                let fresh = Sheet::plot_from(&p, id, &x, &ys, bins, range)?;
                Ok(JobDone::Rebinned(Box::new(fresh), range.is_none()))
            });
        }
        true
    }

    /// `:plot`: bin the view in the background, push the plot sheet.
    pub(super) fn plot(&mut self, x: String, ys: Vec<String>) {
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        let bins = u32::from(self.viewport_cols.max(10)) * 2;
        self.spawn_job("plot", move || {
            Ok(JobDone::PushSheet(Box::new(Sheet::plot_from(&parent, id, &x, &ys, bins, None)?)))
        });
    }
}
