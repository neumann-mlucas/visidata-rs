//! `:` history, kept in a state file.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

/// Lines kept in the history file; older ones are dropped on load.
const HISTORY_MAX: usize = 1000;

/// File-persisted command history. Append-only, best-effort I/O.
pub struct History {
    path: PathBuf,
    lines: Vec<String>,
    cursor: Option<usize>,
}

impl History {
    pub fn load() -> Self {
        let path = crate::state_path("exline_history");
        let mut lines = fs::File::open(&path)
            .ok()
            .map(|f| BufReader::new(f).lines().map_while(Result::ok).collect::<Vec<_>>())
            .unwrap_or_default();
        if lines.len() > HISTORY_MAX {
            lines.drain(..lines.len() - HISTORY_MAX);
            let _ = fs::write(&path, lines.join("\n") + "\n"); // best-effort, like push
        }
        Self { path, lines, cursor: None }
    }

    /// Append a line (dedup against last), persist best-effort.
    pub fn push(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        self.cursor = None;
        if self.lines.last().is_some_and(|l| l == line) {
            return;
        }
        self.lines.push(line.to_string());
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) {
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
