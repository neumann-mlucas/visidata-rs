//! Save, then open: a generated frame comes back from each format. Binary
//! formats keep types; text formats keep each cell's text.

use polars::prelude::*;
use proptest::prelude::*;

use super::save_frame;
use crate::reader;

/// Cell text that breaks text formats: separators, quotes, escapes, edges.
const HARD: &[&str] = &[
    "",
    " ",
    "a,b",
    "a\tb",
    "q\"t",
    "\"",
    "back\\slash",
    "a\nb",
    "a\r\nb",
    "#",
    "名前",
    "👍🏽",
    "null",
    "1",
    "-0.5",
    "true",
];

fn text() -> impl Strategy<Value = String> {
    prop_oneof![proptest::sample::select(HARD).prop_map(String::from), "[a-z]{1,6}", "\\PC{0,8}",]
}

/// One column: name, then cells of one type, with nulls.
fn column(rows: usize) -> impl Strategy<Value = Column> {
    let n = rows;
    prop_oneof![
        proptest::collection::vec(proptest::option::of(any::<i64>()), n)
            .prop_map(|v| Column::new("".into(), v)),
        proptest::collection::vec(proptest::option::of(-1e9f64..1e9), n)
            .prop_map(|v| Column::new("".into(), v)),
        proptest::collection::vec(proptest::option::of(any::<bool>()), n)
            .prop_map(|v| Column::new("".into(), v)),
        proptest::collection::vec(proptest::option::of(text()), n)
            .prop_map(|v| Column::new("".into(), v)),
    ]
}

fn frame() -> impl Strategy<Value = DataFrame> {
    (0..12usize, 1..5usize)
        .prop_flat_map(|(rows, cols)| (Just(rows), proptest::collection::vec(column(rows), cols)))
        .prop_map(|(rows, cols)| {
            let cols = cols
                .into_iter()
                .enumerate()
                .map(|(i, c)| c.with_name(format!("c{i}").into()))
                .collect();
            DataFrame::new(rows, cols).unwrap()
        })
}

fn round_trip(df: &DataFrame, ext: &str) -> DataFrame {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("t.{ext}"));
    save_frame(df.clone(), &path).unwrap();
    reader::open(path.as_os_str(), None).unwrap().lazy.collect().unwrap()
}

/// A cell as text a reader's type guess cannot change: numbers in one float
/// spelling, so `7` and `7.0` agree.
fn norm(v: AnyValue) -> Option<String> {
    match v {
        AnyValue::Null => None,
        AnyValue::String(s) => {
            Some(s.parse::<f64>().map_or_else(|_| s.to_string(), |f| f.to_string()))
        }
        AnyValue::StringOwned(s) => norm(AnyValue::String(&s)),
        v => match v.extract::<f64>() {
            Some(f) if !matches!(v, AnyValue::Boolean(_)) => Some(f.to_string()),
            _ => Some(v.to_string()),
        },
    }
}

fn cells(df: &DataFrame) -> Vec<Vec<Option<String>>> {
    df.columns().iter().map(|c| (0..c.len()).map(|r| norm(c.get(r).unwrap())).collect()).collect()
}

/// Line breaks as a format without quotes saves them.
fn one_line(t: &str) -> String {
    t.replace("\r\n", "\n").replace(['\r', '\n'], "\x1e")
}

proptest! {
    /// Parquet and Arrow IPC keep names, types, values and nulls.
    #[test]
    fn binary_formats_keep_the_frame(df in frame()) {
        for ext in ["parquet", "arrow"] {
            let back = round_trip(&df, ext);
            prop_assert!(back.equals_missing(&df), "{ext}:\n{df}\n{back}");
        }
    }

    /// Formats without quotes keep each cell's text, but for the characters
    /// they replace; so do their compressed files.
    #[test]
    fn unquoted_formats_keep_each_cell(df in frame()) {
        for (format, ext) in [
            ("tsv", "tsv"),
            ("psv", "psv"),
            ("usv", "usv"),
            ("lsv", "lsv"),
            ("jsonla", "jsonla"),
            ("usv", "usv.xz"),
            ("usv", "usv.zst"),
            ("lsv", "lsv.bz2"),
            ("jsonla", "jsonla.gz"),
        ] {
            // some have no names without rows, and one empty cell is no row
            let empty = |r| norm(df.columns()[0].get(r).unwrap()).unwrap_or_default().is_empty();
            if df.height() == 0 || (df.width() == 1 && (0..df.height()).any(empty)) {
                continue;
            }
            let back = round_trip(&df, ext);
            prop_assert_eq!(back.get_column_names(), df.get_column_names(), "{}", ext);
            let flat = |df: &DataFrame| {
                let mut c = cells(df);
                for v in c.iter_mut().flatten().filter(|_| format != "jsonla") {
                    let t = v.take().unwrap_or_default();
                    *v = Some(match format {
                        "lsv" => one_line(&t).trim().into(),
                        "tsv" => one_line(&t).replace('\t', "\x1f"),
                        "psv" => one_line(&t).replace('|', "\x1f"),
                        _ => t,
                    });
                }
                c
            };
            prop_assert_eq!(flat(&back), flat(&df), "{}:\n{}\n{}", ext, df, back);
        }
    }

    /// A workbook and a database keep each cell's text; a null and an empty
    /// text are alike in a workbook, so empty rows at the end are not kept.
    #[test]
    fn workbooks_and_databases_keep_each_cell(df in frame()) {
        for ext in ["xlsx", "sqlite"] {
            let back = round_trip(&df, ext);
            prop_assert_eq!(back.get_column_names(), df.get_column_names(), "{}", ext);
            let flat = |df: &DataFrame| {
                let mut c = cells(df);
                for v in c.iter_mut().flatten() {
                    let t = v.take().unwrap_or_default();
                    *v = Some(if ext == "sqlite" {
                        match t.as_str() {
                            "true" => "1".into(),
                            "false" => "0".into(),
                            _ => t,
                        }
                    } else {
                        t
                    });
                }
                let empty = |c: &Vec<Option<String>>| c.last() == Some(&Some(String::new()));
                while ext == "xlsx" && c.iter().all(empty) {
                    c.iter_mut().for_each(|c| drop(c.pop()));
                }
                c
            };
            prop_assert_eq!(flat(&back), flat(&df), "{}:\n{}\n{}", ext, df, back);
        }
    }

    /// CSV, JSON and JSON Lines keep names, the row count and each
    /// cell's text. A reader may guess another type for a column.
    #[test]
    fn text_formats_keep_each_cell(df in frame()) {
        for ext in ["csv", "jsonl", "json"] {
            let back = round_trip(&df, ext);
            // JSON names columns only in its rows
            if ext.starts_with("json") && df.height() == 0 {
                continue;
            }
            prop_assert_eq!(back.get_column_names(), df.get_column_names(), "{}", ext);
            prop_assert_eq!(back.height(), df.height(), "{}:\n{}\n{}", ext, df, back);
            // CSV writes null and empty text alike. Its opens drop blanks at
            // the start of a cell (`csv_skipinitialspace`).
            let flat = |df: &DataFrame| {
                let mut c = cells(df);
                for v in c.iter_mut().flatten().filter(|_| !ext.starts_with("json")) {
                    let t = v.take().unwrap_or_default();
                    *v = Some(t.trim_start_matches(' ').to_string());
                }
                c
            };
            prop_assert_eq!(flat(&back), flat(&df), "{}:\n{}\n{}", ext, df, back);
        }
    }
}
