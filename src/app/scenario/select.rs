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

/// A select or `:uniform` that fails or finds nothing makes no `U` step; one
/// that lands makes one, and `U` takes it back.
#[tokio::test(flavor = "multi_thread")]
async fn failed_or_empty_select_makes_no_undo_step() {
    let mut h = csv(b"a,b\n1,x\n2,y\n").await;
    let mark = |h: &Harness| h.app.sheets.active().undo_mark();
    let start = mark(&h);
    h.prompt("|", "[").await;
    assert!(status(&h).starts_with("bad regex"), "{}", status(&h));
    h.ex("select nope = 1").await;
    h.prompt("|", "^9$").await;
    h.ex("uniform").await;
    assert_eq!(status(&h), "no uniform columns");
    assert_eq!(mark(&h), start, "{}", status(&h));
    h.prompt("|", "^2$").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    assert_ne!(mark(&h), start);
    h.keys("U").await;
    assert!(h.app.sheets.active().view.selected.is_empty());
    assert_eq!(mark(&h), start);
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
    assert!(status(&h).starts_with(" F freq"), "the first screen's hint: {}", status(&h));
    h.keys("l l s s s").await;
    assert_eq!(status(&h), "sel 3 · sum -2.75 · avg -1.38 · min -4.25 · max 1.5");
    h.keys("h").await; // text column: count, distinct
    assert_eq!(status(&h), "sel 3 · count 3 · distinct 2");
    h.keys("j s").await;
    assert_eq!(status(&h), "sel 4 · count 4 · distinct 3");
    h.keys("g u").await;
    assert!(status(&h).starts_with(" u unselect row"), "no stats: {}", status(&h));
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
    let sel = |h: &Harness| h.app.sheets.active().view.selected.iter().collect::<Vec<_>>();
    h.keys("5 j s").await; // r5 selected, cursor on r6
    h.keys("g g j z }").await;
    assert_eq!(sel(&h), [1, 2, 3, 4, 5], "{}", status(&h));
    h.keys("g u G z {").await;
    assert!(status(&h).contains("no selected row"), "{}", status(&h));
    h.keys("g g s G z {").await;
    assert_eq!(sel(&h).len(), 7, "{}", status(&h));
}

/// `:unselect`, `:stats` (the selection stats to the clipboard) and
/// `:dupsel` (a sheet of the selected rows), typed at the ex line.
#[tokio::test(flavor = "multi_thread")]
async fn unselect_stats_and_dupsel_from_the_ex_line() {
    use crate::clipboard::Clipboard;
    let mut h = csv(b"id,amt\n1,1.5\n2,2\n3,-4\n").await;
    let Clipboard::Memory(sink) = h.app.clipboard.clone() else {
        panic!("tests must use the memory sink");
    };
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    h.ex("stats").await;
    assert_eq!(status(&h), "stats: select rows first (and wait for the stats)");
    h.ex("dupsel").await;
    assert_eq!(status(&h), "dup: no rows selected");
    h.ex("select id >= 2").await;
    h.ex("unselect id = 3").await;
    assert_eq!(sel(&h), 1);
    h.keys("l").await; // amt
    h.ex("stats").await;
    assert_eq!(
        sink.lock().unwrap().first().map(String::as_str),
        Some("sel\tsum\tavg\tmin\tmax\n1\t2\t2\t2\t2\n")
    );
    h.ex("dupsel").await;
    assert_eq!(h.app.sheets.len(), 2);
    assert_eq!(view_csv(&h), "id,amt\n2,2.0\n");
}

/// S-68: `gt` `zt` `gzs` `gzu` `gzt` by position, `z,` `g,` `gz,` by value.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_toggle_after_and_equal_row_selects() {
    let mut h = csv(b"a,b\n1,x\n2,y\n1,x\n1,y\n").await;
    let sel = |h: &Harness| {
        let mut v: Vec<u64> = h.app.sheets.active().view.selected.iter().collect();
        v.sort();
        v
    };
    h.keys("s g t").await; // row 0 was selected: the rest now are
    assert_eq!(sel(&h), [1, 2, 3], "{}", status(&h));
    h.keys("j z t").await; // `s` moved down: cursor on row 2, rows 0 and 1 flip
    assert_eq!(sel(&h), [0, 2, 3], "{}", status(&h));
    h.keys("g z u").await; // from the cursor (row 2) down
    assert_eq!(sel(&h), [0], "{}", status(&h));
    h.keys("g z s").await;
    assert_eq!(sel(&h), [0, 2, 3], "{}", status(&h));
    h.keys("g z t").await;
    assert_eq!(sel(&h), [0], "{}", status(&h));
    h.keys("g u g g g ,").await; // rows equal to row 0 in a and b
    assert_eq!(sel(&h), [0, 2], "{}", status(&h));
    h.keys("g u g z ,").await;
    assert_eq!(sel(&h), [0, 2], "{}", status(&h));
    h.keys("g u z ,").await; // a = 1
    assert_eq!(sel(&h), [0, 2, 3], "{}", status(&h));
}

/// S-69: select-equal-selected selects rows sharing a selected row's value.
#[tokio::test(flavor = "multi_thread")]
async fn select_equal_selected_matches_selected_values() {
    let mut h = csv(b"k,v\na,1\nb,2\na,3\nc,4\nb,5\n").await;
    h.keys("s").await; // row a,1
    h.ex("select-equal-selected").await;
    let s = h.app.sheets.active();
    let mut sel: Vec<u64> = s.view.selected.iter().collect();
    sel.sort();
    assert_eq!(sel, [0, 2]);
    h.keys("s").await; // b,2 too: `s` moved the cursor down
    h.ex("select-equal-selected").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 4);
    h.keys("g u").await;
    h.ex("select-equal-selected").await;
    assert_eq!(status(&h), "no selected rows");
}

/// S-69: select-first on a freq sheet selects the parent's first row per bin.
#[tokio::test(flavor = "multi_thread")]
async fn select_first_selects_the_first_row_of_each_bin() {
    let mut h = csv(b"k,v\nb,1\na,2\nb,3\na,4\nc,5\n").await;
    h.keys("F").await;
    h.ex("select-first").await;
    assert_eq!(
        status(&h),
        "selected 3 rows in ".to_string() + &h.app.sheets.iter().next().unwrap().name
    );
    h.keys("q").await;
    let mut sel: Vec<u64> = h.app.sheets.active().view.selected.iter().collect();
    sel.sort();
    assert_eq!(sel, [0, 1, 4]);
    h.ex("select-first").await;
    assert_eq!(status(&h), "select-first: only on a frequency sheet");
}

/// Arithmetic on a list column (`addcol-window`) is an error, not a
/// Polars panic: the filter and the select refuse it.
#[tokio::test(flavor = "multi_thread")]
async fn arithmetic_on_a_list_column_is_refused() {
    let mut h = csv(b"k\n1\n2\n3\n").await;
    h.ex("addcol-window 1 1").await;
    h.ex("filter-expr k_window + 1 > 0").await;
    h.ex("select k_window + 1 > 0").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "{}", h.screen());
}

/// A list column refuses a type other than its length, and stays a list.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_column_takes_only_the_length_type() {
    let mut h = csv(b"k\n1\n2\n").await;
    h.ex("addcol-window 1 0").await;
    for t in ["int", "currency", "decimal"] {
        h.ex(&format!("type {t}")).await;
        assert!(h.app.sheets.active().view_plan().collect().is_ok(), "{t}: {}", h.screen());
        assert!(h.screen().contains("only the length type"), "{t}: {}", h.screen());
    }
}

/// A select job's row ids land only if the rows didn't change meanwhile: a
/// reload that lands first renumbers them (the old ids name other rows).
#[tokio::test(flavor = "multi_thread")]
async fn select_landing_after_a_reload_is_dropped() {
    let mut h = csv(b"a\n1\n2\n").await;
    h.app.dispatch(Action::SelectAll);
    h.app.sheets.active_mut().invalidate(crate::sheet::Reason::Plan);
    h.app.spawn_materialize();
    h.pump().await;
    assert!(h.app.sheets.active().view.selected.is_empty());
    assert!(status(&h).starts_with("select: the rows changed"), "{}", status(&h));
    h.keys("g s").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 2);
}

fn selected(h: &Harness) -> Vec<u64> {
    h.app.sheets.active().view.selected.iter().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn select_random_adds_to_the_selection() {
    let mut h = csv(b"a\n1\n2\n3\n4\n5\n").await;
    h.keys("s").await;
    h.ex("select-random 0").await;
    assert_eq!(status(&h), "selected 0 random rows");
    assert_eq!(selected(&h), [0]);
    h.ex("select-random 3").await;
    let sel = selected(&h);
    assert!(sel.contains(&0) && (3..=4).contains(&sel.len()), "{sel:?}");
    h.ex("select-random 99").await;
    assert_eq!(selected(&h).len(), 5);
    h.ex("select-random x").await;
    assert!(status(&h).contains(":select-random <n>"), "{}", status(&h));
}

/// The sample keeps its rows through a refresh of its parent.
#[tokio::test(flavor = "multi_thread")]
async fn random_rows_open_a_sample_that_stays() {
    let mut h = Harness::new(200).await;
    let name = h.app.sheets.active().name.clone();
    h.ex("random-rows 5").await;
    assert_eq!(h.app.sheets.active().name, format!("{name}_sample"));
    let before = view_csv(&h);
    assert_eq!(before.lines().count(), 6, "{before}");
    h.ex("refresh").await;
    assert_eq!(view_csv(&h), before);
    h.ex("random-rows 0").await;
    assert_eq!(status(&h), "random-rows: no rows");
}

/// Neighbours are those on screen, in the sort's order.
#[tokio::test(flavor = "multi_thread")]
async fn select_around_follows_the_view_order() {
    let mut h = csv(b"a\n3\n1\n5\n2\n4\n").await;
    h.ex("select-around-n 1").await;
    assert_eq!(status(&h), "no selected rows");
    h.keys("[").await;
    h.prompt("|", "^3$").await;
    h.ex("select-around-n 1").await;
    assert_eq!(status(&h), "selected 2 more rows");
    assert_eq!(selected(&h), [0, 3, 4]); // 3, 2, 4
}

#[tokio::test(flavor = "multi_thread")]
async fn select_duplicate_rows_by_row_or_key() {
    let mut h = csv(b"k,v\na,1\na,1\na,2\nb,1\n").await;
    h.ex("select-duplicate-rows").await;
    assert_eq!(selected(&h), [1]);
    h.keys("g u !").await;
    h.ex("select-duplicate-rows").await;
    assert_eq!(status(&h), "selected 2 repeated rows");
    assert_eq!(selected(&h), [1, 2]);
}

/// A null cell is no error; a hidden column is not looked at.
#[tokio::test(flavor = "multi_thread")]
async fn select_error_finds_failed_casts() {
    let mut h = csv(b"a,b\n1,x\ny,2\n,3\n4,5\n").await;
    h.ex("select-error").await;
    assert_eq!(status(&h), "selected 0 rows with a failed cast");
    h.keys("# l #").await;
    h.ex("select-error-col").await;
    assert_eq!(selected(&h), [0]);
    h.ex("select-error").await;
    assert_eq!(selected(&h), [0, 1]);
    h.keys("g u -").await; // hides b
    h.ex("select-error").await;
    assert_eq!(selected(&h), [1]);
}
