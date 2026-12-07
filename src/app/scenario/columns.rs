//! Column commands: header names, freeze copies, join-cols, aggregates, casts.

use super::*;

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
    assert_eq!(v.aggregators, [("amt".to_string(), "sum".to_string())]);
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

/// `:addcol-agg`, as sessions write it: the column `:addcol-aggregate` makes.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_agg_spells_out_an_aggregate_column() {
    let mut h = csv(b"k,v\nx,3\ny,1\nx,5\n").await;
    h.ex("addcol-agg v_sum sum by=v over=k").await;
    assert_eq!(view_csv(&h), "k,v_sum,v\nx,8,3\ny,1,1\nx,8,5\n");
    h.ex("addcol-agg v_max max").await; // no by=
    assert!(status(&h).starts_with("usage: :addcol-agg <name> <agg> by="), "{}", status(&h));
    h.keys("U").await;
    assert_eq!(view_csv(&h), "k,v\nx,3\ny,1\nx,5\n");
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
