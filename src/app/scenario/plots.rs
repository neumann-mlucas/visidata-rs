//! Commands on a plot sheet (S-102): the view, its source rows, and what a
//! plot refuses.

use super::*;
use crate::sheet::PlotView;

/// `n` rows: `x` = 0…, `y` = 7x mod 100.
async fn wave(n: usize) -> Harness {
    let mut rows = String::from("x,y\n");
    for i in 0..n {
        rows += &format!("{i},{}\n", (i * 7) % 100);
    }
    csv(rows.as_bytes()).await
}

fn view(h: &Harness) -> PlotView {
    h.app.sheets.active().state.plot.clone().unwrap()
}

fn source(h: &Harness) -> &Sheet {
    h.app.sheets.iter().next().unwrap()
}

/// The lowest and highest x of the bins the plot holds.
fn binned_x(h: &Harness) -> (f64, f64) {
    let w = h.app.sheets.active().window().unwrap();
    let x = w.column("x").unwrap().f64().unwrap();
    (x.min().unwrap(), x.max().unwrap())
}

/// S-102 §2: `t` toggles the rows in the box, as on a table.
#[tokio::test(flavor = "multi_thread")]
async fn t_toggles_the_rows_in_the_box() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("L L t").await;
    let n = source(&h).view.selected.len();
    assert!(n > 0);
    assert!(status(&h).starts_with(&format!("toggled {n} rows in ")), "{}", status(&h));
    h.keys("t").await;
    assert_eq!(source(&h).view.selected.len(), 0);
}

/// S-102 §2: a move that pans the view bins the part it uncovers.
#[tokio::test(flavor = "multi_thread")]
async fn a_pan_past_the_bins_draws_the_points_there() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("+").await;
    h.keys("+").await;
    let old = view(&h).x;
    h.keys("8 l").await;
    let v = view(&h);
    assert!(v.x[0] > old[0], "{:?} {old:?}", v.x);
    let (lo, hi) = binned_x(&h);
    assert!(lo >= v.x[0] && hi <= v.x[1] && hi > v.x[1] - 2.0, "{lo} {hi} {:?}", v.x);
    // several moves before a job lands: the last view wins
    h.keys("h h h h h h h h h h").await;
    let v = view(&h);
    let (lo, hi) = binned_x(&h);
    assert!(lo >= v.x[0] && lo < v.x[0] + 2.0 && hi <= v.x[1], "{lo} {hi} {:?}", v.x);
    // a pan along y only needs no new bins
    let old = v.y;
    h.keys("9 k").await;
    assert!(view(&h).y[1] > old[1]);
    assert_eq!(view(&h).binned[0], view(&h).x);
}

/// S-102 §2: no default key reads or changes the hidden bin table.
#[tokio::test(flavor = "multi_thread")]
async fn no_default_key_changes_the_bin_table() {
    let mut h = wave(40).await;
    h.keys("! l .").await;
    let state = |h: &Harness| {
        let s = h.app.sheets.active();
        let v = &s.view;
        let names = s.window().unwrap().get_column_names_owned();
        format!(
            "{names:?} {} {:?} {:?} {:?} {:?}",
            v.selected.len(),
            v.keys,
            v.hidden,
            v.sort,
            v.width_set
        )
    };
    let (id, want) = (h.app.sheets.active().id, state(&h));
    for k in crate::keymap::default_keys() {
        let keys = k.chord.on.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(" ");
        // these leave the app, or the plot for good
        if matches!(
            k.chord.run[0],
            Action::Quit
                | Action::ForceQuit
                | Action::PopSheet
                | Action::ForcePopSheet
                | Action::QuitSheetFree
                | Action::Suspend
                | Action::OpenConfig
                | Action::JumpPrev
                | Action::JumpFirst
                | Action::JumpSheet { .. }
        ) {
            continue;
        }
        h.keys(&keys).await;
        h.keys("<Esc> <Esc>").await;
        while h.app.sheets.active().id != id && h.app.sheets.iter().count() > 2 {
            h.app.dispatch(Action::ForcePopSheet);
            h.pump().await;
        }
        assert_eq!(h.app.sheets.active().id, id, "{keys} left the plot");
        assert_eq!(state(&h), want, "{keys} changed the bins");
    }
    for (line, cmd) in [
        ("select-all", "select-all"),
        ("start-addcol-input", "addcol"),
        ("sort x", "sort"),
        ("derive z = x + 1", "derive"),
        ("describe", "describe"),
    ] {
        h.ex(line).await;
        let said = status(&h); // `m` still records: `● rec` before it
        assert!(said.ends_with(&format!("{cmd}: not on a plot")), "{said}");
        assert_eq!(state(&h), want, "{line}");
    }
    h.ex("1,3d").await;
    assert!(status(&h).ends_with("a plot has no row numbers"), "{}", status(&h));
}
