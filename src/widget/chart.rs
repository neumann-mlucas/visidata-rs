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

/// Where a bar sheet's bars go in an area (S-86 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarsFit {
    /// Each bar's size: cells across for vertical bars, rows for horizontal.
    pub width: u16,
    /// How many bars (groups, for several values) fit.
    pub fit: usize,
    /// The first bar in view: the sheet's row offset, moved so the cursor
    /// bar shows.
    pub first: usize,
    /// All the bars.
    pub n: usize,
}

/// The bars of `sheet` that fit in `area`, below the legend of a grouped
/// chart. Its `bar_width` is the zoom; `None` shares the area among the
/// bars, at least 2 cells or 1 row each. `None` when `sheet` is not a
/// loaded bar sheet.
pub fn bars_fit(sheet: &Sheet, area: Rect) -> Option<BarsFit> {
    let crate::sheet::Origin::Bars { values, horizontal, .. } = &sheet.origin else {
        return None;
    };
    let area = bars_body(area, values.len());
    let n = sheet.window()?.height();
    let k = values.len().max(1);
    let zoom = sheet.state.bar_width.map(|w| w.max(1));
    let across = |span: u16| (area.width / span.max(1)).max(1) as usize;
    let (width, fit) = match (horizontal, k) {
        (true, _) => {
            let w = zoom.unwrap_or(1);
            (w, (area.height / w).max(1) as usize)
        }
        // a bar and a gap
        (false, 1) => {
            let w = zoom.unwrap_or_else(|| (area.width / n.max(1) as u16).max(2) - 1);
            (w, across(w + 1))
        }
        // `k` bars and a gap per group
        (false, k) => {
            let k16 = k as u16;
            let w = zoom.unwrap_or_else(|| (area.width / (n * (k + 1)).max(1) as u16).max(1));
            (w, across(k16 * w + 1))
        }
    };
    let cursor = sheet.view.row_cursor.min(n.saturating_sub(1));
    let first = match sheet.view.row_offset.min(cursor) {
        f if cursor >= f + fit => cursor + 1 - fit,
        f => f,
    };
    // the view stays full at the last bar
    let first = first.min(n.saturating_sub(fit));
    Some(BarsFit { width, fit, first, n })
}

/// `area` without the legend row that a chart of `k` values has.
fn bars_body(area: Rect, k: usize) -> Rect {
    match k > 1 {
        true => Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area },
        false => area,
    }
}

/// A `:bar` sheet (S-23 C2, S-86 §5): a bar per row, labelled, from the
/// first bar in view; the cursor bar in the cursor color.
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
        let grouped = values.len() > 1;
        let body = bars_body(area, values.len());
        let Some(fit) = bars_fit(self.sheet, area) else { return };
        let n = df.height();
        let shown = fit.first..(fit.first + fit.fit).min(n);
        let cursor = self.sheet.view.row_cursor;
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
            let t: String = match t.width() > most {
                true => take_width(t.chars(), most - 1).chain(['…']).collect(),
                false => t,
            };
            let style = match i == cursor {
                true => Style::default().fg(th.header_cursor_fg).bg(th.header_cursor_bg),
                false => Style::default(),
            };
            ratatui::text::Line::styled(t, style)
        };
        let chart = match grouped {
            false => BarChart::new(
                (shown.clone())
                    .map(|i| {
                        let c = if i == cursor { th.cell_cursor_bg } else { th.num_fg };
                        bar(cols[0][i], c).label(text(i))
                    })
                    .collect::<Vec<_>>(),
            ),
            true => {
                let k = cols.len();
                let groups: Vec<BarGroup> = (shown.clone())
                    .map(|i| {
                        let bars: Vec<Bar> =
                            (0..k).map(|j| bar(cols[j][i], colors[j % colors.len()])).collect();
                        BarGroup::new(bars).label(text(i))
                    })
                    .collect();
                let names: Vec<_> =
                    (values.iter().cloned()).zip(colors.iter().cycle().copied()).collect();
                BarChart::grouped(groups)
                    .bar_width(fit.width)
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
            // one bar per `width` rows, most common first
            true => chart.direction(Direction::Horizontal).bar_width(fit.width).bar_gap(0),
            false => chart.bar_width(fit.width).bar_gap(1),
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
        let (crate::sheet::Origin::Plot { x, ys, by: groups_by, style, .. }, Some(df), Some(v)) =
            (&self.sheet.origin, self.sheet.window(), self.sheet.state.plot.as_ref())
        else {
            return;
        };
        let th = self.theme;
        let palette = palette(th);
        let num = crate::sheet::stat_num;
        if area.height < 3 {
            return;
        }
        // y labels: top, middle, bottom; with the grid, one per tick
        let height = area.height - 1;
        let row_of = |t: f64| {
            let f = (v.y[1] - t) / (v.y[1] - v.y[0]).max(f64::MIN_POSITIVE);
            (f * f64::from(height - 1)).round() as u16
        };
        let yticks: Vec<(String, u16)> = match th.graph_grid {
            true => (ticks(v.y[0], v.y[1], usize::from(height / 4).clamp(2, 8)).into_iter())
                .map(|t| (num(t), row_of(t)))
                .collect(),
            false => vec![
                (num(v.y[1]), 0),
                (num((v.y[0] + v.y[1]) / 2.0), height / 2),
                (num(v.y[0]), height - 1),
            ],
        };
        let lw = yticks.iter().map(|(l, _)| l.width()).max().unwrap_or(0) as u16;
        if area.width <= lw + 2 {
            return;
        }
        let plot = Rect { x: area.x + lw + 1, y: area.y, width: area.width - lw - 1, height };
        let label = Style::default().fg(th.dtype_badge_fg);
        for (l, dy) in &yticks {
            buf.set_string(area.x + lw - l.width() as u16, plot.y + dy, l, label);
        }
        for y in plot.y..plot.y + plot.height {
            buf.set_string(plot.x - 1, y, "│", label);
        }
        // x labels in the column's own type: dates read as dates
        let dtype = df.column(x).map_or(DataType::Float64, |c| c.dtype().clone());
        // past the dates chrono holds (a plot zoomed far out) the axis shows
        // the number: Polars panics on an out-of-range date (B18)
        let xtext = |f: f64| {
            let t = f.round();
            let v = match &dtype {
                DataType::Date if in_dates(t * 86_400.0, 1.0) => AnyValue::Date(t as i32),
                DataType::Datetime(u, _) if in_dates(t, unit_per_second(*u)) => {
                    AnyValue::Datetime(t as i64, *u, None)
                }
                _ => return crate::sheet::stat_num(f),
            };
            crate::sheet::any_text(&v)
        };
        let by = area.y + area.height - 1;
        let col_of = |t: f64| {
            let f = (t - v.x[0]) / (v.x[1] - v.x[0]).max(f64::MIN_POSITIVE);
            (f * f64::from(plot.width - 1)).round() as u16
        };
        let xticks: Vec<(String, u16)> = match th.graph_grid {
            true => (ticks(v.x[0], v.x[1], usize::from(plot.width / 14).clamp(2, 10)).into_iter())
                .map(|t| (xtext(t), col_of(t)))
                .collect(),
            false => Vec::new(),
        };
        if xticks.is_empty() {
            let (left, right) = (xtext(v.x[0]), xtext(v.x[1]));
            buf.set_string(plot.x, by, &left, label);
            let rx = (plot.x + plot.width).saturating_sub(right.width() as u16);
            buf.set_string(rx.max(plot.x + left.width() as u16 + 1), by, &right, label);
            let mid = format!(" {x} ");
            let mx = plot.x + plot.width.saturating_sub(mid.width() as u16) / 2;
            buf.set_string(mx, by, &mid, label.add_modifier(Modifier::BOLD));
        } else {
            // each tick's label centred under it, the axis name at the right;
            // a label that would touch the one before it is left out
            let name = format!(" {x}");
            let end = (plot.x + plot.width).saturating_sub(name.width() as u16);
            let mut free = plot.x;
            for (l, dx) in &xticks {
                let w = l.width() as u16;
                let at = (plot.x + dx).saturating_sub(w / 2).max(plot.x);
                if at >= free && at + w < end {
                    buf.set_string(at, by, l, label);
                    free = at + w + 1;
                }
            }
            buf.set_string(end.max(free), by, &name, label.add_modifier(Modifier::BOLD));
        }
        let color = |i: usize| palette[i % palette.len()];
        // a map: the 6 biggest groups get a color, the rest one dim color
        let groups = match style {
            PlotStyle::Map => {
                let group = (!groups_by.is_empty()).then(|| crate::sheet::group_name(groups_by));
                crate::sheet::map_points(df, x, &ys[0], group.as_deref())
            }
            _ => Vec::new(),
        };
        let group_color = |i: usize| if i < palette.len() { color(i) } else { th.null_fg };
        let pts = match style {
            PlotStyle::Points => crate::sheet::plot_points(df, x, &v.series),
            _ => Vec::new(),
        };
        let lines = match style {
            PlotStyle::Line => crate::sheet::plot_lines(df, x, &v.series, !groups_by.is_empty()),
            _ => Vec::new(),
        };
        let [x0, y0, w, h] = v.cursor;
        Canvas::default()
            .marker(Marker::Braille)
            .x_bounds(v.x)
            .y_bounds(v.y)
            .paint(|ctx| {
                if matches!(style, PlotStyle::Map | PlotStyle::Shapes) {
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
                // a GeoJSON map (S-96): lines and polygon rings, then points
                for s in v.shapes.iter().flat_map(|sh| &sh.shapes) {
                    let c = group_color(s.group).into();
                    for pair in s.lines.iter().flat_map(|l| l.windows(2)) {
                        let [(x1, y1), (x2, y2)] = [pair[0], pair[1]];
                        ctx.draw(&Line { x1, y1, x2, y2, color: c });
                    }
                    ctx.draw(&Points { coords: &s.points, color: c });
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
        if th.graph_grid {
            grid(buf, plot, &xticks, &yticks, th.overlay_border_fg);
        }
        // each shape's label at the middle of its bounding box, as VisiData
        for s in v.shapes.iter().flat_map(|sh| &sh.shapes).filter(|s| !s.label.is_empty()) {
            let (cx, cy) = ((s.bbox[0] + s.bbox[2]) / 2.0, (s.bbox[1] + s.bbox[3]) / 2.0);
            if cx < v.x[0] || cx > v.x[1] || cy < v.y[0] || cy > v.y[1] {
                continue;
            }
            let (dx, dy) = (col_of(cx), row_of(cy));
            let room = usize::from(plot.width.saturating_sub(dx));
            let text: String = crate::widget::take_width(s.label.chars(), room).collect();
            buf.set_string(plot.x + dx, plot.y + dy, text, Style::default().fg(th.header_fg));
        }
        // legend: one colored name per y; a map: per group, if it has one
        let names: Vec<(String, crate::style::Color)> = match style {
            PlotStyle::Map | PlotStyle::Shapes if groups_by.is_empty() => Vec::new(),
            PlotStyle::Shapes => {
                let groups = v.shapes.iter().flat_map(|sh| &sh.groups);
                let mut names: Vec<_> = (groups.clone().take(palette.len()).enumerate())
                    .map(|(i, (g, _))| {
                        let name = if g.is_empty() { "(blank)" } else { g.as_str() };
                        (name.to_string(), color(i))
                    })
                    .collect();
                if groups.count() > palette.len() {
                    names.push(("other".into(), th.null_fg));
                }
                names
            }
            PlotStyle::Map => {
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
            _ => v.series.iter().enumerate().map(|(i, y)| (y.clone(), color(i))).collect(),
        };
        legend(buf, plot, &names);
    }
}

/// About `n` round numbers in `lo..=hi`: steps of 1, 2 or 5 times a power of 10.
pub(super) fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    if !(lo.is_finite() && hi.is_finite()) || hi <= lo || n == 0 {
        return Vec::new();
    }
    let rough = (hi - lo) / n as f64;
    let power = 10f64.powf(rough.log10().floor());
    // round steps, biggest first: the smallest one at least `rough` that
    // puts 2 ticks in the range, else the biggest one that does
    let steps = [10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1].map(|m| m * power);
    let fits = |s: &&f64| steps_fit(lo, hi, **s) >= 2;
    let step = steps.iter().rev().filter(|s| **s >= rough).find(fits);
    let Some(&step) = step.or_else(|| steps.iter().find(fits)) else {
        return Vec::new();
    };
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    // `i * step`, not a running sum: no drift, and 0 stays 0
    (first..=last).map(|i| i as f64 * step).collect()
}

/// How many multiples of `step` lie in `lo..=hi`.
fn steps_fit(lo: f64, hi: f64, step: f64) -> i64 {
    (hi / step).floor() as i64 - (lo / step).ceil() as i64 + 1
}

/// Dotted lines at the tick columns and rows of `plot`, on cells nothing
/// else drew on: points and the cursor box stay on top.
fn grid(
    buf: &mut Buffer,
    plot: Rect,
    xs: &[(String, u16)],
    ys: &[(String, u16)],
    color: crate::style::Color,
) {
    let blank = |c: &ratatui::buffer::Cell| matches!(c.symbol(), " " | "\u{2800}");
    let style = Style::default().fg(color);
    for (_, dy) in ys {
        for dx in 0..plot.width {
            if let Some(c) = buf.cell_mut((plot.x + dx, plot.y + dy)).filter(|c| blank(c)) {
                c.set_symbol("┈").set_style(style);
            }
        }
    }
    for (_, dx) in xs {
        for dy in 0..plot.height {
            let Some(c) = buf.cell_mut((plot.x + dx, plot.y + dy)) else { continue };
            let crossing = c.symbol() == "┈";
            if blank(c) || crossing {
                c.set_symbol(if crossing { "┼" } else { "┊" }).set_style(style);
            }
        }
    }
}

/// `t` units since the epoch (`per_second` units a second) is a date Polars
/// can show: chrono holds years -262143 to 262142, about ±8.27e12 s. The
/// bound stays a little inside it.
fn in_dates(t: f64, per_second: f64) -> bool {
    (t / per_second).abs() < 8.2e12
}

fn unit_per_second(u: TimeUnit) -> f64 {
    match u {
        TimeUnit::Milliseconds => 1e3,
        TimeUnit::Microseconds => 1e6,
        TimeUnit::Nanoseconds => 1e9,
    }
}
