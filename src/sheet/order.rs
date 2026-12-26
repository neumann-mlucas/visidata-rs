//! Column order and names: `H`/`L`, `:order`, new columns, renames.

use super::*;

/// The names of the columns of `lf`, in order.
pub(crate) fn column_names(lf: &mut LazyFrame) -> PolarsResult<Vec<String>> {
    Ok(lf.collect_schema()?.iter_names().map(|n| n.to_string()).collect())
}

impl Sheet {
    /// `H` `L` `gH` `gL` (S-34): move `column` `by` places among the shown
    /// columns of its section (keys, or the rest), clamped at the ends. Its
    /// new index among the shown columns; `None`: it didn't move.
    pub fn slide_col(&mut self, column: &str, by: i64) -> Result<Option<usize>, String> {
        let names = self.plan_names()?;
        let rest = self.non_keys_in_order(&names);
        let v = &mut self.view;
        let known: HashSet<&String> = names.iter().collect();
        let shown = |c: &String| !v.hidden.contains(c) && known.contains(c);
        let keys: Vec<String> = v.keys.iter().filter(|c| shown(c)).cloned().collect();
        let is_key = keys.iter().any(|k| k == column);
        // the section in display order, hidden columns kept in place
        let mut all: Vec<String> = if is_key { v.keys.clone() } else { rest };
        let vis: Vec<String> = all.iter().filter(|c| shown(c)).cloned().collect();
        let Some(from) = vis.iter().position(|c| c == column) else {
            return Err(format!("no column: {column}"));
        };
        let to = (from as i64).saturating_add(by).clamp(0, vis.len() as i64 - 1) as usize;
        if to == from {
            return Ok(None);
        }
        let target = vis[to].clone();
        all.retain(|c| c != column);
        let at = all.iter().position(|c| *c == target).unwrap_or(0) + usize::from(to > from);
        all.insert(at, column.to_string());
        let base = if is_key {
            v.keys = all;
            0
        } else {
            v.order = all;
            keys.len()
        };
        self.state.widths_key = None;
        Ok(Some(base + to))
    }

    /// `A` (VisiData `open-new`): an empty in-memory sheet with text column `A`.
    pub fn open_new(id: SheetId) -> Sheet {
        let schema = Schema::from_iter([Field::new("A".into(), DataType::String)]);
        let df = DataFrame::empty_with_schema(&schema);
        let src = crate::reader::LoadedSource::from_df(
            crate::reader::SourceKind::Csv,
            "unnamed".into(),
            None,
            df,
        );
        let mut s = Sheet::from_source(id, src);
        s.view.colname_ctr = 1; // its `A`
        s
    }

    /// The plan's column names (before the view's casts and projection).
    pub(crate) fn plan_names(&self) -> Result<Vec<String>, String> {
        column_names(&mut self.sorted_plan(false)).map_err(|e| e.to_string())
    }

    /// Every non-key column in display order, hidden ones in place.
    pub fn display_order(&self) -> Vec<String> {
        self.plan_names().map(|n| self.non_keys_in_order(&n)).unwrap_or_default()
    }

    /// The non-key columns of `names` in display order, hidden ones in place.
    pub(super) fn non_keys_in_order(&self, names: &[String]) -> Vec<String> {
        let v = &self.view;
        let known: HashSet<&String> = names.iter().collect();
        let keys: HashSet<&String> = v.keys.iter().collect();
        let mut seen: HashSet<&String> = HashSet::new();
        v.order
            .iter()
            .chain(names)
            .filter(|c| known.contains(c) && !keys.contains(c) && seen.insert(c))
            .cloned()
            .collect()
    }

    /// New column `name` goes right after `after` (VisiData
    /// `addColumnAtCursor`); first of the non-key columns when `after` is a
    /// key column or none.
    pub fn place_col(&mut self, name: &str, after: Option<&str>) -> Result<(), String> {
        self.place_cols(&[name.to_string()], after)
    }

    /// [`Self::place_col`] for several new columns, kept in this order.
    pub fn place_cols(&mut self, new: &[String], after: Option<&str>) -> Result<(), String> {
        let names = self.plan_names()?;
        let mut all = self.non_keys_in_order(&names);
        all.retain(|c| !new.contains(c));
        let at = match after.filter(|a| !self.view.keys.iter().any(|k| k == a)) {
            Some(a) => all.iter().position(|c| c == a).map_or(all.len(), |i| i + 1),
            None => 0,
        };
        all.splice(at..at, new.iter().cloned());
        // name only the shortest prefix after which the rest is plan order
        // (`all` is a permutation of plan names: walk back while plan order holds)
        let at_plan: HashMap<&String, usize> =
            names.iter().enumerate().map(|(i, c)| (c, i)).collect();
        let mut keep = all.len();
        let mut next = usize::MAX;
        while let Some(&i) = keep.checked_sub(1).and_then(|k| at_plan.get(&all[k]))
            && i < next
        {
            (keep, next) = (keep - 1, i);
        }
        all.truncate(keep);
        self.view.order = all;
        self.state.widths_key = None;
        Ok(())
    }

    /// VisiData's name for an unnamed new column: the sheet's next letter
    /// (`A`, `B`, … `Z`, `AA`), skipping names already taken (Polars columns
    /// can't share one).
    pub fn next_colname(&mut self) -> String {
        loop {
            self.view.colname_ctr += 1;
            let name = colname_letters(self.view.colname_ctr);
            if !self.has_column(&name) {
                return name;
            }
        }
    }

    /// `z^` `g^` `gz^` (S-43 A): `(column, new name)` for each of `columns`
    /// named after its cells in rows `rids` (joined by a space; VisiData joins
    /// with a newline). Without `overwrite` only unnamed columns: empty or
    /// `column_<n>` (`header 0`). Empty text leaves a name alone. Scans the
    /// view: run it in a job.
    pub fn names_from_rows(
        &self,
        rids: &[u64],
        columns: &[String],
        overwrite: bool,
    ) -> Result<Vec<(String, String)>, String> {
        let unnamed = |n: &str| {
            n.is_empty()
                || n.strip_prefix("column_")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        };
        let targets: Vec<&String> = columns.iter().filter(|c| overwrite || unnamed(c)).collect();
        if targets.is_empty() {
            return Ok(Vec::new());
        }
        let df = self
            .view_plan_rid(true)
            .filter(rid_in(rids))
            .select(
                targets.iter().map(|c| col(c.as_str()).cast(DataType::String)).collect::<Vec<_>>(),
            )
            .collect()
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for (c, values) in targets.iter().zip(df.columns()) {
            let text: Vec<&str> =
                values.str().map_err(|e| e.to_string())?.iter().flatten().collect();
            let name = text.join(" ").trim().to_string();
            if !name.is_empty() && name != **c {
                out.push(((*c).clone(), name));
            }
        }
        Ok(out)
    }

    /// Rename the columns `from` to `to`, pair by pair, for a join on them.
    /// Another column that has one of the new names moves aside to `<name>_1`.
    /// Returns the `(old, new)` name of each renamed column.
    pub fn rename_keys(
        &mut self,
        from: &[String],
        to: &[String],
    ) -> Result<Vec<(String, String)>, String> {
        let pairs: Vec<_> = from.iter().zip(to).filter(|(a, b)| a != b).collect();
        // through names no column has, so that `a b` can become `b a`
        let aside = |i: usize| format!("__vdrs_key_{i}");
        for (i, (old, _)) in pairs.iter().enumerate() {
            self.rename_col(old, &aside(i))?;
        }
        let mut moved = Vec::new();
        for (i, (_, new)) in pairs.iter().enumerate() {
            if self.has_column(new) {
                let free = (1..).map(|n| format!("{new}_{n}")).find(|n| !self.has_column(n));
                let free = free.unwrap_or_default();
                self.rename_col(new, &free)?;
                moved.push((new.to_string(), free));
            }
            self.rename_col(&aside(i), new)?;
        }
        moved.extend(pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        Ok(moved)
    }

    /// `^` / `:rename`: a `Rename` step, and the view follows the column
    /// (hidden, keys, casts, filter, sort). Unchanged on error; undo is the caller's.
    pub fn rename_col(&mut self, old: &str, new: &str) -> Result<(), String> {
        if new == ROW_ID {
            return Err(format!("{ROW_ID} is reserved"));
        }
        if new != old && self.has_column(new) && !self.view.hidden.contains(new) {
            return Err(format!("column already exists: {new}"));
        }
        let reads = |p: &str| super::columns::reads(p, old);
        if new != old && self.view.filter_expr.as_deref().is_some_and(reads) {
            return Err(format!(":filter-expr reads {old}; clear it (:unfilter) first"));
        }
        if new != old && self.view.validations.iter().any(|v| reads(&v.pred)) {
            return Err(format!("a :validate rule reads {old}; clear it (:validate {old}) first"));
        }
        if new != old && self.view.formats.iter().any(|f| reads(&f.pred)) {
            return Err(format!("a :color rule reads {old}; clear it (:nocolor) first"));
        }
        if new != old && self.has_column(new) {
            // a hidden column moves aside to `<new>_1` (VisiData holds both names)
            let free = (1..)
                .map(|i| format!("{new}_{i}"))
                .find(|n| !self.has_column(n))
                .unwrap_or_default();
            self.rename_col(new, &free)?;
        }
        let step = PlanStep::Rename { old: old.to_string(), new: new.to_string() };
        self.apply_step(step).map_err(|e| format!("rename: {e}"))?;
        let v = &mut self.view;
        if v.hidden.remove(old) {
            v.hidden.insert(new.to_string());
        }
        let names = v
            .keys
            .iter_mut()
            .chain(v.type_casts.iter_mut().map(|(c, _)| c))
            .chain(v.aggregators.iter_mut().map(|(c, _)| c))
            .chain(v.precision.iter_mut().map(|(c, _)| c))
            .chain(v.fmtstrs.iter_mut().map(|(c, _)| c))
            .chain(v.enums.iter_mut().map(|(c, _)| c))
            .chain(v.order.iter_mut());
        let names = names
            .chain(v.filter.as_mut().map(|f| &mut f.column))
            .chain(v.sort.iter_mut().map(|k| &mut k.column))
            .chain(v.formats.iter_mut().filter_map(|f| f.column.as_mut()))
            .chain(v.scales.iter_mut().map(|f| &mut f.column))
            .chain(v.validations.iter_mut().map(|f| &mut f.column));
        for c in names.filter(|c| *c == old) {
            *c = new.to_string();
        }
        for f in v.formats.iter_mut().filter(|f| f.style_column() == Some(old)) {
            f.style = format!("@{new}");
        }
        Ok(())
    }
}
