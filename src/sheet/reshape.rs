//! Reshaped sheets: `W` pivot, `:pivot`, `T` transpose, `M` / `:unpivot` melt.

use super::derive::err_keys_of;
use super::*;

impl Sheet {
    /// Build a pivot sheet. Eager: collects the parent's `index`, `on` and
    /// `values` columns, then pivots.
    /// Direction §8: Polars 2.x may spill on group-bys but pivots stay in-memory.
    pub fn pivot_from(
        parent: &Sheet,
        id: SheetId,
        index: &[String],
        on: &str,
        values: &str,
        agg: &str,
    ) -> Result<Self, String> {
        let e = element();
        let pivot_agg = match agg.to_ascii_lowercase().as_str() {
            "sum" => e.sum(),
            "mean" | "avg" | "average" => e.mean(),
            "count" | "len" => len().cast(DataType::Int64),
            "max" => e.max(),
            "min" => e.min(),
            "first" => e.first(),
            "last" => e.last(),
            other => return Err(format!("unknown agg: {other}")),
        };
        let mut need: Vec<&str> = index.iter().map(String::as_str).chain([on, values]).collect();
        need.sort_unstable();
        need.dedup();
        let keep: Vec<String> = need.iter().map(|c| c.to_string()).collect();
        let plan = parent.view_plan_keeping(false, &keep);
        let schema = plan.clone().collect_schema().map_err(|e| e.to_string())?;
        // text index columns pivot as categoricals: small keys to hash (S-89)
        let text_index: Vec<&str> = (index.iter().map(String::as_str))
            .filter(|c| *c != on && *c != values)
            .filter(|c| schema.get(c) == Some(&DataType::String))
            .collect();
        // its own categories, freed with the pivot: not the global string cache
        let cats = Categories::random("vdrs-pivot".into(), CategoricalPhysical::U32);
        let cat = DataType::from_categories(cats);
        let pick = need.into_iter().map(|c| match text_index.contains(&c) {
            true => col(c).cast(cat.clone()),
            false => col(c),
        });
        let df = plan.select(pick.collect::<Vec<_>>()).collect().map_err(|e| e.to_string())?;
        let out = pivot_df(&df, on, index, values, pivot_agg).map_err(|e| e.to_string())?;
        let back = text_index.iter().map(|c| col(*c).cast(DataType::String)).collect::<Vec<_>>();
        let out = out.lazy().with_columns(back).collect().map_err(|e| e.to_string())?;
        let plan = out.clone().lazy();
        let mut sheet = Sheet::child(
            parent,
            id,
            format!("pivot({}×{on}→{values}): {}", index.join(","), parent.name),
            plan,
            Origin::Pivot { parent: parent.id },
        )
        .with_window(out)
        .derived(
            parent,
            Derivation::Pivot {
                index: index.to_vec(),
                on: on.into(),
                values: values.into(),
                agg: agg.to_ascii_lowercase(),
            },
        );
        sheet.view.keys = index.to_vec(); // as `W`: the group-by columns
        Ok(sheet)
    }

    /// `W`: pivot of the current column `on`, rows keyed by `keys`: counts,
    /// or with `aggs` (the `+` aggregators, [`columns::freq_aggregators`])
    /// one column per aggregator and value, VisiData's names (S-35 B).
    /// No keys → one row, one column per distinct value (first-seen order).
    pub fn pivot_current_from(
        parent: &Sheet,
        id: SheetId,
        keys: &[String],
        on: &str,
        aggs: &[(String, columns::Agg)],
    ) -> Result<Self, String> {
        let name = format!("pivot({on}): {}", parent.name);
        let origin = Origin::Pivot { parent: parent.id };
        // The cursor may sit on a key column; a null and "" are one column
        // header (VisiData's `''`), so they are one group.
        // A hidden key is no key (VisiData `keyCols`).
        let shown = parent.view_plan().collect_schema().map_err(|e| e.to_string())?;
        let keys: Vec<String> =
            keys.iter().filter(|k| *k != on && shown.contains(k.as_str())).cloned().collect();
        let keys = &keys[..];
        let value_text = col(on).cast(DataType::String).fill_null(lit(""));
        let aggs: Vec<(String, columns::Agg)> =
            aggs.iter().filter(|(c, _)| c != on && !keys.contains(c)).cloned().collect();
        if !aggs.is_empty() {
            let out =
                pivot_aggs(err_keys_of(parent, keys).with_column(value_text), keys, on, &aggs)
                    .map_err(|e| e.to_string())?;
            let how = Derivation::PivotCount { keys: keys.to_vec(), on: on.to_string(), aggs };
            let mut sheet = Self::child(parent, id, name, out.lazy(), origin).derived(parent, how);
            sheet.view.keys = keys.to_vec(); // VisiData `setKeys` on the group-by columns
            return Ok(sheet);
        }
        let counted = err_keys_of(parent, keys)
            .with_column(value_text)
            .group_by_stable(
                keys.iter().chain([&on.to_string()]).map(|k| col(k.as_str())).collect::<Vec<_>>(),
            )
            .agg([len().cast(DataType::Int64).alias("__vdrs_n")]);
        let counted = collect_streaming(counted).map_err(|e| e.to_string())?;
        let out = if keys.is_empty() {
            let vals = counted
                .column(on)
                .map_err(|e| e.to_string())?
                .str()
                .map_err(|e| e.to_string())?
                .clone();
            let ns = counted
                .column("__vdrs_n")
                .map_err(|e| e.to_string())?
                .cast(&DataType::Int64)
                .map_err(|e| e.to_string())?;
            let ns = ns.i64().map_err(|e| e.to_string())?;
            let cols: Vec<Column> = vals
                .iter()
                .zip(ns.iter())
                .map(|(v, n)| Column::new(v.unwrap_or_default().into(), [n.unwrap_or(0)]))
                .collect();
            DataFrame::new_infer_height(cols).map_err(|e| e.to_string())?
        } else {
            // VisiData counts an absent pair as 0
            let df = pivot_df(&counted, on, keys, "__vdrs_n", element().first())
                .map_err(|e| e.to_string())?;
            df.lazy()
                .with_column(all().exclude_cols(keys.to_vec()).as_expr().fill_null(lit(0)))
                .collect()
                .map_err(|e| e.to_string())?
        };
        let how =
            Derivation::PivotCount { keys: keys.to_vec(), on: on.to_string(), aggs: Vec::new() };
        let mut sheet = Self::child(parent, id, name, out.lazy(), origin).derived(parent, how);
        sheet.view.keys = keys.to_vec();
        Ok(sheet)
    }

    /// This pivot's lineage with a column more per aggregator of the parent's
    /// column `source` (`:addcol-aggr`, S-101), and the new columns' names.
    /// [`Self::adopt_aggrs`] puts it on the sheet.
    pub fn add_aggrs(
        &self,
        source: &str,
        aggs: &[columns::Agg],
    ) -> Result<(Lineage, Vec<String>), String> {
        let e = |e: PolarsError| e.to_string();
        let mut l = self.state.lineage.as_deref().ok_or("not a pivot sheet")?.clone();
        let (keys, plan) = match &l.how {
            Derivation::Pivot { index, .. } => {
                let mut keep = index.clone();
                keep.push(source.to_string());
                (index.clone(), l.parent.view_plan_keeping(false, &keep))
            }
            Derivation::PivotCount { keys, .. } => (keys.clone(), err_keys_of(&l.parent, keys)),
            _ => return Err("not a pivot sheet".into()),
        };
        let names: Vec<String> = aggs.iter().map(|a| columns::agg_name(source, *a)).collect();
        for (i, n) in names.iter().enumerate() {
            if self.has_column(n) || names[..i].contains(n) {
                return Err(format!("column {n} already exists"));
            }
        }
        let exprs: Vec<Expr> = aggs.iter().map(|a| columns::agg_expr(source, *a)).collect();
        let rows = l.rows.clone().collect().map_err(e)?;
        let out = if keys.is_empty() {
            let new = collect_streaming(plan.select(exprs)).map_err(e)?;
            rows.hstack(new.columns()).map_err(e)?
        } else {
            let by: Vec<Expr> = keys.iter().map(|k| col(k.as_str())).collect();
            let new = collect_streaming(plan.group_by_stable(by.clone()).agg(exprs)).map_err(e)?;
            let args = JoinArgs {
                nulls_equal: true,
                maintain_order: MaintainOrderJoin::Left,
                ..JoinArgs::new(JoinType::Left)
            };
            rows.lazy().join(new.lazy(), by.clone(), by, args).collect().map_err(e)?
        };
        l.rows = out.lazy();
        l.made.extend(names.iter().cloned());
        l.added.extend(aggs.iter().map(|a| (source.to_string(), *a)));
        Ok((l, names))
    }

    /// Show the pivot columns that [`Self::add_aggrs`] added to `from`, this
    /// sheet's lineage then. One undo state; the sheet's own steps stay.
    pub fn adopt_aggrs(&mut self, from: &Arc<Lineage>, new: Lineage) -> Result<(), String> {
        let same = self.state.lineage.as_ref().is_some_and(|l| Arc::ptr_eq(l, from));
        if !same || self.has_rids() {
            return Err("the sheet changed meanwhile".into());
        }
        let plan = super::step::apply_steps(new.rows.clone(), &self.state.steps)
            .and_then(|mut p| p.collect_schema().map(|_| p))
            .map_err(|e| e.to_string())?;
        self.checkpoint();
        self.plan = plan;
        self.state.lineage = Some(Arc::new(new));
        self.invalidate(Reason::Plan);
        Ok(())
    }

    /// `T` (VisiData transpose): a row per visible non-key column, a column
    /// per row named by its key values joined with `_` (its row number without
    /// keys), the first column holding the old names (named after the keys).
    /// Every cell as text, as VisiData's transposed sheet loses types (#2575).
    /// Built in memory, so refused past [`MAX_CELLS`].
    pub fn transpose_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let mut plan = parent.view_plan();
        let width = plan.collect_schema().map_err(e)?.len();
        let rows = (plan.clone().select([len()]).collect().map_err(e)?)
            .column("len")
            .ok()
            .and_then(|c| c.get(0).ok()?.extract::<usize>())
            .unwrap_or(0);
        if rows * width > MAX_CELLS {
            return Err(format!(
                "transpose: {} cells is over the {} limit",
                grouped((rows * width) as u64),
                grouped(MAX_CELLS as u64)
            ));
        }
        let df = plan.collect().map_err(e)?;
        let keys: Vec<&Column> =
            (parent.view.keys.iter()).filter_map(|k| df.column(k).ok()).collect();
        let others: Vec<&Column> = (df.columns().iter())
            .filter(|c| !parent.view.keys.iter().any(|k| k == c.name().as_str()))
            .filter(|c| c.name().as_str() != crate::reader::ERR_COL)
            .collect();
        // one cast per column; per cell where it can't (lists, structs)
        let text = |c: &Column| -> Vec<Option<String>> {
            column_texts(c).unwrap_or_else(|_| {
                (c.as_materialized_series().iter())
                    .map(|v| (!v.is_null()).then(|| any_text(&v)))
                    .collect()
            })
        };
        let key_text: Vec<Vec<Option<String>>> = keys.iter().map(|c| text(c)).collect();
        let names = (0..df.height()).map(|i| match key_text.is_empty() {
            true => i.to_string(),
            false => (key_text.iter())
                .map(|k| k[i].clone().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("_"),
        });
        let first = match keys.is_empty() {
            true => "column".to_string(),
            false => (keys.iter()).map(|c| c.name().to_string()).collect::<Vec<_>>().join("_"),
        };
        let names = crate::reader::unique_headers(std::iter::once(first).chain(names));
        let mut cells: Vec<Vec<Option<String>>> = others.iter().map(|c| text(c)).collect();
        let mut cols = vec![Column::new(
            names[0].as_str().into(),
            others.iter().map(|c| c.name().to_string()).collect::<Vec<_>>(),
        )];
        for (i, name) in names.iter().enumerate().skip(1) {
            let row: Vec<Option<String>> = cells.iter_mut().map(|c| c[i - 1].take()).collect();
            cols.push(Column::new(name.as_str().into(), row));
        }
        let out = DataFrame::new_infer_height(cols).map_err(|e| e.to_string())?;
        let mut sheet = Self::child(
            parent,
            id,
            format!("{}_T", parent.name),
            out.lazy(),
            Origin::Transpose { parent: parent.id },
        )
        .derived(parent, Derivation::Transpose);
        sheet.view.keys = vec![names[0].clone()];
        Ok(sheet)
    }

    /// `:corr` (S-76): the Pearson correlation of each pair of `parent`'s
    /// numeric columns over the rows in view, a row and a column per column.
    /// A pair leaves out the rows with a null in either column.
    pub fn corr_from(parent: &Sheet, id: SheetId) -> Result<Self, String> {
        let e = |e: PolarsError| e.to_string();
        let lf = parent.view_plan();
        let (names, first) = Self::corr_columns(parent)?;
        let f = |n: &str| col(n).cast(DataType::Float64);
        let pair = |a: &str, b: &str| {
            let both = f(a).is_not_null().and(f(b).is_not_null());
            pearson_corr(f(a).filter(both.clone()), f(b).filter(both))
        };
        let mut exprs = Vec::new();
        for (i, a) in names.iter().enumerate() {
            for b in &names[i..] {
                exprs.push(pair(a, b).alias(format!("{a}\u{1f}{b}")));
            }
        }
        let row = lf.select(exprs).collect().map_err(e)?;
        let get = |a: &str, b: &str| -> Option<f64> {
            let (a, b) = if names.iter().position(|n| n == a) <= names.iter().position(|n| n == b) {
                (a, b)
            } else {
                (b, a)
            };
            let c = row.column(&format!("{a}\u{1f}{b}")).ok()?;
            c.get(0).ok()?.extract::<f64>().filter(|v| v.is_finite())
        };
        let mut cols = vec![Column::new(first[0].as_str().into(), names.clone())];
        for (b, header) in names.iter().zip(&first[1..]) {
            let vals: Vec<Option<f64>> = names.iter().map(|a| get(a, b)).collect();
            cols.push(Column::new(header.as_str().into(), vals));
        }
        let out = DataFrame::new_infer_height(cols).map_err(e)?;
        let origin = Origin::Corr { parent: parent.id };
        let mut sheet =
            Self::child(parent, id, format!("{}_corr", parent.name), out.lazy(), origin)
                .derived(parent, Derivation::Corr);
        sheet.view.keys = vec![first[0].clone()];
        Ok(sheet)
    }

    /// `:corr`'s inputs and headers: `parent`'s visible numeric columns, and
    /// the sheet's column names (`column`, then one per input, made unique).
    /// The exports (S-92) build the same sheet from them.
    pub fn corr_columns(parent: &Sheet) -> Result<(Vec<String>, Vec<String>), String> {
        let schema = parent.view_plan().collect_schema().map_err(|e| e.to_string())?;
        let names: Vec<String> = (schema.iter())
            .filter(|(n, dt)| dt.is_primitive_numeric() && !parent.view.hidden.contains(n.as_str()))
            .map(|(n, _)| n.to_string())
            .collect();
        if names.len() < 2 {
            return Err("corr: needs two numeric columns".into());
        }
        let headers = crate::reader::unique_headers(
            std::iter::once("column".to_string()).chain(names.iter().cloned()),
        );
        Ok((names, headers))
    }

    /// Build an unpivot (melt) sheet. `on` = columns to unpivot; `index` = keep columns.
    pub fn unpivot_from(parent: &Sheet, id: SheetId, on: &[String], index: &[String]) -> Self {
        use polars::prelude::UnpivotArgsDSL;
        // a bad JSON line's flag column (S-44) isn't data to melt
        let on: Vec<String> = on.iter().filter(|c| *c != crate::reader::ERR_COL).cloned().collect();
        let on = on.as_slice();
        // a hidden key is no key (VisiData `keyCols`): it isn't kept
        let shown = parent.view_plan().collect_schema().ok();
        let index: Vec<String> = (index.iter())
            .filter(|c| shown.as_ref().is_none_or(|s| s.contains(c.as_str())))
            .cloned()
            .collect();
        let index = index.as_slice();
        // VisiData's names and row-major order; it leaves out null values
        let as_text = parent.melt_as_text(on, index);
        // a native cast streams, so a window's slice stops it early; only a
        // list or a struct needs `text_expr`, which runs on whole columns
        let text: Vec<Expr> = (as_text.iter())
            .map(|c| match shown.as_ref().and_then(|s| s.get(c.as_str())) {
                Some(t) if !t.is_nested() => col(c.as_str()).cast(DataType::String),
                _ => text_expr(col(c.as_str())),
            })
            .collect();
        let melted = shown.as_ref().map_or_else(Vec::new, |s| melted_columns(s, on, index));
        let plan = parent.view_plan().with_columns(text);
        // a wide melt sorts when it is small, for speed, and when it has list
        // columns: `concat_list` joins them instead of nesting them
        let small = (parent.row_count())
            .is_some_and(|rows| rows.saturating_mul(melted.len() as u64) <= MAX_CELLS as u64);
        let nested = melted.iter().any(|(n, t)| t.is_nested() && !as_text.contains(n));
        let sorts = melted.len() > MELT_PICK_MAX && (small || nested);
        let plan = match sorts || melted.is_empty() {
            false => explode_melt(plan, &melted, index),
            true => {
                let args = UnpivotArgsDSL {
                    on: (!on.is_empty()).then(|| cols(on.iter().map(String::as_str))),
                    index: cols(index.iter().map(String::as_str).chain([MELT_ROW])),
                    variable_name: Some(MELT_VAR.into()),
                    value_name: Some(MELT_VAL.into()),
                };
                plan.with_row_index(MELT_ROW, None)
                    .unpivot(args)
                    .filter(col(MELT_VAL).is_not_null())
                    .sort([MELT_ROW], SortMultipleOptions::default().with_maintain_order(true))
                    .drop(cols([MELT_ROW]))
            }
        }
        .rename([MELT_VAR, MELT_VAL], ["Variable", "Value"], true);
        let mut s = Sheet::child(
            parent,
            id,
            format!("unpivot({}): {}", on.join(","), parent.name),
            plan,
            Origin::Unpivot { parent: parent.id },
        )
        .derived(parent, Derivation::Unpivot { on: on.to_vec(), index: index.to_vec() });
        // VisiData's melt keeps its index columns as keys
        s.view.keys = index.to_vec();
        // a row per non-null value: count those, not the melted text
        let nonnull =
            melted.iter().map(|(n, _)| col(n.as_str()).is_not_null().sum().cast(DataType::UInt64));
        s.state.count_shortcut =
            nonnull.reduce(|a, b| a + b).map(|n| parent.view_plan().select([n.alias("len")]));
        s
    }

    /// `gM` (VisiData melt-regex): each row gives one row per tuple of
    /// variables in [`MeltGroups`], left out when all its values are null.
    pub fn melt_regex_from(
        parent: &Sheet,
        id: SheetId,
        regex: &str,
        index: &[String],
    ) -> Result<Self, String> {
        let g = MeltGroups::of(parent, regex, index)?;
        let err = |e: PolarsError| format!("melt-regex: {e}");
        let schema = parent.view_plan().collect_schema().map_err(err)?;
        let cell = |c: &str| match schema.get(c) {
            _ if !g.text.iter().any(|t| t == c) => col(c),
            Some(t) if !t.is_nested() => col(c).cast(DataType::String),
            _ => text_expr(col(c)),
        };
        // per row, one list per output column, exploded together: linear in
        // the columns, and in row-major order without a sort
        let mut lists = Vec::new();
        for (i, name) in g.variables.iter().enumerate() {
            let names: Vec<Expr> = g.rows.iter().map(|(v, _)| lit(v[i].as_str())).collect();
            lists.push(concat_list(names).map_err(err)?.alias(name));
        }
        for (i, name) in g.values.iter().enumerate() {
            let source = g.rows.iter().map(|(_, cells)| cells[i].as_deref());
            let dt = (source.clone().flatten().next())
                .filter(|c| !g.text.iter().any(|t| t == c))
                .and_then(|c| schema.get(c).cloned())
                .unwrap_or(DataType::String);
            let cells: Vec<Expr> =
                source.map(|c| c.map_or(lit(NULL).cast(dt.clone()), cell)).collect();
            lists.push(concat_list(cells).map_err(err)?.alias(name));
        }
        let made = || g.variables.iter().chain(&g.values).map(String::as_str);
        let plan = parent
            .view_plan()
            .select(g.keys.iter().map(|c| col(c.as_str())).chain(lists).collect::<Vec<_>>())
            .explode(cols(made()), ExplodeOptions { empty_as_null: false, keep_nulls: true });
        let filled = g.values.iter().map(|c| col(c.as_str()).is_not_null()).reduce(Expr::or);
        let plan = filled.into_iter().fold(plan, LazyFrame::filter);
        let mut s = Sheet::child(
            parent,
            id,
            format!("{}_melted", parent.name),
            plan,
            Origin::Unpivot { parent: parent.id },
        )
        .derived(parent, Derivation::MeltRegex { regex: regex.into(), index: index.to_vec() });
        s.view.keys = g.keys;
        Ok(s)
    }

    /// The columns an unpivot of `on` (empty: all but `index`) melts as text:
    /// all of them when their types differ, so `false` next to a number stays
    /// `false` (VisiData keeps each value), none when they share a type.
    pub(crate) fn melt_as_text(&self, on: &[String], index: &[String]) -> Vec<String> {
        let Ok(schema) = self.view_plan().collect_schema() else {
            return Vec::new();
        };
        let melted = melted_columns(&schema, on, index);
        match melted.windows(2).all(|w| w[0].1 == w[1].1) {
            true => Vec::new(),
            false => melted.into_iter().map(|(n, _)| n).collect(),
        }
    }
}

/// What a [`Derivation::MeltRegex`] makes of a sheet's columns; the app and
/// the exports build the melt from it.
pub(crate) struct MeltGroups {
    /// The key columns kept: a hidden key is no key.
    pub keys: Vec<String>,
    /// The output columns that hold the parts of the names.
    pub variables: Vec<String>,
    /// The output columns that hold the values.
    pub values: Vec<String>,
    /// Per output row of a source row: a name for each of `variables`, and
    /// the source column of each of `values` (`None`: null).
    pub rows: Vec<(Vec<String>, Vec<Option<String>>)>,
    /// Source columns read as text: nested, or of another type than a column
    /// with the same value name.
    pub text: Vec<String>,
    /// The columns whose name doesn't match.
    pub skipped: Vec<String>,
}

impl MeltGroups {
    /// Split the names of `parent`'s visible columns outside `index`. As
    /// VisiData, the regex matches at the start of a name.
    pub fn of(parent: &Sheet, regex: &str, index: &[String]) -> Result<Self, String> {
        let err = |e: String| format!("melt-regex: {e}");
        let re = regex::Regex::new(&format!("^(?:{regex})")).map_err(|e| err(e.to_string()))?;
        let groups = re.captures_len() - 1;
        if groups == 0 {
            return Err(err("the regex needs a capture group, as (.*)_(.*)".into()));
        }
        let schema = parent.view_plan().collect_schema().map_err(|e| err(e.to_string()))?;
        let keys: Vec<String> =
            index.iter().filter(|c| schema.contains(c.as_str())).cloned().collect();
        let variables = match groups {
            1 | 2 => vec!["Variable".to_string()],
            n => (1..n).map(|i| format!("Variable{i}")).collect(),
        };
        let (mut values, mut skipped) = (Vec::<String>::new(), Vec::new());
        let mut cells: Vec<(Vec<String>, usize, String)> = Vec::new();
        for name in schema.iter_names().map(|n| n.as_str()) {
            if keys.iter().any(|k| k == name) || name == crate::reader::ERR_COL {
                continue;
            }
            let Some(m) = re.captures(name) else {
                skipped.push(name.to_string());
                continue;
            };
            let part = |i: usize| m.get(i).map_or("", |p| p.as_str());
            let value = match part(groups) {
                "" => "Value",
                _ if groups == 1 => "Value",
                v => v,
            };
            let at = values.iter().position(|v| v == value).unwrap_or_else(|| {
                values.push(value.to_string());
                values.len() - 1
            });
            let vars = (1..=variables.len()).map(|i| part(i).to_string()).collect();
            cells.push((vars, at, name.to_string()));
        }
        if cells.is_empty() {
            return Err(err("no column name matches".into()));
        }
        let mut names = HashSet::new();
        if let Some(c) = keys.iter().chain(&variables).chain(&values).find(|c| !names.insert(*c)) {
            return Err(err(format!("the melt would have two columns named {c}")));
        }
        let text = (cells.iter())
            .filter(|(_, at, c)| {
                let dt = schema.get(c);
                dt.is_some_and(DataType::is_nested)
                    || cells.iter().any(|(_, a, o)| a == at && schema.get(o) != dt)
            })
            .map(|(.., c)| c.clone())
            .collect();
        let mut rows: Vec<(Vec<String>, Vec<Option<String>>)> = Vec::new();
        for (vars, at, column) in cells {
            let row = rows.iter().position(|(v, _)| *v == vars).unwrap_or_else(|| {
                rows.push((vars, vec![None; values.len()]));
                rows.len() - 1
            });
            rows[row].1[at] = Some(column);
        }
        Ok(Self { keys, variables, values, rows, text, skipped })
    }
}

/// Most melted columns [`explode_melt`] picks by position. A pick is a
/// `when`/`then` chain one level per column, so its cost grows with the square
/// of the column count: 300 columns of 10k rows took 7.3 GB (nightly
/// `melt_wide`, 2026-12-16). With more columns, a melt of at most
/// [`MAX_CELLS`] cells sorts Polars' `unpivot`, and a larger one, or one whose
/// row count is not known yet, builds lists with `concat_list`.
const MELT_PICK_MAX: usize = 8;

/// Melt `melted` (name, type) by row with no sort (S-88). The explode keeps
/// row-major order, so a row index and a slice on top stream; a sort makes
/// Polars build every melted row first. The values share one type:
/// `melt_as_text` made them text when they differed. The caller checks that
/// `melted` is not empty, and sends a wide melt that is small or has nested
/// columns to `unpivot` (`concat_list` would join their lists).
fn explode_melt(plan: LazyFrame, melted: &[(String, DataType)], index: &[String]) -> LazyFrame {
    let keep = index.iter().map(|c| col(c.as_str()));
    if melted.len() > MELT_PICK_MAX {
        // per row, a list of the names and a list of the values, exploded together
        let names = concat_list(melted.iter().map(|(n, _)| lit(n.as_str())).collect::<Vec<_>>());
        let values = concat_list(melted.iter().map(|(n, _)| col(n.as_str())).collect::<Vec<_>>());
        #[expect(clippy::expect_used, reason = "concat_list fails only on no inputs")]
        let (names, values) = (names.expect("names"), values.expect("values"));
        return plan
            .select(keep.chain([names.alias(MELT_VAR), values.alias(MELT_VAL)]).collect::<Vec<_>>())
            .explode(
                cols([MELT_VAR, MELT_VAL]),
                ExplodeOptions { empty_as_null: false, keep_nulls: true },
            )
            .filter(col(MELT_VAL).is_not_null());
    }
    // each row repeats once per melted column, and its position picks that
    // column's name and value. Not `concat_list` here: the streaming engine
    // melts about 1M rows before a window's slice stops it, and building
    // lists made a 2-column melt 3x slower
    #[expect(clippy::cast_possible_truncation, reason = "at most MELT_PICK_MAX columns")]
    let positions: Series = (0..melted.len() as u32).collect();
    #[expect(clippy::expect_used, reason = "imploding one series cannot fail")]
    let positions = positions.implode().expect("implode").into_series();
    // the last column needs no test: the positions cover every column
    #[expect(clippy::expect_used, reason = "melted is not empty")]
    let (last, rest) = melted.split_last().expect("melted");
    let pick = |value: &dyn Fn(&str) -> Expr| {
        #[expect(clippy::cast_possible_truncation, reason = "at most MELT_PICK_MAX columns")]
        rest.iter().enumerate().rev().fold(value(&last.0), |e, (i, (n, _))| {
            when(col(MELT_POS).eq(lit(i as u32))).then(value(n)).otherwise(e)
        })
    };
    let source = keep.clone().chain(melted.iter().map(|(n, _)| col(n.as_str())));
    plan.select(source.collect::<Vec<_>>())
        .with_column(lit(positions).first().alias(MELT_POS))
        .explode(cols([MELT_POS]), ExplodeOptions { empty_as_null: false, keep_nulls: true })
        .select(
            keep.chain([pick(&|n| lit(n)).alias(MELT_VAR), pick(&|n| col(n)).alias(MELT_VAL)])
                .collect::<Vec<_>>(),
        )
        .filter(col(MELT_VAL).is_not_null())
}

/// The columns of `schema` an unpivot melts: `on`, or all but `index` when
/// `on` is empty.
fn melted_columns(schema: &Schema, on: &[String], index: &[String]) -> Vec<(String, DataType)> {
    (schema.iter())
        .filter(|(n, _)| match on.is_empty() {
            true => !index.iter().any(|i| i == n.as_str()),
            false => on.iter().any(|o| o == n.as_str()),
        })
        .map(|(n, t)| (n.to_string(), t.clone()))
        .collect()
}

/// Melt's source row, for VisiData's row-major order (also written by `:export`).
pub(crate) const MELT_ROW: &str = "__vdrs_melt";
/// Melt's output columns until the melted ones are gone: a melt of a melt
/// melts columns named `Variable` and `Value` (also written by `:export`).
pub(crate) const MELT_VAR: &str = "__vdrs_var";
pub(crate) const MELT_VAL: &str = "__vdrs_val";
/// Melt's position of a value's column among the melted columns.
const MELT_POS: &str = "__vdrs_melt_pos";

/// `W` with aggregators (S-35 B): each aggregate's column name prefix
/// (VisiData's: `prefix` + `on` value).
pub(crate) fn pivot_prefixes(aggs: &[(String, columns::Agg)]) -> Vec<String> {
    let several_cols = aggs.iter().any(|(c, _)| *c != aggs[0].0);
    aggs.iter()
        .map(|(c, a)| match (several_cols, aggs.len()) {
            (true, _) => format!("{}_", columns::agg_name(c, *a)),
            (false, 1) => String::new(),
            _ => format!("{a}_"),
        })
        .collect()
}

/// [`Sheet::pivot_current_from`] with aggregators: group by `keys` and `on`,
/// aggregate, then a pivot per aggregate. Columns per `on` value, its
/// aggregates in `aggs` order; a pair with no rows counts and sums to 0.
fn pivot_aggs(
    plan: LazyFrame,
    keys: &[String],
    on: &str,
    aggs: &[(String, columns::Agg)],
) -> PolarsResult<DataFrame> {
    const K: &str = "__vdrs_k";
    let index: Vec<String> = match keys {
        [] => vec![K.to_string()],
        k => k.to_vec(),
    };
    let plan = if keys.is_empty() { plan.with_column(lit(0).alias(K)) } else { plan };
    let by: Vec<Expr> = index.iter().chain([&on.to_string()]).map(|k| col(k.as_str())).collect();
    let grouped = collect_streaming(
        plan.group_by_stable(by)
            .agg(aggs.iter().map(|(c, a)| columns::agg_expr(c, *a)).collect::<Vec<_>>()),
    )?;
    let pivots: Vec<DataFrame> = aggs
        .iter()
        .map(|(c, a)| pivot_df(&grouped, on, &index, &columns::agg_name(c, *a), element().first()))
        .collect::<PolarsResult<_>>()?;
    let prefixes = pivot_prefixes(aggs);
    let mut out: Vec<Column> = if keys.is_empty() {
        Vec::new()
    } else {
        index.iter().map(|k| pivots[0].column(k).cloned()).collect::<PolarsResult<_>>()?
    };
    let values: Vec<String> = pivots[0]
        .get_column_names()
        .iter()
        .map(|n| n.to_string())
        .filter(|n| !index.contains(n))
        .collect();
    for v in &values {
        for (((_, a), p), pre) in aggs.iter().zip(&pivots).zip(&prefixes) {
            let mut s = p.column(v)?.clone();
            if a.zero_on_empty() {
                s = s.fill_null(FillNullStrategy::Zero)?;
            }
            out.push(s.with_name(format!("{pre}{v}").into()));
        }
    }
    DataFrame::new_infer_height(out)
}
