//! Bar and plot sheets drawn as charts (S-23 C).

use super::*;

/// The series colors of a chart, in legend order.
fn palette(th: &Theme) -> [crate::style::Color; 6] {
    [th.num_fg, th.date_fg, th.bool_true_fg, th.bool_false_fg, th.toast_fg, th.titlebar_left_bg]
}

/// `names` in their colors along the top row of `area`, as many as fit.
fn legend(buf: &mut Buffer, area: Rect, names: &[(String, crate::style::Color)]) {
    let mut lx = area.x + 1;
    for (name, color) in names {
        let t = format!("■ {name} ");
        if lx + t.width() as u16 > area.x + area.width {
            break;
        }
        buf.set_string(lx, area.y, &t, Style::default().fg(*color));
        lx += t.width() as u16;
    }
}

/// A `:hist` / `:bar` sheet (S-23 C2): a bar per row, labelled.
pub struct BarsWidget<'a> {
    pub sheet: &'a Sheet,
    pub theme: &'a Theme,
}

impl Widget for BarsWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        use ratatui::layout::Direction;
        use ratatui::widgets::BarGroup;
        use ratatui::widgets::{Bar, BarChart};
        let (crate::sheet::Origin::Bars { label, values, horizontal, .. }, Some(df)) =
            (&self.sheet.origin, self.sheet.window())
        else {
            return;
        };
        let Ok(l) = df.column(label) else { return };
        let n = df.height();
        let th = self.theme;
        let colors = palette(th);
        // f64 per value column; counts are whole and draw as themselves,
        // other values scale to 0..=10_000 and show their own text
        let cols: Vec<Vec<f64>> = (values.iter())
            .map(|v| {
                let c = df.column(v).ok().and_then(|c| c.cast(&DataType::Float64).ok());
                let c = c.as_ref().and_then(|c| c.f64().ok().cloned());
                (0..n).map(|i| c.as_ref().and_then(|c| c.get(i)).unwrap_or(0.0)).collect()
            })
            .collect();
        let all = || cols.iter().flatten().copied();
        let whole = all().all(|v| v >= 0.0 && v.fract() == 0.0);
        let top = all().map(f64::abs).fold(0.0, f64::max).max(f64::MIN_POSITIVE);
        let bar = |v: f64, color: crate::style::Color| {
            let b = match whole {
                true => Bar::default().value(v as u64),
                false => Bar::default()
                    .value((v.abs() / top * 10_000.0).round() as u64)
                    .text_value(crate::sheet::stat_num(v)),
            };
            let color = if v < 0.0 { th.bool_false_fg } else { color };
            b.style(Style::default().fg(color))
        };
        // a label takes at most a third of the width, so long names leave room
        let most = (area.width / 3).max(2) as usize;
        let text = |i: usize| {
            let t = l.get(i).map_or_else(|_| String::new(), |a| display_av(&a));
            match t.width() > most {
                true => take_width(t.chars(), most - 1).chain(['…']).collect(),
                false => t,
            }
        };
        let chart = match cols.len() {
            1 => BarChart::new(
                (0..n).map(|i| bar(cols[0][i], th.num_fg).label(text(i))).collect::<Vec<_>>(),
            ),
            k => {
                let groups: Vec<BarGroup> = (0..n)
                    .map(|i| {
                        let bars: Vec<Bar> =
                            (0..k).map(|j| bar(cols[j][i], colors[j % colors.len()])).collect();
                        BarGroup::new(bars).label(text(i))
                    })
                    .collect();
                let names: Vec<_> =
                    (values.iter().cloned()).zip(colors.iter().cycle().copied()).collect();
                let w = (area.width as usize / (n * (k + 1)).max(1)).max(1) as u16;
                let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
                BarChart::grouped(groups)
                    .bar_width(w)
                    .bar_gap(0)
                    .group_gap(1)
                    .value_style(Style::default().fg(th.header_bg).bg(th.num_fg))
                    .label_style(Style::default().fg(th.header_fg))
                    .render(body, buf);
                legend(buf, area, &names);
                return;
            }
        };
        let chart = chart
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
        use crate::sheet::PlotStyle;
        use ratatui::symbols::Marker;
        use ratatui::widgets::canvas::{Canvas, Line, Map, MapResolution, Points, Rectangle};
        let (crate::sheet::Origin::Plot { x, ys, style, .. }, Some(df), Some(v)) =
            (&self.sheet.origin, self.sheet.window(), self.sheet.state.plot.as_ref())
        else {
            return;
        };
        let th = self.theme;
        let palette = palette(th);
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
        let color = |i: usize| palette[i % palette.len()];
        // a map: the 6 biggest groups get a color, the rest one dim color
        let groups = match style {
            PlotStyle::Map { group } => crate::sheet::map_points(df, x, &ys[0], group.as_deref()),
            _ => Vec::new(),
        };
        let group_color = |i: usize| if i < palette.len() { color(i) } else { th.null_fg };
        let pts = match style {
            PlotStyle::Points => crate::sheet::plot_points(df, x, ys),
            _ => Vec::new(),
        };
        let lines = match style {
            PlotStyle::Line => crate::sheet::plot_lines(df, x, ys),
            _ => Vec::new(),
        };
        let [x0, y0, w, h] = v.cursor;
        Canvas::default()
            .marker(Marker::Braille)
            .x_bounds(v.x)
            .y_bounds(v.y)
            .paint(|ctx| {
                if matches!(style, PlotStyle::Map { .. }) {
                    let resolution = match v.x[1] - v.x[0] > 90.0 {
                        true => MapResolution::Low,
                        false => MapResolution::High,
                    };
                    ctx.draw(&Map { resolution, color: th.null_fg.into() });
                    ctx.layer();
                }
                for (i, g) in groups.iter().enumerate() {
                    ctx.draw(&Points { coords: &g.points, color: group_color(i).into() });
                }
                for (i, p) in pts.iter().enumerate() {
                    ctx.draw(&Points { coords: p, color: color(i).into() });
                }
                for (i, s) in lines.iter().enumerate() {
                    let c = color(i).into();
                    for &(x, lo, hi) in &s.spans {
                        ctx.draw(&Line { x1: x, y1: lo, x2: x, y2: hi, color: c });
                    }
                    for pair in s.path.windows(2) {
                        if let [Some((x1, y1)), Some((x2, y2))] = *pair {
                            ctx.draw(&Line { x1, y1, x2, y2, color: c });
                        }
                    }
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
        // legend: one colored name per y; a map: per group, if it has one
        let names: Vec<(String, crate::style::Color)> = match style {
            PlotStyle::Map { group: None } => Vec::new(),
            PlotStyle::Map { group: Some(_) } => {
                let mut names: Vec<_> = (groups.iter().take(palette.len()).enumerate())
                    .map(|(i, g)| {
                        let name = if g.name.is_empty() { "(blank)" } else { &g.name };
                        (name.to_string(), color(i))
                    })
                    .collect();
                if groups.len() > palette.len() {
                    names.push(("other".into(), th.null_fg));
                }
                names
            }
            _ => ys.iter().enumerate().map(|(i, y)| (y.clone(), color(i))).collect(),
        };
        legend(buf, plot, &names);
    }
}
