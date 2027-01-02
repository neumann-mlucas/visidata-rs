//! `:plot`, `.`, `g.` (S-23 C1): a plot is a sheet whose rows are the parent's
//! view binned by x — per bin the mean x and each y's min and max, so spikes
//! survive and the frame stays O(screen) however many rows the view has.

use std::collections::BTreeSet;

use super::columns::Agg;
use super::*;

/// What a plot shows (S-23 C3): the visible x and y ranges, and the cursor
/// box (`x`, `y` of its lower left corner, width, height), in data units.
#[derive(Clone)]
pub struct PlotView {
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub cursor: [f64; 4],
    /// The frame's y columns, one series each: the `ys`, or with a group a
    /// column per y and group value ([`group_series`]). On a map, its groups;
    /// empty without one.
    pub series: Vec<String>,
    /// The names in `series` that `toggle-N` hid. A new bin job keeps them.
    pub hidden: BTreeSet<String>,
    /// The parent as it was: binning again (zoom) works after it's closed.
    pub parent: Box<Sheet>,
    /// A GeoJSON map's shapes (S-96), parsed once.
    pub shapes: Option<Arc<Shapes>>,
    /// The x and y ranges the frame's rows cover (S-102).
    pub binned: [[f64; 2]; 2],
    /// `set-aspect`: one x unit is as long as this many y units; 0 for off.
    pub aspect: f64,
    /// `zoom-all-y` waits for the bins of the view.
    pub fit_y: bool,
    /// The reference lines: values of x (vertical lines), values of y.
    pub reflines: [Vec<f64>; 2],
}

impl PlotView {
    /// A view over all of a frame binned for `x` and `y`, the cursor box (an
    /// eighth of each range) in the middle.
    pub(super) fn new(x: [f64; 2], y: [f64; 2], series: Vec<String>, parent: &Sheet) -> Self {
        let mut v = Self {
            x,
            y,
            cursor: [0.0; 4],
            series,
            hidden: BTreeSet::new(),
            parent: Box::new(parent.clone()),
            shapes: None,
            binned: [x, y],
            aspect: 0.0,
            fit_y: false,
            reflines: [Vec::new(), Vec::new()],
        };
        v.show(x, y);
        v
    }

    /// Whether series `i` is hidden.
    pub fn is_hidden(&self, i: usize) -> bool {
        self.series.get(i).is_some_and(|s| self.hidden.contains(s))
    }

    /// Show `x` and `y`, the cursor box in the middle.
    pub fn show(&mut self, x: [f64; 2], y: [f64; 2]) {
        self.show_x(x);
        self.show_y(y);
    }

    /// Show `x`, the cursor box an eighth of it wide, in its middle.
    pub fn show_x(&mut self, x: [f64; 2]) {
        let w = (x[1] - x[0]) / 8.0;
        (self.x, self.cursor[0], self.cursor[2]) = (x, x[0] + 3.5 * w, w);
    }

    /// Show `y`, the cursor box an eighth of it high, in its middle.
    pub fn show_y(&mut self, y: [f64; 2]) {
        let h = (y[1] - y[0]) / 8.0;
        (self.y, self.cursor[1], self.cursor[3]) = (y, y[0] + 3.5 * h, h);
    }

    /// Make the view obey [`Self::aspect`] on `dots` (columns × rows of
    /// braille dots). The axis `fixed` keeps its range; without one the
    /// shorter side grows, so nothing in view leaves it.
    pub fn hold_aspect(&mut self, dots: [u32; 2], fixed: Option<PlotAxis>) {
        if self.aspect <= 0.0 {
            return;
        }
        let (w, h) = (f64::from(dots[0].max(1)), f64::from(dots[1].max(1)));
        let (x, y) = (self.x[1] - self.x[0], self.y[1] - self.y[0]);
        // y units in view per x unit in view
        let want = self.aspect * h / w;
        // equal but for rounding: a pan must not bin again for it
        if (y / x / want - 1.0).abs() < 1e-9 {
            return;
        }
        let about = |[lo, hi]: [f64; 2], span: f64| {
            let c = (lo + hi) / 2.0;
            [c - span / 2.0, c + span / 2.0]
        };
        let (tall, wide) = (about(self.y, x * want), about(self.x, y / want));
        match fixed {
            Some(PlotAxis::X) => self.show_y(tall),
            Some(PlotAxis::Y) => self.show_x(wide),
            None if y < x * want => self.y = tall,
            None => self.x = wide,
        }
    }

    /// The y range of the points of `df` in the x range in view, plus 5% at
    /// each end. Hidden series don't count. `None` without a point.
    pub fn y_in_view(&self, df: &DataFrame, x: &str) -> Option<[f64; 2]> {
        let shown: Vec<String> =
            self.series.iter().filter(|s| !self.hidden.contains(*s)).cloned().collect();
        let points = plot_points(df, x, &shown);
        let ys = || {
            let seen = |p: &&(f64, f64)| p.0 >= self.x[0] && p.0 <= self.x[1] && p.1.is_finite();
            points.iter().flatten().filter(seen).map(|p| p.1)
        };
        let (lo, hi) = (ys().reduce(f64::min)?, ys().reduce(f64::max)?);
        let pad = if lo < hi { (hi - lo) * 0.05 } else { 0.5 };
        Some([lo - pad, hi + pad])
    }

    /// The reference lines at values of `axis`.
    pub fn lines_mut(&mut self, axis: PlotAxis) -> &mut Vec<f64> {
        &mut self.reflines[axis as usize]
    }

    /// The x and y ranges of the cursor box.
    pub fn box_ranges(&self) -> [[f64; 2]; 2] {
        let [x, y, w, h] = self.cursor;
        [[x, x + w], [y, y + h]]
    }

    /// Whether the view shows a range the frame was not binned for. A map
    /// bins both axes, a plot only x; a GeoJSON map holds all its shapes.
    pub fn needs_bins(&self, style: &PlotStyle) -> bool {
        match style {
            PlotStyle::Shapes => false,
            PlotStyle::Map => [self.x, self.y] != self.binned,
            PlotStyle::Points | PlotStyle::Line => self.x != self.binned[0],
        }
    }

    /// The box moved by `dx`, `dy` box sizes; the view pans to keep it in.
    pub fn step(&mut self, dx: f64, dy: f64) {
        self.shift(dx * self.cursor[2], dy * self.cursor[3]);
    }

    /// The box moved by `dx`, `dy` of `cols` x `rows` screen cells.
    pub fn nudge(&mut self, dx: i8, dy: i8, cols: f64, rows: f64) {
        let [cw, ch] = self.cell(cols, rows);
        self.shift(f64::from(dx) * cw, f64::from(dy) * ch);
    }

    /// The size of one of `cols` x `rows` screen cells on the axes.
    fn cell(&self, cols: f64, rows: f64) -> [f64; 2] {
        [(self.x[1] - self.x[0]) / cols, (self.y[1] - self.y[0]) / rows]
    }

    /// The box moved by `dx`, `dy` on the axes; the view pans to keep it in.
    fn shift(&mut self, dx: f64, dy: f64) {
        let c = &mut self.cursor;
        c[0] += dx;
        c[1] += dy;
        let pan = |lo: &mut f64, hi: &mut f64, a: f64, b: f64| {
            let d = if a < *lo {
                a - *lo
            } else if b > *hi {
                b - *hi
            } else {
                0.0
            };
            *lo += d;
            *hi += d;
        };
        let [x0, y0, w, h] = *c;
        let [mut a, mut b] = self.x;
        pan(&mut a, &mut b, x0, x0 + w);
        self.x = [a, b];
        let [mut a, mut b] = self.y;
        pan(&mut a, &mut b, y0, y0 + h);
        self.y = [a, b];
    }

    /// The box `wider` / `taller` by that many of `cols` x `rows` screen
    /// cells, at least one.
    pub fn resize_cursor(&mut self, wider: i8, taller: i8, cols: f64, rows: f64) {
        let [cw, ch] = self.cell(cols, rows);
        let c = &mut self.cursor;
        c[2] = (c[2] + f64::from(wider) * cw).max(cw);
        c[3] = (c[3] + f64::from(taller) * ch).max(ch);
    }

    /// The box's sides doubled `wide` / `tall` times (negative: halved), at
    /// least one of `cols` x `rows` screen cells.
    pub fn scale_cursor(&mut self, wide: i8, tall: i8, cols: f64, rows: f64) {
        let [cw, ch] = self.cell(cols, rows);
        let c = &mut self.cursor;
        c[2] = (c[2] * 2f64.powi(i32::from(wide))).max(cw);
        c[3] = (c[3] * 2f64.powi(i32::from(tall))).max(ch);
    }

    /// The box against the left (-1) or right (1), bottom or top edge of the
    /// view; 0 leaves it on that axis.
    pub fn to_edge(&mut self, right: i8, up: i8) {
        let at = |side: i8, now: f64, [lo, hi]: [f64; 2], size: f64| match side {
            0 => now,
            ..0 => lo,
            _ => hi - size,
        };
        let [x0, y0, w, h] = self.cursor;
        self.cursor = [at(right, x0, self.x, w), at(up, y0, self.y, h), w, h];
    }

    /// The view and the box moved up by `pages` view heights.
    pub fn page(&mut self, pages: f64) {
        let d = pages * (self.y[1] - self.y[0]);
        self.y = self.y.map(|y| y + d);
        self.cursor[1] += d;
    }

    /// Zoom by `f` (< 1 in) around the cursor box's center.
    pub fn zoom(&mut self, f: f64) {
        let [x0, y0, w, h] = self.cursor;
        let (cx, cy) = (x0 + w / 2.0, y0 + h / 2.0);
        let z = |[lo, hi]: [f64; 2], c: f64| [c - (c - lo) * f, c + (hi - c) * f];
        self.x = z(self.x, cx);
        self.y = z(self.y, cy);
        self.cursor = [cx - w * f / 2.0, cy - h * f / 2.0, w * f, h * f];
    }

    /// The box as the view: `zz`.
    pub fn zoom_to_cursor(&mut self) {
        let [x0, y0, w, h] = self.cursor;
        self.x = [x0, x0 + w];
        self.y = [y0, y0 + h];
        self.cursor = [x0 + w * 0.375, y0 + h * 0.375, w / 4.0, h / 4.0];
    }
}

/// An axis of a plot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotAxis {
    X,
    Y,
}

/// `v` on an axis of type `dtype`, as its label: a date as a date. Past the
/// dates chrono holds (a plot zoomed far out) it is the number: Polars panics
/// on an out-of-range date (B18). `span` is the range the label is part of: a
/// small one gives more decimals, and one of 10 seconds or more no fractions
/// of a second.
pub fn axis_text(v: f64, dtype: &DataType, span: f64) -> String {
    let Some(d) = axis_date(v, dtype) else { return axis_num(v, span) };
    let t = any_text(&d);
    match (dtype, t.split_once('.')) {
        (DataType::Datetime(u, _), Some((whole, _))) if span >= 10.0 * unit_per_second(*u) => {
            whole.into()
        }
        _ => t,
    }
}

/// `v` on a number axis, with the decimals that keep apart the values of a
/// range of size `span`: 2 at least, 3 for a span below 1, 4 below 0.1.
pub fn axis_num(v: f64, span: f64) -> String {
    match 2.0 - span.abs().log10().floor() {
        d if d > 12.0 && d.is_finite() => format!("{v:.2e}"),
        d if d > 2.0 && d.is_finite() => fixed_num(v, d as usize),
        _ => stat_num(v),
    }
}

/// `v` on an axis of type `dtype`, as [`axis_value`] reads it. `span` is the
/// range in view: it gives the number of decimals.
pub fn axis_arg(v: f64, dtype: &DataType, span: f64) -> String {
    if let Some(d) = axis_date(v, dtype) {
        let t = any_text(&d).replace(' ', "T");
        return t.split_once('.').map_or(t.clone(), |(t, _)| t.into());
    }
    let digits = (3.0 - span.abs().log10().floor()).clamp(0.0, 12.0) as usize;
    let t = format!("{v:.digits$}");
    match t.contains('.') {
        true => t.trim_end_matches('0').trim_end_matches('.').into(),
        false => t,
    }
}

/// All of `v` on an axis of type `dtype`, as [`axis_value`] reads it back.
pub fn axis_exact(v: f64, dtype: &DataType) -> String {
    match axis_date(v, dtype) {
        Some(d) => any_text(&d).replace(' ', "T"),
        None => v.to_string(),
    }
}

/// `text` on an axis of type `dtype`: a number, or a date with or without a
/// time (`2024-01-31T10:00`).
pub fn axis_value(text: &str, dtype: &DataType) -> Result<f64, String> {
    let date = match dtype {
        DataType::Date => lenient_date("t"),
        DataType::Datetime(..) => lenient_datetime("t"),
        _ => {
            let v = text.parse::<f64>().ok().filter(|v| v.is_finite());
            return v.ok_or_else(|| format!("not a number: {text}"));
        }
    };
    let e = |e: PolarsError| e.to_string();
    let df = df!("t" => [text]).map_err(e)?;
    let v = date.cast(dtype.clone()).to_physical().cast(DataType::Float64);
    let v = df.lazy().select([v.alias("t")]).collect().map_err(e)?;
    f64s(&v, "t")[0].ok_or_else(|| format!("not a date: {text}"))
}

/// `v` as a value of a date or datetime `dtype`, if it is one.
fn axis_date(v: f64, dtype: &DataType) -> Option<AnyValue<'static>> {
    let t = v.round();
    match dtype {
        DataType::Date if in_dates(t * 86_400.0, 1.0) => Some(AnyValue::Date(t as i32)),
        DataType::Datetime(u, _) if in_dates(t, unit_per_second(*u)) => {
            Some(AnyValue::Datetime(t as i64, *u, None))
        }
        _ => None,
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

/// The x column of a binned frame is first, then `{y}_min`, `{y}_max` per y
/// (and `{y}_mean` on a line plot).
pub fn plot_columns(y: &str) -> (String, String) {
    (format!("{y}_min"), format!("{y}_max"))
}

fn mean_column(y: &str) -> String {
    format!("{y}_mean")
}

/// A map's count column: rows per (dot, group).
pub const MAP_COUNT: &str = "count";

/// The view of a map over `x`, `y` (degrees) on `dots` (columns × rows of
/// braille dots): the data plus 5% (a degree at least), inside the world,
/// then the shorter side grown so a dot spans the same degrees both ways.
/// It grows inside the world while it fits, past its edge (blank) if not.
pub(super) fn map_bounds(x: [f64; 2], y: [f64; 2], dots: [u32; 2]) -> ([f64; 2], [f64; 2]) {
    let pad = |[lo, hi]: [f64; 2], max: f64| {
        let p = ((hi - lo) * 0.05).max(1.0);
        [(lo - p).max(-max), (hi + p).min(max)]
    };
    let (mut x, mut y) = (pad(x, 180.0), pad(y, 90.0));
    let (w, h) = (f64::from(dots[0].max(1)), f64::from(dots[1].max(1)));
    let grow = |[lo, hi]: [f64; 2], span: f64, max: f64| {
        let c = match span < 2.0 * max {
            true => ((lo + hi) / 2.0).clamp(-max + span / 2.0, max - span / 2.0),
            false => 0.0,
        };
        [c - span / 2.0, c + span / 2.0]
    };
    let (dx, dy) = ((x[1] - x[0]) / w, (y[1] - y[0]) / h);
    if dx > dy {
        y = grow(y, dx * h, 90.0);
    } else {
        x = grow(x, dy * w, 180.0);
    }
    (x, y)
}

/// The type of column `c`, or `cmd`'s refusal of a name the sheet lacks.
fn column_type<'a>(schema: &'a Schema, cmd: &str, c: &str) -> Result<&'a DataType, String> {
    schema.get(c).ok_or_else(|| format!("{cmd}: no column {c}"))
}

/// The numbers of column `c` (a date as its day or tick count); null for NaN
/// and ±inf, which have no place on an axis.
fn finite(c: &str) -> Expr {
    let v = col(c).to_physical().cast(DataType::Float64);
    when(v.clone().is_finite()).then(v).otherwise(lit(NULL))
}

/// The rows of a line plot next to the x range `lo..=hi`, as their x values:
/// the last one before it and the first one after it. With `each`, those of
/// every series in `each` that has a value there. The lines to them cross the
/// edges of the view.
fn beside(
    rows: &LazyFrame,
    x: &str,
    each: &[String],
    [lo, hi]: [f64; 2],
) -> PolarsResult<Vec<f64>> {
    let has: Vec<Expr> = match each {
        [] => vec![lit(true)],
        each => each.iter().map(|s| col(s.as_str()).is_not_null()).collect(),
    };
    let at = |on: Expr| when(on).then(col(x)).otherwise(lit(NULL));
    let near = has.into_iter().enumerate().flat_map(|(i, has)| {
        let before = at(col(x).lt(lit(lo)).and(has.clone())).max();
        let after = at(col(x).gt(lit(hi)).and(has)).min();
        [before.alias(format!("{i}<")), after.alias(format!("{i}>"))]
    });
    let df = rows.clone().select(near.collect::<Vec<_>>()).collect()?;
    let mut near: Vec<f64> = df.columns().iter().filter_map(|c| c.f64().ok()?.get(0)).collect();
    near.sort_by(f64::total_cmp);
    near.dedup();
    Ok(near)
}

/// Whether `rows` are in the order of `x` with no value twice, as most time
/// series are: then there is nothing to average, which costs far more than
/// this check. False for rows in another order, even with distinct values.
fn one_row_each(rows: &LazyFrame, x: &str) -> PolarsResult<bool> {
    let step = || col(x) - col(x).shift(lit(1));
    let df = rows
        .clone()
        .select([
            step().gt(lit(0.0)).all(true).alias("up"),
            step().lt(lit(0.0)).all(true).alias("down"),
        ])
        .collect()?;
    Ok(df.columns().iter().any(|c| c.bool().is_ok_and(|c| c.get(0) == Some(true))))
}

/// `cmd`'s refusal of a column `c` that is missing or holds no numbers.
fn number_column(schema: &Schema, cmd: &str, c: &str) -> Result<(), String> {
    match column_type(schema, cmd, c)? {
        t if t.is_primitive_numeric() => Ok(()),
        t => Err(format!("{cmd}: {c} is {t}; needs numbers")),
    }
}

impl Sheet {
    /// Bin `parent`'s view into at most `bins` x ranges; `x` numeric or a
    /// date, `ys` numeric; with `by` columns, a series per y and group
    /// (S-85, [`group_series`]), `top` groups at most. NaN and ±inf count as
    /// null. On a line plot, rows that share an x become their average first,
    /// so a bin's min and max are those of the averages. Lazy until the
    /// binned rows.
    #[allow(clippy::too_many_arguments)]
    pub fn plot_from(
        parent: &Sheet,
        id: SheetId,
        x: &str,
        ys: &[String],
        by: &[String],
        top: u32,
        style: PlotStyle,
        bins: u32,
        range: Option<[f64; 2]>,
    ) -> Result<Self, String> {
        let cmd = style.cmd();
        let origin_ys = ys;
        let e = |e: PolarsError| e.to_string();
        let lf = parent.view_plan();
        let schema = lf.clone().collect_schema().map_err(e)?;
        let xt = column_type(&schema, cmd, x)?;
        if !(xt.is_primitive_numeric() || crate::reader::is_date(xt)) {
            return Err(format!("{cmd}: x column {x} is {xt}; needs numbers or dates"));
        }
        if ys.is_empty() {
            return Err(format!("{cmd}: no numeric column to plot"));
        }
        for y in ys {
            number_column(&schema, cmd, y)?;
            if y == x {
                return Err(format!("{cmd}: {x} is both x and y"));
            }
        }
        let mut cols = vec![finite(x).alias(x)];
        cols.extend(ys.iter().map(|y| finite(y).alias(y.as_str())));
        let group = group_column(&schema, cmd, by, &[x], ys)?;
        cols.extend(group.clone());
        let mut base = lf.select(cols).filter(col(x).is_not_null());
        let series = match group {
            Some(_) => {
                let (lf, series) = group_series(base, &group_name(by), ys, &[x], top).map_err(e)?;
                base = lf;
                series
            }
            None => ys.to_vec(),
        };
        let ys = series.as_slice();
        let (lo, hi) = match range {
            // zoomed: bin only what's in view
            Some([lo, hi]) => {
                let mut keep = col(x).gt_eq(lit(lo)).and(col(x).lt_eq(lit(hi)));
                if style == PlotStyle::Line {
                    // by a group, a series joins its points over the other
                    // groups' rows; without one, a row with no y breaks it
                    let each = if by.is_empty() { &[] } else { ys };
                    for near in beside(&base, x, each, [lo, hi]).map_err(e)? {
                        keep = keep.or(col(x).eq(lit(near)));
                    }
                }
                base = base.filter(keep);
                (lo, hi)
            }
            None => {
                let r = base
                    .clone()
                    .select([col(x).min().alias("lo"), col(x).max().alias("hi")])
                    .collect()
                    .map_err(e)?;
                let get = |n: &str| r.column(n).ok()?.f64().ok()?.get(0);
                let (Some(lo), Some(hi)) = (get("lo"), get("hi")) else {
                    return Err(format!("{cmd}: {x} has no values"));
                };
                (lo, hi)
            }
        };
        if style == PlotStyle::Line && !one_row_each(&base, x).map_err(e)? {
            let means: Vec<Expr> = ys.iter().map(|y| col(y.as_str()).mean()).collect();
            base = base.group_by([col(x)]).agg(means);
        }
        let span = (hi - lo).max(f64::MIN_POSITIVE);
        let last = f64::from(bins.max(1) - 1);
        let bin = ((col(x) - lit(lo)) / lit(span) * lit(last))
            .floor()
            .cast(DataType::Int64)
            .alias("__bin");
        let mut aggs = vec![col(x).mean()];
        for y in ys {
            let (lo, hi) = plot_columns(y);
            aggs.push(col(y.as_str()).min().alias(lo));
            aggs.push(col(y.as_str()).max().alias(hi));
            if style == PlotStyle::Line {
                aggs.push(col(y.as_str()).mean().alias(mean_column(y)));
            }
        }
        // x back to its type, so the axis reads as dates
        let back = match &xt {
            DataType::Date => col(x).cast(DataType::Int32).cast(DataType::Date),
            DataType::Datetime(..) => col(x).cast(DataType::Int64).cast(xt.clone()),
            _ => col(x),
        };
        let df = base
            .with_column(bin)
            .group_by([col("__bin")])
            .agg(aggs)
            .sort(["__bin"], Default::default())
            .drop(Selector::ByName { names: Arc::new(["__bin".into()]), strict: true })
            .with_column(back)
            .collect()
            .map_err(e)?;
        let by_text = match by {
            [] => String::new(),
            by => format!(" by {}", by.join(", ")),
        };
        let name = format!("{cmd}({x}→{}{by_text}): {}", origin_ys.join(","), parent.name);
        let pts = plot_points(&df, x, ys);
        let all = || pts.iter().flatten();
        let ylo = all().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let yhi = all().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        let pad = |lo: f64, hi: f64| match (lo.is_finite(), lo < hi) {
            (false, _) => [0.0, 1.0],
            (true, false) => [lo - 0.5, hi + 0.5], // one value: center it
            (true, true) => [lo, hi],
        };
        let (xr, yr) = (pad(lo, hi), pad(ylo, yhi));
        let origin = Origin::Plot {
            parent: parent.id,
            x: x.into(),
            ys: origin_ys.to_vec(),
            by: by.to_vec(),
            top,
            style,
        };
        let mut s = Self::meta(id, name, df, origin);
        s.state.plot = Some(PlotView::new(xr, yr, series, parent));
        Ok(s)
    }

    /// `Enter` on a plot (S-23 C4): `parent`'s rows `rids` (in its box).
    pub fn box_from(parent: &Sheet, id: SheetId, rids: Vec<u64>) -> Result<Self, String> {
        let df = parent.view_plan_rid(true).collect().map_err(|e| e.to_string())?;
        let keep = rids.into_iter().collect();
        let name = format!("plot box: {}", parent.name);
        Self::rows_from(parent, id, df, &keep, name, Derivation::Rids)
    }

    /// `:map lon lat [by=g,…]` (S-71 §3, S-85): `parent`'s points on a grid of
    /// `dots` over `range` (longitude, latitude; `None`: the data's bounds), a
    /// row per (dot, group): the mean position and the row count. Column
    /// [`group_name`] names the group: one of the [`TOP_GROUPS`] biggest of the
    /// whole view, or `other` ([`group_series`]). They are the plot's series,
    /// so a zoom keeps their order. Every point keeps a dot, however many rows
    /// the view has.
    pub fn map_from(
        parent: &Sheet,
        id: SheetId,
        lon: &str,
        lat: &str,
        by: &[String],
        dots: [u32; 2],
        range: Option<[[f64; 2]; 2]>,
    ) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let lf = parent.view_plan();
        let schema = lf.clone().collect_schema().map_err(e)?;
        if lon == lat {
            return Err("map: a column appears twice".into());
        }
        let group = group_column(&schema, "map", by, &[lon, lat], &[])?;
        for c in [lon, lat] {
            number_column(&schema, "map", c)?;
        }
        let mut cols = vec![finite(lon).alias(lon), finite(lat).alias(lat)];
        cols.extend(group);
        let mut base = lf.select(cols).filter(col(lon).is_not_null().and(col(lat).is_not_null()));
        let mut series = Vec::new();
        if !by.is_empty() {
            let name = group_name(by);
            let (lf, names) =
                group_series(base, &name, &[lat.into()], &[lon, lat], TOP_GROUPS).map_err(e)?;
            // a row's latitude stands in the column of its series only
            let of = |s: &String| when(col(s.as_str()).is_not_null()).then(lit(s.as_str()));
            let of: Vec<Expr> = names.iter().map(|s| of(s).otherwise(lit(NULL))).collect();
            base = lf.select([col(lon), col(lat), coalesce(&of).alias(name)]);
            series = names;
        }
        let fit = || {
            let r = base
                .clone()
                .select([
                    col(lon).min(),
                    col(lon).max().alias("x1"),
                    col(lat).min(),
                    col(lat).max().alias("y1"),
                ])
                .collect()
                .map_err(e)?;
            let get = |n: &str| r.column(n).ok()?.f64().ok()?.get(0);
            let (Some(x0), Some(x1), Some(y0), Some(y1)) =
                (get(lon), get("x1"), get(lat), get("y1"))
            else {
                return Err(format!("map: {lon} and {lat} have no values"));
            };
            if x0 < -180.0 || x1 > 180.0 {
                return Err(format!("map: {lon} is not a longitude (−180 to 180)"));
            }
            if y0 < -90.0 || y1 > 90.0 {
                return Err(format!("map: {lat} is not a latitude (−90 to 90)"));
            }
            Ok(map_bounds([x0, x1], [y0, y1], dots))
        };
        let ([xa, xb], [ya, yb]) = match range {
            Some([x, y]) => (x, y),
            None => fit()?,
        };
        let within = |c: &str, lo: f64, hi: f64| col(c).gt_eq(lit(lo)).and(col(c).lt_eq(lit(hi)));
        let dot = |c: &str, lo: f64, hi: f64, n: u32, name: &str| {
            ((col(c) - lit(lo)) / lit((hi - lo).max(f64::MIN_POSITIVE)) * lit(f64::from(n)))
                .floor()
                .cast(DataType::Int64)
                .alias(name)
        };
        let mut keys = vec![col("__dx"), col("__dy")];
        keys.extend((!by.is_empty()).then(|| col(group_name(by))));
        let df = base
            .filter(within(lon, xa, xb).and(within(lat, ya, yb)))
            .with_columns([dot(lon, xa, xb, dots[0], "__dx"), dot(lat, ya, yb, dots[1], "__dy")])
            .group_by(keys)
            .agg([col(lon).mean(), col(lat).mean(), len().cast(DataType::UInt32).alias(MAP_COUNT)])
            .sort(["__dx", "__dy"], Default::default())
            .drop(Selector::ByName {
                names: Arc::new(["__dx".into(), "__dy".into()]),
                strict: true,
            })
            .collect()
            .map_err(e)?;
        let name = format!("map({lon},{lat}): {}", parent.name);
        let origin = Origin::Plot {
            parent: parent.id,
            x: lon.into(),
            ys: vec![lat.into()],
            by: by.to_vec(),
            top: TOP_GROUPS,
            style: PlotStyle::Map,
        };
        let rows = u32::try_from(df.height()).unwrap_or(u32::MAX);
        let mut s = Self::meta(id, name, df, origin);
        // the window holds every dot: a map has a row per dot and group
        s.view.window_rows = s.view.window_rows.max(rows);
        s.state.plot = Some(PlotView::new([xa, xb], [ya, yb], series, parent));
        Ok(s)
    }

    /// Row ids of `parent`'s view with a point of the plot `origin` in the x and
    /// y ranges `area`. The points of the series `hidden` don't count.
    pub fn rids_in(
        parent: &Sheet,
        origin: &Origin,
        hidden: &BTreeSet<String>,
        [[x0, x1], [y0, y1]]: [[f64; 2]; 2],
    ) -> Result<Vec<u64>, String> {
        let Origin::Plot { x, ys, by, top, style, .. } = origin else { return Ok(Vec::new()) };
        let e = |e: PolarsError| e.to_string();
        let f = |c: &str| col(c).to_physical().cast(DataType::Float64);
        let within = |c: &str, lo: f64, hi: f64| f(c).gt_eq(lit(lo)).and(f(c).lt_eq(lit(hi)));
        let mut lf = parent.view_plan_rid(true);
        let mut series = ys.clone();
        // the groups matter only if one is hidden; the same rows as the plot's
        // bins make the same groups
        if !by.is_empty() && !hidden.is_empty() {
            let schema = lf.collect_schema().map_err(e)?;
            let mut cols = vec![col(ROW_ID), col(x.as_str())];
            cols.extend(ys.iter().map(|y| col(y.as_str())));
            cols.extend(group_column(&schema, style.cmd(), by, &[x], ys)?);
            let mut drawn = finite(x).is_not_null();
            if *style == PlotStyle::Map {
                drawn = drawn.and(finite(&ys[0]).is_not_null());
            }
            let rows = lf.select(cols).filter(drawn);
            (lf, series) =
                group_series(rows, &group_name(by), ys, &[x, ROW_ID], *top).map_err(e)?;
        }
        let shown = series.iter().filter(|s| !hidden.contains(*s));
        let any_y = shown.map(|y| within(y, y0, y1)).reduce(Expr::or).unwrap_or(lit(false));
        let df =
            lf.filter(within(x, x0, x1).and(any_y)).select([col(ROW_ID)]).collect().map_err(e)?;
        rid_values(&df).map_err(e)
    }
}

impl Sheet {
    /// `:bar` on a freq sheet: its rows (most common first) as bars.
    pub fn bars_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        let Origin::Freq { columns, .. } = &parent.origin else {
            return Err("bar: needs a frequency table (F), or :bar <x> <y>".into());
        };
        let e = |e: PolarsError| e.to_string();
        let lf = parent.view_plan();
        let names: Vec<String> =
            lf.clone().collect_schema().map_err(e)?.iter_names().map(|n| n.to_string()).collect();
        // the count column follows the (last) value column
        let value = names
            .iter()
            .position(|n| Some(n) == columns.last())
            .and_then(|i| names.get(i + 1))
            .ok_or("bar: no count column")?
            .clone();
        // `gF`'s values joined, `a,b`
        let column = columns.join(",");
        let lf = lf.select([freq_bar_label(columns).alias(column.as_str()), col(value.as_str())]);
        let (df, cut) = first_bars(lf).map_err(e)?;
        let origin = Origin::Bars {
            parent: parent.id,
            label: column,
            values: vec![value],
            rest: Vec::new(),
            horizontal: true,
        };
        Ok(Self::meta(id, format!("bar: {}{cut}", parent.name), df, origin))
    }

    /// The row ids of this freq sheet's rows, grouped by `columns`, whose bar
    /// has the label `text` (`None`: a null).
    pub fn rids_of_bar(&self, columns: &[String], text: Option<&str>) -> Result<Vec<u64>, String> {
        let label = freq_bar_label(columns);
        let hit = match text {
            Some(t) => label.eq(lit(t)),
            None => label.is_null(),
        };
        let df = self.view_plan_keeping(true, columns).filter(hit).select([col(ROW_ID)]).collect();
        df.and_then(|df| rid_values(&df)).map_err(|e| e.to_string())
    }

    /// `:bar label value,… [agg=a] [by=g,…] [top=n]` (S-71 §4, S-85): a bar per
    /// row of the view (the first 1000), labelled by `label`; more than one
    /// value: grouped bars. An `agg` groups the rows by `label` first: a bar
    /// per label, biggest first. `by` columns (S-77 §4) split each value by
    /// group ([`group_series`], `top` groups at most) and group by `label`
    /// (with `sum` when no aggregator is given).
    pub fn bar_columns_from(
        parent: &Sheet,
        id: SheetId,
        label: &str,
        values: &[String],
        agg: Option<&str>,
        by: &[String],
        top: u32,
    ) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let lf = parent.view_plan();
        let schema = lf.clone().collect_schema().map_err(e)?;
        let agg =
            agg.map(|a| Agg::parse(a).ok_or_else(|| format!("unknown agg: {a}"))).transpose()?;
        let mut names: Vec<&str> =
            std::iter::once(label).chain(values.iter().map(String::as_str)).collect();
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err("bar: a column appears twice".into());
        }
        column_type(&schema, "bar", label)?;
        // `count` and `distinct` count any column; the rest need numbers
        let counts = matches!(agg, Some(Agg::Count | Agg::Distinct));
        for v in values {
            match counts {
                true => drop(column_type(&schema, "bar", v)?),
                false => number_column(&schema, "bar", v)?,
            }
        }
        let label_text = col(label).cast(DataType::String).fill_null(lit(""));
        let grouped = !by.is_empty();
        let mut rest = Vec::new();
        let (lf, values, agg) = match group_column(&schema, "bar", by, &[label], values)? {
            None => (lf, values.to_vec(), agg),
            Some(g) => {
                let lf = lf.with_column(g);
                let (lf, series) =
                    group_series(lf, &group_name(by), values, &[label], top).map_err(e)?;
                rest = rest_series(&series, values.len(), by, top);
                (lf, series, agg.or(Some(Agg::Sum)))
            }
        };
        let (lf, values): (LazyFrame, Vec<String>) = match agg {
            None => (lf, values.to_vec()),
            Some(a) => {
                // a group's series keep their value's name
                let name = |v: &String| match grouped {
                    true => v.clone(),
                    false => columns::agg_name(v, a),
                };
                let names: Vec<String> = values.iter().map(name).collect();
                let aggs = values.iter().map(|v| {
                    let of = columns::agg_expr(v, a);
                    // a label without rows of a group has no value there: the
                    // sum of nothing is 0
                    let of = match grouped && !counts {
                        true => {
                            when(col(v.as_str()).count().gt(lit(0))).then(of).otherwise(lit(NULL))
                        }
                        false => of,
                    };
                    of.alias(name(v))
                });
                let first = col(names[0].as_str());
                let opts = SortMultipleOptions::default()
                    .with_order_descending(true)
                    .with_nulls_last(true);
                // by a group: the labels in order (weeks, dates), as an x axis
                let grouped = match grouped {
                    true => (lf.group_by([col(label)]).agg(aggs.collect::<Vec<_>>()))
                        .sort([label], SortMultipleOptions::default().with_nulls_last(true)),
                    false => lf
                        .with_column(label_text.clone().alias(label))
                        .group_by([col(label)])
                        .agg(aggs.collect::<Vec<_>>())
                        .sort_by_exprs([first], opts),
                };
                (grouped, names)
            }
        };
        let mut cols = vec![label_text];
        // a parallel float sum adds in any order: its last digits vary run to run
        let fixed = |e: Expr| match agg {
            Some(_) => e.round(9, RoundMode::default()),
            None => e,
        };
        cols.extend(values.iter().map(|v| fixed(col(v.as_str()).cast(DataType::Float64))));
        let (df, cut) = first_bars(lf.select(cols)).map_err(e)?;
        let origin = Origin::Bars {
            parent: parent.id,
            label: label.into(),
            values: values.clone(),
            rest,
            horizontal: values.len() == 1,
        };
        let name = format!("bar({label}→{}): {}{cut}", values.join(","), parent.name);
        Ok(Self::meta(id, name, df, origin))
    }
}

/// The label of a frequency table's bar: the values of `columns`, `a,b`.
fn freq_bar_label(columns: &[String]) -> Expr {
    let texts: Vec<Expr> = columns.iter().map(|c| col(c.as_str()).cast(DataType::String)).collect();
    concat_str(texts, ",", false)
}

/// The most bars a `:bar` sheet holds.
const BARS_MAX: usize = 1000;

/// The first [`BARS_MAX`] rows of `bars`; with more than that, also a note
/// for the sheet's name that says how many there are.
fn first_bars(bars: LazyFrame) -> PolarsResult<(DataFrame, String)> {
    let df = bars.clone().limit(BARS_MAX as IdxSize + 1).collect()?;
    if df.height() <= BARS_MAX {
        return Ok((df, String::new()));
    }
    let n = bars.select([len().cast(DataType::UInt64)]).collect()?;
    let n = n.columns()[0].u64()?.get(0).unwrap_or(0);
    let note = format!(" (first {} of {})", grouped(BARS_MAX as u64), grouped(n));
    Ok((df.head(Some(BARS_MAX)), note))
}

/// How many groups get their own series (and color) by default (`top=`,
/// S-85); the rest share `other`. A map always colors this many.
pub const TOP_GROUPS: u32 = 6;

/// The text label of each row's group of `by` columns (S-85): one column's
/// value as text; with several, `store=A, model=x1`. A null or empty part
/// reads `(blank)`.
pub fn group_label(by: &[String]) -> Expr {
    let part = |c: &str| {
        let text = col(c).cast(DataType::String);
        when(text.clone().is_null().or(text.clone().eq(lit(""))))
            .then(lit("(blank)"))
            .otherwise(text)
    };
    match by {
        [one] => part(one),
        by => {
            let mut parts = Vec::new();
            for (i, c) in by.iter().enumerate() {
                let sep = if i == 0 { "" } else { ", " };
                parts.push(lit(format!("{sep}{c}=")));
                parts.push(part(c));
            }
            concat_str(parts, "", false)
        }
    }
}

/// The name of the [`group_label`] column: the `by` columns joined by `,`.
pub fn group_name(by: &[String]) -> String {
    by.join(",")
}

/// The [`group_label`] of `by`, named [`group_name`], after checking each
/// `by` column exists and none of them, nor the label's name, is one of the
/// chart's `axes` or `values`. `None` without `by` columns.
pub(super) fn group_column(
    schema: &Schema,
    cmd: &str,
    by: &[String],
    axes: &[&str],
    values: &[String],
) -> Result<Option<Expr>, String> {
    if by.is_empty() {
        return Ok(None);
    }
    let name = group_name(by);
    let taken = |c: &str| axes.contains(&c) || values.iter().any(|v| v == c);
    for c in by {
        schema.get(c).ok_or_else(|| format!("{cmd}: no column {c}"))?;
        if taken(c) {
            return Err(format!("{cmd}: a column appears twice"));
        }
    }
    if taken(&name) {
        return Err(format!("{cmd}: a column appears twice"));
    }
    Ok(Some(group_label(by).alias(name)))
}

/// `ys` of `lf` split by the values of the text column `group` (S-77 §4): a
/// column per y and value, holding y on that value's rows and null
/// elsewhere. The `top` most common values get one each, most rows first;
/// the rest share `other`. A blank value reads `(blank)`. Each column is named for its
/// value, or `y value` with more than one y; a name in `keep` (the x or label
/// column), a y or an earlier name gets `#2`, `#3` until unique. The frame
/// holds the `keep` columns and the new ones.
pub fn group_series(
    lf: LazyFrame,
    group: &str,
    ys: &[String],
    keep: &[&str],
    top: u32,
) -> PolarsResult<(LazyFrame, Vec<String>)> {
    let text = col(group).cast(DataType::String).fill_null(lit(""));
    let counts = lf
        .clone()
        .group_by([text.clone().alias("__g")])
        .agg([len().alias("__n")])
        .sort_by_exprs(
            [col("__n"), col("__g")],
            SortMultipleOptions::default().with_order_descending_multi([true, false]),
        )
        .limit(top as IdxSize + 1)
        .collect()?;
    let values: Vec<String> =
        counts.column("__g")?.str()?.iter().map(|v| v.unwrap_or("").to_string()).collect();
    let other = values.len() > top as usize;
    let kept: Vec<String> = values.into_iter().take(top as usize).collect();
    let label = |v: &str| if v.is_empty() { "(blank)".to_string() } else { v.to_string() };
    let mut names: Vec<String> = Vec::new();
    let mut cols: Vec<Expr> = Vec::new();
    let unique = |want: String, names: &mut Vec<String>| {
        let taken = |n: &str| {
            keep.contains(&n) || ys.iter().any(|y| y == n) || names.iter().any(|m| m == n)
        };
        let name = unique_name(want, taken);
        names.push(name.clone());
        name
    };
    for y in ys {
        let named = |v: &str| match ys.len() {
            1 => v.to_string(),
            _ => format!("{y} {v}"),
        };
        for v in &kept {
            let name = unique(named(&label(v)), &mut names);
            let on = text.clone().eq(lit(v.as_str()));
            cols.push(when(on).then(col(y.as_str())).otherwise(lit(NULL)).alias(name));
        }
        if other {
            let name = unique(named("other"), &mut names);
            let on = kept.iter().map(|v| text.clone().eq(lit(v.as_str()))).reduce(Expr::or);
            let on = on.unwrap_or(lit(false));
            cols.push(when(on).then(lit(NULL)).otherwise(col(y.as_str())).alias(name));
        }
    }
    let cols: Vec<Expr> = keep.iter().map(|c| col(*c)).chain(cols).collect();
    Ok((lf.select(cols), names))
}

/// The names in `series` ([`group_series`] of `ys` value columns) that hold
/// the rows past the `top` groups, `other`: the last one of each value.
pub fn rest_series(series: &[String], ys: usize, by: &[String], top: u32) -> Vec<String> {
    let each = series.len() / ys.max(1);
    match !by.is_empty() && each == top as usize + 1 {
        true => series.chunks(each).filter_map(|c| c.last().cloned()).collect(),
        false => Vec::new(),
    }
}

/// `want`, or `want#2`, `want#3`, … : the first that isn't `taken`.
pub(super) fn unique_name(want: String, taken: impl Fn(&str) -> bool) -> String {
    let mut name = want.clone();
    let mut n = 1;
    while taken(&name) {
        n += 1;
        name = format!("{want}#{n}");
    }
    name
}

/// Points per y of a binned frame: each bin's (x, min) and (x, max).
pub fn plot_points(df: &DataFrame, x: &str, ys: &[String]) -> Vec<Vec<(f64, f64)>> {
    let f = |c: &str| f64s(df, c);
    let xs = f(x);
    ys.iter()
        .map(|y| {
            let (lo, hi) = plot_columns(y);
            let (lo, hi) = (f(&lo), f(&hi));
            xs.iter()
                .zip(lo.iter().zip(&hi))
                .filter_map(|(x, (a, b))| Some([(x.as_ref()?, a), (x.as_ref()?, b)]))
                .flatten()
                .filter_map(|(x, y)| Some((*x, (*y)?)))
                .collect()
        })
        .collect()
}

/// Per y of a line plot's frame: each bin's (x, mean), `None` where the
/// mean is null (the line breaks there); and each bin's (x, min, max).
/// `joined` (a plot by group, S-77 §4): no `None`s, so each series joins its
/// own bins over the bins of the other groups.
pub fn plot_lines(df: &DataFrame, x: &str, ys: &[String], joined: bool) -> Vec<LineSeries> {
    let xs = f64s(df, x);
    ys.iter()
        .map(|y| {
            let (lo, hi) = plot_columns(y);
            let (mean, lo, hi) = (f64s(df, &mean_column(y)), f64s(df, &lo), f64s(df, &hi));
            let at = |i: usize| Some((xs.get(i).copied()??, mean.get(i).copied()??));
            LineSeries {
                path: (0..xs.len()).map(at).filter(|p| p.is_some() || !joined).collect(),
                spans: (0..xs.len())
                    .filter_map(|i| Some((xs[i]?, lo.get(i).copied()??, hi.get(i).copied()??)))
                    .collect(),
            }
        })
        .collect()
}

/// One y of a line plot: see [`plot_lines`].
pub struct LineSeries {
    pub path: Vec<Option<(f64, f64)>>,
    pub spans: Vec<(f64, f64, f64)>,
}

/// One group of a map: its value, its row count and its dots.
pub struct MapGroup {
    pub name: String,
    pub rows: u64,
    pub points: Vec<(f64, f64)>,
}

/// A map's frame as points per group, most rows first; one unnamed group
/// without a group column.
pub fn map_points(df: &DataFrame, lon: &str, lat: &str, group: Option<&str>) -> Vec<MapGroup> {
    let (xs, ys) = (f64s(df, lon), f64s(df, lat));
    let gs: Vec<String> = match group.and_then(|g| df.column(g).ok()?.str().ok().cloned()) {
        Some(g) => g.iter().map(|v| v.unwrap_or("").to_string()).collect(),
        None => vec![String::new(); xs.len()],
    };
    let ns: Vec<u64> = (df.column(MAP_COUNT).ok())
        .and_then(|c| c.u32().ok().map(|a| a.iter().map(|n| u64::from(n.unwrap_or(0))).collect()))
        .unwrap_or_default();
    let mut out: Vec<MapGroup> = Vec::new();
    let mut index: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for i in 0..xs.len() {
        let (Some(x), Some(y)) = (xs[i], ys[i]) else { continue };
        let at = *index.entry(gs[i].as_str()).or_insert_with(|| {
            out.push(MapGroup { name: gs[i].clone(), rows: 0, points: Vec::new() });
            out.len() - 1
        });
        out[at].rows += ns.get(i).copied().unwrap_or(1);
        out[at].points.push((x, y));
    }
    out.sort_by(|a, b| b.rows.cmp(&a.rows).then_with(|| a.name.cmp(&b.name)));
    out
}

/// A column as `f64`s (dates as their day or tick count); empty if missing.
fn f64s(df: &DataFrame, c: &str) -> Vec<Option<f64>> {
    df.column(c)
        .ok()
        .and_then(|c| c.to_physical_repr().cast(&DataType::Float64).ok())
        .and_then(|c| c.f64().ok().map(|a| a.iter().collect()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(df: DataFrame) -> Sheet {
        Sheet::meta(0, "t".into(), df, Origin::File)
    }

    #[test]
    fn bins_keep_each_ranges_min_and_max() {
        let n = 1000i64;
        let x: Vec<i64> = (0..n).collect();
        // a slow wave with one spike up and one down
        let y: Vec<f64> = (0..n)
            .map(|i| match i {
                333 => 1e6,
                777 => -1e6,
                i => (i as f64 / 50.0).sin(),
            })
            .collect();
        let df = df!["x" => &x, "y" => &y].unwrap();
        let p = Sheet::plot_from(
            &sheet(df),
            1,
            "x",
            &["y".into()],
            &[],
            6,
            PlotStyle::Points,
            10,
            None,
        )
        .unwrap();
        let w = p.window().unwrap();
        assert!(w.height() <= 10, "{}", w.height());
        let mins = w.column("y_min").unwrap().f64().unwrap();
        let maxs = w.column("y_max").unwrap().f64().unwrap();
        assert_eq!(maxs.max(), Some(1e6));
        assert_eq!(mins.min(), Some(-1e6));
        // every bin's min/max is the brute-force one over its x range
        for b in 0..w.height() {
            let lo = (b as f64 * (n - 1) as f64 / 9.0).ceil() as usize;
            let hi = ((b + 1) as f64 * (n - 1) as f64 / 9.0).ceil() as usize;
            let part = &y[lo..hi.min(n as usize).max(lo + 1)];
            let want_max = part.iter().copied().fold(f64::MIN, f64::max);
            assert_eq!(maxs.get(b), Some(want_max), "bin {b}");
        }
        let pts = plot_points(w, "x", &["y".into()]);
        assert_eq!(pts[0].len(), 2 * w.height());
    }

    #[test]
    fn plot_refuses_text_axes_and_keeps_date_x() {
        let mut df = df!["d" => [19723i32, 19725], "s" => ["a", "b"], "v" => [1.0, 2.0]].unwrap();
        df.apply("d", |c| c.cast(&DataType::Date).unwrap()).unwrap();
        let s = sheet(df);
        let err = |x: &str, y: &str| {
            Sheet::plot_from(&s, 1, x, &[y.into()], &[], 6, PlotStyle::Points, 4, None)
                .err()
                .unwrap()
        };
        assert_eq!(err("s", "v"), "plot: x column s is str; needs numbers or dates");
        assert_eq!(err("d", "s"), "plot: s is str; needs numbers");
        let p = Sheet::plot_from(&s, 1, "d", &["v".into()], &[], 6, PlotStyle::Points, 4, None)
            .unwrap();
        assert_eq!(p.window().unwrap().column("d").unwrap().dtype(), &DataType::Date);
    }
}

#[cfg(test)]
mod chart_tests {
    use super::*;

    fn sheet(df: DataFrame) -> Sheet {
        Sheet::meta(0, "t".into(), df, Origin::File)
    }

    #[test]
    fn line_breaks_where_a_bin_has_no_y() {
        let df = df!["x" => [0.0, 1.0, 2.0, 3.0], "y" => [Some(1.0), None, Some(3.0), Some(4.0)]]
            .unwrap();
        let p =
            Sheet::plot_from(&sheet(df), 1, "x", &["y".into()], &[], 6, PlotStyle::Line, 4, None)
                .unwrap();
        let lines = plot_lines(p.window().unwrap(), "x", &["y".into()], false);
        assert_eq!(lines[0].path, [Some((0.0, 1.0)), None, Some((2.0, 3.0)), Some((3.0, 4.0))]);
        assert_eq!(lines[0].spans.len(), 3);
    }

    fn line(s: &Sheet, ys: &[&str], by: &[&str], range: Option<[f64; 2]>) -> Sheet {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Sheet::plot_from(s, 1, "x", &own(ys), &own(by), 6, PlotStyle::Line, 10, range).unwrap()
    }

    fn column(s: &Sheet, c: &str) -> Vec<Option<f64>> {
        s.window().unwrap().column(c).unwrap().f64().unwrap().iter().collect()
    }

    /// Rows that share an x draw as their average, not as a line from the
    /// lowest to the highest; a spike at its own x stays.
    #[test]
    fn line_draws_the_average_of_the_rows_of_an_x() {
        let s = sheet(df!["x" => [0, 0, 5, 5, 9], "y" => [1, 3, 10, 30, 2]].unwrap());
        let p = line(&s, &["y"], &[], None);
        assert_eq!(column(&p, "y_min"), [Some(2.0), Some(20.0), Some(2.0)]);
        assert_eq!(column(&p, "y_max"), column(&p, "y_min"));
        assert_eq!(p.state.plot.as_ref().unwrap().y, [2.0, 20.0]);
        // in no order, and downward
        let s = sheet(df!["x" => [5, 0, 9, 0], "y" => [10, 1, 2, 3]].unwrap());
        assert_eq!(
            column(&line(&s, &["y"], &[], None), "y_max"),
            [Some(2.0), Some(10.0), Some(2.0)]
        );
        let s = sheet(df!["x" => [9, 5, 5, 0], "y" => [2, 10, 30, 2]].unwrap());
        assert_eq!(
            column(&line(&s, &["y"], &[], None), "y_max"),
            [Some(2.0), Some(20.0), Some(2.0)]
        );
        let x: Vec<i32> = (0..100).collect();
        let y: Vec<i32> = x.iter().map(|x| if *x == 50 { 99 } else { 0 }).collect();
        let p = line(&sheet(df!["x" => x, "y" => y].unwrap()), &["y"], &[], None);
        assert!(column(&p, "y_max").contains(&Some(99.0)));
    }

    /// NaN and ±inf have no place on an axis: they count as null.
    #[test]
    fn plot_skips_nan_and_infinite_values() {
        let (inf, nan) = (f64::INFINITY, f64::NAN);
        let s = sheet(
            df!["x" => [0.0, 1.0, 2.0, 3.0, inf, nan], "y" => [1.0, inf, nan, 4.0, 5.0, 6.0]]
                .unwrap(),
        );
        for style in [PlotStyle::Points, PlotStyle::Line] {
            let ys = ["y".to_string()];
            let p = Sheet::plot_from(&s, 1, "x", &ys, &[], 6, style.clone(), 4, None).unwrap();
            let v = p.state.plot.as_ref().unwrap();
            assert_eq!((v.x, v.y), ([0.0, 3.0], [1.0, 4.0]), "{style:?}");
            assert_eq!(column(&p, "y_max"), [Some(1.0), None, None, Some(4.0)], "{style:?}");
        }
    }

    /// A zoomed line keeps the nearest point on each side of the view, per
    /// group: the line to it crosses the edge.
    #[test]
    fn a_zoomed_line_keeps_the_points_beside_the_view() {
        let s = sheet(
            df!["x" => [0, 1, 4, 5, 6, 9], "g" => ["a", "b", "b", "a", "b", "a"],
                "y" => [1, 2, 3, 4, 5, 6]]
            .unwrap(),
        );
        let p = line(&s, &["y"], &[], Some([4.5, 5.5]));
        assert_eq!(column(&p, "y_min"), [Some(3.0), Some(4.0), Some(5.0)]);
        // `a` is at 0 and 9, `b` at 4 and 6
        let p = line(&s, &["y"], &["g"], Some([4.5, 5.5]));
        let some = |c: &str| column(&p, c).into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(some("a_min"), [1.0, 4.0, 6.0]);
        assert_eq!(some("b_min"), [3.0, 5.0]);
        let v = p.state.plot.as_ref().unwrap();
        assert_eq!(v.x, [4.5, 5.5]);
    }

    /// Labels of a small range keep apart; those of a large one stay short.
    #[test]
    fn axis_labels_have_the_decimals_their_range_needs() {
        let at = |v, span| axis_num(v, span);
        assert_eq!([at(0.0375, 0.003), at(0.0381, 0.003)], ["0.0375", "0.0381"]);
        assert_eq!([at(1.23456, 5.0), at(1.23456, 0.5)], ["1.23", "1.235"]);
        assert_eq!(at(12.0, 0.0), "12");
        let ms = DataType::Datetime(TimeUnit::Milliseconds, None);
        assert_eq!(axis_text(1500.0, &ms, 60_000.0), "1970-01-01 00:00:01");
        assert!(axis_text(1500.0, &ms, 2_000.0).starts_with("1970-01-01 00:00:01.5"));
    }

    #[test]
    fn rest_series_are_the_last_of_each_value() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (by, s) = (names(&["g"]), names(&["a y", "other y", "a z", "other z"]));
        assert_eq!(rest_series(&s, 2, &by, 1), names(&["other y", "other z"]));
        assert!(rest_series(&s, 2, &by, 2).is_empty());
        assert!(rest_series(&s, 2, &[], 1).is_empty());
    }

    /// A bar sheet past its limit says so in its name.
    #[test]
    fn bars_past_the_limit_are_named() {
        let bars = |n: i32| {
            let s =
                sheet(df!["l" => (0..n).collect::<Vec<_>>(), "v" => vec![1; n as usize]].unwrap());
            let v = ["v".to_string()];
            Sheet::bar_columns_from(&s, 1, "l", &v, None, &[], 6).unwrap()
        };
        let s = bars(1500);
        assert!(s.name.ends_with(" (first 1,000 of 1,500)"), "{}", s.name);
        assert_eq!(s.window().unwrap().height(), 1000);
        assert!(!bars(1000).name.contains("first"));
    }

    /// S-77 §4: by a group, each series joins its own bins over the rows of
    /// the other groups.
    #[test]
    fn line_by_group_joins_each_groups_bins() {
        let df =
            df!["x" => [0.0, 1.0, 2.0], "y" => [1.0, 2.0, 3.0], "g" => ["a", "b", "a"]].unwrap();
        let p = Sheet::plot_from(
            &sheet(df),
            1,
            "x",
            &["y".into()],
            &["g".into()],
            6,
            PlotStyle::Line,
            3,
            None,
        )
        .unwrap();
        let lines =
            plot_lines(p.window().unwrap(), "x", &p.state.plot.as_ref().unwrap().series, true);
        assert_eq!(lines[0].path, [Some((0.0, 1.0)), Some((2.0, 3.0))]);
        assert_eq!(lines[1].path, [Some((1.0, 2.0))]);
    }

    #[test]
    fn map_keeps_every_point_and_counts_rows_per_dot() {
        // 1000 rows on one spot, one row far away, in two groups
        let mut lon = vec![10.0; 1000];
        let mut lat = vec![50.0; 1000];
        let mut g = vec!["a"; 1000];
        lon.push(-70.0);
        lat.push(-30.0);
        g.push("b");
        let s = sheet(df!["lon" => lon, "lat" => lat, "g" => g].unwrap());
        let m = Sheet::map_from(&s, 1, "lon", "lat", &["g".into()], [100, 40], None).unwrap();
        let groups = map_points(m.window().unwrap(), "lon", "lat", Some("g"));
        let summary: Vec<_> =
            groups.iter().map(|g| (g.name.as_str(), g.rows, g.points.len())).collect();
        assert_eq!(summary, [("a", 1000, 1), ("b", 1, 1)]);
        let v = m.state.plot.unwrap();
        assert!(v.x[0] < -70.0 && v.x[1] > 10.0 && v.y[0] < -30.0 && v.y[1] > 50.0, "{:?}", v.x);
        let twice = Sheet::map_from(&s, 1, "lon", "lat", &["lat".into()], [10, 10], None);
        assert_eq!(twice.err().unwrap(), "map: a column appears twice");
        let bad = sheet(df!["lon" => [200.0], "lat" => [0.0]].unwrap());
        let err = Sheet::map_from(&bad, 1, "lon", "lat", &[], [10, 10], None).err().unwrap();
        assert_eq!(err, "map: lon is not a longitude (−180 to 180)");
    }

    /// S-85: a group label names each `by` column once there are several;
    /// a null or empty part reads `(blank)`.
    #[test]
    fn group_label_joins_the_by_columns() {
        let df = df![
            "store" => [Some("A"), None, Some("")],
            "model" => [Some("x1"), Some("x2"), None],
        ]
        .unwrap();
        let label = |by: &[&str]| -> Vec<String> {
            let by: Vec<String> = by.iter().map(|c| c.to_string()).collect();
            let out = df.clone().lazy().select([group_label(&by).alias("g")]).collect().unwrap();
            out.column("g").unwrap().str().unwrap().iter().map(|v| v.unwrap().into()).collect()
        };
        assert_eq!(label(&["store"]), ["A", "(blank)", "(blank)"]);
        assert_eq!(
            label(&["store", "model"]),
            ["store=A, model=x1", "store=(blank), model=x2", "store=(blank), model=(blank)"]
        );
        assert_eq!(group_name(&["store".into(), "model".into()]), "store,model");
    }

    #[test]
    fn map_bounds_keep_square_dots_inside_the_world() {
        let (x, y) = map_bounds([-170.0, 170.0], [0.0, 1.0], [200, 80]);
        assert!(x[0] >= -180.0 && x[1] <= 180.0 && y[0] >= -90.0 && y[1] <= 90.0);
        let (dx, dy) = ((x[1] - x[0]) / 200.0, (y[1] - y[0]) / 80.0);
        assert!((dx - dy).abs() < 1e-9, "{dx} {dy}");
    }
}

/// The standard normal quantile of `p` in (0, 1): Acklam's rational
/// approximation, relative error below 1.2e-9.
pub fn normal_quantile(p: f64) -> f64 {
    const A: [f64; 6] = [
        -3.969683028665376e1,
        2.209460984245205e2,
        -2.759285104469687e2,
        1.38357751867269e2,
        -3.066479806614716e1,
        2.506628277459239,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e1,
        1.615858368580409e2,
        -1.556989798598866e2,
        6.680131188771972e1,
        -1.328068155288572e1,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-3,
        -3.223964580411365e-1,
        -2.400758277161838,
        -2.549732539343734,
        4.374664141464968,
        2.938163982698783,
    ];
    const D: [f64; 4] =
        [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416];
    let tail = |q: f64| {
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    const LOW: f64 = 0.02425;
    if p < LOW {
        tail((-2.0 * p.ln()).sqrt())
    } else if p > 1.0 - LOW {
        -tail((-2.0 * (1.0 - p).ln()).sqrt())
    } else {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    }
}

/// `:qq` columns: the normal quantile of each row's plotting position, and
/// the line a normal with the column's mean and stdev puts the values on.
pub const QQ_X: &str = "normal_quantile";
pub const QQ_FIT: &str = "normal_fit";

impl Sheet {
    /// `:qq column` (S-76): `parent`'s rows with a finite number in `column`, sorted
    /// by it, plus [`QQ_X`] (the normal quantile of `(i - 0.5) / n`) and
    /// [`QQ_FIT`] (`mean + stdev * x`). A snapshot, as a plot.
    pub fn qq_from(parent: &Sheet, id: SheetId, column: &str) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let mut lf = parent.view_plan();
        let schema = lf.collect_schema().map_err(e)?;
        number_column(&schema, "qq", column)?;
        if let Some(n) = [QQ_X, QQ_FIT].iter().find(|n| schema.contains(n)) {
            return Err(format!("qq: the sheet has a column {n} already"));
        }
        let c = col(column).cast(DataType::Float64);
        let mut df = lf
            .filter(c.clone().is_finite().fill_null(lit(false))) // no null, NaN or ±inf
            .sort([column], Default::default())
            .collect()
            .map_err(e)?;
        let n = df.height();
        if n < 3 {
            return Err(format!("qq: {column} has fewer than 3 numbers"));
        }
        let z: Vec<f64> = (1..=n).map(|i| normal_quantile((i as f64 - 0.5) / n as f64)).collect();
        df.with_column(Column::new(QQ_X.into(), z)).map_err(e)?;
        let df = df
            .lazy()
            .with_column((c.clone().mean() + c.std(1) * col(QQ_X)).alias(QQ_FIT))
            .collect()
            .map_err(e)?;
        let name = format!("{}_qq_{column}", parent.name);
        let mut sheet = Self::child(parent, id, name, df.lazy(), Origin::Qq { parent: parent.id });
        sheet.view.keys = vec![QQ_X.to_string()];
        Ok(sheet)
    }
}
