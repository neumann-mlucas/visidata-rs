//! `:tail`: following files as they grow.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn tail_follow_and_row_diff() {
    use std::io::Write;
    let mut h = Harness::new(3).await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.jsonl");
    std::fs::write(&p, "{\"a\":1}\n{\"a\":2}\n").unwrap();
    h.ex(&format!("tail {} -f", p.display())).await;
    h.keys("G").await;
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    writeln!(f, "{{\"a\":3}}\n{{\"a\":4}}").unwrap();
    drop(f);
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).contains("row 4/4"), "{}", title(&h)); // followed to the new bottom

    h.keys("q").await;
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "id,name,grp,amt\n1,name_1,1,1.5\n2,CHANGED,2,3.0\n99,x,0,0\n").unwrap();
    h.ex(&format!("diff {} id", other.display())).await;
    // id 2 changed, id 3 only_a, id 99 only_b; id 1 identical → hidden
    assert!(title(&h).contains("o.csv") && title(&h).contains("row 1/3"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn diff_uses_plugin_loader_and_tail_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let ml = dir.path().join("other.ml");
    std::fs::write(&ml, "opaque").unwrap();
    std::fs::write(dir.path().join("other.csv"), "id,name,grp,amt\n1,name_1,1,1.5\n").unwrap();
    // loader "converts" x.ml by pointing at its sibling x.csv
    let lua = r#"vd.register_loader { extensions = "ml",
        open = function(p) return (p:gsub("%.ml$", ".csv")) end }"#;
    let mut h = Harness::new(2).await;
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source(lua).unwrap());
    h.ex(&format!("diff {} id", ml.display())).await;
    assert!(
        title(&h).contains("other.ml") && title(&h).contains(" › rowdiff(id)"),
        "{}",
        h.screen()
    );
    h.prompt("q :", &format!("tail {}", ml.display())).await;
    assert!(status(&h).contains("can't follow"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_on_parquet_directory_picks_up_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let write = |i: i64| {
        let mut df = df!("v" => [i, i]).unwrap();
        let f = std::fs::File::create(dir.path().join(format!("{i}.parquet"))).unwrap();
        ParquetWriter::new(f).finish(&mut df).unwrap();
    };
    write(1);
    let mut h = Harness::new(1).await;
    h.ex(&format!("tail {}", dir.path().display())).await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    write(2);
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).ends_with("/4"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_keeps_edits_when_rows_arrive_and_undo_keeps_rows() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "a,b\n1,2\n").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    h.prompt("^", "renamed").await;
    h.ex("derive c = renamed + 1").await;
    std::fs::write(&f, "a,b\n1,2\n3,4\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    assert_eq!(h.app.toast, None);
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    assert!(h.screen().contains("renamed"), "{}", h.screen());
    h.keys("U").await; // undo derive: the new row stays
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    assert!(!h.screen().contains(" c "), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_of_gz_survives_a_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv.gz");
    let gz = |rows: &str| {
        let file = std::fs::File::create(&f).unwrap();
        let mut e = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        e.write_all(rows.as_bytes()).unwrap();
        e.finish().unwrap();
    };
    gz("a\n1\n");
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    gz("a\n1\n2\n");
    h.app.on_tail_tick();
    h.pump().await;
    assert_eq!(h.app.toast, None);
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_shows_an_unterminated_last_line() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "a\n1\n2").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    std::fs::write(&f, "a\n1\n23\n4").unwrap(); // the partial row grew, then a new one
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    assert!(h.screen().contains("23"), "{}", h.screen());

    let g = dir.path().join("u.csv");
    std::fs::write(&g, "a,b").unwrap(); // header only, no newline
    tail_sheet(&mut h, &g).await;
    assert_eq!(h.app.toast, None);
    std::fs::write(&g, "a,b\n1,2\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).contains("row 1/1"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_of_a_lone_single_column_header_gains_no_phantom_row() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "a").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    std::fs::write(&f, "a\n1\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).contains("row 1/1"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_reads_iso_dates_like_a_plain_open() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "d,u\n2024-01-02,7/3/2018\n").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    std::fs::write(&f, "d,u\n2024-01-02,7/3/2018\n2024-01-03,7/4/2018\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2);
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::Date);
    assert_eq!(df.column("u").unwrap().dtype(), &DataType::String);
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_turns_a_date_column_to_text_when_an_ambiguous_date_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "d\n2024-01-02\n").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    std::fs::write(&f, "d\n2024-01-02\n7/3/2018\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::String);
    assert_eq!(df.column("d").unwrap().str().unwrap().get(1), Some("7/3/2018"));
}

#[tokio::test(flavor = "multi_thread")]
async fn tail_learns_types_from_the_first_rows_after_a_bare_header() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.csv");
    std::fs::write(&f, "d,n\n").unwrap();
    let mut h = csv(b"x\n1\n").await;
    tail_sheet(&mut h, &f).await;
    std::fs::write(&f, "d,n\n2024-01-02,5\n").unwrap();
    h.app.on_tail_tick();
    h.pump().await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.column("d").unwrap().dtype(), &DataType::Date);
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Int64);
}

/// New lines are read as an open of the whole file reads them: its options,
/// blank lines, a leading zero, a wider row, a JSON key that comes late.
#[tokio::test(flavor = "multi_thread")]
async fn tail_reads_new_lines_as_an_open_does() {
    let dir = tempfile::tempdir().unwrap();
    let grow: [(&str, &[&str]); 4] = [
        (
            "semi.csv",
            &["# made by x\na;b\n1;'p;q'\n", "2;' r'\n\n", "\n\n3;s\n", "007;t\n", "1;2;3\n"],
        ),
        ("t.tsv", &["# made by x\na\tb\n1\t x\n", "2\t y\n", "3\tz"]),
        ("one.csv", &["# made by x\na\n1\n", "\n2\n", "2.5\n"]),
        (
            "k.jsonl",
            &["{\"a\":1}\n", "{\"a\":2,\"b\":\"x\"}\n", "# note\n\n{\"a\":2.5}\n", "oops\n"],
        ),
    ];
    for (name, parts) in grow {
        let f = dir.path().join(name);
        let mut h = csv(b"x\n1\n").await;
        h.ex("set skip 1").await;
        if name == "semi.csv" {
            h.ex("set csv_delimiter ;").await;
            h.ex("set csv_quotechar '").await;
        }
        let mut text = parts[0].to_string();
        std::fs::write(&f, &text).unwrap();
        tail_sheet(&mut h, &f).await;
        for part in &parts[1..] {
            text += part;
            std::fs::write(&f, &text).unwrap();
            h.app.on_tail_tick();
            h.pump().await;
            assert_eq!(h.app.toast, None, "{name}");
            let tailed = h.app.sheets.active().view_plan().collect().unwrap();
            let read = h.app.sheets.active().source.read.clone();
            let opened = crate::reader::open_with(f.as_os_str(), None, &read).unwrap();
            let opened = opened.lazy.collect().unwrap();
            assert!(tailed.equals_missing(&opened), "{name} + {part:?}: {tailed} {opened}");
            assert_eq!(tailed.schema(), opened.schema(), "{name} + {part:?}");
        }
    }
}

/// S-98: a tail reads the lines it adds with the load options the file was
/// opened with, and refuses UTF-16.
#[tokio::test(flavor = "multi_thread")]
async fn a_tail_keeps_the_text_options() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("l.csv");
    let mut h = csv(b"x\n1\n").await;
    for set in ["encoding latin-1", "null_value NA", "csv_escapechar \\"] {
        h.ex(&format!("set {set}")).await;
    }
    let mut bytes = b"a,n\ncaf\xe9,1\n".to_vec();
    std::fs::write(&f, &bytes).unwrap();
    tail_sheet(&mut h, &f).await;
    for part in [&b"NA,2\n"[..], b"\xe9\\,t\xe9,NA\n"] {
        bytes.extend_from_slice(part);
        std::fs::write(&f, &bytes).unwrap();
        h.app.on_tail_tick();
        h.pump().await;
        assert_eq!(h.app.toast, None);
    }
    assert_eq!(view_csv(&h), "a,n\ncafé,1\n,2\n\"é,té\",\n");
    h.ex("set encoding utf-8").await;
    let wide = dir.path().join("w.csv");
    std::fs::write(&wide, b"\xff\xfea\0\n\x001\0\n\0").unwrap();
    h.ex(&format!("tail {}", wide.display())).await;
    assert!(status(&h).contains("can't follow UTF-16LE text"), "{}", status(&h));
}

/// S-39 B: a loader with `poll` is a live sheet. Each tick adds its rows,
/// widens a column's type, follows the bottom, and keeps `source_max_rows`.
#[tokio::test(flavor = "multi_thread")]
async fn lua_source_polls_rows_in_and_caps_them() {
    let dir = tempfile::tempdir().unwrap();
    let feed = dir.path().join("x.feed");
    std::fs::write(&feed, "").unwrap();
    let lua = r#"vd.option("source_max_rows", "3")
      local batches = { { {2, "b"}, {3, "c"} }, false, { {4.5, "d"} }, "oops" }
      local n = 0
      vd.register_loader { name = "feed", extensions = "feed", open = function(p)
        return { columns = {"n", "s"}, rows = { {1, "a"} }, poll = function()
          n = n + 1
          local b = batches[n]
          if b == false then return nil end
          return b
        end }
      end }"#;
    let mut h = Harness::new(1).await;
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source(lua).unwrap());
    h.ex(&format!("open {}", feed.display())).await;
    assert!(title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("G").await;
    h.app.on_tail_tick();
    h.pump().await;
    assert!(title(&h).contains("row 3/3"), "followed: {}", title(&h));
    h.app.on_tail_tick(); // nil: nothing new
    h.pump().await;
    assert!(title(&h).contains("row 3/3"), "{}", title(&h));
    h.app.on_tail_tick();
    h.pump().await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "capped at 3: {}", h.screen());
    assert_eq!(df.column("n").unwrap().dtype(), &DataType::Float64);
    let n = df.column("n").unwrap().f64().unwrap();
    let n: Vec<_> = (0..n.len()).map(|i| n.get(i)).collect();
    assert_eq!(n, [Some(2.0), Some(3.0), Some(4.5)], "the oldest row went");
    assert!(status(&h).contains("dropped the oldest 1 rows"), "{}", status(&h));
    // an init.lua reload replaces the VM; the source keeps polling its own
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source("").unwrap());
    h.app.on_tail_tick(); // a bad return keeps the rows and says why
    h.pump().await;
    assert!(
        status(&h).contains("feed: poll must return a list of rows or nil, not string"),
        "{}",
        status(&h)
    );
    assert_eq!(h.app.sheets.active().view_plan().collect().unwrap().height(), 3);
    h.keys("F").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "F reads the rows so far: {}", h.screen());
}

/// S-39 B: an edit on a live sheet survives new rows, and `U` undoes the
/// edit without dropping the rows that came since.
#[tokio::test(flavor = "multi_thread")]
async fn lua_source_keeps_edits_and_undo_keeps_rows() {
    let dir = tempfile::tempdir().unwrap();
    let feed = dir.path().join("x.feed");
    std::fs::write(&feed, "").unwrap();
    let lua = r#"local n = 1
      vd.register_loader { extensions = "feed", open = function(p)
        return { columns = {"n"}, poll = function()
          n = n + 1
          return { {n} }
        end }
      end }"#;
    let mut h = Harness::new(1).await;
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source(lua).unwrap());
    h.ex(&format!("open {}", feed.display())).await;
    h.app.on_tail_tick();
    h.pump().await;
    h.keys("d").await; // deletes n = 2
    h.app.on_tail_tick();
    h.pump().await;
    let ns = |h: &Harness| -> Vec<Option<i64>> {
        let df = h.app.sheets.active().view_plan().collect().unwrap();
        let c = df.column("n").unwrap().i64().unwrap().clone();
        (0..c.len()).map(|i| c.get(i)).collect()
    };
    assert_eq!(ns(&h), [Some(3)], "the delete holds as rows arrive");
    h.keys("U").await;
    assert_eq!(ns(&h), [Some(2), Some(3)], "U keeps the newer row");
}

/// S-39 B: rows the cap drops take their row ids with them, so an earlier
/// delete still names the row it deleted.
#[tokio::test(flavor = "multi_thread")]
async fn lua_source_cap_keeps_row_ids() {
    let dir = tempfile::tempdir().unwrap();
    let feed = dir.path().join("x.feed");
    std::fs::write(&feed, "").unwrap();
    let lua = r#"vd.option("source_max_rows", "3")
      local n = 3
      vd.register_loader { extensions = "feed", open = function(p)
        return { columns = {"n"}, rows = { {1}, {2}, {3} }, poll = function()
          n = n + 1
          return { {n} }
        end }
      end }"#;
    let mut h = Harness::new(1).await;
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source(lua).unwrap());
    h.ex(&format!("open {}", feed.display())).await;
    h.keys("j").await;
    h.keys("d").await; // deletes n = 2
    let ns = |h: &Harness| -> Vec<Option<i64>> {
        let df = h.app.sheets.active().view_plan().collect().unwrap();
        let c = df.column("n").unwrap().i64().unwrap().clone();
        (0..c.len()).map(|i| c.get(i)).collect()
    };
    assert_eq!(ns(&h), [Some(1), Some(3)]);
    h.app.on_tail_tick(); // 4 arrives, the cap drops 1
    h.pump().await;
    assert_eq!(ns(&h), [Some(3), Some(4)], "the delete still names n = 2");
}
