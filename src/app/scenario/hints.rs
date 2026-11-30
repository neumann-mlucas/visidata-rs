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
    assert!(one.contains("delete selected rows") && one.contains("page 1/2"), "{one}");
    h.keys("<PgDn>").await;
    let two = h.screen();
    assert!(two.contains("page 2/2") && two.contains("Row"), "{two}");
    assert!(!two.contains("delete selected rows"), "{two}");
    h.keys("<PgDn>").await;
    assert!(h.screen().contains("page 1/2"), "PgDn wraps");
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
    assert_eq!(status(&h), " [ sort ascending by current column · g[ key columns");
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
    assert!(h.app.pending.is_empty());
    h.keys("g x").await; // the suggestion fires: cut the selected rows (none)
    assert!(!status(&h).starts_with("no binding"), "{}", status(&h));
}

fn line(h: &Harness) -> String {
    h.app.input.as_ref().map(|(_, l)| l.text().to_string()).unwrap_or_default()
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
