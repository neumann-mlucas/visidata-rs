use super::csv_scan::*;
use super::*;
use std::io::Write;

#[test]
fn kinds_with_parts() {
    use clap::ValueEnum;
    use {Parts::*, SourceKind::*};
    let hidden = [VdLog, Dir, Postgres, Duckdb]; // not `--format` values
    let of = |p: Parts| {
        let all = SourceKind::value_variants().iter().chain(&hidden).copied();
        all.filter(|k| k.parts() == p).collect::<Vec<_>>()
    };
    assert_eq!(of(Listed), [Xlsx, Sqlite]);
    assert_eq!(of(Index), [Html, Zip, Dir, Postgres, Duckdb]);
}

#[test]
fn detect_ignores_case() {
    for name in ["a.VD", "a.Vdj", "a.vdx"] {
        assert_eq!(detect(Path::new(name)).unwrap(), SourceKind::VdLog, "{name}");
    }
    for name in ["a.TAR", "a.tgz", "a.tbz2", "a.tbz", "a.txz", "a.tzst", "a.tar.gz"] {
        assert_eq!(detect(Path::new(name)).unwrap(), SourceKind::Zip, "{name}");
    }
}

#[test]
fn detect_by_extension() {
    assert_eq!(detect(Path::new("x.csv")).unwrap(), SourceKind::Csv);
    assert_eq!(detect(Path::new("x.TSV")).unwrap(), SourceKind::Tsv);
    assert_eq!(detect(Path::new("x.parquet")).unwrap(), SourceKind::Parquet);
    assert_eq!(detect(Path::new("x.ipc")).unwrap(), SourceKind::Arrow);
    assert_eq!(detect(Path::new("x.ndjson")).unwrap(), SourceKind::Jsonl);
    assert!(matches!(detect(Path::new("x.wat")), Err(OpenError::UnknownFormat { .. })));
    assert_eq!(detect(Path::new("app.log")).unwrap(), SourceKind::Txt);
    assert_eq!(detect(Path::new("README")).unwrap(), SourceKind::Txt);
}

/// `text` in a tempfile with extension `ext`, opened as vdrs opens it.
fn open_text(ext: &str, text: &str) -> DataFrame {
    let mut f = tempfile::Builder::new().suffix(ext).tempfile().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    open(f.path().as_os_str(), None).unwrap().lazy.collect().unwrap()
}

/// S-49: blank lines go; a `,` row (every cell empty) stays, as in
/// VisiData, even with trailing newlines at the end of the file.
#[test]
fn csv_skips_blank_lines_keeps_empty_rows() {
    for text in ["a,b\n1,2\n,\n3,4\n", "a,b\n1,2\n,\n3,4\n\n\n", "a,b\r\n1,2\r\n,\r\n3,4\r\n\r\n"] {
        let df = open_text(".csv", text);
        assert_eq!(df.height(), 3, "{text:?}: {df}");
    }
    let df = open_text(".csv", "a,b\n1,2\n\n3,4\n");
    assert_eq!(df.height(), 2, "{df}");
    // a window (slice) and the row count see the same rows as a full read
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"a,b\n1,2\n,\n3,4\n\n\n").unwrap();
    let lazy = open(f.path().as_os_str(), None).unwrap().lazy;
    let tail = lazy.clone().slice(1, 10).collect().unwrap();
    assert_eq!(tail.height(), 2, "{tail}");
    let n = lazy.clone().select([len()]).collect().unwrap();
    assert_eq!(n.column("len").unwrap().get(0).unwrap(), AnyValue::UInt32(3));
    let rev = lazy.sort(["a"], Default::default()).collect().unwrap();
    assert_eq!(rev.height(), 3, "{rev}");
    // lines and blank runs across the scan's 64 KiB reads
    let long = "x".repeat(70_000);
    for (text, want) in [
        (format!("a\n{long}\n\n\n"), (false, 2)),
        (format!("a\n{long}\n\nb\n"), (true, 0)),
        (format!("a\n{}\n\r\n\r\nb\n", "y".repeat(65_530)), (true, 0)),
    ] {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(text.as_bytes()).unwrap();
        let c = CsvShape {
            sep: b',',
            quote: b'"',
            header: 1,
            skip: 0,
            infer_all: true,
            as_text: false,
            text_quotes: false,
            escape: None,
            double_quote: true,
            null: "",
        };
        let found = scan_file(f.path(), c, &[]).unwrap();
        assert_eq!((found.blank_lines, found.trailing_blanks), want);
    }
}

/// Digits from other scripts (Chakma `𑄺`, Arabic-Indic `٣`) are text: the
/// type guess must not call the column a number and then fail to parse it.
#[test]
fn csv_non_ascii_digits_stay_text() {
    for (text, cells) in [
        ("a\n𑄺\n", ["𑄺"].as_slice()),
        ("a\n٣\n", &["٣"]),
        ("a\n1\n٣\n", &["1", "٣"]),
        ("a\n٣.5\n", &["٣.5"]),
        ("a\n1.5\n٣e2\n", &["1.5", "٣e2"]),
    ] {
        let df = open_text(".csv", text);
        let a = df.column("a").unwrap();
        assert_eq!(a.dtype(), &DataType::String, "{text:?}: {df}");
        let got: Vec<_> = a.str().unwrap().iter().flatten().collect();
        assert_eq!(got, cells, "{text:?}");
    }
}

#[test]
fn unique_headers_never_collide() {
    let names = ["x", "x", "x_duplicated_1", "x"].map(String::from);
    assert_eq!(
        unique_headers(names.into_iter()),
        ["x", "x_duplicated_1_", "x_duplicated_1", "x_duplicated_3"]
    );
}

#[test]
fn jsonl_skips_blank_and_comment_lines() {
    let df = open_text(".jsonl", "# note\n{\"a\": 1}\n\n// more\n{\"a\": 2}\n");
    assert_eq!(df.column("a").unwrap().i64().unwrap().to_vec(), [Some(1), Some(2)]);
}

fn texts(df: &DataFrame, c: &str) -> Vec<String> {
    let c = df.column(c).unwrap().cast(&DataType::String).unwrap();
    c.str().unwrap().iter().map(|v| v.unwrap_or("-").to_string()).collect()
}

#[test]
fn text_formats_read_as_visidata() {
    let df = open_text(".usv", "a\u{241f}b\u{241e}1\u{241f}2\u{241e}\n");
    assert_eq!((texts(&df, "a"), texts(&df, "b")), (vec!["1".into()], vec!["2".into()]));
    let df = open_text(".psv", "a|b\n1|x\ty\n2|\n");
    assert_eq!(df.column("a").unwrap().dtype(), &DataType::Int64);
    assert_eq!(texts(&df, "b"), ["x\ty", "-"]);
    let df = open_text(".lsv", "k: v1\nm: x\n  y\n\nk: v2\n");
    assert_eq!(texts(&df, "k"), ["v1", "v2"]);
    assert_eq!(texts(&df, "m"), ["xy", ""]);
    let df = open_text(".jsonla", "[\"n\", \"ok\"]\n[1, true]\n[2, false]\n");
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Int64);
    assert_eq!(texts(&df, "ok"), ["true", "false"]);
    let df = open_text(".fixed", "id  name\n1   ann\n22  bobby\n");
    assert_eq!(texts(&df, "id"), ["1 ", "22"]);
    assert_eq!(texts(&df, "name"), ["ann", "bobby"]);
}

#[test]
fn yaml_and_toml_read_as_records() {
    // one list document → a row per item
    let df = open_text(".yml", "- a: 1\n  b: x\n- a: 2\n");
    assert_eq!(texts(&df, "a"), ["1", "2"]);
    assert_eq!(texts(&df, "b"), ["x", "-"]);
    // several documents → a row each
    let df = open_text(".yaml", "a: 1\n---\na: 2\n");
    assert_eq!(texts(&df, "a"), ["1", "2"]);
    // TOML: one row, a column per top-level key
    let df = open_text(".toml", "name = \"x\"\n[t]\nk = 1\n");
    assert_eq!((df.height(), texts(&df, "name")), (1, vec!["x".to_string()]));
    assert!(matches!(df.column("t").unwrap().dtype(), DataType::Struct(_)));
}

#[test]
fn html_index_names_tables_and_headings() {
    let df =
        open_text(".html", "<h3>Sales</h3><table><tr><td>a</td></tr><tr><td>1</td></tr></table>");
    assert_eq!(texts(&df, "name"), ["table_0", "links"]);
    assert_eq!(texts(&df, "heading"), ["Sales", "-"]);
    assert_eq!(texts(&df, "rows"), ["1", "0"]);
}

/// `text` in a tempfile, opened with `header` rows as names.
fn open_header(ext: &str, text: &str, header: usize) -> DataFrame {
    let mut f = tempfile::Builder::new().suffix(ext).tempfile().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    open_with(f.path().as_os_str(), None, &ReadOpts { header, ..ReadOpts::default() })
        .unwrap()
        .lazy
        .collect()
        .unwrap()
}

fn names(df: &DataFrame) -> Vec<String> {
    df.get_column_names().iter().map(|n| n.to_string()).collect()
}

#[test]
fn json_lines_bad_line_is_an_error_row() {
    let df = open_header(".jsonl", "{\"a\": 1}\n[1]\n\n{\"a\": 2}\n", 1);
    assert_eq!(names(&df), ["a", ERR_COL]);
    let err = df.column(ERR_COL).unwrap().bool().unwrap().iter().collect::<Vec<_>>();
    assert_eq!(err, [None, Some(true), None]);
}

/// A workbook whose table starts at B2: a red font in B3, a green fill in C4.
pub(crate) fn styled_xlsx() -> tempfile::NamedTempFile {
    let parts = [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        (
            "xl/styles.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><sz val="11"/><color rgb="FFFF0000"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF00FF00"/></patternFill></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="0" fontId="0" fillId="2" borderId="0" xfId="0" applyFill="1"/></cellXfs></styleSheet>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="2"><c r="B2" t="inlineStr"><is><t>name</t></is></c><c r="C2" t="inlineStr"><is><t>n</t></is></c></row><row r="3"><c r="B3" s="1" t="inlineStr"><is><t>a</t></is></c><c r="C3"><v>1</v></c></row><row r="4"><c r="B4" t="inlineStr"><is><t>b</t></is></c><c r="C4" s="2"><v>2</v></c></row></sheetData></worksheet>"#,
        ),
    ];
    let mut t = tempfile::Builder::new().suffix(".xlsx").tempfile().unwrap();
    {
        let mut z = ::zip::ZipWriter::new(&mut t);
        for (name, xml) in parts {
            z.start_file(name, ::zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(xml.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    t
}

#[test]
fn xlsx_meta_columns_give_cell_colours_as_argb() {
    let t = styled_xlsx();
    let open = |xlsx_meta| {
        let o = ReadOpts { xlsx_meta, ..ReadOpts::default() };
        open_with(t.path().as_os_str(), Some(SourceKind::Xlsx), &o).unwrap()
    };
    let plain = open(false);
    assert_eq!(names(&plain.lazy.collect().unwrap()), ["name", "n"]);
    let df = open(true).lazy.collect().unwrap();
    assert_eq!(
        names(&df),
        ["name", "name_fontColor", "name_fillColor", "n", "n_fontColor", "n_fillColor"]
    );
    let texts = |c: &str| crate::sheet::column_texts(df.column(c).unwrap()).unwrap();
    assert_eq!(texts("name_fontColor"), [Some("FFFF0000".into()), None]);
    assert_eq!(texts("name_fillColor"), [None, None]);
    assert_eq!(texts("n_fontColor"), [None, None]);
    assert_eq!(texts("n_fillColor"), [None, Some("FF00FF00".into())]);
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Int64);
}

#[test]
fn header_option_names_columns() {
    let df = open_header(".csv", "a,b\n1,2\n3,4\n", 0);
    assert_eq!(names(&df), ["column_1", "column_2"]);
    assert_eq!(df.height(), 3);
    let df = open_header(".csv", "a,b\nx,y\n1,2\n", 2);
    assert_eq!(names(&df), ["ax", "by"]);
    assert_eq!(df.column("ax").unwrap().i64().unwrap().to_vec(), [Some(1)]);
    let df = open_header(".usv", "a\u{241f}b\u{241e}1\u{241f}2\u{241e}", 0);
    assert_eq!((names(&df), df.height()), (vec!["column_1".into(), "column_2".into()], 2));
    // no header: columns start where every row has a space before text
    let df = open_header(".fixed", "  1 aaa\n 20 bbb\n", 0);
    assert_eq!(texts(&df, "column_1"), [" 1", "20"]);
}

#[test]
fn xlsx_columns_take_the_type_their_cells_agree_on() {
    use calamine::{Data, ExcelDateTime, ExcelDateTimeType};
    let dt = Data::DateTime(ExcelDateTime::new(45943.5, ExcelDateTimeType::DateTime, false));
    let types = |cells: &[Data]| {
        let refs: Vec<&Data> = cells.iter().collect();
        let c = xlsx_column("c".into(), &refs);
        (c.dtype().to_string(), c.get(0).unwrap().to_string())
    };
    let s = |t: &str| Data::String(t.into());
    assert_eq!(types(&[Data::Int(1), Data::Float(2.0), Data::Empty]), ("i64".into(), "1".into()));
    assert_eq!(types(&[Data::Float(1.5), Data::Int(2)]), ("f64".into(), "1.5".into()));
    assert_eq!(types(&[Data::Bool(true), Data::Empty]), ("bool".into(), "true".into()));
    assert_eq!(types(std::slice::from_ref(&dt)).0, "datetime[ms]");
    assert_eq!(types(&[dt, s("x")]), ("str".into(), "\"2025-10-13 12:00:00\"".into()));
    assert_eq!(types(&[Data::Int(1), s("x")]).0, "str");
    assert_eq!(types(&[Data::Empty]).0, "str");
    let c = xlsx_column(
        "c".into(),
        &[&Data::DateTime(ExcelDateTime::new(45943.5, ExcelDateTimeType::DateTime, false))],
    );
    assert_eq!(c.get(0).unwrap().to_string(), "2025-10-13 12:00:00");
}

/// The table read into memory, after a check that a read through Parquet, with
/// one row at a time, gives the same frame.
fn sqlite_both_ways(db: &Path, table: Option<&str>) -> DataFrame {
    let read = |batch| {
        let (rows, file) = sqlite::read_table(db, table, None, batch).unwrap();
        (rows.collect().unwrap(), file.is_some())
    };
    let (memory, on_disk) = read(100);
    assert!(!on_disk);
    for batch in [1, 2] {
        let (disk, on_disk) = read(batch);
        assert!(on_disk);
        assert_eq!(disk.schema(), memory.schema());
        assert!(disk.equals_missing(&memory), "{disk} {memory}");
    }
    memory
}

/// The type of a column comes from every row, not the first batch, and a view
/// whose values change between two queries still opens.
#[test]
fn sqlite_types_come_from_the_whole_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.sqlite");
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch(
        "CREATE TABLE t (late, whole, blank);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100001)
           INSERT INTO t SELECT i, i, NULL FROM n;
         INSERT INTO t VALUES ('x', 2.5, NULL);
         CREATE VIEW odd AS SELECT CASE WHEN random() % 2 THEN 1 ELSE 'x' END AS v FROM t;",
    )
    .unwrap();
    let (rows, file) = open_sqlite_table(&db, Some("t"), None).unwrap();
    assert!(file.is_some());
    let df = rows.collect().unwrap();
    assert_eq!(df.shape(), (100_002, 3));
    assert_eq!(df.dtypes(), [DataType::String, DataType::Float64, DataType::String]);
    assert_eq!(df.column("late").unwrap().get(100_001).unwrap(), AnyValue::String("x"));
    assert_eq!(df.column("late").unwrap().get(99_999).unwrap(), AnyValue::String("100000"));
    assert_eq!(df.column("whole").unwrap().get(0).unwrap(), AnyValue::Float64(1.0));
    for _ in 0..20 {
        // three rows: the type query and the read often differ
        let (rows, _file) = sqlite::read_table(&db, Some("odd"), Some(3), 1).unwrap();
        assert_eq!(rows.collect().unwrap().height(), 3);
    }
    // `max_rows` is in the query: two rows need no file
    let few = ReadOpts { max_rows: 2, ..ReadOpts::default() };
    let l = open_part_with(&db, SourceKind::Sqlite, "t", &few).unwrap();
    assert!(l._tempfile.is_none());
    assert_eq!(l.lazy.collect().unwrap().height(), 2);
}

#[test]
fn a_cancelled_sqlite_read_stops() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.sqlite");
    let c = rusqlite::Connection::open(&db).unwrap();
    // its first row never comes
    c.execute_batch(
        "CREATE VIEW v AS WITH RECURSIVE n(i) AS
           (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) AS c FROM n;",
    )
    .unwrap();
    let (job, stop) = crate::stop::StopOnDrop::new();
    let (started, wait) = std::sync::mpsc::channel();
    let read = std::thread::spawn(move || {
        started.send(()).unwrap();
        stop.run(|| open_sqlite_table(&db, Some("v"), None).map(drop))
    });
    wait.recv().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!read.is_finished());
    drop(job);
    let err = read.join().unwrap().unwrap_err();
    assert!(err.to_string().contains("interrupted"), "{err}");
}

#[test]
fn sqlite_columns_typed_only_when_every_value_agrees() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.sqlite");
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch(
        "CREATE TABLE t (i INTEGER, r REAL, n NUMERIC, mixed, z TEXT, b BLOB);
         INSERT INTO t VALUES (1, 1.5, 2, 1, '082053', x'00ff');
         INSERT INTO t VALUES (NULL, 2, 2.5, 'two', '7', NULL);",
    )
    .unwrap();
    let df = sqlite_both_ways(&db, None);
    let types: Vec<String> = df.dtypes().iter().map(|d| d.to_string()).collect();
    assert_eq!(types, ["i64", "f64", "f64", "str", "str", "str"]);
    assert_eq!(df.column("z").unwrap().get(0).unwrap(), AnyValue::String("082053"));
    assert_eq!(df.column("b").unwrap().get(0).unwrap(), AnyValue::String("<blob:2 bytes>"));
}

#[test]
fn zero_padded_integers_stay_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.csv");
    std::fs::write(&path, "zip,neg,z,f,n\n082053,-01,0,0.5,10\n1,2,0,1.5,7\n").unwrap();
    let src = open(path.as_os_str(), None).unwrap();
    let df = src.lazy.collect().unwrap();
    let types: Vec<String> = df.dtypes().iter().map(|d| d.to_string()).collect();
    assert_eq!(types, ["str", "str", "i64", "f64", "i64"]);
    assert_eq!(df.column("zip").unwrap().get(0).unwrap(), AnyValue::String("082053"));
}

#[test]
fn sniff_discriminates_formats() {
    assert_eq!(sniff_format(b"PAR1..."), SourceKind::Parquet);
    assert_eq!(sniff_format(b"a,b,c\n1,2,3"), SourceKind::Csv);
    assert_eq!(sniff_format(b"a\tb\tc\n1\t2\t3"), SourceKind::Tsv);
    assert_eq!(sniff_format(b"{\"a\":1}\n"), SourceKind::Jsonl);
    assert_eq!(sniff_format(b"[{\"a\":1}]"), SourceKind::Json);
    assert_eq!(sniff_format(b"ARROW1\0\0"), SourceKind::Arrow);
    assert_eq!(sniff_format(b"PK\x03\x04,,,"), SourceKind::Xlsx);
    assert_eq!(sniff_format(b"SQLite format 3\0,"), SourceKind::Sqlite);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(b"a\tb\n1\t2\n").unwrap();
    let src = open_bytes(gz.finish().unwrap(), "x", None, &ReadOpts::default()).unwrap();
    assert_eq!(src.kind, SourceKind::Tsv);
    assert_eq!(
        open_bytes(b"a,b\n1,2\n".to_vec(), "x", None, &ReadOpts::default()).unwrap().kind,
        SourceKind::Csv
    );
    assert!(matches!(
        open_bytes(Vec::new(), "x", None, &ReadOpts::default()),
        Err(OpenError::EmptyStdin)
    ));
}

#[test]
fn json_extension_reads_arrays_and_json_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.json");
    for (body, kind) in [
        ("\u{feff} [{\"a\":1},{\"a\":2}]", SourceKind::Json),
        ("{\"a\":1}\n{\"a\":2}\n", SourceKind::Jsonl),
    ] {
        std::fs::write(&path, body).unwrap();
        let src = open(path.as_os_str(), None).unwrap();
        assert_eq!(src.kind, kind, "{body:?}");
        assert_eq!(src.lazy.collect().unwrap().shape(), (2, 1), "{body:?}");
    }
}

/// A `.json` holding one pretty-printed object is one row, as VisiData's
/// `json.load` fallback; JSON that doesn't parse fails the open and says where.
#[test]
fn json_object_is_one_row_and_bad_json_fails() {
    let df = open_text(".json", "{\n  \"a\": 1,\n  \"b\": [1, 2]\n}\n");
    assert_eq!(df.shape(), (1, 2), "{df}");
    let mut f = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
    f.write_all(b"{\n  \"a\": 1\n}\n").unwrap();
    assert_eq!(open(f.path().as_os_str(), None).unwrap().kind, SourceKind::Json);
    assert_eq!(df.column("a").unwrap().i64().unwrap().get(0), Some(1));
    for bad in ["{bad", "{\"a\":1,", "hello"] {
        let mut f = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
        f.write_all(bad.as_bytes()).unwrap();
        let e = open(f.path().as_os_str(), None).map(|_| ()).unwrap_err().to_string();
        assert!(e.starts_with("json: "), "{bad:?}: {e}");
        assert!(e.contains("line 1"), "{bad:?}: {e}");
    }
}

#[test]
fn gz_honours_format_override_and_inner_extension() {
    let dir = tempfile::tempdir().unwrap();
    let gz = |name: &str| {
        let p = dir.path().join(name);
        let mut enc = flate2::write::GzEncoder::new(
            std::fs::File::create(&p).unwrap(),
            flate2::Compression::default(),
        );
        enc.write_all(b"a,b\n1,2\n").unwrap();
        enc.finish().unwrap();
        p
    };
    let inner = open(gz("x.csv.GZ").as_os_str(), None).unwrap();
    assert_eq!(inner.lazy.collect().unwrap().shape(), (1, 2));
    let forced = open(gz("data.gz").as_os_str(), Some(SourceKind::Csv)).unwrap();
    assert_eq!(forced.lazy.collect().unwrap().shape(), (1, 2));
}

#[test]
fn parts_dir_and_dates() {
    let dir = tempfile::tempdir().unwrap();
    // sqlite with two tables → listed, each openable
    let db = dir.path().join("two.db");
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("create table a(x); insert into a values (1),(2); create table b(y); insert into b values (9); create view v as select x from a where x > 1;")
        .unwrap();
    drop(c);
    assert_eq!(list_parts(&db, SourceKind::Sqlite).unwrap(), ["a", "b", "v"]);
    let v = open_part(&db, SourceKind::Sqlite, "v").unwrap();
    assert_eq!(v.lazy.collect().unwrap().shape(), (1, 1));
    let b = open_part(&db, SourceKind::Sqlite, "b").unwrap();
    assert_eq!(b.lazy.collect().unwrap().shape(), (1, 1));
    let by_name = open(format!("{}:b", db.display()).as_ref(), None).unwrap();
    assert_eq!(by_name.lazy.collect().unwrap().shape(), (1, 1));
    // a directory is its directory sheet; with -f parquet, one table
    let pq = dir.path().join("pq");
    std::fs::create_dir(&pq).unwrap();
    for i in 0..2 {
        let mut df = df!("v" => [i, i]).unwrap();
        let f = std::fs::File::create(pq.join(format!("{i}.parquet"))).unwrap();
        ParquetWriter::new(f).finish(&mut df).unwrap();
    }
    let src = open(pq.as_os_str(), None).unwrap();
    assert_eq!((src.kind, src.lazy.collect().unwrap().height()), (SourceKind::Dir, 2));
    let src = open(pq.as_os_str(), Some(SourceKind::Parquet)).unwrap();
    assert_eq!(src.lazy.collect().unwrap().height(), 4);
    // ISO dates in CSV arrive as Date
    let csv = dir.path().join("d.csv");
    std::fs::write(&csv, "day\n2024-01-02\n2024-02-03\n").unwrap();
    let df = open(csv.as_os_str(), None).unwrap().lazy.collect().unwrap();
    assert_eq!(df.column("day").unwrap().dtype(), &DataType::Date);
    // chunks continue an existing schema without a header
    let o = ReadOpts::default();
    let first = read_lines(SourceKind::Csv, b"a,b\n1,x\n", &o).unwrap();
    let both = read_more_lines(SourceKind::Csv, &first, b"2,y\n", &o).unwrap();
    assert_eq!(both.shape(), (2, 2));
}

#[test]
fn missing_file_errors_with_path() {
    let err = open(OsStr::new("/no/such/file.csv"), None).err().unwrap();
    assert!(err.to_string().contains("/no/such/file.csv"), "{err}");
}

#[test]
fn opens_a_csv() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, "a,b\n1,2\n3,4").unwrap();
    tmp.flush().unwrap();
    let src = open(tmp.path().as_os_str(), Some(SourceKind::Csv)).unwrap();
    let df = src.lazy.collect().unwrap();
    assert_eq!(df.shape(), (2, 2));
}

fn scan_bytes(bytes: &[u8]) -> DataFrame {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.csv");
    std::fs::write(&p, bytes).unwrap();
    open(p.as_os_str(), None).unwrap().lazy.collect().unwrap()
}

#[test]
fn late_type_change_widens_the_column() {
    let mut csv = String::from("a\n");
    for i in 0..300 {
        csv += &format!("{i}\n");
    }
    csv += "abc\n";
    let df = scan_bytes(csv.as_bytes());
    assert_eq!(df.column("a").unwrap().dtype(), &DataType::String);
    assert_eq!(df.height(), 301);
}

#[test]
fn ragged_rows_and_bad_utf8_still_open() {
    assert_eq!(scan_bytes(b"a,b\n1,2\n3,4,5\n6\n").height(), 3);
    assert_eq!(scan_bytes(b"a,b\n1,caf\xe9\n").height(), 1);
}

#[test]
fn a_long_row_adds_columns_and_keeps_its_fields() {
    // VisiData adds a column per extra field; nothing is dropped
    let df = scan_bytes(b"a,b\n1,2\n3,4,5,6\n7\n");
    let names: Vec<&str> = df.get_column_names().iter().map(|n| n.as_str()).collect();
    assert_eq!(names, ["a", "b", "column_3", "column_4"]);
    let c3 = df.column("column_3").unwrap().cast(&DataType::String).unwrap();
    assert_eq!(c3.str().unwrap().iter().collect::<Vec<_>>(), [None, Some("5"), None]);
    // a separator or a newline inside quotes is no field
    let df = scan_bytes(b"a,b\n\"x,y\",\"p\nq\"\n1,2\n");
    assert_eq!(df.width(), 2);
}

/// B3: the byte pass finds a leading zero in any data row of a checked
/// field, quoted or not; a header, a lone `0` and an unchecked field don't count.
#[test]
fn scan_file_finds_leading_zeros_past_inference() {
    let scan = |bytes: &[u8], header: usize, ints: &[bool]| {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), bytes).unwrap();
        let c = CsvShape {
            sep: b',',
            quote: b'"',
            header,
            skip: 0,
            infer_all: true,
            as_text: false,
            text_quotes: false,
            escape: None,
            double_quote: true,
            null: "",
        };
        let found = scan_file(f.path(), c, ints).unwrap();
        let zero_led = (0..ints.len()).filter(|i| found.zero_led[*i]).collect::<Vec<_>>();
        (found.width, zero_led)
    };
    let all = [true, true, true];
    assert_eq!(scan(b"01,b,c\n1,0,-0\n2,3,4\n", 1, &all), (3, vec![]));
    assert_eq!(scan(b"a,b,c\n1,2,3\n4, -05,\"007\"\n", 1, &all), (3, vec![1, 2]));
    assert_eq!(scan(b"a,b,c\n1,2,3\n4,05,6\n", 1, &[true, false, true]), (3, vec![]));
    assert_eq!(scan(b"01,02\n", 0, &[true, true]), (2, vec![0, 1]));
    assert_eq!(scan(b"a,b\n1,2\n0.5,0x1\n", 1, &[true, true]), (2, vec![]));
    // CRLF, `""` inside quotes, a quoted line break and separator
    assert_eq!(scan(b"a,b\r\n1,\"x\"\"y,z\"\r\n\r\n2,\"p\nq\"\r\n", 1, &[]), (2, vec![]));
    assert_eq!(scan(b"a,b\r\n1,2,3\r\n", 1, &[]), (3, vec![]));
    // every split of `0`,`7` across the 64 KiB read buffer
    for pad in 0..8 {
        // a longer header moves the rows below by `pad` bytes
        let mut text = format!("a{},b\n", "x".repeat(pad)).into_bytes();
        while text.len() < (1 << 16) - 4 {
            text.extend_from_slice(b"1,2\n");
        }
        text.extend_from_slice(b"3,07\n4,5\n");
        assert_eq!(scan(&text, 1, &[true, true]), (2, vec![1]), "pad {pad}");
    }
}

#[test]
fn only_iso_dates_become_dates() {
    let df = scan_bytes(b"n,iso,us,mixed,ts\n1,2024-01-02,7/3/2018,2024-01-02,2024-01-02 03:04:05\n2,2024-01-03,7/4/2018,7/3/2018,2024-01-03 03:04:05\n");
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Int64);
    assert_eq!(df.column("iso").unwrap().dtype(), &DataType::Date);
    assert!(matches!(df.column("ts").unwrap().dtype(), DataType::Datetime(..)));
    assert_eq!(df.column("us").unwrap().dtype(), &DataType::String);
    assert_eq!(df.column("mixed").unwrap().dtype(), &DataType::String);
    assert_eq!(df.column("us").unwrap().str().unwrap().get(0), Some("7/3/2018"));
}

#[test]
fn iso_looking_text_is_a_date_only_when_every_row_parses() {
    let mut csv = String::from("late,bad,both,zone\n");
    for _ in 0..200 {
        csv += ",2024-01-02,2024-01-02,2024-01-02T03:04:05Z\n";
    }
    csv += "2024-01-02,2024-13-45,2024-01-02 03:04:05,2024-01-02T03:04:05Z\n";
    let df = scan_bytes(csv.as_bytes());
    let dtype = |c: &str| df.column(c).unwrap().dtype().clone();
    assert_eq!(dtype("late"), DataType::Date);
    assert_eq!(dtype("bad"), DataType::String);
    assert_eq!(dtype("both"), DataType::String);
    assert!(matches!(dtype("zone"), DataType::Datetime(..)));
}

/// The `key=value` folders above a Parquet or Arrow file are columns.
#[test]
fn partition_folders_are_columns() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("year=2024");
    std::fs::create_dir(&folder).unwrap();
    for name in ["t.parquet", "t.arrow"] {
        let path = folder.join(name);
        crate::sheet::save_frame(df!("id" => [1i64]).unwrap(), &path).unwrap();
        let rows = open(path.as_os_str(), None).unwrap().lazy.collect().unwrap();
        assert_eq!(rows, df!("id" => [1i64], "year" => [2024i64]).unwrap(), "{name}");
    }
}

/// Dates read as text, then parsed (`scan_csv`), give the values of the
/// polars CSV reader's own date parser: seconds, fractions, a zone, nulls.
#[test]
fn csv_dates_match_the_polars_date_parser() {
    let csv = b"d,ts,frac,zone,t,min\n\
        2024-01-02,2024-01-02 03:04:05,2024-01-02 03:04:05.5,2024-01-02T03:04:05Z,2024-01-02T03:04:05,2024-01-02 03:04\n\
        ,2023-12-31 23:59:59,2024-01-02 03:04:05,,2023-12-31T23:59:59,2023-12-31 23:59\n\
        2024-02-29,,2024-01-02 03:04:05.123456,2024-06-30T00:00:00Z,,\n";
    let got = scan_bytes(csv);
    let want = CsvReadOptions::default()
        .map_parse_options(|o| o.with_try_parse_dates(true))
        .into_reader_with_file_handle(io::Cursor::new(csv.to_vec()))
        .finish()
        .unwrap();
    assert!(got.equals_missing(&want), "got {got}\nwant {want}");
}

/// A date column of one plain shape parses with a fixed format; fractions,
/// zones and mixed shapes leave it to Polars' inference.
#[test]
fn iso_format_names_one_plain_shape() {
    let format = |v: &[Option<&str>]| iso_format(&StringChunked::new("v".into(), v));
    assert_eq!(format(&[Some("2024-01-02"), None]), Some("%Y-%m-%d"));
    assert_eq!(format(&[Some("2024-01-02 03:04")]), Some("%Y-%m-%d %H:%M"));
    assert_eq!(format(&[Some("2024-01-02T03:04")]), Some("%Y-%m-%dT%H:%M"));
    assert_eq!(format(&[Some("2024-01-02 03:04:05")]), Some("%Y-%m-%d %H:%M:%S"));
    assert_eq!(format(&[Some("2024-01-02T03:04:05")]), Some("%Y-%m-%dT%H:%M:%S"));
    assert_eq!(format(&[Some("2024-01-02 03:04:05.5")]), None);
    assert_eq!(format(&[Some("2024-01-02T03:04:05Z")]), None);
    assert_eq!(format(&[Some("2024-01-02 03:04:05"), Some("2024-01-02T03:04:05")]), None);
    assert_eq!(format(&[Some("2024-01-02 03:04:05"), Some("2024-01-02 03:04")]), None);
    assert_eq!(format(&[Some("2024-01-02 03-04-05")]), None);
    assert_eq!(format(&[None]), None);
}

#[test]
fn repeated_headers_get_unique_names() {
    let names = ["a", "", "b", "", "a"].map(String::from);
    assert_eq!(
        unique_headers(names.into_iter()),
        ["a", "", "b", "_duplicated_3", "a_duplicated_4"]
    );
}

#[test]
fn a_stray_layout_anywhere_keeps_a_column_text() {
    let mut csv = String::from("late,blank\n");
    for i in 0..1500 {
        csv += &format!("2024-01-{:02},\n", i % 28 + 1);
    }
    csv += "7/3/2018,7/3/2018\n";
    let df = scan_bytes(csv.as_bytes());
    assert_eq!(df.column("late").unwrap().dtype(), &DataType::String);
    assert_eq!(df.column("blank").unwrap().dtype(), &DataType::String);
    assert_eq!(df.height(), 1501);
}

/// S-56 relation 20: `:save` of no rows to `.jsonl` writes an empty
/// file, which opens as an empty sheet.
#[test]
fn empty_jsonl_opens_empty() {
    let t = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    std::fs::write(t.path(), "\n").unwrap();
    let loaded = open(t.path().as_os_str(), None).unwrap();
    assert_eq!(loaded.lazy.collect().unwrap().height(), 0);
}

/// S-56 relation 20: a quoted header with an escaped quote names the
/// column with one quote, as VisiData (Polars kept `""`).
#[test]
fn quoted_header_unescapes_its_quotes() {
    let df = scan_bytes(b"\"q\"\"t\",b\n\"a\"\"b\",1\n");
    let names: Vec<&str> = df.get_column_names().iter().map(|n| n.as_str()).collect();
    assert_eq!(names, ["q\"t", "b"]);
    assert_eq!(df.column("q\"t").unwrap().get(0).unwrap(), AnyValue::String("a\"b"));
}

#[test]
fn each_codec_reads_as_the_plain_file() {
    use codec::tests::{ALL, encode};
    let dir = tempfile::tempdir().unwrap();
    let body = b"a,b\n1,x\n2,y\n";
    let plain = dir.path().join("p.csv");
    std::fs::write(&plain, body).unwrap();
    let want = open(plain.as_os_str(), None).unwrap().lazy.collect().unwrap();
    for (c, ext) in ALL {
        let p = dir.path().join(format!("p.csv.{ext}"));
        std::fs::write(&p, encode(c, body)).unwrap();
        let got = open(p.as_os_str(), None).unwrap().lazy.collect().unwrap();
        assert!(got.equals(&want), "{ext}: {got}");
        // stdin: sniffed by magic
        let src = open_bytes(encode(c, body), "<stdin>", None, &ReadOpts::default()).unwrap();
        assert!(src.lazy.collect().unwrap().equals(&want), "stdin {ext}");
    }
}

/// A tar holding `d/a.csv`, a directory `d/` and `top.csv`.
fn tar_bytes() -> Vec<u8> {
    let mut b = ::tar::Builder::new(Vec::new());
    let mut h = ::tar::Header::new_gnu();
    h.set_entry_type(::tar::EntryType::Directory);
    h.set_size(0);
    h.set_mode(0o755);
    h.set_mtime(1_700_000_000);
    b.append_data(&mut h, "d/", &[][..]).unwrap();
    for (name, body) in [("d/a.csv", &b"x,y\n1,2\n"[..]), ("top.csv", b"z\n3\n4\n")] {
        let mut h = ::tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(1_700_000_000);
        b.append_data(&mut h, name, body).unwrap();
    }
    b.into_inner().unwrap()
}

#[test]
fn tar_in_each_compression_lists_and_opens_members() {
    use codec::tests::{ALL, encode};
    let dir = tempfile::tempdir().unwrap();
    let raw = tar_bytes();
    let mut cases = vec![("t.tar".to_string(), raw.clone())];
    for (c, ext) in ALL {
        cases.push((format!("t.tar.{ext}"), encode(c, &raw)));
    }
    cases.push(("t.tgz".into(), encode(codec::Codec::Gzip, &raw)));
    cases.push(("t.txz".into(), encode(codec::Codec::Xz, &raw)));
    for (name, bytes) in cases {
        let p = dir.path().join(&name);
        std::fs::write(&p, bytes).unwrap();
        let src = open(p.as_os_str(), None).unwrap();
        assert_eq!(src.kind, SourceKind::Zip, "{name}");
        let df = src.lazy.collect().unwrap();
        let col = |c: &str| -> Vec<String> {
            let c = df.column(c).unwrap().cast(&DataType::String).unwrap();
            c.str().unwrap().iter().map(|v| v.unwrap_or("").to_string()).collect()
        };
        assert_eq!(col("filename"), ["d", "a.csv", "top.csv"], "{name}");
        assert_eq!(col("type"), ["directory", "file", "file"], "{name}");
        assert_eq!(col("ext"), ["/", "csv", "csv"], "{name}");
        assert_eq!(col("date_time")[1], "2023-11-14 22:13:20.000", "{name}");
        let m = open_part(&p, SourceKind::Zip, &member_name("d/", "a.csv")).unwrap();
        assert_eq!(m.lazy.collect().unwrap().shape(), (1, 2), "{name}");
        // `file:member` from the command line
        let arg = format!("{}:top.csv", p.display());
        let m = open(OsStr::new(&arg), None).unwrap();
        assert_eq!(m.lazy.collect().unwrap().shape(), (2, 1), "{name}");
    }
}

#[test]
fn zstd_zip_member_and_zip_inside_tar_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut zipped = std::io::Cursor::new(Vec::new());
    {
        let mut z = ::zip::ZipWriter::new(&mut zipped);
        let o = ::zip::write::SimpleFileOptions::default()
            .compression_method(::zip::CompressionMethod::Zstd);
        z.start_file("a.csv", o).unwrap();
        z.write_all(b"x,y\n1,2\n").unwrap();
        z.finish().unwrap();
    }
    let zipped = zipped.into_inner();
    let zp = dir.path().join("z.zip");
    std::fs::write(&zp, &zipped).unwrap();
    let m = open_part(&zp, SourceKind::Zip, "a.csv").unwrap();
    assert_eq!(m.lazy.collect().unwrap().shape(), (1, 2));

    let mut b = ::tar::Builder::new(Vec::new());
    let mut h = ::tar::Header::new_gnu();
    h.set_size(zipped.len() as u64);
    h.set_mode(0o644);
    b.append_data(&mut h, "inner.zip", &zipped[..]).unwrap();
    let tp = dir.path().join("outer.tar");
    std::fs::write(&tp, b.into_inner().unwrap()).unwrap();
    let inner = open_part(&tp, SourceKind::Zip, "inner.zip").unwrap();
    assert_eq!(inner.kind, SourceKind::Zip);
    assert_eq!(inner.display_name, format!("{}:inner.zip", tp.display()));
    let ip = inner.path.clone().unwrap();
    let m = open_part(&ip, SourceKind::Zip, "a.csv").unwrap();
    assert_eq!(m.lazy.collect().unwrap().shape(), (1, 2));
}

#[test]
fn a_postgres_url_error_never_shows_the_password() {
    // port 1: nothing listens, so the open fails without a server
    let e = open(OsStr::new("postgres://ann:pw9x@127.0.0.1:1/db"), None).err().unwrap().to_string();
    assert!(!e.contains("pw9x"), "{e}");
    if cfg!(not(feature = "postgres")) {
        assert!(e.contains("--features postgres"), "{e}");
    }
}

/// Option `regex_skip` (S-69) leaves out matching lines, case ignored, the
/// header line too; empty: none.
#[test]
fn regex_skip_leaves_out_matching_lines() {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"# made by x\na,b\n1,2\n#note\n3,4\nREM 5,6\n").unwrap();
    let skip = |re: &str| ReadOpts { regex_skip: re.into(), ..ReadOpts::default() };
    let loaded = open_with(f.path().as_os_str(), None, &skip("#|rem ")).unwrap();
    assert!(loaded.csv.regex_skipped);
    let df = loaded.lazy.collect().unwrap();
    assert_eq!(df.get_column_names(), ["a", "b"]);
    assert_eq!(df.height(), 2);
    let plain = open(f.path().as_os_str(), None).unwrap();
    assert!(!plain.csv.regex_skipped);
    // `$` ends the line, before `\r\n`
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"a,b\r\n1,2\r\n3,4 -\r\n").unwrap();
    // anchored at the start, as re.match
    let loaded = open_with(f.path().as_os_str(), None, &skip(".* -$"));
    assert_eq!(loaded.unwrap().lazy.collect().unwrap().height(), 1);
}

/// `text` in a tempfile, opened with the load options `o` (S-65 §3.1).
fn open_opts(ext: &str, text: &str, o: ReadOpts) -> DataFrame {
    let mut f = tempfile::Builder::new().suffix(ext).tempfile().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    let l = open_with(f.path().as_os_str(), None, &o).unwrap();
    assert_eq!(l.read, o);
    l.lazy.collect().unwrap()
}

#[test]
fn load_options_shape_the_read() {
    let d = ReadOpts::default();
    let semi = ReadOpts { csv_delimiter: b';', quote: b'\'', ..d.clone() };
    let df = open_opts(".csv", "a;b\n'x;y';2\n", semi);
    assert_eq!((names(&df), texts(&df, "a")), (vec!["a".into(), "b".into()], vec!["x;y".into()]));
    let pipe = ReadOpts { delimiter: b'|', ..d.clone() };
    assert_eq!(names(&open_opts(".tsv", "a|b\n1|2\n", pipe)), ["a", "b"]);
    // skip lines before a two-row header
    let skip = ReadOpts { skip: 2, header: 2, ..d.clone() };
    let df = open_opts(".csv", "junk\nmore junk\nA,B\nx,y\n1,2\n", skip);
    assert_eq!((names(&df), df.height()), (vec!["Ax".into(), "By".into()], 1));
    let few = ReadOpts { max_rows: 2, ..d.clone() };
    assert_eq!(open_opts(".csv", "a\n1\n2\n3\n", few).height(), 2);
    let clean = ReadOpts { clean_names: true, ..d };
    let df = open_opts(".csv", "Unit Price ($),col--2,ok\n1,2,3\n", clean);
    assert_eq!(names(&df), ["Unit_Price", "col_2", "ok"]);
}

#[test]
fn changed_names_only_what_differs_as_set_takes_it() {
    let o = ReadOpts { delimiter: b'|', skip: 1, ..ReadOpts::default() };
    assert_eq!(o.changed(SourceKind::Csv), [("skip", "1".into()), ("delimiter", "|".into())]);
    assert!(ReadOpts::default().changed(SourceKind::Csv).is_empty());
    for (name, v) in
        (ReadOpts { csv_delimiter: b'\t', clean_names: true, ..o }).changed(SourceKind::Csv)
    {
        assert!(crate::options::check(name, &v).is_ok(), "{name} {v}");
    }
}

/// S-106: `changed` leaves out what the kind doesn't read, and an archive
/// keeps what its members read.
#[test]
fn changed_leaves_out_what_the_kind_does_not_read() {
    let o = ReadOpts {
        regex_skip: "#".into(),
        skip_initial_space: false,
        xlsx_meta: true,
        dir_depth: 1,
        dir_hidden: true,
        postgres_schema: "s".into(),
        ..ReadOpts::default()
    };
    let names = |k| o.changed(k).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    assert_eq!(names(SourceKind::Csv), ["regex_skip", "csv_skipinitialspace"]);
    assert_eq!(names(SourceKind::Tsv), ["regex_skip"]);
    assert_eq!(names(SourceKind::Xlsx), ["xlsx_meta_columns"]);
    assert_eq!(names(SourceKind::Dir), ["dir_depth", "dir_hidden"]);
    assert_eq!(names(SourceKind::Postgres), ["postgres_schema"]);
    assert_eq!(names(SourceKind::Parquet), [""; 0]);
    let members = ["regex_skip", "csv_skipinitialspace", "xlsx_meta_columns"];
    assert_eq!(names(SourceKind::Zip), members);
}

/// S-106: the command line applies every read option to the files after it,
/// and the defaults here are those `O` shows.
#[test]
fn read_options_are_load_options_with_the_same_defaults() {
    for (name, default) in ReadOpts::default().all() {
        assert!(crate::options::is_load(name), "{name}");
        assert_eq!(crate::options::find(name).unwrap().default, default, "{name}");
    }
}

/// S-96: a `.json` whose first object is a `FeatureCollection` reads as
/// GeoJSON; a `.json` of JSON Lines stays JSON Lines.
#[test]
fn json_feature_collection_reads_as_geojson() {
    let fc = r#"{"type": "FeatureCollection", "features": [
        {"type": "Feature", "geometry": {"type": "Point", "coordinates": [1, 2]}, "properties": {"a": 1}}]}"#;
    let mut f = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
    f.write_all(fc.as_bytes()).unwrap();
    let src = open(f.path().as_os_str(), None).unwrap();
    assert_eq!(src.kind, SourceKind::GeoJson);
    let geo = src.geo.clone().unwrap();
    assert_eq!(geo.geometry.as_deref(), Some("geometry"));
    assert_eq!(geo.lon_lat, Some(("lon".into(), "lat".into())));
    let df = src.lazy.collect().unwrap();
    assert_eq!(names(&df), ["a", "geometry", "lon", "lat"]);
    assert_eq!(df.column("lon").unwrap().f64().unwrap().get(0), Some(1.0));
    let df = open_text(".json", "{\"type\": \"x\", \"n\": 1}\n{\"type\": \"y\", \"n\": 2}\n");
    assert_eq!(names(&df), ["type", "n"]);
}

/// S-96: features one per line, a `GeometryCollection` gives a row per
/// geometry, `id` only when a feature has one, no `lon`/`lat` without points.
#[test]
fn geojson_reads_sequences_and_collections() {
    let df = open_text(
        ".geojson",
        "{\"type\": \"Feature\", \"id\": \"a\", \"geometry\": null, \"properties\": {\"k\": true}}\n\
         {\"type\": \"GeometryCollection\", \"geometries\": [\
           {\"type\": \"LineString\", \"coordinates\": [[0, 0], [1, 1]]},\
           {\"type\": \"Polygon\", \"coordinates\": [[[0, 0], [1, 0], [0, 1], [0, 0]]]}]}\n",
    );
    assert_eq!(names(&df), ["k", "geometry", "id"]);
    assert_eq!(df.height(), 3);
    assert_eq!(df.column("k").unwrap().dtype(), &DataType::Boolean);
    assert_eq!(texts(&df, "id"), ["a", "-", "-"]); // `texts` shows null as `-`
}

/// S-96: a JSON value that isn't GeoJSON fails, naming its type.
#[test]
fn geojson_refuses_other_json() {
    let mut f = tempfile::Builder::new().suffix(".geojson").tempfile().unwrap();
    f.write_all(br#"{"type": "Topology"}"#).unwrap();
    let e = open(f.path().as_os_str(), None).err().unwrap().to_string();
    assert!(e.contains("not a GeoJSON object") && e.contains("Topology"), "{e}");
}

/// Types come from every row of a small CSV, though Polars infers from the
/// first `CSV_INFER_ROWS`: a later value changes the column's type as
/// Polars' whole-file inference would.
#[test]
fn csv_types_come_from_every_row() {
    let n = CSV_INFER_ROWS + 10;
    let mut text = String::from("i,f,s,b,late\n");
    for k in 0..n {
        text += &format!("{k},{k},{k},true,\n");
    }
    text += "1,2.5,x,false,7\n";
    let df = open_text(".csv", &text);
    let types: Vec<String> = df.dtypes().iter().map(ToString::to_string).collect();
    assert_eq!(types, ["i64", "f64", "str", "bool", "i64"]);
    assert_eq!(df.height(), n + 1);
}

/// `inferred_type`'s patterns are Polars' `INTEGER_RE` and `FLOAT_RE`.
#[test]
fn inference_patterns_match_polars() {
    let float =
        regex::Regex::new(r"^[-+]?((\d*\.\d+)([eE][-+]?\d+)?|inf|NaN|(\d+)[eE][-+]?\d+|\d+\.)$")
            .unwrap();
    let int = regex::Regex::new(r"^-?(\d+)$").unwrap();
    let cases = [
        "0", "-1", "+1", "12", "1.", ".5", "-.5", "1.5", "1e5", "1E-5", "1.5e+3", "e5", ".", "-",
        "+", "", "inf", "-inf", "NaN", "nan", "1.5.2", "1e", "1e+", "--1", "1 ", " 1", "0x1F",
        "1_000", "١",
    ];
    for c in cases {
        let ascii = c.is_ascii();
        assert_eq!(is_float_text(c), ascii && float.is_match(c), "float {c:?}");
        assert_eq!(is_int_text(c), ascii && int.is_match(c), "int {c:?}");
    }
    let col = |v: &[&str]| StringChunked::from_iter_values("v".into(), v.iter().copied());
    assert_eq!(inferred_type(&col(&["1", "2"])), Some(DataType::Int64));
    assert_eq!(inferred_type(&col(&["1", "2.5"])), Some(DataType::Float64));
    assert_eq!(inferred_type(&col(&["TRUE", "false"])), Some(DataType::Boolean));
    assert_eq!(inferred_type(&col(&["true", "1"])), Some(DataType::String));
    assert_eq!(inferred_type(&col(&["99999999999999999999"])), Some(DataType::Int128));
    assert_eq!(inferred_type(&col(&[])), None);
}

/// The byte checks of ISO dates: `all_iso` is its old regex with ASCII
/// digits; `iso_in_range` passes only real dates and times, so a column
/// with an impossible date still goes through the parse and stays text.
#[test]
fn iso_checks_take_real_dates_only() {
    let col = |v: &[&str]| StringChunked::from_iter_values("v".into(), v.iter().copied());
    assert!(all_iso(&col(&["2024-01-31", "2024-01-31 x", "2024-01-31T09:30"])));
    for bad in ["2024-01-31x", "2024-1-31", "24-01-31", "٢٠٢٤-01-31"] {
        assert!(!all_iso(&col(&[bad])), "{bad}");
    }
    for good in ["2024-02-29", "2023-12-31 23:59", "2024-01-01T23:59:59"] {
        assert!(iso_in_range(good), "{good}");
    }
    for bad in ["2023-02-29", "2024-13-01", "2024-04-31", "2024-01-01 24:00", "0000-01-01"] {
        assert!(!iso_in_range(bad), "{bad}");
    }
    let df = open_text(".csv", "d\n2024-01-31\n2024-02-30\n");
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::String);
    let df = open_text(".csv", "d\n2024-01-31\n2024-02-29\n");
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::Date);
}

proptest::proptest! {
    /// A parallel scan in small chunks finds what one pass finds: quoted line
    /// breaks and separators, `""`, CRLF, leading zeros, ragged rows. With a
    /// stray quote it gives up, and one pass runs instead. The blank lines
    /// of its chunks join to what one pass finds.
    #[test]
    fn a_parallel_scan_matches_one_pass(
        rows in proptest::collection::vec(
            proptest::collection::vec(
                proptest::sample::select(vec![
                    "1", "07", "-0", "x", "", "\"a,b\"", "\"p\nq\"", "\"x\"\"y\"", "\"\n\n\"", "0", "a\"b", "\"x\"y",
                ]),
                1..5,
            ),
            0..40,
        ),
        crlf in proptest::bool::ANY,
        header in 0usize..2,
        threads in 2usize..9,
    ) {
        let end = if crlf { "\r\n" } else { "\n" };
        let text: String = rows.iter().map(|r| r.join(",") + end).collect();
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), &text).unwrap();
        let c = CsvShape { sep: b',', quote: b'"', header, skip: 0, infer_all: true, as_text: false, text_quotes: false, escape: None, double_quote: true, null: "" };
        let ints = [true, true, true, true];
        let one = scan_lines(std::io::BufReader::new(std::fs::File::open(f.path()).unwrap()), c, &ints).unwrap();
        match scan_parallel(f.path(), c, &ints, threads).unwrap() {
            Some(par) => {
                proptest::prop_assert_eq!(par.blank_lines, one.blank_lines);
                proptest::prop_assert_eq!(par.trailing_blanks, one.trailing_blanks);
                proptest::prop_assert!(!one.stray);
                proptest::prop_assert_eq!(par.width, one.width);
                proptest::prop_assert_eq!(par.zero_led, one.zero_led);
            }
            // the header line may outrun a tiny first chunk
            None => proptest::prop_assert!(one.stray || header > 0),
        }
    }
}

/// A key or a type that first shows past Polars' 100 inferred rows.
#[test]
fn jsonl_types_come_from_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.jsonl");
    let text: String = (0..300).map(|i| format!("{{\"a\":{i}}}\n")).collect();
    std::fs::write(&p, text + "{\"a\":1.5,\"late\":\"x\"}\n").unwrap();
    let df = open(p.as_os_str(), None).unwrap().lazy.collect().unwrap();
    assert_eq!(df.shape(), (301, 2));
    assert_eq!(df.column("a").unwrap().dtype(), &DataType::Float64);
    assert_eq!(df.column("late").unwrap().get(300).unwrap(), AnyValue::String("x"));
}

/// SQLite NULL is null, an empty text stays text.
#[test]
fn sqlite_null_is_not_empty_text() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.sqlite");
    let conn = rusqlite::Connection::open(&p).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (s TEXT, u TEXT); INSERT INTO t VALUES (NULL, 'a'), ('', 'b');",
    )
    .unwrap();
    let df = sqlite_both_ways(&p, Some("t"));
    let s = df.column("s").unwrap().str().unwrap().clone();
    assert_eq!(s.iter().collect::<Vec<_>>(), [None, Some("")]);
    conn.execute_batch("CREATE VIEW v(x, X2) AS SELECT s, u FROM t").unwrap();
    assert_eq!(sqlite_both_ways(&p, Some("v")).width(), 2);
}

/// Quotes that Polars misreads open as Python's `csv` (so VisiData) reads
/// them: each `want` is `csv.reader(…, skipinitialspace=True)`'s rows, with
/// short rows padded.
#[test]
fn csv_irregular_quotes_read_as_python_csv() {
    for (text, want) in [
        ("a,b\n1,\"X\"\t\n2,Y\n", "1|X\t/2|Y"),
        ("a,b\n1,\"X\"Z\n2,Y\n", "1|XZ/2|Y"),
        ("a,b\n1,\"X\"\0\n2,Y\n", "1|X\0/2|Y"),
        ("a,b,c\n1,\"X\" \"Y\"\n2,Y,Z\n", "1|X \"Y\"|/2|Y|Z"),
        ("a,b,c\n1,\"X\" ,3\n2,Y,Z\n", "1|X |3/2|Y|Z"),
        ("a,b\n1,X\"\n2,Y\n", "1|X\"/2|Y"),
        ("a,b,c\n1,in \"un,x\" q\n2,Y,Z\n", "1|in \"un|x\" q/2|Y|Z"),
        ("a,b\n1, \"X, Y\"\n2,Y\n", "1|X, Y/2|Y"),
        ("a,b\n1, \"X\"\n2,Y\n", "1|X/2|Y"),
        ("a,b\n1,\"X\n2,Y\n", "1|X\n2,Y\n"),
        // CRLF ends the line, not the field; the quoted break stays
        ("a,b\r\n1,\"X\"Z\r\n2,\"p\r\nq\"\r\n", "1|XZ/2|p\r\nq"),
        // `""` is a quote inside the field, before and after the odd text
        ("a,b\n1,\"x\"\"y\"z\n2,\"\"Z\n", "1|x\"yz/2|Z"),
    ] {
        let df = open_text(".csv", text);
        let cell = |c: &Column, i| any_string(&c.get(i).unwrap());
        let rows: Vec<String> = (0..df.height())
            .map(|i| df.columns().iter().map(|c| cell(c, i)).collect::<Vec<_>>().join("|"))
            .collect();
        assert_eq!(rows.join("/"), want, "{text:?}");
    }
    let requoted = |text: &str| {
        let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
        f.write_all(text.as_bytes()).unwrap();
        open(f.path().as_os_str(), None).unwrap().csv.requoted
    };
    assert!(requoted("a\n5\"\n"));
    // Polars reads these right: no copy
    for text in ["a,b\n1,\"X\"\r\n2,Y\r\n", "a\nin \"un\" q\n", "a\n\"x\"\"y\"\n", "a\n\"\"\n1"] {
        assert!(!requoted(text), "{text:?}");
    }
}

/// VisiData splits a tsv on tabs and line breaks alone.
#[test]
fn tsv_quotes_are_text() {
    for (text, want) in [
        ("a\tb\n\"abc\t1\nx\t2\n", "\"abc|1/x|2"),
        ("a\tb\n\"abc\t1\nx\t2\n5\" pipe\t3\n", "\"abc|1/x|2/5\" pipe|3"),
        ("a\tb\n5\"\t1\n\"X\"Z\t2\n", "5\"|1/\"X\"Z|2"),
        ("a\tb\n\"X\"\t1\n\"q\"\"t\"\t2\n", "\"X\"|1/\"q\"\"t\"|2"),
        ("a\tb\n\"X\t1\nY\"\t2\n", "\"X|1/Y\"|2"),
        ("a\tb\r\n\"abc\t1\r\nx\t2\r\n", "\"abc|1/x|2"),
    ] {
        let df = open_text(".tsv", text);
        let rows: Vec<String> = (0..df.height())
            .map(|i| {
                let cells = df.columns().iter().map(|c| any_string(&c.get(i).unwrap()));
                cells.collect::<Vec<_>>().join("|")
            })
            .collect();
        assert_eq!(rows.join("/"), want, "{text:?}");
    }
    let names = |header: &str| {
        let df = open_text(".tsv", &format!("{header}\n1\t2\n"));
        df.get_column_names().iter().map(|n| n.as_str()).collect::<Vec<_>>().join("|")
    };
    assert_eq!(names("\"a\"\t\"q\"\"t\""), "\"a\"|\"q\"\"t\"");
}

/// The rows of `df`: cells joined by `|`, rows by `/`; a null is `~`.
fn cells(df: &DataFrame) -> String {
    let cell = |v: AnyValue| if v.is_null() { "~".into() } else { any_string(&v) };
    let row = |i| df.columns().iter().map(|c| cell(c.get(i).unwrap())).collect::<Vec<_>>();
    (0..df.height()).map(|i| row(i).join("|")).collect::<Vec<_>>().join("/")
}

/// `bytes` in a file with extension `ext`, opened with `o`.
fn try_bytes(ext: &str, bytes: &[u8], o: &ReadOpts) -> Result<LoadedSource, OpenError> {
    let f = tempfile::Builder::new().suffix(ext).tempfile().unwrap();
    std::fs::write(f.path(), bytes).unwrap();
    let mut l = open_with(f.path().as_os_str(), None, o)?;
    l.lazy = l.lazy.collect()?.lazy();
    Ok(l)
}

fn utf16(text: &str, big: bool) -> Vec<u8> {
    let unit = |u: u16| if big { u.to_be_bytes() } else { u.to_le_bytes() };
    text.encode_utf16().flat_map(unit).collect()
}

/// S-98: a text file in another encoding reads as its UTF-8 twin, plain,
/// compressed and piped.
#[test]
fn encodings_read_as_the_utf8_twin() {
    let files = |word: &str| {
        [
            (".csv", format!("name,n\n{word},1\n\"{word}, x\",2\n")),
            (".tsv", format!("name\tn\n{word}\t1\n")),
            (".json", format!("[{{\"name\":\"{word}\"}}]")),
            (".jsonl", format!("{{\"name\":\"{word}\"}}\n")),
            (".yaml", format!("name: {word}\n")),
            (".toml", format!("name = \"{word}\"\n")),
            (".xml", format!("<a>{word}</a>")),
            (".txt", format!("{word}\n")),
        ]
    };
    for (name, word) in [
        ("latin-1", "café"),
        ("cp1252", "10 €"),
        ("shift_jis", "日本ソ"), // ソ ends in the byte of a backslash
        ("utf-16le", "日本 café"),
        ("utf-16be", "日本 café"),
    ] {
        let encoding = encoding_named(name).unwrap();
        let o = ReadOpts { encoding, ..ReadOpts::default() };
        for (ext, text) in files(word) {
            let bytes = match name {
                "utf-16le" => utf16(&text, false),
                "utf-16be" => utf16(&text, true),
                _ => encoding.encode(&text).0.into_owned(),
            };
            let want = open_text(ext, &text);
            let l = try_bytes(ext, &bytes, &o).unwrap();
            assert_eq!(l.read, o);
            assert!(l.lazy.collect().unwrap().equals_missing(&want), "{name} {ext}");
            let gz = codec::tests::encode(codec::Codec::Gzip, &bytes);
            let l = try_bytes(&format!("{ext}.gz"), &gz, &o).unwrap();
            assert!(l.lazy.collect().unwrap().equals_missing(&want), "{name} {ext}.gz");
            if [".csv", ".tsv", ".json", ".jsonl"].contains(&ext) {
                let l = open_stream(&bytes[..], "<stdin>", None, &o).unwrap().unwrap();
                assert_eq!((l.path.is_none(), &l.display_name[..]), (true, "<stdin>"));
                assert!(l.lazy.collect().unwrap().equals_missing(&want), "{name} piped {ext}");
            }
        }
    }
}

/// A UTF-16 byte order mark needs no option, and the source keeps the
/// encoding it was read in.
#[test]
fn a_utf16_mark_sets_the_encoding() {
    for big in [false, true] {
        let bytes = utf16("\u{feff}a,b\nç,1\n", big);
        let l = try_bytes(".csv", &bytes, &ReadOpts::default()).unwrap();
        let name = if big { "utf-16be" } else { "utf-16le" };
        assert_eq!(l.read.changed(l.kind), [("encoding", name.into())]);
        let df = l.lazy.collect().unwrap();
        assert_eq!((names(&df), cells(&df)), (vec!["a".into(), "b".into()], "ç|1".into()));
        let l = open_stream(&bytes[..], "-", None, &ReadOpts::default()).unwrap().unwrap();
        assert_eq!(cells(&l.lazy.collect().unwrap()), "ç|1");
    }
}

#[test]
fn encoding_errors_replace_or_fail() {
    let strict = ReadOpts { strict: true, ..ReadOpts::default() };
    for (ext, bytes) in [
        (".csv", &b"a\nok\ncaf\xe9\n"[..]),
        (".json", b"[{\"a\":\"ok\"},\n\n{\"a\":\"caf\xe9\"}]"),
        (".jsonl", b"{\"a\":\"ok\"}\n\n{\"a\":\"caf\xe9\"}\n"),
        (".yaml", b"- a: ok\n\n- a: caf\xe9\n"),
        (".txt", b"\n\ncaf\xe9\n"),
    ] {
        let l = try_bytes(ext, bytes, &ReadOpts::default()).unwrap();
        let shown = cells(&l.lazy.collect().unwrap());
        assert!(shown.ends_with("caf\u{fffd}"), "{ext} {shown}");
        let e = try_bytes(ext, bytes, &strict).err().unwrap().to_string();
        assert_eq!(e, "line 3 is not UTF-8 text; option encoding names another", "{ext}");
    }
    assert!(try_bytes(".csv", "a\nçé\n".as_bytes(), &strict).is_ok());
}

/// Each `want` is what Python's `csv.reader` gives with these options.
#[test]
fn csv_quote_options_read_as_python_csv() {
    let d = ReadOpts::default;
    let esc = || ReadOpts { escape: Some(b'\\'), ..d() };
    let single = || ReadOpts { double_quote: false, ..d() };
    let none = || ReadOpts { text_quotes: true, ..d() };
    for (o, line, want) in [
        (esc(), r#""x\"y",1"#, r#"x"y|1"#),
        (esc(), r"x\,y,1", "x,y|1"),
        (esc(), r#"a\"b,1"#, r#"a"b|1"#),
        (esc(), r#""a""b",1"#, r#"a"b|1"#),
        (ReadOpts { escape: Some(b'\\'), ..single() }, r#""x\"y",1"#, r#"x"y|1"#),
        (single(), r#""x""y",1"#, r#"x"y"|1"#),
        (none(), r#""x""y",1"#, r#""x""y"|1"#),
        (none(), "\"x,1\ny,2", "\"x|1/y|2"),
    ] {
        // a blank line is no row
        let df = open_opts(".csv", &format!("a,b\n{line}\n\nz,3\n\n"), o.clone());
        assert_eq!(cells(&df), format!("{want}/z|3"), "{line} {o:?}");
        assert_eq!(df.dtypes()[1], DataType::Int64, "{line}");
        let tsv = open_opts(".tsv", "a\tb\n\\x\t1\n", o);
        assert_eq!(cells(&tsv), "\\x|1", "csv only");
    }
}

/// S-98: `null_value` is a null of the column's type, not text.
#[test]
fn null_value_reads_as_null() {
    let na = |v: &str| ReadOpts { null_value: v.into(), ..ReadOpts::default() };
    let df = open_opts(".csv", "n,NA,d\n1,NA,2024-01-31\nNA,x,NA\n\"NA\",NAN,\n", na("NA"));
    assert_eq!(names(&df), ["n", "NA", "d"]);
    assert_eq!(df.dtypes(), [DataType::Int64, DataType::String, DataType::Date]);
    assert_eq!(cells(&df), "1|~|2024-01-31/~|x|~/~|NAN|~");
    assert_eq!(cells(&open_opts(".tsv", "a\tb\n-\t1\n-5\t-\n", na("-"))), "~|1/-5|~");
    // a row of nulls stays; a blank line is no row
    assert_eq!(cells(&open_opts(".csv", "a,b\n1,2\n\nNA,NA\n\n", na("NA"))), "1|2/~|~");
    assert_eq!(cells(&open_opts(".csv", "a\n1\nNA\n", na("NA"))), "1/~");
    let json = "[{\"a\":\"-\",\"b\":1},{\"a\":\"x\",\"b\":2}]";
    assert_eq!(cells(&open_opts(".json", json, na("-"))), "~|1/x|2");
    let two = ReadOpts { header: 2, ..na("NA") };
    assert_eq!(cells(&open_opts(".csv", "a,b\nx,y\nNA,1\n", two)), "~|1");
}

/// Stdin takes the load options, as a file does.
#[test]
fn a_pipe_takes_the_load_options() {
    let d = ReadOpts::default;
    for (o, text, want) in [
        (ReadOpts { csv_delimiter: b';', ..d() }, "a;b\n1;2\n", "1|2"),
        (ReadOpts { header: 0, ..d() }, "a,b\nc,d\n", "a|b/c|d"),
        (ReadOpts { skip: 1, ..d() }, "junk\na,b\n1,2\n", "1|2"),
        (ReadOpts { quote: b'\'', ..d() }, "a,b\n'x,y',2\n", "x,y|2"),
        (ReadOpts { text_quotes: true, ..d() }, "a,b\n\"x,2\n", "\"x|2"),
    ] {
        let l = open_stream(text.as_bytes(), "<stdin>", None, &o).unwrap().unwrap();
        assert_eq!(cells(&l.lazy.collect().unwrap()), want, "{text:?}");
    }
}
