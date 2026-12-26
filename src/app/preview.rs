//! Prompt previews (S-63 §6): what `<CR>` would do, shown while typing.
//! A preview never changes the sheet's data and never adds an undo step. A
//! search preview moves the cursor; `<Esc>` and `<CR>` put it back first.

use super::*;
use polars::prelude::{IntoLazy, len};

/// The preview of the prompt text `text`.
#[derive(Debug)]
pub(super) struct PromptPreview {
    pub text: String,
    /// The note after the prompt text; `None` while its job runs.
    pub note: Option<String>,
    job: Option<u64>,
}

impl PromptPreview {
    pub(super) fn job(&self) -> Option<u64> {
        self.job
    }

    /// What the status line shows after the prompt text: the note, `…`
    /// while its job runs, else nothing.
    pub(super) fn shown(&self) -> Option<&str> {
        self.note.as_deref().or(self.job.map(|_| "…"))
    }
}

impl App {
    /// Keep the preview in step with the prompt text. A cancelled job's scan
    /// still runs to its end on the blocking pool, so at most one scan runs:
    /// a new text while one runs waits for it, then scans (`on_preview_done`).
    pub(super) fn refresh_prompt_preview(&mut self) {
        let Some((prompt, line)) = &self.prompt.input else {
            self.prompt.preview = None;
            return;
        };
        let (prompt, mut text) = (*prompt, line.text().to_string());
        use super::prompts::Preview;
        let preview = prompt.spec().preview;
        if preview == Some(Preview::Aggregate) {
            // the names a blank has finished: typing inside one scans nothing (S-66 §8)
            text.truncate(text.rfind(char::is_whitespace).unwrap_or(0));
        }
        if self.prompt.preview.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        let scans = matches!(preview, Some(Preview::Scan | Preview::Aggregate));
        let running = self.prompt.preview.as_ref().and_then(|p| p.job);
        if let Some(job) = running.filter(|_| scans && !text.is_empty()) {
            self.restore_prompt_origin();
            self.prompt.preview = Some(PromptPreview { text, note: None, job: Some(job) });
            return;
        }
        self.drop_prompt_preview();
        self.restore_prompt_origin();
        if text.is_empty() {
            return;
        }
        let note = match preview {
            Some(Preview::ExUsage) => self.ex_usage(&text),
            Some(Preview::GoCol) => self.preview_go_col(&text),
            Some(Preview::Expr) => Some(self.preview_expr(prompt, &text)),
            Some(Preview::Subst) => self.preview_subst(&text),
            Some(Preview::Capture) => self.preview_capture(&text),
            Some(Preview::Scan | Preview::Aggregate) => {
                return self.start_preview_scan(prompt, text);
            }
            Some(Preview::GoColNumber) => self.preview_go_col_number(&text),
            Some(Preview::NameTaken) => self.preview_name_taken(prompt, &text),
            Some(Preview::Slide) => self.preview_slide(prompt, &text),
            Some(Preview::SetCount) => Some(match self.sheets.active().view.selected.len() {
                0 => "no rows selected".to_string(),
                n => format!("would set {} rows", grouped(n as u64)),
            }),
            Some(Preview::ExpandCount) => self.preview_expand(prompt, &text),
            Some(Preview::PathExists) => {
                (!std::path::Path::new(text.trim()).exists()).then(|| "no such file".into())
            }
            Some(Preview::MacroKey) => self.preview_macro_key(&text),
            None => None,
        };
        self.prompt.preview = Some(PromptPreview { text, note, job: None });
    }

    fn start_preview_scan(&mut self, prompt: Prompt, text: String) {
        let (note, job) = match self.spawn_preview_job(prompt, &text) {
            Ok(id) => (None, Some(id)),
            Err(e) => (Some(e), None),
        };
        self.prompt.preview = Some(PromptPreview { text, note, job });
    }

    /// A finished preview job for `text`. If the prompt text changed while
    /// it ran, the result is stale: the scan for the new text starts.
    pub(super) fn on_preview_done(
        &mut self,
        text: String,
        note: String,
        jump: Option<(u64, usize)>,
        hits: Option<SearchHits>,
    ) {
        // kept only if the sheet still shows what the scan read
        let st = self.sheets.active().view.search.clone();
        let current = |h: &SearchHits| h.sheet == self.sheets.active().id;
        if let Some(h) = hits.filter(|h| current(h)) {
            let submitted = st.is_some_and(|st| self.search_key(&st) == h.key);
            let typed = self.prompt.preview.as_ref().is_some_and(|p| p.text == text);
            if submitted || typed {
                self.search_hits = Some(h);
            }
        }
        if self.search_from_preview.take().is_some() && self.prompt.preview.is_none() {
            self.dispatch_sequence(vec![Action::SearchNext]);
            return;
        }
        let Some(p) = self.prompt.preview.as_mut() else { return };
        if p.text != text {
            if p.job.is_some()
                && let Some((prompt, _)) = self.prompt.input
            {
                let latest = p.text.clone();
                self.start_preview_scan(prompt, latest);
            }
            return;
        }
        p.note = Some(note);
        p.job = None;
        if let Some((row, col)) = jump {
            self.goto_row(row);
            self.sheets.active_mut().view.col_cursor = col;
        }
    }

    /// The cursor where the prompt opened, saved by `start_input`.
    pub(super) fn restore_prompt_origin(&mut self) {
        let Some((sheet, row, col)) = self.prompt.origin else { return };
        if self.sheets.active().id != sheet {
            return;
        }
        let s = self.sheets.active();
        if s.view.window_offset + s.view.row_cursor as u64 != row {
            self.goto_row(row);
        }
        self.sheets.active_mut().view.col_cursor = col;
    }

    /// No preview; its job, if one runs, is cancelled.
    pub(super) fn drop_prompt_preview(&mut self) {
        let Some(id) = self.prompt.preview.take().and_then(|p| p.job) else { return };
        if let Some(i) = self.busy.iter().position(|j| j.id == id) {
            self.busy.remove(i).abort.abort();
        }
    }

    /// Search, select and filter previews scan the whole view in a job:
    /// its id, or why the text can't run.
    fn spawn_preview_job(&mut self, prompt: Prompt, text: &str) -> Result<u64, String> {
        let s = self.sheets.active();
        let sheet = s.clone();
        let cur = s.view.window_offset + s.view.row_cursor as u64;
        let cur_col = s.view.col_cursor;
        let column = self.current_column_name();
        let visible = self.visible_cols();
        let total = s.row_count();
        let text = text.to_string();
        let pattern = match prompt {
            Prompt::SearchExpr { .. } | Prompt::SelectExpr { .. } => self.with_memos(&text),
            _ => text.clone(),
        };
        let regex_ok =
            |p: &str| regex::Regex::new(p).map(|_| ()).map_err(|e| format!("bad regex: {e}"));
        let bad = match prompt {
            Prompt::Search { .. } | Prompt::Select { .. } | Prompt::Filter => regex_ok(&text).err(),
            Prompt::Aggregate { .. } => {
                let c = column.clone().unwrap_or_default();
                sheet.aggregator_names(&c, &text).err()
            }
            _ => None,
        };
        if let Some(e) = bad {
            return Err(e);
        }
        // the key `<CR>` gives this search, so its hits serve it
        let key = match prompt {
            Prompt::Search { all_columns, backward } => {
                let st = SearchState {
                    pattern: text.clone(),
                    all_columns,
                    backward,
                    ..Default::default()
                };
                Some(self.search_key(&st))
            }
            Prompt::SearchExpr { backward } => {
                let st = SearchState {
                    pattern: pattern.clone(),
                    backward,
                    expr: true,
                    ..Default::default()
                };
                Some(self.search_key(&st))
            }
            _ => None,
        };
        let id = sheet.id;
        let cached = move |hits: Vec<(u64, Option<usize>)>| {
            key.map(|key| SearchHits { sheet: id, key, hits: std::sync::Arc::new(hits) })
        };
        self.spawn_job("preview", move || {
            let mut found = None;
            // an error is the note, not a failed job: it would toast
            let run = || -> Result<(String, Option<(u64, usize)>), String> {
                Ok(match prompt {
                    Prompt::Search { all_columns, backward } => {
                        let columns =
                            (!all_columns).then(|| column.into_iter().collect::<Vec<_>>());
                        let hits = sheet
                            .search_hits(&pattern, columns.as_deref())
                            .map_err(|e| e.to_string())?;
                        found = cached(hits.iter().map(|&(r, c)| (r, Some(c))).collect());
                        first_hit(hits, cur, backward)
                    }
                    Prompt::SearchExpr { backward } => {
                        let rows = sheet.expr_hits(&pattern)?;
                        found = cached(rows.iter().map(|&r| (r, None)).collect());
                        first_hit(rows.into_iter().map(|r| (r, cur_col)).collect(), cur, backward)
                    }
                    Prompt::Select { unselect, all } => {
                        let columns = if all { visible } else { column.into_iter().collect() };
                        let n = sheet
                            .rids_matching_any(&columns, &pattern)
                            .map_err(|e| e.to_string())?
                            .len();
                        (would(unselect, n), None)
                    }
                    Prompt::SelectExpr { unselect } => {
                        (would(unselect, sheet.rids_where(&pattern)?.len()), None)
                    }
                    Prompt::Filter => {
                        let mut kept = sheet;
                        let column = column.unwrap_or_default();
                        kept.view.filter =
                            Some(crate::sheet::FilterState { column, regex: pattern });
                        let df = kept
                            .view_plan()
                            .select([len()])
                            .collect()
                            .map_err(|e| e.to_string())?;
                        let n = df
                            .column("len")
                            .ok()
                            .and_then(|c| c.get(0).ok()?.extract::<u64>())
                            .unwrap_or(0);
                        let of = total.map_or(String::new(), |t| format!(" of {}", grouped(t)));
                        (format!("would keep {}{of}", grouped(n)), None)
                    }
                    Prompt::Aggregate { .. } => {
                        let mut s = sheet;
                        let column = column.unwrap_or_default();
                        let names = s.aggregator_names(&column, &pattern)?;
                        s.view.aggregators =
                            names.into_iter().map(|a| (column.clone(), a)).collect();
                        let rows = s.footer_totals().map_err(|e| e.to_string())?;
                        let shown = rows.iter().filter_map(|(name, cells)| {
                            let (_, v) = cells.iter().find(|(c, _)| *c == column)?;
                            Some(format!("{name} = {v}"))
                        });
                        (shown.collect::<Vec<_>>().join(" · "), None)
                    }
                    _ => (String::new(), None),
                })
            };
            let (note, jump) =
                run().unwrap_or_else(|e| (e.lines().next().unwrap_or_default().to_string(), None));
            Ok(JobDone::Preview { text, note, jump, hits: found })
        });
        Ok(self.next_job)
    }

    /// `zc`: the cursor moves to that column, as `<CR>` would.
    fn preview_go_col_number(&mut self, text: &str) -> Option<String> {
        let Ok(n) = text.trim().parse::<i64>() else {
            return Some("not a number".into());
        };
        let w = self.column_names().len() as i64;
        let want = if n < 0 { w + n } else { n };
        let at = want.clamp(0, (w - 1).max(0));
        self.sheets.active_mut().view.col_cursor = at as usize;
        (at != want).then(|| format!("out of range: goes to {at}"))
    }

    /// `^`, `za`: another column has that name already.
    fn preview_name_taken(&self, prompt: Prompt, text: &str) -> Option<String> {
        let current = self.current_column_name();
        let other = |c: &String| prompt == Prompt::AddCol || Some(c) != current.as_ref();
        let taken = self.column_names().iter().any(|c| c == text.trim() && other(c));
        taken.then(|| format!("a column named {:?} exists", text.trim()))
    }

    /// `zH` `zL`: the column's place after the slide.
    fn preview_slide(&self, prompt: Prompt, text: &str) -> Option<String> {
        let Ok(n) = text.trim().parse::<usize>() else {
            return Some("not a count".into());
        };
        let names = self.column_names();
        let at = self.sheets.active().view.col_cursor;
        Some(match prompt {
            Prompt::Slide { left: true } if at == 0 => "first already".into(),
            Prompt::Slide { left: true } => format!("→ before {}", names[at.saturating_sub(n)]),
            _ if at + 1 >= names.len() => "last already".into(),
            _ => format!("→ after {}", names[(at + n).min(names.len() - 1)]),
        })
    }

    /// `z(` `gz(`: how many columns the structs expand into, from the schema.
    fn preview_expand(&self, prompt: Prompt, text: &str) -> Option<String> {
        let Ok(depth) = text.trim().parse::<usize>() else {
            return Some("not a number".into());
        };
        let df = self.sheets.active().window()?;
        let cols: Vec<String> = match prompt {
            Prompt::ExpandDepth { all: true } => self.visible_cols(),
            _ => self.current_column_name().into_iter().collect(),
        };
        let n: usize =
            cols.iter().filter_map(|c| struct_leaves(df.column(c).ok()?.dtype(), depth)).sum();
        (n > 0).then(|| format!("→ {n} columns"))
    }

    /// `m`: what the key runs now, when it runs something.
    fn preview_macro_key(&self, text: &str) -> Option<String> {
        let keys: Vec<crate::key::Key> =
            text.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
        let chords = self.keymap.chords(Layer::Sheet);
        let c = chords.iter().rev().find(|c| c.on == keys)?;
        Some(format!("replaces {} on {}", crate::keymap::label(&c.desc), text.trim()))
    }

    /// The usage of the `:` command typed so far, when it doesn't parse yet.
    fn ex_usage(&self, text: &str) -> Option<String> {
        if super::command_preview::covers(text) {
            return None; // the preview panel (S-86)
        }
        // `:cmd ` with no argument yet: what the command takes (S-66 §4)
        let (cmd, rest) = text.trim_start().split_once(' ').unwrap_or((text.trim(), ""));
        let at_args = text.ends_with(' ') && rest.trim().is_empty();
        let sig = crate::exline::signature(cmd).filter(|s| !s.args.is_empty() && at_args);
        if let Some(s) = sig {
            return Some(format!("{} — {}", s.usage, s.help()));
        }
        // `:set name`: its value now, where that came from, and its help
        let name = rest.trim();
        let opt = crate::options::OPTIONS.iter().find(|o| o.name == name);
        if let Some(o) = opt.filter(|_| cmd == "set") {
            let from = self.plugins.as_ref().and_then(|p| p.options().from.get(name).cloned());
            let from = from.unwrap_or_else(|| "default".into());
            let now = self.option_value(name);
            return Some(format!(
                "now {now:?} (default {:?}, from {from}) — {}",
                o.default, o.help
            ));
        }
        // a `vd.command` that gave a usage (S-66 §6)
        let lua = self.plugins.as_ref().and_then(|p| p.command_help(cmd));
        if let Some((help, usage)) = lua.filter(|(_, u)| !u.is_empty() && at_args) {
            return Some(if help.is_empty() { usage } else { format!("{usage} — {help}") });
        }
        match crate::exline::parse(text) {
            Err(crate::exline::ExError::Usage(u)) => Some(u.to_string()),
            Err(e @ crate::exline::ExError::Bind { .. }) => Some(e.to_string()),
            _ => None,
        }
    }

    /// `c`: the cursor moves to the first column whose name matches.
    fn preview_go_col(&mut self, text: &str) -> Option<String> {
        let re = match regex::Regex::new(text) {
            Ok(re) => re,
            Err(e) => return Some(format!("bad regex: {e}")),
        };
        (!self.goto_matching_col(&re)).then(|| "no column name matches".into())
    }

    /// The cursor moves to the next column whose name matches `re`: after the
    /// cursor, wrapping round to it, as VisiData. False when none does.
    pub(super) fn goto_matching_col(&mut self, re: &regex::Regex) -> bool {
        let names = self.column_names();
        let view = &mut self.sheets.active_mut().view;
        let (at, n) = (view.col_cursor, names.len());
        let found = (1..=n).map(|i| (at + i) % n).find(|&i| re.is_match(&names[i]));
        view.col_cursor = found.unwrap_or(at);
        found.is_some()
    }

    /// `=` and `g=`: the expression's values for the rows on screen.
    fn preview_expr(&self, prompt: Prompt, text: &str) -> String {
        let s = self.sheets.active();
        let expr = match prompt {
            Prompt::Derive => {
                super::input::derive_input(text, |n| self.column_names().iter().any(|c| c == n)).1
            }
            _ => text.to_string(),
        };
        let expr = self.with_memos(&expr);
        let Some(df) = s.window() else { return String::new() };
        let from = s.view.row_cursor.min(df.height().saturating_sub(1));
        let rows = df.slice(from as i64, 5);
        let out = crate::sqlexpr::parse_on(&expr, rows.schema())
            .and_then(|e| rows.lazy().select([e.alias("__vdrs_preview")]).collect());
        match out {
            Ok(out) => match out.column("__vdrs_preview") {
                Ok(c) => {
                    let values: Vec<String> = (0..c.len())
                        .filter_map(|i| c.get(i).ok())
                        .map(|v| crate::sheet::any_text(&v))
                        .collect();
                    let more = if df.height() > from + 5 { ", …" } else { "" };
                    format!(
                        "→ {}{more} ({})",
                        values.join(", "),
                        crate::sheet::dtype_badge(c.dtype())
                    )
                }
                Err(e) => e.to_string(),
            },
            Err(e) => crate::sqlexpr::explain(&expr, &e),
        }
    }

    /// `*`: the cursor cell before and after the replace.
    fn preview_subst(&self, text: &str) -> Option<String> {
        let (pattern, replacement) = super::input::subst_parts(text);
        let re = match regex::Regex::new(&pattern) {
            Ok(re) => re,
            Err(e) => return Some(format!("bad regex: {e}")),
        };
        let cell = self.cursor_text()?;
        let new = re.replace_all(&cell, replacement.as_str());
        Some(format!("{cell} → {new}"))
    }

    /// `;`: the cursor cell's capture groups.
    fn preview_capture(&self, text: &str) -> Option<String> {
        let re = match regex::Regex::new(&format!("(?i){text}")) {
            Ok(re) => re,
            Err(e) => return Some(format!("bad regex: {e}")),
        };
        let cell = self.cursor_text()?;
        Some(match re.captures(&cell) {
            None => format!("no match in {cell:?}"),
            Some(c) => {
                let groups: Vec<&str> =
                    c.iter().skip(1).map(|m| m.map_or("", |m| m.as_str())).collect();
                format!("→ {}", groups.join(" | "))
            }
        })
    }

    /// The cursor cell as text.
    fn cursor_text(&self) -> Option<String> {
        let v = self.sheets.active().cursor_value(&self.current_column_name()?)?;
        Some(if v.is_null() { String::new() } else { crate::sheet::any_text(&v) })
    }
}

/// `match 3 of 120` and the first hit after `cur` in the search's direction.
fn first_hit(hits: Vec<(u64, usize)>, cur: u64, backward: bool) -> (String, Option<(u64, usize)>) {
    let at = match backward {
        true => hits.iter().rposition(|(r, _)| *r < cur).or(hits.len().checked_sub(1)),
        false => hits.iter().position(|(r, _)| *r > cur).or((!hits.is_empty()).then_some(0)),
    };
    match at {
        Some(i) => (format!("match {} of {}", i + 1, grouped(hits.len() as u64)), Some(hits[i])),
        None => ("no match".into(), None),
    }
}

fn would(unselect: bool, n: usize) -> String {
    let verb = if unselect { "unselect" } else { "select" };
    format!("would {verb} {}", grouped(n as u64))
}

/// The columns a struct of type `dt` expands into, `depth` levels deep (0:
/// all the way); `None` for any other type.
fn struct_leaves(dt: &polars::prelude::DataType, depth: usize) -> Option<usize> {
    let polars::prelude::DataType::Struct(fields) = dt else { return None };
    let deeper = |f: &polars::prelude::Field| match depth {
        1 => 1,
        d => struct_leaves(f.dtype(), d.saturating_sub(1)).unwrap_or(1),
    };
    Some(fields.iter().map(deeper).sum())
}
