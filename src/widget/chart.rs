//! Bar and plot sheets drawn as charts (S-23 C).

use super::*;

/// A `:hist` / `:bar` sheet (S-23 C2): a bar per row, labelled.
pub struct BarsWidget<'a> {
    pub sheet: &'a Sheet,
    pub theme: &'a Theme,
}

impl Widget for BarsWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        use ratatui::layout::Direction;
        use ratatui::widgets::{Bar, BarChart};
        let (crate::sheet::Origin::Bars { label, value, horizontal, .. }, Some(df)) =
            (&self.sheet.origin, self.sheet.window())
        else {
            return;
        };
        let (Ok(l), Ok(v)) = (df.column(label), df.column(value)) else {
            return;
        };
        let v = v.cast(&DataType::UInt64).ok();
        let v = v.as_ref().and_then(|c| c.u64().ok());
        let n = df.height();
        let bars: Vec<Bar> = (0..n)
            .map(|i| {
                let text = l.get(i).map_or_else(|_| String::new(), |a| display_av(&a));
                Bar::with_label(text, v.and_then(|v| v.get(i)).unwrap_or(0))
            })
            .collect();
        let th = self.theme;
        let chart = BarChart::new(bars)
            .bar_style(Style::default().fg(th.num_fg))
            .value_style(Style::default().fg(th.header_bg).bg(th.num_fg))
            .label_style(Style::default().fg(th.header_fg));
        let chart = match horizontal {
            // one row per value, most common first, as many as fit
            true => chart.direction(Direction::Horizontal).bar_width(1).bar_gap(0),
            // bins share the width
            false => {
                let w = (area.width as usize / n.max(1)).max(2) as u16;
                chart.bar_width(w - 1).bar_gap(1)
            }
        };
        chart.render(area, buf);
    }
}

/// A `:plot` sheet (S-23 C1): its binned rows as a braille scatter, axes from
/// the data's range, a legend per y.
pub struct PlotWidget<'a> {
    pub sheet: &'a Sheet,
    pub theme: &'a Theme,
}

impl Widget for PlotWidget<'_> {
    /// Braille points on a `Canvas` over the plot's view, the cursor box on
    /// top; y labels left, x labels below, the legend top left.
    fn render(self, area: Rect, buf: &mut Buffer) {
        use ratatui::symbols::Marker;
        use ratatui::widgets::canvas::{Canvas, Points, Rectangle};
        let (crate::sheet::Origin::Plot { x, ys, .. }, Some(df), Some(v)) =
            (&self.sheet.origin, self.sheet.window(), self.sheet.state.plot.as_ref())
        else {
            return;
        };
        let th = self.theme;
        let palette = [
            th.num_fg,
            th.date_fg,
            th.bool_true_fg,
            th.bool_false_fg,
            th.toast_fg,
            th.titlebar_left_bg,
        ];
        let num = crate::sheet::stat_num;
        let ylabels = [num(v.y[1]), num((v.y[0] + v.y[1]) / 2.0), num(v.y[0])];
        let lw = ylabels.iter().map(|l| l.width()).max().unwrap_or(0) as u16;
        if area.width <= lw + 2 || area.height < 3 {
            return;
        }
        let plot = Rect {
            x: area.x + lw + 1,
            y: area.y,
            width: area.width - lw - 1,
            height: area.height - 1,
        };
        let label = Style::default().fg(th.dtype_badge_fg);
        let rows = [plot.y, plot.y + plot.height / 2, plot.y + plot.height - 1];
        for (l, y) in ylabels.iter().zip(rows) {
            buf.set_string(area.x + lw - l.width() as u16, y, l, label);
        }
        for y in plot.y..plot.y + plot.height {
            buf.set_string(plot.x - 1, y, "│", label);
        }
        // x labels in the column's own type: dates read as dates
        let dtype = df.column(x).map_or(DataType::Float64, |c| c.dtype().clone());
        let xtext = |f: f64| {
            let v = match &dtype {
                DataType::Date => AnyValue::Date(f.round() as i32),
                DataType::Datetime(u, _) => AnyValue::Datetime(f.round() as i64, *u, None),
                _ => return crate::sheet::stat_num(f),
            };
            crate::sheet::any_text(&v)
        };
        let (left, right) = (xtext(v.x[0]), xtext(v.x[1]));
        let by = area.y + area.height - 1;
        buf.set_string(plot.x, by, &left, label);
        let rx = (plot.x + plot.width).saturating_sub(right.width() as u16);
        buf.set_string(rx.max(plot.x + left.width() as u16 + 1), by, &right, label);
        let mid = format!(" {x} ");
        let mx = plot.x + plot.width.saturating_sub(mid.width() as u16) / 2;
        buf.set_string(mx, by, &mid, label.add_modifier(Modifier::BOLD));
        let pts = crate::sheet::plot_points(df, x, ys);
        let [x0, y0, w, h] = v.cursor;
        Canvas::default()
            .marker(Marker::Braille)
            .x_bounds(v.x)
            .y_bounds(v.y)
            .paint(|ctx| {
                for (i, p) in pts.iter().enumerate() {
                    ctx.draw(&Points { coords: p, color: palette[i % palette.len()].into() });
                }
                ctx.layer();
                ctx.draw(&Rectangle {
                    x: x0,
                    y: y0,
                    width: w,
                    height: h,
                    color: th.cell_cursor_bg.into(),
                });
            })
            .render(plot, buf);
        // legend: one colored name per y
        let mut lx = plot.x + 1;
        for (i, y) in ys.iter().enumerate() {
            let t = format!("■ {y} ");
            if lx + t.width() as u16 > plot.x + plot.width {
                break;
            }
            buf.set_string(lx, plot.y, &t, Style::default().fg(palette[i % palette.len()]));
            lx += t.width() as u16;
        }
    }
}
