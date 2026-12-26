//! Cursor motion, scrolling, jumps and search hits.

use super::*;

impl App {
    pub(super) fn goto_leftmost(&mut self) {
        let s = self.sheets.active_mut();
        s.view.col_cursor = 0;
        s.view.col_offset = 0;
    }

    pub(super) fn goto_rightmost(&mut self) {
        let s = self.sheets.active_mut();
        if let Some(df) = s.window()
            && df.width() > 0
        {
            s.view.col_cursor = df.width() - 1;
        }
    }

    pub(super) fn half_page(&mut self, down: bool) {
        let count = Some((self.viewport_rows / 2).max(1));
        self.dispatch(match down {
            true => Action::CursorDown { count },
            false => Action::CursorUp { count },
        });
    }

    pub(super) fn scroll_col_edge(&mut self, right: bool) {
        let s = self.sheets.active_mut();
        let pinned = s.view.pinned(s.state.widths.len());
        // at the right edge: `clamp_view` scrolls only until it shows
        s.view.col_offset = if right { 0 } else { s.view.col_cursor.saturating_sub(pinned) };
    }

    pub(super) fn page_cols(&mut self, right: bool) {
        let width = self.sheet_area.width;
        let s = self.sheets.active_mut();
        let off = crate::widget::page_cols(&s.view, &s.state.widths, width, right);
        s.view.col_offset = off;
        s.view.col_cursor = s.view.pinned(s.state.widths.len()) + off;
    }

    pub(super) fn hits(&mut self, needle: String) -> ControlFlow<()> {
        if let Err(e) = regex::Regex::new(&needle) {
            self.fail(format!("bad regex: {e}"));
            return Break(());
        }
        let parent = self.sheets.active().clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("hits", move || {
            // ponytail: fixed cap; raise when someone needs more
            const CAP: usize = 100_000;
            let (s, capped) = Sheet::hits_from(&parent, id, &needle, CAP)?;
            if capped {
                return Ok(JobDone::PushSheetToast(Box::new(s), format!("{CAP}+ hits (capped)")));
            }
            Ok(JobDone::PushSheet(Box::new(s)))
        });
        Continue(())
    }

    pub(super) fn screen_row(&mut self, at: u8) {
        let rows = self.viewport_rows;
        let s = self.sheets.active_mut();
        let loaded = s.window().map_or(0, |w| w.height());
        let last = (s.view.row_offset + rows).min(loaded).saturating_sub(1);
        // `disp_scroll_context`: screen-top and screen-bottom stop that many
        // rows from the screen's edge, as vim's, unless it is the table's
        let ctx = crate::widget::scroll_context(self.theme.scroll_context, rows);
        let top = s.view.row_offset;
        // the table's own edges, not the loaded window's
        let first = top == 0 && s.view.window_offset == 0;
        let end = s.view.window_offset + loaded as u64;
        let at_end = last + 1 >= loaded && s.row_count().is_some_and(|n| end >= n);
        s.view.row_cursor = match at {
            0 if first => 0,
            0 => (top + ctx).min(last),
            1 => (top + last) / 2,
            _ if at_end => last,
            _ => last.saturating_sub(ctx).max(top),
        };
    }

    pub(super) fn scroll_to(&mut self, at: u8) {
        let rows = self.viewport_rows;
        let v = &mut self.sheets.active_mut().view;
        let back = match at {
            0 => 0,
            1 => rows / 2,
            _ => rows.saturating_sub(1),
        };
        v.row_offset = v.row_cursor.saturating_sub(back);
    }

    pub(super) fn cell_motion(&mut self, to: i8) -> ControlFlow<()> {
        let s = self.sheets.active_mut();
        let Some(df) = s.window() else {
            return Break(());
        };
        let (r, c) = (s.view.row_cursor, s.view.col_cursor);
        let full = |i: &usize| df.columns()[*i].get(r).is_ok_and(|v| !v.is_null());
        let n = df.width();
        let hit = match to {
            1 => (c + 1..n).find(full),
            -1 => (0..c).rev().find(full),
            _ => (0..n).rev().find(full),
        };
        match hit {
            Some(i) => s.view.col_cursor = i,
            None => self.toast = Some("no other non-empty cell in this row".into()),
        }
        Continue(())
    }

    pub(super) fn value_change(&mut self, forward: bool, action: Action) -> ControlFlow<()> {
        // ponytail: the loaded rows only; a job over the view if it matters
        let null = matches!(action, Action::NullChange { .. });
        let s = self.sheets.active_mut();
        let Some(df) = s.window() else {
            return Break(());
        };
        let (r, c) = (s.view.row_cursor, s.view.col_cursor);
        let Some(col) = df.columns().get(c) else {
            return Break(());
        };
        let here = col.get(r).map(|v| v.into_static()).ok();
        let hit = |i: &usize| match null {
            true => col.get(*i).is_ok_and(|v| v.is_null()),
            false => col.get(*i).map(|v| v.into_static()).ok() != here,
        };
        let hit = match forward {
            true => (r + 1..df.height()).find(hit),
            false => (0..r).rev().find(hit),
        };
        match hit {
            Some(i) => s.view.row_cursor = i,
            None if null => self.toast = Some("no null in the loaded rows".into()),
            None => self.toast = Some("no other value in the loaded rows".into()),
        }
        Continue(())
    }

    pub(super) fn goto_selected(&mut self, forward: bool) {
        let at = self.cursor_row();
        let col = self.sheets.active().view.col_cursor;
        let sheet = self.sheets.active().clone();
        self.spawn_job("go to selected", move || {
            let (row, _) = sheet
                .rids_to_selected(at, forward)
                .map_err(|e| e.to_string())?
                .ok_or("no selected row")?;
            Ok(JobDone::Jump { row, col })
        });
    }

    pub(super) fn search_cell(&mut self, backward: bool) -> ControlFlow<()> {
        let s = self.sheets.active();
        let Some(v) = self.current_column_name().and_then(|c| s.cursor_value(&c)) else {
            return Break(());
        };
        let text = crate::sheet::any_text(&v);
        self.start_search(SearchState {
            pattern: format!("^{}$", regex::escape(&text)),
            backward,
            ..Default::default()
        });
        Continue(())
    }

    pub(super) fn jump_back(&mut self) {
        let cur = match self.vim.jump_at {
            Some(i) => i,
            None => {
                self.vim.jumps.push(self.here());
                self.vim.jumps.len() - 1
            }
        };
        self.vim.jump_at = Some(cur);
        match cur.checked_sub(1) {
            Some(to) => self.go_jump(to),
            None => self.fail("at the oldest jump".into()),
        }
    }

    pub(super) fn jumps(&mut self) {
        let name = |id| self.sheets.find_by_id(id).map(|s| s.name.clone());
        let rows: Vec<Vec<String>> = self
            .vim
            .jumps
            .iter()
            .enumerate()
            .map(|(i, j)| {
                vec![
                    if self.vim.jump_at == Some(i) { ">" } else { "" }.into(),
                    name(j.sheet).unwrap_or_else(|| "(closed)".into()),
                    (j.row + 1).to_string(),
                    j.column.clone().unwrap_or_default(),
                ]
            })
            .collect();
        let names = ["at", "sheet", "row", "column"];
        self.push_new(|_, id| Sheet::listing(id, "jumps", &names, &rows));
    }

    pub(super) fn jump_prev(&mut self) {
        match self.sheets.len() {
            0 | 1 => self.fail("no previous sheet".into()),
            n => {
                let id = self.sheets.iter().nth(n - 2).map(|s| s.id);
                if let Some(id) = id {
                    self.sheets.switch_to(id);
                    self.spawn_materialize();
                }
            }
        }
    }

    pub(super) fn set_cursor(&mut self, row: u64, column: Option<String>) {
        self.goto_row(row - 1);
        if let Some(c) = column {
            if self.sheets.active().has_column(&c) {
                self.goto_column(&c);
            } else {
                self.fail(format!("no column: {c}"));
            }
        }
    }

    pub(super) fn move_cursor_rows(&mut self, delta: isize) {
        let v = &self.sheets.active().view;
        let cur = v.window_offset + v.row_cursor as u64;
        let target = if delta < 0 {
            cur.saturating_sub(delta.unsigned_abs() as u64)
        } else {
            cur.saturating_add(delta as u64)
        };
        self.goto_row(target);
    }

    /// `zr` / `:go-row-number n`: view row `n`, 0-based; a negative `n`
    /// counts from the end. Says so when it clamps.
    pub(in crate::app) fn go_row_number(&mut self, n: i64) {
        let total = self.sheets.active().row_count();
        let want = match (n < 0, total) {
            (false, _) => n,
            (true, Some(t)) => t as i64 + n,
            (true, None) => {
                self.fail("go-row-number: rows still counting; try again".into());
                return;
            }
        };
        let last = total.map_or(i64::MAX, |t| t as i64 - 1).max(0);
        let at = want.clamp(0, last);
        self.goto_row(at as u64);
        self.spawn_materialize();
        if at != want {
            self.toast = Some(format!("row {n} out of range; went to {at}"));
        }
    }

    /// Put the cursor on absolute view row `target`, clamped to the data. When
    /// the row isn't in the loaded window, re-centre the window on it and load.
    /// Returns true when the target was already inside the window.
    pub(in crate::app) fn goto_row(&mut self, target: u64) -> bool {
        let ctx = crate::widget::scroll_context(self.theme.scroll_context, self.viewport_rows);
        let s = self.sheets.active_mut();
        let Some(df) = s.window() else { return false };
        let rows = df.height() as u64;
        let (off, wr) = (s.view.window_offset, s.view.window_rows as u64);
        let last = match s.row_count() {
            Some(t) => t.saturating_sub(1),
            None if rows == wr => u64::MAX, // full window: more rows may follow
            None => (off + rows).saturating_sub(1),
        };
        let target = target.min(last);
        // `disp_scroll_context` rows must be in the window too, unless the
        // window holds the table's first or last row
        let low = if off == 0 { 0 } else { off + ctx as u64 };
        let high =
            if off + rows > last { off + rows } else { (off + rows).saturating_sub(ctx as u64) };
        if (low..high).contains(&target) {
            s.view.row_cursor = (target - off) as usize;
            return true;
        }
        let mut new_off = target.saturating_sub(wr / 2);
        if let Some(t) = s.row_count() {
            new_off = new_off.min(t.saturating_sub(wr));
        }
        if new_off == off {
            return false; // nothing more to load (empty view)
        }
        s.view.window_offset = new_off;
        s.view.row_cursor = (target - new_off) as usize;
        self.spawn_materialize();
        false
    }

    pub(super) fn move_cursor_cols(&mut self, delta: isize) {
        let s = self.sheets.active_mut();
        let Some(df) = s.window() else { return };
        let cols = df.width();
        if cols == 0 {
            return;
        }
        let new =
            (s.view.col_cursor as isize).saturating_add(delta).clamp(0, cols as isize - 1) as usize;
        s.view.col_cursor = new;
    }

    /// `z` and an arrow (VisiData scroll-up …, S-101): the view and the cursor
    /// move `scroll_incr` rows (`down` ±1) or columns (`right` ±1).
    pub(super) fn scroll_view(&mut self, down: i8, right: i8) {
        let n = isize::try_from(self.theme.scroll_incr).unwrap_or(isize::MAX);
        let (rows, cols) = (n.saturating_mul(down.into()), n.saturating_mul(right.into()));
        let page = self.viewport_rows;
        let s = self.sheets.active_mut();
        s.view.col_offset = s.view.col_offset.saturating_add_signed(cols);
        // no blank rows past the last one
        let last = s.window().map_or(0, |df| df.height()).saturating_sub(page);
        let top = s.view.row_offset;
        s.view.row_offset = top.saturating_add_signed(rows).min(last.max(top));
        if rows != 0 {
            self.move_cursor_rows(rows);
        }
        if cols != 0 {
            self.move_cursor_cols(cols);
        }
    }

    /// One screen of data rows. `move_cursor_rows` slides the window when needed.
    pub(super) fn page(&mut self, dir: isize) {
        self.move_cursor_rows(dir * self.viewport_rows.max(1) as isize);
    }

    pub(super) fn goto_bottom(&mut self) {
        self.sheets.active_mut().view.jump_bottom = true;
        self.settle_jump_bottom();
    }

    /// A new `/` `?` `g/` `g?` `z/` `z?` search: remember it, jump to the first hit.
    pub(in crate::app) fn start_search(&mut self, st: SearchState) {
        self.sheets.active_mut().view.search = Some(st);
        self.dispatch_sequence(vec![Action::SearchNext]);
    }

    /// `n` (`reverse` false) / `N`: next hit in the search's direction, or
    /// against it, wrapping. A column search looks in the cursor column. The
    /// first `n` scans the view in a job; later ones reuse its hits while
    /// [`Self::search_key`] holds.
    pub(super) fn search_jump(&mut self, reverse: bool) {
        let s = self.sheets.active();
        let Some(st) = s.view.search.clone() else {
            self.fail("no search; press / first".into());
            return;
        };
        let backward = st.backward != reverse;
        let cur = s.view.window_offset + s.view.row_cursor as u64;
        let cur_col = s.view.col_cursor;
        let none = match st.expr {
            true => format!("no rows where {}", st.pattern),
            false => format!("no match for /{}", st.pattern),
        };
        let key = self.search_key(&st);
        let cached = (self.search_hits.as_ref())
            .filter(|h| h.sheet == self.sheets.active().id && h.key == key)
            .map(|h| h.hits.clone());
        if let Some(hits) = cached {
            match next_hit(&hits, cur, backward) {
                Some((row, col)) => {
                    self.goto_row(row);
                    self.sheets.active_mut().view.col_cursor = col.unwrap_or(cur_col);
                }
                None => self.toast = Some(none),
            }
            return;
        }
        if let Some(job) = self.search_from_preview
            && self.busy.iter().any(|j| j.id == job)
        {
            return; // `on_preview_done` jumps when its hits land
        }
        let columns = self.searched_columns(&st);
        let sheet = self.sheets.active().clone();
        let id = sheet.id;
        self.spawn_job("search", move || {
            let hits: Vec<(u64, Option<usize>)> = if st.expr {
                sheet.expr_hits(&st.pattern)?.into_iter().map(|r| (r, None)).collect()
            } else {
                let hits = sheet
                    .search_hits(&st.pattern, columns.as_deref())
                    .map_err(|e| e.to_string())?;
                hits.into_iter().map(|(r, c)| (r, (!st.keys).then_some(c))).collect()
            };
            let jump = next_hit(&hits, cur, backward).map(|(r, c)| (r, c.unwrap_or(cur_col)));
            let hits = SearchHits { sheet: id, key, hits: std::sync::Arc::new(hits) };
            Ok(JobDone::SearchHits { hits, jump, none })
        });
    }

    /// The columns a search looks in: the key columns (`r`), every visible
    /// column (`g/`, `z/`: `None`), or the cursor column.
    fn searched_columns(&self, st: &SearchState) -> Option<Vec<String>> {
        let s = self.sheets.active();
        if st.keys {
            let visible = self.visible_cols();
            let keys: Vec<String> =
                (s.view.keys.iter()).filter(|k| visible.contains(k)).cloned().collect();
            return Some(match keys.is_empty() {
                true => visible.into_iter().take(1).collect(),
                false => keys,
            });
        }
        if st.all_columns || st.expr {
            return None;
        }
        Some(self.current_column_name().into_iter().collect())
    }

    /// What a search's hits depend on: the search (not its direction), the
    /// columns it looks in, the view's rows (as [`Sheet::scan_stamp`]: edits,
    /// filters, casts, sort) and its column order, which a hit's column
    /// index counts in. Scrolling leaves it as it is.
    pub(in crate::app) fn search_key(&self, st: &SearchState) -> String {
        let s = self.sheets.active();
        let names = self.visible_cols();
        format!(
            "{}|{}|{}|{}|{:?}|{}|{:?}|{:?}",
            st.pattern,
            st.all_columns,
            st.expr,
            st.keys,
            self.searched_columns(st),
            s.count_key(),
            s.view.sort,
            names
        )
    }

    /// Cursor onto visible column `name`, if it is one.
    pub(in crate::app) fn goto_column(&mut self, name: &str) {
        let s = self.sheets.active_mut();
        if let Some(i) = s.view_plan().collect_schema().ok().and_then(|sc| sc.index_of(name)) {
            s.view.col_cursor = i;
        }
    }
}

/// The first hit after row `cur` (`backward`: before it), wrapping around.
fn next_hit(
    hits: &[(u64, Option<usize>)],
    cur: u64,
    backward: bool,
) -> Option<(u64, Option<usize>)> {
    let i = hits.partition_point(|(r, _)| *r <= cur);
    match backward {
        false => hits.get(i).or(hits.first()).copied(),
        true => {
            let before = hits.partition_point(|(r, _)| *r < cur);
            before.checked_sub(1).and_then(|b| hits.get(b)).or(hits.last()).copied()
        }
    }
}
