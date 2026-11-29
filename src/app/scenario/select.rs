//! Selection: regex and expression selects, moving between selected rows, stats, undo.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn selection_covers_whole_view() {
    let mut h = Harness::new(5000).await;
    h.keys("g s").await;
    assert!(title(&h).contains("sel 5000"), "{}", title(&h));
    h.prompt("g u l |", "^name_49").await; // 49, 490-499, 4900-4999
    assert!(title(&h).contains("sel 111"), "{}", title(&h));
    h.keys("\"").await;
    assert!(title(&h).contains("row 1/111"), "{}", title(&h));
}

/// `zs` / `zu` are one `U` step each: the next `U` undoes what came before.
#[tokio::test(flavor = "multi_thread")]
async fn select_unselect_before_is_one_undo_step() {
    let mut h = csv(b"a\n1\n2\n3\n4\n").await;
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    h.keys("g s").await; // the selection lands before `zu` starts
    h.keys("G z u").await;
    assert_eq!(sel(&h), 1, "{}", status(&h));
    h.keys("U").await;
    assert_eq!(sel(&h), 4, "{}", status(&h));
    h.keys("U").await; // undoes `gs`
    assert_eq!(sel(&h), 0, "{}", status(&h));
    h.keys("g u").await;
    h.keys("G z s").await;
    assert_eq!(sel(&h), 3, "{}", status(&h));
    h.keys("U").await;
    assert_eq!(sel(&h), 0, "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn selection_stats_follow_selection_and_column() {
    let mut h = csv(b"id,name,amt\n1,a,1.5\n2,b,\n3,a,-4.25\n4,c,1000\n").await;
    assert_eq!(status(&h), "", "no hint line");
    h.keys("l l s s s").await;
    assert_eq!(status(&h), "sel 3 · sum -2.75 · avg -1.38 · min -4.25 · max 1.5");
    h.keys("h").await; // text column: count, distinct
    assert_eq!(status(&h), "sel 3 · count 3 · distinct 2");
    h.keys("j s").await;
    assert_eq!(status(&h), "sel 4 · count 4 · distinct 3");
    h.keys("g u").await;
    assert_eq!(status(&h), "", "no hint line");
}

/// S-41 A: `\\` unselects by regex on the cursor column, `g|` / `g\\` match
/// any visible column.
#[tokio::test(flavor = "multi_thread")]
async fn regex_select_any_column() {
    let mut h = csv(b"a,b\nX1,y\nz,x2\nq,q\n").await;
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    h.prompt("g |", "x").await;
    assert_eq!(sel(&h), 2, "{}", status(&h));
    h.prompt("\\", "1").await;
    assert_eq!(sel(&h), 1, "{}", status(&h));
    h.prompt("g |", "q").await;
    h.prompt("g \\", "2|q").await;
    assert_eq!(sel(&h), 0, "{}", status(&h));
    h.keys("-").await; // hidden columns don't match
    h.prompt("g |", "x1").await; // matches the hidden X1 only, ignoring case
    assert_eq!(sel(&h), 0, "{}", status(&h));
}

/// S-41 B: `z}` selects down to the next selected row, `z{` up to the
/// previous one; with none, a toast.
#[tokio::test(flavor = "multi_thread")]
async fn select_to_next_and_prev_selected() {
    let mut h = csv(b"n\nr0\nr1\nr2\nr3\nr4\nr5\nr6\n").await;
    let sel = |h: &Harness| h.app.sheets.active().view.selected.iter().copied().collect::<Vec<_>>();
    h.keys("5 j s").await; // r5 selected, cursor on r6
    h.keys("g g j z }").await;
    assert_eq!(sel(&h), [1, 2, 3, 4, 5], "{}", status(&h));
    h.keys("g u G z {").await;
    assert!(status(&h).contains("no selected row"), "{}", status(&h));
    h.keys("g g s G z {").await;
    assert_eq!(sel(&h).len(), 7, "{}", status(&h));
}
