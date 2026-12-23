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

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * (1.0 + a.abs())
}

/// S-102 §3: the box moves by a cell and to an edge, and doubles and halves.
#[tokio::test(flavor = "multi_thread")]
async fn the_box_moves_by_cells_and_to_the_edges() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    let start = view(&h);
    let [x0, y0, w0, h0] = start.cursor;
    h.keys("z l z k").await;
    let [x1, y1, w, t] = view(&h).cursor;
    assert!(x1 > x0 && x1 - x0 < w0 / 2.0 && y1 > y0 && y1 - y0 < h0, "{x1} {y1}");
    assert_eq!([w, t], [w0, h0]);
    h.keys("z h z j").await;
    let c = view(&h).cursor;
    assert!(near(c[0], x0) && near(c[1], y0), "{c:?}");

    h.keys("g L g K").await;
    let c = view(&h).cursor;
    assert!(near(c[2], 2.0 * w0) && near(c[3], 2.0 * h0), "{c:?}");
    h.keys("g H g J").await;
    let c = view(&h).cursor;
    assert!(near(c[2], w0) && near(c[3], h0), "{c:?}");
    // halved for ever: one cell stays
    h.keys("g H g H g H g H g H g H g H g H g J g J g J g J g J g J").await;
    let c = view(&h).cursor;
    assert!(near(c[2], x1 - x0) && near(c[3], y1 - y0), "{c:?}");

    let edges = |h: &Harness| {
        let v = view(h);
        let [x, y, w, t] = v.cursor;
        [near(x, v.x[0]), near(x + w, v.x[1]), near(y, v.y[0]), near(y + t, v.y[1])]
    };
    for (left, bottom) in [("g h", "g j"), ("0", "G")] {
        h.keys(left).await;
        h.keys(bottom).await;
        assert_eq!(edges(&h), [true, false, true, false], "{left} {bottom}");
        h.keys("g l").await;
        h.keys("g g").await;
        assert_eq!(edges(&h), [false, true, false, true]);
    }
    h.ex("go-bottom").await;
    h.ex("go-leftmost").await;
    assert_eq!(edges(&h), [true, false, true, false]);
    // none of them moved the view
    assert_eq!([view(&h).x, view(&h).y], [start.x, start.y]);
    h.ex("go-right-small").await;
    assert!(!edges(&h)[0]);
}

/// S-102 §3: a page is one view height.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_f_and_ctrl_b_page_the_view() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("+").await;
    let old = view(&h);
    h.keys("<C-f>").await;
    let v = view(&h);
    assert!(near(v.y[1], old.y[0]) && near(v.cursor[1] - v.y[0], old.cursor[1] - old.y[0]));
    assert_eq!(v.x, old.x);
    h.keys("<C-b>").await;
    assert!(near(view(&h).y[0], old.y[0]));
}

/// S-102 §3: `<C-r>` bins the source's rows as they are now.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_r_bins_again_and_keeps_the_view() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("+").await;
    let old = view(&h);
    // a row's id is its x here: the left half of the view goes
    let mid = (old.x[0] + old.x[1]) / 2.0;
    assert!(binned_x(&h).0 < mid);
    let id = source(&h).id;
    let src = h.app.sheets.find_by_id_mut(id).unwrap();
    src.delete_rows((0..mid as u64).collect()).unwrap();
    h.keys("<C-r>").await;
    let v = view(&h);
    assert_eq!([v.x, v.y], [old.x, old.y]);
    assert_eq!(v.cursor, old.cursor);
    assert!(binned_x(&h).0 >= mid.floor(), "{:?} {mid}", binned_x(&h));
}

/// S-102: a plot's own commands say so elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn plot_commands_are_refused_on_a_table() {
    let mut h = wave(4).await;
    h.keys("g J").await;
    assert!(status(&h).ends_with("resize-cursor-halfheight: only on a plot"), "{}", status(&h));
}
