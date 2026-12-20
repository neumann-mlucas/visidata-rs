//! Batch mode (`vdrs -b -o FILE`): open the files, replay a `-S` session,
//! save the top sheet to FILE and exit, with no terminal. As VisiData's
//! `vd -b -p script -o FILE`, with a vdrs session as the script.

use ratatui::backend::TestBackend;

use super::*;

/// Screen size of the off-screen draw. The draw asks for the rows it shows,
/// so a VisiData-sized screen keeps that work as in the TUI.
const SCREEN: (u16, u16) = (200, 50);

/// Run the batch. An error when a step fails (the first error status, as
/// `Ctrl+E` lists it), when a step waits for input, or when the save fails.
pub async fn batch(
    first: crate::reader::LoadedSource,
    rest: Vec<crate::reader::LoadedSource>,
    plugins: Option<crate::plugins::Plugins>,
    session: Option<String>,
    positions: Vec<Option<String>>,
    output: &str,
) -> Result<()> {
    let mut app = App::with_files(first, rest, plugins, None);
    app.start_at(positions);
    app.spawn_materialize();
    let mut term = Terminal::new(TestBackend::new(SCREEN.0, SCREEN.1))?;
    if let Some(s) = session {
        app.source(&s, true);
    }
    driver::pump(&mut app, &mut term).await?;
    app.batch_failure()?;
    app.dispatch(Action::Save { path: output.to_string() });
    driver::pump(&mut app, &mut term).await?;
    app.batch_failure()
}

impl App {
    fn batch_failure(&self) -> Result<()> {
        if let Some(s) = self.statuses.iter().find(|s| s.error) {
            anyhow::bail!("{}", s.text);
        }
        if self.input.is_some() || self.confirm.is_some() {
            anyhow::bail!("a step waits for input; batch mode can't answer it");
        }
        Ok(())
    }
}
