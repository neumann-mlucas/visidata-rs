//! Cell and row edits, the window and count bookkeeping, undo states.

use super::*;

#[test]
fn edit_value_fits_display_and_base_types() {
    let (mut s, _tmp) = sheet_of("i,f,b,t,d\n1,1.5,true,x,2024-01-31\n");
    s.view.type_casts.push(("d".into(), DataType::Date.into())); // `@` on text
    s.view.type_casts.push(("t".into(), DataType::Float64.into())); // `%` on text
    let ok = |c: &str, v: &str| s.edit_value(c, v).map(|(v, _)| v);
    for (c, v) in [("i", "7"), ("i", "-3"), ("f", "2"), ("f", "1e3"), ("b", "false")] {
        assert_eq!(ok(c, v), Ok(Some(v.into())), "{c}={v}");
    }
    assert_eq!(ok("t", "2.5"), Ok(Some("2.5".into())), "stored as text");
    assert_eq!(ok("d", "2024-02-29"), Ok(Some("2024-02-29".into())));
    assert_eq!(ok("i", ""), Ok(None), "empty = null");
    assert_eq!(ok("i", "1.5"), Err(r#""1.5" doesn't fit i (i64)"#.into()));
    assert_eq!(ok("f", "abc"), Err(r#""abc" doesn't fit f (f64)"#.into()));
    assert_eq!(ok("t", "abc"), Err(r#""abc" doesn't fit t (f64)"#.into()));
    assert_eq!(ok("d", "nope"), Err(r#""nope" doesn't fit d (date)"#.into()));
    assert_eq!(ok("b", "TRUE"), Ok(Some("true".into())));
    assert!(ok("b", "yes").unwrap_err().contains("bool"));
    assert!(ok("zz", "1").unwrap_err().starts_with("no column"));
    s.edit_cell("b", 0, "false").unwrap();
    let df = s.view_plan().collect().unwrap();
    assert_eq!(df.column("b").unwrap().bool().unwrap().get(0), Some(false));
}

#[test]
fn tail_keeps_edits_as_the_file_grows() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, r#"{{"a":1}}"#).unwrap();
    tmp.flush().unwrap();
    let loaded = reader::open(tmp.path().as_os_str(), Some(SourceKind::Jsonl)).unwrap();
    let mut s = Sheet::tail_from(1, loaded, false).unwrap();
    s.edit_cell("a", 0, "9").unwrap();
    writeln!(tmp, r#"{{"a":2}}"#).unwrap();
    tmp.flush().unwrap();
    assert!(s.poll_live().unwrap());
    let a = s.plan.clone().collect().unwrap();
    let a: Vec<_> = a.column("a").unwrap().i64().unwrap().iter().collect();
    assert_eq!(a, [Some(9), Some(2)]);
}

/// Edits are plan steps and sort/filter are view state, so interleaving
/// them in any order gives the same rows (seeded loop, S-18 §4 C).
#[test]
fn edits_and_view_changes_commute() {
    let csv: String = std::iter::once("id,v\n".to_string())
        .chain((0..40).map(|i| format!("{i},{}\n", (i * 7) % 11)))
        .collect();
    let mut seed = 0x2545_f491_u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for _ in 0..20 {
        let edits: Vec<(u64, String)> = (0..5).map(|_| (next(40), next(100).to_string())).collect();
        let order = if next(2) == 1 { SortOrder::Desc } else { SortOrder::Asc };
        let sort = vec![
            SortKey { column: "v".into(), order },
            SortKey { column: "id".into(), order: SortOrder::Asc },
        ];
        let filter = format!("{}", next(10));
        let (mut a, _ta) = sheet_of(&csv);
        let (mut b, _tb) = sheet_of(&csv);
        for (rid, v) in &edits {
            a.edit_cell("v", *rid, v).unwrap();
        }
        a.view.sort = sort.clone();
        a.view.filter = Some(FilterState { column: "v".into(), regex: filter.clone() });
        b.view.sort = sort;
        b.view.filter = Some(FilterState { column: "v".into(), regex: filter });
        for (rid, v) in &edits {
            b.edit_cell("v", *rid, v).unwrap();
        }
        let rows = |s: &Sheet| s.view_plan().collect().unwrap();
        assert!(rows(&a).equals_missing(&rows(&b)), "{edits:?}");
    }
}

#[test]
fn describe_counts_failed_casts_as_errors() {
    let df = df!("n" => [Some("3"), Some("1"), Some("x"), None, Some("3")], "s" => ["a", "b", "a", "b", "c"]).unwrap();
    let mut parent =
        Sheet::from_source(0, LoadedSource::from_df(SourceKind::Csv, "t".into(), None, df));
    parent.set_type_cast("n".into(), DataType::Int32).unwrap();
    let d = Sheet::describe_from(&parent, 1).unwrap();
    let out = d.view_plan().collect().unwrap();
    let get = |c: &str| out.column(c).unwrap().get(0).unwrap().to_string();
    assert_eq!(
        ["errors", "nulls", "distinct", "mode", "sum", "median"].map(get),
        ["1", "1", "3", "\"3\"", "\"7\"", "\"3\""]
    );
    assert_eq!(
        out.get_column_names(),
        [
            "column", "errors", "nulls", "distinct", "mode", "min", "max", "sum", "median", "mean",
            "stdev"
        ]
    );
}

#[test]
fn describe_handles_every_column_kind() {
    let df = df!(
        "b" => [true, false, true],
        "t" => [1i64, 2, 3],
        "l" => [Series::new("".into(), [1i64]), Series::new("".into(), [2i64]), Series::new("".into(), [1i64])],
    )
    .unwrap()
    .lazy()
    .with_columns([
        col("t").cast(DataType::Decimal(10, 2)).alias("dec"),
        (col("t") * lit(1_000_000_000i64)).cast(DataType::Time).alias("time"),
        col("t").cast(DataType::Duration(TimeUnit::Milliseconds)).alias("dur"),
        col("t").cast(DataType::String).cast(DataType::from_categories(Categories::global())).alias("cat"),
    ])
    .collect()
    .unwrap();
    let parent =
        Sheet::from_source(0, LoadedSource::from_df(SourceKind::Csv, "t".into(), None, df));
    let d = Sheet::describe_from(&parent, 1).unwrap();
    let out = d.view_plan().collect().unwrap();
    assert_eq!(out.height(), 7, "{out}");
}

fn ints(s: &Sheet, c: &str) -> Vec<Option<i64>> {
    let df = s.view_plan().collect().unwrap();
    df.column(c).unwrap().i64().unwrap().iter().collect()
}

#[test]
fn set_expr_writes_selected_rows_only_and_checks_types() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,\n3,30\n");
    assert_eq!(s.set_expr("v", "id * 100"), Err("no rows selected".into()));
    Arc::make_mut(&mut s.view.selected).extend([0u64, 2]);
    assert_eq!(s.set_expr("v", "id * 100"), Ok(2));
    assert_eq!(ints(&s, "v"), [Some(100), None, Some(300)]); // row 1 keeps its null
    assert!(s.edits().len() == 1 && s.unsaved_edits() == 1);
    let e = s.set_expr("v", "'x' || id").unwrap_err();
    assert_eq!(e, "expr: str doesn't fit v (i64)");
    assert!(s.set_expr("v", "nope + 1").unwrap_err().starts_with("expr:"));
    assert_eq!(s.edits().len(), 1, "a refused expression adds no step");
    // Datetime of another unit (and Date ↔ Datetime) fits; text into a date doesn't.
    let (mut d, _td) = sheet_of("t\n2024-01-02T03:04:05\n");
    Arc::make_mut(&mut d.view.selected).insert(0);
    d.set_expr("t", "t + INTERVAL '1 day'").unwrap();
    d.set_expr("t", "CAST(t AS DATE)").unwrap();
    assert!(d.set_expr("t", "'x'").unwrap_err().contains("doesn't fit"));
    // a float into an int column would lose its fraction: refused
    let e = s.set_expr("v", "id * 1.5").unwrap_err();
    assert_eq!(e, "expr: f64 doesn't fit v (i64) without loss; CAST the result to i64");
    assert_eq!(s.set_expr("v", "CAST(id * 1.5 AS BIGINT)"), Ok(2));
    // a datetime into a date column would lose its time
    let (mut d, _td) = sheet_of("d\n2024-01-02\n");
    Arc::make_mut(&mut d.view.selected).insert(0);
    assert!(d.set_expr("d", "CAST(d AS TIMESTAMP)").unwrap_err().contains("without loss"));
    assert!(s.time_travel(true) && s.time_travel(true));
    assert_eq!(ints(&s, "v"), [Some(10), None, Some(30)]);
}

#[test]
fn paste_cells_cycles_over_selected_rows_in_view_order() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,20\n3,30\n4,40\n");
    let vals = Column::new("c".into(), ["7", "8"]);
    assert_eq!(s.paste_cells("v", &vals), Err("no rows selected".into()));
    Arc::make_mut(&mut s.view.selected).extend([0u64, 2, 3]);
    s.set_filter_expr(Some("id <> 3")).unwrap(); // hides rid 2: it goes last
    assert_eq!(s.paste_cells("v", &vals), Ok(3));
    s.set_filter_expr(None).unwrap();
    assert_eq!(ints(&s, "v"), [Some(7), Some(20), Some(7), Some(8)]);
    let bad = Column::new("c".into(), [Some("9"), None, Some("x")]);
    assert_eq!(s.paste_cells("v", &bad), Err(r#""x" doesn't fit v (i64)"#.into()));
    assert_eq!(s.edits().len(), 1, "a refused paste adds no step");
}

#[test]
fn set_expr_reading_a_derived_column_goes_after_its_derive() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,20\n");
    s.derive("twice", "v * 2").unwrap();
    Arc::make_mut(&mut s.view.selected).extend([1u64]);
    s.set_expr("id", "twice + 1").unwrap();
    assert!(matches!(s.state.steps.last(), Some(PlanStep::SetExpr { .. })));
    assert_eq!(ints(&s, "id"), [Some(1), Some(41)]);
    // An edit `twice` doesn't read still lands before it.
    s.set_expr("v", "0").unwrap();
    assert!(matches!(s.state.steps[0], PlanStep::SetExpr { .. }));
    assert_eq!(ints(&s, "twice"), [Some(20), Some(0)]);
}

#[test]
fn filter_expr_keeps_matching_rows_with_the_regex_filter() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,20\n3,30\n4,40\n");
    s.set_filter_expr(Some("v >= 20")).unwrap();
    assert_eq!(ints(&s, "id"), [Some(2), Some(3), Some(4)]);
    s.view.filter = Some(FilterState { column: "id".into(), regex: "[34]".into() });
    assert_eq!(ints(&s, "id"), [Some(3), Some(4)]);
    assert_eq!(s.set_filter_expr(Some("v + 1")), Err("expr: not a boolean: v + 1".into()));
    assert_eq!(s.view.filter_expr.as_deref(), Some("v >= 20"), "a bad predicate keeps the old one");
    assert!(s.rename_col("v", "w").unwrap_err().contains(":filter-expr reads v"));
    s.rename_col("id", "key").unwrap();
    s.set_filter_expr(None).unwrap();
    assert_eq!(ints(&s, "key"), [Some(3), Some(4)]);
}

/// S-55: a predicate that only fails on evaluation is refused, and a derive
/// or cast that would break the current one is refused too.
#[test]
fn filter_expr_must_evaluate_and_keep_evaluating() {
    let (mut s, _t) = sheet_of("id,t\n1,x\n2,y\n");
    let e = s.set_filter_expr(Some("t + 'x' > 0")).unwrap_err();
    assert!(e.contains("cannot compare string"), "{e}");
    assert_eq!(s.view.filter_expr, None);
    s.set_filter_expr(Some("upper(t) = 'X'")).unwrap();
    let e = s.derive("t", "id * 0.5").unwrap_err();
    assert!(e.contains(":filter-expr upper(t) = 'X' fails"), "{e}");
    assert!(s.state.steps.is_empty(), "the derive left no step");
    let e = s.cast_column("t", "float").unwrap_err();
    assert!(e.contains("fails"), "{e}");
    assert!(s.view.type_casts.is_empty(), "the cast is undone");
    assert_eq!(ints(&s, "id"), [Some(1)]);
}

#[test]
fn a_stale_window_or_count_never_lands() {
    let (mut s, _t) = sheet_of("id\n1\n2\n");
    let old = s.begin_window();
    let new = s.begin_window();
    let df = s.window_plan_with_rids().collect().unwrap();
    assert!(!s.land_window(old, df.clone()));
    assert!(s.window().is_none() && !s.is_loaded());
    assert!(!s.land_error(old));
    assert!(s.land_window(new, df));
    assert!(s.is_loaded());
    assert_eq!(s.window_rids(), [0, 1]);
    assert_eq!(s.window().unwrap().get_column_names(), ["id"]);

    let key = s.start_count().unwrap();
    assert_eq!(s.start_count(), None, "already counting this key");
    assert!(!s.land_count("stale", Some(9)));
    assert!(s.is_counting() && s.row_count().is_none());
    assert!(s.land_count(&key, Some(2)));
    assert_eq!(s.row_count(), Some(2));
    s.invalidate(Reason::Plan);
    assert!(s.window().is_none() && !s.is_loaded());
}

/// Every way a plan step lands makes the row count stale (S-24 R2).
#[test]
fn every_plan_step_recounts() {
    let (mut s, _t) = sheet_of("id,v\n1,$10\n2,$20\n");
    Arc::make_mut(&mut s.view.selected).insert(0);
    let k = s.start_count().unwrap();
    s.land_count(&k, Some(2));
    type Step = (&'static str, fn(&mut Sheet));
    let steps: [Step; 8] = [
        ("currency", |s| {
            s.apply_step(PlanStep::Currency { column: "v".into(), numeric: false }).unwrap()
        }),
        ("derive", |s| s.derive("w", "id * 2").unwrap()),
        ("rename", |s| s.rename_col("w", "x").unwrap()),
        ("setcol", |s| _ = s.set_col("id", "5").unwrap()),
        ("edit", |s| s.edit_cell("id", 1, "6").unwrap()),
        ("setexpr", |s| _ = s.set_expr("id", "id + 1").unwrap()),
        ("paste", |s| _ = s.paste_cells("id", &Column::new("c".into(), ["7", "8"])).unwrap()),
        ("undo", |s| assert!(s.time_travel(true))),
    ];
    for (what, step) in steps {
        step(&mut s);
        let k = s.start_count().unwrap_or_else(|| panic!("{what} left the count current"));
        s.land_count(&k, Some(2));
    }
}

/// S-18 E: deleted rows leave every view of the rows; row ids don't shift.
#[test]
fn deleted_rows_are_masked_and_ids_stay() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,20\n3,30\n4,40\n");
    Arc::make_mut(&mut s.view.selected).extend([1u64, 3]);
    assert_eq!(s.delete_rows(vec![1]), Ok(1));
    assert_eq!(s.view.selected.iter().collect::<Vec<_>>(), [3]);
    assert_eq!(s.view_rids().unwrap(), [0, 2, 3]);
    let n = s.count_plan().collect().unwrap();
    assert_eq!(n.columns()[0].get(0).unwrap().try_extract::<u64>().unwrap(), 3);
    // an edit after the delete still lands on its row
    s.edit_cell("v", 2, "33").unwrap();
    assert_eq!(ints(&s, "v"), [Some(10), Some(33), Some(40)]);
    assert_eq!(s.delete_rows(vec![]), Err("no rows selected".into()));
    assert!(s.time_travel(true) && s.time_travel(true));
    assert_eq!(ints(&s, "v"), [Some(10), Some(20), Some(30), Some(40)]);
    assert_eq!(s.view.selected.len(), 2, "undo brings the selection back");
}

/// The rid column (S-18 §2.3): source ids are positions, carried through
/// steps, never shown or saved.
#[test]
fn source_rows_carry_their_ids_out_of_sight() {
    let (mut s, _t) = sheet_of("id,v\n1,10\n2,20\n3,30\n");
    s.view.sort = vec![SortKey { column: "v".into(), order: SortOrder::Desc }];
    assert_eq!(rid_values(&s.sorted_plan(true).collect().unwrap()).unwrap(), [2, 1, 0]);
    s.derive("w", "v + 1").unwrap();
    assert_eq!(rid_values(&s.sorted_plan(true).collect().unwrap()).unwrap(), [2, 1, 0]);
    let names = s.view_plan().collect_schema().unwrap();
    assert!(!names.contains(ROW_ID), "{names:?}");
    assert!(!s.data_plan().collect_schema().unwrap().contains(ROW_ID));
    assert!(s.derive(ROW_ID, "1").unwrap_err().contains("reserved"));
    assert!(s.rename_col("w", ROW_ID).unwrap_err().contains("reserved"));
}

fn view_ids(s: &Sheet) -> Vec<i64> {
    ints(s, "id").into_iter().map(|v| v.unwrap_or(-1)).collect()
}

/// S-18 F: added rows go between their neighbours in base order, at any
/// depth, without renumbering; ids never meet source ids.
#[test]
fn added_rows_land_between_neighbours() {
    let (mut s, _t) = sheet_of("id\n1\n2\n3\n");
    let a = s.add_rows(Some(0), true, None, 1).unwrap(); // after row 1
    assert!(a[0] >= ADDED_RID);
    s.set_col("id", "9").unwrap_err(); // nothing selected
    s.edit_cell("id", a[0], "10").unwrap();
    let b = s.add_rows(Some(0), true, None, 1).unwrap(); // between 1 and 10
    s.edit_cell("id", b[0], "11").unwrap();
    let c = s.add_rows(Some(b[0]), false, None, 2).unwrap(); // before 11
    s.edit_cell("id", c[0], "12").unwrap();
    s.edit_cell("id", c[1], "13").unwrap();
    s.add_rows(Some(0), false, None, 1).unwrap(); // at the top
    let d = s.add_rows(Some(2), true, None, 1).unwrap(); // after the last
    s.edit_cell("id", d[0], "14").unwrap();
    assert_eq!(view_ids(&s), [-1, 1, 12, 13, 11, 10, 2, 3, 14]);
    // undo takes the last add away, the rest stay put
    assert!(s.time_travel(true) && s.time_travel(true));
    assert_eq!(view_ids(&s), [-1, 1, 12, 13, 11, 10, 2, 3]);
}

#[test]
fn pasted_rows_match_columns_by_name_and_type() {
    let (mut s, _t) = sheet_of("id,v,note\n1,10,a\n2,20,b\n");
    s.rename_col("note", "memo").unwrap();
    s.derive("w", "v * 2").unwrap();
    let rows = df!("memo" => ["x"], "v" => [5i64], "w" => [0i64], "other" => [1i64]).unwrap();
    s.add_rows(Some(1), true, Some(&rows), 0).unwrap();
    let out = s.view_plan().collect().unwrap();
    assert_eq!(out.height(), 3);
    let last = out.slice(2, 1);
    assert_eq!(last.column("id").unwrap().get(0).unwrap(), AnyValue::Null);
    assert_eq!(last.column("memo").unwrap().get(0).unwrap(), AnyValue::String("x"));
    assert_eq!(last.column("w").unwrap().get(0).unwrap(), AnyValue::Int64(10)); // recomputed
    let bad = df!("v" => ["nope"]).unwrap();
    let e = s.add_rows(None, true, Some(&bad), 0).unwrap_err();
    assert!(e.contains("doesn't fit v"), "{e}"); // as `e` refuses it
    assert_eq!(s.view_plan().collect().unwrap().height(), 3);
}

#[test]
fn rows_added_one_after_another_keep_their_order() {
    // Each `a` lands after the row it made: the gap halves every time.
    let (mut s, _t) = sheet_of("id\n0\n1\n");
    let mut at = 0;
    for i in 2..120 {
        at = s.add_rows(Some(at), true, None, 1).unwrap()[0];
        s.edit_cell("id", at, &i.to_string()).unwrap();
    }
    let want: Vec<i64> = std::iter::once(0).chain(2..120).chain([1]).collect();
    assert_eq!(view_ids(&s), want);
}

#[test]
fn many_edits_stay_collectable() {
    let (mut s, _t) = sheet_of("id\n0\n1\n");
    for i in 0..200 {
        s.edit_cell("id", 0, &i.to_string()).unwrap();
    }
    assert_eq!(view_ids(&s), [199, 1]);
    assert_eq!(s.edits().len(), 1, "one join, not 200");
}

/// S-18 G: a refused paste leaves no added rows and no undo step behind.
#[test]
fn a_refused_region_paste_changes_nothing() {
    let (mut s, _t) = sheet_of("id,v\n1,a\n2,b\n");
    let lines = |t: &str| crate::clipboard::fields(t);
    let cols = ["id".to_string(), "v".into()];
    let e = s.paste_region(&cols, vec![1], &lines("5\tx\nbad\ty\n")).unwrap_err();
    assert!(e.contains("bad"), "{e}");
    assert_eq!(view_ids(&s), [1, 2]);
    assert!(!s.time_travel(true), "no undo step");
    assert_eq!(s.paste_region(&cols, vec![1], &lines("5\tx\n6\n")), Ok(3));
    assert_eq!(view_ids(&s), [1, 5, 6]);
    assert!(s.time_travel(true));
    assert_eq!(view_ids(&s), [1, 2]);
}

/// S-20: what a state looks like, to compare on revisits.
fn fingerprint(s: &Sheet) -> String {
    let mut df = s.view_plan().collect().unwrap();
    let mut out = Vec::new();
    CsvWriter::new(&mut out).finish(&mut df).unwrap();
    format!(
        "{:?}|{:?}|{:?}|{}",
        s.state.steps,
        s.view.hidden,
        s.view.selected,
        String::from_utf8(out).unwrap()
    )
}

#[test]
fn a_change_after_undo_branches_and_earlier_reaches_the_other_branch() {
    let (mut s, _t) = sheet_of("id,v\n1,a\n2,b\n");
    let open = fingerprint(&s);
    s.edit_cell("v", 0, "x").unwrap(); // state 1
    let one = fingerprint(&s);
    assert!(s.time_travel(true));
    s.checkpoint(); // state 2, a sibling of 1
    s.view.hidden.insert("v".into());
    let two = fingerprint(&s);
    let labels: Vec<String> = s.undo_states().into_iter().map(|u| u.label).collect();
    assert_eq!(labels, ["opened", "edit v = x", "hide v"]);
    assert!(s.time_travel(true));
    assert_eq!(fingerprint(&s), open);
    assert!(s.time_travel(false)); // the child last come back from
    assert_eq!(fingerprint(&s), two);
    assert!(s.time_walk(1)); // :earlier: state 1, on the other branch
    assert_eq!(fingerprint(&s), one);
    assert!(s.time_walk(-1)); // :later
    assert_eq!(fingerprint(&s), two);
    assert!(!s.time_walk(-1), "newest");
    assert!(s.time_walk(5)); // clamps to the oldest
    assert_eq!(fingerprint(&s), open);
    assert!(!s.time_walk(1), "oldest");
    assert!(s.goto_state(1));
    assert_eq!(fingerprint(&s), one);
    assert!(s.time_travel(true) && s.time_travel(false));
    assert_eq!(fingerprint(&s), one, "R retraces a jump");
}

#[test]
fn eviction_drops_old_branches_first_and_keeps_the_current_path() {
    let (mut s, _t) = sheet_of("id\n1\n");
    for _ in 0..5 {
        s.checkpoint(); // a branch that will be undone
    }
    for _ in 0..5 {
        assert!(s.time_travel(true));
    }
    for i in 0..120 {
        s.edit_cell("id", 0, &i.to_string()).unwrap();
    }
    let states = s.undo_states();
    assert_eq!(states.len(), 100);
    assert_eq!(s.state.undo.depth(), 99, "one line: the current path");
    assert!(states.iter().all(|u| u.id > 5), "the undone branch went first");
    for _ in 0..99 {
        assert!(s.time_travel(true));
    }
    assert!(!s.time_travel(true));
    assert_eq!(view_ids(&s), [20]); // the 21st edit's state is the oldest kept
}

/// Seeded random walk: every state, revisited by any route, is as it was.
#[test]
fn every_state_comes_back_exactly() {
    let (mut s, _t) = sheet_of("id,v\n1,a\n2,b\n3,c\n");
    let mut seen: std::collections::HashMap<u64, String> = Default::default();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rand = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    seen.insert(s.state.undo.current(), fingerprint(&s));
    for step in 0..400 {
        match rand(8) {
            0 => drop(s.edit_cell("v", rand(3), &step.to_string())),
            1 => {
                s.checkpoint();
                let c = ["id", "v"][rand(2) as usize].to_string();
                if !s.view.hidden.remove(&c) {
                    s.view.hidden.insert(c);
                }
            }
            2 => drop(s.delete_rows(vec![rand(3)])),
            3 => {
                s.checkpoint();
                std::sync::Arc::make_mut(&mut s.view.selected).insert(rand(3));
            }
            4 => drop(s.time_travel(true)),
            5 => drop(s.time_travel(false)),
            6 => drop(s.time_walk(rand(4) as i64 - 2)),
            _ => {
                let ids: Vec<u64> = s.undo_states().iter().map(|u| u.id).collect();
                s.goto_state(ids[rand(ids.len() as u64) as usize]);
            }
        }
        let fp = fingerprint(&s);
        let id = s.state.undo.current();
        if let Some(was) = seen.get(&id) {
            assert_eq!(*was, fp, "state {id} changed (step {step})");
        }
        seen.insert(id, fp);
    }
}

/// DuckDB folds case: `A` beside a column renamed to `a` clashes for the
/// SQL export, even when a later rename moves `a` on.
#[test]
fn case_clash_sees_names_between_steps() {
    let (mut s, _tmp) = sheet_of("A,first,x\n1,2,3\n");
    assert_eq!(s.case_clash(), None);
    s.rename_col("x", "X").unwrap(); // the same column, its case changed
    assert_eq!(s.case_clash(), None);
    s.rename_col("first", "a").unwrap();
    s.rename_col("a", "b").unwrap();
    assert_eq!(s.case_clash().as_deref(), Some("a"));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(32))]
    /// B25: added rows merge into the base at their places, as a list model
    /// puts them, with a new column on some.
    #[test]
    fn added_rows_merge_into_place(
        ops in proptest::collection::vec((0usize..100, proptest::bool::ANY, 1usize..3, proptest::bool::ANY), 1..8),
    ) {
        let (mut s, _tmp) = sheet_of("v\n0\n1\n2\n3\n4\n5\n");
        let mut model: Vec<u64> = (0..6).collect();
        for (at, after, n, new_col) in ops {
            let i = at % model.len();
            let values = new_col.then(|| df!("v" => vec![9i64; n], "extra" => vec!["x"; n]).unwrap());
            let ids = s.add_rows(Some(model[i]), after, values.as_ref(), n).unwrap();
            let p = if after { i + 1 } else { i };
            model.splice(p..p, ids);
        }
        let df = s.view_plan_rid(true).collect().unwrap();
        proptest::prop_assert_eq!(rid_values(&df).unwrap(), model);
    }
}
