//! Columns sheet (S-25 P3): `C` lists a sheet's columns, one row each, as
//! VisiData's; edits there write back to the sheet (`App`, `columns.rs`).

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

/// Aggregators `+` offers (S-25 P4), VisiData's names; `skew`, `kurtosis`
/// and `outliers` are vdrs's (S-76).
pub const AGGREGATORS: &[&str] = &[
    "count", "distinct", "sum", "mean", "avg", "median", "mode", "min", "max", "stdev", "skew",
    "kurtosis", "outliers",
];

/// One line on what `agg` gives, for the `+` prompt's menu.
pub fn agg_help(agg: &str) -> &'static str {
    match agg {
        "count" => "number of non-null values",
        "distinct" => "number of distinct non-null values",
        "sum" => "sum of the values",
        "mean" | "avg" => "mean of the values",
        "median" => "middle value",
        "mode" => "most frequent value",
        "min" => "smallest value",
        "max" => "largest value",
        "stdev" => "sample standard deviation",
        "skew" => "sample skewness: 0 when symmetric",
        "kurtosis" => "sample excess kurtosis: 0 for a normal distribution",
        "outliers" => "values beyond 1.5 IQR from the quartiles (Tukey)",
        "cumsum" => "running total",
        "cummin" => "running minimum",
        "cummax" => "running maximum",
        "cummean" => "running mean",
        "delta" => "change from the row above",
        "pct" => "ratio change from the row above, minus 1",
        "rank" => "dense rank in the row order",
        _ => "",
    }
}

/// Aggregators that are 0, not null, over no rows (VisiData's on an
/// empty list).
pub fn zero_on_empty(agg: &str) -> bool {
    matches!(agg, "count" | "distinct" | "sum" | "outliers")
}

/// Aggregators that need numbers.
const NUMERIC: &[&str] = &["sum", "mean", "avg", "median", "stdev", "skew", "kurtosis", "outliers"];

/// Percentiles VisiData names `p<n>`, linear between ranks (S-42 C), plus
/// `p5` for a 95% value at risk (W-04).
pub const PERCENTILES: &[u32] = &[5, 10, 20, 25, 30, 33, 40, 50, 60, 67, 70, 75, 80, 90, 95, 99];

/// `p<n>` → n, when VisiData has it.
pub fn percentile(agg: &str) -> Option<u32> {
    let n = agg.strip_prefix('p')?.parse().ok()?;
    PERCENTILES.contains(&n).then_some(n)
}

/// `q<n>`: the percentiles splitting values into n groups (`q4` = p25 p50 p75).
fn quantile_group(agg: &str) -> Option<Vec<String>> {
    let q: u32 = agg.strip_prefix('q')?.parse().ok()?;
    [3, 4, 5, 10]
        .contains(&q)
        .then(|| (1..q).map(|i| format!("p{}", (100.0 * i as f64 / q as f64).round())).collect())
}

/// `window:<before>:<after>` (S-77 §2, VisiData addcol-window): the rows a
/// window column lists around each row. `None`: not a window.
pub fn window_size(agg: &str) -> Option<(usize, usize)> {
    let (before, after) = agg.strip_prefix("window:")?.split_once(':')?;
    Some((before.parse().ok()?, after.parse().ok()?))
}

/// The aggregators a rolling window takes (S-90).
pub const ROLLING: [&str; 5] = ["sum", "mean", "min", "max", "stdev"];

/// `<agg>:<n>` (S-90): `agg` over each row's window of `n` rows, the row
/// and the `n - 1` above it. `None`: not a rolling aggregator. `agg` may be
/// outside [`ROLLING`] and `n` may be 0; the caller reports that.
pub fn rolling(agg: &str) -> Option<(&str, usize)> {
    let (a, n) = agg.split_once(':')?;
    (a != "window").then_some((a, n.parse().ok()?))
}

/// The families of `:addcol-aggregate`'s aggregators (S-94): what each row
/// of the new column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggFamily {
    /// The value over the row's group ([`AGGREGATORS`], `p<n>`, `q<n>`).
    Group,
    /// The value over the group's rows up to this row.
    Running,
    /// The value over this row and the `n - 1` rows above it (`<agg>:<n>`).
    Rolling,
    /// The change from the row above.
    Change,
    /// The row's dense rank.
    Rank,
    /// A list of values around the row (`window:<before>:<after>`).
    Window,
}

/// The running aggregators (S-77 §3, S-94).
pub const RUNNING: [&str; 4] = ["cumsum", "cummin", "cummax", "cummean"];

/// The change aggregators (S-77 §3, S-94).
pub const CHANGE: [&str; 2] = ["delta", "pct"];

/// The families and their aggregators, for an error message.
pub const AGG_FAMILIES: &str = "group: count distinct sum mean avg median mode min max stdev skew kurtosis outliers p<n> q<n>; running: cumsum cummin cummax cummean; rolling: sum:<n> mean:<n> min:<n> max:<n> stdev:<n>; change: delta pct; rank; window:<before>:<after>";

/// `agg`'s family; `None` for a name no family has. A rolling name with an
/// aggregator outside [`ROLLING`] or `n` = 0 is [`AggFamily::Rolling`]; the
/// caller reports it.
pub fn agg_family(agg: &str) -> Option<AggFamily> {
    Some(match agg {
        "rank" => AggFamily::Rank,
        a if RUNNING.contains(&a) => AggFamily::Running,
        a if CHANGE.contains(&a) => AggFamily::Change,
        a if window_size(a).is_some() => AggFamily::Window,
        a if rolling(a).is_some() => AggFamily::Rolling,
        a if AGGREGATORS.contains(&a) || percentile(a).is_some() || quantile_group(a).is_some() => {
            AggFamily::Group
        }
        _ => return None,
    })
}

/// `agg` of `column`'s non-null values, named `{column}_{agg}` (VisiData's
/// `aggname`). `agg` is one of [`AGGREGATORS`].
pub fn agg_expr(column: &str, agg: &str) -> Expr {
    agg_of(col(column), agg).alias(agg_name(column, agg))
}

/// [`agg_expr`] of the values `c` gives, unnamed.
pub fn agg_of(c: Expr, agg: &str) -> Expr {
    match agg {
        "count" => c.count().cast(DataType::Int64),
        "distinct" => c.drop_nulls().n_unique().cast(DataType::Int64),
        "sum" => c.sum(),
        "mean" | "avg" => c.mean(),
        "median" => c.median(),
        // ties: the first seen, as VisiData's `statistics.mode`
        "mode" => c.drop_nulls().mode(true).first(),
        "min" => c.min(),
        "max" => c.max(),
        // sample statistics, as DuckDB's `skewness` and `kurtosis`
        "skew" => c.skew(false),
        "kurtosis" => c.kurtosis(true, false),
        "outliers" => {
            let q = |p: f64| c.clone().quantile(lit(p), QuantileMethod::Linear);
            let iqr = q(0.75) - q(0.25);
            let lo = q(0.25) - lit(1.5) * iqr.clone();
            let hi = q(0.75) + lit(1.5) * iqr;
            c.clone().filter(c.clone().lt(lo).or(c.gt(hi))).count().cast(DataType::Int64)
        }
        a => match percentile(a) {
            // in the column's type: an int column's p33 is truncated, as VisiData's
            Some(n) => c
                .clone()
                .quantile(lit(n as f64 / 100.0), QuantileMethod::Linear)
                .cast(DataTypeExpr::OfExpr(Box::new(c))),
            None => c.std(1),
        },
    }
}

/// An int with its digits grouped: `-1,234`.
fn grouped_i(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}{}", crate::sheet::grouped(v.unsigned_abs()))
}

/// VisiData's `aggname`: `{column}_{agg}`.
pub fn agg_name(column: &str, agg: &str) -> String {
    format!("{column}_{agg}")
}

/// The aggregators `F` on `parent` adds: (column, aggregator), in the
/// order of `parent`'s visible columns (VisiData's).
pub fn freq_aggregators(parent: &Sheet) -> Vec<(String, String)> {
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
        let mut names: Vec<&str> = Vec::new();
        for (c, a) in &self.view.aggregators {
            if !self.view.hidden.contains(c) && !names.contains(&a.as_str()) {
                names.push(a);
            }
        }
        names.len()
    }

    /// The footer (S-36 C): a row per aggregator name, in the order the
    /// shown columns first use it, each with its value per column over every
    /// row of the filtered view, in the column's number format when it has one.
    pub fn footer_totals(&self) -> PolarsResult<Vec<FooterRow>> {
        let aggs: Vec<(String, String)> = freq_aggregators(self)
            .into_iter()
            .filter(|(c, _)| !self.view.hidden.contains(c))
            .collect();
        if aggs.is_empty() {
            return Ok(Vec::new());
        }
        let exprs: Vec<Expr> = aggs.iter().map(|(c, a)| agg_expr(c, a)).collect();
        let df = self.view_plan().select(exprs).collect()?;
        let mut out: Vec<FooterRow> = Vec::new();
        for (c, a) in &aggs {
            let v = df.column(&agg_name(c, a))?.get(0)?;
            let fmt = self.num_fmt(c).filter(|_| !matches!(a.as_str(), "count" | "distinct"));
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
            match out.iter_mut().find(|(n, _)| n == a) {
                Some((_, cells)) => cells.push((c.clone(), text)),
                None => out.push((a.clone(), vec![(c.clone(), text)])),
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

    /// `names` split and checked against [`AGGREGATORS`] and `column`'s type.
    pub(crate) fn aggregator_names(
        &self,
        column: &str,
        names: &str,
    ) -> Result<Vec<String>, String> {
        let dt = self
            .all_columns()
            .into_iter()
            .find(|(n, _)| n == column)
            .map(|(_, d)| d)
            .ok_or_else(|| format!("no column {column:?}"))?;
        names
            .split_whitespace()
            .flat_map(|n| quantile_group(n).unwrap_or_else(|| vec![n.to_string()]))
            .map(|n| match n.as_str() {
                n if !AGGREGATORS.contains(&n) && percentile(n).is_none() => {
                    Err(format!("no aggregator {n:?}: {} q3 q4 q5 q10 p<n>", AGGREGATORS.join(" ")))
                }
                n if (NUMERIC.contains(&n) || percentile(n).is_some()) && !dt.is_numeric() => {
                    Err(format!("{n}: {column} isn't numeric ({})", type_name(&dt)))
                }
                n => Ok(n.to_string()),
            })
            .collect()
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
        let exprs: Vec<Expr> = names.iter().map(|n| agg_expr(column, n)).collect();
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
                let a: Vec<&str> = v
                    .aggregators
                    .iter()
                    .filter(|(c, _)| *c == n)
                    .map(|(_, a)| a.as_str())
                    .collect();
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
