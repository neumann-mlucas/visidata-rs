//! Files out and in: the clipboard, save-all, commits to databases, xlsx colours.

use super::*;

/// S-46 B6: `gP` asks for a filetype (default `tsv`) and opens the
/// clipboard's text as sheet `syspaste`: the last terminal paste, or the
/// paste command's output. CRLF line ends read as on disk.
#[tokio::test(flavor = "multi_thread")]
async fn open_syspaste_opens_the_clipboard() {
    let mut h = csv(b"a\n1\n").await;
    h.keys("g P").await;
    assert_eq!(status(&h), ":open-syspaste tsv");
    h.keys("<CR>").await;
    assert_eq!(status(&h), "nothing pasted: paste with the terminal first");
    h.paste("k\tv\r\nx\t1\r\n\n").await;
    h.keys("g P").await;
    h.keys("<CR>").await;
    h.pump().await;
    assert_eq!(h.app.sheets.active().name, "syspaste");
    assert_eq!(view_csv(&h), "k,v\nx,1\n");
    h.app.paste_cmd = Some(vec!["printf".into(), "p,q\\n3,4\\n".into()]);
    h.ex("open-syspaste csv").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "p,q\n3,4\n");
    h.ex("open-syspaste nope").await;
    assert_eq!(status(&h), "open-syspaste: unknown filetype nope");
}

/// S-46 B7: `:save-all dir/` writes each stacked sheet as `<name>.tsv`;
/// `:save-all f.duckdb` writes one table each; a name met again gets `_2`;
/// a one-sheet format refuses more than one sheet.
#[tokio::test(flavor = "multi_thread")]
async fn save_all_writes_every_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k,v\nx,1\ny,2\nx,3\n").await;
    h.keys("F").await;
    let base = h.app.sheets.active().table_name(); // the freq sheet's is its parent's
    let names = [base.clone(), format!("{base}_2")];
    h.ex(&format!("save-all {}/out/", dir.path().display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 sheets → {}/out/", dir.path().display()));
    let freq = std::fs::read_to_string(dir.path().join("out").join(format!("{}.tsv", names[1])));
    assert_eq!(freq.unwrap().lines().next(), Some("k\tcount\tpercent\thistogram"));
    assert!(dir.path().join("out").join(format!("{}.tsv", names[0])).exists());
    let db = dir.path().join("all.duckdb");
    h.ex(&format!("save-all {}", db.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 sheets → {}", db.display()));
    let tables = crate::duckdb::index(&db).unwrap();
    assert_eq!(tables.height(), 2, "{tables}");
    let db = dir.path().join("all.sqlite");
    h.ex(&format!("save-all {}", db.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 sheets → {}", db.display()));
    assert_eq!(crate::reader::sqlite_tables(&db).unwrap(), names);
    let book = dir.path().join("all.xlsx");
    h.ex(&format!("save-all {}", book.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 sheets → {}", book.display()));
    let loaded = crate::reader::open_part(&book, crate::reader::SourceKind::Xlsx, &names[1]);
    let columns = loaded.unwrap().lazy.collect().unwrap().get_column_names_owned();
    assert_eq!(columns, ["k", "count", "percent", "histogram"]);
    let zip = dir.path().join("all.zip");
    h.ex("set save_filetype csv").await;
    h.ex(&format!("save-all {}", zip.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 sheets → {}", zip.display()));
    let part = format!("{}.csv", names[0]);
    let member = crate::reader::open_part(&zip, crate::reader::SourceKind::Zip, &part);
    assert_eq!(member.unwrap().lazy.collect().unwrap().height(), 3);
    h.ex(&format!("save-all {}/one.csv", dir.path().display())).await;
    assert_eq!(status(&h), "save-all: 2 sheets can't go in one file; use a folder/, .zip or .xlsx");
}

/// S-100: `save_filetype` is the format of the files in a folder; `:set`
/// changes it, and the other save options, for the next save.
#[tokio::test(flavor = "multi_thread")]
async fn save_options_apply_to_the_next_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k,v\nx,1\n").await;
    let name = h.app.sheets.active().table_name();
    h.ex("set save_filetype json").await;
    h.ex("set json_indent 1").await;
    h.ex(&format!("save-all {}/", dir.path().display())).await;
    h.pump().await;
    let text = std::fs::read_to_string(dir.path().join(format!("{name}.json"))).unwrap();
    assert_eq!(text, "[\n {\n  \"k\": \"x\",\n  \"v\": 1\n }\n]\n");
    h.ex("set save_filetype foo").await;
    assert!(status(&h).contains("save_filetype is an extension :save writes"), "{}", status(&h));
}

/// `:save` and `:save-all` onto files that exist ask first, as VisiData's
/// `overwrite=c`: any key but `y` keeps the file.
#[tokio::test(flavor = "multi_thread")]
async fn save_onto_an_existing_file_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    std::fs::write(&out, "old\n").unwrap();
    let mut h = csv(b"k,v\nx,1\n").await;
    h.ex(&format!("save {}", out.display())).await;
    assert_eq!(status(&h), format!("{} exists; overwrite? y/N", out.display()));
    h.keys("n").await;
    h.pump().await;
    assert_eq!(status(&h), "not saved");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "old\n");
    h.ex(&format!("save {}", out.display())).await;
    h.keys("y").await;
    h.pump().await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "k,v\nx,1\n");
    // a new file needs no answer
    let new = dir.path().join("new.csv");
    h.ex(&format!("save {}", new.display())).await;
    h.pump().await;
    assert!(new.exists());
    // save-all into a folder counts the files it would replace
    std::fs::create_dir(dir.path().join("all")).unwrap();
    let name = h.app.sheets.active().table_name();
    std::fs::write(dir.path().join("all").join(format!("{name}.tsv")), "old\n").unwrap();
    h.ex(&format!("save-all {}/all/", dir.path().display())).await;
    assert_eq!(
        status(&h),
        format!("1 files exist in {}/all/; overwrite? y/N", dir.path().display())
    );
}

/// S-100: the extension picks a text format; the note counts the cells whose
/// line breaks it can't hold.
#[tokio::test(flavor = "multi_thread")]
async fn save_as_text_formats() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k,n\n\"a|b\nc\",1\nx,20\n").await;
    let path = |name: &str| dir.path().join(name);
    let (md, lsv, gz) = (path("t.md"), path("t.lsv"), path("t.csv.gz"));
    h.ex(&format!("save {}", md.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 2 rows → {}", md.display()));
    let table = "|k        |n  |\n|---------|--:|\n|a\\|b<br>c|1  |\n|x        |20 |\n\n";
    assert_eq!(std::fs::read_to_string(&md).unwrap(), table);
    h.ex(&format!("save {}", lsv.display())).await;
    h.pump().await;
    let note = "(1 cell had separators or line breaks replaced)";
    assert_eq!(status(&h), format!("saved 2 rows → {} {note}", lsv.display()));
    let text = std::fs::read_to_string(&lsv).unwrap();
    assert_eq!(text, "k: a|b\x1ec\nn: 1\n\nk: x\nn: 20\n\n");
    h.ex(&format!("save {}", gz.display())).await;
    h.pump().await;
    h.ex(&format!("open {}", gz.display())).await;
    h.pump().await;
    assert_eq!(view_csv(&h), "k,n\n\"a|b\nc\",1\nx,20\n");
}

/// `:save` over the Parquet file a sheet scans: the sheet keeps the rows it
/// read, so its edits don't run again on the saved ones.
#[tokio::test(flavor = "multi_thread")]
async fn save_over_the_scanned_file_keeps_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.parquet");
    let mut df = df!("v" => [1i64, 2, 3]).unwrap();
    ParquetWriter::new(std::fs::File::create(&path).unwrap()).finish(&mut df).unwrap();
    let mut h = Harness::new(1).await;
    h.ex(&format!("open {}", path.display())).await;
    h.keys("d").await; // v=1
    assert_eq!(view_csv(&h), "v\n2\n3\n");
    h.ex(&format!("save {}", path.display())).await;
    h.keys("y").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "v\n2\n3\n", "the delete ran once");
    assert_eq!(h.app.sheets.active().unsaved_edits(), 0);
    h.keys("U").await;
    assert_eq!(view_csv(&h), "v\n1\n2\n3\n", "undo still has the old rows");
}

/// A save over a file keeps the rows of every other sheet that scans it: the
/// source of a derived sheet saved over it, and a sheet derived from a source
/// saved over itself (#40).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn save_over_a_scanned_file_keeps_the_other_sheets() {
    let id: Vec<i64> = (0..5000).collect();
    let city: Vec<String> = id.iter().map(|i| format!("n{}", i % 5)).collect();
    let rows = df!("id" => id, "city" => city).unwrap();
    for ext in ["parquet", "arrow", "jsonl", "csv"] {
        for derive in ["melt id", "dup", "select id > 4000|dupsel", "cursor 1 city|F"] {
            for from_source in [false, true] {
                let case = format!("{ext}, {derive}, from the source: {from_source}");
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join(format!("t.{ext}"));
                crate::sheet::save_frame(rows.clone(), &path).unwrap();
                let mut h = Harness::new(1).await;
                h.ex(&format!("open {}", path.display())).await;
                let source = h.app.sheets.active().id;
                for cmd in derive.split('|') {
                    match cmd {
                        "F" => h.keys(cmd).await,
                        _ => h.ex(cmd).await,
                    }
                }
                let derived = h.app.sheets.active().id;
                assert_ne!(source, derived, "{case}");
                if from_source {
                    let name = h.app.sheets.find_by_id(source).unwrap().name.clone();
                    h.ex(&format!("jump-sheet {name}")).await;
                    assert_eq!(h.app.sheets.active().id, source, "{case}");
                    h.ex("hide city").await;
                }
                let read = |h: &Harness| {
                    [source, derived].map(|s| csv_text(h.app.sheets.find_by_id(s).unwrap(), b','))
                };
                let before = read(&h);
                h.ex(&format!("save {}", path.display())).await;
                h.keys("y").await;
                h.pump().await;
                assert!(status(&h).starts_with("saved"), "{case}: {}", status(&h));
                assert!(read(&h) == before, "{case}: the rows changed");
                let saved = crate::reader::open(path.as_os_str(), None).unwrap().lazy;
                let height = before[usize::from(!from_source)].lines().count() - 1;
                assert_eq!(saved.collect().unwrap().height(), height, "{case}");
            }
        }
    }
}

/// B19: `:open` of a path that doesn't exist is a new empty sheet, as
/// VisiData; `:save` creates the file.
#[tokio::test(flavor = "multi_thread")]
async fn open_a_new_file_then_save_creates_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.csv");
    let mut h = Harness::new(1).await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(title(&h).contains("new.csv"), "{}", h.screen());
    assert!(!path.exists());
    h.ex("addcol-bulk 1").await;
    h.keys("a").await;
    h.ex(&format!("save {}", path.display())).await;
    h.pump().await;
    assert!(path.exists(), "{}", status(&h));
}

/// `:save-all` names never meet: not in case (DuckDB's names ignore it), and
/// not when a sheet's own name is a renamed one's (`a_2`).
#[tokio::test(flavor = "multi_thread")]
async fn save_all_names_never_collide() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k\n1\n").await;
    for (sub, file) in [("x", "A"), ("y", "a"), ("z", "a_2"), ("w", "a")] {
        let p = dir.path().join(sub);
        std::fs::create_dir(&p).unwrap();
        std::fs::write(p.join(format!("{file}.csv")), "k\n1\n").unwrap();
        h.ex(&format!("open {}/{file}.csv", p.display())).await;
    }
    let db = dir.path().join("all.duckdb");
    h.ex(&format!("save-all {}", db.display())).await;
    h.pump().await;
    assert_eq!(status(&h), format!("saved 5 sheets → {}", db.display()));
    assert_eq!(crate::duckdb::index(&db).unwrap().height(), 5);
}

/// S-46 B8: `z Ctrl+S` on a DuckDB table asks, then writes the edits, the
/// added rows and the deleted rows back by primary key; the sheet then shows
/// the table as committed. A table without a primary key takes no edits.
#[tokio::test(flavor = "multi_thread")]
async fn commit_sheet_writes_a_duckdb_table() {
    if !crate::duckdb::tests::have_duckdb() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("c.duckdb");
    crate::duckdb::exec(
        &db,
        "CREATE TABLE edit_pk (id INTEGER PRIMARY KEY, note VARCHAR); \
         INSERT INTO edit_pk VALUES (1, 'a'), (2, 'b'), (3, 'c'); \
         CREATE TABLE no_pk (id INTEGER, note VARCHAR); INSERT INTO no_pk VALUES (1, 'x')",
    )
    .unwrap();
    let rows = |q: &str| {
        let mut df = crate::duckdb::exec(&db, q).unwrap().unwrap();
        let mut out = Vec::new();
        CsvWriter::new(&mut out).finish(&mut df).unwrap();
        String::from_utf8(out).unwrap()
    };
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::parts_list(0, loaded, Vec::new()), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    h.keys("<CR>").await; // main.edit_pk
    h.keys("l e").await; // `e` starts from the cell's text
    h.type_("a").await;
    h.keys("j d").await;
    h.keys("a").await;
    h.prompt("h e", "9").await;
    h.prompt("l e", "new").await;
    h.keys("z <C-s>").await;
    assert_eq!(status(&h), "really commit the changes to main.edit_pk? (not undoable) y/N");
    h.keys("y").await;
    h.pump().await;
    assert_eq!(status(&h), "committed 1 changed, 1 added, 1 deleted rows to main.edit_pk");
    assert_eq!(rows("SELECT * FROM edit_pk ORDER BY id"), "id,note\n1,aa\n3,c\n9,new\n");
    assert_eq!(h.app.sheets.active().window().unwrap().height(), 3);
    assert!(h.app.sheets.active().edits().is_empty());
    h.keys("q j <CR>").await; // main.no_pk
    h.prompt("l e", "y").await;
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert!(status(&h).contains("without primary key"), "{}", status(&h));
    assert_eq!(rows("SELECT * FROM no_pk"), "id,note\n1,x\n");
    // a row another program deleted: an error, not "committed 1"
    h.keys("q y k <CR>").await; // discard; main.edit_pk
    h.prompt("l e", "late").await;
    let id =
        h.app.sheets.active().window().unwrap().column("id").unwrap().get(0).unwrap().to_string();
    crate::duckdb::exec(&db, &format!("DELETE FROM edit_pk WHERE id = {id}")).unwrap();
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert!(status(&h).contains("nothing committed"), "{}", status(&h));
    assert!(!rows("SELECT * FROM edit_pk").contains("late"));
}

/// Two rows trade primary keys in one commit; a row gone from the table stops
/// the whole commit.
#[tokio::test(flavor = "multi_thread")]
async fn commit_sheet_swaps_sqlite_keys_and_refuses_a_gone_row() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("k.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT); \
         INSERT INTO t VALUES (1, 'one'), (2, 'two'), (3, 'three');",
    )
    .unwrap();
    let all = || -> String {
        conn.query_row("SELECT group_concat(id || s, ' ' ORDER BY id) FROM t", [], |r| r.get(0))
            .unwrap()
    };
    let open = || crate::reader::open(db.as_os_str(), None).unwrap();
    let mut h = Harness::with_source(open(), tempfile::NamedTempFile::new().unwrap()).await;
    h.prompt("e <C-u>", "2").await;
    h.prompt("j e <C-u>", "1").await;
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert_eq!(status(&h), "committed 2 changed, 0 added, 0 deleted rows to t");
    assert_eq!(all(), "1two 2one 3three");
    let mut h = Harness::with_source(open(), tempfile::NamedTempFile::new().unwrap()).await;
    h.prompt("l e", "x").await;
    h.prompt("j j e", "y").await;
    conn.execute("DELETE FROM t WHERE id = 3", []).unwrap();
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert!(status(&h).contains("nothing committed"), "{}", status(&h));
    assert_eq!(all(), "1two 2one");
}

/// S-110 §4: `<C-c>` ends the query, not only its result, and shows no error.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_stops_a_sqlite_view_that_never_ends() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE VIEW v AS WITH RECURSIVE n(i) AS \
           (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) AS c FROM n;",
    )
    .unwrap();
    // refused, at once, while the read holds its lock
    conn.busy_timeout(Duration::ZERO).unwrap();
    let locked = || conn.execute_batch("BEGIN EXCLUSIVE; ROLLBACK").is_err();
    let wait_for = async |want: bool| {
        for _ in 0..200 {
            if locked() == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the read holds the file: {}", !want);
    };
    let mut h = Harness::new(3).await;
    h.type_no_enter(&format!(":open {}", db.display())).await;
    h.app.on_key("<CR>".parse().unwrap());
    wait_for(true).await;
    h.keys("<C-c>").await;
    wait_for(false).await;
    h.pump().await;
    assert_eq!(h.app.toast.as_deref(), Some("cancelled 1 job"));
    assert_eq!(h.app.sheets.len(), 1);
}

/// S-46 B8: a SQLite file of one table commits its edits by primary key;
/// `n` keeps the table as it was. A CSV sheet has nothing to commit.
#[tokio::test(flavor = "multi_thread")]
async fn commit_sheet_writes_a_sqlite_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("c.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (k TEXT PRIMARY KEY, n INTEGER, b BLOB, s TEXT); \
         INSERT INTO t VALUES ('a', 1, x'00ff', 'x'), ('b', 2, x'00ff', NULL);",
    )
    .unwrap();
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tempfile::NamedTempFile::new().unwrap()).await;
    h.keys("j l e").await; // `e` starts from the cell's text
    h.type_("0").await;
    h.keys("z <C-s> n").await;
    assert_eq!(status(&h), "not committed");
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert_eq!(status(&h), "committed 1 changed, 0 added, 0 deleted rows to t");
    let n: i64 = conn.query_row("SELECT n FROM t WHERE k = 'b'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 20);
    // the cells not edited keep their bytes and their null
    let (b, s): (Vec<u8>, Option<String>) = conn
        .query_row("SELECT b, s FROM t WHERE k = 'b'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((b, s), (vec![0, 255], None));
    // an edit made while the commit runs stays on the sheet
    h.keys("e").await;
    h.type_no_enter("1").await;
    for k in ["<CR>", "z", "<C-s>", "y", "k", "e", "5", "<CR>"] {
        h.app.on_key(k.parse().unwrap());
    }
    h.pump().await;
    let shown = csv_text(h.app.sheets.active(), b',');
    assert!(shown.contains("a,15,") && shown.contains("b,201,"), "{shown}");
    assert_eq!(
        h.app.toast.as_deref(),
        Some(
            "committed 1 changed, 0 added, 0 deleted rows to t; \
             the sheet changed while it ran: Ctrl+R reads the table again"
        )
    );
    let n: i64 = conn.query_row("SELECT n FROM t WHERE k = 'a'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    let mut h = csv(b"a\n1\n").await;
    h.keys("z <C-s>").await;
    assert_eq!(status(&h), "commit-sheet: nothing to commit on this sheet");
}

/// S-109: a sheet of one part of a file names that part when it is saved,
/// exported or committed.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_of_a_file_is_known_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k,v\nx,1\ny,2\n").await;
    h.keys("F").await;
    let mut files = vec!["b.xlsx"];
    if crate::duckdb::tests::have_duckdb() {
        files.push("b.duckdb");
    }
    for f in files {
        let path = dir.path().join(f);
        h.ex(&format!("save-all {}", path.display())).await;
        h.pump().await;
        let kind = crate::reader::detect(&path).unwrap();
        let part = format!("{}_2", h.app.sheets.active().table_name());
        let named = if f == "b.duckdb" { format!("main.{part}") } else { part.clone() };
        let loaded = crate::reader::open_part(&path, kind, &named).unwrap();
        assert_eq!(loaded.display_name, format!("{}:{named}", path.display()));
        let s = Sheet::from_source(0, loaded);
        for script in [crate::export::to_python(&s), crate::export::to_sql(&s)] {
            assert!(script.as_ref().unwrap().contains(&part), "{script:?}");
        }
        assert_eq!(s.commit_plan().is_ok(), f == "b.duckdb");
    }

    let db = dir.path().join("two.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "create table a(id integer primary key, s text); insert into a values (1, 'a'); \
         create table b(id integer primary key, s text); insert into b values (1, 'b');",
    )
    .unwrap();
    let loaded = crate::reader::open(format!("{}:b", db.display()).as_ref(), None).unwrap();
    let mut h = Harness::with_source(loaded, tempfile::NamedTempFile::new().unwrap()).await;
    let s = h.app.sheets.active();
    assert_eq!(s.table_name(), "b");
    for script in [crate::export::to_python(s), crate::export::to_sql(s)] {
        assert!(!script.unwrap().contains("\"a\""));
    }
    h.prompt("l e", "x").await;
    h.keys("z <C-s> y").await;
    h.pump().await;
    assert_eq!(status(&h), "committed 1 changed, 0 added, 0 deleted rows to b");
    let b: String = conn.query_row("select s from b", [], |r| r.get(0)).unwrap();
    assert_eq!(b, "bx");
}

/// S-109: a database inside an archive, and the rows of an `:exec-sql`, are
/// no table to commit to.
#[tokio::test(flavor = "multi_thread")]
async fn commit_sheet_refuses_an_archive_member() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "create table t(id integer primary key, s text); insert into t values (1, 'a');",
    )
    .unwrap();
    drop(conn);
    let zip = dir.path().join("a.zip");
    {
        use std::io::Write;
        let mut z = ::zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        z.start_file("app.db", ::zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(&std::fs::read(&db).unwrap()).unwrap();
        z.finish().unwrap();
    }
    let part = crate::reader::open_part(&zip, crate::reader::SourceKind::Zip, "app.db").unwrap();
    let mut h = Harness::with_source(part, tempfile::NamedTempFile::new().unwrap()).await;
    h.prompt("l e", "x").await;
    h.keys("z <C-s>").await;
    assert_eq!(
        status(&h),
        "commit-sheet: app.db is inside an archive; extract it and open that file"
    );
    let rows = polars::df!("id" => [1i64]).unwrap();
    let kind = crate::reader::SourceKind::Duckdb;
    let rows = crate::reader::LoadedSource::from_df(kind, "exec-sql".into(), Some(db), rows);
    let mut h = Harness::with_source(rows, tempfile::NamedTempFile::new().unwrap()).await;
    h.keys("z <C-s>").await;
    assert_eq!(status(&h), "commit-sheet: nothing to commit on this sheet");
}

/// A database file that is a temporary copy of `url`, as an S3 object opens.
fn copied_db(db: &std::path::Path, url: &str, tables: &[&str]) -> crate::reader::LoadedSource {
    let conn = rusqlite::Connection::open(db).unwrap();
    for t in tables {
        let sql = format!("create table {t}(id integer primary key, s text)");
        conn.execute_batch(&format!("{sql}; insert into {t} values (1, 'a')")).unwrap();
    }
    let mut loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    loaded.display_name = url.into();
    loaded.copy_of = Some(url.into());
    loaded
}

/// A commit to the copy would report success and be lost.
#[tokio::test(flavor = "multi_thread")]
async fn commit_sheet_refuses_a_temporary_copy() {
    let dir = tempfile::tempdir().unwrap();
    let url = "s3://b/app.db";
    let want = format!("commit-sheet: {url} is a temporary copy here; download it first");
    let one = copied_db(&dir.path().join("one.db"), url, &["t"]);
    let mut h = Harness::with_source(one, tempfile::NamedTempFile::new().unwrap()).await;
    h.prompt("l e", "x").await;
    h.keys("z <C-s>").await;
    assert_eq!(status(&h), want);

    let two = copied_db(&dir.path().join("two.db"), url, &["t", "u"]);
    let mut app = App::new(Sheet::opened(0, two), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    h.keys("<C-r>").await; // a new list is still one of a copy
    h.pump().await;
    assert!(h.app.sheets.active().source.copy_of.is_some(), "{}", h.screen());
    h.keys("<CR>").await;
    h.pump().await;
    for _ in 0..2 {
        h.prompt("l e", "x").await;
        h.keys("z <C-s>").await;
        assert_eq!(status(&h), want);
        h.keys("U").await;
        h.ex("reload-rows").await; // and so is a table read again
        h.pump().await;
        assert_eq!(status(&h), "reloaded");
    }
}

/// A session and the command log open the part a sheet shows, not the whole
/// file. A part of a temporary copy can't be opened again.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_opens_the_part_a_sheet_shows() {
    use std::io::Write;
    let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(dir).unwrap();
    let at = |name: &str| dir.path().join(name);
    let url = "s3://b/app.db";
    let copy = copied_db(&at("two.db"), url, &["a", "b"]);
    let zip = |to: &std::path::Path, member: &str, bytes: &[u8]| {
        let mut z = ::zip::ZipWriter::new(std::fs::File::create(to).unwrap());
        z.start_file(member, ::zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
        z.finish().unwrap();
    };
    zip(&at("in.zip"), "d/n.csv", b"n\n1\n");
    zip(&at("out.zip"), "in.zip", &std::fs::read(at("in.zip")).unwrap());
    let opens =
        |s: &Sheet| crate::session::first_root(&crate::session::script([s].into_iter(), None));
    for (name, rows) in [("two.db:b", "id,s\n1,a\n"), ("in.zip:d/n.csv", "n\n1\n")] {
        let name = at(name).display().to_string();
        let loaded = crate::reader::open(name.as_ref(), None).unwrap();
        let mut app = App::new(Sheet::opened(0, loaded), None, None);
        let log = at("log.vdrs").display().to_string();
        app.save_command_log(&log, true);
        let log = std::fs::read_to_string(log).unwrap();
        let line = format!("open {name}");
        assert!(log.lines().any(|l| l == line), "{log}");
        let root = opens(app.sheets.active()).unwrap();
        assert_eq!(root, name);
        let again = crate::reader::open(root.as_ref(), None).unwrap();
        assert_eq!(csv_text(&Sheet::opened(0, again), b','), rows);
    }

    let nested = at("out.zip:in.zip").display().to_string();
    let inner = crate::reader::open(nested.as_ref(), None).unwrap();
    for (list, name, kind, part) in [
        (copy, url, crate::reader::SourceKind::Sqlite, "a"),
        (inner, nested.as_str(), crate::reader::SourceKind::Zip, "d/n.csv"),
    ] {
        let path = list.path.clone().unwrap();
        let part = crate::reader::open_part(&path, kind, part).unwrap().copied_as(&list);
        assert_eq!(opens(&Sheet::opened(0, list)).unwrap(), name);
        assert!(opens(&Sheet::opened(0, part)).is_err());
    }
}

/// `:exec-sql` on a temporary copy runs queries. A statement that writes would
/// report success and be lost.
#[tokio::test(flavor = "multi_thread")]
async fn exec_sql_only_reads_a_temporary_copy() {
    if !crate::duckdb::tests::have_duckdb() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.duckdb");
    crate::duckdb::exec(&db, "CREATE TABLE t(x INT); INSERT INTO t VALUES (1)").unwrap();
    let url = "s3://b/app.duckdb";
    let mut loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    (loaded.display_name, loaded.copy_of) = (url.into(), Some(url.into()));
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    let want = format!("exec-sql: {url} is a temporary copy here; download it first");
    // on the list, on a table, and on the rows of a query
    for next in ["<CR>", ":exec-sql SELECT x + 1 AS y FROM t<CR>", ""] {
        h.ex("exec-sql UPDATE t SET x = 5").await;
        h.pump().await;
        assert_eq!(status(&h), want);
        match next.strip_prefix(':') {
            Some(ex) => h.ex(ex.trim_end_matches("<CR>")).await,
            None => h.keys(next).await,
        }
        h.pump().await;
    }
    assert_eq!(csv_text(h.app.sheets.active(), b','), "y\n2\n");
}

/// A result of `:exec-sql` can't bring a reserved name. The statement ran, and
/// the message says so.
#[tokio::test(flavor = "multi_thread")]
async fn exec_sql_refuses_a_reserved_column_name() {
    if !crate::duckdb::tests::have_duckdb() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.duckdb");
    crate::duckdb::exec(&db, "CREATE TABLE t(x INT)").unwrap();
    let loaded = crate::reader::open(db.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    h.ex("exec-sql INSERT INTO t VALUES (1) RETURNING x AS __vdrs_rid").await;
    h.pump().await;
    let want = "exec-sql: the statement ran, but names starting with __vdrs_ are reserved";
    assert_eq!(status(&h), want);
    let rows = crate::duckdb::query(&db, "SELECT x FROM t").unwrap().unwrap();
    assert_eq!(rows.height(), 1);
}

/// A script can't read a member of an archive or a temporary copy: it would
/// read the archive as the member's format.
#[tokio::test(flavor = "multi_thread")]
async fn export_refuses_an_archive_member_and_a_copy() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("a.zip");
    let mut z = ::zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    z.start_file("n.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"n\n1\n").unwrap();
    z.finish().unwrap();
    let member = crate::reader::open_part(&zip, crate::reader::SourceKind::Zip, "n.csv").unwrap();
    let copy = copied_db(&dir.path().join("t.db"), "s3://b/t.db", &["t"]);
    for (loaded, want) in [
        (member, "export: n.csv is inside an archive; extract it and open that file"),
        (copy, "export: s3://b/t.db is a temporary copy here; download it first"),
    ] {
        let s = Sheet::opened(0, loaded);
        for script in [crate::export::to_python(&s), crate::export::to_sql(&s)] {
            assert_eq!(script.unwrap_err(), want);
        }
    }
}

/// S-106: a sheet keeps the read options it was opened with. A reload uses
/// them, not the current ones, and a session records only those its format reads.
#[tokio::test(flavor = "multi_thread")]
async fn reload_and_session_keep_the_read_options() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.csv");
    std::fs::write(&path, "a,b\n1, x\n#2,y\n3,z\n").unwrap();
    let want = "a,b\n1, x\n3,z\n";
    let mut h = csv(b"k\n1\n").await;
    h.ex("set regex_skip #").await;
    h.ex("set csv_skipinitialspace false").await;
    h.ex("set dir_depth 2").await;
    h.ex(&format!("open {}", path.display())).await;
    assert_eq!(view_csv(&h), want);
    h.ex("set regex_skip \"\"").await;
    h.ex("set csv_skipinitialspace true").await;
    h.ex("reload-rows").await;
    h.pump().await;
    assert_eq!(view_csv(&h), want, "{}", h.screen());
    let session = dir.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &session).unwrap();
    let script = std::fs::read_to_string(&session).unwrap();
    assert!(script.contains("set regex_skip #\n"), "{script}");
    assert!(script.contains("set csv_skipinitialspace false\n"), "{script}");
    assert!(!script.contains("dir_depth"), "{script}");
    let mut r = Harness::new(1).await;
    r.app.source(&session.display().to_string(), false);
    r.pump().await;
    assert_eq!(view_csv(&r), want, "{}", r.screen());
}

/// S-106: a sheet opened from an archive's list keeps the list's options too.
#[tokio::test(flavor = "multi_thread")]
async fn reload_of_an_archive_member_keeps_the_read_options() {
    use std::io::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.zip");
    let mut z = ::zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    z.start_file("c.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"a\n1\n#2\n3\n").unwrap();
    z.finish().unwrap();
    let mut h = csv(b"k\n1\n").await;
    h.ex("set regex_skip #").await;
    h.ex(&format!("open {}", path.display())).await;
    h.ex("set regex_skip \"\"").await;
    h.keys("<CR>").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "a\n1\n3\n", "{}", h.screen());
    h.ex("reload-rows").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "a\n1\n3\n", "{}", h.screen());
}

/// S-38 D: `:set xlsx_meta_columns true`, then an xlsx open adds each
/// column's font and fill colour as ARGB. `:export` refuses the sheet; a
/// session sets the option around its open.
#[tokio::test(flavor = "multi_thread")]
async fn xlsx_meta_columns_show_cell_colours() {
    let book = crate::reader::tests::styled_xlsx();
    let mut h = Harness::new(1).await;
    h.ex("set xlsx_meta_columns true").await;
    h.ex(&format!("open {}", book.path().display())).await;
    let want = "name,name_fontColor,name_fillColor,n,n_fontColor,n_fillColor\n\
                a,FFFF0000,,1,,\n\
                b,,,2,,FF00FF00\n";
    assert_eq!(view_csv(&h), want, "{}", h.screen());
    let dir = tempfile::tempdir().unwrap();
    h.ex(&format!("export {}", dir.path().join("x.py").display())).await;
    assert!(status(&h).contains("xlsx_meta_columns"), "{}", status(&h));
    let path = dir.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("set xlsx_meta_columns true\nopen "), "{script}");
    h.ex("set xlsx_meta_columns false").await;
    let mut r = Harness::new(1).await;
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    assert_eq!(view_csv(&r), want, "{}", r.screen());
}

/// S-62 §6.1: past `CSV_FULL_INFER_BYTES`, types come from the first rows,
/// and a late row of another type fails only the load into memory. The
/// first window stops before it, so the sheet opens.
#[tokio::test(flavor = "multi_thread")]
async fn late_bad_row_fails_the_load_not_the_first_screen() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    {
        let mut w = std::io::BufWriter::new(tmp.as_file_mut());
        let pad = "x".repeat(250);
        writeln!(w, "id,pad,n").unwrap();
        // 1.1M rows of ~260 bytes: past the 256 MiB of full inference
        for i in 1..=1_100_000 {
            writeln!(w, "{i},{pad},{i}").unwrap();
        }
        writeln!(w, "0,{pad},abc").unwrap();
    }
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let h = Harness::with_source(loaded, tmp).await;
    let want = "load into memory: could not parse `abc` as dtype `i64` at column 'n'";
    assert!(h.screen().contains("row 1/1,100,001"), "{}", h.screen());
    assert!(
        h.screen().lines().nth(2).is_some_and(|l| l.starts_with("    1 xxx")),
        "{}",
        h.screen()
    );
    assert!(status(&h).starts_with(want), "{}", status(&h));
}

/// S-67 §4: a directory opens as its directory sheet, newest first. `<CR>`
/// opens a file or a subdirectory, `` ` `` the parent, `g<CR>` each selected
/// file, `zEnter` asks for a format (a directory as one Parquet dataset).
#[tokio::test(flavor = "multi_thread")]
async fn directory_sheet_opens_files_parents_and_formats() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("data")).unwrap();
    let df = df!("p" => [1i64, 2, 3]).unwrap();
    let f = std::fs::File::create(root.join("data/p1.parquet")).unwrap();
    ParquetWriter::new(f).finish(&mut df.clone()).unwrap();
    std::fs::write(root.join("a.csv"), "x\n1\n2\n").unwrap();
    std::fs::write(root.join("b.csv"), "y\n7\n").unwrap();
    std::fs::write(root.join(".hidden"), "").unwrap();
    let t = |s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
    for (name, at) in [("a.csv", 3_000_000), ("b.csv", 2_000_000), ("data", 1_000_000)] {
        let f = std::fs::File::open(root.join(name)).unwrap();
        f.set_modified(t(at)).unwrap();
    }
    let loaded = crate::reader::open(root.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert!(title(&h).contains("files") && title(&h).contains("row 1/3"), "{}", title(&h));
    assert!(!h.screen().contains("abspath") && !h.screen().contains(".hidden"), "{}", h.screen());
    let name = |h: &Harness| h.app.sheets.active().cursor_value("filename").map(|v| v.to_string());
    assert_eq!(name(&h).as_deref(), Some("\"a.csv\""));
    h.keys("<CR>").await;
    h.pump().await;
    assert!(title(&h).contains("a.csv") && title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("q j j <CR>").await;
    h.pump().await;
    assert!(title(&h).contains("data: files") && title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("`").await;
    h.pump().await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    // g<CR>: each selected file, the last on top
    h.keys("s s g <CR>").await; // s selects and moves down
    h.pump().await;
    assert!(title(&h).contains("b.csv") && title(&h).contains("row 1/1"), "{}", title(&h));
    h.keys("q").await;
    assert!(title(&h).contains("a.csv"), "{}", title(&h));
    h.keys("q j j z <CR>").await;
    assert!(status(&h).starts_with(":open ") && status(&h).ends_with("data"), "{}", status(&h));
    h.type_("parquet").await;
    h.pump().await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    assert_eq!(first_cell(&h), "1", "{}", h.screen());
    // dir_hidden and <C-r>
    h.keys("q").await;
    h.ex("set dir_hidden true").await;
    h.keys("<C-r>").await;
    h.pump().await;
    assert!(title(&h).contains("row 3/4"), "{}", title(&h));
    h.ex("set dir_hidden false").await;
    // <C-r> drops the selection: row ids now number another listing
    h.keys("<C-r>").await;
    h.pump().await;
    h.keys("g s <C-r>").await;
    h.pump().await;
    assert!(h.app.sheets.active().view.selected.is_empty());
    // on a file's sheet, ` opens the file's own directory; on a derived
    // sheet, the sheet it came from
    h.keys("g g <CR>").await;
    h.pump().await;
    assert!(title(&h).contains("a.csv"), "{}", title(&h));
    h.keys("F").await;
    h.keys("`").await;
    assert!(h.app.sheets.active().name.ends_with("a.csv"), "{}", title(&h));
    h.keys("`").await;
    h.pump().await;
    assert!(title(&h).contains("files") && title(&h).contains("row 1/3"), "{}", title(&h));
}

/// A failed open names the file once.
#[tokio::test(flavor = "multi_thread")]
async fn open_error_names_the_file_once() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("x.json");
    std::fs::write(&bad, "{").unwrap();
    let mut h = csv(b"a\n1\n").await;
    h.ex(&format!("open {}", bad.display())).await;
    h.pump().await;
    let path = bad.display().to_string();
    assert_eq!(status(&h).matches(path.as_str()).count(), 1, "{}", status(&h));
}

/// S-75: a `.txt` opens as a line per row in `text`, as VisiData; one whose
/// first line has a tab opens as TSV. The directory sheet opens both.
#[tokio::test(flavor = "multi_thread")]
async fn text_files_open_as_lines_or_tsv() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.txt"), "first line\nsecond, with a comma\n").unwrap();
    std::fs::write(dir.path().join("export.txt"), "a\tb\n1\t2\n").unwrap();
    std::fs::write(dir.path().join("README"), "hello\n").unwrap();
    let mut h = Harness::new(1).await;
    h.ex(&format!("open {}", dir.path().join("notes.txt").display())).await;
    assert_eq!(csv_text(h.app.sheets.active(), b'|'), "text\nfirst line\nsecond, with a comma\n");
    h.ex(&format!("open {}", dir.path().join("export.txt").display())).await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "a,b\n1,2\n");
    h.ex(&format!("open {}", dir.path().display())).await;
    h.ex("select filename = 'README'").await;
    h.keys("g <CR>").await;
    assert_eq!(csv_text(h.app.sheets.active(), b','), "text\nhello\n", "{}", h.screen());
}

/// S-75: a binary file with a text name is refused, not shown as garbage.
#[tokio::test(flavor = "multi_thread")]
async fn binary_file_with_a_text_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blob");
    std::fs::write(&path, b"PK\x03\x04\0\0binary").unwrap();
    let mut h = Harness::new(1).await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(status(&h).contains("unknown format"), "{}", h.screen());
}

/// S-65 §2.2: `+col:row` (row from 0) puts the cursor there once the rows land.
#[tokio::test(flavor = "multi_thread")]
async fn start_position_moves_the_cursor_once_loaded() {
    let mut rows = String::from("a,b\n");
    for i in 0..50 {
        rows += &format!("{i},{}\n", i * 10);
    }
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    tmp.write_all(rows.as_bytes()).unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::from_source(0, loaded), None, None);
    app.start_at(vec![Some("b:30".into())]);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    h._tmp = Some(tmp);
    assert_eq!(h.app.current_column_name().as_deref(), Some("b"));
    assert_eq!(h.app.sheets.active().cursor_value("a").map(|v| v.to_string()), Some("30".into()));
    h.keys("j").await;
    assert_eq!(h.app.sheets.active().cursor_value("a").map(|v| v.to_string()), Some("31".into()));
}

/// S-65 §2.2: each `+col:row` goes to the file named before it. The first
/// file is on top; the second moves its cursor once `q` uncovers and loads it.
#[tokio::test(flavor = "multi_thread")]
async fn start_positions_follow_their_files() {
    let dir = tempfile::tempdir().unwrap();
    let open = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        crate::reader::open(path.as_os_str(), None).unwrap()
    };
    let first = open("one.csv", "a\n10\n11\n12\n");
    let second = open("two.csv", "x,y\n1,p\n2,q\n3,r\n");
    let mut app = App::with_files(first, vec![second], None, None);
    app.start_at(vec![Some("2".into()), Some("y:1".into())]);
    app.spawn_materialize();
    let mut h = Harness::from_app(app).await;
    assert_eq!(h.app.sheets.active().cursor_value("a").map(|v| v.to_string()), Some("12".into()));
    h.keys("q").await;
    h.pump().await;
    assert!(h.app.sheets.active().name.contains("two"), "{}", h.screen());
    assert_eq!(h.app.current_column_name().as_deref(), Some("y"));
    assert_eq!(h.app.sheets.active().cursor_value("x").map(|v| v.to_string()), Some("2".into()));
}

/// `:save-col` and `:save-col-keys` (S-101): one column, or the keys and it.
#[tokio::test(flavor = "multi_thread")]
async fn save_col_writes_the_column() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.csv");
    std::fs::write(&own, "id,name,grp\n1,a,x\n2,b,y\n").unwrap();
    let mut h = csv(b"id,name,grp\n1,a,x\n2,b,y\n").await;
    let out = dir.path().join("out.csv");
    let read = || std::fs::read_to_string(&out).unwrap();
    h.keys("l l ! h").await;
    let col = h.current_column();
    h.ex(&format!("save-col {}", out.display())).await;
    assert!(read().starts_with(&format!("{col}\n")), "{}", read());
    assert_eq!(read().lines().next().unwrap().split(',').count(), 1);
    // the file exists: `y` writes it, as `:save`
    h.keys("g l").await;
    h.ex(&format!("save-col-keys {}", out.display())).await;
    assert_eq!(status(&h), format!("{} exists; overwrite? y/N", out.display()));
    h.keys("y").await;
    assert_eq!(read(), "grp,name\nx,a\ny,b\n", "{}", status(&h));
    h.ex(&format!("open {}", own.display())).await;
    h.ex(&format!("save-col {}", own.display())).await;
    assert!(status(&h).ends_with("is this sheet's own file"), "{}", status(&h));
}
