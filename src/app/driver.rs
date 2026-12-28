//! Drive an [`App`] with no terminal: keys in, background materialize, draw into
//! a `TestBackend`. The scenario `Harness` (tests) and the benches
//! (`--features bench`, S-62) share this loop, so a bench times the key path
//! that a test checks. Batch mode (`vdrs -b`) runs on [`pump_unlimited`].
#[cfg(any(test, feature = "bench"))]
use std::ffi::OsStr;
use std::time::Duration;

use anyhow::{Result, anyhow};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::App;
#[cfg(any(test, feature = "bench"))]
use crate::key::{Key, KeyCode};
#[cfg(any(test, feature = "bench"))]
use crate::sheet::Sheet;

/// Apply background results until `app` is idle, then draw. An error when no
/// result arrives within [`SETTLE`].
#[cfg(any(test, feature = "bench"))]
pub(crate) async fn pump(app: &mut App, term: &mut Terminal<TestBackend>) -> Result<()> {
    pump_until(app, term, App::settled, Some(SETTLE)).await
}

/// [`pump`] without a limit, for batch mode: a save of a big file sends
/// nothing until it ends.
pub(super) async fn pump_unlimited(app: &mut App, term: &mut Terminal<TestBackend>) -> Result<()> {
    pump_until(app, term, App::settled, None).await
}

/// How long [`pump`] waits for the next background result before it fails.
/// Generous: parallel tests share CPUs, and a load into memory of a big file
/// sends nothing until it ends.
#[cfg(any(test, feature = "bench"))]
const SETTLE: Duration = Duration::from_secs(120);

/// [`pump`], stopping once `done` holds instead of when `app` is idle. An
/// error when no result arrives within `limit`: the app never settled.
async fn pump_until(
    app: &mut App,
    term: &mut Terminal<TestBackend>,
    done: fn(&App) -> bool,
    limit: Option<Duration>,
) -> Result<()> {
    loop {
        app.fire_push_hooks();
        app.apply_start_at();
        app.ask_sel_stats();
        app.ask_footer();
        app.follow_link();
        app.feed_other_pane();
        app.pump_macro();
        app.pump_execs();
        if done(app) {
            break;
        }
        if app.idle()
            && let Some(left) = app.replay_pause()
        {
            tokio::time::sleep(left).await;
            continue;
        }
        let next = app.materialize_rx.recv();
        let next = match limit {
            Some(limit) => tokio::time::timeout(limit, next).await,
            None => Ok(next.await),
        };
        match next {
            Ok(Some(res)) => app.on_materialize(res),
            Ok(None) => break, // no sender left: nothing more can land
            Err(_) => {
                let jobs: Vec<&str> = app.busy.iter().map(|j| j.label).collect();
                let s = app.sheets.active();
                return Err(anyhow!(
                    "not settled after {limit:?}: jobs {jobs:?}, window loaded {}, counting {}",
                    s.is_loaded(),
                    s.is_counting()
                ));
            }
        }
    }
    // stale results (superseded counts) may still be queued; apply them too
    while let Ok(res) = app.materialize_rx.try_recv() {
        app.on_materialize(res);
    }
    app.draw(term)
}

/// Press each space-separated key token (`"g g"`, `"<C-d>"`), drawing after
/// each as the run loop does, then [`pump`].
#[cfg(any(test, feature = "bench"))]
pub(crate) async fn keys(app: &mut App, term: &mut Terminal<TestBackend>, ks: &str) -> Result<()> {
    for k in ks.split(' ').filter(|k| !k.is_empty()) {
        app.on_key(k.parse().map_err(|e| anyhow!("key {k:?}: {e}"))?);
        app.draw(term)?;
    }
    pump(app, term).await
}

/// One vdrs screen on one file, for benches and the web demo (S-104). Every
/// method needs a running tokio runtime, because the app spawns its Polars
/// work on it.
#[cfg(any(test, feature = "bench"))]
pub struct Driver {
    app: App,
    term: Terminal<TestBackend>,
}

#[cfg(any(test, feature = "bench"))]
impl Driver {
    /// Open `path` as `vdrs path` does, without plugins, on a `width` x
    /// `height` screen. Returns once the app is idle: the first window, the
    /// row count and the load into memory landed.
    pub async fn open(path: &OsStr, width: u16, height: u16) -> Result<Self> {
        let mut d = Self::start(path, width, height)?;
        pump(&mut d.app, &mut d.term).await?;
        Ok(d)
    }

    /// The app on `path`, its first window asked for.
    fn start(path: &OsStr, width: u16, height: u16) -> Result<Self> {
        let loaded = crate::reader::open(path, None)?;
        let mut app = App::new(Sheet::from_source(0, loaded), None, None);
        app.spawn_materialize();
        Ok(Self { app, term: Terminal::new(TestBackend::new(width, height))? })
    }

    /// [`open`](Self::open), returning at the first screen: the first window
    /// and the row count landed, and the load into memory may still run.
    pub async fn open_screen(path: &OsStr, width: u16, height: u16) -> Result<Self> {
        let mut d = Self::start(path, width, height)?;
        let screen = |a: &App| a.sheets.active().is_loaded() && !a.sheets.active().is_counting();
        pump_until(&mut d.app, &mut d.term, screen, Some(SETTLE)).await?;
        Ok(d)
    }

    /// The app on `path`, returning once its first window is drawn. The row
    /// count and the load into memory may still run (S-83, gate G1).
    pub async fn open_first_frame(path: &OsStr, width: u16, height: u16) -> Result<Self> {
        let mut d = Self::start(path, width, height)?;
        pump_until(&mut d.app, &mut d.term, |a| a.sheets.active().is_loaded(), Some(SETTLE))
            .await?;
        Ok(d)
    }

    /// `Ok` once the source sheet (the bottom of the stack) is in memory.
    /// The error says why it is not: no memory plan, or the load failed.
    #[expect(clippy::expect_used, reason = "the sheet stack is never empty")]
    pub fn in_memory(&self) -> Result<()> {
        let s = self.app.sheets.iter().next().expect("sheet stack never empty");
        if s.state.memory_base.is_some() {
            return Ok(());
        }
        if s.memory_plan().is_none() {
            return Err(anyhow!("no memory plan: not a plain CSV or TSV of 1 GiB or less"));
        }
        let toast = self.app.toast.as_deref().unwrap_or("none");
        Err(anyhow!("load into memory did not land; last toast: {toast}"))
    }

    /// Wait until the app is idle: every background job, the load into
    /// memory among them, landed.
    pub async fn settle(&mut self) -> Result<()> {
        pump(&mut self.app, &mut self.term).await
    }

    /// Press space-separated key tokens; returns when the app is idle again.
    pub async fn keys(&mut self, ks: &str) -> Result<()> {
        keys(&mut self.app, &mut self.term, ks).await
    }

    /// Type `text` into the open prompt and press Enter.
    pub async fn type_line(&mut self, text: &str) -> Result<()> {
        self.type_text(text).await?;
        self.keys("<CR>").await
    }

    /// Type `text` into the open prompt, without Enter; returns once the
    /// live previews of the typed text finish, as in Harness.
    pub async fn type_text(&mut self, text: &str) -> Result<()> {
        for c in text.chars() {
            self.app.on_key(Key::from(KeyCode::Char(c)));
        }
        pump(&mut self.app, &mut self.term).await
    }

    /// The first error since the open. A command that fails is fast, so a
    /// bench checks this before it reports a time.
    pub fn error(&self) -> Option<&str> {
        self.app.statuses.iter().find(|s| s.error).map(|s| s.text.as_str())
    }

    /// Rows in the active sheet, once counted.
    pub fn row_count(&self) -> Option<u64> {
        self.app.sheets.active().row_count()
    }

    /// The screen as the guide's HTML.
    pub fn html(&self) -> String {
        super::screen_html::screen_html(self.term.backend().buffer())
    }

    /// The user quit vdrs.
    pub fn has_quit(&self) -> bool {
        self.app.quit
    }

    /// Sheets on the stack.
    pub fn depth(&self) -> usize {
        self.app.sheets.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A batch waits for a job that takes longer than the limit of the tests.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_limit_ends_the_wait_for_a_slow_job() {
        let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
        std::fs::write(f.path(), "a\n1\n").unwrap();
        let mut d = Driver::open(f.path().as_os_str(), 80, 10).await.unwrap();
        let (release, hold) = std::sync::mpsc::channel::<()>();
        d.app.spawn_job("slow", move || {
            let _ = hold.recv();
            Err("slow job ended".into())
        });
        let limit = Some(Duration::from_millis(50));
        let e = pump_until(&mut d.app, &mut d.term, App::settled, limit).await.unwrap_err();
        assert!(e.to_string().contains("slow"), "{e}");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(release);
        });
        pump_unlimited(&mut d.app, &mut d.term).await.unwrap();
        assert!(d.app.statuses.iter().any(|s| s.text.contains("slow job ended")));
    }
}
