//! What the status line, footer and sidebar show: selection stats, notes.

use super::*;

impl App {
    /// The stats key for what's on screen; `None`: nothing selected.
    pub(super) fn sel_stats_key(&self) -> Option<StatsKey> {
        let s = self.sheets.active();
        if s.view.selected.is_empty() {
            return None;
        }
        // the count key, not the revision: scrolling doesn't scan again (B26)
        Some(StatsKey(s.id, s.view.selected.clone(), self.current_column_name()?, s.count_key()))
    }

    /// What the footer's totals depend on; `None`: no footer.
    pub(super) fn footer_key(&self) -> Option<String> {
        let s = self.sheets.active();
        if !self.theme.footer
            || s.footer_height() == 0
            || matches!(s.origin, Origin::Plot { .. } | Origin::Bars { .. })
        {
            return None;
        }
        let v = &s.view;
        // the count key changes with edits, filters and casts; scrolling
        // (a new revision) leaves the totals as they are (B26)
        Some(format!(
            "{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}",
            s.id,
            s.count_key(),
            v.aggregators,
            v.hidden,
            v.fmtstrs,
            v.enums,
            v.precision
        ))
    }

    /// The footer's totals, recomputed in the background when they change.
    pub(super) fn ask_footer(&mut self) {
        let Some(key) = self.footer_key() else {
            return;
        };
        let have = self.footer.as_ref().map(|(k, _)| k);
        if have == Some(&key) || self.footer_asked.as_ref() == Some(&key) {
            return;
        }
        self.footer_asked = Some(key.clone());
        let sheet = self.sheets.active().clone();
        self.spawn_job("totals", move || {
            let totals = sheet.footer_totals().map_err(|e| e.to_string())?;
            Ok(JobDone::Footer { key, totals })
        });
    }

    /// The totals on screen now, if they're up to date.
    pub(super) fn current_footer(&self) -> Option<&Footer> {
        let key = self.footer_key()?;
        self.footer.as_ref().filter(|(k, _)| *k == key).map(|(_, f)| f)
    }

    /// The selection's stats for the status line, once per selection and
    /// column, in the background.
    // ponytail: no debounce; each `s` on a huge selection starts a job and
    // the stale results are dropped. Debounce if it shows in a profile.
    pub(super) fn ask_sel_stats(&mut self) {
        let Some(key) = self.sel_stats_key() else {
            return;
        };
        let have = self.sel_stats.as_ref().map(|(k, _)| k);
        if have == Some(&key) || self.sel_stats_asked.as_ref() == Some(&key) {
            return;
        }
        self.sel_stats_asked = Some(key.clone());
        let sheet = self.sheets.active().clone();
        self.spawn_job("stats", move || {
            let stats = sheet.selection_stats(&key.2).map_err(|e| e.to_string())?;
            Ok(JobDone::SelStats { key, stats })
        });
    }

    /// The file a note on the active sheet goes to: sheets read from a file only.
    pub(super) fn notes_path(&self) -> Option<std::path::PathBuf> {
        let s = self.sheets.active();
        s.source.path.clone().filter(|_| matches!(s.origin, Origin::File))
    }

    /// The active sheet's notes, read on first use.
    pub(super) fn notes_mut(&mut self) -> Option<(std::path::PathBuf, &mut crate::notes::Notes)> {
        let path = self.notes_path()?;
        let n = self.notes.entry(path.clone()).or_insert_with(|| crate::notes::Notes::load(&path));
        Some((path, n))
    }

    /// The cursor cell's row (by keys when there are key columns) and column.
    pub(super) fn note_cell(&self) -> Option<(crate::notes::Row, String)> {
        let s = self.sheets.active();
        let column = self.current_column_name()?;
        let r = s.view.row_cursor;
        let row = match s.view.keys.is_empty() {
            true => crate::notes::Row::Id(*s.window_rids().get(r)?),
            false => crate::notes::Row::Keys(crate::sheet::key_text(s.window()?, &s.view.keys, r)),
        };
        Some((row, column))
    }

    /// The note on the cursor cell.
    pub(super) fn cursor_note(&self) -> Option<&crate::notes::Note> {
        let notes = self.notes.get(&self.notes_path()?)?;
        let s = self.sheets.active();
        let rid = s.window_rids().get(s.view.row_cursor).copied();
        let keys = (!s.view.keys.is_empty())
            .then(|| Some(crate::sheet::key_text(s.window()?, &s.view.keys, s.view.row_cursor)))
            .flatten();
        notes.get(rid, keys.as_deref(), &self.current_column_name()?)
    }

    /// The stats on screen now, if they're up to date.
    pub(super) fn current_sel_stats(&self) -> Option<&[(&'static str, String)]> {
        let key = self.sel_stats_key()?;
        self.sel_stats.as_ref().filter(|(k, _)| *k == key).map(|(_, s)| s.as_slice())
    }

    /// The column page's stats for the cursor column, recomputed in the
    /// background when the column or the sheet's data changed.
    pub(super) fn refresh_sidebar_stats(&mut self) {
        if self.sidebar != Some(SidebarPage::Column) {
            return;
        }
        let Some(column) = self.current_column_name() else {
            return;
        };
        let s = self.sheets.active();
        // ponytail: edits/undo show up as step or undo counts; a cheap proxy
        // for "the data changed", recomputes on selection changes too. Key on
        // a data generation counter if selection churn makes it recompute too often.
        let key = format!(
            "{}|{column}|{}|{}|{}",
            s.id,
            s.count_key(),
            s.state.steps.len(),
            s.state.undo.current()
        );
        if self.sidebar_stats.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let mut one = s.clone();
        one.view.sort.clear();
        one.view.keys.clear();
        one.view.hidden = one
            .view_plan()
            .collect_schema()
            .map(|sc| {
                sc.iter_names().filter(|n| n.as_str() != column).map(|n| n.to_string()).collect()
            })
            .unwrap_or_default();
        self.sidebar_stats = Some((key.clone(), Err("computing…".into())));
        self.spawn_job("stats", move || {
            let stats = Sheet::describe_from(&one, 0)
                .and_then(|d| d.plan.collect().map_err(|e| e.to_string()));
            Ok(JobDone::SidebarStats { key, stats })
        });
    }
}
