//! Column widths: `_` `g_` `z_` `z-`, `:width`, measuring and their undo.

use super::*;

/// `_` on a copy maxes a column its parent drew clamped (the inherited
/// floor is not "already maxed"), and toggles back.
#[tokio::test(flavor = "multi_thread")]
async fn resize_col_max_on_a_copy_maxes_first() {
    let long = "x".repeat(60);
    let mut h = csv(format!("a,b\n1,{long}\n").as_bytes()).await;
    h.keys("g \"").await; // a job pushes the copy
    h.keys("l").await;
    let width = |h: &Harness| h.app.sheets.active().state.widths[1];
    let default = width(&h);
    assert!(default < 60, "{default}");
    h.keys("_").await;
    assert!(width(&h) >= 60, "{}", width(&h));
    h.keys("_").await;
    assert_eq!(width(&h), default);
}

/// `_` on a cell wider than `u16::MAX` stops at the screen width less 1
/// (S-61, VisiData's getMaxWidth); it doesn't wrap to a sliver.
#[tokio::test(flavor = "multi_thread")]
async fn resize_col_max_stops_at_the_screen_width() {
    let long = "x".repeat(usize::from(u16::MAX) + 5);
    let mut h = csv(format!("a,b\n1,{long}\n").as_bytes()).await;
    h.keys("l _").await;
    let width = h.app.sheets.active().state.widths[1];
    assert_eq!(width, h.app.viewport_cols - 1);
    h.keys("_").await;
    assert!(h.app.sheets.active().state.widths[1] <= 40, "back to default");
}

/// `g_` (S-61) widens every visible column to full, then back to default.
#[tokio::test(flavor = "multi_thread")]
async fn resize_cols_max_widens_all_then_resets() {
    let a = "a".repeat(45);
    let b = "b".repeat(50);
    let mut h = csv(format!("x,y,z\n{a},{b},1\n").as_bytes()).await;
    let widths = |h: &Harness| h.app.sheets.active().state.widths.clone();
    let default = widths(&h);
    assert!(default[0] < 45 && default[1] < 50, "{default:?}");
    h.keys("g _").await;
    let full = widths(&h);
    assert!(full[0] >= 45 && full[1] >= 50, "{full:?}");
    h.keys("g _").await;
    assert_eq!(widths(&h), default);
}

/// `z_` and `gz_` (S-61) set exact widths, narrower than measured too; `z-`
/// halves; `_` brings a set column back to full.
#[tokio::test(flavor = "multi_thread")]
async fn width_prompts_and_half() {
    let mut h = csv(b"name,qty\nalpha beta gamma,1\n").await;
    let widths = |h: &Harness| h.app.sheets.active().state.widths.clone();
    h.prompt("z _", "5").await;
    assert_eq!(widths(&h)[0], 5);
    h.keys("z -").await;
    assert_eq!(widths(&h)[0], 2);
    h.prompt("g z _", "9").await;
    assert_eq!(widths(&h), [9, 9]);
    h.prompt("z _", "0").await;
    assert!(status(&h).contains("not a width"), "{}", status(&h));
    assert_eq!(widths(&h), [9, 9]);
    h.keys("_").await;
    assert!(widths(&h)[0] >= 16, "{:?}", widths(&h));
    h.ex("width 3").await;
    assert_eq!(widths(&h)[0], 3);
    h.keys("g \"").await; // a copy keeps set widths
    assert_eq!(widths(&h), [3, 9]);
}

/// `_` before the window loads leaves the width alone.
#[tokio::test(flavor = "multi_thread")]
async fn resize_col_max_while_loading_toasts() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::io::Write::write_all(&mut tmp, b"a\n1\n").unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::from_app(App::new(Sheet::from_source(0, loaded), None, None)).await;
    h.keys("_").await;
    assert_eq!(status(&h), "_: still loading");
    assert!(h.app.sheets.active().state.width_floor.is_empty());
}

/// `_` measures cells as drawn: a long date `fmtstr` counts, not the raw date.
#[tokio::test(flavor = "multi_thread")]
async fn resize_col_max_measures_display_format() {
    let mut h = csv(b"d\n2024-01-02\n").await;
    h.keys("@").await;
    h.ex("fmtstr %Y-%m-%d %A %B %Y-%m-%d %A %B %Y").await;
    let width = |h: &Harness| h.app.sheets.active().state.widths[0];
    assert_eq!(width(&h), 40, "{}", h.screen());
    h.keys("_").await;
    assert!(width(&h) > 40, "{}", width(&h));
}

/// S-61: `U` takes back a set width (`_`, `g_`, `z_`, `z-`, `:width`) and
/// the column measures again; `R` sets it again. An edit undoes on its own.
#[tokio::test(flavor = "multi_thread")]
async fn width_changes_undo_and_redo() {
    let a = "a".repeat(45);
    let mut h = csv(format!("x,n\n{a},1\n").as_bytes()).await;
    let widths = |h: &Harness| h.app.sheets.active().state.widths.clone();
    let default = widths(&h);
    h.keys("_").await;
    let full = widths(&h);
    assert!(full[0] > default[0], "{full:?}");
    h.keys("z -").await;
    assert_eq!(widths(&h)[0], full[0] / 2);
    h.ex("widths 7").await;
    assert_eq!(widths(&h), [7, 7]);
    h.keys("U").await;
    assert_eq!(widths(&h)[0], full[0] / 2);
    h.keys("U U").await;
    assert_eq!(widths(&h), default, "measured again");
    h.keys("R").await;
    assert_eq!(widths(&h), full);
    // a width change is its own undo step, apart from an edit
    h.prompt("l e <C-u>", "2").await;
    h.keys("U").await;
    assert_eq!(view_csv(&h), format!("x,n\n{a},1\n"));
    assert_eq!(widths(&h), full);
}
