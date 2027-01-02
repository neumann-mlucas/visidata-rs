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
                    Confirm::Sibling { next } => self.open_sibling(next),
                    Confirm::Commit => self.commit_sheet(),
                    Confirm::Overwrite { path, what } => match what {
                        SaveWhat::Sheet => self.save_active(&path, true),
                        SaveWhat::All | SaveWhat::Selected => self.save_all(&path, what, true),
                        SaveWhat::Cols { keys } => {
                            let _ = self.save_cols(&path, keys, true);
                        }
                        SaveWhat::CommandLog => self.save_command_log(&path, true),
                    },
                    Confirm::Reload => self.reload_rows(true),
                    Confirm::ReloadSelected => self.reload_selected(true),
                    Confirm::Shell { command, delay_ms } => self.run_shell(&command, delay_ms),
                }
            } else if let Confirm::Shell { .. } = c {
                // stops a script: its next steps may need the column
                self.fail("addcol-shell: not run".into());
            } else if c == Confirm::Commit {
                self.toast = Some("not committed".into());
            } else if let Confirm::Overwrite { .. } = c {
                self.toast = Some("not saved".into());
            } else {
                // a guarded sheet asks without edits
                let edited = self.unsaved_edits() > 0;
                self.toast = Some(if edited { "kept the edits" } else { "kept open" }.into());
            }
            return;
        }
        if self.prompt.input.is_some() {
            self.on_input_key(key);
            // a recalled line is whole: only typing opens the menu
            if !matches!(key.code, KeyCode::Up | KeyCode::Down) {
                self.refresh_command_menu();
            }
            self.refresh_command_preview();
            self.refresh_prompt_preview();
            return;
        }
        if self.vim.operator.is_some() {
            self.operator_key(key);
            return;
        }
        if let Some(what) = self.vim.awaiting.take() {
            self.awaited_key(what, key);
            return;
        }
        if self.vim.visual.is_some() && key.code == KeyCode::Esc && self.pending.keys.is_empty() {
            self.vim.visual = None;
            return;
        }
        // Count prefix: digits accumulate when no chord is pending and the digit
        // isn't bound. `0` is bound to goto_leftmost, so it only extends a count.
        // A plot has no counts: an unbound digit hides or shows that series.
        if self.pending.keys.is_empty()
            && let KeyCode::Char(c) = key.code
            && let Some(d) = c.to_digit(10)
        {
            let d = d as usize;
            // A bound digit fires (`0`, `vd.bind`) unless a count is underway.
            let unbound = matches!(self.keymap.resolve(Layer::Sheet, &[], key), Dispatch::Miss);
            if self.sheets.active().state.plot.is_some() {
                self.pending.count = None;
                if unbound && d > 0 {
                    self.last_keys = key.to_string();
                    let toggle = crate::action::PlotCmd::Toggle(d as u8);
                    self.dispatch_sequence(vec![Action::OnPlot(toggle)]);
                    return;
                }
            } else if unbound || self.pending.count.is_some() {
                self.pending.push_digit(d);
                return;
            }
        }
        match self.keymap.resolve(Layer::Sheet, &self.pending.keys, key) {
            Dispatch::Fire(actions) => {
                let (fired, count) = self.pending.finish(key);
                self.last_keys = keys_text(&fired, "");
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
                self.hint_chord = (!motion).then(|| (self.sheets.active().id, fired));
                let actions = inject_count(actions, count);
                self.dispatch_sequence(actions);
            }
            Dispatch::Pending(cands) => {
                self.pending.push(key, cands);
            }
            Dispatch::Miss => {
                if self.pending.turn_page(key) {
                    return;
                }
                let (typed, _) = self.pending.finish(key);
                self.toast =
                    Some(super::hints::no_binding(self.keymap.chords(Layer::Sheet), &typed));
            }
        }
    }

    pub(super) fn on_input_key(&mut self, key: Key) {
        let Some((prompt, line)) = self.prompt.input.as_mut() else {
            return;
        };
        // Up/Down walk the prompt's history (S-66 §4), not bound in the keymap
        // to keep the layer clean.
        if let Some(kind) = prompt.spec().history {
            let h = self.prompt.histories.get(kind);
            let recalled = match key.code {
                KeyCode::Up => Some(h.prev()),
                KeyCode::Down => Some(h.newer()),
                _ => None,
            };
            if let Some(r) = recalled {
                if let Some(text) = r {
                    line.set(text);
                    self.prompt.completion = None; // its word start may lie past the new text
                }
                return;
            }
        }
        self.toast = None;
        if line.is_normal() {
            match key.code {
                KeyCode::Esc => self.cancel_input(),
                KeyCode::Char('c') if key.ctrl => self.cancel_input(),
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
                self.prompt.completion = None;
                self.prompt.edited = true;
            }
        }
        let Some((_, line)) = self.prompt.input.as_mut() else {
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
                            if let Some((_, l)) = self.prompt.input.as_mut() {
                                l.backspace();
                            }
                        }
                        Action::InputNormal => {
                            if let Some((_, l)) = self.prompt.input.as_mut() {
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

    /// Every command `:` takes, by name, with its menu note (keys, help) and
    /// its whole text.
    pub(super) fn commands(&self) -> Vec<super::complete::Command> {
        use super::complete::{Candidate, Command};
        let chords = self.keymap.chords(Layer::Sheet);
        let lua = self.plugins.as_ref().map(|p| p.command_names()).unwrap_or_default();
        let mut names: Vec<String> =
            crate::exline::command_names().into_iter().chain(lua).collect();
        names.sort();
        names.dedup();
        let command = |name: String| {
            // `:quit` closes a sheet, the action of that name every sheet
            let runs =
                |a: &Action| crate::exline::parse(&name).map_or(true, |run| run == [a.clone()]);
            let action = Action::from_name(&name).filter(runs);
            let chord = action.and_then(|a| chords.iter().find(|c| c.run == [a.clone()]));
            let about = self.command_about(&name).map(|(_, about)| about).unwrap_or_default();
            // a key tells more apart than a Lua help, which is short already
            let help = match crate::exline::signature(&name).is_some() || chord.is_some() {
                true => crate::keymap::label(&about),
                false => &about,
            };
            let note = match chord {
                Some(c) => format!("{} · {help}", super::hints::keys_text(&c.on)),
                None => help.to_string(),
            };
            Command { item: Candidate { text: name, note }, about }
        };
        names.into_iter().map(command).collect()
    }

    /// The usage of command `name` and what it does: a built-in's text, a
    /// key's description or a Lua command's help.
    pub(super) fn command_about(&self, name: &str) -> Option<(String, String)> {
        let plain = |text: &str| crate::keymap::plain(text).into_owned();
        if let Some(s) = crate::exline::signature(name) {
            return Some((s.usage.into(), plain(s.text)));
        }
        let usage = format!(":{name}");
        if let Some(action) = Action::from_name(name) {
            let chords = self.keymap.chords(Layer::Sheet);
            let chord = chords.iter().find(|c| c.run == [action.clone()]);
            let about = chord.map(|c| plain(&c.desc)).or_else(|| Some(Action::about(name)?.into()));
            return Some((usage, about.unwrap_or_default()));
        }
        let (help, takes) = self.plugins.as_ref()?.command_help(name)?;
        Some((if takes.is_empty() { usage } else { takes }, help))
    }

    /// Lists the commands that fit the name being typed on the `:` line
    /// (S-114, option `command_menu`), unless a menu is open.
    pub(super) fn refresh_command_menu(&mut self) {
        use super::complete::{Menu, command_menu};
        if !self.theme.command_menu || self.prompt.completion.is_some() {
            return;
        }
        let Some((Prompt::Ex, line)) = &self.prompt.input else { return };
        let (word, after) = line.split();
        // a line number or a range is no name
        let name =
            word.starts_with(|c: char| c.is_alphabetic()) && !word.contains(char::is_whitespace);
        if line.is_normal() || !after.is_empty() || !name {
            return;
        }
        let items = command_menu(&self.commands(), word);
        let done = matches!(items.as_slice(), [one] if one.text == word);
        if !items.is_empty() && !done {
            self.prompt.completion =
                Some(Menu { start: 0, items, title: None, at: None, auto: true });
        }
    }

    /// `<Tab>` / `<S-Tab>` in a prompt (S-63 §5): one candidate replaces the
    /// word; several write their common prefix and open the menu, which the
    /// next `<Tab>`s cycle through. Only with the cursor at the end.
    fn tab_complete(&mut self, ctx: super::complete::Context, back: bool) {
        use super::complete::{Candidate, Context, Menu, Sources, candidates, common_prefix};
        let Some((prompt, line)) = self.prompt.input.as_mut() else {
            return;
        };
        let prompt = *prompt;
        // `e`: Tab on the untouched prefill lists every value (S-66 §8)
        if matches!(ctx, Context::Values { .. })
            && !self.prompt.edited
            && self.prompt.completion.is_none()
        {
            line.set("");
        }
        // a menu that opened by itself: the first Tab still completes the name
        let typed = self.prompt.completion.take_if(|m| m.auto && m.at.is_none());
        if let Some(m) = self.prompt.completion.as_mut().filter(|m| !m.items.is_empty()) {
            m.step(line, back);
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
        let commands = match ctx {
            Context::Ex => self.commands(),
            _ => Vec::new(),
        };
        let plugins = self.plugins.as_ref();
        let columns: Vec<(String, String)> = self
            .sheets
            .active()
            .window()
            .map(|df| {
                let named =
                    |c: &Column| (c.name().to_string(), crate::sheet::dtype_badge(c.dtype()));
                df.columns().iter().map(named).collect()
            })
            .unwrap_or_default();
        let partial = values_col.is_some() && self.prompt.values.as_ref().is_some_and(|v| !v.full);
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
                .and(self.prompt.values.as_ref())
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
            colorschemes: Box::new(move || match plugins {
                Some(p) => p.colorschemes(),
                None => crate::theme::builtin_names().map(String::from).collect(),
            }),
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
            self.fail(e);
            return;
        }
        let Some((start, items)) = found else {
            return;
        };
        let word = &before[start..];
        let Some((_, line)) = self.prompt.input.as_mut() else {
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
                let longer = prefix.len() > word.len() && prefix.starts_with(word);
                if longer {
                    line.set(&format!("{}{prefix}", &before[..start]));
                }
                self.prompt.completion = match typed {
                    // the menu is on screen already: Tab takes its first item
                    Some(mut menu) if !longer => {
                        menu.step(line, back);
                        Some(menu)
                    }
                    _ => Some(Menu { start, items, title, at: None, auto: false }),
                };
            }
        }
    }

    /// `zU` / redo-input: undo (`undo`), then the last prompt again with its
    /// text, when the change it made is the one just undone.
    pub(super) fn redo_input(&mut self, undo: bool) {
        if undo && !self.sheets.active_mut().time_travel(true) {
            self.fail("nothing to undo".into());
            return;
        }
        if undo {
            self.spawn_materialize();
        }
        let s = self.sheets.active();
        let at = (s.id, s.state.undo.current());
        match self.prompt.last.clone() {
            Some((id, before, prompt, text)) if (id, before) == at => {
                self.start_input_with(prompt, &text);
            }
            _ => self.fail("no input to edit: the change didn't come from a prompt".into()),
        }
    }

    /// `theme-input`: `:set theme ` with the colorschemes listed, as
    /// VisiData's list to pick from.
    pub(super) fn theme_input(&mut self) {
        self.start_input_with(Prompt::Ex, "set theme ");
        if let Some(ctx) = Prompt::Ex.spec().complete {
            self.tab_complete(ctx, false);
        }
    }

    /// [`Self::start_input`] with `text` typed already.
    pub(super) fn start_input_with(&mut self, prompt: Prompt, text: &str) {
        self.start_input(prompt);
        if let Some((_, line)) = &mut self.prompt.input {
            line.set(text);
        }
        self.refresh_command_preview();
    }

    /// [`Self::start_input`] for a command that edits: a sheet that takes no
    /// edits says so before anything is typed.
    pub(super) fn start_edit_prompt(&mut self, prompt: Prompt) {
        match self.sheets.active().editable() {
            Ok(()) => self.start_input(prompt),
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn start_input(&mut self, prompt: Prompt) {
        self.prompt.input = Some((prompt, LineEdit::default()));
        self.prompt.edited = false;
        let s = self.sheets.active();
        let row = s.view.window_offset + s.view.row_cursor as u64;
        self.prompt.origin = Some((s.id, row, s.view.col_cursor));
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
    /// at once, the first `VALUES_ROWS` view rows' from a job. Kept while the sheet's state is.
    fn ensure_values(&mut self, column: &str) {
        use super::complete::{ColumnValues, VALUES_MAX, VALUES_ROWS};
        let s = self.sheets.active();
        let key = (s.id, s.scan_stamp(), column.to_string());
        if self.prompt.values.as_ref().is_some_and(|v| v.key == key) {
            return;
        }
        let window = s.window();
        let items = window
            .and_then(|df| crate::sheet::top_values(df.clone().lazy(), column, VALUES_MAX).ok())
            .unwrap_or_default();
        let loaded = window.map_or(0, |w| w.height() as u64);
        let full = s.view.window_offset == 0 && s.row_count().is_some_and(|n| n <= loaded);
        self.prompt.values = Some(ColumnValues { key: key.clone(), items, full });
        if full {
            return;
        }
        let (plan, column) = (s.view_plan().limit(VALUES_ROWS), column.to_string());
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
        self.prompt.origin = None;
        self.prompt.completion = None;
    }

    pub(super) fn submit_input(&mut self) {
        self.prompt.submitting = true;
        self.submit_prompt();
        self.prompt.submitting = false;
    }

    fn submit_prompt(&mut self) {
        // a search preview still scanning this text finishes as the search
        if let Some((Prompt::Search { .. } | Prompt::SearchExpr { .. }, line)) = &self.prompt.input
            && let Some(p) = self.prompt.preview.take_if(|p| p.text == line.text())
        {
            self.search_from_preview = p.job();
        }
        self.end_prompt_preview();
        let Some((prompt, line)) = self.prompt.input.take() else {
            return;
        };
        let text = line.text().to_string();
        let s = self.sheets.active();
        self.prompt.last = Some((s.id, s.state.undo.current(), prompt, text.clone()));
        if let Some(kind) = prompt.spec().history {
            self.prompt.histories.get(kind).push(&text);
        }
        self.prompt.histories.reset_cursors();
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
                    self.fail(format!("bad regex: {e}"));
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
                pattern: self.with_memos(&text),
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
                    self.fail("no column to filter".into());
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
                Err(_) => self.fail(format!("go to column: not a number: {text}")),
            },
            Prompt::Number(ask) => match ask.action(&text) {
                Ok(a) => self.dispatch_sequence(vec![a]),
                Err(e) => self.fail(e),
            },
            Prompt::GoRow => match text.trim().parse::<i64>() {
                Ok(n) => self.dispatch_sequence(vec![Action::GoRow { n }]),
                Err(_) => self.fail(format!("go to row: not a number: {text}")),
            },
            Prompt::MeltRegex => self.dispatch_sequence(vec![Action::MeltRegex { regex: text }]),
            Prompt::GoColRegex => match regex::Regex::new(&text) {
                Ok(re) => {
                    if !self.goto_matching_col(&re) {
                        self.toast = Some(format!("no column name matches /{text}/"));
                    }
                }
                Err(e) => self.fail(format!("go to column: {e}")),
            },
            Prompt::Slide { left } => match text.trim().parse::<i64>() {
                Ok(n) if n > 0 => {
                    let by = if left { -n } else { n };
                    self.dispatch_sequence(vec![Action::SlideCol { by }]);
                }
                _ => self.fail(format!("slide: not a count: {text}")),
            },
            Prompt::Width { all } => match text.trim().parse::<u16>() {
                Ok(width) if width > 0 => {
                    self.dispatch_sequence(vec![Action::SetWidth { width, all }]);
                }
                _ => self.fail(format!("width: not a width (1 or more): {text}")),
            },
            Prompt::Height => match text.trim().parse::<u16>() {
                Ok(height) if height > 0 => {
                    self.dispatch_sequence(vec![Action::SetRowHeight { height }]);
                }
                _ => self.fail(format!("height: not a height (1 or more): {text}")),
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
                Err(_) => self.fail(format!("add rows: {text:?} isn't a number")),
            },
            Prompt::ExpandDepth { all } => match text.trim().parse() {
                Ok(depth) if all => self.dispatch_sequence(vec![Action::ExpandCols { depth }]),
                Ok(depth) => self.dispatch_sequence(vec![Action::ExpandCol { depth }]),
                Err(_) => self.fail(format!("expand depth: {text:?} isn't a number")),
            },
            Prompt::ContractDepth { all } => match text.trim().parse() {
                Ok(depth) if all => self.dispatch_sequence(vec![Action::ContractCols { depth }]),
                Ok(depth) => self.dispatch_sequence(vec![Action::ContractCol { depth }]),
                Err(_) => self.fail(format!("contract depth: {text:?} isn't a number")),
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
        if let Some((Prompt::MacroKey, _)) = self.prompt.input {
            self.fail("still recording; m to stop".into());
        }
        self.prompt.input = None;
        self.prompt.histories.reset_cursors();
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
                        self.run_lua_logged(Action::LuaCommand { id, args }, Some(line));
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
