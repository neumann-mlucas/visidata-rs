//! Column commands: header names, freeze copies, join-cols, aggregates, casts.

use super::*;

/// S-99: `z;` runs a command per row. The cells reach it as they are, a
/// failure leaves an empty cell, and one `U` takes the column away.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_runs_a_command_per_row() {
    let mut h =
        csv(b"a,two words,c\n\"x \"\"y\"\"  ; echo $HOME `id`\",1,p\n\"l1\nl2\",2,q\n,3,r\n").await;
    h.prompt("z ;", "printf %s \"$a\"").await;
    assert_eq!(status(&h), "added printf %s \"$a\"_stdout");
    assert_eq!(h.current_column(), "printf %s \"$a\"_stdout");
    h.ex("rename got").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    let got: Vec<_> = df.column("got").unwrap().str().unwrap().iter().collect();
    assert_eq!(got, [Some("x \"y\"  ; echo $HOME `id`"), Some("l1\nl2"), Some("")]);
    assert_eq!(h.app.column_names(), ["a", "got", "two words", "c"]);
    h.keys("U U").await;
    assert_eq!(h.app.column_names(), ["a", "two words", "c"]);

    h.ex("addcol-shell [ ${two words} != 2 ] || { echo no two >&2; exit 1; }; echo $c").await;
    assert_eq!(status(&h), "addcol-shell: 1 of 3 rows failed: no two");
    h.ex("rename got").await;
    h.ex("hide-col a").await;
    let out = view_csv(&h);
    assert!(out.contains("p,1,p") && out.contains(",2,q") && out.contains("r,3,r"), "{out}");
}

/// S-99: a name that is no column stops it before any command runs.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_rejects_an_unknown_name() {
    let mut h = csv(b"a\n1\n").await;
    h.ex("addcol-shell echo $vdrs_nope").await;
    assert_eq!(status(&h), "addcol-shell: no column or environment variable: vdrs_nope");
    assert!(h.app.busy.is_empty());
    assert_eq!(view_csv(&h), "a\n1\n");
}

/// S-99: the name is numbered when taken; a derived sheet and a sorted view
/// get each value in its row.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_on_derived_and_sorted_sheets() {
    let mut h = csv(b"a\ny\nx\nx\n").await;
    h.keys("[").await;
    h.ex("addcol-shell echo $a").await;
    h.ex("addcol-shell echo $a").await;
    assert_eq!(view_csv(&h), "a,echo $a_stdout,echo $a_stdout_2\nx,x,x\nx,x,x\ny,y,y\n");
    h.ex("sql SELECT a, count(*) AS n FROM self GROUP BY a ORDER BY a").await;
    h.ex("addcol-shell echo ${a}!").await;
    assert_eq!(view_csv(&h), "a,echo ${a}!_stdout,n\nx,x!,2\ny,y!,1\n", "{}", status(&h));
}

/// S-99: above 100 rows, and from a script, it asks; any key but `y` runs
/// nothing and stops the script.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let rows: String = (0..101).map(|i| format!("{i}\n")).collect();
    let mut h = csv(format!("a\n{rows}").as_bytes()).await;
    h.ex(&format!("addcol-shell echo $a >> {}", mark.display())).await;
    assert!(status(&h).starts_with("run on 101 rows: echo $a >> "), "{}", status(&h));
    h.keys("n").await;
    assert_eq!(status(&h), "addcol-shell: not run");
    assert!(!mark.exists());
    h.ex("addcol-shell echo $a").await;
    h.keys("y").await;
    assert_eq!(status(&h), "added echo $a_stdout");

    let mut h = csv(b"a\n1\n").await;
    let script = dir.path().join("s.vdrs");
    let line = format!("addcol-shell touch {}\naddcol-incr\n", mark.display());
    std::fs::write(&script, line).unwrap();
    h.ex(&format!("source {}", script.display())).await;
    assert!(status(&h).starts_with("run on 1 row: touch "), "{}", status(&h));
    h.keys("n").await;
    assert!(!mark.exists());
    assert_eq!(view_csv(&h), "a\n1\n");
    h.ex(&format!("source {}", script.display())).await;
    h.keys("y").await;
    assert!(mark.exists());
    assert_eq!(h.app.column_names().len(), 3);
}

/// S-99: a session and an export keep the values and run no command again.
#[tokio::test(flavor = "multi_thread")]
async fn shell_column_survives_a_session_without_running() {
    let dir = tempfile::tempdir().unwrap();
    let (data, mark) = (dir.path().join("d.csv"), dir.path().join("ran"));
    let session = dir.path().join("s.vdrs");
    std::fs::write(&data, "a\n1\n2\n").unwrap();
    let mut h = Harness::new(3).await;
    h.ex(&format!("open {}", data.display())).await;
    h.ex(&format!("addcol-shell echo x >> {}; echo v$a", mark.display())).await;
    h.ex("rename got").await;
    let sql = dir.path().join("out.sql");
    h.ex(&format!("export {}", sql.display())).await;
    let sql = std::fs::read_to_string(&sql).unwrap();
    assert!(sql.contains("'v1'"), "{sql}");
    h.ex(&format!("mksession {}", session.display())).await;
    let mut h = Harness::new(3).await;
    h.ex(&format!("source {}", session.display())).await;
    assert_eq!(view_csv(&h), "a,got\n1,v1\n2,v2\n", "{}", status(&h));
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), "x\nx\n");
}

/// S-41 E: `:addcol-incr-key` restarts at each new key value; `incr_base`
/// moves where it (and `i`) start.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_incr_key_restarts_per_key() {
    let mut h = csv(b"g\nA\nA\nB\nA\n").await;
    h.keys("!").await;
    h.ex("addcol-incr-key").await;
    h.ex("set incr_base 5").await;
    h.ex("addcol-incr").await;
    let out = csv_text(h.app.sheets.active(), b',');
    let rows: Vec<&str> = out.lines().skip(1).collect();
    assert_eq!(rows, ["A,1,5", "A,2,6", "B,1,7", "A,1,8"], "{out}");
}

/// S-43 A: `:set header 0` opens a file without a header row (`column_1`, …);
/// `g^` names the unnamed columns after the cursor row, `U` undoes it.
#[tokio::test(flavor = "multi_thread")]
async fn header_zero_then_rename_from_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("raw.csv");
    std::fs::write(&path, "id,name\n1,ann\n2,bob\n").unwrap();
    let mut h = Harness::new(5).await;
    h.ex("set header 0").await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(title(&h).contains("raw.csv") && title(&h).contains("row 1/3"), "{}", title(&h));
    assert!(view_csv(&h).starts_with("column_1,column_2\nid,name\n"), "{}", view_csv(&h));
    h.keys("g ^").await;
    assert_eq!(status(&h), "renamed 2 columns");
    assert!(view_csv(&h).starts_with("id,name\nid,name\n"), "{}", view_csv(&h));
    h.keys("d").await; // the header row is data: delete it
    assert!(view_csv(&h).starts_with("id,name\n1,ann\n"), "{}", view_csv(&h));
    h.keys("U U").await;
    assert!(view_csv(&h).starts_with("column_1,column_2\n"), "{}", view_csv(&h));
}

/// S-46 A: `'` adds `<col>_frozen` after the current column, with its type;
/// `U` takes it away.
#[tokio::test(flavor = "multi_thread")]
async fn freeze_col_adds_a_copy() {
    let mut h = csv(b"a,b\n1,x\n2,y\n").await;
    h.keys("% '").await;
    assert_eq!(status(&h), "added a_frozen");
    assert_eq!(h.current_column(), "a_frozen");
    assert_eq!(view_csv(&h), "a,a_frozen,b\n1.0,1.0,x\n2.0,2.0,y\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "a,b\n1.0,x\n2.0,y\n");
}

/// S-69: `:addcol-source` adds the cursor column's `=` expression to the
/// sheet this one was made from, as its last column; only an expression
/// column copies, and the source's `U` takes it back.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_source_copies_an_expression_column_to_the_source() {
    let mut h = csv(b"a,b\n1,x\n2,y\n").await;
    h.ex("addcol-source").await;
    assert_eq!(status(&h), "addcol-source: a isn't a column made with = (an expression)");
    h.ex("derive d = a * 10").await;
    assert_eq!(h.current_column(), "d"); // `=` moves the cursor to its column
    h.ex("addcol-source").await;
    assert_eq!(status(&h), "addcol-source: the sheet this one was made from isn't open");
    h.keys("U g \"").await; // a copy of the sheet, without `d`
    h.ex("derive d = a * 10").await;
    assert_eq!(h.current_column(), "d"); // `=` moves the cursor to its column
    h.ex("addcol-source").await;
    assert!(status(&h).starts_with("added d to "), "{}", status(&h));
    h.keys("q").await;
    assert_eq!(view_csv(&h), "a,b,d\n1,x,10\n2,y,20\n"); // the source's last column
    h.keys("U").await;
    assert_eq!(view_csv(&h), "a,b\n1,x\n2,y\n");
}

/// S-48: a `.csv` drops the blanks after each comma (VisiData's
/// `csv_skipinitialspace`); `:set csv_skipinitialspace false` keeps them.
#[tokio::test(flavor = "multi_thread")]
async fn csv_skipinitialspace_set_off_keeps_blanks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spaced.csv");
    std::fs::write(&path, "id, name\n1, ann\n").unwrap();
    let mut h = Harness::new(5).await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(view_csv(&h).starts_with("id,name\n1,ann\n"), "{}", view_csv(&h));
    h.ex("set csv_skipinitialspace false").await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(view_csv(&h).starts_with("id, name\n1, ann\n"), "{}", view_csv(&h));
}

/// B13: a cast that fails on a value shows `#ERR`; an empty cell stays `·`.
#[tokio::test(flavor = "multi_thread")]
async fn failed_cast_shows_err_not_null() {
    let mut h = csv(b"id,n\n1,12\n2,abc\n3,\n").await;
    h.keys("l #").await;
    let rows: Vec<String> = h
        .screen()
        .lines()
        .skip(2)
        .take(3)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(rows, ["1 12", "2 #ERR", "3 ·"], "{}", h.screen());
    h.keys("~").await; // back to text: the value again
    assert!(h.screen().contains("abc"), "{}", h.screen());
}

/// S-46 B2: `z#` shows lengths and sorts by them; `~` brings the text back,
/// `U` the length; `gz#` casts the columns sheet's selected columns.
#[tokio::test(flavor = "multi_thread")]
async fn type_len_casts_and_reverts() {
    let mut h = csv(b"id,name\n1,ann\n2,bartholomew\n3,cy\n").await;
    h.keys("l z # ]").await;
    assert_eq!(view_csv(&h), "id,name\n2,11\n1,3\n3,2\n");
    h.keys("~").await;
    assert_eq!(view_csv(&h), "id,name\n3,cy\n2,bartholomew\n1,ann\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,name\n2,11\n1,3\n3,2\n");
    h.prompt("~ :", "type len").await;
    assert_eq!(view_csv(&h), "id,name\n2,11\n1,3\n3,2\n");
    let mut h = csv(b"a,b\nxy,1234\n").await;
    h.keys("C").await;
    h.keys("g s").await;
    h.keys("g z #").await;
    assert!(h.screen().contains("a        ║       6 len"), "{}", h.screen());
    h.keys("q").await;
    assert_eq!(view_csv(&h), "a,b\n2,4\n");
}

/// S-46 B3: `:join-cols` on the columns sheet joins the selected columns'
/// values (null as empty) before the cursor row's column; the joiner options
/// name and separate them.
#[tokio::test(flavor = "multi_thread")]
async fn join_cols_from_the_columns_sheet() {
    let mut h = csv(b"a,b,c\nx,1,p\ny,,q\n").await;
    h.keys("C").await;
    h.keys("s s").await;
    h.ex("join-cols").await;
    h.keys("q").await;
    assert_eq!(view_csv(&h), "a,b,a_b,c\nx,1,x 1,p\ny,,y ,q\n");
    h.ex("set name_joiner +").await;
    h.ex("set value_joiner -").await;
    h.keys("C").await;
    h.keys("g g s s g g").await;
    h.ex("join-cols").await;
    h.keys("q").await;
    assert_eq!(view_csv(&h), "a+b,a,b,a_b,c\nx-1,x,1,x 1,p\ny-,y,,y ,q\n");
    h.ex("join-cols").await;
    assert_eq!(status(&h), "only on the columns sheet (C)");
}

/// S-46 B4: `:addcol-aggregate` aggregates the cursor column within the key
/// groups, `:addcol-rank-sheet` ranks the rows' keys; each is one undo step,
/// and neither ranks without a key column.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_and_rank_sheet() {
    let mut h = csv(b"k,v\nx,3\ny,1\nx,5\n").await;
    h.prompt("l :", "addcol-aggregate rank").await;
    assert_eq!(status(&h), "addcol-aggregate: ranking requires one or more key columns");
    h.ex("addcol-rank-sheet").await;
    assert_eq!(status(&h), "addcol-rank-sheet: ranking requires one or more key columns");
    h.prompt("h ! l :", "addcol-aggregate sum rank").await;
    assert_eq!(status(&h), "added v_sum, v_rank");
    assert_eq!(h.current_column(), "v_sum");
    assert_eq!(view_csv(&h), "k,v,v_sum,v_rank\nx,3,8,1\ny,1,1,1\nx,5,8,2\n");
    h.ex("addcol-rank-sheet").await;
    let rank = format!("{}_sheetrank", h.app.sheets.active().table_name());
    assert_eq!(h.current_column(), rank);
    assert_eq!(view_csv(&h), format!("k,v,v_sum,{rank},v_rank\nx,3,8,1,1\ny,1,1,2,1\nx,5,8,1,2\n"));
    h.keys("U U").await;
    assert_eq!(view_csv(&h), "k,v\nx,3\ny,1\nx,5\n");
}

/// S-77 §3: `cumsum` and `delta` run in the sheet's sort order as it was,
/// within the key groups (none: all rows); a null stays null.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_cumsum_and_delta_follow_the_sort() {
    let mut h = csv(b"day,shop,v\n3,a,5\n1,a,2\n2,b,4\n4,b,\n5,a,1\n").await;
    h.prompt("l l :", "addcol-aggregate cumsum delta").await;
    assert_eq!(status(&h), "added v_cumsum, v_delta");
    // no sort: the file's order
    assert_eq!(
        view_csv(&h),
        "day,shop,v,v_cumsum,v_delta\n3,a,5,5,\n1,a,2,7,-3\n2,b,4,11,2\n4,b,,,\n5,a,1,12,\n"
    );
    h.keys("U").await;
    // sorted by day, per shop: the running total of each shop in day order
    h.keys("h h [ l !").await; // shop, the key, moves first
    h.prompt("c", "^v$").await;
    h.prompt(":", "addcol-aggregate cumsum").await;
    assert_eq!(view_csv(&h), "shop,day,v,v_cumsum\na,1,2,2\nb,2,4,4\na,3,5,7\nb,4,,\na,5,1,8\n");
    // the order is the sort as it was: unsorting keeps the numbers
    h.ex("unsort").await;
    assert!(view_csv(&h).starts_with("shop,day,v,v_cumsum\na,3,5,7\n"), "{}", view_csv(&h));
    h.prompt("c", "^shop$").await;
    h.prompt(":", "addcol-aggregate cumsum").await;
    assert_eq!(status(&h), "addcol-aggregate: cumsum: shop isn't numeric (str)");
}

/// S-77 §2: `w` lists the values from N rows above to M below (fewer at
/// the ends, a null inside kept), in the sort order as it was; `array_mean`
/// of it is a moving average. `:addcol-aggregate window:… by=` windows
/// within groups.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_window_lists_neighbours_for_a_moving_average() {
    // the data rows as shown, blanks collapsed
    let rows = |h: &Harness| -> Vec<String> {
        let n = h.app.sheets.active().row_count().unwrap_or(0) as usize;
        (h.screen().lines().skip(2).take(n))
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect()
    };
    let mut h = csv(b"d,v\n1,95\n2,50\n3,36\n4,\n5,56\n").await;
    h.prompt("l w", "1 1").await;
    assert_eq!(status(&h), "added v_window");
    assert_eq!(h.current_column(), "v_window");
    assert_eq!(
        rows(&h),
        [
            "1 95 [95, 50] (2)",
            "2 50 [95, 50, 36] (3)",
            "3 36 [50, 36, ·] (3)",
            "4 · [36, ·, 56] (3)",
            "5 56 [·, 56] (2)"
        ]
    );
    h.ex("derive ma = array_mean(v_window)").await;
    assert_eq!(rows(&h)[0], "1 95 [95, 50] (2) 72.5");
    assert_eq!(rows(&h)[3], "4 · [36, ·, 56] (3) 46.0");
    h.keys("U U").await;
    // sorted descending by d: the window follows the sort
    h.prompt("h ] l :", "addcol-window 1 0").await;
    assert_eq!(rows(&h)[..2], ["5 56 [56] (1)", "4 · [56, ·] (2)"]);
    h.keys("U").await;
    h.prompt("w", "1").await;
    assert_eq!(status(&h), "\"1\": two numbers, rows before and after");
    // within groups, spelled out (after the column it reads)
    let mut h = csv(b"g,v\na,1\nb,2\na,3\nb,4\n").await;
    h.ex("addcol-aggregate window:1:0 col=v by=g").await;
    assert_eq!(rows(&h), ["a 1 [1] (1)", "b 2 [2] (1)", "a 3 [1, 3] (2)", "b 4 [2, 4] (2)"]);
    assert_eq!(status(&h), "added v_window1_0");
    // a second window on the column gets its own name (S-94)
    h.ex("addcol-aggregate window:0:1 col=v").await;
    assert_eq!(status(&h), "added v_window0_1");
}

/// S-90: `<agg>:<n>` over each group's rows, nulls skipped, shorter windows
/// at the start; a null value gets null (S-94); `U` removes the column.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_rolling_aggregators() {
    // group a: 1 3 6; group b: 2 · 4
    let mut h = csv(b"g,v\na,1\nb,2\na,3\nb,\na,6\nb,4\n").await;
    let col = |h: &Harness, name: &str| -> Vec<String> {
        let csv = view_csv(h);
        let n = csv.lines().next().unwrap().split(',').position(|c| c == name).unwrap();
        csv.lines().skip(1).map(|l| l.split(',').nth(n).unwrap().to_string()).collect()
    };
    h.ex("addcol-aggregate sum:2 col=v by=g").await;
    assert_eq!(status(&h), "added v_sum2");
    assert_eq!(col(&h, "v_sum2"), ["1", "2", "4", "", "9", "4"]);
    h.ex("addcol-aggregate mean:2 col=v by=g name=m").await;
    assert_eq!(col(&h, "m"), ["1.0", "2.0", "2.0", "", "4.5", "4.0"]);
    h.ex("addcol-aggregate min:2 col=v by=g name=lo").await;
    assert_eq!(col(&h, "lo"), ["1", "2", "1", "", "3", "4"]);
    h.ex("addcol-aggregate max:3 col=v by=g name=hi").await;
    assert_eq!(col(&h, "hi"), ["1", "2", "3", "", "6", "4"]);
    h.ex("addcol-aggregate stdev:2 col=v by=g name=sd").await;
    let sd = ["", "", "1.4142135623730951", "", "2.1213203435596424", ""];
    assert_eq!(col(&h, "sd"), sd);
    h.keys("U").await;
    assert!(!view_csv(&h).lines().next().unwrap().contains("sd"), "{}", view_csv(&h));
    let err = "a window takes sum, mean, min, max or stdev, over 1 or more rows";
    h.ex("addcol-aggregate median:3 col=v").await;
    assert!(format!("addcol-aggregate: median:3: {err}").starts_with(&status(&h)));
    h.ex("addcol-aggregate sum:0 col=v").await;
    assert!(format!("addcol-aggregate: sum:0: {err}").starts_with(&status(&h)));
}

/// S-94: an aggregator `:addcol-aggregate` doesn't know adds no column, and
/// the message lists the families.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_unknown_aggregator_is_an_error() {
    let mut h = csv(b"g,v\na,1\na,3\n").await;
    h.ex("addcol-aggregate foo col=v by=g").await;
    assert_eq!(view_csv(&h), "g,v\na,1\na,3\n");
    let want = "addcol-aggregate: no aggregator \"foo\": group: count ";
    assert!(status(&h).starts_with(want), "{}", status(&h));
    // what it knows still works
    h.ex("addcol-aggregate p90 col=v name=y").await;
    assert_eq!(status(&h), "added y");
}

/// #27: `f` under a view type looks for nulls in the values shown, but copies
/// the stored ones: undoing the type gives the file's own texts.
#[tokio::test(flavor = "multi_thread")]
async fn fill_copies_the_stored_value() {
    let mut h = csv(b"id,d\n1,2024-01-05\n2,\n3,05/02/2024 10:30\n4,n/a\n5,\n").await;
    h.keys("l").await;
    h.ex("type date").await;
    h.keys("f").await;
    assert_eq!(status(&h), "filled 3 values");
    h.ex("type str").await;
    let left = "id,d\n1,2024-01-05\n2,2024-01-05\n3,05/02/2024 10:30\n";
    assert_eq!(
        view_csv(&h),
        format!("{left}4,05/02/2024 10:30\n5,05/02/2024 10:30\n"),
        "{}",
        status(&h)
    );
}

/// `f` on columns without a text form that reads back: a duration and a
/// list; and on a query's sheet, whose rows have no stored ids, in view order.
#[tokio::test(flavor = "multi_thread")]
async fn fill_works_on_nested_and_derived_columns() {
    let mut h = csv(b"a,b,t\n2024-01-03,2024-01-01,x y\n,2024-01-01,\n").await;
    h.ex("derive d = CAST(a AS TIMESTAMP) - CAST(b AS TIMESTAMP)").await;
    h.ex("cursor 1 t").await;
    h.ex("addcol-split ' '").await;
    for c in ["d", "t_re"] {
        h.ex(&format!("cursor 1 {c}")).await;
        h.keys("f").await;
        assert_eq!(status(&h), "filled 1 values", "{c}");
        let df = h.app.sheets.active().view_plan().collect().unwrap();
        let v = df.column(c).unwrap();
        assert_eq!(v.get(0).unwrap(), v.get(1).unwrap(), "{c}");
        assert!(!v.dtype().is_string(), "{c}");
    }
    let mut h = csv(b"k,v\n1,5\n2,x\n3,7\n").await;
    h.ex("sql SELECT * FROM self").await;
    h.ex("sort -k").await;
    h.ex("cursor 1 v").await;
    h.ex("type float").await;
    h.keys("f").await;
    assert_eq!(status(&h), "filled 1 values");
    assert_eq!(view_csv(&h), "k,v\n3,7.0\n2,7.0\n1,5.0\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn column_builders_fill_number_add_and_capture() {
    let mut h = csv(b"id,name,grp\n3,c-1,x\n1,a-2,\n2,b-3,\n4,d-4,y\n").await;
    // f: empty cells take the value above, in view order
    h.keys("l l f").await;
    assert_eq!(status(&h), "filled 2 values");
    assert_eq!(view_csv(&h), "id,name,grp\n3,c-1,x\n1,a-2,x\n2,b-3,x\n4,d-4,y\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,name,grp\n3,c-1,x\n1,a-2,\n2,b-3,\n4,d-4,y\n");
    // i: numbers in view order (sorted), kept when the sort goes
    h.keys("h h [ i").await;
    assert_eq!(h.current_column(), "A"); // VisiData's name, right after the cursor
    h.ex("unsort").await;
    assert_eq!(view_csv(&h), "id,A,name,grp\n3,3,c-1,x\n1,1,a-2,\n2,2,b-3,\n4,4,d-4,y\n");
    h.keys("U U").await; // :unsort, then the column and its numbers in one step
    assert!(view_csv(&h).starts_with("id,name,grp\n"), "{}", view_csv(&h));
    h.keys("U").await; // the sort
    assert_eq!(view_csv(&h), "id,name,grp\n3,c-1,x\n1,a-2,\n2,b-3,\n4,d-4,y\n");
    // gi: the selected rows of this column, in view order
    h.keys("g g s G s g i").await;
    assert_eq!(status(&h), "set id to 1…2");
    assert_eq!(view_csv(&h), "id,name,grp\n1,c-1,x\n1,a-2,\n2,b-3,\n2,d-4,y\n");
    h.keys("U g u").await;
    // za: an empty text column, the cursor on it, editable
    h.prompt("z a", "comment").await;
    assert_eq!(h.current_column(), "comment");
    h.prompt("g g j e", "check").await;
    assert_eq!(view_csv(&h), "id,comment,name,grp\n3,,c-1,x\n1,check,a-2,\n2,,b-3,\n4,,d-4,y\n");
    h.prompt("z a", "comment").await;
    assert_eq!(status(&h), "addcol: column already exists: comment");
    // ;: one struct column of the groups; ( expands it
    h.keys("g h l l ;").await; // name, past comment
    h.type_("([a-z])-(?P<n>\\d)").await;
    assert_eq!(status(&h), "added name_re; ( expands it");
    h.keys("(").await;
    let names = h.screen().lines().nth(1).unwrap().to_string();
    assert!(names.contains("name_re.0") && names.contains("name_re.n"), "{names}");
    h.keys(";").await;
    h.type_("[a-z]").await;
    assert_eq!(status(&h), "specify a capture group using parentheses");
    // derived sheets are read-only
    h.keys("F i").await;
    assert!(status(&h).contains(": read-only:"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_keep_column_attributes() {
    let mut h = csv(b"id,amt\n1,2.5\n2,4\n3,8\n").await;
    h.prompt("l % :", "aggregate sum").await;
    h.ex("color amt amt > 3 red").await;
    h.keys("s j s \"").await;
    let v = &h.app.sheets.active().view;
    assert_eq!(v.aggregators, [("amt".to_string(), crate::sheet::Agg::Sum)]);
    assert_eq!(v.type_casts, [("amt".to_string(), DataType::Float64.into())]);
    assert_eq!(v.formats.len(), 1);
    h.keys("q g '").await;
    assert_eq!(h.app.sheets.active().view.aggregators.len(), 1);
    // a freq sheet's columns mean something else: nothing carried over
    h.keys("q F").await;
    assert!(h.app.sheets.active().view.aggregators.is_empty());
}

/// `:addcol`, `:capture` then `:expand`, and `:freeze` then `:unfreeze`,
/// typed at the ex line.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_capture_expand_unfreeze_from_the_ex_line() {
    let mut h = csv(b"id,name\n1,a-2\n2,b-3\n").await;
    h.ex("addcol note").await;
    assert_eq!(h.current_column(), "note");
    assert_eq!(view_csv(&h), "id,note,name\n1,,a-2\n2,,b-3\n");
    h.ex("addcol").await;
    assert_eq!(status(&h), "usage: :addcol <name>");
    h.keys("l").await; // name
    h.ex("capture ([a-z])-(?P<n>\\d)").await;
    assert_eq!(status(&h), "added name_re; ( expands it");
    h.ex("expand").await;
    assert_eq!(view_csv(&h), "id,note,name,name_re.0,name_re.n\n1,,a-2,a,2\n2,,b-3,b,3\n");
    h.ex("expand x").await;
    assert_eq!(status(&h), "usage: :expand [depth] (0 = all the way)");
    h.keys("g h").await;
    h.ex("freeze").await;
    assert_eq!(h.app.sheets.active().view.frozen_left, 1);
    h.ex("unfreeze").await;
    assert_eq!(h.app.sheets.active().view.frozen_left, 0);
}

/// S-94: `cummin`, `cummax`, `cummean`, `delta` and `pct` within groups. A
/// null value gets null, and `pct` is null after a null or a 0. `U` takes
/// the columns back in one step.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_running_and_change_aggregators() {
    // group a: 2 · 0 3 6; group b: 4 5
    let mut h = csv(b"g,v\na,2\nb,4\na,\na,0\nb,5\na,3\na,6\n").await;
    h.ex("addcol-aggregate cummin cummax cummean delta pct col=v by=g").await;
    assert_eq!(status(&h), "added v_cummin, v_cummax, v_cummean, v_delta, v_pct");
    assert_eq!(h.current_column(), "v_cummin");
    assert_eq!(
        view_csv(&h),
        "g,v,v_cummin,v_cummax,v_cummean,v_delta,v_pct\n\
         a,2,2,2,2.0,,\n\
         b,4,4,4,4.0,,\n\
         a,,,,,,\n\
         a,0,0,2,1.0,,\n\
         b,5,4,5,4.5,1,0.25\n\
         a,3,0,3,1.6666666666666667,3,\n\
         a,6,0,6,2.75,3,1.0\n"
    );
    h.keys("U").await;
    assert_eq!(view_csv(&h), "g,v\na,2\nb,4\na,\na,0\nb,5\na,3\na,6\n");
}

/// S-94: in the sheet form, each named parameter overrides what the command
/// reads from the sheet. The explicit form (`col=`) reads nothing from it:
/// no `by=` is one group, although the sheet has a key column.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_named_parameters_override_the_sheet() {
    let mut h = csv(b"g,v\na,2\nb,4\na,\na,0\nb,5\na,3\na,6\n").await;
    let col = |h: &Harness, name: &str| -> Vec<String> {
        let csv = view_csv(h);
        let n = csv.lines().next().unwrap().split(',').position(|c| c == name);
        let n = n.unwrap_or_else(|| panic!("{name}: {}\n{csv}", status(h)));
        csv.lines().skip(1).map(|l| l.split(',').nth(n).unwrap().to_string()).collect()
    };
    // no key column: by= gives the groups
    h.prompt("l :", "addcol-aggregate sum by=g").await;
    assert_eq!(col(&h, "v_sum"), ["11", "9", "11", "11", "9", "11", "11"]);
    // the key column g; order= replaces the sort, name= the name
    h.keys("h h ! l").await;
    h.ex("addcol-aggregate cumsum order=-v name=cs").await;
    assert_eq!(col(&h, "cs"), ["11", "9", "", "11", "5", "9", "6"]);
    // the explicit form: one group, in the rows' own order
    h.ex("addcol-aggregate cummax col=v").await;
    assert_eq!(col(&h, "v_cummax"), ["2", "4", "", "4", "5", "5", "6"]);
    // rank in the explicit form needs no key column
    h.ex("addcol-aggregate rank col=v").await;
    assert_eq!(col(&h, "v_rank"), ["3", "5", "1", "2", "6", "4", "7"]);
}

/// S-94: `cast=` gives the type a column is read as (`str` or `string`, as
/// `:type` takes it). `rank` with `by=` and `order=` ranks within groups.
/// `q4` makes three columns, so `name=` refuses it.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_casts_ranks_and_quantiles() {
    let mut h = csv(b"g,v\na,10\na,9\nb,2\nb,30\n").await;
    h.ex("addcol-aggregate max col=v cast=v:string name=s").await;
    h.ex("addcol-aggregate max col=v cast=v:int name=i").await;
    h.ex("addcol-aggregate rank col=v by=g order=-v cast=v:int name=r").await;
    assert_eq!(
        view_csv(&h),
        "g,v,r,i,s\na,10,1,30,9\na,9,2,30,9\nb,2,2,30,9\nb,30,1,30,9\n",
        "{}",
        status(&h)
    );
    h.ex("addcol-aggregate q4 col=v cast=v:int").await;
    assert_eq!(status(&h), "added v_p25, v_p50, v_p75");
    h.ex("addcol-aggregate q4 col=v name=x").await;
    assert_eq!(status(&h), "addcol-aggregate: name= names one column: q4 makes 3");
}

/// S-94: a `by=` column groups by its cast value: `01` and `1` are one
/// group as int. In the sheet form, a key column's type does the same.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_groups_by_the_cast_value() {
    let mut h = csv(b"g,v\n01,1\n1,2\n2,4\n").await;
    h.ex("addcol-aggregate sum col=v by=g cast=g:int name=s").await;
    assert_eq!(view_csv(&h), "g,v,s\n01,1,3\n1,2,3\n2,4,4\n", "{}", status(&h));
    // the sheet form: g typed int and keyed
    h.keys("g h # !").await;
    h.prompt("l :", "addcol-aggregate sum").await;
    assert_eq!(view_csv(&h), "g,v,v_sum,s\n1,1,3,3\n1,2,3,3\n2,4,4,4\n", "{}", status(&h));
}

/// S-94: the errors of the named parameters. Each adds no column.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_parameter_errors() {
    let mut h = csv(b"g,v\na,1\na,3\n").await;
    h.prompt("l :", "addcol-aggregate sum cumsum name=x").await;
    assert_eq!(status(&h), "addcol-aggregate: name= takes one aggregator");
    h.ex("addcol-aggregate cumsum col=g").await;
    assert_eq!(status(&h), "addcol-aggregate: cumsum: g isn't numeric (str)");
    h.ex("addcol-aggregate q4 col=g").await;
    assert_eq!(status(&h), "addcol-aggregate: p25: g isn't numeric (str)");
    h.ex("addcol-aggregate sum order=v").await;
    assert_eq!(status(&h), "addcol-aggregate: sum reads no order: it aggregates the whole group");
    h.ex("addcol-aggregate sum by=").await;
    assert!(status(&h).contains("empty by"), "{}", status(&h));
    h.ex("addcol-aggregate sum cast=v:date").await;
    assert_eq!(status(&h), "addcol-aggregate: cast date: int, float or str");
    h.ex("addcol-aggregate sum col=nope").await;
    assert_eq!(status(&h), "addcol-aggregate: no column \"nope\"");
    h.ex("addcol-aggregate sum by=nope").await;
    assert_eq!(status(&h), "addcol-aggregate: no column \"nope\"");
    h.ex("addcol-aggregate cumsum order=-nope").await;
    assert_eq!(status(&h), "addcol-aggregate: no column \"nope\"");
    assert_eq!(view_csv(&h), "g,v\na,1\na,3\n");
}

/// S-68: `gza` adds N empty columns after the cursor, one undo step; `zi`
/// numbers rows by a step, `gzi` the selected ones.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_bulk_and_incr_steps() {
    let mut h = csv(b"a,b\n1,x\n2,y\n3,z\n").await;
    h.prompt("g z a", "2").await;
    let names = |h: &Harness| {
        let s = h.app.sheets.active();
        s.view_plan()
            .collect_schema()
            .unwrap()
            .iter_names()
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&h), ["a", "A", "B", "b"], "{}", status(&h));
    h.keys("U").await;
    assert_eq!(names(&h), ["a", "b"], "one undo step: {}", status(&h));
    h.prompt("z i", "5").await;
    assert_eq!(view_csv(&h), "a,A,b\n1,5,x\n2,10,y\n3,15,z\n");
    h.keys("j s s").await; // rows 2 and 3
    h.prompt("g z i", "-2").await;
    assert_eq!(view_csv(&h), "a,A,b\n1,5,x\n2,-2,y\n3,-4,z\n");
    h.prompt("z i", "1.5").await;
    assert!(status(&h).contains("isn't a whole number"), "{}", status(&h));
    h.ex("addcol-bulk 1").await;
    assert_eq!(names(&h).len(), 4);
}

/// S-68: a copy of the sheet (`"`) and a frozen copy of the column keep a
/// `z%` column's SI parse.
#[tokio::test(flavor = "multi_thread")]
async fn copies_keep_the_si_parse() {
    let mut h = csv(b"v\n1.2k\n3\n").await;
    h.keys("z %").await;
    assert_eq!(view_csv(&h), "v\n1200.0\n3.0\n");
    h.ex("freeze-col").await;
    assert_eq!(view_csv(&h), "v,v_frozen\n1200.0,1200.0\n3.0,3.0\n");
    h.keys("\"").await;
    assert_eq!(view_csv(&h), "v,v_frozen\n1200.0,1200.0\n3.0,3.0\n");
}

/// S-68: `z@` with an empty format changes nothing; `%r` makes a datetime.
#[tokio::test(flavor = "multi_thread")]
async fn customdate_needs_a_format() {
    let mut h = csv(b"d\n2024-01-02 03:04:05 PM\n").await;
    h.prompt("z @", "  ").await;
    assert_eq!(status(&h), "z@: a date format, like %d/%m/%Y");
    assert!(h.app.sheets.active().view.type_casts.is_empty());
    assert!(crate::sheet::fmt_has_time("%Y-%m-%d %r") && crate::sheet::fmt_has_time("%+"));
}

/// S-69: clean-names makes identifiers in one undo step; `zCtrl+R` reads the
/// file again and keeps the columns.
#[tokio::test(flavor = "multi_thread")]
async fn clean_names_and_reload_rows() {
    let mut h = csv(b"First Name,  a--b ,ok_1\nx,1,2\n").await;
    h.ex("clean-names").await;
    let names = |h: &Harness| view_csv(h).lines().next().unwrap().to_string();
    assert_eq!(names(&h), "First_Name,a_b,ok_1");
    h.keys("U").await;
    assert_eq!(names(&h), "First Name,a--b ,ok_1");
    h.keys("R").await;
    assert_eq!(names(&h), "First_Name,a_b,ok_1");
    h.prompt("=", "n = 1").await; // a derived column stays
    let path = h.app.sheets.active().source.path.clone().unwrap();
    std::fs::write(&path, "First Name,  a--b ,ok_1\ny,3,4\nz,5,6\n").unwrap();
    h.keys("z <C-r>").await;
    assert_eq!(status(&h), "reloaded");
    assert_eq!(view_csv(&h), "First_Name,n,a_b,ok_1\ny,1,3,4\nz,1,5,6\n");
    h.keys("F").await; // a freq sheet holds no file of its own
    h.keys("z <C-r>").await;
    assert_eq!(status(&h), "reload-rows: not a sheet read from a file");
}

/// `zCtrl+R` drops unsaved edits, so it asks first, as VisiData; the row
/// count after it is the file's new one.
#[tokio::test(flavor = "multi_thread")]
async fn reload_rows_asks_before_dropping_edits() {
    let mut h = csv(b"a\n1\n2\n").await;
    h.keys("d").await;
    let path = h.app.sheets.active().source.path.clone().unwrap();
    std::fs::write(&path, "a\n1\n2\n3\n").unwrap();
    h.keys("z <C-r>").await;
    assert_eq!(status(&h), "reload and discard 1 edit? y/N");
    h.keys("n").await;
    assert_eq!(view_csv(&h), "a\n2\n", "the delete stays");
    h.keys("z <C-r> y").await;
    h.pump().await;
    assert_eq!(status(&h), "reloaded");
    assert_eq!(view_csv(&h), "a\n1\n2\n3\n");
    assert_eq!(h.app.sheets.active().row_count(), Some(3));
}

/// S-77 §1: `:bin` names each row's range: `F`'s ranges and labels with no
/// edges, given edges (the last one inclusive; outside: null) otherwise, a
/// value per bin for a column of few ints.
#[tokio::test(flavor = "multi_thread")]
async fn bin_names_each_rows_range_as_f_counts_it() {
    let mut h = csv(b"v,s\n1,a\n2.5,b\n4,c\n,d\n10,e\n7,f\n").await;
    h.ex("bin 3").await;
    assert_eq!(
        view_csv(&h),
        "v,v_bin,s\n1.0,1.00 - 4.00,a\n2.5,1.00 - 4.00,b\n4.0,4.00 - 7.00,c\n,,d\n\
         10.0,7.00 - 10.00,e\n7.0,7.00 - 10.00,f\n"
    );
    // the same bins as F with numeric_binning
    h.ex("set numeric_binning true").await;
    h.ex("set histogram_bins 3").await;
    h.keys("h F").await; // the cursor went to v_bin
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.starts_with("v|count|percent|histogram\n1.00 - 4.00|2|"), "{t}");
    assert!(t.contains("\n7.00 - 10.00|2|"), "{t}");
    h.keys("q U").await;
    h.ex("bin 0 5 10").await;
    let t = view_csv(&h);
    assert!(t.contains("4.0,0.00 - 5.00") && t.contains("10.0,5.00 - 10.00"), "{t}");
    h.prompt("h :", "bin 2 5").await; // outside the edges: null; again: replaces it
    let t = view_csv(&h);
    assert!(t.contains("1.0,,a") && t.contains("2.5,2.00 - 5.00,b"), "{t}");
    h.keys("U").await;
    // edges finer than two decimals keep them in the labels
    h.prompt("h :", "bin 1 2.125 4").await;
    let t = view_csv(&h);
    assert!(t.contains("1.0,1.000 - 2.125,a") && t.contains("2.5,2.125 - 4.000,b"), "{t}");
    h.keys("U").await;
    h.prompt("c", "^s$").await;
    h.prompt(":", "bin").await;
    assert_eq!(status(&h), "bin: s is not numeric");
    h.prompt(":", "bin 5 1").await;
    assert_eq!(status(&h), "usage: :bin [n | edge edge…] (n 1–1000; edges ascending)");
    // few ints: a bin per value, as F
    let mut h = csv(b"n\n1\n2\n2\n3\n").await;
    h.ex("bin 10").await;
    assert_eq!(view_csv(&h), "n,n_bin\n1,1\n2,2\n2,2\n3,3\n");
}

/// A pasted row equals the copied one, an edit in a computed column included;
/// a cell that nobody edited follows its formula.
#[tokio::test(flavor = "multi_thread")]
async fn a_pasted_row_keeps_an_edit_in_a_computed_column() {
    let mut h = csv(b"n,s\n1,a\n2,b\n").await;
    h.ex("bin 10").await;
    h.prompt("c", "^n_bin$").await;
    h.ex("edit x").await;
    h.ex("derive label = n_bin || s").await;
    let before = view_csv(&h);
    assert_eq!(before, "n,n_bin,label,s\n1,x,xa,a\n2,2,2b,b\n");
    h.prompt("c", "^n_bin$").await;
    h.keys("y").await; // the copy is a job
    h.keys("p").await;
    assert_eq!(view_csv(&h), "n,n_bin,label,s\n1,x,xa,a\n1,x,xa,a\n2,2,2b,b\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), before, "one undo step");
    // the row below was not edited: its copy has no edit either
    h.keys("G y").await;
    h.keys("p").await;
    h.prompt("c", "^n$").await;
    h.ex("edit 1").await;
    assert_eq!(view_csv(&h), "n,n_bin,label,s\n1,x,xa,a\n2,2,2b,b\n1,1,1b,b\n");
    // under a new name too
    h.keys("g g").await;
    h.prompt("c", "^n_bin$").await;
    h.ex("rename range").await;
    h.keys("y").await; // the copy is a job
    h.keys("p").await;
    assert!(view_csv(&h).starts_with("n,range,label,s\n1,x,xa,a\n1,x,xa,a\n"), "{}", view_csv(&h));
}

/// Text pasted as rows fits an edited column as typed text does, and a value
/// that doesn't fit an edited computed column refuses the paste.
#[tokio::test(flavor = "multi_thread")]
async fn text_rows_paste_into_edited_columns() {
    let mut h = csv(b"n,ok\n1,true\n2,false\n").await;
    h.ex("derive twice = n * 2").await;
    h.prompt("c", "^ok$").await;
    h.ex("edit false").await;
    h.prompt("c", "^twice$").await;
    h.ex("edit 7").await;
    let before = view_csv(&h);
    assert!(before.contains("1,") && before.contains("7"), "{before}");
    h.paste("n\tok\ttwice\n5\tTrue\t10\n6\tfalse\t9\n").await;
    h.keys("p").await;
    assert_eq!(view_csv(&h), "n,twice,ok\n1,7,false\n5,10,true\n6,9,false\n2,4,false\n");
    h.keys("U").await;
    h.paste("n\tok\ttwice\n5\ttrue\tmany\n").await;
    h.keys("p").await;
    assert_eq!(view_csv(&h), before);
    assert!(status(&h).contains("\"many\" doesn't fit twice"), "{}", status(&h));
}

/// S-69: addcol-histogram and addcol-sparkline add derived text columns.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_histogram_and_sparkline() {
    let mut h = csv(b"k,a,b,c\nx,1,2,\ny,3,9,5\nz,2,2,2\n").await;
    h.keys("!").await; // k is a key: no bar for it
    h.ex("addcol-sparkline").await;
    h.keys("l").await; // on a
    h.ex("addcol-histogram").await;
    let bar = |n: usize| "■".repeat(n);
    let want = format!(
        "k,sparkline,a,a_histogram,b,c\nx,▁▇,1,\"\",2,\ny,▁▇▃,3,{},9,5\nz,▁▁▁,2,{},2,2\n",
        bar(20),
        bar(10)
    );
    assert_eq!(view_csv(&h), want);
    h.keys("U U").await;
    assert_eq!(view_csv(&h).lines().next(), Some("k,a,b,c"));
    // text that isn't a number gets no bar; the others still do
    let mut h = csv(b"v\n1\nn/a\n5\n").await;
    h.ex("addcol-histogram").await;
    assert_eq!(view_csv(&h), format!("v,v_histogram\n1,\"\"\nn/a,\n5,{}\n", "■".repeat(20)));
    // NaN and inf get no bar and don't set the bounds; `1e300` bounds aren't
    // SQL literals. Each once failed the derive or broke the sheet.
    for (body, bars) in [
        (&b"v\n1.5\ninf\n5\n"[..], "\"\",,■"),
        (b"v\nNaN\n1\n3\n", ",\"\",■"),
        (b"v\n-inf\n2\n", ",\"\""),
        (b"v\n1e300\n-1e300\n", "■,\"\""),
    ] {
        let mut h = csv(body).await;
        h.ex("addcol-histogram").await;
        assert_eq!(status(&h), "", "{body:?}");
        let got: Vec<String> = view_csv(&h)
            .lines()
            .skip(1)
            .map(|l| l.split_once(',').unwrap().1.replace(&"■".repeat(20), "■"))
            .collect();
        assert_eq!(got.join(","), bars, "{body:?}");
    }
}

/// S-69: `:type decimal` reads accounting negatives, scale from the data; `U` undoes it.
#[tokio::test(flavor = "multi_thread")]
async fn type_decimal_reads_accounting_negatives() {
    let mut h = csv(b"amt\n$1.5\n(2.25)\n").await;
    h.ex("type decimal").await;
    assert_eq!(view_csv(&h), "amt\n1.50\n-2.25\n");
    assert!(h.screen().contains("amt dec"), "{}", h.screen());
    h.keys("U").await;
    assert_eq!(view_csv(&h), "amt\n$1.5\n(2.25)\n");
    // a float column prints 2.5e20 and 1e-7: the exponent counts, not dropped
    let mut h = csv(b"v\n2.5e20\n0.0000001\n").await;
    h.ex("type decimal").await;
    assert_eq!(view_csv(&h), "v\n250000000000000000000.0000000\n0.0000001\n");
}

/// S-103: a decimal column takes the number aggregators.
#[tokio::test(flavor = "multi_thread")]
async fn sum_of_a_decimal_column() {
    let mut h = csv(b"k,v\na,1.5\na,2.25\n").await;
    h.keys("l").await;
    h.ex("type decimal").await;
    h.prompt("+", "sum").await;
    h.keys("h F").await;
    assert!(view_csv(&h).contains("3.75"), "{}\n{}", status(&h), view_csv(&h));
}

/// `@` on a `:type decimal` column reads epoch seconds, as on a float one.
#[tokio::test(flavor = "multi_thread")]
async fn date_of_a_decimal_column_reads_epoch_seconds() {
    let mut h = csv(b"v\n86400\n-1\n").await;
    h.ex("type decimal").await;
    h.keys("@").await;
    assert_eq!(view_csv(&h), "v\n1970-01-02\n1969-12-31\n");
}

/// `$` and `:type decimal` replace the column's type: an earlier view cast
/// (`@` date here) goes, and a `:filter-expr` reading the column refuses them.
#[tokio::test(flavor = "multi_thread")]
async fn currency_and_decimal_replace_view_casts() {
    let mut h = csv(b"k,t\na,2018-07-03\nb,$1.50\n").await;
    h.ex("cursor 1 t").await;
    h.keys("@").await;
    h.ex("type decimal").await;
    let s = h.app.sheets.active();
    assert!(s.view.type_casts.is_empty(), "{:?}", s.view.type_casts);
    assert!(s.view_plan().collect().is_ok(), "{}", status(&h));
    h.keys("@ $").await;
    assert!(h.app.sheets.active().view.type_casts.is_empty());
    assert!(h.app.sheets.active().view_plan().collect().is_ok(), "{}", status(&h));

    let mut h = csv(b"k,t\na,x1\nb,yy2\n").await;
    h.ex("filter-expr length(upper(\"t\")) > 0").await;
    h.ex("cursor 1 t").await;
    h.keys("$").await;
    assert!(status(&h).contains(":filter-expr reads t"), "{}", status(&h));
    h.ex("type decimal").await;
    assert!(status(&h).contains(":filter-expr reads t"), "{}", status(&h));
    assert!(h.app.sheets.active().view_plan().collect().is_ok());
}

/// S-65 §3.1: load options shape a later open, and a session replays them
/// before its open line and the defaults after.
#[tokio::test(flavor = "multi_thread")]
async fn load_options_shape_an_open_and_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("semi.csv");
    std::fs::write(&path, "exported by x\nUnit Price;qty\n1;2\n3;4\n5;6\n").unwrap();
    let mut h = Harness::new(5).await;
    for set in ["csv_delimiter ;", "skip 1", "clean_names true", "max_rows 2"] {
        h.ex(&format!("set {set}")).await;
    }
    h.ex(&format!("open {}", path.display())).await;
    assert_eq!(view_csv(&h), "Unit_Price,qty\n1,2\n3,4\n");
    let s = dir.path().join("s.vdrs");
    h.ex(&format!("mksession {}", s.display())).await;
    let text = std::fs::read_to_string(&s).unwrap();
    let open = text.find(&format!("open {}", path.display())).unwrap();
    let skip = text.find("set skip 1").unwrap_or_else(|| panic!("{text}"));
    assert!(skip < open && text[open..].contains("set skip 0"), "{text}");
    let mut h = Harness::new(5).await;
    h.ex(&format!("source {}", s.display())).await;
    assert_eq!(view_csv(&h), "Unit_Price,qty\n1,2\n3,4\n");
}

/// S-98: the text options shape an open, a session keeps them, `:export`
/// refuses the sheet, and a wrong encoding name is an error.
#[tokio::test(flavor = "multi_thread")]
async fn text_options_shape_an_open_and_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("l1.csv");
    std::fs::write(&path, b"a,n\ncaf\xe9 \\\"x\\\",1\n-,-\n").unwrap();
    let mut h = Harness::new(5).await;
    h.ex("set encoding cp437").await;
    assert!(status(&h).contains("encoding is a text encoding"), "{}", status(&h));
    for set in ["encoding latin-1", "null_value -", "csv_escapechar \\"] {
        h.ex(&format!("set {set}")).await;
    }
    h.ex(&format!("open {}", path.display())).await;
    let want = "a,n\n\"café \"\"x\"\"\",1\n,\n";
    assert_eq!(view_csv(&h), want);
    let s = dir.path().join("s.vdrs");
    h.ex(&format!("mksession {}", s.display())).await;
    let text = std::fs::read_to_string(&s).unwrap();
    assert!(text.contains("set null_value \"\"") && !text.contains("not saved"), "{text}");
    h.ex(&format!("export {}", dir.path().join("x.py").display())).await;
    assert!(
        status(&h).contains("encoding") || status(&h).contains("csv_escapechar"),
        "{}",
        status(&h)
    );
    let mut h = Harness::new(5).await;
    h.ex(&format!("source {}", s.display())).await;
    assert_eq!(view_csv(&h), want);
    h.ex("set null_value").await;
    assert!(status(&h).ends_with("null_value="), "{}", status(&h));
}

/// `:bin 1000` on 20k rows: each row's label comes from a CASE tree, not a
/// list of every label built per row (that took rows × bins memory: 1M rows
/// by 1000 bins ran out of memory). The labels match `F`'s ranges.
#[tokio::test(flavor = "multi_thread")]
async fn bin_with_many_ranges_stays_small() {
    let values: Vec<u64> = (0..20_000).map(|i| (i * 7919) % 100_000).collect();
    let max = *values.iter().max().unwrap();
    let mut s = String::from("amt\n");
    for v in &values {
        s += &format!("{v}\n");
    }
    let mut h = csv(s.as_bytes()).await;
    // only Linux has /proc; elsewhere the labels are the whole test
    let peak = || {
        if !cfg!(target_os = "linux") {
            return 0;
        }
        let st = std::fs::read_to_string("/proc/self/status").unwrap();
        let kb = st.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap();
        kb.trim().trim_end_matches(" kB").parse::<u64>().unwrap()
    };
    let before = peak();
    h.ex("bin 1000").await;
    let grew = peak().saturating_sub(before);
    assert!(grew < 400_000, "bin grew the peak by {grew} kB");
    let labels = crate::sheet::Binning::labels(0.0, max as f64 / 1000.0, 1000);
    let view = view_csv(&h);
    let row = |v: u64| view.lines().find(|l| l.starts_with(&format!("{v},"))).map(String::from);
    assert_eq!(row(0), Some(format!("0,{}", labels[0])));
    assert_eq!(row(max), Some(format!("{max},{}", labels[999])));
}

/// `:addcol-split` (S-101): a list column that `(` expands; `regex_maxsplit`
/// keeps the rest of the text, its separators too, in the last item.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_split_makes_a_list_column() {
    let mut h = csv(b"id,tags\n1,a-b_c-d\n2,x\n3,\n").await;
    h.keys("l").await;
    h.ex("addcol-split").await;
    assert_eq!(status(&h), "usage: :addcol-split <regex>");
    h.ex("addcol-split (").await;
    assert!(status(&h).contains("bad regex"), "{}", status(&h));
    h.ex("addcol-split -*").await;
    assert_eq!(status(&h), "addcol-split: -* matches empty text");
    h.ex("set regex_maxsplit 2").await;
    h.ex("addcol-split [-_]").await;
    assert_eq!(status(&h), "added tags_re; ( expands it");
    assert_eq!(h.current_column(), "tags_re");
    h.keys("(").await;
    let got = view_csv(&h);
    assert_eq!(got.lines().nth(1), Some("1,a-b_c-d,a,b,c-d"), "{got}");
    assert_eq!(got.lines().nth(2), Some("2,x,x,,"), "{got}");
    h.keys("U U").await;
    assert_eq!(view_csv(&h), "id,tags\n1,a-b_c-d\n2,x\n3,\n");
    h.ex("set regex_maxsplit 0").await;
    h.keys("g h l").await;
    h.ex("addcol-split [-_]").await;
    h.keys("(").await;
    let got = view_csv(&h);
    assert_eq!(got.lines().nth(1), Some("1,a-b_c-d,a,b,c,d"), "{got}");
}

/// `z'` (S-101): the copy takes the column's name, place and key; the
/// original is hidden, and one undo brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn setcol_freeze_replaces_the_column() {
    let mut h = csv(b"id,amt,name\n1,2.5,a\n2,4,b\n").await;
    let before = view_csv(&h);
    h.keys("! l % z '").await;
    assert_eq!(status(&h), "froze amt; the original is hidden as amt_unfrozen");
    assert_eq!(view_csv(&h), "id,amt,name\n1,2.5,a\n2,4.0,b\n");
    assert_eq!(h.current_column(), "amt");
    h.keys("z '").await;
    assert!(status(&h).ends_with("column already exists: amt_unfrozen"), "{}", status(&h));
    let v = &h.app.sheets.active().view;
    assert!(v.hidden.contains("amt_unfrozen"));
    assert_eq!(v.keys, ["id"]);
    // an edit of the copy leaves the original
    h.keys("e <C-u> 9 <CR>").await;
    h.ex("unhide").await;
    assert_eq!(view_csv(&h), "id,amt,amt_unfrozen,name\n1,9.0,2.5,a\n2,4.0,4.0,b\n");
    h.keys("U U U U U").await;
    assert_eq!(view_csv(&h), before);
    h.keys("g h ! z '").await;
    assert_eq!(h.app.sheets.active().view.keys, ["id"], "{}", status(&h));
    assert!(view_csv(&h).starts_with("id,amt,name\n"), "{}", view_csv(&h));
}

/// The cast is on every row, so a filter doesn't cost the hidden rows digits.
#[tokio::test(flavor = "multi_thread")]
async fn type_decimal_under_a_filter_keeps_the_digits_of_hidden_rows() {
    let mut h = csv(b"id,x\n1,2.5\n2,$1.125\n").await;
    h.ex("filter-expr id = 1").await;
    h.keys("l").await;
    h.ex("type decimal").await;
    h.pump().await;
    h.ex("unfilter").await;
    assert_eq!(view_csv(&h), "id,x\n1,2.500\n2,1.125\n");
}
