//! `O` options sheet (S-37 P0c): every option with its value, default and
//! help. `e` on `value` or `Enter` sets it now (`:set`), a bool flips without
//! a prompt; `d` resets it (S-65 §4). `z<C-s>` writes the ones changed here
//! to `options.lua`, as VisiData's options sheet commits to its config.

use super::*;

impl App {
    /// `O` / `:options-global`: the options sheet, cursor kept on a rebuild.
    pub(super) fn open_options(&mut self) {
        let rows: Vec<Vec<String>> = crate::options::OPTIONS
            .iter()
            .map(|o| {
                let help = match o.live {
                    true => o.help.to_string(),
                    false => format!("{} (from the next start)", o.help),
                };
                let from =
                    self.plugins.as_ref().and_then(|p| p.options().from.get(o.name).cloned());
                vec![
                    o.name.into(),
                    self.option_value(o.name),
                    from.unwrap_or_else(|| "default".into()),
                    o.default.into(),
                    help,
                ]
            })
            .collect();
        let refresh = matches!(self.sheets.active().origin, Origin::Options);
        let cursor = self.sheets.active().view.row_cursor;
        if refresh {
            self.sheets.pop();
        }
        let id = self.sheets.alloc_id();
        let mut sheet = Sheet::listing(
            id,
            "options",
            &["option", "value", "from", "default", "description"],
            &rows,
        );
        sheet.origin = Origin::Options;
        if refresh {
            sheet.view.row_cursor = cursor;
            sheet.view.col_cursor = 1;
        }
        self.sheets.push(sheet);
        self.spawn_materialize();
    }

    /// Option `name` = `value` now, `None`: its default; kept for `z<C-s>`.
    fn edit_option(&mut self, name: String, value: Option<&str>) {
        let r = match value {
            Some(v) => self.set_option(&name, Some(v)),
            None => Ok(self.unset_option(&name)),
        };
        if r.as_ref().is_ok_and(|m| !m.ends_with("already the default")) {
            let v = value.map(|_| self.option_value(&name));
            self.option_edits.retain(|(o, _)| *o != name);
            let set =
                Action::SetOption { name: name.clone(), value: Some(self.option_value(&name)) };
            self.option_edits.push((name, v));
            let ex = set.to_ex().unwrap_or_default();
            self.run_logged(ex, crate::action::Logged::Global, |_| {});
            self.open_options();
        }
        self.report(r);
    }

    /// On the options sheet: `true` when `action` was one of its own.
    pub(super) fn options_dispatch(&mut self, action: &Action) -> bool {
        let name = || {
            let s = self.sheets.active();
            s.cursor_value("option").and_then(|v| v.get_str().map(String::from))
        };
        match action {
            Action::StartEditInput | Action::SubmitRow => {
                let on_value = self.current_column_name().as_deref() == Some("value");
                if matches!(action, Action::StartEditInput) && !on_value {
                    self.fail("options: e edits value".into());
                    return true;
                }
                let Some(n) = name() else { return true };
                let text = self.option_value(&n);
                // VisiData's options sheet flips a bool in place
                if crate::options::find(&n).is_some_and(|o| o.kind == crate::options::Kind::Bool) {
                    let flipped = if text == "true" { "false" } else { "true" };
                    self.edit_option(n, Some(flipped));
                    return true;
                }
                self.start_input(Prompt::Edit);
                if let Some((_, line)) = self.input.as_mut() {
                    line.set(&text);
                }
            }
            Action::EditCell { value } => {
                let Some(n) = name() else { return true };
                self.edit_option(n, Some(value));
            }
            Action::DeleteRow => {
                let Some(n) = name() else { return true };
                self.edit_option(n, None);
            }
            Action::CommitSheet => {
                let edits = std::mem::take(&mut self.option_edits);
                let saved = match (edits.is_empty(), crate::plugins::options_path()) {
                    (true, _) => Err("nothing to commit".to_string()),
                    (false, None) => Err("no config dir".into()),
                    (false, Some(p)) => crate::plugins::save_options(&p, &edits)
                        .map(|()| p)
                        .map_err(|e| e.to_string()),
                };
                match saved {
                    Ok(p) => {
                        self.toast =
                            Some(format!("options: {} saved to {}", edits.len(), p.display()));
                    }
                    Err(e) => {
                        self.option_edits = edits;
                        self.fail(format!("options: {e}"));
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
