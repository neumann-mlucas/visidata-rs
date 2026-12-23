//! The app around the sheets: quit, macros, help, prompts, sidebar, handlers.

use super::*;
use crate::app::replay::QueuedStep;

impl App {
    pub(super) fn quit(&mut self) {
        let guarded = self.sheets.iter().filter(|s| s.state.on_stack.guarded).count();
        match (self.unsaved_edits(), guarded) {
            (0, 0) => self.quit = true,
            (0, 1) => self.ask(Confirm::Quit, "quit with a guarded sheet open?".into()),
            (0, g) => self.ask(Confirm::Quit, format!("quit with {g} guarded sheets open?")),
            (n, _) => self.ask(Confirm::Quit, format!("quit and discard {}?", edits(n))),
        }
    }

    /// Edits not on disk, on every sheet of the stack.
    pub(in crate::app) fn unsaved_edits(&self) -> usize {
        self.sheets.iter().map(Sheet::unsaved_edits).sum::<usize>() + self.macro_edits.len()
    }

    pub(in crate::app) fn run_macro(&mut self, steps: Vec<Action>) {
        self.queue_steps(steps.into_iter().map(Into::into).collect());
    }

    pub(in crate::app) fn queue_steps(&mut self, steps: Vec<QueuedStep>) {
        // a macro a replayed step calls runs next; a key pressed while
        // a replay still waits on a job queues behind it
        if self.replaying {
            for step in steps.into_iter().rev() {
                self.macro_queue.push_front(step);
            }
        } else {
            self.macro_queue.extend(steps);
        }
        self.pump_macro();
    }

    pub(super) fn help_commands(&mut self) {
        use crate::keymap::{Keymap, Layer, menu_path};
        let defaults = Keymap::defaults();
        let defaults = defaults.chords(Layer::Sheet);
        let rows: Vec<_> = self
            .keymap
            .chords(Layer::Sheet)
            .iter()
            .map(|c| {
                let keys: Vec<String> = c.on.iter().map(|k| k.to_string()).collect();
                let keys = keys.join(" ");
                let run: Vec<String> = c.run.iter().filter_map(Action::to_ex).collect();
                // VisiData's menu, while the key still does what VisiData's does
                let stock = defaults.iter().any(|d| d.on == c.on && d.run == c.run);
                let menu = menu_path(&c.on).filter(|_| stock).unwrap_or_default();
                vec![keys, run.join(" ; "), c.desc.to_string(), menu.to_string()]
            })
            .collect();
        let id = self.sheets.alloc_id();
        let names = ["key", "action", "description", "menu"];
        self.sheets.push(Sheet::listing(id, "help", &names, &rows));
        self.spawn_materialize();
    }

    pub(super) fn ex_prompt(&mut self, cmd: &'static str) {
        // VisiData's sheets sheet and columns sheet have their own `&` and `g^S`
        let cmd = match (cmd, &self.sheets.active().origin) {
            ("join", Origin::SheetSwitcher) => "join-all",
            ("join", Origin::Columns { .. }) => "join-sheets-cols",
            ("save-all", Origin::SheetSwitcher) => "save-selected",
            _ => cmd,
        };
        let mut text = format!("{cmd} ");
        if cmd == "open-syspaste" {
            text += "tsv"; // VisiData's default filetype
        }
        if cmd == "save-cmdlog" {
            text += &crate::action::quote_arg(&self.command_log_path());
        }
        if cmd == "join"
            && let Some(below) = self.sheets.iter().rev().nth(1)
        {
            text += &crate::action::quote_arg(&below.name);
            text.push(' ');
        }
        self.start_input(Prompt::Ex);
        if let Some((_, line)) = &mut self.input {
            line.set(&text);
        }
    }

    pub(super) fn cycle_sidebar(&mut self) {
        let lua = self.plugins.as_ref().map_or_else(Vec::new, |p| p.page_names());
        let page = match &self.sidebar {
            Some(p) => p.next(&lua),
            None => self.sidebar_page.clone(),
        };
        (self.sidebar, self.sidebar_page) = (Some(page.clone()), page);
    }

    pub(super) fn show_sidebar(&mut self, page: SidebarPage) {
        let lua = self.plugins.as_ref().map_or_else(Vec::new, |p| p.page_names());
        match &page {
            SidebarPage::Lua(n) if !lua.contains(n) => {
                let names = ["column", "cell", "help", "plan", "plan-opt"]
                    .map(String::from)
                    .into_iter()
                    .chain(lua);
                self.toast =
                    Some(format!("no sidebar page {n} ({})", names.collect::<Vec<_>>().join(", ")));
            }
            _ => (self.sidebar, self.sidebar_page) = (Some(page.clone()), page),
        }
    }

    pub(super) fn handlers(&mut self) {
        let rows = self.plugins.as_ref().map(|p| p.handler_rows()).unwrap_or_default();
        let id = self.sheets.alloc_id();
        let names = ["id", "event", "group", "pattern", "once"];
        self.sheets.push(Sheet::listing(id, "handlers", &names, &rows));
        self.spawn_materialize();
    }

    /// The question stays in the status line until a key answers it.
    pub(in crate::app) fn ask(&mut self, c: Confirm, question: String) {
        self.confirm = Some((c, format!("{question} y/N")));
    }

    /// `vd.option("mouse", "true")` (S-26 A9): the wheel moves the cursor 3
    /// rows, a click puts it on a cell, a click on the header on a column.
    pub(in crate::app) fn on_mouse(&mut self, m: crate::key::Mouse) {
        use crate::key::MouseKind;
        let area = self.sheet_area;
        let inside = m.column >= area.x
            && m.column < area.x + area.width
            && m.row >= area.y
            && m.row < area.y + area.height;
        match m.kind {
            MouseKind::ScrollDown => {
                self.dispatch(Action::CursorDown { count: Some(self.theme.scroll_incr) })
            }
            MouseKind::ScrollUp => {
                self.dispatch(Action::CursorUp { count: Some(self.theme.scroll_incr) })
            }
            MouseKind::Click if inside && self.input.is_none() => {
                let s = self.sheets.active_mut();
                let col = crate::widget::column_at(&s.view, &s.state.widths, m.column - area.x);
                if let Some(c) = col {
                    s.view.col_cursor = c;
                }
                let rows = s.window().map_or(0, |df| df.height());
                let head = crate::widget::header_rows(&self.theme);
                if m.row >= area.y + head {
                    let data_rows = usize::from(area.height.saturating_sub(head));
                    let dy = usize::from(m.row - area.y - head);
                    let row =
                        crate::widget::row_at(&s.view, self.theme.multiline_focus, data_rows, dy);
                    if row < rows {
                        s.view.row_cursor = row;
                    }
                }
            }
            _ => {}
        }
    }

    /// The terminal pasted `text` (bracketed paste). In a prompt it's typed
    /// in (first line); in the table it fills the register, as TSV or CSV,
    /// for `p` `zp` `gzp`, and is what `zP` `gzP` paste without a command.
    pub(in crate::app) fn on_paste(&mut self, text: String) {
        self.toast = None;
        if let Some((_, line)) = self.input.as_mut() {
            for c in text.lines().next().unwrap_or_default().chars() {
                line.insert(c);
            }
            self.completion = None;
            self.refresh_command_preview();
            return;
        }
        let table = crate::clipboard::table(&text);
        let Some(width) = table.iter().map(Vec::len).max() else {
            return;
        };
        self.pasted = Some(text);
        let all = self.visible_cols();
        // A first line naming the sheet's columns is a header (`Y` copies one).
        let header = table.len() > 1 && table[0].iter().all(|f| all.contains(f));
        let (names, rows) = if header {
            (table[0].clone(), &table[1..])
        } else {
            let mut names = all;
            names.truncate(width);
            (names, &table[..])
        };
        let cols: Vec<Column> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let vals: Vec<Option<&str>> = rows
                    .iter()
                    .map(|r| r.get(i).map(String::as_str).filter(|v| !v.is_empty()))
                    .collect();
                Column::new(n.as_str().into(), vals)
            })
            .collect();
        let kind = if cols.len() == 1 { RegisterKind::Cells } else { RegisterKind::Rows };
        let (h, w) = (rows.len(), cols.len());
        match DataFrame::new_infer_height(cols) {
            Ok(df) if w > 0 => {
                self.register = Some(Register { kind, df });
                self.toast = Some(format!(
                    "clipboard: {} row{} × {w} col{}",
                    grouped(h as u64),
                    if h == 1 { "" } else { "s" },
                    if w == 1 { "" } else { "s" }
                ));
            }
            Ok(_) => self.fail("pasted: the sheet has no columns".into()),
            Err(e) => self.fail(format!("paste: {e}")),
        }
    }

    /// `:set` (S-38 A): the options that change data; the rest live in
    /// `init.lua`. The toast: `name=value`, or why not.
    /// `:set`, `O` `e` (S-37 P0c): option `name` = `value` now (`None`: show
    /// it), checked through the registry and kept with the Lua options.
    pub(in crate::app) fn set_option(
        &mut self,
        name: &str,
        value: Option<&str>,
    ) -> Result<String, String> {
        let Some(opt) = crate::options::find(name) else {
            let e = crate::options::check(name, "").err().unwrap_or_default();
            return Err(format!(":set: {e}"));
        };
        let Some(value) = value else {
            return Ok(format!("{name}={}", self.option_value(name)));
        };
        let v = crate::options::check(name, value).map_err(|e| format!(":set: {e}"))?;
        if let Some(p) = self.plugins_or_empty() {
            p.set_option(name, &v).map_err(|e| format!(":set: {e}"))?;
        }
        self.apply_option_live(name, &v);
        Ok(match opt.live {
            true => format!("{name}={v}"),
            false => format!("{name}={v} (from the next start)"),
        })
    }

    /// The Lua host; an empty one when no config file made one.
    fn plugins_or_empty(&mut self) -> Option<&crate::plugins::Plugins> {
        if self.plugins.is_none() {
            self.plugins = crate::plugins::Plugins::load_from_source("").ok();
        }
        self.plugins.as_ref()
    }

    /// A session's `set` lines say what its sheets were made with: start them
    /// from the defaults it was written against, and keep the user's options
    /// for [`Self::end_session_options`].
    pub(in crate::app) fn begin_session_options(&mut self) {
        let Some(before) = self.plugins_or_empty().map(|p| p.session_options(&[])) else {
            return;
        };
        crate::plugins::set_reader_options(self.plugins.as_ref());
        self.replay_options.get_or_insert(before);
    }

    /// The session is replayed, or stopped: the user's options again.
    pub(in crate::app) fn end_session_options(&mut self) {
        let Some(before) = self.replay_options.take() else { return };
        let Some(p) = &self.plugins else { return };
        let now = p.options();
        p.restore_options(before.clone());
        let names: std::collections::BTreeSet<&String> =
            before.set.keys().chain(now.set.keys()).collect();
        for name in names {
            let v = before.value(name);
            if v != now.value(name) {
                self.apply_option_live(name, &v);
            }
        }
    }

    /// `d` on `O` (S-65 §4): option `name` back to its default now. The
    /// toast names the default, and warns when a config file sets it again.
    pub(in crate::app) fn unset_option(&mut self, name: &str) -> String {
        let from = self.plugins.as_ref().and_then(|p| p.options().from.get(name).cloned());
        if !self.plugins.as_ref().is_some_and(|p| p.unset_option(name)) {
            return format!("{name} is already the default");
        }
        let v = self.option_value(name);
        self.apply_option_live(name, &v);
        match from {
            // `z<C-s>` on `O` takes `options.lua`'s line out
            Some(f) if f.ends_with("options.lua") => format!("{name}={v} (default)"),
            Some(f) if f != ":set" && f != "command line" => {
                format!("{name}={v} (default); {f} sets it again at the next start")
            }
            _ => format!("{name}={v} (default)"),
        }
    }

    /// Option `name` = `v` (checked) where the app keeps a copy of it: the
    /// theme, the reader globals, each sheet, the clipboard.
    fn apply_option_live(&mut self, name: &str, v: &str) {
        if self.theme.set_display(name, v) {
            // widths and cell text: measured again with the new value
            let ids: Vec<_> = self.sheets.iter().map(|s| s.id).collect();
            for id in ids {
                if let Some(s) = self.sheets.find_by_id_mut(id) {
                    s.state.widths_key = None;
                    s.state.widths_view.clear();
                }
            }
            return;
        }
        if name == "theme" {
            let scheme = self.plugins.as_ref().map(|p| p.theme().0).unwrap_or_default();
            return self.theme.copy_colors(&scheme);
        }
        let v = v.to_string();
        let t = &mut self.theme;
        match name {
            "numeric_binning" => t.numeric_binning = v == "true",
            "histogram_bins" => t.histogram_bins = v.parse().unwrap_or(0),
            "regex_maxsplit" => t.regex_maxsplit = v.parse().unwrap_or(0),
            "incr_base" => t.incr_base = v.parse().unwrap_or(1),
            "unfurl_empty" => t.unfurl_empty = v == "true",
            "disp_footer" => t.footer = v == "true",
            "disp_header_rule" => t.header_rule = v == "true",
            "disp_graph_grid" => t.graph_grid = v == "true",
            "disp_graph_labels" => t.graph_labels = v == "true",
            "disp_hints" => t.hints = v == "true",
            "highlight_search" => t.highlight_search = v == "true",
            "which_key_delay" => t.which_key_delay = v.parse().unwrap_or(0),
            "disp_float_fmt" => {
                t.float_digits = crate::plugins::float_fmt_digits(&v);
                self.sheets.active_mut().state.widths_key = None;
            }
            "duckdb_cmd" => crate::duckdb::set_cmd(Some(v.clone())),
            "csv_skipinitialspace" => crate::reader::set_skipinitialspace(v == "true"),
            "xlsx_meta_columns" => crate::reader::set_xlsx_meta(v == "true"),
            "dir_depth" | "dir_hidden" | "s3_endpoint" | "s3_anon" | "postgres_schema" => {
                crate::plugins::set_reader_options(self.plugins.as_ref())
            }
            "regex_skip" => crate::reader::set_regex_skip(&v),
            "validation" => {
                let ids: Vec<_> = self.sheets.iter().map(|s| s.id).collect();
                for id in ids {
                    if let Some(s) = self.sheets.find_by_id_mut(id) {
                        s.state.validation_warn = v == "warn";
                    }
                }
            }
            "clipboard_copy_cmd" => self.clipboard = clipboard_for(self.plugins.as_ref()),
            "clipboard_paste_cmd" => self.paste_cmd = paste_cmd_for(self.plugins.as_ref()),
            _ => {}
        }
    }

    /// Option `name` as it is now: as set, else its default.
    pub(in crate::app) fn option_value(&self, name: &str) -> String {
        match &self.plugins {
            Some(p) => p.options().value(name),
            None => crate::options::find(name).map_or("", |o| o.default).into(),
        }
    }
}
