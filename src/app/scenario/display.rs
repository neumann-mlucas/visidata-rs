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
    assert!(h.screen().contains("note: check me"), "{}", h.screen());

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
    let want = r#" 100│ ■ y                                                                                          ⠈
    │                                                                                    ⡀
    │
    │                                         ⢀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⡀                   ⠐
50.5│                                         ⢸           ⡇         ⠄
    │                                         ⠈⠉⠉⠉⠉⠉⠉⠉⠉⠉⠉⠉⠁
    │                                          ⡀
    │                               ⠠
   1│⡀         ⠠          ⠁
     1                                              x                                             10"#;
    assert_eq!(plot.join("\n"), want);
    h.keys("q g .").await;
    assert!(title(&h).contains("plot(x→yz)"), "{}", title(&h));
    assert!(h.screen().contains("z"), "{}", h.screen());
    h.prompt("q :", "plot x s").await;
    assert_eq!(status(&h), "plot: plot: s is str; needs numbers");
}

/// A plot of 200k rows is a few hundred binned rows (O(screen)).
#[tokio::test(flavor = "multi_thread")]
async fn a_plot_of_many_rows_stays_screen_sized() {
    let mut h = Harness::new(200_000).await;
    h.ex("plot id amt grp").await;
    let p = h.app.sheets.active();
    assert!(p.name.starts_with("plot(id→amt,grp)"), "{}", p.name);
    let rows = p.window().unwrap().height();
    assert!((100..=200).contains(&rows), "{rows} bins for a 100-column screen");
}

/// S-23 C2: `:hist` bars the cursor column; `:bar` draws a freq table.
#[tokio::test(flavor = "multi_thread")]
async fn hist_and_bar_sheets_draw_bars() {
    let mut h = csv(b"v,g\n1,a\n2,a\n2,b\n3,a\n9,c\n10,a\n").await;
    h.ex("hist 3").await;
    assert!(title(&h).contains("hist(v)"), "{}", title(&h));
    let screen = h.screen();
    let lines: Vec<&str> = screen.lines().collect();
    // (1,4] holds 1 2 2 3, (4,7] nothing, (7,10] 9 10
    let labels: Vec<&str> = lines[10].split_whitespace().collect();
    assert_eq!(labels, ["1–4", "4–7", "7–10"], "{screen}");
    let values: String = lines[9].chars().filter(char::is_ascii_digit).collect();
    assert_eq!(values, "42", "{screen}");
    h.prompt("q :", "bar").await;
    assert_eq!(status(&h), "bar: bar: needs a frequency table (F)");
    h.prompt("l F :", "bar").await;
    let screen = h.screen();
    let rows: Vec<String> = screen.lines().skip(1).take(3).map(|l| l.replace('█', "")).collect();
    assert_eq!(rows, ["a 4", "b 1", "c 1"], "{screen}");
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
    let out = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    h.ex(&format!("save {}", out.path().display())).await;
    let saved = std::fs::read_to_string(out.path()).unwrap();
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
        t.contains("[|sort_asc|sort ascending by current column|Column > Sort by > current column only > ascending > sort-asc"),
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
