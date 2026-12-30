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

/// The steps after a question go on once it is answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_replay_goes_on_after_the_answer() {
    let log = "open-file DIR/orders.csv\naddcol-shell {\"command\": \"echo sent\"}\n\
               col k\nsort-desc\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert!(h.app.confirm.is_some(), "{}", status(&h));
    assert!(h.app.sheets.active().view.sort.is_empty(), "the sort waits");
    h.keys("y").await;
    let csv = view_csv(&h);
    assert!(csv.contains("sent"), "{csv}{}", status(&h));
    let keys: Vec<_> = csv.lines().skip(1).map(|l| &l[..1]).collect();
    assert_eq!(keys, ["b", "a", "a"], "{csv}");
    assert_eq!(h.app.sheets.active().view.sort.len(), 1, "{}", status(&h));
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

/// `vdrs -p log` with no file: the sheet it starts on goes when the log opens one.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_without_a_file_starts_with_no_sheet() {
    let (_dir, path) = dir("log.vdx", "open-file DIR/orders.csv\ncol n\nsort-asc\n");
    let mut h = Harness::new(1).await;
    let log = crate::vdlog::read(&path, &[]).unwrap();
    h.app.start(Script::Log { log, blank: true });
    h.pump().await;
    assert_eq!(h.app.sheets.len(), 1, "{}", status(&h));
    assert_eq!(view_csv(&h), "k,n\na,1\nb,2\na,3\n", "{}", status(&h));
    h.keys("g U").await;
    assert_eq!(h.app.sheets.len(), 1, "the first sheet is not kept to reopen");
}

/// Option `replay_wait`: a pause between the steps, not inside one.
#[tokio::test(flavor = "multi_thread")]
async fn replay_wait_pauses_between_steps() {
    let log = "option global replay_wait 0.3\nopen-file DIR/orders.csv\ncol n\nsort-asc\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    let t = std::time::Instant::now();
    h.ex(&format!("source {path}")).await;
    let took = t.elapsed();
    assert_eq!(view_csv(&h), "k,n\na,1\nb,2\na,3\n", "{}", status(&h));
    assert!(took >= std::time::Duration::from_millis(600), "two waits: {took:?}");
    // a script of vdrs's own has no wait
    assert!(h.app.replay_pause().is_none());
}

/// Option `replay_ignore_errors`: a step that fails is left out, also one that
/// fails before its command; the ones after it run.
#[tokio::test(flavor = "multi_thread")]
async fn replay_ignore_errors_goes_on() {
    let log = "option global replay_ignore_errors true\nopen-file DIR/orders.csv\n\
               select-expr n > 1\nsheet nope\nkey-col\nsheet orders\ncol nope\nkey-col\n\
               col n\nsort-asc\nno-such-command\n";
    let (_dir, path) = dir("log.vdx", log);
    let mut h = csv(b"z\n1\n").await;
    h.ex(&format!("source {path}")).await;
    assert_eq!(view_csv(&h), "k,n\na,1\nb,2\na,3\n", "{}", status(&h));
    assert_eq!(status(&h), "log.vdx:11: no-such-command: not in vdrs; skipped");
    assert_eq!(h.app.replay.warnings.len(), 4, "{:?}", h.app.replay.warnings);
}
