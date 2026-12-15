//! Keys and prompts: the keymap path, prompt editing, submitting, ex lines.

use super::*;

/// The `*` prompt's `search/replace` as the regex and replacement the
/// replace runs: the first `/` not escaped splits, as VisiData's one-liner;
/// VisiData's `regex_flags` default `I` makes it case-insensitive.
pub(super) fn subst_parts(text: &str) -> (String, String) {
    let mut split = None;
    let mut esc = false;
    for (i, c) in text.char_indices() {
        match c {
            '\\' if !esc => esc = true,
            '/' if !esc => {
                split = Some(i);
                break;
            }
            _ => esc = false,
        }
    }
    let (pattern, replacement) = match split {
        Some(i) => (&text[..i], &text[i + 1..]),
        None => (text, ""),
    };
    let pattern = format!("(?i){}", pattern.replace("\\/", "/"));
    (pattern, crate::exline::vim_backrefs(replacement, true))
}

/// `needle`'s chars appear in `hay` in order.
pub(super) fn subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// `=` input: `name = expr` names the column when `name` is a new column;
/// otherwise the whole text is the expression and names it (VisiData), so
/// `region = 'east'` on a sheet with `region` is a boolean column.
pub(super) fn derive_input(text: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let text = text.trim();
    if let Some((name, expr)) = text.split_once('=') {
        let name = name.trim();
        let plain = !name.is_empty()
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !expr.starts_with('=');
        if plain && !exists(name) && !expr.trim().is_empty() {
            return (name.to_string(), expr.trim().to_string());
        }
    }
    (text.to_string(), text.to_string())
}

pub(super) fn inject_count(actions: Vec<Action>, count: Option<usize>) -> Vec<Action> {
    if count.is_none() {
        return actions;
    }
    actions
        .into_iter()
        .enumerate()
        .map(|(i, a)| if i == 0 { a.with_count(count) } else { a })
        .collect()
}

impl App {
    pub(super) fn on_key(&mut self, key: Key) {
        // Toast lives until the next key — "clear on next action" without a timer.
        self.toast = None;
        self.hint_chord = None;
        if let Some((c, _)) = self.confirm.take() {
            if key.code == KeyCode::Char('y') {
                match c {
                    Confirm::Pop { free } => self.pop_sheet(free),
                    Confirm::Quit => self.quit = true,
                    Confirm::Commit => self.commit_sheet(),
                }
            } else if c == Confirm::Commit {
                self.toast = Some("not committed".into());
            } else {
                self.toast = Some("kept the edits".into());
            }
            return;
        }
        if self.input.is_some() {
            self.on_input_key(key);
            self.refresh_pivot_preview();
            self.refresh_prompt_preview();
            return;
        }
        if self.operator.is_some() {
            self.operator_key(key);
            return;
        }
        if let Some(what) = self.awaiting.take() {
            self.awaited_key(what, key);
            return;
        }
        if self.visual.is_some() && key.code == KeyCode::Esc && self.pending.is_empty() {
            self.visual = None;
            return;
        }
        // Count prefix: digits accumulate when no chord is pending and the digit
        // isn't bound. `0` is bound to goto_leftmost, so it only extends a count.
        if self.pending.is_empty()
            && let KeyCode::Char(c) = key.code
            && let Some(d) = c.to_digit(10)
        {
            let d = d as usize;
            // A bound digit fires (`0`, `vd.bind`) unless a count is underway.
            let unbound = matches!(self.keymap.resolve(Layer::Sheet, &[], key), Dispatch::Miss);
            let accumulate = unbound || self.pending_count.is_some();
            if accumulate {
                let cur = self.pending_count.unwrap_or(0);
                self.pending_count = Some(cur.saturating_mul(10).saturating_add(d));
                return;
            }
        }
        match self.keymap.resolve(Layer::Sheet, &self.pending, key) {
            Dispatch::Fire(actions) => {
                let keys = self.pending.iter().chain([&key]);
                self.last_keys = keys.map(|k| k.to_string()).collect::<Vec<_>>().join("");
                let motion = actions.iter().all(|a| {
                    matches!(
                        a,
                        Action::CursorDown { .. }
                            | Action::CursorUp { .. }
                            | Action::CursorLeft { .. }
                            | Action::CursorRight { .. }
                            | Action::PageDown
                            | Action::PageUp
                    )
                });
                let fired = self.pending.iter().copied().chain([key]).collect();
                self.hint_chord = (!motion).then(|| (self.sheets.active().id, fired));
                self.pending.clear();
                self.pending_candidates.clear();
                let count = self.pending_count.take();
                let actions = inject_count(actions, count);
                self.dispatch_sequence(actions);
            }
            Dispatch::Pending(cands) => {
                if self.pending.is_empty() {
                    self.pending_since = Some(Instant::now());
                }
                self.pending.push(key);
                self.pending_candidates = cands;
                self.which_key_page = 0;
            }
            // `<PgDn>` / `<PgUp>` turn the which-key popup's page (S-63)
            Dispatch::Miss
                if !self.pending.is_empty()
                    && self.which_key_pages > 1
                    && matches!(key.code, KeyCode::PageDown | KeyCode::PageUp) =>
            {
                let n = self.which_key_pages;
                let step = if key.code == KeyCode::PageDown { 1 } else { n - 1 };
                self.which_key_page = (self.which_key_page + step) % n;
            }
            Dispatch::Miss => {
                let mut typed = std::mem::take(&mut self.pending);
                typed.push(key);
                self.pending_candidates.clear();
                self.pending_count = None;
                self.toast =
                    Some(super::hints::no_binding(self.keymap.chords(Layer::Sheet), &typed));
            }
        }
    }

    pub(super) fn on_input_key(&mut self, key: Key) {
        let Some((prompt, line)) = self.input.as_mut() else {
            return;
        };
        // Up/Down walk the prompt's history (S-66 §4), not bound in the keymap
        // to keep the layer clean.
        if let Some(kind) = prompt.spec().history {
            let h = self.histories.get(kind);
            let recalled = match key.code {
                KeyCode::Up => Some(h.prev()),
                KeyCode::Down => Some(h.newer()),
                _ => None,
            };
            if let Some(r) = recalled {
                if let Some(text) = r {
                    line.set(text);
                    self.completion = None; // its word start may lie past the new text
                }
                return;
            }
        }
        self.toast = None;
        if line.is_normal() {
            match key.code {
                KeyCode::Esc => self.cancel_input(),
                KeyCode::Enter => self.submit_input(),
                _ => line.normal_key(key),
            }
            return;
        }
        let ctx = prompt.spec().complete;
        match (ctx, key.code) {
            (Some(ctx), KeyCode::Tab | KeyCode::BackTab) => {
                let back = key.code == KeyCode::BackTab || key.shift;
                return self.tab_complete(ctx, back);
            }
            _ => {
                self.completion = None;
                self.prompt_edited = true;
            }
        }
        let Some((_, line)) = self.input.as_mut() else {
            return;
        };
        if line.edit(key) {
            return;
        }
        match self.keymap.resolve(Layer::Input, &[], key) {
            Dispatch::Fire(actions) => {
                for a in actions {
                    match a {
                        Action::SubmitInput => self.submit_input(),
                        Action::CancelInput => self.cancel_input(),
                        Action::InputBackspace => {
                            if let Some((_, l)) = self.input.as_mut() {
                                l.backspace();
                            }
                        }
                        Action::InputNormal => {
                            if let Some((_, l)) = self.input.as_mut() {
                                l.enter_normal();
                            }
                        }
                        other @ (Action::Lua(_) | Action::ExCommand(_)) => self.dispatch(other),
                        _ => {}
                    }
                }
            }
            _ => {
                if let (KeyCode::Char(c), false) = (key.code, key.ctrl) {
                    line.insert(c);
                }
            }
        }
    }

    /// `<Tab>` / `<S-Tab>` in a prompt (S-63 §5): one candidate replaces the
    /// word; several write their common prefix and open the menu, which the
    /// next `<Tab>`s cycle through. Only with the cursor at the end.
    fn tab_complete(&mut self, ctx: super::complete::Context, back: bool) {
        use super::complete::{Candidate, Context, Sources, candidates, common_prefix};
        let Some((prompt, line)) = self.input.as_mut() else {
            return;
        };
        let prompt = *prompt;
        // `e`: Tab on the untouched prefill lists every value (S-66 §8)
        if matches!(ctx, Context::Values { .. }) && !self.prompt_edited && self.completion.is_none()
        {
            line.set("");
        }
        if let Some(m) = self.completion.as_mut().filter(|m| !m.items.is_empty()) {
            let n = m.items.len();
            let at = match (m.at, back) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
            };
            m.at = Some(at);
            let text = format!("{}{}", &line.text()[..m.start], m.items[at].text);
            line.set(&text);
            return;
        }
        let (before, after) = line.split();
        if !after.is_empty() {
            return;
        }
        let before = before.to_string();
        // `:edit` / `:setcol` complete the current column's values too
        let ex_values = ctx == Context::Ex
            && before.split_whitespace().next().and_then(crate::exline::signature).is_some_and(
                |s| s.arg(1) == Some(crate::exline::Arg::Values) && before.contains(' '),
            );
        let values_col = match ctx {
            Context::Values { .. } => self.values_column(prompt),
            _ if ex_values => self.current_column_name(),
            _ => None,
        };
        if let Some(c) = &values_col {
            self.ensure_values(c);
        }
        let chords = self.keymap.chords(Layer::Sheet);
        // the menu note: a built-in's help, else an action's key and description
        let plugins = self.plugins.as_ref();
        let note_of = |name: &str| -> Option<String> {
            let chord =
                Action::from_name(name).and_then(|a| chords.iter().find(|c| c.run == [a.clone()]));
            let help = match crate::exline::signature(name) {
                Some(s) => s.help(),
                None if chord.is_none() => {
                    return plugins.and_then(|p| p.command_help(name)).map(|h| h.0);
                }
                None => crate::keymap::label(&chord?.desc).to_string(),
            };
            Some(match chord {
                Some(c) => format!("{} · {help}", super::hints::keys_text(&c.on)),
                None => help,
            })
        };
        let mut names: Vec<String> = crate::exline::command_names();
        names.extend(self.plugins.as_ref().map(|p| p.command_names()).unwrap_or_default());
        names.sort();
        names.dedup();
        let commands = names
            .into_iter()
            .map(|n| Candidate { note: note_of(&n).unwrap_or_default(), text: n })
            .collect();
        let columns: Vec<(String, String)> = self
            .sheets
            .active()
            .window()
            .map(|df| {
                let named =
                    |c: &Column| (c.name().to_string(), crate::widget::dtype_badge(c.dtype()));
                df.columns().iter().map(named).collect()
            })
            .unwrap_or_default();
        let partial = values_col.is_some() && self.values.as_ref().is_some_and(|v| !v.full);
        let title = partial.then(|| {
            let n = self.sheets.active().window().map_or(0, |w| w.height());
            format!("(first {n} rows)")
        });
        let lua_error = std::cell::RefCell::new(None::<String>);
        let src = Sources {
            commands,
            columns: &columns,
            sheets: self.sheets.iter().map(|s| s.name.clone()).collect(),
            values: values_col
                .and(self.values.as_ref())
                .map(|v| v.items.clone())
                .unwrap_or_default(),
            current: self.current_column_name(),
            lua_aggregators: plugins
                .map(|p| p.aggregator_list())
                .unwrap_or_default()
                .into_iter()
                .map(|(text, note)| Candidate { text, note })
                .collect(),
            option_value: Box::new(|n| self.option_value(n)),
            lua_arg: Box::new(|cmd, word, index| match plugins?.command_arg(cmd, word, index) {
                Ok(a) => a,
                Err(e) => {
                    lua_error.replace(Some(e));
                    Some(crate::plugins::ArgSpec::Given(Vec::new()))
                }
            }),
        };
        let found = candidates(ctx, &before, &src);
        drop(src); // it borrows `self`
        // a Lua `complete` function failed: say so, open no menu (S-66 §6)
        if let Some(e) = lua_error.take() {
            self.toast = Some(e);
            return;
        }
        let Some((start, items)) = found else {
            return;
        };
        let word = &before[start..];
        let Some((_, line)) = self.input.as_mut() else {
            return;
        };
        match items.as_slice() {
            [] => {
                let what = if ctx == Context::Ex && !before.contains(' ') {
                    "command"
                } else {
                    "completion"
                };
                self.toast = Some(format!("no {what} matches {word:?}"));
            }
            [one] => {
                let space =
                    matches!(ctx, Context::Ex | Context::Aggregators) && !one.text.ends_with('/');
                line.set(&format!(
                    "{}{}{}",
                    &before[..start],
                    one.text,
                    if space { " " } else { "" }
                ));
            }
            many => {
                let prefix = common_prefix(many);
                if prefix.len() > word.len() && prefix.starts_with(word) {
                    line.set(&format!("{}{prefix}", &before[..start]));
                }
                self.completion = Some(super::complete::Menu { start, items, title, at: None });
            }
        }
    }

    /// Keep the `:pivot` preview in step with the ex-line text.
    pub(super) fn refresh_pivot_preview(&mut self) {
        let text = match &self.input {
            Some((Prompt::Ex, line)) => line.text().to_string(),
            _ => {
                self.pivot_preview = None;
                return;
            }
        };
        let rest = match text.trim_start().strip_prefix("pivot") {
            Some(r) if r.is_empty() || r.starts_with(' ') => r.to_string(),
            _ => {
                self.pivot_preview = None;
                return;
            }
        };
        if self.pivot_preview.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        let s = self.sheets.active();
        // the window is gone while a new one loads: the schema still knows
        let columns: Vec<String> = match s.window() {
            Some(df) => df.get_column_names().iter().map(|n| n.to_string()).collect(),
            None => s
                .view_plan()
                .collect_schema()
                .map_or_else(|_| Vec::new(), |sc| sc.iter_names().map(|n| n.to_string()).collect()),
        };
        let hint = |next: &str| {
            format!(
                "{PIVOT_USAGE}\n\nnext: {next}\n\ncolumns: {}\naggs: {}",
                columns.join(", "),
                PIVOT_AGGS
            )
        };
        // S-85: the grammar first; a missing parameter is the next one to type
        let bound = match crate::exline::args::bind_partial(PIVOT_SIG, PIVOT_ARGS, &rest) {
            Ok(b) => b,
            Err(e) => {
                let msg = match e {
                    crate::exline::ExError::Bind { msg, .. } => msg,
                    e => e.to_string(),
                };
                let body = Err(format!("{msg}\n\n{}", hint("a column name")));
                self.pivot_preview = Some(PivotPreview { text, body });
                return;
            }
        };
        let lists: Vec<&[String]> = PIVOT_ARGS.iter().map(|p| bound.list(p)).collect();
        // A half-typed column name (prefix of one, nothing after it yet) as the
        // last positional item isn't an error: its parameter is the next one.
        let tokens = crate::exline::split_args_named(&rest, PIVOT_USAGE).unwrap_or_default();
        let open = !rest.ends_with([' ', ',']) && tokens.last().is_some_and(|(n, _)| n.is_none());
        let last = lists.iter().rposition(|l| !l.is_empty());
        let typing = last.filter(|&i| {
            let item = lists[i].last().map_or("", String::as_str);
            open && !columns.iter().any(|c| c == item)
                && columns.iter().any(|c| c.starts_with(item))
        });
        let complete = lists.iter().enumerate().flat_map(|(i, l)| {
            let n = l.len() - usize::from(typing == Some(i));
            l[..n].iter()
        });
        let unknown = complete.clone().find(|c| !columns.contains(c));
        let next = typing.or_else(|| lists.iter().position(|l| l.is_empty()));
        const NEXT: [&str; 3] = [
            "<index,…>: columns whose values label the rows",
            "<on>: column whose values become new columns",
            "<values>: column to aggregate in each cell",
        ];
        let body = match (next, unknown) {
            (_, Some(c)) => Err(format!("unknown column: {c}\n\n{}", hint("a column name"))),
            (Some(i), _) => Err(hint(NEXT[i])),
            (None, None) => {
                let index = lists[0].to_vec();
                let (on, values) = (lists[1][0].clone(), lists[2][0].clone());
                let agg = bound.one("agg").unwrap_or("sum").to_string();
                let mut sample = s.clone();
                sample.plan = s.view_plan().slice(0, PIVOT_PREVIEW_ROWS);
                sample.state.steps.clear(); // baked into the view, deletes too
                sample.view = Default::default();
                let lua = self.plugins.as_ref().and_then(|p| p.aggregator(&agg));
                let previous = self.pivot_preview.take().map(|p| p.body);
                let job_text = text.clone();
                self.spawn_job("preview", move || {
                    let result = match &lua {
                        Some(a) => lua_pivot(a, &sample, &index, &on, &values)
                            .map(|df| Box::new(preview_sheet(&sample, df))),
                        None => {
                            Sheet::pivot_from(&sample, 0, &index, &on, &values, &agg).map(Box::new)
                        }
                    };
                    Ok(JobDone::PivotPreview { text: job_text, result })
                });
                // Keep showing the last preview until this one lands.
                previous.unwrap_or_else(|| Err("computing…".into()))
            }
        };
        self.pivot_preview = Some(PivotPreview { text, body });
    }

    /// `zU` / redo-input: undo (`undo`), then the last prompt again with its
    /// text, when the change it made is the one just undone.
    pub(super) fn redo_input(&mut self, undo: bool) {
        if undo && !self.sheets.active_mut().time_travel(true) {
            self.toast = Some("nothing to undo".into());
            return;
        }
        if undo {
            self.spawn_materialize();
        }
        let s = self.sheets.active();
        let at = (s.id, s.state.undo.current());
        match self.last_input.clone() {
            Some((id, before, prompt, text)) if (id, before) == at => {
                self.start_input(prompt);
                if let Some((_, line)) = self.input.as_mut() {
                    line.set(&text);
                }
            }
            _ => self.toast = Some("no input to edit: the change didn't come from a prompt".into()),
        }
    }

    pub(super) fn start_input(&mut self, prompt: Prompt) {
        self.input = Some((prompt, LineEdit::default()));
        self.prompt_edited = false;
        let s = self.sheets.active();
        let row = s.view.window_offset + s.view.row_cursor as u64;
        self.prompt_origin = Some((s.id, row, s.view.col_cursor));
        if let Some(super::complete::Context::Values { .. }) = prompt.spec().complete
            && let Some(c) = self.values_column(prompt)
        {
            self.ensure_values(&c);
        }
    }

    /// The column whose values `prompt` completes: the first key column for
    /// `r`, else the current one.
    fn values_column(&self, prompt: Prompt) -> Option<String> {
        match prompt {
            Prompt::SearchKeys => self.sheets.active().view.keys.first().cloned(),
            _ => self.current_column_name(),
        }
    }

    /// The values of `column` for completion (S-66 §4): the loaded window's
    /// at once, the whole view's from a job. Kept while the sheet's state is.
    fn ensure_values(&mut self, column: &str) {
        use super::complete::{ColumnValues, VALUES_MAX};
        let s = self.sheets.active();
        let key = (s.id, s.scan_stamp(), column.to_string());
        if self.values.as_ref().is_some_and(|v| v.key == key) {
            return;
        }
        let window = s.window();
        let items = window
            .and_then(|df| crate::sheet::top_values(df.clone().lazy(), column, VALUES_MAX).ok())
            .unwrap_or_default();
        let loaded = window.map_or(0, |w| w.height() as u64);
        let full = s.view.window_offset == 0 && s.row_count().is_some_and(|n| n <= loaded);
        self.values = Some(ColumnValues { key: key.clone(), items, full });
        if full {
            return;
        }
        let (plan, column) = (s.view_plan(), column.to_string());
        self.spawn_job("values", move || {
            let items = crate::sheet::top_values(plan, &column, VALUES_MAX);
            Ok(JobDone::Values { key, items: items.map_err(|e| e.to_string())? })
        });
    }

    /// Closing a prompt ends its preview and puts the cursor back where the
    /// prompt opened, so `<CR>` acts from there.
    fn end_prompt_preview(&mut self) {
        self.drop_prompt_preview();
        self.restore_prompt_origin();
        self.prompt_origin = None;
        self.completion = None;
    }

    pub(super) fn submit_input(&mut self) {
        self.submitting = true;
        self.submit_prompt();
        self.submitting = false;
    }

    fn submit_prompt(&mut self) {
        self.end_prompt_preview();
        let Some((prompt, line)) = self.input.take() else {
            return;
        };
        let text = line.text().to_string();
        let s = self.sheets.active();
        self.last_input = Some((s.id, s.state.undo.current(), prompt, text.clone()));
        if let Some(kind) = prompt.spec().history {
            self.histories.get(kind).push(&text);
        }
        self.histories.reset_cursors();
        // empty = null for edits
        if text.is_empty()
            && !matches!(
                prompt,
                Prompt::Ex | Prompt::Edit | Prompt::SetCol | Prompt::MacroKey | Prompt::Note
            )
        {
            return;
        }
        let search = matches!(
            prompt,
            Prompt::Search { .. } | Prompt::SearchExpr { .. } | Prompt::SearchKeys
        );
        if let Some(rec) = self.recording.as_mut().filter(|_| search) {
            rec.refused.push("search".into());
            self.toast = Some("not recorded (no ex form): search".into());
        }
        match prompt {
            Prompt::Search { all_columns, backward } => {
                if let Err(e) = regex::Regex::new(&text) {
                    self.toast = Some(format!("bad regex: {e}"));
                    return;
                }
                self.start_search(SearchState {
                    pattern: text,
                    all_columns,
                    backward,
                    ..Default::default()
                });
            }
            Prompt::SearchKeys => {
                self.start_search(SearchState { pattern: text, keys: true, ..Default::default() })
            }
            Prompt::SearchExpr { backward } => self.start_search(SearchState {
                pattern: text,
                backward,
                expr: true,
                ..Default::default()
            }),
            Prompt::Derive => {
                let (name, expr) = derive_input(&text, |n| self.sheets.active().has_column(n));
                self.dispatch_sequence(vec![Action::Derive { name, expr }]);
            }
            Prompt::SelectExpr { unselect } => {
                self.dispatch_sequence(vec![Action::SelectExpr { expr: text, unselect }])
            }
            Prompt::Filter => {
                if let Some(column) = self.current_column_name() {
                    self.dispatch_sequence(vec![Action::SetFilter { column, regex: text }]);
                } else {
                    self.toast = Some("no column to filter".into());
                }
            }
            Prompt::Ex => self.run_ex(&text),
            Prompt::MacroKey => self.finish_macro(&text),
            Prompt::Note => self.dispatch_sequence(vec![Action::SetNote { text }]),
            Prompt::AddCol => self.dispatch_sequence(vec![Action::AddCol { name: text }]),
            Prompt::GoCol => match text.trim().parse::<i64>() {
                Ok(n) => {
                    let w = self.column_names().len() as i64;
                    let s = self.sheets.active_mut();
                    let want = if n < 0 { w + n } else { n };
                    let at = want.clamp(0, (w - 1).max(0));
                    s.view.col_cursor = at as usize;
                    if at != want {
                        self.toast = Some(format!("column {n} out of range; went to {at}"));
                    }
                }
                Err(_) => self.toast = Some(format!("go to column: not a number: {text}")),
            },
            Prompt::Number(ask) => match ask.action(&text) {
                Ok(a) => self.dispatch_sequence(vec![a]),
                Err(e) => self.fail(e),
            },
            Prompt::GoRow => match text.trim().parse::<i64>() {
                Ok(n) => self.dispatch_sequence(vec![Action::GoRow { n }]),
                Err(_) => self.toast = Some(format!("go to row: not a number: {text}")),
            },
            Prompt::GoColRegex => match regex::Regex::new(&text) {
                Ok(re) => {
                    let names = self.column_names();
                    let s = self.sheets.active_mut();
                    let at = s.view.col_cursor;
                    let n = names.len();
                    // after the cursor, wrapping round to it, as VisiData
                    match (1..=n).map(|i| (at + i) % n).find(|&i| re.is_match(&names[i])) {
                        Some(i) => s.view.col_cursor = i,
                        None => self.toast = Some(format!("no column name matches /{text}/")),
                    }
                }
                Err(e) => self.fail(format!("go to column: {e}")),
            },
            Prompt::Slide { left } => match text.trim().parse::<i64>() {
                Ok(n) if n > 0 => {
                    let by = if left { -n } else { n };
                    self.dispatch_sequence(vec![Action::SlideCol { by }]);
                }
                _ => self.toast = Some(format!("slide: not a count: {text}")),
            },
            Prompt::Width { all } => match text.trim().parse::<u16>() {
                Ok(width) if width > 0 => {
                    self.dispatch_sequence(vec![Action::SetWidth { width, all }]);
                }
                _ => self.toast = Some(format!("width: not a width (1 or more): {text}")),
            },
            // VisiData's `regex_flags` default `I`, as the `*` prompt
            Prompt::Capture => {
                self.dispatch_sequence(vec![Action::Capture { pattern: format!("(?i){text}") }])
            }
            Prompt::Subst { mode } => {
                let (pattern, replacement) = subst_parts(&text);
                self.dispatch_sequence(vec![Action::SubstPrompted { pattern, replacement, mode }]);
            }
            Prompt::Select { unselect, all } => {
                self.dispatch_sequence(vec![Action::SelectByRegex { regex: text, unselect, all }])
            }
            Prompt::Rename => self.dispatch_sequence(vec![Action::RenameCol { new_name: text }]),
            Prompt::Diff => {
                let keys = self.sheets.active().view.keys.clone();
                self.dispatch_sequence(vec![Action::Diff { path: text, keys }]);
            }
            Prompt::Edit => self.dispatch_sequence(vec![Action::EditCell { value: text }]),
            Prompt::SetCol => self.dispatch_sequence(vec![Action::SetCol { value: text }]),
            Prompt::SetExpr => self.dispatch_sequence(vec![Action::SetExpr { expr: text }]),
            Prompt::SetCellExpr => self.dispatch_sequence(vec![Action::SetCellExpr { expr: text }]),
            Prompt::CustomDate => {
                let fmt = text.trim().to_string();
                if fmt.is_empty() {
                    return self.fail("z@: a date format, like %d/%m/%Y".into());
                }
                self.dispatch_sequence(vec![Action::TypeCastCustomDate { fmt }])
            }
            Prompt::AddRows => match text.trim().parse() {
                Ok(count) => self.dispatch_sequence(vec![Action::AddRows { count }]),
                Err(_) => self.toast = Some(format!("add rows: {text:?} isn't a number")),
            },
            Prompt::ExpandDepth { all } => match text.trim().parse() {
                Ok(depth) if all => self.dispatch_sequence(vec![Action::ExpandCols { depth }]),
                Ok(depth) => self.dispatch_sequence(vec![Action::ExpandCol { depth }]),
                Err(_) => self.toast = Some(format!("expand depth: {text:?} isn't a number")),
            },
            Prompt::Aggregate { memo, selected } => {
                let names = text;
                self.dispatch_sequence(vec![match (memo, selected) {
                    (true, _) => Action::MemoAggregate { names },
                    (_, true) => Action::AggregateCols { names },
                    _ => Action::AggregateCol { names },
                }]);
            }
        }
    }

    pub(super) fn cancel_input(&mut self) {
        self.end_prompt_preview();
        if let Some((Prompt::MacroKey, _)) = self.input {
            self.toast = Some("still recording; m to stop".into());
        }
        self.input = None;
        self.histories.reset_cursors();
    }

    /// Run an ex command: a built-in or named action, else a `vd.command`.
    pub(super) fn run_ex(&mut self, text: &str) {
        if let Some(r) = crate::exline::ranged(text) {
            match r {
                Ok((rows, cmd)) => self.run_ranged(rows, cmd),
                Err(e) => self.fail(format!("{e}")),
            }
            return;
        }
        match crate::exline::parse(text) {
            Ok(actions) => self.dispatch_sequence(actions),
            Err(crate::exline::ExError::Unknown(name)) => {
                match self.plugins.as_ref().and_then(|p| p.command(&name)) {
                    Some(id) => {
                        let line = text.trim().trim_start_matches(':').trim_start();
                        let args = line[name.len()..].trim().to_string();
                        if !self.replaying
                            && let Some(rec) = self.recording.as_mut()
                        {
                            rec.steps.push(format!(":{line}"));
                        }
                        self.dispatch(Action::LuaCommand { id, args });
                    }
                    None => self.fail(format!("unknown command: :{name}")),
                }
            }
            Err(e) => self.fail(format!("{e}")),
        }
    }
}

/// `:pivot` with a Lua aggregator: Polars builds each cell's value list, Lua
/// reduces it. Runs on a background job; the VM lock is held per cell, so
/// renderers on the UI thread interleave.
/// ponytail: per-cell Lua calls; fine for pivot-sized outputs, slow for millions of cells.
/// Pass each group's values to Lua in one call if a big pivot stalls.
pub(super) fn lua_pivot(
    a: &crate::plugins::Aggregator,
    parent: &Sheet,
    index: &[String],
    on: &str,
    values: &str,
) -> Result<DataFrame, String> {
    use crate::plugins::AggValue;
    let keys: Vec<Expr> = index.iter().map(|c| col(c.as_str())).chain([col(on)]).collect();
    let groups = parent
        .view_plan()
        .group_by_stable(keys)
        .agg([col(values)])
        .collect()
        .map_err(|e| e.to_string())?;
    let lists = groups.column(values).and_then(|c| c.list().cloned()).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(lists.len());
    for cell in lists.series_iter() {
        let cell = cell.unwrap_or_else(|| Series::new_empty("v".into(), &DataType::Null));
        out.push(a.call(&cell).map_err(|e| e.to_string())?);
    }
    let agg_col = if out.iter().all(|v| !matches!(v, AggValue::Text(_))) {
        let nums: Vec<Option<f64>> = out
            .iter()
            .map(|v| match v {
                AggValue::Num(n) => Some(*n),
                _ => None,
            })
            .collect();
        Column::new(values.into(), nums)
    } else {
        let texts: Vec<Option<String>> = out
            .iter()
            .map(|v| match v {
                AggValue::Num(n) => Some(n.to_string()),
                AggValue::Text(t) => Some(t.clone()),
                AggValue::Null => None,
            })
            .collect();
        Column::new(values.into(), texts)
    };
    let mut long = Vec::new();
    for c in index.iter().map(String::as_str).chain([on]) {
        long.push(groups.column(c).map_err(|e| e.to_string())?.clone());
    }
    long.push(agg_col);
    let long = DataFrame::new_infer_height(long).map_err(|e| e.to_string())?;
    crate::sheet::pivot_df(&long, on, index, values, element().first()).map_err(|e| e.to_string())
}
