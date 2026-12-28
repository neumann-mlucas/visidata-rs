//! Python (Polars) pieces of `:export`: the view chain and expression helpers.

use super::*;

impl Script {
    pub(super) fn py_view(
        &mut self,
        s: &Sheet,
        rid: bool,
        errs: bool,
        keep: &[String],
    ) -> Result<String, String> {
        let base = self.base(s)?;
        let v = &s.view;
        let mut ops = Vec::new();
        let carried = carries_rid(s);
        if rid && !carried {
            ops.push(".with_row_index(\"__rid\")".to_string());
        }
        if carried && !rid {
            ops.push(".drop(\"__rid\")".into());
        }
        for (c, cast) in &v.type_casts {
            let dt = &cast.dtype;
            let e = py_str(&err_col(c));
            if errs {
                ops.push(format!(".with_columns(pl.col({}).is_not_null().alias({e}))", py_str(c)));
            }
            let src = src_type(s, c);
            let text = src == Some(DataType::String);
            let number =
                src.as_ref().is_some_and(|t| t.is_primitive_numeric() || *t == DataType::Boolean);
            let parse = cast.parse.as_ref().filter(|_| text);
            if let Some(p) = parse {
                ops.push(format!(".with_columns({})", py_text_parse(c, p, dt)));
            } else if *dt == crate::sheet::LEN_CAST {
                let p = format!("pl.col({})", py_str(c));
                let len = match src {
                    Some(DataType::List(_)) => format!("{p}.list.len()"),
                    Some(DataType::Struct(f)) => {
                        let set: Vec<String> = (f.iter())
                            .map(|f| {
                                format!("{p}.struct.field({}).is_not_null()", py_str(f.name()))
                            })
                            .collect();
                        format!(
                            "pl.when({p}.is_not_null()).then(pl.sum_horizontal({}))",
                            set.join(", ")
                        )
                    }
                    _ => format!("{p}.cast(pl.Utf8).str.len_chars()"),
                };
                ops.push(format!(".with_columns({len}.cast(pl.UInt32).alias({}))", py_str(c)));
            } else if crate::reader::is_date(dt) && number {
                // as `cast_expr`: seconds since 1970, in UTC
                ops.push(format!(
                    ".with_columns((pl.col({c}).cast(pl.Float64) * 1e6).floor().cast(pl.Int64, strict=False)\
                     .cast(pl.Datetime(\"us\")).cast({}))",
                    py_dtype(dt),
                    c = py_str(c)
                ));
            } else if *dt == DataType::Date && text {
                self.need(&py_lenient_date());
                ops.push(format!(".with_columns(lenient_date({}))", py_str(c)));
            } else if matches!(dt, DataType::Datetime(..)) && text {
                self.need(&py_lenient_date());
                self.need(&py_lenient_datetime());
                ops.push(format!(".with_columns(lenient_datetime({}))", py_str(c)));
            } else {
                ops.push(format!(
                    ".with_columns(pl.col({c}).cast({}, strict=False))",
                    py_dtype(dt),
                    c = py_str(c)
                ));
            }
            if errs {
                ops.push(format!(
                    ".with_columns((pl.col({e}) & pl.col({}).is_null()).alias({e}))",
                    py_str(c)
                ));
            }
        }
        if let Some(f) = &v.filter {
            ops.push(format!(
                ".filter(pl.col({}).cast(pl.Utf8).str.contains({}))",
                py_str(&f.column),
                py_str(&f.pattern())
            ));
        }
        if let Some(p) = &v.filter_expr {
            ops.push(format!(
                ".filter(pl.sql_expr({}).fill_null(False))",
                py_str(&crate::sqlexpr::for_polars(p))
            ));
        }
        if !v.sort.is_empty() {
            let mut by: Vec<String> = Vec::new();
            let mut desc: Vec<&str> = Vec::new();
            for k in &v.sort {
                let c = py_str(&k.column);
                if s.has_range_labels(&k.column) {
                    by.push(format!(
                        "pl.col({c}).cast(pl.Utf8).str.extract({}, 1).cast(pl.Float64)",
                        py_str(RANGE_LABEL)
                    ));
                }
                by.push(c);
                desc.resize(by.len(), if k.order == SortOrder::Desc { "True" } else { "False" });
            }
            ops.push(format!(
                ".sort([{}], descending=[{d}], nulls_last=[{d}], maintain_order=True)",
                by.join(", "),
                d = desc.join(", ")
            ));
        }
        if let Some(mut cols) = visible_columns(s, keep)? {
            if rid {
                cols.push("__rid".into());
            }
            if errs {
                cols.extend(v.type_casts.iter().map(|(c, _)| err_col(c)));
            }
            let cols: Vec<String> = cols.iter().map(|c| py_str(c)).collect();
            ops.push(format!(".select([{}])", cols.join(", ")));
        }
        Ok(if ops.is_empty() { base } else { self.bind(format!("{base}{}", ops.join(""))) })
    }
}

/// Polars 2 casts no text to bool/date/datetime: parse those.
pub(super) fn py_from_text(e: &str, dtype: &DataType) -> String {
    match dtype {
        DataType::Boolean => format!("({e} == \"true\")"),
        DataType::Date => format!("{e}.str.to_date()"),
        DataType::Time => format!("{e}.str.to_time()"),
        DataType::Datetime(..) => format!("{e}.str.to_datetime().cast({})", py_dtype(dtype)),
        _ => format!("{e}.cast({})", py_dtype(dtype)),
    }
}

pub(super) fn py_step(t: &str, step: &PlanStep) -> String {
    match step {
        PlanStep::Replace { column, pattern, replacement, all, rids } => {
            let f = if *all { "replace_all" } else { "replace" };
            let v = format!(
                "pl.col({c}).str.{f}({}, {}{})",
                py_str(pattern),
                py_str(replacement),
                if literal_replace(pattern) { ", literal=True" } else { "" },
                c = py_str(column)
            );
            let v = match rids {
                Some(r) => format!(
                    "pl.when(pl.col(\"__rid\").is_in({:?})).then({v}).otherwise(pl.col({c}))",
                    &r[..],
                    c = py_str(column)
                ),
                None => v,
            };
            format!("{t} = {t}.with_columns({v}.alias({}))", py_str(column))
        }
        PlanStep::Split { column, pattern, max, name } => {
            let split = |inclusive: &str| {
                let (c, p) = (py_str(column), py_str(pattern));
                format!("pl.col({c}).cast(pl.Utf8).str.split({p}, literal=False{inclusive})")
            };
            let items = split("");
            let e = match max {
                0 => items,
                _ => format!(
                    "pl.when({items}.list.len() > {}).then(pl.concat_list({items}.list.head({max}), {}.list.slice({max}).list.join(\"\"))).otherwise({items})",
                    max.saturating_add(1),
                    split(", inclusive=True")
                ),
            };
            format!("{t} = {t}.with_columns({e}.alias({}))", py_str(name))
        }
        PlanStep::Capture { column, pattern, name } => {
            let text = format!("pl.col({}).cast(pl.Utf8)", py_str(column));
            let p = py_str(pattern);
            let fields: Vec<String> = crate::sheet::capture_fields(pattern)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(i, f)| format!("{text}.str.extract({p}, {}).alias({})", i + 1, py_str(f)))
                .collect();
            format!(
                "{t} = {t}.with_columns(pl.when({text}.str.contains({p})).then(pl.struct([{}])).otherwise(None).alias({}))",
                fields.join(", "),
                py_str(name)
            )
        }
        PlanStep::GroupAgg { agg, col: c, by, order, casts, name } => {
            use crate::sheet::columns::{AddcolAgg, Change, RollAgg, Running};
            let typed = |c: &str| match casts.iter().find(|(n, _)| n == c) {
                Some((_, dt)) => {
                    format!("pl.col({}).cast({}, strict=False)", py_str(c), py_dtype(dt))
                }
                None => format!("pl.col({})", py_str(c)),
            };
            let flags = |f: &dyn Fn(bool) -> bool| {
                let b: Vec<&str> =
                    (order.iter()).map(|(_, d)| if f(*d) { "True" } else { "False" }).collect();
                b.join(", ")
            };
            let keys: Vec<String> = order.iter().map(|(c, _)| typed(c)).collect();
            // `f` of the value with the rows in `order`, put back in row order
            let in_order = |f: &dyn Fn(&str) -> String| match order.is_empty() {
                true => f(&typed(c)),
                false => {
                    let idx = format!(
                        "pl.arg_sort_by([{}], descending=[{}], nulls_last=True, maintain_order=True)",
                        keys.join(", "),
                        flags(&|d| d)
                    );
                    let sorted = format!("{}.gather({idx})", typed(c));
                    format!("{}.gather({idx}.arg_sort())", f(&sorted))
                }
            };
            let v = match *agg {
                // as `step::dense_rank`: null the smallest, unlike `rank`
                AddcolAgg::Rank => {
                    let order = format!(
                        "pl.arg_sort_by([{}], descending=[{d}], nulls_last=[{d}], maintain_order=True)",
                        keys.join(", "),
                        d = flags(&|d| d)
                    );
                    let changed: Vec<String> = (keys.iter())
                        .map(|k| {
                            format!("{k}.gather({order}).ne_missing({k}.gather({order}).shift(1))")
                        })
                        .collect();
                    format!(
                        "(pl.any_horizontal([{}]) | (pl.int_range(pl.len()) == 0)).cast(pl.Int64).cum_sum().gather({order}.arg_sort())",
                        changed.join(", ")
                    )
                }
                AddcolAgg::Group(a) => {
                    py_agg(c, a).replace(&format!("pl.col({})", py_str(c)), &typed(c))
                }
                // as `step::running`, `change`, `rolling_agg` and `window_list`
                AddcolAgg::Running(r) => in_order(&|v| match r {
                    Running::Sum => format!("{v}.cum_sum()"),
                    Running::Min => format!("{v}.cum_min()"),
                    Running::Max => format!("{v}.cum_max()"),
                    Running::Mean => format!("({v}.cum_sum() / {v}.cum_count())"),
                }),
                AddcolAgg::Change(how) => in_order(&|v| match how {
                    Change::Delta => format!("({v} - {v}.shift(1))"),
                    Change::Pct => {
                        format!("pl.when({v}.shift(1) != 0).then({v} / {v}.shift(1) - 1)")
                    }
                }),
                AddcolAgg::Rolling { agg, rows } => in_order(&|v| {
                    let f = match agg {
                        RollAgg::Sum => "sum",
                        RollAgg::Mean => "mean",
                        RollAgg::Min => "min",
                        RollAgg::Max => "max",
                        RollAgg::Stdev => "std",
                    };
                    format!(
                        "pl.when({v}.is_not_null()).then({v}.rolling_{f}({rows}, min_samples=1))"
                    )
                }),
                AddcolAgg::Window { before, after } => in_order(&|v| {
                    let shifts: Vec<String> = (-(before as i64)..=after as i64)
                        .map(|k| format!("{v}.shift({})", -k))
                        .collect();
                    let i = "pl.int_range(pl.len())";
                    let first = format!("({before} - {i}).clip(lower_bound=0)");
                    let end = format!(
                        "(pl.min_horizontal({i} + {after}, pl.len() - 1) - {i} + {before})"
                    );
                    format!(
                        "pl.concat_list([{}]).list.slice({first}, {end} - {first} + 1)",
                        shifts.join(", ")
                    )
                }),
            };
            let over = match by.is_empty() {
                true => String::new(),
                false => {
                    let o: Vec<String> = by.iter().map(|c| typed(c)).collect();
                    format!(".over([{}])", o.join(", "))
                }
            };
            format!("{t} = {t}.with_columns({v}{over}.alias({}))", py_str(name))
        }
        PlanStep::DeleteRows { .. } | PlanStep::AddRows { .. } => String::new(), // see `steps`
        PlanStep::Json { column, dtype } => format!(
            "{t} = {t}.with_columns(pl.col({c}).str.json_decode({}))",
            py_json_dtype(dtype),
            c = py_str(column)
        ),
        PlanStep::Expand { column, fields, after } => {
            let kids = fields.iter().map(|(path, name)| {
                let get: String = path
                    .iter()
                    .map(|f| match crate::sheet::list_index(f) {
                        Some(i) => format!(".list.get({i}, null_on_oob=True)"),
                        None => format!(".struct.field({})", py_str(f)),
                    })
                    .collect();
                format!("pl.col({}){get}.alias({})", py_str(column), py_str(name))
            });
            let after_: Vec<String> = after.iter().map(|c| py_str(c)).collect();
            let cols: Vec<String> =
                std::iter::once(format!("pl.all().exclude([{}])", after_.join(", ")))
                    .chain(kids)
                    .chain(after_.iter().map(|c| format!("pl.col({c})")))
                    .collect();
            format!("{t} = {t}.select([{}])", cols.join(", "))
        }
        PlanStep::Rename { old, new } => {
            format!("{t} = {t}.rename({{{}: {}}})", py_str(old), py_str(new))
        }
        PlanStep::Currency { column, numeric: true } => {
            format!("{t} = {t}.with_columns(pl.col({c}).cast(pl.Float64))", c = py_str(column))
        }
        PlanStep::Currency { column, numeric: false } => format!(
            "{t} = {t}.with_columns(pl.col({c}).cast(pl.Utf8).str.replace_all(r\"[^0-9.\\-]\", \"\").cast(pl.Float64, strict=False))",
            c = py_str(column)
        ),
        PlanStep::Decimal { column, scale, float: true } => format!(
            "{t} = {t}.with_columns(pl.col({c}).cast(pl.Utf8).cast(pl.Decimal(38, {scale}), strict=False))",
            c = py_str(column)
        ),
        PlanStep::Decimal { column, scale, float: false } => format!(
            "_s = pl.col({c}).cast(pl.Utf8).str.replace_all(r\"[^0-9.+\\-()]\", \"\")\n\
             _d = _s.str.replace_all(r\"[()]\", \"\")\n\
             {t} = {t}.with_columns(pl.when(_s.str.starts_with(\"(\") & _s.str.ends_with(\")\")).then(pl.concat_str([pl.lit(\"-\"), _d])).otherwise(_d).cast(pl.Decimal(38, {scale}), strict=False).alias({c}))",
            c = py_str(column)
        ),
        PlanStep::Derive { name, expr, .. } => format!(
            "{t} = {t}.with_columns(pl.sql_expr({}).alias({}))",
            py_str(&crate::sqlexpr::for_polars(expr)),
            py_str(name)
        ),
        PlanStep::SetCol { column, value, rids, dtype } => format!(
            "{t} = {t}.with_columns(pl.when(pl.col(\"__rid\").is_in({rids:?}))\
             .then({v}).otherwise(pl.col({c})).alias({c}))",
            // Polars 2 casts no text to bool/date/datetime: parse those.
            v = match (value.as_deref(), dtype) {
                (Some("true"), DataType::Boolean) => "pl.lit(True)".into(),
                (Some(_), DataType::Boolean) => "pl.lit(False)".into(),
                (Some(v), DataType::Date) => format!("pl.lit({}).str.to_date()", py_str(v)),
                (Some(v), DataType::Datetime(..)) => format!(
                    "pl.lit({}).str.to_datetime().cast({t}.collect_schema()[{c}])",
                    py_str(v),
                    c = py_str(column)
                ),
                (v, _) => format!(
                    "pl.lit({}).cast({t}.collect_schema()[{c}])",
                    v.map_or("None".into(), py_str),
                    c = py_str(column)
                ),
            },
            c = py_str(column)
        ),
        PlanStep::SetExpr { column, expr, rids, .. } => format!(
            "{t} = {t}.with_columns(pl.when(pl.col(\"__rid\").is_in({rids:?}))\
             .then(pl.sql_expr({}).cast({t}.collect_schema()[{c}], strict=False)).otherwise(pl.col({c})).alias({c}))",
            py_str(&crate::sqlexpr::for_polars(expr)),
            c = py_str(column)
        ),
        PlanStep::Lookup { name, key, table, .. } => {
            let (keys, vals, dtype) = lookup_lists(table);
            let keys: Vec<String> = keys.iter().map(|k| py_str(k)).collect();
            let vals: Vec<String> =
                vals.iter().map(|v| v.as_deref().map_or("None".into(), py_str)).collect();
            let v = format!(
                "pl.col({}).cast(pl.Utf8).str.replace({}, \"${{1}}\").replace_strict([{}], [{}], default=None, return_dtype=pl.Utf8)",
                py_str(key),
                py_str(crate::sheet::LOOKUP_KEY_RE),
                keys.join(", "),
                vals.join(", ")
            );
            format!("{t} = {t}.with_columns({}.alias({}))", py_from_text(&v, &dtype), py_str(name))
        }
        PlanStep::SetCells { column, patch } => {
            let (rids, vals) = patch_lists(patch);
            let vals: Vec<String> =
                vals.iter().map(|v| v.as_deref().map_or("None".into(), py_str)).collect();
            let c = py_str(column);
            // Polars 2 casts no text to bool/date/datetime: parse those.
            let v = match patch.column(crate::sheet::PATCH_VAL).map(|c| c.dtype().clone()) {
                Ok(DataType::Boolean) => "(pl.col(\"__v\") == \"true\")".to_string(),
                Ok(DataType::Date) => "pl.col(\"__v\").str.to_date()".into(),
                Ok(DataType::Datetime(..)) => {
                    format!("pl.col(\"__v\").str.to_datetime().cast({t}.collect_schema()[{c}])")
                }
                _ => format!("pl.col(\"__v\").cast({t}.collect_schema()[{c}])"),
            };
            format!(
                "{t} = {t}.join(pl.DataFrame({{\"__rid\": {rids:?}, \"__v\": [{}]}}, schema={{\"__rid\": pl.UInt64, \"__v\": pl.Utf8}})\
                 .lazy().with_columns(pl.lit(True).alias(\"__hit\")), on=\"__rid\", how=\"left\", maintain_order=\"left\")\
                 .with_columns(pl.when(pl.col(\"__hit\").is_not_null()).then({v}).otherwise(pl.col({c})).alias({c}))\
                 .drop(\"__v\", \"__hit\")",
                vals.join(", ")
            )
        }
    }
}

pub(super) fn py_pivot_aggs(p: &str, keys: &[String], on: &str, aggs: &[(String, Agg)]) -> String {
    let list = |v: Vec<String>| format!("[{}]", v.join(", "));
    let o = py_str(on);
    let (idx, add_k) = match keys {
        [] => (vec![py_str("__k")], ".with_columns(pl.lit(0).alias(\"__k\"))"),
        k => (k.iter().map(|k| py_str(k)).collect(), ""),
    };
    let by = list(idx.iter().cloned().chain([o.clone()]).collect());
    let ks = list(keys.iter().map(|k| py_str(k)).collect());
    let idx = list(idx);
    let agg_exprs = list(aggs.iter().map(|(c, a)| py_agg(c, *a)).collect());
    let alias = list(aggs.iter().map(|(c, a)| py_str(&agg_name(c, *a))).collect());
    let pre = list(pivot_prefixes(aggs).iter().map(|s| py_str(s)).collect());
    let zero = list(
        aggs.iter()
            .map(|(_, a)| if a.zero_on_empty() { "True" } else { "False" }.to_string())
            .collect(),
    );
    format!(
        "{p}.with_columns(pl.col({o}).cast(pl.Utf8).fill_null(\"\")){add_k}\
         .group_by({by}, maintain_order=True).agg({agg_exprs}).collect()\
         .pipe(lambda g: (lambda ps: pl.DataFrame([*[ps[0][k] for k in {ks}], \
         *[(ps[i][v].fill_null(0) if {zero}[i] else ps[i][v]).alias({pre}[i] + v) \
         for v in ps[0].columns if v not in {idx} for i in range(len(ps))]]))\
         ([g.pivot(on={o}, index={idx}, values=a, aggregate_function=\"first\") for a in {alias}])).lazy()"
    )
}

/// Base column `c` holds text, so `@` parses it leniently (see `Sheet::view_plan`).
/// [`crate::sheet::columns::agg_expr`] in Polars Python.
pub(super) fn py_agg(c: &str, agg: Agg) -> String {
    let name = py_str(&agg_name(c, agg));
    format!("{}.alias({name})", py_agg_of(&format!("pl.col({})", py_str(c)), agg))
}

/// `agg` of Polars expression `c`, unnamed.
pub(super) fn py_agg_of(c: &str, agg: Agg) -> String {
    let m = match agg {
        Agg::Count => "count().cast(pl.Int64)",
        Agg::Distinct => "drop_nulls().n_unique().cast(pl.Int64)",
        Agg::Sum => "sum()",
        Agg::Mean | Agg::Avg => "mean()",
        Agg::Median => "median()",
        Agg::Mode => "drop_nulls().mode(maintain_order=True).first()",
        Agg::Min => "min()",
        Agg::Max => "max()",
        Agg::Stdev => "std()",
        Agg::Skew => "skew(bias=False)",
        Agg::Kurtosis => "kurtosis(fisher=True, bias=False)",
        Agg::Outliers => return py_outliers(c),
        // ponytail: float even on an int column (vdrs truncates to the column's type)
        Agg::Percentile(n) => &format!("quantile({}, interpolation=\"linear\")", n as f64 / 100.0),
    };
    format!("{c}.{m}")
}

/// The `outliers` aggregator of Polars expression `c`: values beyond 1.5 IQR
/// from the quartiles.
fn py_outliers(c: &str) -> String {
    let q = |p: f64| format!("{c}.quantile({p}, interpolation=\"linear\")");
    let (q1, q3) = (q(0.25), q(0.75));
    format!(
        "{c}.filter(({c} < {q1} - 1.5 * ({q3} - {q1})) | ({c} > {q3} + 1.5 * ({q3} - {q1}))).count().cast(pl.Int64)"
    )
}

/// What the read changed (`reader::CsvRead`): blank lines' all-empty rows
/// left out (S-49), text cells without leading blanks (S-48).
pub(super) fn py_strip(s: &Sheet) -> String {
    let mut out = String::new();
    if s.source.csv.blank_lines {
        out += ".filter(pl.any_horizontal(pl.all().is_not_null()))";
    } else if s.source.csv.trailing_blanks > 0 {
        let k = s.source.csv.trailing_blanks;
        out += &format!(".filter(pl.int_range(pl.len()) < pl.len() - {k})");
    }
    if s.source.csv.stripped {
        out += ".with_columns(pl.col(pl.String).str.strip_chars_start(\" \"))";
    }
    out
}

/// `pl.scan_csv` arguments matching how vdrs read this file.
pub(super) fn py_csv_args(s: &Sheet) -> Result<String, String> {
    let mut args =
        ", infer_schema_length=None, truncate_ragged_lines=True, encoding=\"utf8-lossy\""
            .to_string();
    let columns = csv_columns(s)?;
    // the names without their blanks, or with a quoted header's `""` read as
    // `"` (Polars keeps the escape; `reader::unescape_header`)
    if s.source.csv.stripped || columns.iter_names().any(|n| n.contains('"')) {
        let names: Vec<String> = columns.iter_names().map(|n| py_str(n)).collect();
        args += &format!(", new_columns=[{}]", names.join(", "));
    }
    if s.kind == SourceKind::Tsv {
        args += ", separator=\"\\t\", quote_char=None";
    }
    let dates: Vec<String> = csv_dates(s)?
        .iter()
        .map(|(n, d)| match d {
            DataType::String => format!("{}: pl.Utf8", py_str(n)),
            d => format!("{}: pl.{}", py_str(n), py_temporal(d)),
        })
        .collect();
    if !dates.is_empty() {
        args += &format!(", schema_overrides={{{}}}", dates.join(", "));
    }
    Ok(args)
}

pub(super) fn py_temporal(d: &DataType) -> &'static str {
    if *d == DataType::Date { "Date" } else { "Datetime" }
}

/// Python twin of `sheet::cast_expr` with a `TextParse` (`z%`, `z@`).
fn py_text_parse(c: &str, p: &crate::sheet::TextParse, dt: &DataType) -> String {
    let s = format!("pl.col({}).str.strip_chars()", py_str(c));
    match p {
        crate::sheet::TextParse::Si => {
            let mult: Vec<String> = crate::sheet::SI_PREFIXES
                .iter()
                .map(|(p, e)| format!("{}: {e:e}", py_str(p)))
                .collect();
            format!(
                "pl.when({s}.str.tail(1).is_in([{keys}])).then({s}.str.head(-1).cast(pl.Float64, strict=False) * {s}.str.tail(1).replace_strict({{{m}}}, default=None, return_dtype=pl.Float64))\
                 .otherwise({s}.cast(pl.Float64, strict=False)).alias({c})",
                keys = (crate::sheet::SI_PREFIXES.iter())
                    .map(|(p, _)| py_str(p))
                    .collect::<Vec<_>>()
                    .join(", "),
                m = mult.join(", "),
                c = py_str(c),
            )
        }
        crate::sheet::TextParse::Date(f) => match dt {
            DataType::Date => {
                format!("{s}.str.to_date({}, strict=False).alias({})", py_str(f), py_str(c))
            }
            _ => format!(
                "{s}.str.to_datetime({}, time_unit=\"us\", strict=False).alias({})",
                py_str(f),
                py_str(c)
            ),
        },
    }
}

/// Python twin of `sheet::lenient_date`.
pub(super) fn py_lenient_date() -> String {
    let tries: Vec<String> = DATE_LAYOUTS
        .iter()
        .map(|(layout, shape)| {
            format!(
                "        pl.when(d.str.contains({})).then(d.str.strptime(pl.Date, {}, strict=False)),",
                py_str(shape),
                py_str(layout)
            )
        })
        .collect();
    format!(
        "\ndef lenient_date(c):\n    d = pl.col(c).str.strip_chars().str.replace({}, \"\")\n    return pl.coalesce([\n{}\n    ]).alias(c)",
        py_str(DATE_TIME_PART),
        tries.join("\n")
    )
}

/// Python twin of `sheet::lenient_datetime` (S-38 C).
pub(super) fn py_lenient_datetime() -> String {
    format!(
        "\ndef lenient_datetime(c):\n    t = pl.col(c).str.strip_chars()\n    \
         p = lambda i: t.str.extract({re}, i)\n    \
         n = lambda i: p(i).cast(pl.Int64).fill_null(0)\n    \
         h, ap = n(1), p(4).str.to_lowercase()\n    \
         h = pl.when((ap == \"p\") & (h < 12)).then(h + 12).when((ap == \"a\") & (h == 12)).then(0).otherwise(h)\n    \
         return (lenient_date(c).cast(pl.Datetime(\"us\")) + pl.duration(seconds=h * 3600 + n(2) * 60 + n(3))).alias(c)",
        re = py_str(TIME_OF_DAY)
    )
}

/// Python string literal.
/// A type `:type json` inferred, as Polars Python writes it.
pub(super) fn py_json_dtype(dt: &DataType) -> String {
    match dt {
        DataType::Struct(fs) => {
            let fs: Vec<String> = fs
                .iter()
                .map(|f| format!("{}: {}", py_str(&f.name), py_json_dtype(f.dtype())))
                .collect();
            format!("pl.Struct({{{}}})", fs.join(", "))
        }
        DataType::List(inner) => format!("pl.List({})", py_json_dtype(inner)),
        DataType::Null => "pl.Null".into(),
        DataType::String => "pl.String".into(),
        d => py_dtype(d),
    }
}

pub(super) fn py_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out += &format!("\\x{:02x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// [`Binning::index`] of column `c` (a Python string): null for null and NaN.
pub(super) fn py_bin_index(c: &str, min: f64, width: f64, n: usize) -> String {
    format!(
        "((pl.col({c}).cast(pl.Float64) - {min:?}) / ({width:?} * pl.col({c}).is_not_null().cast(pl.Float64))).floor().clip(0, {last}).cast(pl.Int64, strict=False)",
        last = n - 1
    )
}

pub(super) fn py_dtype(dt: &DataType) -> String {
    match dt {
        DataType::Decimal(p, s) => format!("pl.Decimal({p}, {s})"),
        DataType::Datetime(unit, None) => format!("pl.Datetime(\"{}\")", unit.to_ascii()),
        DataType::Datetime(unit, Some(z)) => {
            format!("pl.Datetime(\"{}\", {})", unit.to_ascii(), py_str(z))
        }
        DataType::Boolean | DataType::Date | DataType::Time => format!("pl.{dt:?}"),
        t if t.is_primitive_numeric() => format!("pl.{t:?}"),
        _ => "pl.Utf8".into(),
    }
}
