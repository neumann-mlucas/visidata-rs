//! visidata-rs library crate. Modules re-exported so `tests/*.rs` integration tests
//! (e.g. `tests/vd_replay.rs` — the S-14 golden corpus harness) can drive internals
//! directly. The `vdrs` binary consumes this crate.
//!
//! Data flow, one key press:
//!
//! 1. `app/input.rs`: [`keymap::Keymap::resolve`] maps keys to [`action::Action`]s
//!    (an ex line goes through [`exline::parse`] instead).
//! 2. `App::dispatch` (`app/actions.rs`) applies each one to the active [`sheet::Sheet`]:
//!    view state ([`sheet::View`]: cursor, sort, filter, hidden columns) or a
//!    [`sheet::PlanStep`] baked into its plan (`sheet/step.rs`, kept in `state.steps`).
//! 3. [`sheet::Sheet::window_plan`] is the view as a Polars query, sliced to the window.
//! 4. `app/jobs.rs` collects it off the UI thread (background materialize).
//! 5. `app/render.rs` draws the window that landed.
//!
//! [`sheet::Origin`] says what made a sheet; a derived one keeps its parent snapshot and
//! [`sheet::Derivation`] in `state.lineage` (`sheet/mod.rs`; built in `sheet/derive.rs`).
//! Undo is a tree of (plan, view, steps, lineage) states in `sheet/undo.rs`. [`export`]
//! walks lineage then steps to write the script; [`session`] replays sheets as ex commands.

// The web demo (S-104) leaves the terminal code out; what only that code calls
// is then dead there. The native build still checks it.
#![cfg_attr(target_os = "emscripten", allow(dead_code, unused_imports))]
pub mod action;
pub mod app;
pub mod cli;
pub mod clipboard;
pub mod commit;
pub mod duckdb;
pub mod exline;
pub mod export;
pub mod fake;
#[cfg(test)]
mod guide;
pub mod key;
pub mod keymap;
pub mod lineedit;
pub mod memos;
pub mod notes;
pub mod numfmt;
pub mod options;
pub mod pg;
pub mod plugins;
pub mod reader;
pub mod session;
pub mod sheet;
pub mod shell;
pub mod source;
pub mod sqlexpr;
pub mod style;
pub mod theme;
pub mod vdlog;
pub mod widget;

/// `$XDG_STATE_HOME/vdrs/<name>` (else `~/.local/state`, else the temp dir).
/// Under `cfg!(test)` and the `bench` feature a per-process temp dir, so tests
/// and benches never touch user state.
pub fn state_path(name: &str) -> std::path::PathBuf {
    if cfg!(any(test, feature = "bench")) {
        return std::env::temp_dir().join(format!("vdrs-test-{}", std::process::id())).join(name);
    }
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join(".local").join("state"))
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("vdrs")
        .join(name)
}

/// Write `bytes` to `path` through a temp file and a rename, so a failed
/// write leaves the old file whole. A symlink stays: the file it names is
/// replaced, and it keeps its mode.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let old = std::fs::canonicalize(path).ok();
    let target = old.as_deref().unwrap_or(path);
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    if old.is_some() {
        tmp.as_file().set_permissions(std::fs::metadata(target)?.permissions())?;
    }
    tmp.persist(target).map_err(|e| e.error)?;
    Ok(())
}
