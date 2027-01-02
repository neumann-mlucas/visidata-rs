use super::*;
use crate::sheet::{FilterState, SortKey};
use std::io::Write;

fn sheet() -> (Sheet, tempfile::NamedTempFile) {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(tmp, "name,n,price\nalice,3,$1.50\nbob,1,$2").unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut s = Sheet::from_source(0, loaded);
    s.plan = s.plan.clone().rename(["n"], ["qty"], true);
    s.state.steps.push(PlanStep::Rename { old: "n".into(), new: "qty".into() });
    s.derive("double", "qty * 2").unwrap();
    s.view.filter = Some(FilterState { column: "name".into(), regex: "^a".into() });
    s.view.sort.push(SortKey { column: "qty".into(), order: SortOrder::Desc });
    s.view.hidden.insert("price".into());
    (s, tmp)
}

#[test]
fn python_script_replays_view() {
    let (s, _t) = sheet();
    let py = to_python(&s).unwrap();
    for want in [
        "pl.scan_csv(",
        "t1 = t1.rename({\"n\": \"qty\"})",
        "pl.sql_expr(\"qty * 2\").alias(\"double\")",
        ".str.contains(\"(?i)^a\")",
        "descending=[True]",
        ".select([\"name\", \"qty\", \"double\"])",
    ] {
        assert!(py.contains(want), "missing {want:?} in\n{py}");
    }
}

#[test]
fn sql_script_replays_view() {
    let (s, _t) = sheet();
    let sql = to_sql(&s).unwrap();
    assert!(sql.starts_with("SET preserve_insertion_order = true;\n"), "{sql}");
    for want in [
        "read_csv_auto(",
        "RENAME (\"n\" AS \"qty\")",
        "(qty * 2) AS \"double\"",
        "SELECT \"name\", \"qty\", \"double\"",
        "regexp_matches(CAST(\"name\" AS VARCHAR), '(?i)^a')",
        "ORDER BY \"qty\" DESC NULLS LAST, __rid", // DuckDB sorts unstably: ties keep row order
    ] {
        assert!(sql.contains(want), "missing {want:?} in\n{sql}");
    }
}

/// A DuckDB window gives the rows back partition by partition: the script
/// sorts them back into the rows' own order.
#[test]
fn sql_keeps_the_row_order_after_a_group_aggregate() {
    let (mut s, _t) = sheet();
    s.view.sort.clear();
    let params = crate::sheet::AggParams { by: Some(vec!["name".into()]), ..Default::default() };
    s.addcol_aggregate("qty", &["sum".to_string()], &params).unwrap();
    let sql = to_sql(&s).unwrap();
    assert!(sql.contains("ORDER BY __pos"), "{sql}");
}

#[test]
fn unexportable_sheets_and_bad_extension_refuse() {
    let (s, t) = sheet();
    let other = crate::reader::open(t.path().as_os_str(), None).unwrap();
    let schema_diff = Sheet::schema_diff_from(&s, 1, &other).unwrap();
    assert!(to_python(&schema_diff).is_err());
    assert!(script_for(&s, Path::new("x.txt")).is_err());
}

#[test]
fn derived_sheets_export_their_lineage() {
    // String checks only; `app::golden` runs scripts through DuckDB and Polars.
    let (s, _t) = sheet();
    let mut r = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(r, "name,extra\nalice,x").unwrap();
    let right = Sheet::from_source(5, crate::reader::open(r.path().as_os_str(), None).unwrap());
    let mut sel = s.clone();
    sel.view.selected = std::sync::Arc::new([0u64].into());
    let freq_of_copy = Sheet::freq_from(&Sheet::copy_from(&s, 1), 2, "name");
    let cases = [
        (freq_of_copy, "group_by(\"name\", maintain_order=True)", "GROUP BY \"name\""),
        (Sheet::dup_selected_from(&sel, 3).unwrap(), "is_in([0])", "__rid IN (0)"),
        (
            Sheet::join_from(&s, 4, &right, &["name".into()], JoinHow::Left).unwrap(),
            "how=\"left\"",
            "LEFT JOIN",
        ),
        (
            Sheet::sql_from(&s, 6, "SELECT * FROM s5", vec![right.clone()]).unwrap(),
            "\"s5\": t",
            "s5 AS (SELECT * FROM t",
        ),
        (Sheet::describe_from(&s, 8).unwrap(), "pl.col(\"qty\").n_unique()", "ORDER BY __i"),
        (
            Sheet::pivot_current_from(&s, 9, &["name".into()], "qty", &[]).unwrap(),
            "index=[\"name\"], values=\"len\"",
            "USING coalesce(first(__v), 0) GROUP BY \"name\"",
        ),
        (
            Sheet::row_diff_from(&s, 10, &right, &["name".into()]).unwrap(),
            "pl.col(\"__vdrs_right\").is_null()",
            "WHEN __vdrs_right IS NULL THEN 'only_a'",
        ),
    ];
    for (sheet, py, sql) in cases {
        let (p, q) = (to_python(&sheet).unwrap(), to_sql(&sheet).unwrap());
        assert!(p.contains(py) && p.contains("t1 = pl.scan_csv("), "{py:?} in\n{p}");
        assert!(q.contains(sql) && q.contains("read_csv_auto("), "{sql:?} in\n{q}");
    }
    // lineage is a snapshot: later edits to the parent don't leak in
    let mut parent = s.clone();
    let copy = Sheet::copy_from(&parent, 7);
    parent.view.filter = None;
    assert!(to_sql(&copy).unwrap().contains("regexp_matches"));
}

/// S-49: blank lines between rows drop all-empty rows in both scripts;
/// ones only at the end drop just those rows (DuckDB skips them itself).
#[test]
fn csv_blank_lines_export_as_read() {
    let open = |text: &str| {
        let mut t = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
        t.write_all(text.as_bytes()).unwrap();
        let s = Sheet::from_source(0, crate::reader::open(t.path().as_os_str(), None).unwrap());
        (to_python(&s).unwrap(), to_sql(&s).unwrap(), t)
    };
    let (py, sql, _t) = open("a,b\n1,2\n,\n3,4\n\n\n");
    assert!(py.contains(".filter(pl.int_range(pl.len()) < pl.len() - 2)"), "{py}");
    assert!(!py.contains("any_horizontal"), "{py}");
    assert!(!sql.contains("IS NULL"), "{sql}");
    let (py, sql, _t) = open("a,b\n1,2\n\n3,4\n");
    assert!(py.contains("any_horizontal(pl.all().is_not_null())"), "{py}");
    assert!(!py.contains("int_range"), "{py}");
    assert!(sql.contains("WHERE NOT (\"a\" IS NULL AND \"b\" IS NULL)"), "{sql}");
}

/// The scripts read the original file, whose quotes Polars misreads.
#[test]
fn a_csv_with_irregular_quotes_refuses() {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"a,b\n1,\"X\"Z\n").unwrap();
    let s = Sheet::from_source(0, crate::reader::open(f.path().as_os_str(), None).unwrap());
    let e = to_python(&s).unwrap_err();
    assert!(e.contains("irregular quotes"), "{e}");
}

#[test]
fn python_strings_escape_control_characters() {
    assert_eq!(py_str("a\u{1f}\"b\\\n\u{301}"), "\"a\\x1f\\\"b\\\\\\n\u{301}\"");
}

/// S-55: a derive on a derived sheet reads that sheet's columns, not its
/// source's: the SQL export types the step from the derived rows.
#[test]
fn derive_on_a_derived_sheet_exports() {
    let (s, _t) = sheet();
    let mut d = Sheet::describe_from(&s, 1).unwrap();
    d.derive("w", "length(mode) - 9").unwrap();
    d.derive("v", "w * 2").unwrap();
    let sql = to_sql(&d).unwrap();
    assert!(sql.contains("length(mode) - 9"), "{sql}");
}

#[test]
fn sql_refuses_columns_differing_only_by_case() {
    let t = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(t.path(), "a,A\n1,2\n").unwrap();
    let loaded = crate::reader::open(t.path().as_os_str(), None).unwrap();
    let s = Sheet::from_source(0, loaded);
    assert!(to_sql(&s).unwrap_err().contains("only by case"));
    assert!(to_python(&s).is_ok());
    // S-55: a derive makes the clash
    std::fs::write(t.path(), "A\n1\n").unwrap();
    let loaded = crate::reader::open(t.path().as_os_str(), None).unwrap();
    let mut s = Sheet::from_source(0, loaded);
    s.derive("a", "\"A\" * 2").unwrap();
    assert!(to_sql(&s).unwrap_err().contains("only by case"));
    // S-55: no column shown
    s.view.hidden.extend(["A".to_string(), "a".to_string()]);
    assert!(to_sql(&s).unwrap_err().contains("every column is hidden"));
}

#[test]
fn re2_replacement_drops_groups_the_pattern_lacks() {
    assert_eq!(re2_replacement("^$", "$1"), "");
    assert_eq!(re2_replacement("(a)(b)", "${2}-$1-$3$$"), "\\2-\\1-$");
}

/// `$` before no name is a `$`; a named group becomes its number.
#[test]
fn re2_replacement_reads_names_and_lone_dollars() {
    assert_eq!(re2_replacement("(a)", "$ 5$"), "$ 5$");
    assert_eq!(re2_replacement("(?P<x>a)(?P<y>b)", "$y-${x}$no"), "\\2-\\1");
    assert_eq!(re2_replacement("(a)", "$1x|${1}x|é"), "|\\1x|é");
}

#[test]
fn re2_pattern_reads_unicode_classes() {
    assert_eq!(re2_pattern(r"a\d\\d[^\d.]\D"), r"a\p{Nd}\\d[^\p{Nd}.]\P{Nd}");
    assert!(re2_pattern(r"[\w-]\S").ends_with(r"-][^\t\n\v\f\r\x{85}\p{Z}]"));
    assert_eq!(re2_pattern(r"\bx"), r"\bx");
}

#[test]
fn script_types_keep_width_and_zone() {
    use polars::prelude::TimeUnit;
    let utc = polars::prelude::TimeZone::opt_try_new(Some("UTC")).unwrap();
    for (dt, py, sql) in [
        (DataType::Int32, "pl.Int32", "BIGINT"),
        (DataType::Float32, "pl.Float32", "DOUBLE"),
        (DataType::Decimal(10, 2), "pl.Decimal(10, 2)", "DECIMAL(10, 2)"),
        (DataType::Time, "pl.Time", "TIME"),
        (DataType::Datetime(TimeUnit::Milliseconds, None), "pl.Datetime(\"ms\")", "TIMESTAMP"),
        (
            DataType::Datetime(TimeUnit::Microseconds, utc),
            "pl.Datetime(\"us\", \"UTC\")",
            "TIMESTAMPTZ",
        ),
    ] {
        assert_eq!((py_dtype(&dt).as_str(), sql_dtype(&dt).as_str()), (py, sql));
    }
}
