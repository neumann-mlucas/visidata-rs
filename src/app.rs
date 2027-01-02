//! App loop. tokio::select! over crossterm events + materialize task results. See S-02.

use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use crate::style::{Modifier, Style};
use anyhow::{Context, Result};
#[cfg(not(target_os = "emscripten"))]
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event as CtEvent};
#[cfg(not(target_os = "emscripten"))]
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use polars::prelude::*;
use ratatui::Terminal;
#[cfg(not(target_os = "emscripten"))]
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use unicode_width::UnicodeWidthStr;

use crate::action::{Action, Effect, SidebarPage};
use crate::key::{Key, KeyCode};
use crate::keymap::{Chord, Dispatch, Keymap, Layer};
use crate::lineedit::LineEdit;
use crate::sheet::{
    FilterState, JoinHow, Origin, PlotStyle, SearchState, Sheet, SheetId, Sheets, SortKey,
    SortOrder, View,
};
use crate::theme::Theme;
use crate::widget::{SheetWidget, clamp_view, refresh_widths};

mod actions;
mod batch;
mod cmdlog;
mod column_page;
mod columns;
mod command_preview;
mod complete;
#[cfg(test)]
mod corpus;
pub mod driver;
#[cfg(test)]
mod generated;
#[cfg(test)]
mod golden;
mod hints;
mod hooks;
mod input;
mod jobs;
mod macros;
mod memos;
#[cfg(test)]
mod monkey;
mod optsheet;
mod plot;
mod preview;
mod prompts;
mod remote;
mod render;
mod replay;
#[cfg(any(test, feature = "bench"))]
mod screen_html;
mod status;
#[cfg(not(target_os = "emscripten"))]
mod term;

/// Data rows assumed visible before the first draw measures the real area.
const DEFAULT_VIEWPORT_ROWS: usize = 20;

pub use batch::batch;
#[cfg(all(unix, not(target_os = "emscripten")))]
pub(crate) use remote::plain_param;
pub use replay::Script;
#[cfg(not(target_os = "emscripten"))]
pub use term::run;

/// Work that needs the terminal: the run loop (`term::run`) leaves the screen,
/// does it, and draws again. The web demo has no run loop, so it stays queued.
enum TerminalRequest {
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

enum MaterializeResult {
    Ok {
        sheet_id: SheetId,
        revision: u64,
        df: DataFrame,
    },
    Err {
        sheet_id: SheetId,
        revision: u64,
        err: String,
    },
    /// A background job finished (see `App::spawn_job`).
    Job {
        id: u64,
        sheet_id: SheetId,
        label: &'static str,
        result: Result<JobDone, String>,
    },
    /// Row count of the filtered view, tagged with the `count_key` it was computed for.
    Count {
        sheet_id: SheetId,
        key: String,
        total: Result<u64, String>,
    },
}

/// An in-memory sheet showing `df` (preview panes).
fn preview_sheet(parent: &Sheet, df: DataFrame) -> Sheet {
    let mut s = Sheet::child(
        parent,
        0,
        String::new(),
        df.clone().lazy(),
        Origin::Copy { parent: parent.id },
    );
    s.set_window(df);
    s
}

/// The internal clipboard (S-18 §2.6): one per app, so a copy on one sheet
/// pastes on another. Rows keep every column (hidden too), typed.
#[derive(Debug, Clone)]
pub(crate) struct Register {
    pub kind: RegisterKind,
    pub df: DataFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegisterKind {
    Rows,
    Cells,
}

/// A background job in flight.
struct Job {
    id: u64,
    sheet_id: SheetId,
    label: &'static str,
    started: Instant,
    /// Drops the job's result; a Polars collect can't be interrupted.
    abort: tokio::task::AbortHandle,
    /// `:addcol-shell`: its commands die with the job.
    _kill: Option<crate::shell::KillOnDrop>,
    /// Its database reads stop with the job (S-110 §4).
    _stop: crate::stop::StopOnDrop,
}

/// `Ctrl+O` (S-78 §1): the file `$EDITOR` opens, deleted on drop, and the
/// cell's text it started with.
pub(crate) struct SysEdit {
    file: tempfile::TempPath,
    text: String,
}

/// `:sysedit-selected` (S-101): the rows `$EDITOR` opens, and the state of
/// the sheet they came from.
pub(crate) struct SysEditRows {
    file: crate::sheet::RowsFile,
    sheet: SheetId,
    stamp: crate::sheet::ScanStamp,
}

/// The hits of the last search on one sheet, so `n` and `N` jump without a
/// scan while `key` holds ([`App::search_key`]): the same search over the
/// same rows and columns. A hit's column is `None` when the search keeps the
/// cursor column (`z/`, `r`).
#[derive(Clone)]
pub(crate) struct SearchHits {
    sheet: SheetId,
    key: String,
    hits: std::sync::Arc<Vec<(u64, Option<usize>)>>,
}

/// One status message, as `Ctrl+P` lists it.
struct Status {
    /// How many came before it, also those no longer kept.
    n: u64,
    /// Milliseconds since 1970.
    at_ms: i64,
    sheet: String,
    text: String,
    error: bool,
}

/// How many status messages `Ctrl+P` keeps (VisiData keeps 100 per sheet).
const STATUS_KEEP: usize = 200;

/// The UI-thread half of an edit whose scan ran in a job (S-33).
type EditApply = Box<dyn FnOnce(&mut App) + Send>;

/// What a background job hands back to the UI thread.
enum JobDone {
    /// `:addcol-aggr`: the pivot's lineage with columns `names`, `from` it.
    AddAggrs {
        from: std::sync::Arc<crate::sheet::Lineage>,
        new: Box<crate::sheet::Lineage>,
        names: Vec<String>,
        at: Option<String>,
    },
    /// `vd.query` (S-16): its rows or its error, for the Lua function `f`.
    LuaQuery {
        sql: String,
        f: mlua::Function,
        result: Result<DataFrame, String>,
        run: cmdlog::LuaRun,
    },
    /// Push a derived sheet (pivot, dup, describe, sql, join, …).
    PushSheet(Box<Sheet>),
    /// Push these sheets in order, the last on top (`g<CR>` on a directory
    /// sheet), and show the opens that failed as an error.
    PushSheets(Vec<Sheet>, Vec<String>),
    /// `g>` `g<`: put `sheet` in place of sheet `old`; `row`: its row in the
    /// list both came from.
    ReplaceSheet {
        old: SheetId,
        row: u64,
        sheet: Box<Sheet>,
    },
    /// Move the cursor to view row / column (search).
    Jump {
        row: u64,
        col: usize,
    },
    /// A search's hits: kept for the next `n` / `N`, then the jump.
    SearchHits {
        hits: SearchHits,
        jump: Option<(u64, usize)>,
        none: String,
    },
    /// `:addcol-shell`: each row's output or error, for the job's sheet.
    Shell(Box<actions::cols::ShellRun>),
    /// Hide these columns on the job's sheet (`:uniform`).
    Hide(Vec<String>),
    /// Add row ids to the job's sheet selection (`select`), or remove them.
    /// `read_at`: the sheet's [`Sheet::count_gen`] the ids were read at.
    Select {
        rids: Vec<u64>,
        note: String,
        select: bool,
        read_at: u64,
    },
    /// Fill the register (`y` …): the named one, and whether it's a yank.
    Copy(Box<Register>, (Option<char>, bool)),
    /// `zP` `gzP`: the clipboard's text, read by the paste command.
    SysPaste {
        text: String,
        selected: bool,
    },
    /// Text sent to the system clipboard (`Y` …); OSC 52 bytes still to write.
    SysCopy {
        note: String,
        osc52: Option<String>,
    },
    Toast(String),
    /// `<C-r>` on the list of a directory (S-67 §4) or a file: read again.
    Relisted {
        path: std::path::PathBuf,
        source: Arc<crate::reader::LoadedSource>,
        index: DataFrame,
    },
    /// `:exec-sql` done: the file's fresh index, and the last query's rows.
    ExecSql {
        db: std::path::PathBuf,
        index: DataFrame,
        rows: Option<Box<Sheet>>,
    },
    /// `:save` done: these edits of the sheet are on disk.
    Saved {
        note: String,
        edits: Vec<crate::sheet::PlanStep>,
        path: String,
        rows: usize,
        /// The sheet's rows as read before the save replaced its own file.
        base: Option<DataFrame>,
    },
    /// `z Ctrl+S` (S-46 B8): the table read again after the commit. `stamp`:
    /// the sheet as committed; a later edit keeps the sheet.
    Committed {
        note: String,
        loaded: Box<crate::reader::LoadedSource>,
        stamp: crate::sheet::ScanStamp,
    },
    /// `:save-all` (S-46 B7): each sheet's edits now saved.
    SavedAll {
        note: String,
        edits: Vec<(SheetId, Vec<crate::sheet::PlanStep>)>,
        path: String,
        rows: usize,
    },
    /// `:lookup` steps for the job's sheet, new columns after `at` (S-36 A).
    Lookup {
        steps: Vec<crate::sheet::PlanStep>,
        at: Option<String>,
        note: Option<String>,
    },
    /// Live lookups' fresh tables, per sheet of the chain (S-36 A4).
    LookupRefresh(Vec<(SheetId, Vec<crate::sheet::PlanStep>)>),
    /// `:footer` totals (S-36 C).
    Footer {
        key: String,
        totals: Footer,
    },
    /// Selection stats for the status line (S-30 C).
    SelStats {
        key: StatsKey,
        stats: Vec<(&'static str, String)>,
    },
    /// A new sheet, and something to say about it.
    PushSheetToast(Box<Sheet>, String),
    /// A plot binned again (zoom): its rows, and what they are.
    Rebinned(Box<Sheet>, plot::Bins),
    /// A plot's `s` / `u` (S-23 C4): rows of sheet `sheet` to (un)select.
    SelectIn {
        sheet: SheetId,
        op: crate::action::SelOp,
        rids: Vec<u64>,
    },
    /// A plot's `d` (S-102): rows of sheet `sheet` to delete, then to bin
    /// `plot` again.
    DeleteIn {
        sheet: SheetId,
        rids: Vec<u64>,
        plot: SheetId,
    },
    /// A ranged ex command's rows (S-26 B): run `cmd` with them selected.
    /// `read_at`: the sheet's [`Sheet::count_gen`] the ids were read at.
    Ranged {
        rids: Vec<u64>,
        cmd: String,
        read_at: u64,
    },
    /// `:scale` / `:databar` with its column's range (S-27 B).
    Scale(crate::sheet::ScaleRule),
    /// `:refresh`: sheets to replace by id (S-30 A).
    Refreshed(crate::sheet::Refreshed),
    /// The job's source, read into memory.
    Loaded(DataFrame),
    /// A tail that can't append, reopened.
    TailSource(Box<crate::reader::LoadedSource>),
    /// `zCtrl+R`: the file read again.
    ReloadRows(Box<crate::reader::LoadedSource>),
    /// `gCtrl+R` on the sheets list: the files read again, by sheet, and the
    /// derived sheets to rebuild after them.
    ReloadSelected {
        loaded: Vec<(SheetId, crate::reader::LoadedSource)>,
        derived: Vec<SheetId>,
        errors: Vec<String>,
    },
    /// A column's values over the whole view, for completion (S-66 §4).
    Values {
        key: complete::ValuesKey,
        items: Vec<String>,
    },
    /// The sidebar's column stats, for the key they were computed for.
    SidebarStats {
        key: String,
        stats: Result<column_page::ColumnPage, String>,
    },
    /// A derived sheet's rows for its first edit (S-93 §5), kept if the
    /// sheet still matches `stamp`.
    Copied {
        stamp: crate::sheet::ScanStamp,
        df: DataFrame,
    },
    /// A scan for an edit (S-33): `apply` runs if the sheet still matches `stamp`.
    Edit {
        stamp: crate::sheet::ScanStamp,
        apply: EditApply,
    },
    /// A panel preview (S-86) for the ex-line text it was computed from.
    CommandPreview {
        text: String,
        result: Result<Box<Sheet>, String>,
    },
    /// A prompt preview (S-63 §6) for the prompt text it was computed from:
    /// the note, and where a search preview puts the cursor.
    Preview {
        text: String,
        note: String,
        jump: Option<(u64, usize)>,
        /// A search preview's hits, for `<CR>` and `n` to reuse.
        hits: Option<SearchHits>,
    },
}

/// Which prompt the input line belongs to; decides what `<CR>` does with the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
    /// `/` `?` `g/` `g?`.
    Search {
        all_columns: bool,
        backward: bool,
    },
    /// `z/` `z?`.
    SearchExpr {
        backward: bool,
    },
    /// `r`: the key columns.
    SearchKeys,
    /// `=`.
    Derive,
    /// `z|` `z\`.
    SelectExpr {
        unselect: bool,
    },
    Filter,
    Ex,
    /// `|` `\` `g|` `g\`.
    Select {
        unselect: bool,
        all: bool,
    },
    Rename,
    Diff,
    /// `e`, prefilled with the cell.
    Edit,
    /// `ge`.
    SetCol,
    /// `g=`.
    SetExpr,
    /// `z=`.
    SetCellExpr,
    /// `z@`: the strptime format.
    CustomDate,
    /// `ga`: how many rows.
    AddRows,
    /// `m` again (S-19): which key the recorded macro goes on.
    MacroKey,
    /// `zn` (S-30 B): the cursor cell's note.
    Note,
    /// `za` (S-31).
    AddCol,
    /// `zc` (VisiData go-col-number): 0-based, negative from the end.
    GoCol,
    /// `zr` (VisiData go-row-number): 0-based, negative from the end.
    GoRow,
    /// `gza` `zi` `gzi` (S-68): the number a command takes.
    Number(crate::action::NumberAsk),
    /// `c` (VisiData go-col-regex).
    GoColRegex,
    /// `gM`: the regex that splits the column names.
    MeltRegex,
    /// `zH` / `zL` (S-34): how many places to slide.
    Slide {
        left: bool,
    },
    /// `z_` / `gz_` (S-61): the column's width, or every visible one's.
    Width {
        all: bool,
    },
    /// `zv` (S-68): the cursor row's height.
    Height,
    /// `;` (S-31).
    Capture,
    /// `*` `g*` `gz*` (S-28): `search/replace`.
    Subst {
        mode: crate::action::SubstMode,
    },
    /// `z(` `gz(` (`all`): how many levels.
    ExpandDepth {
        all: bool,
    },
    /// `z)` `gz)` (`all`): how many levels.
    ContractDepth {
        all: bool,
    },
    /// `+` `z+` `g+`: aggregator names.
    Aggregate {
        memo: bool,
        selected: bool,
    },
}

/// A visual range: from the anchor to the cursor (view rows from 0, and
/// columns for a block). It holds only while the sheet's rows keep their
/// positions: a sort, filter or row-count change closes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Visual {
    sheet: SheetId,
    /// [`Visual::rows_key`] when it was taken.
    key: u64,
    row: u64,
    col: usize,
    /// The other corner; the live range takes the cursor instead.
    end: (u64, usize),
    block: bool,
}

impl Visual {
    fn new(s: &Sheet, row: u64, col: usize, end: (u64, usize), block: bool) -> Self {
        let key = Self::rows_key(s);
        Visual { sheet: s.id, key, row, col, end, block }
    }
    /// What puts rows at view positions: sort, filter, row count.
    fn rows_key(s: &Sheet) -> u64 {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
        let k = format!("{}|{:?}", s.count_key(), s.view.sort);
        BuildHasherDefault::<DefaultHasher>::default().hash_one(k)
    }
    /// Still on `s`'s rows as they were.
    fn on(&self, s: &Sheet) -> bool {
        self.sheet == s.id && self.key == Self::rows_key(s)
    }
    fn rows(&self) -> (u64, u64) {
        (self.row.min(self.end.0), self.row.max(self.end.0))
    }
    fn cols(&self) -> Option<(usize, usize)> {
        self.block.then(|| (self.col.min(self.end.1), self.col.max(self.end.1)))
    }
}

/// An operator waiting for its motion: `op`, the counts typed before it and
/// before the motion, and whether `i` (a text object) came.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Pending {
    op: char,
    count: Option<usize>,
    motion_count: Option<usize>,
    object: bool,
}

/// A jumplist place: sheet, view row (from 0), column.
#[derive(Debug, Clone, PartialEq)]
struct Jump {
    sheet: SheetId,
    row: u64,
    column: Option<String>,
}

/// What runs when a copy job lands: the command that asked for the copy, then
/// the actions sent since, in order.
#[derive(Default)]
struct CopyWait {
    /// A ranged command (`:1,5 d`) with its rows, if that asked for the copy.
    ranged: Option<(Vec<u64>, String)>,
    actions: Vec<Action>,
}

/// What a save that waits for `y` writes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SaveWhat {
    /// `:save`
    Sheet,
    /// `:save-all`
    All,
    /// `:save-selected`
    Selected,
    /// `:save-col`, or `:save-col-keys` with `keys`.
    Cols { keys: bool },
    /// `:save-cmdlog`.
    CommandLog,
}

/// A y/N question asked in the status line; any other key keeps things as they are.
#[derive(Debug, Clone, PartialEq)]
enum Confirm {
    /// `q`; `Q` (`free`) keeps nothing for `gU`.
    Pop {
        free: bool,
    },
    Quit,
    /// `g>` (`next`), `g<`: the sheet it replaces has edits, or a guard.
    Sibling {
        next: bool,
    },
    /// `z Ctrl+S` on a database table (S-46 B8).
    Commit,
    /// A save onto files that exist, as VisiData's default `overwrite=c`.
    Overwrite {
        path: String,
        what: SaveWhat,
    },
    /// `zCtrl+R` on a sheet with unsaved edits.
    Reload,
    /// `gCtrl+R` on the sheets list, with unsaved edits.
    ReloadSelected,
    /// `:addcol-shell` on many rows, or from a script.
    Shell {
        command: String,
        delay_ms: u64,
    },
}

/// `Z` / `:vsplit` (S-23 B): the pane not focused shows `other`; the focused
/// one shows the active sheet, so every command acts on it unchanged.
struct Split {
    other: SheetId,
    /// Side by side (`:vsplit`), else top and bottom.
    vertical: bool,
    /// The focused pane is the top (left) one.
    focus_first: bool,
}

/// The view's row count, and each column's aggregator text (S-36 C).
type Footer = Vec<crate::sheet::FooterRow>;

/// What selection stats were computed for: sheet, selection, column, sheet
/// revision. Holding the selection's `Arc` makes the next `make_mut` copy it,
/// so a changed selection is always a different `Arc`.
// ponytail: a toggle copies the whole set once while stats are held; add a
// selection generation counter if that shows on huge selections.
#[derive(Clone, Debug)]
struct StatsKey(SheetId, Arc<crate::sheet::Selection>, String, String);

impl PartialEq for StatsKey {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0 && Arc::ptr_eq(&self.1, &o.1) && self.2 == o.2 && self.3 == o.3
    }
}

/// A value a job computes, and the question it answers. Jobs finish out of
/// order: only the answer to the last question counts.
struct Asked<Q, A> {
    question: Option<Q>,
    answer: Option<(Q, A)>,
}

impl<Q, A> Default for Asked<Q, A> {
    fn default() -> Self {
        Self { question: None, answer: None }
    }
}

impl<Q: PartialEq + Clone, A> Asked<Q, A> {
    /// `true`: `q` is new, and the caller starts its job.
    fn ask(&mut self, q: &Q) -> bool {
        let new = self.answer_to(q).is_none() && self.question.as_ref() != Some(q);
        if new {
            self.question = Some(q.clone());
        }
        new
    }

    /// A job's answer to `q`.
    fn land(&mut self, q: Q, a: A) {
        if self.question.as_ref() == Some(&q) {
            self.answer = Some((q, a));
        }
    }

    fn answer_to(&self, q: &Q) -> Option<&A> {
        self.latest().filter(|(of, _)| of == q).map(|(_, a)| a)
    }

    /// The last answer, perhaps to an older question, with its question.
    fn latest(&self) -> Option<&(Q, A)> {
        self.answer.as_ref()
    }
}

/// The count and the keys typed towards a chord, and the which-key popup
/// (S-63) that shows how the chord can go on.
#[derive(Default)]
struct PendingKeys {
    count: Option<usize>,
    keys: Vec<Key>,
    /// The chords `keys` starts; empty after an operator, which has no popup.
    candidates: Vec<Chord>,
    /// When the first of `keys` came, for `which_key_delay`.
    since: Option<Instant>,
    /// The popup's page, and how many the last draw had (0: not drawn).
    page: usize,
    pages: usize,
}

impl PendingKeys {
    /// `key` leaves the chord open.
    fn push(&mut self, key: Key, candidates: Vec<Chord>) {
        if self.keys.is_empty() {
            self.since = Some(Instant::now());
        }
        self.keys.push(key);
        self.candidates = candidates;
        self.page = 0;
    }

    /// `d` typed as a digit of the count.
    fn push_digit(&mut self, d: usize) {
        self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
    }

    /// `key` ends the chord: its keys and the count; nothing is pending now.
    fn finish(&mut self, key: Key) -> (Vec<Key>, Option<usize>) {
        let Self { mut keys, count, .. } = std::mem::take(self);
        keys.push(key);
        (keys, count)
    }

    /// `<PgDn>` / `<PgUp>` turn the popup's page; `false`: it has no other.
    fn turn_page(&mut self, key: Key) -> bool {
        let step = match key.code {
            KeyCode::PageDown => 1,
            KeyCode::PageUp => self.pages.saturating_sub(1),
            _ => return false,
        };
        let turns = !self.keys.is_empty() && self.pages > 1;
        if turns {
            self.page = (self.page + step) % self.pages;
        }
        turns
    }

    /// A chord is open and `delay` has passed since its first key.
    fn popup_due(&self, delay: Duration) -> bool {
        !self.candidates.is_empty() && self.since.is_none_or(|t| t.elapsed() >= delay)
    }

    fn text(&self, sep: &str) -> String {
        keys_text(&self.keys, sep)
    }
}

fn keys_text(keys: &[Key], sep: &str) -> String {
    keys.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(sep)
}

/// A macro being recorded.
#[derive(Default)]
struct Recording {
    steps: Vec<String>,
    refused: Vec<String>,
    /// `q{x}` (S-26 D4): stops into register `x` instead of asking for a key.
    into: Option<char>,
}

/// What the next key names (vim profile, S-26 D2/D4).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Await {
    Register,
    SetMark,
    GoMark,
    Record,
    Play,
}

/// The input line: the open prompt, and what helps to fill it in.
struct PromptState {
    /// The open prompt and its text.
    input: Option<(Prompt, LineEdit)>,
    /// The open Tab completion menu (S-63 §5).
    completion: Option<complete::Menu>,
    /// The values a prompt completes, for the sheet state they came from.
    values: Option<complete::ColumnValues>,
    /// A key other than Tab changed the text since the prompt opened.
    edited: bool,
    /// What the open prompt's `<CR>` would do (S-63 §6).
    preview: Option<preview::PromptPreview>,
    /// The sheet and cursor (row, column) where the prompt opened; a search
    /// preview moves the cursor, and closing the prompt puts it back.
    origin: Option<(SheetId, u64, usize)>,
    /// `↑` `↓`, one list per kind (S-66 §4).
    histories: prompts::Histories,
    /// `zU`: the last prompt submitted, its text, and the sheet's undo state
    /// before it ran. `zU` reopens it once that state is current again.
    last: Option<(SheetId, u64, Prompt, String)>,
    /// A submitted prompt's action is running: its change keeps `last`.
    submitting: bool,
}

impl PromptState {
    fn new(histories: prompts::Histories) -> Self {
        PromptState {
            input: None,
            completion: None,
            values: None,
            edited: false,
            preview: None,
            origin: None,
            histories,
            last: None,
            submitting: false,
        }
    }
}

/// What the vim grammar keeps between keys (S-26). The jumplist and visual
/// ranges also work outside the vim profile, as ex commands.
#[derive(Default)]
struct VimState {
    /// `V` / `:visual-block` in progress (S-26 C), and the last one (`'<,'>`).
    visual: Option<Visual>,
    last_visual: Option<Visual>,
    /// Places before big jumps (S-26 A7); `jump_at`: where `jump_back` is.
    jumps: Vec<Jump>,
    jump_at: Option<usize>,
    /// `d` `y` `c` waiting for a motion (S-26 D3).
    operator: Option<Pending>,
    /// `"` `m` `'` `q` `@` typed, the key naming the register / mark not yet.
    awaiting: Option<Await>,
    /// `m{a-z}` marks: view positions, like the jumplist (S-26 D4).
    marks: std::collections::BTreeMap<char, Jump>,
    /// `q{a-z}` macros: ex steps, this session only; `last_macro` for `@@`.
    macros: std::collections::BTreeMap<char, Vec<String>>,
    last_macro: Option<char>,
}

/// What yanks and cuts left, for paste.
#[derive(Default)]
struct Registers {
    /// `""`, the one every profile uses.
    unnamed: Option<Register>,
    /// `"0` last yank, `"1`–`"9` last cuts, `"a`–`"z` named (S-26 D2).
    named: std::collections::BTreeMap<char, Register>,
    /// `"x` typed: the next yank / cut / paste uses register `x`.
    prefix: Option<char>,
}

pub struct App {
    /// Lua VM for the session: keymap patches applied in `new`; loader rules
    /// consulted when `:diff` opens a file.
    plugins: Option<crate::plugins::Plugins>,
    sheets: Sheets,
    keymap: Keymap,
    pending: PendingKeys,
    prompt: PromptState,
    vim: VimState,
    registers: Registers,
    /// The chord the last key fired and the sheet it fired on, for the hint
    /// line's sibling forms; the next key clears it.
    hint_chord: Option<(SheetId, Vec<Key>)>,
    last_action: Option<Vec<Action>>,
    /// The keys that fired the next `dispatch_sequence`, and the last
    /// command's keys and name, for the status bar.
    last_keys: String,
    last_cmd: String,
    /// While `m` records (S-19): each step as a `vd.bind` list item, and
    /// what couldn't be recorded.
    recording: Option<Recording>,
    /// Macro steps still to play; each waits for the previous one's jobs.
    macro_queue: std::collections::VecDeque<replay::QueuedStep>,
    /// Where the running step of a VisiData log is, for its error; else empty.
    step_at: String,
    replay: replay::Replay,
    /// The options before a session replay changed them; they come back when
    /// the queue is empty.
    replay_options: Option<crate::options::Options>,
    /// A replayed step failed: `pump_macro` drops the steps after it.
    failed: bool,
    /// `vd.on` (S-29): the newest sheet `open` / `push` fired for, and the
    /// ids of sheets hook commands made (they fire nothing: no loops).
    hooked: Option<SheetId>,
    hook_born: Vec<std::ops::Range<SheetId>>,
    /// Status-line stats of the selection (S-30 C).
    sel_stats: Asked<StatsKey, Vec<(&'static str, String)>>,
    /// `:footer` (S-36 C): totals for a footer key.
    footer: Asked<String, Footer>,
    /// `gm` (S-36 E): changes marked on the macros sheet, not committed yet.
    macro_edits: Vec<macros::MacroEdit>,
    /// `O` (S-37 P0c): options set there, not saved to `options.lua` yet;
    /// `None`: reset to the default with `d` (S-65 §4).
    option_edits: Vec<(String, Option<String>)>,
    /// `Alt+M` (S-101): cells stored by name, until exit.
    memos: crate::memos::Memos,
    /// `D` (S-103): the commands that ran.
    log: cmdlog::CommandLog,
    /// Errors shown so far: a command that adds one is not logged.
    errors: u64,
    /// `Z` (S-23 B): the second pane, if split.
    split: Option<Split>,
    /// Cell notes by source file, read when first shown (S-30 B).
    notes: std::collections::HashMap<std::path::PathBuf, crate::notes::Notes>,
    /// The active sheet `follow_link` last looked at (S-30 A).
    link_seen: Option<SheetId>,
    /// A macro step is dispatching: its actions are neither recorded nor `.`.
    replaying: bool,
    toast: Option<String>,
    /// `Ctrl+P` `Ctrl+E` (S-68): the last [`STATUS_KEEP`] status messages.
    statuses: std::collections::VecDeque<Status>,
    /// The toast `statuses` last took in, so a toast counts once.
    toast_seen: Option<String>,
    /// What waits for the run loop to hand the terminal over, oldest first.
    terminal_requests: std::collections::VecDeque<TerminalRequest>,
    /// The last search's hits (see [`SearchHits`]).
    search_hits: Option<SearchHits>,
    /// The search preview job whose hits `<CR>` waits for: it scans the text
    /// `<CR>` submitted, so a second scan would repeat it.
    search_from_preview: Option<u64>,
    /// `$BROWSER` at start, for open-url; never in tests.
    browser: Option<String>,
    /// The open sidebar page (S-23 A); `sidebar_page` is the one `b` reopens.
    sidebar: Option<SidebarPage>,
    sidebar_page: SidebarPage,
    /// The column page, and what it was computed for.
    sidebar_stats: Option<(String, Result<column_page::ColumnPage, String>)>,
    /// While typing `:pivot …`: hints, then a pivot of the first rows.
    command_preview: Option<command_preview::CommandPreview>,
    theme: Theme,
    /// What the terminal shows (S-26 A4); tests: true color.
    color: crate::theme::ColorDepth,
    /// Data rows visible in the sheet area at the last draw; one PageDown step.
    viewport_rows: usize,
    /// Columns of the table area: a plot bins x to twice this (braille).
    viewport_cols: u16,
    /// Where the active sheet was last drawn (mouse clicks).
    sheet_area: ratatui::layout::Rect,
    /// Asked in the status line: unsaved edits would be lost (S-26 A1).
    confirm: Option<(Confirm, String)>,
    /// Where `Y` … send text; from `vd.option("clipboard_copy_cmd")` or the platform.
    clipboard: crate::clipboard::Clipboard,
    /// What `zP` `gzP` run to read the clipboard; `None`: use `pasted`.
    paste_cmd: Option<Vec<String>>,
    /// The terminal's last paste (bracketed paste) into the table.
    pasted: Option<String>,
    /// Background jobs in flight; labels shown in the status bar, `<C-c>` aborts.
    busy: Vec<Job>,
    /// What waits for a derived sheet's copy job (S-93 §5).
    copy_wait: Option<CopyWait>,
    /// Id of the last spawned job.
    next_job: u64,
    /// When the current stretch of background work started.
    working_since: Option<Instant>,
    /// Spinner frame on screen, so ticks redraw only when it changes.
    drawn_spin: Option<usize>,
    quit: bool,
    materialize_tx: mpsc::Sender<MaterializeResult>,
    materialize_rx: mpsc::Receiver<MaterializeResult>,
    /// The agent socket's requests (S-95); closed without `--listen`.
    calls: crate::remote::Calls,
    published: remote::Published,
    /// The commands that clients of the socket run (S-95).
    execs: remote::Execs,
    /// Sheets with a window load whose result hasn't landed yet (B22).
    window_loads: HashMap<SheetId, WindowLoad>,
}

/// A sheet's window load, from its start until its result lands: a moment
/// longer than its task runs.
struct WindowLoad {
    task: JoinHandle<()>,
    /// The sheet asked for another window since; it loads when this one lands.
    again: bool,
}

impl App {
    /// The command line's files (`vdrs a.csv b.csv`), each a sheet: the first
    /// on top, `q` goes to the next, as VisiData's stack.
    pub fn with_files(
        first: crate::reader::LoadedSource,
        mut rest: Vec<crate::reader::LoadedSource>,
        plugins: Option<crate::plugins::Plugins>,
        plugin_warning: Option<String>,
    ) -> Self {
        let bottom = match rest.pop() {
            Some(last) => {
                rest.insert(0, first);
                last
            }
            None => first,
        };
        let mut app = Self::new(Sheet::opened(0, bottom), plugins, plugin_warning);
        for loaded in rest.into_iter().rev() {
            // loads when `q` uncovers it
            app.sheets.active_mut().state.stale = true;
            let id = app.sheets.alloc_id();
            app.sheets.push(Sheet::opened(id, loaded));
            app.log.opened(app.sheets.active());
        }
        app
    }

    /// The load options later opens read with (S-65 §3.1).
    fn read_opts(&self) -> crate::reader::ReadOpts {
        self.plugins.as_ref().map(|p| p.options().read_opts()).unwrap_or_default()
    }

    /// The options later saves write with (S-100).
    fn save_opts(&self) -> crate::sheet::SaveOpts {
        self.plugins.as_ref().map(|p| p.options().save_opts()).unwrap_or_default()
    }

    /// `+row` / `+col:row` per file, in command-line order (S-65): file `i`
    /// is the `i`th sheet from the top. Each applies once its rows land.
    pub fn start_at(&mut self, positions: Vec<Option<String>>) {
        let ids: Vec<SheetId> = self.sheets.iter().rev().map(|s| s.id).collect();
        for (id, at) in ids.into_iter().zip(positions) {
            if let Some(s) = self.sheets.find_by_id_mut(id) {
                s.state.start_at = at;
            }
        }
    }

    pub fn new(
        sheet: Sheet,
        plugins: Option<crate::plugins::Plugins>,
        plugin_warning: Option<String>,
    ) -> Self {
        // Polars moves a deep plan to a new stack when 128 KiB are left. One
        // step of a debug build takes more than that (about 150 KiB).
        recursive::set_minimum_stack_size(512 << 10);
        let (tx, rx) = mpsc::channel(8);
        let (keymap, theme) = keymap_and_theme(plugins.as_ref());
        let clipboard = clipboard_for(plugins.as_ref());
        let paste_cmd = paste_cmd_for(plugins.as_ref());
        let mut log = cmdlog::CommandLog::default();
        log.opened(&sheet);
        Self {
            plugins,
            sheets: Sheets::new(sheet),
            keymap,
            pending: PendingKeys::default(),
            prompt: PromptState::new(prompts::Histories::load()),
            vim: VimState::default(),
            registers: Registers::default(),
            hint_chord: None,
            last_action: None,
            last_keys: String::new(),
            last_cmd: String::new(),
            recording: None,
            macro_queue: Default::default(),
            step_at: String::new(),
            replay: Default::default(),
            replay_options: None,
            failed: false,
            hooked: None,
            hook_born: Vec::new(),
            sel_stats: Asked::default(),
            footer: Asked::default(),
            macro_edits: Vec::new(),
            option_edits: Vec::new(),
            memos: Default::default(),
            log,
            errors: 0,
            link_seen: None,
            notes: Default::default(),
            split: None,
            replaying: false,
            toast: plugin_warning,
            browser: (!cfg!(test))
                .then(|| std::env::var("BROWSER").ok().filter(|b| !b.is_empty()))
                .flatten(),
            sidebar: None, // L1: starts closed, as VisiData
            sidebar_page: SidebarPage::Column,
            sidebar_stats: None,
            command_preview: None,
            theme,
            viewport_rows: DEFAULT_VIEWPORT_ROWS,
            viewport_cols: 100,
            sheet_area: ratatui::layout::Rect::default(),
            confirm: None,
            clipboard,
            paste_cmd,
            pasted: None,
            busy: Vec::new(),
            copy_wait: None,
            statuses: Default::default(),
            toast_seen: None,
            terminal_requests: Default::default(),
            search_hits: None,
            search_from_preview: None,
            next_job: 0,
            working_since: None,
            drawn_spin: None,
            quit: false,
            color: crate::theme::ColorDepth::True,
            materialize_tx: tx,
            materialize_rx: rx,
            calls: mpsc::channel(1).1,
            published: Default::default(),
            execs: Default::default(),
            window_loads: HashMap::new(),
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    async fn run<B: ratatui::backend::Backend>(mut self, term: &mut Terminal<B>) -> Result<()>
    where
        B::Error: Send + Sync + 'static,
    {
        self.spawn_materialize();
        let mut events = term::Events::new();
        let mut stop = term::stop_signals();
        let mut tick = tokio::time::interval(Duration::from_millis(16));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut tail_tick = tokio::time::interval(Duration::from_secs(2));
        tail_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // first tick fires immediately — burn it so refresh doesn't race the initial materialize
        tail_tick.tick().await;
        self.draw(term)?;

        // Biased: everything queued is handled before the draw arm runs, so a
        // held key costs one draw per burst, not one per repeat.
        let mut dirty = false;
        loop {
            tokio::select! {
                biased;
                maybe_ev = events.next() => match maybe_ev {
                    Some(Ok(CtEvent::Key(ke))) => {
                        if let Some(key) = Key::from_event(ke) {
                            self.on_key(key);
                            dirty = true;
                        }
                    }
                    Some(Ok(CtEvent::Resize(_, _))) => dirty = true,
                    Some(Ok(CtEvent::Mouse(m))) => {
                        if let Some(m) = crate::key::Mouse::from_event(m) {
                            self.on_mouse(m);
                            dirty = true;
                        }
                    }
                    Some(Ok(CtEvent::Paste(text))) => {
                        self.on_paste(text);
                        dirty = true;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e).context("event stream"),
                    None => break,
                },
                // SIGTERM, SIGHUP, SIGINT (B15): quit as `gq` does, autosave included,
                // with no question: a signal can't answer one
                Some(()) = stop.recv() => self.quit = true,
                Some(res) = self.materialize_rx.recv() => {
                    self.on_materialize(res);
                    dirty = true;
                }
                _ = tail_tick.tick() => {
                    self.reload_plugins_if_changed();
                    self.on_tail_tick();
                    self.fire_event("tick", &[]);
                    dirty = true;
                }
                _ = std::future::ready(()), if dirty && !self.quit => {
                    self.draw(term)?;
                    dirty = false;
                }
                // after the draw, so an answer is not older than the screen
                Some(call) = self.calls.recv() => dirty |= self.on_rpc(call),
                _ = tick.tick() => {
                    dirty = self.spin() != self.drawn_spin || self.which_key_due_now();
                    self.publish_state();
                }
            }
            dirty |= self.advance();
            dirty |= self.run_terminal_requests(term);
            if self.quit {
                break;
            }
        }
        self.fire_event("quit", &[]);
        if self.plugins.as_ref().is_none_or(|p| p.options().is_on("session_autosave")) {
            // best effort: a failed save mustn't keep vdrs from exiting
            let path = crate::session::default_path();
            let _ = crate::session::autosave(self.sheets.iter(), &path);
        }
        Ok(())
    }

    /// What follows every input and every background result, in the terminal
    /// and in [`driver`]: hooks, the start position, the totals, the linked
    /// sheet, the other pane, then the next macro steps and remote commands.
    /// `true`: draw again.
    fn advance(&mut self) -> bool {
        let mut dirty = self.fire_push_hooks();
        dirty |= self.apply_start_at();
        self.ask_sel_stats();
        self.ask_footer();
        self.follow_link();
        self.feed_other_pane();
        // a prompt or a question holds the steps; a last step that failed
        // leaves none, and its error must not stop the next macro
        if (self.failed || self.has_steps()) && !self.asks() && self.idle() {
            self.pump_macro();
            dirty = true;
        }
        dirty | self.pump_execs()
    }

    /// No background work outstanding for the active sheet (tests wait on
    /// this, and batch mode); a macro waiting on a prompt counts as settled.
    fn settled(&self) -> bool {
        let waiting = self.asks();
        let other = self.split.as_ref().map(|sp| sp.other);
        let other_loaded =
            other.and_then(|id| self.sheets.find_by_id(id)).is_none_or(Sheet::is_loaded);
        other_loaded
            && self.idle()
            && !self.sheets.active().is_counting()
            && ((self.macro_queue.is_empty() && self.replay_options.is_none()) || waiting)
    }

    /// A prompt or a question waits for the user.
    fn asks(&self) -> bool {
        self.prompt.input.is_some() || self.confirm.is_some()
    }

    /// What a key does now on sheet `s`, by name: `ctx.mode` in Lua, `mode` on the socket.
    fn mode(&self, s: &Sheet) -> &'static str {
        match () {
            _ if self.prompt.input.is_some() => "input",
            _ if self.confirm.is_some() => "confirm",
            _ if self.live_visual().is_some() => "visual",
            _ if s.state.plot.is_some() => "plot",
            _ => "normal",
        }
    }

    /// Option `mouse`.
    fn mouse(&self) -> bool {
        self.plugins.as_ref().is_some_and(|p| p.options().is_on("mouse"))
    }

    /// The active sheet's window is current, no job runs and no `G` waits
    /// for the row count: the next macro step may go. Without the last
    /// check, a step after `G` acts on the first window's last row.
    fn idle(&self) -> bool {
        let s = self.sheets.active();
        s.is_loaded() && self.busy.is_empty() && !s.view.jump_bottom
    }

    /// [`App::pump_macro`] has something to do once the app is idle.
    fn has_steps(&self) -> bool {
        (!self.macro_queue.is_empty() && self.replay_pause().is_none())
            || self.replay_options.is_some()
            || (self.macro_queue.is_empty() && !self.step_at.is_empty())
            || self.blank_is_done()
    }

    /// Play queued macro steps while nothing is in flight; a step that opens
    /// a prompt or a question pauses playback until it's answered.
    fn pump_macro(&mut self) {
        while self.idle() && !self.asks() {
            self.close_blank();
            if std::mem::take(&mut self.failed) {
                if self.skip_failed_step() {
                    continue;
                }
                // the step that failed, if it still waits, isn't one of them
                let n = self.macro_queue.iter().filter(|s| !s.started()).count();
                self.macro_queue.clear();
                self.end_session_options();
                let mut why = self.toast.take().unwrap_or_default();
                let of_log = !self.step_at.is_empty();
                if of_log {
                    why = format!("{}: {why}", std::mem::take(&mut self.step_at));
                }
                why = format!("{why}; stopped, {n} steps not run");
                // what batch mode prints
                if of_log && let Some(s) = self.statuses.iter_mut().rfind(|s| s.error) {
                    s.text.clone_from(&why);
                }
                self.toast_seen = Some(why.clone());
                self.toast = Some(why);
                return;
            }
            if self.replay_pause().is_some() {
                return;
            }
            let Some(step) = self.macro_queue.pop_front() else {
                self.end_session_options();
                self.step_at.clear();
                return;
            };
            let lo = self.sheets.next_id();
            self.replaying = true;
            let hook = match step {
                replay::QueuedStep::Run { action, hook } => {
                    self.step_at.clear();
                    self.dispatch_logged(action);
                    hook
                }
                replay::QueuedStep::VisiData(v) => {
                    self.step_at = v.at();
                    self.run_visidata(v);
                    self.replay.ran = Some(std::time::Instant::now());
                    false
                }
            };
            self.replaying = false;
            if hook && self.sheets.next_id() > lo {
                self.hook_born.push(lo..self.sheets.next_id());
            }
        }
    }

    /// An error toast; during a replay it stops the steps after this one.
    pub(super) fn fail(&mut self, msg: String) {
        self.failed |= self.replaying || !self.macro_queue.is_empty() || !self.step_at.is_empty();
        self.errors += 1;
        self.note_status(&msg, true);
        self.toast = Some(msg);
    }

    /// `Ok` as a toast, `Err` through [`App::fail`].
    pub(super) fn report(&mut self, result: Result<String, String>) {
        match result {
            Ok(note) => self.toast = Some(note),
            Err(e) => self.fail(e),
        }
    }

    /// Keep the toast, once.
    fn note_toast(&mut self) {
        if self.toast.is_some() && self.toast != self.toast_seen {
            let t = self.toast.clone().unwrap_or_default();
            self.note_status(&t, false);
        }
    }

    /// Keep `text` for `Ctrl+P` (and `Ctrl+E` when `error`).
    pub(super) fn note_status(&mut self, text: &str, error: bool) {
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let sheet = self.sheets.active().name.clone();
        self.execs.heard(text, error);
        let n = self.statuses.back().map_or(0, |s| s.n + 1);
        self.statuses.push_back(Status { n, at_ms, sheet, text: text.to_string(), error });
        if self.statuses.len() > STATUS_KEEP {
            self.statuses.pop_front();
        }
        self.toast_seen = Some(text.to_string());
    }

    /// `:refresh` the active sheet, and the changed ones `above` it, in the background.
    fn refresh(&mut self, above: crate::sheet::Above) {
        let id = self.sheets.active().id;
        let stack: Vec<Sheet> = self.sheets.iter().cloned().collect();
        self.spawn_job("refresh", move || {
            crate::sheet::refresh(id, &stack, above).map(JobDone::Refreshed)
        });
    }

    /// A linked sheet that just became active catches up with its parent.
    fn follow_link(&mut self) {
        let s = self.sheets.active();
        if self.link_seen == Some(s.id) {
            return;
        }
        self.link_seen = Some(s.id);
        let path = s.source.path.as_ref().map(|p| p.display().to_string());
        self.fire_event("enter", &[("path", path.unwrap_or_default())]);
        self.follow_lookups();
        let s = self.sheets.active();
        if !s.state.linked {
            return;
        }
        let stack: Vec<Sheet> = self.sheets.iter().cloned().collect();
        if s.parent_changed(&stack) {
            self.refresh(crate::sheet::Above::Linked);
        }
    }

    /// Column under the cursor. While a new window is on its way the loaded one
    /// is out of date (a key hit right after `-`), so ask the plan instead.
    fn current_column_name(&self) -> Option<String> {
        Self::cursor_column(self.sheets.active())
    }

    /// The name of the column that the cursor of `s` is on.
    fn cursor_column(s: &Sheet) -> Option<String> {
        let at = |n: usize| s.view.col_cursor.min(n.saturating_sub(1));
        match s.window() {
            // the run loop asks on every tick: copy one name, not all
            Some(df) if s.is_loaded() => {
                df.columns().get(at(df.width())).map(|c| c.name().to_string())
            }
            _ => {
                let mut names = crate::sheet::column_names(&mut s.view_plan()).unwrap_or_default();
                let at = at(names.len());
                (at < names.len()).then(|| names.swap_remove(at))
            }
        }
    }

    /// The active sheet's columns: the window's once loaded, else the plan's.
    fn column_names(&self) -> Vec<String> {
        let s = self.sheets.active();
        match s.window() {
            Some(df) if s.is_loaded() => {
                df.get_column_names().iter().map(|n| n.to_string()).collect()
            }
            _ => self.visible_cols(),
        }
    }
}

/// Default keymap plus Lua patches, and the theme `init.lua` picked.
fn keymap_and_theme(plugins: Option<&crate::plugins::Plugins>) -> (Keymap, Theme) {
    let mut keymap = Keymap::defaults();
    let mut theme = Theme::dark();
    if let Some(p) = plugins {
        p.apply_keymap(&mut keymap);
        theme = p.theme().0;
    }
    (keymap, theme)
}

/// Unit tests always get an in-memory sink: no test touches the real clipboard.
fn clipboard_for(plugins: Option<&crate::plugins::Plugins>) -> crate::clipboard::Clipboard {
    if cfg!(test) {
        #[cfg(test)]
        return crate::clipboard::Clipboard::Memory(Default::default());
    }
    let option = plugins.map(|p| p.options().value("clipboard_copy_cmd")).filter(|c| !c.is_empty());
    crate::clipboard::Clipboard::pick(option.as_deref(), |k| std::env::var(k).ok())
}

/// Unit tests never read the real clipboard: they paste with the terminal.
fn paste_cmd_for(plugins: Option<&crate::plugins::Plugins>) -> Option<Vec<String>> {
    if cfg!(test) {
        return None;
    }
    let option =
        plugins.map(|p| p.options().value("clipboard_paste_cmd")).filter(|c| !c.is_empty());
    crate::clipboard::paste_cmd(option.as_deref(), |k| std::env::var(k).ok())
}

const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
const SPIN_AFTER_MS: u128 = 150;

use crate::sheet::grouped;

/// Keep the tail of `s` within `max` display cells, marking the cut with `…`.
fn truncate_head(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    // One cell goes to the ellipsis.
    let tail: Vec<char> =
        crate::widget::take_width(s.chars().rev(), max.saturating_sub(1)).collect();
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod scenario;

/// Recorded ex steps as the actions they run (S-19).
fn macro_actions(steps: &[String]) -> Vec<Action> {
    steps
        .iter()
        .map(|s| match s.strip_prefix(':') {
            Some(cmd) => Action::ExCommand(cmd.to_string()),
            None => Action::from_name(s).unwrap_or(Action::Redraw),
        })
        .collect()
}
