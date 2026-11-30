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
