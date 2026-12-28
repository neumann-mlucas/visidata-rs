#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    reason = "test helpers fail the test by panicking; allow, not expect: clippy 1.100 treats tests/ as test code and no longer fires here"
)]
//! S-95: the real binary listens on a pseudo-terminal, and a second one asks
//! it with `--remote`. `src/app/scenario/remote.rs` covers the methods.

use std::io::{BufRead, BufReader, Lines, Read};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

/// Folders of its own for HOME, config, state and the sockets.
struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn env(&self) -> Vec<(&'static str, PathBuf)> {
        let dir = |d: &str| self.0.path().join(d);
        std::fs::create_dir_all(dir("run")).unwrap();
        vec![
            ("HOME", dir("")),
            ("XDG_CONFIG_HOME", dir("config")),
            ("XDG_STATE_HOME", dir("state")),
            ("XDG_RUNTIME_DIR", dir("run")),
        ]
    }

    /// A vdrs without a terminal, to its end.
    fn vdrs(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.args(args).envs(self.env()).env_remove("VDRS_SOCKET").current_dir(fixtures());
        cmd.stdin(std::process::Stdio::null()).output().unwrap()
    }

    /// `--remote subscribe <params>`, and its output after the first answer.
    fn subscribe(&self, params: &str) -> (Child, Lines<BufReader<ChildStdout>>) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.args(["--remote", "subscribe", params]).envs(self.env()).env_remove("VDRS_SOCKET");
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let first = lines.next().unwrap().unwrap();
        assert!(first.contains("\"sheets\""), "{first}");
        (child, lines)
    }

    /// The exit code, stdout and stderr of `--remote <args>`.
    fn remote(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.vdrs(&[&["--remote"], args].concat());
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (out.status.code().unwrap(), text(out.stdout), text(out.stderr))
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/fixtures")
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    // generous: an instrumented (coverage) binary under load is slow
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "waited for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A vdrs on a pty; a drop kills it.
struct Listening {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
    keys: Box<dyn std::io::Write + Send>,
    seen: Arc<Mutex<Vec<u8>>>,
}

impl Listening {
    fn start(home: &Home, args: &[&str]) -> Self {
        Self::start_in(home, &fixtures(), args)
    }

    fn start_in(home: &Home, cwd: &Path, args: &[&str]) -> Self {
        let size = PtySize { rows: 10, cols: 160, pixel_width: 0, pixel_height: 0 };
        let pty = native_pty_system().openpty(size).unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_vdrs"));
        cmd.args(args);
        cmd.cwd(cwd);
        for (k, v) in home.env() {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("SSH_TTY", "/dev/null");
        // the shell finds `vdrs`, and `$EDITOR` in HOME
        cmd.env("VDRS", env!("CARGO_BIN_EXE_vdrs"));
        cmd.env("EDITOR", "sh \"$HOME/editor\"");
        cmd.env_remove("VISUAL");
        cmd.env_remove("VDRS_SOCKET");
        let child = pty.slave.spawn_command(cmd).unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let keys = pty.master.take_writer().unwrap();
        let vd = Self { child, _master: pty.master, keys, seen };
        wait_until("the toast", || {
            String::from_utf8_lossy(&vd.seen.lock().unwrap()).contains("listening on")
        });
        vd
    }

    fn quit(mut self) {
        self.keys.write_all(b"gq").unwrap();
        wait_until("vdrs to quit", || self.child.try_wait().unwrap().is_some());
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn a_fixture() -> String {
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|f| f.ends_with(".csv"))
        .collect();
    names.sort();
    names.remove(0)
}

#[test]
fn a_second_vdrs_asks_the_first() {
    let home = Home::new();
    let file = a_fixture();
    let vd = Listening::start(&home, &["--listen", &file]);

    // the only socket is found; a first answer can precede the first rows
    let mut state = String::new();
    wait_until("the rows", || {
        let (code, out, err) = home.remote(&["state"]);
        assert_eq!((code, err.as_str()), (0, ""), "{out}");
        state = out;
        !state.contains("\"rows\":null")
    });
    let state: serde_json::Value = serde_json::from_str(&state).unwrap();
    assert!(file.starts_with(state["active"]["name"].as_str().unwrap()), "{state}");
    let (code, out, _) = home.remote(&["rows", r#"{"limit": 2}"#]);
    let rows: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, rows["rows"].as_array().unwrap().len()), (0, 2));
    assert_eq!(out.lines().count(), 1);
    assert_eq!(home.remote(&["help"]).0, 0);

    // the app's error is 1, a wrong call is 2
    let (code, out, err) = home.remote(&["nope"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("-32601"), "{err}");
    assert_eq!(home.remote(&["rows", "{limit"]).0, 2);
    let mixed = home.vdrs(&[&file, "--remote", "state"]);
    assert_eq!(mixed.status.code(), Some(2));

    // two that listen: name one
    let run = home.0.path().join("run/vdrs");
    let extra = UnixListener::bind(run.join("extra.sock")).unwrap();
    let (code, _, err) = home.remote(&["state"]);
    assert!(code == 2 && err.contains("--server=") && err.contains("extra.sock"), "{err}");
    drop(extra);

    // `extra.sock` is dead now, and skipped
    assert_eq!(home.remote(&["state"]).0, 0);
    vd.quit();
    let left: Vec<_> = std::fs::read_dir(&run).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(left, ["extra.sock"], "vdrs removes its own");
    let (code, _, err) = home.remote(&["state"]);
    assert!(code == 2 && err.contains("no vdrs listens"), "{err}");
}

/// `count` ends one client at the user's selection; the quit ends the other.
#[test]
fn a_subscriber_waits_for_the_user() {
    let home = Home::new();
    let mut vd = Listening::start(&home, &["--listen", &a_fixture()]);
    wait_until("the rows", || !home.remote(&["state"]).1.contains("\"rows\":null"));
    let (mut one, mut selection) = home.subscribe(r#"{"only": ["selected"], "count": 1}"#);
    let (mut all, changes) = home.subscribe("{}");
    vd.keys.write_all(b"s").unwrap();
    let line = selection.next().unwrap().unwrap();
    let change: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(change["active"]["selected"], 1, "{line}");
    assert!(selection.next().is_none());
    assert!(one.wait().unwrap().success());
    vd.quit();
    let changes: Vec<String> = changes.map(Result::unwrap).collect();
    assert!(changes.iter().any(|c| c.contains("\"selected\":1")), "{changes:?}");
    assert!(all.wait().unwrap().success());
}

/// A program that vdrs starts finds it through `$VDRS_SOCKET`. A relative
/// `--listen=` reaches it as an absolute path.
#[test]
fn a_program_that_vdrs_starts_finds_it() {
    let home = Home::new();
    let dir = home.0.path();
    std::fs::write(dir.join("data.csv"), "a\n1\n").unwrap();
    // answers would come only after the editor ends, so it must get an error
    let editor = "cd /; \"$VDRS\" --remote state 2> \"$HOME/err\"; echo $? > \"$HOME/code\"";
    std::fs::write(dir.join("editor"), editor).unwrap();
    let mut vd = Listening::start_in(&home, dir, &["--listen=s.sock", "data.csv"]);

    vd.keys.write_all(b"gO").unwrap();
    let code = || std::fs::read_to_string(dir.join("code")).unwrap_or_default();
    wait_until("the editor", || !code().is_empty());
    let err = std::fs::read_to_string(dir.join("err")).unwrap();
    assert!(code() == "1\n" && err.contains("-32005"), "{err}");

    // keys typed before the app has the terminal back would get lost
    let server = format!("--server={}", dir.join("s.sock").display());
    wait_until("the app", || home.vdrs(&[&server, "--remote", "state"]).status.success());

    // a shell column runs beside the app, which answers
    let run =
        br#":addcol-shell cd /; echo "$VDRS_SOCKET" > ~/at; "$VDRS" --remote state > ~/answer"#;
    vd.keys.write_all(run).unwrap();
    vd.keys.write_all(b"\r").unwrap();
    let answer = || std::fs::read_to_string(dir.join("answer")).unwrap_or_default();
    wait_until("the shell column", || answer().ends_with('\n'));
    assert!(answer().contains("\"name\":\"data"), "{}", answer());
    let at = std::fs::read_to_string(dir.join("at")).unwrap();
    let real = |p: &Path| p.canonicalize().unwrap();
    assert!(Path::new(at.trim()).is_absolute(), "{at}");
    assert_eq!(real(Path::new(at.trim())), real(&dir.join("s.sock")));
}

/// `exec` needs the flag. A command that quits, or that hands the terminal
/// to `$EDITOR`, still gets its answer.
#[test]
fn a_client_runs_commands_if_the_user_allows_it() {
    let home = Home::new();
    let dir = home.0.path();
    std::fs::write(dir.join("editor"), "echo ran > \"$HOME/edited\"").unwrap();
    let file = a_fixture();
    let vd = Listening::start(&home, &["--listen", &file]);
    let quit = r#"{"command": "quit-all"}"#;
    let (code, _, err) = home.remote(&["exec", quit]);
    assert!(code == 1 && err.contains("-32007"), "{err}");
    vd.quit();

    let config = dir.join("config/vdrs");
    std::fs::create_dir_all(&config).unwrap();
    let lua = r#"vd.command("notify", function() vd.rpcnotify("hi", { n = 1 }) end)"#;
    std::fs::write(config.join("init.lua"), lua).unwrap();
    let mut vd = Listening::start(&home, &["--listen", "--allow-exec", &file]);
    let (code, out, err) = home.remote(&["exec", r#"{"command": "freq-col"}"#]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let state: serde_json::Value = serde_json::from_str(&home.remote(&["state"]).1).unwrap();
    assert_eq!(state["sheets"].as_array().unwrap().len(), 2, "{state}");

    // an event from Lua: any client of the binary, through the whole of it
    let (mut one, mut events) = home.subscribe(r#"{"events": ["hi"], "count": 1}"#);
    let (code, _, err) = home.remote(&["exec", "notify"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(events.next().unwrap().unwrap(), r#"{"name":"hi","data":{"n":1}}"#);
    assert!(one.wait().unwrap().success());

    // a command and keys need no JSON; what they change is on the screen
    let (code, out, err) = home.remote(&["exec", "sort-asc"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let (mut one, mut mode) = home.subscribe(r#"{"only": ["mode"], "count": 1}"#);
    assert_eq!(home.remote(&["input", ":so"]).1, "{\"mode\":\"input\"}\n");
    assert!(mode.next().unwrap().unwrap().contains("\"mode\":\"input\""));
    assert!(one.wait().unwrap().success());
    assert_eq!(home.remote(&["input", r#"{"keys": "<Esc>"}"#]).1, "{\"mode\":\"normal\"}\n");
    assert_eq!(home.remote(&["rows", "5"]).0, 2, "it needs no text");

    let (code, _, err) = home.remote(&["exec", r#"{"command": "open-config"}"#]);
    assert_eq!(code, 0, "{err}");
    wait_until("the editor", || dir.join("edited").exists());
    wait_until("the app", || home.remote(&["state"]).0 == 0);

    let (code, _, err) = home.remote(&["exec", quit]);
    assert_eq!(code, 0, "{err}");
    wait_until("vdrs to quit", || vd.child.try_wait().unwrap().is_some());

    let alone = home.vdrs(&["--allow-exec", &file]);
    assert_eq!(alone.status.code(), Some(2), "it needs --listen");
}

/// The command of a client that closed its connection does not run, though
/// vdrs has the request already.
#[test]
fn a_client_that_left_runs_nothing() {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let home = Home::new();
    let sock = home.0.path().join("s.sock");
    let listen = format!("--listen={}", sock.display());
    let mut vd = Listening::start(&home, &[&listen, "--allow-exec", &a_fixture()]);
    let exec = |command: &str| {
        let mut c = UnixStream::connect(&sock).unwrap();
        let params = serde_json::json!({"command": command});
        let r = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "exec", "params": params});
        writeln!(c, "{r}").unwrap();
        c
    };
    // it holds the queue: a shell command per row, once the user said yes
    let mut shell = exec("addcol-shell sleep 0.2");
    let mut asked = String::new();
    BufReader::new(&mut shell).read_line(&mut asked).unwrap();
    assert!(asked.contains("\"confirm\""), "{asked}");
    let server = format!("--server={}", sock.display());
    let state = || -> serde_json::Value {
        let out = home.vdrs(&[&server, "--remote", "state"]);
        serde_json::from_slice(&out.stdout).unwrap()
    };
    vd.keys.write_all(b"y").unwrap();
    wait_until("the job", || state()["busy"].as_array().is_some_and(|b| !b.is_empty()));
    let left = exec("freq-col");
    std::thread::sleep(Duration::from_millis(100));
    drop(left);
    wait_until("the job to end", || state()["busy"].as_array().is_some_and(Vec::is_empty));
    let mut last = exec("sort-asc");
    let mut done = String::new();
    BufReader::new(&mut last).read_line(&mut done).unwrap();
    assert_eq!(state()["sheets"].as_array().unwrap().len(), 1, "{done}");
}

#[test]
fn a_named_socket_has_one_owner() {
    let home = Home::new();
    let file = a_fixture();
    let path = home.0.path().join("s.sock");
    // a crash left its socket
    drop(UnixListener::bind(&path).unwrap());
    let listen = format!("--listen={}", path.display());
    let vd = Listening::start(&home, &[&listen, &file]);
    let server = format!("--server={}", path.display());
    let ask = || home.vdrs(&[&server, "--remote", "state"]).status.code();
    assert_eq!(ask(), Some(0));

    let second = home.vdrs(&[&listen, &file]);
    assert_eq!(second.status.code(), Some(2));
    let err = String::from_utf8(second.stderr).unwrap();
    assert!(err.contains("another process listens"), "{err}");
    assert_eq!(ask(), Some(0), "the first one still answers");
    vd.quit();
    assert!(!path.exists());
}

#[test]
fn a_socket_that_cannot_open_stops_the_start() {
    let home = Home::new();
    let data = home.0.path().join("data.csv");
    std::fs::write(&data, "a\n1\n").unwrap();
    let out = home.vdrs(&[&format!("--listen={}", data.display())]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(&data).unwrap(), "a\n1\n");

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vdrs"));
    cmd.arg("--listen").envs(home.env()).env_remove("XDG_RUNTIME_DIR");
    let out = cmd.stdin(std::process::Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("--listen=<path>"), "{err}");
}
