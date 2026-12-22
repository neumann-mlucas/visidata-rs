//! Derived-sheet edge cases: describe, freq, melt, derive, refresh.

use super::*;

/// S-41 F: `zs` on the describe sheet selects the rows a stat describes
/// on the sheet below; an even count's median takes both middle rows.
#[tokio::test(flavor = "multi_thread")]
async fn describe_select_cell() {
    let mut h = csv(b"n,k\n1,a\n2,b\n3,c\n4,d\n,e\n").await;
    h.keys("I").await;
    assert!(h.app.sheets.active().name.starts_with("describe"));
    // column errors nulls distinct mode min max sum median
    h.keys("8 l z s").await;
    h.keys("2 h z s").await; // max
    h.keys("4 h z s").await; // nulls
    h.keys("q").await;
    let sel: Vec<u64> = h.app.sheets.active().view.selected.iter().collect();
    assert_eq!(sel, [1, 2, 3, 4], "{}", status(&h));
}

/// `0.0` and `-0.0` are one freq row (as in VisiData), and Enter on it opens
/// both rows (S-56 relation 7: the dive matched `0.0` only).
#[tokio::test(flavor = "multi_thread")]
async fn freq_dive_on_zero_finds_negative_zero() {
    let mut h = csv(b"id,v\n1,0.0\n2,-0.0\n3,2.5\n").await;
    h.keys("l F").await;
    assert!(h.screen().contains(" 0.0║       2"), "{}", h.screen());
    h.keys("<CR>").await;
    let dive = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(dive.height(), 2, "{}", h.screen());
}

/// S-58 walk probe: `M` on a sheet whose key column is hidden melts the
/// shown columns and leaves the hidden key out (VisiData `keyCols`: a hidden
/// key is no key).
#[tokio::test(flavor = "multi_thread")]
async fn melt_with_a_hidden_key_leaves_it_out() {
    let mut h = csv(b"k,n,m\na,1,2\nb,3,4\n").await;
    h.keys("! -").await;
    h.keys("M").await;
    assert_eq!(view_csv(&h), "Variable,Value\nn,1\nm,2\nn,3\nm,4\n", "{}", status(&h));
}

/// S-81: `:melt` alone is `M`, so a macro that recorded `M` (as `melt`)
/// replays; with arguments it is `:unpivot`.
#[tokio::test(flavor = "multi_thread")]
async fn ex_melt_alone_melts_like_m() {
    let mut h = csv(b"k,n,m\na,1,2\nb,3,4\n").await;
    h.keys("!").await;
    h.ex("melt").await;
    assert_eq!(view_csv(&h), "k,Variable,Value\na,n,1\na,m,2\nb,n,3\nb,m,4\n", "{}", status(&h));
}

/// S-58 walk probe: the columns sheet's Enter opens the freq of a hidden
/// column, as VisiData; `gF` leaves a hidden key out (VisiData `keyCols`).
#[tokio::test(flavor = "multi_thread")]
async fn freq_of_a_hidden_column() {
    let mut h = csv(b"k,n\na,1\nb,3\n").await;
    h.keys("! - C <CR>").await;
    assert_eq!(
        view_csv(&h),
        "k,count,percent,histogram\na,1,50.0,■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■\nb,1,50.0,■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■\n",
        "{}",
        status(&h)
    );
    h.keys("q q g F").await;
    assert_eq!(h.app.sheets.len(), 1, "{}", h.screen());
    assert_eq!(status(&h), "there are no key columns to group by");
}

/// S-58 walk probe: a melt of a melt melts the columns `Variable` and
/// `Value`; a key of either name would clash, so it is refused.
#[tokio::test(flavor = "multi_thread")]
async fn melt_of_a_melt() {
    let mut h = csv(b"k,n\na,1\n").await;
    h.keys("M M").await;
    assert_eq!(
        view_csv(&h),
        "Variable,Value\nVariable,k\nValue,a\nVariable,n\nValue,1\n",
        "{}",
        status(&h)
    );
    h.keys("!").await;
    let sheets = h.app.sheets.len();
    h.keys("M").await;
    assert_eq!(h.app.sheets.len(), sheets, "{}", h.screen());
    assert_eq!(status(&h), "unpivot: key Variable clashes with the melt's own column");
}

/// S-55: `:derive` reads stored values, not the view's casts; a derive
/// that only fails on evaluation (`upper` of a bool) is refused.
#[tokio::test(flavor = "multi_thread")]
async fn derive_that_fails_to_evaluate_is_refused() {
    let mut h = csv(b"id,A\n1,true\n2,false\n").await;
    h.ex("derive b = length(upper(\"A\"))").await;
    assert!(status(&h).contains("expected `String`, got `bool`"), "{}", status(&h));
    assert_eq!(view_csv(&h), "id,A\n1,true\n2,false\n");
}

/// S-30 A: `<C-r>` rebuilds a freq sheet from its parent's current view; `U`
/// goes back; `:link` catches up on activation; a closed parent leaves the copy.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_rebuilds_derived_sheets_from_the_parent() {
    let mut h = csv(b"id,region\n1,a\n2,b\n3,a\n4,c\n").await;
    let freq = |h: &Harness| {
        let t = csv_text(h.app.sheets.active(), b',');
        t.lines()
            .skip(1)
            .map(|l| l.split(',').take(2).collect::<Vec<_>>().join("="))
            .collect::<Vec<_>>()
            .join(" ")
    };
    h.keys("l F").await;
    assert_eq!(freq(&h), "a=2 b=1 c=1");
    let base = h.app.sheets.active().name.split(": ").nth(1).unwrap().to_string();
    raise(&mut h, &base).await; // freq stays open
    h.prompt("g z |", "^[ab]$").await;
    raise(&mut h, "freq(").await;
    assert_eq!(freq(&h), "a=2 b=1 c=1", "unlinked: no change by itself");
    h.keys("<C-r>").await;
    assert_eq!(freq(&h), "a=2 b=1");
    h.keys("U").await;
    assert_eq!(freq(&h), "a=2 b=1 c=1");
    h.prompt("<C-r> :", "link").await;
    assert!(title(&h).contains("⟳"), "{}", title(&h));
    raise(&mut h, &base).await;
    h.prompt("g z |", "^a$").await;
    raise(&mut h, "freq(").await;
    assert_eq!(freq(&h), "a=2", "linked: caught up on activation");
    raise(&mut h, &base).await;
    h.keys("q").await; // close the parent
    assert!(title(&h).contains("freq("), "{}", title(&h));
    h.keys("<C-r>").await;
    assert_eq!(status(&h), "refresh: parent closed, rebuilt from its copy");
    assert_eq!(freq(&h), "a=2");
    h.ex("unlink").await;
    assert!(!title(&h).contains("⟳"), "{}", title(&h));
}

/// A freq sheet numbers its rows by position: after `<C-r>` the groups may
/// sit elsewhere, so the selection goes rather than pick other groups.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_drops_a_selection_by_position() {
    let mut h = csv(b"id,region\n1,a\n2,b\n3,b\n4,c\n").await;
    h.keys("l F").await; // b=2 a=1 c=1
    h.keys("s").await; // b
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    let base = h.app.sheets.active().name.split(": ").nth(1).unwrap().to_string();
    raise(&mut h, &base).await;
    h.prompt("g z |", "^[ac]$").await;
    raise(&mut h, "freq(").await;
    h.keys("<C-r>").await;
    assert!(h.app.sheets.active().view.selected.is_empty(), "row 0 is now a, not b");
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_reads_a_file_again() {
    let mut h = csv(b"id\n1\n").await;
    let path = h.app.sheets.active().source.path.clone().unwrap();
    std::fs::write(&path, "id\n1\n2\n").unwrap();
    h.keys("<C-r>").await;
    assert_eq!(view_csv(&h), "id\n1\n2\n", "{}", status(&h));
}

/// `gM` (VisiData melt-regex): the last group names the value column.
#[tokio::test(flavor = "multi_thread")]
async fn melt_by_a_regex_on_the_column_names() {
    let mut h =
        csv(b"id,unit_cost,unit_code,total_cost,note\n1,1.5,a,3,x\n2,,,8,y\n3,,,,z\n").await;
    h.keys("! g M <CR>").await; // the prompt starts as (.*)_(.*)
    assert_eq!(
        view_csv(&h),
        "id,Variable,cost,code\n1,unit,1.5,a\n1,total,3,\n2,total,8,\n",
        "{}",
        status(&h)
    );
    assert_eq!(status(&h), "no match, left out: note");
    assert_eq!(h.app.sheets.active().view.keys, ["id"]);
    // one group: the values share a column, as text when their types differ
    h.keys("q").await;
    h.ex("melt-regex unit_(.*)").await;
    assert_eq!(view_csv(&h), "id,Variable,Value\n1,cost,1.5\n1,code,a\n");
    h.keys("q").await;
    for (regex, says) in [
        ("cost", "melt-regex: the regex needs a capture group, as (.*)_(.*)"),
        ("(zzz)", "melt-regex: no column name matches"),
    ] {
        h.ex(&format!("melt-regex {regex}")).await;
        assert_eq!(status(&h), says);
    }
}

/// S-68: `zF` sums up all rows and the selected rows; `gI` describes the
/// columns of every sheet on the stack.
#[tokio::test(flavor = "multi_thread")]
async fn freq_summary_and_describe_all() {
    let mut h = csv(b"g,n\na,1\nb,2\na,3\nc,4\n").await;
    h.keys("s s").await;
    h.keys("z F").await;
    let out = view_csv(&h);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows[0], "Total,count,percent,histogram", "{out}");
    assert!(rows[1].starts_with("Total,4,100.0,"), "{out}");
    assert!(rows[2].starts_with("Selected,2,50.0,"), "{out}");
    h.keys("q l F").await; // a freq sheet over `n` on the stack too
    h.keys("g I").await;
    let s = h.app.sheets.active();
    assert_eq!(s.name, "describe_all");
    let out = view_csv(&h);
    assert_eq!(out.lines().count(), 1 + 2 + 4, "{out}"); // g n, then n count percent histogram
    assert!(out.starts_with("sheet,column,errors"), "{out}");
}

/// S-78 §2: `gI` on the sheets list describes only the selected sheets
/// (VisiData describe-selected); none selected says so.
#[tokio::test(flavor = "multi_thread")]
async fn describe_selected_sheets_from_the_sheets_list() {
    let mut h = csv(b"g,n\na,1\nb,2\n").await;
    h.keys("F S").await; // the file and its freq sheet on the stack
    h.keys("g I").await;
    assert_eq!(status(&h), "describe-selected: select sheets on the stack first (s)");
    let names = view_csv(&h);
    let freq =
        names.lines().skip(1).position(|l| l.contains("_freq") || l.contains("freq")).unwrap();
    h.keys(&"j ".repeat(freq)).await;
    h.keys("s g I").await;
    let s = h.app.sheets.active();
    assert_eq!(s.name, "describe_all");
    let out = view_csv(&h);
    // only the freq sheet's columns: g count percent histogram
    assert_eq!(out.lines().count(), 1 + 4, "{names}\n{out}");
}

/// S-76: `describe_aggrs` picks the describe sheet's aggregator columns;
/// a text column gets empty cells, an unknown name a toast.
#[tokio::test(flavor = "multi_thread")]
async fn describe_aggrs_adds_skew_kurtosis_outliers() {
    let mut h = csv(b"g,n\na,1\nb,2\na,3\nc,4\nd,100\n").await;
    h.ex("set describe_aggrs mean skew kurtosis outliers").await;
    h.keys("I").await;
    let out = view_csv(&h);
    let rows: Vec<&str> = out.lines().collect();
    assert!(rows[0].ends_with(",median,mean,skew,kurtosis,outliers"), "{out}");
    assert!(rows[1].starts_with("g,") && rows[1].ends_with(",,,,"), "{out}");
    let n: Vec<&str> = rows[2].rsplitn(5, ',').collect();
    assert_eq!(n[0], "1", "{out}"); // outliers: 100
    assert!(n[2].starts_with("2.2"), "{out}"); // skew
    h.keys("q").await;
    h.ex("set describe_aggrs mean nope").await;
    h.keys("I").await;
    assert_eq!(h.app.toast.as_deref(), Some("describe_aggrs: no aggregator nope"));
}

/// S-76: `:corr` gives a row and a column per numeric column; the diagonal
/// is 1, a column against its negation -1, and a pair skips its null rows.
#[tokio::test(flavor = "multi_thread")]
async fn corr_matrix_of_numeric_columns() {
    let mut h = csv(b"g,a,b,c\nx,1,-1,5\ny,2,-2,\nz,3,-3,1\nw,4,-4,9\n").await;
    h.ex("corr").await;
    let s = h.app.sheets.active();
    assert_eq!(s.view.keys, ["column"]);
    let out = view_csv(&h);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows[0], "column,a,b,c", "{out}");
    assert!(rows[1].starts_with("a,1.0,-1.0,"), "{out}");
    assert!(rows[3].ends_with(",1.0"), "{out}"); // c with itself, the null row left out
    h.keys("q").await;
    h.keys("l").await;
    h.ex("hide-col").await;
    h.keys("l").await;
    h.ex("hide-col").await;
    h.ex("corr").await;
    assert_eq!(h.app.toast.as_deref(), Some("corr: needs two numeric columns"), "{}", h.screen());
}

/// S-76: `:qq` pushes the column's rows sorted with their normal quantiles,
/// and a plot of them over the fitted line; `q` leaves the plot for the table.
#[tokio::test(flavor = "multi_thread")]
async fn qq_plots_sorted_values_against_normal_quantiles() {
    let mut h = csv(b"g,n\na,5\nb,1\nc,\nd,3\ne,2\nf,4\n").await;
    h.keys("l").await;
    h.ex("qq").await;
    assert!(
        matches!(h.app.sheets.active().origin, crate::sheet::Origin::Plot { .. }),
        "{}",
        h.screen()
    );
    h.keys("q").await;
    let out = view_csv(&h);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows[0], "normal_quantile,g,n,normal_fit", "{out}");
    assert_eq!(rows.len(), 6, "{out}"); // the null left out
    assert!(rows[1].starts_with("-1.28") && rows[1].contains(",b,1,"), "{out}");
    assert_eq!(rows[3], "0.0,d,3,3.0", "{out}"); // the median on the line
    h.keys("q h").await;
    h.ex("qq").await;
    assert_eq!(h.app.toast.as_deref(), Some("qq: g is str; needs numbers"), "{}", h.screen());
    // ±inf and NaN are left out too: a fit through them would be inf
    let mut h = csv(b"n\n1.5\ninf\n2.5\n-inf\nNaN\n3.5\n").await;
    h.ex("qq").await;
    h.keys("q").await;
    let out = view_csv(&h);
    assert_eq!(out.lines().count(), 4, "{out}");
    assert!(out.lines().nth(2).is_some_and(|r| r.ends_with(",2.5,2.5")), "{out}");
}

/// VisiData `setKeys`: the pivot sheet keys its group-by columns, so `g.`
/// plots every category column against them (`W` and `:pivot`).
#[tokio::test(flavor = "multi_thread")]
async fn pivot_keys_its_group_columns_and_plots() {
    let mut h = csv(b"week,cat,spent\n1,a,2\n1,b,3\n2,a,4\n2,b,1\n").await;
    h.keys("!").await;
    h.keys("l l").await;
    h.prompt("+", "sum").await;
    h.keys("h W").await;
    assert_eq!(h.app.sheets.active().view.keys, ["week"], "{}", h.screen());
    h.keys("g .").await;
    assert!(
        matches!(h.app.sheets.active().origin, crate::sheet::Origin::Plot { .. }),
        "{}",
        h.screen()
    );
    h.keys("q q").await;
    h.ex("pivot week cat spent agg=sum").await;
    assert_eq!(h.app.sheets.active().view.keys, ["week"], "{}", h.screen());
}

/// S-85: `:pivot` takes several index columns: a row per combination, each
/// index column a key that takes edits.
#[tokio::test(flavor = "multi_thread")]
async fn pivot_by_two_index_columns() {
    let mut h =
        csv(b"store,model,month,amt\nA,x1,jan,1\nA,x1,feb,2\nA,x2,jan,3\nB,x1,jan,4\nB,x1,jan,5\n")
            .await;
    h.ex("pivot store,model month amt agg=sum").await;
    let s = h.app.sheets.active();
    assert!(s.name.starts_with("pivot(store,model×month→amt)"), "{}", s.name);
    assert_eq!(s.view.keys, ["store", "model"]);
    let t = csv_text(s, b'|');
    assert!(t.starts_with("store|model|jan|feb\nA|x1|1|2\nA|x2|3|\nB|x1|9|"), "{t}");
    h.keys("l").await; // model
    h.prompt("e <C-u>", "x9").await;
    assert!(view_csv(&h).contains("A,x9,1,2"), "{}\n{}", status(&h), view_csv(&h));
    h.keys("l").await; // jan: computed
    h.prompt("e <C-u>", "7").await;
    assert_eq!(status(&h), "cannot edit readonly column jan");
}

/// S-85: a Lua aggregator pivots by every index column too.
#[tokio::test(flavor = "multi_thread")]
async fn lua_pivot_by_two_index_columns() {
    let mut h =
        csv(b"store,model,month,amt\nA,x1,jan,1\nA,x1,jan,2\nA,x2,jan,3\nB,x1,feb,4\n").await;
    h.app.plugins = Some(
        crate::plugins::Plugins::load_from_source(
            r#"vd.register_aggregator("n", function(vs) return #vs end)"#,
        )
        .unwrap(),
    );
    h.ex("pivot store,model month amt agg=n").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.shape(), (3, 4), "{df}"); // (A,x1) (A,x2) (B,x1); store, model, jan, feb
}

/// S-85: `:melt <on,…> index=<col,…>` keeps the index columns as keys.
#[tokio::test(flavor = "multi_thread")]
async fn melt_keeps_the_index_columns() {
    let mut h = csv(b"id,jan,feb\n1,10,20\n2,30,40\n").await;
    h.ex("melt jan,feb index=id").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.starts_with("id|Variable|Value\n1|jan|10\n1|feb|20\n2|jan|30"), "{t}");
}

/// S-93 §5: the first edit of a derived sheet bigger than its window copies
/// the rows in a job. Keys typed meanwhile wait, then apply in order.
#[tokio::test(flavor = "multi_thread")]
async fn first_edit_of_a_big_melt_copies_in_a_job() {
    let mut h = Harness::new(2000).await; // more rows than a window
    h.ex("melt amt index=id").await;
    let s = h.app.sheets.active();
    assert!(s.copy_plan().is_some());
    assert!(s.row_count().unwrap() > s.window().unwrap().height() as u64, "copies inline");
    h.keys("d j d").await;
    let s = h.app.sheets.active();
    assert!(s.state.memory_base.is_some(), "{}", status(&h));
    let t = csv_text(s, b',');
    // the same rows as the inline copy of a small melt deletes
    assert!(t.starts_with("id,Variable,Value\n3,amt,4.5\n4,amt,6.0\n"), "{t}");
    // undo past the edits brings the melt back, as before (S-45 A)
    h.keys("U U").await;
    assert!(csv_text(h.app.sheets.active(), b',').starts_with("id,Variable,Value\n1,amt,1.5\n"));
}
