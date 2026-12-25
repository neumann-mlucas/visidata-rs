//! VisiData logs replayed through the app (S-103), as `:source file.vdj` does,
//! and compared with VisiData's goldens: its own test logs, and ours in
//! `tests/vd_local`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::scenario::Harness;
use crate::sheet::SheetId;
use crate::vdlog::{self, Step};

mod golden;

/// Options VisiData's logs set that vdrs doesn't have or can't set for one
/// sheet type, and why each changes nothing that a golden shows.
const UNUSED_OPTIONS: &[(&str, &str)] = &[
    ("confirm", "VisiData's test runner answers questions; so does this one"),
    ("disp_formatter", "how a cell is drawn"),
    ("disp_int_fmt", "how a cell is drawn"),
    ("disp_date_fmt", "how a cell is drawn, on one sheet"),
    ("faker_salt", "random values; no golden has them"),
    ("npy_allow_pickle", "a Python format"),
    ("undo", "on in vdrs"),
    ("delimiter", "the USV reader has its own"),
    ("row_delimiter", "the USV reader has its own"),
    ("header", "set for sqlite, which has no header line"),
];

/// The outcome of a file that needs a Postgres server when the test has none.
const NO_SERVER: &str = "NO SERVER";

/// VisiData's `postgres:///db/table` on the server that `VDRS_PG_URL` names
/// (`just test-servers`, S-72).
fn on_server(url: &str) -> Option<String> {
    let server = std::env::var("VDRS_PG_URL").ok().filter(|_| cfg!(feature = "postgres"))?;
    let auth = server.split_once("://")?.1.split('/').next()?;
    Some(url.replace(":///", &format!("://{auth}/")))
}

/// The step as this test runs it: paths start at the checkout, and a Python
/// expression becomes its SQL ([`golden::PY_SQL`]).
fn prepared(mut s: Step, root: &Path, tmp: &Path) -> Step {
    let abs = |p: &str| {
        let p = p.replace("$VD_TESTTMP", &tmp.to_string_lossy());
        match p.contains("://") || p.is_empty() {
            true => p,
            false => root.join(p).to_string_lossy().into_owned(),
        }
    };
    let sql = golden::py_sql(&s.input, &s.col);
    match (s.longname.as_str(), sql) {
        ("open-file" | "save-sheet" | "save-all" | "save-selected", _) => s.input = abs(&s.input),
        ("addcol-expr", Some(sql)) => {
            let name = s.input.replace('"', "\\\"");
            (s.longname, s.input) = ("derive".into(), format!("\"{name}\" = {sql}"));
        }
        ("setcol-expr", Some(sql)) => (s.longname, s.input) = ("setexpr".into(), sql),
        ("select-expr", Some(sql)) => (s.longname, s.input) = ("select".into(), sql),
        ("unselect-expr", Some(sql)) => (s.longname, s.input) = ("unselect".into(), sql),
        _ => {}
    }
    s
}

/// `PASS`, or the first thing that stopped the file.
async fn replay(path: &Path, golden: &golden::Golden, root: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let format = vdlog::Format::of(path).unwrap();
    let steps = match vdlog::parse(&text, format) {
        Ok(steps) => steps,
        Err(e) => return format!("PARSE {e}"),
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut h = Harness::new(1).await;
    // VisiData starts these logs with no sheet
    h.app.replay.blank = Some(h.app.sheets.active().id);
    let mut allowed: Vec<regex::Regex> = Vec::new();
    for mut s in steps {
        if s.longname == "allow-error" {
            allowed.push(regex::Regex::new(&s.input).unwrap());
            continue;
        }
        let name = s.longname.clone();
        let option = s.row.clone();
        let is_option = name == "set-option";
        // a test has no clipboard but this one
        if option == "clipboard_paste_cmd" {
            let command = s.input.replace("cat ", &format!("cat {}/", root.display()));
            h.app.paste_cmd = Some(command.split(' ').map(String::from).collect());
            continue;
        }
        if name == "open-file" && s.input.starts_with("http") {
            return "NETWORK".into();
        }
        if name == "open-file" && crate::pg::is_url(&s.input) {
            match on_server(&s.input) {
                Some(url) => s.input = url,
                None => return NO_SERVER.into(),
            }
        }
        h.app.statuses.clear();
        h.app.replay_step(prepared(s, root, tmp.path()));
        h.pump().await;
        while h.app.confirm.is_some() {
            h.keys("y").await;
        }
        let new = h.app.statuses.iter();
        let error = new.clone().find(|s| s.error).map(|s| s.text.clone());
        if let Some(e) = error {
            if !allowed.iter().any(|a| a.is_match(&e)) {
                let e = e
                    .replace(&*root.to_string_lossy(), "")
                    .replace(&*tmp.path().to_string_lossy(), "TMP");
                return format!("STOP {}", e.trim_end_matches("; stopped, 0 steps not run"));
            }
            h.app.toast = None;
        }
        let skipped = new.clone().find(|s| s.text.contains(": skipped: "));
        if let Some(s) = skipped.filter(|_| is_option)
            && !UNUSED_OPTIONS.iter().any(|(o, _)| *o == option)
        {
            return format!("OPTION {}", s.text);
        }
    }
    let app = &h.app;
    let sheet = app.sheets.active();
    let names: BTreeMap<SheetId, String> =
        app.sheets.iter().map(|s| (s.id, s.short_name())).collect();
    let find =
        |id: SheetId| app.sheets.iter().find(|s| s.id == id).map(|s| (names[&id].as_str(), s));
    let shown = match golden::shown_frame(sheet, sheet.name == "all_columns", &find) {
        Ok(shown) => shown,
        Err(e) => return format!("STOP save: {e}"),
    };
    match golden.compare(&shown) {
        Ok(()) => "PASS".into(),
        Err(d) => {
            if std::env::var_os("VDRS_REPLAY_VERBOSE").is_some() {
                eprintln!("{}: {}", path.display(), d.detail);
            }
            format!("DIFF {}", d.first)
        }
    }
}

/// VisiData's own logs, from the checkout that `just setup` fetches.
#[tokio::test(flavor = "multi_thread")]
async fn visidata_logs_replay_in_the_app() {
    let Some(root) = std::env::var_os("VDRS_VISIDATA").map(PathBuf::from) else {
        assert!(std::env::var_os("VDRS_REQUIRE_TOOLS").is_none(), "run `just setup`");
        return;
    };
    check(&root.join("tests"), &root, &repo().join("tests/vd_replay/quarantine.txt"), false).await;
}

/// Our logs on our data, with goldens that VisiData wrote (`just vd-golden`, S-47).
#[tokio::test(flavor = "multi_thread")]
async fn local_logs_replay_in_the_app() {
    let dir = repo().join("tests/vd_local");
    check(&dir, repo(), &dir.join("quarantine.txt"), true).await;
}

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Every log in `corpus` with a golden passes, or `quarantine` says why not.
/// Paths in a log start at `root`. `strict`: a log without a golden fails.
/// `VDRS_REPLAY_FILE=<stem>` runs one file, and `VDRS_REPLAY_VERBOSE=1` prints
/// each file's outcome.
async fn check(corpus: &Path, root: &Path, quarantine: &Path, strict: bool) {
    let only = std::env::var("VDRS_REPLAY_FILE").ok();
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| vdlog::Format::of(p).is_some())
        .filter(|p| only.as_deref().is_none_or(|o| p.file_stem().is_some_and(|s| s == o)))
        .collect();
    files.sort();
    let mut outcomes = BTreeMap::new();
    for path in files {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let outcome = match golden::Golden::of(corpus, &stem) {
            Some(golden) => replay(&path, &golden, root).await,
            None if strict => "NO GOLDEN".into(),
            None => continue,
        };
        if std::env::var_os("VDRS_REPLAY_VERBOSE").is_some() {
            eprintln!("{stem}\t{outcome}");
        }
        outcomes.insert(stem, outcome);
    }
    let pass = outcomes.values().filter(|o| *o == "PASS").count();
    eprintln!("replay of {}: PASS={pass} of {}", corpus.display(), outcomes.len());
    let explained = golden::load_quarantine(quarantine);
    let wrong: Vec<String> = outcomes
        .iter()
        .filter(|(_, o)| *o != NO_SERVER)
        .filter(|(stem, o)| (*o == "PASS") == explained.contains(*stem))
        .map(|(stem, o)| format!("{stem}: {o}"))
        .collect();
    assert!(wrong.is_empty(), "not as {} says:\n{}", quarantine.display(), wrong.join("\n"));
    if only.is_none() {
        let gone: Vec<_> = explained.iter().filter(|s| !outcomes.contains_key(*s)).collect();
        assert!(gone.is_empty(), "quarantined files that are not in the corpus: {gone:?}");
    }
}
