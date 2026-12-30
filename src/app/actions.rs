//! Action dispatch: what each keymap / ex-line `Action` does to the app.

use super::*;

pub(super) mod cols;
mod edit;
mod files;
mod lookup;
mod nav;
mod select;
mod sheets;
mod ui;
mod view;
mod vim;
pub(super) use vim::normal_keys;

use std::ops::ControlFlow::{self, Break, Continue};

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
        if action.effect() == Effect::EditRows && self.copy_first(&action) {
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
        if self.command_log_dispatch(&action) {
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
        if self.vim.visual.is_some() && self.visual_dispatch(&action) {
            return;
        }
        if action.undoable() {
            if !self.prompt.submitting {
                self.prompt.last = None; // `zU` must not reach past this change
            }
            self.sheets.active_mut().checkpoint();
        }
        if action.effect() == Effect::Jump {
            self.record_jump();
        }
        // `"xp`: the paste reads register `x` (`"+p`: the system clipboard)
        let pastes = matches!(
            action,
            Action::PasteCell | Action::PasteCells | Action::PasteAfter | Action::PasteBefore
        );
        if pastes && let Some(c) = self.registers.prefix.take().filter(|c| *c != '"') {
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
            let Some(named) = self.registers.named.get(&c).cloned() else {
                self.fail(format!("register \"{c} is empty"));
                return;
            };
            let unnamed = self.registers.unnamed.replace(named);
            self.dispatch(action);
            self.registers.unnamed = unnamed;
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
            Action::ToggleMacroRecord => self.toggle_macro_record(),
            Action::Macro(steps) => self.run_macro(steps),
            Action::Lua(id) => self.run_lua(id, None),
            Action::LuaCommand { id, args } => self.run_lua(id, Some(&args)),
            Action::RepeatLast => self.repeat_last(),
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
            Action::GotoLeftmost => self.goto_leftmost(),
            Action::GotoRightmost => self.goto_rightmost(),
            Action::FreezeColumn => self.freeze_to_cursor(),
            Action::UnfreezeAll => self.sheets.active_mut().view.frozen_left = 0,
            Action::FreezeCol => self.freeze_col()?,
            Action::SetColFreeze => self.setcol_freeze()?,
            Action::AddColAggregate { aggs, params } => self.addcol_aggregate(&aggs, &params),
            Action::AddColRankSheet => self.addcol_rank_sheet(),
            Action::AddColSource => self.addcol_source(),
            Action::HideCol => self.hide_col(),
            Action::HideNamed { column } => self.hide_named(column),
            Action::UnhideAll => self.unhide_all(),
            Action::KeyCol => self.key_col(),
            Action::UnkeyCol => self.unkey_col(),
            Action::UnkeyAll => self.unkey_all(),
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
            Action::TypeCastDecimal => self.type_cast_decimal(),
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
            Action::SetFilter { column, regex } => self.set_filter(column, regex),
            Action::ClearFilter => self.clear_filter(),
            Action::SortAsc => self.sort_current_column(SortOrder::Asc),
            Action::SortDesc => self.sort_current_column(SortOrder::Desc),
            Action::SetSort { column, descending } => self.set_sort(column, descending),
            Action::ClearSort => self.clear_sort(),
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
            Action::Refresh if self.on_file_list() => self.relist(),
            Action::Refresh if self.sheets.active().rereads_file() => self.reload_rows(false),
            Action::Refresh => self.refresh(crate::sheet::Above::All),
            Action::HighlightClear => self.highlight_clear(),
            Action::OpenUrl => self.open_url(),
            Action::ReloadRows => self.reload_rows(false),
            Action::ReloadSelected => self.reload_selected(false),
            Action::HelpCommands => self.help_commands(),
            Action::Visual { block } => self.start_visual(block),
            Action::RegisterPrefix => self.vim.awaiting = Some(crate::app::Await::Register),
            Action::SetMark => self.vim.awaiting = Some(crate::app::Await::SetMark),
            Action::GoMark => self.vim.awaiting = Some(crate::app::Await::GoMark),
            Action::PlayMacro => self.vim.awaiting = Some(crate::app::Await::Play),
            Action::RecordMacro => self.record_macro(),
            Action::Operator { op, count } => {
                self.vim.operator = Some(crate::app::Pending { op, count, ..Default::default() });
            }
            Action::Registers => self.registers(),
            Action::HalfPage { down } => self.half_page(down),
            Action::ScreenRow { at } => self.screen_row(at),
            Action::ScrollTo { at } => self.scroll_to(at),
            Action::CellMotion { to } => self.cell_motion(to)?,
            Action::ValueChange { forward } | Action::NullChange { forward } => {
                self.value_change(forward, action)?
            }
            Action::GotoSelected { forward } => self.goto_selected(forward),
            Action::SortKeys { descending } => self.sort_keys(descending)?,
            Action::Transpose => self.transpose(),
            Action::Corr => self.spawn_sheet("corr", Sheet::corr_from),
            Action::Qq => self.qq(),
            Action::JoinAll { how } => self.open_join_all(how),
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
            Action::Melt => self.melt(),
            Action::StartMeltRegexInput => {
                self.start_input_with(Prompt::MeltRegex, "(.*)_(.*)");
            }
            Action::MeltRegex { regex } => self.open_melt_regex(&regex),
            Action::ExPrompt { cmd } => self.ex_prompt(cmd),
            Action::StartGoColRegexInput => self.start_input(Prompt::GoColRegex),
            Action::SearchCell { backward } => self.search_cell(backward)?,
            Action::Reselect => self.reselect(),
            Action::JumpBack => self.jump_back(),
            Action::JumpForward => self.jump_forward(),
            Action::Jumps => self.jumps(),
            Action::JumpPrev => self.jump_prev(),
            Action::JumpSheet { n } => self.jump_sheet(n),
            Action::JumpSheetNamed { name } => self.jump_sheet_named(&name),
            Action::JumpFirst => self.jump_first(),
            Action::OpenSibling { next } => self.ask_open_sibling(next),
            Action::RenameSheet { name } => self.rename_sheet(name),
            Action::GuardSheet { on } => self.guard_sheet(on),
            Action::Suspend => self.terminal_requests.push_back(TerminalRequest::Suspend),
            Action::Plot { x, ys, by, top } => self.plot(x, ys, by, top, PlotStyle::Points),
            Action::Line { x, ys, by, top } => self.plot(x, ys, by, top, PlotStyle::Line),
            Action::Map { lon, lat, by } => self.map(lon, lat, by),
            Action::BarColumns { label, values, agg, by, top } => {
                self.spawn_sheet("bar", move |parent, id| {
                    Sheet::bar_columns_from(parent, id, &label, &values, agg.as_deref(), &by, top)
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
            Action::Bars => self.spawn_sheet("bar", Sheet::bars_from),
            Action::PlotNumerics => self.plot_keys(true, PlotStyle::Points),
            Action::SplitPane { .. }
            | Action::ClosePane
            | Action::FocusPane
            | Action::SwapPanes => {
                self.pane(&action);
            }
            Action::Link { on } => self.link(on)?,
            Action::CopyStats => self.copy_stats()?,
            Action::StartSubstInput { mode } => self.start_edit_prompt(Prompt::Subst { mode }),
            Action::Substitute { pattern, replacement, all } => {
                self.substitute(&pattern, &replacement, all)
            }
            Action::SubstPrompted { pattern, replacement, mode } => {
                self.subst_prompted(&pattern, &replacement, mode)
            }
            Action::SelectIds { ids } => self.select_ids(ids),
            Action::MkSession { path } => self.mksession(path),
            Action::SetCursor { row, column } => self.set_cursor(row, column),
            Action::Save { path } => self.save_active(&path, false),
            Action::SaveCols { path, keys } => self.save_cols(&path, keys, false)?,
            Action::SaveAll { path } => self.save_all(&path, SaveWhat::All, false),
            Action::SaveSelected { path } => self.save_all(&path, SaveWhat::Selected, false),
            Action::SubmitRow => self.submit_row(),
            Action::ToggleSelectRow => self.toggle_select_row(),
            Action::SelectRow => self.select_row(true),
            Action::UnselectRow => self.select_row(false),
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
            Action::StartAddRowsInput => self.start_edit_prompt(Prompt::AddRows),
            Action::PasteAfter | Action::PasteBefore => self.paste_rows(action)?,
            Action::OpenNew => self.push_new(|_, id| Sheet::open_new(id)),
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
            Action::TogglePlanPanel => self.toggle_plan_panel(),
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::CycleSidebar => self.cycle_sidebar(),
            Action::ShowSidebar { page } => self.show_sidebar(page),
            Action::Join { source, keys, how } => self.open_join(&source, &keys, how),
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
            Action::ToggleFooter => self.toggle_footer(),
            Action::ToggleMultiline => self.toggle_multiline(),
            Action::SetRowHeight { height } => self.set_row_height(height),
            Action::RowHeightMax => self.row_height_max(),
            Action::ScrollCells { down } => self.scroll_cells(down),
            Action::ScrollCellsEnd { bottom } => self.scroll_cells_end(bottom),
            Action::PanCells { right } => self.pan_cells(right)?,
            Action::PanCellsEnd { right } => self.pan_cells_end(right)?,
            Action::ScrollView { down, right } => self.scroll_view(down, right),
            Action::ScrollColEdge { right } => self.scroll_col_edge(right),
            Action::ResizeMaxAll { all } => self.resize_max_all(all)?,
            Action::ToggleGraphGrid => self.toggle_graph_grid(),
            Action::SetOption { name, value } => {
                let r = self.set_option(&name, value.as_deref());
                self.report(r);
            }
            Action::SetFmtstr { fmt } => self.set_fmtstr(&fmt)?,
            Action::SetFormatEnum { map } => self.set_format_enum(&map)?,
            Action::Derive { name, expr } => self.derive(name, expr),
            Action::StartEditInput => self.start_edit_input()?,
            Action::SysEditCell if self.on_dir_sheet() => self.sysopen_files(false),
            Action::SysEditSelected if self.on_dir_sheet() => self.sysopen_files(true),
            Action::SysEditSelected => self.start_sysedit_rows(),
            Action::SysEditRows { format } => self.sysedit_rows(format),
            Action::SysEditCell => self.sysedit_cell()?,
            Action::StartSetColInput => self.start_edit_prompt(Prompt::SetCol),
            Action::StartSetExprInput => self.start_edit_prompt(Prompt::SetExpr),
            Action::SetExpr { expr } => self.set_expr(expr)?,
            Action::StartSetCellExprInput => self.start_edit_prompt(Prompt::SetCellExpr),
            Action::SetCellExpr { expr } => self.set_cell_expr(expr)?,
            Action::SetColFake { kind } => self.fake_cells(kind, false),
            Action::FakeMask { kind } => self.fake_cells(kind, true),
            Action::Color { column, pred, style } => self.color(column, pred, style),
            Action::ColorFromCol { row, from } => self.color_from_col(row, from),
            Action::Validate { column, pred } => self.validate(column, pred)?,
            Action::Validations => self.toast = Some(self.sheets.active().validations_text()),
            Action::Trust { arg } => self.trust(arg.as_deref()),
            Action::Handlers => self.handlers(),
            Action::Scale { column, colors } => self.color_scale(column, colors),
            Action::DataBar { column } => self.scale(column, None),
            Action::NoColor { column } => self.no_color(column),
            Action::SetFilterExpr { expr } => self.set_filter_expr(expr),
            Action::EditCell { value } => self.edit_cell(value)?,
            Action::SetCol { value } => self.set_col(value)?,
            Action::Sql { query } => self.open_sql(&query),
            Action::ExecSql { sql } => self.exec_sql(sql),
            Action::Export { path } => self.export(&path),
            Action::HideUniform => self.hide_uniform(),
            Action::OpenColumns => self.open_columns(),
            Action::OpenColumnsAll => self.open_columns_all(),
            Action::SetcolPrecisionInput => {
                self.start_input_with(Prompt::Ex, "precision ");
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
            Action::MemoAggregate { names } => self.memo_aggregate(&names)?,
            Action::UnfurlCol => self.unfurl_col()?,
            Action::DupSheet => self.push_new(Sheet::copy_from),
            Action::Describe => self.describe(),
            Action::OpenStatuses => self.open_statuses(false, false),
            Action::Errors { all } => self.open_statuses(true, !all),
            Action::ErrorCell => self.error_cell()?,
            Action::OpenJobs => self.open_jobs(),
            Action::OpenConfig => self.open_config(),
            Action::DescribeAll => self.describe_all(),
            Action::FreqSummary => self.spawn_sheet("freq", Sheet::freq_summary),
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
            Action::OpenUndoTree => self.push_new(Sheet::undo_tree_of),
            Action::RedoInput { undo } => self.redo_input(undo),
            Action::Undo | Action::Redo => self.undo_or_redo(matches!(action, Action::Undo)),
            Action::SubmitSelected if self.on_dir_sheet() => self.open_dir_rows(true),
            Action::SubmitSelected => self.dive_freq(true, false),
            Action::SelectEqualCell => self.select_equal_cell()?,
            Action::SelectEqualSelected => self.select_equal_selected()?,
            Action::SelectFirst => self.select_first(),
            Action::AddColHistogram => self.add_col_histogram(),
            Action::Bin { edges } => self.add_col_bin(edges),
            Action::AddColSparkline => self.add_col_sparkline(),
            Action::CleanNames => self.clean_names(),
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
            Action::SortAdd { descending } => self.sort_add(descending),
            Action::SortChange { descending } => self.sort_change(descending),
            Action::SortKeysAdd { descending } => self.sort_keys_add(descending)?,
            Action::SelectRows { span, op } => self.select_rows(span, op),
            Action::SelectEqualRow { typed } => self.select_equal_row(typed, true)?,
            Action::SelectExactCell => self.select_equal_row(true, false)?,
            Action::PageCols { right } => self.page_cols(right),
            Action::QuitSheetFree => self.ask_pop_sheet(true),
            Action::UndoLastQuit => match self.sheets.reopen_last() {
                true => self.spawn_materialize(),
                false => self.fail("gU: no sheet was closed".into()),
            },
            Action::OpenCellFile => self.open_cell_file(),
            Action::ResizeColMax
            | Action::ResizeColsMax
            | Action::ResizeColHalf
            | Action::SetWidth { .. } => self.resize(action)?,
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
