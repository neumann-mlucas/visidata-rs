use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, anyhow};
use clap::{CommandFactory, FromArgMatches, Parser, ValueEnum};

use visidata_rs::cli::Step;
use visidata_rs::remote::Listener;
use visidata_rs::{app, plugins, reader};

/// Modal terminal data explorer. Alpha.
///
/// Files open each as its own sheet, the first on top; `-` is stdin, and with
/// no file a pipe is read. `--name value` (or `--name=value`, `--name` for
/// true) sets any option of the options sheet (O) for the files after it.
/// `+row` or `+col:row` (row from 0) puts the cursor there in the file before.
#[derive(Parser, Debug)]
#[command(
    name = "vdrs",
    version,
    about,
    override_usage = "vdrs [FLAGS] [--option value]... [FILE|-]... [+row|+col:row]",
    after_help = "Every option on the options sheet (O) works as --name value; \
                  -d X is --delimiter X, -w X is --replay-wait X."
)]
struct Cli {
    /// Restore a session (`:mksession`, or the one saved on quit).
    #[arg(short = 'S', long = "session", value_name = "FILE")]
    session: Option<String>,

    /// Replay a VisiData command log (.vd, .vdj, .vdx; `-`: stdin). After it,
    /// `name=value` replaces {name} in the log (${name} in a .vdj and in stdin).
    #[arg(short = 'p', long, value_name = "FILE", conflicts_with_all = ["session", "headless"])]
    play: Option<String>,

    /// Load no init.lua, options.lua, macros.lua or .vdrs.lua.
    #[arg(short = 'N', long)]
    nothing: bool,

    /// Run FILE in place of init.lua.
    #[arg(short = 'c', long, value_name = "FILE", conflicts_with = "nothing")]
    config: Option<PathBuf>,

    /// Force a format (stdin, or a wrong extension). `format_help` fills in the list.
    #[arg(short = 'f', long)]
    format: Option<String>,

    /// Don't start the TUI — print shape, schema, and the first N rows, then exit.
    #[arg(long)]
    headless: bool,

    /// Rows to print in headless mode.
    #[arg(long, default_value_t = 10)]
    head: usize,

    /// Batch mode: no TUI. Open the files, replay the -S session or the -p log, save the top sheet to -o, exit.
    #[arg(short = 'b', long, requires = "output", conflicts_with = "headless")]
    batch: bool,

    /// Batch mode's output file; its extension picks the format, as :save. `-`: TSV to stdout.
    #[arg(short = 'o', long, value_name = "FILE", requires = "batch")]
    output: Option<String>,

    /// Experimental: let programs of this user read the open sheets through a Unix socket.
    /// Without a path: $XDG_RUNTIME_DIR/vdrs/<pid>.sock.
    #[arg(long, value_name = "PATH", num_args = 0..=1, require_equals = true,
          conflicts_with_all = ["headless", "batch"])]
    listen: Option<Option<PathBuf>>,

    /// Experimental: let the programs that --listen admits run commands too, not only read.
    #[arg(long, requires = "listen")]
    allow_exec: bool,

    /// Experimental: ask a vdrs that listens, print its answer as JSON, exit. Methods: help,
    /// state, rows, subscribe, exec, input. PARAMS is a JSON object; for exec
    /// also a command, for input also keys. The last flag.
    #[arg(long, value_names = ["METHOD", "PARAMS"], num_args = 1..=2, allow_hyphen_values = true,
          conflicts_with_all = ["listen", "session", "play", "headless", "batch"])]
    remote: Vec<String>,

    /// The socket --remote asks. Default: $VDRS_SOCKET, else the only vdrs that listens.
    #[arg(long, value_name = "PATH", requires = "remote")]
    server: Option<PathBuf>,
}

fn main() -> ExitCode {
    let walk = match visidata_rs::cli::walk(std::env::args_os()) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("vdrs: {e}");
            return ExitCode::from(2);
        }
    };
    let matches =
        Cli::command().mut_arg("format", |a| a.help(format_help())).get_matches_from(walk.flags);
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    if let Some(method) = cli.remote.first() {
        if !walk.steps.is_empty() {
            eprintln!("vdrs: --remote takes no file and no option");
            return ExitCode::from(2);
        }
        let params = cli.remote.get(1).map(String::as_str);
        return visidata_rs::remote::call(cli.server.as_deref(), method, params);
    }
    match run(cli, walk.steps, &walk.values) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("vdrs: {e:#}"); // `:#` = include the cause chain
            ExitCode::from(1)
        }
    }
}

/// The `--format` help: every name `reader::SourceKind` accepts, so the list
/// can't drift from the readers.
fn format_help() -> String {
    let names: Vec<String> = reader::SourceKind::value_variants()
        .iter()
        .filter_map(ValueEnum::to_possible_value)
        .flat_map(|v| v.get_name_and_aliases().map(str::to_string).collect::<Vec<_>>())
        .collect();
    format!(
        "Force a format (stdin, or a wrong extension): {}, or a Lua loader's name",
        names.join(", ")
    )
}

fn run(cli: Cli, mut steps: Vec<Step>, values: &[(String, String)]) -> anyhow::Result<ExitCode> {
    let stdin_file = steps.iter().any(|s| matches!(s, Step::Open(p) if p == "-"));
    if stdin_file && cli.play.as_deref() == Some("-") {
        eprintln!("vdrs: -p - reads the log from stdin; it can't be a file too");
        return Ok(ExitCode::from(2));
    }
    let log = cli.play.as_deref().map(|p| visidata_rs::vdlog::read(p, values));
    let log = log.transpose().map_err(|e| anyhow!("{e}"))?;
    // before the files: a taken socket shouldn't wait for a load
    let listener = match cli.listen.as_ref().map(|p| Listener::bind(p.as_deref())).transpose() {
        Ok(l) => l.map(|l| l.allow_exec(cli.allow_exec)),
        Err(e) => {
            eprintln!("vdrs: {e}");
            return Ok(ExitCode::from(2));
        }
    };
    // Load Lua plugins before the initial read so `vd.register_loader` rules
    // can intercept a user-supplied extension. Plugin-load failure is reported
    // but non-fatal — users without an `init.lua` are the common case.
    if !cli.headless && !cli.batch {
        // before load: a file appearing later would count as an edit and reload
        plugins::ensure_default_config();
    }
    let (mut plugins, mut plugin_warning) =
        plugins::Plugins::load_for_cli(cli.nothing, cli.config.clone());
    let opens = steps.iter().filter(|s| matches!(s, Step::Open(_))).count();
    let mut session_set = None;
    match &cli.session {
        Some(_) if opens > 0 => {
            eprintln!("vdrs: -S restores a session; it takes no file");
            return Ok(ExitCode::from(2));
        }
        Some(s) => {
            let text = std::fs::read_to_string(s).with_context(|| s.clone())?;
            let root = visidata_rs::session::first_root(&text).map_err(|e| anyhow!("{s}: {e}"))?;
            session_set = Some(visidata_rs::session::first_options(&text));
            steps.push(Step::Open(OsString::from(root)));
        }
        // the log opens the files
        None if log.is_some() => {}
        // `cmd | vdrs`: read the pipe, as `-`
        None if opens == 0 && !std::io::stdin().is_terminal() => steps.push(Step::Open("-".into())),
        None if opens == 0 => {
            eprintln!("vdrs: give a file to open, pipe one in, -S <session> or -p <log>");
            return Ok(ExitCode::from(2));
        }
        None => {}
    }
    // Left to right: an option applies to the files after it (S-65 §2.2).
    let mut loaded = Vec::new();
    let mut positions: Vec<Option<String>> = Vec::new();
    let mut after_last = None;
    // The TUI opens what it can (B19): a missing file is a new sheet, another
    // failure a warning. `--headless` and `-b` stop at the first failure.
    let lenient = !cli.headless && !cli.batch && cli.session.is_none();
    let mut failed: Vec<String> = Vec::new();
    let mut last_failed = false;
    for step in steps {
        match step {
            Step::Set { name, value } => {
                if let Err(e) = plugins.set_cli_option(&name, &value) {
                    eprintln!("vdrs: --{name}: {e}");
                    return Ok(ExitCode::from(2));
                }
                after_last = Some(name);
            }
            // a position after a file that failed goes with it
            Step::Pos(_) if last_failed => {}
            Step::Pos(at) => match positions.last_mut() {
                Some(p) => *p = Some(at),
                None => positions.push(Some(at)), // before any file: the top sheet
            },
            Step::Open(path) => {
                visidata_rs::duckdb::set_cmd(plugins.options().value("duckdb_cmd"));
                // `-S`: read as the session's sheet was, then the user's options again
                let before = session_set.take().map(|set| plugins.session_options(&set));
                plugins::set_s3_options(Some(&plugins));
                // anyhow!: OpenError's message already holds its source; `:#` would repeat it
                let mut opened = plugins::open(Some(&plugins), &path, cli.format.as_deref());
                if lenient {
                    opened = reader::LoadedSource::or_new_file(opened, path.as_ref());
                }
                let l = match opened {
                    Ok(l) => l,
                    Err(e) if lenient => {
                        failed.push(e.to_string());
                        last_failed = true;
                        continue;
                    }
                    Err(e) => return Err(anyhow!("{e}")),
                };
                if let Some(o) = before {
                    plugins.restore_options(o);
                }
                last_failed = false;
                loaded.push(l);
                if positions.len() < loaded.len() {
                    positions.push(None);
                }
                after_last = None;
            }
        }
    }
    let blank = loaded.is_empty() && failed.is_empty() && log.is_some();
    if blank {
        loaded.push(reader::LoadedSource::empty());
        positions.clear();
    }
    if loaded.is_empty() {
        return Err(anyhow!("{}", failed.join("; ")));
    }
    if !failed.is_empty() {
        let msg = format!("not opened: {}", failed.join("; "));
        plugin_warning = Some(plugin_warning.map_or(msg.clone(), |w| format!("{w}; {msg}")));
    }
    // S-65 §7: a load option after the last file reads nothing; say so
    if let Some(name) = after_last.filter(|n| log.is_none() && visidata_rs::options::is_load(n)) {
        let msg = format!("--{} after the last file: no file reads it", name.replace('_', "-"));
        plugin_warning = Some(plugin_warning.map_or(msg.clone(), |w| format!("{w}; {msg}")));
    }
    visidata_rs::duckdb::set_cmd(plugins.options().value("duckdb_cmd"));
    plugins::set_s3_options(Some(&plugins));
    let plugins = Some(plugins);
    if cli.headless {
        if let Some(w) = &plugin_warning {
            eprintln!("vdrs: {w}");
        }
        for (i, l) in loaded.iter().enumerate() {
            if i > 0 {
                println!();
            }
            print_headless(l, cli.head)?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let script = match log {
        Some(log) => Some(app::Script::Log { log, blank }),
        None => cli.session.map(app::Script::Session),
    };
    let first = loaded.remove(0); // `paths` isn't empty
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().context("tokio")?;
    if let Some(output) = cli.output.as_deref() {
        if let Some(w) = &plugin_warning {
            eprintln!("vdrs: {w}");
        }
        let result = rt.block_on(app::batch(first, loaded, plugins, script, positions, output));
        rt.shutdown_background();
        return result.map(|()| ExitCode::SUCCESS);
    }
    let app = app::run(first, loaded, plugins, plugin_warning, script, positions, listener);
    let result = rt.block_on(app);
    rt.shutdown_background(); // or quitting waits for running sorts and loads
    result.map(|()| ExitCode::SUCCESS)
}

fn print_headless(src: &reader::LoadedSource, head: usize) -> anyhow::Result<()> {
    use std::io::Write;
    let df = src
        .lazy
        .clone()
        .limit(u32::try_from(head).unwrap_or(u32::MAX))
        .collect()
        .map_err(|e| anyhow!("polars: {e}"))?;
    let mut out = std::io::stdout().lock();
    let written = (|| -> std::io::Result<()> {
        writeln!(out, "source : {} ({:?})", src.display_name, src.kind)?;
        writeln!(out, "schema : {} columns", df.width())?;
        for (name, dtype) in df.schema().iter() {
            writeln!(out, "  {name:<20} {dtype}")?;
        }
        writeln!(out, "head   :")?;
        writeln!(out, "{df}")
    })();
    match written {
        // `vdrs --headless x | head`: the reader left early; that's fine.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        other => other.context("write"),
    }
}
