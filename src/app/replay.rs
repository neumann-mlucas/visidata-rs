//! Replay of a VisiData command log (S-103 §5): `:source` of the file, or `x`
//! and `gx` on it as a sheet. Each command is a step of the macro queue.

use super::*;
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
    ("prev-sheet", "jump-prev"),
    ("sort-asc-add", "sort-asc-change"),
    ("sort-desc-add", "sort-desc-change"),
];

/// How vdrs runs a VisiData command.
enum Command {
    /// An action. If it opens a prompt, the input answers it.
    Act(Action),
    Ex(String),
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
                let replacement = field("after").unwrap_or_default();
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
        let steps = match vdlog::parse(text, format) {
            Ok(steps) => steps,
            Err(e) => return self.fail(format!("source {path}:{e}")),
        };
        let name = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy();
        let steps = steps.into_iter().map(|s| visidata_step(format!("{name}:{}", s.line), s));
        self.queue_steps(steps.collect());
    }

    /// `x` (`all`: `gx`) on a VisiData log opened as a sheet.
    pub(super) fn replay_visidata_rows(&mut self, all: bool) {
        match self.visidata_rows(all) {
            Ok(steps) => self.queue_steps(steps),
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
                command(&v.step.longname, &v.step.input)
                    .and_then(|_| self.go_to_sheet(&v.step.sheet))
            }
            Phase::Cursor => {
                v.phase = Phase::Command;
                self.go_to_column(&v.step.col).and_then(|()| self.go_to_row(&v.step.row))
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
        self.dispatch_logged(action);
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

    /// VisiData names a file's sheet after the file, without its extension.
    fn go_to_sheet(&mut self, name: &str) -> Result<(), String> {
        let named = |s: &Sheet| s.name == name || s.table_name() == name;
        if name.is_empty() || named(self.sheets.active()) {
            return Ok(());
        }
        let id = self.sheets.iter().rev().find(|s| named(s)).map(|s| s.id);
        self.jump_to_sheet(id.ok_or_else(|| format!("no sheet named {name}"))?);
        Ok(())
    }

    fn go_to_column(&mut self, name: &str) -> Result<(), String> {
        if name.is_empty() {
            return Ok(());
        }
        let columns = self.column_names();
        let at = columns.iter().position(|c| c == name);
        let at = at.or_else(|| name.parse().ok().filter(|i| *i < columns.len()));
        self.sheets.active_mut().view.col_cursor =
            at.ok_or_else(|| format!("no column {name} on {}", self.sheets.active().table_name()))?;
        Ok(())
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
        let keys: Vec<Expr> =
            s.view.keys.iter().map(|k| col(k.as_str()).cast(DataType::String)).collect();
        if keys.is_empty() {
            return Err(none);
        }
        let (plan, at, values) = (s.view_plan(), s.view.col_cursor, values.to_string());
        self.spawn_job("replay", move || {
            let df = plan.select(keys).collect().map_err(|e| e.to_string())?;
            let is = |i: &usize| {
                let row = df.get(*i).unwrap_or_default();
                let row: Vec<_> = row.iter().map(|v| v.str_value()).collect();
                row.join(",") == values
            };
            let row = (0..df.height()).find(is).ok_or(none)? as u64;
            Ok(JobDone::Jump { row, col: at })
        });
        Ok(())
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

    /// An option vdrs can't set gives a warning: most of these change only
    /// what VisiData shows.
    fn set_visidata_option(&mut self, step: &vdlog::Step) {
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
