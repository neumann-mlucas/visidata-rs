//! What a sheet draws besides its cells: notes, panes, plots, bars, colors, help.

use super::*;

/// S-30 B: `zn` notes a cell (marker, sidebar), survives a restart, `zn`
/// again edits it, `:notes` lists them and `Enter` jumps; empty deletes.
#[tokio::test(flavor = "multi_thread")]
async fn cell_notes_mark_cells_persist_and_jump() {
    let mut h = csv(b"id,name\n1,alpha\n2,beta\n3,gamma\n").await;
    let path = h.app.sheets.active().source.path.clone().unwrap();
    let marked = |h: &Harness, row: usize| h.screen().lines().nth(row).unwrap().contains('•');
    h.prompt("l j z n", "check me").await;
    assert_eq!(status(&h), "note saved");
    assert!(marked(&h, 3) && !marked(&h, 2), "{}", h.screen());
    h.ex("sidebar cell").await;
    let screen = h.screen();
    let (_, note) = screen.split_once("│note ").unwrap_or_else(|| panic!("{screen}"));
    assert!(note.contains("│check me"), "{screen}");

    // a new vdrs on the same file sees it
    let loaded = crate::reader::open(path.as_os_str(), None).unwrap();
    let mut again = Harness::with_source(loaded, tempfile::NamedTempFile::new().unwrap()).await;
    assert!(marked(&again, 3), "{}", again.screen());
    again.keys("l j z n").await;
    assert!(status(&again).ends_with("check me"), "{}", status(&again));
    again.prompt("<Esc> g g :", "notes").await;
    assert!(title(&again).contains("› notes "), "{}", title(&again));
    let t = csv_text(again.app.sheets.active(), b'|');
    assert!(t.contains("2|id 1|name|check me|false|"), "{t}");
    again.keys("<CR>").await;
    assert!(
        title(&again).contains("name 2/2") && title(&again).contains("row 2/3"),
        "{}",
        title(&again)
    );
    again.ex("note").await;
    assert_eq!(status(&again), "note deleted");
    assert!(!marked(&again, 3), "{}", again.screen());
}

/// S-23 B: `Z` splits (the sheet under this one in the other pane), `Tab`
/// moves focus, keys move only the focused pane, `gTab` swaps, `gZ` and a
/// pane's last `q` go back to one.
#[tokio::test(flavor = "multi_thread")]
async fn split_panes_focus_swap_and_close() {
    let mut h = Harness::new(30).await;
    let titles = |h: &Harness| {
        h.screen()
            .lines()
            .filter(|l| l.contains(" row "))
            .map(|l| l.replace(',', ""))
            .collect::<Vec<_>>()
    };
    h.keys("l l F").await; // freq(grp) on top of the base sheet
    h.keys("Z").await;
    let t = titles(&h);
    assert_eq!(t.len(), 2, "{}", h.screen());
    assert!(t[0].contains("freq(grp)") && t[1].contains("row 1/30"), "{t:?}");
    h.keys("j").await;
    let t = titles(&h);
    assert!(t[0].contains("row 2/7") && t[1].contains("row 1/30"), "{t:?}");
    let active = |h: &Harness| h.app.sheets.active().name.clone();
    h.keys("<Tab> j j").await; // focus the base sheet, below
    assert!(!active(&h).contains("freq"), "{}", active(&h));
    let t = titles(&h);
    assert!(t[0].contains("row 2/7") && t[1].contains("row 3/30"), "{t:?}");
    h.prompt("g z |", "^3$").await; // grp 3: 4 rows
    h.keys("<Tab>").await;
    assert!(active(&h).contains("freq(grp)"), "{}", active(&h));
    assert!(titles(&h)[1].contains("/4 "), "{}", h.screen());
    h.keys("g <Tab>").await; // freq goes to the bottom, still focused
    let t = titles(&h);
    assert!(t[0].contains("/4 ") && t[1].contains("freq(grp)"), "{t:?}");
    h.keys("g Z").await;
    assert_eq!(titles(&h).len(), 1, "{}", h.screen());
    h.keys("Z q").await; // freq popped: the base was the other pane
    assert_eq!(titles(&h).len(), 1, "{}", h.screen());
    assert!(!active(&h).contains("freq"), "{}", active(&h));
}

/// S-65 §3.2: the display options apply at once through `:set`:
/// `disp_date_fmt`, `default_width`, `disp_truncator`, `disp_splitwin_pct`
/// (`zZ`, S-68) and `scroll_incr`.
#[tokio::test(flavor = "multi_thread")]
async fn display_options_apply_live() {
    let long = "x".repeat(60);
    let mut h = csv(format!("day,text\n2024-01-31,{long}\n2024-02-01,b\n").as_bytes()).await;
    let row = |h: &Harness| h.screen().lines().nth(2).unwrap().to_string();
    assert!(row(&h).contains("2024-01-31"), "{}", h.screen());
    // autosize stops at 40, then the cut cell ends in `…`
    assert!(row(&h).contains(&format!("{}…", "x".repeat(39))), "{}", row(&h));
    h.ex("set disp_date_fmt %b %d, %Y").await;
    assert_eq!(status(&h), "disp_date_fmt=%b %d, %Y");
    assert!(row(&h).contains("Jan 31, 2024"), "{}", h.screen());
    h.ex("set default_width 10").await;
    h.ex("set disp_truncator >").await;
    assert!(row(&h).contains(&format!("{}>", "x".repeat(9))), "{}", row(&h));
    assert!(!row(&h).contains(&"x".repeat(10)), "{}", row(&h));
    // a column's own format still wins over disp_date_fmt
    h.prompt(":", "fmtstr %Y").await;
    assert!(row(&h).starts_with("2024 "), "{}", h.screen());

    // the second pane takes disp_splitwin_pct of the screen; 0: half
    let mut h = Harness::new(30).await;
    h.keys("l l F").await;
    h.prompt("z Z", "25").await; // VisiData's splitwin-input: the ex line holds `:set`
    assert_eq!(status(&h), "disp_splitwin_pct=25");
    h.keys("Z").await;
    let titles: Vec<usize> = (h.screen().lines().enumerate())
        .filter(|(_, l)| l.contains(" row "))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(titles.len(), 2, "{}", h.screen());
    let (first, second) = (titles[1] - titles[0], 12 - titles[1] - 1);
    assert!(first > second, "{}", h.screen());
    h.keys("g Z").await;

    // the wheel moves scroll_incr rows, whatever its sign
    use crate::key::{Mouse, MouseKind};
    h.keys("q").await;
    h.ex("set scroll_incr -5").await;
    h.app.on_mouse(Mouse { kind: MouseKind::ScrollDown, column: 1, row: 5 });
    h.pump().await;
    assert!(title(&h).contains("row 6/30"), "{}", title(&h));
}

/// S-23 C1: `.` needs a numeric key column (VisiData's messages), then plots
/// the cursor column; `g.` every numeric one; `:plot` names them.
#[tokio::test(flavor = "multi_thread")]
async fn plots_draw_binned_series_against_the_key_column() {
    let mut h = csv(b"x,y,z,s\n1,1,10,a\n2,4,8,b\n3,9,6,c\n4,16,4,d\n5,25,2,e\n6,36,0,f\n7,49,1,g\n8,64,3,h\n9,81,5,i\n10,100,7,j\n").await;
    h.keys("l .").await;
    assert_eq!(status(&h), "no key columns; press `!` on a numeric column to set x-axis");
    h.keys("l l l ! .").await;
    assert_eq!(status(&h), "no numeric key column; set type with `#` `%` or `@`");
    h.keys("! 0 ! l .").await;
    assert!(title(&h).contains("plot(x→y)"), "{}", title(&h));
    // y = x²: braille cells, axes from the data, the legend top left, the
    // cursor box (an eighth of each range) in the middle
    let screen = h.screen();
    let plot: Vec<&str> = screen.lines().skip(1).take(10).collect();
    let want = r#" 100│ ■ 1:y                                                                                        ⠈
    │                                                                                    ⡀
    │
    │                                         ⢀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⡀                   ⠐
50.5│                                         ⢸           ⡇         ⠄
    │                                         ⠈⠉⠉⠉⠉⠉⠉⠉⠉⠉⠉⢉⠁
    │                                          ⡀
    │                               ⠠
   1│⡀         ⠠          ⠁
     1                                              x                                             10"#;
    assert_eq!(plot.join("\n"), want);
    h.keys("q g .").await;
    assert!(title(&h).contains("plot(x→yz)"), "{}", title(&h));
    assert!(h.screen().contains("z"), "{}", h.screen());
    h.prompt("q :", "plot x s").await;
    assert_eq!(status(&h), "plot: s is str; needs numbers");
}

/// A plot of 200k rows is a few hundred binned rows (O(screen)).
#[tokio::test(flavor = "multi_thread")]
async fn a_plot_of_many_rows_stays_screen_sized() {
    let mut h = Harness::new(200_000).await;
    h.ex("plot id amt,grp").await;
    let p = h.app.sheets.active();
    assert!(p.name.starts_with("plot(id→amt,grp)"), "{}", p.name);
    let rows = p.window().unwrap().height();
    assert!((100..=200).contains(&rows), "{rows} bins for a 100-column screen");
}

/// S-23 C2: `:bar` draws a freq table; a binned `F` (`numeric_binning`)
/// draws as a histogram, its ranges in order.
#[tokio::test(flavor = "multi_thread")]
async fn bar_draws_freq_tables_and_binned_histograms() {
    let mut h = csv(b"v,g\n1,a\n2,a\n2,b\n3,a\n9,c\n10,a\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 3").await;
    h.prompt("F :", "bar").await;
    let screen = h.screen();
    let rows: Vec<String> = (screen.lines().skip(1).take(3))
        .map(|l| l.replace('█', "").split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    // [1, 4) holds 1 2 2 3, [4, 7) nothing, [7, 10] 9 10
    assert_eq!(rows, ["1.00 - 4.00 4", "4.00 - 7.00 0", "7.00 - 10.00 2"], "{screen}");
    h.ex("set numeric_binning false").await;
    h.prompt("q q :", "bar").await;
    assert_eq!(status(&h), "bar: needs a frequency table (F), or :bar <x> <y>");
    h.prompt("l F :", "bar").await;
    let screen = h.screen();
    let rows: Vec<String> = screen.lines().skip(1).take(3).map(|l| l.replace('█', "")).collect();
    assert_eq!(rows, ["a 4", "b 1", "c 1"], "{screen}");
}

/// B18: zooming far out on a date or datetime plot draws, never panics:
/// an axis value past the dates chrono holds shows as a number.
#[tokio::test(flavor = "multi_thread")]
async fn plot_zoomed_far_out_on_dates_still_draws() {
    let mut rows = String::from("d,t,y\n");
    for i in 1..=28 {
        rows += &format!("2024-02-{i:02},2024-02-{i:02} 10:00:00,{i}\n");
    }
    for x in ["", "l "] {
        let mut h = csv(rows.as_bytes()).await;
        h.keys(&format!("{x}! l l .")).await;
        for _ in 0..80 {
            h.keys("-").await;
        }
        assert!(h.screen().contains('│'), "{}", h.screen());
    }
}

/// S-23 C3/C4: `+` zooms and bins again inside the view, `_` fits; `s` on
/// the plot selects the parent's rows in the cursor box, `Enter` opens them.
#[tokio::test(flavor = "multi_thread")]
async fn plot_zoom_bins_the_view_and_box_selects_parent_rows() {
    let mut rows = String::from("x,y\n");
    for i in 0..400 {
        rows += &format!("{i},{}\n", (i * 7) % 100);
    }
    let mut h = csv(rows.as_bytes()).await;
    h.keys("! l .").await;
    let view = |h: &Harness| h.app.sheets.active().state.plot.clone().unwrap();
    let full = view(&h).x;
    assert_eq!(full, [0.0, 399.0]);
    h.keys("+").await;
    let z = view(&h).x;
    assert!((z[1] - z[0] - 399.0 / 2.0).abs() < 1e-9, "{z:?}");
    // bins cover only what's in view
    let xs = h.app.sheets.active().window().unwrap().column("x").unwrap().f64().unwrap().clone();
    assert!(xs.min().unwrap() >= z[0] && xs.max().unwrap() <= z[1], "{z:?}");
    h.keys("_").await;
    assert_eq!(view(&h).x, full);
    h.keys("l L L k").await; // move right, wider, up
    let [x0, y0, w, hh] = view(&h).cursor;
    assert!(status(&h).starts_with(" box x "), "{}", status(&h));
    let want = (0..400)
        .filter(|i| {
            let (x, y) = (f64::from(*i), f64::from((i * 7) % 100));
            (x0..=x0 + w).contains(&x) && (y0..=y0 + hh).contains(&y)
        })
        .count();
    assert!(want > 0);
    h.keys("s").await;
    let parent = h.app.sheets.iter().next().unwrap();
    assert_eq!(parent.view.selected.len(), want);
    assert_eq!(status(&h), format!("selected {want} rows in {}", parent.name));
    h.keys("<CR>").await;
    assert!(title(&h).ends_with(&format!("/{want}")), "{}", title(&h));
    h.keys("q u").await;
    assert!(h.app.sheets.iter().next().unwrap().view.selected.is_empty());
}

/// S-71 §2: `:line` joins the bins, so two far points draw a line between
/// them where `:plot` draws two dots; the plot keys work on it.
#[tokio::test(flavor = "multi_thread")]
async fn line_plot_joins_the_bins() {
    let mut h = csv(b"x,y\n0,0\n100,100\n").await;
    // screen rows with a braille dot: a line crosses every row of the plot
    let rows = |h: &Harness| {
        let braille = |c: char| ('\u{2801}'..='\u{28ff}').contains(&c);
        h.screen().lines().filter(|l| l.chars().any(braille)).count()
    };
    h.ex("plot x y").await;
    let points = rows(&h);
    h.keys("q").await;
    h.ex("line x y").await;
    assert!(title(&h).contains("line(x→y)"), "{}", title(&h));
    assert!(points < 8 && rows(&h) >= 8, "{} vs {points}\n{}", rows(&h), h.screen());
    h.keys("+").await;
    assert!(title(&h).contains("line(x→y)"), "zoom keeps the style: {}", title(&h));
    h.prompt("q :", "line x").await;
    assert_eq!(status(&h), "missing y (usage: :line <x> <y,…> [by=<col,…>] [top=<n>])");
}

/// S-64: `:line-column` is `.` with a line: x is the key column.
#[tokio::test(flavor = "multi_thread")]
async fn line_column_plots_the_cursor_column_as_a_line() {
    let mut h = csv(b"x,y\n0,0\n100,100\n").await;
    h.keys("! l").await;
    h.ex("line-column").await;
    assert!(title(&h).contains("line(x→y)"), "{}", title(&h));
}

/// S-71 §3: `:map` draws the points over the coastlines, a legend entry per
/// group, most rows first; it refuses a column that isn't a latitude, and
/// `s` selects the rows in the cursor box.
#[tokio::test(flavor = "multi_thread")]
async fn map_draws_groups_over_the_world() {
    let mut h = csv(
        b"lon,lat,kind,n\n-46.6,-23.5,big,1\n-43.2,-22.9,big,2\n2.35,48.86,small,3\n139.7,35.7,big,400\n",
    )
    .await;
    h.ex("map lon n").await;
    assert_eq!(status(&h), "map: n is not a latitude (−90 to 90)");
    h.ex("map lon lat by=kind").await;
    assert!(title(&h).contains("map(lonlat)"), "{}", title(&h)); // `title` drops commas
    let screen = h.screen();
    let legend = screen.lines().find(|l| l.contains("■ 1:big")).unwrap_or_default();
    let (big, small) = (legend.find("■ 1:big"), legend.find("■ 2:small"));
    assert!(small.is_some() && big < small, "{screen}");
    let v = h.app.sheets.active().state.plot.clone().unwrap();
    // a dot spans the same degrees across and down
    let (cols, rows) = (f64::from(h.app.viewport_cols) * 2.0, h.app.viewport_rows as f64 * 4.0);
    let (dx, dy) = ((v.x[1] - v.x[0]) / cols, (v.y[1] - v.y[0]) / rows);
    assert!((dx - dy).abs() / dx < 1e-6, "{dx} {dy}");
    h.keys("_ s").await;
    let parent = h.app.sheets.iter().next().unwrap();
    let [x0, y0, w, hh] = v.cursor;
    let pts = [(-46.6, -23.5), (-43.2, -22.9), (2.35, 48.86), (139.7, 35.7)];
    let want = pts.iter().filter(|(x, y)| (x0..=x0 + w).contains(x) && (y0..=y0 + hh).contains(y));
    assert_eq!(parent.view.selected.len(), want.count());
}

/// S-71 §3: a map keeps every dot after a zoom and a fit, past the 1024
/// rows a sheet window holds.
#[tokio::test(flavor = "multi_thread")]
async fn map_keeps_every_dot_after_a_rebin() {
    let mut rows = String::from("lon,lat\n");
    for i in 0..60 {
        for j in 0..40 {
            rows += &format!("{},{}\n", -150 + i * 5, -60 + j * 3);
        }
    }
    let mut h = csv(rows.as_bytes()).await;
    h.ex("map lon lat").await;
    // (dots, rows): points that share a dot count together
    let seen = |h: &Harness| {
        let w = h.app.sheets.active().window().unwrap();
        let n = w.column(crate::sheet::MAP_COUNT).unwrap().u32().unwrap().sum().unwrap_or(0);
        (w.height(), n)
    };
    let (dots, rows) = seen(&h);
    assert!(dots > 1024 && rows == 2400, "{dots} {rows}");
    h.keys("_").await;
    assert_eq!(seen(&h), (dots, 2400), "a fit draws every point again");
}

/// S-71 §4: `:bar label value` draws a bar per row with the value's own
/// text (negative in the error color); two values draw grouped bars.
#[tokio::test(flavor = "multi_thread")]
async fn bar_columns_draw_a_bar_per_row() {
    let mut h = csv(b"name,a,b\nx,1.5,2\ny,-3,4\nz,6,1\n").await;
    h.ex("bar name a").await;
    assert!(title(&h).contains("bar(name→a)"), "{}", title(&h));
    let screen = h.screen();
    let row =
        |l: &str| screen.lines().find(|r| r.trim_start().starts_with(l)).unwrap_or("").to_string();
    assert!(row("y").contains("-3"), "{screen}");
    assert!(row("z").contains('6') && row("x").contains("1.5"), "{screen}");
    h.prompt("q :", "bar name a,b").await;
    let screen = h.screen();
    assert!(screen.contains("■ a") && screen.contains("■ b"), "{screen}");
    h.prompt("q :", "bar name").await;
    assert_eq!(
        status(&h),
        "missing y (usage: :bar [<x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]])"
    );
    h.prompt(":", "bar name nope").await;
    assert_eq!(status(&h), "bar: no column nope");
    h.prompt(":", "bar a a").await;
    assert_eq!(status(&h), "bar: a column appears twice");
}

/// S-71 §4: `agg=` groups the rows by the label:
/// a bar per label, biggest first; `count` takes a text column.
#[tokio::test(flavor = "multi_thread")]
async fn bar_with_an_aggregator_groups_by_the_label() {
    let mut h =
        csv(b"region,product,amount\nnorth,a,10\nnorth,b,5\nsouth,a,7\nsouth,a,9\neast,b,20\n")
            .await;
    h.ex("bar region amount agg=sum").await;
    assert!(title(&h).contains("bar(region→amount_sum)"), "{}", title(&h));
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.starts_with("region|amount_sum\neast|20.0\nsouth|16.0\nnorth|15.0"), "{t}");
    h.prompt("q :", "bar region product agg=count").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.contains("north|2.0") && t.contains("east|1.0"), "{t}");
    h.prompt("q :", "bar region product agg=sum").await;
    assert_eq!(status(&h), "bar: product is str; needs numbers");
}

/// `<CR>` on a bar opens the rows behind it: of the label in the sheet, and
/// for a frequency table's bar, of its value in the source.
#[tokio::test(flavor = "multi_thread")]
async fn enter_on_a_bar_opens_its_rows() {
    let mut h =
        csv(b"region,product,amount\nnorth,a,10\nnorth,b,5\nsouth,a,7\nsouth,a,9\n,b,20\n").await;
    let rows = |h: &Harness| csv_text(h.app.sheets.active(), b'|');
    h.ex("bar region amount agg=sum").await;
    h.keys("<CR>").await;
    assert_eq!(rows(&h), "region|product|amount\n|b|20\n");
    h.keys("q l l").await; // vertical bars? the keys of either kind move
    h.keys("j <CR>").await;
    assert_eq!(rows(&h), "region|product|amount\nsouth|a|7\nsouth|a|9\n");
    h.keys("q q F").await;
    h.ex("bar").await;
    h.keys("<CR>").await;
    assert_eq!(rows(&h), "region|product|amount\nnorth|a|10\nnorth|b|5\n");
    // two columns: one row of the table
    h.keys("q q q ! l ! g F").await;
    h.ex("bar").await;
    h.keys("<CR>").await;
    assert_eq!(rows(&h), "region|product|amount\nsouth|a|7\nsouth|a|9\n");
}

/// S-77 §4: `by=<group>` splits each y into a series per group value, most
/// rows first; past six values the rest share `other`. `.` takes a text key
/// column as the group, as VisiData's categorical keys.
#[tokio::test(flavor = "multi_thread")]
async fn plot_by_group_draws_a_series_per_value() {
    let mut body = String::from("day,shop,spent\n");
    for (d, shop, n) in [(1, "uber", 3), (2, "uber", 5), (1, "cafe", 2), (3, "uber", 1)] {
        body += &format!("{d},{shop},{n}\n");
    }
    body += "4,,9\n";
    let mut h = csv(body.as_bytes()).await;
    h.ex("plot day spent by=shop").await;
    let s = h.app.sheets.active();
    assert!(s.name.starts_with("plot(day→spent by shop)"), "{}", s.name);
    let series = s.state.plot.as_ref().unwrap().series.clone();
    assert_eq!(series, ["uber", "(blank)", "cafe"]);
    let screen = h.screen();
    assert!(screen.contains("uber") && screen.contains("(blank)"), "{screen}");
    // a series holds only its value's rows
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.lines().any(|l| l.starts_with("1.0|3.0|3.0|||2.0|2.0")), "{t}");
    h.prompt("q :", "line day spent by=day").await;
    assert_eq!(status(&h), "line: a column appears twice");
    h.prompt(":", "line day day").await;
    assert_eq!(status(&h), "line: day is both x and y");
    h.prompt(":", "plot day spent by=nope").await;
    assert_eq!(status(&h), "plot: no column nope");
    // the numeric key is x, the text key the group
    h.keys("! l !").await;
    h.keys("l .").await;
    let s = h.app.sheets.active();
    assert!(s.name.starts_with("plot(day→spent by shop)"), "{}", s.name);

    let mut body = String::from("x,g,y,z\n");
    for (i, g) in ["a", "b", "c", "d", "e", "f", "g", "h"].iter().enumerate() {
        for _ in 0..(10 - i) {
            body += &format!("{i},{g},1,2\n");
        }
    }
    let mut h = csv(body.as_bytes()).await;
    h.ex("line x y by=g").await;
    let series = h.app.sheets.active().state.plot.as_ref().unwrap().series.clone();
    assert_eq!(series, ["a", "b", "c", "d", "e", "f", "other"]);
    h.prompt("q :", "plot x y,z by=g").await;
    let series = h.app.sheets.active().state.plot.as_ref().unwrap().series.clone();
    assert_eq!(series.len(), 14);
    assert_eq!((series[0].as_str(), series[7].as_str()), ("y a", "z a"));
}

/// S-77 §4: `:bar label value by=<group>` sums each label's values per
/// group value (or the aggregator given): grouped bars named by the values.
#[tokio::test(flavor = "multi_thread")]
async fn bar_by_group_aggregates_per_label_and_value() {
    let mut h =
        csv(b"week,shop,spent\n1,uber,3\n1,uber,4\n1,cafe,2\n2,cafe,5\n2,uber,1\n2,cafe,1\n").await;
    h.ex("bar week spent by=shop").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    // equal row counts: the values in order; the weeks in order
    assert!(t.starts_with("week|cafe|uber\n1|2.0|7.0\n2|6.0|1.0"), "{t}");
    let screen = h.screen();
    assert!(screen.contains("■ cafe") && screen.contains("■ uber"), "{screen}");
    h.prompt("q :", "bar week spent agg=count by=shop").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.contains("1|1.0|2.0") && t.contains("2|2.0|1.0"), "{t}");
    h.prompt("q :", "bar week spent by=week").await;
    assert_eq!(status(&h), "bar: a column appears twice");
}

/// S-85: `by=` takes several columns, a group per combination of their
/// values, and `top=` sets how many groups get a series.
#[tokio::test(flavor = "multi_thread")]
async fn chart_groups_by_several_columns_with_a_series_limit() {
    let mut body = String::from("date,store,model,price,lon,lat\n");
    // (A, x1) and (B, x1) are the most frequent pairs
    let pairs = [("A", "x1", 4), ("B", "x1", 3), ("C", "x2", 2), ("A", "x2", 1)];
    for (i, (store, model, n)) in pairs.iter().enumerate() {
        for d in 0..*n {
            body += &format!("{d},{store},{model},{},{},{}\n", i * 10 + d, i * 10, i * 5);
        }
    }
    let mut h = csv(body.as_bytes()).await;
    h.ex("line date price by=store,model top=2").await;
    let s = h.app.sheets.active();
    assert!(s.name.starts_with("line(date→price by store, model)"), "{}", s.name);
    let series = s.state.plot.as_ref().unwrap().series.clone();
    assert_eq!(series, ["store=A, model=x1", "store=B, model=x1", "other"]);
    h.keys("q").await;
    h.ex("line date price top=3").await;
    assert_eq!(status(&h), "top needs by (usage: :line <x> <y,…> [by=<col,…>] [top=<n>])");
    h.ex("map lon lat by=store,model").await;
    let screen = h.screen();
    assert!(screen.contains("■ 1:store=A, model=x1"), "{screen}");
}

/// S-85: `:bar` no longer guesses its aggregator: a column named `sum` is a
/// column, and `agg=` must name an aggregator.
#[tokio::test(flavor = "multi_thread")]
async fn bar_takes_its_aggregator_by_name() {
    let mut h = csv(b"name,sum\nx,1\nx,5\ny,2\n").await;
    h.ex("bar name sum agg=mean").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.starts_with("name|sum_mean\nx|3.0\ny|2.0"), "{t}");
    h.prompt("q :", "bar name sum agg=bogus").await;
    assert_eq!(status(&h), "bar: unknown agg: bogus");
    h.prompt(":", "bar name sum mean").await;
    assert!(status(&h).starts_with("too many arguments: mean"), "{}", status(&h));
}

/// S-27 A: `:color` paints cells where the predicate holds; the colors
/// follow the rows through a sort, `U` drops the rule, a rename keeps it,
/// and the rule's column never reaches `:save`.
#[tokio::test(flavor = "multi_thread")]
async fn color_rules_paint_matching_cells_and_follow_the_rows() {
    use ratatui::style::Color;
    let mut h = csv(b"id,amount\n1,50\n2,150\n3,300\n").await;
    h.ex("color amount id >= 2 red").await;
    assert_eq!(fg_of(&h, "150"), Color::Red, "{}", h.screen());
    assert_eq!(fg_of(&h, "300"), Color::Red);
    assert_ne!(fg_of(&h, "50"), Color::Red);
    assert_ne!(fg_of(&h, "2"), Color::Red, "cell rule: other columns untouched");
    h.keys("l ] h").await; // amount desc: 300, 150, 50
    assert_eq!(first_cell(&h), "3", "{}", h.screen());
    assert_eq!(fg_of(&h, "150"), Color::Red);
    assert_ne!(fg_of(&h, "50"), Color::Red);
    // rename keeps the rule on its column
    h.prompt("l :", "rename amt").await;
    h.keys("h").await;
    assert_eq!(h.app.sheets.active().view.formats[0].column.as_deref(), Some("amt"));
    assert_eq!(fg_of(&h, "150"), Color::Red);
    h.ex("rename key").await;
    assert_eq!(status(&h), "a :color rule reads id; clear it (:nocolor) first");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    h.ex(&format!("save {}", out.display())).await;
    h.pump().await;
    let saved = std::fs::read_to_string(&out).unwrap();
    assert!(saved.starts_with("id,amt\n"), "{saved}");
    assert!(!saved.contains("__vdrs"), "{saved}");
    assert!(!csv_text(h.app.sheets.active(), b',').contains("__vdrs"));
    h.keys("U U U").await; // rename, sort, color
    assert!(h.app.sheets.active().view.formats.is_empty());
    assert_ne!(fg_of(&h, "150"), Color::Red);
}

/// S-27 A: `*` paints the whole row; a bad style or predicate is refused
/// with no undo step; `:nocolor` clears.
#[tokio::test(flavor = "multi_thread")]
async fn color_row_rules_bad_input_and_nocolor() {
    use ratatui::style::Color;
    let mut h = csv(b"id,amount\n1,50\n2,150\n").await;
    h.ex("color * amount > 100 bg=yellow").await;
    let screen = h.screen();
    let y = screen.lines().position(|l| l.contains("150")).unwrap() as u16;
    assert_eq!(h.term.backend().buffer()[(1, y)].bg, Color::Yellow);
    h.ex("color amount amount > 1 rouge").await;
    assert!(status(&h).contains("color: unknown color: rouge"), "{}", status(&h));
    h.ex("color amount nope > 1 red").await;
    assert!(status(&h).starts_with("color:"), "{}", status(&h));
    assert_eq!(h.app.sheets.active().view.formats.len(), 1);
    h.ex("nocolor").await;
    assert_eq!(status(&h), "1 color rule cleared");
    h.keys("U").await; // the refused ones left no undo step: the rule is back
    assert_eq!(h.app.sheets.active().view.formats.len(), 1);
}

/// S-69: `:color-cell-from-col` paints the cursor column's cells with the
/// style each row holds in another column, `:color-row-from-col` the rows;
/// a hidden style column still works, an empty or bad style paints nothing,
/// a rename of the style column keeps the rule, and a session replays it.
#[tokio::test(flavor = "multi_thread")]
async fn color_from_a_column_paints_each_row_its_own_style() {
    use ratatui::style::Color;
    // row 0 holds the cursor, which no rule paints
    let mut h = csv(b"id,amount,tint\n0,10,\n1,50,red\n2,150,\n3,300,nope\n4,400,bg=blue\n").await;
    h.keys("l").await;
    h.ex("color-cell-from-col tint").await;
    assert_eq!(h.app.sheets.active().view.formats[0].style, "@tint");
    assert_eq!(fg_of(&h, "50"), Color::Red, "{}", h.screen());
    assert_ne!(fg_of(&h, "150"), Color::Red);
    assert_ne!(fg_of(&h, "300"), Color::Red, "a bad style paints nothing");
    assert_ne!(fg_of(&h, "1"), Color::Red, "cell rule: other columns untouched");
    h.ex("color-cell-from-col nosuch").await;
    assert_eq!(status(&h), "color: no column: nosuch");
    h.ex("nocolor").await;
    h.ex("color-row-from-col tint").await;
    h.keys("l -").await; // hide the style column
    assert!(!h.screen().contains("tint"), "{}", h.screen());
    let screen = h.screen();
    let y = screen.lines().position(|l| l.contains("400")).unwrap() as u16;
    assert_eq!(h.term.backend().buffer()[(1, y)].bg, Color::Blue);
    assert_eq!(fg_of(&h, "1"), Color::Red, "a row rule paints every cell");
    // the rule follows a rename of its style column
    h.keys("g v").await;
    h.prompt("g l :", "rename shade").await;
    assert_eq!(h.app.sheets.active().view.formats[0].style, "@shade");
    assert_eq!(fg_of(&h, "1"), Color::Red);
    assert_eq!(
        Action::ColorFromCol { row: true, from: "shade".into() }.to_ex().as_deref(),
        Some("color-row-from-col shade")
    );
}

/// S-27 B: `:scale` runs low→high color over the column's range, `:databar`
/// fills a cell's width by its share; a text column is refused; `U` and
/// `:nocolor` remove them.
#[tokio::test(flavor = "multi_thread")]
async fn scale_and_databar_paint_by_the_columns_range() {
    use ratatui::style::Color;
    let mut h = csv(b"name,amount\na,10\nb,20\nc,30\nd,15\n").await;
    h.ex("scale amount white #ff0000").await;
    assert_eq!(h.app.sheets.active().view.scales[0].range, [10.0, 30.0]);
    assert_eq!(cell_at(&h, "30").bg, Color::Rgb(255, 0, 0), "{}", h.screen());
    assert_eq!(cell_at(&h, "20").bg, Color::Rgb(255, 128, 128));
    assert_eq!(cell_at(&h, "b").bg, cell_at(&h, "d").bg, "only the amount cells");
    h.keys("U").await;
    assert!(h.app.sheets.active().view.scales.is_empty());
    assert_ne!(cell_at(&h, "30").bg, Color::Rgb(255, 0, 0));
    h.ex("databar amount").await;
    let bar = Color::from(h.app.theme.num_fg);
    assert_eq!(cell_at(&h, "30").bg, bar, "the max fills the cell");
    assert_ne!(cell_at(&h, "10").bg, bar, "the min has no bar");
    h.ex("scale name").await;
    assert_eq!(status(&h), "scale: name is not numeric (str)");
    h.ex("nocolor amount").await;
    assert_eq!(status(&h), "1 color rule cleared");
    assert_ne!(cell_at(&h, "30").bg, bar);
}

/// S-26 A5, A7: `z<C-h>` lists the bindings; `<C-^>` swaps to the sheet
/// under this one.
#[tokio::test(flavor = "multi_thread")]
async fn help_sheet_jump_prev_and_the_refresh_guard() {
    let mut h = Harness::new(5).await;
    h.keys("z <C-h>").await;
    let s = h.app.sheets.active();
    assert_eq!(s.name, "help");
    let t = csv_text(s, b'|');
    assert!(t.contains("z <C-h>|help_commands|list the key bindings"), "{t}");
    assert!(t.contains("<C-^>|jump_prev|"), "{t}");
    assert!(
        t.contains("[|sort_asc|sort ascending by current column (replaces the sort)|Column > Sort by > current column only > ascending > sort-asc"),
        "{t}"
    );
    h.keys("q l l F").await; // freq(grp) on the base sheet
    let freq = h.app.sheets.active().name.clone();
    h.keys("<C-^>").await;
    assert_eq!(h.app.sheets.active().id, 0, "base sheet on top");
    h.keys("<C-^>").await;
    assert_eq!(h.app.sheets.active().name, freq);
    h.keys("q").await;
    h.keys("<C-^>").await;
    assert_eq!(status(&h), "no previous sheet");
}

/// S-26 A4: with `NO_COLOR` nothing on screen has a color; the cursor row
/// is reverse video. 256 colors: no RGB left.
#[tokio::test(flavor = "multi_thread")]
async fn no_color_and_256_color_frames() {
    use ratatui::style::{Color, Modifier};
    let mut h = Harness::new(5).await;
    h.ex("color * id = 2 red").await;
    h.app.color = crate::theme::ColorDepth::Ansi256;
    h.pump().await;
    let rgb = |c: Color| matches!(c, Color::Rgb(..));
    let buf = h.term.backend().buffer().clone();
    assert!(buf.content.iter().all(|c| !rgb(c.fg) && !rgb(c.bg)));
    h.app.color = crate::theme::ColorDepth::None;
    h.pump().await;
    let buf = h.term.backend().buffer();
    assert!(buf.content.iter().all(|c| c.fg == Color::Reset && c.bg == Color::Reset));
    assert!(buf[(1, 2)].modifier.contains(Modifier::REVERSED), "cursor row");
    let ruled = cell_at(&h, "name_2");
    assert!(ruled.modifier.contains(Modifier::REVERSED), ":color as reverse");
}

/// S-59: `disp_header_rule` draws `─` under the header and `┼` where the
/// pinned divider crosses it. The rule counts as header: the cursor stays
/// on screen at the end, and a click on the rule picks no row.
#[tokio::test(flavor = "multi_thread")]
async fn header_rule_sits_under_the_header() {
    use crate::key::{Mouse, MouseKind};
    let mut h = Harness::new(30).await;
    h.ex("set disp_header_rule true").await;
    let screen = h.screen();
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[1].trim_start().starts_with("id"), "{}", lines[1]);
    assert!(lines[2].chars().all(|c| c == '─'), "{}", lines[2]);
    assert!(lines[3].contains("name_1"), "{}", lines[3]);
    assert_eq!(h.app.viewport_rows, 12 - 2 - 2);
    let click = |row| Mouse { kind: MouseKind::Click, column: 1, row };
    h.app.on_mouse(click(4));
    h.pump().await;
    assert!(title(&h).contains("row 2/30"), "{}", title(&h));
    h.app.on_mouse(click(2));
    h.pump().await;
    assert!(title(&h).contains("row 2/30"), "a click on the rule keeps the row");
    h.keys("G").await;
    let screen = h.screen();
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[10].contains("name_30"), "{screen}");
    h.prompt("g g l :", "freeze").await;
    assert!(h.screen().lines().nth(2).unwrap().contains('┼'), "{}", h.screen());
    h.ex("set disp_header_rule false").await;
    assert!(h.screen().lines().nth(2).unwrap().contains("name_1"));
}

/// S-75: with values on both sides of 0 a data bar grows from 0: a negative
/// value's bar left of 0 in red, a positive one's right of 0.
#[tokio::test(flavor = "multi_thread")]
async fn databar_grows_from_zero_both_ways() {
    use ratatui::style::Color;
    let mut h = csv(b"name,amount\nc,0\na,-10\nb,10\n").await;
    h.ex("databar amount").await;
    let (red, blue) = (Color::from(h.app.theme.bool_false_fg), Color::from(h.app.theme.num_fg));
    let buf = h.term.backend().buffer().clone();
    let xs = |text: &str, color: Color| -> Vec<u16> {
        let y = (h.screen().lines().position(|l| l.split_whitespace().any(|w| w == text)))
            .unwrap_or_else(|| panic!("{text}:\n{}", h.screen())) as u16;
        (0..buf.area.width).filter(|&x| buf[(x, y)].bg == color).collect()
    };
    let (neg, pos) = (xs("-10", red), xs("10", blue));
    assert!(!neg.is_empty() && !pos.is_empty(), "{}", h.screen());
    assert!(neg.iter().max() < pos.iter().min(), "red left of 0, blue right: {neg:?} {pos:?}");
    assert!(xs("-10", blue).is_empty() && xs("10", red).is_empty());
    // again after an edit: the new range replaces the rule, no second layer
    h.keys("j j d").await;
    h.ex("databar amount").await;
    let scales = &h.app.sheets.active().view.scales;
    assert_eq!((scales.len(), scales[0].range), (1, [-10.0, 0.0]), "{}", h.screen());
}

/// S-75: `:graph-grid` draws a dotted grid with a label per tick on a plot,
/// and removes it again.
#[tokio::test(flavor = "multi_thread")]
async fn graph_grid_toggles_the_grid() {
    let mut h = Harness::new(300).await;
    h.ex("graph-grid").await;
    assert_eq!(status(&h), "graph-grid: only on a plot");
    h.ex("plot id amt").await;
    assert!(!h.screen().contains('┊'), "{}", h.screen());
    h.ex("graph-grid").await;
    assert!(h.app.theme.graph_grid);
    let screen = h.screen();
    assert!(screen.contains('┊') && screen.contains('┈'), "{screen}");
    assert!(screen.contains("200") && screen.contains("100"), "x ticks: {screen}");
    h.ex("graph-grid").await;
    assert!(!h.screen().contains('┊'), "{}", h.screen());
}

/// S-75: key columns lead, stay on screen as the rest scroll, and a `║`
/// follows them.
#[tokio::test(flavor = "multi_thread")]
async fn key_columns_stay_pinned_with_a_divider() {
    let mut h = Harness::new(5).await;
    h.keys("l !").await;
    assert!(h.screen().lines().nth(1).is_some_and(|l| l.contains('║')), "{}", h.screen());
    h.ex("widths 40").await;
    h.keys("g l").await;
    let screen = h.screen();
    let header = screen.lines().nth(1).unwrap_or_default();
    assert!(header.trim_start().starts_with("name") && header.contains("amt"), "{screen}");
    assert!(h.screen().contains("name_1"), "{}", h.screen());
}

/// S-86 §5: on 120 horizontal bars (10 rows), `j` moves the cursor bar and
/// the view follows it; `+` and `-` change how many bars fit, `_` fits them
/// again, `G` goes to the last bar. The status line names the cursor bar and
/// the bars in view.
#[tokio::test(flavor = "multi_thread")]
async fn bar_cursor_scrolls_and_zooms() {
    let mut rows = String::from("label,v\n");
    for i in 1..=120 {
        rows.push_str(&format!("b{i},{i}\n"));
    }
    let mut h = csv(rows.as_bytes()).await;
    h.keys("l #").await;
    h.ex("bar label v").await;
    // (cursor bar, first and last bar in view), 1-based, from the status line
    let at = |h: &Harness| -> (usize, usize, usize) {
        let st = status(h);
        let num = |after: &str, end: &str| -> usize {
            let t = &st[st.find(after).unwrap() + after.len()..];
            t[..t.find(end).unwrap()].parse().unwrap()
        };
        let head = &st[..st.find(" of 120 · bars").unwrap()];
        let cursor = head[head.rfind(" · ").unwrap() + " · ".len()..].parse().unwrap();
        (cursor, num("bars ", "–"), num("–", " of 120 · j k"))
    };
    let st = status(&h);
    assert!(st.starts_with(" b1 · 1.0 · 1 of 120 · bars 1–10 of 120 · j k move"), "{st}");
    for _ in 0..60 {
        h.keys("j").await;
    }
    let (c, a, b) = at(&h);
    assert!(c == 61 && b - a + 1 == 10 && (a..=b).contains(&c), "{}", status(&h));
    h.keys("+").await;
    let (c, a, b) = at(&h);
    assert!(b - a + 1 == 5 && (a..=b).contains(&c), "2 rows a bar: {}", status(&h));
    h.keys("-").await;
    let (c, a, b) = at(&h);
    assert!(b - a + 1 == 10 && (a..=b).contains(&c), "{}", status(&h));
    h.keys("+ _").await;
    let (_, a, b) = at(&h);
    assert_eq!(b - a + 1, 10, "fit again: {}", status(&h));
    h.keys("G").await;
    assert!(
        status(&h).starts_with(" b120 · 120.0 · 120 of 120 · bars 111–120 of 120"),
        "{}",
        status(&h)
    );
    assert!(h.screen().contains("b120"), "{}", h.screen());
}

/// S-86 §5: grouped bars stand upright; `l` and `g l` move along them.
#[tokio::test(flavor = "multi_thread")]
async fn grouped_bar_cursor_moves_with_h_and_l() {
    let mut rows = String::from("label,v,w\n");
    for i in 1..=120 {
        rows.push_str(&format!("b{i},{i},{}\n", 2 * i));
    }
    let mut h = csv(rows.as_bytes()).await;
    h.keys("l # l #").await;
    h.ex("bar label v,w").await;
    let st = status(&h);
    assert!(st.starts_with(" b1 · 1.0 · 2.0 · 1 of 120 · bars 1–33 of 120 · h l move"), "{st}");
    h.keys("l l").await;
    assert!(status(&h).starts_with(" b3 · 3.0 · 6.0 · 3 of 120"), "{}", status(&h));
    h.keys("g l").await;
    let st = status(&h);
    assert!(st.starts_with(" b120 · 120.0 · 240.0 · 120 of 120 · bars 88–120 of 120"), "{st}");
}

/// `disp_scroll_context` (VisiData's option, vim's `scrolloff`): rows kept on
/// screen above and below the cursor, except at the table's ends;
/// `:screen-top` and `:screen-bottom` (`H` `L` in the vim profile) stop that
/// far from the screen's edge.
#[tokio::test(flavor = "multi_thread")]
async fn scroll_context_keeps_rows_around_the_cursor() {
    let mut h = Harness::new(100).await;
    h.ex("set disp_scroll_context 2").await;
    let rows = h.app.viewport_rows;
    assert!(rows > 5, "{rows}");
    let at = |h: &Harness| {
        let v = &h.app.sheets.active().view;
        (v.row_cursor, v.row_offset)
    };
    for _ in 0..rows + 5 {
        h.keys("j").await;
        let (c, o) = at(&h);
        assert!(c + 2 < o + rows, "cursor {c} offset {o} rows {rows}");
    }
    for _ in 0..5 {
        h.keys("k").await;
        let (c, o) = at(&h);
        assert!(c >= o + 2, "cursor {c} offset {o}");
    }
    h.ex("screen-top").await;
    let (c, o) = at(&h);
    assert_eq!(c, o + 2);
    h.ex("screen-bottom").await;
    let (c, o) = at(&h);
    assert_eq!(c, o + rows - 3);
    // the ends: the cursor reaches the first and the last row, no scroll past them
    h.keys("G").await;
    assert_eq!(at(&h), (99, 100 - rows));
    h.ex("screen-bottom").await;
    assert_eq!(at(&h).0, 99);
    h.keys("g g").await;
    assert_eq!(at(&h), (0, 0));
    // a big value keeps the cursor in the middle
    h.ex("set disp_scroll_context 999").await;
    h.keys("4 0 j").await;
    let (c, o) = at(&h);
    assert_eq!(c - o, (rows - 1) / 2);
}

/// `disp_scroll_context` holds past the loaded window's edge (1024 rows):
/// the window moves before the context rows leave it.
#[tokio::test(flavor = "multi_thread")]
async fn scroll_context_holds_across_windows() {
    let mut h = Harness::new(3000).await;
    h.ex("set disp_scroll_context 3").await;
    let rows = h.app.viewport_rows;
    h.ex("go-row-number 1010").await;
    for _ in 0..25 {
        h.keys("j").await;
        let v = &h.app.sheets.active().view;
        let loaded = h.app.sheets.active().window().map_or(0, |w| w.height());
        assert!(v.row_cursor + 3 < v.row_offset + rows, "{v:?}");
        assert!(v.row_cursor + 3 < loaded, "cursor {} of {loaded}", v.row_cursor);
    }
    for _ in 0..25 {
        h.keys("k").await;
        let v = &h.app.sheets.active().view;
        assert!(v.row_cursor >= v.row_offset + 3, "{v:?}");
    }
}
