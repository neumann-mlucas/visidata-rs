//! Saving: formats, nested cells, failures that keep the old file, modes, links.

use super::*;

#[test]
fn write_df_roundtrip_csv_parquet_tsv() {
    let mut df = df!(
        "a" => [1i64, 2, 3],
        "b" => ["x", "y", "z"],
    )
    .unwrap();
    for (ext, want_sep) in
        [("csv", b','), ("tsv", b'\t'), ("parquet", 0u8), ("json", 0), ("jsonl", 0)]
    {
        let path = tempfile::NamedTempFile::new().unwrap().path().with_extension(ext);
        write_df_by_extension(&mut df, &path).unwrap();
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
fn write_df_text_formats_save_nested_cells_as_json() {
    let path = tempfile::NamedTempFile::new().unwrap().path().with_extension("csv");
    let loaded = reader::open("tests/vd_local/data/nested.jsonl".as_ref(), None).unwrap();
    let mut df = loaded.lazy.collect().unwrap();
    write_df_by_extension(&mut df, &path).unwrap();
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
    let mut df = df!("x" => [Some(1.5), None, Some(2.0)]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.csv");
    write_df_by_extension(&mut df, &path).unwrap();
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
fn write_df_unknown_extension_errors() {
    let mut df = df!("a" => [1i64]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.xyz");
    std::fs::write(&path, b"keep me").unwrap();
    let err = write_df_by_extension(&mut df, &path).unwrap_err();
    assert!(err.to_string().contains("unknown extension"));
    assert_eq!(std::fs::read(&path).unwrap(), b"keep me"); // not truncated
}

#[test]
fn failed_save_keeps_the_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("keep.csv");
    std::fs::write(&p, "precious\n").unwrap();
    let list = Series::new("l".into(), [b"ab".as_slice()]); // CSV can't write binary
    let mut df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(write_df_by_extension(&mut df, &p).is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "precious\n");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temp left");
    let mut ok = df!("a" => [1, 2]).unwrap();
    write_df_by_extension(&mut ok, &p).unwrap();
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
    let mut df = df!("a" => [1]).unwrap();
    write_df_by_extension(&mut df, &p).unwrap();
    let got = std::fs::metadata(&p).unwrap().permissions().mode();
    assert_eq!(got & 0o777, 0o664);
    std::fs::set_permissions(&p, mode(0o444)).unwrap();
    if !std::fs::OpenOptions::new().write(true).open(&p).is_ok() {
        assert!(write_df_by_extension(&mut df, &p).is_err());
    } // root ignores modes
}

#[test]
fn failed_save_to_a_new_path_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("new.csv");
    let list = Series::new("l".into(), [b"ab".as_slice()]); // CSV can't write binary
    let mut df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(write_df_by_extension(&mut df, &p).is_err());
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
    let mut df = DataFrame::new_infer_height(vec![list.into_series().into()]).unwrap();
    assert!(write_df_by_extension(&mut df, &link).is_err());
    assert!(std::fs::symlink_metadata(&link).is_ok());
    assert!(!dir.path().join("later.csv").exists());
}

/// Every column hidden: the save fails and the old file keeps its bytes.
#[test]
fn a_frame_of_no_columns_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.csv");
    std::fs::write(&path, "a\n1\n").unwrap();
    let mut df = df!("a" => [1i64]).unwrap().select(Vec::<&str>::new()).unwrap();
    let e = write_df_by_extension(&mut df, &path).unwrap_err().to_string();
    assert!(e.contains("every column is hidden"), "{e}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n1\n");
}

/// B7: a whole float saves as `4`, so a float column keeps its text.
#[test]
fn text_formats_write_whole_floats_short() {
    let mut df = df!("f" => [Some(4.0f64), Some(4.5), None, Some(1e20), Some(-0.0), Some(f64::NAN)], "i" => [1i64, 2, 3, 4, 5, 6]).unwrap();
    let mut out = Vec::new();
    super::super::write::write_df(&mut df, &mut out, Some("csv")).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "f,i\n4,1\n4.5,2\n,3\n1e+20,4\n-0,5\nNaN,6\n");
}
