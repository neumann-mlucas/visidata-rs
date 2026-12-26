//! Batch mode (`vdrs -b -o FILE`): open the files, replay a `-S` session or a
//! `-p` VisiData log, save the top sheet to FILE and exit, with no terminal.
//! As VisiData's `vd -b -p script -o FILE`.

use ratatui::backend::TestBackend;

use super::*;

/// Screen size of the off-screen draw. The draw asks for the rows it shows,
/// so a VisiData-sized screen keeps that work as in the TUI.
const SCREEN: (u16, u16) = (200, 50);

/// Run the batch. An error when a step fails (the first error status, as
/// `Ctrl+E` lists it), when a step waits for input, or when the save fails.
/// `output` `-` writes to stdout in the format of option `save_filetype`.
pub async fn batch(
    first: crate::reader::LoadedSource,
    rest: Vec<crate::reader::LoadedSource>,
    plugins: Option<crate::plugins::Plugins>,
    script: Option<Script>,
    positions: Vec<Option<String>>,
    output: &str,
) -> Result<()> {
    let mut app = App::with_files(first, rest, plugins, None);
    app.start_at(positions);
    app.spawn_materialize();
    // no screen to show first: load into memory beside the first window,
    // not after it (0.17 s on 1M rows, 2026-12-20)
    app.load_into_memory();
    let mut term = Terminal::new(TestBackend::new(SCREEN.0, SCREEN.1))?;
    app.replay.batch = true;
    if let Some(s) = script {
        app.start(s);
    }
    driver::pump_unlimited(&mut app, &mut term).await?;
    for w in &app.replay.warnings {
        eprintln!("vdrs: {w}");
    }
    app.batch_failure()?;
    if app.replay.blank.is_some() {
        anyhow::bail!("the log opened no sheet");
    }
    // stdout: save into a temp dir (savers replace the file), then copy it
    let tmp = if output == "-" { Some(tempfile::tempdir()?) } else { None };
    let path = tmp.as_ref().map(|d| d.path().join(format!("out.{}", app.save_opts().filetype)));
    let save = path.as_ref().map_or_else(|| output.to_string(), |p| p.display().to_string());
    // `-o` names the output: it replaces a file there, as VisiData's batch save
    app.save_active(&save, true);
    driver::pump_unlimited(&mut app, &mut term).await?;
    app.batch_failure()?;
    if let Some(p) = path {
        std::io::copy(&mut std::fs::File::open(p)?, &mut std::io::stdout().lock())?;
    }
    Ok(())
}

impl App {
    fn batch_failure(&self) -> Result<()> {
        if let Some(s) = self.statuses.iter().find(|s| s.error) {
            anyhow::bail!("{}", s.text);
        }
        if self.prompt.input.is_some() || self.confirm.is_some() {
            anyhow::bail!("a step waits for input; batch mode can't answer it");
        }
        Ok(())
    }
}
