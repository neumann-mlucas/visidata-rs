//! S-33: nothing in `dispatch` waits for a scan of the view.

use super::*;
use crate::reader::SourceKind;

/// Each collect of the slow sheet's plan sleeps this long.
const NAP: Duration = Duration::from_millis(1500);
/// `dispatch` must return within this; a blocking collect takes `NAP`. Room
/// for UI-thread work under a full parallel run (`?` took 575 ms there).
const QUICK: Duration = Duration::from_millis(1000);

/// 3000 rows (more than a window, so edits can't scan inline): `id`,
/// `t` (text, null but every third row), `j` (JSON text); every collect naps.
pub(super) async fn slow() -> Harness {
    let n = 3000;
    let df = df!(
        "id" => (1..=n as i64).collect::<Vec<_>>(),
        "t" => (0..n).map(|i| (i % 3 == 0).then(|| format!("t{i}"))).collect::<Vec<_>>(),
        "j" => (0..n).map(|i| format!(r#"{{"a":{i}}}"#)).collect::<Vec<_>>(),
    )
    .unwrap();
    let mut src = crate::reader::LoadedSource::from_df(SourceKind::Csv, "slow".into(), None, df);
    src.lazy = src.lazy.map(
        |df| {
            std::thread::sleep(NAP);
            Ok(df)
        },
        AllowedOptimizations::default(),
        None,
        Some("nap"),
    );
    let mut app = App::new(Sheet::from_source(0, src), None, None);
    app.spawn_materialize();
    Harness::from_app(app).await
}

/// `keys` return quickly with a job running.
/// Press keys and don't wait for the jobs they start.
fn press_now(h: &mut Harness, keys: &str) {
    for k in keys.split(' ') {
        h.app.on_key(k.parse().unwrap());
    }
}

/// S-99: `Ctrl-c` kills the commands of `:addcol-shell` and adds no column.
/// A sort meanwhile keeps the results; an edit of the rows refuses them.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_stops_and_outlives_a_sort() {
    let dir = tempfile::tempdir().unwrap();
    let (on, go) = (dir.path().join("on"), dir.path().join("go"));
    let command = format!(
        "echo >> {}; until [ -e {} ]; do sleep 0.02; done; echo v$a",
        on.display(),
        go.display()
    );
    let start = |h: &mut Harness| {
        let _ = std::fs::remove_file(&on);
        let _ = std::fs::remove_file(&go);
        h.app.dispatch(Action::AddColShell { command: command.clone(), delay_ms: 0 });
        while std::fs::read(&on).map_or(0, |b| b.len()) < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let mut h = csv(b"a\n1\n2\n").await;
    start(&mut h);
    press_now(&mut h, "<C-c>");
    assert!(h.app.busy.is_empty());
    std::fs::write(&go, "").unwrap();
    h.keys("j").await;
    assert_eq!(view_csv(&h), "a\n1\n2\n");

    start(&mut h);
    press_now(&mut h, "]");
    std::fs::write(&go, "").unwrap();
    h.keys("j").await;
    h.ex("rename got").await;
    assert_eq!(view_csv(&h), "a,got\n2,v2\n1,v1\n", "{}", status(&h));

    start(&mut h);
    press_now(&mut h, "d");
    std::fs::write(&go, "").unwrap();
    h.keys("j").await;
    assert_eq!(h.app.column_names(), ["a", "got"]);
}

fn press_quick(h: &mut Harness, keys: &str) {
    let t = Instant::now();
    for k in keys.split(' ') {
        h.app.on_key(k.parse().unwrap());
    }
    assert!(t.elapsed() < QUICK, "{keys} blocked for {:?}", t.elapsed());
    assert!(!h.app.busy.is_empty(), "{keys}: no job");
}

fn columns(h: &Harness) -> Vec<String> {
    let s = h.app.sheets.active();
    s.plan.clone().collect_schema().unwrap().iter_names().map(|c| c.to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_scan_in_the_background() {
    let mut h = slow().await;
    // i: a numbered column, one undo step
    press_quick(&mut h, "i");
    h.pump().await;
    assert!(columns(&h).contains(&"A".to_string()), "{:?}", columns(&h));
    h.keys("U").await;
    assert!(!columns(&h).contains(&"A".to_string()), "{:?}", columns(&h));
    h.keys("R").await;
    assert!(columns(&h).contains(&"A".to_string()), "{:?}", columns(&h));

    // gi on the selected rows; f fills t; gzp pastes
    h.keys("g g s s").await;
    press_quick(&mut h, "g i");
    h.pump().await;
    assert!(h.app.toast.as_deref().unwrap_or("").starts_with("set "), "{:?}", h.app.toast);
    h.app.goto_column("t");
    h.keys("g u").await;
    press_quick(&mut h, "f");
    h.pump().await;
    assert_eq!(h.app.toast.as_deref(), Some("filled 2000 values"));
    h.keys("z y s").await;
    press_quick(&mut h, "g z p");
    h.pump().await;
    assert!(h.app.toast.as_deref().unwrap_or("").starts_with("pasted into"), "{:?}", h.app.toast);

    // :type json
    h.app.goto_column("j");
    h.keys(":").await;
    h.type_no_enter("type json").await;
    press_quick(&mut h, "<CR>");
    h.pump().await;
    let s = h.app.sheets.active();
    let dt = s.plan.clone().collect_schema().unwrap().get("j").cloned();
    assert!(matches!(dt, Some(DataType::Struct(_))), "{dt:?}");

    // :s under a filter reads the view's rows
    h.prompt("g u :", "filter t ^t").await; // every row: more than a window
    h.app.goto_column("t");
    h.keys(":").await;
    h.type_no_enter("s/t/T/").await;
    press_quick(&mut h, "<CR>");
    h.pump().await;
    let toast = h.app.toast.clone().unwrap_or_default();
    assert!(toast.starts_with("replaced /t/ in t on "), "{toast}");
    assert!(toast.ends_with(" rows in view"), "{toast}");
}

/// D1: an edit made while the scan runs refuses its result; D3: `<C-c>`
/// drops it and nothing changes.
#[tokio::test(flavor = "multi_thread")]
async fn stale_or_cancelled_scans_change_nothing() {
    let mut h = slow().await;
    press_quick(&mut h, "i");
    h.keys("[").await; // a sort: the rows' order changed
    assert!(!columns(&h).contains(&"A".to_string()));
    assert_eq!(
        h.app.toast.as_deref(),
        Some("addcol-incr: the sheet changed while it ran; not applied")
    );

    press_quick(&mut h, "i");
    h.keys("<C-c>").await;
    assert!(!columns(&h).contains(&"A".to_string()));
}

/// A `:color` or `:validate` rule reads no data when a window plan is built:
/// a materialize returns at once on a sheet whose every collect naps.
#[tokio::test(flavor = "multi_thread")]
async fn rule_columns_read_no_data_on_the_ui_thread() {
    let mut h = slow().await;
    let v = &mut h.app.sheets.active_mut().view;
    v.formats.push(crate::sheet::FormatRule {
        column: None,
        pred: "id > 1".into(),
        style: "red".into(),
    });
    v.validations.push(crate::sheet::Validation { column: "id".into(), pred: "id > 0".into() });
    let t = Instant::now();
    h.app.spawn_materialize();
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    h.pump().await;
    assert!(h.app.sheets.active().format_style(0, 1).is_some());
}

/// D6, as a guard for every action: `dispatch` returns at once on a sheet
/// whose every collect naps. A new action that scans on the UI thread fails here.
#[tokio::test(flavor = "multi_thread")]
async fn no_action_blocks_the_ui() {
    // Commands taking a path get one in a temp dir; the rest get column `id`.
    const PATHS: &[&str] = &[
        "mksession",
        "save-cmdlog",
        "export",
        "save",
        "save-all",
        "save-selected",
        "copy-row",
        "copy-selected",
        "save-col",
        "save-col-keys",
        "w",
        "write",
        "open",
        "source",
        "tail",
        "diff",
        "join",
        "patch",
    ];
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("out.csv");
    let cwd = || {
        let mut ls: Vec<_> =
            std::fs::read_dir(".").unwrap().map(|e| e.unwrap().file_name()).collect();
        ls.sort();
        ls
    };
    let files_before = cwd();
    let mut h = slow().await;
    let base = h.app.sheets.active().clone();
    let t = Instant::now();
    base.view_order_rids().unwrap();
    assert!(t.elapsed() >= NAP, "the sheet doesn't nap: the guard checks nothing");
    let mut slow_ones = Vec::new();
    let ex = crate::exline::commands().filter_map(|c| {
        let arg = if PATHS.contains(&c) { path.to_str().unwrap() } else { "id" };
        let acts = crate::exline::parse(c).or_else(|_| crate::exline::parse(&format!("{c} {arg}")));
        acts.ok().map(|a| (c.to_string(), a))
    });
    let named = Action::NAMED.iter().map(|(n, a)| (n.to_string(), vec![a.clone()]));
    for (name, actions) in named.chain(ex) {
        h.app.cancel_jobs(true);
        h.app.sheets = Sheets::new(base.clone());
        h.app.prompt.input = None;
        h.app.quit = false;
        let t = Instant::now();
        for a in actions {
            h.app.dispatch(a);
        }
        if t.elapsed() > QUICK {
            slow_ones.push(format!("{name} {:?}", t.elapsed()));
        }
    }
    assert!(slow_ones.is_empty(), "block the UI: {slow_ones:#?}");
    assert_eq!(cwd(), files_before, "a command wrote into the working directory");
}

/// S-66 §4: until the whole view's count lands, Tab lists the loaded rows'
/// values under a title that says so; after it, the title goes.
#[tokio::test(flavor = "multi_thread")]
async fn value_menu_says_when_it_counts_only_the_window() {
    let mut h = slow().await;
    press_quick(&mut h, "|"); // the count of the whole view starts
    h.app.on_key("<Tab>".parse().unwrap());
    h.app.draw(&mut h.term).unwrap();
    let menu = h.screen();
    assert!(menu.contains("(first 1024 rows)"), "{menu}");
    assert!(h.app.prompt.completion.as_ref().is_some_and(|m| !m.items.is_empty()), "window values");
    h.pump().await; // the count lands
    h.keys("<Esc> | <Tab>").await;
    assert!(!h.screen().contains("(first"), "{}", h.screen());
}

/// A sort made while `<C-r>` rebuilds the sheet survives the refresh landing.
#[tokio::test(flavor = "multi_thread")]
async fn a_sort_during_refresh_survives() {
    let mut h = slow().await;
    h.keys("g s").await;
    h.keys("\"").await; // a copy, rebuilt from the slow parent
    press_quick(&mut h, "<C-r>");
    h.keys("]").await; // sort id desc while the refresh runs
    let s = h.app.sheets.active();
    assert_eq!(s.view.sort.len(), 1, "{}", h.app.toast.as_deref().unwrap_or(""));
    let first = s.window().unwrap().column("id").unwrap().get(0).unwrap();
    assert_eq!(first.extract::<i64>(), Some(3000));
}

/// B14: a job that panics ends as a toast with its message; the app runs on.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_panics_is_a_toast() {
    let mut h = csv(b"a\n1\n2\n").await;
    h.app.spawn_job("boom", || panic!("kaboom"));
    h.pump().await;
    let st = status(&h);
    assert!(st.contains("job crashed") && st.contains("kaboom"), "{st}");
    h.keys("j").await;
    assert_eq!(h.app.sheets.active().view.row_cursor, 1);
}

/// B22: window requests made while one loads wait for it; only the newest
/// loads after, so held keys never stack collects.
#[tokio::test(flavor = "multi_thread")]
async fn window_loads_run_one_at_a_time() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static NOW: AtomicUsize = AtomicUsize::new(0);
    static MOST: AtomicUsize = AtomicUsize::new(0);
    let df = df!("id" => (1..=3000i64).collect::<Vec<_>>()).unwrap();
    let mut src = crate::reader::LoadedSource::from_df(SourceKind::Csv, "slow".into(), None, df);
    src.lazy = src.lazy.map(
        |df| {
            MOST.fetch_max(NOW.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            NOW.fetch_sub(1, SeqCst);
            Ok(df)
        },
        AllowedOptimizations::default(),
        None,
        Some("nap"),
    );
    let mut app = App::new(Sheet::from_source(0, src), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    MOST.store(0, SeqCst);
    for _ in 0..4 {
        h.app.on_key("G".parse().unwrap());
        h.app.on_key("g".parse().unwrap());
        h.app.on_key("g".parse().unwrap());
    }
    h.pump().await;
    let s = h.app.sheets.active();
    assert!(s.is_loaded(), "the newest window landed");
    assert_eq!(s.window().unwrap().column("id").unwrap().get(0).unwrap().extract::<i64>(), Some(1));
    // a window load and the row count, never a pile of window loads
    assert!(MOST.load(SeqCst) <= 2, "{} collects at once", MOST.load(SeqCst));
}

/// Polars moves a deep plan to a new stack when little of the old one is left.
/// A debug build needs more than Polars leaves, so `App::new` raises the limit.
/// The overflow came only at some depths: the sweep covers one stack frame.
#[test]
fn a_deep_plan_fits_in_every_worker_stack() {
    let sheet = df!("n" => [1i64]).unwrap();
    let mut plan = sheet.clone().lazy();
    for _ in 0..60 {
        plan = plan.with_column((col("n") + lit(1)).alias("n"));
    }
    let src = crate::reader::LoadedSource::from_df(SourceKind::Csv, "deep".into(), None, sheet);
    let _app = App::new(Sheet::from_source(0, src), None, None);
    for kib in (1024..1104).step_by(8) {
        let plan = plan.clone();
        let worker = std::thread::Builder::new().stack_size(kib << 10);
        let df = worker.spawn(move || plan.collect().unwrap()).unwrap().join().unwrap();
        assert_eq!(df.column("n").unwrap().i64().unwrap().get(0), Some(61));
    }
}
