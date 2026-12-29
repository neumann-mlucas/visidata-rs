//! Live sheets: `:tail` of a growing file (new lines only for CSV/TSV/JSONL;
//! others reopen) and Lua sources (S-39 B), polled on the tail tick.

use super::*;

impl Sheet {
    /// Open a tail-mode sheet; `poll_live` picks up what the file gains.
    pub fn tail_from(
        id: SheetId,
        loaded: LoadedSource,
        follow: bool,
    ) -> Result<Self, crate::reader::OpenError> {
        let Some(path) = loaded.path.clone() else {
            return Err(crate::reader::OpenError::UnknownFormat {
                path: std::path::PathBuf::from(&loaded.display_name),
            });
        };
        let kind = loaded.kind;
        let plan = with_rids(loaded.lazy.clone());
        let display = loaded.display_name.clone();
        let mut sheet = Sheet {
            id,
            name: format!("tail: {display}"),
            kind,
            source: Arc::new(loaded),
            plan,
            view: View::default(),
            window: None,
            revision: 0,
            state: SheetState { source_id: next_source_id(), ..Default::default() },
            origin: Origin::Tail { path, follow },
        };
        if let Origin::Tail { path, .. } = &sheet.origin {
            sheet.state.tail_stamp = crate::source::file_stamp(path);
            if sheet.tails_incrementally() {
                let tail = crate::source::FileTail::open(path, kind, &sheet.source.read)?;
                sheet.state.tail = Some(crate::source::Live::new(tail));
                sheet.rebuild_plan()?;
            }
        }
        Ok(sheet)
    }

    /// Plain (not gzipped) CSV/TSV/JSONL files grow by appending lines, so a
    /// refresh can parse just the new bytes. Others (Parquet dirs, …) re-scan.
    pub(super) fn tails_incrementally(&self) -> bool {
        let Origin::Tail { path, .. } = &self.origin else {
            return false;
        };
        matches!(self.kind, SourceKind::Csv | SourceKind::Tsv | SourceKind::Jsonl)
            && path.is_file()
            && !crate::reader::codec::is_compressed(path)
    }

    /// The table `state.steps` apply to: rows read so far, or the reopened source.
    pub(super) fn tail_base(&self) -> PolarsResult<LazyFrame> {
        match &self.state.tail {
            Some(live) => Ok(live.lock().rows()?.lazy()),
            None => Ok(self.state.memory_base.clone().unwrap_or_else(|| self.source.lazy.clone())),
        }
    }

    /// Plan = the base (tail rows, in-memory copy, or source) + this sheet's edits.
    pub(super) fn rebuild_plan(&mut self) -> PolarsResult<()> {
        self.plan = super::step::apply_steps(self.steps_base()?, &self.state.steps)?;
        Ok(())
    }

    /// What the steps make of `rows`, the frame of an `AddRows` step, without
    /// the rows around them.
    pub(super) fn steps_on(&self, rows: &DataFrame) -> PolarsResult<DataFrame> {
        let mut base = (*with_rids(self.tail_base()?).collect_schema()?).clone();
        for s in &self.state.steps {
            if let PlanStep::AddRows { rows } = s {
                for (n, d) in rows.schema().iter().filter(|(n, _)| *n != POS) {
                    if !base.contains(n) {
                        base.insert(n.clone(), d.clone());
                    }
                }
            }
        }
        let empty = DataFrame::empty_with_schema(&base).lazy();
        let args = UnionArgs { diagonal: true, ..Default::default() };
        let rows = concat([empty, rows.clone().lazy().drop(cols([POS]))], args)?;
        super::step::apply_steps(rows, &self.state.steps)?.collect()
    }

    /// The schema each of `state.steps` reads, in step order: `:export`
    /// writes SQL for the types a step sees.
    pub(crate) fn step_schemas(&self) -> PolarsResult<Vec<SchemaRef>> {
        let mut plan = match &self.state.lineage {
            Some(l) if self.state.memory_base.is_none() => l.rows.clone(),
            _ => self.steps_base()?,
        };
        let mut out = Vec::with_capacity(self.state.steps.len());
        for step in &self.state.steps {
            out.push(plan.collect_schema()?);
            plan = step.apply(plan)?;
        }
        Ok(out)
    }

    /// The plan the steps apply to: the base plus its added rows.
    fn steps_base(&self) -> PolarsResult<LazyFrame> {
        let first = self.state.tail.as_ref().map_or(0, |l| l.lock().first_rid());
        let mut plan = with_rids_from(self.tail_base()?, first);
        let added: Vec<LazyFrame> = self
            .state
            .steps
            .iter()
            .filter_map(|s| match s {
                PlanStep::AddRows { rows } => Some((**rows).clone().lazy()),
                _ => None,
            })
            .collect();
        if !added.is_empty() {
            // B25: the base is in POS order already (ids ascend), so the added
            // rows, sorted, merge into it; only they are sorted, not the base.
            // Each side gets the other's columns (null) in one order first.
            let base = plan.with_column(col(ROW_ID).cast(DataType::Float64).alias(POS));
            let args = UnionArgs { diagonal: true, ..Default::default() };
            let rows = std::iter::once(base.clone().limit(0)).chain(added.iter().cloned());
            let rows = concat(rows.collect::<Vec<_>>(), args)?
                .sort([POS], SortMultipleOptions::default().with_maintain_order(true));
            let empty = added.into_iter().map(|a| a.limit(0));
            let base = concat(std::iter::once(base).chain(empty).collect::<Vec<_>>(), args)?;
            plan = base.merge_sorted(rows, [POS], true)?.drop(cols([POS]));
        }
        // Deleted rows leave before any step reads them: an aggregate,
        // rank or window column must not count them.
        let deleted = self.deleted_rids();
        if !deleted.is_empty() {
            plan = plan.filter(rid_in(&deleted).not());
        }
        Ok(plan)
    }

    /// A tail that can't append (Parquet dir, gzip) whose file changed: the
    /// path to reopen off the UI thread, then hand to `set_tail_source`.
    pub fn tail_needs_reopen(&mut self) -> Option<std::path::PathBuf> {
        let Origin::Tail { path, .. } = &self.origin else {
            return None;
        };
        let path = path.clone();
        let stamp = crate::source::file_stamp(&path);
        if self.state.tail.is_some() || stamp == self.state.tail_stamp {
            return None;
        }
        self.state.tail_stamp = stamp;
        Some(path)
    }

    /// `zCtrl+R`: this sheet over `loaded`, the file read again. Steps on
    /// columns stay; steps on rows by id (edits, added and deleted rows) go,
    /// as do the selection and the undo history. The caller asks first when
    /// edits are unsaved, as VisiData's reload does.
    pub fn reloaded(&self, loaded: LoadedSource) -> PolarsResult<Sheet> {
        let mut fresh = self.reread(loaded);
        fresh.state.steps = (self.state.steps.iter())
            .filter(|s| {
                !matches!(
                    s,
                    PlanStep::SetCol { .. }
                        | PlanStep::SetExpr { .. }
                        | PlanStep::SetCells { .. }
                        | PlanStep::DeleteRows { .. }
                        | PlanStep::AddRows { .. }
                        | PlanStep::Replace { rids: Some(_), .. }
                )
            })
            .cloned()
            .collect();
        fresh.rebuild_plan()?;
        Ok(fresh)
    }

    /// This sheet's name and view over `loaded`, its source read again: no
    /// steps, no selection, no undo history.
    pub fn reread(&self, loaded: LoadedSource) -> Sheet {
        let mut fresh = Sheet::from_source(self.id, loaded);
        fresh.name = self.name.clone();
        fresh.state.on_stack = self.state.on_stack.clone();
        fresh.view = self.view.clone();
        fresh.view.selected = Default::default();
        // the source may have grown or shrunk: count again, and let no result
        // made for the old sheet land on this one
        (fresh.view.total_rows, fresh.view.count_key) = (None, None);
        fresh.revision = self.revision + 1;
        fresh.state.count_gen = self.state.count_gen + 1;
        fresh
    }

    /// The reopened source of a tail that can't append. Holding it keeps a
    /// decompressed tempfile alive.
    pub fn set_tail_source(&mut self, loaded: LoadedSource) -> PolarsResult<()> {
        self.source = Arc::new(loaded);
        self.state.source_id = next_source_id();
        self.rebuild_plan()?;
        self.invalidate(Reason::Rows);
        Ok(())
    }

    /// Pick up a live sheet's new rows (S-39 B): a CSV/TSV/JSONL tail's
    /// appended lines, a Lua source's `poll`. Returns whether anything changed
    /// (unchanged rows aren't re-materialized or recounted).
    pub fn poll_live(&mut self) -> Result<bool, String> {
        let Some(live) = self.state.tail.clone() else {
            return Ok(false);
        };
        if !live.lock().poll()? {
            return Ok(false);
        }
        self.state.source_id = next_source_id();
        self.rebuild_plan().map_err(|e| e.to_string())?;
        self.invalidate(Reason::Rows);
        Ok(true)
    }

    /// What the live source has to say since the last poll (rows it dropped).
    pub fn live_note(&self) -> Option<String> {
        self.state.tail.as_ref()?.lock().take_note()
    }
}
