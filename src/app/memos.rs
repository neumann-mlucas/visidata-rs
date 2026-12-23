//! Memos in the app (S-101): `Alt+M` stores a cell, `Alt+Shift+M` opens the
//! memos sheet, and a typed expression takes their values.

use super::*;

impl App {
    /// `expr` with each name that is no column of the sheet but a memo
    /// replaced by the memo's value. The plan, an export and a macro then
    /// hold the value, so a later change of the memo changes none of them.
    pub(super) fn with_memos(&self, expr: &str) -> String {
        let s = self.sheets.active();
        crate::sqlexpr::with_values(expr, |name| {
            let memo = self.memos.get(name).filter(|_| !s.has_column(name))?;
            crate::sqlexpr::literal(memo)
        })
    }

    /// [`Self::with_memos`] on the SQL expression of `action`, if it has one.
    pub(super) fn bind_memos(&self, action: &mut Action) {
        let expr = match action {
            Action::SelectExpr { expr, .. }
            | Action::SetFilterExpr { expr: Some(expr) }
            | Action::Derive { expr, .. }
            | Action::SetExpr { expr }
            | Action::SetCellExpr { expr }
            | Action::Color { pred: expr, .. }
            | Action::Validate { pred: Some(expr), .. } => expr,
            _ => return,
        };
        *expr = self.with_memos(expr);
    }

    /// `Alt+M`: ask for the name to store the cursor cell under.
    pub(super) fn start_memo_cell(&mut self) {
        self.start_input(Prompt::Ex);
        if let Some((_, line)) = &mut self.input {
            line.set("memo-cell ");
        }
    }

    /// `:memo-cell <name>`: store the cursor cell's typed value.
    pub(super) fn memo_cell(&mut self, name: &str) {
        let s = self.sheets.active();
        let value = self.current_column_name().and_then(|c| s.cursor_value(&c));
        let done = match value {
            Some(v) => self.memos.set(name, &v).map(|()| {
                let null = v.is_null();
                let text = if null { "null".into() } else { crate::sheet::any_text(&v) };
                format!("memo {name} = {text}")
            }),
            None => Err("no cell to store".into()),
        };
        self.report(done.map_err(|e| format!("memo-cell: {e}")));
    }

    /// `Alt+Shift+M`: the memos sheet, a row per memo.
    pub(super) fn open_memos(&mut self) {
        self.show_memos(None);
    }

    /// Open the memos sheet, or build it again if it is the active one, with
    /// the cursor on the memo `at`.
    fn show_memos(&mut self, at: Option<&str>) {
        let text = |v: &AnyValue| match v {
            AnyValue::Null => String::new(),
            v => crate::sheet::any_text(v),
        };
        let rows: Vec<Vec<String>> =
            self.memos.iter().map(|(n, v)| vec![n.to_string(), text(v)]).collect();
        let s = self.sheets.active();
        let refresh = matches!(s.origin, Origin::Memos);
        let (row, col) = (s.view.row_cursor, s.view.col_cursor);
        if refresh {
            self.sheets.pop();
        }
        let id = self.sheets.alloc_id();
        let mut sheet = Sheet::listing(id, "memos", &["name", "value"], &rows);
        sheet.origin = Origin::Memos;
        if refresh {
            let row = rows.iter().position(|r| Some(r[0].as_str()) == at).unwrap_or(row);
            sheet.view.row_cursor = row.min(rows.len().saturating_sub(1));
            sheet.view.col_cursor = col;
        }
        self.sheets.push(sheet);
        self.spawn_materialize();
    }

    /// On the memos sheet: `true` when `action` was one of its own.
    pub(super) fn memos_dispatch(&mut self, action: &Action) -> bool {
        if !matches!(action, Action::StartEditInput | Action::EditCell { .. } | Action::DeleteRow) {
            return false;
        }
        let s = self.sheets.active();
        let cell = |c: &str| s.cursor_value(c).and_then(|v| v.get_str().map(String::from));
        let Some(name) = cell("name") else { return true };
        let on_name = self.current_column_name().as_deref() == Some("name");
        match action {
            Action::StartEditInput => {
                let text = if on_name { name } else { cell("value").unwrap_or_default() };
                self.start_input(Prompt::Edit);
                if let Some((_, line)) = &mut self.input {
                    line.set(&text);
                }
            }
            Action::EditCell { value } => {
                let done = match on_name {
                    true => self.memos.rename(&name, value.trim()),
                    false => self.memos.set_text(&name, value),
                };
                match done {
                    Ok(()) => self.show_memos(Some(if on_name { value.trim() } else { &name })),
                    Err(e) => self.fail(format!("memos: {e}")),
                }
            }
            _ => {
                self.memos.remove(&name);
                self.show_memos(None);
            }
        }
        true
    }
}
