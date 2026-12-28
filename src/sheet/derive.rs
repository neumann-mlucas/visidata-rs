//! Derived sheets from a parent: frequency, pivot, describe, copies, selected and dive rows, dedupe, `:sql`, `:join`, `:unpivot`.

use std::borrow::Cow;

use super::*;

impl Sheet {
    /// Build a frequency-table sheet grouping by `col_name`, values in
    /// first-seen order, then by count, desc, ties keeping that order (as
    /// VisiData's stable sort); numeric and date keys stay in first-seen
    /// order (`freq_keeps_order`).
    /// `percent` (count / total * 100, 2 decimals) and `histogram` (a `■` bar)
    /// follow `count`, as in VisiData's freq output.
    pub fn freq_from(parent: &Sheet, id: SheetId, col_name: &str) -> Self {
        Self::freq_binned(parent, id, &[col_name.to_string()], None)
    }

    /// [`Self::freq_from`] over `columns` together (`gF` groups by the key
    /// columns, S-52), one column's numeric values grouped by `bins` (S-35
    /// C1; [`Self::numeric_bins`]).
    pub fn freq_binned(
        parent: &Sheet,
        id: SheetId,
        columns: &[String],
        bins: Option<Binning>,
    ) -> Self {
        let col_name = columns.first().map_or("", String::as_str);
        let (count, percent, histogram) = freq_stat_names(columns);
        let keep_order = freq_keeps_order(parent, columns);
        let aggs = columns::freq_aggregators(parent);
        let exprs = std::iter::once(len().cast(DataType::Int64).alias(count));
        let exprs: Vec<Expr> =
            exprs.chain(aggs.iter().map(|(c, a)| columns::agg_expr(c, *a))).collect();
        let base = parent.view_plan_keeping(false, columns);
        // a date `fmtstr` or a number format the user set groups by the text
        // it shows (S-35 C2, S-36 B K3)
        let keys: Vec<Expr> = (columns.iter())
            .map(|c| {
                let key = match (parent.date_fmt(c), parent.num_fmt(c)) {
                    (Some(f), _) => col(c.as_str()).dt().strftime(f),
                    (None, Some(n)) => n.text_expr(col(c.as_str())),
                    (None, None) => col(c.as_str()),
                };
                parent.err_key(key).alias(c.as_str())
            })
            .collect();
        let grouped = match &bins {
            None => base.group_by_stable(keys).agg(exprs),
            Some(Binning::Values { .. }) => base.group_by_stable([col(col_name)]).agg(exprs).sort(
                [col_name],
                SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true),
            ),
            Some(Binning::Ranges { min, width, n }) => {
                const B: &str = "__vdrs_bin";
                let by_bin = base
                    .with_column(Binning::index(*min, *width, *n, col_name).alias(B))
                    .group_by_stable([col(B)])
                    .agg(exprs);
                // every bin is a row, then the null bin (dropped when empty)
                let ids: Vec<Option<i64>> = (0..*n as i64).map(Some).chain([None]).collect();
                let labels: Vec<Option<String>> =
                    Binning::labels(*min, *width, *n).into_iter().map(Some).chain([None]).collect();
                let all = Series::new(B.into(), ids)
                    .into_frame()
                    .lazy()
                    .with_column(lit(Series::new(col_name.into(), labels)));
                let args = JoinArgs {
                    maintain_order: MaintainOrderJoin::Left,
                    nulls_equal: true,
                    ..JoinArgs::new(JoinType::Left)
                };
                // a bin with no values counts (and sums) 0
                let zero = aggs
                    .iter()
                    .filter(|(_, a)| a.zero_on_empty())
                    .map(|(c, a)| columns::agg_name(c, *a));
                let fill: Vec<Expr> = std::iter::once(count.to_string())
                    .chain(zero)
                    .map(|c| col(c.as_str()).fill_null(lit(0)))
                    .collect();
                let names: Vec<Expr> = [col_name, count]
                    .into_iter()
                    .map(String::from)
                    .chain(aggs.iter().map(|(c, a)| columns::agg_name(c, *a)))
                    .map(|c| col(c.as_str()))
                    .collect();
                all.join(by_bin, [col(B)], [col(B)], args)
                    .with_columns(fill)
                    .filter(col(B).is_not_null().or(col(count).gt(lit(0))))
                    .select(names)
            }
        };
        let plan = freq_stats(grouped, (count, percent, histogram), keep_order);
        let mut freq = Sheet::child(
            parent,
            id,
            format!("freq({}): {}", columns.join(","), parent.name),
            plan,
            Origin::Freq { parent: parent.id, columns: columns.to_vec() },
        )
        .derived(parent, Derivation::Freq { columns: columns.to_vec(), bins });
        freq.view.keys = columns.to_vec(); // as VisiData
        // VisiData hides percent and histogram once aggregators add columns.
        if !aggs.is_empty() {
            freq.view.hidden.extend([percent.to_string(), histogram.to_string()]);
        }
        freq
    }

    /// `numeric_binning` (S-35 C1): how `F` bins `column` of `parent`'s view,
    /// `None` when it isn't numeric. `hist_bins` 0: ⌊√rows⌋ bins (VisiData
    /// `histogram_bins`). Reads the column's min and max.
    pub fn numeric_bins(
        parent: &Sheet,
        column: &str,
        hist_bins: usize,
    ) -> Result<Option<Binning>, String> {
        let e = |e: PolarsError| e.to_string();
        let plan = parent.view_plan_keeping(false, &[column.to_string()]);
        let dt = (plan.clone().collect_schema().ok()).and_then(|s| s.get(column).cloned());
        let Some(dt) = dt.filter(DataType::is_primitive_numeric) else {
            return Ok(None);
        };
        let c = col(column).cast(DataType::Float64);
        let row = plan
            .select([len().alias("n"), c.clone().min().alias("lo"), c.max().alias("hi")])
            .collect()
            .map_err(e)?;
        let get = |n: &str| row.column(n).ok().and_then(|c| c.get(0).ok()?.extract::<f64>());
        let rows = get("n").unwrap_or(0.0);
        let (Some(min), Some(max)) = (get("lo"), get("hi")) else {
            return Ok(Some(Binning::Values { hist_bins }));
        };
        let n = if hist_bins > 0 { hist_bins } else { rows.sqrt() as usize }.max(1);
        let width = (max - min) / n as f64;
        Ok(Some(if width == 0.0 || (dt.is_integer() && n as f64 > max - min) || width == 1.0 {
            Binning::Values { hist_bins }
        } else {
            Binning::Ranges { min, width, n }
        }))
    }

    /// Build a sheet containing only the parent's selected rows.
    /// A copy (VisiData `"` semantic): filters the parent by row id, then
    /// collects only the selected rows on the streaming engine.
    pub fn dup_selected_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        if parent.view.selected.is_empty() {
            return Err("no rows selected".into());
        }
        let name = format!("selected ({} rows): {}", parent.view.selected.len(), parent.name);
        let df = collect_streaming(parent.view_plan_rid(true).filter(parent.is_selected()))
            .map_err(|e| e.to_string())?;
        Self::rows_from(parent, id, df, &parent.view.selected, name, Derivation::Rids)
    }

    /// VisiData `dedupe-rows`: the first row of each key (each distinct row
    /// when there are no key columns), in view order.
    pub fn dedupe_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        // B24: the keys pick the rows; only those are read whole
        let firsts = parent.rids_distinct_rows().map_err(|e| e.to_string())?;
        let df = collect_streaming(parent.view_plan_rid(true).filter(rid_in(&firsts)))
            .map_err(|e| e.to_string())?;
        let keep: Selection = firsts.into_iter().collect();
        // as `"` with no rows selected: a session replays this sheet as one
        if keep.is_empty() {
            return Err("dedupe: no rows".into());
        }
        let name = format!("dedupe ({} rows): {}", keep.len(), parent.name);
        Self::rows_from(parent, id, df, &keep, name, Derivation::Dedupe)
    }

    /// VisiData `random-rows`: `n` rows of the view that `seed` picks, in view
    /// order. The sheet holds their ids, so a refresh gives the same rows.
    pub fn random_rows_from(
        parent: &Sheet,
        id: SheetId,
        n: usize,
        seed: u64,
    ) -> Result<Self, String> {
        let rids = parent.rids_random(n, seed).map_err(|e| e.to_string())?;
        if rids.is_empty() {
            return Err("random-rows: no rows".into());
        }
        let df = collect_streaming(parent.view_plan_rid(true).filter(rid_in(&rids)))
            .map_err(|e| e.to_string())?;
        let keep: Selection = rids.into_iter().collect();
        let name = format!("{}_sample", parent.name);
        Self::rows_from(parent, id, df, &keep, name, Derivation::Rids)
    }

    /// Rows of `df` (the parent's view with row ids) whose id is in `keep`,
    /// as a sheet rebuilt by row id; `how` holds them.
    pub(super) fn rows_from(
        parent: &Sheet,
        id: SheetId,
        df: DataFrame,
        keep: &Selection,
        name: String,
        how: fn(Selection) -> Derivation,
    ) -> Result<Self, String> {
        let rids = rid_values(&df).map_err(|e| e.to_string())?;
        let bc: BooleanChunked = rids.iter().map(|r| keep.contains(r)).collect();
        let out = df.filter(&bc).and_then(|d| d.drop(ROW_ID)).map_err(|e| e.to_string())?;
        let plan = out.clone().lazy();
        Ok(Sheet::child(parent, id, name, plan, Origin::Selected { parent: parent.id })
            .with_window(out)
            .inherit_attrs(parent)
            .derived(parent, how(keep.clone())))
    }

    /// What a freq dive from this sheet compares: what the `F` it descends
    /// from grouped by, as it ran (the parent's fmtstr may change since). A
    /// dive from a freq sheet keeps its origin: rows of that freq sheet.
    pub fn freq_dive_key(&self) -> DiveKey {
        let Some(l) = self.state.lineage.as_deref() else {
            return DiveKey::Value;
        };
        match &l.how {
            Derivation::Freq { bins: Some(Binning::Ranges { min, width, n }), .. } => {
                DiveKey::Bin { min: *min, width: *width, n: *n }
            }
            Derivation::Freq { columns, .. } => match columns.as_slice() {
                [column] => l.parent.dive_key(column),
                _ => DiveKey::Value,
            },
            Derivation::Values { .. } if matches!(l.parent.origin, Origin::Freq { .. }) => {
                l.parent.freq_dive_key()
            }
            _ => DiveKey::Value,
        }
    }

    /// What a freq sheet of this sheet groups `column` by: the text its date
    /// `fmtstr` or number format shows, else its value.
    pub fn dive_key(&self, column: &str) -> DiveKey {
        match self.date_fmt(column) {
            Some(f) => DiveKey::Fmt(f.into()),
            None => (self.num_fmt(column)).map_or(DiveKey::Value, |n| DiveKey::Num(n.text())),
        }
    }

    /// A freq sheet itself, not rows picked from one (`rows_with_values`).
    pub fn is_freq(&self) -> bool {
        let how = self.state.lineage.as_deref().map(|l| &l.how);
        matches!(how, Some(Derivation::Freq { .. }))
    }

    /// Freq dive: `parent`'s rows whose `column`'s `key` (as text, the way the
    /// freq sheet grouped them) is one of `values` (None matches null), or
    /// with `except`, is none of them (`dive-except`).
    pub fn rows_with_values(
        parent: &Sheet,
        id: SheetId,
        column: &str,
        key: DiveKey,
        values: Vec<Option<String>>,
        except: bool,
    ) -> Self {
        let float = matches!(key, DiveKey::Value) && parent.is_float_column(column);
        let values = match float {
            true => values.into_iter().map(|v| v.map(|t| zero_unsigned(&t))).collect(),
            false => values,
        };
        let text: Vec<&str> = values.iter().flatten().map(String::as_str).collect();
        let mut pred = key
            .expr(column, float)
            .is_in(lit(Series::new("v".into(), &text)).implode(false), false);
        if values.iter().any(Option::is_none) {
            pred = pred.or(key.expr(column, float).is_null());
        }
        if except {
            // a null key is in no picked bin unless the null bin was picked
            pred = pred.fill_null(lit(false)).not();
        }
        let shown = |v: &Option<String>| match (&key, v) {
            (DiveKey::Bin { min, width, n }, Some(i)) => i
                .parse::<usize>()
                .ok()
                .and_then(|i| Binning::labels(*min, *width, *n).into_iter().nth(i))
                .unwrap_or_default(),
            (DiveKey::Bin { .. }, None) => "null bin".into(),
            (_, v) => v.clone().unwrap_or_default(),
        };
        let label = match (&key, &values[..], except) {
            (DiveKey::Bin { .. }, [one], false) => format!("{column} in {}", shown(one)),
            (DiveKey::Bin { .. }, [one], true) => format!("{column} not in {}", shown(one)),
            (DiveKey::Bin { .. }, many, false) => format!("{column} in {} bins", many.len()),
            (DiveKey::Bin { .. }, many, true) => format!("{column} not in {} bins", many.len()),
            (_, [one], false) => format!("{column}={}", shown(one)),
            (_, [one], true) => format!("{column}!={}", shown(one)),
            (_, many, false) => format!("{column} in {} values", many.len()),
            (_, many, true) => format!("{column} not in {} values", many.len()),
        };
        // freq rows picked from a freq sheet still dive to the source rows, as
        // VisiData — while the value column is still first (the dive reads it)
        let first = |mut p: LazyFrame| {
            p.collect_schema().ok().and_then(|s| s.get_at_index(0).map(|(n, _)| n.clone()))
        };
        let origin = match &parent.origin {
            Origin::Freq { .. } if first(parent.view_plan()) == first(parent.plan.clone()) => {
                parent.origin.clone()
            }
            _ => Origin::Selected { parent: parent.id },
        };
        // VisiData chains each bin's rows in freq order (`freq_binned`): bins
        // in bin order; one numeric or date column's values as first seen;
        // else the biggest bin first, ties as first seen (ponytail: neither a
        // re-sorted freq sheet nor `numeric_binning`'s sorted values are followed)
        const POS: &str = "__vdrs_dive_pos";
        // the dive reads a hidden column it names (`view_plan_keeping`)
        let base = parent.view_plan_keeping(false, &[column.to_string()]);
        let bin = key.expr(column, float);
        let by_size = !freq_keeps_order(parent, &[column.to_string()]);
        let order = match (len().over([bin.clone()]), col(POS).min().over([bin.clone()])) {
            (_, Ok(_)) if matches!(key, DiveKey::Bin { .. }) => Ok((vec![bin], vec![false])),
            (Ok(size), Ok(first)) if by_size => Ok((vec![size, first], vec![true, false])),
            (_, Ok(first)) => Ok((vec![first], vec![false])),
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
        let plan = match order {
            // one bin: its rows as they are
            _ if values.len() == 1 && !except => base.clone().filter(pred),
            Ok((by, desc)) => (base.clone().with_row_index(POS, None))
                .filter(pred)
                .sort_by_exprs(
                    &by,
                    SortMultipleOptions::default()
                        .with_order_descending_multi(desc)
                        .with_nulls_last(true)
                        .with_maintain_order(true),
                )
                .drop(Selector::ByName { names: [POS.into()].into(), strict: true }),
            // a partition the window can't take: source order
            _ => base.clone().filter(pred),
        };
        let mut rows = Self::child(parent, id, format!("{label}: {}", parent.name), plan, origin)
            .inherit_attrs(parent);
        // the dive reads a hidden column but still hides it
        if parent.view.hidden.contains(column) {
            rows.view.hidden.insert(column.to_string());
        }
        rows.derived(parent, Derivation::Values { column: column.into(), key, values, except })
    }

    /// `column` of the view (hidden or not) holds floats.
    pub(crate) fn is_float_column(&self, column: &str) -> bool {
        let keep = [column.to_string()];
        let schema = self.view_plan_keeping(false, &keep).collect_schema().ok();
        schema.and_then(|s| s.get(column).cloned()).is_some_and(|t| t.is_float())
    }

    /// `g"` / `:dup`: an independent copy of what `parent` shows.
    pub fn copy_from(parent: &Sheet, id: SheetId) -> Self {
        let origin = Origin::Copy { parent: parent.id };
        Self::child(parent, id, format!("copy of {}", parent.name), parent.view_plan(), origin)
            .inherit_attrs(parent)
            .derived(parent, Derivation::Copy)
    }

    /// The plan of `query`, where `self` is `parent`'s view and `s<id>` is
    /// the view of each of `others`.
    pub fn sql_plan(parent: &Sheet, query: &str, others: &[Sheet]) -> Result<LazyFrame, String> {
        let mut ctx = polars::sql::SQLContext::new();
        ctx.register("self", parent.view_plan());
        for o in others {
            ctx.register(&format!("s{}", o.id), o.view_plan());
        }
        let mut plan = ctx.execute(query).map_err(|e| e.to_string())?;
        let schema = plan.collect_schema().map_err(|e| e.to_string())?;
        schema.iter_names().try_for_each(|n| super::check_column_name(n))?;
        Ok(plan)
    }

    /// `:sql <query>`: `self` is `parent`'s view; `others` are extra tables.
    pub fn sql_from(
        parent: &Sheet,
        id: SheetId,
        query: &str,
        others: Vec<Sheet>,
    ) -> Result<Self, String> {
        let plan = Self::sql_plan(parent, query, &others)?;
        // Only the sheets the query names belong in the lineage.
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .map(str::to_ascii_lowercase)
            .collect();
        let others = others.into_iter().filter(|o| words.contains(&format!("s{}", o.id))).collect();
        let origin = Origin::Sql { parent: parent.id };
        Ok(Self::child(parent, id, format!("sql: {query}"), plan, origin)
            .derived(parent, Derivation::Sql { query: query.into(), others }))
    }

    /// `I` (VisiData describe-sheet): one row per visible column, VisiData's
    /// columns: sheet, column, type (both hidden), errors (failed type casts),
    /// nulls, distinct (null is one value), mode (most common, first seen on
    /// ties), then min, max, sum, median, mean, stdev for numbers; dates get
    /// min, max and a median (an odd count's middle value; VisiData errors on
    /// the rest). Eager.
    pub fn describe_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        let aggs: Vec<_> =
            DESCRIBE_AGGRS.split_whitespace().filter_map(columns::Agg::parse).collect();
        Self::describe_with(parent, id, &aggs)
    }

    /// [`Self::describe_from`] with `aggs` (`describe_aggrs`, S-76) as the
    /// float columns after the fixed statistics; text columns get none.
    pub fn describe_with(
        parent: &Sheet,
        id: SheetId,
        aggs: &[columns::Agg],
    ) -> Result<Self, String> {
        let agg_names = aggs;
        let schema = parent.view_plan().collect_schema().map_err(|e| e.to_string())?;
        let mut lf = parent.sorted_plan_with(false, true);
        let has_err = lf.collect_schema().map_err(|e| e.to_string())?;
        let stat = |i: usize, s: &str| format!("{i}\u{1f}{s}");
        let null = |t: DataType| lit(NULL).cast(t);
        let mut aggs = Vec::new();
        for (i, (name, dt)) in schema.iter().enumerate() {
            let c = || col(name.as_str());
            let err = has_err.get(&err_col(name)).map(|_| col(err_col(name)));
            let errors = match &err {
                Some(e) => e.clone().sum().cast(DataType::Int64),
                None => lit(0i64).cast(DataType::Int64),
            };
            let valid = || match &err {
                Some(e) => c().filter(e.clone().not()),
                None => c(),
            };
            let numeric = dt.is_numeric();
            // Duration has no text cast: no text stats.
            let texty = !dt.is_nested() && !matches!(dt, DataType::Duration(_));
            let ordered = texty && (numeric || dt.is_temporal());
            let text = |e: Expr, ok: bool| {
                if ok { e.cast(DataType::String) } else { null(DataType::String) }
            };
            let cnt = c().count().over([c()]).map_err(|e| e.to_string())?;
            let mode = c().filter(c().is_not_null().and(cnt.clone().eq(cnt.max()))).first();
            let n = c().count();
            let middle = c().drop_nulls().sort(Default::default()).get(n.clone() / lit(2u32), true);
            let median = when(n.clone().eq(lit(0u32)))
                .then(null(DataType::String))
                .when((n % lit(2u32)).eq(lit(1u32)))
                .then(middle.cast(DataType::String))
                .otherwise(text(c().median(), numeric));
            aggs.extend([
                errors.clone().alias(stat(i, "errors")),
                (c().null_count().cast(DataType::Int64) - errors).alias(stat(i, "nulls")),
                valid().n_unique().cast(DataType::Int64).alias(stat(i, "distinct")),
                text(mode, texty).alias(stat(i, "mode")),
                text(c().min(), ordered).alias(stat(i, "min")),
                text(c().max(), ordered).alias(stat(i, "max")),
                text(c().sum(), numeric).alias(stat(i, "sum")),
                text(median, ordered).alias(stat(i, "median")),
            ]);
            aggs.extend(agg_names.iter().map(|a| {
                // a count stays an int; the rest are floats
                let t =
                    if *a == columns::Agg::Outliers { DataType::Int64 } else { DataType::Float64 };
                match numeric {
                    true => columns::agg_of(c(), *a).cast(t.clone()),
                    false => null(t),
                }
                .alias(stat(i, &a.name()))
            }));
        }
        let row = lf.select(aggs).collect().map_err(|e| e.to_string())?;
        let n = schema.len();
        let stat_col = |s: &str| -> Result<Column, String> {
            let parts: Vec<Column> = (0..n)
                .map(|i| row.column(&stat(i, s)).cloned().map_err(|e| e.to_string()))
                .collect::<Result<_, _>>()?;
            let mut out = parts
                .first()
                .cloned()
                .unwrap_or_else(|| Column::new_empty(s.into(), &DataType::Null));
            for p in &parts[1.min(parts.len())..] {
                out.append(p).map_err(|e| e.to_string())?;
            }
            Ok(out.with_name(s.into()))
        };
        let names: Vec<String> = schema.iter_names().map(|s| s.to_string()).collect();
        let types: Vec<String> = schema.iter().map(|(_, dt)| dt.to_string()).collect();
        let mut cols = vec![
            Column::new("sheet".into(), vec![parent.name.clone(); n]),
            Column::new("column".into(), names),
            Column::new("type".into(), types),
        ];
        for s in DESCRIBE_STATS
            .iter()
            .copied()
            .map(Cow::Borrowed)
            .chain(agg_names.iter().map(|a| a.name()))
        {
            cols.push(stat_col(&s)?);
        }
        let df = DataFrame::new_infer_height(cols).map_err(|e| e.to_string())?;
        let origin = Origin::Describe { parent: parent.id };
        let mut sheet =
            Self::child(parent, id, format!("describe: {}", parent.name), df.lazy(), origin)
                .derived(parent, Derivation::Describe { aggs: agg_names.to_vec() });
        sheet.view.hidden = ["sheet", "type"].iter().map(|s| s.to_string()).collect();
        Ok(sheet)
    }

    /// `gI` (VisiData describe-all, S-68): [`Self::describe_from`] of each of
    /// `sheets`, stacked, with the `sheet` column shown. `zs` / `zu` don't
    /// reach back from it: its rows come from more than one sheet.
    pub fn describe_all(
        sheets: &[Sheet],
        id: SheetId,
        aggs: &[columns::Agg],
    ) -> Result<Self, String> {
        let parts: Vec<LazyFrame> = sheets
            .iter()
            .map(|s| Self::describe_with(s, id, aggs).map(|d| d.plan))
            .collect::<Result<_, _>>()?;
        let args = UnionArgs { to_supertypes: true, ..Default::default() };
        let df = concat(parts, args).and_then(LazyFrame::collect).map_err(|e| e.to_string())?;
        let mut sheet = Self::meta(id, "describe_all".into(), df, Origin::Listing);
        sheet.view.hidden.insert("type".into());
        Ok(sheet)
    }

    /// `zF` (VisiData freq-summary, S-68): a `Total` row over `parent`'s view
    /// and a `Selected` row over its selected rows, with `F`'s count, percent
    /// (of all rows), histogram and aggregator columns.
    pub fn freq_summary(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        let (count, percent, histogram) = freq_stat_names(&["Total".into()]);
        let aggs = columns::freq_aggregators(parent);
        let row = |label: &str| {
            let first = [lit(label).alias("Total"), len().cast(DataType::Int64).alias(count)];
            let rest = aggs.iter().map(|(c, a)| columns::agg_expr(c, *a));
            first.into_iter().chain(rest).collect::<Vec<Expr>>()
        };
        let lf = parent.filtered_plan(true);
        let all = lf.clone().select(row("Total"));
        let sel = lf.filter(parent.is_selected()).select(row("Selected"));
        let args = UnionArgs { to_supertypes: true, ..Default::default() };
        let n = col(count).cast(DataType::Float64);
        let df = concat([all, sel], args)
            .map_err(|e| e.to_string())?
            .with_columns([(n.clone() * lit(100.0f64) / n.clone().first())
                .round(2, RoundMode::HalfAwayFromZero)
                .alias(percent)])
            .with_columns([lit("■".repeat(HISTOGRAM_WIDTH))
                .str()
                .head((col(count) * lit(HISTOGRAM_WIDTH as i64)).floor_div(col(count).max()))
                .alias(histogram)])
            .collect()
            .map_err(|e| e.to_string())?;
        let name = format!("{}_Total_freq", parent.name);
        let mut sheet = Self::meta(id, name, df, Origin::Listing);
        if !aggs.is_empty() {
            sheet.view.hidden.extend([percent.to_string(), histogram.to_string()]);
        }
        Ok(sheet)
    }

    /// `zs` / `zu` on the describe sheet (VisiData select-cell, S-41 F): the
    /// view rows of this sheet that `stat` of `column` describes. errors /
    /// nulls: those cells; mode, min, max: rows equal to it; median: rows
    /// equal to the middle value, or either middle value of an even count;
    /// distinct: every row; the rest (sum, mean, stdev): rows with a value.
    pub fn described_rids(&self, column: &str, stat: &str) -> Result<Vec<u64>, String> {
        let e = |e: PolarsError| e.to_string();
        let lf = self.sorted_plan_with(true, true);
        let schema = lf.clone().collect_schema().map_err(e)?;
        if !schema.contains(column) {
            return Err(format!("no column {column}"));
        }
        let c = || col(column);
        let err = match schema.contains(err_col(column).as_str()) {
            true => col(err_col(column)),
            false => lit(false),
        };
        let valid = || c().is_not_null().and(err.clone().not());
        let sorted = || c().drop_nulls().sort(Default::default());
        let n = || c().count();
        let pred = match stat {
            "errors" => err.clone(),
            "nulls" => c().is_null().and(err.clone().not()),
            "distinct" => lit(true),
            "min" => c().eq(c().min()),
            "max" => c().eq(c().max()),
            "mode" => {
                let cnt = c().count().over([c()]).map_err(e)?;
                c().eq(c().filter(c().is_not_null().and(cnt.clone().eq(cnt.max()))).first())
            }
            "median" => {
                let low = sorted().get((n() - lit(1u32)) / lit(2u32), true);
                let high = sorted().get(n() / lit(2u32), true);
                c().eq(low).or(c().eq(high))
            }
            "outliers" => {
                let q = |p: f64| c().quantile(lit(p), QuantileMethod::Linear);
                let iqr = q(0.75) - q(0.25);
                let (lo, hi) = (q(0.25) - lit(1.5) * iqr.clone(), q(0.75) + lit(1.5) * iqr);
                c().lt(lo).or(c().gt(hi))
            }
            a if columns::Agg::parse(a).is_some() => valid(),
            _ => return Err("no rows described in this column".into()),
        };
        let df =
            lf.filter(pred.fill_null(lit(false))).select([col(ROW_ID)]).collect().map_err(e)?;
        rid_values(&df).map_err(e)
    }

    /// The rows of `parent` that [`Self::described_rids`] finds, as a sheet.
    pub fn described_from(
        parent: &Sheet,
        id: SheetId,
        column: &str,
        stat: &str,
    ) -> Result<Self, String> {
        let keep: Selection = parent.described_rids(column, stat)?.into_iter().collect();
        if keep.is_empty() {
            return Err(format!("no rows behind {stat} of {column}"));
        }
        let df = parent.view_plan_rid(true).collect().map_err(|e| e.to_string())?;
        let name = format!("{}_{column}_{stat}", parent.name);
        Self::rows_from(parent, id, df, &keep, name, Derivation::Rids)
    }

    /// Columns of the view holding at most one distinct value (`:uniform`).
    pub fn uniform_columns(&self) -> PolarsResult<Vec<String>> {
        let mut lf = self.view_plan();
        let names: Vec<String> = lf.collect_schema()?.iter_names().map(|n| n.to_string()).collect();
        let row = lf
            .select(
                names
                    .iter()
                    .map(|n| col(n.as_str()).n_unique().cast(DataType::UInt64))
                    .collect::<Vec<_>>(),
            )
            .collect()?;
        Ok(names
            .into_iter()
            .filter(|n| {
                row.column(n)
                    .ok()
                    .and_then(|c| c.get(0).ok()?.extract::<u64>())
                    .is_some_and(|d| d <= 1)
            })
            .collect())
    }

    /// `gF` dive: `parent`'s rows whose `keys` hold one of `wanted`'s rows,
    /// each compared as the text its [`DiveKey`] gives (nulls match nulls).
    /// `except`: the rows whose keys hold none of them (`dive-except`).
    pub fn rows_with_keys(
        parent: &Sheet,
        id: SheetId,
        keys: &[(String, DiveKey)],
        wanted: DataFrame,
        name: String,
        except: bool,
    ) -> Result<Self, String> {
        // B24: the match reads only the keys; then only the matched rows
        // are collected whole, not the parent's view
        let lf = parent.view_plan_rid(true);
        let hit = key_hits(parent, lf.clone(), &[ROW_ID], keys, wanted).select([col(ROW_ID)]);
        let hit = collect_streaming(hit).map_err(|e| e.to_string())?;
        let picked = rid_in(&rid_values(&hit).map_err(|e| e.to_string())?);
        let picked = if except { picked.not() } else { picked };
        let df = collect_streaming(lf.filter(picked)).map_err(|e| e.to_string())?;
        let keep: Selection = rid_values(&df).map_err(|e| e.to_string())?.into_iter().collect();
        Self::rows_from(parent, id, df, &keep, name, Derivation::Rids)
    }

    /// VisiData select-first: per key combination in `wanted`, the row id of
    /// `parent`'s first view row holding it.
    pub fn first_rows_with_keys(
        parent: &Sheet,
        keys: &[(String, DiveKey)],
        wanted: DataFrame,
    ) -> Result<Vec<u64>, String> {
        const POS: &str = "__vdrs_pos";
        let lf = parent.view_plan_rid(true).with_row_index(POS, None);
        let names: Vec<String> = keys.iter().map(|(k, _)| k.clone()).collect();
        let first = key_hits(parent, lf, &[ROW_ID, POS], keys, wanted)
            .sort([POS], Default::default())
            .unique_stable(Some(cols(names)), UniqueKeepStrategy::First)
            .select([col(ROW_ID)]);
        let first = collect_streaming(first).map_err(|e| e.to_string())?;
        rid_values(&first).map_err(|e| e.to_string())
    }
}

/// `lf` (a view of `parent` with [`ROW_ID`]) joined to the key combinations
/// in `wanted`: `lf`'s columns `extra`, then the keys as compared. Only
/// those columns are read.
fn key_hits(
    parent: &Sheet,
    lf: LazyFrame,
    extra: &[&str],
    keys: &[(String, DiveKey)],
    wanted: DataFrame,
) -> LazyFrame {
    let on: Vec<Expr> = keys.iter().map(|(k, _)| col(k.as_str())).collect();
    let args = JoinArgs { nulls_equal: true, ..JoinArgs::new(JoinType::Inner) };
    // a float `-0.0` matches as `0.0` on both sides (`DiveKey::expr`)
    let float = |k: &str, d: &DiveKey| matches!(d, DiveKey::Value) && parent.is_float_column(k);
    let shown = keys.iter().map(|(k, d)| d.expr(k, float(k, d)).alias(k.as_str()));
    let wanted = wanted.lazy().select(
        keys.iter()
            .map(|(k, d)| match float(k, d) {
                true => DiveKey::Value.expr(k, true),
                false => text_expr(col(k.as_str())),
            })
            .collect::<Vec<_>>(),
    );
    let others = extra.iter().map(|c| col(*c));
    lf.select(others.chain(shown).collect::<Vec<_>>()).join(
        wanted.unique(None, UniqueKeepStrategy::First),
        on.clone(),
        on,
        args,
    )
}

/// `parent`'s view with `keys` as `#ERR` on error rows (S-44 A).
pub(super) fn err_keys_of(parent: &Sheet, keys: &[String]) -> LazyFrame {
    let lf = parent.view_plan();
    match parent.has_error_rows() {
        true => lf.with_columns(
            keys.iter().map(|k| err_text(col(k.as_str())).alias(k.as_str())).collect::<Vec<_>>(),
        ),
        false => lf,
    }
}

/// `F` and `gF` after the group-by: `percent` and `histogram` of `count`,
/// by count descending unless `keep_order`. Stable on a stable group-by: row
/// order repeats across collects, since row ids (selection, freq dive) are
/// positions in this plan.
fn freq_stats(
    grouped: LazyFrame,
    (count, percent, histogram): (&str, &str, &str),
    keep_order: bool,
) -> LazyFrame {
    let plan = grouped
        .with_columns([(col(count).cast(DataType::Float64) * lit(100.0f64)
            / col(count).cast(DataType::Float64).sum())
        // half to even: VisiData shows 3.125 with `%.2f`, as 3.12
        .round(2, RoundMode::HalfToEven)
        .alias(percent)])
        .with_columns([lit("■".repeat(HISTOGRAM_WIDTH))
            .str()
            .head((col(count) * lit(HISTOGRAM_WIDTH as i64)).floor_div(col(count).max()))
            .alias(histogram)]);
    match keep_order {
        true => plan,
        false => plan.sort(
            [count],
            SortMultipleOptions::default().with_order_descending(true).with_maintain_order(true),
        ),
    }
}

/// A float's text with `-0.0` read as `0.0`, the way a freq dive matches it.
pub(crate) fn zero_unsigned(text: &str) -> String {
    match text.parse::<f64>() {
        Ok(f) if f == 0.0 && text.starts_with('-') => text[1..].to_string(),
        _ => text.to_string(),
    }
}
