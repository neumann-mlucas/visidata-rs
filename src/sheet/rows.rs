//! Row lookups: matches, duplicates, predicates, search hits, selection stats.

use super::*;

impl Sheet {
    /// `columns` of the selected rows the view shows, in view order.
    pub fn selected_rows(&self, columns: &[&str]) -> PolarsResult<DataFrame> {
        let cs: Vec<Expr> = columns.iter().map(|c| col(*c)).collect();
        self.sorted_plan(true).filter(self.is_selected()).select(cs).collect()
    }

    /// Status-line stats of `column` over the selected rows (S-30 C), as
    /// (name, value) pairs: numbers get sum avg min max, other types count
    /// and distinct. View casts apply; filtered-out selected rows count too.
    pub fn selection_stats(&self, column: &str) -> PolarsResult<Vec<(&'static str, String)>> {
        let c = || col(column);
        // both selects below scan the whole view: streaming spreads them over threads
        let lf = self.filtered_plan(true).filter(self.is_selected()).select([c()]);
        let dtype = lf.clone().collect_schema()?.get(column).cloned().unwrap_or(DataType::Null);
        let mut out = vec![("sel", grouped(self.view.selected.len() as u64))];
        if dtype.is_primitive_numeric() {
            let df = lf.select([
                c().sum().cast(DataType::Float64).alias("sum"),
                c().mean().alias("avg"),
                c().min().cast(DataType::Float64).alias("min"),
                c().max().cast(DataType::Float64).alias("max"),
            ]);
            let df = collect_streaming(df)?;
            for name in ["sum", "avg", "min", "max"] {
                let v = df.column(name)?.f64()?.get(0);
                out.push((name, v.map_or("·".into(), stat_num)));
            }
        } else {
            let df = lf.select([
                c().count().alias("count"),
                c().drop_nulls().n_unique().alias("distinct"),
            ]);
            let df = collect_streaming(df)?;
            for name in ["count", "distinct"] {
                let v = df.column(name)?.cast(&DataType::UInt64)?.u64()?.get(0).unwrap_or(0);
                out.push((name, grouped(v)));
            }
        }
        Ok(out)
    }

    /// `name` is a column that the view doesn't show: hidden, or expanded into
    /// its fields.
    pub fn hides(&self, name: &str) -> bool {
        let expanded =
            |s: &PlanStep| matches!(s, PlanStep::Expand { column, .. } if column == name);
        self.view.hidden.contains(name) || self.state.steps.iter().any(expanded)
    }

    /// Whether the base plan has `name` (hidden columns count: filter/sort may use them).
    pub fn has_column(&self, name: &str) -> bool {
        self.plan.clone().collect_schema().is_ok_and(|s| s.contains(name))
    }

    /// Row ids of view rows where any of `columns` (as text) matches
    /// `pattern`, ignoring case (VisiData's `regex_flags` default `I`).
    pub fn rids_matching_any(&self, columns: &[String], pattern: &str) -> PolarsResult<Vec<u64>> {
        let pattern = format!("(?i){pattern}");
        let hit = |c: &String| {
            text_expr(col(c.as_str()))
                .str()
                .contains(lit(pattern.as_str()), true)
                .fill_null(lit(false))
        };
        let Some(m) = columns.iter().map(hit).reduce(|a, b| a.or(b)) else {
            return Ok(Vec::new());
        };
        let df = collect_streaming(self.filtered_plan(true).filter(m).select([col(ROW_ID)]))?;
        rid_values(&df)
    }

    /// Row ids of view rows whose `column` (as text) matches `pattern`, or
    /// (`invert`, `:v`) the rows that don't match, empty
    /// cells among them.
    pub fn rids_matching(
        &self,
        column: &str,
        pattern: &str,
        invert: bool,
    ) -> PolarsResult<Vec<u64>> {
        let m = text_expr(col(column)).str().contains(lit(pattern), true);
        let m = match invert {
            true => m.fill_null(lit(false)).not(),
            false => m,
        };
        let df = self.filtered_plan(true).filter(m).select([col(ROW_ID)]).collect()?;
        rid_values(&df)
    }

    /// Row ids of view rows `from..from + n` (from 0), in view order.
    pub fn rids_in_rows(&self, from: u64, n: u64) -> PolarsResult<Vec<u64>> {
        let df = self
            .sorted_plan(true)
            .slice(from as i64, n as IdxSize)
            .select([col(ROW_ID)])
            .collect()?;
        rid_values(&df)
    }

    /// Row ids of view rows whose `column` equals one of `values` (`,`).
    pub fn rids_with_values(&self, column: &str, values: &[AnyValue]) -> PolarsResult<Vec<u64>> {
        let df = self
            .filtered_plan(true)
            .filter(values_predicate(column, values))
            .select([col(ROW_ID)])
            .collect()?;
        rid_values(&df)
    }

    /// Row ids of view rows whose `column` holds a value of a selected row
    /// (nulls match nulls). VisiData `select-equal-selected`.
    pub fn rids_equal_selected(&self, column: &str) -> PolarsResult<Vec<u64>> {
        let values = self
            .filtered_plan(true)
            .filter(self.is_selected())
            .select([col(column)])
            .unique(None, UniqueKeepStrategy::Any)
            .collect()?;
        let values: Vec<AnyValue> =
            values.column(column)?.as_materialized_series().iter().collect();
        self.rids_with_values(column, &values)
    }

    /// Row ids of view rows whose `column` repeats a value seen above (view
    /// order; nulls repeat each other). VisiData `select-col-duplicates`.
    pub fn rids_col_duplicates(&self, column: &str) -> PolarsResult<Vec<u64>> {
        let df = self.view_plan_rid(true).select([col(ROW_ID), col(column)]).collect()?;
        let firsts: std::collections::HashSet<u64> = rid_values(&df.unique_stable(
            Some(&[column.to_string()]),
            UniqueKeepStrategy::First,
            None,
        )?)?
        .into_iter()
        .collect();
        Ok(rid_values(&df)?.into_iter().filter(|r| !firsts.contains(r)).collect())
    }

    /// Row ids of the first view row of each key, or of each distinct row (of
    /// the visible columns) without keys, in view order.
    pub(super) fn rids_distinct_rows(&self) -> PolarsResult<Vec<u64>> {
        let lf = self.view_plan_rid(true);
        let schema = lf.clone().collect_schema()?;
        let keys: Vec<String> =
            self.view.keys.iter().filter(|k| schema.contains(k)).cloned().collect();
        let by: Vec<String> = match keys.is_empty() {
            true => schema.iter_names().map(|n| n.to_string()).filter(|n| n != ROW_ID).collect(),
            false => keys,
        };
        let read: Vec<Expr> = by.iter().map(String::as_str).chain([ROW_ID]).map(col).collect();
        let pick = (lf.select(read))
            .unique_stable(Some(cols(by)), UniqueKeepStrategy::First)
            .select([col(ROW_ID)]);
        rid_values(&collect_streaming(pick)?)
    }

    /// Row ids of the view rows `dedupe-rows` leaves out.
    pub fn rids_duplicate_rows(&self) -> PolarsResult<Vec<u64>> {
        let firsts: std::collections::HashSet<u64> =
            self.rids_distinct_rows()?.into_iter().collect();
        Ok(self.view_rids()?.into_iter().filter(|r| !firsts.contains(r)).collect())
    }

    /// Row ids of view rows where the cast of one of `columns` failed.
    pub fn rids_cast_failed(&self, columns: &[String]) -> PolarsResult<Vec<u64>> {
        let failed = (self.view.type_casts.iter())
            .filter(|(c, _)| columns.contains(c))
            .map(|(c, _)| col(err_col(c)))
            .reduce(Expr::or);
        let Some(failed) = failed else { return Ok(Vec::new()) };
        rid_values(
            &self.filtered_plan_with(true, true).filter(failed).select([col(ROW_ID)]).collect()?,
        )
    }

    /// Row ids of `n` view rows that `seed` picks, or of all rows if there
    /// are fewer.
    pub fn rids_random(&self, n: usize, seed: u64) -> PolarsResult<Vec<u64>> {
        Ok(sample(&self.view_rids()?, n, seed))
    }

    /// Row ids of the unselected rows at most `n` view rows from a selected one.
    pub fn rids_around_selected(&self, n: usize) -> PolarsResult<Vec<u64>> {
        let rids = rid_values(&self.sorted_plan(true).select([col(ROW_ID)]).collect()?)?;
        let selected = |r: &u64| self.view.selected.contains(r);
        // `next` is the first row not yet taken or passed
        let (mut out, mut next) = (Vec::new(), 0);
        for at in (0..rids.len()).filter(|&i| selected(&rids[i])) {
            let end = at.saturating_add(n).saturating_add(1).min(rids.len());
            let from = at.saturating_sub(n).max(next);
            if from < end {
                out.extend(rids[from..end].iter().filter(|r| !selected(r)));
                next = end;
            }
        }
        Ok(out)
    }

    /// Row ids of view rows equal to `cells` in each of their columns:
    /// by typed value (null equals null), or by shown text (`,` `g,`).
    pub fn rids_matching_row(&self, cells: &[(String, CellKey)]) -> PolarsResult<Vec<u64>> {
        let mut pred = lit(true);
        for (c, key) in cells {
            let p = match key {
                CellKey::Typed(v) if v.is_null() => col(c.as_str()).is_null(),
                CellKey::Typed(v) => col(c.as_str()).eq(lit(Scalar::new(v.dtype(), v.clone()))),
                CellKey::Shown { text: None, .. } => col(c.as_str()).is_null(),
                CellKey::Shown { text: Some(t), digits } => {
                    self.shown_expr(c, *digits).eq(lit(t.as_str()))
                }
            };
            pred = pred.and(p.fill_null(lit(false)));
        }
        let df = self.filtered_plan(true).filter(pred).select([col(ROW_ID)]).collect()?;
        rid_values(&df)
    }

    /// `column` as text the way the sheet draws it: in its date `fmtstr`,
    /// its number format, or `digits` decimals for a float; else as cast.
    /// `digits` is the column's precision (`widget::float_digits`).
    pub fn shown_expr(&self, column: &str, digits: Option<u8>) -> Expr {
        let c = col(column);
        if let Some(f) = self.date_fmt(column) {
            return c.dt().strftime(f);
        }
        if let Some(n) = self.num_fmt(column) {
            return n.text_expr(c);
        }
        let Some(d) = digits else { return text_expr(c) };
        c.map(
            move |s| {
                let s = s.as_materialized_series();
                if !s.dtype().is_float() {
                    return text_expr_series(s);
                }
                let f = s.cast(&DataType::Float64)?;
                let out: StringChunked =
                    f.f64()?.iter().map(|v| v.map(|v| format!("{v:.*}", d as usize))).collect();
                Ok(out.with_name(s.name().clone()).into_column())
            },
            |_, field| Ok(Field::new(field.name().clone(), DataType::String)),
        )
    }

    /// Row `at` of `column` in `window` as [`Sheet::shown_expr`] writes it.
    pub fn shown_text(
        &self,
        window: &DataFrame,
        column: &str,
        at: usize,
        digits: Option<u8>,
    ) -> PolarsResult<Option<String>> {
        let one = window.slice(at as i64, 1).select([column])?;
        let df = one.lazy().select([self.shown_expr(column, digits)]).collect()?;
        Ok(df.column(column)?.str()?.get(0).map(String::from))
    }

    /// `zCtrl+E`: the text of row `rid` of `column` before any view cast.
    pub fn base_text(&self, column: &str, rid: u64) -> PolarsResult<Option<String>> {
        let lf = match self.has_rids() {
            true => self.plan.clone(),
            false => self.plan.clone().with_row_index(ROW_ID, None),
        };
        let df = lf
            .filter(col(ROW_ID).cast(DataType::UInt64).eq(lit(rid)))
            .select([text_expr(col(column))])
            .collect()?;
        Ok(df.column(column)?.str()?.get(0).map(String::from))
    }

    /// Row ids of every row in the (filtered) view.
    pub fn view_rids(&self) -> PolarsResult<Vec<u64>> {
        rid_values(&self.filtered_plan(true).select([col(ROW_ID)]).collect()?)
    }

    /// Rows of the full view where `pattern` (regex, case-insensitive, as
    /// VisiData) matches one of `columns`, or any visible column when `None`,
    /// as `(view row, first matching column)`, in view order.
    pub fn search_hits(
        &self,
        pattern: &str,
        columns: Option<&[String]>,
    ) -> PolarsResult<Vec<(u64, usize)>> {
        let plan = self.view_plan();
        let names: Vec<String> =
            plan.clone().collect_schema()?.iter_names().map(|n| n.to_string()).collect();
        let searched: Vec<usize> =
            (0..names.len()).filter(|&i| columns.is_none_or(|c| c.contains(&names[i]))).collect();
        if searched.is_empty() {
            return Ok(Vec::new());
        }
        let hit = |i: usize| format!("__vdrs_hit{i}");
        let pattern = format!("(?i){pattern}");
        let mut select = vec![col("__vdrs_row")];
        select.extend(searched.iter().map(|&i| {
            text_expr(col(names[i].as_str()))
                .str()
                .contains(lit(pattern.as_str()), true)
                .fill_null(false)
                .alias(hit(i).as_str())
        }));
        let Some(any) = searched.iter().map(|&i| col(hit(i).as_str())).reduce(|a, b| a.or(b))
        else {
            return Ok(Vec::new());
        };
        // streaming: the in-memory engine held every searched column as text at
        // once (`g/` on 10M rows: 2.4 GB)
        let df =
            collect_streaming(plan.with_row_index("__vdrs_row", None).select(select).filter(any))?;
        let rows = df.column("__vdrs_row")?.cast(&DataType::UInt64)?;
        let rows = rows.u64()?;
        let flags = searched
            .iter()
            .map(|&i| Ok((i, df.column(hit(i).as_str())?.bool()?.clone())))
            .collect::<PolarsResult<Vec<_>>>()?;
        Ok((0..df.height())
            .filter_map(|r| {
                let row = rows.get(r)?;
                let c = flags.iter().find(|(_, f)| f.get(r) == Some(true))?.0;
                Some((row, c))
            })
            .collect())
    }

    /// Rows for `y` (the view row at `pos`) or `gy` (`None`: the selected
    /// rows), in view order, every column incl. hidden ones, no row id (S-18 A).
    /// `base`: values as stored, not as the view's casts (`#` `%` `@`) show
    /// them, so `p` pastes the row itself (the system clipboard gets the shown text).
    pub fn copy_rows(&self, pos: Option<u64>, base: bool) -> PolarsResult<DataFrame> {
        let lf = self.sorted_plan(true);
        let mut lf = match pos {
            Some(p) => lf.slice(p as i64, 1),
            None => lf.filter(self.is_selected()),
        };
        if base && !self.view.type_casts.is_empty() {
            let order = lf.collect_schema()?.iter_names().cloned().collect::<Vec<_>>();
            let cast: Vec<&str> = self.view.type_casts.iter().map(|(c, _)| c.as_str()).collect();
            let mut raw = self.plan.clone();
            if !self.has_rids() {
                raw = raw.with_row_index(ROW_ID, None); // as `filtered_plan_with` numbers them
            }
            let raw = raw.select(
                std::iter::once(col(ROW_ID).cast(DataType::UInt64))
                    .chain(cast.iter().map(|c| col(*c)))
                    .collect::<Vec<_>>(),
            );
            let args = JoinArgs {
                maintain_order: MaintainOrderJoin::Left,
                ..JoinArgs::new(JoinType::Left)
            };
            lf = lf
                .with_column(col(ROW_ID).cast(DataType::UInt64))
                .drop(cols(cast))
                .join(raw, [col(ROW_ID)], [col(ROW_ID)], args)
                .select(order.into_iter().map(col).collect::<Vec<_>>());
        }
        lf.collect()?.drop(ROW_ID)
    }

    /// Check of a `:select` / `z|` / `:color` predicate: its type, and its first row.
    pub fn check_predicate(&self, pred: &str) -> Result<(), String> {
        self.predicate(&self.filtered_plan(false), pred).map(|_| ())
    }

    /// `pred` (a SQL expression, S-21) as a filter over the view's rows,
    /// hidden columns included. Refused unless it is a boolean, or when its
    /// first row fails to evaluate: this reads data, so it runs where a
    /// command is checked, not in every window plan ([`Self::predicate_expr`]).
    pub(super) fn predicate(&self, lf: &LazyFrame, pred: &str) -> Result<Expr, String> {
        let e = self.predicate_expr(lf, pred)?;
        // The schema passes some type errors (text compared with a number)
        // that only evaluation raises: evaluate the first row too.
        lf.clone().slice(0, 1).select([e.clone()]).collect().map_err(|e| why(pred, &e))?;
        Ok(e)
    }

    /// [`Self::predicate`] from the schema alone: no data read. For the
    /// `:color` and `:validate` columns of each window plan, built on the UI
    /// thread; their rules passed [`Self::predicate`] when they were made.
    pub(super) fn predicate_expr(&self, lf: &LazyFrame, pred: &str) -> Result<Expr, String> {
        let have = lf.clone().collect_schema().map_err(|e| format!("expr: {e}"))?;
        let e = crate::sqlexpr::parse_on(pred, &have).map_err(|e| why(pred, &e))?;
        let schema = lf
            .clone()
            .select([e.clone().alias("__vdrs_pred")])
            .collect_schema()
            .map_err(|e| why(pred, &e))?;
        if schema.get("__vdrs_pred") != Some(&DataType::Boolean) {
            return Err(format!("expr: not a boolean: {pred}"));
        }
        Ok(e.fill_null(false))
    }

    /// View rows (positions in view order) where `pred` holds (`z/`).
    pub fn expr_hits(&self, pred: &str) -> Result<Vec<u64>, String> {
        let lf = self.sorted_plan(false).with_row_index("__vdrs_row", None);
        let p = self.predicate(&lf, pred)?;
        let df = lf
            .filter(p)
            .select([col("__vdrs_row").cast(DataType::UInt64)])
            .collect()
            .map_err(|e| e.to_string())?;
        Ok(df
            .column("__vdrs_row")
            .map_err(|e| e.to_string())?
            .u64()
            .map_err(|e| e.to_string())?
            .into_no_null_iter()
            .collect())
    }

    /// Row ids of view rows where `pred` holds (`:select`, `z|`).
    pub fn rids_where(&self, pred: &str) -> Result<Vec<u64>, String> {
        let lf = self.filtered_plan(true);
        let p = self.predicate(&lf, pred)?;
        let df = lf.filter(p).select([col(ROW_ID)]).collect().map_err(|e| e.to_string())?;
        rid_values(&df).map_err(|e| e.to_string())
    }
}

/// `n` of `rids` in their order, each subset as likely as the next (Knuth's
/// Algorithm S); all of them if there are fewer.
fn sample(rids: &[u64], n: usize, seed: u64) -> Vec<u64> {
    let (mut need, mut state) = (n.min(rids.len()), seed);
    let mut out = Vec::with_capacity(need);
    for (i, rid) in rids.iter().enumerate() {
        let left = (rids.len() - i) as u128;
        // splitmix64, scaled to 0..left
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = state;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        if (x as u128 * left) >> 64 < need as u128 {
            out.push(*rid);
            need -= 1;
        }
    }
    out
}

/// `expr: ` and [`crate::sqlexpr::explain`].
pub(super) fn why(expr: &str, e: &PolarsError) -> String {
    format!("expr: {}", crate::sqlexpr::explain(expr, e))
}
