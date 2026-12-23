//! Column builders (S-31): `za` empty column, `i` / `gi` running numbers,
//! `f` fill down, `;` regex capture. Each is a `Derive`, a `SetCells` or a
//! `Capture` step, so undo, `:save`, `:export` and sessions take them as is.

use super::*;

/// VisiData's date precisions, coarse to fine (`change_precision.py`). Its
/// `.%f` (microseconds) is chrono's `%.6f`.
const DATE_FMTS: [&str; 7] = [
    "%Y",
    "%Y-%m",
    "%Y-%m-%d",
    "%Y-%m-%d %H",
    "%Y-%m-%d %H:%M",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%d %H:%M:%S%.6f",
];

/// `:addcol-aggregate`'s named parameters (S-94). `None` takes the
/// default: from the sheet in the sheet form (no `col`), none in the
/// explicit form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AggParams {
    /// `col=`: the column the aggregators read. Given, the explicit form.
    pub col: Option<String>,
    /// `by=`: the group columns; a window never crosses a group.
    pub by: Option<Vec<String>>,
    /// `order=`: the row order, as (column, descending).
    pub order: Option<Vec<(String, bool)>>,
    /// `name=`: the new column's name; one aggregator only.
    pub name: Option<String>,
    /// `cast=`: (column, `int` / `float` / `str`), a type to read it as.
    pub casts: Option<Vec<(String, String)>>,
}

/// [`Sheet::rows_as_text`]: `texts[i]` is the row `rids[i]`.
pub struct RowTexts {
    pub rids: Vec<u64>,
    pub texts: Vec<Vec<String>>,
    /// The rows a derived sheet needs ([`Sheet::set_copy`]) for `rids` to fit.
    pub copy: Option<DataFrame>,
}

/// `agg` as its column name has it (S-94): `stdev:20` → `stdev20`,
/// `window:2:0` → `window2_0`. `w` keeps VisiData's `col_window`.
fn short_agg(agg: &str) -> String {
    match crate::sheet::columns::window_size(agg) {
        Some((b, a)) => format!("window{b}_{a}"),
        None => agg.replace(':', ""),
    }
}

/// `column` as a SQL identifier.
fn quoted(column: &str) -> String {
    format!("\"{}\"", column.replace('"', "\"\""))
}

impl Sheet {
    /// `:addcol-aggregate` (VisiData addcol-aggregate, S-46 B4, S-94): a
    /// column per aggregator in `aggs`, each named `<col>_<agg>`, after the
    /// column it reads. `p` gives the named parameters. Without `p.col`
    /// (the sheet form), the column is `cursor`, and the parameters not
    /// given come from the sheet: the key columns, the sort, the type casts.
    /// With `p.col` (the explicit form), the command reads nothing from the
    /// sheet. Their names.
    pub fn addcol_aggregate(
        &mut self,
        cursor: &str,
        aggs: &[String],
        p: &AggParams,
    ) -> Result<Vec<String>, String> {
        use crate::sheet::columns::{
            AGG_CASTS, AGG_FAMILIES, AggFamily, ROLLING, agg_family, agg_name, rolling,
        };
        let explicit = p.col.is_some();
        let column = p.col.as_deref().unwrap_or(cursor);
        let given = (p.by.iter().flatten()).chain(p.order.iter().flatten().map(|(c, _)| c));
        if let Some(c) =
            std::iter::once(column).chain(given.map(String::as_str)).find(|c| !self.has_column(c))
        {
            return Err(format!("no column {c:?}"));
        }
        // each aggregator with its family; `q4` gives three
        let mut list: Vec<(String, AggFamily)> = Vec::new();
        for a in aggs {
            let family =
                agg_family(a).ok_or_else(|| format!("no aggregator {a:?}: {AGG_FAMILIES}"))?;
            match family {
                AggFamily::Group => {
                    let names = self.aggregator_names(column, a)?;
                    list.extend(names.into_iter().map(|n| (n, family)));
                    continue;
                }
                // a type check: `sum` takes the same columns
                AggFamily::Running | AggFamily::Change => {
                    self.aggregator_names(column, "sum").map_err(|_| {
                        let dt = (self.all_columns().into_iter())
                            .find(|(n, _)| n == column)
                            .map_or(String::new(), |(_, d)| crate::sheet::columns::type_name(&d));
                        format!("{a}: {column} isn't numeric ({dt})")
                    })?;
                }
                AggFamily::Rolling
                    if rolling(a).is_some_and(|(f, n)| !ROLLING.contains(&f) || n == 0) =>
                {
                    return Err(format!(
                        "{a}: a window takes sum, mean, min, max or stdev, over 1 or more rows"
                    ));
                }
                _ => {}
            }
            list.push((a.clone(), family));
        }
        if list.is_empty() {
            return Err("no aggregator given".into());
        }
        match (aggs, list.len()) {
            _ if p.name.is_none() => {}
            ([a], n) if n > 1 => return Err(format!("name= names one column: {a} makes {n}")),
            (_, n) if n > 1 => return Err("name= takes one aggregator".into()),
            _ => {}
        }
        if p.order.is_some()
            && let Some((a, _)) = list.iter().find(|(_, f)| *f == AggFamily::Group)
        {
            return Err(format!("{a} reads no order: it aggregates the whole group"));
        }
        // ponytail: an error row (S-44 A) groups with the null keys; VisiData
        // gives each its own group. Add `ERR_COL` to `by` if that bites
        let by = match (&p.by, explicit) {
            (Some(b), _) => b.clone(),
            (None, true) => Vec::new(),
            (None, false) => self.view.keys.clone(),
        };
        let ranks = list.iter().any(|(_, f)| *f == AggFamily::Rank);
        if ranks && !explicit && by.is_empty() {
            return Err("ranking requires one or more key columns".into());
        }
        let sort = (self.view.sort.iter()).map(|k| (k.column.clone(), k.order == SortOrder::Desc));
        let order = match (&p.order, explicit) {
            (Some(o), _) => o.clone(),
            (None, true) => Vec::new(),
            (None, false) => sort.collect(),
        };
        // `rank` with no order=: by `col`, descending when the sheet sorts it so
        // (VisiData)
        let rank_order = match &p.order {
            Some(o) => o.clone(),
            None => {
                let desc = !explicit
                    && (self.view.sort.iter())
                        .any(|k| k.column == column && k.order == SortOrder::Desc);
                vec![(column.to_string(), desc)]
            }
        };
        let casts: Vec<(String, DataType)> = match &p.casts {
            Some(given) => (given.iter())
                .map(|(c, t)| {
                    // `string` as `:type` takes it
                    let t = if t == "string" { "str" } else { t.as_str() };
                    match AGG_CASTS.iter().find(|(n, _)| *n == t) {
                        Some((_, dt)) => Ok((c.clone(), dt.clone())),
                        None => Err(format!("cast {t}: int, float or str")),
                    }
                })
                .collect::<Result<_, _>>()?,
            None if explicit => Vec::new(),
            None => {
                (self.view.type_casts.iter()).map(|(c, t)| (c.clone(), t.dtype.clone())).collect()
            }
        };
        let new: Vec<String> = match &p.name {
            Some(n) => vec![n.clone()],
            None => list.iter().map(|(a, _)| agg_name(column, &short_agg(a))).collect(),
        };
        self.undoably(|s| {
            for ((agg, family), name) in list.iter().zip(&new) {
                let order = match family {
                    AggFamily::Group => &[][..],
                    AggFamily::Rank => &rank_order,
                    _ => &order,
                };
                s.group_agg_step(name, agg, column, (&by, order), &casts)?;
            }
            s.place_cols(&new, Some(column))
        })?;
        Ok(new)
    }

    /// `w`, `:addcol-window` (VisiData addcol-window, S-77 §2):
    /// `<column>_window`, each row's list of `column` from `before` rows
    /// above to `after` below, in the sheet's sort order as it is now; after
    /// `column`. Its name.
    pub fn addcol_window(
        &mut self,
        column: &str,
        (before, after): (usize, usize),
    ) -> Result<String, String> {
        let name = format!("{column}_window");
        let order: Vec<(String, bool)> = (self.view.sort.iter())
            .map(|k| (k.column.clone(), k.order == SortOrder::Desc))
            .collect();
        let casts = self.view_casts();
        let agg = format!("window:{before}:{after}");
        self.undoably(|s| {
            s.group_agg_step(&name, &agg, column, (&[], &order), &casts)?;
            s.place_col(&name, Some(column))
        })?;
        Ok(name)
    }

    /// `:addcol-rank-sheet` (VisiData addcol-rank-sheet, S-46 B4):
    /// `<sheet>_sheetrank`, the rank of each row's key values: sorted key
    /// columns first, in their sort direction, then the others ascending.
    /// After column `after`. Its name.
    pub fn addcol_rank_sheet(&mut self, after: Option<&str>) -> Result<String, String> {
        let keys = &self.view.keys;
        if keys.is_empty() {
            return Err("ranking requires one or more key columns".into());
        }
        let sorted = (self.view.sort.iter()).filter(|k| keys.contains(&k.column));
        let mut by: Vec<(String, bool)> =
            sorted.map(|k| (k.column.clone(), k.order == SortOrder::Desc)).collect();
        for k in keys {
            if !by.iter().any(|(c, _)| c == k) {
                by.push((k.clone(), false));
            }
        }
        let name = format!("{}_sheetrank", self.table_name());
        let first = keys[0].clone();
        let casts = self.view_casts();
        self.undoably(|s| {
            s.group_agg_step(&name, "rank", &first, (&[], &by), &casts)?;
            s.place_col(&name, after)
        })?;
        Ok(name)
    }

    /// The view's type casts, as a [`PlanStep::GroupAgg`] takes them.
    fn view_casts(&self) -> Vec<(String, DataType)> {
        (self.view.type_casts.iter()).map(|(c, t)| (c.clone(), t.dtype.clone())).collect()
    }

    /// `f` as one undo step; on an error, the sheet as it was. `f` adds
    /// columns that name no rows: a derived sheet keeps its plan (S-91).
    fn undoably(&mut self, f: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        self.editable()?;
        let before = self.snapshot();
        match f(self) {
            Ok(()) => {
                self.push_undo(before);
                Ok(())
            }
            Err(e) => {
                self.restore(before);
                Err(e)
            }
        }
    }

    /// Adds the [`PlanStep::GroupAgg`] column `name`: `agg` of `col` within
    /// the `by` groups, the rows in `order`. It keeps the `casts` of the
    /// columns it reads. The caller has checked `agg`.
    fn group_agg_step(
        &mut self,
        name: &str,
        agg: &str,
        col: &str,
        (by, order): (&[String], &[(String, bool)]),
        casts: &[(String, DataType)],
    ) -> Result<(), String> {
        if self.has_column(name) {
            return Err(format!("column already exists: {name}"));
        }
        let reads = |c: &str| {
            (c == col && agg != "rank")
                || by.iter().any(|b| b == c)
                || order.iter().any(|(o, _)| o == c)
        };
        let casts: Vec<(String, DataType)> =
            casts.iter().filter(|(c, _)| reads(c)).cloned().collect();
        // ponytail: a date or len cast reads differently in each export; cast
        // to int, float or str, or :derive the value first
        let plain = |dt: &DataType| crate::sheet::columns::AGG_CASTS.iter().any(|(_, t)| t == dt);
        if let Some((c, _)) = casts.iter().find(|(_, dt)| !plain(dt)) {
            return Err(format!("{agg}: {c} has a date or len type; only int, float, str"));
        }
        let step = PlanStep::GroupAgg {
            agg: agg.into(),
            col: col.into(),
            by: by.to_vec(),
            order: order.to_vec(),
            casts,
            name: name.into(),
        };
        let e = |e: PolarsError| format!("{agg}: {e}");
        self.apply_step(step).map_err(e)?;
        // a type the aggregator can't take fails here, not on the next collect
        self.plan.clone().collect_schema().map(drop).map_err(e)
    }

    /// `:join-cols` (VisiData join-cols, S-46 B3): a `Derive` of `columns`'
    /// values as text with `values` between them (null as empty), named
    /// after them joined by `names`, placed after column `after`. Its name.
    pub fn join_cols(
        &mut self,
        columns: &[&str],
        (names, values): (&str, &str),
        after: Option<&str>,
    ) -> Result<String, String> {
        let name = columns.join(names);
        let sep = format!(" || {} || ", crate::duckdb::lit(values));
        let expr = (columns.iter())
            .map(|c| format!("COALESCE(CAST({} AS VARCHAR), '')", crate::duckdb::ident(c)))
            .collect::<Vec<_>>()
            .join(&sep);
        self.derive(&name, &expr)?;
        self.place_col(&name, after)?;
        Ok(name)
    }

    /// `za` / `:addcol`: an empty text column `name`.
    pub fn add_empty_col(&mut self, name: &str) -> Result<(), String> {
        self.editable()?;
        if name.trim().is_empty() {
            return Err("addcol: a column needs a name".into());
        }
        if self.has_column(name) {
            return Err(format!("column already exists: {name}"));
        }
        self.derive(name, "CAST(NULL AS VARCHAR)")
    }

    /// `'` (VisiData `freeze-col`, S-46 A): `<column>_frozen`, a copy of
    /// `column` with its type, aggregators and format. Its name.
    // ponytail: a `Derive` copy, so an edit of `column` placed before it (no
    // earlier writer) shows in the copy; VisiData's keeps the old values.
    // Freeze the collected values (a `SetCells` patch) if that bites someone
    pub fn freeze_col(&mut self, column: &str) -> Result<String, String> {
        let name = format!("{column}_frozen");
        if self.has_column(&name) {
            return Err(format!("column already exists: {name}"));
        }
        self.derive(&name, &quoted(column))?;
        self.copy_col_attrs(column, &name);
        Ok(name)
    }

    /// `z'` (VisiData setcol-freeze, S-101): a copy as [`Self::freeze_col`]'s
    /// takes `column`'s name and place; the original becomes the hidden
    /// `<column>_unfrozen`, right after it. One undo step; returns its name.
    pub fn setcol_freeze(&mut self, column: &str) -> Result<String, String> {
        self.make_editable()?;
        let (copy, old) = (format!("{column}_frozen"), format!("{column}_unfrozen"));
        if let Some(taken) = [&copy, &old].into_iter().find(|n| self.has_column(n)) {
            return Err(format!("column already exists: {taken}"));
        }
        let before = self.snapshot();
        let step = PlanStep::Derive { name: copy.clone(), expr: quoted(column), replaces: false };
        let swap = || {
            self.apply_step(step).map_err(|e| e.to_string())?;
            self.copy_col_attrs(column, &copy);
            self.rename_col(column, &old)?;
            self.rename_col(&copy, column)?;
            for k in self.view.keys.iter_mut().filter(|k| **k == old) {
                *k = column.to_string();
            }
            self.place_col(column, Some(&old))?; // from the plan's end
            self.place_col(&old, Some(column))?;
            self.view.hidden.insert(old.clone());
            Ok(())
        };
        if let Err(e) = swap() {
            self.restore(before);
            return Err(e);
        }
        self.push_undo(before);
        Ok(old)
    }

    /// `name`, a new copy of `column`, takes its type, aggregators and format.
    fn copy_col_attrs(&mut self, column: &str, name: &str) {
        fn copy<T: Clone>(l: &mut Vec<(String, T)>, from: &str, to: &str) {
            let found: Vec<T> =
                l.iter().filter(|(c, _)| c == from).map(|(_, x)| x.clone()).collect();
            l.extend(found.into_iter().map(|x| (to.to_string(), x)));
        }
        // as wide as the original, as VisiData's copy keeps its width
        let at = self.window().and_then(|w| w.get_column_index(column));
        if let Some(&w) = at.and_then(|i| self.state.widths.get(i)) {
            self.state.width_floor.insert(name.to_string(), w);
        }
        let v = &mut self.view;
        copy(&mut v.type_casts, column, name);
        copy(&mut v.aggregators, column, name);
        copy(&mut v.fmtstrs, column, name);
        copy(&mut v.enums, column, name);
    }

    /// `gza` (S-68): `n` empty text columns named as `i`'s, one undo step.
    /// Their names, left to right.
    pub fn add_empty_cols(&mut self, n: usize) -> Result<Vec<String>, String> {
        // each column is a plan step: thousands make every query slow
        if n > MAX_NEW_COLS {
            return Err(format!("add columns: at most {MAX_NEW_COLS} at once"));
        }
        self.make_editable()?;
        if n == 0 {
            return Err("no columns to add".into());
        }
        let before = self.snapshot();
        let mut names = Vec::with_capacity(n);
        for _ in 0..n {
            let name = self.next_colname();
            let step = PlanStep::Derive {
                name: name.clone(),
                expr: "CAST(NULL AS VARCHAR)".into(),
                replaces: false,
            };
            if let Err(e) = self.apply_step(step) {
                self.restore(before);
                return Err(e.to_string());
            }
            names.push(name);
        }
        self.push_undo(before);
        Ok(names)
    }

    /// `i` / `:addcol-incr`: a new int column numbering the view's rows
    /// base, base + 1, … in view order; rows the filter hides stay null. Its name.
    pub fn add_incr_col(&mut self, base: u64) -> Result<String, String> {
        let rids = self.view_order_rids()?;
        let nums = counting(base, rids.len(), 1);
        self.add_incr_col_with(rids, nums)
    }

    /// `:addcol-incr-key` (S-41 E): [`Self::add_incr_col`], restarting at
    /// `base` wherever the key columns' values change from the row above.
    pub fn add_incr_key_col(&mut self, base: u64) -> Result<String, String> {
        let (rids, nums) = self.key_run_numbers(base)?;
        self.add_incr_col_with(rids, nums)
    }

    /// The view's row ids in order, numbered from `base` within each run of
    /// equal key values (one run without keys).
    pub fn key_run_numbers(&self, base: u64) -> Result<(Vec<u64>, Vec<i64>), String> {
        let e = |e: PolarsError| e.to_string();
        let keys = &self.view.keys;
        let mut sel = vec![col(ROW_ID)];
        sel.extend(keys.iter().map(|k| col(k.as_str()).cast(DataType::String)));
        let df = self.sorted_plan(true).select(sel).collect().map_err(e)?;
        let rids = rid_values(&df).map_err(e)?;
        let text = |i: usize| -> Vec<Option<String>> {
            (df.columns()[1..].iter())
                .map(|c| c.str().ok().and_then(|s| s.get(i)).map(String::from))
                .collect()
        };
        let mut nums = Vec::with_capacity(rids.len());
        let mut last = None;
        let mut n = base as i64;
        for i in 0..rids.len() {
            let k = text(i);
            n = if last.as_ref() == Some(&k) { n + 1 } else { base as i64 };
            nums.push(n);
            last = Some(k);
        }
        Ok((rids, nums))
    }

    /// [`Self::add_incr_col`] with the view's row ids and their numbers
    /// already worked out (S-33).
    pub fn add_incr_col_with(&mut self, rids: Vec<u64>, nums: Vec<i64>) -> Result<String, String> {
        self.make_editable()?;
        let before = self.snapshot();
        let name = self.next_colname();
        let made = self
            .apply_step(PlanStep::Derive {
                name: name.clone(),
                expr: "CAST(NULL AS BIGINT)".into(),
                replaces: false,
            })
            .map_err(|e| e.to_string())
            .and_then(|()| self.number_rows(&name, rids, &nums));
        match made {
            Ok(()) => {
                self.push_undo(before);
                Ok(name)
            }
            Err(e) => {
                self.restore(before);
                Err(e)
            }
        }
    }

    /// `gi` / `:setcol-incr`: the selected rows of `column` get base…
    /// in view order. The count.
    pub fn set_incr(&mut self, column: &str, base: u64) -> Result<usize, String> {
        let rids = self.selected_in_view_order().map_err(|e| e.to_string())?;
        self.set_incr_with(column, rids, base, 1)
    }

    /// [`Self::set_incr`] with the selected rows in view order (S-33).
    pub fn set_incr_with(
        &mut self,
        column: &str,
        rids: Vec<u64>,
        base: u64,
        step: i64,
    ) -> Result<usize, String> {
        self.make_editable()?;
        if rids.is_empty() {
            return Err("no rows selected".into());
        }
        let n = rids.len();
        let before = self.snapshot();
        let nums = counting(base, n, step);
        self.number_rows(column, rids, &nums)?;
        self.push_undo(before);
        Ok(n)
    }

    /// `f` / `:setcol-fill`: null cells of `column` take the last non-null
    /// value above them, in view order; only selected rows change, or every
    /// row with no selection. The count filled (no step when 0).
    pub fn fill_down(&mut self, column: &str) -> Result<usize, String> {
        let (ids, filled) = self.fill_scan(column)?;
        self.fill_apply(column, ids, filled)
    }

    /// [`Self::fill_down`]'s read (S-33): the rows to fill and their values.
    pub fn fill_scan(&self, column: &str) -> Result<(Vec<u64>, Series), String> {
        let df = self
            .sorted_plan(true)
            .select([col(ROW_ID), col(column)])
            .collect()
            .map_err(|e| e.to_string())?;
        let rids = rid_values(&df).map_err(|e| e.to_string())?;
        let vals = df.column(column).map_err(|e| e.to_string())?.as_materialized_series().clone();
        let sel = &self.view.selected;
        let (mut ids, mut from) = (Vec::new(), Vec::new());
        let mut last = None;
        for (i, rid) in rids.iter().enumerate() {
            if vals.get(i).is_ok_and(|v| !v.is_null()) {
                last = Some(i as IdxSize);
            } else if let Some(l) = last
                && (sel.is_empty() || sel.contains(rid))
            {
                ids.push(*rid);
                from.push(l);
            }
        }
        let idx = IdxCa::from_vec("i".into(), from);
        let filled = vals.take(&idx).map_err(|e| e.to_string())?;
        Ok((ids, filled))
    }

    /// [`Self::fill_down`]'s write: `filled` into rows `ids`. The count.
    pub fn fill_apply(
        &mut self,
        column: &str,
        ids: Vec<u64>,
        filled: Series,
    ) -> Result<usize, String> {
        self.make_editable()?;
        let n = ids.len();
        if n == 0 {
            return Ok(0);
        }
        let before = self.snapshot();
        self.set_cells(column, ids, filled)?;
        self.push_undo(before);
        Ok(n)
    }

    /// `:addcol-split` (S-101): a list column `<column>_re` of the column's
    /// text split at `pattern`, at most `max` times (0: no limit).
    pub fn split(&mut self, column: &str, pattern: &str, max: usize) -> Result<String, String> {
        self.editable()?;
        crate::sheet::step::check_split(pattern)?;
        self.add_text_step(column, |name| PlanStep::Split {
            column: column.into(),
            pattern: pattern.into(),
            max,
            name,
        })
    }

    /// Add `step`'s column `<column>_re`; returns its name.
    fn add_text_step(
        &mut self,
        column: &str,
        step: impl FnOnce(String) -> PlanStep,
    ) -> Result<String, String> {
        let name = format!("{column}_re");
        if self.has_column(&name) {
            return Err(format!("column already exists: {name}"));
        }
        let step = step(name.clone());
        let mut plan = step.apply(self.plan.clone()).map_err(|e| e.to_string())?;
        plan.collect_schema().map_err(|e| e.to_string())?;
        self.checkpoint();
        self.apply_step(step).map_err(|e| e.to_string())?;
        Ok(name)
    }

    /// `;` / `:capture`: a struct column `<column>_re` of `pattern`'s
    /// groups (`(` expands it). Its name.
    pub fn capture(&mut self, column: &str, pattern: &str) -> Result<String, String> {
        self.editable()?;
        capture_fields(pattern).map_err(|e| e.to_string())?;
        self.add_text_step(column, |name| PlanStep::Capture {
            column: column.into(),
            pattern: pattern.into(),
            name,
        })
    }

    /// A copy of `parent`'s rows (`"`, `g"`, `g'`, dedupe, freq dive) keeps
    /// its column attributes: keys, types, aggregators, `:color` and `:scale`
    /// rules, column order (S-34), widths (S-38 B), for the columns it still
    /// has (S-31 C).
    pub(super) fn inherit_attrs(mut self, parent: &Sheet) -> Self {
        let shown = parent.window().map(|df| df.get_column_names_owned());
        let measured = shown.iter().flatten().zip(&parent.state.widths);
        let mut floor = parent.state.width_floor.clone();
        for (c, w) in measured {
            let f = floor.entry(c.to_string()).or_default();
            *f = (*f).max(*w);
        }
        self.state.width_floor = floor;
        self.view.width_set = parent.view.width_set.clone();
        self.view.row_height = parent.view.row_height;
        let have: std::collections::HashSet<String> = self
            .plan
            .collect_schema()
            .map(|s| s.iter_names().map(|n| n.to_string()).collect())
            .unwrap_or_default();
        let has = |c: &String| have.contains(c);
        let reads_kept = |pred: &str| {
            crate::sqlexpr::parse(pred)
                .is_ok_and(|e| e.meta().root_names().iter().all(|n| has(&n.to_string())))
        };
        let p = &parent.view;
        let v = &mut self.view;
        v.keys = p.keys.iter().filter(|c| has(c)).cloned().collect();
        v.type_casts = p.type_casts.iter().filter(|(c, _)| has(c)).cloned().collect();
        v.aggregators = p.aggregators.iter().filter(|(c, _)| has(c)).cloned().collect();
        v.precision = p.precision.iter().filter(|(c, _)| has(c)).cloned().collect();
        v.fmtstrs = p.fmtstrs.iter().filter(|(c, _)| has(c)).cloned().collect();
        v.enums = p.enums.iter().filter(|(c, _)| has(c)).cloned().collect();
        v.order = p.order.iter().filter(|c| has(c)).cloned().collect();
        v.scales = p.scales.iter().filter(|r| has(&r.column)).cloned().collect();
        v.formats = p
            .formats
            .iter()
            .filter(|f| f.column.as_ref().is_none_or(has) && reads_kept(&f.pred))
            .cloned()
            .collect();
        self
    }

    /// `:setcol-format-enum` (S-101): `column`'s values show as the texts of
    /// `map` (`value=text …`), in place of its other formats; an empty `map`
    /// clears it.
    pub fn set_enum(&mut self, column: &str, map: &str) -> Result<String, String> {
        if let Some(bad) = map.split_whitespace().find(|kv| !kv.contains('=')) {
            return Err(format!("setcol-format-enum: {bad:?} isn't value=text"));
        }
        let v = &mut self.view;
        v.enums.retain(|(c, _)| c != column);
        self.state.widths_key = None;
        if map.trim().is_empty() {
            return Ok(format!("{column}: default format"));
        }
        v.fmtstrs.retain(|(c, _)| c != column);
        v.precision.retain(|(c, _)| c != column);
        v.enums.push((column.to_string(), map.trim().to_string()));
        Ok(format!("{column}: {}", map.trim()))
    }

    /// `fmtstr` (columns sheet, `:fmtstr`; S-35 C2): `%.Nf` / `{:.Nf}` sets a
    /// float column's decimals, a strftime format a date or datetime
    /// column's text; empty clears either. The toast.
    pub fn set_fmtstr(&mut self, column: &str, fmt: &str) -> Result<String, String> {
        let dtype = self.view_dtype(column).ok_or_else(|| format!("no column {column}"))?;
        let fmt = fmt.trim();
        let dated = matches!(dtype, DataType::Date | DataType::Datetime(..));
        let number = dtype.is_primitive_numeric();
        if fmt.is_empty() || dated || number {
            self.view.fmtstrs.retain(|(c, _)| c != column);
            self.view.enums.retain(|(c, _)| c != column);
            self.state.widths_key = None;
        }
        if fmt.is_empty() {
            if dtype.is_float() {
                self.set_precision(column, None, 0, 2)?;
            }
            return Ok(format!("{column}: default format"));
        }
        if number {
            if let Some(d) = crate::plugins::float_fmt_digits(fmt).filter(|_| dtype.is_float()) {
                self.set_precision(column, Some(d), 0, 2)?;
                return Ok(format!("{column}: {d} decimals"));
            }
            let f = crate::numfmt::NumFmt::parse(fmt)?;
            if dtype.is_float() && !f.fits_float() {
                return Err(format!("fmtstr: {fmt:?} is for integers ({column} is float)"));
            }
            self.view.precision.retain(|(c, _)| c != column);
            self.view.fmtstrs.push((column.to_string(), fmt.to_string()));
            return Ok(format!("{column}: {fmt}"));
        }
        if !dated {
            return Err(format!(
                "fmtstr: {column} is {} (number, date or datetime columns only)",
                crate::widget::dtype_badge(&dtype)
            ));
        }
        // a format chrono can't write fails on any value: try one
        let probe = Series::new("".into(), [0i64]).cast(&dtype).map_err(|e| e.to_string())?;
        let ok = match &dtype {
            DataType::Date => probe.date().map(|d| d.strftime(fmt).is_ok()),
            _ => probe.datetime().map(|d| d.strftime(fmt).is_ok()),
        };
        if !ok.unwrap_or(false) {
            return Err(format!("fmtstr: {fmt:?} isn't a strftime format"));
        }
        self.view.fmtstrs.push((column.to_string(), fmt.to_string()));
        Ok(format!("{column}: {fmt}"))
    }

    /// `Alt++` / `Alt+-` on a date or datetime column (VisiData's
    /// `setcol_precision`): the next or previous of [`DATE_FMTS`], wrapping;
    /// from `%Y-%m-%d` when the column has none of them. A date has no time,
    /// so it cycles the first three only. The toast.
    pub fn cycle_date_fmt(&mut self, column: &str, delta: i8) -> Result<String, String> {
        let fmts = match self.view_dtype(column) {
            Some(DataType::Date) => &DATE_FMTS[..3],
            _ => &DATE_FMTS[..],
        };
        let at = (self.view.fmtstrs.iter().rev())
            .find(|(c, _)| c == column)
            .and_then(|(_, f)| fmts.iter().position(|d| d == f))
            .unwrap_or(2);
        let n = fmts.len() as i64;
        let next = fmts[(at as i64 + i64::from(delta)).rem_euclid(n) as usize];
        self.set_fmtstr(column, next)
    }

    /// A number format the user set on `column` (K3): its rich `fmtstr`, else
    /// its precision as `%.Nf`. `disp_float_fmt` isn't one.
    pub fn num_fmt(&self, column: &str) -> Option<crate::numfmt::NumFmt> {
        crate::sheet::num_fmt_of(&self.view, column)
            .filter(|_| self.view_dtype(column).is_some_and(|d| d.is_primitive_numeric()))
    }

    /// `Alt++` / `Alt+-` (`delta` ±1) and `:precision` (`set`): the decimals
    /// float `column` shows, from `start` when it has none (S-32). `set`
    /// `None` with `delta` 0 clears it. The decimals, or `None` when cleared.
    pub fn set_precision(
        &mut self,
        column: &str,
        set: Option<u8>,
        delta: i8,
        start: u8,
    ) -> Result<Option<u8>, String> {
        let dtype = self.view_dtype(column).ok_or_else(|| format!("no column {column}"))?;
        if self.view.enums.iter().any(|(c, _)| c == column) {
            return Err(format!(
                "precision: {column} shows :setcol-format-enum texts; clear it first"
            ));
        }
        // a rich number format: change its decimals (K2)
        let rich = (self.view.fmtstrs.iter().rposition(|(c, _)| c == column))
            .filter(|_| dtype.is_primitive_numeric())
            .and_then(|i| Some((i, crate::numfmt::NumFmt::parse(&self.view.fmtstrs[i].1).ok()?)));
        if let Some((i, f)) = rich {
            let cur =
                f.digits().ok_or_else(|| format!("precision: {} has no decimals", f.text()))?;
            let new = match (set, delta) {
                (Some(d), _) => d,
                (None, 0) => {
                    self.view.fmtstrs.remove(i);
                    self.state.widths_key = None;
                    return Ok(None);
                }
                (None, d) => cur.saturating_add_signed(d),
            };
            let f = f.with_digits(new);
            self.view.fmtstrs[i].1 = f.text();
            self.state.widths_key = None;
            return Ok(f.digits());
        }
        if !matches!(dtype, DataType::Float32 | DataType::Float64) {
            return Err(format!(
                "precision: {column} is {} (float columns only)",
                crate::widget::dtype_badge(&dtype)
            ));
        }
        let v = &mut self.view;
        let old = v.precision.iter().position(|(c, _)| c == column);
        let cur = old.map_or(start, |i| v.precision[i].1);
        let new = match (set, delta) {
            (Some(d), _) => Some(d.min(15)),
            (None, 0) => None,
            (None, d) => Some(cur.saturating_add_signed(d).min(15)),
        };
        if let Some(i) = old {
            v.precision.remove(i);
        }
        if let Some(d) = new {
            v.precision.push((column.to_string(), d));
        }
        self.state.widths_key = None;
        Ok(new)
    }

    /// Row ids of the filtered, sorted view, in order.
    pub fn view_order_rids(&self) -> Result<Vec<u64>, String> {
        let df = self.sorted_plan(true).select([col(ROW_ID)]).collect();
        rid_values(&df.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    /// The view's rows in view order, `columns` as text (null is empty). A
    /// derived sheet's rows are copied first, as an edit does, so the ids
    /// fit [`Self::add_text_col_with`]. Reads the whole view: run it in a
    /// job, on a clone.
    pub fn rows_as_text(&mut self, columns: &[String]) -> Result<RowTexts, String> {
        let text = |e: PolarsError| e.to_string();
        let copy = self.copy_plan().map(|p| p.collect()).transpose().map_err(text)?;
        if let Some(df) = &copy {
            self.set_copy(df.clone());
        }
        self.make_editable()?;
        let exprs: Vec<Expr> = std::iter::once(col(ROW_ID))
            .chain(columns.iter().map(|c| super::text_expr(col(c.as_str()))))
            .collect();
        let df = self.sorted_plan(true).select(exprs).collect().map_err(text)?;
        let rids = rid_values(&df).map_err(text)?;
        let mut texts = vec![Vec::with_capacity(columns.len()); rids.len()];
        for c in columns {
            let cells = super::column_texts(df.column(c).map_err(text)?).map_err(text)?;
            for (row, cell) in texts.iter_mut().zip(cells) {
                row.push(cell.unwrap_or_default());
            }
        }
        Ok(RowTexts { rids, texts, copy })
    }

    /// A new text column after `after`, `texts[i]` in row `rids[i]`, null
    /// elsewhere; one undo step. Its name: `name`, numbered if taken.
    pub fn add_text_col_with(
        &mut self,
        name: &str,
        after: Option<&str>,
        rids: Vec<u64>,
        texts: Vec<Option<String>>,
    ) -> Result<String, String> {
        self.make_editable()?;
        let name = std::iter::once(name.to_string())
            .chain((2..).map(|n| format!("{name}_{n}")))
            .find(|n| !self.has_column(n))
            .unwrap_or_default();
        let before = self.snapshot();
        let made = self
            .apply_step(PlanStep::Derive {
                name: name.clone(),
                expr: "CAST(NULL AS VARCHAR)".into(),
                replaces: false,
            })
            .map_err(|e| e.to_string())
            .and_then(|()| self.set_cells(&name, rids, Series::new("v".into(), texts)))
            .and_then(|()| self.place_col(&name, after));
        match made {
            Ok(()) => {
                self.push_undo(before);
                Ok(name)
            }
            Err(e) => {
                self.restore(before);
                Err(e)
            }
        }
    }

    /// `rids[i]` of `column` := `nums[i]`, as the column's type.
    fn number_rows(&mut self, column: &str, rids: Vec<u64>, nums: &[i64]) -> Result<(), String> {
        let texts: Vec<Option<String>> = nums.iter().map(|i| Some(i.to_string())).collect();
        let vals = self.edit_values(column, &texts)?;
        self.set_cells(column, rids, vals)
    }

    /// One `SetCells` step: `vals[i]` into row `rids[i]` of `column`.
    fn set_cells(&mut self, column: &str, rids: Vec<u64>, vals: Series) -> Result<(), String> {
        let patch = DataFrame::new_infer_height(vec![
            Column::new(ROW_ID.into(), rids),
            vals.with_name("__vdrs_v".into()).into_column(),
        ])
        .map_err(|e| e.to_string())?;
        let step = PlanStep::SetCells { column: column.to_string(), patch: Arc::new(patch) };
        self.insert_edit(column, step).map_err(|e| e.to_string())
    }
}

/// `n` values from `base` up by one, each times `step` (VisiData `numrange`).
pub fn counting(base: u64, n: usize, step: i64) -> Vec<i64> {
    (0..n as i64).map(|i| (base as i64 + i).saturating_mul(step)).collect()
}
