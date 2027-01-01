#![allow(
    clippy::unwrap_used,
    reason = "test helpers fail the test by panicking; allow, not expect: clippy 1.100 treats tests/ as test code and no longer fires here"
)]
//! The real binary on a pseudo-terminal must draw what the in-process golden
//! harness draws: each `tests/golden/docs-*` script is typed into `vdrs
//! <fixture>` (100x10, or the case's `rows`) and the vt100-parsed screen must reach
//! `expected.screen`, the colors included at the cursor cell.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

/// In [`steps`] output: wait here before typing on (see `Vdrs::send`).
const PAUSE: u8 = 0;

const ROWS: u16 = 10;
const COLS: u16 = 100;

struct Vdrs {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    input: Box<dyn Write + Send>,
    screen: Arc<Mutex<vt100::Parser>>,
    /// Every byte the child wrote.
    raw: Arc<Mutex<Vec<u8>>>,
    _home: Option<tempfile::TempDir>,
}

impl Vdrs {
    fn open(file: &str) -> Self {
        Self::open_sized(file, ROWS)
    }

    /// [`Self::open`] on a screen with `rows` rows.
    fn open_sized(file: &str, rows: u16) -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.arg(file);
        let mut vd = Self::spawn_command(cmd, home.path(), &[], rows);
        vd._home = Some(home);
        // cursor keys need the first window (its width): wait for the rows
        let end = Instant::now() + Duration::from_secs(20);
        let shown = |t: &str| t.contains(" row ") && !t.contains(" row 0/");
        while !shown(&vd.text()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        vd
    }

    /// `vdrs <args>` in docs/fixtures with config and state under `home`.
    fn spawn(args: &[&str], home: &Path) -> Self {
        Self::spawn_env(args, home, &[])
    }

    /// [`Self::spawn`] with `env` set too. `$VISUAL` and `$EDITOR` are
    /// unset unless `env` names them: a test never opens the user's editor.
    fn spawn_env(args: &[&str], home: &Path, env: &[(&str, &str)]) -> Self {
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.args(args);
        Self::spawn_command(cmd, home, env, ROWS)
    }

    /// `cmd` on a new pty, set up as [`Self::spawn_env`] says.
    fn spawn_command(
        mut cmd: CommandBuilder,
        home: &Path,
        env: &[(&str, &str)],
        rows: u16,
    ) -> Self {
        let pty = native_pty_system()
            .openpty(PtySize { rows, cols: COLS, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        cmd.cwd(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/fixtures"));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env_remove("NO_COLOR");
        cmd.env("HOME", home);
        cmd.env("XDG_CONFIG_HOME", home.join("config"));
        cmd.env("XDG_STATE_HOME", home.join("state"));
        // OSC 52, never the desktop clipboard: a `Y` in a script stays here
        cmd.env("SSH_TTY", "/dev/null");
        cmd.env_remove("VISUAL");
        cmd.env_remove("EDITOR");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pty.slave.spawn_command(cmd).unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        let screen = Arc::new(Mutex::new(vt100::Parser::new(
            rows.try_into().unwrap(),
            COLS.try_into().unwrap(),
            0,
        )));
        let sink = Arc::clone(&screen);
        let raw = Arc::new(Mutex::new(Vec::new()));
        let raw_sink = Arc::clone(&raw);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                sink.lock().unwrap().process(&buf[..n]);
                raw_sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let input = pty.master.take_writer().unwrap();
        std::mem::forget(pty.master); // keep the pty open while the child runs
        let vd = Self { child, input, screen, raw, _home: None };
        // Keys before the columns are known have nothing to move over.
        let start = Instant::now();
        // counted: "row <n>/<digits>"
        let counted = |t: &str| {
            t.split("row ").skip(1).any(|r| {
                r.split_once('/').is_some_and(|(_, c)| c.starts_with(|c: char| c.is_ascii_digit()))
            })
        };
        while !counted(&vd.text()) {
            // generous: an instrumented (coverage) binary under load is slow
            assert!(start.elapsed() < Duration::from_secs(60), "never loaded\n{}", vd.text());
            std::thread::sleep(Duration::from_millis(50));
        }
        vd
    }

    fn text(&self) -> String {
        let p = self.screen.lock().unwrap();
        p.screen().rows(0, COLS).map(|l| l.trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }

    /// Poll until the screen is `want`; the last screen on timeout.
    fn wait_for(&self, want: &str) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let got = self.text();
            if got == want {
                return Ok(());
            }
            if Instant::now() > end {
                return Err(got);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Type `bytes`. A [`PAUSE`] byte isn't sent: the writer waits there, so
    /// the terminal reads the ESC before it as Esc, not as Alt with the next key.
    fn send(&mut self, bytes: &[u8]) {
        for (i, part) in bytes.split(|b| *b == PAUSE).enumerate() {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(100));
            }
            self.input.write_all(part).unwrap();
            self.input.flush().unwrap();
        }
    }
}

impl Drop for Vdrs {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// A golden script as typed bytes, one chunk per recorded frame (the whole
/// script when it has no `# caption`): `>> text` as is, `> text` plus Enter,
/// other lines space-separated keys (one character, `<CR>`, `<Esc>`, `<Tab>`,
/// `<S-Tab>`, `<Space>`, `<Up>`, `<Down>`, `<C-u>`, `<C-^>` or `<F5>`).
fn steps(script: &str) -> Vec<Vec<u8>> {
    let mut steps = vec![String::new()];
    let mut captions = 0;
    for line in script.lines() {
        let line = line.replace("{fixtures}/", "");
        if line.starts_with("# ") {
            captions += 1;
            if captions > 1 {
                steps.push(String::new()); // lines before the first: setup
            }
            continue;
        }
        let out = steps.last_mut().unwrap();
        if let Some(text) = line.strip_prefix(">> ") {
            out.push_str(text);
        } else if let Some(text) = line.strip_prefix("> ") {
            out.push_str(text);
            out.push('\r');
        } else {
            for k in line.split_whitespace() {
                match k {
                    "<CR>" => out.push('\r'),
                    "<Tab>" => out.push('\t'),
                    "<S-Tab>" => out.push_str("\x1b[Z"),
                    "<Space>" => out.push(' '),
                    "<Up>" => out.push_str("\x1b[A"),
                    "<Down>" => out.push_str("\x1b[B"),
                    // a pause after it: `ESC l` in one read is Alt-l
                    "<Esc>" => out.extend(['\x1b', PAUSE as char]),
                    "<C-u>" => out.push('\x15'),
                    "<F5>" => out.push_str("\x1b[15~"),
                    "<C-^>" | "<C-6>" => out.push('\x1e'),
                    k if k.chars().count() == 1 => out.push_str(k),
                    k => panic!("pty test can't type {k}"),
                }
            }
        }
    }
    steps.into_iter().map(String::into_bytes).collect()
}

#[test]
fn real_binary_draws_the_golden_screens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut cases: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("docs-"))
        .collect();
    cases.sort();
    assert!(!cases.is_empty());
    let mut amber = 0;
    for dir in cases {
        let screens = std::fs::read_to_string(dir.join("expected.screen")).unwrap();
        let frames: Vec<&str> = screens.trim_end_matches('\n').split("\n--- frame\n").collect();
        let open = std::fs::read_to_string(dir.join("open")).unwrap_or("sales.csv".into());
        let rows = std::fs::read_to_string(dir.join("rows"));
        let rows = rows.map_or(ROWS, |r| r.trim().parse().unwrap());
        let mut vd = Vdrs::open_sized(open.trim(), rows);
        let script = std::fs::read_to_string(dir.join("script")).unwrap();
        let steps = steps(&script);
        assert_eq!(steps.len(), frames.len(), "{}", dir.display());
        for (i, (keys, want)) in steps.iter().zip(&frames).enumerate() {
            vd.send(keys);
            if let Err(got) = vd.wait_for(want) {
                panic!("{} frame {}\n--- want\n{want}\n--- got\n{got}", dir.display(), i + 1);
            }
        }
        // the header row's cursor cell carries the theme's cursor colors
        // (plots and bar sheets have no header row)
        let p = vd.screen.lock().unwrap();
        amber += (0..COLS)
            .filter_map(|x| p.screen().cell(1, x))
            .any(|c| c.bgcolor() == vt100::Color::Rgb(224, 175, 104)) as usize;
    }
    assert!(amber > 0, "no case shows the amber header cursor");
}

#[test]
fn q_quits_and_restores_the_terminal() {
    let mut vd = Vdrs::open("sales.csv");
    vd.send(b"q");
    let start = Instant::now();
    loop {
        if let Some(status) = vd.child.try_wait().unwrap() {
            assert!(status.success(), "{status:?}");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "q didn't quit");
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(100));
    let p = vd.screen.lock().unwrap();
    assert!(!p.screen().alternate_screen(), "left the alternate screen on");
    // S-26 A6: the kitty keyboard flags (disambiguate 1 + alternate keys 4) go on at start and off at exit
    let raw = String::from_utf8_lossy(&vd.raw.lock().unwrap()).to_string();
    let (push, pop) = (raw.find("\x1b[>5u"), raw.rfind("\x1b[<1u"));
    assert!(push.is_some() && pop > push, "push {push:?} pop {pop:?}");
}

/// B19: the TUI opens what it can. A missing file is a new empty sheet (not
/// created until `:save`); a file that fails is a warning, not an exit.
#[test]
fn a_missing_or_bad_file_does_not_stop_the_launch() {
    let home = tempfile::tempdir().unwrap();
    let new = home.path().join("new.csv");
    let bad = home.path().join("bad.json");
    std::fs::write(&bad, "{\"a\": ").unwrap();
    let args = [new.to_str().unwrap(), bad.to_str().unwrap(), "sales.csv"];
    let vd = Vdrs::spawn(&args, home.path());
    let end = Instant::now() + Duration::from_secs(20);
    let shown = |t: &str| t.starts_with(" sales.csv › new.csv") && t.contains("not opened: json:");
    while !shown(&vd.text()) {
        assert!(Instant::now() < end, "{}", vd.text());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!new.exists(), "opening never writes");
}

/// B15: SIGTERM and SIGHUP quit as `gq` does: the terminal comes back and
/// the session autosave runs.
#[test]
fn a_stop_signal_quits_cleanly_and_autosaves() {
    for sig in ["-TERM", "-HUP"] {
        let home = tempfile::tempdir().unwrap();
        let mut vd = Vdrs::spawn(&["sales.csv"], home.path());
        let end = Instant::now() + Duration::from_secs(20);
        while !vd.text().contains(" row 1/") {
            assert!(Instant::now() < end, "{}", vd.text());
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid = vd.child.process_id().unwrap().to_string();
        assert!(Command::new("kill").args([sig, &pid]).status().unwrap().success());
        let start = Instant::now();
        let status = loop {
            if let Some(s) = vd.child.try_wait().unwrap() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{sig} didn't quit");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(status.success(), "{sig}: {status:?}");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!vd.screen.lock().unwrap().screen().alternate_screen(), "{sig}");
        let saved = home.path().join("state/vdrs/session.vdrs");
        assert!(saved.exists(), "{sig}: no autosave");
    }
}

/// B16: closing the terminal while keys arrive ends the process. A read of
/// the dead terminal must not hold the app loop, or no signal can end it.
/// The race needs several tries.
#[test]
fn a_terminal_closed_while_typing_ends_the_process() {
    for _ in 0..8 {
        let home = tempfile::tempdir().unwrap();
        let pty = native_pty_system()
            .openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.arg("sales.csv");
        cmd.cwd(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/fixtures"));
        cmd.env("TERM", "xterm-256color");
        cmd.env("HOME", home.path());
        cmd.env("XDG_CONFIG_HOME", home.path().join("config"));
        cmd.env("XDG_STATE_HOME", home.path().join("state"));
        cmd.env("SSH_TTY", "/dev/null");
        let mut child = pty.slave.spawn_command(cmd).unwrap();
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().unwrap();
        let mut input = pty.master.take_writer().unwrap();
        // the first bytes drawn: raw mode is on and the loop is about to run
        let mut buf = [0u8; 8192];
        assert!(reader.read(&mut buf).unwrap() > 0);
        std::thread::sleep(Duration::from_millis(300));
        // No one reads the screen, so vdrs can stop reading keys. macOS keeps
        // about 1400 of them, and then the write blocks for good.
        for _ in 0..1000 {
            input.write_all(b"j").unwrap();
        }
        // every handle on the master side: the kernel hangs the terminal up
        drop((input, reader, pty.master));
        let closed = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if closed.elapsed() > Duration::from_secs(10) {
                child.kill().unwrap();
                panic!("still running after its terminal closed");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// S-26 A3: `<C-z>` stops the process with the terminal handed back; after
/// SIGCONT (`fg`) it takes the screen again and keys work.
#[test]
fn ctrl_z_suspends_and_resumes() {
    // a shell with job control: SIGTSTP does nothing to a process whose
    // group has no parent in the session
    let home = tempfile::tempdir().unwrap();
    let mut shell = CommandBuilder::new("bash");
    // `-i` for job control: with `set -m` in a script, the bash 3.2 of macOS
    // does not see that its job stopped
    let script = "\"$0\" sales.csv; echo stopped: $?; read -r _; fg";
    shell.args(["--norc", "--noprofile", "-i", "-c", script, env!("CARGO_BIN_EXE_vdrs")]);
    let mut vd = Vdrs::spawn_command(shell, home.path(), &[], ROWS);
    let wait = |vd: &Vdrs, want: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !vd.text().contains(want) {
            assert!(Instant::now() < end, "no {want:?}:\n{}", vd.text());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    vd.send(b"\x1a");
    // 128 + SIGTSTP: 148 on Linux, 146 on macOS
    wait(&vd, "stopped: 14");
    assert!(!vd.screen.lock().unwrap().screen().alternate_screen(), "terminal not handed back");
    vd.send(b"\n");
    wait(&vd, " sales.csv");
    vd.send(b"j");
    wait(&vd, "row 2/300");
    assert!(vd.text().contains(" sales.csv"), "full redraw: {}", vd.text());
    assert!(vd.child.try_wait().unwrap().is_none(), "still running");
    assert!(vd.screen.lock().unwrap().screen().alternate_screen());
}

/// S-18 G: the terminal's paste (bracketed) reaches the register, not the
/// keymap; quitting turns bracketed paste off again.
#[test]
fn bracketed_paste_fills_the_register() {
    let mut vd = Vdrs::open("sales.csv");
    assert!(vd.screen.lock().unwrap().screen().bracketed_paste());
    vd.send(b"\x1b[200~1\tq\n2\tr\n\x1b[201~");
    let start = Instant::now();
    while !vd.text().contains("clipboard: 2 rows × 2 cols") {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", vd.text());
        std::thread::sleep(Duration::from_millis(50));
    }
    vd.send(b"q");
    let start = Instant::now();
    while vd.child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "q didn't quit");
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(!vd.screen.lock().unwrap().screen().bracketed_paste());
}

/// Quitting saves the session; `vdrs -S` on it brings the screen back, and
/// so does a `:mksession` file (S-29 D).
#[test]
fn sessions_survive_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let mut vd = Vdrs::spawn(&["sales.csv"], home.path());
    let wait = |vd: &Vdrs, what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !vd.text().contains(what) {
            assert!(Instant::now() < end, "{what}\n{}", vd.text());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    // keys sent before the first frame can land before raw mode
    wait(&vd, "row 1/300");
    vd.send(b"ll");
    wait(&vd, "3/5");
    vd.send(b"]");
    wait(&vd, "sort");
    vd.send(b"j");
    wait(&vd, "row 2/");
    let named = home.path().join("named.vdrs");
    vd.send(format!(":mksession {}\r", named.display()).as_bytes());
    let end = Instant::now() + Duration::from_secs(20);
    while !vd.text().contains("session saved") {
        assert!(Instant::now() < end, "{}", vd.text());
        std::thread::sleep(Duration::from_millis(50));
    }
    vd.send(b"F");
    let end = Instant::now() + Duration::from_secs(20);
    while !vd.text().contains("freq(") {
        assert!(Instant::now() < end, "{}", vd.text());
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let freq = vd.text();
    vd.send(b"gq");
    let _ = vd.child.wait();
    let saved = home.path().join("state/vdrs/session.vdrs");
    // the title names the file by its absolute path now: compare the rest
    // and the status line, which names the last command: the header and rows
    let body = |t: &str| t.lines().skip(1).take(5).collect::<Vec<_>>().join("\n");
    let again = Vdrs::spawn(&["-S", saved.to_str().unwrap()], home.path());
    let end = Instant::now() + Duration::from_secs(20);
    while body(&again.text()) != body(&freq) {
        assert!(Instant::now() < end, "--- want\n{freq}\n--- got\n{}", again.text());
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(again);
    let named = Vdrs::spawn(&["-S", named.to_str().unwrap()], home.path());
    let end = Instant::now() + Duration::from_secs(20);
    while !(named.text().contains("region ▼") && named.text().contains("row 2/")) {
        assert!(Instant::now() < end, "{}", named.text());
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Vdrs {
    /// Poll until the screen shows `what`; panic with the screen on timeout.
    fn wait_text(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.text().contains(what) {
            assert!(Instant::now() < end, "{what}\n{}", self.text());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The screen cell where the first `what` starts.
    fn cell_at(&self, what: &str) -> vt100::Cell {
        let text = self.text();
        let (y, x) = text
            .lines()
            .enumerate()
            .find_map(|(y, l)| Some((y, l.find(what)?)))
            .unwrap_or_else(|| panic!("{what}\n{text}"));
        let p = self.screen.lock().unwrap();
        p.screen().cell(y as u16, x as u16).unwrap().clone()
    }
}

/// Every file under `dir`, read as text.
fn files_under(dir: &Path) -> Vec<(std::path::PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flat_map(|e| {
            let p = e.unwrap().path();
            match p.is_dir() {
                true => files_under(&p),
                false => {
                    vec![(p.clone(), String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into())]
                }
            }
        })
        .collect()
}

/// S-66 §4: a regex typed in `/` is there after a restart; a value typed
/// in `e` is in no state file.
#[test]
fn prompt_history_survives_a_restart_but_values_do_not() {
    let home = tempfile::tempdir().unwrap();
    let mut vd = Vdrs::spawn(&["orders.csv"], home.path());
    vd.wait_text("row 1/80");
    vd.send(b"llll");
    vd.wait_text("status 5/5");
    vd.send(b"/pend\r");
    vd.wait_text("row 5/80");
    vd.send(b"e");
    vd.wait_text("edit:");
    vd.send(b"\x15secretvalue\r");
    vd.wait_text("secretvalue");
    let state = home.path().join("state/vdrs");
    // the history file lands after the screen: poll, as a slow (coverage) build lags
    let end = Instant::now() + Duration::from_secs(20);
    let has_regex = |files: &[(std::path::PathBuf, String)]| {
        files.iter().any(|(p, t)| p.ends_with("history/regex") && t.contains("pend"))
    };
    let mut files = files_under(&state);
    while !has_regex(&files) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        files = files_under(&state);
    }
    assert!(has_regex(&files), "{files:?}");
    let leaked: Vec<_> = files.iter().filter(|(_, t)| t.contains("secretvalue")).collect();
    assert!(leaked.is_empty(), "a typed value reached a state file: {leaked:?}");
    drop(vd); // killed: no session is saved
    let mut again = Vdrs::spawn(&["orders.csv"], home.path());
    again.wait_text("row 1/80");
    again.send(b"/\x1b[A");
    again.wait_text("/pend");
}

/// What only a terminal shows (S-63 §5, S-66 §2): the help line is dim, the
/// menu has the overlay colors, and Shift-Tab's escape sequence goes back.
#[test]
fn prompt_help_is_dim_and_shift_tab_goes_back() {
    let mut vd = Vdrs::open("orders.csv");
    vd.send(b"lll+");
    vd.wait_text("aggregator names, blank between");
    assert!(vd.cell_at("aggregator names").dim(), "the help line is dim");
    vd.send(b"\t");
    vd.wait_text("number of non-null values");
    let menu = vd.cell_at("number of non-null values");
    assert_eq!(menu.bgcolor(), vt100::Color::Rgb(30, 33, 48), "the overlay background");
    assert!(menu.dim(), "notes are dim");
    vd.send(b"\x1b[Z"); // Shift-Tab before any Tab: the last item
    vd.wait_text("choose aggregators: outliers");
}

/// S-78 §1: `Ctrl+O` runs `$EDITOR` through the shell, so it may hold
/// arguments; the saved text edits the cell. An editor that fails edits
/// nothing and says why.
#[test]
fn ctrl_o_edits_the_cell_in_editor() {
    let home = tempfile::tempdir().unwrap();
    let edit = [("EDITOR", "perl -pi -e s/5001/5009/")];
    let mut vd = Vdrs::spawn_env(&["orders.csv"], home.path(), &edit);
    vd.wait_text("5001");
    vd.send(b"\x0f");
    vd.wait_text("5009");
    drop(vd);
    let mut vd = Vdrs::spawn_env(&["orders.csv"], home.path(), &[("EDITOR", "false")]);
    vd.wait_text("5001");
    vd.send(b"\x0f");
    vd.wait_text("sysedit-cell: false exited with");
    assert!(vd.text().contains("5001"), "{}", vd.text());
}

/// S-103: `vdrs -p LOG` with no file, in a terminal. The wait of `replay_wait`
/// leaves the screen live.
#[test]
fn play_replays_a_visidata_log() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("log.vdx");
    std::fs::write(&log, "open-file {in}\ncol status\nfreq-col\n").unwrap();
    let args = ["-w", "0.5", "-p", log.to_str().unwrap(), "in=orders.csv"];
    let vd = Vdrs::spawn(&args, home.path());
    vd.wait_text("order_id");
    vd.wait_text("histogram");
}

/// [`Vdrs`] with `log` replayed on orders.csv (`in`), with no wait between the steps.
fn play(log: &str) -> (Vdrs, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("log.vdx");
    std::fs::write(&path, log).unwrap();
    let args = ["-p", path.to_str().unwrap(), "in=orders.csv"];
    (Vdrs::spawn(&args, home.path()), home)
}

/// The step after `freq-col` waits for the job that makes its sheet: the
/// rename lands there. A rename that ran at once would be on orders.
#[test]
fn a_replay_in_a_terminal_waits_for_a_job() {
    let (mut vd, _home) = play("open-file {in}\ncol status\nfreq-col\nrename-col waited\n");
    vd.wait_text("waited");
    vd.wait_text("histogram");
    vd.send(b"q");
    vd.wait_text("order_id");
    assert!(!vd.text().contains("waited"), "{}", vd.text());
}

/// A question holds the steps after it; they go on after the answer.
#[test]
fn a_replay_in_a_terminal_stops_at_a_question() {
    let log = "open-file {in}\naddcol-shell {\"command\": \"echo sent\"}\ncol status\nfreq-col\n";
    let (mut vd, _home) = play(log);
    vd.wait_text("y/N");
    std::thread::sleep(Duration::from_millis(300)); // time for a step that does not wait
    assert!(vd.text().contains("y/N"), "{}", vd.text());
    assert!(!vd.text().contains("histogram"), "{}", vd.text());
    vd.send(b"y");
    vd.wait_text("histogram");
}
