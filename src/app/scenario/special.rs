//! Commands of one kind of sheet (S-101 §5): columns, sheets list, describe,
//! directory and pivot.

use super::*;

async fn open(h: &mut Harness, dir: &std::path::Path, name: &str, body: &str) -> SheetId {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    h.ex(&format!("open {}", path.display())).await;
    h.app.sheets.active().id
}

/// `&` on the columns sheet joins the sheets of the selected columns on them,
/// under the first sheet's names, and leaves the sheets' own keys.
#[tokio::test(flavor = "multi_thread")]
async fn join_the_sheets_of_the_selected_columns() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"b,id,k\nx,2,old\ny,3,old\n").await;
    let right = h.app.sheets.active().id;
    // the last sheet's columns are on top: it is the left one
    let left = open(&mut h, dir.path(), "l.csv", "k,a\n1,u\n2,v\n").await;
    h.keys("g C").await;
    h.prompt("&", "full").await;
    assert!(status(&h).ends_with("select columns of two or more sheets (s)"), "{}", status(&h));
    // rows: k a, b id k
    h.keys("s g j k s").await;
    h.prompt("&", "sideways").await;
    assert!(status(&h).starts_with("usage: :join-sheets-cols"), "{}", status(&h));
    h.prompt("&", "full").await;
    let result = h.app.sheets.active().name.clone();
    // the right sheet's own `k` moves aside
    assert_eq!(view_csv(&h), "k,a,b,k_1\n1,u,,\n2,v,x,old\n3,,y,old\n", "{}", status(&h));
    // edits reach the source column under its own name
    h.keys("g j g l").await; // k_1: the right sheet's k
    h.prompt("e", "new").await;
    h.keys("g h").await;
    h.prompt("e", "4").await; // k: the right sheet's id
    let s = h.app.sheets.find_by_id(right).unwrap();
    assert_eq!(csv_text(s, b','), "b,id,k\nx,2,old\ny,34,oldnew\n");
    h.ex("refresh").await;
    assert_eq!(view_csv(&h), "k,a,b,k_1\n1,u,,\n2,v,x,old\n34,,y,oldnew\n", "{}", status(&h));
    assert_eq!(h.app.sheets.active().name, result);
    for id in [left, right] {
        assert!(h.app.sheets.find_by_id(id).unwrap().view.keys.is_empty());
    }
    h.keys("q").await;
    h.ex("join-cols-inner").await;
    assert_eq!(view_csv(&h), "k,a,b,k_1\n2,v,x,old\n", "{}", status(&h));
    h.keys("q g g j s").await; // k a, id: 2 and 1
    h.ex("join-cols-inner").await;
    assert!(status(&h).ends_with("on each sheet, not 2 and 1"), "{}", status(&h));
    h.keys("q").await;
    h.ex("join-sheets-cols full").await;
    assert_eq!(status(&h), "only on the columns sheet (C)");
}

/// `gz@` and `gz%` cast the selected columns, one undo step on their sheet.
#[tokio::test(flavor = "multi_thread")]
async fn customdate_and_floatsi_of_the_selected_columns() {
    let mut h = csv(b"d,e,n\n03/02/2024,04/02/2024,1.2k\n").await;
    h.keys("C s s").await;
    h.prompt("g z @", "%d/%m/%Y").await;
    h.keys("g u g j s g z %").await;
    h.keys("q").await;
    let casts = h.app.sheets.active().view.type_casts.len();
    assert_eq!(casts, 3, "{}", h.screen());
    assert_eq!(view_csv(&h), "d,e,n\n2024-02-03,2024-02-04,1200.0\n");
    h.keys("g z %").await;
    assert_eq!(status(&h), "only on the columns sheet (C)");
}

/// `gCtrl+R` on the sheets list reads the files again, then rebuilds the
/// sheets made from them; it asks once about unsaved edits.
#[tokio::test(flavor = "multi_thread")]
async fn reload_the_selected_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k\na\n").await;
    let first = h.app.sheets.active().source.path.clone().unwrap();
    open(&mut h, dir.path(), "b.csv", "k\nx\ny\n").await;
    h.keys("F").await;
    h.keys("F").await; // a freq sheet of the freq sheet's `k`
    std::fs::write(&first, "k\na\nb\n").unwrap();
    std::fs::write(dir.path().join("b.csv"), "k\nx\ny\nz\n").unwrap();
    h.keys("g <C-r>").await;
    assert_eq!(status(&h), "reload-selected: only on the sheets list (S)");
    h.keys("S g <C-r>").await;
    h.pump().await;
    assert_eq!(status(&h), "reloaded 4 sheets");
    h.keys("q").await;
    assert_eq!(h.app.sheets.active().window().map(|w| w.height()), Some(3), "{}", h.screen());
    h.keys("q q").await;
    assert_eq!(view_csv(&h), "k\nx\ny\nz\n");
    h.keys("d S g <C-r>").await;
    assert_eq!(status(&h), "reload and discard 1 edit? y/N");
    h.keys("n q").await;
    assert_eq!(view_csv(&h), "k\ny\nz\n");
    h.keys("S g <C-r> y").await;
    h.pump().await;
    h.keys("q").await;
    assert_eq!(view_csv(&h), "k\nx\ny\nz\n");
    // only the selected one
    std::fs::write(&first, "k\nc\n").unwrap();
    h.keys("S g j s g <C-r>").await;
    assert_eq!(status(&h), "reloaded 1 sheet");
}

/// `gC`, `gCtrl+S`, `zCtrl+C` and `gzCtrl+C` on the sheets list act on the
/// selected sheets, and the cursor row's.
#[tokio::test(flavor = "multi_thread")]
async fn sheets_list_commands_on_the_selected_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"a\n1\n").await;
    open(&mut h, dir.path(), "b.csv", "b\n1\n").await;
    open(&mut h, dir.path(), "c.csv", "c\n1\n").await;
    h.keys("g C").await;
    assert_eq!(h.app.sheets.active().row_count(), Some(3), "every sheet");
    h.keys("q S").await;
    for (keys, cmd) in [("g C", "columns-selected"), ("g z <C-c>", "cancel-rows")] {
        h.keys(keys).await;
        assert_eq!(status(&h), format!("{cmd}: select sheets on the stack first (s)"));
    }
    h.prompt("g <C-s>", "x/").await;
    assert_eq!(status(&h), "save-selected: select sheets on the stack first (s)");
    h.keys("g g s s").await;
    let out = dir.path().join("out");
    h.prompt("g <C-s>", &format!("{}/", out.display())).await;
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "{}", status(&h));
    h.prompt("g <C-s>", &format!("{}/", out.display())).await;
    assert!(status(&h).starts_with("2 files exist in"), "{}", status(&h));
    h.keys("y").await;
    assert!(status(&h).starts_with("saved 2 sheets"), "{}", status(&h));
    h.keys("g C").await;
    assert_eq!(h.app.sheets.active().row_count(), Some(2), "{}", h.screen());
    h.keys("q").await;
    h.keys("z <C-c>").await;
    assert_eq!(status(&h), "no background jobs");
    h.keys("q z <C-c>").await;
    assert_eq!(status(&h), "cancel-row: only on the sheets list (S)");
}

/// `:refresh` of a sheet joined from three.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_a_join_of_three_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"k,a\n1,u\n").await;
    h.keys("!").await;
    open(&mut h, dir.path(), "b.csv", "k,b\n1,v\n").await;
    h.keys("!").await;
    open(&mut h, dir.path(), "c.csv", "k,c\n1,w\n").await;
    h.keys("!").await;
    h.ex("join-all inner").await;
    assert_eq!(view_csv(&h), "k,c,b,a\n1,w,v,u\n");
    // an edit of the first sheet, inside the inner join
    let joined = h.app.sheets.active().name.clone();
    std::fs::write(dir.path().join("c.csv"), "k,c\n1,new\n").unwrap();
    h.keys("<C-^> z <C-r>").await;
    assert_eq!(view_csv(&h), "k,c\n1,new\n", "{}", status(&h));
    h.keys("<C-^>").await;
    assert_eq!(h.app.sheets.active().name, joined);
    h.ex("refresh").await;
    assert_eq!(view_csv(&h), "k,c,b,a\n1,new,v,u\n", "{}", status(&h));
}

/// `zEnter` on a describe sheet opens the rows behind the statistic.
#[tokio::test(flavor = "multi_thread")]
async fn dive_into_a_described_statistic() {
    let mut h = csv(b"k,v\na,1\nb,3\nc,3\nd,\n").await;
    h.keys("I").await;
    h.keys("j").await;
    for (stat, rows) in [("max", "b,3\nc,3\n"), ("nulls", "d,\n")] {
        h.prompt("c", &format!("^{stat}$")).await;
        assert_eq!(h.current_column(), stat);
        h.keys("z <CR>").await;
        assert_eq!(view_csv(&h), format!("k,v\n{rows}"), "{}", status(&h));
        assert!(h.app.sheets.active().name.ends_with(&format!("_v_{stat}")));
        h.ex("refresh").await;
        assert_eq!(view_csv(&h), format!("k,v\n{rows}"), "{}", status(&h));
        h.keys("q").await;
    }
    h.keys("k").await;
    h.prompt("c", "^mean$").await;
    h.keys("z <CR>").await;
    assert_eq!(status(&h), "no mean for k");
    h.prompt("c", "^nulls$").await;
    h.ex("dive-cell").await;
    assert_eq!(status(&h), "dive: no rows behind nulls of k");
}

async fn dir_sheet(root: &std::path::Path) -> Harness {
    let loaded = crate::reader::open(root.as_os_str(), None).unwrap();
    let mut app = App::new(Sheet::opened(0, loaded), None, None);
    app.spawn_materialize();
    Harness::from_app(app).await
}

/// `y` / `gy` on a directory sheet copy files into a directory, never over
/// one that is there; `Ctrl+O` / `gCtrl+O` hand them to the editor.
#[tokio::test(flavor = "multi_thread")]
async fn copy_and_edit_files_of_a_directory_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let (src, out) = (dir.path().join("src"), dir.path().join("out dir"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    for f in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(src.join(f), f).unwrap();
    }
    let read = |f: &str| std::fs::read_to_string(out.join(f)).unwrap();
    let mut h = dir_sheet(&src).await;
    let to = crate::action::quote_arg(&out.display().to_string());
    h.prompt("c", "^filename$").await;
    h.keys("[").await; // from newest first
    h.keys("g y").await;
    assert_eq!(status(&h), "no rows selected");
    h.prompt("y", &to).await;
    assert!(status(&h).starts_with("copied 1 file to "), "{}", status(&h));
    assert_eq!(read("a.txt"), "a.txt");
    std::fs::write(out.join("a.txt"), "mine").unwrap();
    h.keys("g s").await;
    h.prompt("g y", &to).await;
    let errors = h.app.toast.clone().unwrap_or_default() + &status(&h);
    assert!(errors.contains("copied 2 files"), "{errors}");
    assert_eq!(read("a.txt"), "mine", "never overwritten");
    assert_eq!((read("b.txt"), read("c.txt")), ("b.txt".into(), "c.txt".into()));
    h.prompt("y", "/no/such/dir").await;
    assert_eq!(status(&h), "copy: /no/such/dir is not a directory");
    h.keys("<C-o>").await;
    let files = |h: &mut Harness| -> Vec<String> {
        let name = |r| match r {
            TerminalRequest::EditFile(f) => f.file_name().unwrap().to_string_lossy().into_owned(),
            _ => panic!("not a file to edit"),
        };
        h.app.terminal_requests.drain(..).map(name).collect()
    };
    assert_eq!(files(&mut h), ["a.txt"]);
    h.keys("g <C-o>").await;
    assert_eq!(files(&mut h), ["a.txt", "b.txt", "c.txt"]);
    // elsewhere `y` copies the row, and a file has no meaning
    h = csv(b"a\n1\n").await;
    h.keys("y").await;
    assert!(h.app.prompt.input.is_none());
    h.ex(&format!("copy-row {to}")).await;
    assert_eq!(status(&h), "copying a file: only on a directory sheet");
}

/// A directory goes with everything in it, and never into itself.
#[tokio::test(flavor = "multi_thread")]
async fn copy_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let (root, out) = (dir.path().join("root"), dir.path().join("out"));
    std::fs::create_dir_all(root.join("d/in")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(root.join("d/in/f"), "x").unwrap();
    std::os::unix::fs::symlink("in/f", root.join("d/link")).unwrap();
    let mut h = dir_sheet(&root).await;
    h.ex(&format!("copy-row {}", root.join("d/in").display())).await;
    assert!(status(&h).starts_with("copy: copied 0 files"), "{}", status(&h));
    h.ex(&format!("copy-row {}", out.display())).await;
    assert_eq!(std::fs::read_to_string(out.join("d/in/f")).unwrap(), "x", "{}", status(&h));
    assert_eq!(std::fs::read_link(out.join("d/link")).unwrap().to_str(), Some("in/f"));
}

/// `:addcol-aggr` adds a column to a pivot: each row's group of the parent,
/// whatever the pivoted value. `U` takes it back, a refresh computes it again.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggr_on_a_pivot() {
    let mut h = csv(b"r,p,q,n\nw,a,1,x\ne,b,2,y\nw,b,4,x\n,a,8,\n").await;
    h.ex("addcol-aggr sum").await;
    assert_eq!(status(&h), "addcol-aggr: only on a pivot sheet (W)");
    h.ex("pivot r p q agg=sum").await;
    h.ex("addcol-aggr mean").await;
    assert_eq!(status(&h), "addcol-aggr: r is not an aggregation column");
    h.prompt("c", "^a$").await;
    h.ex("addcol-aggr nope").await;
    assert!(status(&h).starts_with("addcol-aggr: no aggregator \"nope\""), "{}", status(&h));
    h.ex("addcol-aggr max").await;
    assert_eq!(h.current_column(), "q_max");
    let with = "r,a,q_max,b\nw,1,4,4\ne,,2,2\n,8,8,\n";
    assert_eq!(view_csv(&h), with, "{}", status(&h));
    h.ex("addcol-aggr max").await;
    assert_eq!(status(&h), "addcol-aggr: column q_max already exists");
    h.keys("e 9 <CR>").await;
    assert!(status(&h).contains("readonly column q_max"), "{}", status(&h));
    h.keys("U").await;
    assert_eq!(view_csv(&h), "r,a,b\nw,1,4\ne,,2\n,8,\n");
    h.keys("R").await;
    assert_eq!(view_csv(&h), with);
    h.ex("addcol-aggr \"count min\" q_max").await;
    assert_eq!(h.current_column(), "q_count", "{} {}", status(&h), view_csv(&h));
    assert_eq!(view_csv(&h).lines().next(), Some("r,a,q_max,q_count,q_min,b"));
    // the parent changes: the pivot and its added columns follow
    h.keys("<C-^>").await;
    h.prompt("c", "^n$").await;
    h.prompt("|", "x").await;
    h.keys("g d <C-^>").await;
    h.ex("refresh").await;
    let left = view_csv(&h);
    assert!(left.starts_with("r,") && left.contains("q_max") && left.contains("q_min"), "{left}");
    assert!(!left.contains("\nw,"), "{left}");
    // an edit makes the pivot a copy
    h.prompt("c", "^r$").await;
    h.keys("e z <CR>").await;
    h.ex("addcol-aggr last q_max").await;
    assert_eq!(status(&h), "addcol-aggr: not after an edit of the pivot");
    // the undo of the edit takes the copy away
    h.keys("U").await;
    h.ex("addcol-aggr sum q_max").await;
    assert!(view_csv(&h).contains("q_sum"), "{}: {}", status(&h), view_csv(&h));
}

/// The source of a `W` column: the counted column, or the aggregated one its
/// name begins with.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggr_finds_the_source_column() {
    let mut h = csv(b"r,p,q,q_sum\nw,a,1,5\nw,b,4,6\n").await;
    h.keys("! l W").await;
    h.keys("l").await;
    h.ex("addcol-aggr distinct").await;
    assert_eq!(view_csv(&h), "r,a,p_distinct,b\nw,1,2,1\n", "{}", status(&h));
    h.keys("q").await;
    for c in ["q", "q_sum"] {
        h.prompt("c", &format!("^{c}$")).await;
        h.prompt("+", "sum").await;
    }
    h.prompt("c", "^p$").await;
    h.keys("W").await;
    h.prompt("c", "^q_sum_sum_a$").await;
    h.ex("addcol-aggr max").await;
    assert_eq!(h.current_column(), "q_sum_max", "{}", status(&h));
}
