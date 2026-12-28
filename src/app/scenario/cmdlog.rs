//! The command log (S-103).

use super::*;

/// The log sheet on top, as `sheet|col|row|command|keys` lines.
fn log(h: &Harness) -> Vec<String> {
    let df = h.app.sheets.active().window().expect("loaded").clone();
    let cell = |c: &str, i: usize| {
        let c = df.column(c).unwrap().str().unwrap();
        c.get(i).unwrap_or("").to_string()
    };
    (0..df.height())
        .map(|i| ["sheet", "col", "row", "command", "keys"].map(|c| cell(c, i)).join("|"))
        .collect()
}

/// The commands of the log sheet on top, less the `open` row.
fn commands(h: &Harness) -> Vec<String> {
    let rows = log(h).into_iter().map(|l| l.split('|').nth(3).unwrap_or("").to_string());
    rows.filter(|c| !c.starts_with("o ") && !c.starts_with("open ") && !c.starts_with("e "))
        .collect()
}

const DATA: &[u8] = b"k,n\na,1\nb,2\na,3\n";

/// `D`: a row per command with its cursor and keys; moves, searches, a
/// cancelled prompt and a command that fails leave none.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_has_a_row_per_command() {
    let mut h = csv(DATA).await;
    h.keys("j l ]").await;
    h.prompt("/", "a").await;
    h.keys("=").await;
    h.type_no_enter("x = n").await;
    h.keys("<Esc>").await;
    h.prompt("=", "x = n * 2").await;
    h.ex("hide nope").await;
    h.ex("set disp_hints false").await;
    h.ex("set disp_hints").await;
    h.keys("D").await;
    assert!(title(&h).contains("_cmdlog"), "{}", title(&h));
    let rows = log(&h);
    assert_eq!(rows.len(), 4, "{rows:#?}");
    assert!(rows[1].contains("|n|1|") && rows[1].ends_with("|]"), "{rows:#?}");
    assert!(rows[2].contains("|n|") && rows[2].ends_with("derive x = n * 2|="), "{rows:#?}");
    assert_eq!(rows[3], "|||set disp_hints false|:");
}

/// `U` takes a command out, redo puts it back, a new command after `U`
/// leaves the old one out. `<C-r>` reads the log again.
#[tokio::test(flavor = "multi_thread")]
async fn undo_takes_a_command_out_of_the_log() {
    let mut h = csv(DATA).await;
    h.keys("] l ^").await;
    h.type_("m").await;
    h.keys("U D").await;
    let one = commands(&h);
    assert_eq!(one.len(), 1, "{one:?}");
    h.keys("q R D").await;
    assert_eq!(commands(&h).len(), 2, "{:?}", commands(&h));
    h.keys("q U !").await;
    h.keys("D").await;
    let now = commands(&h);
    assert_eq!(now.len(), 2, "{now:?}");
    assert_eq!(now[0], one[0]);
    assert!(!now[1].contains("rename"), "{now:?}");
    h.keys("<C-r>").await;
    assert_eq!(commands(&h), now);
    assert_eq!(h.app.sheets.iter().count(), 2, "one log sheet");
}

/// `D` on a derived sheet has its source's commands, `zD` its own, `gD` all.
#[tokio::test(flavor = "multi_thread")]
async fn the_scopes_of_the_log() {
    let mut h = csv(DATA).await;
    h.keys("] F").await;
    h.keys("[ D").await;
    let chain = commands(&h);
    assert_eq!(chain.len(), 3, "{chain:?}");
    h.keys("q z D").await;
    assert_eq!(commands(&h), chain[1..], "the freq that made it, and its sort");
    h.keys("q q D").await;
    assert_eq!(commands(&h), chain[..2]);
    h.keys("q g D").await;
    assert_eq!(commands(&h), chain);
    assert!(title(&h).contains("cmdlog"), "{}", title(&h));
}

/// A range is one row, also from visual mode; `.` and a macro log steps.
#[tokio::test(flavor = "multi_thread")]
async fn ranges_and_repeats_in_the_log() {
    let mut h = csv(DATA).await;
    h.ex("1,2 d").await;
    h.keys("D").await;
    assert_eq!(commands(&h), ["1,2 d"]);
    h.keys("q U").await;
    h.keys("m ] l ! m").await;
    h.type_("<F5>").await;
    h.keys("g D").await;
    let once = commands(&h);
    assert_eq!(once.len(), 2, "{once:?}");
    h.keys("q <F5>").await;
    h.pump().await;
    h.keys("g D").await;
    assert_eq!(commands(&h), [&once[..], &once[..]].concat());
}

/// A log sheet's own commands are not logged, and an option changed on the
/// options sheet is a `set`.
#[tokio::test(flavor = "multi_thread")]
async fn sheets_about_vdrs_are_not_logged() {
    let mut h = csv(DATA).await;
    h.keys("D ] q O").await;
    h.prompt("/", "^disp_hints$").await;
    h.keys("<CR>").await;
    h.keys("q D").await;
    assert_eq!(commands(&h), ["set disp_hints false"]);
}

/// A Lua command that opens a sheet is a row; one that runs ex lines shows
/// these.
#[tokio::test(flavor = "multi_thread")]
async fn lua_commands_in_the_log() {
    let mut h = csv(DATA).await;
    let lua = r#"
        vd.command("steps", function() vd.exec("sort -n") end)
        vd.command("sheet", function()
            vd.push_sheet { name = "s", columns = { "n" }, rows = { { 1 } } }
        end)
    "#;
    h.load_lua(lua);
    h.ex("steps").await;
    h.keys("D").await;
    let c = commands(&h);
    assert_eq!(c.len(), 1, "{c:?}");
    assert!(c[0].contains("sort"), "{c:?}");
    h.keys("q").await;
    h.ex("sheet a b").await;
    h.keys("] D").await;
    let c = commands(&h);
    assert_eq!(c.len(), 3, "{c:?}");
    assert_eq!(c[1], "sheet a b");
}

/// A sheet that a `vd.query` function opens makes its command a row, once,
/// on the sheet the command ran on (S-16).
#[tokio::test(flavor = "multi_thread")]
async fn lua_queries_in_the_log() {
    let mut h = csv(DATA).await;
    let lua = r#"
        local function query(fn) return function() vd.query("SELECT * FROM self", fn) end end
        vd.command("ask", query(function(r) vd.toast(#r.rows) end))
        vd.command("copy", query(function(r) vd.push_sheet(r) vd.push_sheet(r) end))
        vd.command("steps", query(function(r) vd.push_sheet(r) vd.exec("sort -n") end))
        vd.command("twice", function()
            query(vd.push_sheet)()
            query(vd.push_sheet)()
        end)
    "#;
    h.load_lua(lua);
    h.ex("ask").await;
    h.ex("copy").await;
    h.keys("q q").await;
    h.ex("twice").await;
    h.keys("q q").await;
    h.ex("steps").await;
    h.keys("q D").await;
    assert_eq!(commands(&h), ["copy", "twice", "# steps"]);
}

/// `<C-d>` writes a script that gives the same sheets again.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_log_gives_the_sheets_again() {
    let mut h = csv(DATA).await;
    h.prompt("l =", "x = n * 2").await;
    h.keys("h h").await;
    h.keys("j g C").await;
    h.keys("q F").await;
    h.keys("[ q").await;
    h.prompt("^", "key").await;
    h.keys("V j d").await;
    let want = view_csv(&h);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.vdrs");
    h.keys("<C-d>").await;
    assert!(h.screen().contains("save-cmdlog"), "{}", h.screen());
    h.keys("<C-u>").await;
    h.type_(&format!("save-cmdlog {}", path.display())).await;
    assert!(status(&h).starts_with("saved "), "{}", status(&h));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("jump-sheet"), "{text}");
    let mut again = csv(b"z\n1\n").await;
    again.ex(&format!("source {}", path.display())).await;
    assert_eq!(view_csv(&again), want, "{text}\n{}", status(&again));
    // over a file: asks; a VisiData log: no
    h.ex(&format!("save-cmdlog {}", path.display())).await;
    assert!(h.screen().contains("overwrite?"), "{}", h.screen());
    h.keys("n").await;
    h.ex("save-cmdlog /no/x.vdj").await;
    assert!(status(&h).contains("does not write VisiData logs"), "{}", status(&h));
}

/// `x` runs one row on its sheet, `gx` all of them, an error stops the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_sheet_replays_its_rows() {
    let mut h = csv(DATA).await;
    h.keys("j j d D G x").await;
    assert_eq!(view_csv(&h), "k,n\na,1\n", "{}", status(&h));
    h.keys("D g x").await;
    h.pump().await;
    // gx opens the file again and deletes from the new sheet only
    let logs = |h: &Harness| {
        let log = |s: &&crate::sheet::Sheet| matches!(s.origin, Origin::CommandLog { .. });
        h.app.sheets.iter().filter(log).count()
    };
    assert_eq!((h.app.sheets.iter().count(), logs(&h)), (4, 2), "{}", status(&h));
    assert_eq!(view_csv(&h), "k,n\na,1\n", "{}", status(&h));
    h.ex("replay-row").await;
    assert!(status(&h).contains("only on a command log"), "{}", status(&h));
    h.keys("<C-k>").await;
    assert_eq!(status(&h), "no replay is running");
}

/// `<C-k>` drops the steps that wait.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_k_stops_a_replay() {
    let mut h = csv(DATA).await;
    h.app.macro_queue.extend([Action::GotoBottom.into(), Action::DeleteRow.into()]);
    h.app.draw(&mut h.term).unwrap();
    assert!(h.screen().contains("▶ 2"), "{}", h.screen());
    h.app.on_key("<C-k>".parse().unwrap());
    h.pump().await;
    assert_eq!(status(&h), "replay stopped, 2 steps not run");
    assert_eq!(view_csv(&h), std::str::from_utf8(DATA).unwrap());
}
