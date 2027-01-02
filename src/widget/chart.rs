//! Bar and plot sheets drawn as charts (S-23 C).

use super::*;

/// How far apart two colors are, squared. Colors without RGB values (the
/// terminal's own) are far apart unless they are the same one.
fn distance(a: crate::style::Color, b: crate::style::Color) -> u32 {
    use crate::style::Color::Rgb;
    match (a, b) {
        (Rgb(r0, g0, b0), Rgb(r1, g1, b1)) => [(r0, r1), (g0, g1), (b0, b1)]
            .iter()
            .map(|(a, b)| u32::from(a.abs_diff(*b)).pow(2))
            .sum(),
        (a, b) if a == b => 0,
        _ => u32::MAX,
    }
}

/// The series colors of a chart, in legend order: `plot_colors`, or six of
/// the theme's. Some themes use one color for two jobs, so each next color is
/// the one farthest from those before it and from the cursor box.
fn palette(th: &Theme) -> Vec<crate::style::Color> {
    if !th.plot_colors.is_empty() {
        return th.plot_colors.clone();
    }
    let all = [
        th.col_cursor_fg,
        th.date_fg,
        th.bool_true_fg,
        th.toast_fg,
        th.titlebar_left_bg,
        th.key_fg,
        th.search_match_bg,
    ];
    let mut picked = vec![th.cell_cursor_bg, th.num_fg];
    while picked.len() <= crate::sheet::TOP_GROUPS as usize {
        let apart = |c: &crate::style::Color| picked.iter().map(|p| distance(*c, *p)).min();
        // `rev`: the first of equals
        picked.extend(all.iter().rev().copied().max_by_key(apart));
    }
    picked.split_off(1)
}

/// The color of each of `series`: the next of the palette, or the null color
/// for one in `rest` (the groups past `top`).
fn series_colors(th: &Theme, series: &[String], rest: &[String]) -> Vec<crate::style::Color> {
    let mut palette = palette(th).into_iter().cycle();
    let color = |s: &String| match rest.contains(s) {
        true => th.null_fg,
        false => palette.next().unwrap_or(th.num_fg),
    };
    series.iter().map(color).collect()
}

/// `entries` in their colors along the top row of `area`, as many as fit.
fn legend(buf: &mut Buffer, area: Rect, entries: &[(String, crate::style::Color)]) {
    let mut lx = area.x + 1;
    for (text, color) in entries {
        let t = format!("{text} ");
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
/// first bar in view; the cursor bar in the cursor color. Negative bars go
/// the other way from a zero line; a missing value has no bar.
pub struct BarsWidget<'a> {
    pub sheet: &'a Sheet,
    pub theme: &'a Theme,
}

/// The cells of a bar chart's value axis: `up` for values above zero and
/// `down` for those below, a zero line between them if any is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BarScale {
    up: u16,
    down: u16,
    /// Value units per cell.
    unit: f64,
}

impl BarScale {
    /// `cells` shared by values from `lo` to `hi` (0 is in between). `None`
    /// without room for both sides.
    fn new(cells: u16, lo: f64, hi: f64) -> Option<Self> {
        let down = match lo < 0.0 {
            false => 0,
            true => {
                let room = cells.checked_sub(1)?;
                let most = room.checked_sub(u16::from(hi > 0.0)).filter(|m| *m > 0)?;
                // halved first: `hi - lo` can pass f64::MAX
                let share = -lo / 2.0 / (hi / 2.0 - lo / 2.0);
                ((f64::from(room) * share).round() as u16).clamp(1, most)
            }
        };
        let up = cells - down - u16::from(down > 0);
        let per = |v: f64, cells: u16| if cells > 0 { v / f64::from(cells) } else { 0.0 };
        let unit = per(hi, up).max(per(-lo, down)).max(f64::MIN_POSITIVE);
        Some(Self { up, down, unit })
    }

    /// Whether the number of `v` goes on the side below zero: also that of a
    /// 0 when the other side has no cells.
    fn below(&self, v: f64) -> bool {
        v < 0.0 || self.up == 0
    }

    /// The eighths of a cell that `v`'s bar covers, on its side of zero.
    fn eighths(&self, v: f64) -> u32 {
        let side = if v < 0.0 { self.down } else { self.up };
        // the largest value fills its side, whatever the rounding
        let n = (v.abs() / self.unit * 8.0 + 1e-6).floor();
        (n as u32).min(u32::from(side) * 8)
    }
}

impl Widget for BarsWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let (crate::sheet::Origin::Bars { label, values, rest, horizontal, .. }, Some(df)) =
            (&self.sheet.origin, self.sheet.window())
        else {
            return;
        };
        let Ok(l) = df.column(label) else { return };
        let body = bars_body(area, values.len());
        let Some(fit) = bars_fit(self.sheet, area) else { return };
        let n = df.height();
        let shown = fit.first..(fit.first + fit.fit).min(n);
        if body.is_empty() || shown.is_empty() {
            return;
        }
        let cursor = self.sheet.view.row_cursor;
        let th = self.theme;
        let colors = series_colors(th, values, rest);
        let cols: Vec<Vec<Option<f64>>> = (values.iter())
            .map(|v| {
                let c = df.column(v).ok().and_then(|c| c.cast(&DataType::Float64).ok());
                let c = c.as_ref().and_then(|c| c.f64().ok().cloned());
                (0..n).map(|i| c.as_ref().and_then(|c| c.get(i))).collect()
            })
            .collect();
        let all = || cols.iter().flatten().flatten().copied().filter(|v| v.is_finite());
        // counts are whole and draw as themselves
        let whole = cols.iter().flatten().flatten().all(|v| *v >= 0.0 && v.fract() == 0.0);
        let (lo, hi) = (all().fold(0.0, f64::min), all().fold(0.0, f64::max));
        let text = |v: f64| match whole {
            true => (v as u64).to_string(),
            false => crate::sheet::axis_num(v, hi - lo),
        };
        // a label takes at most a third of the width, so long names leave room
        let most = (area.width / 3).max(2) as usize;
        let name = |i: usize| -> String {
            let t = l.get(i).map_or_else(|_| String::new(), |a| display_av(&a));
            match t.width() > most {
                true => take_width(t.chars(), most - 1).chain(['…']).collect(),
                false => t,
            }
        };
        let name_style = |i: usize| match i == cursor {
            true => Style::default().fg(th.header_cursor_fg).bg(th.header_cursor_bg),
            false => Style::default().fg(th.header_fg),
        };
        let axis = Style::default().fg(th.overlay_border_fg);
        if *horizontal {
            let names: Vec<(usize, String)> = shown.map(|i| (i, name(i))).collect();
            let lw = names.iter().map(|(_, t)| t.width()).max().unwrap_or(0) as u16;
            let lw = lw + u16::from(lw > 0);
            let Some(scale) = BarScale::new(body.width.saturating_sub(lw), lo, hi) else { return };
            let zero = body.x + lw + scale.down;
            // the column where bars to the right start
            let right = zero + u16::from(scale.down > 0);
            for (row, (i, t)) in names.iter().enumerate() {
                let y = body.y + row as u16 * fit.width;
                let rows = y..(y + fit.width).min(body.bottom());
                let mid = y + fit.width / 2;
                if mid < body.bottom() {
                    buf.set_string(body.x, mid, t, name_style(*i));
                }
                if scale.down > 0 {
                    rows.clone().for_each(|y| buf.set_string(zero, y, "│", axis));
                }
                let Some(v) = cols[0][*i] else { continue };
                let color = match v < 0.0 {
                    _ if *i == cursor => th.cell_cursor_bg,
                    true => th.bool_false_fg,
                    false => colors[0],
                };
                let len = (scale.eighths(v) / 8) as u16;
                let x = if v < 0.0 { zero - len } else { right };
                let bar = Rect { x, y, width: len, height: rows.len() as u16 };
                fill(buf, bar, "█", color);
                // the value starts at zero; one too wide for the left side
                // goes to the right of the line
                let t = text(v);
                let x = match scale.below(v) && t.width() <= usize::from(scale.down) {
                    true => zero - t.width() as u16,
                    false => right,
                };
                if mid < body.bottom() {
                    bar_text(buf, body, (x, mid), &t, color, th);
                }
            }
            return;
        }
        let names: Vec<_> =
            (values.iter().map(|v| format!("■ {v}"))).zip(colors.iter().copied()).collect();
        if values.len() > 1 {
            legend(buf, area, &names);
        }
        // the labels take the last row
        let bars = body.height - u16::from(body.height > 1);
        let Some(scale) = BarScale::new(bars, lo, hi) else { return };
        let zero = body.y + scale.up;
        if scale.down > 0 {
            (body.left()..body.right()).for_each(|x| buf.set_string(x, zero, "─", axis));
        }
        let group = fit.width * values.len() as u16;
        let left = |i: usize| body.x + (i - fit.first) as u16 * (group + 1);
        for i in shown.clone() {
            for (j, (col, &color)) in cols.iter().zip(&colors).enumerate() {
                let x = left(i) + j as u16 * fit.width;
                // a bar past the edge is left out
                let (Some(v), true) = (col[i], x + fit.width <= body.right()) else { continue };
                let n = scale.eighths(v);
                let (full, part) = ((n / 8) as u16, (n % 8) as usize);
                let (y, tip, symbol) = match v < 0.0 {
                    // no glyphs fill a cell's top by eighths: the nearest half
                    true => {
                        (zero + 1, zero + 1 + full, [" ", "▔", "▔", "▀", "▀", "▀", "▀", "█"][part])
                    }
                    false => (
                        zero - full,
                        (zero - full).saturating_sub(1),
                        [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇"][part],
                    ),
                };
                fill(buf, Rect { x, y, width: fit.width, height: full }, "█", color);
                if part > 0 {
                    fill(buf, Rect { x, y: tip, width: fit.width, height: 1 }, symbol, color);
                }
                let t = text(v);
                let w = t.width() as u16;
                if w < fit.width || (w == fit.width && full > 0) {
                    let y = if scale.below(v) { zero + 1 } else { zero - 1 };
                    bar_text(buf, body, (x + (fit.width - w) / 2, y), &t, color, th);
                }
            }
        }
        // labels centred under their bars. One that would touch another is
        // left out; the cursor's comes first
        let mut taken: Vec<(u16, u16)> = Vec::new();
        let first = shown.contains(&cursor).then_some(cursor);
        for i in first.into_iter().chain(shown.filter(|i| *i != cursor)) {
            let t = name(i);
            let w = t.width() as u16;
            let middle = left(i) + group / 2;
            let x = (left(i) + group.saturating_sub(w) / 2).min(middle.saturating_sub(w / 2));
            let x = x.min(body.right().saturating_sub(w)).max(body.x);
            if body.height > 1 && taken.iter().all(|(a, b)| x > *b || x + w < *a) {
                buf.set_string(x, body.bottom() - 1, &t, name_style(i));
                taken.push((x, x + w));
            }
        }
    }
}

/// `symbol` in every cell of `area`.
fn fill(buf: &mut Buffer, area: Rect, symbol: &str, color: crate::style::Color) {
    for p in area.intersection(buf.area).positions() {
        buf[p].set_symbol(symbol).set_style(Style::default().fg(color));
    }
}

/// A bar's value from `(x, y)`, as much as fits in `body`: dark on the cells
/// the bar fills, in the bar's color on the others.
fn bar_text(
    buf: &mut Buffer,
    body: Rect,
    (x, y): (u16, u16),
    t: &str,
    color: crate::style::Color,
    th: &Theme,
) {
    for (c, x) in t.chars().zip(x..body.right()) {
        let on_bar = buf[(x, y)].symbol() == "█";
        let style = match on_bar {
            true => Style::default().fg(th.header_bg).bg(color),
            false => Style::default().fg(color),
        };
        buf[(x, y)].set_char(c).set_style(style);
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
        let (
            crate::sheet::Origin::Plot { x, ys, by: groups_by, top, style, .. },
            Some(df),
            Some(v),
        ) = (&self.sheet.origin, self.sheet.window(), self.sheet.state.plot.as_ref())
        else {
            return;
        };
        let th = self.theme;
        let num = |t: f64| crate::sheet::axis_num(t, v.y[1] - v.y[0]);
        if area.height < 3 {
            return;
        }
        // y labels: top, middle, bottom; with the grid, one per tick
        // no labels (`v`): the plot takes the whole area
        let labels = th.graph_labels;
        let height = area.height - u16::from(labels);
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
        let lw = match labels {
            true => yticks.iter().map(|(l, _)| l.width()).max().unwrap_or(0) as u16 + 1,
            false => 0,
        };
        if area.width <= lw + 1 {
            return;
        }
        let plot = Rect { x: area.x + lw, y: area.y, width: area.width - lw, height };
        let label = Style::default().fg(th.dtype_badge_fg);
        if labels {
            for (l, dy) in &yticks {
                buf.set_string(plot.x - 1 - l.width() as u16, plot.y + dy, l, label);
            }
            for y in plot.y..plot.y + plot.height {
                buf.set_string(plot.x - 1, y, "│", label);
            }
        }
        // x labels in the column's own type: dates read as dates
        let dtype = df.column(x).map_or(DataType::Float64, |c| c.dtype().clone());
        let xtext = |f: f64| crate::sheet::axis_text(f, &dtype, v.x[1] - v.x[0]);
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
        if !labels {
        } else if xticks.is_empty() {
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
        // the biggest groups get a color each, the rest (`other`) one dim color
        let rest = crate::sheet::rest_series(&v.series, ys.len(), groups_by, *top);
        let colors = series_colors(th, &v.series, &rest);
        // a map without groups has no series
        let color = |i: usize| colors.get(i).copied().unwrap_or_else(|| palette(th)[0]);
        // the dim ones draw first, so they hide no other
        let mut order: Vec<usize> = (0..v.series.len()).filter(|i| !v.is_hidden(*i)).collect();
        order.sort_by_key(|i| !rest.contains(&v.series[*i]));
        let groups = match style {
            PlotStyle::Map => {
                let group = (!groups_by.is_empty()).then(|| crate::sheet::group_name(groups_by));
                crate::sheet::map_points(df, x, &ys[0], group.as_deref())
            }
            _ => Vec::new(),
        };
        let pts = match style {
            PlotStyle::Points => crate::sheet::plot_points(df, x, &v.series),
            _ => Vec::new(),
        };
        let lines = match style {
            PlotStyle::Line => crate::sheet::plot_lines(df, x, &v.series, !groups_by.is_empty()),
            _ => Vec::new(),
        };
        let shapes = || {
            let all = v.shapes.iter().flat_map(|sh| &sh.shapes);
            all.filter(|s| !v.is_hidden(s.group))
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
                    // dimmer than the points of `other`
                    ctx.draw(&Map { resolution, color: th.overlay_border_fg.into() });
                    ctx.layer();
                }
                // the reference lines in view, under the points
                let c = th.overlay_border_fg.into();
                let ([left, right], [low, high]) = (v.x, v.y);
                for &x in v.reflines[0].iter().filter(|x| (left..=right).contains(x)) {
                    ctx.draw(&Line { x1: x, y1: low, x2: x, y2: high, color: c });
                }
                for &y in v.reflines[1].iter().filter(|y| (low..=high).contains(y)) {
                    ctx.draw(&Line { x1: left, y1: y, x2: right, y2: y, color: c });
                }
                ctx.layer();
                for g in &groups {
                    let i = v.series.iter().position(|s| *s == g.name).unwrap_or(0);
                    if v.is_hidden(i) {
                        continue;
                    }
                    ctx.draw(&Points { coords: &g.points, color: color(i).into() });
                }
                // a GeoJSON map (S-96): lines and polygon rings, then points
                for s in shapes() {
                    let c = color(s.group).into();
                    for pair in s.lines.iter().flat_map(|l| l.windows(2)) {
                        let [(x1, y1), (x2, y2)] = [pair[0], pair[1]];
                        ctx.draw(&Line { x1, y1, x2, y2, color: c });
                    }
                    ctx.draw(&Points { coords: &s.points, color: c });
                }
                for (&i, p) in order.iter().filter_map(|i| Some((i, pts.get(*i)?))) {
                    ctx.draw(&Points { coords: p, color: color(i).into() });
                }
                for (&i, s) in order.iter().filter_map(|i| Some((i, lines.get(*i)?))) {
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
                // on the same layer: a new one would blank the points in the
                // cells that the box crosses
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
        for s in shapes().filter(|s| !s.label.is_empty()) {
            let (cx, cy) = ((s.bbox[0] + s.bbox[2]) / 2.0, (s.bbox[1] + s.bbox[3]) / 2.0);
            if cx < v.x[0] || cx > v.x[1] || cy < v.y[0] || cy > v.y[1] {
                continue;
            }
            let (dx, dy) = (col_of(cx), row_of(cy));
            let room = usize::from(plot.width.saturating_sub(dx));
            let text: String = crate::widget::take_width(s.label.chars(), room).collect();
            buf.set_string(plot.x + dx, plot.y + dy, text, Style::default().fg(th.header_fg));
        }
        // legend: each series with the digit that hides it, `□` once hidden
        let entry = |(i, name): (usize, &String)| {
            let digit = if i < 9 { format!("{}:", i + 1) } else { String::new() };
            match v.is_hidden(i) {
                true => (format!("□ {digit}{name}"), th.null_fg),
                false => (format!("■ {digit}{name}"), color(i)),
            }
        };
        let names: Vec<_> = v.series.iter().enumerate().map(entry).collect();
        if labels {
            legend(buf, plot, &names);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The six series colors differ from each other, from the color of `other`
    /// and from the cursor box, in every built-in theme.
    #[test]
    fn series_colors_differ_in_every_theme() {
        for name in crate::theme::builtin_names() {
            let th = crate::theme::builtin(name).unwrap();
            let series: Vec<String> =
                ["a", "b", "c", "d", "e", "f", "other"].map(String::from).into();
            let colors = series_colors(&th, &series, &series[6..]);
            assert_eq!(colors[6], th.null_fg, "{name}");
            for (i, a) in colors.iter().enumerate() {
                // rose-pine has no sixth color of its own
                let far = distance(*a, th.cell_cursor_bg) > 300;
                assert!(far || (name, i) == ("rose-pine", 5), "{name}: {i} and the box");
                for (j, b) in colors.iter().enumerate().skip(i + 1) {
                    assert!(distance(*a, *b) > 300, "{name}: {i} {a:?} and {j} {b:?}");
                }
            }
        }
    }

    /// With two values, a group has the same color in both.
    #[test]
    fn a_group_keeps_its_color_for_each_value() {
        let mut th = Theme::default();
        th.plot_colors = vec![th.num_fg, th.date_fg];
        let s: Vec<String> =
            ["a y", "b y", "other y", "a z", "b z", "other z"].map(String::from).into();
        let rest = [s[2].clone(), s[5].clone()];
        let c = series_colors(&th, &s, &rest);
        assert_eq!(c[..3], c[3..]);
    }

    /// In a pane, a number too wide for its chart stops at the chart's edge.
    #[test]
    fn a_bar_number_stays_in_the_chart() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 1));
        let th = Theme::default();
        bar_text(&mut buf, Rect::new(0, 0, 5, 1), (3, 0), "1234", th.num_fg, &th);
        let text: String = (0..10).map(|x| buf[(x, 0)].symbol()).collect();
        assert_eq!(text, "   12     ");
    }

    #[test]
    fn bar_scale_shares_the_cells_around_zero() {
        let s = BarScale::new(10, 0.0, 5.0).unwrap();
        assert_eq!((s.up, s.down, s.eighths(5.0), s.eighths(2.5)), (10, 0, 80, 40));
        let s = BarScale::new(11, -5.0, 5.0).unwrap();
        assert_eq!((s.up, s.down, s.eighths(-5.0), s.eighths(5.0)), (5, 5, 40, 40));
        let s = BarScale::new(5, -3.0, 0.0).unwrap();
        assert_eq!((s.up, s.down, s.eighths(-3.0)), (0, 4, 32));
        // a small side keeps a cell, and infinite values stay inside
        let s = BarScale::new(11, -0.001, 1000.0).unwrap();
        assert_eq!((s.up, s.down), (9, 1));
        assert_eq!((s.eighths(f64::INFINITY), s.eighths(f64::NAN)), (72, 0));
        assert_eq!(BarScale::new(2, -1.0, 1.0), None);
        assert_eq!(BarScale::new(5, 0.0, 0.0).unwrap().eighths(0.0), 0);
        let s = BarScale::new(11, -f64::MAX, f64::MAX).unwrap();
        assert_eq!((s.up, s.down), (5, 5));
    }
}
