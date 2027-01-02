//! Derived sheets: freq, joins, pivots, SQL, diff, refresh, notes, splits, plots, colors.

use super::*;

/// `F` ties keep first-seen order, as VisiData's stable sort by count.
#[tokio::test(flavor = "multi_thread")]
async fn freq_ties_keep_first_seen_order() {
    let mut h = csv(b"k\nz\nb\nz\nm\nb\na\n").await;
    h.keys("F").await;
    assert_eq!(
        view_csv(&h).lines().map(|l| l.split(',').next().unwrap()).collect::<Vec<_>>(),
        ["k", "z", "b", "m", "a"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_user_input_is_rejected_without_breaking_the_sheet() {
    let mut h = Harness::new(30).await;
    h.ex("sort nosuch").await;
    assert_eq!(status(&h), "no column: nosuch");
    h.ex("filter nosuch x").await;
    assert_eq!(status(&h), "no column: nosuch");
    h.prompt("^", "grp").await; // id → grp would duplicate
    assert_eq!(status(&h), "column already exists: grp");
    // sheet still healthy: derived sheets build
    h.keys("F").await;
    assert!(title(&h).contains("freq(id)") && title(&h).ends_with("/30"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn long_sheet_name_never_hides_position() {
    let mut h = Harness::new(3).await;
    h.app.sheets.active_mut().name = format!("/{}/data.csv", "very/long/dir".repeat(20));
    h.pump().await;
    let t = title(&h);
    assert!(t.contains("…") && t.contains("data.csv") && t.contains("row 1/3"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_sheet_survives_every_basic_key() {
    let mut h = Harness::new(0).await;
    for k in ["G", "j", "k", "<C-f>", "<C-u>", "g g", "s", "t", "u", "g s", "n", "$", "F", "q"] {
        h.keys(k).await;
        assert!(title(&h).contains("row 0/0") && !title(&h).contains("sel "), "{k}: {}", title(&h));
    }
    h.keys("\"").await;
    assert_eq!(status(&h), "dup: no rows selected");
}

#[tokio::test(flavor = "multi_thread")]
async fn join_types_against_file_and_open_sheet() {
    let mut h = Harness::new(5).await; // id 1..5
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "id,name,extra\n2,TWO,x\n3,,y\n9,NINE,z\n").unwrap();
    let o = other.display();
    for (how, rows) in [("inner", 2), ("left", 5), ("full", 6), ("append", 8)] {
        h.ex(&format!("join {o} id {how}")).await;
        assert!(title(&h).contains(&format!("row 1/{rows}")), "{how}: {}", h.screen());
        h.keys("q").await;
    }
    // merge: right's non-null name wins, left kept where right is null
    h.ex(&format!("join {o} id merge")).await;
    let s = h.app.sheets.active().view_plan().sort(["id"], Default::default());
    let df = s.collect().unwrap();
    let names: Vec<_> = df.column("name").unwrap().str().unwrap().iter().collect();
    assert_eq!(names[1..3], [Some("TWO"), Some("name_3")]);
    assert!(df.column("name_right").is_err());
    // an open sheet as the right side, by #id: freq(name) joined back on name
    h.keys("q l F").await; // freq sheet on `name`
    let freq_id = h.app.sheets.active().id;
    h.keys("S <CR>").await; // switcher row 1 = base sheet → back on top
    assert!(title(&h).contains("row 1/5"), "{}", title(&h));
    h.ex(&format!("join #{freq_id} name")).await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 5);
    assert!(df.column("count").is_ok(), "{:?}", df.get_column_names());
}

#[tokio::test(flavor = "multi_thread")]
async fn freq_dive_opens_matching_rows() {
    let mut h = Harness::new(5000).await; // grp = id % 7: 1..=5 → 715 rows, 0 and 6 → 714
    h.keys("l l F").await;
    assert_eq!(first_cell(&h), "1"); // count tie broken by value
    h.keys("<CR>").await;
    assert!(title(&h).contains("grp=1") && title(&h).contains("row 1/715"), "{}", title(&h));
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert!(df.column("grp").unwrap().i64().unwrap().iter().all(|v| v == Some(1)));
    h.keys("q s s g <CR>").await; // two freq rows selected → union
    assert!(title(&h).contains("row 1/1430"), "{}", title(&h));
    h.keys("q q <CR>").await; // <CR> on a data sheet: the row as key/value rows
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("[0]"), "{}", s.name);
    let df = s.view_plan().collect().unwrap();
    assert_eq!(df.get_column_names(), ["key", "value"], "{}", h.screen());
    assert_eq!(df.height(), 4, "{}", h.screen()); // id name grp amount
}

/// S-35 C1: with `numeric_binning`, `F` on a number counts ranges in a job,
/// and `<CR>` on a range opens the rows in it.
#[tokio::test(flavor = "multi_thread")]
async fn binned_freq_counts_ranges_and_dives() {
    let mut h = Harness::new(5000).await;
    h.ex("set numeric_binning true").await;
    assert_eq!(status(&h), "numeric_binning=true");
    h.ex("set histogram_bins 4").await;
    h.keys("F").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 4, "{}", h.screen());
    assert!(h.screen().contains("1.00 - 1250.75   ║    1250"), "{}", h.screen());
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/1250"), "{}", title(&h));
    h.keys("q s s g <CR>").await; // two ranges → union
    assert!(title(&h).contains("row 1/2500"), "{}", title(&h));
    // a session writes the options its `F` ran under (S-38 A); they last for the replay
    h.keys("q").await;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("set numeric_binning true\nset histogram_bins 4\n"), "{script}");
    let mut r = Harness::new(3).await;
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    let df = r.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 4, "{}", r.screen());
    assert_eq!(r.app.option_value("numeric_binning"), "false", "the replay's option ends with it");
}

/// Range labels are text, but a sort orders them by lower bound: the bins of
/// `F`, a `:bin` column, `F` on it, and a copy of these rows.
#[tokio::test(flavor = "multi_thread")]
async fn range_labels_sort_by_their_lower_bound() {
    fn labels(h: &Harness, column: &str) -> Vec<String> {
        let df = h.app.sheets.active().view_plan().collect().unwrap();
        let c = df.column(column).unwrap().str().unwrap();
        let mut out: Vec<String> = c.iter().map(|v| v.unwrap_or("").into()).collect();
        out.dedup();
        out
    }
    let up = ["", "-5.00 - 2.00", "2.00 - 9.00", "9.00 - 16.00", "16.00 - 23.00"];
    let down: Vec<&str> = up.iter().rev().copied().collect();
    let mut h = csv(b"x,k\n10,a\n-5,b\n3,c\n,d\n23,e\n17,f\n4,g\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 4").await;
    h.keys("F").await;
    h.keys("[").await;
    assert_eq!(labels(&h, "x"), up, "{}", h.screen());
    h.keys("]").await;
    assert_eq!(labels(&h, "x"), down, "{}", h.screen());
    h.keys("g s \"").await;
    h.keys("[").await; // the selected rows as a sheet
    assert_eq!(labels(&h, "x"), up, "{}", h.screen());
    h.keys("q q").await;
    h.ex("bin 4").await; // the cursor goes to x_bin
    h.keys("[").await;
    assert_eq!(labels(&h, "x_bin"), up, "{}", h.screen());
    h.ex("rename range").await;
    h.keys("]").await;
    assert_eq!(labels(&h, "range"), down, "{}", h.screen());
    h.keys("F").await;
    h.keys("[").await;
    assert_eq!(labels(&h, "range"), up, "{}", h.screen());
    // `:bin` with edges, and both kinds restored from a session
    let tmp = tempfile::tempdir().unwrap();
    let mut h = Harness::new(3).await;
    let text = "\"x \"\"q\"\"\",k\n10,a\n-5,b\n3,c\n,d\n23,e\n17,f\n4,g\n";
    open_csv(&mut h, tmp.path(), "x.csv", text).await;
    for (name, bin) in [("four", "bin 4"), ("edges", "bin -5 2 9 16 23")] {
        h.app.goto_column("x \"q\"");
        h.ex(bin).await;
        h.app.goto_column("x \"q\"_bin");
        h.ex(&format!("rename {name}")).await;
    }
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let mut r = Harness::new(3).await;
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    for h in [&mut h, &mut r] {
        for c in ["four", "edges"] {
            h.ex(&format!("cursor 1 {c}")).await;
            h.keys("]").await;
            assert_eq!(labels(h, c), down, "{c} {}", h.screen());
        }
    }
    // a CASE typed by hand is text, whatever its results look like
    for case in [
        "CASE WHEN x > 9 THEN '10.00 - 20.00' ELSE '9.00 - 10.00' END",
        "case when x > 9 then '10.00 - 20.00' else '9.00 - 10.00' end",
    ] {
        let mut h = csv(b"x\n1\n10\n").await;
        h.ex(&format!("derive t = {case}")).await;
        h.ex("cursor 1 t").await;
        h.keys("[").await;
        assert_eq!(labels(&h, "t"), ["10.00 - 20.00", "9.00 - 10.00"], "{case}");
    }
}

/// Narrow bins share a label: `<CR>` opens its own bin, and a session keeps
/// the dive (S-35 C1).
#[tokio::test(flavor = "multi_thread")]
async fn binned_dive_opens_its_own_bin() {
    let mut h = csv(b"x\n0\n0.0002\n0.0008\n0.0009\n0.001\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 2").await;
    h.keys("F").await;
    h.keys("j <CR>").await; // both bins read `0.00 - 0.00`
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(!script.contains("# not saved"), "{script}");
    let mut r = Harness::new(3).await;
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    let df = r.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "{}", r.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn freq_rows_picked_from_a_freq_sheet_still_dive() {
    let mut h = Harness::new(5000).await; // grp 1, 2: 715 rows; 0, 3..=6: 714
    h.keys("l l F").await;
    h.keys("l F").await; // freq of the freq sheet's count
    h.keys("<CR>").await; // count 715 comes first: grp 1 and 2
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("<CR>").await; // and the source rows of the first one
    assert!(title(&h).contains("grp=1") && title(&h).contains("row 1/715"), "{}", title(&h));
    // with grp hidden on the freq sheet the dived rows lack it: no dive on
    h.keys("q q q").await;
    h.keys("g h -").await;
    h.keys("F").await;
    h.keys("<CR>").await;
    h.keys("<CR>").await; // no dive on: the row as key/value rows instead
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("[0]"), "{}", h.screen());
    assert!(csv_text(s, b',').starts_with("key,value\ncount,715\n"), "{}", h.screen());
}

/// A dive of a dive keys on what the first `F` grouped by (a date fmtstr, a
/// bin), though the sheet it dives from was made from a freq sheet.
#[tokio::test(flavor = "multi_thread")]
async fn dive_of_dive_keys_on_the_first_freq() {
    let mut h = csv(b"d,v\n2024-01-05,1\n2024-01-20,2\n2024-02-03,3\n").await;
    h.prompt("@ :", "fmtstr %Y-%m").await;
    h.keys("F").await;
    h.keys("F").await;
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/1"), "{}", h.screen());
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/2"), "{}", h.screen());

    let mut h = csv(b"x\n1\n2\n3\n10\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 2").await;
    h.keys("F").await;
    h.keys("F").await;
    h.keys("j <CR>").await;
    assert!(title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("<CR>").await; // the second bin: 10 alone
    assert_eq!(view_csv(&h), "x\n10\n", "{}", h.screen());
}

/// The null bin holds NaN too: its dive opens every row it counted, under a
/// name that says which bin.
#[tokio::test(flavor = "multi_thread")]
async fn null_bin_dive_opens_nan_rows() {
    let mut h = csv(b"x,k\n1,a\n2,b\nNaN,c\n10,d\n,e\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 2").await;
    h.keys("F").await;
    assert!(
        view_csv(&h).ends_with("\n,2,40.0,■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■\n"),
        "{}",
        view_csv(&h)
    );
    h.keys("G <CR>").await;
    assert!(title(&h).contains("row 1/2"), "{}", h.screen());
    assert!(
        h.app.sheets.active().name.starts_with("x in null bin: "),
        "{}",
        h.app.sheets.active().name
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn diff_prompt_uses_key_columns_and_export_writes_scripts() {
    let mut h = Harness::new(3).await;
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "id,name,grp,amt\n1,name_1,1,1.5\n2,X,2,3.0\n").unwrap();
    h.keys("! D").await; // key = id
    h.type_(&other.display().to_string()).await;
    assert!(title(&h).contains("row 1/2"), "{}", h.screen()); // id 2 changed, id 3 only_a
    h.keys("q").await;
    for ext in ["py", "sql"] {
        let out = dir.path().join(format!("view.{ext}"));
        h.ex(&format!("export {}", out.display())).await;
        let script = std::fs::read_to_string(&out).unwrap();
        assert!(script.contains(".csv"), "{script}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn parts_list_opens_each_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("two.db");
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("create table a(x); insert into a values (1); create table b(y); insert into b values (8),(9);")
        .unwrap();
    drop(c);
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let parts = crate::reader::list_parts(&db, loaded.kind).unwrap();
    let mut app = App::new(Sheet::parts_list(0, loaded, parts), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("tables") && title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("j <CR>").await;
    assert!(title(&h).contains("› b ") && title(&h).contains("row 1/2"), "{}", title(&h));
}

/// S-42 D: an HTML page lists its tables and links, a zip its members;
/// `<CR>` opens one.
#[tokio::test(flavor = "multi_thread")]
async fn html_and_zip_list_their_parts() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("p.html");
    std::fs::write(
        &page,
        "<h2>Prices</h2><table id=prices><tr><th>item</th><th>usd</th></tr>\
         <tr><td>tea</td><td>3</td></tr><tr><td>jam</td><td>5</td></tr></table>",
    )
    .unwrap();
    let loaded = crate::reader::open(page.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h)); // prices, links
    assert!(h.screen().contains("prices"), "{}", h.screen());
    h.keys("<CR>").await;
    assert!(title(&h).contains("› prices ") && title(&h).contains("row 1/2"), "{}", title(&h));
    assert_eq!(first_cell(&h), "tea", "{}", h.screen());

    let zip = dir.path().join("a.zip");
    {
        use std::io::Write;
        let mut z = ::zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        z.start_file("d/n.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"n\n1\n2\n3\n").unwrap();
        z.finish().unwrap();
    }
    let loaded = crate::reader::open(zip.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("members") && title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("<CR>").await;
    assert!(title(&h).contains("d/n.csv") && title(&h).contains("row 1/3"), "{}", title(&h));
}

/// `vdrs two.db:b` opens the table, not the list of tables.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_part_opens_as_its_table() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).display().to_string();
    let conn = rusqlite::Connection::open(at("two.db")).unwrap();
    conn.execute_batch("create table a(x); create table b(y); insert into b values (7);").unwrap();
    let mut names = vec![at("two.db:b")];
    if crate::duckdb::tests::have_duckdb() {
        let sql = "create table a(x int); create table b(y int); insert into b values (7)";
        crate::duckdb::exec(at("two.duckdb").as_ref(), sql).unwrap();
        names.push(at("two.duckdb:main.b"));
    }
    for name in names {
        let loaded = crate::reader::open(name.as_ref(), None).unwrap();
        let s = Sheet::opened(0, loaded);
        assert!(matches!(s.origin, Origin::File), "{name}");
        assert_eq!(csv_text(&s, b','), "y\n7\n", "{name}");
    }
}

/// A `.tar.zst` lists its members (S-67 §3); `<CR>` opens a CSV member, and
/// a zip member opens as its own members list.
#[tokio::test(flavor = "multi_thread")]
async fn compressed_tar_opens_members_and_a_nested_zip() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let mut zipped = std::io::Cursor::new(Vec::new());
    {
        let mut z = ::zip::ZipWriter::new(&mut zipped);
        z.start_file("in.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"k\n7\n8\n").unwrap();
        z.finish().unwrap();
    }
    let zipped = zipped.into_inner();
    let mut b = ::tar::Builder::new(Vec::new());
    for (name, body) in [("d/n.csv", &b"n\n1\n2\n3\n"[..]), ("inner.zip", &zipped[..])] {
        let mut h = ::tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        b.append_data(&mut h, name, body).unwrap();
    }
    let tar = dir.path().join("a.tar.zst");
    std::fs::write(&tar, zstd::stream::encode_all(&b.into_inner().unwrap()[..], 0).unwrap())
        .unwrap();
    let loaded = crate::reader::open(tar.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("members") && title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("<CR>").await;
    assert!(title(&h).contains("d/n.csv") && title(&h).contains("row 1/3"), "{}", title(&h));
    h.keys("q j <CR>").await;
    assert!(title(&h).contains("inner.zip") && title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("<CR>").await;
    assert!(title(&h).contains("in.csv") && title(&h).contains("row 1/2"), "{}", title(&h));
    assert_eq!(first_cell(&h), "7", "{}", h.screen());
}

/// `vdrs a.csv b.csv`: a sheet per file, the first on top; `q` uncovers and
/// loads the next, as VisiData's stack.
#[tokio::test(flavor = "multi_thread")]
async fn command_line_files_open_as_a_stack_first_on_top() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.csv"), dir.path().join("b.csv"));
    std::fs::write(&a, "x\n1\n2\n").unwrap();
    std::fs::write(&b, "y\n7\n8\n9\n").unwrap();
    let [first, second] = [&a, &b].map(|p| crate::reader::open(p.as_os_str(), None).unwrap());
    let mut app = App::with_files(first, vec![second], None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("a.csv") && title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("q").await;
    assert!(title(&h).contains("b.csv") && title(&h).contains("row 1/3"), "{}", title(&h));
    assert_eq!(first_cell(&h), "7", "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn duckdb_index_exec_sql_open_and_save() {
    if !crate::duckdb::tests::have_duckdb() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.duckdb");
    let mut df = df!("id" => [1i64, 2], "note" => ["a", "b"]).unwrap();
    crate::duckdb::save(&mut df, &db, "t").unwrap();
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::parts_list(0, loaded, Vec::new()), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("tables") && title(&h).contains("row 1/1"), "{}", title(&h));
    // DDL: nothing to show, the index reloads in place.
    h.ex("exec-sql CREATE SCHEMA o; CREATE TABLE o.t AS SELECT 42 AS x").await;
    assert!(title(&h).contains("tables") && title(&h).contains("row 1/2"), "{}", title(&h));
    // Same name, other schema: `<CR>` opens o.t, not main.t.
    h.keys("j <CR>").await;
    assert!(title(&h).contains("› o.t ") && title(&h).contains("row 1/1"), "{}", title(&h));
    // A query from a table sheet runs in its file and opens the rows.
    h.ex("exec-sql SELECT count(*) AS n FROM main.t").await;
    let n = h
        .app
        .sheets
        .active()
        .window()
        .unwrap()
        .column("n")
        .unwrap()
        .get(0)
        .unwrap()
        .try_extract::<i64>()
        .unwrap();
    assert_eq!(n, 2);
    // `:save` into another .duckdb: a table named after the sheet.
    h.keys("q").await;
    let out = dir.path().join("out.duckdb");
    h.ex(&format!("save {}", out.display())).await;
    let ix = crate::duckdb::index(&out).unwrap();
    assert_eq!(ix.column("name").unwrap().get(0).unwrap().get_str(), Some("t"));
    assert_eq!(ix.column("cols").unwrap().get(0).unwrap().try_extract::<i64>().unwrap(), 1); // Back on the index, cursor on o.t's row: dropping it leaves one row.
    h.keys("q").await;
    h.ex("exec-sql DROP TABLE o.t").await;
    assert!(title(&h).contains("tables") && title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("<CR>").await;
    assert!(title(&h).contains("› main.t "), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn pivot_prompt_previews_live() {
    let mut h = Harness::new(20).await;
    h.keys(":").await;
    h.type_no_enter("pivot grp").await;
    assert!(h.screen().contains("next: <on>"), "{}", h.screen());
    h.type_no_enter(" nope").await;
    assert!(h.screen().contains("unknown column: nope"), "{}", h.screen());
    for _ in 0..4 {
        h.keys("<BS>").await;
    }
    h.type_no_enter("na").await; // half-typed: still a hint, not an error
    assert!(h.screen().contains("next: <on>"), "{}", h.screen());
    h.type_no_enter("me id").await;
    let screen = h.screen();
    assert!(screen.contains("pivot preview"), "{screen}");
    assert!(screen.contains("name_1"), "{screen}"); // pivoted column header
    h.type_no_enter(" bogus").await; // S-85: a fourth positional is an error
    assert!(h.screen().contains("too many arguments: bogus"), "{}", h.screen());
    for _ in 0.." bogus".len() {
        h.keys("<BS>").await;
    }
    h.type_no_enter(" agg=bogus").await; // bad agg: error in the panel, no toast
    assert!(h.screen().contains("unknown agg: bogus"), "{}", h.screen());
    assert!(h.app.toast.is_none());
    h.keys("<C-u>").await;
    h.type_no_enter("pivot grp,na").await; // a half-typed second index item
    assert!(h.screen().contains("next: <index"), "{}", h.screen());
    h.keys("<Esc>").await;
    assert!(!h.screen().contains("pivot"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn select_equal_and_freq_dive_match_datetimes() {
    let mut h = csv(b"t,y\n2024-01-02 03:04:05,a\n2024-01-03 03:04:05,b\n").await;
    h.keys(",").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    h.keys("F").await;
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/1"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn row_diff_tells_null_cells_from_missing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let b = dir.path().join("b.csv");
    std::fs::write(&b, "id,v,w\n1,z,1\n2,,1\n3,y,1\n4,y,\n6,y,1\n").unwrap();
    let mut h = csv(b"id,v,w\n1,,1\n2,x,1\n3,y,1\n4,y,9\n5,y,1\n").await;
    h.ex(&format!("diff {} id", b.display())).await;
    let mut df = h.app.sheets.active().view_plan().collect().unwrap();
    df = df.sort(["id"], Default::default()).unwrap();
    let tags: Vec<_> = df.column("__diff").unwrap().str().unwrap().iter().flatten().collect();
    assert_eq!(tags, ["changed", "changed", "changed", "only_a", "only_b"]);
    assert!(!df.get_column_names().iter().any(|n| n.starts_with("__vdrs")));
}

#[tokio::test(flavor = "multi_thread")]
async fn w_works_on_a_key_column_and_with_text_null() {
    let mut h = csv(b"a,b\nx,1\ny,2\n").await;
    h.keys("! W").await;
    assert_eq!(h.app.toast, None);
    assert!(title(&h).contains("pivot(a)"), "{}", title(&h));
    let mut h = csv(b"a,b\nnull,1\n,2\n").await;
    h.keys("W").await;
    assert_eq!(h.app.toast, None);
    assert!(h.screen().contains("null"), "{}", h.screen());
    assert!(h.screen().contains('2'), "two rows count as null: {}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn freq_dive_survives_renaming_the_value_column() {
    let mut h = csv(b"a\nx\ny\nx\n").await;
    h.keys("F ").await;
    h.prompt("^", "val").await;
    h.keys("<CR>").await;
    assert_eq!(h.app.toast, None);
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_file_open_is_reported_and_keeps_the_sheet() {
    let mut h = csv(b"a\n1\n").await;
    for cmd in ["tail /no/such.csv", "diff /no/such.csv a", "join /no/such.csv a"] {
        h.ex(cmd).await;
        assert!(h.app.toast.as_deref().is_some_and(|t| t.contains("/no/such")), "{cmd}");
        assert_eq!(h.app.sheets.len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sheet_changed_from_gc_redraws_when_raised_from_the_sheet_list() {
    let mut h = Harness::new(5).await;
    h.keys("F").await; // the base sheet is not under the columns sheet
    h.keys("g C").await;
    h.keys("g j k k k d").await; // hide the base sheet's `id`, after the freq's columns
    h.keys("S").await;
    h.keys("<CR>").await; // switcher row 1: the base sheet
    // The crumbs end at the active sheet, raised to the top.
    let t = title(&h);
    let crumb = t.rsplit('›').next().unwrap_or_default();
    assert!(!crumb.contains("freq") && !crumb.contains("columns"), "{t}");
    let hd = h.screen().lines().nth(1).unwrap().to_string();
    assert!(!hd.contains("id") && hd.contains("name"), "{hd}");
}

#[tokio::test(flavor = "multi_thread")]
async fn hits_sheet_lists_hits_and_enter_jumps_back() {
    let mut h = Harness::new(30).await;
    h.keys("]").await; // sort by id descending: hit rows are view rows
    h.ex("hits name_2").await; // name_2, name_20..29
    assert!(title(&h).contains("hits(name_2)") && title(&h).contains("row 1/11"), "{}", title(&h));
    let df = h.app.sheets.active().window().unwrap().clone();
    assert_eq!(df.column("column").unwrap().str().unwrap().get(0), Some("name"));
    assert_eq!(df.column("value").unwrap().str().unwrap().get(0), Some("name_29"));
    h.keys("j <CR>").await;
    assert_eq!(h.current_column(), "name");
    assert!(title(&h).contains("row 3/30"), "{}", title(&h)); // name_28: 3rd by id desc
    assert_eq!(h.app.sheets.len(), 2, "the hit sheet stays");
}

#[test]
fn hits_cap_says_so() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(tmp, "a").unwrap();
    for _ in 0..50 {
        writeln!(tmp, "x").unwrap();
    }
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let s = Sheet::from_source(0, loaded);
    let (hits, capped) = Sheet::hits_from(&s, 1, "x", 10).unwrap();
    assert!(capped);
    assert_eq!(hits.plan.collect().unwrap().height(), 10);
}

/// A chain refreshes parents first: the freq of a dive follows the base.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_walks_the_lineage_parents_first() {
    let mut h = csv(b"id,region\n1,a\n2,b\n3,a\n4,c\n").await;
    h.keys("g s \"").await; // a copy of all four rows (selected)
    h.keys("l F").await;
    assert!(title(&h).ends_with("/3"), "{}", title(&h));
    let base = h.app.sheets.iter().next().unwrap().name.clone();
    raise(&mut h, &base).await;
    h.keys("g z |").await; // filter the base
    h.type_("^a$").await;
    raise(&mut h, "freq(").await;
    assert!(title(&h).contains("freq("), "{}", title(&h));
    h.keys("<C-r>").await;
    assert!(title(&h).ends_with("/1"), "{}", title(&h));
}

/// Edits made on a derived sheet are replayed onto the refreshed rows.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_keeps_the_edits() {
    let mut h = csv(b"id,region\n1,a\n2,b\n3,a\n").await;
    h.keys("g s").await;
    h.keys("\"").await;
    h.ex("derive dbl = id * 2").await;
    h.keys("<C-r>").await;
    assert!(title(&h).contains("selected"), "{}", title(&h));
    let v = view_csv(&h);
    assert!(v.starts_with("id,dbl,region") && v.contains("3,6,a"), "{v}");
}

/// The active sheet shows `want`, and so does its SQL export.
fn shows(h: &Harness, want: &str) {
    assert_eq!(view_csv(h), want, "{}", status(h));
    let sql = crate::export::to_sql(h.app.sheets.active()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let got = crate::app::golden::duckdb_csv(&sql, dir.path()).unwrap();
    let table = |csv: &str| crate::app::golden::table(csv, true);
    assert_eq!(table(&got), table(want), "{sql}");
}

/// A file that `:join` or `:diff` reads is no open sheet: a refresh keeps its
/// rows, and an edit of its cell stays on the join. The first open sheet has
/// the same column names.
#[tokio::test(flavor = "multi_thread")]
async fn a_joined_file_is_not_an_open_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("right.csv");
    std::fs::write(&file, "k,v\na,7\nb,2\n").unwrap();
    for cmd in ["join", "diff"] {
        let mut h = csv(b"k,v\na,1\nb,2\n").await;
        h.ex(&format!("{cmd} {} k", file.display())).await;
        let made = view_csv(&h);
        assert!(made.contains('7'), "{made}");
        h.keys("<C-r>").await;
        assert_eq!(view_csv(&h), made, "{cmd}: {}", status(&h));
        if cmd == "join" {
            h.ex("cursor 1 right_v").await;
            h.prompt("e <C-u>", "9").await;
            assert_eq!(view_csv(&h), made.replace('7', "9"), "{}", status(&h));
            h.keys("q y").await;
            assert_eq!(view_csv(&h), "k,v\na,1\nb,2\n");
        }
    }
}

/// #29: a refresh applies the sheet's own steps once: an edit that reads its
/// own column, and a rename, on each kind of derived sheet.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_applies_each_step_once() {
    let dir = tempfile::tempdir().unwrap();
    let right = dir.path().join("right.csv");
    std::fs::write(&right, "k,r\na,7\nb,8\n").unwrap();
    let join = format!("join {} k", right.display());
    let cases: [(&[&str], &str, &str); 5] = [
        (&["dup"], "x", "k,x\na,2\nb,3\na,4\n"),
        (&["select k = 'a'", "dupsel"], "x", "k,x\na,2\na,4\n"),
        (
            &["cursor 1 k", "freq_col"],
            "count",
            "k,count,percent,histogram\na,3,66.67,■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■\nb,2,33.33,■■■■■■■■■■■■■■■■■■■\n",
        ),
        (
            &["pivot k k x", "cursor 1 b", "addcol-aggr max"],
            "x_max",
            "k,a,b,x_max\na,4,,4\nb,,2,3\n",
        ),
        (&[&join], "r", "k,x,r\na,1,8\na,3,8\nb,2,9\n"),
    ];
    for (make, column, want) in cases {
        let mut h = csv(b"k,x\na,1\nb,2\na,3\n").await;
        for ex in make {
            h.ex(ex).await;
        }
        h.ex(&format!("cursor 1 {column}")).await;
        h.ex(&format!("derive {column} = {column} + 1")).await;
        let made = view_csv(&h);
        assert_eq!(made, want, "{make:?} {}", status(&h));
        for _ in 0..2 {
            h.keys("<C-r>").await;
            shows(&h, want);
        }
        h.ex("rename y").await;
        let want = want.replacen(column, "y", 1);
        for _ in 0..2 {
            h.keys("<C-r>").await;
            shows(&h, &want);
        }
    }
}

/// #29: the same for a linked copy that follows its parent, and for a sort
/// made while the refresh runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_followed_change_applies_each_step_once() {
    let mut h = csv(b"x\n1\n2\n3\n").await;
    let base = h.app.sheets.active().name.clone();
    h.ex("dup").await;
    h.ex("derive x = x + 1").await;
    h.ex("link").await;
    raise(&mut h, &base).await;
    h.ex("filter-expr x > 1").await;
    raise(&mut h, "copy of").await;
    h.pump().await;
    shows(&h, "x\n3\n4\n");
    // the key and the sort come before the job lands
    h.app.dispatch(Action::Refresh);
    h.app.dispatch(Action::SortDesc);
    h.pump().await;
    shows(&h, "x\n4\n3\n");
}

/// S-109: the state of a column follows its rename, goes to its copy, and
/// leaves with it when a refresh finds the column gone.
#[tokio::test(flavor = "multi_thread")]
async fn column_state_follows_the_column() {
    let mut h = csv(b"id,x\n1,1.25\n2,2.5\n").await;
    h.keys("g s").await;
    h.keys("\"").await; // a copy of both rows
    h.keys("l %").await; // a float
    h.keys("+").await;
    h.type_("mean").await;
    h.ex("sort x").await;
    h.ex("rename y").await;
    let v = &h.app.sheets.active().view;
    assert_eq!((&*v.type_casts[0].0, &*v.aggregators[0].0, &*v.sort[0].column), ("y", "y", "y"));
    h.keys("'").await;
    let v = &h.app.sheets.active().view;
    assert!(v.type_casts.iter().any(|(c, _)| c == "y_frozen"), "{:?}", v.type_casts);
    assert!(v.aggregators.iter().any(|(c, _)| c == "y_frozen"), "{:?}", v.aggregators);
}

/// S-109: a rename keeps the width the user set and where the cells start.
#[tokio::test(flavor = "multi_thread")]
async fn rename_keeps_the_width_and_the_scroll() {
    let mut h = csv(b"id,text\n1,one two three four five\n2,b\n").await;
    h.keys("l").await;
    h.keys("z -").await; // half as wide
    h.keys("z l").await;
    let state = |h: &Harness, c: &str| {
        let v = &h.app.sheets.active().view;
        (v.width_set.get(c).copied(), v.cell_pan.get(c).copied())
    };
    let before = state(&h, "text");
    assert!(before.0.is_some() && before.1.is_some(), "{before:?}");
    let shown = h.app.sheets.active().state.widths.clone();
    h.ex("rename note").await;
    assert_eq!(state(&h, "note"), before);
    assert_eq!(state(&h, "text"), (None, None));
    assert_eq!(h.app.sheets.active().state.widths, shown);
}

/// S-109: vdrs names its temporary columns `__vdrs_…`, so no command makes a
/// column of the user with such a name.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_column_cant_take_a_reserved_name() {
    let mut h = csv(b"id,x\n1,2\n2,3\n").await;
    for ex in [
        "rename __vdrs_fmt_0",
        "derive __vdrs_hit = id + 1",
        "addcol-aggregate sum col=x name=__vdrs_n",
        "sql SELECT id AS __vdrs_rid FROM self",
    ] {
        h.ex(ex).await;
        h.pump().await;
        assert!(status(&h).contains("names starting with __vdrs_ are reserved"), "{}", status(&h));
        assert_eq!(view_csv(&h), "id,x\n1,2\n2,3\n", "{ex}");
    }
    // a file that has one opens (but see `ROW_ID`), and `:rename` gives it another name
    let mut h = csv(b"__vdrs_x,y\n1,2\n").await;
    h.ex("rename x").await;
    assert_eq!(view_csv(&h), "x,y\n1,2\n");
}

/// S-109: a copy of a column shows as many decimals, in the same width.
#[tokio::test(flavor = "multi_thread")]
async fn a_column_copy_keeps_the_decimals_and_the_width() {
    let mut h = csv(b"id,x\n1,1.23456\n2,2.5\n").await;
    h.keys("l").await;
    h.ex("precision 1").await;
    h.keys("z -").await;
    h.keys("'").await;
    let v = &h.app.sheets.active().view;
    assert_eq!(v.precision_of("x_frozen"), Some(1));
    assert_eq!(v.width_set.get("x_frozen"), v.width_set.get("x"));
    h.keys("U").await;
    h.keys("z '").await; // the copy takes the name and the place
    let v = &h.app.sheets.active().view;
    assert_eq!(v.precision_of("x"), Some(1));
    assert!(v.width_set.contains_key("x"), "{:?}", v.width_set);
}

/// S-109: a refresh that finds a column gone drops the filter on it, and says
/// so: more rows show.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_drops_the_filter_on_a_gone_column() {
    for filter in ["filter zone ^a$", "filter-expr zone = 'a'"] {
        let mut h = csv(b"id,zone\n1,a\n2,b\n3,a\n").await;
        let base = h.app.sheets.iter().next().unwrap().name.clone();
        h.keys("g s").await;
        h.keys("\"").await;
        h.keys("l").await;
        h.ex(filter).await;
        assert!(title(&h).ends_with("/2"), "{filter}: {} {}", title(&h), status(&h));
        raise(&mut h, &base).await;
        h.keys("l").await;
        h.ex("rename area").await;
        raise(&mut h, "selected").await;
        h.keys("<C-r>").await;
        assert!(title(&h).ends_with("/3"), "{filter}: {} {}", title(&h), status(&h));
        assert!(status(&h).contains("dropped"), "{filter}: {}", status(&h));
        assert!(status(&h).contains("zone"), "{filter}: {}", status(&h));
        h.keys("U").await;
        assert!(title(&h).ends_with("/2"), "{filter}: {}", title(&h));
    }
}

/// `U` after a refresh puts the lineage back too, so `:export` agrees.
#[tokio::test(flavor = "multi_thread")]
async fn undo_of_refresh_restores_the_lineage() {
    let mut h = csv(b"id,region\n1,a\n2,b\n3,a\n").await;
    h.keys("g s").await;
    h.keys("\"").await;
    let key = |h: &Harness| h.app.sheets.active().state.lineage.as_ref().unwrap().parent.plan_key();
    let before = key(&h);
    let base = h.app.sheets.iter().next().unwrap().name.clone();
    raise(&mut h, &base).await;
    h.prompt("g z |", "^a$").await;
    raise(&mut h, "selected").await;
    h.keys("<C-r>").await;
    assert_ne!(key(&h), before);
    h.keys("U").await;
    assert_eq!(key(&h), before);
}

/// S-38 B: `"` keeps the parent's column widths, as VisiData's copies do.
#[tokio::test(flavor = "multi_thread")]
async fn copies_keep_the_parents_widths() {
    let mut h = csv(b"rep,n\nRichardson,1\nAl,2\n").await;
    let widths = |h: &Harness| h.app.sheets.active().state.widths.clone();
    let parent = widths(&h);
    h.keys("j s \"").await;
    assert!(title(&h).contains("selected (1 rows)"), "{}", title(&h));
    assert_eq!(widths(&h), parent);
}

/// `:lookup` (S-36 A): their first match per key lands after the cursor;
/// the value follows a key edit and an edit of their sheet; a cycle is
/// refused; their sheet closed, the values stay.
#[tokio::test(flavor = "multi_thread")]
async fn lookup_follows_keys_and_their_sheet() {
    let mut h = Harness::new(4).await; // id 1..4
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.csv");
    std::fs::write(&path, "id,price\n1,10\n2,20\n2,99\n4,40\n").unwrap();
    h.ex(&format!("open {}", path.display())).await;
    let theirs = h.app.sheets.active().id;
    let mine = h.app.sheets.iter().find(|s| s.id != theirs).unwrap().id;
    h.keys("S <CR>").await;
    assert_eq!(h.app.sheets.active().id, mine);
    h.ex(&format!("lookup #{theirs} id price")).await;
    assert_eq!(status(&h), "lookup: 1 rows repeat a id; first match kept");
    assert_eq!(h.current_column(), "price");
    let prices = |h: &Harness| -> Vec<String> {
        view_csv(h).lines().skip(1).map(|l| l.split(',').nth(1).unwrap().to_string()).collect()
    };
    assert_eq!(prices(&h), ["10", "20", "", "40"]);
    // key 3 → 4: the value follows
    h.prompt("j j h e <C-u>", "4").await;
    assert_eq!(prices(&h), ["10", "20", "40", "40"]);
    // their price of 1 → 11, then back here: the lookup catches up
    h.app.sheets.switch_to(theirs);
    h.pump().await;
    h.prompt("g g l e <C-u>", "11").await;
    h.keys("S <CR>").await;
    assert_eq!(h.app.sheets.active().id, mine);
    assert_eq!(prices(&h)[0], "11");
    // theirs looking up mine would be a cycle
    h.app.sheets.switch_to(theirs);
    h.pump().await;
    h.ex(&format!("lookup #{mine} id name")).await;
    assert!(status(&h).contains("looks up this sheet"), "{}", status(&h));
    // their sheet closed: values kept, link frozen
    h.keys("q y").await; // discard their edit
    assert_eq!(h.app.sheets.active().id, mine);
    assert!(status(&h).contains("price keep their values"), "{}", status(&h));
    assert_eq!(prices(&h), ["11", "20", "40", "40"]);
    // one undo takes the column away
    h.keys("U U").await;
    assert!(!view_csv(&h).starts_with("id,price"), "{}", view_csv(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn freq_keys_transpose_join_all_and_open_cell() {
    let mut h = csv(b"k,g,n\na,x,1\nb,x,2\na,x,3\n").await;
    h.keys("!").await;
    h.keys("T").await;
    assert!(
        view_csv(&h).starts_with("k,a,b,a_duplicated_3\ng,x,x,x\nn,1,2,3\n"),
        "{}",
        view_csv(&h)
    );
    h.keys("q g F").await;
    assert!(view_csv(&h).starts_with("k,count,percent,histogram\na,2,66.67,"), "{}", view_csv(&h));
    h.keys("<CR>").await;
    assert_eq!(view_csv(&h), "k,g,n\na,x,1\na,x,3\n");
    h.prompt("q g &", "inner").await;
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("(inner)"), "{}", s.name);
    assert_eq!(s.window().map(|w| w.height()), Some(3), "{}", view_csv(&h));

    let mut h = csv(b"id,tags\n1,\"[{\"\"p\"\":1,\"\"q\"\":\"\"a\"\"},{\"\"p\"\":2}]\"\n").await;
    h.keys("l z <CR>").await;
    assert!(h.app.sheets.active().name.ends_with(".csv[0].tags"));
    assert_eq!(view_csv(&h), "p,q\n1,a\n2,\n");
    h.keys("<CR>").await;
    assert!(h.app.sheets.active().name.ends_with(".csv[0].tags[0]"));
    assert_eq!(view_csv(&h), "key,value\np,1\nq,a\n");
}

/// S-51: `g&` over three sheets. A cell goes back to the sheet it came from,
/// the inner joins' sheets too (S-52), never landing on another row.
#[tokio::test(flavor = "multi_thread")]
async fn join_all_edits_write_back_to_every_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str, text: &str| {
        let p = dir.path().join(n);
        std::fs::write(&p, text).unwrap();
        p.display().to_string()
    };
    // C&B has rows 3, 2, 1; the result's rows 2, 1 are its rows 1, 2
    let b = path("b.csv", "id,w\n1,x\n2,y\n3,t\n");
    let c = path("c.csv", "id,z\n3,s\n2,q\n1,r\n");
    let mut h = csv(b"id,v\n2,b\n1,a\n").await; // A
    for p in [&b, &c] {
        h.ex(&format!("open {p}")).await;
    }
    h.keys("!").await;
    h.prompt("g &", "inner").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n2,q,y,b\n1,r,x,a\n");
    h.prompt("l e <C-u>", "Q").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n2,Q,y,b\n1,r,x,a\n");
    h.prompt("l l e <C-u>", "B").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n2,Q,y,B\n1,r,x,a\n");
    h.prompt("h e <C-u>", "W").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n2,Q,W,B\n1,r,x,a\n");
    let col = |i: usize, c: &str| -> Vec<Option<String>> {
        let s = h.app.sheets.iter().nth(i).unwrap();
        let df = s.view_plan().collect().unwrap();
        let c = df.column(c).unwrap().str().unwrap();
        c.iter().map(|v| v.map(str::to_string)).collect()
    };
    let s = |v: &str| Some(v.to_string());
    assert_eq!(col(0, "v"), [s("B"), s("a")]); // A
    assert_eq!(col(1, "w"), [s("x"), s("W"), s("t")]); // B
    assert_eq!(col(2, "z"), [s("s"), s("Q"), s("r")]); // C
}

/// S-52: a source row `g&` shows on two rows (the inner join doubled it):
/// an edit of its cell shows on both, and lands once in its sheet.
#[tokio::test(flavor = "multi_thread")]
async fn join_all_edit_fans_out_through_inner_joins() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str, text: &str| {
        let p = dir.path().join(n);
        std::fs::write(&p, text).unwrap();
        p.display().to_string()
    };
    let b = path("b.csv", "id,w\n1,x\n1,y\n");
    let c = path("c.csv", "id,z\n1,s\n");
    let mut h = csv(b"id,v\n1,a\n").await; // A
    for p in [&b, &c] {
        h.ex(&format!("open {p}")).await;
    }
    h.keys("!").await;
    h.prompt("g &", "inner").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n1,s,x,a\n1,s,y,a\n");
    h.prompt("l e <C-u>", "S").await;
    assert_eq!(view_csv(&h), "id,z,w,v\n1,S,x,a\n1,S,y,a\n");
    let c = h.app.sheets.iter().nth(2).unwrap();
    assert_eq!(csv_text(c, b','), "id,z\n1,S\n");
}

/// S-51: `gF` over keys with empty cells: `g<CR>` on every row brings back
/// every parent row (nulls match nulls); `g&` append needs no keys.
#[tokio::test(flavor = "multi_thread")]
async fn freq_keys_dive_matches_nulls_and_join_all_appends() {
    let mut h = csv(b"k,g\na,\n,x\na,\n").await;
    h.keys("! l ! g F").await;
    assert!(view_csv(&h).starts_with("k,g,count,percent,histogram\na,,2,"), "{}", view_csv(&h));
    h.keys("g s").await;
    h.keys("g <CR>").await;
    assert_eq!(view_csv(&h), "k,g\na,\n,x\na,\n", "{}", status(&h));

    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "k,g\nz,y\n").unwrap();
    let mut h = csv(b"k,g\na,x\n").await;
    h.ex(&format!("open {}", other.display())).await;
    h.prompt("g &", "append").await;
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("(append)"), "{}", s.name);
    assert_eq!(s.window().map(|w| w.height()), Some(2), "{}", view_csv(&h));
}

/// S-46 B: `zEnter` on a `gF` sheet opens the rows outside the cursor row's
/// keys; `gzEnter` the rows outside every selected row's keys.
#[tokio::test(flavor = "multi_thread")]
async fn dive_except_on_freq_keys() {
    let mut h = csv(b"k,g\na,x\nb,x\na,x\n,y\n").await;
    h.keys("! l ! g F").await;
    assert!(view_csv(&h).starts_with("k,g,count"), "{}", view_csv(&h));
    h.keys("z <CR>").await;
    assert_eq!(view_csv(&h), "k,g\nb,x\n,y\n", "{}", status(&h));
    h.keys("q s s g z <CR>").await;
    assert_eq!(view_csv(&h), "k,g\n,y\n", "{}", status(&h));
    h.keys("q q g z <CR>").await;
    assert_eq!(status(&h), "gz<CR>: only on a frequency sheet");
}

/// A numeric freq sheet keeps first-seen order, not count order; a dive of
/// several of its rows chains them in that order, as VisiData's `openRows`.
#[tokio::test(flavor = "multi_thread")]
async fn numeric_freq_dive_keeps_freq_order() {
    let mut h = csv(b"v\n1\n5\n5\n5\n1\n").await;
    h.keys("F").await;
    assert!(view_csv(&h).starts_with("v,count,percent,histogram\n1,2,"));
    h.keys("g s").await;
    h.keys("g <CR>").await;
    assert_eq!(view_csv(&h), "v\n1\n1\n5\n5\n5\n", "{}", status(&h));
}

/// S-46 B5: `gS` lists the open sheets, then the data sheets quit since the
/// start; `<CR>` on a quit one opens it again, its view as it was left.
/// `S` lists only the open ones.
#[tokio::test(flavor = "multi_thread")]
async fn sheets_all_reopens_a_quit_sheet() {
    let mut h = csv(b"k,v\nx,1\ny,2\nx,3\n").await;
    h.keys("F").await;
    let freq = h.app.sheets.active().id;
    h.keys("j").await;
    h.keys("C").await; // a columns sheet quit isn't kept
    h.keys("q").await;
    h.keys("q").await;
    assert_eq!(h.app.sheets.len(), 1);
    h.keys("S").await;
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 1);
    h.keys("q").await;
    h.keys("g S").await;
    assert_eq!(h.app.sheets.active().name, "<sheets_all>");
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 2);
    h.keys("j").await;
    h.keys("<CR>").await;
    assert_eq!(h.app.sheets.active().id, freq);
    assert_eq!(h.app.sheets.len(), 2);
    assert_eq!(h.app.sheets.active().view.row_cursor, 1);
    h.keys("g S").await; // open again: listed once, on the stack
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 2);
}

/// A binned freq sheet lists its bins in bin order; a dive of several bins
/// chains them in that order, not by count or by first appearance.
#[tokio::test(flavor = "multi_thread")]
async fn binned_freq_dive_keeps_bin_order() {
    let mut h = csv(b"v\n9.5\n0.5\n9.6\n9.7\n").await;
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 2").await;
    h.keys("F").await;
    let freq = view_csv(&h);
    assert!(freq.lines().nth(1).unwrap().contains(",1,"), "{freq}");
    h.keys("g s").await;
    h.keys("g <CR>").await;
    assert_eq!(view_csv(&h), "v\n0.5\n9.5\n9.6\n9.7\n", "{}", status(&h));
}

/// A freq sheet whose source was quit still dives: the quit sheet is kept
/// (`gS`), as VisiData's freq sheet keeps its source.
#[tokio::test(flavor = "multi_thread")]
async fn freq_dives_after_its_source_is_quit() {
    let mut h = csv(b"k\nx\ny\nx\n").await;
    let source = h.app.sheets.active().id;
    h.keys("F").await;
    h.app.sheets.switch_to(source);
    h.keys("q").await;
    assert_eq!(h.app.sheets.len(), 1);
    h.keys("<CR>").await;
    assert_eq!(view_csv(&h), "k\nx\nx\n", "{}", status(&h));
}

/// Open `body` as `name` in `dir`; its sheet id.
async fn open_csv(h: &mut Harness, dir: &std::path::Path, name: &str, body: &str) -> SheetId {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    h.ex(&format!("open {}", path.display())).await;
    h.app.sheets.active().id
}

/// S-36 A: number keys match by value, as Excel's XLOOKUP: an int `1` finds
/// a float `1.0`.
#[tokio::test(flavor = "multi_thread")]
async fn lookup_matches_int_and_float_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let theirs = open_csv(&mut h, dir.path(), "p.csv", "id,price\n1.0,10\n2.5,20\n-3.0,30\n").await;
    open_csv(&mut h, dir.path(), "m.csv", "id\n1\n2\n-3\n").await;
    h.ex(&format!("lookup #{theirs} id price")).await;
    assert_eq!(view_csv(&h), "id,price\n1,10\n2,\n-3,30\n", "{}", status(&h));
}

/// S-36 A: A looks up B, B looks up C. An edit of C reaches A without a
/// visit to B, as a chain of Excel lookups recalculates.
#[tokio::test(flavor = "multi_thread")]
async fn lookup_chain_follows_the_far_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let c = open_csv(&mut h, dir.path(), "c.csv", "id,v\n1,a\n").await;
    let b = open_csv(&mut h, dir.path(), "b.csv", "id\n1\n").await;
    h.ex(&format!("lookup #{c} id v")).await;
    let a = open_csv(&mut h, dir.path(), "a.csv", "id\n1\n").await;
    h.ex(&format!("lookup #{b} id v")).await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n");
    h.app.sheets.switch_to(c);
    h.pump().await;
    h.prompt("g g l e <C-u>", "z").await;
    h.app.sheets.switch_to(a);
    h.app.follow_lookups();
    h.pump().await;
    h.pump().await;
    assert_eq!(view_csv(&h), "id,v\n1,z\n", "{}", status(&h));
}

/// `&` on the sheets list joins the selected sheets (VisiData join-selected),
/// the most recently used first; `diff` keeps the rows one side lacks.
#[tokio::test(flavor = "multi_thread")]
async fn join_the_selected_sheets_and_diff() {
    let dir = tempfile::tempdir().unwrap();
    let (b, c) = (dir.path().join("b.csv"), dir.path().join("c.csv"));
    std::fs::write(&b, "k,b\n2,y\n3,z\n").unwrap();
    std::fs::write(&c, "k,c\n1,p\n").unwrap();
    let mut h = csv(b"k,a\n1,u\n2,v\n").await;
    h.keys("!").await;
    for f in [&b, &c] {
        h.ex(&format!("open {}", f.display())).await;
        h.keys("!").await;
    }
    h.ex("join-all diff").await;
    assert!(status(&h).starts_with("join-all: diff joins two sheets"), "{}", status(&h));
    h.keys("S").await;
    h.prompt("&", "full").await;
    assert_eq!(status(&h), "join-all: select sheets on the stack first (s)");
    h.keys("g g s s").await;
    h.prompt("&", "diff").await;
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("(diff)"), "{}", s.name);
    assert_eq!(view_csv(&h), "k,b,a\n3,z,\n1,,u\n");
    // VisiData's names for the command and for a left join
    h.keys("q").await;
    h.ex("join-selected-outer").await;
    assert!(h.app.sheets.active().name.ends_with("(left)"), "{}", status(&h));
}

/// Keys of two types meet by the text they show, numbers by value.
#[tokio::test(flavor = "multi_thread")]
async fn join_keys_of_two_types_match_as_shown() {
    let dir = tempfile::tempdir().unwrap();
    let right = dir.path().join("r.csv");
    std::fs::write(&right, "k,b\n1,x\nn/a,y\n").unwrap();
    let mut h = csv(b"k,a\n1,u\n2,v\n").await;
    for (key, file) in [("a", "r"), ("b", "data")] {
        h.ex(&format!("join {} {key} inner", right.display())).await;
        assert!(status(&h).ends_with(&format!("has no column {key}")), "{file}: {}", status(&h));
    }
    h.ex(&format!("join {} k outer", right.display())).await;
    assert_eq!(view_csv(&h), "k,a,b\n1,u,x\n2,v,\n", "{}", status(&h));
    let floats = dir.path().join("f.csv");
    std::fs::write(&floats, "k,b\n1.0,x\n2.5,y\n").unwrap();
    h.keys("q").await;
    h.ex(&format!("join {} k inner", floats.display())).await;
    assert_eq!(h.app.sheets.active().window().map(|w| w.height()), Some(1), "{}", view_csv(&h));
}

/// `:join-all` joins every sheet on the stack; `append` needs no key column.
#[tokio::test(flavor = "multi_thread")]
async fn join_all_from_the_ex_line() {
    let mut h = csv(b"k,n\na,1\nb,2\n").await;
    h.ex("dup").await;
    h.ex("join-all inner").await;
    assert_eq!(status(&h), "join-all: no key columns");
    h.ex("join-all sideways").await;
    assert_eq!(status(&h), "usage: :join-all <inner|left|full|merge|extend|append|concat|diff>");
    h.ex("join-all append").await;
    assert_eq!(view_csv(&h), "k,n\na,1\nb,2\na,1\nb,2\n");
}

/// S-68: `Ctrl+P` lists the status messages, `Ctrl+E` / `gCtrl+E` the
/// errors, `zCtrl+E` why a cell is an error, `Ctrl+T` the jobs; `gO` asks the
/// run loop to edit `init.lua`.
#[tokio::test(flavor = "multi_thread")]
async fn statuses_errors_jobs_and_open_config() {
    let mut h = csv(b"a\n1\nx\n").await;
    h.keys("<C-e>").await;
    assert_eq!(status(&h), "no errors");
    h.prompt("z r", "9").await; // a status: out of range
    h.ex("nosuchcommand").await; // an error
    h.prompt("z =", "nosuchfn(a)").await; // an error from a command's own check
    assert!(status(&h).starts_with("setcell-expr"), "{}", status(&h));
    h.keys("<C-p>").await;
    let out = view_csv(&h);
    assert!(out.starts_with("time,sheet,kind,text\n"), "{out}");
    assert!(out.contains("status,row 9 out of range"), "{out}");
    assert!(out.contains(",error,"), "{out}");
    h.keys("q <C-e>").await;
    assert_eq!(h.app.sheets.active().name, "error");
    assert_eq!(view_csv(&h).lines().count(), 2, "{}", view_csv(&h));
    assert!(view_csv(&h).contains("setcell-expr: "), "{}", view_csv(&h));
    h.keys("q").await;
    h.keys("# j").await; // `x` isn't an int
    h.keys("z <C-e>").await;
    let out = view_csv(&h);
    assert!(out.contains("a,x,i64,\"\"\"x\"\" doesn't read as"), "{out} {}", status(&h));
    h.keys("q k z <C-e>").await;
    assert_eq!(status(&h), "no error in this cell");
    h.keys("<C-t>").await;
    assert_eq!(h.app.sheets.active().name, "jobs");
    assert_eq!(view_csv(&h), "id,sheet,job,seconds\n");
    h.keys("g O").await;
    let Some(TerminalRequest::EditConfig(path)) = h.app.terminal_requests.pop_front() else {
        panic!("gO asks for the editor")
    };
    assert!(path.ends_with("vdrs/init.lua"), "{}", path.display());
}

/// `dedupe_rows` of no rows is refused, as `"` with none selected: a session
/// replays a dedupe sheet as a copy of its rows.
#[tokio::test(flavor = "multi_thread")]
async fn dedupe_of_no_rows_is_refused() {
    let mut h = csv(b"k\na\na\n").await;
    h.ex("filter k zzz").await;
    let n = h.app.sheets.len();
    h.ex("dedupe_rows").await;
    assert_eq!(h.app.sheets.len(), n, "{}", h.screen());
    assert!(h.screen().contains("dedupe: no rows"), "{}", h.screen());
}

/// Freq's percent rounds half to even, as VisiData's `%.2f` shows it:
/// 1 of 32 rows is 3.125%, shown as 3.12.
#[tokio::test(flavor = "multi_thread")]
async fn freq_percent_rounds_half_to_even() {
    let body = format!("k\na\n{}", "b\n".repeat(31));
    let mut h = csv(body.as_bytes()).await;
    h.keys("F").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    let pct: Vec<Option<f64>> = df.column("percent").unwrap().f64().unwrap().iter().collect();
    assert_eq!(pct, [Some(96.88), Some(3.12)], "{}", h.screen());
}

/// `F` on a list column (`addcol-window`) and `<CR>` on a row open the rows
/// holding that list, `,` selects them, and a regex filter reads its text:
/// each compares the list as its JSON text.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_column_counts_dives_selects_and_filters() {
    let mut h = csv(b"k\na\nb\na\n").await;
    h.ex("addcol-window 0 0").await;
    h.keys("F").await;
    h.keys("<CR>").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2, "{}", h.screen()); // ["a"] twice
    h.keys("q q").await;
    h.keys(",").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 2, "{}", h.screen());
    h.ex("filter k_window b").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 1, "{}", h.screen());
}

/// S-101 §6: `<A-N>` goes to a sheet by its place in opening order, which
/// the sheets list shows; `:jump-sheet` by name, `g<C-^>` to the bottom one.
#[tokio::test(flavor = "multi_thread")]
async fn sheets_have_numbers_and_names_to_jump_to() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(2).await;
    let first = h.app.sheets.active().id;
    let a = open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    let b = open_csv(&mut h, dir.path(), "b.csv", "x\n2\n").await;
    h.keys("<A-1>").await;
    assert_eq!(h.app.sheets.active().id, first);
    // the order of the stack changed; the numbers did not
    h.keys("<A-2>").await;
    assert_eq!(h.app.sheets.active().id, a);
    h.keys("<A-9>").await;
    assert_eq!((h.app.sheets.active().id, status(&h).as_str()), (a, "no sheet 9"));
    h.keys("S").await;
    let list = view_csv(&h);
    let numbers: Vec<_> = list.lines().skip(1).map(|l| l.split(',').nth(1).unwrap()).collect();
    assert_eq!(numbers, ["3", "1", "2"], "{list}");
    // from the list: it closes, as on <CR>
    h.keys("<A-3>").await;
    assert_eq!((h.app.sheets.active().id, h.app.sheets.len()), (b, 3));
    // the stack is first, a, b
    h.keys("g <C-^>").await;
    assert_eq!(h.app.sheets.active().id, first);
    h.ex("rename-sheet my data").await;
    assert_eq!(h.app.sheets.active().name, "my data");
    let name = h.app.sheets.find_by_id(a).unwrap().name.clone();
    h.ex(&format!("jump-sheet {name}")).await;
    assert_eq!(h.app.sheets.active().id, a);
    h.ex("jump-sheet my data").await;
    assert_eq!(h.app.sheets.active().id, first);
    h.ex("jump-sheet nosuch").await;
    assert_eq!(status(&h), "jump-sheet: no sheet nosuch");
}

/// S-101 §6: `g>` `g<` walk the list a sheet was opened from, in the list's
/// order now, one sheet in the place of the other.
#[tokio::test(flavor = "multi_thread")]
async fn next_and_previous_file_take_this_sheets_place() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    for n in ["a", "b", "c"] {
        std::fs::write(files.join(format!("{n}.csv")), format!("x\n{n}\n")).unwrap();
    }
    let mut h = Harness::new(1).await;
    h.keys("g >").await;
    assert_eq!(status(&h), "this sheet was not opened from a list of files or tables");
    h.ex(&format!("open {}", files.display())).await;
    let list = h.app.sheets.active().id;
    h.ex("sort filename").await;
    // the path still opens when its columns are hidden
    h.ex("cursor 1 directory").await;
    h.keys("- <CR>").await;
    assert_eq!(view_csv(&h), "x\na\n", "{}", status(&h));
    h.keys("g <").await;
    assert!(status(&h).contains("a.csv is the first of"), "{}", status(&h));
    h.keys("g >").await;
    assert_eq!((view_csv(&h).as_str(), h.app.sheets.len()), ("x\nb\n", 3), "{}", status(&h));
    h.keys("g >").await;
    assert_eq!(view_csv(&h), "x\nc\n");
    h.keys("g >").await;
    assert!(status(&h).contains("c.csv is the last of"), "{}", status(&h));
    h.keys("g <").await;
    assert_eq!(view_csv(&h), "x\nb\n");
    // an edit, or a guard, asks first
    h.prompt("e <C-u>", "z").await;
    h.keys("g >").await;
    assert!(h.screen().contains("discard 1 edit to"), "{}", h.screen());
    h.keys("n").await;
    assert_eq!((view_csv(&h).as_str(), status(&h).as_str()), ("x\nz\n", "kept the edits"));
    h.keys("g > y").await;
    assert_eq!(view_csv(&h), "x\nc\n");
    // the list is under it, its cursor on this file
    h.keys("q").await;
    assert_eq!(h.app.sheets.active().id, list);
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);
    // in the list's order now
    h.ex("sort -filename").await;
    h.ex("cursor 1").await;
    h.keys("<CR>").await;
    h.keys("g >").await;
    assert_eq!(view_csv(&h), "x\nb\n", "{}", status(&h));
}

/// S-101 §6: `g>` goes from table to table of one file.
#[tokio::test(flavor = "multi_thread")]
async fn next_table_of_the_file_takes_this_ones_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    open_csv(&mut h, dir.path(), "b.csv", "x\n2\n").await;
    for file in ["all.xlsx", "all.zip"] {
        let file = dir.path().join(file);
        h.ex(&format!("save-all {}", file.display())).await;
        h.ex(&format!("open {}", file.display())).await;
        h.ex("cursor 2").await;
        h.keys("<CR>").await;
        assert_eq!(view_csv(&h), "x\n1\n", "{}: {}", file.display(), status(&h));
        h.keys("g >").await;
        assert_eq!(view_csv(&h), "x\n2\n", "{}: {}", file.display(), status(&h));
        h.keys("q q").await;
        assert_eq!(h.app.sheets.len(), 3);
    }
}

/// S-101 §6: a guarded sheet asks before it closes, also without edits.
#[tokio::test(flavor = "multi_thread")]
async fn a_guarded_sheet_asks_before_it_closes() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    h.ex("guard-sheet").await;
    h.keys("q").await;
    assert!(h.screen().contains("close guarded sheet "), "{}", h.screen());
    h.keys("n").await;
    assert_eq!((h.app.sheets.len(), status(&h).as_str()), (2, "kept open"));
    h.keys("g q").await;
    assert!(h.screen().contains("quit with a guarded sheet open?"), "{}", h.screen());
    h.keys("n").await;
    assert!(!h.app.quit);
    h.ex("guard-sheet-off").await;
    h.keys("q").await;
    assert_eq!(h.app.sheets.len(), 1);
}

/// S-101 §6: a session keeps a sheet's new name and its guard.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_keeps_sheet_names_and_guards() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    h.ex("rename-sheet my data").await;
    h.ex("guard-sheet").await;
    let session = dir.path().join("s.vdrs");
    h.ex(&format!("mksession {}", session.display())).await;
    h.ex("guard-sheet-off").await;
    h.keys("q").await;
    h.ex(&format!("source {}", session.display())).await;
    let s = h.app.sheets.active();
    assert!(s.name == "my data" && s.state.on_stack.guarded, "{}: {}", s.name, status(&h));
}

/// S-103: a second `S` brings the open list up to date, with its selection.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_sheets_list_is_the_first_one_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(2).await;
    let a = open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    h.keys("S j s g g F S").await; // selects `a`, then a freq sheet of the list
    let lists =
        h.app.sheets.iter().filter(|s| matches!(s.origin, Origin::SheetSwitcher { .. })).count();
    assert_eq!((lists, view_csv(&h).lines().count()), (1, 4), "{}", view_csv(&h));
    let picked: Vec<_> = h.app.picked_sheets("test").unwrap().iter().map(|s| s.id).collect();
    assert_eq!(picked, [a]);
}

/// S-103: a log and `:jump-sheet` may name a file's sheet as VisiData does,
/// without its folder and extension.
#[tokio::test(flavor = "multi_thread")]
async fn jump_sheet_takes_the_short_name_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(2).await;
    let a = open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    open_csv(&mut h, dir.path(), "b.csv", "x\n2\n").await;
    h.ex("jump-sheet a").await;
    assert_eq!(h.app.sheets.active().id, a, "{}", status(&h));
}

/// S-103: a copy, a keyed join and a dive keep the key columns, as VisiData's do.
#[tokio::test(flavor = "multi_thread")]
async fn copies_and_joins_keep_the_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(2).await;
    let a = open_csv(&mut h, dir.path(), "a.csv", "x,y\n1,2\n").await;
    let b = open_csv(&mut h, dir.path(), "b.csv", "y,x\n3,1\n").await;
    let keys = |h: &Harness| h.app.sheets.active().view.keys.clone();
    h.keys("l ! g \"").await;
    assert_eq!(keys(&h), ["x"], "{}", status(&h));
    h.keys("q s \"").await;
    assert_eq!(keys(&h), ["x"], "{}", status(&h));
    h.keys("q").await;
    assert_eq!(h.app.sheets.active().id, b);
    h.keys("!").await; // `x` is no key now, so the join itself makes it one
    assert!(keys(&h).is_empty());
    h.ex(&format!("join #{a} x inner")).await;
    assert_ne!(h.app.sheets.active().id, b, "{}", status(&h));
    assert_eq!(keys(&h), ["x"], "{}", status(&h));
}

/// S-103: `<C-r>` on a list of tables reads the list again.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_lists_the_tables_of_a_database_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"x\n1\n").await;
    let db = dir.path().join("t.sqlite");
    let run = |sql: &str| rusqlite::Connection::open(&db).unwrap().execute_batch(sql).unwrap();
    run("CREATE TABLE a (x); CREATE TABLE b (x);");
    h.ex(&format!("open {}", db.display())).await;
    let before = view_csv(&h).lines().count();
    run("CREATE TABLE c (x);");
    h.keys("<C-r>").await;
    assert_eq!(view_csv(&h).lines().count(), before + 1, "{}", status(&h));
    assert!(status(&h).ends_with("t.sqlite: 3 tables"), "{}", status(&h));
}

/// S-103: `gC` lists the last opened sheet first, also after it is built again.
#[tokio::test(flavor = "multi_thread")]
async fn the_columns_of_all_sheets_start_with_the_last_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"z\n1\n").await;
    open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    open_csv(&mut h, dir.path(), "b.csv", "y\n2\n").await;
    let names = |h: &Harness| -> Vec<String> {
        let df = h.app.sheets.active().view_plan().collect().unwrap();
        let c = df.column("name").unwrap().str().unwrap().clone();
        c.iter().flatten().map(String::from).collect()
    };
    h.keys("g C").await;
    assert_eq!(names(&h), ["y", "x", "z"]);
    h.keys("d").await; // hides `y`; the list is built again
    assert_eq!(names(&h), ["y", "x", "z"]);
}

/// The columns of all sheets and the sheets list keep their kind and their
/// new name after a rename, when they are built again.
#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_list_sheet_is_built_again_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"z\n1\n").await;
    open_csv(&mut h, dir.path(), "a.csv", "x\n1\n").await;
    h.keys("g C").await;
    let rows = |h: &Harness| h.app.sheets.active().view_plan().collect().unwrap().height();
    assert_eq!(rows(&h), 2);
    h.ex("rename-sheet mine").await;
    h.keys("d").await; // hides a column: the list is built again
    assert_eq!((h.app.sheets.active().name.as_str(), rows(&h)), ("mine", 2));
    h.keys("q S").await;
    h.ex("rename-sheet list").await;
    let before = h.app.sheets.len();
    h.keys("S").await;
    assert_eq!((h.app.sheets.active().name.as_str(), h.app.sheets.len()), ("list", before));
}

/// A chain of lookups on tables longer than Polars prints in a plan: an edit
/// of a middle row still reaches the far sheet.
#[tokio::test(flavor = "multi_thread")]
async fn lookup_chain_follows_a_middle_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let ids: String = (0..9).map(|i| format!("{i}\n")).collect();
    let rows: String = (0..9).map(|i| format!("{i},v{i}\n")).collect();
    let c = open_csv(&mut h, dir.path(), "c.csv", &format!("id,v\n{rows}")).await;
    let b = open_csv(&mut h, dir.path(), "b.csv", &format!("id\n{ids}")).await;
    h.ex(&format!("lookup #{c} id v")).await;
    let a = open_csv(&mut h, dir.path(), "a.csv", &format!("id\n{ids}")).await;
    h.ex(&format!("lookup #{b} id v")).await;
    h.app.sheets.switch_to(c);
    h.pump().await;
    h.prompt("g g j j j j l e <C-u>", "z").await;
    h.app.sheets.switch_to(a);
    h.app.follow_lookups();
    h.pump().await;
    h.pump().await;
    assert_eq!(view_csv(&h), format!("id,v\n{}", rows.replace("v4", "z")), "{}", status(&h));
    let stamps = |h: &Harness| -> Vec<String> {
        let steps = h.app.sheets.active().state.steps.iter();
        steps.map(|s| format!("{s:?}")).collect()
    };
    let before = stamps(&h);
    h.app.follow_lookups();
    h.pump().await;
    assert_eq!(stamps(&h), before, "nothing changed: no second refresh");
}

/// A linked sheet made from a lookup sheet follows a middle row too.
#[tokio::test(flavor = "multi_thread")]
async fn link_follows_a_middle_row_of_a_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let ids: String = (0..9).map(|i| format!("{i}\n")).collect();
    let rows: String = (0..9).map(|i| format!("{i},v{i}\n")).collect();
    let c = open_csv(&mut h, dir.path(), "c.csv", &format!("id,v\n{rows}")).await;
    let b = open_csv(&mut h, dir.path(), "b.csv", &format!("id\n{ids}")).await;
    h.ex(&format!("lookup #{c} id v")).await;
    h.keys("g l F").await;
    h.ex("link").await;
    let freq = h.app.sheets.active().id;
    assert!(view_csv(&h).contains("v4,"), "{}", view_csv(&h));
    h.app.sheets.switch_to(c);
    h.pump().await;
    h.prompt("g g j j j j l e <C-u>", "z").await;
    for id in [b, freq] {
        h.app.sheets.switch_to(id);
        h.app.follow_link();
        h.pump().await;
        h.pump().await;
    }
    let t = view_csv(&h);
    assert!(t.contains("\nz,") && !t.contains("v4,"), "{t}\n{}", status(&h));
}

/// `:link` sees an edit of a middle row among many edits of one column.
#[tokio::test(flavor = "multi_thread")]
async fn link_follows_a_middle_row_of_many_edits() {
    let mut h = csv(b"a\n0\n1\n2\n3\n4\n5\n6\n7\n8\n").await;
    let base = h.app.sheets.active().name.clone();
    h.keys("g g").await;
    for i in 0..9 {
        h.prompt("e <C-u>", &format!("1{i}")).await;
        h.keys("j").await;
    }
    h.keys("F").await;
    let freq = h.app.sheets.active().name.clone();
    h.ex("link").await;
    raise(&mut h, &base).await;
    h.prompt("g g j j j j e <C-u>", "77").await;
    assert!(view_csv(&h).contains("13\n77\n15"), "{}", view_csv(&h));
    raise(&mut h, &freq).await;
    h.pump().await;
    let t = view_csv(&h);
    assert!(t.contains("77,1") && !t.contains("14,1"), "{t}\n{}", status(&h));
}

/// Write `text` to `name` in `dir`, and read the sheet `id` of it again.
async fn reread(h: &mut Harness, dir: &std::path::Path, name: &str, text: &str, id: SheetId) {
    std::fs::write(dir.join(name), text).unwrap();
    visit(h, id).await;
    h.ex("reload-rows").await;
    h.pump().await;
    assert_eq!(view_csv(h), text, "{}", status(h));
}

/// Raise the sheet `id`, as `dispatch` does; a linked one follows.
async fn visit(h: &mut Harness, id: SheetId) {
    h.app.sheets.switch_to(id);
    if std::mem::take(&mut h.app.sheets.active_mut().state.stale) {
        h.app.spawn_materialize();
    }
    h.pump().await;
    h.pump().await;
}

/// A copy of the active sheet, linked or not; its sheet id.
async fn dup(h: &mut Harness, linked: bool) -> SheetId {
    h.ex("dup").await;
    if linked {
        h.ex("link").await;
    }
    h.app.sheets.active().id
}

/// #31: rows read again from a file leave the plan's text as it was. A linked
/// copy, a linked copy of that copy, and a live lookup still follow. The far
/// copy needs no visit to the one between.
#[tokio::test(flavor = "multi_thread")]
async fn links_follow_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let root = open_csv(&mut h, dir.path(), "r.csv", "k,v\n1,a\n2,b\n").await;
    let near = dup(&mut h, true).await;
    let far = dup(&mut h, true).await;
    let looked = open_csv(&mut h, dir.path(), "l.csv", "k\n1\n2\n").await;
    h.ex(&format!("lookup #{root} k v")).await;
    for text in ["k,v\n1,a\n2,z\n", "k,v\n2,y\n1,x\n"] {
        reread(&mut h, dir.path(), "r.csv", text, root).await;
        for id in [far, near] {
            visit(&mut h, id).await;
            assert_eq!(view_csv(&h), text, "{}", status(&h));
        }
        visit(&mut h, looked).await;
        let mut rows: Vec<&str> = text.lines().skip(1).collect();
        rows.sort();
        assert_eq!(view_csv(&h), format!("k,v\n{}\n", rows.join("\n")), "{}", status(&h));
    }
}

/// #31: a sheet with no link keeps its rows until its own `:refresh`, and a
/// linked copy of it follows that sheet, not the file above: its refresh, the
/// `U` of it, and its sort.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_stops_at_an_unlinked_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let root = open_csv(&mut h, dir.path(), "r.csv", "v\n1\n2\n").await;
    let middle = dup(&mut h, false).await;
    let linked = dup(&mut h, true).await;
    reread(&mut h, dir.path(), "r.csv", "v\n7\n8\n", root).await;
    let undo =
        |h: &Harness, id| h.app.sheets.iter().find(|s| s.id == id).unwrap().state.undo.current();
    let before = (undo(&h, middle), undo(&h, linked));
    for id in [linked, middle] {
        visit(&mut h, id).await;
        assert_eq!(view_csv(&h), "v\n1\n2\n");
    }
    assert_eq!((undo(&h, middle), undo(&h, linked)), before, "no refresh ran");
    h.ex("sort -v").await;
    let sorted = undo(&h, middle);
    visit(&mut h, linked).await;
    assert_eq!(view_csv(&h), "v\n2\n1\n", "{}", status(&h));
    assert_eq!(undo(&h, middle), sorted, "the sheet between gets no refresh");
    visit(&mut h, middle).await;
    assert_eq!(view_csv(&h), "v\n2\n1\n");
    h.keys("<C-r>").await;
    assert_eq!(view_csv(&h), "v\n8\n7\n", "{}", status(&h));
    visit(&mut h, linked).await;
    assert_eq!(view_csv(&h), "v\n8\n7\n", "{}", status(&h));
    visit(&mut h, middle).await;
    h.keys("U").await;
    assert_eq!(view_csv(&h), "v\n2\n1\n");
    visit(&mut h, linked).await;
    assert_eq!(view_csv(&h), "v\n2\n1\n", "{}", status(&h));
}

/// #31: a linked join follows its right sheet, and a linked copy follows the
/// refresh of an unlinked join.
#[tokio::test(flavor = "multi_thread")]
async fn a_linked_join_follows_its_right_sheet() {
    let dir = tempfile::tempdir().unwrap();
    for linked in [true, false] {
        let mut h = Harness::new(1).await;
        let right = open_csv(&mut h, dir.path(), "r.csv", "k,r\n1,a\n").await;
        open_csv(&mut h, dir.path(), "l.csv", "k,l\n1,x\n").await;
        h.ex(&format!("join #{right} k")).await;
        if linked {
            h.ex("link").await;
        }
        let join = h.app.sheets.active().id;
        assert_eq!(view_csv(&h), "k,l,r\n1,x,a\n");
        let copy = dup(&mut h, true).await;
        reread(&mut h, dir.path(), "r.csv", "k,r\n1,b\n", right).await;
        visit(&mut h, join).await;
        if !linked {
            assert_eq!(view_csv(&h), "k,l,r\n1,x,a\n", "no link: {}", status(&h));
            h.keys("<C-r>").await;
        }
        for id in [join, copy] {
            visit(&mut h, id).await;
            assert_eq!(view_csv(&h), "k,l,r\n1,x,b\n", "{}", status(&h));
        }
    }
}

/// #31: a commit reads the table again and drops the edits, so the plan's
/// text is the one from before them. A linked copy made then still follows.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_follows_a_commit() {
    if !crate::duckdb::tests::have_duckdb() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("c.duckdb");
    let sql = "CREATE TABLE t (id INTEGER PRIMARY KEY, note VARCHAR); \
               INSERT INTO t VALUES (1, 'a'), (2, 'b')";
    crate::duckdb::exec(&db, sql).unwrap();
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::parts_list(0, loaded, Vec::new()), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    h.keys("<CR>").await;
    let table = h.app.sheets.active().id;
    let copy = dup(&mut h, true).await;
    // the last row: DuckDB moves a changed row to the end of the table
    for note in ["new", "newer"] {
        visit(&mut h, table).await;
        h.prompt("G l e <C-u>", note).await;
        h.keys("z <C-s>").await;
        h.keys("y").await;
        h.pump().await;
        assert!(status(&h).starts_with("committed 1 changed"), "{}", status(&h));
        visit(&mut h, copy).await;
        assert_eq!(view_csv(&h), format!("id,note\n1,a\n2,{note}\n"), "{}", status(&h));
    }
}

/// #31: a directory listed again. A linked copy follows, and `U` does not
/// bring back the list whose row ids name other files.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_follows_a_directory_listed_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "x\n1\n").unwrap();
    let loaded = crate::reader::open(dir.path().as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    let files = |h: &Harness| h.app.sheets.active().view_plan().collect().unwrap().height();
    let list = h.app.sheets.active().id;
    let copy = dup(&mut h, true).await;
    visit(&mut h, list).await;
    h.keys("[").await;
    std::fs::write(dir.path().join("b.csv"), "x\n1\n").unwrap();
    h.keys("<C-r>").await;
    assert_eq!(files(&h), 2, "{}", status(&h));
    h.keys("U").await;
    assert_eq!(files(&h), 2, "{}", status(&h));
    visit(&mut h, copy).await;
    assert_eq!(files(&h), 2, "{}", status(&h));
}

/// #31: a linked copy follows the rows that a tail adds. A scroll and a poll
/// with no new rows start no refresh.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_follows_new_rows_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.csv");
    std::fs::write(&path, "x\n1\n2\n").unwrap();
    let mut h = Harness::new(1).await;
    h.ex(&format!("tail {}", path.display())).await;
    let tail = h.app.sheets.active().id;
    let copy = dup(&mut h, true).await;
    let undo = |h: &Harness| h.app.sheets.active().state.undo.current();
    let made = undo(&h);
    visit(&mut h, tail).await;
    h.keys("j").await;
    h.app.on_tail_tick();
    h.pump().await;
    visit(&mut h, copy).await;
    assert_eq!(undo(&h), made, "nothing changed: no refresh");
    std::fs::write(&path, "x\n1\n2\n3\n").unwrap();
    visit(&mut h, tail).await;
    h.app.on_tail_tick();
    h.pump().await;
    visit(&mut h, copy).await;
    assert_eq!(view_csv(&h), "x\n1\n2\n3\n", "{}", status(&h));
    assert_ne!(undo(&h), made);
}

/// #31: a plan's text shortens a list of row ids (`[0, 1, … 7]`) and has no
/// added rows, so these edits leave it as it was. A linked copy still
/// follows, and starts no refresh when nothing changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_follows_an_edit_of_other_rows() {
    let mut h = csv(b"k\n0\n1\n2\n3\n4\n5\n6\n7\n").await;
    let root = h.app.sheets.active().id;
    let undo = |h: &Harness| h.app.sheets.active().state.undo.current();
    h.ex("1,2 d").await;
    h.ex("$ d").await;
    h.ex("1 d").await;
    assert_eq!(view_csv(&h), "k\n3\n4\n5\n6\n", "{}", status(&h));
    let copy = dup(&mut h, true).await;
    let made = undo(&h);
    for _ in 0..2 {
        visit(&mut h, root).await;
        visit(&mut h, copy).await;
        assert_eq!(undo(&h), made, "nothing changed: no refresh");
    }
    let steps = [
        ("2 d", "k\n3\n5\n6\n"),
        ("cursor 1", "k\n3\n5\n6\n"),
        ("add_row", "k\n3\n\n5\n6\n"),
        ("undo", "k\n3\n5\n6\n"),
        ("cursor 2", "k\n3\n5\n6\n"),
        ("add_row", "k\n3\n5\n\n6\n"),
    ];
    for (i, (cmd, want)) in steps.into_iter().enumerate() {
        visit(&mut h, root).await;
        h.ex(cmd).await;
        assert_eq!(view_csv(&h), want, "{cmd}: {}", status(&h));
        // the last `add_row` differs from the first only in its place
        if i != 3 && i != 4 {
            visit(&mut h, copy).await;
            assert_eq!(view_csv(&h), want, "{cmd}: {}", status(&h));
        }
    }
}

/// #31: a melt counts its rows from its parent, so a refresh counts the new
/// parent's, and `U` the old one's.
#[tokio::test(flavor = "multi_thread")]
async fn a_refreshed_melt_counts_its_new_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    let root = open_csv(&mut h, dir.path(), "r.csv", "k,v\n1,a\n").await;
    h.ex("melt v index=k").await;
    h.ex("link").await;
    let melt = h.app.sheets.active().id;
    let count = |h: &Harness| h.app.sheets.active().row_count();
    assert_eq!(count(&h), Some(1));
    reread(&mut h, dir.path(), "r.csv", "k,v\n1,a\n2,b\n3,c\n", root).await;
    visit(&mut h, melt).await;
    assert_eq!(view_csv(&h).lines().count(), 4, "{}", status(&h));
    assert_eq!(count(&h), Some(3));
    h.keys("U").await;
    h.pump().await;
    assert_eq!(view_csv(&h).lines().count(), 2);
    assert_eq!(count(&h), Some(1));
}
