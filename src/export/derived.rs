//! Derived sheets (`zM` unfurl, joins, diff, describe) as Python or SQL.

use super::*;

impl Script {
    /// The derived table, built from the parent snapshot.
    pub(super) fn derive(&mut self, l: &Lineage) -> Result<String, String> {
        let rid = matches!(l.how, Derivation::Rids(_) | Derivation::Dedupe(_));
        let errs = matches!(l.how, Derivation::Describe { .. });
        let p = self.view_with(&l.parent, rid, errs, &l.how.reads())?;
        let py = self.lang == Lang::Py;
        // a date `fmtstr` or a set number format groups freq by the text it
        // shows (S-35 C2, S-36 B)
        let shown: &[String] = match &l.how {
            Derivation::Freq { columns, bins: None } => columns,
            _ => &[],
        };
        let p = (shown.iter()).fold(p, |p, c| match (l.parent.date_fmt(c), l.parent.num_fmt(c)) {
            (Some(f), _) if py => format!(
                "{p}.with_columns(pl.col({c}).dt.strftime({f}))",
                c = py_str(c),
                f = py_str(f)
            ),
            (Some(f), _) => format!(
                "(SELECT * REPLACE (strftime({c}, {f}) AS {c}) FROM {p})",
                c = q_ident(c),
                f = q_str(f)
            ),
            (None, Some(n)) if py => {
                let c = py_str(c);
                format!("{p}.with_columns({}.alias({c}))", n.py(&c))
            }
            (None, Some(n)) => {
                let c = q_ident(c);
                format!("(SELECT * REPLACE ({} AS {c}) FROM {p})", n.sql(&c))
            }
            (None, None) => p,
        });
        // ponytail: refused, not translated; the app melts a list or struct
        // as its JSON text (`sheet::py_json`), which neither engine writes
        if let Derivation::Unpivot { on, index } = &l.how {
            let shown =
                l.parent.view_plan().collect_schema().map_err(|e| format!("export: {e}"))?;
            let nested = |c: &String| shown.get(c).is_some_and(DataType::is_nested);
            if l.parent.melt_as_text(on, index).iter().any(nested) {
                return Err("export: melt of a list or struct column isn't exported".into());
            }
        }
        let made = match &l.how {
            Derivation::MeltRegex { regex, index } => {
                melt_regex_code(py, &p, &l.parent, regex, index)?
            }
            Derivation::Copy if py => p.clone(),
            Derivation::Copy => format!("SELECT * FROM {p}"),
            Derivation::Freq { columns, bins } if py => {
                let (n, pct, hist) = freq_stat_names(columns);
                let order = if freq_keeps_order(&l.parent, columns) {
                    String::new()
                } else {
                    format!(".sort({n}, descending=True, maintain_order=True)", n = py_str(n))
                };
                let pairs = crate::sheet::columns::freq_aggregators(&l.parent);
                let aggs: String =
                    pairs.iter().map(|(c, a)| format!(", {}", py_agg(c, a))).collect();
                let c = py_str(columns.first().map_or("", String::as_str));
                let by: Vec<String> = columns.iter().map(|c| py_str(c)).collect();
                let by_value = format!(
                    "{p}.group_by({}, maintain_order=True).agg(pl.len().cast(pl.Int64).alias({n}){aggs})",
                    by.join(", "),
                    n = py_str(n)
                );
                let grouped = match bins {
                    None => by_value,
                    Some(Binning::Values { .. }) => {
                        format!("{by_value}.sort({c}, nulls_last=True, maintain_order=True)")
                    }
                    Some(Binning::Ranges { min, width, n: bins }) => {
                        let labels: Vec<String> = Binning::labels(*min, *width, *bins)
                            .iter()
                            .map(|l| py_str(l))
                            .collect();
                        let zero: String = pairs
                            .iter()
                            .filter(|(_, a)| crate::sheet::columns::zero_on_empty(a))
                            .map(|(c, a)| format!(", {}", py_str(&agg_name(c, a))))
                            .collect();
                        let names: String = pairs
                            .iter()
                            .map(|(c, a)| format!(", {}", py_str(&agg_name(c, a))))
                            .collect();
                        format!(
                            "{p}.with_columns({k}.alias(\"__vdrs_bin\"))\
                             .group_by(\"__vdrs_bin\", maintain_order=True).agg(pl.len().cast(pl.Int64).alias({n}){aggs})\
                             .pipe(lambda g: pl.concat([pl.LazyFrame({{\"__vdrs_bin\": list(range({bins})), {c}: [{labels}]}}, \
                             schema={{\"__vdrs_bin\": pl.Int64, {c}: pl.Utf8}})\
                             .join(g, on=\"__vdrs_bin\", how=\"left\", maintain_order=\"left\")\
                             .with_columns(pl.col([{n}{zero}]).fill_null(0)), \
                             g.filter(pl.col(\"__vdrs_bin\").is_null()).with_columns(pl.lit(None, pl.Utf8).alias({c}))], \
                             how=\"diagonal\")).select([{c}, {n}{names}])",
                            k = py_bin_index(&c, *min, *width, *bins),
                            labels = labels.join(", "),
                            n = py_str(n),
                        )
                    }
                };
                format!(
                    "{grouped}\
                     .with_columns((pl.col({n}).cast(pl.Float64) * 100 / pl.col({n}).cast(pl.Float64).sum()).round(2).alias({pct}))\
                     .with_columns(pl.lit({bar}).str.head(pl.col({n}) * {w} // pl.col({n}).max()).alias({hist})){order}",
                    n = py_str(n),
                    pct = py_str(pct),
                    hist = py_str(hist),
                    bar = py_str(&"■".repeat(HISTOGRAM_WIDTH)),
                    w = HISTOGRAM_WIDTH,
                )
            }
            Derivation::Freq { columns, bins: Some(Binning::Ranges { min, width, n: bins }) } => {
                let column = columns.first().map_or("", String::as_str);
                let (n, pct, hist) = freq_stat_names(columns);
                let pairs = crate::sheet::columns::freq_aggregators(&l.parent);
                let (c, nq) = (q_ident(column), q_ident(n));
                let aggs: String =
                    pairs.iter().map(|(c, a)| format!(", {}", sql_agg(c, a))).collect();
                let names: Vec<String> =
                    pairs.iter().map(|(c, a)| q_ident(&agg_name(c, a))).collect();
                let filled: String = pairs
                    .iter()
                    .zip(&names)
                    .map(|((_, a), q)| match crate::sheet::columns::zero_on_empty(a) {
                        true => format!(", coalesce(g.{q}, 0) AS {q}"),
                        false => format!(", g.{q}"),
                    })
                    .collect();
                let names: String = names.iter().map(|q| format!(", {q}")).collect();
                let g = format!(
                    "(SELECT {k} AS __vdrs_bin, count(*) AS {nq}{aggs} FROM {p} GROUP BY 1)",
                    k = sql_bin_index(&c, *min, *width, *bins),
                );
                let labels: Vec<String> =
                    Binning::labels(*min, *width, *bins).iter().map(|l| q_str(l)).collect();
                let order = if freq_keeps_order(&l.parent, columns) {
                    "__vdrs_bin NULLS LAST".to_string()
                } else {
                    format!("{nq} DESC, __vdrs_bin NULLS LAST")
                };
                format!(
                    "SELECT {c}, {nq}{names}, round_even({nq} * 100.0 / sum({nq}) OVER (), 2) AS {pct},\n\
                     repeat('■', ({nq} * {w} // max({nq}) OVER ())::INTEGER) AS {hist}\n\
                     FROM (SELECT b.{c}, coalesce(g.{nq}, 0) AS {nq}{filled}, b.__vdrs_bin \
                     FROM (SELECT unnest(range({bins})) AS __vdrs_bin, unnest([{labels}]) AS {c}) b \
                     LEFT JOIN {g} g ON b.__vdrs_bin = g.__vdrs_bin \
                     UNION ALL BY NAME SELECT NULL::VARCHAR AS {c}, * FROM {g} WHERE __vdrs_bin IS NULL) \
                     ORDER BY {order}",
                    labels = labels.join(", "),
                    pct = q_ident(pct),
                    hist = q_ident(hist),
                    w = HISTOGRAM_WIDTH,
                )
            }
            Derivation::Freq { columns, bins } => {
                let (n, pct, hist) = freq_stat_names(columns);
                // first-seen order: DuckDB keeps the scan's order
                // (preserve_insertion_order)
                let from = format!("(SELECT *, row_number() OVER () AS __pos FROM {p})");
                // `numeric_binning` on few ints: one bin per value, ascending
                let first = match bins {
                    Some(_) => format!("{} NULLS LAST", q_ident(&columns.concat())),
                    None => "min(__pos)".to_string(),
                };
                let order = if freq_keeps_order(&l.parent, columns) {
                    first
                } else {
                    format!("{n} DESC, {first}", n = q_ident(n))
                };
                let aggs: String = crate::sheet::columns::freq_aggregators(&l.parent)
                    .iter()
                    .map(|(c, a)| format!(", {}", sql_agg(c, a)))
                    .collect();
                format!(
                    "SELECT {c}, count(*) AS {n}{aggs}, round_even(count(*) * 100.0 / sum(count(*)) OVER (), 2) AS {pct},\n\
                     repeat('■', (count(*) * {w} // max(count(*)) OVER ())::INTEGER) AS {hist}\n\
                     FROM {from} GROUP BY {c} ORDER BY {order}",
                    c = (columns.iter().map(|c| q_ident(c))).collect::<Vec<_>>().join(", "),
                    n = q_ident(n),
                    pct = q_ident(pct),
                    hist = q_ident(hist),
                    w = HISTOGRAM_WIDTH,
                )
            }
            Derivation::Rids(rids) | Derivation::Dedupe(rids) => {
                let ids: Vec<String> = rids.iter().map(|r| r.to_string()).collect();
                if py {
                    format!(
                        "{p}.filter(pl.col(\"__rid\").is_in([{}])).drop(\"__rid\")",
                        ids.join(", ")
                    )
                } else {
                    format!(
                        "SELECT * EXCLUDE (__rid) FROM {p} WHERE __rid IN ({})",
                        if ids.is_empty() { "NULL".into() } else { ids.join(", ") }
                    )
                }
            }
            Derivation::Values { column, key, values, except } => {
                // as `Sheet::rows_with_values`: a float `-0.0` matches as `0.0`
                let float = matches!(key, DiveKey::Value) && l.parent.is_float_column(column);
                let text: Vec<&String> = values.iter().flatten().collect();
                let null = values.iter().any(Option::is_none);
                if py {
                    let list: Vec<String> = text.iter().map(|t| py_str(t)).collect();
                    let c = py_str(column);
                    let k = match key {
                        DiveKey::Value if float => {
                            format!("pl.when(pl.col({c}) == 0).then(0.0).otherwise(pl.col({c}))")
                        }
                        DiveKey::Value => format!("pl.col({c})"),
                        DiveKey::Fmt(f) => format!("pl.col({c}).dt.strftime({})", py_str(f)),
                        DiveKey::Num(f) => num_fmt(f)?.py(&c),
                        DiveKey::Bin { min, width, n } => py_bin_index(&c, *min, *width, *n),
                    };
                    let or_null = if null { format!(" | {k}.is_null()") } else { String::new() };
                    let pred = format!("{k}.cast(pl.Utf8).is_in([{}]){or_null}", list.join(", "));
                    match except {
                        true => format!("{p}.filter(~({pred}).fill_null(False))"),
                        false => format!("{p}.filter({pred})"),
                    }
                } else {
                    let list: Vec<String> = text.iter().map(|t| q_str(t)).collect();
                    let c = q_ident(column);
                    let k = match key {
                        DiveKey::Value if float => {
                            format!("(CASE WHEN {c} = 0 THEN 0.0 ELSE {c} END)")
                        }
                        DiveKey::Value => c.clone(),
                        DiveKey::Fmt(f) => format!("strftime({c}, {})", q_str(f)),
                        DiveKey::Num(f) => num_fmt(f)?.sql(&c),
                        DiveKey::Bin { min, width, n } => sql_bin_index(&c, *min, *width, *n),
                    };
                    let mut w = if list.is_empty() {
                        "FALSE".to_string()
                    } else {
                        let dt = match key {
                            DiveKey::Value => typed_type(&l.parent, column),
                            _ => DataType::String,
                        };
                        format!("{} IN ({})", sql_text(&k, &dt), list.join(", "))
                    };
                    if null {
                        w += &format!(" OR {k} IS NULL");
                    }
                    match except {
                        true => format!("SELECT * FROM {p} WHERE NOT COALESCE({w}, FALSE)"),
                        false => format!("SELECT * FROM {p} WHERE {w}"),
                    }
                }
            }
            Derivation::Sql { query, others } => {
                let mut tables = vec![("self".to_string(), p.clone())];
                for o in others {
                    tables.push((format!("s{}", o.id), self.view(o, false)?));
                }
                if py {
                    let frames: Vec<String> =
                        tables.iter().map(|(n, t)| format!("{}: {t}", py_str(n))).collect();
                    format!(
                        "pl.SQLContext(frames={{{}}}).execute({})",
                        frames.join(", "),
                        py_str(query)
                    )
                } else {
                    let ctes: Vec<String> =
                        tables.iter().map(|(n, t)| format!("{n} AS (SELECT * FROM {t})")).collect();
                    let query = query.trim().trim_end_matches(';');
                    // Only one WITH per query: the user's joins ours.
                    let word = query.split_whitespace().next().unwrap_or_default();
                    if word.eq_ignore_ascii_case("with") {
                        format!("WITH {},\n{}", ctes.join(", "), &query[4..])
                    } else {
                        format!("WITH {}\n{query}", ctes.join(", "))
                    }
                }
            }
            Derivation::Join { right, keys, right_keys, how } => {
                let (right, _) = &crate::sheet::with_keys(right, right_keys, keys)?;
                let r = self.view(right, false)?;
                join_code(py, &p, &r, &l.parent, right, keys, *how, None)?
            }
            Derivation::Diff { other, keys } => {
                let r = self.view(other, false)?;
                let flag = |t: &str, f: &str| {
                    if py {
                        format!("{t}.with_columns(pl.lit(True).alias({}))", py_str(f))
                    } else {
                        format!("(SELECT *, TRUE AS {f} FROM {t})")
                    }
                };
                let (fp, fr) = (flag(&p, DIFF_LEFT), flag(&r, DIFF_RIGHT));
                let j = join_code(
                    py,
                    &fp,
                    &fr,
                    &l.parent,
                    other,
                    keys,
                    JoinHow::Full,
                    Some(DIFF_RIGHT),
                )?;
                diff_code(py, &j, &l.parent, other, keys)?
            }
            Derivation::Describe { aggs } => describe_code(py, &p, &l.parent, aggs)?,
            // ponytail: no script; Polars' transpose if exports of it matter
            Derivation::Transpose => return Err("export: a transposed sheet has no script".into()),
            Derivation::Corr => corr_code(py, &p, &l.parent)?,
            Derivation::Unfurl { column, empty } => unfurl_code(py, &p, &l.parent, column, *empty)?,
            Derivation::PivotCount { keys, on, aggs } if !aggs.is_empty() => {
                if py {
                    py_pivot_aggs(&p, keys, on, aggs)
                } else {
                    sql_pivot_aggs(&p, keys, (on, &typed_type(&l.parent, on)), aggs)
                }
            }
            Derivation::PivotCount { keys, on, .. } => {
                let on_py = py_str(on);
                match (py, keys.is_empty()) {
                    (true, false) => format!(
                        "{p}.with_columns(pl.col({on_py}).cast(pl.Utf8).fill_null(\"\"))\
                         .group_by([{k}, {on_py}], maintain_order=True).len().with_columns(pl.col(\"len\").cast(pl.Int64)).collect()\
                         .pivot(on={on_py}, index=[{k}], values=\"len\", aggregate_function=\"first\").lazy()\
                         .with_columns(pl.exclude([{k}]).fill_null(0))",
                        k = keys.iter().map(|k| py_str(k)).collect::<Vec<_>>().join(", ")
                    ),
                    (true, true) => format!(
                        "{p}.with_columns(pl.col({on_py}).cast(pl.Utf8).fill_null(\"\"))\
                         .group_by({on_py}, maintain_order=True).len().with_columns(pl.lit(0).alias(\"__k\")).collect()\
                         .pivot(on={on_py}, index=\"__k\", values=\"len\").drop(\"__k\").lazy()\
                         .select(pl.all().cast(pl.Int64))"
                    ),
                    (false, _) => {
                        sql_pivot(&p, keys, (on, &typed_type(&l.parent, on)), "count(*)", "")
                            .replace("USING first(__v)", "USING coalesce(first(__v), 0)")
                    }
                }
            }
            Derivation::Unpivot { on, index } if py => format!(
                "{p}{text}.with_row_index(\"{m}\").unpivot(on=[{}], index=[{}], variable_name=\"{var}\", value_name=\"{val}\")\
                 .filter(pl.col(\"{val}\").is_not_null()).sort(\"{m}\", maintain_order=True).drop(\"{m}\")\
                 .rename({{\"{var}\": \"Variable\", \"{val}\": \"Value\"}})",
                on.iter().map(|c| py_str(c)).collect::<Vec<_>>().join(", "),
                index
                    .iter()
                    .map(String::as_str)
                    .chain([MELT_ROW])
                    .map(py_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                m = MELT_ROW,
                var = MELT_VAR,
                val = MELT_VAL,
                // as `Sheet::unpivot_from`: mixed types melt as text
                text = match l.parent.melt_as_text(on, index).as_slice() {
                    [] => String::new(),
                    t => format!(
                        ".with_columns(pl.col({}).cast(pl.Utf8))",
                        t.iter().map(|c| py_str(c)).collect::<Vec<_>>().join(", ")
                    ),
                },
            ),
            Derivation::Unpivot { on, index } => {
                let keep: Vec<String> = index
                    .iter()
                    .map(|c| q_ident(c))
                    .chain([
                        format!("{MELT_VAR} AS \"Variable\""),
                        format!("{MELT_VAL} AS \"Value\""),
                    ])
                    .collect();
                let text: Vec<String> = (l.parent.melt_as_text(on, index).iter())
                    .map(|c| {
                        let q = q_ident(c);
                        format!("{} AS {q}", sql_text(&q, &typed_type(&l.parent, c)))
                    })
                    .collect();
                let p = match text.is_empty() {
                    true => p.to_string(),
                    false => format!("(SELECT * REPLACE ({}) FROM {p})", text.join(", ")),
                };
                format!(
                    "SELECT {} FROM {p} UNPIVOT ({MELT_VAL} FOR {MELT_VAR} IN ({}))",
                    keep.join(", "),
                    on.iter().map(|c| q_ident(c)).collect::<Vec<_>>().join(", ")
                )
            }
            Derivation::Pivot { index, on, values, agg } => {
                // Aggregate first, as the app's numbers come out: an absent
                // cell stays null; a sum over only nulls is 0.
                let v = q_ident(values);
                let (py_agg, sql_agg) = match agg.as_str() {
                    "sum" => ("sum()", format!("coalesce(sum({v}), 0)")),
                    "mean" | "avg" | "average" => ("mean()", format!("avg({v})")),
                    "count" | "len" => ("len().cast(pl.Int64)", "count(*)".to_string()),
                    "max" => ("max()", format!("max({v})")),
                    "min" => ("min()", format!("min({v})")),
                    "first" => ("first()", format!("first({v})")),
                    "last" => ("last()", format!("last({v})")),
                    other => {
                        return Err(format!("export: Lua aggregator {other:?} can't be exported"));
                    }
                };
                if py {
                    // `on`, `index` and `values` may be one column, as in the
                    // app: group and pivot on copies. `on` as the text of each
                    // value's first row: `group_by` writes `-0.0` as `0.0`
                    format!(
                        "{p}.with_columns(pl.col({o}).cast(pl.String).first().over({o}).alias(\"__vdrs_on\"), pl.col({vs}).alias(\"__vdrs_v\"))\
                         .group_by([*{i}, \"__vdrs_on\"], maintain_order=True).agg(pl.col(\"__vdrs_v\").{py_agg}).collect()\
                         .pivot(on=\"__vdrs_on\", index={i}, values=\"__vdrs_v\", aggregate_function=\"first\").lazy()",
                        o = py_str(on),
                        i = format!(
                            "[{}]",
                            index.iter().map(|c| py_str(c)).collect::<Vec<_>>().join(", ")
                        ),
                        vs = py_str(values),
                    )
                } else {
                    // the app's pivot names a null `null`, as Polars does
                    sql_pivot(&p, index, (on, &typed_type(&l.parent, on)), &sql_agg, "null")
                }
            }
        };
        Ok(match l.added.is_empty() {
            true => made,
            false => added_aggrs(py, &made, &p, l),
        })
    }
}

/// `pivot`, a pivot of view `p`, with the columns `:addcol-aggr` added, as
/// `Sheet::add_aggrs`.
fn added_aggrs(py: bool, pivot: &str, p: &str, l: &Lineage) -> String {
    let keys = match &l.how {
        Derivation::Pivot { index, .. } => index.as_slice(),
        Derivation::PivotCount { keys, .. } => keys.as_slice(),
        _ => &[],
    };
    let aggs = l.added.iter().map(|(c, a)| if py { py_agg(c, a) } else { sql_agg(c, a) });
    let aggs = aggs.collect::<Vec<_>>().join(", ");
    let list = |q: fn(&str) -> String| keys.iter().map(|k| q(k)).collect::<Vec<_>>().join(", ");
    match (py, keys.is_empty()) {
        (true, true) => format!("{pivot}.join({p}.select([{aggs}]), how=\"cross\")"),
        (true, false) => format!(
            "{pivot}.join({p}.group_by([{k}], maintain_order=True).agg([{aggs}]), on=[{k}], \
             how=\"left\", nulls_equal=True, maintain_order=\"left\")",
            k = list(py_str)
        ),
        (false, true) => format!("SELECT * FROM ({pivot}) CROSS JOIN (SELECT {aggs} FROM {p})"),
        (false, false) => {
            let on: Vec<String> = keys
                .iter()
                .map(|k| format!("__t.{k} IS NOT DISTINCT FROM __g.{k}", k = q_ident(k)))
                .collect();
            let k = list(q_ident);
            format!(
                "SELECT __t.* EXCLUDE (__r), __g.* EXCLUDE ({k}) \
                 FROM (SELECT *, row_number() OVER () AS __r FROM ({pivot})) __t \
                 LEFT JOIN (SELECT {k}, {aggs} FROM {p} GROUP BY ALL) __g ON {} ORDER BY __r",
                on.join(" AND ")
            )
        }
    }
}

/// `zM` of view `p`, as `Sheet::unfurl_from`.
pub(super) fn unfurl_code(
    py: bool,
    p: &str,
    parent: &Sheet,
    column: &str,
    empty: bool,
) -> Result<String, String> {
    // ponytail: refused, not translated; add when an export needs it
    if empty {
        return Err("export: zM under unfurl_empty isn't exported".into());
    }
    use crate::sheet::{UNFURL_ROW as U, Unfurl, unfurl_kind};
    let cols = columns(parent)?;
    let dt = &cols
        .iter()
        .find(|(n, _)| n == column)
        .ok_or_else(|| format!("export: no column {column}"))?
        .1;
    let kind = unfurl_kind(dt)?;
    let is_struct = matches!(kind, Unfurl::Struct { .. });
    let (key, val) = (format!("{column}_key"), format!("{column}_value"));
    let names = |k: String, v: String, q: &dyn Fn(&str) -> String| -> String {
        cols.iter()
            .map(|(n, _)| match n == column {
                true => format!("{k}, {v}"),
                false => q(n),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    Ok(if py {
        let c = py_str(column);
        let items = match &kind {
            Unfurl::List => format!("pl.col({c})"),
            Unfurl::Struct { fields, text } => {
                let cast = if *text { ".cast(pl.Utf8)" } else { "" };
                let parts: Vec<String> = fields
                    .iter()
                    .map(|f| {
                        format!(
                            "pl.struct(pl.lit({f}).alias(\"k\"), pl.col({c}).struct.field({f}){cast}.alias(\"v\"))",
                            f = py_str(f)
                        )
                    })
                    .collect();
                format!("pl.concat_list([{}])", parts.join(", "))
            }
            Unfurl::Scalar => format!("pl.concat_list([pl.col({c})])"),
        };
        let (k, v) = if is_struct {
            (format!("pl.col({c}).struct.field(\"k\")"), format!("pl.col({c}).struct.field(\"v\")"))
        } else {
            (
                format!("pl.int_range(pl.len(), dtype=pl.Int64).over(\"{U}\")"),
                format!("pl.col({c})"),
            )
        };
        format!(
            "{p}.with_row_index(\"{U}\").with_columns({items}.alias({c})).explode({c}).select([{}])",
            names(
                format!("{k}.alias({})", py_str(&key)),
                format!("{v}.alias({})", py_str(&val)),
                &|n| format!("pl.col({})", py_str(n))
            )
        )
    } else {
        let c = q_ident(column);
        let items = match &kind {
            Unfurl::List => format!("CASE WHEN {c} IS NULL THEN [NULL] ELSE {c} END"),
            Unfurl::Struct { fields, text } => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|f| {
                        let v = format!("struct_extract({c}, {})", q_str(f));
                        let v = if *text { format!("CAST({v} AS VARCHAR)") } else { v };
                        format!("{{'k': {}, 'v': {v}}}", q_str(f))
                    })
                    .collect();
                format!("[{}]", parts.join(", "))
            }
            Unfurl::Scalar => format!("[{c}]"),
        };
        let (k, v) = if is_struct {
            ("struct_extract(__e, 'k')", "struct_extract(__e, 'v')")
        } else {
            ("__i", "__e")
        };
        format!(
            "SELECT {} FROM (SELECT *, generate_subscripts(__l, 1) - 1 AS __i, unnest(__l) AS __e \
             FROM (SELECT *, row_number() OVER () AS {U}, {items} AS __l FROM {p}) WHERE len(__l) > 0) \
             ORDER BY {U}, __i",
            names(format!("{k} AS {}", q_ident(&key)), format!("{v} AS {}", q_ident(&val)), &|n| {
                q_ident(n)
            })
        )
    })
}

/// `:melt-regex` of view `p` (sheet `parent`), as `Sheet::melt_regex_from`:
/// one list per output column, exploded together.
fn melt_regex_code(
    py: bool,
    p: &str,
    parent: &Sheet,
    regex: &str,
    index: &[String],
) -> Result<String, String> {
    let g = crate::sheet::MeltGroups::of(parent, regex, index)?;
    let types = columns(parent)?;
    let of = |c: &str| types.iter().find(|(n, _)| n == c).map(|(_, t)| t);
    // refused as a nested `Derivation::Unpivot` is
    if g.text.iter().any(|c| of(c).is_some_and(DataType::is_nested)) {
        return Err("export: melt of a list or struct column isn't exported".into());
    }
    let as_text = |c: &String| g.text.contains(c);
    let names = g.variables.iter().enumerate().map(|(i, name)| {
        let list: Vec<String> = (g.rows.iter())
            .map(|(v, _)| match py {
                true => format!("pl.lit({})", py_str(&v[i])),
                false => crate::duckdb::lit(&v[i]),
            })
            .collect();
        (name, list)
    });
    let values = g.values.iter().enumerate().map(|(i, name)| {
        let list: Vec<String> = (g.rows.iter())
            .map(|(_, cells)| match (&cells[i], py) {
                (None, true) => "pl.lit(None)".into(),
                (None, false) => "NULL".into(),
                (Some(c), true) if as_text(c) => format!("pl.col({}).cast(pl.Utf8)", py_str(c)),
                (Some(c), true) => format!("pl.col({})", py_str(c)),
                (Some(c), false) if as_text(c) => sql_text(&q_ident(c), &typed_type(parent, c)),
                (Some(c), false) => q_ident(c),
            })
            .collect();
        (name, list)
    });
    let keys = |f: fn(&str) -> String| g.keys.iter().map(move |k| f(k)).collect::<Vec<_>>();
    Ok(if py {
        let lists = names
            .chain(values)
            .map(|(n, l)| format!("pl.concat_list([{}]).alias({})", l.join(", "), py_str(n)));
        let made: Vec<String> = g.variables.iter().chain(&g.values).map(|n| py_str(n)).collect();
        let some: Vec<String> = g.values.iter().map(|n| py_str(n)).collect();
        format!(
            "{p}.select([{}]).explode([{}]).filter(pl.any_horizontal(pl.col([{}]).is_not_null()))",
            keys(py_str).into_iter().chain(lists).collect::<Vec<_>>().join(", "),
            made.join(", "),
            some.join(", ")
        )
    } else {
        let lists = names
            .chain(values)
            .map(|(n, l)| format!("unnest([{}]) AS {}", l.join(", "), q_ident(n)));
        let some: Vec<String> =
            g.values.iter().map(|n| format!("{} IS NOT NULL", q_ident(n))).collect();
        format!(
            "SELECT * FROM (SELECT {} FROM {p}) WHERE {}",
            keys(q_ident).into_iter().chain(lists).collect::<Vec<_>>().join(", "),
            some.join(" OR ")
        )
    })
}

/// A table's SQL and its columns.
type Side<'a> = (&'a str, &'a [(String, DataType)]);

/// The two sides of an append or a concat (`by_pos`), with each column that
/// they share cast to the type the app's `concat` gives it.
fn union_sides(l: Side, r: Side, by_pos: bool) -> Result<(String, String), String> {
    use polars::prelude::{IntoLazy, Schema, UnionArgs, concat};
    // a concat pairs by position: the right columns take the left names
    let named = |i: usize, own: &str| match by_pos {
        true => l.1.get(i).map_or_else(|| own.to_string(), |(n, _)| n.clone()),
        false => own.to_string(),
    };
    let right: Vec<(String, DataType)> =
        r.1.iter().enumerate().map(|(i, (n, t))| (named(i, n), t.clone())).collect();
    let empty = |cs: &[(String, DataType)]| {
        let schema = Schema::from_iter(cs.iter().map(|(n, t)| (n.as_str().into(), t.clone())));
        DataFrame::empty_with_schema(&schema).lazy()
    };
    let args = UnionArgs { to_supertypes: true, diagonal: !by_pos, ..Default::default() };
    let schema = concat([empty(l.1), empty(&right)], args)
        .and_then(|mut p| p.collect_schema())
        .map_err(|e| e.to_string())?;
    let side = |(t, own): Side, names: &[(String, DataType)]| {
        let casts: Vec<String> = (own.iter().zip(names))
            .filter_map(|((n, from), (name, _))| {
                let (to, q) = (schema.get(name)?, q_ident(n));
                // a nested type has no name in `sql_dtype`
                (from != to && !to.is_nested())
                    .then(|| format!("{} AS {q}", super::sql::sql_supertype(&q, from, to)))
            })
            .collect();
        match casts.is_empty() {
            true => t.to_string(),
            false => format!("(SELECT * REPLACE ({}) FROM {t})", casts.join(", ")),
        }
    };
    Ok((side(l, l.1), side(r, &right)))
}

/// `:join` of view `p` (sheet `left`) with view `r` (sheet `right`).
/// `flag`: one more right column to carry through (row diff).
#[allow(clippy::too_many_arguments)]
pub(super) fn join_code(
    py: bool,
    p: &str,
    r: &str,
    left: &Sheet,
    right: &Sheet,
    keys: &[String],
    how: JoinHow,
    flag: Option<&str>,
) -> Result<String, String> {
    let names = |s| -> Result<Vec<String>, String> {
        Ok(columns(s)?.into_iter().map(|(n, _)| n).collect())
    };
    let (ln, rn) = (names(left)?, names(right)?);
    // the type a merged column takes: the app's `fill_null` casts both sides
    // to their supertype (a Boolean and a Float column fold into Float)
    let (lt, rt) = (columns(left)?, columns(right)?);
    let merged_type = |n: &str| {
        use polars::prelude::{IntoLazy, Schema, col};
        let of =
            |cs: &[(String, DataType)]| cs.iter().find(|(c, _)| c == n).map(|(_, t)| t.clone());
        let (l, r) = (of(&lt).unwrap_or(DataType::String), of(&rt).unwrap_or(DataType::String));
        let pair = Schema::from_iter([("l".into(), l), ("r".into(), r)]);
        let mut fold =
            DataFrame::empty_with_schema(&pair).lazy().select([col("r").fill_null(col("l"))]);
        fold.collect_schema().ok().and_then(|s| s.get("r").cloned()).unwrap_or(DataType::String)
    };
    // keys of two types meet as one, as `Sheet::join_from`
    let casts = match (how, flag) {
        (h, f) if h.stacks() || f.is_some() => Vec::new(),
        _ => crate::sheet::join_key_casts(left, right, keys)?,
    };
    let cast = |t: &str, types: &[(String, DataType)]| -> String {
        let of =
            |k: &str| types.iter().find(|(c, _)| c == k).map_or(DataType::String, |t| t.1.clone());
        let to = casts.iter().map(|(k, to)| match py {
            true => format!("pl.col({}).cast({})", py_str(k), super::python::py_dtype(to)),
            false => {
                let q = q_ident(k);
                let v = match to {
                    DataType::String => sql_text(&q, &of(k)),
                    to => format!("CAST({q} AS {})", super::sql::sql_dtype(to)),
                };
                format!("{v} AS {q}")
            }
        });
        let to = to.collect::<Vec<_>>().join(", ");
        match (casts.is_empty(), py) {
            (true, _) => t.to_string(),
            (_, true) => format!("{t}.with_columns({to})"),
            (_, false) => format!("(SELECT * REPLACE ({to}) FROM {t})"),
        }
    };
    let (p, r) = (&*cast(p, &lt), &*cast(r, &rt));
    // DuckDB's `UNION` picks other types than the app, and can't cast some
    let (up, ur);
    let (p, r) = match how {
        h if h.stacks() && !py => {
            (up, ur) = union_sides((p, &lt), (r, &rt), how == JoinHow::Concat)?;
            (up.as_str(), ur.as_str())
        }
        _ => (p, r),
    };
    // Right columns Polars suffixes `_right` (same name as a left one).
    let dups: Vec<&String> = rn.iter().filter(|n| !keys.contains(n) && ln.contains(n)).collect();
    // inner/left/full: a column on both sides is `<sheet>_<column>` on each,
    // as `Sheet::join_from` (a diff keeps Polars' `_right`)
    let prefixed = flag.is_none() && how.names_both_sides();
    let pre = |s: &Sheet, n: &str| format!("{}_{n}", crate::sheet::extend_prefix(s));
    let (py_how, sql_how) = match how {
        JoinHow::Append => {
            return Ok(match py {
                true => format!(
                    "pl.concat([{p}.with_columns(pl.lit({}).alias(\"origin_sheet\")), \
             {r}.with_columns(pl.lit({}).alias(\"origin_sheet\"))], how=\"diagonal_relaxed\")",
                    py_str(&left.short_name()),
                    py_str(&right.short_name())
                ),
                false => format!(
                    "SELECT *, {} AS origin_sheet FROM {p}\nUNION ALL BY NAME\nSELECT *, {} AS origin_sheet FROM {r}",
                    q_str(&left.short_name()),
                    q_str(&right.short_name())
                ),
            });
        }
        JoinHow::Concat => {
            return Ok(match py {
                true => {
                    let by_pos: Vec<String> = rn
                        .iter()
                        .zip(&ln)
                        .map(|(r, l)| format!("pl.col({}).alias({})", py_str(r), py_str(l)))
                        .collect();
                    format!(
                        "pl.concat([{p}.with_columns(pl.lit({}).alias(\"origin_sheet\")), \
                 {r}.select([{}]).with_columns(pl.lit({}).alias(\"origin_sheet\"))], how=\"vertical_relaxed\")",
                        py_str(&left.short_name()),
                        by_pos.join(", "),
                        py_str(&right.short_name())
                    )
                }
                // SQL's UNION ALL already pairs columns by position, names from the left.
                false => format!(
                    "SELECT *, {} AS origin_sheet FROM {p}\nUNION ALL\nSELECT *, {} AS origin_sheet FROM {r}",
                    q_str(&left.short_name()),
                    q_str(&right.short_name())
                ),
            });
        }
        JoinHow::Inner => ("inner", "INNER"),
        JoinHow::Left | JoinHow::Extend => ("left", "LEFT"),
        JoinHow::Full | JoinHow::Merge | JoinHow::Diff => ("full", "FULL OUTER"),
    };
    Ok(match py {
        true => {
            let on: Vec<String> = keys.iter().map(|k| py_str(k)).collect();
            let on = on.join(", ");
            let renamed = |t: &str, s: &Sheet| {
                let pairs: Vec<String> =
                    dups.iter().map(|n| format!("{}: {}", py_str(n), py_str(&pre(s, n)))).collect();
                format!("{t}.rename({{{}}})", pairs.join(", "))
            };
            let (p, r) = match prefixed && !dups.is_empty() {
                true => (renamed(p, left), renamed(r, right)),
                false => (p.to_string(), r.to_string()),
            };
            let (p, r) = (p.as_str(), r.as_str());
            let r = &if how == JoinHow::Extend {
                let pairs: Vec<String> = rn
                    .iter()
                    .filter(|n| !keys.contains(n))
                    .map(|n| {
                        let to = format!("{}_{n}", crate::sheet::extend_prefix(right));
                        format!("{}: {}", py_str(n), py_str(&to))
                    })
                    .collect();
                format!("{r}.rename({{{}}})", pairs.join(", "))
            } else {
                r.to_string()
            };
            // VisiData's order, as `Sheet::join_from` (a diff orders itself).
            // Not `with_row_index`: Python Polars 2.1 pushes it into the scan,
            // and two scans of one file then clash in a join.
            let numbered = |t: &str, row: &str, first: &str| match flag {
                Some(_) => t.to_string(),
                None => format!(
                    "{t}.with_columns(pl.int_range(pl.len(), dtype=pl.Int64).alias(\"{row}\")).with_columns(pl.col(\"{row}\").min().over([{on}]).alias(\"{first}\"))"
                ),
            };
            let mut e = format!(
                "{}.join({}, on=[{on}], how={}, coalesce=True, nulls_equal=True, maintain_order=\"left_right\")",
                numbered(p, JL, JLK),
                numbered(r, JR, JRK),
                py_str(py_how)
            );
            if how == JoinHow::Diff {
                e += &format!(".filter(pl.col(\"{JL}\").is_null() | pl.col(\"{JR}\").is_null())");
            }
            if flag.is_none() {
                e += &format!(
                    ".sort([pl.col(\"{JLK}\").fill_null(pl.col(\"{JRK}\") + {JOIN_RIGHT_KEYS}), \"{JL}\", \"{JR}\"], \
                     nulls_last=True, maintain_order=True).drop([\"{JL}\", \"{JLK}\", \"{JR}\", \"{JRK}\"])"
                );
            }
            if how == JoinHow::Merge && !dups.is_empty() {
                let fold: Vec<String> = dups
                    .iter()
                    .map(|b| {
                        format!(
                            "pl.col({}).fill_null(pl.col({b})).alias({b})",
                            py_str(&format!("{b}_right")),
                            b = py_str(b)
                        )
                    })
                    .collect();
                let drop: Vec<String> =
                    dups.iter().map(|b| py_str(&format!("{b}_right"))).collect();
                e += &format!(".with_columns([{}]).drop([{}])", fold.join(", "), drop.join(", "));
            }
            e
        }
        false => {
            let rcols: Vec<String> = rn
                .iter()
                .map(|n| {
                    if how == JoinHow::Extend && !keys.contains(n) {
                        let to = format!("{}_{n}", crate::sheet::extend_prefix(right));
                        // a name the left has already: Polars' suffix, as the app
                        let to = match ln.contains(&to) {
                            true => format!("{to}_right"),
                            false => to,
                        };
                        format!("{} AS {}", q_ident(n), q_ident(&to))
                    } else if dups.contains(&n) && prefixed {
                        format!("{} AS {}", q_ident(n), q_ident(&pre(right, n)))
                    } else if dups.contains(&n) {
                        format!("{} AS {}", q_ident(n), q_ident(&format!("{n}_right")))
                    } else {
                        q_ident(n)
                    }
                })
                .chain(flag.map(q_ident))
                .chain(
                    flag.is_none().then(|| [JR.to_string(), JRK.to_string()]).into_iter().flatten(),
                )
                .collect();
            let using: Vec<String> = keys.iter().map(|k| q_ident(k)).collect();
            let part = using.join(", ");
            // VisiData's order, as `Sheet::join_from` (a diff orders itself)
            let numbered = |t: &str, row: &str, first: &str| match flag {
                Some(_) => t.to_string(),
                None => format!(
                    "(SELECT *, min({row}) OVER (PARTITION BY {part}) AS {first} \
                     FROM (SELECT *, row_number() OVER () AS {row} FROM {t}))"
                ),
            };
            let p = &match prefixed && !dups.is_empty() {
                true => {
                    let ren: Vec<String> = dups
                        .iter()
                        .map(|n| format!("{} AS {}", q_ident(n), q_ident(&pre(left, n))))
                        .collect();
                    format!("(SELECT * RENAME ({}) FROM {p})", ren.join(", "))
                }
                false => p.to_string(),
            };
            // VisiData reads an empty cell as "", and "" matches "": null keys
            // join, as `Sheet::join_from`. `USING` never matches a null, so
            // the keys match by `IS NOT DISTINCT FROM` and coalesce as `USING`.
            let merged: Vec<String> =
                using.iter().map(|k| format!("coalesce(__l.{k}, __r.{k}) AS {k}")).collect();
            let matched: Vec<String> =
                using.iter().map(|k| format!("__l.{k} IS NOT DISTINCT FROM __r.{k}")).collect();
            let mut q = format!(
                "SELECT __l.* REPLACE ({}), __r.* EXCLUDE ({part}) FROM {} __l {sql_how} JOIN (SELECT {} FROM {}) __r ON {}",
                merged.join(", "),
                numbered(p, JL, JLK),
                rcols.join(", "),
                numbered(r, JR, JRK),
                matched.join(" AND "),
            );
            let unmatched = match how == JoinHow::Diff {
                true => format!(" WHERE {JL} IS NULL OR {JR} IS NULL"),
                false => String::new(),
            };
            if flag.is_none() {
                q = format!(
                    "SELECT * EXCLUDE ({JL}, {JLK}, {JR}, {JRK}) FROM ({q}{unmatched} \
                     ORDER BY coalesce({JLK}, {JRK} + {JOIN_RIGHT_KEYS}), {JL} NULLS LAST, {JR} NULLS LAST)"
                );
            }
            if how == JoinHow::Merge && !dups.is_empty() {
                let fold: Vec<String> = dups
                    .iter()
                    .map(|b| {
                        let (to, q) = (merged_type(b), q_ident(b));
                        let side = |q: &str, types: &[(String, DataType)]| {
                            let from = types.iter().find(|(c, _)| c == *b).map(|(_, t)| t);
                            super::sql::sql_supertype(q, from.unwrap_or(&DataType::String), &to)
                        };
                        let right = side(&q_ident(&format!("{b}_right")), &rt);
                        format!("coalesce({right}, {}) AS {q}", side(&q, &lt))
                    })
                    .collect();
                let drop: Vec<String> =
                    dups.iter().map(|b| q_ident(&format!("{b}_right"))).collect();
                q = format!(
                    "SELECT * EXCLUDE ({}) FROM (SELECT * REPLACE ({}) FROM ({q}))",
                    drop.join(", "),
                    fold.join(", ")
                );
            }
            q
        }
    })
}

/// Row diff over the full join `j`: tag `__diff`, keep rows only on one side
/// or with a changed shared column (mirrors `Sheet::row_diff_from`).
pub(super) fn diff_code(
    py: bool,
    j: &str,
    left: &Sheet,
    other: &Sheet,
    keys: &[String],
) -> Result<String, String> {
    let (a, b) = (columns(left)?, columns(other)?);
    let shared: Vec<&String> = a
        .iter()
        .map(|(n, _)| n)
        .filter(|n| !keys.contains(n) && b.iter().any(|(m, _)| m == *n))
        .collect();
    Ok(if py {
        let null = |c: &str| format!("pl.col({}).is_null()", py_str(c));
        let (only_a, only_b) = (null(DIFF_RIGHT), null(DIFF_LEFT));
        let mismatch: Vec<String> = shared
            .iter()
            .map(|c| {
                format!(
                    "pl.col({}).ne_missing(pl.col({}))",
                    py_str(c),
                    py_str(&format!("{c}_right"))
                )
            })
            .collect();
        let mismatch =
            if mismatch.is_empty() { "pl.lit(False)".into() } else { mismatch.join(" | ") };
        format!(
            "{j}.with_columns(pl.when({only_a}).then(pl.lit(\"only_a\")).when({only_b}).then(pl.lit(\"only_b\"))\
             .otherwise(pl.lit(\"changed\")).alias(\"__diff\")).filter({only_a} | {only_b} | {mismatch})\
             .drop([{}, {}])",
            py_str(DIFF_LEFT),
            py_str(DIFF_RIGHT)
        )
    } else {
        let (only_a, only_b) = (format!("{DIFF_RIGHT} IS NULL"), format!("{DIFF_LEFT} IS NULL"));
        let mismatch: Vec<String> = shared
            .iter()
            .map(|c| format!("{} IS DISTINCT FROM {}", q_ident(c), q_ident(&format!("{c}_right"))))
            .collect();
        let mismatch = if mismatch.is_empty() { "FALSE".into() } else { mismatch.join(" OR ") };
        format!(
            "SELECT * EXCLUDE ({DIFF_LEFT}, {DIFF_RIGHT}), CASE WHEN {only_a} THEN 'only_a' WHEN {only_b} THEN 'only_b' ELSE 'changed' END AS __diff\n\
             FROM ({j})\nWHERE {only_a} OR {only_b} OR {mismatch}"
        )
    })
}

/// `I`: one row per column of view `p` (mirrors `Sheet::describe_from`);
/// `p` carries `err_col(c)` for each cast column `c`.
/// `:corr` (S-92): a row per numeric column, as `Sheet::corr_from`. A pair
/// leaves out rows with a null in either column; a non-finite result is null.
fn corr_code(py: bool, p: &str, parent: &Sheet) -> Result<String, String> {
    let (names, headers) = Sheet::corr_columns(parent)?;
    let rows = names.iter().enumerate().map(|(i, a)| {
        let cells = names.iter().zip(&headers[1..]).map(|(b, h)| {
            if py {
                let f = |n: &str| format!("pl.col({}).cast(pl.Float64)", py_str(n));
                let both = format!("{}.is_not_null() & {}.is_not_null()", f(a), f(b));
                let r = format!("pl.corr({}.filter({both}), {}.filter({both}))", f(a), f(b));
                format!("pl.when({r}.is_finite()).then({r}).alias({})", py_str(h))
            } else {
                let f = |n: &str| format!("CAST({} AS DOUBLE)", q_ident(n));
                let r = format!("corr({}, {})", f(a), f(b));
                format!("CASE WHEN isfinite({r}) THEN {r} END AS {}", q_ident(h))
            }
        });
        let cells = cells.collect::<Vec<_>>().join(", ");
        if py {
            format!("{p}.select(pl.lit({}).alias({}), {cells})", py_str(a), py_str(&headers[0]))
        } else {
            format!("SELECT {i} AS __i, {} AS {}, {cells} FROM {p}", q_str(a), q_ident(&headers[0]))
        }
    });
    let rows: Vec<String> = rows.collect();
    Ok(if py {
        format!("pl.concat([\n    {},\n])", rows.join(",\n    "))
    } else {
        format!("SELECT * EXCLUDE (__i) FROM (\n{}\n) ORDER BY __i", rows.join("\nUNION ALL\n"))
    })
}

pub(super) fn describe_code(
    py: bool,
    p: &str,
    parent: &Sheet,
    aggs: &[String],
) -> Result<String, String> {
    let cols = columns(parent)?;
    if cols.is_empty() {
        return Err("export: nothing to describe".into());
    }
    let cast = |n: &str| parent.view.type_casts.iter().any(|(c, _)| c == n);
    let rows: Vec<String> = cols
        .iter()
        .enumerate()
        .map(|(i, (name, dt))| {
            let numeric = dt.is_numeric();
            let nested = dt.is_nested() || matches!(dt, DataType::Duration(_)); // no text cast
            let ordered = !nested && (numeric || dt.is_temporal());
            if py {
                let c = format!("pl.col({})", py_str(name));
                let e = cast(name).then(|| format!("pl.col({})", py_str(&err_col(name))));
                let text = |ok: bool, x: String| {
                    if ok { format!("{x}.cast(pl.Utf8)") } else { "pl.lit(None, dtype=pl.Utf8)".into() }
                };
                let float = |ok: bool, x: String| {
                    if ok { format!("{x}.cast(pl.Float64)") } else { "pl.lit(None, dtype=pl.Float64)".into() }
                };
                let errors = match &e {
                    Some(e) => format!("{e}.sum().cast(pl.Int64)"),
                    None => "pl.lit(0, dtype=pl.Int64)".into(),
                };
                let valid = match &e {
                    Some(e) => format!("{c}.filter(~{e})"),
                    None => c.clone(),
                };
                let cnt = format!("{c}.count().over({c})");
                // `when` evaluates every branch: `get` on no values must not fail
                let median = format!(
                    "pl.when({c}.count() == 0).then(pl.lit(None, dtype=pl.Utf8))\
                     .when({c}.count() % 2 == 1).then({c}.drop_nulls().sort().get({c}.count() // 2, null_on_oob=True).cast(pl.Utf8))\
                     .otherwise({})",
                    text(numeric, format!("{c}.median()"))
                );
                [
                    format!("pl.lit({}).alias(\"sheet\")", py_str(&parent.name)),
                    format!("pl.lit({}).alias(\"column\")", py_str(name)),
                    format!("pl.lit({}).alias(\"type\")", py_str(&dt.to_string())),
                    format!("{errors}.alias(\"errors\")"),
                    format!("({c}.null_count().cast(pl.Int64) - {errors}).alias(\"nulls\")"),
                    format!("{valid}.n_unique().cast(pl.Int64).alias(\"distinct\")"),
                    format!(
                        "{}.alias(\"mode\")",
                        text(!nested, format!("{c}.filter({c}.is_not_null() & ({cnt} == {cnt}.max())).first()"))
                    ),
                    format!("{}.alias(\"min\")", text(ordered, format!("{c}.min()"))),
                    format!("{}.alias(\"max\")", text(ordered, format!("{c}.max()"))),
                    format!("{}.alias(\"sum\")", text(numeric, format!("{c}.sum()"))),
                    format!(
                        "{}.alias(\"median\")",
                        if ordered { median } else { text(false, String::new()) }
                    ),
                ]
                .into_iter()
                .chain(aggs.iter().map(|a| {
                    let e = super::python::py_agg_of(&c, a);
                    let v = match (a.as_str(), numeric) {
                        ("outliers", true) => e,
                        ("outliers", false) => "pl.lit(None, dtype=pl.Int64)".into(),
                        _ => float(numeric, e),
                    };
                    format!("{v}.alias({})", py_str(a))
                }))
                .collect::<Vec<_>>()
                .join(", ")
            } else {
                let c = q_ident(name);
                let e = cast(name).then(|| q_ident(&err_col(name)));
                let text = |ok: bool, x: String| {
                    if ok { sql_text(&x, dt) } else { "CAST(NULL AS VARCHAR)".into() }
                };
                let float = |ok: bool, x: String| {
                    if ok { format!("CAST({x} AS DOUBLE)") } else { "CAST(NULL AS DOUBLE)".into() }
                };
                let errors = match &e {
                    Some(e) => format!("count(*) FILTER (WHERE {e})"),
                    None => "0".into(),
                };
                let null_values = match &e {
                    Some(e) => format!("count(*) FILTER (WHERE {c} IS NULL AND NOT {e})"),
                    None => format!("(count(*) - count({c}))"),
                };
                let mode = format!(
                    "(SELECT v FROM (SELECT v, pos, count(*) OVER (PARTITION BY v) AS n \
                     FROM (SELECT {c} AS v, row_number() OVER () AS pos FROM {p})) \
                     WHERE v IS NOT NULL ORDER BY n DESC, pos LIMIT 1)"
                );
                let median = format!(
                    "CASE WHEN count({c}) = 0 THEN NULL WHEN count({c}) % 2 = 1 \
                     THEN {} ELSE {} END",
                    sql_text(&format!("quantile_disc({c}, 0.5)"), dt),
                    match numeric {
                        true => sql_text(&format!("median({c})"), &DataType::Float64),
                        false => text(false, String::new()),
                    }
                );
                format!(
                    "SELECT {i} AS __i, {} AS sheet, {} AS \"column\", {} AS \"type\", \
                     CAST({errors} AS BIGINT) AS errors, \
                     CAST(count(*) - count({c}) - {errors} AS BIGINT) AS nulls, \
                     CAST(count(DISTINCT {c}) + ({null_values} > 0)::INT AS BIGINT) AS \"distinct\", \
                     {} AS mode, {} AS \"min\", {} AS \"max\", {} AS \"sum\", {} AS median{} \
                     FROM {p}",
                    q_str(&parent.name),
                    q_str(name),
                    q_str(&dt.to_string()),
                    text(!nested, mode),
                    text(ordered, format!("min({c})")),
                    text(ordered, format!("max({c})")),
                    // a sum of no values is 0, as in Polars and VisiData
                    text(numeric, format!("coalesce(sum({c}), 0)")),
                    if ordered { median } else { text(false, String::new()) },
                    aggs.iter()
                        .map(|a| {
                            let e = super::sql::sql_agg_of(&c, a, "");
                            let v = match (a.as_str(), numeric) {
                                ("outliers", true) => format!("CAST({e} AS BIGINT)"),
                                ("outliers", false) => "CAST(NULL AS BIGINT)".into(),
                                _ => float(numeric, e),
                            };
                            format!(", {v} AS {}", q_ident(a))
                        })
                        .collect::<String>(),
                )
            }
        })
        .collect();
    Ok(if py {
        let sel: Vec<String> = rows.iter().map(|r| format!("{p}.select({r})")).collect();
        format!("pl.concat([\n    {},\n])", sel.join(",\n    "))
    } else {
        format!("SELECT * EXCLUDE (__i) FROM (\n{}\n) ORDER BY __i", rows.join("\nUNION ALL\n"))
    })
}
