//! The terminal: raw mode in and out, suspend (`^Z`), the panic hook.

use super::*;

/// Work that needs the terminal: the run loop leaves the screen, does it,
/// and draws again.
pub(super) enum TerminalRequest {
    /// `gO`: this file in `$EDITOR`, then `init.lua` is read again.
    EditConfig(std::path::PathBuf),
    /// `^O` / `g^O` on a directory sheet: a file in `$EDITOR`.
    EditFile(std::path::PathBuf),
    /// `Ctrl+O` (S-78 §1): a cell's text in `$EDITOR`; another text edits it.
    EditCell(SysEdit),
    /// `:sysedit-selected` (S-101): rows in `$EDITOR`.
    EditRows(SysEditRows),
    /// open-url: `program` with `arg`, until it exits.
    Launch { program: String, arg: String },
    /// `<C-z>`: stop the process.
    Suspend,
}

impl App {
    /// Do what waits for the terminal, in the order asked. `true`: there was
    /// something, so the screen needs a redraw.
    pub(super) fn run_terminal_requests<B: ratatui::backend::Backend>(
        &mut self,
        term: &mut Terminal<B>,
    ) -> bool {
        let any = !self.terminal_requests.is_empty();
        while let Some(request) = self.terminal_requests.pop_front() {
            if let Err(e) = self.run_terminal_request(term, request) {
                self.fail(e);
            }
        }
        any
    }

    fn run_terminal_request<B: ratatui::backend::Backend>(
        &mut self,
        term: &mut Terminal<B>,
        request: TerminalRequest,
    ) -> Result<(), String> {
        let mouse = self.mouse();
        match request {
            TerminalRequest::EditConfig(path) => {
                run_editor(term, mouse, &path).map_err(|e| format!("open-config: {e}"))?;
                self.reload_plugins_if_changed();
            }
            TerminalRequest::EditFile(path) => run_editor(term, mouse, &path)
                .map_err(|e| format!("sysopen-row: {}: {e}", path.display()))?,
            TerminalRequest::EditCell(edit) => {
                run_editor(term, mouse, &edit.file).map_err(|e| format!("sysedit-cell: {e}"))?;
                self.sysedit_done(edit);
            }
            TerminalRequest::EditRows(edit) => {
                run_editor(term, mouse, &edit.file.path)
                    .map_err(|e| format!("sysedit-selected: {e}"))?;
                self.sysedit_rows_done(edit);
            }
            TerminalRequest::Launch { program, arg } => {
                run_program(term, mouse, &program, &arg).map_err(|e| format!("{program}: {e}"))?
            }
            TerminalRequest::Suspend => {
                suspend(term, mouse).map_err(|e| format!("suspend: {e}"))?
            }
        }
        Ok(())
    }
}

/// Entry point from main.
/// `session`: a `.vdrs` file `initial` is the first sheet of (`vdrs -S`).
pub async fn run(
    first: crate::reader::LoadedSource,
    rest: Vec<crate::reader::LoadedSource>,
    plugins: Option<crate::plugins::Plugins>,
    plugin_warning: Option<String>,
    script: Option<super::Script>,
    positions: Vec<Option<String>>,
) -> Result<()> {
    install_panic_hook();

    enable_raw_mode().context("no usable terminal (try --headless)")?;
    let _restore = Restore;
    let mut stdout = io::stdout();
    crossterm::execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
    push_key_flags();
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::with_files(first, rest, plugins, plugin_warning);
    app.start_at(positions);
    if app.mouse() {
        crossterm::execute!(io::stdout(), crossterm::event::EnableMouseCapture)?;
    }
    app.color = crate::theme::ColorDepth::from_env(|k| std::env::var(k).ok());
    if let Some(s) = script {
        app.start(s);
    }
    app.run(&mut terminal).await
}

/// Puts the terminal back on every exit from [`run`], `?` included.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        restore_terminal().ok();
    }
}

/// Undo [`run`]'s terminal setup: key flags, raw mode, mouse, paste, screen.
pub(super) fn restore_terminal() -> io::Result<()> {
    pop_key_flags();
    let raw = disable_raw_mode(); // the screen goes back even if this fails
    crossterm::execute!(
        io::stdout(),
        crossterm::event::DisableMouseCapture,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    )?;
    raw
}

/// Kitty keyboard protocol (S-26 A6): `Esc` comes at once, `<C-i>` ≠ `<Tab>`,
/// `<C-h>` ≠ `<BS>`. Alternate keys make a modified shifted key arrive as the
/// symbol it types: Alt+Shift+`=` is `<A-+>`, not `<A-=>`. Terminals without
/// the protocol ignore the sequence (no support query: it would stall on
/// terminals that never answer).
pub(super) fn push_key_flags() {
    use crossterm::event::{KeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
    let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS;
    crossterm::execute!(io::stdout(), PushKeyboardEnhancementFlags(flags)).ok();
}

pub(super) fn pop_key_flags() {
    crossterm::execute!(io::stdout(), crossterm::event::PopKeyboardEnhancementFlags).ok();
}

/// Give the terminal back, run `f`, and take the terminal again.
fn outside<B: ratatui::backend::Backend, T>(
    term: &mut Terminal<B>,
    mouse: bool,
    f: impl FnOnce() -> T,
) -> Result<T> {
    restore_terminal()?;
    let done = f();
    enable_raw_mode()?;
    crossterm::execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
    )?;
    push_key_flags();
    if mouse {
        crossterm::execute!(io::stdout(), crossterm::event::EnableMouseCapture)?;
    }
    // `term.clear()` would ask the terminal for the cursor, and the
    // event stream eats the reply: reset both buffers for a full redraw
    term.swap_buffers();
    term.swap_buffers();
    Ok(done)
}

/// `<C-z>`: restore the terminal, stop until `fg` (SIGCONT), take it back.
fn suspend<B: ratatui::backend::Backend>(term: &mut Terminal<B>, mouse: bool) -> Result<()> {
    #[cfg(unix)]
    outside(term, mouse, || {
        // the stop lands before `kill` is reaped; `fg` continues from here
        std::process::Command::new("kill").args(["-TSTP", &std::process::id().to_string()]).status()
    })?
    .context("kill -TSTP")?;
    #[cfg(not(unix))]
    let _ = (term, mouse);
    Ok(())
}

/// `gO`: leave the screen, run `$VISUAL` / `$EDITOR` (default `vi`) on
/// `path`, and come back. Tests never start an editor.
fn run_editor<B: ratatui::backend::Backend>(
    term: &mut Terminal<B>,
    mouse: bool,
    path: &std::path::Path,
) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let editor = (std::env::var("VISUAL").ok().filter(|e| !e.is_empty()))
        .or_else(|| std::env::var("EDITOR").ok().filter(|e| !e.is_empty()))
        .unwrap_or_else(|| "vi".into());
    let status = run_in_shell(term, mouse, &editor, path.as_os_str())?;
    anyhow::ensure!(status.success(), "{editor} exited with {status}");
    Ok(())
}

/// Leave the screen, run `program` with `arg`, and come back. Tests never
/// run it.
fn run_program<B: ratatui::backend::Backend>(
    term: &mut Terminal<B>,
    mouse: bool,
    program: &str,
    arg: &str,
) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let status = run_in_shell(term, mouse, program, arg.as_ref())?;
    anyhow::ensure!(status.success(), "exited with {status}");
    Ok(())
}

/// `program` with `arg`, outside the screen. The shell splits `program`:
/// `$EDITOR` and `$BROWSER` may hold arguments (`code -w`).
fn run_in_shell<B: ratatui::backend::Backend>(
    term: &mut Terminal<B>,
    mouse: bool,
    program: &str,
    arg: &std::ffi::OsStr,
) -> Result<std::process::ExitStatus> {
    outside(term, mouse, || {
        std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("{program} \"$1\""))
            .arg("vdrs")
            .arg(arg)
            .status()
    })?
    .with_context(|| program.to_string())
}

/// The thread that draws: the one that installs the panic hook.
static UI_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

/// A panic on the UI thread restores the terminal and prints. A panic on
/// another thread (a job) does neither (B14): the job's result says it
/// crashed, with the message, and the screen stays in raw mode.
pub(super) fn install_panic_hook() {
    UI_THREAD.get_or_init(|| std::thread::current().id());
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if on_ui_thread() {
            let _ = restore_terminal();
            default(info);
        }
    }));
}

/// No UI thread recorded (headless, batch, tests) counts as the UI thread.
fn on_ui_thread() -> bool {
    UI_THREAD.get().is_none_or(|id| *id == std::thread::current().id())
}

/// The terminal's events, read on a thread of their own (B16). crossterm
/// never returns from a read of a closed terminal: on the app's thread
/// (as with its `EventStream`) that stops the loop for good, signals included.
///
/// The thread reads only while [`Events::next`] waits, so an editor that
/// the app starts between two events gets its own keys.
pub(super) struct Events {
    ask: std::sync::mpsc::Sender<()>,
    batches: tokio::sync::mpsc::Receiver<io::Result<Vec<CtEvent>>>,
    /// The thread owes a batch: a dropped `next` left it reading.
    asked: bool,
    queued: std::collections::VecDeque<CtEvent>,
}

impl Events {
    pub(super) fn new() -> Self {
        let (ask, asks) = std::sync::mpsc::channel();
        let (tx, batches) = tokio::sync::mpsc::channel(1);
        std::thread::spawn(
            move || {
                while asks.recv().is_ok() && tx.blocking_send(read_batch()).is_ok() {}
            },
        );
        Self { ask, batches, asked: false, queued: Default::default() }
    }

    /// The next event; `None` if the reader thread is gone. Cancel safe.
    pub(super) async fn next(&mut self) -> Option<io::Result<CtEvent>> {
        loop {
            if let Some(event) = self.queued.pop_front() {
                return Some(Ok(event));
            }
            if !self.asked {
                self.ask.send(()).ok()?;
                self.asked = true;
            }
            let batch = self.batches.recv().await?;
            self.asked = false;
            match batch {
                Ok(events) => self.queued.extend(events),
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

/// Waits for one event and takes those already there too, so a burst of
/// keys costs one draw. Capped: a steady flood must still draw.
fn read_batch() -> io::Result<Vec<CtEvent>> {
    use crossterm::event::{poll, read};
    let mut batch = vec![read()?];
    while batch.len() < 256 && poll(Duration::ZERO)? {
        batch.push(read()?);
    }
    Ok(batch)
}

/// Receives on SIGTERM, SIGHUP and SIGINT (`kill`, a closed terminal), for
/// the app loop to select on (B15). Raw mode turns `Ctrl+C` into a key, so
/// SIGINT comes only from another process. Off Unix, or if no handler can be
/// installed, the channel is closed.
pub(super) fn stop_signals() -> tokio::sync::mpsc::Receiver<()> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        for kind in [SignalKind::terminate(), SignalKind::hangup(), SignalKind::interrupt()] {
            let Ok(mut signals) = signal(kind) else { continue };
            let tx = tx.clone();
            tokio::spawn(async move {
                while signals.recv().await.is_some() && tx.send(()).await.is_ok() {}
            });
        }
    }
    drop(tx);
    rx
}
