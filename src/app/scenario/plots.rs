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

/// The ex line's text, with a prompt open.
fn typed(h: &Harness) -> String {
    h.app.input.as_ref().unwrap().1.text().to_string()
}

/// S-102 §4: `x` and `y` open the line with the range in view; a range typed
/// there shows; a bad one leaves the view.
#[tokio::test(flavor = "multi_thread")]
async fn x_and_y_set_the_ranges() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("x").await;
    assert_eq!(typed(&h), "resize-x-input 0 399");
    h.keys("<C-u>").await;
    h.type_("resize-x-input 100.5 200").await;
    let v = view(&h);
    assert_eq!(v.x, [100.5, 200.0]);
    let (lo, hi) = binned_x(&h);
    assert!((100.5..103.0).contains(&lo) && hi <= 200.0 && hi > 197.0, "{lo} {hi}");
    let [x, _, w, _] = v.cursor;
    assert!(near(x + w / 2.0, 150.25), "{:?}", v.cursor);
    h.keys("y").await;
    assert_eq!(typed(&h), "resize-y-input 0 99");
    h.keys("<Esc>").await;
    h.ex("resize-y-input -10 50").await;
    assert_eq!(view(&h).y, [-10.0, 50.0]);
    assert_eq!(view(&h).x, v.x);

    let old = view(&h);
    for (line, why) in [
        ("resize-x-input 5 5", "5 is not less than 5"),
        ("resize-x-input 9 5", "9 is not less than 5"),
        ("resize-x-input 9", "needs <min> <max>, separated by a space"),
        ("resize-x-input 1 2 3", "needs <min> <max>, separated by a space"),
        ("resize-x-input a 5", "not a number: a"),
        ("resize-y-input 1 inf", "not a number: inf"),
        ("resize-y-input nan 1", "not a number: nan"),
    ] {
        h.ex(line).await;
        assert!(status(&h).ends_with(why), "{line}: {}", status(&h));
        assert_eq!([view(&h).x, view(&h).y], [old.x, old.y], "{line}");
    }
}

/// S-102 §4: a date axis takes and suggests dates, a datetime axis times.
#[tokio::test(flavor = "multi_thread")]
async fn x_reads_dates_on_a_date_axis() {
    let mut rows = String::from("d,t,y\n");
    for i in 1..=28 {
        rows += &format!("2024-02-{i:02},2024-02-{i:02} 10:00:00,{i}\n");
    }
    let mut h = csv(rows.as_bytes()).await;
    h.ex("plot d y").await;
    h.keys("x").await;
    assert_eq!(typed(&h), "resize-x-input 2024-02-01 2024-02-28");
    h.keys("<Esc>").await;
    h.ex("resize-x-input 2024-02-05 2024-02-10").await;
    // days since 1970
    assert_eq!(view(&h).x, [19_758.0, 19_763.0]);
    let bins = h.app.sheets.active().window().unwrap().height();
    assert_eq!(bins, 6);
    for bad in ["5 9", "2024-02-31 2024-03-05", "2024-02-05 soon"] {
        h.ex(&format!("resize-x-input {bad}")).await;
        assert!(status(&h).contains("not a date: "), "{bad}: {}", status(&h));
        assert_eq!(view(&h).x, [19_758.0, 19_763.0]);
    }
    h.keys("q").await;

    h.ex("plot t y").await;
    h.keys("x").await;
    assert_eq!(typed(&h), "resize-x-input 2024-02-01T10:00:00 2024-02-28T10:00:00");
    h.keys("<Esc>").await;
    h.ex("resize-x-input 2024-02-05 2024-02-10T10:00").await;
    let v = view(&h);
    let days = (v.x[1] - v.x[0]) / (v.x[0] / 19_758.0);
    assert!(near(days, 5.0 + 10.0 / 24.0), "{days}");
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 6);
}

/// S-102 §4: `g_` fits y to the points of the x range in view, 5% more at
/// each end.
#[tokio::test(flavor = "multi_thread")]
async fn g_underscore_fits_y_to_the_points_in_view() {
    let mut rows = String::from("x,y\n");
    for i in 0..100 {
        rows += &format!("{i},{}\n", i * i);
    }
    let mut h = csv(rows.as_bytes()).await;
    h.keys("! l .").await;
    h.ex("resize-x-input 9.5 20.5").await;
    let y = view(&h).y;
    h.keys("g _").await;
    let v = view(&h);
    assert_ne!(v.y, y);
    assert_eq!(v.x, [9.5, 20.5]);
    assert!(near(v.y[0], 100.0 - 15.0) && near(v.y[1], 400.0 + 15.0), "{:?}", v.y);
    // no point there: y stays
    h.ex("resize-x-input 20.2 20.8").await;
    h.ex("zoom-all-y").await;
    assert!(status(&h).ends_with("no points in the x range in view"), "{}", status(&h));
    assert_eq!(view(&h).y, v.y);
}

/// S-102 §4: `z_` keeps one x unit as long as `ratio` y units.
#[tokio::test(flavor = "multi_thread")]
async fn set_aspect_holds_through_zoom_and_resize() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("z _").await;
    assert_eq!(typed(&h), "set-aspect 0");
    h.keys("<Esc>").await;
    let dots = (f64::from(h.app.viewport_cols) * 2.0, h.app.viewport_rows as f64 * 4.0);
    // y units per x unit, both on the screen
    let ratio = |h: &Harness| {
        let v = view(h);
        ((v.y[1] - v.y[0]) / dots.1) / ((v.x[1] - v.x[0]) / dots.0)
    };
    h.ex("set-aspect 2").await;
    assert!(near(ratio(&h), 2.0), "{}", ratio(&h));
    // it grew: all points are still in view
    let v = view(&h);
    assert!(v.x[0] <= 0.0 && v.x[1] >= 399.0 && v.y[0] <= 0.0 && v.y[1] >= 99.0);
    for keys in ["+", "l l l l l", "z z", "g _", "_", "<C-r>"] {
        h.keys(keys).await;
        assert!(near(ratio(&h), 2.0), "{keys}: {}", ratio(&h));
    }
    h.ex("resize-x-input 10 20").await;
    assert_eq!(view(&h).x, [10.0, 20.0]);
    assert!(near(ratio(&h), 2.0));
    h.ex("resize-y-input 10 20").await;
    assert_eq!(view(&h).y, [10.0, 20.0]);
    assert!(near(ratio(&h), 2.0));
    // the bins follow the x range it changed
    assert!(!view(&h).needs_bins(&PlotStyle::Points));
    h.ex("set-aspect -1").await;
    assert!(status(&h).ends_with("the ratio is 0 (off) or more"), "{}", status(&h));
    h.ex("set-aspect 0").await;
    h.ex("resize-y-input 0 90").await;
    assert_eq!(view(&h).y, [0.0, 90.0]);
    assert!(!near(ratio(&h), 2.0));
}

/// S-102 §4: `v` hides the axis labels and the legend; the points get the room.
#[tokio::test(flavor = "multi_thread")]
async fn v_hides_the_labels() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    let shown = h.screen();
    assert!(shown.contains("■ y") && shown.contains('│') && shown.contains("399"), "{shown}");
    h.keys("v").await;
    let bare = h.screen();
    assert!(!bare.contains("■ y") && !bare.contains('│') && !bare.contains("399"), "{bare}");
    h.ex("graph-grid").await;
    assert!(h.screen().contains('┊'), "{}", h.screen());
    h.ex("graph-grid").await;
    h.keys("v").await;
    assert_eq!(h.screen().lines().next(), shown.lines().next());
    assert!(h.screen().contains("■ y") && h.screen().contains('│'));
    h.ex("set disp_graph_labels false").await;
    assert!(!h.screen().contains("■ y"));
}

/// S-102 §4: a map draws both axes at one scale; `v` works there.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_refuses_the_axis_commands() {
    let mut h = csv(b"lon,lat\n-46,-23\n2,48\n").await;
    h.ex("map lon lat").await;
    let old = view(&h);
    for (keys, name) in [
        ("x", "resize-x-input"),
        ("y", "resize-y-input"),
        ("g _", "zoom-all-y"),
        ("z _", "set-aspect"),
        ("g x", "draw-refline-x"),
        ("g y", "draw-refline-y"),
        ("z x", "erase-refline-x"),
        ("z y", "erase-refline-y"),
        ("g z x", "erase-reflines-x"),
        ("g z y", "erase-reflines-y"),
    ] {
        h.keys(keys).await;
        assert!(h.app.input.is_none(), "{keys}");
        let want = format!("{name}: not on a map");
        assert!(status(&h).ends_with(&want), "{keys}: {}", status(&h));
    }
    h.ex("resize-x-input 0 10").await;
    assert!(status(&h).ends_with("not on a map"), "{}", status(&h));
    assert_eq!([view(&h).x, view(&h).y], [old.x, old.y]);
    h.keys("v").await;
    assert!(!h.app.theme.graph_labels);
}

/// S-102 §4: the shared keys keep their table meaning on a table, and a
/// macro holds the plot command with its text.
#[tokio::test(flavor = "multi_thread")]
async fn axis_keys_keep_their_table_meaning() {
    let mut h = wave(10).await;
    h.keys("v").await;
    assert!(h.app.theme.graph_labels && h.app.sheets.active().view.row_height > 1);
    h.keys("v x").await;
    assert_eq!(source(&h).window().unwrap().height(), 9);
    h.ex("resize-x-input 1 2").await;
    assert!(status(&h).ends_with("resize-x-input: only on a plot"), "{}", status(&h));
    h.keys("! l .").await;
    h.ex("resize-x-input 2 5").await;
    assert!(h.app.last_cmd.contains("resize-x-input"), "{}", h.app.last_cmd);
    h.ex("resize-x-input 1 9").await;
    h.ex("resize-x-input 3 4").await;
    h.ex("repeat-last").await;
    assert_eq!(view(&h).x, [3.0, 4.0]);
}

/// S-102 §5: `gs` `gt` `gu` `g<CR>` act on the source's rows in view.
#[tokio::test(flavor = "multi_thread")]
async fn g_and_a_row_key_act_on_the_rows_in_view() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    // the whole view: the last point is in it
    h.keys("g s").await;
    assert_eq!(source(&h).view.selected.len(), 400);
    h.keys("g u").await;
    assert_eq!(source(&h).view.selected.len(), 0);
    h.ex("resize-x-input 100 200").await;
    h.ex("resize-y-input 20 60").await;
    let want: Vec<u64> = (100..=200).filter(|i| (20..=60).contains(&((i * 7) % 100))).collect();
    let selected = |h: &Harness| source(h).view.selected.iter().collect::<Vec<u64>>();
    h.keys("g t").await;
    assert_eq!(selected(&h), want);
    let said = format!("toggled {} rows in {}", want.len(), source(&h).name);
    assert!(status(&h).starts_with(&said), "{}", status(&h));
    h.keys("g t").await;
    assert_eq!(selected(&h), Vec::<u64>::new());
    h.ex("select-visible").await;
    assert_eq!(selected(&h), want);
    h.keys("g <CR>").await;
    let s = h.app.sheets.active();
    assert!(s.name.starts_with("plot box: "), "{}", s.name);
    assert_eq!(s.window().unwrap().height(), want.len());
}

/// S-102 §5: `d` and `gd` delete rows of the source sheet, one undo step
/// each there; the plot bins again and keeps its view.
#[tokio::test(flavor = "multi_thread")]
async fn d_deletes_the_source_rows() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.ex("resize-x-input 99.5 200.5").await;
    let old = view(&h);
    let [[x0, x1], [y0, y1]] = old.box_ranges();
    let inside = |i: &u64| {
        let (x, y) = (*i as f64, ((i * 7) % 100) as f64);
        x >= x0 && x <= x1 && y >= y0 && y <= y1
    };
    let n = (0..400).filter(inside).count();
    assert!(n > 0);
    h.keys("d").await;
    let said = format!("deleted {n} row{} in {}", if n == 1 { "" } else { "s" }, source(&h).name);
    assert!(status(&h).starts_with(&said), "{} / {said}", status(&h));
    let rows = |h: &Harness| source(h).view_plan().collect().unwrap().height();
    assert_eq!(rows(&h), 400 - n);
    assert_eq!([view(&h).x, view(&h).y, view(&h).box_ranges()[0]], [old.x, old.y, [x0, x1]]);
    h.keys("d").await;
    assert!(status(&h).ends_with("no rows there"), "{}", status(&h));
    h.keys("g d").await;
    assert_eq!(rows(&h), 299);
    assert_eq!([view(&h).x, view(&h).y], [old.x, old.y]);
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 0);
    // `U` on the plot leaves the source alone
    h.keys("U").await;
    assert_eq!(rows(&h), 299);
    h.keys("_").await;
    assert_eq!(view(&h).x, [0.0, 399.0]);
    h.keys("q").await;
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 299);
    h.keys("U").await;
    assert_eq!(rows(&h), 400 - n);
    h.keys("U").await;
    assert_eq!(rows(&h), 400);
}

/// S-102 §5: a derived source refuses the delete; a closed one, all of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_needs_an_open_editable_source() {
    let mut h = wave(40).await;
    h.keys("l F").await;
    let freq = h.app.sheets.active().id;
    h.ex("plot y count").await;
    for keys in ["d", "g d"] {
        h.keys(keys).await;
        assert!(status(&h).contains("read-only: "), "{keys}: {}", status(&h));
    }
    let plot = h.app.sheets.active().id;
    assert!(h.app.sheets.switch_to(freq) && h.app.sheets.close() && h.app.sheets.switch_to(plot));
    for keys in ["s", "g s", "d", "g d", "<CR>", "g <CR>"] {
        h.keys(keys).await;
        assert!(status(&h).ends_with("plot: its sheet was closed"), "{keys}: {}", status(&h));
    }
}

/// S-102 §7: `gx` `gy` draw reference lines, `zx` `zy` erase the ones at a
/// value, `gzx` `gzy` all; they stay through every change of the view.
#[tokio::test(flavor = "multi_thread")]
async fn reference_lines_are_drawn_and_erased() {
    let mut h = wave(400).await;
    h.keys("! l .").await;
    h.keys("z x").await;
    assert!(status(&h).ends_with("erase-refline-x: no reference lines"), "{}", status(&h));
    h.keys("g x").await;
    assert_eq!(typed(&h), "draw-refline-x 199.5");
    h.keys("<CR>").await;
    h.ex("draw-refline-x 100.123456 9999 100.123456").await;
    h.keys("g y").await;
    assert_eq!(typed(&h), "draw-refline-y 49.5");
    h.keys("<C-u>").await;
    h.type_("draw-refline-y 10 -20").await;
    let want = [vec![199.5, 100.123456, 9999.0], vec![10.0, -20.0]];
    assert_eq!(view(&h).reflines, want);
    h.ex("draw-refline-x 5 soon").await;
    assert!(status(&h).ends_with("not a number: soon"), "{}", status(&h));
    for keys in ["+", "z z", "_", "<C-r>", "-", "g d"] {
        h.keys(keys).await;
        assert_eq!(view(&h).reflines, want, "{keys}");
    }
    h.keys("z x").await;
    assert_eq!(typed(&h), "erase-refline-x 199.5");
    h.keys("<CR>").await;
    h.keys("z x").await;
    assert_eq!(typed(&h), "erase-refline-x 100.123456");
    h.keys("<CR>").await;
    assert_eq!(view(&h).reflines[0], [9999.0]);
    h.ex("erase-refline-y 7 10 8").await;
    assert!(status(&h).ends_with("no reference line at 7 8"), "{}", status(&h));
    assert_eq!(view(&h).reflines[1], [-20.0]);
    h.keys("g z y").await;
    assert_eq!(view(&h).reflines, [vec![9999.0], vec![]]);
    h.keys("g z x").await;
    assert!(view(&h).reflines.iter().all(Vec::is_empty));
}

/// S-102 §7: a line in view crosses the plot, under the points; one outside
/// it is not drawn.
#[tokio::test(flavor = "multi_thread")]
async fn a_reference_line_crosses_the_plot() {
    let mut h = csv(b"x,y\n0,0\n100,100\n").await;
    h.keys("! l .").await;
    let dots = |h: &Harness| {
        let s = h.screen();
        s.chars().filter(|c| ('\u{2801}'..='\u{28ff}').contains(c)).count()
    };
    let bare = dots(&h);
    h.ex("draw-refline-x 101 -1").await;
    h.ex("draw-refline-y 101").await;
    assert_eq!(dots(&h), bare);
    h.ex("draw-refline-y 25").await;
    let across = dots(&h) - bare;
    assert!(across >= 60, "{across}: {}", h.screen());
    h.ex("draw-refline-x 25").await;
    assert!(dots(&h) - bare > across + 5, "{}", h.screen());
}

/// S-102 §7: on a date axis a line takes and suggests dates, with every
/// digit of a time, so `zx` finds it.
#[tokio::test(flavor = "multi_thread")]
async fn reference_lines_read_dates() {
    let mut h =
        csv(b"d,t,y\n2024-02-01,2024-02-01 10:00:00.5,1\n2024-02-21,2024-02-21 10:00:00.5,2\n")
            .await;
    for (x, middle) in [("d", "2024-02-11"), ("t", "2024-02-11T10:00:00")] {
        h.ex(&format!("plot {x} y")).await;
        h.keys("g x").await;
        assert_eq!(typed(&h), format!("draw-refline-x {middle}"));
        h.keys("<CR>").await;
        h.ex("draw-refline-x 2024-02-05").await;
        assert_eq!(view(&h).reflines[0].len(), 2);
        h.ex("draw-refline-x 5").await;
        assert!(status(&h).ends_with("not a date: 5"), "{}", status(&h));
        for left in [1, 0] {
            h.keys("z x").await;
            h.keys("<CR>").await;
            assert_eq!(view(&h).reflines[0].len(), left, "{x}: {}", status(&h));
        }
        h.keys("q").await;
    }
}
