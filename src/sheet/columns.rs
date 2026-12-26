//! Columns sheet (S-25 P3): `C` lists a sheet's columns, one row each, as
//! VisiData's; edits there write back to the sheet (`App`, `columns.rs`).

use std::borrow::Cow;
use std::fmt;
use std::num::NonZeroUsize;

use super::*;

/// A footer row (S-36 C): an aggregator name and its text per column.
pub type FooterRow = (String, Vec<(String, String)>);

/// Column type as the columns sheet names it (VisiData's words).
pub fn type_name(dt: &DataType) -> String {
    match dt {
        d if d.is_integer() => "int".into(),
        d if d.is_float() => "float".into(),
        DataType::String => "str".into(),
        DataType::Boolean => "bool".into(),
        DataType::Date => "date".into(),
        DataType::Datetime(..) => "datetime".into(),
        DataType::List(_) => "list".into(),
        DataType::Struct(_) => "struct".into(),
        d => d.to_string(),
    }
}

/// The view casts a [`PlanStep::GroupAgg`] reads through, by their
/// columns-sheet names.
pub const AGG_CASTS: [(&str, DataType); 3] =
    [("int", DataType::Int64), ("float", DataType::Float64), ("str", DataType::String)];

/// Percentiles VisiData names `p<n>`, linear between ranks (S-42 C), plus
/// `p5` for a 95% value at risk (W-04).
const PERCENTILES: [u8; 16] = [5, 10, 20, 25, 30, 33, 40, 50, 60, 67, 70, 75, 80, 90, 95, 99];

/// An aggregator: one value for a group of values (S-25 P4), with VisiData's
/// names. `Skew`, `Kurtosis` and `Outliers` are vdrs's (S-76).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agg {
    Count,
    Distinct,
    Sum,
    Mean,
    /// The mean by its other name, which the column name keeps (`price_avg`).
    Avg,
    Median,
    Mode,
    Min,
    Max,
    Stdev,
    Skew,
    Kurtosis,
    Outliers,
    /// `p<n>`: only [`Agg::parse`] and [`Agg::expand`] make one, so `n` is
    /// one of [`PERCENTILES`].
    Percentile(u8),
}

impl Agg {
    /// Every aggregator but the percentiles, in the order `+` offers them.
    pub const NAMED: [Agg; 13] = [
        Agg::Count,
        Agg::Distinct,
        Agg::Sum,
        Agg::Mean,
        Agg::Avg,
        Agg::Median,
        Agg::Mode,
        Agg::Min,
        Agg::Max,
        Agg::Stdev,
        Agg::Skew,
        Agg::Kurtosis,
        Agg::Outliers,
    ];

    /// The aggregator `name` means.
    pub fn parse(name: &str) -> Option<Self> {
        let percentile = name.strip_prefix('p').and_then(|n| n.parse().ok());
        if let Some(n) = percentile.filter(|n| PERCENTILES.contains(n)) {
            return Some(Agg::Percentile(n));
        }
        Self::NAMED.into_iter().find(|a| a.name() == name)
    }

    /// The aggregators `name` stands for: one, or for `q<n>` the percentiles
    /// that split values into n groups (`q4` = p25 p50 p75).
    pub fn expand(name: &str) -> Option<Vec<Self>> {
        let groups = name.strip_prefix('q').and_then(|q| q.parse::<u8>().ok());
        if let Some(q) = groups.filter(|q| [3, 4, 5, 10].contains(q)) {
            let cut = |i: u8| (100.0 * i as f64 / q as f64).round() as u8;
            return Some((1..q).map(|i| Agg::Percentile(cut(i))).collect());
        }
        Some(vec![Self::parse(name)?])
    }

    /// The name commands take and column names end in.
    pub fn name(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Agg::Count => "count",
            Agg::Distinct => "distinct",
            Agg::Sum => "sum",
            Agg::Mean => "mean",
            Agg::Avg => "avg",
            Agg::Median => "median",
            Agg::Mode => "mode",
            Agg::Min => "min",
            Agg::Max => "max",
            Agg::Stdev => "stdev",
            Agg::Skew => "skew",
            Agg::Kurtosis => "kurtosis",
            Agg::Outliers => "outliers",
            Agg::Percentile(n) => return Cow::Owned(format!("p{n}")),
        })
    }

    /// One line on what it gives, for the `+` prompt's menu.
    pub fn help(self) -> &'static str {
        match self {
            Agg::Count => "number of non-null values",
            Agg::Distinct => "number of distinct non-null values",
            Agg::Sum => "sum of the values",
            Agg::Mean | Agg::Avg => "mean of the values",
            Agg::Median => "middle value",
            Agg::Mode => "most frequent value",
            Agg::Min => "smallest value",
            Agg::Max => "largest value",
            Agg::Stdev => "sample standard deviation",
            Agg::Skew => "sample skewness: 0 when symmetric",
            Agg::Kurtosis => "sample excess kurtosis: 0 for a normal distribution",
            Agg::Outliers => "values beyond 1.5 IQR from the quartiles (Tukey)",
            Agg::Percentile(_) => "percentile, linear between values",
        }
    }

    /// Only a column of numbers has it.
    pub fn needs_numbers(self) -> bool {
        match self {
            Agg::Count | Agg::Distinct | Agg::Mode | Agg::Min | Agg::Max => false,
            Agg::Sum
            | Agg::Mean
            | Agg::Avg
            | Agg::Median
            | Agg::Stdev
            | Agg::Skew
            | Agg::Kurtosis
            | Agg::Outliers
            | Agg::Percentile(_) => true,
        }
    }

    /// 0, not null, over no rows (VisiData's on an empty list).
    pub fn zero_on_empty(self) -> bool {
        matches!(self, Agg::Count | Agg::Distinct | Agg::Sum | Agg::Outliers)
    }
}

impl fmt::Display for Agg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// An aggregator over the group's rows up to this row (S-77 §3, S-94).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    Sum,
    Min,
    Max,
    Mean,
}

/// A change from the row above (S-77 §3, S-94).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Delta,
    Pct,
}

/// An aggregator a rolling window takes (S-90).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollAgg {
    Sum,
    Mean,
    Min,
    Max,
    Stdev,
}

impl RollAgg {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "sum" => RollAgg::Sum,
            "mean" => RollAgg::Mean,
            "min" => RollAgg::Min,
            "max" => RollAgg::Max,
            "stdev" => RollAgg::Stdev,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            RollAgg::Sum => "sum",
            RollAgg::Mean => "mean",
            RollAgg::Min => "min",
            RollAgg::Max => "max",
            RollAgg::Stdev => "stdev",
        }
    }
}

/// An aggregator of `:addcol-aggregate` (S-94): what each row of the new
/// column holds. `Display` writes the text [`AddcolAgg::parse`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddcolAgg {
    /// The value over the row's group.
    Group(Agg),
    Running(Running),
    /// `<agg>:<n>`: the value over this row and the `n - 1` rows above it.
    Rolling {
        agg: RollAgg,
        rows: NonZeroUsize,
    },
    Change(Change),
    /// The row's dense rank.
    Rank,
    /// `window:<before>:<after>` (S-77 §2, VisiData addcol-window): a list of
    /// the values around the row.
    Window {
        before: usize,
        after: usize,
    },
}

/// The families and their aggregators, for an error message.
pub const AGG_FAMILIES: &str = "group: count distinct sum mean avg median mode min max stdev skew kurtosis outliers p<n> q<n>; running: cumsum cummin cummax cummean; rolling: sum:<n> mean:<n> min:<n> max:<n> stdev:<n>; change: delta pct; rank; window:<before>:<after>";

impl AddcolAgg {
    /// Those with a name and no numbers in it, in the order of completion.
    pub fn named() -> impl Iterator<Item = Self> {
        let running = [Running::Sum, Running::Min, Running::Max, Running::Mean];
        (Agg::NAMED.into_iter().map(Self::Group)).chain(running.map(Self::Running)).chain([
            Self::Change(Change::Delta),
            Self::Change(Change::Pct),
            Self::Rank,
        ])
    }

    /// The aggregators `text` stands for: one, or a `q<n>`'s percentiles.
    pub fn parse(text: &str) -> Result<Vec<Self>, String> {
        if let Some(aggs) = Agg::expand(text) {
            return Ok(aggs.into_iter().map(Self::Group).collect());
        }
        let unknown = || format!("no aggregator {text:?}: {AGG_FAMILIES}");
        let one = match text.split_once(':') {
            None => Self::named().find(|a| a.to_string() == text).ok_or_else(unknown)?,
            Some(("window", size)) => {
                let (before, after) = size.split_once(':').ok_or_else(unknown)?;
                Self::Window {
                    before: before.parse().map_err(|_| unknown())?,
                    after: after.parse().map_err(|_| unknown())?,
                }
            }
            Some((agg, rows)) => {
                let rows: usize = rows.parse().map_err(|_| unknown())?;
                match (RollAgg::parse(agg), NonZeroUsize::new(rows)) {
                    (Some(agg), Some(rows)) => Self::Rolling { agg, rows },
                    _ => {
                        return Err(format!(
                            "{text}: a window takes sum, mean, min, max or stdev, over 1 or more rows"
                        ));
                    }
                }
            }
        };
        Ok(vec![one])
    }

    /// One line on what it gives, for the completion menu.
    pub fn help(self) -> &'static str {
        match self {
            Self::Group(a) => a.help(),
            Self::Running(Running::Sum) => "running total",
            Self::Running(Running::Min) => "running minimum",
            Self::Running(Running::Max) => "running maximum",
            Self::Running(Running::Mean) => "running mean",
            Self::Change(Change::Delta) => "change from the row above",
            Self::Change(Change::Pct) => "ratio change from the row above, minus 1",
            Self::Rank => "dense rank in the row order",
            Self::Rolling { .. } => "over the row and the rows above it",
            Self::Window { .. } => "list of the values around the row",
        }
    }

    /// Checked against the column's type before the step is made. A rolling
    /// aggregator isn't: Polars reports a type it can't take.
    pub fn needs_numbers(self) -> bool {
        match self {
            Self::Group(a) => a.needs_numbers(),
            Self::Running(_) | Self::Change(_) => true,
            Self::Rolling { .. } | Self::Rank | Self::Window { .. } => false,
        }
    }

    /// Its text in a column name (S-94): `stdev:20` → `stdev20`,
    /// `window:2:0` → `window2_0`. `w` keeps VisiData's `col_window`.
    pub fn column_suffix(self) -> String {
        match self {
            Self::Rolling { agg, rows } => format!("{}{rows}", agg.name()),
            Self::Window { before, after } => format!("window{before}_{after}"),
            Self::Group(_) | Self::Running(_) | Self::Change(_) | Self::Rank => self.to_string(),
        }
    }
}

impl fmt::Display for AddcolAgg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Group(a) => return a.fmt(f),
            Self::Running(Running::Sum) => "cumsum",
            Self::Running(Running::Min) => "cummin",
            Self::Running(Running::Max) => "cummax",
            Self::Running(Running::Mean) => "cummean",
            Self::Change(Change::Delta) => "delta",
            Self::Change(Change::Pct) => "pct",
            Self::Rank => "rank",
            Self::Rolling { agg, rows } => return write!(f, "{}:{rows}", agg.name()),
            Self::Window { before, after } => return write!(f, "window:{before}:{after}"),
        })
    }
}

/// `agg` of `column`'s non-null values, named `{column}_{agg}` (VisiData's
/// `aggname`).
pub fn agg_expr(column: &str, agg: Agg) -> Expr {
    agg_of(col(column), agg).alias(agg_name(column, agg))
}

/// [`agg_expr`] of the values `c` gives, unnamed.
pub fn agg_of(c: Expr, agg: Agg) -> Expr {
    match agg {
        Agg::Count => c.count().cast(DataType::Int64),
        Agg::Distinct => c.drop_nulls().n_unique().cast(DataType::Int64),
        Agg::Sum => c.sum(),
        Agg::Mean | Agg::Avg => c.mean(),
        Agg::Median => c.median(),
        // ties: the first seen, as VisiData's `statistics.mode`
        Agg::Mode => c.drop_nulls().mode(true).first(),
        Agg::Min => c.min(),
        Agg::Max => c.max(),
        Agg::Stdev => c.std(1),
        // sample statistics, as DuckDB's `skewness` and `kurtosis`
        Agg::Skew => c.skew(false),
        Agg::Kurtosis => c.kurtosis(true, false),
        Agg::Outliers => {
            let q = |p: f64| c.clone().quantile(lit(p), QuantileMethod::Linear);
            let iqr = q(0.75) - q(0.25);
            let lo = q(0.25) - lit(1.5) * iqr.clone();
            let hi = q(0.75) + lit(1.5) * iqr;
            c.clone().filter(c.clone().lt(lo).or(c.gt(hi))).count().cast(DataType::Int64)
        }
        // in the column's type: an int column's p33 is truncated, as VisiData's
        Agg::Percentile(n) => c
            .clone()
            .quantile(lit(n as f64 / 100.0), QuantileMethod::Linear)
            .cast(DataTypeExpr::OfExpr(Box::new(c))),
    }
}

/// An int with its digits grouped: `-1,234`.
fn grouped_i(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}{}", crate::sheet::grouped(v.unsigned_abs()))
}

/// VisiData's `aggname`: `{column}_{agg}`.
pub fn agg_name(column: &str, agg: Agg) -> String {
    format!("{column}_{agg}")
}

/// The aggregators `F` on `parent` adds: (column, aggregator), in the
/// order of `parent`'s visible columns (VisiData's).
pub fn freq_aggregators(parent: &Sheet) -> Vec<(String, Agg)> {
    if parent.view.aggregators.is_empty() {
        return Vec::new();
    }
    let Ok(schema) = parent.view_plan().collect_schema() else {
        return Vec::new();
    };
    schema
        .iter_names()
        .flat_map(|n| parent.view.aggregators.iter().filter(move |(c, _)| c == n.as_str()))
        .cloned()
        .collect()
}

impl Sheet {
    /// How many aggregator rows the footer has: one per `+` aggregator name
    /// on a shown column (S-36 C, as VisiData's bottom rows).
    pub fn footer_height(&self) -> usize {
        let mut names: Vec<Agg> = Vec::new();
        for &(ref c, a) in &self.view.aggregators {
            if !self.view.hidden.contains(c) && !names.contains(&a) {
                names.push(a);
            }
        }
        names.len()
    }

    /// The footer (S-36 C): a row per aggregator name, in the order the
    /// shown columns first use it, each with its value per column over every
    /// row of the filtered view, in the column's number format when it has one.
    pub fn footer_totals(&self) -> PolarsResult<Vec<FooterRow>> {
        let aggs: Vec<(String, Agg)> = freq_aggregators(self)
            .into_iter()
            .filter(|(c, _)| !self.view.hidden.contains(c))
            .collect();
        if aggs.is_empty() {
            return Ok(Vec::new());
        }
        let exprs: Vec<Expr> = aggs.iter().map(|(c, a)| agg_expr(c, *a)).collect();
        let df = self.view_plan().select(exprs).collect()?;
        let mut out: Vec<FooterRow> = Vec::new();
        for &(ref c, a) in &aggs {
            let v = df.column(&agg_name(c, a))?.get(0)?;
            let fmt = self.num_fmt(c).filter(|_| !matches!(a, Agg::Count | Agg::Distinct));
            let text = match (&v, fmt) {
                (AnyValue::Null, _) => "·".to_string(),
                (v, Some(f)) if v.is_integer() => f.int(v.extract::<i64>().unwrap_or_default()),
                (v, Some(f)) => f.float(v.extract::<f64>().unwrap_or(f64::NAN)),
                (v, None) if v.is_integer() => grouped_i(v.extract::<i64>().unwrap_or_default()),
                (v, None) => match v.extract::<f64>() {
                    Some(f) if v.dtype().is_float() => crate::sheet::stat_num(f),
                    _ => crate::sheet::any_text(v),
                },
            };
            match out.iter_mut().find(|(n, _)| *n == a.name()) {
                Some((_, cells)) => cells.push((c.clone(), text)),
                None => out.push((a.to_string(), vec![(c.clone(), text)])),
            }
        }
        Ok(out)
    }

    /// The columns sheet's `aggregators` cell: space-separated names for
    /// `column`, replacing its list. Unchanged on error.
    pub fn set_aggregators(&mut self, column: &str, names: &str) -> Result<(), String> {
        let names = self.aggregator_names(column, names)?;
        self.view.aggregators.retain(|(c, _)| c != column);
        let new = names.into_iter().map(|n| (column.to_string(), n));
        self.view.aggregators.extend(new);
        Ok(())
    }

    /// `+`: add the space-separated `names` to `column`'s aggregators
    /// (ones it has stay put). Unchanged on error.
    pub fn add_aggregators(&mut self, column: &str, names: &str) -> Result<(), String> {
        for n in self.aggregator_names(column, names)? {
            let a = (column.to_string(), n);
            if !self.view.aggregators.contains(&a) {
                self.view.aggregators.push(a);
            }
        }
        Ok(())
    }

    /// `names` split and as aggregators, checked against `column`'s type.
    pub(crate) fn aggregator_names(&self, column: &str, names: &str) -> Result<Vec<Agg>, String> {
        let dt = self
            .all_columns()
            .into_iter()
            .find(|(n, _)| n == column)
            .map(|(_, d)| d)
            .ok_or_else(|| format!("no column {column:?}"))?;
        let mut out = Vec::new();
        for n in names.split_whitespace() {
            let aggs = Agg::expand(n).ok_or_else(|| {
                let known = Agg::NAMED.map(Agg::name).join(" ");
                format!("no aggregator {n:?}: {known} q3 q4 q5 q10 p<n>")
            })?;
            if let Some(a) = aggs.iter().find(|a| a.needs_numbers() && !dt.is_numeric()) {
                return Err(format!("{a}: {column} isn't numeric ({})", type_name(&dt)));
            }
            out.extend(aggs);
        }
        Ok(out)
    }

    /// `z+`: `column_agg=value` for each of `names` over the selected rows
    /// (all rows when none are), as VisiData's status line.
    pub fn memo_aggregate(&self, column: &str, names: &str) -> Result<String, String> {
        let names = self.aggregator_names(column, names)?;
        if names.is_empty() {
            return Err("no aggregator given".into());
        }
        let mut lf = self.view_plan_rid(true);
        if !self.view.selected.is_empty() {
            lf = lf.filter(self.is_selected());
        }
        let exprs: Vec<Expr> = names.iter().map(|a| agg_expr(column, *a)).collect();
        let df = lf.select(exprs).collect().map_err(|e| e.to_string())?;
        let parts: Vec<String> = df
            .columns()
            .iter()
            .map(|c| {
                let v = c.get(0).map(|v| any_text(&v)).unwrap_or_default();
                format!("{}={v}", c.name())
            })
            .collect();
        Ok(parts.join("  "))
    }

    /// `ty` (a columns-sheet type: `int float str date currency json len`,
    /// or empty for the loaded type) on `column`. Unchanged on error.
    pub fn cast_column(&mut self, column: &str, ty: &str) -> Result<(), String> {
        let dt = match ty.trim() {
            "" => {
                let before = (self.view.type_casts.clone(), self.view.fmtstrs.clone());
                self.view.type_casts.retain(|(c, _)| c != column);
                let dt = self.view_plan().collect_schema().ok();
                if !dt
                    .and_then(|s| s.get(column).cloned())
                    .is_some_and(|d| d.is_temporal() || d.is_primitive_numeric())
                {
                    self.view.fmtstrs.retain(|(c, _)| c != column);
                }
                // unchanged when the loaded type would break the `:filter-expr`
                return self.filter_expr_holds().inspect_err(|_| {
                    (self.view.type_casts, self.view.fmtstrs) = before;
                });
            }
            "int" => DataType::Int64,
            "float" => DataType::Float64,
            "str" | "string" => DataType::String,
            "date" => crate::sheet::date_cast_type(self, column),
            "len" => LEN_CAST,
            "currency" => {
                let step = self.type_step(column, false)?;
                return self.apply_type_step(column, step).map_err(|e| format!("currency: {e}"));
            }
            // ponytail: reads the column on the UI thread for its scale
            "decimal" => {
                let step = self.type_step(column, true)?;
                return self.apply_type_step(column, step).map_err(|e| format!("decimal: {e}"));
            }
            "json" => return self.json_decode(column),
            other => {
                return Err(format!(
                    "type {other:?}: int, float, str, date, currency, decimal, json or len"
                ));
            }
        };
        self.set_type_cast(column.into(), dt)
    }

    /// The `Currency` (`decimal` false) or `Decimal` step for `column`, read
    /// from the view without `column`'s type casts: the step replaces them.
    pub fn type_step(&self, column: &str, decimal: bool) -> Result<PlanStep, String> {
        let mut bare = self.clone();
        bare.view.type_casts.retain(|(c, _)| c != column);
        let make = if decimal { decimal_step } else { currency_step };
        make(bare.view_plan(), column).map_err(|e| e.to_string())
    }

    /// Apply a [`type_step`](Self::type_step) and drop `column`'s view casts.
    /// Refused while `:filter-expr` reads `column`: the new type could break
    /// the view. Unchanged on error; undo is the caller's.
    pub fn apply_type_step(&mut self, column: &str, step: PlanStep) -> Result<(), String> {
        if self.view.filter_expr.as_deref().is_some_and(|p| reads(p, column)) {
            return Err(format!(":filter-expr reads {column}; clear it (:unfilter) first"));
        }
        let casts = self.view.type_casts.clone();
        self.view.type_casts.retain(|(c, _)| c != column);
        self.apply_step(step).map_err(|e| {
            self.view.type_casts = casts;
            e.to_string()
        })
    }

    /// Every column, hidden ones too, in the order the sheet shows them:
    /// keys first, then the plan's order.
    pub fn all_columns(&self) -> Vec<(String, DataType)> {
        let Ok(schema) = self.sorted_plan(false).collect_schema() else {
            return Vec::new();
        };
        let keys = self.view.keys.iter().filter_map(|k| schema.get(k).map(|d| (k, d)));
        // the rest in display order (S-34 `order`, a new column's place)
        let rest =
            self.display_order().into_iter().filter_map(|n| schema.get(&n).map(|d| (n, d.clone())));
        keys.map(|(n, d)| (n.clone(), d.clone())).chain(rest).collect()
    }

    /// `C`: a row per column of `of` — `name width type fmtstr value
    /// aggregators sortorder key` (VisiData's; `key` added; `fmtstr` is a
    /// float column's precision as `%.Nf`, S-32). `width` is
    /// empty for a hidden column; `value` is the cursor row's.
    pub fn columns_of(of: &Sheet, id: SheetId) -> Self {
        Self::columns_sheet(&[of], id, false)
    }

    /// `gC`: the columns of every sheet in `sheets`, a `sheet` column first.
    pub fn columns_all(sheets: &[&Sheet], id: SheetId) -> Self {
        Self::columns_sheet(sheets, id, true)
    }

    #[expect(clippy::expect_used, reason = "columns built here have one length")]
    fn columns_sheet(sheets: &[&Sheet], id: SheetId, all: bool) -> Self {
        let mut cols = Vec::new();
        let (mut sheet, mut names, mut widths, mut types, mut values) =
            (vec![], vec![], vec![], vec![], vec![]);
        let mut fmts: Vec<Option<String>> = vec![];
        let (mut aggs, mut order, mut keys) = (vec![], vec![], vec![]);
        for s in sheets {
            let shown: Vec<String> = s
                .window()
                .map(|df| df.get_column_names().iter().map(|n| n.to_string()).collect())
                .unwrap_or_default();
            let v = &s.view;
            for (n, dt) in s.all_columns() {
                let at = shown.iter().position(|c| *c == n);
                sheet.push(s.short_name());
                widths.push(match v.hidden.contains(&n) {
                    true => None,
                    false => {
                        Some(at.and_then(|i| s.state.widths.get(i)).copied().unwrap_or(0) as i64)
                    }
                });
                let cast = (v.type_casts.iter().rev()).find(|(c, _)| *c == n).map(|(_, t)| t);
                types.push(match cast {
                    Some(TypeCast { parse: Some(TextParse::Si), .. }) => "floatsi".into(),
                    Some(TypeCast { parse: Some(TextParse::Date(_)), .. }) => "customdate".into(),
                    Some(t) if t.dtype == LEN_CAST => "len".into(),
                    _ => type_name(&dt),
                });
                fmts.push(
                    v.precision
                        .iter()
                        .rev()
                        .find(|(c, _)| *c == n)
                        .map(|(_, d)| format!("%.{d}f"))
                        .or_else(|| {
                            let f = v.fmtstrs.iter().rev().find(|(c, _)| *c == n);
                            f.map(|(_, f)| f.clone())
                        })
                        .or_else(|| {
                            let e = v.enums.iter().find(|(c, _)| *c == n);
                            e.map(|(_, map)| map.clone())
                        }),
                );
                values.push(at.and_then(|i| {
                    let c = &s.window()?.columns()[i];
                    let av = c.get(v.row_cursor).ok()?;
                    (!av.is_null()).then(|| any_text(&av))
                }));
                let of_n = v.aggregators.iter().filter(|(c, _)| *c == n);
                let a: Vec<_> = of_n.map(|(_, a)| a.name()).collect();
                aggs.push(a.join(" "));
                order.push(v.sort.iter().zip(1i64..).find(|(k, _)| k.column == n).map(|(k, i)| {
                    match k.order {
                        SortOrder::Desc => -i,
                        _ => i,
                    }
                }));
                keys.push(v.keys.contains(&n));
                names.push(n.clone());
                cols.push((s.id, n));
            }
        }
        let mut columns = vec![
            Column::new("name".into(), names),
            Column::new("width".into(), widths),
            Column::new("type".into(), types),
            Column::new("fmtstr".into(), fmts),
            Column::new("value".into(), values),
            Column::new("aggregators".into(), aggs),
            Column::new("sortorder".into(), order),
            Column::new("key".into(), keys),
        ];
        if sheets.len() > 1 {
            columns.insert(0, Column::new("sheet".into(), sheet));
        }
        let df = DataFrame::new_infer_height(columns).expect("columns dataframe");
        // on the row of the column the sheet's cursor is on
        let row_cursor = match sheets {
            [one] => one
                .window()
                .and_then(|df| {
                    df.get_column_names().get(one.view.col_cursor).map(|n| n.to_string())
                })
                .and_then(|n| cols.iter().position(|(_, c)| *c == n))
                .unwrap_or(0),
            _ => 0,
        };
        let name = match sheets {
            [one] if !all => format!("{}_columns", one.name),
            _ => "all_columns".into(),
        };
        let mut sheet = Sheet::meta(id, name, df, Origin::Columns { all, cols: cols.into() });
        sheet.view.row_cursor = row_cursor;
        // VisiData's `nKeys = 2`: its rows are named `sheet,name`
        sheet.view.keys = match sheets.len() {
            1 => vec!["name".into()],
            _ => vec!["sheet".into(), "name".into()],
        };
        sheet
    }
}

/// Whether the SQL expression `pred` reads `column`.
pub(super) fn reads(pred: &str, column: &str) -> bool {
    crate::sqlexpr::parse(pred).is_ok_and(|e| e.meta().root_names().iter().any(|n| n == column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_aggregator_is_read_by_the_name_it_writes() {
        for a in Agg::NAMED.into_iter().chain(PERCENTILES.map(Agg::Percentile)) {
            assert_eq!(Agg::parse(&a.name()), Some(a));
        }
        for bad in ["", "p", "p12", "p300", "q4", "foo", "SUM"] {
            assert_eq!(Agg::parse(bad), None, "{bad}");
        }
        for q in ["q3", "q4", "q5", "q10"] {
            for a in Agg::expand(q).unwrap() {
                assert_eq!(Agg::parse(&a.name()), Some(a), "{q}");
            }
        }
        assert_eq!(Agg::expand("q7"), None);
    }

    #[test]
    fn a_column_aggregator_is_read_by_the_text_it_writes() {
        let sized = ["sum:2", "mean:1", "min:3", "max:4", "stdev:20", "window:0:1", "p90"];
        let named = AddcolAgg::named().map(|a| a.to_string());
        for text in named.chain(sized.map(String::from)) {
            let [a] = AddcolAgg::parse(&text).unwrap()[..] else { panic!("{text}") };
            assert_eq!(a.to_string(), text);
        }
        // each named one is in the error's list
        for a in AddcolAgg::named() {
            assert!(AGG_FAMILIES.split([' ', ';']).any(|w| w == a.to_string()), "{a}");
        }
    }

    #[test]
    fn a_column_aggregator_error_says_what_is_wrong() {
        for text in ["foo", "", "q7", "p12", "sum:", "sum:x", "sum:-1", "window:1", "window:1:x"] {
            let want = format!("no aggregator {text:?}: {AGG_FAMILIES}");
            assert_eq!(AddcolAgg::parse(text), Err(want));
        }
        for text in ["median:3", "foo:3", "sum:0"] {
            let want =
                format!("{text}: a window takes sum, mean, min, max or stdev, over 1 or more rows");
            assert_eq!(AddcolAgg::parse(text), Err(want));
        }
    }
}
