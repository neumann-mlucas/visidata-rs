#![allow(
    clippy::unwrap_used,
    reason = "test helpers fail the test by panicking; allow, not expect: clippy 1.100 treats tests/ as test code and no longer fires here"
)]
//! The `vdrs` binary from the outside: arguments, stdin, exit codes.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn vdrs(args: &[&str], stdin: &[u8]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vdrs"))
        .args(args)
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_STATE_HOME", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A process that exits without reading closes the pipe; that's its business.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

/// `vdrs` with `init_lua` as its config.
fn vdrs_lua(args: &[&str], init_lua: &str) -> Output {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("vdrs")).unwrap();
    std::fs::write(dir.path().join("vdrs/init.lua"), init_lua).unwrap();
    Command::new(env!("CARGO_BIN_EXE_vdrs"))
        .args(args)
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_STATE_HOME", dir.path())
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// S-40 C2: `--format` / `-f` takes a Lua loader's name.
#[test]
fn format_names_a_lua_loader() {
    let f = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();
    let lua = r#"vd.register_loader { name = "rows", open = function(p)
        return { columns = { "who" }, rows = { { "loader" } } } end }"#;
    let p = f.path().to_str().unwrap();
    let o = vdrs_lua(&[p, "--headless", "-f", "rows"], lua);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("loader"), "{}", text(&o.stdout));
    let o = vdrs_lua(&[p, "--headless", "--format", "nope"], lua);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("unknown format nope"), "{}", text(&o.stderr));
}

/// The `--format` help lists every name `SourceKind` parses, aliases too.
#[test]
fn format_help_lists_every_reader() {
    use clap::ValueEnum;
    let help = text(&vdrs(&["--help"], b"").stdout);
    for v in visidata_rs::reader::SourceKind::value_variants() {
        for name in v.to_possible_value().iter().flat_map(|p| p.get_name_and_aliases()) {
            assert!(help.contains(&format!(" {name},")), "--help lacks {name}:\n{help}");
        }
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn headless_prints_schema_and_rows() {
    let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(f.path(), "a,b\n1,x\n2,y\n").unwrap();
    let o = vdrs(&[f.path().to_str().unwrap(), "--headless", "--head", "1"], b"");
    assert!(o.status.success(), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("schema : 2 columns"), "{out}");
    assert!(out.contains("shape: (1, 2)"), "{out}");
}

#[test]
fn stdin_is_sniffed_and_format_overrides() {
    let o = vdrs(&["-", "--headless"], b"a\tb\n1\t2\n");
    assert!(text(&o.stdout).contains("Tsv"), "{}", text(&o.stdout));
    let o = vdrs(&["-", "--headless", "--format", "jsonl"], b"{\"a\":1}\n");
    assert!(text(&o.stdout).contains("Jsonl"), "{}", text(&o.stderr));
    let o = vdrs(&["-", "--headless", "--format", "json"], b"[{\"a\":1}]");
    assert!(text(&o.stdout).contains("Json"), "{}", text(&o.stderr));
}

/// S-109: vdrs adds its own `__vdrs_rid`, so a file can't bring one.
#[test]
fn a_file_with_the_row_id_column_is_refused_by_name() {
    let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(f.path(), "__vdrs_rid,y\n1,2\n").unwrap();
    let path = f.path().to_str().unwrap();
    let o = vdrs(&[path, "--headless"], b"");
    assert_eq!(o.status.code(), Some(1));
    let e = text(&o.stderr);
    assert!(e.contains("column name __vdrs_rid is reserved"), "{e}");
    // the way out that the message names
    let o = vdrs(&["-N", "--clean_names", "-b", path, "-o", "-"], b"");
    assert_eq!(text(&o.stdout), "vdrs_rid\ty\n1\t2\n", "{}", text(&o.stderr));
}

#[test]
fn failures_exit_nonzero_and_say_why() {
    let o = vdrs(&["/no/such/file.csv", "--headless"], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("/no/such/file.csv"), "{}", text(&o.stderr));
    // an empty CSV is an empty sheet, as VisiData
    let empty = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    let o = vdrs(&[empty.path().to_str().unwrap(), "--headless"], b"");
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = vdrs(&["-", "--headless"], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("empty stdin"), "{}", text(&o.stderr));
    let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(f.path(), "a\n1\n").unwrap();
    let o = vdrs(&[f.path().to_str().unwrap()], b""); // no terminal
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("--headless"), "{}", text(&o.stderr));
}

#[test]
fn a_closed_stdout_is_not_an_error() {
    let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(f.path(), "a\n1\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vdrs"))
        .args([f.path().to_str().unwrap(), "--headless"])
        .env("XDG_CONFIG_HOME", f.path().with_extension("cfg"))
        .env("XDG_STATE_HOME", f.path().with_extension("state"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take()); // the reader left, like `| head`
    assert!(child.wait().unwrap().success());
}

#[test]
fn session_flag_needs_a_session_with_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("s.vdrs");
    std::fs::write(&s, "# nothing\n").unwrap();
    let out = vdrs(&["-S", s.to_str().unwrap()], b"");
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("no :open line"), "{}", text(&out.stderr));
    std::fs::write(&s, ":tail /tmp/a.log\n:open /tmp/b.csv\n").unwrap();
    let out = vdrs(&["-S", s.to_str().unwrap()], b"");
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("the first sheet is a tail"), "{}", text(&out.stderr));
    let out = vdrs(&["-S", "/no/such.vdrs"], b"");
    assert!(!out.status.success());
    let out = vdrs(&[], b"");
    assert!(!out.status.success(), "a path or -S is required");
}

/// Reader options in `init.lua` apply to the file named on the command line,
/// which opens before the app starts.
#[test]
fn init_lua_reader_options_apply_to_the_first_file() {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"a\n x\n").unwrap();
    let p = f.path().to_str().unwrap();
    let lua = r#"vd.option("csv_skipinitialspace", "false")"#;
    let o = vdrs_lua(&[p, "--headless", "--head", "1"], lua);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("│  x"), "{}", text(&o.stdout));
}

/// S-65 §2.2: an option applies to the files after it, in order.
#[test]
fn options_apply_to_the_files_after_them() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.csv"), dir.path().join("b.csv"));
    std::fs::write(&a, "x,y\n1,2\n").unwrap();
    std::fs::write(&b, "x,y\n1,2\n").unwrap();
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    let o = vdrs(&["--headless", "--header", "0", a, "--header=1", b], b"");
    assert!(o.status.success(), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    let (first, second) = out.split_once("\n\n").unwrap();
    assert!(first.contains("column_1") && !second.contains("column_1"), "{out}");
}

/// S-65 §2.2: an unknown option exits 2 and names the closest one.
#[test]
fn an_unknown_option_names_the_closest() {
    let o = vdrs(&["--hedder", "0", "x.csv"], b"");
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(text(&o.stderr).trim(), "vdrs: unknown option --hedder; did you mean --header?");
    let o = vdrs(&["--header", "x"], b"");
    assert_eq!(o.status.code(), Some(2));
}

/// S-65 §2.2: with no file, a pipe is read as `-`; `-S` takes no file.
#[test]
fn a_pipe_needs_no_dash_and_a_session_no_file() {
    let o = vdrs(&["--headless"], b"a,b\n1,2\n");
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("schema : 2 columns"), "{}", text(&o.stdout));
    let o = vdrs(&["-S", "s.vdrs", "a.csv"], b"");
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o.stderr).contains("-S restores a session; it takes no file"));
}

/// S-65 §2.2: `-N` loads no init.lua; `-c FILE` runs FILE in its place.
#[test]
fn nothing_and_config_choose_the_init_file() {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(b"a\n x\n").unwrap();
    let p = f.path().to_str().unwrap();
    let lua = r#"vd.option("csv_skipinitialspace", "false")"#;
    let o = vdrs_lua(&["-N", p, "--headless"], lua);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(!text(&o.stdout).contains("│  x"), "-N skips init.lua: {}", text(&o.stdout));
    let other = tempfile::Builder::new().suffix(".lua").tempfile().unwrap();
    std::fs::write(other.path(), lua).unwrap();
    let o = vdrs(&["-c", other.path().to_str().unwrap(), p, "--headless"], b"");
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("│  x"), "-c runs the file: {}", text(&o.stdout));
}

/// S-65 §3.1: load options from the command line, each for the files after it.
#[test]
fn load_options_from_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (dir.path().join("a.csv"), dir.path().join("b.csv"), dir.path().join("c.txt"));
    std::fs::write(&a, "x;y\n1;2\n").unwrap();
    std::fs::write(&b, "p;q\n").unwrap();
    std::fs::write(&c, "m\tn\n1\t2\n").unwrap();
    let [a, b, c] = [&a, &b, &c].map(|p| p.to_str().unwrap().to_string());
    let args = ["--headless", "--csv-delimiter", ";", &a, "--header", "0", &b];
    let o = vdrs(&args, b"");
    assert!(o.status.success(), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    let (first, second) = out.split_once("\n\n").unwrap();
    assert!(first.contains("schema : 2 columns"), "{out}");
    assert!(second.contains("column_1") && second.contains("column_2"), "{out}");
    let o = vdrs(&["--headless", "--filetype", "tsv", &c], b"");
    assert!(text(&o.stdout).contains("schema : 2 columns"), "{}", text(&o.stdout));
}

const ORDERS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/fixtures/orders.csv");

/// Batch mode: `-b -S session -o file` replays the session and saves the top
/// sheet; `-b file -o file` converts.
#[test]
fn batch_replays_a_session_and_saves_the_top_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let (session, out) = (dir.path().join("s.vdrs"), dir.path().join("out.csv"));
    std::fs::write(&session, format!("open {ORDERS}\n:cursor 1 status\n:open-freq-table\n"))
        .unwrap();
    let o = vdrs(&["-N", "-b", "-S", session.to_str().unwrap(), "-o", out.to_str().unwrap()], b"");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("status,count,percent,histogram\npaid,51,"), "{text}");

    let parquet = dir.path().join("o.parquet");
    let o = vdrs(&["-N", "-b", ORDERS, "-o", parquet.to_str().unwrap()], b"");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(std::fs::metadata(&parquet).unwrap().len() > 0);

    // the session's file is read with the options set before it, not the user's
    let semi = dir.path().join("semi.csv");
    std::fs::write(&semi, "a;b\n1;2\n").unwrap();
    let s2 = dir.path().join("semi.vdrs");
    let text = format!("# vdrs session\nset csv_delimiter ;\nopen {}\n", semi.display());
    std::fs::write(&s2, text).unwrap();
    let args = ["-b", "-S", s2.to_str().unwrap(), "-o", out.to_str().unwrap()];
    let o = vdrs_lua(&args, r#"vd.option("header", 0)"#);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "a,b\n1,2\n");

    // `-o -`: TSV on stdout, as VisiData's default save_filetype
    let o = vdrs(&["-N", "-b", "-S", session.to_str().unwrap(), "-o", "-"], b"");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(text.starts_with("status\tcount\tpercent\thistogram\npaid\t51\t"), "{text}");
}

/// A failed step stops the batch with the step's error and exit 1; nothing
/// is saved. `-b` needs `-o`.
#[test]
fn batch_fails_on_a_failed_step() {
    let dir = tempfile::tempdir().unwrap();
    let (session, out) = (dir.path().join("s.vdrs"), dir.path().join("out.csv"));
    std::fs::write(&session, format!("open {ORDERS}\n:select nosuchfn(status)\n:dupsel\n"))
        .unwrap();
    let o = vdrs(&["-N", "-b", "-S", session.to_str().unwrap(), "-o", out.to_str().unwrap()], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("nosuchfn"), "{o:?}");
    assert!(!out.exists());

    let o = vdrs(&["-N", "-b", ORDERS], b"");
    assert_eq!(o.status.code(), Some(2), "{o:?}");
    // a failed step writes nothing to stdout either
    let o = vdrs(&["-N", "-b", "-S", session.to_str().unwrap(), "-o", "-"], b"");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
    // a save that fails fails the batch
    let o = vdrs(&["-N", "-b", ORDERS, "-o", "/nonexistent/dir/out.csv"], b"");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let said = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(said.contains("save: /nonexistent/dir/out.csv: No such file"), "{said}");
    // a script that opens a missing file
    std::fs::write(&session, format!("open {ORDERS}\nopen /nonexistent/in.csv\n:dupsel\n"))
        .unwrap();
    let o = vdrs(&["-N", "-b", "-S", session.to_str().unwrap(), "-o", out.to_str().unwrap()], b"");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("/nonexistent/in.csv"), "{o:?}");
    assert!(!out.exists());
}

/// S-100: `-o -` writes the format of `--save-filetype`.
#[test]
fn batch_writes_save_filetype_to_stdout() {
    let args = ["-N", "--save-filetype", "md", "-b", "-", "-o", "-"];
    let o = vdrs(&args, "k\tn\né\t1\n".as_bytes());
    assert_eq!(text(&o.stdout), "|k  |n  |\n|---|--:|\n|é  |1  |\n\n", "{}", text(&o.stderr));
}

/// S-103: `-b -p LOG -o OUT` replays a VisiData log. `name=value` fills it in,
/// and `-p -` reads it from the pipe.
#[test]
fn batch_replays_a_visidata_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    let (log, out) = (path("log.vdj"), path("out.csv"));
    let step = r#"{"sheet": "orders", "col": "${by}", "longname": "freq-col"}"#;
    let text = format!("{{\"longname\": \"open-file\", \"input\": \"${{in}}\"}}\n{step}\n");
    std::fs::write(&log, &text).unwrap();
    let file = format!("in={ORDERS}");
    let o = vdrs(&["-N", "-b", "-p", &log, &file, "by=status", "-o", &out], b"");
    assert!(o.status.success(), "{}", self::text(&o.stderr));
    let saved = std::fs::read_to_string(&out).unwrap();
    assert!(saved.starts_with("status,count,percent,histogram\npaid,51,"), "{saved}");

    let args = ["-N", "-b", "-p", "-", &file, "by=status", "-o", "-"];
    let o = vdrs(&args, text.as_bytes());
    assert!(o.status.success(), "{}", self::text(&o.stderr));
    assert!(self::text(&o.stdout).starts_with("status\tcount\t"), "{o:?}");

    // a file on the command line is there before the log starts
    let o = vdrs(&["-N", "-b", ORDERS, "-p", "-", "-o", "-"], b"col status\nfreq-col\n");
    assert!(o.status.success(), "{}", self::text(&o.stderr));
    assert!(self::text(&o.stdout).starts_with("status\tcount\t"), "{o:?}");
}

/// S-103: the first step that fails stops the batch, and nothing is saved.
#[test]
fn a_failed_step_of_a_visidata_log_fails_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    let run = |log: &str, more: &[&str]| {
        let args = ["-N", "-b", "-p", "-", "-o", out.to_str().unwrap()];
        vdrs(&[&args, more].concat(), log.replace("ORDERS", ORDERS).as_bytes())
    };
    let ran = dir.path().join("ran");
    let shell =
        format!("open-file ORDERS\naddcol-shell {{\"command\": \"touch {}\"}}\n", ran.display());
    for (log, want) in [
        (
            "open-file ORDERS\nselect-expr amount > 1\nkey-col\n",
            "vdrs: stdin:2: select-expr: Python expression `amount > 1`: vdrs takes SQL; \
             stopped, 1 steps not run\n",
        ),
        ("open-file /no/such.csv\nkey-col\n", "vdrs: stdin:1: open-file: "),
        (&shell, "vdrs: a step waits for input; batch mode can't answer it\n"),
        ("option global null_value x\n", "vdrs: the log opened no sheet\n"),
    ] {
        let o = run(log, &[]);
        assert_eq!(o.status.code(), Some(1), "{o:?}");
        assert!(text(&o.stderr).starts_with(want), "{}", text(&o.stderr));
        assert!(!out.exists() && !ran.exists());
    }

    // the same failure as a warning; `--replay-wait` does not slow a batch
    let log = "open-file ORDERS\nselect-expr amount > 1\ncol status\nfreq-col\n";
    let start = std::time::Instant::now();
    let o = run(log, &["--replay-ignore-errors", "-w", "60"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(start.elapsed().as_secs() < 60);
    assert!(text(&o.stderr).contains("stdin:2: select-expr: "), "{}", text(&o.stderr));
    assert!(std::fs::read_to_string(&out).unwrap().starts_with("status,count"));
}

/// S-103: what `-p` does not go with, and the files it does not take.
#[test]
fn play_refuses_what_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("s.vdrs");
    std::fs::write(&script, "").unwrap();
    let script = script.to_str().unwrap();
    for (args, code, want) in [
        (&["-p", "a.vd", "-S", script][..], 2, "cannot be used with"),
        (&["-p", "a.vd", "--headless"], 2, "cannot be used with"),
        (&["-p", "-", "-"], 2, "-p - reads the log from stdin; it can't be a file too"),
        (&["-p", script], 1, "-p takes a .vd, .vdj or .vdx file; -S takes a .vdrs script"),
        (&["-p", "/no/such.vd"], 1, "/no/such.vd: No such file"),
    ] {
        let o = vdrs(args, b"");
        assert_eq!(o.status.code(), Some(code), "{args:?} {o:?}");
        assert!(text(&o.stderr).contains(want), "{}", text(&o.stderr));
    }
}
