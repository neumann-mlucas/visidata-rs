//! S-63: which-key popup, hint line, did-you-mean, completion, previews.

use super::*;

async fn tall(rows: usize, height: u16) -> Harness {
    let mut h = Harness::new(rows).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(100, height)).unwrap();
    h.pump().await;
    h
}

#[tokio::test(flavor = "multi_thread")]
async fn which_key_after_g_groups_by_menu_and_pages() {
    let mut h = tall(5, 24).await;
    h.keys("g").await;
    let one = h.screen();
    assert!(one.contains("g = all / selected rows"), "{one}");
    for group in ["Prefix", "File", "Edit", "View"] {
        assert!(one.contains(group), "{group}: {one}");
    }
    assert!(one.contains("delete selected rows") && one.contains("page 1/3"), "{one}");
    h.keys("<PgDn>").await;
    let two = h.screen();
    assert!(two.contains("page 2/3") && two.contains("Row"), "{two}");
    assert!(!two.contains("delete selected rows"), "{two}");
    h.keys("<PgDn> <PgDn>").await;
    assert!(h.screen().contains("page 1/3"), "PgDn wraps");
    // Paging keeps the prefix: `s` still completes `g s`.
    h.keys("s").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 5);
    assert!(!h.screen().contains("page 1/2"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn which_key_delay_holds_the_popup_back() {
    let mut h = tall(5, 24).await;
    h.ex("set which_key_delay 60000").await;
    h.keys("g").await;
    assert!(!h.screen().contains("g = all"), "{}", h.screen());
    assert!(h.screen().contains("pending: g"));
    h.keys("<Esc>").await;
    h.ex("set which_key_delay 0").await;
    h.keys("z").await;
    assert!(h.screen().contains("z = cell, or ask for a number"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn hint_line_names_a_commands_other_forms_until_the_next_key() {
    let mut h = Harness::new(5).await;
    h.keys("[").await;
    assert_eq!(
        status(&h),
        " [ sort ascending by current column · g[ key columns · z[ this too · gz[ add key column"
    );
    h.keys("j").await;
    assert_eq!(status(&h), "", "a motion clears it; no fixed hint after a command");
    // A command that opens a sheet shows that sheet's hints instead.
    h.keys("l l F").await;
    assert_eq!(
        status(&h),
        " Enter rows of bin · gEnter rows of selected · zEnter rows outside · q back"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hint_line_per_sheet_kind_follows_rebinds_and_turns_off() {
    let mut h = Harness::new(5).await;
    h.keys("C").await;
    assert!(status(&h).starts_with(" s select · g! key selected · g# int"), "{}", status(&h));
    h.keys("q I").await;
    assert_eq!(status(&h), " zs select the cell's rows · q back");
    // The keys come from the keymap: a rebind shows, an unbound action drops.
    h.app.keymap.append(
        Layer::Sheet,
        crate::keymap::Chord {
            on: vec![Key::from(KeyCode::F(9))],
            run: vec![Action::PopSheet],
            desc: "back".into(),
        },
    );
    h.app.keymap.remove_last(Layer::Sheet, &[Key::from(KeyCode::Char('q'))]);
    h.keys("<C-l>").await;
    assert_eq!(status(&h), " zs select the cell's rows · F9 back");
    h.ex("set disp_hints false").await;
    h.keys("<C-l>").await;
    assert_eq!(status(&h), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unbound_chord_suggests_near_ones() {
    let mut h = Harness::new(3).await;
    h.keys("g X").await;
    assert_eq!(status(&h), "no binding: gX — did you mean gx, x, zx? (zC-h: all keys)");
    assert!(h.app.pending.keys.is_empty());
    h.keys("g x").await; // the suggestion fires: cut the selected rows (none)
    assert!(!status(&h).starts_with("no binding"), "{}", status(&h));
}

fn line(h: &Harness) -> String {
    h.app.prompt.input.as_ref().map(|(_, l)| l.text().to_string()).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn tab_completes_columns_options_and_paths_in_ex_arguments() {
    let mut h = Harness::new(3).await;
    h.keys(":").await;
    h.type_no_enter("sort a").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "sort amt ");
    h.keys("<C-u>").await;
    h.type_no_enter("set disp_h").await;
    h.keys("<Tab>").await;
    assert!(
        h.screen().contains("disp_hints") && h.screen().contains("key hints on"),
        "{}",
        h.screen()
    );
    h.keys("<Tab> <Tab>").await;
    assert_eq!(line(&h), "set disp_hints");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("data.csv"), "a\n1\n").unwrap();
    h.keys("<C-u>").await;
    h.type_no_enter(&format!("open {}/d", dir.path().display())).await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), format!("open {}/data.csv ", dir.path().display()));
    h.keys("<Esc>").await;
}

/// S-85: after the positional arguments, Tab offers the named ones not given
/// yet; after `name=`, that parameter's values.
#[tokio::test(flavor = "multi_thread")]
async fn tab_completes_named_chart_arguments() {
    let mut h = Harness::new(3).await;
    h.keys(":").await;
    h.type_no_enter("line id a").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "line id amt ");
    h.keys("<Tab>").await;
    let screen = h.screen();
    assert!(screen.contains("by=") && screen.contains("top="), "{screen}");
    h.keys("<C-u>").await;
    h.type_no_enter("line id amt by=g").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "line id amt by=grp ");
    h.keys("<C-u>").await;
    h.type_no_enter("line id amt by=grp t").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "line id amt by=grp top= ");
    h.keys("<Esc>").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tab_completes_column_names_in_expressions_and_column_regex() {
    let mut h = csv(b"a b,amt,grp\n1,2,x\n").await;
    h.keys("=").await;
    h.type_no_enter("am").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "amt");
    h.type_no_enter(" * \"a ").await;
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "amt * \"a b\"");
    h.keys("<CR>").await;
    // the new column lands after the cursor (S-35 A), named by its expression
    assert!(
        view_csv(&h).starts_with("a b,\"amt * \"\"a b\"\"\",amt,grp\n1,2,2,x"),
        "{}",
        view_csv(&h)
    );
    h.keys("c").await;
    h.type_no_enter("g").await;
    h.keys("<Tab> <CR>").await;
    assert_eq!(h.current_column(), "grp");
}

fn row(h: &Harness) -> u64 {
    let v = &h.app.sheets.active().view;
    v.window_offset + v.row_cursor as u64
}

#[tokio::test(flavor = "multi_thread")]
async fn search_preview_moves_to_the_first_match_and_esc_goes_back() {
    let mut h = Harness::new(100).await;
    h.keys("l /").await;
    h.type_no_enter("name_4").await;
    assert_eq!(row(&h), 3, "name_4 is row 4");
    assert!(status(&h).ends_with("match 1 of 11"), "{}", status(&h));
    h.type_no_enter("2").await;
    assert_eq!(row(&h), 41);
    assert!(status(&h).ends_with("match 1 of 1"), "{}", status(&h));
    h.keys("<Esc>").await;
    assert_eq!((row(&h), h.current_column()), (0, "name".into()));
    // `<CR>` lands where the preview showed, not on the match after it.
    h.prompt("/", "name_4").await;
    assert_eq!(row(&h), 3);
    h.prompt("?", "zzz").await;
    assert_eq!(row(&h), 3, "{}", status(&h));
}

/// `<CR>` and `n` reuse the search preview's hits: no second scan, also
/// when `<CR>` comes while the preview still scans the same text.
#[tokio::test(flavor = "multi_thread")]
async fn enter_and_n_reuse_the_search_preview_scan() {
    let mut h = Harness::new(100).await;
    h.keys("l /").await;
    h.type_no_enter("name_4").await;
    let before = h.app.next_job;
    h.keys("<CR>").await;
    assert_eq!(row(&h), 3);
    h.keys("n").await;
    assert_eq!(row(&h), 39, "name_40");
    assert_eq!(h.app.next_job, before, "no scan after the preview's");
    h.keys("g g /").await;
    h.app.on_key(Key::from(KeyCode::Char('5')));
    let before = h.app.next_job;
    h.keys("<CR>").await;
    assert_eq!(row(&h), 4, "name_5: {}", status(&h));
    assert_eq!(h.app.next_job, before, "<CR> waited for the preview's scan");
    h.keys("n").await;
    assert_eq!(row(&h), 14, "name_15");
}

#[tokio::test(flavor = "multi_thread")]
async fn select_and_filter_previews_count_without_changing_the_sheet() {
    let mut h = Harness::new(100).await;
    h.keys("l |").await;
    h.type_no_enter("name_1").await;
    assert!(status(&h).ends_with("would select 12"), "{}", status(&h));
    h.type_no_enter("(").await;
    assert!(status(&h).contains("bad regex"), "{}", status(&h));
    h.keys("<Esc> z |").await;
    h.type_no_enter("id > 90").await;
    assert!(status(&h).ends_with("would select 10"), "{}", status(&h));
    // a bad expression is the note: no toast, no `…` left behind
    h.type_no_enter(" and nope").await;
    let st = status(&h);
    assert!(!st.contains("preview:") && !st.ends_with('…') && st.contains("nope"), "{st}");
    h.keys("<Esc> g z |").await;
    h.type_no_enter("name_9").await;
    assert!(status(&h).ends_with("would keep 11 of 100"), "{}", status(&h));
    h.keys("<Esc>").await;
    let s = h.app.sheets.active();
    assert!(s.view.selected.is_empty() && s.view.filter.is_none());
    assert_eq!(s.row_count(), Some(100));
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_fast_runs_one_preview_scan_and_ends_on_the_last_text() {
    let mut h = Harness::new(100).await;
    h.keys("l |").await;
    let before = h.app.next_job;
    // an aborted job's scan still runs: six keys start one, then one for the last text
    for c in "name_1".chars() {
        h.app.on_key(Key::from(KeyCode::Char(c)));
    }
    h.type_no_enter("").await;
    assert_eq!(h.app.next_job - before, 2);
    assert!(status(&h).ends_with("would select 12"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn expression_replace_capture_column_and_ex_previews() {
    let mut h = Harness::new(10).await;
    h.keys("=").await;
    h.type_no_enter("id * 3").await;
    assert!(status(&h).ends_with("→ 3, 6, 9, 12, 15, … (i)"), "{}", status(&h));
    h.type_no_enter(" +").await;
    assert!(!status(&h).contains('→'), "a parse error: {}", status(&h));
    h.keys("<Esc> l *").await;
    h.type_no_enter("name/N").await;
    assert!(status(&h).ends_with("name_1 → N_1"), "{}", status(&h));
    h.keys("<Esc> ;").await;
    h.type_no_enter("(\\w+)_(\\d)").await;
    assert!(status(&h).ends_with("→ name | 1"), "{}", status(&h));
    h.keys("<Esc> c").await;
    h.type_no_enter("am").await;
    assert_eq!(h.current_column(), "amt");
    h.keys("<Esc>").await;
    assert_eq!(h.current_column(), "name");
    h.keys(":").await;
    h.type_no_enter("addcol").await;
    assert!(h.screen().contains(":addcol <name>"), "{}", h.screen());
    h.keys("<Esc>").await;
    assert_eq!(h.app.sheets.active().row_count(), Some(10));
    assert_eq!(view_csv(&h).lines().next(), Some("id,name,grp,amt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_far_search_preview_loads_its_window_and_esc_loads_the_first_again() {
    let mut h = Harness::new(5000).await;
    h.keys("l /").await;
    h.type_no_enter("name_4200").await;
    assert_eq!(row(&h), 4199);
    assert!(h.screen().contains("name_4200"), "{}", h.screen());
    h.keys("<Esc>").await;
    assert_eq!(row(&h), 0);
    assert!(h.screen().contains("name_1 "), "{}", h.screen());
    assert!(h.app.vim.jumps.is_empty(), "previews don't add jumps");
}

/// Up recalls a line shorter than where the open menu's word started: the
/// menu closes, and the next draw doesn't slice past the line.
#[tokio::test(flavor = "multi_thread")]
async fn history_recall_closes_the_completion_menu() {
    let mut h = Harness::new(5).await;
    h.ex("sort id").await;
    h.keys(":").await;
    h.type_no_enter("order amt ").await;
    h.keys("<Tab>").await;
    assert!(h.app.prompt.completion.is_some(), "{}", h.screen());
    h.keys("<Up>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "sort id");
    assert!(h.app.prompt.completion.is_none());
    // a paste changes the word too: Tab then completes it afresh
    h.keys("<C-u>").await;
    h.type_no_enter("sort ").await;
    h.keys("<Tab>").await;
    assert!(h.app.prompt.completion.is_some());
    h.paste("na").await;
    assert!(h.app.prompt.completion.is_none());
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "sort name ");
}

/// S-114: the menu and the panel explain a command by this text.
#[tokio::test(flavor = "multi_thread")]
async fn every_command_says_what_it_does() {
    let h = Harness::new(5).await;
    let bare: Vec<String> = (h.app.commands().into_iter())
        .filter(|c| c.about.is_empty())
        .map(|c| c.item.text)
        .collect();
    assert!(bare.is_empty(), "describe these in src/action/about.rs: {bare:?}");
    let quit = h.app.commands().into_iter().find(|c| c.item.text == "quit").unwrap();
    assert!(!quit.item.note.contains("gq"), "gq closes all sheets: {}", quit.item.note);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_finds_the_commands_it_describes() {
    let h = Harness::new(5).await;
    let all = h.app.commands();
    for (word, command) in [
        ("average", "memo-aggregate"),
        ("group", "freq-col"),
        ("unique", "dedupe-rows"),
        ("find", "search-col"),
        ("chart", "bar"),
        ("exit", "quit"),
        ("remove", "delete-row"),
        ("reverse", "sort-desc"),
        ("statistics", "describe"),
    ] {
        let found = crate::app::complete::command_menu(&all, word);
        let found: Vec<&str> = found.iter().take(12).map(|c| c.text.as_str()).collect();
        assert!(found.contains(&command), "{word}: {found:?}");
    }
}

/// S-114: the menu opens while a name is typed, and the panel explains the
/// command it highlights.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_menu_opens_while_a_name_is_typed() {
    let mut h = Harness::new(5).await;
    let open = |h: &Harness| h.app.prompt.completion.is_some();
    h.keys(":").await;
    assert!(!open(&h), "nothing typed");
    h.type_no_enter("freq").await;
    assert!(open(&h));
    h.keys("<Tab>").await;
    assert_eq!(line(&h), "freq-", "what the names share");
    h.keys("<Tab>").await;
    let first = line(&h);
    assert!(first.starts_with("freq"), "{first}");
    assert!(h.screen().contains(&format!("┌ {first} ")), "{}", h.screen());
    h.keys("<Tab>").await;
    let second = line(&h);
    assert!(second != first && h.screen().contains(&format!("┌ {second} ")), "{}", h.screen());
    h.keys("<S-Tab>").await;
    assert_eq!(line(&h), first);

    // the arguments have a menu of their own
    h.keys("<C-u>").await;
    h.type_no_enter("sort ").await;
    assert!(!open(&h));
    for text in ["42", "1,3", "sort amt"] {
        h.keys("<C-u>").await;
        h.type_no_enter(text).await;
        assert!(!open(&h), "{text}");
    }
    // Enter runs what is typed, not what the menu lists
    h.keys("<C-u>").await;
    h.type_no_enter("sort-desc").await;
    h.keys("<CR>").await;
    assert!(h.app.prompt.input.is_none());
    assert!(!h.app.sheets.active().view.sort.is_empty(), "{}", status(&h));

    h.ex("set command_menu false").await;
    h.keys(":").await;
    h.type_no_enter("freq").await;
    assert!(!open(&h));
    h.keys("<Tab>").await;
    assert!(open(&h), "Tab still opens it");
}
