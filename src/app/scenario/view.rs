//! Rendering, moving, searching, prompts, jobs.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn title_shows_what_shapes_the_view_and_always_the_position() {
    let mut h = Harness::new(5000).await;
    assert!(!title(&h).contains("sel "), "{}", title(&h));
    h.keys("l [ s -").await; // s moves the cursor down
    let line = h.screen().lines().next().unwrap().to_string();
    assert!(line.trim_end().ends_with("row 2/5,000"), "{line}");
    for chip in ["sel 1", "hidden 1"] {
        assert!(line.contains(chip), "{chip}: {line}");
    }
    // One sort key shows as the header's arrow, not a chip; the kind not at all.
    assert!(!line.contains("sort") && !line.contains(" csv "), "{line}");
    assert_eq!(line.width(), 99, "the row block ends the bar: {line:?}");

    h.app.sheets.active_mut().name = "x".repeat(300);
    h.pump().await;
    let line = h.screen().lines().next().unwrap().to_string();
    assert!(line.contains("row 2/5,000") && line.contains('…'), "{line}");
    assert_eq!(line.width(), 99, "{line:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_work_spins_in_the_title_and_dims_stale_rows() {
    let mut h = Harness::new(3).await;
    h.app.busy.push(Job {
        id: 0,
        sheet_id: h.app.sheets.active().id,
        label: "x",
        started: std::time::Instant::now(),
        abort: tokio::spawn(async {}).abort_handle(),
        _kill: None,
        _stop: crate::stop::StopOnDrop::new().0,
    });
    h.app.working_since = Some(Instant::now() - Duration::from_secs(1));
    h.app.sheets.active_mut().begin_window();
    h.app.draw(&mut h.term).unwrap();
    assert!(title(&h).contains(|c| SPINNER.contains(&c)), "{}", title(&h));
    let buf = h.term.backend().buffer();
    assert!(buf[(1, 3)].modifier.contains(ratatui::style::Modifier::DIM));

    h.app.busy.clear();
    let s = h.app.sheets.active_mut();
    s.land_error(s.revision());
    h.app.draw(&mut h.term).unwrap();
    assert!(h.app.working_since.is_none());
    assert!(!title(&h).contains(|c| SPINNER.contains(&c)));
}

/// Nulls sort as VisiData's smallest value: first with `[`, last with `]`.
#[tokio::test(flavor = "multi_thread")]
async fn nulls_lead_ascending_and_trail_descending_sorts() {
    let mut h = csv(b"n,k\n2,a\n,b\n1,c\n3,d\n").await;
    h.keys("[").await;
    assert_eq!(view_csv(&h), "n,k\n,b\n1,c\n2,a\n3,d\n");
    h.keys("]").await;
    assert_eq!(view_csv(&h), "n,k\n3,d\n2,a\n1,c\n,b\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn csv_moves_into_memory_after_opening() {
    let mut h = Harness::new(5000).await;
    let path = h.app.sheets.active().source.path.clone().unwrap();
    std::fs::remove_file(path).unwrap();
    h.keys("G").await;
    assert!(title(&h).contains("row 5000/5000"), "{}", title(&h));
    assert!(h.app.toast.is_none(), "{:?}", h.app.toast);
    h.keys("]").await;
    assert_eq!(first_cell(&h), "5000", "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn columns_keep_their_width_while_scrolling() {
    let mut csv = b"id,note\n".to_vec();
    for i in 0..5000 {
        let note = if i >= 4900 { "x".repeat(30) } else { "y".into() };
        csv.extend(format!("{i},{note}\n").bytes());
    }
    let mut h = super::scenario::csv(&csv).await;
    let width = |h: &Harness| h.app.sheets.active().state.widths[1];
    h.keys("G").await;
    let wide = width(&h);
    assert!(wide >= 30, "{wide}");
    h.keys("g g").await;
    assert_eq!(width(&h), wide);
}

#[test]
fn grouped_digits() {
    assert_eq!(grouped(0), "0");
    assert_eq!(grouped(999), "999");
    assert_eq!(grouped(1000), "1,000");
    assert_eq!(grouped(1234567), "1,234,567");
}

#[tokio::test(flavor = "multi_thread")]
async fn navigate_search_filter_save_across_windows() {
    let mut h = Harness::new(5000).await; // 12 rows tall → 9 data rows per screen
    assert!(title(&h).contains("row 1/5000"), "{}", title(&h));

    h.keys("G").await;
    assert!(title(&h).contains("row 5000/5000"), "{}", title(&h));
    assert!(h.screen().contains("5000 name_5000"), "{}", h.screen());

    // :save writes every row of the view, not just the loaded window
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("all.csv");
    h.ex(&format!("w {}", out.display())).await;
    let saved = crate::reader::open(out.as_os_str(), None).unwrap();
    assert_eq!(saved.lazy.collect().unwrap().height(), 5000);

    h.keys("g g").await;
    assert!(title(&h).contains("row 1/5000"), "{}", title(&h));
    assert_eq!(first_cell(&h), "1");

    h.keys(&"<C-f> ".repeat(12)).await;
    assert!(title(&h).contains("row 109/5000"), "{}", title(&h));

    h.keys("]").await; // sort desc on id
    assert_eq!(first_cell(&h), "5000");
    h.ex("unsort").await;
    h.prompt("g g g /", "name_4999").await;
    assert!(title(&h).contains("row 4999/5000"), "{}", title(&h));

    h.keys("0 l l g z |").await; // filter grp
    h.type_("^3$").await;
    let want = (1..=5000).filter(|i| i % 7 == 3).count();
    assert!(title(&h).contains(&format!("row 1/{want}")), "{}", title(&h));
    h.keys("F").await;
    assert!(title(&h).contains("freq(grp)") && title(&h).ends_with("/1"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn key_col_keeps_cursor_on_column() {
    let mut h = Harness::new(10).await;
    h.keys("l l !").await; // key grp → moves to the front
    assert!(title(&h).contains("grp 1/4"), "{}", title(&h));
    h.keys("!").await; // unkey → back to its place
    assert!(title(&h).contains("grp 3/4"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn multiline_errors_show_first_line_only() {
    let mut h = Harness::new(3).await;
    h.app.toast = Some("materialize: boom\n\nResolved plan: …".into());
    h.pump().await;
    assert_eq!(status(&h), "materialize: boom");
}

#[tokio::test(flavor = "multi_thread")]
async fn wide_and_control_chars_render_on_one_line() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    tmp.write_all("k,v,z\n名前,\"a\nb\",end\nx\ty,q,end\n".as_bytes()).unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    let screen = h.screen();
    let rows: Vec<&str> = screen.lines().collect();
    assert!(rows[2].starts_with("名前") && rows[2].contains("a↵b"), "{screen}");
    assert!(rows[3].contains("x→y"), "{screen}");
    // `z` column starts at the same terminal column on both rows
    let col = |r: &str| r[..r.find("end").unwrap()].width();
    assert_eq!(col(rows[2]), col(rows[3]), "{screen}");
    h.keys("j").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn heavy_commands_run_in_background_and_report() {
    let mut h = Harness::new(3000).await;
    h.ex("pivot grp grp id agg=count").await; // job → pushes pivot sheet
    assert!(title(&h).contains("pivot(") && title(&h).contains("row 1/7"), "{}", title(&h));
    h.keys("q").await;
    // while a job runs the status bar says so
    h.app.on_key("g".parse().unwrap());
    h.app.on_key("s".parse().unwrap());
    h.app.draw(&mut h.term).unwrap();
    assert!(status(&h).starts_with("working: select all"), "{}", status(&h));
    h.pump().await;
    assert!(title(&h).contains("sel 3000"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn long_values_further_down_widen_their_column() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    let mut body = "k,v\n".to_string();
    for i in 0..200 {
        body += &format!("{i},{}\n", if i == 150 { "a-much-longer-value" } else { "x" });
    }
    tmp.write_all(body.as_bytes()).unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    h.keys("1 5 0 j").await; // row 151 holds the long value; far past the first-64 sample
    assert!(h.screen().contains("a-much-longer-value"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn cursor_column_scrolls_into_view() {
    let mut h = Harness::new(10).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(16, 5)).unwrap();
    h.keys("g l").await;
    assert!(h.screen().lines().nth(1).unwrap().contains("amt"), "{}", h.screen());
    h.keys("0").await;
    assert!(h.screen().lines().nth(1).unwrap().trim_start().starts_with("id"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn floats_show_exactly_and_select_equal_compares_them_exactly() {
    let mut h = csv(b"x,y\n1.00000001,a\n1.0,b\n123456789.125,c\n").await;
    assert!(h.screen().contains("1.00000001"), "{}", h.screen());
    assert!(h.screen().contains("123456789.125"), "{}", h.screen());
    h.keys(",").await;
    let rid = |h: &Harness| h.app.sheets.active().view.selected.iter().collect::<Vec<_>>();
    assert_eq!(rid(&h), vec![0], "cursor row only, not the row holding 1.0");
    h.keys("g u j j ,").await;
    assert_eq!(rid(&h), vec![2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn select_equal_compares_the_shown_text_and_z_comma_the_value() {
    let mut h = csv(b"x,d\n1.00000001,2024-01-05\n1.0,2024-01-20\n2.5,2024-02-01\n").await;
    let rid = |h: &Harness| {
        let mut r: Vec<u64> = h.app.sheets.active().view.selected.iter().collect();
        r.sort();
        r
    };
    h.ex("precision 1").await;
    h.keys(",").await;
    assert_eq!(rid(&h), vec![0, 1], "both show 1.0");
    h.keys("g u z ,").await;
    assert_eq!(rid(&h), vec![0], "z, compares the typed value");
    h.keys("g u l @").await;
    h.ex("fmtstr %Y-%m").await;
    h.keys("g u ,").await;
    assert_eq!(rid(&h), vec![0, 1], "both show 2024-01");
    h.keys("g u g ,").await;
    assert_eq!(rid(&h), vec![0, 1], "both show 1.0 and 2024-01");
    h.keys("g u g z ,").await;
    assert_eq!(rid(&h), vec![0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_during_a_pending_window_act_on_the_new_columns() {
    let mut h = csv(b"a,b,c\n1,2,3\n").await;
    h.keys("- -").await; // no pump between: both must land
    assert_eq!(h.app.sheets.active().view.hidden.len(), 2);
    h.keys("g v").await;
    h.keys("- F").await; // freq on the column now under the cursor
    assert!(title(&h).contains("freq(b)"), "{}", title(&h));
    assert_eq!(h.app.toast, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn repeat_does_not_reopen_a_prompt() {
    let mut h = csv(b"a\nx\ny\n").await;
    h.prompt("|", "x").await;
    assert_eq!(
        h.app.last_action,
        Some(vec![Action::SelectByRegex { regex: "x".into(), unselect: false, all: false }])
    );
    h.keys(":").await; // `.` plots (VisiData); repeat is `:repeat-last`
    h.type_("repeat-last").await;
    assert!(h.app.prompt.input.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_half_written_last_row_does_not_set_column_types() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "d,n\n2024-01-02,5\n2024-0").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    std::fs::write(&f, "d,n\n2024-01-02,5\n2024-01-03,6\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2);
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::Date);
}

/// S-26 phase 0: keys VisiData binds mean what they mean there.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_keys_currency_columns_uniform() {
    let mut h = csv(b"a,price,k\n1,$1.50,x\n2,$2.00,x\n").await;
    h.keys("l $").await; // type-currency
    let s = h.app.sheets.active();
    let df = s.view_plan().collect().unwrap();
    assert_eq!(df.column("price").unwrap().dtype(), &DataType::Float64);
    h.keys("g l").await;
    assert_eq!(h.current_column(), "k");
    h.keys("g h").await;
    assert_eq!(h.current_column(), "a");
    h.keys("g -").await; // hide-uniform-cols
    assert!(h.app.sheets.active().view.hidden.contains("k"));
    h.keys("g v").await; // unhide-cols
    assert!(h.app.sheets.active().view.hidden.is_empty());
}

/// `$` on a column of numbers keeps them: stripping `2.5e+20` to `[0-9.-]`
/// read `2.52`. Text keeps VisiData's rule.
#[tokio::test(flavor = "multi_thread")]
async fn currency_keeps_numbers_with_an_exponent() {
    let mut h = csv(b"v,t\n2.5e20,$1e3\n-1e-7,(2)\n").await;
    h.keys("$ l $").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    let v: Vec<Option<f64>> = df.column("v").unwrap().f64().unwrap().iter().collect();
    assert_eq!(v, [Some(2.5e20), Some(-1e-7)]);
    let t: Vec<Option<f64>> = df.column("t").unwrap().f64().unwrap().iter().collect();
    assert_eq!(t, [Some(13.0), Some(2.0)], "VisiData: $1e3 → 13");
}

#[tokio::test(flavor = "multi_thread")]
async fn slash_searches_the_current_column_g_slash_all() {
    // `x1` sits in column b on row 1 and in column a on row 3
    let mut h = csv(b"a,b\np,x1\nq,y\nx1,z\n").await;
    h.keys("/").await; // cursor on a
    h.type_("^X").await; // regex, case-insensitive
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);
    h.prompt("g g g /", "x1").await; // starts after the cursor row, as VisiData
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);
    assert_eq!(h.current_column(), "a");
    h.keys("n").await; // wraps
    assert_eq!(h.app.sheets.active().view.row_cursor, 0);
    assert_eq!(h.current_column(), "b");
    h.keys("g g g h ?").await; // backward from the top wraps
    h.type_("q").await;
    assert_eq!(h.app.sheets.active().view.row_cursor, 1);
    h.prompt("?", "(").await;
    assert!(h.app.toast.as_deref().unwrap_or("").starts_with("bad regex"));
}

/// The first `n` scans in a job; later `n` and `N` reuse its hits and start
/// none. An edit or a sort changes the rows: the next `n` scans again.
#[tokio::test(flavor = "multi_thread")]
async fn n_reuses_the_hits_until_the_rows_change() {
    let mut h = csv(b"a\nx1\ny\nx2\nx3\n").await;
    h.prompt("/", "x").await; // after the cursor row: row 2
    let row = |h: &Harness| h.app.sheets.active().view.row_cursor;
    assert_eq!(row(&h), 2);
    let jobs = h.app.next_job;
    h.keys("n").await;
    assert_eq!(row(&h), 3);
    h.keys("n").await; // wraps
    assert_eq!(row(&h), 0);
    h.keys("N").await; // back, wrapping
    assert_eq!(row(&h), 3);
    assert_eq!(h.app.next_job, jobs, "n and N reused the hits");
    // an edit: row 1 matches now
    h.keys("g g j e <C-u>").await;
    h.type_("x9").await;
    h.keys("g g n").await;
    assert_eq!(row(&h), 1, "{}", h.screen());
    assert!(h.app.next_job > jobs, "the edit made n scan again");
    // a sort reorders the rows: the hits follow it
    let jobs = h.app.next_job;
    h.keys("]").await; // x9 x3 x2 y
    h.keys("g g n").await;
    assert_eq!(
        h.app.sheets.active().cursor_value("a").map(|v| v.to_string()),
        Some("\"x3\"".into())
    );
    assert!(h.app.next_job > jobs);
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_cancels_jobs_and_gq_quits() {
    let mut h = Harness::new(3).await;
    h.app.spawn_job("slow", || {
        std::thread::sleep(Duration::from_millis(300));
        Ok(JobDone::Toast("done".into()))
    });
    h.keys("<C-c>").await;
    assert_eq!(h.app.toast.as_deref(), Some("cancelled 1 job"));
    assert!(!h.app.quit);
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.pump().await;
    assert_eq!(h.app.toast.as_deref(), Some("cancelled 1 job"));
    h.keys("<Space>").await;
    assert!(matches!(h.app.prompt.input, Some((Prompt::Ex, _))));
    h.keys("<Esc> g q").await;
    assert!(h.app.quit);
}

/// S-23 A: `b` opens the sidebar on the cursor column's stats, `Ctrl+G`
/// cycles its pages, `:plan` keeps the plan → optimized → off cycle.
#[tokio::test(flavor = "multi_thread")]
async fn sidebar_pages() {
    let mut h = csv(b"id,qty,note\n1,2,a\n2,,b\n3,4,a long note that wraps\n").await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    assert!(!h.screen().contains("┌ column"), "starts closed");
    h.keys("l b").await;
    let scr = h.screen();
    assert!(scr.contains("┌ column·cell·help·plan ─"), "{scr}");
    assert!(scr.contains("─ C-g ┐") && scr.contains("│qty "), "{scr}");
    for line in ["type     i64", "nulls    1", "distinct 3", "sum      6"] {
        assert!(scr.contains(line), "{line}\n{scr}");
    }
    // the two values, apart
    assert!(scr.contains("│histogram ") && scr.contains("│████    ████ "), "{scr}");
    h.keys("l").await; // follows the cursor
    let scr = h.screen();
    assert!(scr.contains("mode     a") && scr.contains("│top values "), "{scr}");
    assert!(scr.contains("│a                      1 ■■■■■■■■│"), "{scr}");
    assert!(!scr.contains("│mean "), "no statistics of text: {scr}");

    h.keys("j j <C-g>").await;
    assert!(h.screen().contains("│note "), "{}", h.screen());
    assert!(h.screen().contains("a long note"), "{}", h.screen());
    h.keys("<C-g>").await;
    assert!(h.screen().contains("     j  down"), "{}", h.screen());
    h.keys("<C-g>").await;
    assert!(h.screen().contains("│SLICE"), "{}", h.screen());
    h.keys("b").await;
    assert_eq!(h.app.sidebar, None);
    h.keys("b").await; // reopens the last page
    assert_eq!(h.app.sidebar, Some(SidebarPage::Plan));

    h.ex("plan").await;
    assert!(h.screen().contains("plan (opt)"), "{}", h.screen());
    // too narrow for the names of all pages
    h.term = Terminal::new(ratatui::backend::TestBackend::new(60, 30)).unwrap();
    h.keys("k").await;
    assert!(h.screen().contains("┌ plan (opt) ─"), "{}", h.screen());
    h.ex("plan").await;
    assert_eq!(h.app.sidebar, None);
    h.ex("sidebar cell").await;
    assert_eq!(h.app.sidebar, Some(SidebarPage::Cell));
    h.ex("sidebar nope").await;
    assert!(status(&h).contains("no sidebar page nope (column, cell"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_job_result_does_not_take_a_newer_jobs_place() {
    let mut h = Harness::new(3).await;
    let id = h.app.sheets.active().id;
    h.app.busy.push(Job {
        id: 2,
        sheet_id: id,
        label: "search",
        started: std::time::Instant::now(),
        abort: tokio::spawn(async {}).abort_handle(),
        _kill: None,
        _stop: crate::stop::StopOnDrop::new().0,
    });
    // job 1 (same sheet, same label) was cancelled after its result was sent
    h.app.on_job_done(1, id, "search", Ok(JobDone::Toast("stale".into())));
    assert!(h.app.toast.is_none());
    assert_eq!(h.app.busy.len(), 1);
    h.app.on_job_done(2, id, "search", Ok(JobDone::Toast("fresh".into())));
    assert_eq!(h.app.toast.as_deref(), Some("fresh"));
    assert!(h.app.busy.is_empty());
}

/// S-26 A9: a click puts the cursor on the cell under it (the header: just
/// the column); the wheel moves it 3 rows.
#[tokio::test(flavor = "multi_thread")]
async fn mouse_clicks_and_wheel_move_the_cursor() {
    use crate::key::{Mouse, MouseKind};
    let mut h = Harness::new(30).await;
    let at = |kind, column, row| Mouse { kind, column, row };
    let screen = h.screen();
    let header = screen.lines().nth(1).unwrap();
    let x = header.find("grp").unwrap() as u16;
    let y = screen.lines().position(|l| l.contains("name_3")).unwrap() as u16;
    h.app.on_mouse(at(MouseKind::Click, x, y));
    h.pump().await;
    assert_eq!(h.current_column(), "grp");
    assert!(title(&h).contains("row 3/30"), "{}", title(&h));
    h.app.on_mouse(at(MouseKind::Click, 1, 1));
    h.pump().await;
    assert_eq!(h.current_column(), "id");
    assert!(title(&h).contains("row 3/30"), "header click keeps the row");
    h.app.on_mouse(at(MouseKind::ScrollDown, 1, 5));
    h.pump().await;
    assert!(title(&h).contains("row 6/30"), "{}", title(&h));
    let p = crate::plugins::Plugins::load_from_source(r#"vd.option("mouse", "true")"#).unwrap();
    assert!(p.options().is_on("mouse"));
    assert!(crate::plugins::Plugins::load_from_source(r#"vd.option("mouse", "yes")"#).is_err());
}

/// `H` `L` `gH` `gL` `zH` slide columns within their section (S-34); `U`
/// undoes a slide; `:order` and a session keep the order.
#[tokio::test(flavor = "multi_thread")]
async fn slides_reorder_columns_within_their_section() {
    let header = |h: &Harness| view_csv(h).lines().next().unwrap().to_string();
    let mut h = csv(b"a,b,c,d\n1,2,3,4\n").await;
    h.keys("l H").await;
    assert_eq!(header(&h), "b,a,c,d");
    assert_eq!(h.current_column(), "b");
    h.keys("g L").await;
    assert_eq!(header(&h), "a,c,d,b");
    assert_eq!(h.current_column(), "b");
    h.keys("L").await; // at the end: no move, no undo step
    h.keys("U").await;
    assert_eq!(header(&h), "b,a,c,d");
    // a key column stays among the keys; others can't pass them
    h.keys("g h l l !").await; // key `c`
    assert_eq!(header(&h), "c,b,a,d");
    h.keys("g l g H").await;
    assert_eq!(header(&h), "c,d,b,a");
    assert_eq!(h.current_column(), "d");
    h.prompt("g l z H", "2").await;
    assert_eq!(header(&h), "c,a,d,b");
    h.ex("order d a").await;
    assert_eq!(header(&h), "c,d,a,b");
    let s = h.app.sheets.active();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("\norder d a b\n"), "{script}");
    assert_eq!(s.view.order, ["d", "a", "b"]);
}

/// A session puts new columns back where they went, wherever its replay's
/// cursor is; `@` restores the type it picked.
#[tokio::test(flavor = "multi_thread")]
async fn session_keeps_new_columns_and_date_types() {
    let header = |h: &Harness| view_csv(h).lines().next().unwrap().to_string();
    let mut h = csv(b"a,b,c,t\n1,2,3,2018-07-03 10:05\n").await;
    h.prompt("l l :", "derive m = a + 1").await;
    h.prompt("g h :", "derive n = a + 2").await;
    assert_eq!(header(&h), "a,n,b,c,m,t");
    h.keys("g l @").await;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("\ntype datetime\n"), "{script}");
    let mut r = Harness::new(3).await;
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    assert_eq!(header(&r), "a,n,b,c,m,t");
    let dt = r.app.sheets.active().view_plan().collect_schema().unwrap();
    assert!(matches!(dt.get("t"), Some(DataType::Datetime(..))), "{dt:?}");
}

/// `@` picks date or datetime from the loaded rows; past them it says so.
#[tokio::test(flavor = "multi_thread")]
async fn date_cast_warns_when_rows_are_not_all_loaded() {
    let mut h = csv(b"t\n2018-07-03\n").await;
    h.keys("@").await;
    assert_eq!(h.app.toast, None);
    let mut big = String::from("t\n");
    for _ in 0..crate::sheet::DEFAULT_WINDOW_ROWS + 1 {
        big.push_str("2018-07-03\n");
    }
    big.push_str("2018-07-03 10:05\n");
    let mut h = csv(big.as_bytes()).await;
    h.keys("@").await;
    let toast = h.app.toast.clone().unwrap_or_default();
    assert!(toast.contains("no time in the loaded rows"), "{toast:?}");
}

/// `[` on a columns sheet reorders its sheet's columns, as VisiData; `U` on
/// the sheet undoes it (S-34 A4).
#[tokio::test(flavor = "multi_thread")]
async fn sorting_the_columns_sheet_reorders_the_sheet() {
    let header = |h: &Harness| view_csv(h).lines().next().unwrap().to_string();
    let mut h = csv(b"zeta,alpha,mid\n1,2,3\n").await;
    h.keys("C [").await;
    h.keys("q").await;
    assert_eq!(header(&h), "alpha,mid,zeta");
    h.keys("U").await;
    assert_eq!(header(&h), "zeta,alpha,mid");
}
/// A count past `isize` moves as far as it can, the way it was going.
#[tokio::test(flavor = "multi_thread")]
async fn huge_counts_saturate_instead_of_reversing() {
    let mut h = Harness::new(50).await;
    let huge = vec!["9"; 20].join(" ");
    h.keys(&format!("{huge} j")).await;
    assert_eq!(
        {
            let v = &h.app.sheets.active().view;
            v.window_offset + v.row_cursor as u64
        },
        49
    );
    h.keys(&format!("{huge} k")).await;
    assert_eq!(
        {
            let v = &h.app.sheets.active().view;
            v.window_offset + v.row_cursor as u64
        },
        0
    );
    h.keys(&format!("{huge} l")).await;
    assert!(h.app.sheets.active().view.col_cursor > 0);
    h.keys(&format!("{huge} h")).await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 0);
}

/// VisiData's `zs` `zc` `zo` `_` `^V` on a sheet; the vdrs actions they
/// replaced (freeze, unfreeze, clear sort, visual block) live in the
/// vim profile.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_z_keys_select_before_go_col_open_cell_resize() {
    let mut other = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::io::Write::write_all(&mut other, b"k\nopened\n").unwrap();
    let long = "x".repeat(60);
    let path = other.path().to_string_lossy().into_owned();
    let mut h = csv(format!("a,b,p\n1,{long},{path}\n2,y,\n3,z,\n4,w,\n").as_bytes()).await;

    h.keys("j j z s").await; // rows above the cursor, not the cursor's
    let sel = h.app.sheets.active().view.selected.len();
    assert_eq!(sel, 2, "{}", status(&h));

    h.prompt("z c", "-1").await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 2);
    h.prompt("z c", "9").await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 2);
    assert!(status(&h).contains("out of range"), "{}", status(&h));
    h.prompt("z c", "1").await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 1);

    let width = |h: &Harness| h.app.sheets.active().state.widths[1];
    let default = width(&h);
    assert!(default < 60, "{default}");
    h.keys("_").await;
    assert!(width(&h) >= 60, "{}", width(&h));
    h.keys("_").await;
    assert_eq!(width(&h), default);

    h.keys("<C-v>").await;
    assert!(status(&h).contains(env!("CARGO_PKG_VERSION")), "{}", status(&h));

    h.prompt("z c", "2").await;
    h.keys("j z o").await; // empty cell
    assert_eq!(status(&h), "no path given");
    h.keys("g g z o").await;
    h.pump().await;
    assert_eq!(first_cell(&h), "opened");
}

#[tokio::test(flavor = "multi_thread")]
async fn vim_profile_keeps_freeze_unfreeze_unsort() {
    let mut h = csv(b"a,b\n2,x\n1,y\n").await;
    h.load_lua(r#"vd.option("keymap", "vim")"#);
    h.keys("l z s").await;
    assert_eq!(h.app.sheets.active().view.frozen_left, 2);
    h.keys("z c").await;
    assert_eq!(h.app.sheets.active().view.frozen_left, 0);
    h.keys("0 [").await;
    assert_eq!(first_cell(&h), "1");
    h.keys("z o").await;
    assert_eq!(first_cell(&h), "2");
}

/// VisiData's `s` `t` `u` select / toggle / unselect then move down; `zu`
/// unselects the rows above the cursor; `g%` off the columns sheet asks for
/// float precision.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_s_t_u_move_down_zu_unselects_above_g_percent_precision() {
    let mut h = csv(b"a,x\n1,1.5\n2,2.5\n3,3.5\n4,4.5\n").await;
    let sel = |h: &Harness| h.app.sheets.active().view.selected.len();
    let row = |h: &Harness| h.app.sheets.active().view.row_cursor;
    h.keys("s").await;
    assert_eq!((sel(&h), row(&h)), (1, 1));
    h.keys("k s").await; // s selects, never toggles off
    assert_eq!((sel(&h), row(&h)), (1, 1));
    h.keys("t t").await; // rows 2, 3 on
    assert_eq!((sel(&h), row(&h)), (3, 3));
    h.keys("k t").await; // row 3 off
    assert_eq!((sel(&h), row(&h)), (2, 3));
    h.keys("g g u").await;
    assert_eq!((sel(&h), row(&h)), (1, 1));
    h.keys("g s G z u").await; // the last row stays
    assert_eq!(sel(&h), 1, "{}", status(&h));
    h.keys("l g %").await; // on the float column
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "precision ");
    h.type_("3").await;
    assert!(h.screen().contains("1.500"), "{}", h.screen());
}

/// `zc` before the window loads counts the plan's columns.
#[tokio::test(flavor = "multi_thread")]
async fn go_col_while_loading_uses_plan_columns() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::io::Write::write_all(&mut tmp, b"a,b,c\n1,2,3\n").unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::from_app(App::new(Sheet::from_source(0, loaded), None, None)).await;
    assert!(h.app.sheets.active().window().is_none());
    h.prompt("z c", "2").await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 2, "{}", status(&h));
    assert!(!status(&h).contains("out of range"), "{}", status(&h));
}

/// A frozen column after one widened past the screen draws (S-57): its `x`
/// sits near `u16::MAX`, and placing its header text used to overflow.
#[tokio::test(flavor = "multi_thread")]
async fn frozen_column_after_a_huge_one_draws() {
    let long = "x".repeat(usize::from(u16::MAX) + 5);
    let mut h = csv(format!("a,b,c\n{long},1,2\n").as_bytes()).await;
    h.ex("width 65535").await; // `_` stops at the screen (S-61); `:width` doesn't
    h.prompt("l :", "freeze").await;
    let s = h.app.sheets.active();
    assert_eq!(s.view.frozen_left, 2);
    assert_eq!(s.state.widths[0], u16::MAX);
    assert!(h.screen().contains("xxx"), "{}", h.screen());
}

/// A cast that would break the `:filter-expr` is refused with a toast, and
/// the view keeps loading (S-55: it used to fail on every redraw).
#[tokio::test(flavor = "multi_thread")]
async fn cast_under_a_filter_expr_that_reads_it_is_refused() {
    let mut h = csv(b"id,t\n1,x\n2,y\n").await;
    h.ex("filter-expr upper(t) = 'X'").await;
    h.prompt("l :", "type int").await;
    assert!(status(&h).contains(":filter-expr upper(t) = 'X' fails"), "{}", status(&h));
    let s = h.app.sheets.active();
    assert!(s.view.type_casts.is_empty());
    assert_eq!(s.view_plan().collect().unwrap().height(), 1);
}

/// `g%` is VisiData's setcol-precision-input; `.` doesn't reopen the prompt.
/// On the columns sheet it is type-float-selected, and `.` repeats the cast.
#[tokio::test(flavor = "multi_thread")]
async fn g_percent_precision_prompt_and_columns_sheet_float() {
    let mut h = csv(b"a,b\n1,2\n").await;
    h.keys("g %").await;
    assert!(h.app.prompt.input.is_some());
    assert_eq!(h.app.last_action, None);
    h.keys("<Esc>").await;
    h.keys("C s g % q").await;
    let dtype = |h: &Harness, c: &str| {
        h.app.sheets.active().window().unwrap().column(c).unwrap().dtype().clone()
    };
    assert_eq!(dtype(&h, "a"), DataType::Float64, "{}", status(&h));
    assert_eq!(dtype(&h, "b"), DataType::Int64);
    assert_eq!(h.app.last_action, Some(vec![Action::TypeSelected { name: "float" }]));
}

/// `zo` opens the cell as displayed; a missing file gets VisiData's message.
#[tokio::test(flavor = "multi_thread")]
async fn open_cell_file_missing_says_so() {
    let mut h = csv(b"p\n/no/such/file.csv\n").await;
    h.keys("z o").await;
    assert_eq!(status(&h), "file /no/such/file.csv does not exist");
    assert_eq!(h.app.sheets.len(), 1);
}

/// S-36 C, as VisiData: `+` alone shows a row per aggregator under the
/// table, each value under its column and the name on the right, over the
/// filtered view in the column's number format; a filter or an edit updates
/// it; `:footer` turns it off.
#[tokio::test(flavor = "multi_thread")]
async fn prompts_complete_values_paths_and_names() {
    let mut h = csv(b"k,amt\nb.x,1\na,2\na,3\n").await;
    let text = |h: &Harness| h.app.prompt.input.as_ref().unwrap().1.text().to_string();
    // `e`: Tab on the prefill lists every value, most frequent first (S-66 §8)
    h.keys("e").await;
    assert_eq!(text(&h), "b.x");
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "", "the prefill goes");
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "a");
    h.keys("<Esc>").await;
    // after an edit, Tab completes what was typed
    h.keys("e <BS> <BS>").await;
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "b.x");
    h.keys("<Esc>").await;
    // `|`: values as regexes
    h.keys("|").await;
    h.type_no_enter("b").await;
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "b\\.x");
    h.keys("<Esc>").await;
    // `^`: the current name
    h.keys("^").await;
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "k");
    h.keys("<Esc>").await;
    // `:set` values
    h.keys(":").await;
    h.type_no_enter("set keymap vi").await;
    h.keys("<Tab>").await;
    assert!(h.screen().contains("visidata") && h.screen().contains("vim"), "{}", h.screen());
    h.keys("<Esc>").await;
    // a file prompt: paths
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("other.csv"), "k\n").unwrap();
    h.ex("start_diff_input").await;
    h.type_no_enter(&format!("{}/oth", dir.path().display())).await;
    h.keys("<Tab>").await;
    assert_eq!(text(&h), format!("{}/other.csv", dir.path().display()));
    // a path with a blank opens as it stands: the prompt takes no quotes
    std::fs::write(dir.path().join("my file.csv"), "k\n").unwrap();
    h.keys("<C-u>").await;
    h.type_no_enter(&format!("{}/my", dir.path().display())).await;
    h.keys("<Tab>").await;
    assert_eq!(text(&h), format!("{}/my file.csv", dir.path().display()));
    h.keys("<C-c>").await;
    assert!(h.app.prompt.input.is_none(), "<C-c> cancels");
}

/// A prompt longer than the line shows the text at its cursor.
#[tokio::test(flavor = "multi_thread")]
async fn long_prompts_scroll_to_the_cursor() {
    let mut h = csv(b"a\n1\n").await;
    h.keys("=").await;
    h.type_no_enter(&format!("first{}last", "名".repeat(200))).await;
    let last = |h: &Harness| h.screen().lines().last().unwrap().to_string();
    assert!(last(&h).contains("名last") && !last(&h).contains("first"), "{}", last(&h));
    h.keys("<Home>").await;
    assert!(last(&h).contains("first名"), "{}", last(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn value_completion_counts_past_the_window() {
    // more rows than the window: the window's values first, then the job's
    let mut rows = String::from("k\n");
    for i in 0..3500 {
        // the window holds only "early"; the view has more "late"
        rows += if i < 1500 { "early\n" } else { "late\n" };
    }
    let mut h = csv(rows.as_bytes()).await;
    h.keys("|").await; // opening the prompt starts the job
    h.pump().await;
    h.keys("<Tab>").await;
    let menu = h.screen();
    assert!(!menu.contains("(first"), "the job landed: {menu}");
    let late = menu.find(" late").unwrap();
    assert!(late < menu.find(" early").unwrap(), "late is the most frequent: {menu}");
}

/// The values job counts the view's first `VALUES_ROWS` rows: a value
/// that is most frequent only past them doesn't lead.
#[tokio::test(flavor = "multi_thread")]
async fn value_completion_counts_the_first_rows() {
    let n = crate::app::complete::VALUES_ROWS as usize;
    let mut rows = String::from("k\n");
    rows += &"early\n".repeat(n - 1000);
    rows += &"mid\n".repeat(1000);
    rows += &"late\n".repeat(n);
    let mut h = csv(rows.as_bytes()).await;
    h.keys("|").await;
    h.pump().await;
    h.keys("<Tab>").await;
    let menu = h.screen();
    assert!(!menu.contains("(first"), "the job landed: {menu}");
    assert!(menu.contains(" early") && menu.contains(" mid"), "{menu}");
    assert!(!menu.contains(" late"), "late starts past the sample: {menu}");
}

#[tokio::test(flavor = "multi_thread")]
async fn prompts_preview_what_enter_does() {
    let mut h =
        csv(b"k,amt,j\na,1000,\"{\"\"x\"\": 1, \"\"y\"\": {\"\"z\"\": 2}}\"\nb,2500.5,{}\n").await;
    let note = |h: &Harness| h.screen();
    // `zc`: the cursor goes to the column
    h.keys("z c").await;
    h.type_no_enter("1").await;
    assert_eq!(h.current_column(), "amt");
    h.keys("<Esc>").await;
    assert_eq!(h.current_column(), "k", "Esc puts it back");
    // `^`: another column's name
    h.keys("^").await;
    h.type_no_enter("amt").await;
    assert!(note(&h).contains("a column named \"amt\" exists"), "{}", note(&h));
    h.keys("<Esc>").await;
    // `zL`: where it lands
    h.keys("z L").await;
    h.type_no_enter("1").await;
    assert!(note(&h).contains("→ after amt"), "{}", note(&h));
    h.keys("<Esc>").await;
    // `ge`: how many rows
    h.keys("g e").await;
    h.type_no_enter("x").await;
    assert!(note(&h).contains("no rows selected"), "{}", note(&h));
    h.keys("<Esc>").await;
    // a file prompt: a missing file
    h.ex("start_diff_input").await;
    h.type_no_enter("/no/such.csv").await;
    assert!(note(&h).contains("no such file"), "{}", note(&h));
    h.keys("<Esc>").await;
    // `:set name`: the value now and where it came from
    h.keys(":").await;
    h.type_no_enter("set disp_hints").await;
    assert!(note(&h).contains("now \"true\" (default \"true\", from default)"), "{}", note(&h));
    h.keys("<Esc>").await;
    // `+`: the finished names over the column; typing inside a name scans nothing
    h.keys("l +").await;
    h.type_no_enter("sum ").await;
    assert!(note(&h).contains("sum = 3,500.5"), "{}", note(&h));
    h.type_no_enter("ma").await;
    assert!(h.app.prompt.preview.as_ref().is_some_and(|p| p.text == "sum"), "no new scan");
    assert!(note(&h).contains("sum = 3,500.5"), "{}", note(&h));
    h.type_no_enter("x zork ").await;
    assert!(note(&h).contains("zork"), "a bad name says so: {}", note(&h));
    h.keys("<Esc>").await;
    // `z(`: how many columns, from the schema
    h.keys("l").await;
    h.ex("type json").await;
    h.keys("z (").await;
    h.type_no_enter("0").await;
    assert!(note(&h).contains("→ 2 columns"), "{}", note(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_key_prompt_names_what_it_replaces() {
    let mut h = csv(b"k\na\nb\n").await;
    h.keys("m j m").await; // record one step, then the key prompt
    assert!(matches!(h.app.prompt.input, Some((Prompt::MacroKey, _))));
    h.type_no_enter("j").await;
    assert!(h.screen().contains("replaces down on j"), "{}", h.screen());
    h.keys("<C-u>").await;
    h.type_no_enter("<F9>").await;
    assert!(!h.screen().contains("replaces"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn prompts_keep_a_history_per_kind() {
    let mut h = csv(b"k\nab\ncd\n").await;
    let text = |h: &Harness| h.app.prompt.input.as_ref().unwrap().1.text().to_string();
    h.prompt("/", "c.").await;
    h.prompt("|", "a").await;
    // `/` and `|` share the regex history; Up walks back, Down forward
    h.keys("/ <Up>").await;
    assert_eq!(text(&h), "a");
    h.keys("<Up>").await;
    assert_eq!(text(&h), "c.");
    h.keys("<Down> <Down>").await;
    assert_eq!(text(&h), "");
    h.keys("<Esc>").await;
    // expressions keep their own
    h.keys("z |").await;
    h.keys("<Up>").await;
    assert_eq!(text(&h), "", "no expression typed yet");
    h.keys("<Esc>").await;
    // values too, in memory
    h.keys("e").await;
    h.keys("<C-u>").await;
    h.type_("xy").await;
    h.keys("j e <Up>").await;
    assert_eq!(text(&h), "xy");
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_prompt_shows_what_it_takes() {
    let mut h = csv(b"k,amt\na,1\n").await;
    h.keys("+").await;
    assert!(h.screen().contains("aggregator names, blank between"), "{}", h.screen());
    h.type_no_enter("s").await; // typing replaces the help
    assert!(!h.screen().contains("aggregator names"), "{}", h.screen());
    h.keys("<Esc> =").await;
    assert!(h.screen().contains("SQL expression, e.g. amt * 2"), "{}", h.screen());
    // `:cmd `: the command panel (S-113)
    h.keys("<Esc> :").await;
    h.type_no_enter("hide ").await;
    let screen = h.screen();
    assert!(screen.contains(":hide [column]"), "{screen}");
    assert!(screen.contains("Hide the current or the"), "{screen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn aggregate_prompt_completes_names_with_notes() {
    let mut h = csv(b"k,amt\na,1000\nb,2500.5\n").await;
    h.keys("l +").await;
    h.type_no_enter("sum m").await;
    h.keys("<Tab>").await; // mean median mode min max → a menu with notes
    let menu = h.screen();
    assert!(menu.contains("median") && menu.contains("most frequent value"), "{menu}");
    h.keys("<C-u>").await;
    h.type_no_enter("sum ma").await;
    h.keys("<Tab>").await; // one match: written out, then a blank for the next name
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "sum max ");
    h.keys("<CR>").await;
    assert!(h.screen().lines().any(|l| l.trim_end().ends_with(" max")), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn footer_rows_follow_filter_and_edits() {
    let mut h = csv(b"k,amt\na,1000\nb,2500.5\nc,3\n").await;
    // the footer row that ends with `name`
    let row = |h: &Harness, name: &str| {
        let screen = h.screen();
        screen.lines().find(|l| l.trim_end().ends_with(name)).unwrap_or_default().to_string()
    };
    assert!(row(&h, " sum").is_empty(), "{}", h.screen());
    h.prompt("l +", "sum max").await;
    assert!(row(&h, " sum").contains("3,503.5"), "{}", h.screen());
    assert!(row(&h, " max").contains("2,500.5"), "{}", h.screen());
    assert!(!h.screen().contains('Σ'), "{}", h.screen());
    // a row per name, in the order the columns use them
    h.prompt("h +", "distinct").await;
    let names: Vec<&str> =
        ["distinct", "sum", "max"].into_iter().filter(|n| !row(&h, n).is_empty()).collect();
    assert_eq!(names.len(), 3, "{}", h.screen());
    let at = |n: &str| h.screen().lines().position(|l| l.trim_end().ends_with(n));
    assert!(at("distinct") < at(" sum") && at(" sum") < at(" max"), "{}", h.screen());
    assert!(row(&h, "distinct").trim_start().starts_with('3'), "{}", h.screen());
    h.keys("l").await;
    h.ex("fmtstr {:,.0f}").await;
    assert!(row(&h, " sum").contains("3,504"), "{}", h.screen());
    h.prompt(":", "filter k [ab]").await;
    assert!(row(&h, " sum").contains("3,500"), "{}", h.screen());
    h.prompt("l e <C-u>", "10").await;
    assert!(row(&h, " sum").contains("2,510"), "{}", h.screen());
    // the cursor still reaches the last row above it
    h.keys("G").await;
    assert!(title(&h).contains("row 2/2"), "{}", title(&h));
    h.ex("footer").await;
    assert_eq!(status(&h), "disp_footer=false");
    assert!(!h.screen().contains("2,510"), "{}", h.screen());
}

/// S-37 P0c: `O` lists every option; `e` on `value` checks and sets it now;
/// `z<C-s>` writes `options.lua`, which loads back to the same value.
#[tokio::test(flavor = "multi_thread")]
async fn options_sheet_sets_now_and_commits() {
    let path = crate::plugins::options_path().unwrap();
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "-- by hand\n").unwrap();
    let mut h = Harness::new(3).await;
    h.keys("O").await;
    assert!(title(&h).contains("options"), "{}", title(&h));
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), crate::options::OPTIONS.len());
    let row = crate::options::OPTIONS.iter().position(|o| o.name == "numeric_binning").unwrap();
    h.keys(&"j ".repeat(row)).await;
    h.keys("e").await;
    assert_eq!(status(&h), "options: e edits value");
    h.ex("set numeric_binning yes").await;
    assert!(status(&h).contains("\"true\" or \"false\""), "{}", status(&h));
    h.keys("l e").await; // a bool flips, no prompt (S-65 §4)
    assert_eq!(status(&h), "numeric_binning=true");
    assert_eq!(h.app.option_value("numeric_binning"), "true");
    assert!(
        h.screen().lines().any(|l| l.starts_with("numeric_binning") && l.contains("true ")),
        "{}",
        h.screen()
    );
    h.keys("z <C-s>").await;
    assert!(status(&h).starts_with("options: 1 saved"), "{}", status(&h));
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "-- by hand\nvd.option(\"numeric_binning\", \"true\")\n");
    let p = crate::plugins::Plugins::load_from_source(&text).unwrap();
    assert!(p.options().is_on("numeric_binning"));
    // `:set` goes through the same table
    h.prompt("q :", "set keymap vim").await;
    assert_eq!(status(&h), "keymap=vim (from the next start)");
    h.ex("set nope 1").await;
    assert!(status(&h).starts_with(":set: unknown option nope ("), "{}", status(&h));
    h.ex("set histogram_bins").await;
    assert_eq!(status(&h), "histogram_bins=0");
}

/// S-65 §4: on `O`, `Enter` and `e` flip a bool without a prompt, `Enter`
/// edits any other option from any column, `d` resets one to its default,
/// and `z<C-s>` after `d` takes its line out of `options.lua`.
#[tokio::test(flavor = "multi_thread")]
async fn options_sheet_toggles_resets_and_saves_a_reset() {
    let path = crate::plugins::options_path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "vd.option(\"histogram_bins\", \"4\")\n").unwrap();
    let mut h = Harness::new(3).await;
    h.keys("O").await;
    assert!(h.screen().contains("e edit · d default"), "{}", h.screen());
    let row = |n: &str| crate::options::OPTIONS.iter().position(|o| o.name == n).unwrap();
    h.keys(&"j ".repeat(row("disp_header_rule"))).await;
    h.keys("<CR>").await;
    assert_eq!(status(&h), "disp_header_rule=true");
    assert!(h.app.theme.header_rule);
    h.keys("e").await; // the rebuilt sheet keeps the cursor on `value`
    assert_eq!(status(&h), "disp_header_rule=false");
    h.keys("<CR>").await;
    h.keys("d").await;
    assert_eq!(status(&h), "disp_header_rule=false (default)");
    assert!(!h.app.theme.header_rule);
    let line = |h: &Harness, n: &str| {
        h.screen().lines().find(|l| l.starts_with(n)).unwrap_or_default().to_string()
    };
    assert!(line(&h, "disp_header_rule").contains("default"), "{}", h.screen());
    h.keys("d").await;
    assert_eq!(status(&h), "disp_header_rule is already the default");
    // `Enter` on a non-bool prompts, from the option column too
    h.keys(&"k ".repeat(row("disp_header_rule") - row("disp_float_fmt"))).await;
    h.prompt("h <CR>", "%.1f").await;
    assert_eq!(status(&h), "disp_float_fmt=%.1f");
    assert_eq!(h.app.theme.float_digits, Some(1));
    h.keys("d").await;
    assert_eq!(h.app.theme.float_digits, None);
    h.keys(&"j ".repeat(row("histogram_bins") - row("disp_float_fmt"))).await;
    h.ex("set histogram_bins 4").await;
    h.keys("d").await;
    assert_eq!(status(&h), "histogram_bins=0 (default)");
    h.keys("z <C-s>").await;
    assert!(status(&h).starts_with("options: 3 saved"), "{}", status(&h));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "\n");
}

/// S-41 C: `r` searches the key columns (the first visible column without
/// keys) and keeps the cursor column; `n` repeats it.
#[tokio::test(flavor = "multi_thread")]
async fn search_keys_keeps_the_column() {
    let mut h = csv(b"id,k,v\n1,a,b\n2,b,a\n3,b,c\n").await;
    let pos = |h: &Harness| {
        let v = &h.app.sheets.active().view;
        (v.window_offset + v.row_cursor as u64, v.col_cursor)
    };
    h.keys("l l r").await; // no keys: the first column
    h.type_("3").await;
    assert_eq!(pos(&h), (2, 2), "{}", status(&h));
    h.keys("h !").await; // key k: it moves to the front (k, id, v)
    h.prompt("g g l r", "B").await;
    assert_eq!(pos(&h), (1, 1), "{}", status(&h));
    h.keys("n").await;
    assert_eq!(pos(&h), (2, 1), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn visidata_motion_sort_and_prompt_keys() {
    let mut h = csv(b"n,k\n1,a\n1,b\n,c\n2,d\n").await;
    let row = |h: &Harness| h.app.sheets.active().view.row_cursor;
    h.keys(">").await; // 1 → the null differs
    assert_eq!(row(&h), 2);
    h.keys(">").await;
    assert_eq!(row(&h), 3);
    h.keys("z <").await;
    assert_eq!(row(&h), 2);
    h.keys("<").await;
    assert_eq!(row(&h), 1);
    h.keys("g g z >").await;
    assert_eq!(row(&h), 2);

    h.keys("g g s j s").await; // rows 0 and 2 selected, cursor on 3
    h.keys("{").await;
    assert_eq!(row(&h), 2, "{}", status(&h));
    h.keys("{").await;
    assert_eq!(row(&h), 0, "{}", status(&h));
    h.keys("}").await;
    assert_eq!(row(&h), 2, "{}", status(&h));

    h.prompt("c", "^k$").await;
    assert_eq!(h.app.sheets.active().view.col_cursor, 1);
    h.keys("! g ]").await;
    assert!(view_csv(&h).starts_with("k,n\nd,2\nc,\n"), "{}", view_csv(&h));
    h.keys("M").await;
    assert!(view_csv(&h).starts_with("k,Variable,Value\n"), "{}", view_csv(&h));
    let below = h.app.sheets.iter().rev().nth(1).unwrap().name.clone();

    let line = |h: &Harness| h.app.prompt.input.as_ref().map(|(_, l)| l.text().to_string());
    h.keys("o").await;
    assert_eq!(line(&h).as_deref(), Some("open "));
    h.keys("<Esc> <C-s>").await;
    assert_eq!(line(&h).as_deref(), Some("save "));
    h.keys("<Esc> &").await;
    assert_eq!(line(&h), Some(format!("join {below} ")));
}

#[tokio::test(flavor = "multi_thread")]
async fn title_crumbs_and_status_names_the_last_command() {
    let mut h = Harness::new(5).await;
    let base = h.app.sheets.active().source.path.clone().unwrap();
    let base = base.file_name().unwrap().to_string_lossy();
    assert!(status(&h).starts_with(" F freq"), "{}", status(&h));
    h.keys("l l F").await;
    assert!(title(&h).starts_with(&format!(" {base} › freq(grp) ")), "{}", title(&h));
    let last = h.screen().lines().last().unwrap().to_string();
    assert!(last.trim_end().ends_with("F  open_freq_table"), "{last:?}");
    h.keys("<CR>").await;
    assert!(title(&h).contains(" › freq(grp) › grp="), "{}", title(&h));
    h.ex("derive d = id * 2").await;
    assert_eq!(h.screen().lines().last().unwrap().trim(), "derive");
}

#[tokio::test(flavor = "multi_thread")]
async fn title_crumbs_cut_only_the_parents_name() {
    let mut h = Harness::new(5).await;
    let base = h.app.sheets.active().source.path.clone().unwrap();
    let base = base.file_name().unwrap().to_string_lossy();
    h.keys("l l F").await;
    h.keys("<CR>").await;
    h.keys("F").await;
    // `freq(id): grp=1: <base>`: its parent is `grp=1: <base>`, not the base,
    // whose name it also ends in.
    let want = format!(" {base} › freq(grp) › grp=1 › freq(id) ");
    assert!(title(&h).starts_with(&want), "{}", title(&h));
}

/// S-68: `zr` `z[` `z]` `gz[` `Ctrl-Right` `Ctrl-Left` `Q` `gU`.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_go_row_sort_change_page_cols_and_quit() {
    let wide: String =
        (0..40).map(|i| format!("column_number_{i:02}")).collect::<Vec<_>>().join(",");
    let row: String = (0..40).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let body = format!("{wide}\n{}", format!("{row}\n").repeat(9));
    let mut h = csv(body.as_bytes()).await;
    let at = |h: &Harness| h.app.sheets.active().view.row_cursor;
    h.prompt("z r", "-2").await;
    assert_eq!(at(&h), 7, "{}", status(&h));
    h.ex("go-row-number 3").await;
    assert_eq!(at(&h), 3, "{}", status(&h));
    h.prompt("z r", "99").await;
    assert_eq!(at(&h), 8, "{}", status(&h));
    assert!(status(&h).contains("out of range"), "{}", status(&h));

    let sort = |h: &Harness| {
        let s = &h.app.sheets.active().view.sort;
        s.iter().map(|k| format!("{}{:?}", k.column, k.order)).collect::<Vec<_>>().join(" ")
    };
    h.keys("[ l z ]").await;
    assert_eq!(sort(&h), "column_number_00Asc column_number_01Desc");
    h.keys("h z ]").await; // flips column 0; column 1 sorted after it goes
    assert_eq!(sort(&h), "column_number_00Desc");
    h.keys("z ]").await; // same direction: dropped
    assert_eq!(sort(&h), "");
    h.keys("l ! [ g z [").await; // key column 1 moves to the end
    assert_eq!(sort(&h), "column_number_01Asc");
    h.keys("g z ]").await;
    assert_eq!(sort(&h), "column_number_01Desc");

    h.keys("<C-Right>").await;
    let col = h.app.sheets.active().view.col_cursor;
    assert!(col > 2, "{col}: {}", h.screen());
    assert!(h.screen().lines().nth(1).unwrap().contains(&format!("column_number_{col:02}")));
    h.keys("<C-Left>").await;
    assert!(h.app.sheets.active().view.col_cursor < col, "{}", h.screen());

    h.keys("F").await; // a freq sheet over the data
    let freq = h.app.sheets.active().name.clone();
    h.keys("q g U").await;
    assert_eq!(h.app.sheets.active().name, freq);
    h.keys("Q g U").await; // `Q` keeps nothing for `gU`
    assert_ne!(h.app.sheets.active().name, freq);
    assert!(status(&h).contains("no sheet was closed"), "{}", status(&h));
}

/// S-69: open-url hands the cell's text to `$BROWSER` from the run loop.
#[tokio::test(flavor = "multi_thread")]
async fn open_url_runs_the_browser_on_the_cell() {
    let mut h = csv(b"u,k\nhttps://example.org/a b,1\n,2\n").await;
    h.ex("open-url").await;
    assert_eq!(status(&h), "open-url: no $BROWSER for https://example.org/a b");
    h.app.browser = Some("firefox --new-tab".into());
    h.ex("open-url").await;
    assert_eq!(status(&h), "opening https://example.org/a b");
    let Some(TerminalRequest::Launch { program, arg }) = h.app.terminal_requests.pop_front() else {
        panic!("open-url asks for the browser")
    };
    assert_eq!((&*program, &*arg), ("firefox --new-tab", "https://example.org/a b"));
    h.keys("j").await;
    h.ex("open-url").await;
    assert_eq!(status(&h), "open-url: no value in this cell");
    // a cell can't hand the browser an option (Chromium's run commands)
    let mut h = csv(b"u\n--renderer-cmd-prefix=touch x\n").await;
    h.app.browser = Some("chromium".into());
    h.ex("open-url").await;
    assert_eq!(status(&h), "open-url: not a URL: --renderer-cmd-prefix=touch x");
    assert!(h.app.terminal_requests.is_empty());
}

/// S-69: `:set regex_skip` applies to the next open at once.
#[tokio::test(flavor = "multi_thread")]
async fn set_regex_skip_applies_to_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.csv");
    std::fs::write(&path, "#x\na\n1\n").unwrap();
    let mut h = csv(b"k\n1\n").await;
    h.ex("set regex_skip #").await;
    h.ex(&format!("open {}", path.display())).await;
    assert_eq!(view_csv(&h), "a\n1\n");
}

/// S-69: `/` marks its matches in the searched column; highlight-clear and
/// `highlight_search` false stop it.
#[tokio::test(flavor = "multi_thread")]
async fn highlight_search_marks_matches() {
    let mut h = csv(b"k,v\nzapple,pine\nbanana,apple\n").await;
    h.prompt("/", "APP").await;
    let th = h.app.theme.clone();
    let marked = |h: &Harness, word: &str, dx: u16| {
        let screen = h.screen();
        let (y, line) = screen.lines().enumerate().skip(1).find(|(_, l)| l.contains(word)).unwrap();
        let x = line.find(word).unwrap() as u16 + dx;
        h.term.backend().buffer()[(x, y as u16)].bg == th.search_match_bg.into()
    };
    assert!(marked(&h, "zapple", 1), "{}", h.screen());
    assert!(!marked(&h, "zapple", 0));
    let screen = h.screen();
    let (y, line) = screen.lines().enumerate().find(|(_, l)| l.contains("banana")).unwrap();
    let x = line.rfind("apple").unwrap() as u16;
    assert_ne!(h.term.backend().buffer()[(x, y as u16)].bg, th.search_match_bg.into()); // v isn't searched
    h.ex("highlight-clear").await;
    assert!(!marked(&h, "zapple", 1));
    h.keys("n").await; // `n` still searches
    h.prompt("g /", "an").await;
    assert!(marked(&h, "banana", 1));
    h.ex("set highlight_search false").await;
    assert!(!marked(&h, "banana", 1));
}

/// New columns on a derived sheet (`:derive`, `addcol-window`) replay
/// (S-91). A cell edit copies its rows into memory and loses its steps: the
/// session says so instead of replaying its derivation without them.
#[tokio::test(flavor = "multi_thread")]
async fn session_notes_an_edited_derived_sheet() {
    let mut h = csv(b"k,n\na,1\nb,2\n").await;
    h.ex("melt").await;
    h.ex("derive Value = Value * 2").await;
    h.ex("cursor 1 Variable").await;
    h.ex("addcol-window 1 0").await;
    let restored = crate::app::golden::restore(&h, None).await;
    assert!(matches!(restored, crate::app::golden::Restore::Same), "{}", h.screen());
    h.ex("edit x").await;
    let script = crate::session::script(h.app.sheets.iter(), None);
    assert!(script.contains("# not saved: an edited sheet"), "{script}");
    assert!(!script.contains("addcol-aggregate"), "{script}");
}

/// A dedupe sheet replays as `dedupe_rows`, under its own name: an append
/// join writes that name in `origin_sheet`.
#[tokio::test(flavor = "multi_thread")]
async fn session_replays_a_dedupe_under_its_name() {
    let mut h = csv(b"k\na\na\nb\n").await;
    let dir = tempfile::tempdir().unwrap();
    let right = dir.path().join("right.csv");
    std::fs::write(&right, "k\nz\n").unwrap();
    h.ex("dedupe-rows").await;
    h.ex(&format!("join {} append", right.display())).await;
    h.ex("unhide").await;
    let restored = crate::app::golden::restore(&h, None).await;
    assert!(matches!(restored, crate::app::golden::Restore::Same), "{}", h.screen());
}

/// B26: scrolling keeps the footer totals and the selection stats; neither
/// scans the view again until an edit, a filter or the selection changes.
#[tokio::test(flavor = "multi_thread")]
async fn scrolling_does_not_rescan_totals_or_stats() {
    let mut h = Harness::new(5000).await;
    h.prompt("l l l +", "sum").await;
    h.keys("s").await;
    h.pump().await;
    let jobs = h.app.next_job;
    let rev = h.app.sheets.active().revision();
    for _ in 0..3 {
        h.keys("G").await; // the last window: a new revision
        h.keys("g g").await;
    }
    assert!(h.app.sheets.active().revision() > rev, "no new window");
    h.pump().await;
    assert_eq!(h.app.next_job, jobs, "a scroll started a scan");
    assert!(h.app.current_footer().is_some(), "the totals still show");
    h.keys("e <C-u> 1 <Enter>").await;
    h.pump().await;
    assert!(h.app.next_job > jobs, "an edit scans again");
}

/// A session's `set` lines last for its replay: the user's options come back,
/// and don't change how the session reads its files.
#[tokio::test(flavor = "multi_thread")]
async fn session_replay_keeps_the_users_options() {
    let init = r#"vd.option("header", 0) vd.option("histogram_bins", 4)"#;
    let mut h = Harness::new(9).await;
    h.keys("g l").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 3").await;
    h.keys("F").await;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    for bad in ["", "sort nope\n"] {
        let text = std::fs::read_to_string(&path).unwrap() + bad;
        std::fs::write(&path, text).unwrap();
        let mut r = Harness::new(3).await;
        r.load_lua(init);
        r.app.source(&path.display().to_string(), false);
        r.pump().await;
        assert_eq!(view_csv(&r), view_csv(&h), "{:?}", status(&r));
        let o = r.app.plugins.as_ref().unwrap().options();
        assert_eq!((o.read_opts().header, &*o.value("histogram_bins")), (0, "4"));
        assert!(!o.is_on("numeric_binning"));
    }
}

/// `dedupe-rows` replays as itself while its parent is as it was, else by row id.
#[tokio::test(flavor = "multi_thread")]
async fn session_replays_dedupe() {
    let script = |h: &Harness| crate::session::script(h.app.sheets.iter(), None);
    let mut h = csv(b"a,b\n1,2\n1,2\n3,4\n").await;
    h.ex("dedupe-rows").await;
    assert!(script(&h).contains("\ndedupe_rows\n"), "{}", script(&h));
    let parent = h.app.sheets.iter().next().unwrap().id;
    h.app.sheets.find_by_id_mut(parent).unwrap().derive("c", "a + 1").unwrap();
    assert!(script(&h).contains("\nselect-ids 0,2\n"), "{}", script(&h));
}

/// The save on quit keeps the session before it, data files included.
#[test]
fn the_last_session_moves_to_old() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("session.vdrs");
    crate::session::keep_old(&path).unwrap(); // none yet
    for n in ["1", "2"] {
        let data = tmp.path().join("session.vdrs.d");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("0-0.parquet"), n).unwrap();
        let line = format!("patch rows {}/0-0.parquet\n", data.display());
        std::fs::write(&path, line).unwrap();
        crate::session::keep_old(&path).unwrap();
        let old = std::fs::read_to_string(tmp.path().join("session.vdrs.old")).unwrap();
        let file = old.trim().strip_prefix("patch rows ").unwrap();
        assert!(file.ends_with("session.vdrs.old.d/0-0.parquet"), "{file}");
        assert_eq!(std::fs::read_to_string(file).unwrap(), n);
    }
}

/// A file sheet with an added row, which a session keeps in a data file.
async fn sheet_with_data() -> Harness {
    let mut h = csv(b"a,b\n1,x\n").await;
    h.ex("add_row").await;
    assert_eq!(view_csv(&h), "a,b\n1,x\n,\n", "{}", status(&h));
    h
}

fn save_session(h: &Harness, path: &std::path::Path) -> std::io::Result<()> {
    crate::session::save(h.app.sheets.iter(), path)
}

/// The view after a `:source` of the session at `path`.
async fn sourced(path: &std::path::Path) -> String {
    let mut h = Harness::new(3).await;
    h.ex(&format!("source {}", path.display())).await;
    assert!(!status(&h).contains("patch"), "{}", status(&h));
    view_csv(&h)
}

/// The data file that the session at `path` names.
fn data_file(path: &std::path::Path) -> std::path::PathBuf {
    let script = std::fs::read_to_string(path).unwrap();
    let line = script.lines().find_map(|l| l.strip_prefix("patch rows "));
    line.unwrap_or_else(|| panic!("{script}")).into()
}

/// The names in `dir`, sorted.
fn names(dir: &std::path::Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> =
        entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// A save that can't write its data fails and leaves the session before it
/// whole. Without data files it needs no folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_save_without_its_data_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    std::fs::write(&path, "the session before\n").unwrap();
    std::fs::write(tmp.path().join("s.vdrs.d"), "a file").unwrap();
    let mut h = sheet_with_data().await;
    h.ex(&format!("mksession {}", path.display())).await;
    assert!(status(&h).contains("mksession ") && !status(&h).contains("saved"), "{}", status(&h));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "the session before\n");
    assert_eq!(std::fs::read_to_string(tmp.path().join("s.vdrs.d")).unwrap(), "a file");
    let plain = csv(b"a\n1\n").await;
    save_session(&plain, &path).unwrap();
    assert_eq!(sourced(&path).await, "a\n1\n");
}

/// A save whose script can't be replaced leaves the data before it and no new data.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_save_without_its_script_leaves_no_data() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    std::fs::create_dir(&path).unwrap(); // a folder: no rename replaces it
    let data = tmp.path().join("s.vdrs.d");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("0-0.parquet"), "the data before").unwrap();
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap_err();
    assert_eq!(names(&data), ["0-0.parquet"]);
    assert_eq!(std::fs::read_to_string(data.join("0-0.parquet")).unwrap(), "the data before");
}

/// A save replaces the data of the save before it, also of an older vdrs,
/// and nothing else in the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_save_removes_only_its_old_data() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    let data = tmp.path().join("s.vdrs.d");
    let mine = ["0-x.parquet", "notes.txt", "vdrs-mine"];
    std::fs::create_dir_all(data.join("vdrs-mine")).unwrap();
    for file in ["0-0.parquet", "12-3.parquet", "0-x.parquet", "notes.txt"] {
        std::fs::write(data.join(file), "").unwrap();
    }
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    let first = data_file(&path);
    save_session(&h, &path).unwrap();
    let second = data_file(&path);
    assert!(!first.exists() && second.exists(), "{first:?} {second:?}");
    let left: Vec<String> =
        names(&data).into_iter().filter(|n| !second.starts_with(data.join(n))).collect();
    assert_eq!(left, mine);
    assert_eq!(sourced(&path).await, view_csv(&h));
    // no data now: the old goes too
    save_session(&csv(b"a\n1\n").await, &path).unwrap();
    assert_eq!(names(&data), mine);
}

/// A session saved to a relative path replays from any directory.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_at_a_relative_path_names_its_data_by_absolute_path() {
    let tmp = tempfile::tempdir().unwrap();
    let up = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
    let path: std::path::PathBuf =
        [up, tmp.path().strip_prefix("/").unwrap().join("s.vdrs")].iter().collect();
    assert!(path.is_relative());
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    assert!(data_file(&path).is_absolute(), "{:?}", data_file(&path));
    assert_eq!(sourced(&path).await, view_csv(&h));
}

/// `keep_old` moves a saved session that still replays: also below a symlink,
/// and with the relative data paths of an older vdrs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_session_moved_to_old_still_replays() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, tmp.path().join("link")).unwrap();
    let h = sheet_with_data().await;
    for dir in ["real", "link"] {
        let path = tmp.path().join(dir).join("s.vdrs");
        let old = tmp.path().join(dir).join("s.vdrs.old");
        save_session(&h, &path).unwrap();
        crate::session::keep_old(&path).unwrap();
        assert!(!tmp.path().join(dir).join("s.vdrs.d").exists());
        assert_eq!(sourced(&old).await, view_csv(&h), "{dir}");
    }
    let path = real.join("s.vdrs");
    let old = real.join("s.vdrs.old");
    for line in ["patch rows s.vdrs.d/0-0.parquet", "lookup ../x/s.vdrs.d/0-1.parquet a=__k n=__v"]
    {
        // a path that only looks like the data's stays
        let text = format!("open /x/s.vdrs.d/t.csv\n{line}\n");
        std::fs::create_dir(real.join("s.vdrs.d")).unwrap();
        std::fs::write(&path, &text).unwrap();
        crate::session::keep_old(&path).unwrap();
        let want = text.replace(line, &line.replace("s.vdrs.d/", "s.vdrs.old.d/"));
        assert_eq!(std::fs::read_to_string(&old).unwrap(), want);
    }
}

/// The save on quit can't move the session before it: that one stays as it
/// was, and so does the one in `.old`.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_on_quit_leaves_both_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    // a folder: no script replaces it
    std::fs::create_dir(tmp.path().join("s.vdrs.old")).unwrap();
    let old_data = tmp.path().join("s.vdrs.old.d");
    std::fs::create_dir(&old_data).unwrap();
    std::fs::write(old_data.join("0-0.parquet"), "older").unwrap();
    let before = names(tmp.path());
    let later = csv(b"later\n1\n").await;
    crate::session::autosave(later.app.sheets.iter(), &path).unwrap_err();
    assert_eq!(sourced(&path).await, view_csv(&h));
    assert_eq!(std::fs::read_to_string(old_data.join("0-0.parquet")).unwrap(), "older");
    assert_eq!(names(tmp.path()), before);
}

/// The session moved, but the new one can't be written: `.old` replays, also
/// after the next quit.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_session_outlives_a_failed_save() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    let old = tmp.path().join("s.vdrs.old");
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    let blocker = tmp.path().join("s.vdrs.d");
    // the save reads the sheets after the move: then a file blocks its folder
    let block = |_: &&crate::sheet::Sheet| std::fs::write(&blocker, "a file").unwrap();
    crate::session::autosave(h.app.sheets.iter().inspect(block), &path).unwrap_err();
    assert_eq!(sourced(&old).await, view_csv(&h));
    std::fs::remove_file(&blocker).unwrap();
    crate::session::autosave(h.app.sheets.iter(), &path).unwrap();
    assert_eq!(sourced(&old).await, view_csv(&h));
    assert_eq!(sourced(&path).await, view_csv(&h));
}

/// vdrs dies between the move and the save: the script left behind names data
/// that moved, so the next quit doesn't put it over the session in `.old`.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_session_outlives_a_killed_save() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    crate::session::keep_old(&path).unwrap();
    let later = csv(b"later\n1\n").await;
    crate::session::autosave(later.app.sheets.iter(), &path).unwrap();
    assert_eq!(sourced(&tmp.path().join("s.vdrs.old")).await, view_csv(&h));
    assert!(std::fs::read_to_string(&path).unwrap().contains("later"));
}

/// Several vdrs quit at once (#38): the saves run one after the other, so the
/// session and the one before it both keep their data.
#[tokio::test(flavor = "multi_thread")]
async fn saves_on_quit_at_the_same_time_keep_their_data() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    let h = sheet_with_data().await;
    let sheets: Vec<_> = h.app.sheets.iter().cloned().collect();
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                for _ in 0..10 {
                    crate::session::autosave(sheets.iter(), &path).unwrap();
                }
            });
        }
    });
    assert_eq!(sourced(&path).await, view_csv(&h));
    assert_eq!(sourced(&tmp.path().join("s.vdrs.old")).await, view_csv(&h));
    assert_eq!(names(tmp.path()), ["s.vdrs", "s.vdrs.d", "s.vdrs.old", "s.vdrs.old.d"]);
}

/// The save on quit writes through a symlinked session file: the link stays,
/// also when the save fails, and both sessions replay.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_save_on_quit_keeps_a_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let synced = tmp.path().join("synced.vdrs");
    let path = tmp.path().join("s.vdrs");
    std::fs::write(&synced, "").unwrap();
    std::os::unix::fs::symlink(&synced, &path).unwrap();
    let h = sheet_with_data().await;
    save_session(&h, &path).unwrap();
    let blocker = tmp.path().join("s.vdrs.d");
    let block = |_: &&crate::sheet::Sheet| std::fs::write(&blocker, "a file").unwrap();
    crate::session::autosave(h.app.sheets.iter().inspect(block), &path).unwrap_err();
    assert_eq!(std::fs::read_link(&path).unwrap(), synced);
    std::fs::remove_file(&blocker).unwrap();
    crate::session::autosave(h.app.sheets.iter(), &path).unwrap();
    assert_eq!(std::fs::read_link(&path).unwrap(), synced);
    assert_eq!(sourced(&path).await, view_csv(&h));
    assert_eq!(sourced(&tmp.path().join("s.vdrs.old")).await, view_csv(&h));
}

/// VisiData's other keys for the same moves, and its longnames at `:`.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_key_and_name_aliases() {
    let mut h = csv(b"id,name,n\n1,ann,3\n2,bob,4\n3,cid,5\n").await;
    let row = |h: &Harness| title(h).split(" row ").nth(1).unwrap().to_string();
    let top = row(&h);
    for (down, up) in [("g j", "g k"), ("g <Down>", "g <Up>"), ("<End>", "<Home>")] {
        h.keys(down).await;
        assert!(row(&h).starts_with("3/3"), "{down}: {}", title(&h));
        h.keys(up).await;
        assert_eq!(row(&h), top, "{up}");
    }
    h.keys("g <Right>").await;
    assert_eq!(h.current_column(), "n");
    h.keys("g <Left> <S-Right>").await;
    assert!(view_csv(&h).starts_with("name,id,n\n"), "{}", view_csv(&h));
    h.keys("<S-Left> <Del>").await;
    assert!(view_csv(&h).starts_with("id,name,n\n,ann,3\n"), "{}", view_csv(&h));
    h.keys("U").await;
    // `z!` unkeys the current column only
    h.keys("! l !").await;
    assert_eq!(h.app.sheets.active().view.keys, ["id", "name"]);
    h.keys("z !").await;
    assert_eq!(h.app.sheets.active().view.keys, ["id"]);
    h.keys("z !").await; // no key: nothing changes
    assert_eq!(h.app.sheets.active().view.keys, ["id"]);
    // `z~` drops a type
    h.keys("$ ~").await;
    assert_eq!(h.app.sheets.active().view.type_casts.len(), 1);
    h.keys("z ~").await;
    assert!(h.app.sheets.active().view.type_casts.is_empty());
    h.ex("go-bottom").await;
    assert!(row(&h).starts_with("3/3"), "{}", title(&h));
    // rows don't slide (S-34)
    h.keys("J").await;
    assert!(status(&h).starts_with("rows don't slide"), "{}", status(&h));
    for key in ["<F1>", "<C-h>"] {
        h.keys(key).await;
        assert!(!title(&h).contains("row 3/3"), "{key}: {}", title(&h));
        h.keys("q").await;
    }
}

/// `[` and `]` replace the sort, as VisiData; `z[` adds to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_sort_key_replaces_the_sort() {
    let sort = |h: &Harness| -> Vec<String> {
        h.app.sheets.active().view.sort.iter().map(|k| k.column.clone()).collect()
    };
    let mut h = csv(b"a,b\n2,1\n1,2\n1,1\n").await;
    h.keys("[ l ]").await;
    assert_eq!(sort(&h), ["b"]);
    h.keys("h z [").await;
    assert_eq!(sort(&h), ["b", "a"]);
    assert_eq!(view_csv(&h), "a,b\n1,2\n1,1\n2,1\n");
    h.keys("U").await;
    assert_eq!(sort(&h), ["b"]);
}

/// `disp_float_fmt` measures the columns of every sheet again, not only the
/// active one's.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_float_format_widens_the_columns_of_other_sheets() {
    let mut h = csv(b"v,w\n1.5,2.5\n").await;
    h.keys("F").await;
    h.ex("set disp_float_fmt %.12f").await;
    h.keys("q").await;
    assert!(h.screen().contains("1.500000000000"), "{}", h.screen());
}
