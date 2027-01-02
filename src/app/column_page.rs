//! The sidebar's column page (S-23 A, S-114): the statistics of a column and
//! a picture of its values: a histogram of numbers and dates, the most
//! frequent values of anything else.

use polars::prelude::*;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::complete::VALUES_ROWS;
use crate::sheet::{Sheet, any_text, fixed_num, grouped};
use crate::theme::Theme;

/// Values the page lists.
const VALUES: usize = 10;
/// Ranges the histogram counts, at most.
const BINS: usize = 24;
/// Rows of the screen the histogram takes.
const BAR_ROWS: usize = 4;
/// The widest bar of a value.
const BAR_WIDTH: usize = 12;
const EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// The column page, computed for one column.
#[derive(Debug)]
pub(super) struct ColumnPage {
    /// Name and value of each statistic the column has, as `I` names them.
    stats: Vec<(String, String)>,
    picture: Option<Picture>,
}

#[derive(Debug)]
enum Picture {
    /// Rows per range, from the least value to the greatest.
    Histogram(Vec<u64>),
    /// The most frequent values with their rows; `more`: how many others.
    /// `sampled`: counted in the first [`VALUES_ROWS`] rows.
    Values { top: Vec<(String, u64)>, more: u64, sampled: bool },
}

impl ColumnPage {
    /// Reads `column`, the only visible one of `sheet`.
    pub fn read(sheet: &Sheet, column: &str) -> Result<Self, String> {
        let text = |e: PolarsError| e.to_string();
        let plan = sheet.view_plan();
        let dtype = plan.clone().collect_schema().map_err(text)?.get(column).cloned();
        let row = Sheet::describe_from(sheet, 0)?.plan.collect().map_err(text)?;
        let stats = (row.columns().iter())
            .filter(|c| c.name() != "sheet" && c.name() != "column")
            .filter_map(|c| Some((c.name().to_string(), c.get(0).ok().filter(|v| !v.is_null())?)))
            .map(|(name, v)| (name, any_text(&v)))
            .filter(|(name, v)| name != "errors" || v != "0")
            .map(|(name, v)| {
                let number = dtype.as_ref().is_some_and(DataType::is_numeric);
                let count = matches!(name.as_str(), "errors" | "nulls" | "distinct");
                (name, if number || count { number_text(&v) } else { v })
            })
            .collect();
        let picture = match dtype {
            Some(d)
                if d.is_numeric() || (d.is_temporal() && !matches!(d, DataType::Duration(_))) =>
            {
                histogram(plan, column, &d).map_err(text)?.map(Picture::Histogram)
            }
            _ => {
                let count = |stat: &str| {
                    row.column(stat).and_then(|c| c.get(0)?.try_extract::<u64>()).unwrap_or(0)
                };
                // null is one distinct value
                let values = count("distinct").saturating_sub(count("nulls").min(1));
                top(plan, column, values).map_err(text)?
            }
        };
        Ok(Self { stats, picture })
    }

    /// The page, `width` cells wide.
    pub fn lines(&self, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let bar = Style::default().fg(theme.plan_border_fg.into());
        let mut out: Vec<Line> = (self.stats.iter())
            .map(|(name, v)| {
                Line::from(vec![Span::styled(format!("{name:<9}"), bold), Span::raw(v.clone())])
            })
            .collect();
        match &self.picture {
            None => {}
            Some(Picture::Histogram(counts)) => {
                out.extend([Line::default(), Line::styled("histogram", bold)]);
                let each = (width / counts.len()).clamp(1, 4);
                out.extend(bars(counts, each).into_iter().map(|l| Line::styled(l, bar)));
                let end = |name: &str| {
                    let found = self.stats.iter().find(|(n, _)| n == name);
                    found.map_or(String::new(), |(_, v)| v.clone())
                };
                let (min, max) = (end("min"), end("max"));
                let pad = (each * counts.len()).saturating_sub(min.width() + max.width()).max(1);
                out.push(Line::raw(format!("{min}{}{max}", " ".repeat(pad))));
            }
            Some(Picture::Values { top, more, sampled }) => {
                let note = match sampled {
                    true => format!(" (first {} rows)", grouped(u64::from(VALUES_ROWS))),
                    false => String::new(),
                };
                out.push(Line::default());
                out.push(Line::from(vec![Span::styled("top values", bold), Span::raw(note)]));
                let most = top.first().map_or(1, |(_, n)| *n).max(1);
                let count_w = top.iter().map(|(_, n)| grouped(*n).len()).max().unwrap_or(0);
                let bar_w = BAR_WIDTH.min(width / 4);
                let room = width.saturating_sub(count_w + bar_w + 2).max(1);
                // one line per value: a line break would end it
                let shown: Vec<String> = (top.iter())
                    .map(|(v, _)| super::hints::at_most(&v.replace(['\n', '\r', '\t'], " "), room))
                    .collect();
                let name_w = shown.iter().map(|v| v.width()).max().unwrap_or(0);
                for (v, (_, n)) in shown.iter().zip(top) {
                    let pad = " ".repeat(name_w - v.width());
                    let len = (*n as f64 / most as f64 * bar_w as f64).round() as usize;
                    out.push(Line::from(vec![
                        Span::raw(format!("{v}{pad} {:>count_w$} ", grouped(*n))),
                        Span::styled("■".repeat(len.max(1)), bar),
                    ]));
                }
                if *more > 0 {
                    out.push(Line::raw(format!("… {} more", grouped(*more))));
                }
            }
        }
        out
    }
}

/// The most frequent of the column's `distinct` values; `None`: it has none.
fn top(plan: LazyFrame, column: &str, distinct: u64) -> PolarsResult<Option<Picture>> {
    let sample = plan.limit(VALUES_ROWS);
    let rows =
        sample.clone().select([len()]).collect()?.columns()[0].get(0)?.try_extract::<u32>()?;
    let top = crate::sheet::top_counts(sample, column, VALUES as u32)?;
    let more = distinct.saturating_sub(top.len() as u64);
    let sampled = rows == VALUES_ROWS;
    Ok((!top.is_empty()).then_some(Picture::Values { top, more, sampled }))
}

/// How many values of `column` fall in each of at most [`BINS`] equal ranges;
/// `None` with fewer than two values to tell apart. NaN and ±inf don't count.
fn histogram(plan: LazyFrame, column: &str, dtype: &DataType) -> PolarsResult<Option<Vec<u64>>> {
    let c = || col(column).to_physical();
    let v = match dtype.is_temporal() {
        true => c().cast(DataType::Float64),
        false => col(column).cast(DataType::Float64),
    };
    let values = plan.select([v.alias("v")]).filter(col("v").is_finite());
    let ends = values.clone().select([col("v").min().alias("lo"), col("v").max().alias("hi")]);
    let ends = ends.collect()?;
    let end = |n: &str| ends.column(n).ok()?.f64().ok()?.get(0);
    let Some((lo, hi)) = end("lo").zip(end("hi")).filter(|(lo, hi)| hi > lo) else {
        return Ok(None);
    };
    let whole = dtype.is_integer() || *dtype == DataType::Date;
    let (bins, size) = match whole {
        // whole numbers per range, or some ranges would hold one more than others
        true => {
            let size = ((hi - lo + 1.0) / BINS as f64).ceil();
            (((hi - lo + 1.0) / size).ceil() as usize, size)
        }
        false => (BINS, hi / BINS as f64 - lo / BINS as f64),
    };
    let bins = bins.clamp(1, BINS);
    let bin = ((col("v") - lit(lo)) / lit(size)).floor().clip(lit(0.0), lit((bins - 1) as f64));
    let df = values
        .select([bin.cast(DataType::UInt32).alias("bin")])
        .group_by([col("bin")])
        .agg([len().cast(DataType::UInt64).alias("n")])
        .collect()?;
    let mut counts = vec![0; bins];
    for (i, n) in df.column("bin")?.u32()?.iter().zip(df.column("n")?.u64()?.iter()) {
        if let (Some(i), Some(n)) = (i, n) {
            counts[i as usize] = n;
        }
    }
    Ok(Some(counts))
}

/// `counts` as upright bars, each `each` cells wide, the highest
/// [`BAR_ROWS`] rows high. A range with any value shows at least `▁`.
fn bars(counts: &[u64], each: usize) -> Vec<String> {
    let most = counts.iter().copied().max().unwrap_or(0).max(1);
    let steps = BAR_ROWS * 8;
    let height = |n: u64| match n {
        0 => 0,
        n => ((n as f64 / most as f64 * steps as f64).round() as usize).max(1),
    };
    (0..BAR_ROWS)
        .rev()
        .map(|row| {
            let cell = |n: &u64| EIGHTHS[height(*n).saturating_sub(row * 8).min(8)];
            counts.iter().map(|n| cell(n).to_string().repeat(each)).collect()
        })
        .collect()
}

/// A number as the page shows it: about five digits, grouped from 10,000 up
/// (`2019` may be a year). Text that is no number stays.
fn number_text(text: &str) -> String {
    let grouping = |t: String, v: f64| if v.abs() < 1e4 { t.replace(',', "") } else { t };
    if let Ok(n) = text.parse::<i64>() {
        let sign = if n < 0 { "-" } else { "" };
        return grouping(format!("{sign}{}", grouped(n.unsigned_abs())), n as f64);
    }
    match text.parse::<f64>() {
        Ok(v) if v != 0.0 && v.is_finite() => {
            let decimals = 4 - v.abs().log10().floor() as i32;
            match decimals {
                13.. => format!("{v:.4e}"),
                d => grouping(fixed_num(v, d.max(2) as usize), v),
            }
        }
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        for (text, shown) in [
            ("14354.341295443543", "14,354.34"),
            ("-3.14159265", "-3.1416"),
            ("0.000123456", "0.00012346"),
            ("2019", "2019"),
            ("-1234567", "-1,234,567"),
            ("1e-20", "1.0000e-20"),
            ("0", "0"),
            ("NaN", "NaN"),
            ("i64", "i64"),
        ] {
            assert_eq!(number_text(text), shown, "{text}");
        }
    }

    fn counts(s: Series) -> Option<Vec<u64>> {
        let dtype = s.dtype().clone();
        let df = s.into_frame();
        histogram(df.lazy(), "x", &dtype).unwrap()
    }

    #[test]
    fn a_histogram_counts_every_finite_value() {
        let x = |v: &[f64]| Series::new("x".into(), v);
        let n = counts(x(&[0.0, 0.1, 1.0, f64::NAN, f64::INFINITY])).unwrap();
        assert_eq!((n.len(), n[0], n[2], n[23]), (BINS, 1, 1, 1));
        assert_eq!(counts(x(&[2.0, 2.0])), None);
        assert_eq!(counts(x(&[])), None);
        // the span is past f64
        let n = counts(x(&[f64::MIN, f64::MAX])).unwrap();
        assert_eq!(n.iter().sum::<u64>(), 2);
        // whole numbers: each range holds as many of them
        assert_eq!(counts(Series::new("x".into(), [1i64, 2, 2, 4])).unwrap(), [1, 2, 0, 1]);
        let n = counts(Series::new("x".into(), (0..48i64).collect::<Vec<_>>())).unwrap();
        assert_eq!(n, [2; 24]);
    }

    #[test]
    fn a_small_count_still_shows() {
        let rows = bars(&[1000, 1, 0], 2);
        assert_eq!(rows, ["██    ", "██    ", "██    ", "██▁▁  "]);
    }
}
