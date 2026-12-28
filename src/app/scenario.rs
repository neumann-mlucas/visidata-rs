//! End-to-end: real keymap + dispatch + background Polars tasks + render.
use super::*;
use std::io::Write;
use unicode_width::UnicodeWidthStr;

mod api_level;
mod cmdlog;
mod columns;
mod display;
mod edit;
mod files;
mod format;
mod geojson;
mod hints;
mod jobs;
mod leader;
mod lua;
mod memos;
mod plots;
mod preview;
mod remote;
mod replay;
mod reshape;
mod select;
mod sheets;
mod special;
mod tail;
mod view;
mod vim;
mod widths;

pub struct Harness {
    pub app: App,
    pub term: Terminal<ratatui::backend::TestBackend>,
    _tmp: Option<tempfile::NamedTempFile>,
    /// The folder of the case's files (`{dir}` in a script), kept while the
    /// harness lives.
    pub dir: Option<tempfile::TempDir>,
}

impl Harness {
    /// `rows`-row CSV: id,name,grp,amt with id = 1..=rows.
    pub async fn new(rows: usize) -> Self {
        let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
        writeln!(tmp, "id,name,grp,amt").unwrap();
        for i in 1..=rows {
            writeln!(tmp, "{i},name_{i},{},{}", i % 7, i as f64 * 1.5).unwrap();
        }
        tmp.flush().unwrap();
        let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
        Self::with_source(loaded, tmp).await
    }

    pub async fn with_source(
        loaded: crate::reader::LoadedSource,
        tmp: tempfile::NamedTempFile,
    ) -> Self {
        let mut app = App::new(Sheet::from_source(0, loaded), None, None);
        app.spawn_materialize();
        let mut h = Self::from_app(app).await;
        h._tmp = Some(tmp);
        h
    }

    pub async fn from_app(app: App) -> Self {
        let term = Terminal::new(ratatui::backend::TestBackend::new(100, 12)).unwrap();
        let mut h = Self { app, term, _tmp: None, dir: None };
        h.pump().await;
        h
    }

    /// `lua` as the config, with its keys and theme, in place of the one before.
    pub fn load_lua(&mut self, lua: &str) {
        self.app.plugins = Some(crate::plugins::Plugins::load_from_source(lua).unwrap());
        (self.app.keymap, self.app.theme) = keymap_and_theme(self.app.plugins.as_ref());
    }

    /// Apply background results until the app is idle, then draw.
    pub async fn pump(&mut self) {
        driver::pump(&mut self.app, &mut self.term).await.unwrap();
    }

    /// The cell `Ctrl+O` asks `$EDITOR` for; the test plays the editor.
    pub fn cell_edit(&mut self) -> Option<SysEdit> {
        match self.app.terminal_requests.pop_front()? {
            TerminalRequest::EditCell(edit) => Some(edit),
            _ => None,
        }
    }

    /// [`Harness::cell_edit`] for the rows of `:sysedit-selected`.
    pub fn rows_edit(&mut self) -> Option<SysEditRows> {
        match self.app.terminal_requests.pop_front()? {
            TerminalRequest::EditRows(edit) => Some(edit),
            _ => None,
        }
    }

    /// The terminal pastes `text` (bracketed paste).
    pub async fn paste(&mut self, text: &str) {
        self.app.on_paste(text.into());
        self.pump().await;
    }

    /// Space-separated key tokens, e.g. "g g", "<C-d>", or literal text via `type_`.
    pub async fn keys(&mut self, ks: &str) {
        driver::keys(&mut self.app, &mut self.term, ks).await.unwrap();
    }

    /// `keys` open a prompt; type `text` into it, then Enter.
    pub async fn prompt(&mut self, keys: &str, text: &str) {
        self.keys(keys).await;
        self.type_(text).await;
    }

    /// `:` then `line` then Enter.
    pub async fn ex(&mut self, line: &str) {
        self.prompt(":", line).await;
    }

    pub async fn type_(&mut self, text: &str) {
        self.type_no_enter(text).await;
        self.keys("<CR>").await;
    }

    /// Type into the open prompt without submitting; waits for jobs.
    pub async fn type_no_enter(&mut self, text: &str) {
        for c in text.chars() {
            self.app.on_key(Key::from(KeyCode::Char(c)));
        }
        self.pump().await;
        self.app.draw(&mut self.term).unwrap();
    }

    /// Name of the column under the cursor.
    pub fn current_column(&self) -> String {
        self.app.current_column_name().unwrap_or_default()
    }

    pub fn screen(&self) -> String {
        let buf = self.term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                // Like a terminal: a wide symbol covers the next cell too.
                let mut line = String::new();
                let mut x = 0;
                while x < buf.area.width {
                    let sym = buf[(x, y)].symbol();
                    line.push_str(sym);
                    x += sym.width().max(1) as u16;
                }
                line.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Harness over a CSV holding exactly `bytes`.
async fn csv(bytes: &[u8]) -> Harness {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    tmp.write_all(bytes).unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    Harness::with_source(loaded, tmp).await
}

/// `df` with each list or struct cell as the JSON text `:save` writes: CSV
/// holds neither.
pub fn flat_text(mut df: DataFrame) -> DataFrame {
    let nested: Vec<Column> = (df.columns().iter())
        .filter(|c| c.dtype().is_nested())
        .map(|c| {
            let s = c.as_materialized_series();
            let text: Vec<Option<String>> =
                s.iter().map(|v| (!v.is_null()).then(|| crate::sheet::py_json(&v))).collect();
            Column::new(c.name().clone(), text)
        })
        .collect();
    for c in nested {
        df.with_column(c).unwrap();
    }
    df
}

/// Every row of `sheet`'s view as delimited text.
pub fn csv_text(sheet: &Sheet, sep: u8) -> String {
    let mut df = flat_text(sheet.view_plan().collect().unwrap());
    let mut out = Vec::new();
    CsvWriter::new(&mut out).with_separator(sep).finish(&mut df).unwrap();
    String::from_utf8(out).unwrap()
}

fn title(h: &Harness) -> String {
    // Thousands separators aside, tests read plain numbers.
    h.screen().lines().next().unwrap_or_default().replace(',', "")
}

/// First data row (below the header), first cell.
fn first_cell(h: &Harness) -> String {
    let screen = h.screen();
    let line = screen.lines().nth(2).unwrap_or_default();
    // the key columns' `║` divider ends a cell too
    line.split(|c: char| c.is_whitespace() || c == '║')
        .find(|w| !w.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// The status line's left side: without the last command on the right.
fn status(h: &Harness) -> String {
    let screen = h.screen();
    let line = screen.lines().last().unwrap_or_default().trim_end();
    let line = match h.app.last_cmd.is_empty() {
        true => line,
        false => line.strip_suffix(h.app.last_cmd.as_str()).unwrap_or(line),
    };
    line.trim_end().to_string()
}

async fn tail_sheet(h: &mut Harness, path: &std::path::Path) {
    h.ex(&format!("tail {}", path.display())).await;
}

fn view_csv(h: &Harness) -> String {
    csv_text(h.app.sheets.active(), b',')
}

/// Harness with `lua` loaded before the first sheet's `open` event.
async fn with_lua(rows: usize, lua: &str) -> Harness {
    let mut h = Harness::new(rows).await;
    h.load_lua(lua);
    h.app.hooked = None;
    h.pump().await;
    h
}

/// `S`, then `<CR>` on the first sheet whose name starts with `name`.
async fn raise(h: &mut Harness, name: &str) {
    let row = h.app.sheets.iter().position(|s| s.name.starts_with(name)).unwrap();
    h.keys("S").await;
    h.keys(&format!("{}<CR>", "j ".repeat(row))).await;
    let active = &h.app.sheets.active().name;
    assert!(active.starts_with(name), "{active}");
}

/// Foreground of the first screen cell of `text` on the line that holds it.
fn fg_of(h: &Harness, text: &str) -> ratatui::style::Color {
    cell_at(h, text).fg
}

/// The first screen cell of word `text`, on the first data line that holds it.
fn cell_at(h: &Harness, text: &str) -> ratatui::buffer::Cell {
    let screen = h.screen();
    let (y, line) = screen
        .lines()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.split_whitespace().any(|w| w == text))
        .unwrap_or_else(|| panic!("{text} not on screen:\n{screen}"));
    let x = line
        .match_indices(text)
        .map(|(i, _)| i)
        .find(|&i| {
            (i == 0 || line[..i].ends_with(' '))
                && line[i + text.len()..].chars().next().is_none_or(|c| c == ' ')
        })
        .unwrap_or_default();
    h.term.backend().buffer()[(x as u16, y as u16)].clone()
}
