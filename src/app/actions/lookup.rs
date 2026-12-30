//! `:lookup` (S-36 A) in the app: the command, the refresh of live lookups,
//! and what their jobs bring back. `sheet/lookup.rs` holds the tables and the
//! rules for the sheet's steps.

use super::files::Other;
use super::*;
use crate::sheet::{LookupLink, PlanStep};

impl App {
    /// `:lookup` (S-36 A): `cols` (their column, new name) of `source` by
    /// `key` = their `their_key`, after the cursor column. An open sheet stays
    /// linked (A4); a file is a snapshot.
    pub(super) fn lookup(
        &mut self,
        source: &str,
        key: &str,
        their_key: &str,
        cols: &[(String, String)],
    ) {
        let me = self.sheets.active();
        if let Err(e) = me.editable() {
            return self.fail(format!("lookup: {e}"));
        }
        if !me.has_column(key) {
            return self.fail(format!("lookup: no column {key}"));
        }
        let Some(other) = self.other_sheet("lookup", source) else {
            return;
        };
        if let Other::Open(s) = &other
            && self.lookup_reaches(s.id, self.sheets.active().id)
        {
            return self.fail(format!("lookup: {} looks up this sheet", s.name));
        }
        let at = self.current_column_name();
        let (key, their_key, cols) = (key.to_string(), their_key.to_string(), cols.to_vec());
        self.spawn_job("lookup", move || {
            let live = matches!(other, Other::Open(_));
            let their = other.sheet()?;
            let stamp = their.lookup_stamp();
            let mut steps = Vec::new();
            let mut dups = 0;
            for (column, name) in cols {
                let (table, d) =
                    their.lookup_table(&their_key, &column).map_err(|e| format!("lookup: {e}"))?;
                dups = d;
                steps.push(PlanStep::Lookup {
                    name,
                    key: key.clone(),
                    table: Arc::new(table),
                    link: live.then(|| LookupLink {
                        sheet: their.id,
                        their_key: their_key.clone(),
                        column,
                        stamp: stamp.clone(),
                    }),
                });
            }
            let note = (dups > 0)
                .then(|| format!("lookup: {dups} rows repeat a {their_key}; first match kept"));
            Ok(JobDone::Lookup { steps, at, note })
        });
    }

    /// Some chain of live lookups from sheet `from` reads sheet `to`.
    fn lookup_reaches(&self, from: SheetId, to: SheetId) -> bool {
        let mut todo = vec![from];
        let mut seen = Vec::new();
        while let Some(id) = todo.pop() {
            if id == to {
                return true;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(s) = self.sheets.find_by_id(id) {
                todo.extend(s.lookup_sources());
            }
        }
        false
    }

    /// Clones of sheet `id` and the open sheets its live lookups read,
    /// directly or through others, each after the sheets it reads.
    fn lookup_chain(&self, id: SheetId) -> Vec<Sheet> {
        fn visit(app: &App, id: SheetId, seen: &mut Vec<SheetId>, out: &mut Vec<Sheet>) {
            if seen.contains(&id) {
                return;
            }
            seen.push(id);
            let Some(s) = app.sheets.find_by_id(id) else {
                return;
            };
            for src in s.lookup_sources() {
                visit(app, src, seen, out);
            }
            out.push(s.clone());
        }
        let mut out = Vec::new();
        visit(self, id, &mut Vec::new(), &mut out);
        out
    }

    /// The active sheet's live lookups catch up with their sheets (A4): a
    /// changed one is collected again in a job, after the sheets it reads catch
    /// up in turn; a closed one keeps its values.
    pub(in crate::app) fn follow_lookups(&mut self) {
        let s = self.sheets.active();
        let ids: Vec<SheetId> = s.lookup_sources().collect();
        if ids.is_empty() {
            return;
        }
        let gone: Vec<SheetId> =
            ids.iter().copied().filter(|id| self.sheets.find_by_id(*id).is_none()).collect();
        if !gone.is_empty() {
            let names = self.sheets.active_mut().freeze_lookups(&gone);
            self.toast = Some(format!(
                "lookup: source sheet closed; {} keep their values",
                names.join(", ")
            ));
        }
        // A reads B, B reads C: B catches up with C before A reads B
        let chain = self.lookup_chain(self.sheets.active().id);
        let stamps: Vec<(SheetId, String)> =
            chain.iter().map(|s| (s.id, s.lookup_stamp())).collect();
        let stale = chain.iter().flat_map(|s| &s.state.steps).any(|step| {
            matches!(step, PlanStep::Lookup { link: Some(l), .. }
                if stamps.iter().any(|(id, st)| *id == l.sheet && *st != l.stamp))
        });
        if !stale {
            return;
        }
        self.spawn_job("lookup", move || {
            let mut chain = chain;
            let mut out = Vec::new();
            for i in 0..chain.len() {
                let (done, rest) = chain.split_at_mut(i);
                let me = &mut rest[0];
                let mut fresh = Vec::new();
                for step in &me.state.steps {
                    let PlanStep::Lookup { name, key, link: Some(l), .. } = step else {
                        continue;
                    };
                    let Some(src) = done.iter().find(|o| o.id == l.sheet) else {
                        continue;
                    };
                    let stamp = src.lookup_stamp();
                    if stamp == l.stamp {
                        continue;
                    }
                    let (table, _) = src.lookup_table(&l.their_key, &l.column)?;
                    let mut l = l.clone();
                    l.stamp = stamp;
                    fresh.push(PlanStep::Lookup {
                        name: name.clone(),
                        key: key.clone(),
                        table: Arc::new(table),
                        link: Some(l),
                    });
                }
                if !fresh.is_empty() {
                    me.refresh_lookups(fresh.clone()).map_err(|e| e.to_string())?;
                    out.push((me.id, fresh));
                }
            }
            Ok(JobDone::LookupRefresh(out))
        });
    }

    /// The columns of a `:lookup` job land on sheet `sheet_id`, after `at`.
    pub(in crate::app) fn lookups_added(
        &mut self,
        sheet_id: SheetId,
        steps: Vec<PlanStep>,
        at: Option<&str>,
        note: Option<String>,
    ) {
        let active = self.sheets.active().id == sheet_id;
        let Some(s) = self.sheets.find_by_id_mut(sheet_id) else {
            return;
        };
        match s.add_lookups(steps) {
            Ok(new) => {
                if let Err(e) = s.place_cols(&new, at) {
                    self.fail(e);
                }
                if let Some(n) = note {
                    self.toast = Some(n);
                }
                if active {
                    if let Some(first) = new.first() {
                        self.goto_column(first);
                    }
                    self.spawn_materialize();
                }
            }
            Err(e) => self.fail(format!("lookup: {e}")),
        }
    }

    /// The fresh tables of a [`Self::follow_lookups`] job land on their sheets.
    pub(in crate::app) fn lookups_refreshed(&mut self, fresh: Vec<(SheetId, Vec<PlanStep>)>) {
        for (id, steps) in fresh {
            let active = self.sheets.active().id == id;
            if let Some(s) = self.sheets.find_by_id_mut(id) {
                match s.refresh_lookups(steps) {
                    Ok(()) if active => self.spawn_materialize(),
                    Ok(()) => {}
                    Err(e) => self.fail(format!("lookup: {e}")),
                }
            }
        }
    }
}
