use super::*;
use crate::reader::{self, SourceKind};

mod edit;
mod rows;
mod save;

fn sheet_of(csv: &str) -> (Sheet, tempfile::NamedTempFile) {
    let t = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(t.path(), csv).unwrap();
    let loaded = reader::open(t.path().as_os_str(), None).unwrap();
    (Sheet::from_source(0, loaded), t)
}
use std::io::Write;

fn make_sheet() -> (Sheet, tempfile::NamedTempFile) {
    sheet_of("name,n\nalice,3\nbob,1\ncarol,2\n")
}

#[test]
fn window_plan_hide_key_reorders() {
    let (mut s, _tmp) = make_sheet();
    s.view.keys.push("n".into());
    s.view.hidden.insert("name".into());
    let df = s.window_plan().collect().unwrap();
    let names: Vec<&str> = df.get_column_names().into_iter().map(|s| s.as_ref()).collect();
    assert_eq!(names, vec!["n"]);
}

#[test]
fn window_plan_type_cast_int() {
    let (mut s, _tmp) = sheet_of("n\n42\n17\n5\n");
    // Even though CSV already inferred Int64, type-cast to Int64 should be a no-op pass.
    s.view.type_casts.push(("n".into(), DataType::Int64.into()));
    let df = s.window_plan().collect().unwrap();
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Int64);
}

#[test]
fn window_plan_sort_asc() {
    let (mut s, _tmp) = make_sheet();
    s.view.sort.push(SortKey { column: "n".into(), order: SortOrder::Asc });
    let df = s.window_plan().collect().unwrap();
    let col = df.column("n").unwrap();
    let got: Vec<i64> =
        (0..col.len()).map(|i| col.get(i).unwrap().try_extract::<i64>().unwrap()).collect();
    assert_eq!(got, vec![1, 2, 3]);
}

#[test]
fn window_plan_filter_regex() {
    let (mut s, _tmp) = make_sheet();
    s.view.filter = Some(FilterState { column: "name".into(), regex: "^(alice|bob)$".into() });
    let df = s.window_plan().collect().unwrap();
    assert_eq!(df.height(), 2);
}

#[test]
fn freq_sheet_counts_and_sorts_desc() {
    let (parent, _tmp) = sheet_of("color\nred\nblue\nred\ngreen\nred\nblue\n");
    let freq = Sheet::freq_from(&parent, 1, "color");
    let df = freq.plan.clone().collect().unwrap();
    assert_eq!(df.width(), 4); // color + count + percent + histogram
    assert_eq!(df.height(), 3); // red/blue/green
    let counts = df.column("count").unwrap();
    let first: i64 = counts.get(0).unwrap().try_extract().unwrap();
    assert_eq!(first, 3); // red leads
    let pct = df.column("percent").unwrap();
    let first_pct: f64 = pct.get(0).unwrap().try_extract().unwrap();
    assert!((first_pct - 50.0).abs() < 0.01); // 3/6 = 50%
    // bars scale by count, rounding down: red 3 → 38, blue 2 → 25, green 1 → 12
    let bars: Vec<usize> = df
        .column("histogram")
        .unwrap()
        .str()
        .unwrap()
        .iter()
        .map(|b| b.unwrap().chars().count())
        .collect();
    assert_eq!(bars, [38, 25, 12]);
}

#[test]
fn pivot_sum_shape() {
    let (parent, _tmp) = sheet_of(
        "region,note,product,qty\nwest,x,a,1\nwest,y,b,2\neast,z,a,3\neast,w,b,4\nwest,v,a,5\n",
    );
    let piv = Sheet::pivot_from(&parent, 1, &["region".into()], "product", "qty", "sum").unwrap();
    let df = piv.plan.clone().collect().unwrap();
    // columns: region, a, b; `note` isn't read
    let names: Vec<_> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    assert_eq!(names, ["region", "a", "b"]);
    let sums =
        |c: &str| -> Vec<Option<i64>> { df.column(c).unwrap().i64().unwrap().iter().collect() };
    assert_eq!(sums("a"), [Some(6), Some(3)]); // west, east
    assert_eq!(sums("b"), [Some(2), Some(4)]);
}

/// S-89: a pivot on categorical keys gives the text pivot's table for every
/// aggregate: a missing pair (east × c), a null value and a null key.
#[test]
fn pivot_on_categorical_keys_as_on_text() {
    let csv = "region,product,qty\nwest,a,1\nwest,b,\neast,a,3\nwest,a,5\n,c,7\neast,b,4\n";
    let (parent, _tmp) = sheet_of(csv);
    let all = parent.view_plan().collect().unwrap();
    let e = element();
    let aggs = [
        ("sum", e.clone().sum()),
        ("mean", e.clone().mean()),
        ("count", len().cast(DataType::Int64)),
        ("min", e.clone().min()),
        ("max", e.clone().max()),
        ("first", e.clone().first()),
        ("last", e.last()),
    ];
    for (name, agg) in aggs {
        let want = pivot_df(&all, "product", &["region".into()], "qty", agg).unwrap();
        let piv = Sheet::pivot_from(&parent, 1, &["region".into()], "product", "qty", name);
        let got = piv.unwrap().plan.collect().unwrap();
        assert!(got.equals_missing(&want), "{name}: got {got} want {want}");
    }
}

#[test]
fn unpivot_longform() {
    let (parent, _tmp) = sheet_of("id,a,b\n1,10,20\n2,30,40\n");
    let on = vec!["a".to_string(), "b".to_string()];
    let index = vec!["id".to_string()];
    let s = Sheet::unpivot_from(&parent, 1, &on, &index);
    let df = s.plan.clone().collect().unwrap();
    assert_eq!(df.height(), 4); // 2 rows × 2 unpivoted columns
}

/// S-88: the melt is row-major and leaves out nulls, with no sort in its
/// plan, so a window of it streams.
#[test]
fn unpivot_is_row_major_without_a_sort() {
    let (parent, _tmp) = sheet_of("id,a,b\n1,10,\n2,30,40\n");
    let on = vec!["a".to_string(), "b".to_string()];
    let s = Sheet::unpivot_from(&parent, 1, &on, &["id".to_string()]);
    let df = s.plan.clone().collect().unwrap();
    let cell = |c: &str, i: usize| df.column(c).unwrap().get(i).unwrap().str_value().to_string();
    let rows: Vec<String> = (0..df.height())
        .map(|i| format!("{} {} {}", cell("id", i), cell("Variable", i), cell("Value", i)))
        .collect();
    assert_eq!(rows, ["1 a 10", "2 a 30", "2 b 40"]);
    let plan = s.plan.describe_optimized_plan().unwrap();
    assert!(!plan.contains("SORT"), "{plan}");
}

/// A wide melt sorts only when its parent's row count is known and small, and
/// both plans give the same rows.
#[test]
fn wide_unpivot_sorts_only_when_small() {
    let on: Vec<String> = (0..10).map(|c| format!("c{c}")).collect();
    // `c3` is null in the first row
    let (mut parent, _tmp) =
        sheet_of(&format!("id,{}\n2,0,1,2,,4,5,6,7,8,9\n1,9,8,7,6,5,4,3,2,1,0\n", on.join(",")));
    let mut melt = |rows: Option<u64>| {
        parent.view.total_rows = rows;
        let s = Sheet::unpivot_from(&parent, 1, &on, &["id".to_string()]);
        let sorts = s.plan.describe_optimized_plan().unwrap().contains("SORT");
        (sorts, s.plan.clone().collect().unwrap())
    };
    let (sorts, small) = melt(Some(2));
    assert!(sorts);
    assert_eq!(small.height(), 19);
    for rows in [None, Some(MAX_CELLS as u64 / 10 + 1)] {
        let (sorts, large) = melt(rows);
        assert!(!sorts, "{rows:?} rows");
        assert!(small.equals_missing(&large), "{small}\n{large}");
    }
}

/// S-88: a melt counts its parent's non-null values; a filter on the melt
/// counts the filtered rows instead.
#[test]
fn unpivot_count_shortcut_matches_the_rows() {
    let (parent, _tmp) = sheet_of("id,a,b\n1,10,\n2,30,40\n3,,\n");
    let on = vec!["a".to_string(), "b".to_string()];
    let mut s = Sheet::unpivot_from(&parent, 1, &on, &["id".to_string()]);
    let count = |s: &Sheet| {
        let df = s.count_plan().collect().unwrap();
        df.columns()[0].get(0).unwrap().try_extract::<u64>().unwrap()
    };
    assert!(s.state.count_shortcut.is_some());
    assert_eq!(count(&s), 3);
    assert_eq!(count(&s), s.plan.clone().collect().unwrap().height() as u64);
    s.set_filter_expr(Some("Variable = 'a'")).unwrap();
    assert_eq!(count(&s), 2);
}

/// S-88: list columns of one type melt one list per value; the melt
/// does not join them.
#[test]
fn unpivot_of_same_type_lists_keeps_each_list() {
    // 2 columns melt by position, 10 (past `MELT_PICK_MAX`) by `unpivot`
    for k in [2usize, 10] {
        let list = |n: usize| Series::new("".into(), vec![1i64; n]);
        let mut columns = vec![Series::new("id".into(), [1i64, 2]).into()];
        for c in 0..k {
            let s = Series::new(format!("c{c}").into(), [list(1 + c % 2), list(2 - c % 2)]);
            columns.push(s.into());
        }
        let df = DataFrame::new_infer_height(columns).unwrap();
        let src = reader::LoadedSource::from_df(SourceKind::Json, "lists".into(), None, df);
        let parent = Sheet::from_source(0, src);
        let on: Vec<String> = (0..k).map(|c| format!("c{c}")).collect();
        let s = Sheet::unpivot_from(&parent, 1, &on, &["id".to_string()]);
        let df = s.plan.clone().collect().unwrap();
        let lens: Vec<usize> = (0..df.height())
            .map(|i| match df.column("Value").unwrap().get(i).unwrap() {
                AnyValue::List(l) => l.len(),
                v => panic!("{k} columns: not a list: {v}"),
            })
            .collect();
        let want: Vec<usize> = [0, 1]
            .iter()
            .flat_map(|r| (0..k).map(move |c| if *r == 0 { 1 + c % 2 } else { 2 - c % 2 }))
            .collect();
        assert_eq!(lens, want, "{k} columns");
    }
}

#[test]
fn schema_diff_catches_missing_and_mismatched() {
    let mut ta = tempfile::NamedTempFile::new().unwrap();
    let mut tb = tempfile::NamedTempFile::new().unwrap();
    writeln!(ta, "id,name,age\n1,alice,30").unwrap();
    writeln!(tb, "id,name,salary\n1,alice,100.5").unwrap();
    ta.flush().unwrap();
    tb.flush().unwrap();
    let la = reader::open(ta.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let lb = reader::open(tb.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let parent = Sheet::from_source(0, la);
    let d = Sheet::schema_diff_from(&parent, 1, &lb).unwrap();
    let df = d.plan.clone().collect().unwrap();
    // 4 columns: id, name, age, salary
    assert_eq!(df.height(), 4);
    let statuses = df.column("status").unwrap();
    let v: Vec<String> = (0..statuses.len())
        .map(|i| match statuses.get(i).unwrap() {
            AnyValue::String(s) => s.to_string(),
            AnyValue::StringOwned(s) => s.as_str().to_string(),
            _ => String::new(),
        })
        .collect();
    assert!(v.contains(&"only_a".to_string())); // age
    assert!(v.contains(&"only_b".to_string())); // salary
    assert!(v.contains(&"same".to_string())); // id, name
}

#[test]
fn row_diff_flags_only_a_only_b_changed() {
    let mut ta = tempfile::NamedTempFile::new().unwrap();
    let mut tb = tempfile::NamedTempFile::new().unwrap();
    // A: 1=alice,30 ; 2=bob,25 ; 3=carol,40
    // B: 1=alice,30 ; 2=bob,99 ; 4=dave,10
    writeln!(ta, "id,name,age\n1,alice,30\n2,bob,25\n3,carol,40").unwrap();
    writeln!(tb, "id,name,age\n1,alice,30\n2,bob,99\n4,dave,10").unwrap();
    ta.flush().unwrap();
    tb.flush().unwrap();
    let la = reader::open(ta.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let lb = reader::open(tb.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let parent = Sheet::from_source(0, la);
    let d =
        Sheet::row_diff_from(&parent, 1, &Sheet::from_source(2, lb), &["id".to_string()]).unwrap();
    let df = d.plan.clone().collect().unwrap();
    // Expect 3 rows (1 unchanged suppressed): id=2 changed, id=3 only_a, id=4 only_b
    assert_eq!(df.height(), 3);
}

#[test]
fn tail_refresh_picks_up_appended_rows() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, r#"{{"a":1}}"#).unwrap();
    writeln!(tmp, r#"{{"a":2}}"#).unwrap();
    tmp.flush().unwrap();
    // Re-open to force the JSONL kind
    let loaded = reader::open(tmp.path().as_os_str(), Some(SourceKind::Jsonl)).unwrap();
    let mut s = Sheet::tail_from(42, loaded, false).unwrap();
    let before = s.plan.clone().collect().unwrap();
    assert_eq!(before.height(), 2);
    // append more rows
    use std::io::Write as _;
    let mut handle = std::fs::OpenOptions::new().append(true).open(tmp.path()).unwrap();
    writeln!(handle, r#"{{"a":3}}"#).unwrap();
    writeln!(handle, r#"{{"a":4}}"#).unwrap();
    handle.flush().unwrap();
    drop(handle);
    assert!(s.poll_live().unwrap());
    let after = s.plan.clone().collect().unwrap();
    assert_eq!(after.height(), 4);
    assert!(!s.poll_live().unwrap(), "unchanged file → no reload");
    // an unparsable partial line waits; truncation starts over
    let mut handle = std::fs::OpenOptions::new().append(true).open(tmp.path()).unwrap();
    write!(handle, r#"{{"a":5"#).unwrap();
    drop(handle);
    s.poll_live().unwrap();
    assert_eq!(s.plan.clone().collect().unwrap().height(), 4);
    std::fs::write(tmp.path(), "{\"a\":9}\n").unwrap();
    assert!(s.poll_live().unwrap());
    assert_eq!(s.plan.clone().collect().unwrap().height(), 1);
}

#[test]
fn window_plan_filter_non_string_column() {
    let (mut s, _tmp) = make_sheet();
    s.view.filter = Some(FilterState { column: "n".into(), regex: "^3$".into() });
    assert_eq!(s.window_plan().collect().unwrap().height(), 1);
}

#[test]
fn derived_sheets_follow_view() {
    let (mut s, _tmp) = make_sheet(); // alice,3 bob,1 carol,2
    s.view.sort.push(SortKey { column: "n".into(), order: SortOrder::Asc });
    Arc::make_mut(&mut s.view.selected).insert(1); // row id 1 = bob (base order), first in the sorted view
    let dup = Sheet::dup_selected_from(&s, 1).unwrap();
    let df = dup.plan.collect().unwrap();
    let name = df.column("name").unwrap().get(0).unwrap();
    assert_eq!(name.get_str(), Some("bob"));

    s.view.filter = Some(FilterState { column: "name".into(), regex: "^a".into() });
    let freq = Sheet::freq_from(&s, 2, "name").plan.collect().unwrap();
    assert_eq!(freq.height(), 1); // only alice survives the filter
    // freq of a freq's `count` column: stat columns step aside
    let ff = Sheet::freq_from(&Sheet::freq_from(&s, 3, "name"), 4, "count");
    let names = ff.plan.collect().unwrap().get_column_names_owned();
    assert_eq!(names, ["count", "freq_count", "freq_percent", "freq_histogram"]);
}

/// The regex filter ignores case, as `|` selects (VisiData's `regex_flags`
/// default `I`), so `|` then `"` keeps the rows `:filter` keeps.
#[test]
fn regex_filter_ignores_case() {
    let (mut s, _tmp) = make_sheet();
    s.view.filter = Some(FilterState { column: "name".into(), regex: "^ALICE$".into() });
    let df = s.view_plan().collect().unwrap();
    assert_eq!(df.height(), 1);
    assert_eq!(df.column("name").unwrap().get(0).unwrap().get_str(), Some("alice"));
}

#[test]
fn count_plan_counts_filtered_rows() {
    let (mut s, _tmp) = make_sheet();
    let count = |s: &Sheet| {
        let df = s.count_plan().collect().unwrap();
        df.columns()[0].get(0).unwrap().try_extract::<u64>().unwrap()
    };
    assert_eq!(count(&s), 3);
    let before = s.count_key();
    s.view.filter = Some(FilterState { column: "name".into(), regex: "^(alice|bob)$".into() });
    assert_ne!(s.count_key(), before);
    assert_eq!(count(&s), 2);
}

#[test]
fn search_hits_scan_full_view_in_view_order() {
    let (mut s, _tmp) = make_sheet(); // alice,3 bob,1 carol,2
    s.view.window_rows = 1; // search must not be limited to the window
    s.view.sort.push(SortKey { column: "n".into(), order: SortOrder::Asc });
    // sorted: bob,1 carol,2 alice,3 ; "AR" hits carol (name) only, "3" hits alice (n)
    assert_eq!(s.search_hits("AR", None).unwrap(), vec![(1, 0)]);
    assert_eq!(s.search_hits("3", None).unwrap(), vec![(2, 1)]);
    assert!(s.search_hits("zzz", None).unwrap().is_empty());
    // one column, regex (VisiData `/`)
    assert!(s.search_hits("3", Some(&["name".into()])).unwrap().is_empty());
    assert_eq!(s.search_hits("^(b|c)", Some(&["name".into()])).unwrap(), vec![(0, 0), (1, 0)]);
}

#[test]
fn expr_hits_and_rids_where_take_boolean_sql() {
    let (mut s, _tmp) = make_sheet(); // alice,3 bob,1 carol,2
    s.view.sort.push(SortKey { column: "n".into(), order: SortOrder::Asc });
    s.view.hidden.insert("n".into()); // predicates may name hidden columns
    // view: bob,1 carol,2 alice,3
    assert_eq!(s.expr_hits("n >= 2").unwrap(), vec![1, 2]);
    // rids are base positions: alice 0, carol 2
    let mut rids = s.rids_where("n >= 2").unwrap();
    rids.sort();
    assert_eq!(rids, vec![0, 2]);
    assert_eq!(s.rids_where("name = 'bob'").unwrap(), vec![1]);
    let e = s.rids_where("n + 1").unwrap_err();
    assert!(e.contains("not a boolean"), "{e}");
    assert!(s.rids_where("nope > 1").unwrap_err().starts_with("expr:"));
}

#[test]
fn lenient_date_cast_reads_common_layouts() {
    let (mut s, _tmp) =
        sheet_of("d\n7/3/2018 1:47p\n2024-01-02\n03.04.2020\n\"Jan 5, 2021\"\n7/3/18\nnope\n");
    s.view.type_casts.push(("d".into(), DataType::Date.into()));
    let df = s.view_plan().collect().unwrap();
    let got: Vec<Option<String>> = df
        .column("d")
        .unwrap()
        .cast(&DataType::String)
        .unwrap()
        .str()
        .unwrap()
        .iter()
        .map(|v| v.map(String::from))
        .collect();
    let want = ["2018-07-03", "2024-01-02", "2020-04-03", "2021-01-05", "2018-07-03"];
    let want: Vec<Option<String>> =
        want.iter().map(|d| Some(d.to_string())).chain([None]).collect();
    assert_eq!(got, want);
}

#[test]
fn view_plan_is_unsliced() {
    let (mut s, _tmp) = make_sheet();
    s.view.window_rows = 1;
    assert_eq!(s.window_plan().collect().unwrap().height(), 1);
    assert_eq!(s.view_plan().collect().unwrap().height(), 3);
}

#[test]
fn sheets_stack_push_pop() {
    let (parent, _tmp) = make_sheet();
    let mut sheets = Sheets::new(parent);
    assert_eq!(sheets.len(), 1);
    assert!(!sheets.pop()); // can't pop last
    let id = sheets.alloc_id();
    let child = Sheet::freq_from(sheets.active(), id, "n");
    sheets.push(child);
    assert_eq!(sheets.len(), 2);
    assert!(sheets.pop());
    assert_eq!(sheets.len(), 1);
}

/// S-42 C: `p<n>` interpolates between ranks, in the column's type; `q4`
/// adds p25 p50 p75.
#[test]
fn percentile_aggregators_as_visidata() {
    let (mut s, _tmp) = sheet_of("k,i,f\nx,1,1.0\nx,2,2.0\nx,3,3.0\nx,4,4.0\n");
    s.add_aggregators("i", "q4").unwrap();
    s.add_aggregators("f", "p5 p33").unwrap();
    assert!(s.add_aggregators("k", "p50").unwrap_err().contains("isn't numeric"));
    assert!(s.add_aggregators("i", "p12").unwrap_err().contains("no aggregator"));
    let df = Sheet::freq_from(&s, 1, "k").plan.collect().unwrap();
    let get = |c: &str| df.column(c).unwrap().get(0).unwrap().to_string();
    // ranks 0..3: p25 = 1.75 → 1 in an int column, p50 2.5 → 2, p75 3.25 → 3
    assert_eq!([get("i_p25"), get("i_p50"), get("i_p75")], ["1", "2", "3"]);
    assert_eq!(get("f_p33"), "1.99");
    // rank 0.15: 1 + 0.15 × (2 - 1)
    assert_eq!(get("f_p5"), "1.15");
}

#[test]
fn freq_adds_aggregator_columns_in_view_order() {
    let (mut s, _tmp) = sheet_of("k,a,b\nx,1,\nx,3,a\ny,,b\n");
    s.add_aggregators("b", "count distinct").unwrap();
    s.add_aggregators("a", "sum mean avg min max median mode stdev sum").unwrap();
    assert!(s.add_aggregators("b", "sum").unwrap_err().contains("isn't numeric"));
    assert!(s.add_aggregators("a", "nope").unwrap_err().contains("no aggregator"));
    let freq = Sheet::freq_from(&s, 1, "k");
    let df = freq.plan.clone().collect().unwrap();
    let names: Vec<String> = df.get_column_names_owned().iter().map(|n| n.to_string()).collect();
    assert_eq!(
        names[2..12],
        [
            "a_sum",
            "a_mean",
            "a_avg",
            "a_min",
            "a_max",
            "a_median",
            "a_mode",
            "a_stdev",
            "b_count",
            "b_distinct"
        ]
    );
    assert!(freq.view.hidden.contains("percent") && freq.view.hidden.contains("histogram"));
    let row = |i: usize| -> Vec<String> {
        df.columns()[2..12].iter().map(|c| any_text(&c.get(i).unwrap())).collect()
    };
    // x: a = 1, 3; b = null, "a". y: a all null (sum 0, the rest null).
    assert_eq!(row(0), ["4", "2.0", "2.0", "1", "3", "2.0", "1", "1.4142135623730951", "1", "1"]);
    assert_eq!(row(1)[..2], ["0", "null"]);
    assert_eq!(s.memo_aggregate("a", "sum count").unwrap(), "a_sum=4  a_count=2");
    Arc::make_mut(&mut s.view.selected).insert(1);
    assert_eq!(s.memo_aggregate("a", "sum").unwrap(), "a_sum=3");
    s.rename_col("a", "z").unwrap(); // aggregators follow the rename
    assert!(s.view.aggregators.iter().all(|(c, _)| c != "a"));
}

#[test]
fn copied_rows_keep_base_values_under_a_view_cast() {
    let (mut s, _t) = sheet_of("name,price\na,2.75\nb,1.5\n");
    s.set_type_cast("price".into(), DataType::Int64).unwrap();
    s.view.sort.push(SortKey { column: "price".into(), order: SortOrder::Asc });
    let row = s.copy_rows(Some(0), true).unwrap(); // sorted: b first
    let get = |df: &DataFrame, c: &str| df.column(c).unwrap().get(0).unwrap().into_static();
    assert_eq!(get(&row, "name"), AnyValue::String("b").into_static());
    assert_eq!(get(&row, "price"), AnyValue::Float64(1.5));
    let shown = s.copy_rows(Some(0), false).unwrap();
    assert_eq!(get(&shown, "price"), AnyValue::Int64(1));
    let names: Vec<&str> = row.get_column_names().iter().map(|n| n.as_str()).collect();
    assert_eq!(names, ["name", "price"]);
    // derived sheets number their rows the same way
    let mut d = Sheet::child(&s, 1, "d".into(), s.data_plan(), Origin::Copy { parent: 0 });
    d.set_type_cast("price".into(), DataType::Int64).unwrap();
    d.view.selected = Arc::new([0u64].into());
    let row = d.copy_rows(None, true).unwrap();
    assert_eq!(get(&row, "price"), AnyValue::Float64(2.75));
}

#[test]
fn pasted_text_rows_go_in_as_edits_take_text() {
    let text = |cols: &[(&str, &str)]| {
        let cols: Vec<Column> = cols.iter().map(|(n, v)| Column::new((*n).into(), [*v])).collect();
        DataFrame::new_infer_height(cols).unwrap()
    };
    let rows = |s: &Sheet| s.view_plan().collect().unwrap();
    // a bool column takes the words `e` takes
    let (mut s, _t) = sheet_of("flag,n\ntrue,1\n");
    s.add_rows(None, true, Some(&text(&[("flag", "FALSE"), ("n", "2")])), 0).unwrap();
    let df = rows(&s);
    assert_eq!(df.column("flag").unwrap().get(0).unwrap(), AnyValue::Boolean(false));
    // a column an earlier paste added takes values on the next paste
    s.add_rows(None, true, Some(&text(&[("n", "3"), ("extra", "x")])), 0).unwrap();
    s.add_rows(None, true, Some(&text(&[("n", "4"), ("extra", "y")])), 0).unwrap();
    let extra = column_texts(rows(&s).column("extra").unwrap()).unwrap();
    assert_eq!(extra, [None, Some("x".into()), Some("y".into()), None]); // no anchor: top
    // a `:type json` column refuses text that isn't its JSON, and still shows
    let (mut s, _t) = sheet_of("id,payload\n1,\"{\"\"a\"\":1}\"\n");
    s.json_decode("payload").unwrap();
    let bad = text(&[("id", "2"), ("payload", "n/a")]);
    assert!(s.add_rows(None, true, Some(&bad), 0).is_err());
    assert_eq!(rows(&s).height(), 1);
}

#[test]
fn a_count_started_before_an_edit_does_not_land() {
    let (mut s, _t) = sheet_of("id\n0\n1\n2\n");
    let old = s.start_count().unwrap();
    s.delete_rows(vec![0]).unwrap();
    let new = s.start_count().unwrap();
    assert!(!s.land_count(&old, Some(3)), "the pre-delete count is stale");
    assert!(s.land_count(&new, Some(2)));
    assert_eq!(s.row_count(), Some(2));
}

#[test]
fn replace_edits_only_its_rows_and_keeps_nulls() {
    let (mut s, _tmp) = sheet_of("name,n\naa a,1\n,2\nbaa,3\n");
    let names = |s: &Sheet| -> Vec<Option<String>> {
        let df = s.view_plan().collect().unwrap();
        df.column("name").unwrap().str().unwrap().iter().map(|v| v.map(String::from)).collect()
    };
    s.replace("name", "a", "x", false, Some(Arc::from([0u64, 1])), true).unwrap();
    assert_eq!(names(&s), [Some("xa a".into()), None, Some("baa".into())]);
    s.replace("name", "(a+)", "<$1>", true, None, true).unwrap();
    assert_eq!(names(&s), [Some("x<a> <a>".into()), None, Some("b<aa>".into())]);
    assert!(s.replace("n", "1", "2", true, None, true).unwrap_err().contains("text"));
    assert!(s.replace("name", "(", "", true, None, true).unwrap_err().contains("bad regex"));
    assert!(s.time_travel(true));
    assert_eq!(names(&s), [Some("xa a".into()), None, Some("baa".into())]);
}

/// S-35: new columns go right after the cursor column; `order` names only
/// what's out of plan order.
#[test]
fn new_columns_go_after_the_cursor() {
    let (mut s, _f) = sheet_of("k,a,b,c\n1,2,3,4\n");
    let names = |s: &Sheet| -> Vec<String> {
        s.window_plan().collect_schema().unwrap().iter_names().map(|n| n.to_string()).collect()
    };
    s.derive("x", "a + 1").unwrap();
    s.place_col("x", Some("c")).unwrap(); // last already
    assert!(s.view.order.is_empty());
    s.place_col("x", Some("a")).unwrap();
    assert_eq!(s.view.order, ["k", "a", "x"]);
    assert_eq!(names(&s), ["k", "a", "x", "b", "c"]);
    s.view.keys = vec!["k".into()];
    s.derive("y", "b + 1").unwrap();
    s.place_col("y", Some("k")).unwrap(); // on a key: first non-key
    assert_eq!(names(&s), ["k", "y", "a", "x", "b", "c"]);
    s.derive("p", "1").unwrap();
    s.derive("q", "2").unwrap();
    s.place_cols(&["p".into(), "q".into()], Some("b")).unwrap();
    assert_eq!(names(&s), ["k", "y", "a", "x", "b", "p", "q", "c"]);
}

#[test]
fn placing_among_hundreds_of_columns_names_only_the_moved_prefix() {
    let n = 400;
    let head: Vec<String> = (0..n).map(|i| format!("c{i}")).collect();
    let (mut s, _f) = sheet_of(&format!("{}\n{}\n", head.join(","), vec!["1"; n].join(",")));
    s.derive("x", "c0 + 1").unwrap();
    s.place_col("x", Some("c399")).unwrap(); // last already
    assert!(s.view.order.is_empty());
    s.place_col("x", Some("c199")).unwrap();
    let mut want = head[..200].to_vec();
    want.push("x".into());
    assert_eq!(s.view.order, want);
}

#[test]
fn unnamed_columns_take_the_next_free_letter() {
    let (mut s, _f) = sheet_of("A,C\n1,2\n");
    assert_eq!(s.next_colname(), "B"); // A is taken
    s.derive("B", "1").unwrap();
    assert_eq!(s.next_colname(), "D"); // C is taken
    s.view.colname_ctr = 25;
    assert_eq!(s.next_colname(), "Z");
    assert_eq!(s.next_colname(), "AA");
}

/// S-35 B: `W` with aggregators names columns as VisiData does and gives
/// empty pairs 0 for count/sum.
#[test]
fn pivot_with_aggregators_names_and_fills() {
    let (s, _f) = sheet_of("k,v,a,b\nx,p,1,2\nx,q,3,4\ny,p,5,6\n");
    let names = |aggs: &[(&str, &str)]| -> (Vec<String>, DataFrame) {
        let aggs: Vec<(String, Agg)> =
            aggs.iter().map(|(c, a)| (c.to_string(), Agg::parse(a).unwrap())).collect();
        let w = Sheet::pivot_current_from(&s, 1, &["k".into()], "v", &aggs).unwrap();
        let df = w.plan.clone().collect().unwrap();
        (df.get_column_names().iter().map(|n| n.to_string()).collect(), df)
    };
    assert_eq!(names(&[("a", "sum")]).0, ["k", "p", "q"]);
    let (n, df) = names(&[("a", "sum"), ("a", "max")]);
    assert_eq!(n, ["k", "sum_p", "max_p", "sum_q", "max_q"]);
    // y has no q: its sum is 0, its max empty
    assert_eq!(df.column("sum_q").unwrap().get(1).unwrap(), AnyValue::Int64(0));
    assert!(df.column("max_q").unwrap().get(1).unwrap().is_null());
    assert_eq!(
        names(&[("a", "sum"), ("b", "sum")]).0,
        ["k", "a_sum_p", "b_sum_p", "a_sum_q", "b_sum_q"]
    );
}

/// S-35 C1: VisiData's bin choice: ranges of `(max-min)/n`, or plain values
/// when the column is narrow; labels `lo - hi` to 2 places.
#[test]
fn numeric_bins_pick_ranges_or_values() {
    let (s, _f) = sheet_of("x,i,t\n0.5,1,a\n10.5,2,b\n4,3,c\n,9,d\n");
    let Some(Binning::Ranges { min, width, n }) = Sheet::numeric_bins(&s, "x", 2).unwrap() else {
        panic!("x bins ranges");
    };
    assert_eq!((min, width, n), (0.5, 5.0, 2));
    assert_eq!(Binning::labels(min, width, n), ["0.50 - 5.50", "5.50 - 10.50"]);
    // 1..=9 in more bins than values: one row per value
    assert!(matches!(
        Sheet::numeric_bins(&s, "i", 20).unwrap(),
        Some(Binning::Values { hist_bins: 20 })
    ));
    assert!(Sheet::numeric_bins(&s, "t", 2).unwrap().is_none());
    // outside the bins (a refresh after edits): the first or last bin
    let i = df!("x" => [-5.0, 9.0]).unwrap().lazy();
    let i = i.select([Binning::index(0.0, 1.0, 3, "x")]).collect().unwrap();
    let i: Vec<Option<i64>> = i.columns()[0].i64().unwrap().iter().collect();
    assert_eq!(i, [Some(0), Some(2)]);
    // a value on an edge is in the bin above it, in both engines of Polars
    for engine in [Engine::InMemory, Engine::Streaming] {
        let e = df!("x" => [Some(22.22), Some(33.33), None, Some(44.44)]).unwrap().lazy();
        let e = e.select([Binning::index(22.22, (44.44 - 22.22) / 2.0, 2, "x")]);
        let e = e.collect_with_engine(engine).unwrap().unwrap_single();
        let e: Vec<Option<i64>> = e.columns()[0].i64().unwrap().iter().collect();
        assert_eq!(e, [Some(0), Some(1), None, Some(1)]);
    }
    let f = Sheet::freq_binned(&s, 1, &["x".into()], Some(Binning::Ranges { min, width, n }));
    let df = f.plan.clone().collect().unwrap();
    let counts: Vec<_> = df
        .column("count")
        .unwrap()
        .as_materialized_series()
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(counts, ["2", "1", "1"]); // two ranges, then the null row
}

/// `adopt` replays every edit when the new rows take them all, and drops
/// only the one whose column is gone otherwise.
#[test]
fn adopt_drops_only_the_edit_the_new_rows_cant_take() {
    let names = |s: &Sheet| -> Vec<String> {
        let df = s.plan.clone().collect().unwrap();
        let names = df.get_column_names().into_iter().filter(|n| n.as_str() != ROW_ID);
        names.map(|n| n.to_string()).collect()
    };
    let (mut s, _t) = sheet_of("id,x\n1,2\n");
    s.derive("y", "x * 2").unwrap();
    s.derive("z", "id + 1").unwrap();
    s.view.hidden.insert("x".into());
    let (fresh, _t2) = sheet_of("id,x\n5,6\n");
    s.adopt(fresh);
    assert_eq!(s.state.steps.len(), 2);
    assert_eq!(names(&s), ["id", "x", "y", "z"]);
    assert!(s.view.hidden.contains("x"));
    let (fresh, _t3) = sheet_of("id\n5\n");
    s.adopt(fresh);
    assert_eq!(s.state.steps.len(), 1);
    assert_eq!(names(&s), ["id", "z"]);
    assert!(s.view.hidden.is_empty());
}

/// VisiData's pivot cells are computed: every write path refuses them, and
/// the key column still takes edits.
#[test]
fn pivot_aggregate_columns_refuse_every_write() {
    let (parent, _t) = sheet_of("region,product,qty\nwest,a,1\neast,b,2\n");
    let mut piv =
        Sheet::pivot_from(&parent, 1, &["region".into()], "product", "qty", "sum").unwrap();
    Arc::make_mut(&mut piv.view.selected).extend([0u64, 1]);
    let refused = |r: Result<(), String>| {
        assert_eq!(r.unwrap_err(), "cannot edit readonly column a");
    };
    refused(piv.edit_cell("a", 0, "9"));
    refused(piv.set_col("a", "9").map(drop));
    refused(piv.set_expr("a", "9").map(drop));
    let vals = Column::new("v".into(), ["7", "8"]);
    refused(piv.paste_cells("a", &vals).map(drop));
    piv.edit_cell("region", 0, "north").unwrap();
    // a column added to the pivot is the user's: it takes edits
    piv.add_empty_col("note").unwrap();
    piv.edit_cell("note", 0, "x").unwrap();
    refused(piv.edit_cell("a", 0, "9"));
    let df = piv.plan.clone().collect().unwrap();
    let a: Vec<Option<i64>> = df.column("a").unwrap().i64().unwrap().iter().collect();
    assert_eq!(a.iter().flatten().sum::<i64>(), 1); // unchanged
}

/// `{` `}` with the cursor past the last row (a stale window): the target is
/// the selected row itself, not one counted from the stale cursor.
#[test]
fn rids_to_selected_gives_the_hit_row() {
    let (mut s, _t) = make_sheet();
    Arc::make_mut(&mut s.view.selected).insert(0);
    assert_eq!(s.rids_to_selected(10, false).unwrap(), Some((0, vec![0, 1, 2])));
    assert_eq!(s.rids_to_selected(2, false).unwrap(), Some((0, vec![0, 1, 2])));
    assert_eq!(s.rids_to_selected(0, true).unwrap(), None);
    Arc::make_mut(&mut s.view.selected).insert(2);
    assert_eq!(s.rids_to_selected(0, true).unwrap(), Some((2, vec![0, 1, 2])));
}

/// `gF` on a key named like a stat column names its stats `freq_*`, as `F`
/// does, instead of failing on a duplicate `count`.
#[test]
fn freq_keys_dodges_stat_names() {
    let (p, _t) = sheet_of("count,g\n1,x\n1,x\n2,y\n");
    let f = Sheet::freq_binned(&p, 1, &["count".into(), "g".into()], None);
    let df = f.plan.clone().collect().unwrap();
    let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    assert_eq!(names, ["count", "g", "freq_count", "freq_percent", "freq_histogram"]);
    let n: Vec<_> = df.column("freq_count").unwrap().i64().unwrap().iter().collect();
    assert_eq!(n, [Some(2), Some(1)]);
}

/// `T` on a list column: Polars can't cast it to text, so its cells go one
/// by one, and the transpose still opens.
#[test]
fn transpose_takes_list_columns() {
    let t = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    std::fs::write(t.path(), "{\"k\":\"a\",\"l\":[1,2]}\n{\"k\":\"b\",\"l\":null}\n").unwrap();
    let mut p = Sheet::from_source(0, reader::open(t.path().as_os_str(), None).unwrap());
    p.view.keys = vec!["k".into()];
    let df = Sheet::transpose_from(&p, 1).unwrap().plan.collect().unwrap();
    let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    assert_eq!(names, ["k", "a", "b"]);
    let a = df.column("a").unwrap().str().unwrap().get(0).unwrap().to_string();
    assert!(a.contains('1') && a.contains('2'), "{a}");
    assert_eq!(df.column("b").unwrap().str().unwrap().get(0), None);
}

#[test]
fn transpose_refuses_past_max_cells() {
    let (mut s, _t) = make_sheet();
    let n = lit((MAX_CELLS / 2 + 1) as i64);
    let ints = |c: &str| int_range(lit(0i64), n.clone(), 1, DataType::Int64).alias(c);
    s.plan = DataFrame::empty().lazy().select([ints("a"), ints("b")]);
    let e = Sheet::transpose_from(&s, 1).err().unwrap();
    assert_eq!(e, "transpose: 10,000,002 cells is over the 10,000,000 limit");
}

/// Renaming onto a hidden column's name moves that one aside (VisiData's
/// `monthly-revenue`: `Date_re.0` becomes `Date` over the hidden `Date`).
#[test]
fn rename_onto_hidden_column_moves_it_aside() {
    let (mut s, _t) = sheet_of("Date,Paid\n7/3/2018 1:47p,$5\n");
    let name = s.capture("Date", r"(?i)(\d+/\d+)").unwrap();
    s.expand(&name, 1).unwrap();
    s.view.hidden.extend(["Date_re".into(), "Date".into()]);
    s.rename_col("Date_re.0", "Date").unwrap();
    let names: Vec<String> = s.all_columns().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Date_1", "Paid", "Date_re", "Date"]);
    let df = s.view_plan().collect().unwrap();
    assert_eq!(df.column("Date").unwrap().get(0).unwrap(), AnyValue::String("7/3"));
    assert!(s.view.hidden.contains("Date_1"), "{:?}", s.view.hidden);
    // a visible column still refuses
    assert_eq!(s.rename_col("Date", "Paid").unwrap_err(), "column already exists: Paid");
}

/// VisiData's `vlen` of a dict counts its keys: a JSON Lines key one row
/// lacks is a null field of the shared struct, not a key.
#[test]
fn len_cast_counts_a_dicts_own_keys() {
    let df = df!("a" => [Some(1i64), Some(1), None], "b" => [None, Some(2i64), None])
        .unwrap()
        .lazy()
        .select([as_struct(vec![col("a"), col("b")]).alias("g")])
        .with_column(
            when(col("g").struct_().field_by_name("a").is_null())
                .then(lit(NULL))
                .otherwise(col("g"))
                .alias("g"),
        )
        .collect()
        .unwrap();
    let dt = df.column("g").unwrap().dtype().clone();
    let got = (df.lazy()).select([cast_expr("g", &LEN_CAST, Some(&dt), None)]).collect().unwrap();
    let got: Vec<Option<u32>> =
        got.column("g").unwrap().cast(&DataType::UInt32).unwrap().u32().unwrap().iter().collect();
    assert_eq!(got, [Some(1), Some(2), None]);
}

/// Windows and the load into memory read a CSV on the streaming engine,
/// other paths on the in-memory one: every CSV and TSV fixture must read the
/// same on both, row ids included.
#[test]
fn streaming_reads_every_csv_fixture_as_in_memory() {
    fn csvs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            match p.extension().and_then(|x| x.to_str()) {
                _ if p.is_dir() => csvs(&p, out),
                Some("csv" | "tsv") => out.push(p),
                _ => {}
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for d in ["tests", "docs/fixtures"] {
        csvs(&root.join(d), &mut files);
    }
    assert!(files.len() > 100, "fixtures moved: {} found", files.len());
    for f in files {
        let Ok(loaded) = reader::open(f.as_os_str(), None) else {
            continue; // a fixture of a bad file: no plan to compare
        };
        let plan = with_rids(loaded.lazy.clone());
        match (plan.clone().collect(), collect_streaming(plan)) {
            (Ok(a), Ok(b)) => assert!(a.equals_missing(&b), "{} reads differently", f.display()),
            (Err(_), Err(_)) => {}
            (a, b) => panic!("{}: in memory {:?}, streaming {:?}", f.display(), a.err(), b.err()),
        }
    }
}

/// Option `json_ensure_ascii` (S-69): `\u` escapes, a pair past U+FFFF.
#[test]
fn json_ensure_ascii_escapes_non_ascii_text() {
    let mut df = df!("name" => ["é😀", "a"]).unwrap();
    let mut out = Vec::new();
    super::save::write_df(&mut df, &mut out, Format::Jsonl, &Default::default()).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, "{\"name\":\"\\u00e9\\ud83d\\ude00\"}\n{\"name\":\"a\"}\n");
}

/// Footer stats past u64 show in exponent form, not capped at 2^64.
#[test]
fn stat_num_past_u64() {
    assert_eq!(super::stat_num(-1234.5), "-1,234.5");
    assert_eq!(super::stat_num(-1e30), "-1e30");
    assert_eq!(super::stat_num(f64::INFINITY), "inf");
}

/// S-76: Acklam's inverse normal against known quantiles, both tails.
#[test]
fn normal_quantile_matches_known_values() {
    for (p, z) in [
        (0.5, 0.0),
        (0.975, 1.959963984540054),
        (0.01, -2.326347874040841),
        (0.9999, 3.719016485455709),
    ] {
        assert!((crate::sheet::normal_quantile(p) - z).abs() < 1e-8, "{p}");
    }
}

#[test]
fn deleted_rows_leave_aggregate_columns() {
    let sums = |s: &Sheet| -> Vec<Option<i64>> {
        let df = s.view_plan().collect().unwrap();
        df.column("v_sum").unwrap().cast(&DataType::Int64).unwrap().i64().unwrap().iter().collect()
    };
    // the aggregate before the delete, and after it
    for agg_first in [true, false] {
        let (mut s, _t) = sheet_of("v\n1\n100\n2\n");
        if agg_first {
            s.addcol_aggregate("v", &["sum".into()], &AggParams::default()).unwrap();
        }
        s.delete_rows(vec![1]).unwrap();
        if !agg_first {
            s.addcol_aggregate("v", &["sum".into()], &AggParams::default()).unwrap();
        }
        assert_eq!(sums(&s), [Some(3), Some(3)], "agg_first={agg_first}");
        assert!(s.time_travel(true));
        if agg_first {
            assert_eq!(sums(&s), [Some(103); 3], "undo brings the row back");
        }
    }
}

/// B23: a sorted view's windows, read by cached row id, match the sorted
/// plan's slices: ties, deleted rows, hidden and key columns included.
#[test]
fn sorted_windows_from_the_cached_order_match_the_plan() {
    let mut csv = String::from("name,n,x\n");
    for i in 0..50 {
        csv.push_str(&format!("r{i},{},{}\n", i % 7, i * 3));
    }
    let (mut s, _tmp) = sheet_of(&csv);
    s.delete_rows(vec![3, 10, 11]).unwrap();
    s.view.sort.push(SortKey { column: "n".into(), order: SortOrder::Desc });
    s.view.keys.push("x".into());
    s.view.hidden.insert("name".into());
    s.view.window_rows = 9;
    for offset in [0, 9, 20, 40, 46, 60] {
        s.view.window_offset = offset;
        let want = s.window_plan_with_rids().collect().unwrap();
        let got = s.window_job()().unwrap();
        assert!(got.equals_missing(&want), "offset {offset}\n{got}\n{want}");
    }
    let key = s.scan_stamp().key;
    let cached = s.state.view_order.0.lock().unwrap().as_ref().map(|(k, o)| (k.clone(), o.len()));
    assert_eq!(cached, Some((key, 47)), "one order, sorted once");
    s.view.sort.clear();
    s.window_job()().unwrap();
    assert!(s.state.view_order.0.lock().unwrap().is_none(), "unsorted: order freed");
}

/// B24: dives and keyed dedupe read the keys first, then only the picked
/// rows: results keep the sorted view's order and every column.
#[test]
fn key_dives_and_dedupe_keep_view_order() {
    let (mut s, _tmp) = sheet_of("k,j,v\na,1,10\nb,1,20\na,2,30\na,1,40\nb,2,50\n");
    s.view.sort.push(SortKey { column: "v".into(), order: SortOrder::Desc });
    let keys = [("k".to_string(), DiveKey::Value), ("j".to_string(), DiveKey::Value)];
    let wanted = df!("k" => ["a"], "j" => ["1"]).unwrap();
    let v = |d: &Sheet| -> Vec<i64> {
        let w = d.view_plan().collect().unwrap();
        w.column("v").unwrap().i64().unwrap().into_no_null_iter().collect()
    };
    let hit = Sheet::rows_with_keys(&s, 1, &keys, wanted.clone(), "hit".into(), false).unwrap();
    assert_eq!(v(&hit), [40, 10]);
    let rest = Sheet::rows_with_keys(&s, 2, &keys, wanted.clone(), "rest".into(), true).unwrap();
    assert_eq!(v(&rest), [50, 30, 20]);
    // the first view row with a=1 is v=40 (row id 3)
    assert_eq!(Sheet::first_rows_with_keys(&s, &keys, wanted).unwrap(), [3]);
    s.view.keys.push("k".into());
    let d = Sheet::dedupe_from(&s, 3).unwrap();
    assert_eq!(v(&d), [50, 40]);
    assert_eq!(d.view_plan().collect().unwrap().width(), 3);
}

/// A sheet named `name`, as if opened from a file of that name.
fn named_sheet(id: SheetId, name: &str, csv: &str) -> (Sheet, tempfile::NamedTempFile) {
    let (mut s, t) = sheet_of(csv);
    (s.id, s.name) = (id, name.into());
    (s, t)
}

#[test]
fn a_merge_folds_only_the_columns_on_both_sides() {
    let (a, _a) = named_sheet(1, "a.csv", "id,x\n1,10\n");
    let (b, _b) = named_sheet(2, "b.csv", "id,x_right\n1,20\n");
    let j = Sheet::join_from(&a, 3, &b, &["id".into()], JoinHow::Merge).unwrap();
    let want = df!("id" => [1i64], "x" => [10i64], "x_right" => [20i64]).unwrap();
    assert_eq!(j.view_plan().collect().unwrap(), want);
}

/// The right column takes Polars' suffix when the left has its new name.
#[test]
fn a_suffixed_join_column_is_the_right_sheets() {
    let (a, _a) = named_sheet(1, "a.csv", "id,x\n1,10\n");
    let (same, _s) = named_sheet(2, "a.csv", "id,x\n1,20\n");
    let keys = ["id".to_string()];
    let cells = |j: &Sheet, c: &str| j.join_sources().unwrap().unwrap().cells(0, c);

    let j = Sheet::join_from(&a, 3, &same, &keys, JoinHow::Inner).unwrap();
    assert_eq!(cells(&j, "a_x"), [(1, 0, "x".to_string())]);
    assert_eq!(cells(&j, "a_x_right"), [(2, 0, "x".to_string())]);

    let once = Sheet::join_from(&a, 4, &same, &keys, JoinHow::Extend).unwrap();
    let twice = Sheet::join_from(&once, 5, &same, &keys, JoinHow::Extend).unwrap();
    assert_eq!(cells(&twice, "a_x"), [(4, 0, "a_x".to_string())]);
    assert_eq!(cells(&twice, "a_x_right"), [(2, 0, "x".to_string())]);
}
