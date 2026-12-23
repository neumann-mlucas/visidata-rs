//! Replay of VisiData logs (S-103).

use super::*;

const DATA: &[u8] = b"k,n\na,1\nb,2\na,3\n";

/// A temp dir with `orders.csv` and `log`, whose `DIR` is the dir.
fn dir(name: &str, log: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("orders.csv"), DATA).unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, log.replace("DIR", dir.path().to_str().unwrap())).unwrap();
    let path = path.display().to_string();
    (dir, path)
}

const VDX: &str = "#!vd -p\nopen-file DIR/orders.csv\ncol n\ntype-int\ncol n\nrow 1\nedit-cell 7\n\
                   col k\nkey-col\ncol n\nrow キb\nselect-row\nsheet orders\ndup-selected\n";

/// `:source` of a log opens its file, goes to each step's column and row
/// (by number or key) and answers the prompts with the inputs.
#[tokio::test(flavor = "multi_thread")]
async fn source_replays_a_visidata_log() {
    let (_dir, path) = dir("log.vdx", VDX);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert_eq!(view_csv(&h), "k,n\nb,7\n", "{}", status(&h));
    assert_eq!(h.app.sheets.iter().count(), 3);
}

/// An error names the file, the line and the command, and stops the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_replay_error_names_its_line() {
    for (log, want) in [
        ("select-expr n > 1", "log.vdx:2: select-expr: Python expression `n > 1`: vdrs takes SQL"),
        ("no-such-command", "log.vdx:2: no-such-command: not in vdrs"),
        ("sheet nope\nkey-col", "log.vdx:3: key-col: no sheet named nope"),
        ("col nope\nkey-col", "log.vdx:3: key-col: no column nope on orders"),
        ("row 9\nselect-row", "log.vdx:3: select-row: no row 9 on orders"),
        ("row キzz\nselect-row", "log.vdx:3: select-row: no row with the keys zz on orders"),
    ] {
        let log = format!("open-file DIR/orders.csv\n{log}\ndelete-row\n");
        let (_dir, path) = dir("log.vdx", &log);
        let mut h = csv(b"z\n1\n").await;
        h.ex(&format!("source {path}")).await;
        assert_eq!(status(&h), format!("{want}; stopped, 1 steps not run"));
        assert_eq!(view_csv(&h), std::str::from_utf8(DATA).unwrap());
    }
    let (_dir, path) = dir("bad.vdj", "{}\n{\"longname\": \n");
    let mut h = csv(DATA).await;
    h.ex(&format!("source {path}")).await;
    assert!(status(&h).contains("bad.vdj:2: "), "{}", status(&h));
}

/// An option vdrs doesn't have is a warning; the steps after it run.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_option_warns() {
    let log = "option global faker_salt x\noption global null_value a\n\
               option orders delimiter ;\nopen-file DIR/orders.csv\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert_eq!(h.app.sheets.iter().count(), 2, "{}", status(&h));
    let warned = |w: &str| h.app.statuses.iter().any(|s| s.text.contains(w));
    assert!(warned("log.vdx:1: set-option: skipped: option faker_salt is not in vdrs"));
    assert!(warned("log.vdx:3: set-option: skipped: option delimiter for orders only"));
    assert!(!warned("null_value is"));
}

/// `:open` of a log shows its commands; `x` runs one, `gx` all.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_visidata_log_replays_its_rows() {
    let (_dir, path) = dir("log.vdx", VDX);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("open {path}")).await;
    assert!(view_csv(&h).starts_with("sheet,col,row,longname,input"), "{}", view_csv(&h));
    h.keys("j x").await;
    assert!(status(&h).contains("log.vdx row 2: type-int: no column n"), "{}", status(&h));
    h.keys("g x").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "k,n\nb,7\n", "{}", status(&h));
}

/// `sort-asc-add` puts a column at the end of the sort, also one it has.
#[tokio::test(flavor = "multi_thread")]
async fn sort_add_moves_a_column_to_the_end() {
    let log = "open-file DIR/orders.csv\ncol k\nsort-desc-add\ncol n\nsort-asc-add\n\
               col k\nsort-desc-add\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    let sort = &h.app.sheets.active().view.sort;
    let sort: Vec<&str> = sort.iter().map(|k| k.column.as_str()).collect();
    assert_eq!(sort, ["n", "k"], "{}", status(&h));
}

/// A shell command in a log runs only after a `y`.
#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_shell_command_asks() {
    let log = "open-file DIR/orders.csv\naddcol-shell {\"command\": \"touch DIR/ran\"}\nkey-col\n";
    let (dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert!(h.app.confirm.is_some(), "{}", status(&h));
    h.keys("n").await;
    let want = "log.vdx:2: addcol-shell: addcol-shell: not run; stopped, 1 steps not run";
    assert_eq!(status(&h), want);
    assert!(!dir.path().join("ran").exists());
}

/// VisiData sorts the rows in place: a sort that goes still orders the ties.
#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_sort_keeps_the_order_of_its_ties() {
    let log = "open-file DIR/orders.csv\ncol n\nsort-desc\ncol k\nsort-asc\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert_eq!(view_csv(&h), "k,n\na,3\na,1\nb,2\n", "{}", status(&h));
}
