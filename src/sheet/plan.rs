//! The view as a Polars query: casts, filters, sort, projection, counts.

use super::*;

impl Sheet {
    /// `view_plan`, optionally carrying each row's [`ROW_ID`] (first when the
    /// view projects nothing, last when it does; callers find it by name).
    pub(super) fn view_plan_rid(&self, with_rid: bool) -> LazyFrame {
        self.view_plan_fmt(with_rid, false, &[])
    }

    /// `view_plan` that keeps `keep` even when hidden: a derived sheet reads
    /// the columns it names (freq column, keys), as VisiData, where hiding
    /// only changes what is shown.
    pub(crate) fn view_plan_keeping(&self, with_rid: bool, keep: &[String]) -> LazyFrame {
        self.view_plan_fmt(with_rid, false, keep)
    }

    /// `fmt`: plus a boolean column per `:color` rule, and `err_col(c)` per
    /// cast column `c` (the window only).
    pub(super) fn view_plan_fmt(&self, with_rid: bool, fmt: bool, keep: &[String]) -> LazyFrame {
        self.view_plan_from(self.sorted_plan_with(with_rid, fmt), with_rid, fmt, keep)
    }

    /// `view_plan_fmt` on `lf`, the view's rows (sorted or not).
    pub(super) fn view_plan_from(
        &self,
        mut lf: LazyFrame,
        with_rid: bool,
        fmt: bool,
        keep: &[String],
    ) -> LazyFrame {
        // the projection below keeps them: they're in the schema, not hidden
        if fmt {
            let base = lf.clone();
            let rules = self.view.formats.iter();
            // a rule gone bad (its column dropped) paints nothing
            let rules = rules.map(|r| {
                let holds = self.predicate_expr(&base, &r.pred).unwrap_or(lit(false));
                match r.style_column() {
                    // the cell's text where the rule holds, as the row's style
                    Some(c) => when(holds)
                        .then(col(c).cast(DataType::String).fill_null(lit("")))
                        .otherwise(lit("")),
                    None => holds,
                }
            });
            for (i, e) in rules.chain(self.validation_marks(&base)).enumerate() {
                lf = lf.with_column(e.alias(format!("{FMT_PREFIX}{i}")));
            }
        }
        // Visible-column projection: keys first (in key-col order), then
        // `order` (S-34), then schema order for the rest; drop hidden.
        // Skipped when nothing to project.
        let hidden = |c: &String| self.view.hidden.contains(c) && !keep.contains(c);
        if (!self.view.hidden.is_empty()
            || !self.view.keys.is_empty()
            || !self.view.order.is_empty())
            && let Ok(schema) = lf.clone().collect_schema()
        {
            let mut all: Vec<String> = schema.iter_names().map(|n| n.to_string()).collect();
            all.retain(|n| n != ROW_ID);
            let mut order: Vec<String> = Vec::with_capacity(all.len());
            for k in self.view.keys.iter().chain(&self.view.order) {
                if all.iter().any(|n| n == k) && !hidden(k) && !order.contains(k) {
                    order.push(k.clone());
                }
            }
            for n in &all {
                if !order.contains(n) && !hidden(n) {
                    order.push(n.clone());
                }
            }
            if order != all {
                if with_rid {
                    order.push(ROW_ID.to_string());
                }
                lf = lf.select(order.into_iter().map(|s| col(s.as_str())).collect::<Vec<_>>());
            }
        }
        lf
    }

    /// `view_plan` before the visible-column projection: the view's rows in
    /// view order, hidden columns included (expression predicates may name them).
    pub(super) fn sorted_plan(&self, with_rid: bool) -> LazyFrame {
        self.sorted_plan_with(with_rid, false)
    }

    /// `errs`: each cast column `c` also gets a boolean `err_col(c)`, true where
    /// the cast failed (a value before it, null after). For describe's `errors`.
    pub(crate) fn sorted_plan_with(&self, with_rid: bool, errs: bool) -> LazyFrame {
        let mut lf = self.filtered_plan_with(with_rid, errs);
        if !self.view.sort.is_empty() {
            let by: Vec<&str> = self.view.sort.iter().map(|k| k.column.as_str()).collect();
            let desc: Vec<bool> =
                self.view.sort.iter().map(|k| k.order == SortOrder::Desc).collect();
            // VisiData: a null is the smallest value, so it leads an
            // ascending sort and trails a descending one
            let opts = SortMultipleOptions::default()
                .with_order_descending_multi(desc.clone())
                .with_nulls_last_multi(desc)
                .with_maintain_order(true);
            lf = lf.sort(by, opts);
        }
        lf
    }

    /// Base plan + type_casts + filter: decides which rows exist, not their order.
    /// `with_rid` numbers base rows first, so ids survive filter and sort.
    pub(super) fn filtered_plan(&self, with_rid: bool) -> LazyFrame {
        self.filtered_plan_with(with_rid, false)
    }

    pub(super) fn filtered_plan_with(&self, with_rid: bool, errs: bool) -> LazyFrame {
        let mut lf = self.plan.clone();
        let deleted = self.deleted_rids();
        let any_deleted = !deleted.is_empty();
        // Source sheets carry their ids; derived ones number their rows here.
        let carried = self.has_rids();
        if !carried && (with_rid || any_deleted) {
            lf = lf.with_row_index(ROW_ID, None);
        }
        if any_deleted {
            lf = lf.filter(rid_in(&deleted).not());
        }
        if !with_rid && (carried || any_deleted) {
            lf = lf.drop(cols([ROW_ID]));
        }
        // Type casts first so downstream filter/sort see the typed values.
        if !self.view.type_casts.is_empty() {
            let base = self.plan.clone().collect_schema().ok();
            let exprs: Vec<Expr> = self
                .view
                .type_casts
                .iter()
                .map(|(name, t)| {
                    let base = base.as_ref().and_then(|s| s.get(name));
                    cast_expr(name, &t.dtype, base, t.parse.as_ref())
                })
                .collect();
            let names = || self.view.type_casts.iter().map(|(n, _)| n.as_str());
            if errs {
                lf = lf.with_columns(
                    names().map(|n| col(n).is_not_null().alias(err_col(n))).collect::<Vec<_>>(),
                );
            }
            lf = lf.with_columns(exprs);
            if errs {
                lf = lf.with_columns(
                    names()
                        .map(|n| col(err_col(n)).and(col(n).is_null()).alias(err_col(n)))
                        .collect::<Vec<_>>(),
                );
            }
        }
        if let Some(f) = &self.view.filter {
            // Cast so numeric/date columns filter on their display text. Strict:
            // a bad regex errors loudly instead of filtering every row out.
            lf =
                lf.filter(text_expr(col(f.column.as_str())).str().contains(lit(f.pattern()), true));
        }
        // Checked by `set_filter_expr`; an expression that stopped parsing
        // can't happen (rename refuses to orphan it).
        if let Some(e) =
            self.view.filter_expr.as_deref().and_then(|p| crate::sqlexpr::parse(p).ok())
        {
            lf = lf.filter(e.fill_null(false));
        }
        lf
    }

    /// The `:filter-expr` still evaluates on the current plan and casts. A
    /// derive or cast that changes a column it reads can break it.
    pub(crate) fn filter_expr_holds(&self) -> Result<(), String> {
        match self.view.filter_expr.as_deref() {
            Some(p) => self
                .check_predicate(p)
                .map_err(|e| format!(":filter-expr {p} fails ({e}); clear it (:unfilter) first")),
            None => Ok(()),
        }
    }

    /// `:filter-expr <pred>`: replace the predicate filter; `None` clears it.
    pub fn set_filter_expr(&mut self, pred: Option<&str>) -> Result<(), String> {
        if let Some(p) = pred {
            self.check_predicate(p)?;
        }
        self.view.filter_expr = pred.map(String::from);
        self.invalidate(Reason::Rows);
        Ok(())
    }

    /// One-row `len` query over `filtered_plan`. Sort/projection don't change
    /// the row count, so they're skipped to keep the count cheap.
    pub fn count_plan(&self) -> LazyFrame {
        let v = &self.view;
        match &self.state.count_shortcut {
            Some(c)
                if self.state.steps.is_empty() && v.filter.is_none() && v.filter_expr.is_none() =>
            {
                c.clone()
            }
            _ => self.filtered_plan(false).select([len()]),
        }
    }

    /// Identifies the row count `count_plan` yields; when it changes, recount.
    /// Plan replacements (tail refresh, currency cast) reset `view.count_key` instead.
    pub fn count_key(&self) -> String {
        format!("{}|{}", self.state.count_gen, self.view_key())
    }

    /// What the view filters and casts by: the same rows and columns while
    /// it holds, edits or not (column widths only widen).
    pub fn view_key(&self) -> String {
        format!("{:?}|{:?}|{:?}", self.view.filter, self.view.filter_expr, self.view.type_casts)
    }
}
