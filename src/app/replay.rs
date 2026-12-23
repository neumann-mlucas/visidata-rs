//! Replay of a VisiData command log (S-103 §5): `:source` of the file, or `x`
//! and `gx` on it as a sheet. Each command is a step of the macro queue.

use super::*;
use crate::reader::SourceKind;
use crate::vdlog::{self, ROW_KEY};

/// A step of a macro, a script or a replay that has not run.
pub(super) enum QueuedStep {
    /// `hook`: a `vd.on` handler's `vd.exec`, whose new sheets fire no events.
    Run {
        action: Action,
        hook: bool,
    },
    VisiData(Box<VisiDataStep>),
}

impl QueuedStep {
    /// A step of a log that is past its first phase.
    pub(super) fn started(&self) -> bool {
        matches!(self, QueuedStep::VisiData(v) if !matches!(v.phase, Phase::Sheet))
    }
}

impl From<Action> for QueuedStep {
    fn from(action: Action) -> Self {
        QueuedStep::Run { action, hook: false }
    }
}

pub(super) struct VisiDataStep {
    /// Where it comes from, for an error: `orders.vdj:7`.
    at: String,
    step: vdlog::Step,
    phase: Phase,
}

/// What `vdrs` runs on the files it opened.
pub enum Script {
    /// `-S`: an ex script whose first `open` is the file already open.
    Session(String),
    /// `-p`. `blank`: no file came with it, so the first sheet stands in
    /// until the log opens one.
    Log { log: vdlog::Log, blank: bool },
}

/// What a replay keeps from one step to the next.
#[derive(Default)]
pub(super) struct Replay {
    /// The sheet each name of the log means. vdrs names a derived sheet in its
    /// own way, so a name of VisiData's binds to the sheet it is first used on.
    names: HashMap<String, SheetId>,
    /// The active sheet, right after an `exec-sql` that has no result. VisiData
    /// shows an empty result there, and the log closes it.
    pub(super) no_result: Option<SheetId>,
    /// When the last step ran, for `replay_wait`.
    pub(super) ran: Option<std::time::Instant>,
    /// The empty sheet that `vdrs -p` starts on: VisiData starts a log with
    /// no sheet. It closes once the log opened one.
    pub(super) blank: Option<SheetId>,
    /// `vdrs -b`: no wait between steps.
    pub(super) batch: bool,
    /// Steps and options left out, for batch mode to print.
    pub(super) warnings: Vec<String>,
}

impl Replay {
    /// A new log: the names of the last one mean nothing in it.
    fn start(&mut self) {
        (self.names, self.no_result, self.ran) = Default::default();
    }
}

/// A step waits for the loads and jobs of its phase before the next one.
enum Phase {
    /// To its sheet.
    Sheet,
    /// To its column and row.
    Cursor,
    Command,
}

/// VisiData commands whose input is Python (decision 18). A replay stops at
/// one even if its text is valid SQL: `/`, `==` and nulls differ.
const PYTHON: &[&str] = &[
    "addcol-expr",
    "addcol-iter",
    "assert-expr",
    "assert-expr-row",
    "exec-python",
    "import-python",
    "search-expr",
    "searchr-expr",
    "select-expr",
    "setcell-expr",
    "setcol-expr",
    "setcol-iter",
    "unselect-expr",
];

/// VisiData names that vdrs has under another name and `:` does not accept.
/// Most are VisiData's own names from before 2.0.
const NAMES: &[(&str, &str)] = &[
    ("dive-row", "open-row"),
    ("join-sheets", "join-selected"),
    ("key-col-on", "key-col"),
    ("pivot", "pivot-current"),
    ("prev-sheet", "jump-prev"),
    ("select-cell", "select-before"),
    ("sort-asc-add", "sort-asc-change"),
    ("sort-desc-add", "sort-desc-change"),
    ("unselect-cell", "unselect-before"),
];

/// How vdrs runs a VisiData command.
enum Command {
    /// An action. If it opens a prompt, the input answers it.
    Act(Action),
    Ex(String),
    /// `&` with this join, on the sheet below and the key columns.
    JoinBelow(String),
    /// The whole sort: columns, and whether each is descending.
    Sort(Vec<(String, bool)>),
}

/// Starts each column of the sort in the input of a `sort-*` command.
const SORT_PREFIX: char = '␟';

/// `␟<Region␟>Units`: by `Region`, then `Units` descending.
fn sort_order(input: &str) -> Vec<(String, bool)> {
    let column = |c: &str| match c.strip_prefix('>') {
        Some(c) => Some((c.to_string(), true)),
        None => c.strip_prefix('<').map(|c| (c.to_string(), false)),
    };
    input.split(SORT_PREFIX).filter_map(column).collect()
}

fn command(name: &str, input: &str) -> Result<Command, String> {
    use Command::*;
    if name.is_empty() {
        return Err("a step without a command name (a log from before VisiData 2)".into());
    }
    if PYTHON.contains(&name) {
        return Err(format!("Python expression `{input}`: vdrs takes SQL"));
    }
    let name = NAMES.iter().find(|(vd, _)| *vd == name).map_or(name, |(_, ours)| ours);
    let field = |key: &str| {
        let v: serde_json::Value = serde_json::from_str(input).ok()?;
        v.get(key).map(|v| v.as_str().map_or_else(|| v.to_string(), String::from))
    };
    let action = match name {
        "join-sheets-top2" => {
            return Ok(JoinBelow(match input {
                "" => "inner".into(),
                "outer" => "left".into(),
                how => how.into(),
            }));
        }
        "join-selected" => return Ok(Ex(format!("join-all {input}"))),
        _ if name.starts_with("sort-") && input.starts_with(SORT_PREFIX) => {
            return Ok(Sort(sort_order(input)));
        }
        "open-file" => Action::Open { path: input.into(), format: None },
        // two inputs: a JSON object holds them
        "addcol-shell" => {
            let command = field("command").unwrap_or_else(|| input.into());
            let delay = field("delay").and_then(|d| d.parse::<f64>().ok());
            let delay_ms = delay.map_or(0, |s| (s * 1000.0).round() as u64);
            Action::AddColShell { command, delay_ms }
        }
        _ => match Action::from_name(name) {
            Some(Action::StartSubstInput { mode }) if let Some(pattern) = field("before") => {
                // as the `*` prompt: VisiData's `regex_flags` default `I`
                let pattern = format!("(?i){pattern}");
                let after = field("after").unwrap_or_default();
                let replacement = crate::exline::vim_backrefs(&after, true);
                Action::SubstPrompted { pattern, replacement, mode }
            }
            Some(a) => a,
            None if crate::exline::commands().any(|c| c == name) => {
                return Ok(Ex(format!("{name} {input}").trim_end().into()));
            }
            None => return Err("not in vdrs".into()),
        },
    };
    Ok(Act(action))
}

impl App {
    /// `:source` of a VisiData log.
    pub(super) fn source_visidata(&mut self, path: &str, text: &str, format: vdlog::Format) {
        match vdlog::parse(text, format) {
            Ok(steps) => {
                let name = std::path::Path::new(path).file_name().unwrap_or_default();
                self.play(vdlog::Log { name: name.to_string_lossy().into(), steps });
            }
            Err(e) => self.fail(format!("source {path}:{e}")),
        }
    }

    pub(super) fn start(&mut self, script: Script) {
        match script {
            Script::Session(path) => self.source(&path, true),
            Script::Log { log, blank } => {
                self.replay.blank = blank.then(|| self.sheets.active().id);
                self.play(log);
            }
        }
    }

    fn play(&mut self, log: vdlog::Log) {
        let vdlog::Log { name, steps } = log;
        let steps = steps.into_iter().map(|s| visidata_step(format!("{name}:{}", s.line), s));
        self.replay.start();
        self.queue_steps(steps.collect());
    }

    /// What is left of option `replay_wait` before the next step of a log.
    pub(super) fn replay_pause(&self) -> Option<std::time::Duration> {
        let next =
            matches!(self.macro_queue.front(), Some(s @ QueuedStep::VisiData(_)) if !s.started());
        if !next || self.failed || self.replay.batch {
            return None;
        }
        let ran = self.replay.ran?.elapsed();
        let wait = self.option_value("replay_wait").parse().ok()?;
        let left = std::time::Duration::try_from_secs_f64(wait).ok()?.saturating_sub(ran);
        (!left.is_zero()).then_some(left)
    }

    /// Option `replay_ignore_errors`: leaves out the rest of the step that
    /// failed. `false`: the replay stops.
    pub(super) fn skip_failed_step(&mut self) -> bool {
        if self.step_at.is_empty() || self.option_value("replay_ignore_errors") != "true" {
            return false;
        }
        while self.macro_queue.front().is_some_and(QueuedStep::started) {
            self.macro_queue.pop_front();
        }
        let at = std::mem::take(&mut self.step_at);
        let why = format!("{at}: {}; skipped", self.toast.take().unwrap_or_default());
        if self.replay.batch {
            // an error that is left fails the batch
            self.statuses.iter_mut().for_each(|s| s.error = false);
        }
        self.note_status(&why, false);
        self.replay.warnings.push(why.clone());
        self.toast = Some(why);
        true
    }

    /// The log opened a sheet, so the one `vdrs -p` started on can go.
    pub(super) fn blank_is_done(&self) -> bool {
        self.replay.blank.is_some() && self.sheets.len() > 1
    }

    pub(super) fn close_blank(&mut self) {
        if self.blank_is_done()
            && let Some(id) = self.replay.blank.take()
        {
            self.sheets.switch_to(id);
            self.sheets.close();
            self.sheets.forget_closed(id);
        }
    }

    /// One step of a log, for the corpus test.
    #[cfg(test)]
    pub(super) fn replay_step(&mut self, step: vdlog::Step) {
        self.queue_steps(vec![visidata_step(step.line.to_string(), step)]);
    }

    /// `x` (`all`: `gx`) on a VisiData log opened as a sheet.
    pub(super) fn replay_visidata_rows(&mut self, all: bool) {
        match self.visidata_rows(all) {
            Ok(steps) => {
                if all {
                    self.replay.start();
                }
                self.queue_steps(steps);
            }
            Err(e) => self.fail(format!("replay: {e}")),
        }
    }

    fn visidata_rows(&self, all: bool) -> Result<Vec<QueuedStep>, String> {
        let s = self.sheets.active();
        let first = if all { 0 } else { self.cursor_row() as usize };
        let df = match (all, s.window()) {
            (false, Some(w)) => w.slice(s.view.row_cursor as i64, 1),
            _ => s.view_plan().collect().map_err(|e| e.to_string())?,
        };
        let cols: Vec<_> = vdlog::COLUMNS
            .iter()
            .map(|c| df.column(c).and_then(|c| c.cast(&DataType::String)))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let step = |i: usize| {
            let get = |name: &str| {
                let c = vdlog::COLUMNS.iter().position(|c| *c == name);
                match c.map(|c| cols[c].get(i)) {
                    Some(Ok(v)) if !v.is_null() => v.str_value().to_string(),
                    _ => String::new(),
                }
            };
            let row = first + i + 1;
            visidata_step(format!("{} row {row}", s.name), vdlog::step(row, get))
        };
        Ok((0..df.height()).map(step).collect())
    }

    /// The next phase of a step; the queue gets the phase after it.
    pub(super) fn run_visidata(&mut self, mut v: Box<VisiDataStep>) {
        let result = match v.phase {
            Phase::Sheet => {
                if matches!(v.step.longname.as_str(), "set-option" | "unset-option") {
                    return self.set_visidata_option(&v.step);
                }
                v.phase = Phase::Cursor;
                let known = command(&v.step.longname, &v.step.input).map(drop);
                let no_result = self.replay.no_result.take();
                if v.step.longname == "quit-sheet" && no_result == Some(self.sheets.active().id) {
                    return;
                }
                known.and_then(|()| self.go_to_sheet(&v.step.sheet))
            }
            Phase::Cursor => {
                v.phase = Phase::Command;
                if self.is_done(&v.step) {
                    return;
                }
                v.step.row = self.our_row(std::mem::take(&mut v.step.row));
                self.go_to_column(&v.step).and_then(|()| self.go_to_row(&v.step.row))
            }
            Phase::Command => {
                let r = self.at_row(&v.step.row);
                let r = r.and_then(|()| command(&v.step.longname, &v.step.input));
                return match r {
                    Ok(c) => self.run_visidata_command(c, &v.step),
                    Err(e) => self.fail(e),
                };
            }
        };
        match result {
            Ok(()) => self.macro_queue.push_front(QueuedStep::VisiData(v)),
            Err(e) => self.fail(e),
        }
    }

    fn run_visidata_command(&mut self, c: Command, step: &vdlog::Step) {
        let action = match c {
            Command::Ex(line) => return self.run_ex(&line),
            Command::JoinBelow(how) => return self.join_below(&how),
            Command::Sort(columns) => return self.sort_by(columns),
            // VisiData's `[` replaces the sort; vdrs's adds to it
            Command::Act(a @ (Action::SortAsc | Action::SortDesc)) => {
                let before = self.sheets.active().view.sort.clone();
                self.dispatch_logged(Action::ClearSort);
                // not `SetSort`: a columns sheet orders its columns by this
                self.dispatch_logged(a);
                return self.keep_ties(before);
            }
            Command::Act(a) => a,
        };
        let keyed = |c: String| self.sheets.active().view.keys.contains(&c);
        if step.longname == "key-col-on" && self.current_column_name().is_some_and(keyed) {
            return;
        }
        // a column already in the sort goes to its end; `z[` would drop it.
        // One `U` then gives the sort without the column, not the old order.
        if step.longname.starts_with("sort-")
            && step.longname.ends_with("-add")
            && matches!(action, Action::SortChange { .. })
            && let Some(c) = self.current_column_name()
        {
            self.sheets.active_mut().view.sort.retain(|k| k.column != c);
        }
        let view = &self.sheets.active().view;
        let (id, at, sort) = (self.sheets.active().id, view.col_cursor, view.sort.clone());
        let sorts = matches!(action, Action::SortChange { .. });
        self.dispatch_logged(action);
        if sorts {
            self.keep_ties(sort);
        }
        // VisiData's cursor keeps its place on the screen, not its column
        if step.longname.starts_with("key-col") && self.sheets.active().id == id {
            self.sheets.active_mut().view.col_cursor = at;
        }
        let Some((prompt, line)) = &mut self.input else { return };
        match prompt {
            // the command's name, then what it takes
            Prompt::Ex => {
                let path = line.text().starts_with("save");
                let input = match path {
                    true => crate::action::quote_arg(&step.input),
                    false => step.input.clone(),
                };
                let text = match line.text().starts_with("open-syspaste") {
                    true => format!("open-syspaste {input}"),
                    false => format!("{}{input}", line.text()),
                };
                line.set(&text);
            }
            _ => line.set(&step.input),
        }
        self.submit_input();
    }

    fn join_below(&mut self, how: &str) {
        let left = self.sheets.active().clone();
        let below = self.sheets.iter().rev().nth(1).cloned();
        match below {
            Some(right) => {
                let keys = left.view.keys.clone();
                let own = right.own_join_keys(&keys);
                let others = vec![(right, own)];
                self.join_stack("join", left, others, &keys, how);
            }
            None => self.fail("join: no other sheet".into()),
        }
    }

    fn sort_by(&mut self, columns: Vec<(String, bool)>) {
        let before = self.sheets.active().view.sort.clone();
        self.dispatch_logged(Action::ClearSort);
        for (column, descending) in columns {
            if !self.sheets.active().has_column(&column) {
                return self.fail(format!("no column {column} to sort by"));
            }
            self.dispatch_logged(Action::SetSort { column, descending });
        }
        self.keep_ties(before);
    }

    /// VisiData sorts its rows in place: the keys that left the sort still
    /// order its ties. `before`: the sort until this step.
    fn keep_ties(&mut self, before: Vec<SortKey>) {
        let s = self.sheets.active_mut();
        let sort = &mut s.view.sort;
        let gone: Vec<SortKey> =
            (before.into_iter()).filter(|b| !sort.iter().any(|k| k.column == b.column)).collect();
        if !gone.is_empty() {
            sort.extend(gone);
            self.spawn_materialize();
        }
    }

    /// The step changes nothing here, but it does in VisiData.
    fn is_done(&self, step: &vdlog::Step) -> bool {
        let s = self.sheets.active();
        match step.longname.as_str() {
            // VisiData hides a column with width 0: it can be hidden again
            "hide-col" => !self.column_names().contains(&step.col) && s.hides(&step.col),
            // vdrs opened the only table of the file, not a list of one
            "open-row" | "dive-row" => {
                matches!(s.origin, Origin::File)
                    && is_container(s)
                    && s.source
                        .path
                        .as_ref()
                        .is_some_and(|p| s.source.display_name == p.display().to_string())
                    && (step.row.is_empty() || step.row.starts_with(ROW_KEY))
            }
            _ => false,
        }
    }

    /// The open sheet that the log calls `name`: the one the name is bound to,
    /// or the last one that has it, as itself or as VisiData would name it.
    pub(super) fn sheet_named(&self, name: &str) -> Option<SheetId> {
        let bound = self.replay.names.get(name);
        let is = |s: &&Sheet| bound == Some(&s.id);
        let named = |s: &&Sheet| s.name == name || self.log_name(s) == name;
        let mut open = self.sheets.iter().rev();
        self.sheets.iter().find(is).or_else(|| open.find(named)).map(|s| s.id)
    }

    /// What VisiData calls sheet `s`: the name the log uses for it, or the one
    /// VisiData makes from its parent's.
    fn log_name(&self, s: &Sheet) -> String {
        if let Some((name, _)) = self.replay.names.iter().find(|(_, id)| **id == s.id) {
            return name.clone();
        }
        let of = |id: &SheetId| {
            self.sheets.iter().find(|s| s.id == *id).map_or_else(String::new, |s| self.log_name(s))
        };
        match &s.origin {
            Origin::Parts { path, .. } => {
                path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
            }
            Origin::Freq { parent, columns } => {
                format!("{}_{}_freq", of(parent), columns.join("-"))
            }
            Origin::Describe { parent } => format!("{}_describe", of(parent)),
            Origin::Columns { cols } if s.name != "all_columns" => match cols.first() {
                Some((parent, _)) => format!("{}_columns", of(parent)),
                None => s.name.clone(),
            },
            _ => s.short_name(),
        }
    }

    /// To sheet `name`. A new name is the active sheet's, if it has none yet.
    fn go_to_sheet(&mut self, name: &str) -> Result<(), String> {
        if name.is_empty() {
            return Ok(());
        }
        let active = self.sheets.active();
        let id = match self.sheet_named(name) {
            Some(id) => id,
            None => {
                // VisiData lists the tables of a file with one: that table
                // has the list's name here, and its own
                let has_name = matches!(active.origin, Origin::File) && !is_container(active)
                    || self.replay.names.values().any(|id| *id == active.id);
                if has_name {
                    return Err(format!("no sheet named {name}"));
                }
                self.replay.names.insert(name.into(), active.id);
                return Ok(());
            }
        };
        if id != active.id {
            self.jump_to_sheet(id);
        }
        Ok(())
    }

    fn go_to_column(&mut self, step: &vdlog::Step) -> Result<(), String> {
        let name = &step.col;
        if name.is_empty() {
            return Ok(());
        }
        // a width shows a hidden column
        if step.longname.starts_with("resize-col") {
            let s = self.sheets.active_mut();
            if s.view.hidden.remove(name) {
                self.spawn_materialize();
            }
        }
        let columns = self.column_names();
        // VisiData's `Date_re[0]` (a captured group) is vdrs's `Date_re.0`
        let group = name.strip_suffix(']').and_then(|n| n.rsplit_once('['));
        let group = group.map(|(column, i)| format!("{column}.{i}"));
        let at = columns.iter().position(|c| c == name);
        let at = at.or_else(|| columns.iter().position(|c| Some(c) == group.as_ref()));
        let at = at.or_else(|| name.parse().ok().filter(|i| *i < columns.len()));
        let s = self.sheets.active_mut();
        s.view.col_cursor = at.ok_or_else(|| match s.hides(name) {
            true => format!("column {name} is hidden on {}", s.table_name()),
            false => format!("no column {name} on {}", s.table_name()),
        })?;
        Ok(())
    }

    /// The row number `row` on this sheet. VisiData's sheets list has itself
    /// first, then the last sheet; vdrs's has the last sheet last.
    fn our_row(&self, row: String) -> String {
        let s = self.sheets.active();
        let stack = matches!(s.origin, Origin::SheetSwitcher) && s.name == "<sheets>";
        let listed = s.window().map_or(0, |w| w.height());
        match row.parse::<usize>() {
            Ok(n @ 1..) if stack && n <= listed => (listed - n).to_string(),
            _ => row,
        }
    }

    fn go_to_row(&mut self, row: &str) -> Result<(), String> {
        if row.is_empty() {
            return Ok(());
        }
        let Some(values) = row.strip_prefix(ROW_KEY) else {
            let n = row.parse().map_err(|_| format!("row {row} is not a number"))?;
            self.goto_row(n);
            return Ok(());
        };
        let s = self.sheets.active();
        let none = format!("no row with the keys {values} on {}", s.table_name());
        let (keys, values) = self.row_keys(values);
        if keys.is_empty() {
            return Err(none);
        }
        let (plan, at) = (s.sorted_plan(false), s.view.col_cursor);
        self.spawn_job("replay", move || {
            let keys: Vec<Expr> = keys.iter().map(|k| col(k.as_str())).collect();
            let df = plan.select(keys).collect().map_err(|e| e.to_string())?;
            let is = |i: &usize| {
                let row = df.get(*i).unwrap_or_default();
                row.iter().map(key_text).collect::<Vec<_>>().join(",") == values
            };
            let row = (0..df.height()).find(is).ok_or(none)? as u64;
            Ok(JobDone::Jump { row, col: at })
        });
        Ok(())
    }

    /// The columns that name a row of the active sheet in a log, and `values`,
    /// the log's keys, as those columns have them. VisiData gives key columns to
    /// each list it makes.
    fn row_keys(&self, values: &str) -> (Vec<String>, String) {
        let s = self.sheets.active();
        let name_of = |id| self.sheets.iter().find(|s| s.id == id).map(Sheet::short_name);
        let first = || self.source_columns().into_iter().take(1).collect();
        let names = |n: &[&str]| n.iter().map(|n| n.to_string()).collect();
        let keys = match &s.origin {
            Origin::SheetSwitcher => {
                let id = self.sheet_named(values).map(|id| id.to_string());
                return (vec!["id".into()], id.unwrap_or_default());
            }
            Origin::Columns { .. } => {
                let ours = values.split_once(',').and_then(|(sheet, column)| {
                    Some(format!("{},{column}", name_of(self.sheet_named(sheet)?)?))
                });
                return (s.view.keys.clone(), ours.unwrap_or_else(|| values.into()));
            }
            Origin::Parts { kind: SourceKind::Zip | SourceKind::Dir, .. } => {
                names(&["directory", "filename"])
            }
            Origin::Parts { .. } => first(),
            Origin::Describe { .. } => names(&["column"]),
            // vdrs keeps no keys on some lists that VisiData keys
            _ if s.view.keys.is_empty() => first(),
            _ => s.view.keys.clone(),
        };
        (keys, values.into())
    }

    fn source_columns(&self) -> Vec<String> {
        let schema = self.sheets.active().sorted_plan(false).collect_schema();
        schema.map(|s| s.iter_names().map(|n| n.to_string()).collect()).unwrap_or_default()
    }

    /// The cursor is where [`Self::go_to_row`] sent it: a row past the last one
    /// is an error, as in VisiData, not a move to the last.
    fn at_row(&self, row: &str) -> Result<(), String> {
        let s = self.sheets.active();
        let empty = s.window().is_none_or(|w| w.height() == 0);
        match row.parse::<u64>() {
            Ok(n) if empty || n != self.cursor_row() => {
                Err(format!("no row {n} on {}", s.table_name()))
            }
            _ => Ok(()),
        }
    }

    /// The step sets the option to the value it has: nothing to do, whatever
    /// its scope.
    fn option_is_set(&self, step: &vdlog::Step) -> bool {
        crate::options::find(&step.row).is_some()
            && step.longname == "set-option"
            && self.option_value(&step.row) == step.input
    }

    /// An option vdrs can't set gives a warning: most of these change only
    /// what VisiData shows.
    fn set_visidata_option(&mut self, step: &vdlog::Step) {
        if self.option_is_set(step) {
            return;
        }
        let name = step.row.as_str();
        let scope = if step.sheet.is_empty() { &step.col } else { &step.sheet };
        let result = match (scope.as_str(), crate::options::find(name)) {
            (_, None) => Err(format!("option {name} is not in vdrs")),
            ("" | "global" | "override", Some(o)) => {
                let value = match (step.longname.as_str(), step.input.as_str()) {
                    ("unset-option", _) => o.default,
                    (_, "True") => "true",
                    (_, "False") => "false",
                    (_, v) => v,
                };
                crate::options::check(name, value)
            }
            (scope, _) => Err(format!("option {name} for {scope} only")),
        };
        match result {
            Ok(value) => {
                self.dispatch_logged(Action::SetOption { name: name.into(), value: Some(value) })
            }
            Err(e) => {
                let e = format!("{}: skipped: {e}", self.step_at);
                self.note_status(&e, false);
                self.replay.warnings.push(e.clone());
                self.toast = Some(e);
            }
        }
    }
}

impl VisiDataStep {
    pub(super) fn at(&self) -> String {
        match self.step.longname.as_str() {
            "" => self.at.clone(),
            name => format!("{}: {name}", self.at),
        }
    }
}

/// The sheet comes from a file that can hold several.
fn is_container(s: &Sheet) -> bool {
    matches!(s.kind, SourceKind::Xlsx | SourceKind::Sqlite)
}

/// A key value as VisiData writes it: a date has no time.
fn key_text(v: &AnyValue) -> String {
    match v {
        AnyValue::Datetime(..) | AnyValue::DatetimeOwned(..) => {
            v.str_value().chars().take("2018-07-03".len()).collect()
        }
        _ => v.str_value().into_owned(),
    }
}

fn visidata_step(at: String, step: vdlog::Step) -> QueuedStep {
    QueuedStep::VisiData(Box::new(VisiDataStep { at, step, phase: Phase::Sheet }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name in the tables that vdrs renames would stop a log that ran before.
    #[test]
    fn the_tables_hold_names_vdrs_has() {
        for (vd, ours) in NAMES {
            assert!(Action::from_name(ours).is_some(), "{ours}");
            assert!(Action::from_name(vd).is_none(), "{vd} needs no row");
        }
        for name in PYTHON {
            assert!(command(name, "x").is_err_and(|e| e.contains("takes SQL")), "{name}");
        }
    }
}
