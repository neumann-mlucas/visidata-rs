//! Column widths: `_` `g_` `z_` `z-`, `:width`, measuring and their undo.
//! Row heights (S-68): `v` `zv` `gzv`, `:height`.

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

/// The screen lines that hold `text`.
fn lines_with(h: &Harness, text: &str) -> Vec<usize> {
    h.screen().lines().enumerate().filter(|(_, l)| l.contains(text)).map(|(i, _)| i).collect()
}

/// `v` (S-68) wraps the cursor row's cells over 4 lines and pushes the rows
/// below down; other rows keep one line; `v` again and `U` go back.
#[tokio::test(flavor = "multi_thread")]
async fn v_wraps_the_cursor_row() {
    let mut h = csv(b"id,text\n1,alpha beta gamma delta\n2,two\n3,three\n").await;
    h.ex("widths 11").await;
    // line 0 is the title, line 1 the header
    assert_eq!(lines_with(&h, "two"), [3], "{}", h.screen());
    h.keys("v").await;
    assert_eq!(h.app.sheets.active().view.row_height, 4);
    assert_eq!(lines_with(&h, "alpha beta"), [2], "{}", h.screen());
    assert_eq!(lines_with(&h, "gamma delta"), [3], "{}", h.screen());
    assert_eq!(lines_with(&h, "two"), [6], "{}", h.screen());
    // the cursor moves: the row it leaves is one line again
    h.keys("j").await;
    assert_eq!(lines_with(&h, "two"), [3], "{}", h.screen());
    assert_eq!(lines_with(&h, "three"), [7], "{}", h.screen());
    h.keys("v").await;
    assert_eq!(lines_with(&h, "three"), [4], "{}", h.screen());
    h.keys("U").await;
    assert_eq!(h.app.sheets.active().view.row_height, 4);
    h.keys("g \"").await; // a copy keeps the height
    assert_eq!(h.app.sheets.active().view.row_height, 4);
}

/// `zv` and `:height` (S-68) set the height in lines; a line break in a
/// value starts a new line; text past the last line ends in the truncator.
#[tokio::test(flavor = "multi_thread")]
async fn height_prompt_and_line_breaks() {
    let mut h = csv(b"id,text\n1,\"one\ntwo\nthree\"\n2,x\n").await;
    h.ex("widths 6").await;
    h.prompt("z v", "2").await;
    assert_eq!(h.app.sheets.active().view.row_height, 2);
    assert_eq!(lines_with(&h, "one"), [2], "{}", h.screen());
    // the rest joins the last line, cut at the column's width
    assert_eq!(lines_with(&h, "two t"), [3], "{}", h.screen());
    assert!(lines_with(&h, "three").is_empty(), "{}", h.screen());
    h.prompt("z v", "0").await;
    assert!(status(&h).contains("not a height"), "{}", status(&h));
    h.ex("height 3").await;
    assert_eq!(lines_with(&h, "three"), [4], "{}", h.screen());
}

/// `gzv` (S-68) sets the height that shows the cursor row's cells whole.
#[tokio::test(flavor = "multi_thread")]
async fn gzv_fits_the_cursor_row() {
    let mut h = csv(b"id,text\n1,aaa bbb ccc ddd eee\n").await;
    h.ex("widths 7").await;
    h.keys("g z v").await;
    assert!(status(&h).contains("set height for all columns to 3"), "{}", status(&h));
    assert_eq!(h.app.sheets.active().view.row_height, 3, "{}", h.screen());
    assert_eq!(lines_with(&h, "eee"), [4], "{}", h.screen());
}

/// A tall cursor row (S-68) stays on screen at the bottom: the table scrolls
/// by the extra lines, and a click below it lands on the row drawn there.
#[tokio::test(flavor = "multi_thread")]
async fn tall_cursor_row_stays_on_screen() {
    let mut h = Harness::new(50).await;
    h.keys("v G").await;
    let screen = h.screen();
    assert!(screen.contains("name_50"), "{screen}");
    // the last row's 4 lines fit above the status line
    let at = lines_with(&h, "name_50")[0];
    assert!(at + 4 < screen.lines().count(), "{screen}");
    // lines below the header: the cursor row's 4, the row above it
    let v = &h.app.sheets.active().view;
    let data_rows = usize::from(h.app.sheet_area.height) - 1;
    let dy = at - 2;
    assert_eq!(crate::widget::row_at(v, true, data_rows, dy + 3), v.row_cursor);
    assert_eq!(crate::widget::row_at(v, true, data_rows, dy - 1), v.row_cursor - 1);
}

/// `disp_multiline_focus` off (S-68): every row takes the row height, as
/// VisiData's option; paging and clicks count tall rows.
#[tokio::test(flavor = "multi_thread")]
async fn every_row_tall_without_multiline_focus() {
    let mut h = csv(b"id,text\n1,one two three\n2,four five six\n3,seven\n").await;
    h.ex("widths 6").await;
    h.ex("set disp_multiline_focus false").await;
    h.keys("v").await;
    // both rows below the cursor wrap too
    assert_eq!(lines_with(&h, "five"), [7], "{}", h.screen());
    assert_eq!(lines_with(&h, "seven"), [10], "{}", h.screen());
    let v = &h.app.sheets.active().view;
    let data_rows = usize::from(h.app.sheet_area.height) - 1;
    assert_eq!(crate::widget::row_at(v, false, data_rows, 5), 1);
    assert_eq!(h.app.viewport_rows, data_rows / 4);
    h.ex("set disp_multiline_focus true").await;
    assert_eq!(lines_with(&h, "four"), [6], "{}", h.screen());
    assert!(lines_with(&h, "five").is_empty(), "{}", h.screen());
}

/// `zj` `zk` `gzj` `gzk` (S-68, VisiData scroll-cells-*): the cursor column's
/// tall cells scroll by lines; on one-line rows they fail.
#[tokio::test(flavor = "multi_thread")]
async fn zj_scrolls_tall_cells() {
    let mut h = csv(b"id,text\n1,\"alpha\nbravo\ncharlie\ndelta\necho\"\n").await;
    h.ex("widths 9").await;
    h.keys("l z j").await;
    assert!(status(&h).contains("rows are one line"), "{}", status(&h));
    h.ex("height 2").await;
    assert_eq!(lines_with(&h, "alpha"), [2], "{}", h.screen());
    h.keys("z j").await;
    assert_eq!(lines_with(&h, "bravo"), [2], "{}", h.screen());
    assert!(lines_with(&h, "alpha").is_empty(), "{}", h.screen());
    // no further than the cell's last lines
    h.keys("z j z j z j z j").await;
    assert_eq!(
        (lines_with(&h, "delta"), lines_with(&h, "echo")),
        (vec![2], vec![3]),
        "{}",
        h.screen()
    );
    h.keys("z k").await;
    assert_eq!(lines_with(&h, "charlie"), [2], "{}", h.screen());
    h.keys("g z k").await;
    assert_eq!(lines_with(&h, "alpha"), [2], "{}", h.screen());
    h.keys("g z j").await;
    assert_eq!(lines_with(&h, "delta"), [2], "{}", h.screen());
}
