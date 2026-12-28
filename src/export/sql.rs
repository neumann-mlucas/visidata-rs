//! SQL (DuckDB) pieces of `:export`: the view query and expression helpers.

use super::*;

impl Script {
    pub(super) fn view_query(
        &mut self,
        s: &Sheet,
        rid: bool,
        errs: bool,
        shown: &[String],
    ) -> Result<String, String> {
        // DuckDB folds the case of identifiers, quoted ones too; a derive or
        // rename makes a clash the source didn't have, in any sheet read
        let clash =
            |n: String| format!("export: DuckDB can't hold columns differing only by case: {n:?}");
        if let Some(n) = s.case_clash() {
            return Err(clash(n));
        }
        let mut seen = std::collections::HashSet::new();
        for (name, _) in s.all_columns() {
            if !seen.insert(name.to_lowercase()) {
                return Err(clash(name.to_lowercase()));
            }
        }
        let base = self.base(s)?;
        let v = &s.view;
        let carried = carries_rid(s);
        // DuckDB's sort isn't stable: `__rid` breaks ties, as the app keeps row order
        let tie = !v.sort.is_empty();
        // an added row's `__rid` says nothing about its place
        let placed = tie && s.state.steps.iter().any(|s| matches!(s, PlanStep::AddRows { .. }));
        let place = if placed { "__place" } else { "__rid" };
        let mut q = if placed {
            format!("SELECT *, row_number() OVER () AS __place FROM {base}")
        } else if (rid || tie) && !carried {
            format!("SELECT *, row_number() OVER () - 1 AS __rid FROM {base}")
        } else {
            format!("SELECT * FROM {base}")
        };
        let keep = if carried && !rid && !tie { " EXCLUDE (__rid)" } else { "" };
        if !keep.is_empty() {
            q = format!("SELECT *{keep} FROM ({q})");
        }
        if !v.type_casts.is_empty() {
            let mut flags = String::new();
            let casts: Vec<String> = v
                .type_casts
                .iter()
                .map(|(c, cast)| {
                    let dt = &cast.dtype;
                    let i = q_ident(c);
                    let src = src_type(s, c);
                    let text = src == Some(DataType::String);
                    let parse = cast.parse.as_ref().filter(|_| text);
                    let cast = if let Some(p) = parse {
                        sql_text_parse(&i, p, dt)
                    } else if *dt == crate::sheet::LEN_CAST {
                        match &src {
                            Some(DataType::List(_)) => format!("CAST(len({i}) AS UINTEGER)"),
                            Some(DataType::Struct(f)) => {
                                let set: Vec<String> = (f.iter())
                                    .map(|f| {
                                        format!("({i}.{} IS NOT NULL)::UINTEGER", q_ident(f.name()))
                                    })
                                    .collect();
                                format!("CASE WHEN {i} IS NOT NULL THEN {} END", set.join(" + "))
                            }
                            t => format!(
                                "CAST(length({}) AS UINTEGER)",
                                sql_text(&i, t.as_ref().unwrap_or(&DataType::String))
                            ),
                        }
                    } else if *dt == DataType::Date && text {
                        self.need(&sql_lenient_date());
                        format!("lenient_date({i})")
                    } else if matches!(dt, DataType::Datetime(..)) && text {
                        self.need(&sql_lenient_date());
                        self.need(&sql_lenient_datetime());
                        format!("lenient_datetime({i})")
                    } else if let Some(n) = src.as_ref().and_then(|t| sql_epoch(&i, t, dt)) {
                        n
                    } else if crate::reader::is_date(dt)
                        && src
                            .as_ref()
                            .is_some_and(|t| t.is_numeric() || *t == DataType::Boolean)
                    {
                        // as `cast_expr`: seconds since 1970, in UTC
                        format!(
                            "CAST(make_timestamp(TRY_CAST(floor(CAST({i} AS DOUBLE) * 1e6) AS BIGINT)) AS {})",
                            sql_dtype(dt)
                        )
                    } else if dt.is_integer() && src.as_ref().is_some_and(DataType::is_float) {
                        // Polars truncates a float to an int; DuckDB would round
                        format!("TRY_CAST(trunc({i}) AS {})", sql_dtype(dt))
                    } else if dt.is_integer() && text {
                        // Polars reads only `[+-]?[0-9]+`; DuckDB also reads
                        // `0.0`, `7.5` (as 8), `1e15`, `1_000` and `0x10`
                        format!(
                            "CASE WHEN regexp_full_match({i}, '[+-]?[0-9]+') THEN TRY_CAST({i} AS {}) END",
                            sql_dtype(dt)
                        )
                    } else if dt.is_float() && text {
                        // DuckDB also reads ` 7 ` and `1_000`
                        format!(
                            "CASE WHEN regexp_full_match({i}, {}) THEN TRY_CAST({i} AS DOUBLE) END",
                            q_str(FLOAT_RE)
                        )
                    } else {
                        format!("TRY_CAST({i} AS {})", sql_dtype(dt))
                    };
                    if errs {
                        let e = q_ident(&err_col(c));
                        flags += &format!(", ({i} IS NOT NULL AND {cast} IS NULL) AS {e}");
                    }
                    format!("{cast} AS {i}")
                })
                .collect();
            q = format!("SELECT * REPLACE ({}){flags} FROM ({q})", casts.join(", "));
        }
        let cols = match visible_columns(s, shown)? {
            Some(mut cols) => {
                if rid {
                    cols.push("__rid".into());
                }
                if errs {
                    cols.extend(v.type_casts.iter().map(|(c, _)| err_col(c)));
                }
                cols.iter().map(|c| q_ident(c)).collect::<Vec<_>>().join(", ")
            }
            None if placed && rid => "* EXCLUDE (__place)".into(),
            None if placed => "* EXCLUDE (__rid, __place)".into(),
            None if tie && !rid => "* EXCLUDE (__rid)".into(),
            None => "*".into(),
        };
        let mut sql = format!("SELECT {cols}\nFROM ({q})");
        let mut wheres = Vec::new();
        if let Some(f) = &v.filter {
            wheres.push(format!(
                "regexp_matches({}, {})",
                sql_text(&q_ident(&f.column), &typed_type(s, &f.column)),
                q_str(&re2_pattern(&f.pattern()))
            ));
        }
        if let Some(p) = &v.filter_expr {
            // it reads the typed view, hidden columns too
            let schema = s.sorted_plan_with(false, false).collect_schema();
            let schema = schema.map_err(|e| e.to_string())?;
            let p = crate::sqlexpr::for_duckdb(p, &schema);
            wheres.push(format!("coalesce(({p}), false)"));
        }
        if !wheres.is_empty() {
            sql += &format!("\nWHERE {}", wheres.join(" AND "));
        }
        if !v.sort.is_empty() {
            let by: Vec<String> = v
                .sort
                .iter()
                .flat_map(|k| {
                    // nulls are the smallest value, as in the app
                    let dir = if k.order == SortOrder::Desc {
                        "DESC NULLS LAST"
                    } else {
                        "ASC NULLS FIRST"
                    };
                    let c = q_ident(&k.column);
                    let low = s.has_range_labels(&k.column).then(|| {
                        let re = q_str(RANGE_LABEL);
                        format!("TRY_CAST(regexp_extract({c}::VARCHAR, {re}, 1) AS DOUBLE) {dir}")
                    });
                    low.into_iter().chain([format!("{c} {dir}")])
                })
                .chain([place.to_string()])
                .collect();
            sql += &format!("\nORDER BY {}", by.join(", "));
        }
        Ok(sql)
    }
}

/// Each plan step wraps the query so far (DuckDB `* RENAME` / `* REPLACE`).
/// `schema`: what the step reads.
pub(super) fn sql_step(q: String, step: &PlanStep, schema: &polars::prelude::Schema) -> String {
    let read = |c: &str| schema.get(c).unwrap_or(&DataType::String);
    match step {
        PlanStep::Replace { column, pattern, replacement, all, rids } => {
            let c = q_ident(column);
            let v = format!(
                "regexp_replace({c}, {}, {}{})",
                q_str(&re2_pattern(pattern)),
                q_str(&match literal_replace(pattern) {
                    true => replacement.replace('\\', "\\\\"),
                    false => re2_replacement(pattern, replacement),
                }),
                if *all { ", 'g'" } else { "" }
            );
            let v = match rids {
                Some(r) => {
                    let ids: Vec<String> = r.iter().map(u64::to_string).collect();
                    format!("CASE WHEN __rid IN ({}) THEN {v} ELSE {c} END", ids.join(", "))
                }
                None => v,
            };
            format!("SELECT * REPLACE ({v} AS {c}) FROM ({q})")
        }
        PlanStep::Split { column, pattern, max, name } => {
            let text = sql_text(&q_ident(column), read(column));
            let p = q_str(&re2_pattern(pattern));
            let items = format!("regexp_split_to_array({text}, {p})");
            let e = match max {
                0 => items,
                // the text after the last split starts past the items and
                // matches before it
                _ => format!(
                    "CASE WHEN len({items}) > {} THEN list_append({items}[1:{max}], substr({text}, 1 + length(array_to_string({items}[1:{max}], '')) + length(array_to_string(regexp_extract_all({text}, {p})[1:{max}], '')))) ELSE {items} END",
                    max.saturating_add(1)
                ),
            };
            format!("SELECT *, {e} AS {} FROM ({q})", q_ident(name))
        }
        PlanStep::Capture { column, pattern, name } => {
            let text = sql_text(&q_ident(column), read(column));
            let p = q_str(&re2_pattern(pattern));
            let names: Vec<String> = crate::sheet::capture_fields(pattern)
                .unwrap_or_default()
                .iter()
                .map(|f| q_str(f))
                .collect();
            format!(
                "SELECT *, CASE WHEN regexp_matches({text}, {p}) THEN regexp_extract({text}, {p}, [{}]) END AS {} FROM ({q})",
                names.join(", "),
                q_ident(name)
            )
        }
        PlanStep::GroupAgg { agg, col: c, by, order, casts, name } => {
            use crate::sheet::columns::{AddcolAgg, Change, RollAgg, Running};
            let typed = |c: &str| match casts.iter().find(|(n, _)| n == c) {
                Some((_, dt)) => format!("TRY_CAST({} AS {})", q_ident(c), sql_dtype(dt)),
                None => q_ident(c),
            };
            let part: Vec<String> = by.iter().map(|c| typed(c)).collect();
            let part = match part.is_empty() {
                true => String::new(),
                false => format!("PARTITION BY {}", part.join(", ")),
            };
            // the `order` columns, nulls the smallest or always last
            let order_by = |nulls_small: bool| -> Vec<String> {
                let asc = if nulls_small { "FIRST" } else { "LAST" };
                (order.iter())
                    .map(|(c, desc)| match desc {
                        true => format!("{} DESC NULLS LAST", typed(c)),
                        false => format!("{} ASC NULLS {asc}", typed(c)),
                    })
                    .collect()
            };
            // `__pos`: the rows' own order, after the sort columns. It makes
            // the order total: no ties share a running value
            let ordered = [order_by(false), vec!["__pos".to_string()]].concat().join(", ");
            let window = |frame: &str| format!("OVER ({part} ORDER BY {ordered}{frame})");
            let w = window("");
            let x = typed(c);
            // null in, null out
            let present = |v: String| format!("CASE WHEN {x} IS NOT NULL THEN {v} END");
            let v = match *agg {
                AddcolAgg::Rank => {
                    format!("dense_rank() OVER ({part} ORDER BY {})", order_by(true).join(", "))
                }
                AddcolAgg::Group(a) => sql_agg_of(&x, a, &format!(" OVER ({part})")),
                AddcolAgg::Running(r) => {
                    let f = match r {
                        Running::Sum => "sum",
                        Running::Min => "min",
                        Running::Max => "max",
                        Running::Mean => "avg",
                    };
                    present(format!("{f}({x}) {w}"))
                }
                AddcolAgg::Change(Change::Delta) => format!("{x} - lag({x}) {w}"),
                AddcolAgg::Change(Change::Pct) => {
                    format!("CASE WHEN lag({x}) {w} <> 0 THEN {x} / lag({x}) {w} - 1 END")
                }
                AddcolAgg::Rolling { agg, rows } => {
                    let f = match agg {
                        RollAgg::Sum => "sum",
                        RollAgg::Mean => "avg",
                        RollAgg::Min => "min",
                        RollAgg::Max => "max",
                        RollAgg::Stdev => "stddev_samp",
                    };
                    let above = rows.get() - 1;
                    let w = window(&format!(" ROWS BETWEEN {above} PRECEDING AND CURRENT ROW"));
                    present(format!("{f}({x}) {w}"))
                }
                AddcolAgg::Window { before, after } => {
                    let frame = format!(" ROWS BETWEEN {before} PRECEDING AND {after} FOLLOWING");
                    format!("list({x}) {}", window(&frame))
                }
            };
            let name = q_ident(name);
            match agg {
                AddcolAgg::Rank | AddcolAgg::Group(_) => {
                    format!("SELECT *, {v} AS {name} FROM ({q})")
                }
                AddcolAgg::Running(_)
                | AddcolAgg::Change(_)
                | AddcolAgg::Rolling { .. }
                | AddcolAgg::Window { .. } => format!(
                    "SELECT * EXCLUDE (__pos), {v} AS {name} FROM (SELECT *, row_number() OVER () AS __pos FROM ({q}))"
                ),
            }
        }
        PlanStep::DeleteRows { .. } | PlanStep::AddRows { .. } => q, // see `steps`
        PlanStep::Json { column, dtype } => format!(
            "SELECT * REPLACE (from_json({c}, {}) AS {c}) FROM ({q})",
            q_str(&json_structure(dtype)),
            c = q_ident(column)
        ),
        PlanStep::Expand { column, fields, after } => {
            let kids = fields.iter().map(|(path, name)| {
                // DuckDB lists count from 1; past the end is NULL
                let get =
                    path.iter().fold(q_ident(column), |e, f| match crate::sheet::list_index(f) {
                        Some(i) => format!("({e})[{}]", i + 1),
                        None => format!("struct_extract({e}, {})", q_str(f)),
                    });
                format!("{get} AS {}", q_ident(name))
            });
            let after: Vec<String> = after.iter().map(|c| q_ident(c)).collect();
            let head = match after.is_empty() {
                true => "*".to_string(),
                false => format!("* EXCLUDE ({})", after.join(", ")),
            };
            let cols: Vec<String> = std::iter::once(head).chain(kids).chain(after).collect();
            format!("SELECT {} FROM ({q})", cols.join(", "))
        }
        PlanStep::Rename { old, new } => {
            format!("SELECT * RENAME ({} AS {}) FROM ({q})", q_ident(old), q_ident(new))
        }
        PlanStep::Decimal { column, scale, float: true } => format!(
            "SELECT * REPLACE (TRY_CAST(CAST({c} AS VARCHAR) AS DECIMAL(38, {scale})) AS {c}) FROM ({q})",
            c = q_ident(column)
        ),
        PlanStep::Decimal { column, scale, float: false } => format!(
            "SELECT * REPLACE (TRY_CAST(CASE WHEN {k} LIKE '(%)' THEN '-' ELSE '' END || regexp_replace({k}, '[()]', '', 'g') AS DECIMAL(38, {scale})) AS {c}) FROM ({q})",
            c = q_ident(column),
            k = format!(
                "regexp_replace(CAST({} AS VARCHAR), '[^0-9.+\\-()]', '', 'g')",
                q_ident(column)
            )
        ),
        PlanStep::Currency { column, numeric: true } => {
            format!("SELECT * REPLACE (CAST({c} AS DOUBLE) AS {c}) FROM ({q})", c = q_ident(column))
        }
        PlanStep::Currency { column, numeric: false } => format!(
            "SELECT * REPLACE (TRY_CAST(regexp_replace(CAST({c} AS VARCHAR), '[^0-9.\\-]', '', 'g') AS DOUBLE) AS {c}) FROM ({q})",
            c = q_ident(column)
        ),
        PlanStep::Derive { name, expr, replaces: true } => format!(
            "SELECT * REPLACE (({}) AS {}) FROM ({q})",
            crate::sqlexpr::for_duckdb(expr, schema),
            q_ident(name)
        ),
        PlanStep::Derive { name, expr, .. } => {
            let e = crate::sqlexpr::for_duckdb(expr, schema);
            format!("SELECT *, ({e}) AS {} FROM ({q})", q_ident(name))
        }
        PlanStep::SetCol { column, value, dtype, rids } => {
            let ids: Vec<String> = rids.iter().map(u64::to_string).collect();
            format!(
                "SELECT * REPLACE (CASE WHEN __rid IN ({}) THEN TRY_CAST({} AS {}) ELSE {c} END AS {c}) FROM ({q})",
                ids.join(", "),
                value.as_deref().map_or("NULL".into(), q_str),
                sql_dtype(dtype),
                c = q_ident(column)
            )
        }
        PlanStep::SetExpr { column, expr, dtype, rids } => {
            let ids: Vec<String> = rids.iter().map(u64::to_string).collect();
            format!(
                "SELECT * REPLACE (CASE WHEN __rid IN ({}) THEN TRY_CAST(({}) AS {}) ELSE {c} END AS {c}) FROM ({q})",
                ids.join(", "),
                crate::sqlexpr::for_duckdb(expr, schema),
                sql_dtype(dtype),
                c = q_ident(column)
            )
        }
        PlanStep::Lookup { name, key, table, .. } => {
            let (keys, vals, dtype) = lookup_lists(table);
            let (n, t) = (q_ident(name), sql_dtype(&dtype));
            if keys.is_empty() {
                return format!("SELECT *, CAST(NULL AS {t}) AS {n} FROM ({q})");
            }
            let rows: Vec<String> = keys
                .iter()
                .zip(&vals)
                .map(|(k, v)| {
                    format!("({}, {})", q_str(k), v.as_deref().map_or("NULL".into(), q_str))
                })
                .collect();
            format!(
                // a join doesn't keep row order: number the rows, sort back
                "SELECT * EXCLUDE (__k, __v, __ord), TRY_CAST(__v AS {t}) AS {n} \
                 FROM (SELECT *, row_number() OVER () AS __ord FROM ({q})) \
                 LEFT JOIN (VALUES {}) AS __l(__k, __v) \
                 ON regexp_replace({}, {}, '\\1') = __l.__k ORDER BY __ord",
                rows.join(", "),
                sql_text(&q_ident(key), read(key)),
                q_str(crate::sheet::LOOKUP_KEY_RE)
            )
        }
        PlanStep::SetCells { column, patch } => {
            let (rids, vals) = patch_lists(patch);
            let rows: Vec<String> = rids
                .iter()
                .zip(&vals)
                .map(|(r, v)| format!("({r}, {}, true)", v.as_deref().map_or("NULL".into(), q_str)))
                .collect();
            let dtype = patch
                .column(crate::sheet::PATCH_VAL)
                .map(|c| c.dtype().clone())
                .unwrap_or(DataType::String);
            format!(
                // a join doesn't keep row order: number the rows, sort back
                "SELECT * EXCLUDE (__v, __hit, __ord) REPLACE (CASE WHEN __hit THEN TRY_CAST(__v AS {}) ELSE {c} END AS {c}) \
                 FROM (SELECT *, row_number() OVER () AS __ord FROM ({q})) \
                 LEFT JOIN (VALUES {}) AS __p(__rid, __v, __hit) USING (__rid) ORDER BY __ord",
                sql_dtype(&dtype),
                rows.join(", "),
                c = q_ident(column)
            )
        }
    }
}

/// Pivot `p` on `on`, one cell per `keys` × value holding aggregate `agg`.
/// Grouped first so an absent cell is null, not `agg` over nothing.
/// `null_name`: the column a null `on` value names (`W`: VisiData's `''`).
/// `on_type`: `on`'s type in `p`.
pub(super) fn sql_pivot(
    p: &str,
    keys: &[String],
    (on, on_type): (&str, &DataType),
    agg: &str,
    null_name: &str,
) -> String {
    let k: Vec<String> = keys.iter().map(|k| q_ident(k)).collect();
    let on = q_ident(on);
    let select = k.iter().map(|c| format!("{c}, ")).collect::<String>();
    let by: Vec<String> = (1..=k.len() + 1).map(|i| i.to_string()).collect();
    let group = if k.is_empty() { String::new() } else { format!(" GROUP BY {}", k.join(", ")) };
    // PIVOT sorts the new columns by name; the app keeps them as first seen.
    // Each value's column takes the text of its first row: `-0.0` and `0.0`
    // are one value (as in VisiData's dict), named as the first seen. The
    // text gets its own name: `on` may be a key too.
    let text = format!("coalesce({}, {})", sql_text(&on, on_type), q_str(null_name));
    let named = format!(
        "(SELECT *, first_value({text}) OVER (PARTITION BY {on} ORDER BY __r) AS __vdrs_on \
         FROM (SELECT *, row_number() OVER () AS __r FROM {p}))"
    );
    let pivot = format!(
        "SELECT * FROM (PIVOT (SELECT {select}__vdrs_on, {agg} AS __v FROM {named} GROUP BY {}) \
         ON __vdrs_on IN (SELECT __vdrs_on FROM {named} GROUP BY __vdrs_on ORDER BY min(__r)) \
         USING first(__v){group})",
        by.join(", ")
    );
    if k.is_empty() {
        return pivot;
    }
    // PIVOT sorts the rows by key; the app keeps each key's first row order
    let same: Vec<String> =
        k.iter().map(|c| format!("__pv.{c} IS NOT DISTINCT FROM __first.{c}")).collect();
    format!(
        "SELECT __pv.* FROM ({pivot}) AS __pv JOIN (SELECT {}, min(__r) AS __vdrs_first \
         FROM {named} GROUP BY ALL) AS __first ON {} ORDER BY __first.__vdrs_first",
        k.join(", "),
        same.join(" AND ")
    )
}

pub(super) fn sql_pivot_aggs(
    p: &str,
    keys: &[String],
    (on, on_type): (&str, &DataType),
    aggs: &[(String, Agg)],
) -> String {
    let k: Vec<String> = keys.iter().map(|k| q_ident(k)).collect();
    let o = q_ident(on);
    let lead = k.iter().map(|c| format!("{c}, ")).collect::<String>();
    let text = format!("coalesce({}, '')", sql_text(&o, on_type));
    let alias: Vec<String> = aggs.iter().map(|(c, a)| q_ident(&agg_name(c, *a))).collect();
    // no CTEs: a PIVOT reading its columns from the data can't see them
    let g = format!(
        "(SELECT {lead}{text} AS {o}, {} FROM {p} GROUP BY ALL)",
        aggs.iter().map(|(c, a)| sql_agg(c, *a)).collect::<Vec<_>>().join(", ")
    );
    let combos = match keys {
        [] => format!("(SELECT DISTINCT {o} FROM {g})"),
        _ => format!(
            "(SELECT * FROM (SELECT DISTINCT {} FROM {g}) CROSS JOIN (SELECT DISTINCT {o} FROM {g}))",
            k.join(", ")
        ),
    };
    let filled: Vec<String> = aggs
        .iter()
        .zip(&alias)
        .map(|((_, a), q)| match a.zero_on_empty() {
            true => format!("coalesce(g.{q}, 0) AS {q}"),
            false => format!("g.{q}"),
        })
        .collect();
    let using_join: Vec<String> = k.iter().cloned().chain([o.clone()]).collect();
    let prefixes = pivot_prefixes(aggs);
    let using: Vec<String> = alias
        .iter()
        .zip(&prefixes)
        .map(|(q, pre)| match pre.strip_suffix('_') {
            Some(name) => format!("first({q}) AS {}", q_ident(name)),
            None => format!("first({q})"),
        })
        .collect();
    let group = match keys {
        [] => String::new(),
        _ => format!(" GROUP BY {}", k.join(", ")),
    };
    // PIVOT names `<value>_<alias>`; VisiData's is `<alias>_<value>`. Keys
    // go by `__vdk<i>_` meanwhile: no alias ends in `_`, so the rename
    // can't match one.
    let (select, rename) = if prefixes[0].is_empty() {
        ("*".to_string(), String::new())
    } else {
        let alts: Vec<String> = prefixes
            .iter()
            .map(|s| regex::escape(s.trim_end_matches('_')).replace('\'', "''"))
            .collect();
        let tmp = |i: usize| q_ident(&format!("__vdk{i}_"));
        let back: String =
            k.iter().enumerate().map(|(i, c)| format!("{} AS {c}, ", tmp(i))).collect();
        let rename = match keys {
            [] => String::new(),
            _ => format!(
                " RENAME ({})",
                k.iter()
                    .enumerate()
                    .map(|(i, c)| format!("{c} AS {}", tmp(i)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let cols = format!("COLUMNS('^(.*)_({})$') AS '\\2_\\1'", alts.join("|"));
        (format!("{back}{cols}"), rename)
    };
    format!(
        "SELECT {select} FROM (SELECT *{rename} FROM (PIVOT (SELECT c.*, {filled} FROM {combos} c LEFT JOIN {g} g \
         USING ({using_join})) ON {o} IN (SELECT {o} FROM (SELECT {text} AS {o}, \
         row_number() OVER () AS __r FROM {p}) GROUP BY {o} ORDER BY min(__r)) USING {using}{group}))",
        filled = filled.join(", "),
        using_join = using_join.join(", "),
        using = using.join(", "),
    )
}

/// [`crate::sheet::columns::agg_expr`] in DuckDB SQL.
pub(super) fn sql_agg(c: &str, agg: Agg) -> String {
    let e = sql_agg_of(&q_ident(c), agg, "");
    format!("{e} AS {}", q_ident(&agg_name(c, agg)))
}

/// `agg` of SQL value `q`, unnamed; `over` follows the aggregate call (a
/// window, or empty).
pub(super) fn sql_agg_of(q: &str, agg: Agg, over: &str) -> String {
    // on a DECIMAL, DuckDB rounds a median or a quantile to the column's scale
    let float = format!("CAST({q} AS DOUBLE)");
    let f = match agg {
        Agg::Count => "count",
        Agg::Distinct => return format!("count(DISTINCT {q}){over}"),
        Agg::Sum => return format!("coalesce(sum({q}){over}, 0)"),
        Agg::Mean | Agg::Avg => "avg",
        Agg::Median => return format!("median({float}){over}"),
        Agg::Mode => "mode",
        Agg::Min => "min",
        Agg::Max => "max",
        Agg::Stdev => "stddev_samp",
        Agg::Skew => "skewness",
        Agg::Kurtosis => "kurtosis",
        // the quartiles of the same values: a list, then lambdas over it
        Agg::Outliers => {
            let l = format!("list({float}){over}");
            let quart = |p: f64| format!("list_aggregate({l}, 'quantile_cont', {p})");
            let (q1, q3) = (quart(0.25), quart(0.75));
            return format!(
                "len(list_filter({l}, lambda __o: __o < {q1} - 1.5 * ({q3} - {q1}) OR __o > {q3} + 1.5 * ({q3} - {q1})))"
            );
        }
        Agg::Percentile(n) => return format!("quantile_cont({float}, {}){over}", n as f64 / 100.0),
    };
    format!("{f}({q}){over}")
}

/// `read_csv_auto` arguments matching how vdrs read this file: DuckDB must not
/// sniff `7/3/2018` as a date.
pub(super) fn sql_csv_args(s: &Sheet) -> Result<String, String> {
    let mut args = ", header = true, sample_size = -1, null_padding = true, \
                    auto_type_candidates = ['BOOLEAN', 'BIGINT', 'DOUBLE', 'VARCHAR']"
        .to_string();
    if s.kind == SourceKind::Tsv {
        args += ", delim = '\\t', quote = '', escape = ''";
    }
    let dates: Vec<String> =
        csv_dates(s)?.iter().map(|(n, d)| format!("{}: '{}'", q_str(n), sql_dtype(d))).collect();
    if !dates.is_empty() {
        args += &format!(", types = {{{}}}", dates.join(", "));
    }
    Ok(args)
}

/// `read_json_auto` arguments: the types vdrs read, or DuckDB turns ISO-looking
/// strings into timestamps that Polars keeps as text.
pub(super) fn sql_json_args(s: &Sheet) -> Result<String, String> {
    use DataType::*;
    let schema = csv_columns(s)?;
    let scalar = |d: &DataType| {
        matches!(
            d,
            Int8 | Int16
                | Int32
                | Int64
                | UInt8
                | UInt16
                | UInt32
                | UInt64
                | Float32
                | Float64
                | Boolean
                | String
                | Null
        )
    };
    if !schema.iter().all(|(_, d)| scalar(d)) {
        // ponytail: nested JSON keeps DuckDB's sniffing; spell out STRUCT/LIST types if it drifts
        return Ok(std::string::String::new());
    }
    let cols: Vec<std::string::String> =
        schema.iter().map(|(n, d)| format!("{}: '{}'", q_str(n), sql_dtype(d))).collect();
    Ok(format!(", columns = {{{}}}", cols.join(", ")))
}

/// SQL twin of `sheet::lenient_datetime`.
pub(super) fn sql_lenient_datetime() -> String {
    let re = q_str(TIME_OF_DAY);
    let num = |i: u8| {
        format!("coalesce(TRY_CAST(nullif(regexp_extract(t, {re}, {i}), '') AS BIGINT), 0)")
    };
    format!(
        "CREATE TEMP MACRO lenient_datetime(s) AS (\n  SELECT CAST(lenient_date(s) AS TIMESTAMP) + to_seconds(\
         (CASE WHEN ap = 'p' AND h < 12 THEN h + 12 WHEN ap = 'a' AND h = 12 THEN 0 ELSE h END) * 3600 + m * 60 + sec)\n  \
         FROM (SELECT {h} AS h, {m} AS m, {sec} AS sec, lower(regexp_extract(t, {re}, 4)) AS ap \
         FROM (SELECT trim(CAST(s AS VARCHAR)) AS t))\n);",
        h = num(1),
        m = num(2),
        sec = num(3),
    )
}

/// SQL twin of `sheet::cast_expr` with a `TextParse` (`z%`, `z@`) on
/// column `i` (an SQL identifier).
fn sql_text_parse(i: &str, p: &crate::sheet::TextParse, dt: &DataType) -> String {
    // all blanks, as Polars' strip_chars: DuckDB's trim() takes only spaces
    let s = format!("regexp_replace(CAST({i} AS VARCHAR), '^\\s+|\\s+$', '', 'g')");
    match p {
        crate::sheet::TextParse::Si => {
            let whens: Vec<String> = crate::sheet::SI_PREFIXES
                .iter()
                .map(|(p, e)| {
                    format!(
                        "WHEN right({s}, 1) = {} THEN TRY_CAST(left({s}, length({s}) - 1) AS DOUBLE) * {e:e}",
                        q_str(p),
                    )
                })
                .collect();
            format!("CASE {} ELSE TRY_CAST({s} AS DOUBLE) END", whens.join(" "))
        }
        crate::sheet::TextParse::Date(f) => {
            format!("CAST(try_strptime({s}, {}) AS {})", q_str(f), sql_dtype(dt))
        }
    }
}

/// SQL twin of `sheet::lenient_date`.
pub(super) fn sql_lenient_date() -> String {
    let tries: Vec<String> = DATE_LAYOUTS
        .iter()
        .map(|(layout, shape)| {
            format!(
                "CASE WHEN regexp_matches(d, {}) THEN CAST(try_strptime(d, {}) AS DATE) END",
                q_str(shape),
                q_str(layout)
            )
        })
        .collect();
    format!(
        "CREATE TEMP MACRO lenient_date(s) AS (\n  SELECT coalesce({})\n  FROM (SELECT regexp_replace(trim(CAST(s AS VARCHAR)), {}, '') AS d)\n);",
        tries.join(",\n    "),
        q_str(DATE_TIME_PART)
    )
}

/// [`Binning::index`] of column `c` (an SQL identifier): null for null and
/// NaN (DuckDB's `least()` skips nulls and sorts NaN last).
pub(super) fn sql_bin_index(c: &str, min: f64, width: f64, n: usize) -> String {
    format!(
        "CASE WHEN {c} IS NULL OR isnan(CAST({c} AS DOUBLE)) THEN NULL \
         ELSE greatest(least(floor((CAST({c} AS DOUBLE) - {min:?}) / {width:?}), {last}), 0)::BIGINT END",
        last = n - 1
    )
}

/// Text Polars reads as a float.
const FLOAT_RE: &str =
    r"(?i)[+-]?([0-9]+\.?[0-9]*(e[+-]?[0-9]+)?|\.[0-9]+(e[+-]?[0-9]+)?|inf|infinity|nan)";

/// The macro [`sql_text`] calls for a float.
pub(super) const FLOAT_TEXT: &str = "float_text(";

/// A float as Polars writes it: `1.5e-7`, `0.00001`, `NaN` where DuckDB has
/// `1.5e-07`, `1e-05`, `nan`.
pub(super) fn sql_float_text() -> String {
    format!(
        "CREATE TEMP MACRO {FLOAT_TEXT}x) AS (\n  \
         CASE WHEN isnan(x) THEN 'NaN' ELSE regexp_replace(regexp_replace(CAST(x AS VARCHAR), \
         '^(-?)(\\d)\\.?(\\d*)e-05$', '\\10.0000\\2\\3'), 'e-0', 'e-') END\n);"
    )
}

/// `q`, a value of type `dt`, as the text the app gives it (Polars' cast).
pub(super) fn sql_text(q: &str, dt: &DataType) -> String {
    use polars::prelude::TimeUnit;
    match dt {
        DataType::Float32 | DataType::Float64 => format!("{FLOAT_TEXT}{q})"),
        DataType::Datetime(unit, zone) => {
            let fraction = match unit {
                TimeUnit::Milliseconds => "%g",
                TimeUnit::Microseconds => "%f",
                TimeUnit::Nanoseconds => "%n",
            };
            let text = |q: &str| format!("strftime({q}, '%Y-%m-%d %H:%M:%S.{fraction}')");
            match zone.as_ref().map(|z| z.as_str()) {
                None => text(q),
                Some("UTC") => {
                    format!("{} || '+00:00'", text(&format!("({q} AT TIME ZONE 'UTC')")))
                }
                // ponytail: DuckDB writes the offset of its own zone only
                Some(_) => format!("CAST({q} AS VARCHAR)"),
            }
        }
        _ => format!("CAST({q} AS VARCHAR)"),
    }
}

/// A date or datetime `q` as the number that Polars casts it to: the days, or
/// the count of its units, since 1970. DuckDB has no such cast. `None`: `from`
/// and `to` are other types.
fn sql_epoch(q: &str, from: &DataType, to: &DataType) -> Option<String> {
    let n = match from {
        DataType::Date => format!("({q} - DATE '1970-01-01')"),
        DataType::Datetime(unit, _) => format!("epoch_{}({q})", unit.to_ascii()),
        _ => return None,
    };
    to.is_numeric().then(|| format!("TRY_CAST({n} AS {})", sql_dtype(to)))
}

/// `q` cast from its type to the supertype that a Polars union or `fill_null`
/// gives it.
pub(super) fn sql_supertype(q: &str, from: &DataType, to: &DataType) -> String {
    match to {
        _ if from == to => q.to_string(),
        DataType::String => sql_text(q, from),
        _ => sql_epoch(q, from, to).unwrap_or_else(|| format!("CAST({q} AS {})", sql_dtype(to))),
    }
}

pub(super) fn sql_dtype(dt: &DataType) -> String {
    match dt {
        DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64 => "BIGINT",
        DataType::UInt8 | DataType::UInt16 | DataType::UInt32 | DataType::UInt64 => "UBIGINT",
        DataType::Float32 | DataType::Float64 => "DOUBLE",
        DataType::Decimal(p, s) => return format!("DECIMAL({p}, {s})"),
        DataType::Boolean => "BOOLEAN",
        DataType::Date => "DATE",
        DataType::Time => "TIME",
        DataType::Datetime(_, Some(_)) => "TIMESTAMPTZ",
        DataType::Datetime(..) => "TIMESTAMP",
        _ => "VARCHAR",
    }
    .into()
}
