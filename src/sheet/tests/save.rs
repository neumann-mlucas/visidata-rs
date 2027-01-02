//! Saving: formats, nested cells, failures that keep the old file, modes, links.

use super::*;
use crate::reader::GeoColumns;
use std::path::Path;

#[test]
fn save_roundtrip_csv_parquet_tsv() {
    let df = df!(
        "a" => [1i64, 2, 3],
        "b" => ["x", "y", "z"],
    )
    .unwrap();
    for (ext, want_sep) in
        [("csv", b','), ("tsv", b'\t'), ("parquet", 0u8), ("json", 0), ("jsonl", 0)]
    {
        let path = tempfile::NamedTempFile::new().unwrap().path().with_extension(ext);
        save_frame(df.clone(), &path).unwrap();
        let loaded = reader::open(path.as_os_str(), None).unwrap();
        let back = loaded.lazy.collect().unwrap();
        assert_eq!(back.height(), 3, "ext={ext}");
        assert_eq!(back.width(), 2, "ext={ext}");
        // Separator sanity for text formats
        if want_sep != 0 {
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.contains(&want_sep), "ext={ext} missing separator");
        }
        let _ = std::fs::remove_file(&path);
    }
}

#[test]
fn save_text_formats_save_nested_cells_as_json() {
    let path = tempfile::NamedTempFile::new().unwrap().path().with_extension("csv");
    let loaded = reader::open("tests/vd_local/data/nested.jsonl".as_ref(), None).unwrap();
    let df = loaded.lazy.collect().unwrap();
    save_frame(df.clone(), &path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        text,
        "k,tags,m\na,\"[\"\"x\"\", \"\"y\"\"]\",\"{\"\"p\"\": 1}\"\nb,[],\"{\"\"p\"\": 2}\"\n"
    );
}

/// S-56 relation 20: a one-column CSV writes a null as `""`, not a blank
/// line a reader skips, as Python's csv; the rows read back.
#[test]
fn one_column_csv_keeps_its_null_rows() {
    let df = df!("x" => [Some(1.5), None, Some(2.0)]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.csv");
    save_frame(df.clone(), &path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n1.5\n\"\"\n2\n");
    let back = crate::reader::open(path.as_os_str(), None).unwrap();
    let back = back.lazy.collect().unwrap();
    assert_eq!(back.height(), 3);
    // `""` reads back as empty text, so the column opens as text: the rows
    // are kept, the inferred type is not
    let x = back.column("x").unwrap().cast(&DataType::String).unwrap();
    assert_eq!(x.str().unwrap().get(1), Some(""));
}

#[test]
fn save_unknown_extension_errors() {
    let df = df!("a" => [1i64]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.xyz");
    std::fs::write(&path, b"keep me").unwrap();
    let err = save_frame(df.clone(), &path).unwrap_err();
    assert!(err.contains("unknown extension"));
    assert_eq!(std::fs::read(&path).unwrap(), b"keep me"); // not truncated
}

#[test]
fn failed_save_keeps_the_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("keep.csv");
    std::fs::write(&p, "precious\n").unwrap();
    let list = Series::new("l".into(), [b"ab".as_slice()]); // CSV can't write binary
    let df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(save_frame(df.clone(), &p).is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "precious\n");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temp left");
    let ok = df!("a" => [1, 2]).unwrap();
    save_frame(ok.clone(), &p).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\n1\n2\n");
}

#[test]
fn save_keeps_mode_and_refuses_read_only_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.csv");
    let mode = |m| std::fs::Permissions::from_mode(m);
    std::fs::write(&p, "old\n").unwrap();
    std::fs::set_permissions(&p, mode(0o664)).unwrap();
    let df = df!("a" => [1]).unwrap();
    save_frame(df.clone(), &p).unwrap();
    let got = std::fs::metadata(&p).unwrap().permissions().mode();
    assert_eq!(got & 0o777, 0o664);
    std::fs::set_permissions(&p, mode(0o444)).unwrap();
    if !std::fs::OpenOptions::new().write(true).open(&p).is_ok() {
        assert!(save_frame(df.clone(), &p).is_err());
    } // root ignores modes
}

#[test]
fn failed_save_to_a_new_path_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("new.csv");
    let list = Series::new("l".into(), [b"ab".as_slice()]); // CSV can't write binary
    let df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(save_frame(df.clone(), &p).is_err());
    assert!(!p.exists());
}

#[test]
fn w_ignores_hidden_key_columns() {
    let (mut s, _t) = sheet_of("a,b\nx,1\ny,2\n");
    s.view.hidden.insert("a".into());
    let keys = vec!["a".to_string()];
    let w = Sheet::pivot_current_from(&s, 1, &keys, "b", &[]).unwrap();
    assert_eq!(w.plan.clone().collect().unwrap().height(), 1);
}

#[test]
fn failed_save_through_a_dangling_symlink_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("out.csv");
    std::os::unix::fs::symlink(dir.path().join("later.csv"), &link).unwrap();
    let list = Series::new("l".into(), [b"ab".as_slice()]); // CSV can't write binary
    let df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(save_frame(df.clone(), &link).is_err());
    assert!(std::fs::symlink_metadata(&link).is_ok());
    assert!(!dir.path().join("later.csv").exists());
}

/// Every column hidden: the save fails and the old file keeps its bytes.
#[test]
fn a_frame_of_no_columns_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.csv");
    std::fs::write(&path, "a\n1\n").unwrap();
    let df = df!("a" => [1i64]).unwrap().select(Vec::<&str>::new()).unwrap();
    let e = save_frame(df.clone(), &path).unwrap_err();
    assert!(e.contains("every column is hidden"), "{e}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n1\n");
}

/// B7: a whole float saves as `4`, so a float column keeps its text.
#[test]
fn text_formats_write_whole_floats_short() {
    let mut df = df!("f" => [Some(4.0f64), Some(4.5), None, Some(1e20), Some(-0.0), Some(f64::NAN)], "i" => [1i64, 2, 3, 4, 5, 6]).unwrap();
    let mut out = Vec::new();
    super::super::save::write_df(&mut df, &mut out, Format::Csv, &Default::default()).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "f,i\n4,1\n4.5,2\n,3\n1e+20,4\n-0,5\nNaN,6\n");
}

fn saved(df: DataFrame, name: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    save_frame(df, &path).unwrap();
    std::fs::read_to_string(&path).unwrap()
}

#[test]
fn the_extension_names_format_and_compression() {
    let of = |p: &str| SaveFormat::of(Path::new(p)).map(|f| (f.format, f.codec));
    use crate::reader::codec::Codec;
    assert_eq!(of("x"), Ok((Format::Csv, None)));
    assert_eq!(of("x.HTM"), Ok((Format::Html, None)));
    assert_eq!(of("x.md.gz"), Ok((Format::Md, Some(Codec::Gzip))));
    assert_eq!(of("x.gz"), Ok((Format::Csv, Some(Codec::Gzip))));
    assert_eq!(of("x.xyz.gz").unwrap_err(), "save: unknown extension '.xyz'");
    assert_eq!(of("x.tgz").unwrap_err(), "save: unknown extension '.tgz'");
    assert_eq!(
        of("x.parquet.zst").unwrap_err(),
        "save: only text formats go into .zst, not .parquet"
    );
}

/// The files VisiData writes from `a.csv` (`just vd-savers`), with the
/// differences S-100 chose: whole floats, typed JSON values, line breaks
/// and separators replaced.
#[test]
fn text_formats_match_visidata() {
    let dir = Path::new("tests/vd_local/savers");
    let df = reader::open(dir.join("a.csv").as_os_str(), None).unwrap().lazy.collect().unwrap();
    let check = |ext: &str, differences: &[(&str, &str)]| {
        let mut want = std::fs::read_to_string(dir.join(format!("a.{ext}"))).unwrap();
        for (theirs, ours) in differences {
            assert_eq!(want.matches(theirs).count(), 1, "{ext}: {theirs:?} in {want}");
            want = want.replace(theirs, ours);
        }
        assert_eq!(saved(df.clone(), &format!("a.{ext}")), want, "{ext}");
    };
    let newline = ("two\nlines", "two\x1elines");
    check("psv", &[newline, ("tab|p", "tab\x1fp"), ("2.0", "2")]);
    check("usv", &[("2.0", "2")]);
    check("txt", &[newline, ("\ttab|p", "\x1ftab|p"), ("2.0", "2")]);
    check("lsv", &[newline, ("2.0", "2")]);
    check("html", &[("2.0", "2")]);
    // numbers align right: VisiData does so only in a typed column
    check("fixed", &[newline, ("1.5  1", " 1.5 1"), ("2.0 ", "   2")]);
    check(
        "jsonla",
        &[
            ("\"1.5\", \"1\", \"true\"", "1.5, 1, true"),
            ("\"2.0\", \"\", \"false\", \"\", \"\"", "2.0, null, false, null, null"),
            ("\"\", \"3.25\", \"3\", \"true\"", "null, 3.25, 3, true"),
            ("\"2021-02-03\", \"\"", "\"2021-02-03\", null"),
        ],
    );
}

/// The table VisiData writes, but `|` and line breaks don't end a cell, and
/// a column is as wide as its longest value.
#[test]
fn markdown_escapes_and_links() {
    let df = df!(
        "name" => ["a|b", "名", "x\r\ny"],
        "name_href" => [Some("http://x/a b(1)"), None, Some("")],
        "n_1" => [1.5, 2.0, 30.0],
        "lone_href" => ["u", "v", "w"],
    )
    .unwrap();
    let want = "\
|name                         |n\\_1|lone\\_href|
|-----------------------------|---:|----------|
|[a\\|b](http://x/a%20b%281%29)|1\\.5|u         |
|名                           |2   |v         |
|x<br>y                       |30  |w         |

";
    assert_eq!(saved(df, "t.md"), want);
}

/// Every type is the text a csv save writes, and refused where csv refuses.
#[test]
fn text_formats_write_what_csv_writes() {
    let at = |unit, zone| {
        let s = Series::new("t".into(), [Some(1_600_000_000_123i64), None]);
        let s = s.cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).unwrap();
        s.cast(&DataType::Datetime(unit, zone)).unwrap()
    };
    let utc = Some(polars::prelude::TimeZone::UTC);
    let mut zoned = Vec::new();
    let mut df = at(TimeUnit::Milliseconds, utc.clone()).into_frame();
    super::super::save::write_df(&mut df, &mut zoned, Format::Csv, &Default::default()).unwrap();
    assert_eq!(zoned, b"t\n2020-09-13 12:26:40.123+0000\n\"\"\n");
    let ints = Series::new("t".into(), [Some(12345i64), None]);
    let mut columns = vec![
        at(TimeUnit::Milliseconds, None),
        at(TimeUnit::Microseconds, None),
        at(TimeUnit::Nanoseconds, None),
        at(TimeUnit::Microseconds, utc),
        Series::new("t".into(), [Some(true), None]),
        Series::new("t".into(), [Some(1e300), Some(f64::NAN)]),
        Series::new("t".into(), [Some(1.1f32), Some(f32::INFINITY)]),
        Series::new("t".into(), [Some("é"), Some("")]),
        Series::new_null("t".into(), 2),
    ];
    for dt in [
        DataType::Date,
        DataType::Time,
        DataType::Duration(TimeUnit::Milliseconds),
        DataType::Decimal(20, 3),
        DataType::UInt64,
        DataType::Binary,
    ] {
        columns.push(match dt {
            DataType::Binary => Series::new("t".into(), [Some(&b"x"[..]), None]),
            dt => ints.cast(&dt).unwrap(),
        });
    }
    for s in columns {
        let dt = s.dtype().clone();
        let df = DataFrame::new(2, vec![s.into(), Column::new("z".into(), ["p", "q"])]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let [csv, usv] = ["t.csv", "t.usv"].map(|n| dir.path().join(n));
        match (save_frame(df.clone(), &csv), save_frame(df, &usv)) {
            (Ok(()), Ok(())) => {
                let read = |p| std::fs::read_to_string(p).unwrap();
                let usv = read(usv).replace('␟', ",").replace('␞', "\n");
                assert_eq!(usv, read(csv).replace("\"\"", ""), "{dt}");
            }
            (Err(_), Err(_)) => assert!(!usv.exists()),
            (csv, usv) => panic!("{dt}: csv {csv:?}, usv {usv:?}"),
        }
    }
}

#[test]
fn a_save_counts_the_cells_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let df = df!("a" => ["x|y", "a\r\nb|", "\"q\""], "b|" => ["", "|", "z"]).unwrap();
    let name = String::from("t");
    let sheet = SaveSheet { name, plan: df.lazy(), geo: crate::reader::GeoColumns::points() };
    let path = dir.path().join("t.psv");
    let done = save(&[sheet], &path, &SaveOpts::default()).unwrap();
    assert_eq!(done, Saved { rows: 3, replaced: 4, renamed: vec![] });
    assert_eq!(done.note(), " (4 cells had separators or line breaks replaced)");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "a|b\x1f\nx\x1fy|\na\x1eb\x1f|\x1f\n\"q\"|z\n");
}

#[test]
fn a_one_column_txt_is_its_values() {
    let df = df!("a" => [Some("x"), None, Some("y\tz")]).unwrap();
    assert_eq!(saved(df, "t.txt"), "x\n\ny\tz\n");
}

/// Slices: a sheet longer than one keeps every row, in order.
#[test]
fn a_long_sheet_is_saved_whole() {
    let n = 70_000i64;
    let df = df!("n" => (0..n).collect::<Vec<_>>()).unwrap();
    for name in ["t.txt", "t.jsonla", "t.md"] {
        let text = saved(df.clone(), name);
        let last = text.trim_end().lines().last().unwrap().to_string();
        assert!(last.contains("69999"), "{name}: {last}");
        assert!(text.lines().count() >= n as usize, "{name}");
    }
}

/// `df` saved as `name` with the options `set` names, as bytes.
fn saved_with(df: &DataFrame, name: &str, set: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let mut options = crate::options::Options::default();
    for (n, v) in set {
        options.apply(n, &crate::options::check(n, v).unwrap());
    }
    let sheet =
        SaveSheet { name: "t".into(), plan: df.clone().lazy(), geo: reader::GeoColumns::points() };
    save(&[sheet], &path, &options.save_opts())?;
    Ok(std::fs::read(&path).unwrap())
}

/// S-100: `json_indent` and `json_sort_keys`, as Python's `json.dumps`; a
/// string's own brackets and quotes stay, and `.jsonl` ignores both.
#[test]
fn json_takes_an_indent_and_sorted_keys() {
    let source = br#"[{"b":"[\"x\\",
  "a":[{"d":1,"c":2.5}],"e":[]}]"#;
    let mut file = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
    std::io::Write::write_all(&mut file, source).unwrap();
    let df = reader::open(file.path().as_os_str(), None).unwrap().lazy.collect().unwrap();
    let text = |name: &str, set: &[(&str, &str)]| {
        String::from_utf8(saved_with(&df, name, set).unwrap()).unwrap()
    };
    let both = [("json_indent", "2"), ("json_sort_keys", "true")];
    let want = r#"[
  {
    "a": [
      {
        "c": 2.5,
        "d": 1
      }
    ],
    "b": "[\"x\\",
    "e": []
  }
]
"#;
    assert_eq!(text("t.json", &both), want);
    let line = r#"{"b":"[\"x\\","a":[{"d":1,"c":2.5}],"e":[]}"#;
    assert_eq!(text("t.json", &[]).trim_end(), format!("[{line}]"));
    assert_eq!(text("t.jsonl", &both), format!("{line}\n"));
}

/// S-100: `save_encoding` for each text format but `.html`, through a
/// compressor too, and the file opens with the same `encoding`.
#[test]
fn saves_in_another_encoding() {
    let df = df!("é" => ["ü", "a"]).unwrap();
    let to = |name: &str, e: &str| saved_with(&df, name, &[("save_encoding", e)]).unwrap();
    assert_eq!(to("t.csv", "latin-1"), b"\xe9\n\xfc\na\n");
    assert_eq!(to("t.csv", "utf-8-sig"), "\u{feff}é\nü\na\n".as_bytes());
    assert_eq!(to("t.txt", "utf-16"), b"\xff\xfe\xfc\0\n\0a\0\n\0");
    assert_eq!(to("t.txt", "utf-16-be"), b"\0\xfc\0\n\0a\0\n");
    assert!(to("t.html", "utf-16").starts_with(b"<h2>"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.csv.gz");
    let kana = df!("カナ" => ["日本", "a"]).unwrap();
    let bytes = saved_with(&kana, "t.csv.gz", &[("save_encoding", "shift_jis")]).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let read = reader::ReadOpts {
        encoding: reader::encoding_named("shift_jis").unwrap(),
        ..Default::default()
    };
    let back = reader::open_with(path.as_os_str(), None, &read).unwrap().lazy.collect().unwrap();
    assert!(back.equals(&kana), "{back}");
}

/// S-100: a character that the encoding lacks fails the save, names its
/// column and keeps the old file.
#[test]
fn a_character_outside_the_encoding_fails_the_save() {
    let df = df!("k" => ["a", "b"], "v" => ["x", "a 😀"]).unwrap();
    let e = saved_with(&df, "t.csv", &[("save_encoding", "latin-1")]).unwrap_err();
    assert_eq!(e, "save: column v: '😀' is not in windows-1252");
    let e = saved_with(&df, "t.usv.gz", &[("save_encoding", "ascii")]).unwrap_err();
    assert_eq!(e, "save: '␟' is not in windows-1252");
}

/// S-100: `tsv_safe_tab` and `tsv_safe_newline`.
#[test]
fn safe_characters_are_options() {
    let df = df!("a" => ["x\ty\r\nz"], "b" => [1]).unwrap();
    let set = [("tsv_safe_tab", "\\x20"), ("tsv_safe_newline", " / ")];
    assert_eq!(saved_with(&df, "t.tsv", &set).unwrap(), b"a\tb\nx y / z\t1\n");
    assert_eq!(saved_with(&df, "t.tsv", &[]).unwrap(), b"a\tb\nx\x1fy\x1ez\t1\n");
}

/// S-100: a sheet saves as a typed table; a second save replaces it, and
/// neither the other tables nor rows that refer to it change.
#[test]
fn sqlite_saves_a_typed_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (id INTEGER PRIMARY KEY); INSERT INTO t VALUES (1);
         CREATE TABLE child (t REFERENCES t(id) ON DELETE CASCADE); INSERT INTO child VALUES (1);",
    )
    .unwrap();
    let df = df!("i" => [Some(1i64), None], "f" => [1.5, 2.0], "b" => [true, false],
        "s" => ["a\"b", "é"], "d" => ["2024-01-31", "2024-02-01"])
    .unwrap()
    .lazy()
    .with_column(col("d").cast(DataType::Date))
    .collect()
    .unwrap();
    for _ in 0..2 {
        save_frame(df.clone(), &db).unwrap();
    }
    let sql = "SELECT group_concat(type) FROM pragma_table_info('t')";
    let types: String = conn.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(types, "INTEGER,REAL,INTEGER,TEXT,DATE");
    let sql = "SELECT group_concat(quote(i)||' '||quote(f)||' '||b||' '||s||' '||d, ';') FROM t";
    let rows: String = conn.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(rows, "1 1.5 1 a\"b 2024-01-31;NULL 2.0 0 é 2024-02-01");
    let n: i64 = conn.query_row("SELECT count(*) FROM child", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

/// S-100: an integer SQLite can't hold fails the save and keeps the file.
#[test]
fn a_failed_sqlite_save_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.db");
    let big = df!("n" => [1u64, u64::MAX]).unwrap();
    let e = save_frame(big.clone(), &db).unwrap_err();
    assert_eq!(e, "save: n: 18446744073709551615 doesn't fit a SQLite integer");
    assert!(!db.exists());
    save_frame(df!("n" => [7]).unwrap(), &db).unwrap();
    let before = std::fs::read(&db).unwrap();
    assert!(save_frame(big, &db).is_err());
    assert_eq!(std::fs::read(&db).unwrap(), before);
}

/// S-100: typed cells where Excel keeps the value, text elsewhere.
/// A save keeps a datetime as most files write it: whole seconds get no zeros.
#[test]
fn a_csv_save_keeps_the_datetimes_of_its_source() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from.csv"), dir.path().join("to.csv"));
    let text = "at,n\n2024-01-31 10:00:00,1\n2024-01-31 10:00:00.250,2\n,3\n";
    std::fs::write(&from, text).unwrap();
    let df = crate::reader::open(from.as_os_str(), None).unwrap().lazy.collect().unwrap();
    assert!(crate::reader::is_date(df.column("at").unwrap().dtype()), "{df}");
    save_frame(df, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&to).unwrap(), text);
}

#[test]
fn xlsx_saves_typed_cells() {
    use calamine::{Data, Reader};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.xlsx");
    let day = DataType::Date;
    let time = DataType::Datetime(TimeUnit::Microseconds, None);
    let df = df!(
        "i" => [Some((1i64 << 53) + 1), Some(-7), None],
        "f" => [0.1, f64::NAN, 1e300],
        "f32" => [0.1f32, 2.0, 3.5],
        "b" => [Some(true), None, Some(false)],
        "s" => ["=1+1", " a\n\u{1}<b> é😀", "007"],
        "d" => ["1900-02-28", "1900-03-01", "2024-01-31"],
        "t" => ["2024-01-31T12:30:05", "2024-01-31T12:30:05.250", "1899-01-01T00:00:00"],
    )
    .unwrap()
    .lazy()
    .with_columns([
        col("d").cast(day),
        col("t").str().to_datetime(None, None, StrptimeOptions::default(), lit("raise")).cast(time),
    ])
    .collect()
    .unwrap();
    save_frame(df, &path).unwrap();
    let mut book = calamine::open_workbook_auto(&path).unwrap();
    assert_eq!(book.sheet_names(), ["t"]);
    let range = book.worksheet_range("t").unwrap();
    let rows: Vec<Vec<String>> = range
        .rows()
        .map(|r| {
            r.iter()
                .map(|c| match c {
                    Data::DateTime(d) => format!("day {}", d.as_f64()),
                    Data::String(s) => format!("{s:?}"),
                    c => format!("{c:?}"),
                })
                .collect()
        })
        .collect();
    let want = [
        vec![r#""i""#, r#""f""#, r#""f32""#, r#""b""#, r#""s""#, r#""d""#, r#""t""#],
        vec![
            r#""9007199254740993""#,
            "Float(0.1)",
            "Float(0.1)",
            "Bool(true)",
            r#""=1+1""#,
            r#""1900-02-28""#,
            "day 45322.520891203705",
        ],
        vec![
            "Float(-7.0)",
            r#""NaN""#,
            "Float(2.0)",
            "Empty",
            r#"" a\n\u{1}<b> é😀""#,
            "day 61",
            "day 45322.52089409722",
        ],
        vec![
            "Empty",
            "Float(1e300)",
            "Float(3.5)",
            "Bool(false)",
            r#""007""#,
            "day 45322",
            r#""1899-01-01 00:00:00""#,
        ],
    ];
    assert_eq!(rows, want);
}

/// S-100: a sheet over a limit of Excel fails the save and keeps the file.
#[test]
fn a_sheet_too_big_for_xlsx_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.xlsx");
    std::fs::write(&path, "old").unwrap();
    let rows =
        DataFrame::new_infer_height(vec![Column::new_scalar("n".into(), 1i32.into(), 1_048_576)])
            .unwrap();
    let e = save_frame(rows, &path).unwrap_err();
    assert_eq!(e, "save: t: 1048576 rows; an xlsx worksheet holds 1048575 and a header");
    let e = save_frame(df!("s" => ["é".repeat(32_768)]).unwrap(), &path).unwrap_err();
    assert_eq!(e, "save: column s: a cell has 32768 characters; an xlsx cell holds 32767");
    save_frame(df!("s" => ["é".repeat(32_767)]).unwrap(), &dir.path().join("fits.xlsx")).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
}

/// S-100: worksheet names follow Excel's rules and stay apart.
#[test]
fn worksheets_get_names_excel_takes() {
    use calamine::Reader;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.xlsx");
    let long = "x".repeat(40);
    let sheets: Vec<SaveSheet> = ["a/b", "A_B", &long, &format!("{long}y"), "'q'", "ok"]
        .map(|name| SaveSheet {
            name: name.into(),
            plan: df!("n" => [1]).unwrap().lazy(),
            geo: GeoColumns::points(),
        })
        .into();
    let saved = save(&sheets, &path, &SaveOpts::default()).unwrap();
    let cut = |n| "x".repeat(n);
    let names =
        ["a_b".into(), "A_B_2".into(), cut(31), cut(29) + "_2", "_q_".into(), "ok".to_string()];
    assert_eq!(calamine::open_workbook_auto(&path).unwrap().sheet_names(), names);
    assert_eq!(saved.renamed.len(), 5);
    let note = saved.note();
    assert!(
        note.starts_with(" (Excel can't hold these names: a/b is a_b, A_B is A_B_2, "),
        "{note}"
    );
}

/// Two sheets, `a` and `b c`, saved into one file.
fn two_saved(name: &str, set: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let mut options = crate::options::Options::default();
    for (n, v) in set {
        options.apply(n, &crate::options::check(n, v).unwrap());
    }
    let sheet = |name: &str, df: DataFrame| {
        let geo = reader::GeoColumns::points();
        SaveSheet { name: name.into(), plan: df.lazy(), geo }
    };
    let sheets =
        [sheet("b c", df!("y" => [1, 20]).unwrap()), sheet("a", df!("x" => ["é"]).unwrap())];
    let saved = save(&sheets, &path, &options.save_opts());
    assert_eq!(path.exists(), saved.is_ok());
    assert_eq!(saved?.rows, 3);
    Ok(std::fs::read(&path).unwrap())
}

/// S-100: md, html, fixed and json hold several sheets, each with its name;
/// a format without a place for names refuses them.
#[test]
fn text_formats_hold_several_sheets() {
    let text = |name: &str, set: &[(&str, &str)]| {
        String::from_utf8(two_saved(name, set).unwrap()).unwrap()
    };
    assert_eq!(
        text("t.md", &[]),
        "# b c\n\n|y  |\n|--:|\n|1  |\n|20 |\n\n# a\n\n|x  |\n|---|\n|é  |\n\n"
    );
    assert_eq!(text("t.fixed", &[]), "b c\n\ny  \n 1 \n20 \na\n\nx \né \n");
    assert_eq!(
        text("t.html", &[]),
        "<h2>b c</h2><table id=\"b c\">\n<tr><th>y</th></tr>\n<tr><td>1</td></tr>\n\
         <tr><td>20</td></tr>\n</table><h2>a</h2><table id=\"a\">\n<tr><th>x</th></tr>\n\
         <tr><td>&#233;</td></tr>\n</table>"
    );
    let json = text("t.json", &[]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value, serde_json::json!({"b c": [{"y": 1}, {"y": 20}], "a": [{"x": "é"}]}));
    assert!(json.starts_with("{\"b c\":[") && json.contains("\\u00e9"), "{json}");
    let set = [("json_indent", "1"), ("json_sort_keys", "true"), ("json_ensure_ascii", "false")];
    assert_eq!(
        text("t.json", &set),
        "{\n \"a\": [\n  {\n   \"x\": \"é\"\n  }\n ],\n \"b c\": [\n  {\n   \"y\": 1\n  },\n  \
         {\n   \"y\": 20\n  }\n ]\n}\n"
    );
    assert_eq!(two_saved("t.csv", &[]).unwrap_err(), "save: 2 sheets can't go in one file");
    let e = two_saved("t.md", &[("save_encoding", "shift_jis")]).unwrap_err();
    assert_eq!(e, "save: column x: 'é' is not in Shift_JIS");
}

/// S-100: a zip has a file per sheet, in the format, encoding and options a
/// folder's files have; it never holds a format that itself holds files.
#[test]
fn a_zip_has_a_file_per_sheet() {
    let set = [("save_filetype", "csv"), ("save_encoding", "latin-1")];
    let bytes = two_saved("t.zip", &set).unwrap();
    let mut zip = ::zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut member = |i: usize| {
        let mut f = zip.by_index(i).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut bytes).unwrap();
        (f.name().unwrap().into_owned(), bytes)
    };
    assert_eq!(member(0), ("b c.csv".into(), b"y\n1\n20\n".to_vec()));
    assert_eq!(member(1), ("a.csv".into(), b"x\n\xe9\n".to_vec()));
    let e = two_saved("t.zip", &[("save_filetype", "xlsx")]).unwrap_err();
    assert!(e.starts_with("save: a .zip can't hold .xlsx files"), "{e}");
}
