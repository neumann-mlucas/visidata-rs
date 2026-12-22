//! The preview panel (S-86): while the ex line holds a chart, reshape or
//! aggregate-column command, the right half of the screen shows the next
//! argument to type, an error, or the command's result on the first
//! [`PREVIEW_ROWS`] view rows. A preview never changes the sheet stack, the
//! undo list or the macro.

use super::*;
use crate::exline::args::bind_partial;
use crate::exline::{Arg, ExError, Signature, signature_of};

/// Rows a preview reads: the first ones of the view.
pub(super) const PREVIEW_ROWS: u32 = 10_000;

/// The panel's content for the ex-line text `text`.
pub(super) struct CommandPreview {
    /// Ex-line text this preview belongs to.
    pub text: String,
    /// The command's first name, for the title.
    pub cmd: &'static str,
    /// The result on the sample, or the hint or error text.
    pub body: Result<Box<Sheet>, String>,
}

/// One command with a panel preview.
struct PreviewCommand {
    /// Ex names; the first one names its signature.
    names: &'static [&'static str],
    /// The positional parameters, in order, as the parser binds them.
    params: &'static [&'static str],
    /// The hint line for each positional parameter.
    next: &'static [&'static str],
    /// Positional parameters that take number columns.
    numeric: &'static [&'static str],
    /// A last hint line, such as the aggregators.
    extra: &'static str,
}

const PIVOT_AGGS: &str =
    "aggs: sum (default), mean, count, min, max, first, last, or a Lua aggregator";

const PREVIEWS: &[PreviewCommand] = &[
    PreviewCommand {
        names: &["pivot"],
        params: crate::exline::PIVOT_ARGS,
        next: &[
            "<index,…>: columns whose values label the rows",
            "<on>: column whose values become new columns",
            "<values>: column to aggregate in each cell",
        ],
        numeric: &[],
        extra: PIVOT_AGGS,
    },
    PreviewCommand {
        names: &["melt", "unpivot"],
        params: &["on"],
        next: &["<on,…>: columns that become rows of Variable and Value"],
        numeric: &[],
        extra: "",
    },
    PreviewCommand {
        names: &["plot"],
        params: &["x", "y"],
        next: &["<x>: numbers or dates along the x axis", "<y,…>: number columns to plot"],
        numeric: &["y"],
        extra: "",
    },
    PreviewCommand {
        names: &["line"],
        params: &["x", "y"],
        next: &["<x>: numbers or dates along the x axis", "<y,…>: number columns to draw"],
        numeric: &["y"],
        extra: "",
    },
    PreviewCommand {
        names: &["map"],
        params: &["lon", "lat"],
        next: &["<lon>: longitudes, −180 to 180", "<lat>: latitudes, −90 to 90"],
        numeric: &["lon", "lat"],
        extra: "",
    },
    PreviewCommand {
        names: &["bar"],
        params: &["x", "y"],
        next: &["<x>: column of bar labels", "<y,…>: number columns, a bar each"],
        numeric: &["y"],
        extra: "",
    },
    PreviewCommand {
        names: &["addcol-aggregate"],
        params: &["aggs"],
        next: &["<agg> …: aggregators of the current column"],
        numeric: &[],
        extra: "",
    },
];

/// The preview entry and the text after the name, when `text` is one of
/// the commands.
fn command_of(text: &str) -> Option<(&'static PreviewCommand, &str)> {
    let t = text.trim_start();
    let (name, rest) = t.split_once(' ').unwrap_or((t, ""));
    let cmd = PREVIEWS.iter().find(|c| c.names.contains(&name))?;
    Some((cmd, rest))
}

/// Whether the panel, not the status-line usage note, previews `text`.
pub(super) fn covers(text: &str) -> bool {
    command_of(text).is_some()
}

/// Names a half-typed aggregator can grow into.
fn aggregator_names() -> impl Iterator<Item = &'static str> {
    use crate::sheet::columns::{AGGREGATORS, CHANGE, RUNNING};
    AGGREGATORS.iter().chain(&RUNNING).chain(&CHANGE).chain(&["rank"]).copied()
}

/// A column item as typed: `order=` items carry a sign.
fn column_item<'a>(param: &str, item: &'a str) -> &'a str {
    match param {
        "order" => item.strip_prefix(['-', '+']).unwrap_or(item),
        _ => item,
    }
}

/// The kind of parameter `name` in `sig`; `positional` names `sig.args`.
fn kind_of(sig: &Signature, positional: &[&str], name: &str) -> Option<Arg> {
    let i = positional.iter().position(|p| *p == name);
    let k = i
        .and_then(|i| sig.args.get(i))
        .or_else(|| sig.named.iter().find(|(n, _)| *n == name).map(|(_, k)| k))?;
    Some(match k {
        Arg::Rest(k) => **k,
        k => *k,
    })
}

impl App {
    /// Keep the panel in step with the ex-line text (S-86).
    pub(super) fn refresh_command_preview(&mut self) {
        let text = match &self.input {
            Some((Prompt::Ex, line)) => line.text().to_string(),
            _ => {
                self.command_preview = None;
                return;
            }
        };
        let Some((cmd, rest)) = command_of(&text) else {
            self.command_preview = None;
            return;
        };
        if self.command_preview.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        let rest = rest.to_string();
        let body = self.preview_body(cmd, &text, &rest);
        self.command_preview = Some(CommandPreview { text, cmd: cmd.names[0], body });
    }

    /// The hint or error for `rest`, or the last body while a job computes
    /// the result.
    fn preview_body(
        &mut self,
        cmd: &'static PreviewCommand,
        text: &str,
        rest: &str,
    ) -> Result<Box<Sheet>, String> {
        let sig = signature_of(cmd.names[0]);
        let s = self.sheets.active();
        // the window is gone while a new one loads: the schema still knows
        let columns: Vec<(String, bool)> = match s.window() {
            Some(df) => (df.columns().iter())
                .map(|c| (c.name().to_string(), c.dtype().is_primitive_numeric()))
                .collect(),
            None => s.view_plan().collect_schema().map_or_else(
                |_| Vec::new(),
                |sc| sc.iter().map(|(n, d)| (n.to_string(), d.is_primitive_numeric())).collect(),
            ),
        };
        let has = |c: &str| columns.iter().any(|(n, _)| n == c);
        let grows = |c: &str| columns.iter().any(|(n, _)| n.starts_with(c));
        let hint = |next: &str, numeric: bool| {
            let names = |want: bool| -> Vec<&str> {
                (columns.iter()).filter(|(_, n)| *n == want).map(|(c, _)| c.as_str()).collect()
            };
            let cols = match numeric {
                true => format!(
                    "numbers: {}\nother: {}",
                    names(true).join(", "),
                    names(false).join(", ")
                ),
                false => {
                    let all: Vec<&str> = columns.iter().map(|(c, _)| c.as_str()).collect();
                    format!("columns: {}", all.join(", "))
                }
            };
            let extra = match cmd.names[0] {
                "addcol-aggregate" => {
                    format!("\naggregators: {}", crate::sheet::columns::AGG_FAMILIES)
                }
                _ if cmd.extra.is_empty() => String::new(),
                _ => format!("\n{}", cmd.extra),
            };
            format!("{}\n\nnext: {next}\n\n{cols}{extra}", sig.usage)
        };
        // S-85: the grammar first; a missing parameter is the next one to type
        let bound = match bind_partial(sig, cmd.params, rest) {
            Ok(b) => b,
            Err(e) => {
                let msg = match e {
                    ExError::Bind { msg, .. } => msg,
                    e => e.to_string(),
                };
                return Err(format!("{msg}\n\n{}", hint("a column name", false)));
            }
        };
        // The last item, with no blank or comma after it, that a name starts
        // with is half typed: not an error, and its parameter is next.
        let tokens = crate::exline::split_args_named(rest, sig.usage).unwrap_or_default();
        let open = !rest.ends_with([' ', ',']) && !rest.is_empty();
        let last_param: Option<&str> = tokens.last().map(|(name, _)| match name {
            Some(n) => sig.named.iter().find(|(m, _)| m == n).map_or("", |(m, _)| *m),
            None => {
                cmd.params.iter().rev().find(|p| !bound.list(p).is_empty()).copied().unwrap_or("")
            }
        });
        let column_param = |p: &str| {
            matches!(kind_of(sig, cmd.params, p), Some(Arg::Column | Arg::Columns)) && p != "cast"
        };
        let typing: Option<&str> = last_param.filter(|p| {
            let Some(item) = bound.list(p).last().filter(|_| open) else { return false };
            match column_param(p) {
                true => {
                    let c = column_item(p, item);
                    !has(c) && grows(c)
                }
                false if *p == "aggs" => {
                    crate::sheet::columns::agg_family(item).is_none()
                        && (item.ends_with(':') || aggregator_names().any(|a| a.starts_with(item)))
                }
                false => false,
            }
        });
        let params: Vec<&str> = (cmd.params.iter().copied())
            .chain(sig.named.iter().map(|(n, _)| *n))
            .filter(|p| column_param(p))
            .collect();
        for p in params {
            let items = bound.list(p);
            let n = items.len() - usize::from(typing == Some(p));
            if let Some(c) = items[..n].iter().map(|i| column_item(p, i)).find(|c| !has(c)) {
                return Err(format!("unknown column: {c}\n\n{}", hint("a column name", false)));
            }
        }
        let next = |p: &str| {
            let i = cmd.params.iter().position(|q| *q == p);
            let text = i.map_or_else(|| format!("{p}=: a column name"), |i| cmd.next[i].into());
            hint(&text, cmd.numeric.contains(&p))
        };
        if let Some(p) = typing {
            return Err(next(p));
        }
        // `:bar` alone draws a frequency table; elsewhere it waits for `<x>`
        let bare_bars = cmd.names[0] == "bar"
            && rest.trim().is_empty()
            && matches!(s.origin, Origin::Freq { .. });
        if !bare_bars && let Some(p) = cmd.params.iter().find(|p| bound.list(p).is_empty()) {
            return Err(next(p));
        }
        let action = match crate::exline::parse(text).map(|mut v| v.pop()) {
            Ok(Some(a)) => a,
            Ok(None) => return Err(sig.usage.to_string()),
            Err(e) => return Err(format!("{e}\n\n{}", sig.usage)),
        };
        self.spawn_preview(text, action)
    }

    /// Spawns the job that runs `action` on the sample; the last body stays
    /// on screen until it lands.
    fn spawn_preview(&mut self, text: &str, action: Action) -> Result<Box<Sheet>, String> {
        let s = self.sheets.active();
        let mut sample = s.clone();
        sample.plan = s.view_plan().slice(0, PREVIEW_ROWS);
        sample.state.steps.clear(); // baked into the view, deletes too
        sample.view = Default::default();
        let cursor = self.current_column_name().unwrap_or_default();
        let action = match action {
            // the sheet form reads the keys and the sort: keep them, as the
            // sample already holds the view's order and types
            Action::AddColAggregate { aggs, params } => {
                let v = &s.view;
                sample.view.keys = v.keys.clone();
                sample.view.sort = v.sort.clone();
                sample.view.type_casts = v.type_casts.clone();
                Action::AddColAggregate { aggs, params }
            }
            // `:melt` alone melts the visible non-key columns
            Action::Melt => {
                let keys = s.view.keys.clone();
                let on = (self.column_names().into_iter()).filter(|c| !keys.contains(c)).collect();
                Action::Unpivot { on, index: keys }
            }
            a => a,
        };
        let lua = match &action {
            Action::Pivot { agg, .. } => self.plugins.as_ref().and_then(|p| p.aggregator(agg)),
            _ => None,
        };
        // the panel: half the sheet area
        let size = ((self.viewport_cols / 2).max(10), self.viewport_rows.max(4));
        let job_text = text.to_string();
        self.spawn_job("preview", move || {
            let result = build(action, &sample, &cursor, lua.as_ref(), size).map(Box::new);
            Ok(JobDone::CommandPreview { text: job_text, result })
        });
        let previous = self.command_preview.take().map(|p| p.body);
        previous.unwrap_or_else(|| Err("computing…".into()))
    }

    /// A finished preview job: shown when the ex line still holds its text.
    pub(super) fn on_command_preview(&mut self, text: String, result: Result<Box<Sheet>, String>) {
        if let Some(p) = self.command_preview.as_mut().filter(|p| p.text == text) {
            let usage = signature_of(p.cmd).usage;
            p.body = result.map_err(|e| format!("{e}\n\n{usage}"));
        }
    }
}

/// `action` on `sample`, as its command builds it on every row. `size`: the
/// panel in cells, for chart bins.
fn build(
    action: Action,
    sample: &Sheet,
    cursor: &str,
    lua: Option<&crate::plugins::Aggregator>,
    (cols, rows): (u16, usize),
) -> Result<Sheet, String> {
    let bins = u32::from(cols) * 2;
    let collected = |s: &Sheet| -> Result<Sheet, String> {
        let df = s.view_plan().collect().map_err(|e| e.to_string())?;
        Ok(preview_sheet(s, df))
    };
    match action {
        Action::Pivot { index, on, values, agg } => match lua {
            Some(a) => super::input::lua_pivot(a, sample, &index, &on, &values)
                .map(|df| preview_sheet(sample, df)),
            None => Sheet::pivot_from(sample, 0, &index, &on, &values, &agg),
        },
        Action::Unpivot { on, index } => {
            // as `open_unpivot`: the melt makes these two
            if let Some(c) = (index.iter()).find(|c| ["Variable", "Value"].contains(&c.as_str())) {
                return Err(format!("unpivot: key {c} clashes with the melt's own column"));
            }
            collected(&Sheet::unpivot_from(sample, 0, &on, &index))
        }
        Action::MeltRegex { regex } => {
            collected(&Sheet::melt_regex_from(sample, 0, &regex, &sample.view.keys)?)
        }
        Action::Plot { x, ys, by, top } => {
            Sheet::plot_from(sample, 0, &x, &ys, &by, top, PlotStyle::Points, bins, None)
        }
        Action::Line { x, ys, by, top } => {
            Sheet::plot_from(sample, 0, &x, &ys, &by, top, PlotStyle::Line, bins, None)
        }
        Action::Map { lon, lat, by } => {
            let dots = [bins, u32::try_from(rows).unwrap_or(u32::MAX).saturating_mul(4)];
            Sheet::map_from(sample, 0, &lon, &lat, &by, dots, None)
        }
        Action::BarColumns { label, values, agg, by, top } => {
            Sheet::bar_columns_from(sample, 0, &label, &values, agg.as_deref(), &by, top)
        }
        Action::Bars => Sheet::bars_from(sample, 0),
        Action::AddColAggregate { aggs, params } => {
            let mut s = sample.clone();
            let new = s.addcol_aggregate(cursor, &aggs, &params)?;
            let col = params.col.clone().unwrap_or_else(|| cursor.to_string());
            // the columns it reads, then the new ones
            let by = params.by.clone().unwrap_or_else(|| s.view.keys.clone());
            let order: Vec<String> = match &params.order {
                Some(o) => o.iter().map(|(c, _)| c.clone()).collect(),
                None => s.view.sort.iter().map(|k| k.column.clone()).collect(),
            };
            let mut show: Vec<String> = Vec::new();
            for c in by.into_iter().chain(order).chain([col]).chain(new) {
                if !show.contains(&c) {
                    show.push(c);
                }
            }
            let cols: Vec<Expr> = show.iter().map(|c| polars::prelude::col(c.as_str())).collect();
            let df = (s.view_plan().select(cols)).collect().map_err(|e| e.to_string())?;
            Ok(preview_sheet(&s, df))
        }
        a => Err(format!("{a:?} has no preview")),
    }
}
