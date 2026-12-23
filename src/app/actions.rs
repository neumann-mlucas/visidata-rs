//! Action dispatch: what each keymap / ex-line `Action` does to the app.

use super::*;

pub(super) mod cols;
mod edit;
mod files;
mod nav;
mod select;
mod sheets;
mod ui;
mod view;
mod vim;

use std::ops::ControlFlow::{self, Break, Continue};

/// `:scale`'s colors when none are given.
const SCALE_LOW: &str = "#2c7bb6";
const SCALE_HIGH: &str = "#d7191c";

impl App {
    pub(super) fn dispatch_sequence(&mut self, mut actions: Vec<Action>) {
        actions.iter_mut().for_each(|a| self.bind_memos(a));
        // named, recorded and repeated as the plot command it is
        if self.sheets.active().state.plot.is_some() {
            actions.iter_mut().for_each(|a| *a = a.on_plot().unwrap_or_else(|| a.clone()));
        }
        if self.replaying {
            for a in actions {
                self.dispatch_logged(a);
            }
            return;
        }
        if actions.iter().any(|a| a.repeatable()) {
            self.last_action = Some(actions.clone());
        }
        let name = actions.first().and_then(Action::to_ex);
        let name = name.as_deref().and_then(|e| e.split(' ').next());
        let keys = std::mem::take(&mut self.last_keys);
        self.log_keys(&keys);
        self.last_cmd = format!("{keys}  {}", name.unwrap_or_default()).trim().to_string();
        let refused: Vec<String> = actions.iter().filter_map(|a| self.record(a)).collect();
        for a in actions {
            self.dispatch_logged(a);
        }
        if !refused.is_empty() {
            self.toast = Some(format!("not recorded (no ex form): {}", refused.join(", ")));
        }
    }

    pub(super) fn dispatch(&mut self, action: Action) {
        // a copy job runs: later actions wait, so they apply in order
        if let Some(wait) = self.copy_wait.as_mut()
            && !matches!(
                action,
                Action::CancelJobs
                    | Action::CancelAllJobs
                    | Action::CancelRows { .. }
                    | Action::ForceQuit
            )
        {
            wait.actions.push(action);
            return;
        }
        // before the copy: a plot's bin table is never edited (S-102)
        if matches!(self.sheets.active().origin, Origin::Plot { .. }) && self.plot_dispatch(&action)
        {
            return;
        }
        if action.edits_rows() && self.copy_first(&action) {
            return;
        }
        let before_rev = self.sheets.active().revision();
        let affects = action.affects_data();
        if !matches!(action, Action::GotoBottom) {
            self.sheets.active_mut().view.jump_bottom = false;
        }
        if let Action::SetFilter { regex, .. } = &action
            && let Err(e) = regex::Regex::new(regex)
        {
            self.fail(format!("bad regex: {e}"));
            return;
        }
        if let Action::SetFilter { column, .. } | Action::SetSort { column, .. } = &action
            && !self.sheets.active().has_column(column)
        {
            self.fail(format!("no column: {column}"));
            return;
        }
        if let Action::SelectExpr { expr, .. } | Action::SetFilterExpr { expr: Some(expr), .. } =
            &action
            && let Err(e) = self.sheets.active().check_predicate(expr)
        {
            self.fail(e);
            return;
        }
        if let Action::Color { column, pred, style } = &action {
            let s = self.sheets.active();
            let err = match column {
                Some(c) if !s.has_column(c) => Some(format!("no column: {c}")),
                _ => s
                    .check_predicate(pred)
                    .and_then(|()| match style.strip_prefix('@') {
                        Some(c) if s.has_column(c) => Ok(()),
                        Some(c) => Err(format!("no column: {c}")),
                        None => crate::theme::parse_style(style, false).map(drop),
                    })
                    .err(),
            };
            if let Some(e) = err {
                self.fail(format!("color: {e}"));
                return;
            }
        }
        if matches!(self.sheets.active().origin, Origin::Columns { .. })
            && self.columns_dispatch(&action)
        {
            return;
        }
        if matches!(self.sheets.active().origin, Origin::Macros) && self.macros_dispatch(&action) {
            return;
        }
        if matches!(self.sheets.active().origin, Origin::Memos) && self.memos_dispatch(&action) {
            return;
        }
        if matches!(self.sheets.active().origin, Origin::CommandLog { .. })
            && self.command_log_dispatch(&action)
        {
            return;
        }
        if matches!(self.sheets.active().origin, Origin::Options) && self.options_dispatch(&action)
        {
            return;
        }
        if matches!(self.sheets.active().origin, Origin::Bars { .. }) && self.bars_dispatch(&action)
        {
            return;
        }
        if self.visual.is_some() && self.visual_dispatch(&action) {
            return;
        }
        if action.undoable() {
            if !self.submitting {
                self.last_input = None; // `zU` must not reach past this change
            }
            self.sheets.active_mut().checkpoint();
        }
        if action.is_jump() {
            self.record_jump();
        }
        // `"xp`: the paste reads register `x` (`"+p`: the system clipboard)
        let pastes = matches!(
            action,
            Action::PasteCell | Action::PasteCells | Action::PasteAfter | Action::PasteBefore
        );
        if pastes && let Some(c) = self.register_prefix.take().filter(|c| *c != '"') {
            // ponytail: clipboard text has no row schema; `"+p` could parse it
            // into rows like `:patch` if someone needs it
            if c == '+' && matches!(action, Action::PasteAfter | Action::PasteBefore) {
                self.toast =
                    Some("\"+ pastes cells (\"+zp); rows from the clipboard: not yet".into());
                return;
            }
            if c == '+' {
                return self.syspaste(action == Action::PasteCells);
            }
            let Some(named) = self.registers.get(&c).cloned() else {
                self.fail(format!("register \"{c} is empty"));
                return;
            };
            let unnamed = self.register.replace(named);
            self.dispatch(action);
            self.register = unnamed;
            return;
        }
        if self.route(action).is_break() {
            return;
        }
        // `stale`: changed from a columns sheet while under it, now on top
        // again (popped, or raised from the sheet list / undo tree)
        let s = self.sheets.active_mut();
        let stale = std::mem::take(&mut s.state.stale);
        if stale || (affects && s.revision() == before_rev) {
            self.spawn_materialize();
        }
    }

    /// `dispatch` after its checks: what `action` does. `Break`: done, skip
    /// the rematerialize check.
    fn route(&mut self, action: Action) -> ControlFlow<()> {
        match action {
            Action::Quit => self.quit(),
            Action::ForceQuit => self.quit = true,
            Action::ForcePopSheet => self.pop_sheet(false),
            Action::CancelJobs => self.cancel_jobs(false),
            Action::CancelAllJobs => self.cancel_jobs(true),
            Action::CancelRows { selected } => self.cancel_rows(selected),
            Action::PopSheet => self.ask_pop_sheet(false),
            Action::Redraw => {}
            Action::ToggleMacroRecord => match self.recording {
                None => {
                    self.recording = Some(Recording::default());
                    self.toast = Some("recording macro; m to stop".into());
                }
                Some(_) => self.start_input(Prompt::MacroKey),
            },
            Action::Macro(steps) => self.run_macro(steps),
            Action::Lua(id) => self.run_lua(id, None),
            Action::LuaCommand { id, args } => self.run_lua(id, Some(&args)),
            Action::RepeatLast => {
                if let Some(last) = self.last_action.clone() {
                    for a in last {
                        self.dispatch_logged(a);
                    }
                }
            }
            Action::CursorDown { count } => self.move_cursor_rows(steps(count)),
            Action::CursorUp { count } => self.move_cursor_rows(-steps(count)),
            Action::CursorLeft { count } => self.move_cursor_cols(-steps(count)),
            Action::CursorRight { count } => self.move_cursor_cols(steps(count)),
            Action::PageDown => self.page(1),
            Action::PageUp => self.page(-1),
            Action::GotoTop => {
                self.goto_row(0);
            }
            Action::GotoBottom => self.goto_bottom(),
            Action::GotoLeftmost => {
                let s = self.sheets.active_mut();
                s.view.col_cursor = 0;
                s.view.col_offset = 0;
            }
            Action::GotoRightmost => {
                let s = self.sheets.active_mut();
                if let Some(df) = s.window()
                    && df.width() > 0
                {
                    s.view.col_cursor = df.width() - 1;
                }
            }
            Action::FreezeColumn => {
                let s = self.sheets.active_mut();
                let c = s.view.col_cursor;
                if c + 1 > s.view.frozen_left {
                    s.view.frozen_left = c + 1;
                }
            }
            Action::UnfreezeAll => self.sheets.active_mut().view.frozen_left = 0,
            Action::FreezeCol => self.freeze_col()?,
            Action::SetColFreeze => self.setcol_freeze()?,
            Action::AddColAggregate { aggs, params } => self.addcol_aggregate(&aggs, &params),
            Action::AddColRankSheet => self.addcol_rank_sheet(),
            Action::AddColSource => self.addcol_source(),
            Action::HideCol => {
                if let Some(c) = self.current_column_name() {
                    self.sheets.active_mut().view.hidden.insert(c);
                    self.spawn_materialize();
                }
            }
            Action::HideNamed { column } => {
                let s = self.sheets.active_mut();
                if !s.has_column(&column) && !s.view.hidden.contains(&column) {
                    self.fail(format!("no column: {column}"));
                } else if s.view.hidden.insert(column) {
                    self.spawn_materialize();
                }
            }
            Action::UnhideAll => {
                let s = self.sheets.active_mut();
                if !s.view.hidden.is_empty() {
                    s.view.hidden.clear();
                    self.spawn_materialize();
                }
            }
            Action::KeyCol => self.key_col(),
            Action::UnkeyCol => self.unkey_col(),
            Action::UnkeyAll => {
                let s = self.sheets.active_mut();
                if !s.view.keys.is_empty() {
                    s.view.keys.clear();
                    self.spawn_materialize();
                }
            }
            Action::StartRenameColInput => {
                self.start_input(Prompt::Rename);
            }
            Action::RenameCol { new_name } => self.rename_col(new_name)?,
            Action::RenameColsFromRows { all, overwrite } => {
                self.rename_cols_from_rows(all, overwrite)
            }
            Action::TypeCastInt => self.push_type_cast(DataType::Int64),
            Action::TypeCastFloat => self.push_type_cast(DataType::Float64),
            Action::TypeCastString => self.push_type_cast(DataType::String),
            Action::TypeCastDate => self.type_cast_date()?,
            Action::TypeCastDateAs { time: true } => {
                self.push_type_cast(DataType::Datetime(TimeUnit::Microseconds, None))
            }
            Action::TypeCastDateAs { time: false } => self.push_type_cast(DataType::Date),
            Action::TypeCastCurrency => self.push_currency_cast(),
            Action::TypeCastDecimal => {
                let Some(column) = self.current_column_name() else { return Continue(()) };
                let c = column.clone();
                self.scan_edit(
                    "decimal",
                    move |s| s.type_step(&c, true),
                    move |app, step| match app.sheets.active_mut().apply_type_step(&column, step) {
                        Ok(()) => app.spawn_materialize(),
                        Err(e) => app.fail(format!("decimal: {e}")),
                    },
                );
            }
            Action::TypeCastJson => self.type_cast_json()?,
            Action::TypeCastLen => self.push_type_cast(crate::sheet::LEN_CAST),
            Action::TypeAny => self.type_any(),
            Action::TypeCastFloatSi => self.push_text_parse(crate::sheet::TextParse::Si),
            Action::StartCustomDateInput => self.start_input(Prompt::CustomDate),
            Action::TypeCastCustomDate { fmt } => {
                self.push_text_parse(crate::sheet::TextParse::Date(fmt))
            }
            Action::StartSearchInput { all_columns, backward } => {
                self.start_input(Prompt::Search { all_columns, backward })
            }
            Action::StartSearchKeysInput => self.start_input(Prompt::SearchKeys),
            Action::StartSearchExprInput { backward } => {
                self.start_input(Prompt::SearchExpr { backward })
            }
            Action::StartDeriveInput => self.start_input(Prompt::Derive),
            Action::StartSelectExprInput { unselect } => {
                self.start_input(Prompt::SelectExpr { unselect })
            }
            Action::StartFilterInput => self.start_input(Prompt::Filter),
            Action::StartExInput => self.start_input(Prompt::Ex),
            Action::ExCommand(text) => self.run_ex(&text),
            Action::SearchNext => self.search_jump(false),
            Action::SearchPrev => self.search_jump(true),
            Action::SetFilter { column, regex } => {
                let s = self.sheets.active_mut();
                s.view.filter = Some(FilterState { column, regex });
                s.view.window_offset = 0;
                s.view.row_cursor = 0;
                s.view.row_offset = 0;
            }
            Action::ClearFilter => {
                let s = self.sheets.active_mut();
                let had = s.view.filter.take().is_some() | s.view.filter_expr.take().is_some();
                s.invalidate(crate::sheet::Reason::Rows);
                if had {
                    self.spawn_materialize();
                }
            }
            Action::SortAsc => self.sort_current_column(SortOrder::Asc),
            Action::SortDesc => self.sort_current_column(SortOrder::Desc),
            Action::SetSort { column, descending } => self.set_sort(column, descending),
            Action::ClearSort => {
                let s = self.sheets.active_mut();
                if !s.view.sort.is_empty() {
                    s.view.sort.clear();
                }
            }
            Action::OpenFreqTable => self.open_freq_table(),
            Action::OpenSheetSwitcher => self.open_sheet_switcher(false),
            Action::OpenSheetsAll => self.open_sheet_switcher(true),
            Action::Pivot { index, on, values, agg } => self.open_pivot(&index, &on, &values, &agg),
            Action::Unpivot { on, index } => self.open_unpivot(&on, &index),
            Action::Diff { path, keys } => self.open_diff(&path, &keys),
            Action::Tail { path, follow } => self.open_tail(&path, follow),
            Action::Open { path, format } => self.open_file(&path, format.as_deref()),
            Action::OpenSysPaste { format } => self.open_syspaste(&format),
            Action::Source { path } => self.source(&path, false),
            Action::Patch { column, path } => self.patch(column, path),
            Action::Hits { needle } => self.hits(needle)?,
            Action::StartNoteInput => self.start_note_input()?,
            Action::SetNote { text } => self.set_note(text)?,
            Action::Notes => self.notes()?,
            Action::Refresh if self.on_dir_sheet() => self.relist_dir(),
            Action::Refresh if self.sheets.active().rereads_file() => self.reload_rows(false),
            Action::Refresh => self.refresh(),
            Action::HighlightClear => {
                if let Some(st) = self.sheets.active_mut().view.search.as_mut() {
                    st.unmarked = true;
                }
            }
            Action::OpenUrl => {
                let s = self.sheets.active();
                let column = self.current_column_name();
                let value = column.and_then(|c| s.cursor_value(&c)).filter(|v| !v.is_null());
                match (value, self.browser.clone()) {
                    (None, _) => self.fail("open-url: no value in this cell".into()),
                    (Some(v), None) => self
                        .fail(format!("open-url: no $BROWSER for {}", crate::sheet::any_text(&v))),
                    // the browser would read a leading `-` as one of its options
                    (Some(v), Some(_)) if crate::sheet::any_text(&v).starts_with('-') => {
                        self.fail(format!("open-url: not a URL: {}", crate::sheet::any_text(&v)))
                    }
                    (Some(v), Some(b)) => {
                        let url = crate::sheet::any_text(&v);
                        self.toast = Some(format!("opening {url}"));
                        self.launch = Some((b, url));
                    }
                }
            }
            Action::ReloadRows => self.reload_rows(false),
            Action::ReloadSelected => self.reload_selected(false),
            Action::HelpCommands => self.help_commands(),
            Action::Visual { block } => {
                let s = self.sheets.active();
                let row = s.view.window_offset + s.view.row_cursor as u64;
                let col = s.view.col_cursor;
                self.visual = Some(Visual::new(s, row, col, (row, col), block));
            }
            Action::RegisterPrefix => self.awaiting = Some(crate::app::Await::Register),
            Action::SetMark => self.awaiting = Some(crate::app::Await::SetMark),
            Action::GoMark => self.awaiting = Some(crate::app::Await::GoMark),
            Action::PlayMacro => self.awaiting = Some(crate::app::Await::Play),
            Action::RecordMacro => self.record_macro(),
            Action::Operator { op, count } => {
                self.operator = Some(crate::app::Pending { op, count, ..Default::default() });
            }
            Action::Registers => self.registers(),
            Action::HalfPage { down } => {
                let count = Some((self.viewport_rows / 2).max(1));
                self.dispatch(match down {
                    true => Action::CursorDown { count },
                    false => Action::CursorUp { count },
                });
            }
            Action::ScreenRow { at } => self.screen_row(at),
            Action::ScrollTo { at } => self.scroll_to(at),
            Action::CellMotion { to } => self.cell_motion(to)?,
            Action::ValueChange { forward } | Action::NullChange { forward } => {
                self.value_change(forward, action)?
            }
            Action::GotoSelected { forward } => self.goto_selected(forward),
            Action::SortKeys { descending } => self.sort_keys(descending)?,
            Action::Transpose => self.transpose(),
            Action::Corr => {
                let parent = self.sheets.active().clone();
                let id = self.sheets.alloc_id();
                self.spawn_job("corr", move || {
                    Ok(JobDone::PushSheet(Box::new(Sheet::corr_from(&parent, id)?)))
                });
            }
            Action::Qq => self.qq(),
            Action::JoinAll { how } => self.open_join_all(&how),
            Action::OpenCell if matches!(self.sheets.active().origin, Origin::Freq { .. }) => {
                self.dive_freq(false, true)
            }
            Action::OpenCell if let Origin::Describe { parent } = self.sheets.active().origin => {
                self.open_described(parent)
            }
            Action::OpenCell if self.on_dir_sheet() => self.open_dir_row_as(),
            Action::OpenCell => self.open_cell()?,
            Action::DiveExcept { selected } => self.dive_freq(selected, true),
            Action::FreqKeys => self.freq_keys()?,
            Action::Melt => {
                let keys = self.sheets.active().view.keys.clone();
                let on: Vec<String> =
                    (self.column_names().into_iter()).filter(|c| !keys.contains(c)).collect();
                self.open_unpivot(&on, &keys);
            }
            Action::StartMeltRegexInput => {
                self.start_input(Prompt::MeltRegex);
                if let Some((_, line)) = &mut self.input {
                    line.set("(.*)_(.*)");
                }
            }
            Action::MeltRegex { regex } => self.open_melt_regex(&regex),
            Action::ExPrompt { cmd } => self.ex_prompt(cmd),
            Action::StartGoColRegexInput => self.start_input(Prompt::GoColRegex),
            Action::SearchCell { backward } => self.search_cell(backward)?,
            Action::Reselect => match self.last_visual {
                Some(v) if v.on(self.sheets.active()) => {
                    self.goto_row(v.end.0);
                    self.sheets.active_mut().view.col_cursor = v.end.1;
                    self.visual = Some(v);
                }
                _ => self.fail("no visual range on this sheet".into()),
            },
            Action::JumpBack => self.jump_back(),
            Action::JumpForward => match self.jump_at {
                Some(i) if i + 1 < self.jumps.len() => self.go_jump(i + 1),
                _ => self.fail("at the newest jump".into()),
            },
            Action::Jumps => self.jumps(),
            Action::JumpPrev => self.jump_prev(),
            Action::JumpSheet { n } => self.jump_sheet(n),
            Action::JumpSheetNamed { name } => self.jump_sheet_named(&name),
            Action::JumpFirst => self.jump_first(),
            Action::OpenSibling { next } => self.ask_open_sibling(next),
            Action::RenameSheet { name } => {
                let s = self.sheets.active_mut();
                s.name = name;
                s.state.on_stack.renamed = true;
            }
            Action::GuardSheet { on } => {
                self.sheets.active_mut().state.on_stack.guarded = on;
                self.toast = Some(if on { "guarded" } else { "unguarded" }.into());
            }
            Action::Suspend => self.suspend = true,
            Action::Plot { x, ys, by, top } => self.plot(x, ys, by, top, PlotStyle::Points),
            Action::Line { x, ys, by, top } => self.plot(x, ys, by, top, PlotStyle::Line),
            Action::Map { lon, lat, by } => self.map(lon, lat, by),
            Action::BarColumns { label, values, agg, by, top } => {
                let parent = self.sheets.active().clone();
                let id = self.sheets.alloc_id();
                self.spawn_job("bar", move || {
                    let s = Sheet::bar_columns_from(
                        &parent,
                        id,
                        &label,
                        &values,
                        agg.as_deref(),
                        &by,
                        top,
                    )?;
                    Ok(JobDone::PushSheet(Box::new(s)))
                });
            }
            Action::PlotColumn => self.plot_keys(false, PlotStyle::Points),
            Action::LineColumn => self.plot_keys(false, PlotStyle::Line),
            Action::OnPlot(_) => self.fail(format!("{}: only on a plot", action.command_name())),
            Action::PlotResize { wider: 0, .. } => {
                self.fail("rows don't slide: sort them, or cut and paste (x, then p)".into());
            }
            Action::PlotResize { .. } | Action::ZoomAll | Action::ZoomCursor => {
                self.fail("not a plot (. plots)".into());
            }
            Action::Bars => {
                let parent = self.sheets.active().clone();
                let id = self.sheets.alloc_id();
                self.spawn_job("bar", move || {
                    Ok(JobDone::PushSheet(Box::new(Sheet::bars_from(&parent, id)?)))
                });
            }
            Action::PlotNumerics => self.plot_keys(true, PlotStyle::Points),
            Action::SplitPane { .. }
            | Action::ClosePane
            | Action::FocusPane
            | Action::SwapPanes => {
                self.pane(&action);
            }
            Action::Link { on } => self.link(on)?,
            Action::CopyStats => self.copy_stats()?,
            Action::StartSubstInput { mode } => match self.sheets.active().editable() {
                Ok(()) => self.start_input(Prompt::Subst { mode }),
                Err(e) => self.fail(e),
            },
            Action::Substitute { pattern, replacement, all } => {
                self.substitute(&pattern, &replacement, all)
            }
            Action::SubstPrompted { pattern, replacement, mode } => {
                self.subst_prompted(&pattern, &replacement, mode)
            }
            Action::SelectIds { ids } => {
                let s = self.sheets.active_mut();
                let mut sel = (*s.view.selected).clone();
                sel.extend(ids);
                s.view.selected = std::sync::Arc::new(sel);
            }
            Action::MkSession { path } => {
                let path = path.map_or_else(crate::session::default_path, Into::into);
                let r = crate::session::save(self.sheets.iter(), &path)
                    .map(|()| format!("session saved to {}", path.display()))
                    .map_err(|e| format!("mksession {}: {e}", path.display()));
                self.report(r);
            }
            Action::SetCursor { row, column } => self.set_cursor(row, column),
            Action::Save { path } => self.save_active(&path, false),
            Action::SaveCols { path, keys } => self.save_cols(&path, keys, false)?,
            Action::SaveAll { path } => self.save_all(&path, SaveWhat::All, false),
            Action::SaveSelected { path } => self.save_all(&path, SaveWhat::Selected, false),
            Action::SubmitRow => self.submit_row(),
            // VisiData's s / t / u move the cursor down after
            Action::ToggleSelectRow => {
                self.toggle_select_current();
                self.move_cursor_rows(1);
            }
            Action::SelectRow => {
                self.set_select_current(true);
                self.move_cursor_rows(1);
            }
            Action::UnselectRow => {
                self.set_select_current(false);
                self.move_cursor_rows(1);
            }
            Action::SelectAll => self.select_all(),
            Action::UnselectAll => {
                self.sheets.active_mut().view.selected = Default::default();
            }
            Action::StartSelectInput { unselect, all } => {
                self.start_input(Prompt::Select { unselect, all })
            }
            Action::SelectByRegex { regex, unselect, all } => {
                self.select_by_regex(&regex, unselect, all)
            }
            Action::SelectExpr { expr, unselect } => self.select_by_expr(expr, unselect),
            Action::DupSelected => self.open_dup_selected(),
            // a replayed or ranged `y` can't stop at a prompt: it copies the row
            Action::CopyRow | Action::CopySelected if self.on_dir_sheet() && !self.replaying => {
                self.start_copy_files(matches!(action, Action::CopySelected));
            }
            Action::CopyFiles { selected, dir } => self.copy_files(selected, &dir),
            Action::CopyRow | Action::CopySelected | Action::CopyCell | Action::CopyCells => {
                let selected = matches!(action, Action::CopySelected | Action::CopyCells);
                self.copy(selected, matches!(action, Action::CopyCell | Action::CopyCells), true);
            }
            Action::SysCopyRow => self.syscopy(false, false),
            Action::SysCopySelected => self.syscopy(true, false),
            Action::SysCopyCell => self.syscopy(false, true),
            Action::SysCopyCells => self.syscopy(true, true),
            Action::SysCopyColName => self.syscopy_colname()?,
            Action::SysPasteCells => self.syspaste(false),
            Action::SysPasteCellsSelected => self.syspaste(true),
            Action::PasteCell | Action::PasteCells => {
                self.paste_cells(action == Action::PasteCells)
            }
            Action::CutCell | Action::CutCells => {
                self.clear_cells(action == Action::CutCells, true)
            }
            Action::DeleteCell | Action::DeleteCells => {
                self.clear_cells(action == Action::DeleteCells, false)
            }
            Action::DeleteRow | Action::CutRow => self.delete_rows(false, action == Action::CutRow),
            Action::AddRow => self.add_rows(1, None, true),
            Action::AddRows { count } => self.add_rows(count, None, true),
            Action::StartAddRowsInput => match self.sheets.active().editable() {
                Ok(()) => self.start_input(Prompt::AddRows),
                Err(e) => self.fail(e),
            },
            Action::PasteAfter | Action::PasteBefore => self.paste_rows(action)?,
            Action::OpenNew => {
                let id = self.sheets.alloc_id();
                self.sheets.push(Sheet::open_new(id));
                self.spawn_materialize();
            }
            Action::DeleteSelected | Action::CutSelected => {
                self.delete_rows(true, action == Action::CutSelected)
            }
            Action::DedupeRows => self.dedupe_rows(),
            Action::SelectColDuplicates => self.select_col_duplicates()?,
            Action::SelectDuplicateRows => self.select_duplicate_rows(),
            Action::SelectErrors { all } => self.select_errors(all)?,
            Action::SelectRandom { n } => self.select_random(n),
            Action::SelectAround { n } => self.select_around(n)?,
            Action::RandomRows { n } => self.random_rows(n),
            Action::TogglePlanPanel => {
                self.sidebar = match self.sidebar {
                    Some(SidebarPage::Plan) => Some(SidebarPage::PlanOpt),
                    Some(SidebarPage::PlanOpt) => None,
                    _ => Some(SidebarPage::Plan),
                };
            }
            Action::ToggleSidebar => {
                self.sidebar = match self.sidebar {
                    Some(_) => None,
                    None => Some(self.sidebar_page.clone()),
                };
            }
            Action::CycleSidebar => self.cycle_sidebar(),
            Action::ShowSidebar { page } => self.show_sidebar(page),
            Action::Join { source, keys, how } => self.open_join(&source, &keys, &how),
            Action::Lookup { source, key, their_key, cols } => {
                self.lookup(&source, &key, &their_key, &cols)
            }
            Action::StartAddColInput | Action::StartCaptureInput => {
                self.start_add_col_input(action)
            }
            Action::StartSlideInput { left } => self.start_input(Prompt::Slide { left }),
            Action::StartWidthInput { all } => self.start_input(Prompt::Width { all }),
            Action::StartHeightInput => self.start_input(Prompt::Height),
            Action::SlideCol { by } => self.slide_col(by)?,
            Action::Order { columns } => self.order(columns)?,
            Action::AddCol { name } => self.add_col(name),
            Action::AddColShell { command, delay_ms } => self.add_col_shell(command, delay_ms),
            Action::AddColIncr => self.add_col_incr(false, 1),
            Action::AddColIncrKey => self.add_col_incr(true, 1),
            Action::AddColIncrStep { step } => self.add_col_incr(false, step),
            Action::AddColAggr { agg, column } => self.addcol_aggr(&agg, column),
            Action::AddColWindow { before, after } => self.addcol_window(before, after),
            Action::AddColsBulk { n } => self.add_cols_bulk(n),
            Action::StartNumberInput { ask } => self.start_input(Prompt::Number(ask)),
            Action::SetColIncr
            | Action::SetColIncrStep { .. }
            | Action::SetColFill
            | Action::AddColSplit { .. }
            | Action::Capture { .. } => self.set_col_fill(action)?,
            Action::PrecisionMore | Action::PrecisionLess | Action::SetPrecision { .. } => {
                self.precision(action)?
            }
            Action::MacroSheet => self.open_macros(),
            Action::OptionsSheet => self.open_options(),
            Action::StartMemoCell => self.start_memo_cell(),
            Action::MemoCell { name } => self.memo_cell(&name),
            Action::OpenMemos => self.open_memos(),
            Action::CommandLog { scope } => self.open_command_log(scope),
            Action::SaveCommandLog { path } => self.save_command_log(&path, false),
            Action::ReplayRow | Action::ReplayAll => {
                self.fail("replay: only on a command log (D)".into());
            }
            Action::ReplayStop => self.replay_stop(),
            Action::ThemeInput => self.theme_input(),
            Action::ThemeDefault => self.toast = Some(self.unset_option("theme")),
            Action::CommitSheet => self.ask_commit_sheet(),
            Action::ToggleFooter => {
                let on = (!self.theme.footer).to_string();
                let r = self.set_option("disp_footer", Some(&on));
                self.report(r);
            }
            Action::ToggleMultiline => {
                let h = self.sheets.active().view.row_height;
                self.set_row_height(if h == 1 { crate::sheet::DEFAULT_ROW_HEIGHT } else { 1 });
            }
            Action::SetRowHeight { height } => self.set_row_height(height),
            Action::RowHeightMax => self.row_height_max(),
            Action::ScrollCells { down } => self.scroll_cells(down),
            Action::ScrollCellsEnd { bottom } => self.scroll_cells_end(bottom),
            Action::PanCells { right } => self.pan_cells(right)?,
            Action::PanCellsEnd { right } => self.pan_cells_end(right)?,
            Action::ScrollView { down, right } => self.scroll_view(down, right),
            Action::ScrollColEdge { right } => {
                let s = self.sheets.active_mut();
                let pinned = s.view.pinned(s.state.widths.len());
                // at the right edge: `clamp_view` scrolls only until it shows
                s.view.col_offset =
                    if right { 0 } else { s.view.col_cursor.saturating_sub(pinned) };
            }
            Action::ResizeMaxAll { all } => self.resize_max_all(all)?,
            Action::ToggleGraphGrid => match self.sheets.active().state.plot.is_some() {
                true => {
                    let on = (!self.theme.graph_grid).to_string();
                    let r = self.set_option("disp_graph_grid", Some(&on));
                    self.report(r);
                }
                false => self.fail("graph-grid: only on a plot".into()),
            },
            Action::SetOption { name, value } => {
                let r = self.set_option(&name, value.as_deref());
                self.report(r);
            }
            Action::SetFmtstr { fmt } => {
                let Some(column) = self.current_column_name() else {
                    return Break(());
                };
                let s = self.sheets.active_mut();
                let t = s.display_change(|s| s.set_fmtstr(&column, &fmt));
                self.report(t);
            }
            Action::SetFormatEnum { map } => {
                let Some(column) = self.current_column_name() else {
                    return Break(());
                };
                let s = self.sheets.active_mut();
                let t = s.display_change(|s| s.set_enum(&column, &map));
                self.report(t);
            }
            Action::Derive { name, expr } => self.derive(name, expr),
            Action::StartEditInput => self.start_edit_input()?,
            Action::SysEditCell if self.on_dir_sheet() => self.sysopen_files(false),
            Action::SysEditSelected if self.on_dir_sheet() => self.sysopen_files(true),
            Action::SysEditSelected => self.start_sysedit_rows(),
            Action::SysEditRows { format } => self.sysedit_rows(format),
            Action::SysEditCell => self.sysedit_cell()?,
            Action::StartSetColInput => match self.sheets.active().editable() {
                Ok(()) => self.start_input(Prompt::SetCol),
                Err(e) => self.fail(e),
            },
            Action::StartSetExprInput => match self.sheets.active().editable() {
                Ok(()) => self.start_input(Prompt::SetExpr),
                Err(e) => self.fail(e),
            },
            Action::SetExpr { expr } => self.set_expr(expr)?,
            Action::StartSetCellExprInput => match self.sheets.active().editable() {
                Ok(()) => self.start_input(Prompt::SetCellExpr),
                Err(e) => self.fail(e),
            },
            Action::SetCellExpr { expr } => self.set_cell_expr(expr)?,
            Action::SetColFake { kind } => self.fake_cells(kind, false),
            Action::FakeMask { kind } => self.fake_cells(kind, true),
            Action::Color { column, pred, style } => self.color(column, pred, style),
            Action::ColorFromCol { row, from } => self.color_from_col(row, from),
            Action::Validate { column, pred } => self.validate(column, pred)?,
            Action::Validations => self.toast = Some(self.sheets.active().validations_text()),
            Action::Trust { arg } => self.trust(arg.as_deref()),
            Action::Handlers => self.handlers(),
            Action::Scale { column, colors } => {
                let colors = colors.unwrap_or_else(|| (SCALE_LOW.into(), SCALE_HIGH.into()));
                self.scale(column, Some(colors))
            }
            Action::DataBar { column } => self.scale(column, None),
            Action::NoColor { column } => self.no_color(column),
            Action::SetFilterExpr { expr } => self.set_filter_expr(expr),
            Action::EditCell { value } => self.edit_cell(value)?,
            Action::SetCol { value } => self.set_col(value)?,
            Action::Sql { query } => self.open_sql(&query),
            Action::ExecSql { sql } => self.exec_sql(sql),
            Action::Export { path } => self.export(&path),
            Action::HideUniform => {
                let sheet = self.sheets.active().clone();
                self.spawn_job("uniform", move || {
                    Ok(JobDone::Hide(sheet.uniform_columns().map_err(|e| e.to_string())?))
                });
            }
            Action::OpenColumns => self.open_columns(),
            Action::OpenColumnsAll => self.open_columns_all(),
            Action::SetcolPrecisionInput => {
                self.start_input(Prompt::Ex);
                if let Some((_, line)) = self.input.as_mut() {
                    line.set("precision ");
                }
            }
            Action::KeySelected { .. }
            | Action::TypeSelected { .. }
            | Action::JoinCols
            | Action::JoinSheetsCols { .. }
            | Action::TypeFloatSiSelected
            | Action::TypeCustomDateSelected { .. }
            | Action::AggregateCols { .. }
            | Action::StartAggregateInput { selected: true, .. } => {
                self.fail("only on the columns sheet (C)".into());
            }
            Action::StartAggregateInput { memo, selected } => {
                self.start_input(Prompt::Aggregate { memo, selected })
            }
            Action::AggregateCol { names } => self.aggregate_col(names)?,
            Action::MemoAggregate { names } => {
                let Some(c) = self.current_column_name() else {
                    return Break(());
                };
                let r = self.sheets.active().memo_aggregate(&c, &names);
                self.report(r);
            }
            Action::UnfurlCol => self.unfurl_col()?,
            Action::DupSheet => {
                let id = self.sheets.alloc_id();
                let copy = Sheet::copy_from(self.sheets.active(), id);
                self.sheets.push(copy);
                self.spawn_materialize();
            }
            Action::Describe => self.describe(),
            Action::OpenStatuses => self.open_statuses(false, false),
            Action::Errors { all } => self.open_statuses(true, !all),
            Action::ErrorCell => self.error_cell()?,
            Action::OpenJobs => self.open_jobs(),
            Action::OpenConfig => {
                let path = self.plugins.as_ref().and_then(|p| p.config_file().map(Into::into));
                match path.or_else(crate::plugins::default_config_path) {
                    Some(p) => self.edit_config = Some(p),
                    None => self.fail("open-config: no $XDG_CONFIG_HOME or $HOME".into()),
                }
            }
            Action::DescribeAll => {
                let Some(aggs) = self.describe_aggrs() else { return Continue(()) };
                let Some(all) = self.picked_sheets("describe-selected") else {
                    return Continue(());
                };
                let id = self.sheets.alloc_id();
                self.spawn_job("describe", move || {
                    Ok(JobDone::PushSheet(Box::new(Sheet::describe_all(&all, id, &aggs)?)))
                });
            }
            Action::FreqSummary => {
                let id = self.sheets.alloc_id();
                let parent = self.sheets.active().clone();
                self.spawn_job("freq", move || {
                    Ok(JobDone::PushSheet(Box::new(Sheet::freq_summary(&parent, id)?)))
                });
            }
            Action::PivotCurrent => self.pivot_current()?,
            Action::TimeWalk { n } => self.time_walk(n),
            Action::ExpandCol { depth } => self.expand(depth, false),
            Action::ExpandCols { depth } => self.expand(depth, true),
            Action::StartExpandDepthInput { all } => self.start_input(Prompt::ExpandDepth { all }),
            Action::ContractCol { depth } => self.contract(depth, false),
            Action::ContractCols { depth } => self.contract(depth, true),
            Action::StartContractDepthInput { all } => {
                self.start_input(Prompt::ContractDepth { all });
            }
            Action::OpenDirParent => self.open_dir_parent(),
            Action::OpenUndoTree => {
                let id = self.sheets.alloc_id();
                let tree = Sheet::undo_tree_of(self.sheets.active(), id);
                self.sheets.push(tree);
                self.spawn_materialize();
            }
            Action::RedoInput { undo } => self.redo_input(undo),
            Action::Undo | Action::Redo => {
                let undo = matches!(action, Action::Undo);
                if self.sheets.active_mut().time_travel(undo) {
                    self.spawn_materialize();
                } else {
                    self.fail(format!("nothing to {}", if undo { "undo" } else { "redo" }));
                }
            }
            Action::SubmitSelected if self.on_dir_sheet() => self.open_dir_rows(true),
            Action::SubmitSelected => self.dive_freq(true, false),
            Action::SelectEqualCell => self.select_equal_cell()?,
            Action::SelectEqualSelected => self.select_equal_selected()?,
            Action::SelectFirst => self.select_first(),
            Action::AddColHistogram => self.add_col_histogram(),
            Action::Bin { edges } => self.add_col_bin(edges),
            Action::AddColSparkline => self.add_col_sparkline(),
            Action::CleanNames => {
                let names = (self.visible_cols().into_iter())
                    .map(|c| (crate::reader::clean_name(&c), c))
                    .filter(|(new, old)| new != old && !new.is_empty())
                    .map(|(new, old)| (old, new))
                    .collect();
                self.rename_columns(names);
            }
            Action::StartDiffInput => self.start_input(Prompt::Diff),
            Action::SelectToSelected { forward } => self.select_to_selected(forward),
            // checkpointed when the rows arrive (`JobDone::SelectIn`)
            Action::SelectBefore | Action::UnselectBefore
                if let Origin::Describe { parent } = self.sheets.active().origin =>
            {
                self.select_described(parent, matches!(action, Action::SelectBefore));
            }
            Action::SelectBefore | Action::UnselectBefore => self.select_before(action),
            Action::StartGoColInput => self.start_input(Prompt::GoCol),
            Action::StartGoRowInput => self.start_input(Prompt::GoRow),
            Action::GoRow { n } => self.go_row_number(n),
            Action::SortChange { descending } => self.sort_change(descending),
            Action::SortKeysAdd { descending } => self.sort_keys_add(descending)?,
            Action::SelectRows { span, op } => self.select_rows(span, op),
            Action::SelectEqualRow { typed } => self.select_equal_row(typed, true)?,
            Action::SelectExactCell => self.select_equal_row(true, false)?,
            Action::PageCols { right } => {
                let width = self.sheet_area.width;
                let s = self.sheets.active_mut();
                let off = crate::widget::page_cols(&s.view, &s.state.widths, width, right);
                s.view.col_offset = off;
                s.view.col_cursor = s.view.pinned(s.state.widths.len()) + off;
            }
            Action::QuitSheetFree => self.ask_pop_sheet(true),
            Action::UndoLastQuit => match self.sheets.reopen_last() {
                true => self.spawn_materialize(),
                false => self.fail("gU: no sheet was closed".into()),
            },
            Action::OpenCellFile => self.open_cell_file(),
            Action::ResizeColMax
            | Action::ResizeColsMax
            | Action::ResizeColHalf
            | Action::SetWidth { .. } => {
                let before = self.sheets.active().snapshot();
                let flow = match action {
                    Action::ResizeColMax => self.resize_col_max(),
                    Action::ResizeColsMax => self.resize_cols_max(),
                    Action::ResizeColHalf => self.resize_col_half(),
                    Action::SetWidth { width, all } => self.set_width(width, all),
                    _ => Continue(()),
                };
                self.sheets.active_mut().keep_display_change(before);
                flow?
            }
            Action::ShowVersion => {
                self.toast = Some(format!("vdrs {}", env!("CARGO_PKG_VERSION")));
            }
            Action::SubmitInput
            | Action::CancelInput
            | Action::InputBackspace
            | Action::InputNormal => {}
        }
        Continue(())
    }
}

/// A motion count as signed steps; no count is one.
fn steps(count: Option<usize>) -> isize {
    isize::try_from(count.unwrap_or(1)).unwrap_or(isize::MAX)
}

/// `3 edits`.
fn edits(n: usize) -> String {
    if n == 1 { "1 edit".into() } else { format!("{n} edits") }
}
