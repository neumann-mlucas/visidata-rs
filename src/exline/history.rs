//! Prompt history: `:` and the other prompt kinds (S-66 §4), each kept in
//! a state file, or in memory only.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

/// Lines kept in the history file; older ones are dropped on load.
const HISTORY_MAX: usize = 1000;

/// File-persisted command history. Append-only, best-effort I/O.
pub struct History {
    /// `None`: kept in memory for the session only.
    path: Option<PathBuf>,
    lines: Vec<String>,
    cursor: Option<usize>,
}

impl History {
    /// The `:` history.
    pub fn load() -> Self {
        Self::load_from(crate::state_path("exline_history"))
    }

    /// The history kept in `path`.
    pub fn load_from(path: PathBuf) -> Self {
        let mut lines = fs::File::open(&path)
            .ok()
            .map(|f| BufReader::new(f).lines().map_while(Result::ok).collect::<Vec<_>>())
            .unwrap_or_default();
        if lines.len() > HISTORY_MAX {
            lines.drain(..lines.len() - HISTORY_MAX);
            let _ = fs::write(&path, lines.join("\n") + "\n"); // best-effort, like push
        }
        Self { path: Some(path), lines, cursor: None }
    }

    /// A history no file keeps: it ends with the session.
    pub fn in_memory() -> Self {
        Self { path: None, lines: Vec::new(), cursor: None }
    }

    /// Append a line (dedup against last), persist best-effort.
    pub fn push(&mut self, line: &str) {
        // a Postgres password never reaches the history (S-67 §6.3)
        let line = crate::pg::redact_all(line.trim());
        let line = line.as_str();
        if line.is_empty() {
            return;
        }
        self.cursor = None;
        if self.lines.last().is_some_and(|l| l == line) {
            return;
        }
        self.lines.push(line.to_string());
        // the fake_seed is a secret: it unmasks `:fake-mask` (S-70)
        if sets_secret(line) {
            return;
        }
        let Some(path) = &self.path else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn prev(&mut self) -> Option<&str> {
        if self.lines.is_empty() {
            return None;
        }
        let next = match self.cursor {
            None => self.lines.len() - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.cursor = Some(next);
        Some(&self.lines[next])
    }

    pub fn newer(&mut self) -> Option<&str> {
        let i = self.cursor?;
        if i + 1 >= self.lines.len() {
            self.cursor = None;
            return Some("");
        }
        let next = i + 1;
        self.cursor = Some(next);
        Some(&self.lines[next])
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = None;
    }
}

/// Whether `line` sets an option whose value is a secret: Up recalls it in
/// this session, but no file keeps it.
fn sets_secret(line: &str) -> bool {
    let mut words = line.trim_start_matches(':').split_whitespace();
    words.next() == Some("set") && words.next() == Some("fake_seed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_history_writes_no_file() {
        let mut h = History::in_memory();
        h.push("secret cell");
        assert_eq!(h.prev(), Some("secret cell"));
        assert!(h.path.is_none());
    }

    #[test]
    fn a_postgres_password_never_reaches_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = History::load_from(dir.path().join("h"));
        h.push("open postgres://ann:pw@h/db");
        let text = std::fs::read_to_string(dir.path().join("h")).unwrap();
        assert_eq!(text, "open postgres://ann:***@h/db\n");
    }

    #[test]
    fn a_fake_seed_stays_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = History::load_from(dir.path().join("h"));
        h.push("set fake_seed acme-2026");
        h.push("set fake_locale fr_fr");
        assert_eq!(h.prev(), Some("set fake_locale fr_fr"));
        assert_eq!(h.prev(), Some("set fake_seed acme-2026"));
        let text = std::fs::read_to_string(dir.path().join("h")).unwrap();
        assert_eq!(text, "set fake_locale fr_fr\n");
    }
}
