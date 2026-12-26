//! Names and ex forms of actions: `vd.bind` names, macros, sessions (S-19).

use super::*;
use crate::sheet::{LogScope, PlotAxis};

impl Action {
    /// Every action with a name, at its default arguments. The name is the
    /// Lua API's (`vd.bind`, S-10: locked) and, kebab-cased, an ex command
    /// (`:select-all`). Input-layer actions only make sense inside a prompt.
    #[rustfmt::skip]
    pub const NAMED: &[(&'static str, Action)] = {
        use Action::*;
        &[
        ("cursor_down", CursorDown { count: None }),
        ("cursor_up", CursorUp { count: None }),
        ("cursor_left", CursorLeft { count: None }),
        ("cursor_right", CursorRight { count: None }),
        ("page_down", PageDown),
        ("page_up", PageUp),
        ("goto_top", GotoTop),
        ("goto_bottom", GotoBottom),
        ("goto_leftmost", GotoLeftmost),
        ("goto_rightmost", GotoRightmost),
        ("freeze_column", FreezeColumn),
        ("freeze_col", FreezeCol),
        ("setcol_freeze", SetColFreeze),
        ("addcol_split", ExPrompt { cmd: "addcol-split" }),
        ("setcol_format_enum", ExPrompt { cmd: "setcol-format-enum" }),
        ("unfreeze_all", UnfreezeAll),
        ("hide_col", HideCol),
        ("unhide_all", UnhideAll),
        ("key_col", KeyCol),
        ("key_col_off", UnkeyCol),
        ("unkey_all", UnkeyAll),
        ("start_rename_col_input", StartRenameColInput),
        ("rename_col_selected", RenameColsFromRows { all: false, overwrite: true }),
        ("rename_cols_row", RenameColsFromRows { all: true, overwrite: false }),
        ("rename_cols_selected", RenameColsFromRows { all: true, overwrite: true }),
        ("type_cast_int", TypeCastInt),
        ("type_cast_float", TypeCastFloat),
        ("type_cast_string", TypeCastString),
        ("type_cast_date", TypeCastDate),
        ("type_cast_currency", TypeCastCurrency),
        ("type_decimal", TypeCastDecimal),
        ("type_cast_json", TypeCastJson),
        ("type_cast_len", TypeCastLen),
        ("type_any", TypeAny),
        ("type_cast_floatsi", TypeCastFloatSi),
        ("start_customdate_input", StartCustomDateInput),
        ("start_search_input", StartSearchInput { all_columns: false, backward: false }),
        ("start_searchr_input", StartSearchInput { all_columns: false, backward: true }),
        ("start_search_all_input", StartSearchInput { all_columns: true, backward: false }),
        ("start_searchr_all_input", StartSearchInput { all_columns: true, backward: true }),
        ("start_search_keys_input", StartSearchKeysInput),
        ("start_search_expr_input", StartSearchExprInput { backward: false }),
        ("start_searchr_expr_input", StartSearchExprInput { backward: true }),
        ("start_derive_input", StartDeriveInput),
        ("start_select_expr_input", StartSelectExprInput { unselect: false }),
        ("start_unselect_expr_input", StartSelectExprInput { unselect: true }),
        ("start_filter_input", StartFilterInput),
        ("start_ex_input", StartExInput),
        ("submit_input", SubmitInput),
        ("cancel_input", CancelInput),
        ("input_backspace", InputBackspace),
        ("input_normal", InputNormal),
        ("search_next", SearchNext),
        ("search_prev", SearchPrev),
        ("clear_filter", ClearFilter),
        ("clear_sort", ClearSort),
        ("sort_asc", SortAsc),
        ("sort_desc", SortDesc),
        ("open_freq_table", OpenFreqTable),
        ("open_sheet_switcher", OpenSheetSwitcher),
        ("open_sheets_all", OpenSheetsAll),
        ("submit_row", SubmitRow),
        ("submit_selected", SubmitSelected),
        ("toggle_plan_panel", TogglePlanPanel),
        ("toggle_sidebar", ToggleSidebar),
        ("cycle_sidebar", CycleSidebar),
        ("pop_sheet", PopSheet),
        ("start_edit_input", StartEditInput),
        ("sysedit_cell", SysEditCell),
        ("sysedit_selected", SysEditSelected),
        ("memo_cell", StartMemoCell),
        ("open_memos", OpenMemos),
        ("cmdlog_sheet", CommandLog { scope: LogScope::Sheet }),
        ("cmdlog_sheet_only", CommandLog { scope: LogScope::SheetOnly }),
        ("cmdlog_all", CommandLog { scope: LogScope::All }),
        ("save_cmdlog", ExPrompt { cmd: "save-cmdlog" }),
        ("replay_row", ReplayRow),
        ("replay_all", ReplayAll),
        ("replay_stop", ReplayStop),
        ("start_setcol_input", StartSetColInput),
        ("start_setexpr_input", StartSetExprInput),
        ("start_setcell_expr_input", StartSetCellExprInput),
        ("quit", Quit),
        ("cancel_jobs", CancelJobs),
        ("cancel_all_jobs", CancelAllJobs),
        ("redraw", Redraw),
        ("repeat_last", RepeatLast),
        ("toggle_select_row", ToggleSelectRow),
        ("select_row", SelectRow),
        ("unselect_row", UnselectRow),
        ("select_all", SelectAll),
        ("unselect_all", UnselectAll),
        ("start_select_input", StartSelectInput { unselect: false, all: false }),
        ("start_unselect_input", StartSelectInput { unselect: true, all: false }),
        ("start_select_cols_input", StartSelectInput { unselect: false, all: true }),
        ("start_unselect_cols_input", StartSelectInput { unselect: true, all: true }),
        ("dup_selected", DupSelected),
        ("dup_sheet", DupSheet),
        ("select_equal_cell", SelectEqualCell),
        ("select_equal_selected", SelectEqualSelected),
        ("select_first", SelectFirst),
        ("clean_names", CleanNames),
        ("addcol_histogram", AddColHistogram),
        ("addcol_sparkline", AddColSparkline),
        ("select_col_duplicates", SelectColDuplicates),
        ("select_duplicate_rows", SelectDuplicateRows),
        ("select_error", SelectErrors { all: true }),
        ("select_error_col", SelectErrors { all: false }),
        ("select_random", ExPrompt { cmd: "select-random" }),
        ("select_around_n", ExPrompt { cmd: "select-around-n" }),
        ("random_rows", ExPrompt { cmd: "random-rows" }),
        ("dedupe_rows", DedupeRows),
        ("copy_row", CopyRow),
        ("copy_selected", CopySelected),
        ("copy_cell", CopyCell),
        ("copy_cells", CopyCells),
        ("syscopy_row", SysCopyRow),
        ("syscopy_selected", SysCopySelected),
        ("syscopy_cell", SysCopyCell),
        ("syscopy_cells", SysCopyCells),
        ("syscopy_colname", SysCopyColName),
        ("syspaste_cells", SysPasteCells),
        ("syspaste_cells_selected", SysPasteCellsSelected),
        ("paste_cell", PasteCell),
        ("paste_cells", PasteCells),
        ("cut_cell", CutCell),
        ("cut_cells", CutCells),
        ("delete_cell", DeleteCell),
        ("delete_cells", DeleteCells),
        ("delete_row", DeleteRow),
        ("delete_selected", DeleteSelected),
        ("cut_row", CutRow),
        ("cut_selected", CutSelected),
        ("add_row", AddRow),
        ("start_add_rows_input", StartAddRowsInput),
        ("paste_after", PasteAfter),
        ("paste_before", PasteBefore),
        ("open_new", OpenNew),
        ("hide_uniform", HideUniform),
        ("describe", Describe),
        ("describe_all", DescribeAll),
        ("open_statuses", OpenStatuses),
        ("error_recent", Errors { all: false }),
        ("errors_all", Errors { all: true }),
        ("error_cell", ErrorCell),
        ("threads_all", OpenJobs),
        ("open_config", OpenConfig),
        ("freq_summary", FreqSummary),
        ("pivot_current", PivotCurrent),
        ("start_diff_input", StartDiffInput),
        ("undo", Undo),
        ("undo_redo_input", RedoInput { undo: true }),
        ("redo_input", RedoInput { undo: false }),
        ("redo", Redo),
        ("open_undo_tree", OpenUndoTree),
        ("open_dir_parent", OpenDirParent),
        ("expand_col", ExpandCol { depth: 1 }),
        ("start_expand_depth_input", StartExpandDepthInput { all: false }),
        ("start_expand_all_depth_input", StartExpandDepthInput { all: true }),
        ("expand_cols", ExpandCols { depth: 1 }),
        ("contract_col", ContractCol { depth: 1 }),
        ("contract_cols", ContractCols { depth: 1 }),
        ("start_contract_depth_input", StartContractDepthInput { all: false }),
        ("start_contract_all_depth_input", StartContractDepthInput { all: true }),
        ("unfurl_col", UnfurlCol),
        ("open_columns", OpenColumns),
        ("open_columns_all", OpenColumnsAll),
        ("key_selected", KeySelected { on: true }),
        ("key_off_selected", KeySelected { on: false }),
        ("type_int_selected", TypeSelected { name: "int" }),
        ("type_float_selected", TypeSelected { name: "float" }),
        ("type_string_selected", TypeSelected { name: "str" }),
        ("type_date_selected", TypeSelected { name: "date" }),
        ("type_currency_selected", TypeSelected { name: "currency" }),
        ("type_len_selected", TypeSelected { name: "len" }),
        ("type_any_selected", TypeSelected { name: "" }),
        ("start_aggregate_input", StartAggregateInput { memo: false, selected: false }),
        ("start_memo_aggregate_input", StartAggregateInput { memo: true, selected: false }),
        ("start_aggregate_cols_input", StartAggregateInput { memo: false, selected: true }),
        ("macro_record", ToggleMacroRecord),
        ("refresh", Refresh),
        ("reload_rows", ReloadRows),
        ("help_commands", HelpCommands),
        ("jump_prev", JumpPrev),
        ("jump_sheet_1", JumpSheet { n: 1 }),
        ("jump_sheet_2", JumpSheet { n: 2 }),
        ("jump_sheet_3", JumpSheet { n: 3 }),
        ("jump_sheet_4", JumpSheet { n: 4 }),
        ("jump_sheet_5", JumpSheet { n: 5 }),
        ("jump_sheet_6", JumpSheet { n: 6 }),
        ("jump_sheet_7", JumpSheet { n: 7 }),
        ("jump_sheet_8", JumpSheet { n: 8 }),
        ("jump_sheet_9", JumpSheet { n: 9 }),
        ("jump_sheet_10", JumpSheet { n: 10 }),
        ("jump_first", JumpFirst),
        ("jump_sheet", ExPrompt { cmd: "jump-sheet" }),
        ("open_source_next", OpenSibling { next: true }),
        ("open_source_prev", OpenSibling { next: false }),
        ("rename_sheet", ExPrompt { cmd: "rename-sheet" }),
        ("guard_sheet", GuardSheet { on: true }),
        ("guard_sheet_off", GuardSheet { on: false }),
        ("suspend", Suspend),
        ("jump_back", JumpBack),
        ("jump_forward", JumpForward),
        ("jumps", Jumps),
        ("visual_rows", Visual { block: false }),
        ("visual_block", Visual { block: true }),
        ("reselect", Reselect),
        ("half_page_down", HalfPage { down: true }),
        ("half_page_up", HalfPage { down: false }),
        ("screen_top", ScreenRow { at: 0 }),
        ("screen_middle", ScreenRow { at: 1 }),
        ("screen_bottom", ScreenRow { at: 2 }),
        ("scroll_top", ScrollTo { at: 0 }),
        ("scroll_middle", ScrollTo { at: 1 }),
        ("scroll_bottom", ScrollTo { at: 2 }),
        ("next_cell", CellMotion { to: 1 }),
        ("prev_cell", CellMotion { to: -1 }),
        ("last_cell", CellMotion { to: 2 }),
        ("next_value", ValueChange { forward: true }),
        ("next_null", NullChange { forward: true }),
        ("prev_null", NullChange { forward: false }),
        ("next_selected", GotoSelected { forward: true }),
        ("prev_selected", GotoSelected { forward: false }),
        ("sort_keys_asc", SortKeys { descending: false }),
        ("sort_keys_desc", SortKeys { descending: true }),
        ("start_go_col_regex_input", StartGoColRegexInput),
        ("melt", Melt),
        ("start_melt_regex_input", StartMeltRegexInput),
        ("transpose", Transpose),
        ("corr", Corr),
        ("qq", Qq),
        ("freq_keys", FreqKeys),
        ("open_cell", OpenCell),
        ("dive_except", DiveExcept { selected: false }),
        ("dive_except_selected", DiveExcept { selected: true }),
        ("join_cols", JoinCols),
        ("addcol_rank_sheet", AddColRankSheet),
        ("addcol_source", AddColSource),
        ("addcol_aggregate", ExPrompt { cmd: "addcol-aggregate" }),
        ("addcol_shell", ExPrompt { cmd: "addcol-shell" }),
        ("addcol_aggr", ExPrompt { cmd: "addcol-aggr" }),
        ("join_sheets_all", ExPrompt { cmd: "join-all" }),
        ("join_sheets_cols", ExPrompt { cmd: "join-sheets-cols" }),
        ("type_customdate_selected", ExPrompt { cmd: "type-customdate-selected" }),
        ("type_floatsi_selected", TypeFloatSiSelected),
        ("reload_selected", ReloadSelected),
        ("save_selected", ExPrompt { cmd: "save-selected" }),
        ("cancel_rows", CancelRows { selected: true }),
        ("cancel_row", CancelRows { selected: false }),
        ("open_file", ExPrompt { cmd: "open" }),
        ("open_syspaste", ExPrompt { cmd: "open-syspaste" }),
        ("save_sheet", ExPrompt { cmd: "save" }),
        ("save_col", ExPrompt { cmd: "save-col" }),
        ("save_col_keys", ExPrompt { cmd: "save-col-keys" }),
        ("save_all", ExPrompt { cmd: "save-all" }),
        ("join_sheets_top2", ExPrompt { cmd: "join" }),
        ("splitwin_input", ExPrompt { cmd: "set disp_splitwin_pct" }),
        ("prev_value", ValueChange { forward: false }),
        ("operator_delete", Operator { op: 'd', count: None }),
        ("operator_yank", Operator { op: 'y', count: None }),
        ("operator_change", Operator { op: 'c', count: None }),
        ("register_prefix", RegisterPrefix),
        ("set_mark", SetMark),
        ("go_mark", GoMark),
        ("record_macro", RecordMacro),
        ("play_macro", PlayMacro),
        ("registers", Registers),
        ("search_cell", SearchCell { backward: false }),
        ("searchr_cell", SearchCell { backward: true }),
        ("plot_column", PlotColumn),
        ("line_column", LineColumn),
        ("bar_prompt", ExPrompt { cmd: "bar" }),
        ("map_prompt", ExPrompt { cmd: "map" }),
        ("zoom_all", ZoomAll),
        ("select_before", SelectBefore),
        ("select_to_next_selected", SelectToSelected { forward: true }),
        ("select_to_prev_selected", SelectToSelected { forward: false }),
        ("unselect_before", UnselectBefore),
        ("start_go_col_input", StartGoColInput),
        ("start_go_row_input", StartGoRowInput),
        ("start_addcol_bulk_input", StartNumberInput { ask: NumberAsk::AddColsBulk }),
        ("start_addcol_incr_step_input", StartNumberInput { ask: NumberAsk::AddColIncrStep }),
        ("start_setcol_incr_step_input", StartNumberInput { ask: NumberAsk::SetColIncrStep }),
        ("start_addcol_window_input", StartNumberInput { ask: NumberAsk::AddColWindow }),
        ("sort_asc_add", SortAdd { descending: false }),
        ("sort_desc_add", SortAdd { descending: true }),
        ("sort_asc_change", SortChange { descending: false }),
        ("sort_desc_change", SortChange { descending: true }),
        ("sort_keys_asc_add", SortKeysAdd { descending: false }),
        ("sort_keys_desc_add", SortKeysAdd { descending: true }),
        ("stoggle_rows", SelectRows { span: RowSpan::All, op: SelOp::Toggle }),
        ("stoggle_before", SelectRows { span: RowSpan::Before, op: SelOp::Toggle }),
        ("select_after", SelectRows { span: RowSpan::After, op: SelOp::Select }),
        ("unselect_after", SelectRows { span: RowSpan::After, op: SelOp::Unselect }),
        ("stoggle_after", SelectRows { span: RowSpan::After, op: SelOp::Toggle }),
        ("select_exact_cell", SelectExactCell),
        ("select_equal_row", SelectEqualRow { typed: false }),
        ("select_exact_row", SelectEqualRow { typed: true }),
        ("go_left_page", PageCols { right: false }),
        ("go_right_page", PageCols { right: true }),
        ("quit_sheet_free", QuitSheetFree),
        ("undo_last_quit", UndoLastQuit),
        ("open_cell_file", OpenCellFile),
        ("open_url", OpenUrl),
        ("highlight_clear", HighlightClear),
        ("resize_col_max", ResizeColMax),
        ("resize_cols_max", ResizeColsMax),
        ("resize_col_half", ResizeColHalf),
        ("resize_col_max_all", ResizeMaxAll { all: false }),
        ("resize_cols_max_all", ResizeMaxAll { all: true }),
        ("start_width_input", StartWidthInput { all: false }),
        ("start_widths_input", StartWidthInput { all: true }),
        ("toggle_multiline", ToggleMultiline),
        ("start_height_input", StartHeightInput),
        ("resize_height_max", RowHeightMax),
        ("scroll_cells_down", ScrollCells { down: true }),
        ("scroll_cells_up", ScrollCells { down: false }),
        ("scroll_cells_bottom", ScrollCellsEnd { bottom: true }),
        ("scroll_cells_top", ScrollCellsEnd { bottom: false }),
        ("scroll_cells_left", PanCells { right: false }),
        ("scroll_cells_right", PanCells { right: true }),
        ("scroll_cells_leftmost", PanCellsEnd { right: false }),
        ("scroll_cells_rightmost", PanCellsEnd { right: true }),
        ("scroll_up", ScrollView { down: -1, right: 0 }),
        ("scroll_down", ScrollView { down: 1, right: 0 }),
        ("scroll_left", ScrollView { down: 0, right: -1 }),
        ("scroll_right", ScrollView { down: 0, right: 1 }),
        ("scroll_leftmost", ScrollColEdge { right: false }),
        ("scroll_rightmost", ScrollColEdge { right: true }),
        ("show_version", ShowVersion),
        ("setcol_precision_input", SetcolPrecisionInput),
        ("plot_thinner", PlotResize { wider: -1, taller: 0 }),
        ("plot_wider", PlotResize { wider: 1, taller: 0 }),
        ("plot_taller", PlotResize { wider: 0, taller: 1 }),
        ("plot_shorter", PlotResize { wider: 0, taller: -1 }),
        ("go_left_small", OnPlot(PlotCmd::Nudge { right: -1, up: 0 })),
        ("go_right_small", OnPlot(PlotCmd::Nudge { right: 1, up: 0 })),
        ("go_down_small", OnPlot(PlotCmd::Nudge { right: 0, up: -1 })),
        ("go_up_small", OnPlot(PlotCmd::Nudge { right: 0, up: 1 })),
        ("select_cursor", PlotRows::Select(SelOp::Select).in_box()),
        ("stoggle_cursor", PlotRows::Select(SelOp::Toggle).in_box()),
        ("unselect_cursor", PlotRows::Select(SelOp::Unselect).in_box()),
        ("dive_cursor", PlotRows::Open.in_box()),
        ("delete_cursor", PlotRows::Delete.in_box()),
        ("select_visible", PlotRows::Select(SelOp::Select).in_view()),
        ("stoggle_visible", PlotRows::Select(SelOp::Toggle).in_view()),
        ("unselect_visible", PlotRows::Select(SelOp::Unselect).in_view()),
        ("dive_visible", PlotRows::Open.in_view()),
        ("delete_visible", PlotRows::Delete.in_view()),
        ("resize_x_input", PlotArg::RangeX.ask()),
        ("resize_y_input", PlotArg::RangeY.ask()),
        ("set_aspect", PlotArg::Aspect.ask()),
        ("draw_refline_x", PlotArg::DrawLines(PlotAxis::X).ask()),
        ("draw_refline_y", PlotArg::DrawLines(PlotAxis::Y).ask()),
        ("erase_refline_x", PlotArg::EraseLinesAt(PlotAxis::X).ask()),
        ("erase_refline_y", PlotArg::EraseLinesAt(PlotAxis::Y).ask()),
        ("erase_reflines_x", OnPlot(PlotCmd::EraseLines(PlotAxis::X))),
        ("erase_reflines_y", OnPlot(PlotCmd::EraseLines(PlotAxis::Y))),
        ("zoom_all_y", OnPlot(PlotCmd::FitY)),
        ("toggle_1", OnPlot(PlotCmd::Toggle(1))),
        ("toggle_2", OnPlot(PlotCmd::Toggle(2))),
        ("toggle_3", OnPlot(PlotCmd::Toggle(3))),
        ("toggle_4", OnPlot(PlotCmd::Toggle(4))),
        ("toggle_5", OnPlot(PlotCmd::Toggle(5))),
        ("toggle_6", OnPlot(PlotCmd::Toggle(6))),
        ("toggle_7", OnPlot(PlotCmd::Toggle(7))),
        ("toggle_8", OnPlot(PlotCmd::Toggle(8))),
        ("toggle_9", OnPlot(PlotCmd::Toggle(9))),
        ("visibility", OnPlot(PlotCmd::Labels)),
        ("resize_cursor_halfwide", OnPlot(PlotCmd::ScaleBox { wide: -1, tall: 0 })),
        ("resize_cursor_doublewide", OnPlot(PlotCmd::ScaleBox { wide: 1, tall: 0 })),
        ("resize_cursor_halfheight", OnPlot(PlotCmd::ScaleBox { wide: 0, tall: -1 })),
        ("resize_cursor_doubleheight", OnPlot(PlotCmd::ScaleBox { wide: 0, tall: 1 })),
        ("zoom_cursor", ZoomCursor),
        ("bar", Bars),
        ("plot_numerics", PlotNumerics),
        ("split", SplitPane { vertical: false }),
        ("vsplit", SplitPane { vertical: true }),
        ("close_pane", ClosePane),
        ("focus_pane", FocusPane),
        ("swap_panes", SwapPanes),
        ("start_note_input", StartNoteInput),
        ("start_addcol_input", StartAddColInput),
        ("addcol_incr", AddColIncr),
        ("addcol_incr_key", AddColIncrKey),
        ("setcol_incr", SetColIncr),
        ("setcol_fill", SetColFill),
        ("start_capture_input", StartCaptureInput),
        ("precision_more", PrecisionMore),
        ("precision_less", PrecisionLess),
        ("footer", ToggleFooter),
        ("graph_grid", ToggleGraphGrid),
        ("macro_sheet", MacroSheet),
        ("commit_sheet", CommitSheet),
        ("options_global", OptionsSheet),
        ("theme_input", ThemeInput),
        ("theme_default", ThemeDefault),
        ("validations", Validations),
        ("handlers", Handlers),
        ("slide_left", SlideCol { by: -1 }),
        ("slide_right", SlideCol { by: 1 }),
        ("slide_leftmost", SlideCol { by: i64::MIN }),
        ("slide_rightmost", SlideCol { by: i64::MAX }),
        ("start_slide_left_input", StartSlideInput { left: true }),
        ("start_slide_right_input", StartSlideInput { left: false }),
        ("notes", Notes),
        ("link", Link { on: true }),
        ("unlink", Link { on: false }),
        ("start_subst_input", StartSubstInput { mode: SubstMode::NewColumn }),
        ("start_subst_selected_input", StartSubstInput { mode: SubstMode::Selected }),
        ("start_subst_all_input", StartSubstInput { mode: SubstMode::SelectedAll }),
        ]
    };

    /// VisiData's longnames for actions with another name in
    /// [`Action::NAMED`], so `:` runs a command by the name VisiData gives it.
    /// `to_ex` never writes one.
    #[rustfmt::skip]
    pub const LONGNAMES: &'static [(&'static str, Action)] = {
        use Action::*;
        use super::SubstMode;
        &[
            ("add_rows", StartAddRowsInput),
            ("addcol_capture", StartCaptureInput),
            ("addcol_expr", StartDeriveInput),
            ("addcol_new", StartAddColInput),
            ("addcol_regex_subst", StartSubstInput { mode: SubstMode::NewColumn }),
            ("addcol_subst", StartSubstInput { mode: SubstMode::NewColumn }),
            ("aggregate_col", StartAggregateInput { memo: false, selected: false }),
            ("aggregate_cols", StartAggregateInput { memo: false, selected: true }),
            ("cancel_all", CancelAllJobs),
            ("cancel_sheet", CancelJobs),
            ("capture_col", StartCaptureInput),
            ("columns_all", OpenColumnsAll),
            ("columns_selected", OpenColumnsAll),
            ("columns_sheet", OpenColumns),
            ("contract_col_depth", StartContractDepthInput { all: false }),
            ("contract_cols_depth", StartContractDepthInput { all: true }),
            ("describe_selected", DescribeAll),
            ("describe_sheet", Describe),
            ("dive_cell", OpenCell),
            ("dive_selected", SubmitSelected),
            ("dive_selected_cells", DiveExcept { selected: true }),
            ("dup_rows", DupSheet),
            ("dup_rows_deep", DupSheet),
            ("dup_selected_deep", DupSelected),
            ("edit_cell", StartEditInput),
            ("exec_longname", StartExInput),
            ("expand_col_depth", StartExpandDepthInput { all: false }),
            ("expand_cols_depth", StartExpandDepthInput { all: true }),
            ("freeze_sheet", DupSheet),
            ("freq_col", OpenFreqTable),
            ("go_bottom", GotoBottom),
            ("go_col_number", StartGoColInput),
            ("go_col_regex", StartGoColRegexInput),
            ("go_down", CursorDown { count: None }),
            ("go_left", CursorLeft { count: None }),
            ("go_leftmost", GotoLeftmost),
            ("go_next_null", NullChange { forward: true }),
            ("go_next_selected", GotoSelected { forward: true }),
            ("go_next_value", ValueChange { forward: true }),
            ("go_pagedown", PageDown),
            ("go_pagedown_half", HalfPage { down: true }),
            ("go_pageup", PageUp),
            ("go_pageup_half", HalfPage { down: false }),
            ("go_prev_null", NullChange { forward: false }),
            ("go_prev_selected", GotoSelected { forward: false }),
            ("go_prev_value", ValueChange { forward: false }),
            ("go_right", CursorRight { count: None }),
            ("go_rightmost", GotoRightmost),
            ("go_screen_bottom", ScreenRow { at: 2 }),
            ("go_screen_middle", ScreenRow { at: 1 }),
            ("go_screen_top", ScreenRow { at: 0 }),
            ("go_top", GotoTop),
            ("go_up", CursorUp { count: None }),
            ("help_commands_all", HelpCommands),
            ("hide_uniform_cols", HideUniform),
            ("join_selected", ExPrompt { cmd: "join-all" }),
            ("memo_aggregate", StartAggregateInput { memo: true, selected: false }),
            ("open_row", SubmitRow),
            ("open_row_file", SubmitRow),
            ("open_row_filetype", OpenCell),
            ("open_rows", SubmitSelected),
            ("open_source", OpenDirParent),
            ("plot_source_selected", PlotNumerics),
            ("quit_all", Quit),
            ("quit_sheet", PopSheet),
            ("redo_last", Redo),
            ("reload_sheet", Refresh),
            ("rename_col", StartRenameColInput),
            ("resize_col_input", StartWidthInput { all: false }),
            ("resize_cols_input", StartWidthInput { all: true }),
            ("resize_height_input", StartHeightInput),
            ("search_col", StartSearchInput { all_columns: false, backward: false }),
            ("search_cols", StartSearchInput { all_columns: true, backward: false }),
            ("search_expr", StartSearchExprInput { backward: false }),
            ("search_keys", StartSearchKeysInput),
            ("searchr_col", StartSearchInput { all_columns: false, backward: true }),
            ("searchr_cols", StartSearchInput { all_columns: true, backward: true }),
            ("searchr_expr", StartSearchExprInput { backward: true }),
            ("searchr_next", SearchPrev),
            ("select_col_regex", StartSelectInput { unselect: false, all: false }),
            ("select_cols_regex", StartSelectInput { unselect: false, all: true }),
            ("select_expr", StartSelectExprInput { unselect: false }),
            ("select_rows", SelectAll),
            ("setcol_clipboard", PasteCells),
            ("setcol_expr", StartSetExprInput),
            ("setcol_input", StartSetColInput),
            ("setcol_precision_less", PrecisionLess),
            ("setcol_precision_more", PrecisionMore),
            ("setcol_regex_subst", StartSubstInput { mode: SubstMode::Selected }),
            ("setcol_regex_subst_all", StartSubstInput { mode: SubstMode::SelectedAll }),
            ("setcol_subst", StartSubstInput { mode: SubstMode::Selected }),
            ("setcol_subst_all", StartSubstInput { mode: SubstMode::SelectedAll }),
            ("sheets_all", OpenSheetsAll),
            ("sheets_stack", OpenSheetSwitcher),
            ("sidebar_cycle", CycleSidebar),
            ("sidebar_toggle", ToggleSidebar),
            ("slide_left_n", StartSlideInput { left: true }),
            ("slide_right_n", StartSlideInput { left: false }),
            ("splitwin_close", ClosePane),
            ("splitwin_half", SplitPane { vertical: false }),
            ("splitwin_swap", FocusPane),
            ("splitwin_swap_pane", SwapPanes),
            ("stoggle_row", ToggleSelectRow),
            ("sysopen_help", HelpCommands),
            ("sysopen_row", SysEditCell),
            ("sysopen_rows", SysEditSelected),
            ("type_currency", TypeCastCurrency),
            ("type_customdate", StartCustomDateInput),
            ("type_date", TypeCastDate),
            ("type_datetime", TypeCastDateAs { time: true }),
            ("type_float", TypeCastFloat),
            ("type_floatsi", TypeCastFloatSi),
            ("type_int", TypeCastInt),
            ("type_len", TypeCastLen),
            ("type_string", TypeCastString),
            ("undo_last", Undo),
            ("unselect_col_regex", StartSelectInput { unselect: true, all: false }),
            ("unselect_cols_regex", StartSelectInput { unselect: true, all: true }),
            ("unselect_expr", StartSelectExprInput { unselect: true }),
            ("unselect_rows", UnselectAll),
        ]
    };

    /// Look up `name` in [`Action::NAMED`], then in [`Action::LONGNAMES`];
    /// `-` and `_` are interchangeable.
    pub fn from_name(name: &str) -> Option<Action> {
        let name = name.replace('-', "_");
        let named = Self::NAMED.iter().chain(Self::LONGNAMES);
        named.into_iter().find(|(n, _)| *n == name).map(|(_, a)| a.clone())
    }

    /// A cursor move takes a count (`3j`); others ignore it.
    pub fn with_count(self, count: Option<usize>) -> Action {
        match self {
            Action::CursorDown { .. } => Action::CursorDown { count },
            Action::CursorUp { .. } => Action::CursorUp { count },
            Action::CursorLeft { .. } => Action::CursorLeft { count },
            Action::CursorRight { .. } => Action::CursorRight { count },
            Action::Operator { op, .. } => Action::Operator { op, count },
            Action::SlideCol { by: b @ (-1 | 1) } => Action::SlideCol {
                by: b.saturating_mul(count.map_or(1, |n| i64::try_from(n).unwrap_or(i64::MAX))),
            },
            other => other,
        }
    }

    /// The ex command that runs this action (S-19 macros): its name when it
    /// takes no arguments, else `:` syntax without the colon. `None`: no ex
    /// form (a Lua function, a macro, an argument the ex syntax can't spell).
    /// The line never holds a newline: macros and sessions store a line each.
    pub fn to_ex(&self) -> Option<String> {
        // `:quit` is vim's and closes one sheet (`PopSheet`)
        if *self == Action::Quit {
            return Some("qa".into());
        }
        if let Some((n, _)) = Self::NAMED.iter().find(|(_, a)| a == self) {
            return Some(n.to_string());
        }
        self.payload_ex().filter(|l| !l.contains(['\n', '\r']))
    }

    /// The command's name in a message: as typed after `:` when it has an ex
    /// form (`select-all`), else after its variant. A command that opens a
    /// prompt goes by what the prompt sets (`StartWidthInput`: `width`).
    pub fn command_name(&self) -> String {
        let name = match self.to_ex() {
            Some(ex) => ex.split(' ').next().unwrap_or_default().replace('_', "-"),
            None => {
                let mut out = String::new();
                for c in format!("{self:?}").chars().take_while(|c| c.is_alphanumeric()) {
                    if c.is_uppercase() && !out.is_empty() {
                        out.push('-');
                    }
                    out.extend(c.to_lowercase());
                }
                out
            }
        };
        let prompt = name.strip_prefix("start-").and_then(|n| n.strip_suffix("-input"));
        prompt.map_or(name.clone(), str::to_string)
    }

    /// `to_ex` for an action with arguments.
    fn payload_ex(&self) -> Option<String> {
        use Action::*;
        let q = quote_arg;
        // Rest-of-line text goes in unquoted and the parser trims it, so only
        // non-empty text without spaces at its ends reads back the same.
        let raw = |s: &str| !s.is_empty() && s.trim() == s;
        // `,` separates list items, and the parser trims them: an item with a
        // comma, blanks at an end or no text has no ex form.
        let list = |v: &[String]| {
            v.iter()
                .all(|s| !s.contains(',') && s.trim() == s && !s.is_empty())
                .then(|| v.join(","))
        };
        // S-85: one argument of the chart and reshape grammar; the parser
        // refuses an empty one
        let arg = |s: &str| (!s.trim().is_empty()).then(|| q(s));
        // a positional one is also quoted when it would read back as named
        let pos = |s: &str| match crate::exline::arg_name(s).is_some() {
            true => Some(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))),
            false => arg(s),
        };
        // a list: no repeated item either
        let cols = |v: &[String]| {
            let unique = v.iter().enumerate().all(|(i, c)| !v[..i].contains(c));
            list(v).filter(|_| unique)
        };
        // optional `name=value` arguments, each left out when `None`
        let named = |args: &[(&str, Option<String>)]| -> Option<String> {
            let mut out = String::new();
            for (n, v) in args {
                if let Some(v) = v {
                    out += &format!(" {n}={}", arg(v)?);
                }
            }
            Some(out)
        };
        let top = |t: u32| (t != crate::sheet::TOP_GROUPS).then(|| t.to_string());
        let by = |b: &[String]| if b.is_empty() { Some(None) } else { cols(b).map(Some) };
        Some(match self {
            CursorDown { count: Some(n) } => format!("cursor_down {n}"),
            CursorUp { count: Some(n) } => format!("cursor_up {n}"),
            CursorLeft { count: Some(n) } => format!("cursor_left {n}"),
            CursorRight { count: Some(n) } => format!("cursor_right {n}"),
            RenameCol { new_name } => format!("rename {}", q(new_name)),
            GoRow { n } => format!("go-row-number {n}"),
            AddColsBulk { n } => format!("addcol-bulk {n}"),
            SelectRandom { n } => format!("select-random {n}"),
            SelectAround { n } => format!("select-around-n {n}"),
            RandomRows { n } => format!("random-rows {n}"),
            AddColIncrStep { step } => format!("addcol-incr-step {step}"),
            AddColWindow { before, after } => format!("addcol-window {before} {after}"),
            SetColIncrStep { step } => format!("setcol-incr-step {step}"),
            TypeCastDateAs { time: true } => "type datetime".into(),
            TypeCastDateAs { time: false } => "type date-only".into(),
            TypeCastCustomDate { fmt } if raw(fmt) => format!("type customdate {fmt}"),
            TypeCustomDateSelected { fmt } if raw(fmt) => {
                format!("type-customdate-selected {fmt}")
            }
            SetFilter { column, regex } if !column.is_empty() && raw(regex) => {
                format!("filter {} {regex}", q(column))
            }
            SetSort { column, descending } if !column.is_empty() => {
                let sign = if *descending { "-" } else { "+" };
                format!("sort {}", q(&format!("{sign}{column}")))
            }
            Pivot { index, on, values, agg } => {
                let agg = (agg != "sum").then(|| agg.clone());
                let (index, on, values) = (pos(&cols(index)?)?, pos(on)?, pos(values)?);
                format!("pivot {index} {on} {values}{}", named(&[("agg", agg)])?)
            }
            Unpivot { on, index } => {
                let index = if index.is_empty() { None } else { Some(cols(index)?) };
                format!("melt {}{}", pos(&cols(on)?)?, named(&[("index", index)])?)
            }
            MeltRegex { regex } if raw(regex) => format!("melt-regex {regex}"),
            Diff { path, keys } if keys.is_empty() => format!("diff {}", q(path)),
            Diff { path, keys } => format!("diff {} {}", q(path), q(&list(keys)?)),
            Tail { path, follow } => {
                format!("tail {}{}", q(path), if *follow { " --follow" } else { "" })
            }
            ShowSidebar { page } => format!("sidebar {}", page.name()),
            SelectExpr { expr, unselect } if raw(expr) => {
                format!("{} {expr}", if *unselect { "unselect" } else { "select" })
            }
            TimeWalk { n } if *n > 0 => format!("earlier {n}"),
            TimeWalk { n } if *n < 0 => format!("later {}", -n),
            Save { path } => format!("save {}", q(path)),
            SaveCols { path, keys: false } => format!("save-col {}", q(path)),
            SaveCols { path, keys: true } => format!("save-col-keys {}", q(path)),
            SaveAll { path } => format!("save-all {}", q(path)),
            AddColAggr { agg, column } => {
                let column = column.iter().map(|c| format!(" {}", q(c))).collect::<String>();
                format!("addcol-aggr {}{column}", q(agg))
            }
            OnPlot(PlotCmd::Set { what, text }) if raw(text) => format!("{} {text}", what.name()),
            MemoCell { name } if raw(name) => format!("memo-cell {name}"),
            SysEditRows { format } => format!("sysedit-selected {format}"),
            CopyFiles { selected: false, dir } => format!("copy-row {}", q(dir)),
            CopyFiles { selected: true, dir } => format!("copy-selected {}", q(dir)),
            SaveSelected { path } if !path.is_empty() => format!("save-selected {}", q(path)),
            Export { path } => format!("export {}", q(path)),
            Join { source, keys, how } if keys.is_empty() => format!("join {} {how}", q(source)),
            Join { source, keys, how } => format!("join {} {} {how}", q(source), q(&list(keys)?)),
            JoinAll { how } => format!("join-all {how}"),
            JoinSheetsCols { how } => format!("join-sheets-cols {how}"),
            AddColAggregate { aggs, params: p } if !aggs.is_empty() => {
                let aggs: Option<Vec<String>> = aggs.iter().map(|a| pos(a)).collect();
                let lst = |v: &Option<Vec<String>>| match v {
                    Some(v) => cols(v).map(Some),
                    None => Some(None),
                };
                // `+` only where the name starts with a sign, as `:sort` reads it
                let order: Option<Vec<String>> = p.order.as_ref().map(|o| {
                    (o.iter())
                        .map(|(c, d)| match (d, c.starts_with(['-', '+'])) {
                            (true, _) => format!("-{c}"),
                            (false, true) => format!("+{c}"),
                            (false, false) => c.clone(),
                        })
                        .collect()
                });
                let casts: Option<Vec<String>> = (p.casts.as_ref())
                    .map(|cs| cs.iter().map(|(c, t)| format!("{c}:{t}")).collect());
                let args = named(&[
                    ("col", p.col.clone()),
                    ("by", lst(&p.by)?),
                    ("order", lst(&order)?),
                    ("name", p.name.clone()),
                    ("cast", lst(&casts)?),
                ])?;
                format!("addcol-aggregate {}{args}", aggs?.join(" "))
            }
            Derive { name, expr } if !name.is_empty() && !name.contains('=') && raw(expr) => {
                format!("derive {} = {expr}", q(name))
            }
            Lookup { source, key, their_key, cols }
                if [key, their_key].iter().all(|k| raw(k) && !k.contains('='))
                    && cols
                        .iter()
                        .all(|(c, n)| [c, n].iter().all(|s| raw(s) && !s.contains('='))) =>
            {
                let key = match key == their_key {
                    true => key.clone(),
                    false => format!("{key}={their_key}"),
                };
                let cols: Vec<String> = cols
                    .iter()
                    .map(|(c, n)| if c == n { c.clone() } else { format!("{n}={c}") })
                    .collect();
                format!("lookup {} {} {}", q(source), q(&key), q(&list(&cols)?))
            }
            Sql { query } if raw(query) => format!("sql {query}"),
            ExecSql { sql } if raw(sql) => format!("exec-sql {sql}"),
            // `delay=0` keeps a command that itself starts with `delay=`
            AddColShell { command, delay_ms: 0 } if raw(command) => {
                let zero = if command.starts_with("delay=") { "delay=0 " } else { "" };
                format!("addcol-shell {zero}{command}")
            }
            AddColShell { command, delay_ms } if raw(command) => {
                format!("addcol-shell delay={} {command}", *delay_ms as f64 / 1000.0)
            }
            SetExpr { expr } if raw(expr) => format!("setexpr {expr}"),
            SetCellExpr { expr } if raw(expr) => format!("setcell-expr {expr}"),
            SetFilterExpr { expr: Some(e) } if raw(e) => format!("filter-expr {e}"),
            SetFilterExpr { expr: None } => "filter-expr".into(),
            Color { column, pred, style } if raw(pred) && column.as_deref() != Some("*") => {
                format!("color {} {pred} {style}", column.as_deref().map_or("*".into(), q))
            }
            Scale { column, colors: None } => format!("scale {}", q(column)),
            Scale { column, colors: Some((lo, hi)) } => format!("scale {} {lo} {hi}", q(column)),
            DataBar { column } => format!("databar {}", q(column)),
            NoColor { column: None } => "nocolor".into(),
            ColorFromCol { row: false, from } => format!("color-cell-from-col {}", q(from)),
            ColorFromCol { row: true, from } => format!("color-row-from-col {}", q(from)),
            Trust { arg: None } => "trust".into(),
            Trust { arg: Some(a) } => format!("trust {a}"),
            Validate { column, pred: None } => format!("validate {}", q(column)),
            Validate { column, pred: Some(p) } if raw(p) => format!("validate {} {p}", q(column)),
            NoColor { column: Some(c) } => format!("nocolor {}", q(c)),
            SetCol { value } => format!("setcol {}", q(value)),
            SetColFake { kind } => format!("setcol-fake {kind}"),
            FakeMask { kind } => format!("fake-mask {kind}"),
            EditCell { value } => format!("edit {}", q(value)),
            ExCommand(s) => s.clone(),
            Open { path, format: None } => format!("open {}", q(path)),
            OpenSysPaste { format } => format!("open-syspaste {}", q(format)),
            Open { path, format: Some(f) } => format!("open {} {}", q(path), q(f)),
            SetCursor { row, column: None } => format!("cursor {row}"),
            SetCursor { row, column: Some(c) } => format!("cursor {row} {}", q(c)),
            Source { path } => format!("source {}", q(path)),
            SelectIds { ids } => format!(
                "select-ids {}",
                ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
            ),
            SaveCommandLog { path } => format!("save-cmdlog {}", q(path)),
            MkSession { path: None } => "mksession".into(),
            MkSession { path: Some(p) } => format!("mksession {}", q(p)),
            AggregateCol { names } if raw(names) => format!("aggregate {names}"),
            HideNamed { column } => format!("hide {}", q(column)),
            Patch { column: None, path } => format!("patch rows {}", q(path)),
            Patch { column: Some(c), path } => format!("patch cells {} {}", q(c), q(path)),
            ExpandCol { depth } => format!("expand {depth}"),
            ContractCol { depth } => format!("contract {depth}"),
            Bin { edges } => edges.iter().fold("bin".to_string(), |s, e| s + " " + e),
            Hits { needle } if raw(needle) => format!("hits {needle}"),
            Plot { x, ys, by: b, top: t } | Line { x, ys, by: b, top: t } => {
                let cmd = if matches!(self, Plot { .. }) { "plot" } else { "line" };
                let rest = named(&[("by", by(b)?), ("top", top(*t))])?;
                format!("{cmd} {} {}{rest}", pos(x)?, pos(&cols(ys)?)?)
            }
            Map { lon, lat, by: b } => {
                format!("map {} {}{}", pos(lon)?, pos(lat)?, named(&[("by", by(b)?)])?)
            }
            BarColumns { label, values, agg, by: b, top: t } => {
                let rest = named(&[("agg", agg.clone()), ("by", by(b)?), ("top", top(*t))])?;
                format!("bar {} {}{rest}", pos(label)?, pos(&cols(values)?)?)
            }
            SetNote { text } if text.is_empty() => "note".into(),
            SetNote { text } if raw(text) => format!("note {text}"),
            AddCol { name } => format!("addcol {}", q(name)),
            Capture { pattern } if raw(pattern) => format!("capture {pattern}"),
            AddColSplit { pattern } if raw(pattern) => format!("addcol-split {pattern}"),
            JumpSheetNamed { name } if !name.is_empty() => format!("jump-sheet {}", q(name)),
            RenameSheet { name } if !name.trim().is_empty() => format!("rename-sheet {}", q(name)),
            SetWidth { width, all: false } => format!("width {width}"),
            SetWidth { width, all: true } => format!("widths {width}"),
            SetRowHeight { height } => format!("height {height}"),
            SetPrecision { digits: Some(d) } => format!("precision {d}"),
            SetPrecision { digits: None } => "precision".into(),
            SetFmtstr { fmt } if fmt.is_empty() => "fmtstr".into(),
            SetFmtstr { fmt } if raw(fmt) => format!("fmtstr {fmt}"),
            SetFormatEnum { map } if map.is_empty() => "setcol-format-enum".into(),
            SetFormatEnum { map } if raw(map) => format!("setcol-format-enum {map}"),
            SetOption { name, value: Some(v) } if v.is_empty() => format!("set {name} \"\""),
            SetOption { name, value: Some(v) } if raw(v) && v != "\"\"" => {
                format!("set {name} {v}")
            }
            SetOption { name, value: None } => format!("set {name}"),
            SlideCol { by } if *by < 0 => format!("slide_left {}", by.unsigned_abs()),
            SlideCol { by } => format!("slide_right {by}"),
            Order { columns } => columns.iter().fold("order".to_string(), |s, c| s + " " + &q(c)),
            Substitute { pattern, replacement, all }
                if !pattern.is_empty()
                    && pattern.chars().rev().take_while(|c| *c == '\\').count() % 2 == 0 =>
            {
                // a trailing lone `\` would escape the delimiter after it
                let d = ['/', '|', '#', ',', ';', '!', '@', '%', '~']
                    .into_iter()
                    .find(|d| !pattern.contains(*d) && !replacement.contains(*d))?;
                // `\` in the replacement is literal: doubled, as vim spells it
                let r = replacement.replace('\\', "\\\\");
                format!("s{d}{pattern}{d}{r}{d}{}", if *all { "g" } else { "" })
            }
            _ => return None,
        })
    }
}

/// One ex argument: bare when it splits back to itself, else double-quoted.
pub(crate) fn quote_arg(s: &str) -> String {
    let bare =
        !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'));
    if bare {
        return s.to_string();
    }
    let mut out = String::from('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}
