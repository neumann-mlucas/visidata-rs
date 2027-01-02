//! Files on disk: the default `init.lua`, the vim profile, `macros.lua`,
//! `options.lua`, project `.vdrs.lua` and `:trust`.

use super::*;

/// One binding of the vim profile (S-26 D): `on` is space-separated key
/// names, `action` `None` unbinds the key, `note` is guide markup (S-80).
#[derive(Debug)]
pub struct VimKey {
    pub on: &'static str,
    pub action: Option<&'static str>,
    pub note: &'static str,
}

/// The keys where vim and VisiData disagree. The guide's vim table and
/// [`vim_profile`] are generated from it.
#[rustfmt::skip]
pub const VIM_KEYS: &[VimKey] = &[
    VimKey { on: ".", action: Some("repeat_last"), note: "" },
    VimKey { on: "$", action: Some("goto_rightmost"), note: "" },
    VimKey { on: "D", action: Some("start_diff_input"), note: "`:cmdlog-sheet` opens the command log" },
    VimKey { on: "<C-d>", action: Some("half_page_down"), note: "" },
    VimKey { on: "<C-u>", action: Some("half_page_up"), note: "" },
    VimKey { on: "<C-r>", action: Some("redo"), note: "" },
    VimKey { on: "<C-o>", action: Some("jump_back"), note: "" },
    VimKey { on: "<C-i>", action: Some("jump_forward"), note: "apart from [Tab] where the terminal tells them apart" },
    VimKey { on: "g v", action: Some("reselect"), note: "" },
    VimKey { on: "x", action: Some("cut_cell"), note: "" },
    VimKey { on: "H", action: Some("screen_top"), note: "" },
    VimKey { on: "M", action: Some("screen_middle"), note: "`:melt` melts here" },
    VimKey { on: "L", action: Some("screen_bottom"), note: "" },
    VimKey { on: "z t", action: Some("scroll_top"), note: "" },
    VimKey { on: "z b", action: Some("scroll_bottom"), note: "" },
    VimKey { on: "w", action: Some("next_cell"), note: "" },
    VimKey { on: "b", action: Some("prev_cell"), note: "[Ctrl-g] cycles the sidebar" },
    VimKey { on: "e", action: Some("last_cell"), note: "[i] edits" },
    VimKey { on: "i", action: Some("start_edit_input"), note: "" },
    VimKey { on: "}", action: Some("next_value"), note: "" },
    VimKey { on: "{", action: Some("prev_value"), note: "" },
    VimKey { on: "*", action: Some("search_cell"), note: "" },
    VimKey { on: "#", action: Some("searchr_cell"), note: "[z][#] casts to integer" },
    VimKey { on: "z #", action: Some("type_cast_int"), note: "" },
    VimKey { on: "<C-w> s", action: Some("split"), note: "" },
    VimKey { on: "<C-w> v", action: Some("vsplit"), note: "" },
    VimKey { on: "<C-w> w", action: Some("focus_pane"), note: "" },
    VimKey { on: "<C-w> o", action: Some("close_pane"), note: "" },
    VimKey { on: "<C-w> q", action: Some("close_pane"), note: "" },
    VimKey { on: "Z Z", action: Some("pop_sheet"), note: "" },
    VimKey { on: "d", action: Some("operator_delete"), note: "[d][d] deletes the row; [d] and a motion cut its rows" },
    VimKey { on: "y", action: Some("operator_yank"), note: "[y][y] copies the row" },
    VimKey { on: "c", action: Some("operator_change"), note: "sets the column on the rows it acts on, after a prompt" },
    VimKey { on: "\"", action: Some("register_prefix"), note: "[\"][a][y] copies into register a, [\"][a][p] pastes from it, [\"][+] is the system clipboard; `:dupsel` opens the selected rows as a sheet" },
    VimKey { on: "m", action: Some("set_mark"), note: "[m][a] marks the cell as a; [Q] records macros" },
    VimKey { on: "'", action: Some("go_mark"), note: "['][a] goes to mark a, on its sheet; `:freeze-col` makes a frozen copy" },
    VimKey { on: "q", action: Some("pop_sheet"), note: "back, as the default keys; [Q] records macros" },
    VimKey { on: "Q", action: Some("record_macro"), note: "[Q][a] records into register a, [Q] stops; [Z][Z] or `:q` closes the sheet" },
    VimKey { on: "@", action: Some("play_macro"), note: "[@][a] plays register a, [@][@] the last one; [z][@] casts to date" },
    VimKey { on: "z @", action: Some("type_cast_date"), note: "" },
    VimKey { on: "z s", action: Some("freeze_column"), note: "" },
    VimKey { on: "z c", action: Some("unfreeze_all"), note: "" },
    VimKey { on: "z o", action: Some("clear_sort"), note: "" },
    VimKey { on: "[", action: Some("sort_asc_add"), note: "adds to the sort; `:sort-asc` replaces it" },
    VimKey { on: "]", action: Some("sort_desc_add"), note: "adds to the sort; `:sort-desc` replaces it" },
    VimKey { on: "<C-v>", action: Some("visual_block"), note: "" },
];

/// `vd.option("keymap", "vim")`: [`VIM_KEYS`] as `vd.bind` patches over the
/// defaults, plus normal mode in prompts. Copy it into init.lua to change it.
pub fn vim_profile() -> String {
    let lua_keys = |on: &str| {
        let keys: Vec<String> = on.split(' ').map(lua_str).collect();
        if keys.len() == 1 { keys[0].clone() } else { format!("{{{}}}", keys.join(", ")) }
    };
    let mut out = String::from(
        "-- vdrs vim profile\n\
         local function b(keys, action) vd.bind(\"sheet\", keys, action, \"vim: \" .. action) end\n",
    );
    for k in VIM_KEYS {
        out += &match k.action {
            Some(a) => format!("b({}, \"{a}\")\n", lua_keys(k.on)),
            None => format!("vd.unbind(\"sheet\", {})\n", lua_keys(k.on)),
        };
    }
    out + "vd.bind(\"input\", \"<Esc>\", \"input_normal\", \"vim: normal mode\")  -- Esc again cancels\n"
}

/// One leaf of the leader tree (S-64): `on` is the keys after `<Space>`,
/// space-separated; `action` a [`crate::action::Action::NAMED`] name.
#[derive(Debug)]
pub struct LeaderKey {
    pub on: &'static str,
    pub action: &'static str,
}

/// The groups of the leader tree: keys after `<Space>`, then the name the
/// which-key popup shows.
pub const LEADER_GROUPS: &[(&str, &str)] = &[
    ("f", "file"),
    ("r", "rows"),
    ("e", "cells"),
    ("c", "columns"),
    ("c t", "types"),
    ("s", "sheets"),
    ("v", "view"),
    ("p", "plot"),
    ("h", "help"),
];

/// The leader tree (S-64): each leaf is `<Space>`, then `on`. Groups are
/// [`LEADER_GROUPS`]; a lowercase leaf acts on the cursor, an uppercase one
/// is its `g` form or its pair (G2). The letters are chosen by hand.
#[rustfmt::skip]
pub const LEADER_KEYS: &[LeaderKey] = &[
    LeaderKey { on: "<Space>", action: "start_ex_input" },
    LeaderKey { on: "f o", action: "open_file" },
    LeaderKey { on: "f s", action: "save_sheet" },
    LeaderKey { on: "f S", action: "save_all" },
    LeaderKey { on: "f j", action: "join_sheets_top2" },
    LeaderKey { on: "f J", action: "join_sheets_all" },
    LeaderKey { on: "f d", action: "start_diff_input" },
    LeaderKey { on: "f n", action: "open_new" },
    LeaderKey { on: "f p", action: "open_syspaste" },
    LeaderKey { on: "f r", action: "refresh" },
    LeaderKey { on: "f c", action: "commit_sheet" },
    LeaderKey { on: "f q", action: "pop_sheet" },
    LeaderKey { on: "f Q", action: "quit" },
    LeaderKey { on: "r s", action: "select_row" },
    LeaderKey { on: "r S", action: "select_all" },
    LeaderKey { on: "r u", action: "unselect_row" },
    LeaderKey { on: "r U", action: "unselect_all" },
    LeaderKey { on: "r t", action: "toggle_select_row" },
    LeaderKey { on: "r T", action: "stoggle_rows" },
    LeaderKey { on: "r =", action: "select_equal_cell" },
    LeaderKey { on: "r m", action: "start_select_input" },
    LeaderKey { on: "r M", action: "start_select_cols_input" },
    LeaderKey { on: "r n", action: "start_unselect_input" },
    LeaderKey { on: "r N", action: "start_unselect_cols_input" },
    LeaderKey { on: "r e", action: "start_select_expr_input" },
    LeaderKey { on: "r E", action: "start_unselect_expr_input" },
    LeaderKey { on: "r f", action: "start_filter_input" },
    LeaderKey { on: "r F", action: "clear_filter" },
    LeaderKey { on: "r a", action: "add_row" },
    LeaderKey { on: "r A", action: "start_add_rows_input" },
    LeaderKey { on: "r d", action: "delete_row" },
    LeaderKey { on: "r D", action: "delete_selected" },
    LeaderKey { on: "r x", action: "cut_row" },
    LeaderKey { on: "r X", action: "cut_selected" },
    LeaderKey { on: "r y", action: "copy_row" },
    LeaderKey { on: "r Y", action: "copy_selected" },
    LeaderKey { on: "r p", action: "paste_after" },
    LeaderKey { on: "r P", action: "paste_before" },
    LeaderKey { on: "r o", action: "dup_selected" },
    LeaderKey { on: "e e", action: "start_edit_input" },
    LeaderKey { on: "e E", action: "start_setcol_input" },
    LeaderKey { on: "e =", action: "start_setexpr_input" },
    LeaderKey { on: "e d", action: "delete_cell" },
    LeaderKey { on: "e D", action: "delete_cells" },
    LeaderKey { on: "e x", action: "cut_cell" },
    LeaderKey { on: "e X", action: "cut_cells" },
    LeaderKey { on: "e y", action: "copy_cell" },
    LeaderKey { on: "e Y", action: "copy_cells" },
    LeaderKey { on: "e p", action: "paste_cell" },
    LeaderKey { on: "e P", action: "paste_cells" },
    LeaderKey { on: "e n", action: "start_note_input" },
    LeaderKey { on: "e o", action: "open_cell" },
    LeaderKey { on: "e O", action: "open_cell_file" },
    LeaderKey { on: "c r", action: "start_rename_col_input" },
    LeaderKey { on: "c R", action: "rename_cols_row" },
    LeaderKey { on: "c k", action: "key_col" },
    LeaderKey { on: "c K", action: "unkey_all" },
    LeaderKey { on: "c h", action: "hide_col" },
    LeaderKey { on: "c H", action: "hide_uniform" },
    LeaderKey { on: "c v", action: "unhide_all" },
    LeaderKey { on: "c n", action: "start_derive_input" },
    LeaderKey { on: "c x", action: "start_subst_input" },
    LeaderKey { on: "c X", action: "start_subst_selected_input" },
    LeaderKey { on: "c p", action: "start_capture_input" },
    LeaderKey { on: "c i", action: "addcol_incr" },
    LeaderKey { on: "c I", action: "setcol_incr" },
    LeaderKey { on: "c f", action: "setcol_fill" },
    LeaderKey { on: "c a", action: "start_aggregate_input" },
    LeaderKey { on: "c A", action: "start_memo_aggregate_input" },
    LeaderKey { on: "c e", action: "expand_col" },
    LeaderKey { on: "c E", action: "expand_cols" },
    LeaderKey { on: "c c", action: "contract_col" },
    LeaderKey { on: "c u", action: "unfurl_col" },
    LeaderKey { on: "c z", action: "freeze_col" },
    LeaderKey { on: "c w", action: "resize_col_max" },
    LeaderKey { on: "c W", action: "resize_cols_max" },
    LeaderKey { on: "c s", action: "sort_asc" },
    LeaderKey { on: "c S", action: "sort_desc" },
    LeaderKey { on: "c +", action: "precision_more" },
    LeaderKey { on: "c -", action: "precision_less" },
    LeaderKey { on: "c t i", action: "type_cast_int" },
    LeaderKey { on: "c t f", action: "type_cast_float" },
    LeaderKey { on: "c t s", action: "type_cast_string" },
    LeaderKey { on: "c t d", action: "type_cast_date" },
    LeaderKey { on: "c t c", action: "type_cast_currency" },
    LeaderKey { on: "c t l", action: "type_cast_len" },
    LeaderKey { on: "c t I", action: "type_int_selected" },
    LeaderKey { on: "c t F", action: "type_float_selected" },
    LeaderKey { on: "c t S", action: "type_string_selected" },
    LeaderKey { on: "c t D", action: "type_date_selected" },
    LeaderKey { on: "c t C", action: "type_currency_selected" },
    LeaderKey { on: "c t L", action: "type_len_selected" },
    LeaderKey { on: "s f", action: "open_freq_table" },
    LeaderKey { on: "s F", action: "freq_keys" },
    LeaderKey { on: "s c", action: "open_columns" },
    LeaderKey { on: "s C", action: "open_columns_all" },
    LeaderKey { on: "s i", action: "describe" },
    LeaderKey { on: "s p", action: "pivot_current" },
    LeaderKey { on: "s m", action: "melt" },
    LeaderKey { on: "s t", action: "transpose" },
    LeaderKey { on: "s l", action: "open_sheet_switcher" },
    LeaderKey { on: "s L", action: "open_sheets_all" },
    LeaderKey { on: "s d", action: "dup_sheet" },
    LeaderKey { on: "s o", action: "options_global" },
    LeaderKey { on: "s M", action: "macro_sheet" },
    LeaderKey { on: "s b", action: "jump_prev" },
    LeaderKey { on: "s x", action: "cancel_jobs" },
    LeaderKey { on: "s X", action: "cancel_all_jobs" },
    LeaderKey { on: "v s", action: "split" },
    LeaderKey { on: "v S", action: "close_pane" },
    LeaderKey { on: "v w", action: "focus_pane" },
    LeaderKey { on: "v W", action: "swap_panes" },
    LeaderKey { on: "v b", action: "toggle_sidebar" },
    LeaderKey { on: "v g", action: "cycle_sidebar" },
    LeaderKey { on: "v z", action: "scroll_middle" },
    LeaderKey { on: "v v", action: "visual_rows" },
    LeaderKey { on: "p p", action: "plot_column" },
    LeaderKey { on: "p P", action: "plot_numerics" },
    LeaderKey { on: "p l", action: "line_column" },
    LeaderKey { on: "p b", action: "bar_prompt" },
    LeaderKey { on: "p m", action: "map_prompt" },
    LeaderKey { on: "h k", action: "help_commands" },
    LeaderKey { on: "h v", action: "show_version" },
];

/// The default sheet actions with no leader leaf, and why (S-64): the
/// coverage test fails on a default key in neither list.
#[cfg(test)]
#[rustfmt::skip]
pub const LEADER_EXCLUDED: &[(&str, &str)] = &[
    ("cursor_down", "motion"),
    ("cursor_up", "motion"),
    ("cursor_left", "motion"),
    ("cursor_right", "motion"),
    ("page_down", "motion"),
    ("page_up", "motion"),
    ("goto_top", "motion"),
    ("goto_bottom", "motion"),
    ("goto_leftmost", "motion"),
    ("goto_rightmost", "motion"),
    ("start_go_col_input", "motion"),
    ("start_go_row_input", "motion"),
    ("go_left_page", "motion"),
    ("go_right_page", "motion"),
    ("start_go_col_regex_input", "motion"),
    ("prev_value", "motion"),
    ("next_value", "motion"),
    ("prev_null", "motion"),
    ("next_null", "motion"),
    ("prev_selected", "motion"),
    ("next_selected", "motion"),
    ("submit_row", "motion"),
    ("submit_selected", "motion"),
    ("open_dir_parent", "motion"),
    ("dive_except_selected", "motion"),
    ("start_search_input", "search"),
    ("start_searchr_input", "search"),
    ("start_search_all_input", "search"),
    ("start_searchr_all_input", "search"),
    ("start_search_keys_input", "search"),
    ("start_search_expr_input", "search"),
    ("start_searchr_expr_input", "search"),
    ("search_next", "search"),
    ("search_prev", "search"),
    ("select_before", "range"),
    ("select_to_next_selected", "range"),
    ("select_to_prev_selected", "range"),
    ("unselect_before", "range"),
    ("stoggle_before", "range"),
    ("select_after", "range"),
    ("unselect_after", "range"),
    ("stoggle_after", "range"),
    ("start_width_input", "width"),
    ("start_widths_input", "width"),
    ("resize_col_half", "width"),
    ("toggle_multiline", "height"),
    ("start_height_input", "height"),
    ("resize_height_max", "height"),
    ("scroll_cells_down", "height"),
    ("scroll_cells_up", "height"),
    ("scroll_cells_bottom", "height"),
    ("scroll_cells_top", "height"),
    ("scroll_cells_left", "width"),
    ("scroll_cells_right", "width"),
    ("scroll_cells_leftmost", "width"),
    ("scroll_cells_rightmost", "width"),
    ("resize_col_max_all", "width"),
    ("resize_cols_max_all", "width"),
    ("scroll_up", "motion"),
    ("scroll_down", "motion"),
    ("scroll_left", "motion"),
    ("scroll_right", "motion"),
    ("setcol_freeze", "`c z` with the original hidden"),
    ("undo", "undo"),
    ("undo_redo_input", "undo"),
    ("redo", "undo"),
    ("undo_last_quit", "undo"),
    ("syspaste_cells", "system clipboard"),
    ("syspaste_cells_selected", "system clipboard"),
    ("syscopy_row", "system clipboard"),
    ("syscopy_selected", "system clipboard"),
    ("syscopy_cell", "system clipboard"),
    ("syscopy_cells", "system clipboard"),
    ("syscopy_colname", "system clipboard"),
    ("jump_sheet_1", "number keys"),
    ("jump_sheet_2", "number keys"),
    ("jump_sheet_3", "number keys"),
    ("jump_sheet_4", "number keys"),
    ("jump_sheet_5", "number keys"),
    ("jump_sheet_6", "number keys"),
    ("jump_sheet_7", "number keys"),
    ("jump_sheet_8", "number keys"),
    ("jump_sheet_9", "number keys"),
    ("jump_sheet_10", "number keys"),
    ("jump_first", "`s l` lists the sheets"),
    ("open_source_next", "motion"),
    ("open_source_prev", "motion"),
    ("sysedit_cell", "system clipboard"),
    ("sysedit_selected", "system clipboard"),
    ("memo_cell", "memos"),
    ("open_memos", "memos"),
    ("cmdlog_sheet", "command log"),
    ("cmdlog_sheet_only", "command log"),
    ("cmdlog_all", "command log"),
    ("save_cmdlog", "save the command log"),
    ("replay_row", "run the command"),
    ("replay_all", "run every command"),
    ("replay_stop", "stop the replay"),
    ("slide_left", "slides"),
    ("slide_right", "slides"),
    ("slide_leftmost", "slides"),
    ("slide_rightmost", "slides"),
    ("start_slide_left_input", "slides"),
    ("start_slide_right_input", "slides"),
    ("plot_taller", "plot view"),
    ("plot_shorter", "plot view"),
    ("resize_cursor_halfheight", "plot view"),
    ("resize_cursor_doubleheight", "plot view"),
    ("graph_grid", "plot view"),
    ("select_cursor", "plot view"),
    ("stoggle_cursor", "plot view"),
    ("unselect_cursor", "plot view"),
    ("dive_cursor", "plot view"),
    ("delete_cursor", "plot view"),
    ("select_visible", "plot view"),
    ("stoggle_visible", "plot view"),
    ("unselect_visible", "plot view"),
    ("dive_visible", "plot view"),
    ("delete_visible", "plot view"),
    ("resize_x_input", "plot view"),
    ("resize_y_input", "plot view"),
    ("set_aspect", "plot view"),
    ("draw_refline_x", "plot view"),
    ("draw_refline_y", "plot view"),
    ("erase_refline_x", "plot view"),
    ("erase_refline_y", "plot view"),
    ("erase_reflines_x", "plot view"),
    ("erase_reflines_y", "plot view"),
    ("zoom_all_y", "plot view"),
    ("toggle_1", "plot view"),
    ("toggle_2", "plot view"),
    ("toggle_3", "plot view"),
    ("toggle_4", "plot view"),
    ("toggle_5", "plot view"),
    ("toggle_6", "plot view"),
    ("toggle_7", "plot view"),
    ("toggle_8", "plot view"),
    ("toggle_9", "plot view"),
    ("visibility", "plot view"),
    ("macro_record", "macro recording"),
    ("splitwin_input", "system"),
    ("open_config", "system"),
    ("open_statuses", "system"),
    ("error_recent", "system"),
    ("errors_all", "system"),
    ("error_cell", "system"),
    ("threads_all", "system"),
    ("quit_sheet_free", "system"),
    ("reload_rows", "system"),
    ("reload_selected", "sheets list only"),
    ("cancel_row", "sheets list only"),
    ("cancel_rows", "sheets list only"),
    ("suspend", "system"),
    ("redraw", "system"),
    ("type_cast_floatsi", "variant"),
    ("type_floatsi_selected", "columns sheet only"),
    ("type_customdate_selected", "columns sheet only"),
    ("start_customdate_input", "variant"),
    ("select_exact_cell", "variant"),
    ("select_equal_row", "variant"),
    ("select_exact_row", "variant"),
    ("start_addcol_input", "variant"),
    ("start_addcol_bulk_input", "variant"),
    ("start_addcol_incr_step_input", "variant"),
    ("start_addcol_window_input", "variant"),
    ("addcol_shell", "variant"),
    ("start_setcol_incr_step_input", "variant"),
    ("sort_keys_asc", "variant"),
    ("sort_keys_desc", "variant"),
    ("sort_asc_add", "variant"),
    ("sort_desc_add", "variant"),
    ("sort_asc_change", "variant"),
    ("sort_desc_change", "variant"),
    ("sort_keys_asc_add", "variant"),
    ("sort_keys_desc_add", "variant"),
    ("freq_summary", "variant"),
    ("start_aggregate_cols_input", "variant"),
    ("describe_all", "variant"),
    ("key_selected", "variant"),
    ("key_off_selected", "variant"),
    ("setcol_precision_input", "variant"),
    ("start_expand_depth_input", "variant"),
    ("start_expand_all_depth_input", "variant"),
    ("start_contract_depth_input", "variant"),
    ("start_contract_all_depth_input", "variant"),
    ("contract_cols", "variant"),
    ("type_any", "variant"),
    ("start_melt_regex_input", "variant"),
    ("key_col_off", "variant"),
    ("type_any_selected", "variant"),
    ("start_setcell_expr_input", "variant"),
    ("start_subst_all_input", "variant"),
    ("rename_col_selected", "variant"),
    ("rename_cols_selected", "variant"),
];

/// The first of `defaults` that runs the leaf `action` alone: the key the
/// which-key popup and the guide name next to the leaf.
pub fn leader_default<'a>(
    action: &str,
    defaults: &'a [crate::keymap::DefaultKey],
) -> Option<&'a crate::keymap::DefaultKey> {
    let a = crate::action::Action::from_name(action)?;
    defaults.iter().find(|d| d.chord.run == std::slice::from_ref(&a))
}

/// What a leaf does: the description of its [`leader_default`] key, else its
/// ex command's text, else its name in words.
pub fn leader_description(action: &str, defaults: &[crate::keymap::DefaultKey]) -> String {
    let by_key = leader_default(action, defaults).map(|d| d.chord.desc.to_string());
    let by_ex = || crate::exline::signature(&action.replace('_', "-")).map(|s| s.text.to_string());
    by_key.or_else(by_ex).unwrap_or_else(|| action.replace('_', " "))
}

/// `vd.option("leader", "true")` (S-64): [`LEADER_KEYS`] as `vd.bind` lines,
/// each chord `<Space>` and the leaf's keys. Copy it into init.lua to change it.
pub fn leader_profile() -> String {
    let defaults = crate::keymap::default_keys();
    let mut out = String::from("-- vdrs leader profile\n");
    for k in LEADER_KEYS {
        let keys: Vec<String> =
            std::iter::once("<Space>").chain(k.on.split(' ')).map(lua_str).collect();
        out += &format!(
            "vd.bind(\"sheet\", {{{}}}, {}, {})\n",
            keys.join(", "),
            lua_str(k.action),
            lua_str(&leader_description(k.action, &defaults))
        );
    }
    out
}

/// The name of the leader group `pending` (`<Space>` and a group's keys)
/// opens; `None` for any other key sequence.
pub fn leader_group(pending: &[Key]) -> Option<&'static str> {
    let (first, rest) = pending.split_first()?;
    if first.code != crate::key::KeyCode::Char(' ') || rest.is_empty() {
        return None;
    }
    let keys: Vec<String> = rest.iter().map(Key::to_string).collect();
    let keys = keys.join(" ");
    LEADER_GROUPS.iter().find(|(on, _)| *on == keys).map(|(_, name)| *name)
}

/// First TUI start: write [`default_init_lua`] where `init.lua` goes, unless
/// a file is there. A failed write (read-only home) is not worth a warning.
pub fn ensure_default_config() {
    if let Some(p) = default_config_path() {
        let _ = write_default_config(&p);
    }
}

/// Create `path` holding [`default_init_lua`]; never replaces a file.
pub(super) fn write_default_config(path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(default_init_lua().as_bytes())
}

/// The `init.lua` written on first run: every default, commented out, so a
/// later release's defaults still apply until a line is uncommented.
pub fn default_init_lua() -> String {
    let mut out = String::from(
        "-- vdrs config: loaded at startup, reloaded when saved.\n\
         -- vdrs wrote this file because there was none. Every line below is a\n\
         -- default, commented out: uncomment and edit one to change it. Deleting\n\
         -- the file is safe; the next start writes a fresh one.\n\
         -- Alpha: the Lua API may change in any release until beta.\n\
         -- Guide: https://neumann-mlucas.github.io/visidata-rs/\n\
         \n\
         -- Colorscheme: dark, light, catppuccin-mocha, gruvbox-dark, nord, … or\n\
         -- colors/<name>.lua next to this file. :set theme <Tab> lists them.\n\
         -- vd.option(\"theme\", \"dark\")\n\
         \n\
         -- System clipboard (Y, gY, zY, gzY): a command that reads stdin, or \"osc52\".\n\
         -- Default: osc52 over SSH, else wl-copy / xclip / pbcopy / clip.exe.\n\
         -- vd.option(\"clipboard_copy_cmd\", \"xclip -selection clipboard -filter\")\n\
         -- zP, gzP read it back with a command that prints it. Default: none over SSH\n\
         -- (paste with the terminal), else wl-paste / xclip -o / pbpaste / powershell.\n\
         -- vd.option(\"clipboard_paste_cmd\", \"xclip -selection clipboard -o\")\n\
         \n\
         -- .duckdb files: the DuckDB program vdrs runs. Default: duckdb on PATH.\n\
         -- vd.option(\"duckdb_cmd\", \"/usr/local/bin/duckdb\")\n\
         \n\
         -- .csv files: drop blanks at the start of each cell and name (VisiData's).\n\
         -- vd.option(\"csv_skipinitialspace\", \"true\")\n\
         \n\
         -- .xlsx files: X_fontColor and X_fillColor (AARRGGBB) after each column X.\n\
         -- Default off.\n\
         -- vd.option(\"xlsx_meta_columns\", \"true\")\n\
         \n\
         -- Directories: levels of subdirectories listed (0: none), and dot files.\n\
         -- vd.option(\"dir_depth\", \"0\")\n\
         -- vd.option(\"dir_hidden\", \"false\")\n\
         \n\
         -- S3 (build with --features s3): an S3-compatible service, unsigned requests.\n\
         -- vd.option(\"s3_endpoint\", \"http://localhost:9000\")\n\
         -- vd.option(\"s3_anon\", \"false\")\n\
         \n\
         -- Postgres (build with --features postgres): the schema of postgres://host/db/table.\n\
         -- vd.option(\"postgres_schema\", \"public\")\n\
         \n\
         -- Mark the last search's matches in the cells it searched (VisiData's).\n\
         -- vd.option(\"highlight_search\", \"false\")\n\
         \n\
         -- .csv and .tsv files: leave out lines this regex matches at their start\n\
         -- (case ignored), such as comments. Default: none.\n\
         -- vd.option(\"regex_skip\", \"#\")\n\
         \n\
         -- Saved .json and .jsonl: characters past ASCII as \\u escapes (VisiData's).\n\
         -- vd.option(\"json_ensure_ascii\", \"false\")\n\
         -- Saved .json: spaces per level (empty: one line), and keys by name.\n\
         -- vd.option(\"json_indent\", \"2\")\n\
         -- vd.option(\"json_sort_keys\", \"true\")\n\
         \n\
         -- Saves: the format of -o - and of :save-all folder/, the encoding of text\n\
         -- (utf-8-sig for Excel), and what a separator or a line break in a cell\n\
         -- becomes in .tsv and its kin.\n\
         -- vd.option(\"save_filetype\", \"tsv\")\n\
         -- vd.option(\"save_encoding\", \"utf-8\")\n\
         -- vd.option(\"tsv_safe_tab\", \"\\\\x1f\")\n\
         -- vd.option(\"tsv_safe_newline\", \"\\\\x1e\")\n\
         \n\
         -- setcol-fake, :fake-mask and vd.fake (build with --features fake): the\n\
         -- seed (empty: a new one each time; :fake-mask needs one) and the locale.\n\
         -- vd.option(\"fake_seed\", \"my salt\")\n\
         -- vd.option(\"fake_locale\", \"en\")\n\
         \n\
         -- Keys: \"visidata\" (default) or \"vim\": rebinds the keys where vim and VisiData\n\
         -- disagree (d/y/c operators, Q macros, m/' marks, w/b/e cell motions); q back,\n\
         -- u unselect, U undo and R redo as in the default keys.\n\
         -- vd.option(\"keymap\", \"vim\")\n\
         -- <Space> opens a menu of plain letters (group, then command).\n\
         -- vd.option(\"leader\", \"true\")\n\
         -- With it on, a lone <Space> shows a popup of every group and key, and\n\
         -- <Space><Space> opens the ex line. To add a key, bind a chord, as:\n\
         --   vd.bind(\"sheet\", {\"<Space>\", \"c\", \"m\"}, \":addcol-aggregate cummax\", \"running max\")\n\
         \n\
         -- Decimals of every float column (\"%.Nf\" or \"{:.Nf}\"). Default: shortest\n\
         -- exact text, up to 15 significant digits. Alt++ / Alt+- / :precision per column.\n\
         -- vd.option(\"disp_float_fmt\", \"%.2f\")\n\
         \n\
         -- F on a number column: ranges instead of values. Default off. histogram_bins:\n\
         -- how many (0: the square root of the row count).\n\
         -- vd.option(\"numeric_binning\", \"true\")\n\
         -- vd.option(\"histogram_bins\", \"0\")\n\
         \n\
         -- The most splits :addcol-split makes in a cell. Default 0: no limit.\n\
         -- vd.option(\"regex_maxsplit\", \"0\")\n\
         \n\
         -- A replay of a VisiData log (:source, vdrs -p): seconds between its steps,\n\
         -- and whether it skips a step that fails. Default: no wait, stop.\n\
         -- vd.option(\"replay_wait\", \"0\")\n\
         -- vd.option(\"replay_ignore_errors\", \"true\")\n\
         \n\
         -- Aggregator columns of the describe sheet (I). Default mean stdev, as VisiData.\n\
         -- vd.option(\"describe_aggrs\", \"mean stdev skew kurtosis outliers\")\n\
         \n\
         -- First number of i, gi and :addcol-incr-key. Default 1.\n\
         -- vd.option(\"incr_base\", \"1\")\n\
         \n\
         -- Rows read as column names (csv, tsv, xlsx, fixed width, usv); 0 names\n\
         -- them column_1, column_2, … Default 1.\n\
         -- vd.option(\"header\", \"1\")\n\
         \n\
         -- More load options for later opens, as VisiData's: field separator and\n\
         -- quote of .csv, separator of .tsv (one ASCII character), lines left out\n\
         -- before the header (.csv, .tsv), rows read at most, the format when none\n\
         -- is named (as -f; empty: from the extension), names as a_b identifiers.\n\
         -- vd.option(\"csv_delimiter\", \",\")\n\
         -- vd.option(\"csv_quotechar\", \"\\\"\")\n\
         -- vd.option(\"delimiter\", \"\\t\")\n\
         -- vd.option(\"skip\", \"0\")\n\
         -- vd.option(\"max_rows\", \"1000000000\")\n\
         -- vd.option(\"filetype\", \"\")\n\
         -- vd.option(\"clean_names\", \"false\")\n\
         \n\
         -- Text files of other programs: their encoding (latin-1, cp1252, shift_jis,\n\
         -- utf-16, …), what a byte outside it does (replace: shows as �; strict:\n\
         -- the open fails), and text that reads as an empty cell (default none).\n\
         -- vd.option(\"encoding\", \"utf-8\")\n\
         -- vd.option(\"encoding_errors\", \"replace\")\n\
         -- vd.option(\"null_value\", \"NA\")\n\
         \n\
         -- Quotes in .csv, as Python's csv: a character that makes the next one text\n\
         -- (default none), \"\" in a quoted cell as one quote, and 3 for quotes as text.\n\
         -- vd.option(\"csv_escapechar\", \"\\\\\")\n\
         -- vd.option(\"csv_doublequote\", \"true\")\n\
         -- vd.option(\"csv_quoting\", \"0\")\n\
         \n\
         -- zM on an empty list keeps the row, key and value empty. Default off.\n\
         -- vd.option(\"unfurl_empty\", \"true\")\n\
         \n\
         -- :join-cols puts name_joiner between the column names and value_joiner\n\
         -- between the values. Defaults \"_\" and one space.\n\
         -- vd.option(\"name_joiner\", \"_\")\n\
         -- vd.option(\"value_joiner\", \" \")\n\
         \n\
         -- A Lua loader's poll sheet keeps this many rows, the newest. 0: all.\n\
         -- vd.option(\"source_max_rows\", \"1000000\")\n\
         \n\
         -- A row per + aggregator under the table, as VisiData. Default on; :footer\n\
         -- turns it off or on.\n\
         -- vd.option(\"disp_footer\", \"false\")\n\
         \n\
         -- A ─ rule under the header row. Default off.\n\
         -- vd.option(\"disp_header_rule\", \"true\")\n\
         \n\
         -- Display, as VisiData's: date columns without a format of their own\n\
         -- (strftime; default 2024-01-31), the widest a column sizes itself to\n\
         -- (default 40, VisiData 20), the mark of a cut cell, the second pane's\n\
         -- percent after Z (0: half; zZ), rows per wheel step and per z arrow\n\
         -- (sign ignored).\n\
         -- vd.option(\"disp_date_fmt\", \"%b %d, %Y\")\n\
         -- vd.option(\"default_width\", \"20\")\n\
         -- vd.option(\"disp_truncator\", \"…\")\n\
         -- vd.option(\"disp_multiline_focus\", \"false\")\n\
         -- vd.option(\"disp_scroll_context\", \"3\")\n\
         -- vd.option(\"disp_splitwin_pct\", \"30\")\n\
         -- vd.option(\"scroll_incr\", \"-3\")\n\
         \n\
         -- Dotted grid lines on plots, at the axis ticks. Default off;\n\
         -- :graph-grid turns them on or off.\n\
         -- vd.option(\"disp_graph_grid\", \"true\")\n\
         -- Axis labels and legend of a plot. Default on; v on a plot turns them on or off.\n\
         -- vd.option(\"disp_graph_labels\", \"false\")\n\
         -- Colours of a chart's series, in order. Default: six of the theme's.\n\
         -- vd.option(\"plot_colors\", \"red,#ff8800,cyan\")\n\
         \n\
         -- Key hints on the status line: a command's g and z forms, the sheet's main\n\
         -- keys. Default on.\n\
         -- vd.option(\"disp_hints\", \"false\")\n\
         \n\
         -- The : prompt lists the commands that match while you type a name.\n\
         -- \"false\": only after Tab. Default on.\n\
         -- vd.option(\"command_menu\", \"false\")\n\
         \n\
         -- Milliseconds after a prefix key (g, z) before the popup of what can follow\n\
         -- shows. Default 0.\n\
         -- vd.option(\"which_key_delay\", \"300\")\n\
         \n\
         -- An edit that fails a :validate rule: \"refuse\" (default) or \"warn\" (it\n\
         -- lands, with a toast; failing cells show red either way).\n\
         -- vd.option(\"validation\", \"warn\")\n\
         \n\
         -- Mouse: wheel moves the cursor, a click picks a cell. Default off, so the\n\
         -- terminal's own text selection keeps working.\n\
         -- vd.option(\"mouse\", \"true\")\n\
         \n\
         -- Save the open sheets on quit, for vdrs -S. Default: true.\n\
         -- vd.option(\"session_autosave\", \"false\")\n\
         \n\
         -- Keys: vd.bind(layer, keys, action, description?)\n\
         --   keys: \"x\", or {\"g\", \"g\"} for a sequence; <C-d>, <CR>, <Esc>, <Tab>, …\n\
         --   action: a name below, \":ex command\", or a Lua function.\n\
         -- vd.unbind(layer, keys) removes a binding.\n",
    );
    let keymap = crate::keymap::Keymap::defaults();
    for (layer, title) in [(Layer::Sheet, "sheet"), (Layer::Input, "input")] {
        out += &format!("\n-- {title} layer\n");
        for chord in keymap.chords(layer) {
            let keys: Vec<String> = chord.on.iter().map(|k| lua_str(&k.to_string())).collect();
            let keys = match keys.as_slice() {
                [one] => one.clone(),
                many => format!("{{{}}}", many.join(", ")),
            };
            let name = match chord.run.as_slice() {
                [a] => Action::NAMED.iter().find(|(_, n)| n == a).map(|(n, _)| *n),
                _ => None,
            };
            out += &match name {
                Some(n) => format!("-- vd.bind(\"{title}\", {keys}, \"{n}\")  -- {}\n", chord.desc),
                None => format!("-- {keys}: {} (built in)\n", chord.desc),
            };
        }
    }
    let unbound: Vec<&str> = Action::NAMED
        .iter()
        .filter(|(_, a)| {
            !keymap
                .chords(Layer::Sheet)
                .iter()
                .chain(keymap.chords(Layer::Input))
                .any(|c| c.run == [a.clone()])
        })
        .map(|(n, _)| *n)
        .collect();
    let wrap = |text: String| -> String {
        let (mut lines, mut line) = (Vec::new(), String::from("--"));
        for word in text.split(' ') {
            if line.len() + word.len() > 77 {
                lines.push(std::mem::replace(&mut line, String::from("--")));
            }
            line.push(' ');
            line.push_str(word);
        }
        lines.push(line);
        lines.join("\n") + "\n"
    };
    out += "\n";
    out += &wrap(format!("Actions without a default key: {}.", unbound.join(", ")));
    out += "\n";
    out += &wrap(format!(
        "Ex commands (`:`, Tab completes): {}, and every action name above with - for _ (:select-all). Add your own:",
        crate::exline::commands().collect::<Vec<_>>().join(" ")
    ));
    out += "-- vd.command(\"hello\", function(args) vd.toast(\"hello \" .. args) end)\n\n";
    out += &wrap(
        "More (see the guide): vd.register_loader { name, extensions, open }, vd.register_aggregator(name, fn), vd.register_renderer { column, render }, vd.sheet(), vd.toast(msg), vd.push_sheet { name, columns, rows }, vd.on(event, [opts,] fn), vd.off(id), vd.augroup(name), vd.exec(\":ex command\")."
            .into(),
    );
    out
}

/// Where `m` saves macros: `macros.lua` next to `init.lua` (a temp dir under
/// `cfg!(test)`, so tests never touch the user's config).
pub fn macros_path() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(crate::state_path("macros.lua"));
    }
    Some(default_config_path()?.with_file_name("macros.lua"))
}

/// Where `O`'s `z<C-s>` saves options: `options.lua` next to `init.lua`
/// (a temp dir under `cfg!(test)`).
pub fn options_path() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(crate::state_path("options.lua"));
    }
    Some(default_config_path()?.with_file_name("options.lua"))
}

/// The text of a file to change; empty when there is none. A file that can't
/// be read is an error, or the save would drop its lines.
fn read_or_empty(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Save options to `path`: a `vd.option` line each, replacing one for the
/// same option; `None` removes that line. Other lines (hand edits) stay.
pub fn save_options(path: &Path, opts: &[(String, Option<String>)]) -> std::io::Result<()> {
    let old = read_or_empty(path)?;
    let prefix = |n: &str| format!("vd.option({}, ", lua_str(n));
    let mut out: Vec<String> = old
        .lines()
        .filter(|l| !opts.iter().any(|(n, _)| l.starts_with(&prefix(n))))
        .map(String::from)
        .collect();
    // `None` (S-65 §4, `d`): the option's line goes, nothing replaces it
    out.extend(
        opts.iter().filter_map(|(n, v)| Some(format!("{}{})", prefix(n), lua_str(v.as_ref()?)))),
    );
    crate::write_atomic(path, (out.join("\n") + "\n").as_bytes())
}

/// The `vd.bind` line `m` writes for a macro on `keys`.
pub fn macro_line(keys: &[Key], steps: &[String]) -> String {
    let list = |v: Vec<String>| v.iter().map(|s| lua_str(s)).collect::<Vec<_>>().join(", ");
    let keys = list(keys.iter().map(Key::to_string).collect());
    format!("vd.bind(\"sheet\", {{{keys}}}, {{{}}}, \"macro\")", list(steps.to_vec()))
}

/// Save a macro to `path`, replacing an earlier one on the same keys; other
/// lines (hand edits) stay.
pub fn save_macro(path: &Path, keys: &[Key], steps: &[String]) -> std::io::Result<()> {
    let line = macro_line(keys, steps);
    let prefix = macro_prefix(keys);
    let old = read_or_empty(path)?;
    let mut out: Vec<&str> = old.lines().filter(|l| !l.starts_with(&prefix)).collect();
    out.push(&line);
    crate::write_atomic(path, (out.join("\n") + "\n").as_bytes())
}

/// The start of the line `m` writes for a macro on `keys`, up to its steps.
pub fn macro_prefix(keys: &[Key]) -> String {
    let line = macro_line(keys, &[]);
    line[..line.find("}, {").map_or(line.len(), |i| i + 3)].to_string()
}

/// Drop the macro on `keys` from `path` (`gm`, S-36 E); other lines stay.
pub fn remove_macro(path: &Path, keys: &[Key]) -> std::io::Result<()> {
    let prefix = macro_prefix(keys);
    let old = read_or_empty(path)?;
    let out: Vec<&str> = old.lines().filter(|l| !l.starts_with(&prefix)).collect();
    let text: String = out.iter().map(|l| format!("{l}\n")).collect();
    crate::write_atomic(path, text.as_bytes())
}

/// A Lua string literal.
pub(super) fn lua_str(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `vd.config_dirs()`: the folders of `init.lua` and of the project file.
pub(super) struct ConfigDirs {
    pub(super) global: Option<PathBuf>,
    pub(super) project: Option<PathBuf>,
}

/// The first `.vdrs.lua` from `cwd` up (S-40 B1, K1). The walk stops at
/// `home`, which is searched only when it is `cwd`.
pub fn find_project(cwd: &Path, home: Option<PathBuf>) -> Option<PathBuf> {
    for dir in cwd.ancestors() {
        if home.as_deref() == Some(dir) && dir != cwd {
            return None;
        }
        let f = dir.join(".vdrs.lua");
        if f.is_file() {
            return Some(f);
        }
        if home.as_deref() == Some(dir) {
            return None;
        }
    }
    None
}

/// Where `:trust` keeps the bytes it trusted for `project`.
pub(super) fn trust_copy(project: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let name: String = abs
        .display()
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '%' } else { c })
        .collect();
    crate::state_path(&format!("trust/{name}"))
}

/// What `:trust` covers: the bytes of `project`, then each `.lua` file under
/// `.vdrs/lua/` next to it, which it can `require`, after a line that names it.
/// A linked folder there is an error: its files would run unseen.
pub fn trust_bytes(project: &Path) -> std::io::Result<Vec<u8>> {
    let mut out = std::fs::read(project)?;
    let root = project.with_file_name(".vdrs").join("lua");
    let (mut dirs, mut files) = (vec![root.clone()], Vec::new());
    while let Some(dir) = dirs.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Err(e) if dir == root && e.kind() == std::io::ErrorKind::NotFound => continue,
            r => r?,
        };
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                if path.is_symlink() {
                    let m = format!("{}: a linked folder can't be trusted", path.display());
                    return Err(std::io::Error::other(m));
                }
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "lua") {
                files.push(path);
            }
        }
    }
    files.sort();
    for f in files {
        let text = std::fs::read(&f)?;
        let name = f.strip_prefix(&root).unwrap_or(&f).display();
        out.extend(format!("\n-- .vdrs/lua/{name} ({} bytes)\n", text.len()).into_bytes());
        out.extend(text);
    }
    Ok(out)
}

/// `project` runs: [`trust_bytes`] are the ones `:trust` saw (K2: any edit
/// needs a new `:trust`).
pub fn is_trusted(project: &Path) -> bool {
    match (trust_bytes(project), std::fs::read(trust_copy(project))) {
        (Ok(now), Ok(seen)) => now == seen,
        _ => false,
    }
}

/// `:trust` (`on`) / `:trust off` for `project`.
pub fn set_trust(project: &Path, on: bool) -> std::io::Result<()> {
    let copy = trust_copy(project);
    if !on {
        return match std::fs::remove_file(&copy) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    crate::write_atomic(&copy, &trust_bytes(project)?)
}

pub fn default_config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("vdrs").join("init.lua"))
}
