//! The command panel (S-86, S-113, S-114): the right half of the screen
//! explains the command on the ex line, or the one its menu offers ([`Help`]).
//! Once the line of a chart, reshape or aggregate-column command is
//! complete, its result on the first [`PREVIEW_ROWS`] view rows takes the
//! place of the help. A preview never changes the sheet stack, the undo list
//! or the macro.

use super::*;
use crate::exline::args::bind_partial;
use crate::exline::{Arg, ExError, Signature};
use crate::sheet::AddcolAgg;
use crate::sheet::columns::{AGG_FAMILIES, Agg};

mod help;
pub(super) use help::Help;
use help::{HelpParam, Table};

/// Rows a preview reads: the first ones of the view.
pub(super) const PREVIEW_ROWS: u32 = 10_000;

/// The panel's content for the ex-line text `text`.
pub(super) struct CommandPreview {
    /// Ex-line text this preview belongs to.
    pub text: String,
    /// The command's first name, for the title.
    pub cmd: String,
    pub help: Help,
    /// The result on the sample, or what is wrong with the line; `None`:
    /// nothing yet, the help alone.
    pub body: Option<Result<Box<Sheet>, String>>,
}

/// What a parameter takes, for the candidates its help line lists.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    /// Any column.
    Column,
    /// Columns that group rows: text and booleans first, decimals last.
    Label,
    Number,
    /// Dates first, then numbers.
    Axis,
    /// Number columns named as longitudes.
    Lon,
    Lat,
    Aggregator,
    /// A name or a number: nothing to list.
    Free,
}

/// One parameter of a command: its name, its help and what it takes.
struct Param(&'static str, &'static str, Takes);

/// One command whose result the panel previews.
struct PreviewCommand {
    /// Ex names; the first one names its signature.
    names: &'static [&'static str],
    /// The positional parameters, in order, as the parser binds them.
    params: &'static [&'static str],
    /// Help for each positional and then each named parameter.
    help: &'static [Param],
    /// Ex lines. `{label}`, `{number}`, … stand for a column of the sheet
    /// that [`Takes`] the same; a line that lacks one is left out.
    examples: &'static [&'static str],
    /// The keys that matter on the result.
    then: &'static str,
}

const BY: &str = "a series for each value of these columns";
const TOP: &str = "how many groups get their own series (1-50, else 6); the rest share other";
const PLOT_KEYS: &str = "+ - zoom · s select rows · Enter open rows";

const PREVIEWS: &[PreviewCommand] = &[
    PreviewCommand {
        names: &["pivot"],
        params: crate::exline::PIVOT_ARGS,
        help: &[
            Param("index", "columns whose values label the rows", Takes::Label),
            Param("on", "column whose values become new columns", Takes::Label),
            Param("values", "column to aggregate in each cell", Takes::Number),
            Param("agg", "how to aggregate (else sum)", Takes::Aggregator),
        ],
        examples: &["pivot {label} {label} {number}", "pivot {label} {label} {number} agg=mean"],
        then: "",
    },
    PreviewCommand {
        names: &["melt", "unpivot"],
        params: &["on"],
        help: &[
            Param("on", "columns that become rows of Variable and Value", Takes::Column),
            Param("index", "columns to repeat on each of those rows", Takes::Label),
        ],
        examples: &["melt {number},{number}", "melt {number},{number} index={label}"],
        then: "",
    },
    PreviewCommand {
        names: &["plot"],
        params: &["x", "y"],
        help: &[
            Param("x", "numbers or dates along the x axis", Takes::Axis),
            Param("y", "number columns to plot", Takes::Number),
            Param("by", BY, Takes::Label),
            Param("top", TOP, Takes::Free),
        ],
        examples: &["plot {axis} {number}", "plot {axis} {number} by={label}"],
        then: PLOT_KEYS,
    },
    PreviewCommand {
        names: &["line"],
        params: &["x", "y"],
        help: &[
            Param("x", "numbers or dates along the x axis", Takes::Axis),
            Param("y", "number columns to draw", Takes::Number),
            Param("by", "a line for each value of these columns", Takes::Label),
            Param("top", TOP, Takes::Free),
        ],
        examples: &["line {axis} {number}", "line {axis} {number} by={label}"],
        then: PLOT_KEYS,
    },
    PreviewCommand {
        names: &["map"],
        params: &["lon", "lat"],
        help: &[
            Param("lon", "longitudes, −180 to 180", Takes::Lon),
            Param("lat", "latitudes, −90 to 90", Takes::Lat),
            Param("by", "a color for each value of these columns", Takes::Label),
        ],
        examples: &["map {lon} {lat}", "map {lon} {lat} by={label}"],
        then: PLOT_KEYS,
    },
    PreviewCommand {
        names: &["bar"],
        params: &["x", "y"],
        help: &[
            Param("x", "column of bar labels", Takes::Label),
            Param("y", "number columns, a bar each", Takes::Number),
            Param("agg", "one bar per label: how to aggregate its rows", Takes::Aggregator),
            Param("by", "a bar for each value of these columns", Takes::Label),
            Param("top", TOP, Takes::Free),
        ],
        examples: &["bar {label} {number} agg=sum", "bar {label} {number} by={label}"],
        then: "+ - zoom · Enter open rows",
    },
    PreviewCommand {
        names: &["addcol-aggregate"],
        params: &["aggs"],
        help: &[
            Param("aggs", "one or more aggregators, a new column each", Takes::Aggregator),
            Param("col", "column to aggregate (else the current one)", Takes::Number),
            Param("by", "columns whose values make the groups", Takes::Label),
            Param("order", "row order in a group; -col is descending", Takes::Axis),
            Param("name", "name of the new column", Takes::Free),
            Param("cast", "read a column as int, float or str: col:float", Takes::Free),
        ],
        examples: &[
            "addcol-aggregate sum col={number} by={label}",
            "addcol-aggregate delta col={number} order={axis}",
        ],
        then: "",
    },
];

/// The command named `name` whose result the panel previews.
fn live(name: &str) -> Option<&'static PreviewCommand> {
    PREVIEWS.iter().find(|c| c.names.contains(&name))
}

/// Whether the panel reports the errors of `text` and previews its result.
pub(super) fn is_live(text: &str) -> bool {
    live(text.split_whitespace().next().unwrap_or_default()).is_some()
}

/// The aggregators `cmd` takes, as its help lists them.
fn aggregators(cmd: &PreviewCommand) -> String {
    match cmd.names[0] {
        "pivot" => format!("{}, or a Lua aggregator", PIVOT_AGGS.join(", ")),
        "addcol-aggregate" => AGG_FAMILIES.into(),
        _ => {
            let names: Vec<_> = Agg::NAMED.iter().map(|a| a.name()).collect();
            format!("{}, p<n>", names.join(", "))
        }
    }
}

const PIVOT_AGGS: [&str; 7] = ["sum", "mean", "count", "min", "max", "first", "last"];

/// Whether `item` is the start of an aggregator `cmd` takes, and not one yet.
fn half_aggregator(cmd: &PreviewCommand, item: &str) -> bool {
    let starts = |n: &str| n.starts_with(item) && n != item;
    match cmd.names[0] {
        "pivot" => !PIVOT_AGGS.contains(&item) && PIVOT_AGGS.iter().any(|n| starts(n)),
        "addcol-aggregate" => {
            AddcolAgg::parse(item).is_err()
                && (item.ends_with(':') || AddcolAgg::named().any(|a| starts(&a.to_string())))
        }
        _ => Agg::parse(item).is_none() && Agg::NAMED.iter().any(|a| starts(&a.name())),
    }
}

/// A last word that only names a parameter, such as `by=` or its start `b`:
/// that parameter, and the text before the word.
fn half_named<'a>(
    cmd: &PreviewCommand,
    sig: &'static Signature,
    rest: &'a str,
) -> Option<(&'static str, &'a str)> {
    let (before, word) = rest.rsplit_once(' ').unwrap_or(("", rest));
    if word.is_empty() {
        return None;
    }
    let bound = bind_partial(sig, cmd.params, before).ok()?;
    let complete = cmd.params.iter().all(|p| !bound.list(p).is_empty());
    let named = (sig.named.iter().map(|(n, _)| *n)).filter(|n| bound.list(n).is_empty());
    match word.strip_suffix('=') {
        Some(name) => {
            let positional = cmd.params.iter().copied().filter(|p| bound.list(p).is_empty());
            named.chain(positional).find(|n| *n == name)
        }
        None if complete && !half_aggregator(cmd, word) => {
            named.into_iter().find(|n| n.starts_with(word))
        }
        None => None,
    }
    .map(|n| (n, before))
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

/// The help of a command with a preview. `next` gets the mark and its whole
/// list of candidates; a parameter in `rest` shows its value.
fn live_help(
    cmd: &PreviewCommand,
    sig: &Signature,
    table: &Table,
    rest: &str,
    next: Option<&str>,
) -> Help {
    // a last word still without its value (`by=`) hides none of the others
    let before = rest.rsplit_once(' ').map_or("", |(b, _)| b);
    let bound = bind_partial(sig, cmd.params, rest)
        .or_else(|_| bind_partial(sig, cmd.params, before))
        .unwrap_or_default();
    let used: Vec<&str> = (cmd.help.iter())
        .flat_map(|p| bound.list(p.0).iter().map(|i| column_item(p.0, i)))
        .collect();
    let params = cmd.help.iter().map(|Param(name, text, takes)| {
        let next = next == Some(*name);
        let given = bound.list(name);
        let text = match takes {
            _ if !next && !given.is_empty() => given.join(","),
            Takes::Aggregator if next => format!("{text}: {}", aggregators(cmd)),
            Takes::Aggregator | Takes::Free => text.to_string(),
            _ => format!("{text}: {}", table.list(*takes, &used, next)),
        };
        let name = match cmd.params.contains(name) {
            true => name.to_string(),
            false => format!("{name}="),
        };
        HelpParam { name, text, next }
    });
    Help {
        params: params.collect(),
        examples: cmd.examples.iter().filter_map(|e| table.fill(e)).collect(),
        then: cmd.then,
        columns: None,
        ..Help::of(sig, table)
    }
}

/// How far a live command's line has come.
enum Typed {
    /// `next` is the parameter to type, `error` what is wrong before it.
    Help { next: Option<&'static str>, error: Option<String> },
    /// Nothing is missing; `last` is the parameter typed last.
    Complete { last: Option<&'static str> },
}

/// Checks the arguments `rest` of `cmd` against the sheet's columns.
/// `bare`: the command runs without arguments here.
fn check(
    cmd: &'static PreviewCommand,
    sig: &'static Signature,
    rest: &str,
    table: &Table,
    bare: bool,
) -> Typed {
    let has = |c: &str| table.has(c);
    let (half, checked) = half_named(cmd, sig, rest).map_or((None, rest), |(p, b)| (Some(p), b));
    // S-85: the grammar first; a missing parameter is the next one to type
    let bound = match bind_partial(sig, cmd.params, checked) {
        Ok(b) => b,
        Err(e) => {
            let msg = match e {
                ExError::Bind { msg, .. } => msg,
                e => e.to_string(),
            };
            let word = checked.rsplit(' ').next().and_then(|w| w.split_once('='));
            let next = cmd.help.iter().map(|p| p.0).find(|p| word.is_some_and(|(n, _)| n == *p));
            return Typed::Help { next, error: Some(msg) };
        }
    };
    // The last item, with no blank or comma after it, that a name starts
    // with is half typed: not an error, and its parameter is next.
    let tokens = crate::exline::split_args_named(checked, sig.usage).unwrap_or_default();
    let open = half.is_none() && !checked.ends_with([' ', ',']) && !checked.is_empty();
    let last = tokens.last().and_then(|(name, _)| match name {
        Some(n) => cmd.help.iter().map(|p| p.0).find(|p| p == n),
        None => cmd.params.iter().rev().find(|p| !bound.list(p).is_empty()).copied(),
    });
    let column_param = |p: &str| {
        matches!(kind_of(sig, cmd.params, p), Some(Arg::Column | Arg::Columns)) && p != "cast"
    };
    let typing = last.filter(|p| {
        let Some(item) = bound.list(p).last().filter(|_| open) else { return false };
        match column_param(p) {
            true => {
                let c = column_item(p, item);
                !has(c) && table.names().any(|n| n.starts_with(c))
            }
            false => matches!(*p, "agg" | "aggs") && half_aggregator(cmd, item),
        }
    });
    for p in cmd.help.iter().map(|p| p.0).filter(|p| column_param(p)) {
        let items = bound.list(p);
        let n = items.len() - usize::from(typing == Some(p));
        if let Some(c) = items[..n].iter().map(|i| column_item(p, i)).find(|c| !has(c)) {
            return Typed::Help { next: Some(p), error: Some(format!("unknown column: {c}")) };
        }
    }
    let missing = || cmd.params.iter().copied().find(|p| bound.list(p).is_empty());
    match half.or(typing).or_else(|| missing().filter(|_| !bare)) {
        Some(p) => Typed::Help { next: Some(p), error: None },
        None => Typed::Complete { last },
    }
}

impl App {
    /// Keep the panel in step with the ex-line text (S-86).
    pub(super) fn refresh_command_preview(&mut self) {
        let text = match &self.prompt.input {
            Some((Prompt::Ex, line)) => line.text().to_string(),
            _ => {
                self.command_preview = None;
                return;
            }
        };
        let Some((name, typed)) = self.explained(&text) else {
            self.command_preview = None;
            return;
        };
        if self.command_preview.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        let Some((usage, about)) = self.command_about(&name) else {
            self.command_preview = None;
            return;
        };
        let Some(sig) = crate::exline::signature(&name) else {
            let help = Help::text(usage, &about);
            self.command_preview = Some(CommandPreview { text, cmd: name, help, body: None });
            return;
        };
        let table = self.help_table();
        let cmd = sig.names[0].to_string();
        let live = match live(&name) {
            Some(live) if typed => live,
            live => {
                let help = match live {
                    Some(c) => live_help(c, sig, &table, "", c.params.first().copied()),
                    None => Help::of(sig, &table),
                };
                self.command_preview = Some(CommandPreview { text, cmd, help, body: None });
                return;
            }
        };
        let rest = text.trim_start().split_once(' ').map_or("", |(_, rest)| rest);
        // `:bar` alone draws a frequency table; elsewhere it waits for `<x>`
        let bare = sig.names[0] == "bar"
            && rest.trim().is_empty()
            && matches!(self.sheets.active().origin, Origin::Freq { .. });
        let typed = check(live, sig, rest, &table, bare);
        let next = match &typed {
            Typed::Help { next, .. } => *next,
            Typed::Complete { last } => *last,
        };
        let help = live_help(live, sig, &table, rest, next);
        let body = match typed {
            Typed::Help { error, .. } => error.map(Err),
            Typed::Complete { .. } => match crate::exline::parse(&text).map(|mut v| v.pop()) {
                Ok(Some(action)) => {
                    self.spawn_preview(&text, action);
                    // the last result stays on screen until the job lands
                    self.command_preview.take().and_then(|p| p.body).filter(Result::is_ok)
                }
                Ok(None) => None,
                Err(e) => Some(Err(e.to_string())),
            },
        };
        self.command_preview = Some(CommandPreview { text, cmd, help, body });
    }

    /// The command the panel explains for the ex line `text`, and whether the
    /// line holds it: the one typed or taken from the menu, else the menu's
    /// first. Without the menu, a name that may be the start of a longer one
    /// waits for the blank after it, unless the panel previews its result.
    fn explained(&self, text: &str) -> Option<(String, bool)> {
        let text = text.trim_start();
        if let Some((name, _)) = text.split_once(' ') {
            return Some((name.into(), true));
        }
        let menu = self.prompt.completion.as_ref().filter(|m| m.start == 0);
        let known =
            (self.theme.command_menu || menu.is_some()) && self.command_about(text).is_some();
        if known || is_live(text) {
            return Some((text.into(), true));
        }
        let first = menu.filter(|m| m.auto)?.items.first()?;
        Some((first.text.clone(), false))
    }

    /// The active sheet's columns, the cursor's first among the numbers.
    fn help_table(&self) -> Table {
        let s = self.sheets.active();
        // the window is gone while a new one loads: the schema still knows
        let columns = match s.window() {
            Some(df) => {
                (df.columns().iter()).map(|c| (c.name().to_string(), c.dtype().clone())).collect()
            }
            None => s.view_plan().collect_schema().map_or_else(
                |_| Vec::new(),
                |sc| sc.iter().map(|(n, d)| (n.to_string(), d.clone())).collect(),
            ),
        };
        Table { columns, cursor: self.current_column_name().unwrap_or_default() }
    }

    /// Spawns the job that runs `action` on the sample.
    fn spawn_preview(&mut self, text: &str, action: Action) {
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
    }

    /// A finished preview job: shown when the ex line still holds its text.
    pub(super) fn on_command_preview(&mut self, text: String, result: Result<Box<Sheet>, String>) {
        if let Some(p) = self.command_preview.as_mut().filter(|p| p.text == text) {
            p.body = Some(result);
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
