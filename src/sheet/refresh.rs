//! `:refresh` / `:link` (S-30 A): rebuild a derived sheet from its parent's
//! current view by replaying its [`Derivation`].

use super::*;

/// A refreshed sheet; `snapshot`: its parent was closed, so it was rebuilt
/// from the copy taken when it was made.
pub struct Refreshed {
    pub sheets: Vec<Sheet>,
    pub snapshot: bool,
}

impl Sheet {
    /// The sheet's view as text: what `:link` compares to see a change.
    /// The plan's text has no rows, so the key adds which rows were loaded
    /// ([`SheetState::source_id`]), and for a derived sheet the keys of its
    /// sources. Polars prints only the ends of a long list of row ids or of a
    /// lookup table, and no added row, so what a step holds counts by its
    /// address ([`PlanStep::held`]) and a live lookup by its stamp. Keys in
    /// the key are hashed, else a chain would nest them.
    pub fn plan_key(&self) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut key = self.view_plan().describe_plan().unwrap_or_default();
        let mut push = |part: &str| {
            let mut h = DefaultHasher::new();
            part.hash(&mut h);
            key.push_str(&format!("#{:016x}", h.finish()));
        };
        push(&self.state.source_id.to_string());
        for source in self.state.lineage.iter().flat_map(|l| l.sources()) {
            push(&source.plan_key());
        }
        for step in &self.state.steps {
            if let PlanStep::Lookup { link: Some(l), .. } = step {
                push(&l.stamp);
            } else if let Some(at) = step.held() {
                push(&at.to_string());
            }
        }
        key
    }

    /// A sheet this was made from is not as it was then: its view or its rows
    /// differ, or it is linked and a source of its own changed. An unlinked
    /// one keeps its rows, so what is above it doesn't count.
    pub fn parent_changed(&self, stack: &[Sheet]) -> bool {
        self.state.lineage.iter().flat_map(|l| l.sources()).any(|then| {
            // a join of several sheets: see `refresh`
            if then.id == self.id {
                return then.parent_changed(stack);
            }
            stack.iter().find(|p| p.id == then.id).is_some_and(|now| {
                now.plan_key() != then.plan_key() || now.state.linked && now.parent_changed(stack)
            })
        })
    }

    /// `how` replayed on `parent`; `live` maps a lineage snapshot (join's right
    /// side, `:sql`'s other sheets) to the sheet as it is now.
    fn rederive(&self, parent: &Sheet, live: &dyn Fn(&Sheet) -> Sheet) -> Result<Sheet, String> {
        let Some(l) = &self.state.lineage else {
            return Err("not a derived sheet".into());
        };
        let id = self.id;
        let mut fresh = match &l.how {
            Derivation::Copy => Sheet::copy_from(parent, id),
            Derivation::Freq { columns, bins } => {
                Sheet::freq_binned(parent, id, columns, bins.clone())
            }
            Derivation::Rids(rids) | Derivation::Dedupe(rids) => {
                let how = match &l.how {
                    Derivation::Dedupe(_) => Derivation::Dedupe,
                    _ => Derivation::Rids,
                };
                let df = parent.view_plan_rid(true).collect().map_err(|e| e.to_string())?;
                Sheet::rows_from(parent, id, df, rids, self.name.clone(), how)?
            }
            Derivation::Values { column, key, values, except } => {
                Sheet::rows_with_values(parent, id, column, key.clone(), values.clone(), *except)
            }
            Derivation::Sql { query, others } => {
                Sheet::sql_from(parent, id, query, others.iter().map(live).collect())?
            }
            Derivation::Join { right, keys, right_keys, how } => {
                Sheet::join_on(parent, id, &live(right), keys, right_keys, *how)?
            }
            Derivation::Unpivot { on, index } => Sheet::unpivot_from(parent, id, on, index),
            Derivation::MeltRegex { regex, index } => {
                Sheet::melt_regex_from(parent, id, regex, index)?
            }
            Derivation::Pivot { index, on, values, agg } => {
                Sheet::pivot_from(parent, id, index, on, values, agg)?
            }
            Derivation::PivotCount { keys, on, aggs } => {
                Sheet::pivot_current_from(parent, id, keys, on, aggs)?
            }
            Derivation::Describe { aggs } => Sheet::describe_with(parent, id, aggs)?,
            Derivation::Transpose => Sheet::transpose_from(parent, id)?,
            Derivation::Corr => Sheet::corr_from(parent, id)?,
            Derivation::Unfurl { column, empty } => Sheet::unfurl_from(parent, id, column, *empty)?,
            Derivation::Diff { other, keys } => {
                Sheet::row_diff_from(parent, id, &live(other), keys)?
            }
        };
        for (source, agg) in &l.added {
            let (new, _) = fresh.add_aggrs(source, std::slice::from_ref(agg))?;
            fresh.plan = new.rows.clone();
            fresh.state.lineage = Some(Arc::new(new));
        }
        Ok(fresh)
    }

    /// `fresh`'s rows under this sheet's own view (sort, hidden, keys … of
    /// columns still there) and edits; `U` goes back. `fresh` may have steps
    /// of its own in its plan: this sheet's apply to the rows before them.
    ///
    /// What it says when it drops a filter that reads a gone column: the sheet
    /// then shows more rows.
    pub fn adopt(&mut self, mut fresh: Sheet) -> Option<String> {
        self.checkpoint();
        // an edited derived sheet's edits name rows of its copy (S-45 A):
        // gone with it (a join's went to its sources); `U` brings them back.
        // The steps made before the copy stay
        if !self.is_source() && self.has_rids() {
            self.state.steps = self.drop_copied();
        }
        if let Some(l) = &fresh.state.lineage {
            fresh.plan = l.rows.clone();
        }
        // replay the edits; a bad step fails the whole plan's schema, so check
        // once and only then go step by step
        let all = super::step::apply_steps(fresh.plan.clone(), &self.state.steps)
            .and_then(|mut p| p.collect_schema().map(|s| (p, s)));
        let schema = match all {
            Ok((p, s)) => {
                fresh.plan = p;
                Ok(s)
            }
            Err(_) => {
                // one the new rows can't take (its column gone) drops
                self.state.steps.retain(|step| {
                    let Ok(mut p) = step.apply(fresh.plan.clone()) else {
                        return false;
                    };
                    let ok = p.collect_schema().is_ok();
                    if ok {
                        fresh.plan = p;
                    }
                    ok
                });
                fresh.plan.collect_schema()
            }
        };
        let names: std::collections::BTreeSet<String> =
            schema.map(|s| s.iter_names().map(|n| n.to_string()).collect()).unwrap_or_default();
        let (filter, expr) = (self.view.filter.clone(), self.view.filter_expr.clone());
        self.view.retain_columns(|c| names.contains(c));
        let filter = filter.filter(|_| self.view.filter.is_none());
        let expr = expr.filter(|_| self.view.filter_expr.is_none());
        let dropped = [
            filter.map(|f| format!("dropped the filter on {}: the column is gone", f.column)),
            expr.map(|p| format!("dropped :filter-expr {p}: it reads a column that is gone")),
        ];
        self.plan = fresh.plan;
        self.state.lineage = fresh.state.lineage;
        self.state.count_shortcut = fresh.state.count_shortcut;
        // rows numbered by position (freq, pivot, sql …) may now be other
        // rows: a selection by those numbers would pick them
        if !self.has_rids() {
            self.view.selected = Default::default();
        }
        self.invalidate(Reason::Plan);
        dropped.into_iter().flatten().reduce(|a, b| format!("{a}; {b}"))
    }
}

/// Which sheets above the refreshed one are rebuilt when a source of theirs
/// changed.
#[derive(Clone, Copy, PartialEq)]
pub enum Above {
    /// `:refresh`: all.
    All,
    /// A link follows: the linked ones. Others stay as they are.
    Linked,
}

/// Refresh sheet `id` of `stack`: the derived sheets `above` it whose sources
/// changed go first, sources before the sheet. The sheets returned replace
/// theirs.
pub fn refresh(id: SheetId, stack: &[Sheet], above: Above) -> Result<Refreshed, String> {
    /// `s` made again from its sources as they are now; with `force` also
    /// when none changed.
    fn current(
        s: &Sheet,
        force: bool,
        (stack, above): (&[Sheet], Above),
        out: &mut Refreshed,
    ) -> Result<Sheet, String> {
        let Some(l) = &s.state.lineage else {
            return match force {
                true => Err("not a derived sheet".into()),
                false => Ok(s.clone()),
            };
        };
        let mut sources: Vec<Sheet> = Vec::new();
        for then in l.sources() {
            if let Some(done) = out.sheets.iter().find(|x| x.id == then.id && x.id != s.id) {
                sources.push(done.clone());
                continue;
            }
            let now = match stack.iter().find(|p| p.id == then.id) {
                // a join of several sheets: the inner join carries the result's
                // own id and is not on the stack
                Some(p) if p.id == s.id => {
                    let inner = current(then, force, (stack, above), out)?;
                    out.sheets.retain(|x| x.id != s.id);
                    inner
                }
                Some(p) if above == Above::Linked && !p.state.linked => p.clone(),
                Some(p) => current(p, false, (stack, above), out)?,
                None => then.clone(),
            };
            sources.push(now);
        }
        let same = |(now, then): (&Sheet, &Sheet)| now.plan_key() == then.plan_key();
        if !force && sources.iter().zip(l.sources()).all(same) {
            return Ok(s.clone());
        }
        out.snapshot |= !stack.iter().any(|p| p.id == l.parent.id);
        let live = |snap: &Sheet| sources.iter().find(|x| x.id == snap.id).unwrap_or(snap).clone();
        let fresh = s.rederive(&sources[0], &live)?;
        let mut s = s.clone();
        s.adopt(fresh);
        out.sheets.push(s.clone());
        Ok(s)
    }
    let s = stack.iter().find(|s| s.id == id).ok_or("no such sheet")?;
    let mut out = Refreshed { sheets: Vec::new(), snapshot: false };
    current(s, true, (stack, above), &mut out)?;
    Ok(out)
}

/// How many derivations are between `s` and a sheet with no source on `stack`.
fn depth(s: &Sheet, stack: &[Sheet]) -> usize {
    let Some(l) = &s.state.lineage else { return 0 };
    let on_stack = |x: &Sheet| stack.iter().find(|p| p.id == x.id && p.id != s.id);
    1 + l.sources().map(|x| on_stack(x).map_or(0, |p| depth(p, stack))).max().unwrap_or(0)
}

/// [`refresh`] of each of `ids`, a sheet's sources before the sheet. Each
/// sheet comes back once.
pub fn refresh_all(ids: &[SheetId], mut stack: Vec<Sheet>) -> Result<Refreshed, String> {
    let mut all = Refreshed { sheets: Vec::new(), snapshot: false };
    let depth_of =
        |id: &SheetId| stack.iter().find(|s| s.id == *id).map_or(0, |s| depth(s, &stack));
    let mut ids = ids.to_vec();
    ids.sort_by_cached_key(depth_of);
    for id in ids {
        // built for a sheet before it, as that one's ancestor
        if all.sheets.iter().any(|s| s.id == id) {
            continue;
        }
        let r = refresh(id, &stack, Above::All)?;
        all.snapshot |= r.snapshot;
        for new in r.sheets {
            if let Some(s) = stack.iter_mut().find(|s| s.id == new.id) {
                *s = new.clone();
            }
            all.sheets.push(new);
        }
    }
    Ok(all)
}
