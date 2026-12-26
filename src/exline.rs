//! Ex-line parser. `:cmd arg1 arg2 …` → one or more Actions.

use crate::action::{Action, Effect, PlotArg, PlotCmd};

pub(crate) mod args;
mod history;
mod range;
mod signatures;

pub use history::History;
pub use range::{Addr, Rows, ranged, ranged_text};
pub use signatures::{Arg, SIGNATURES, Signature, TYPES, signature};
pub(crate) use signatures::{signature_of, usage_of};

#[derive(Debug, thiserror::Error)]
pub enum ExError {
    #[error("usage: {0}")]
    Usage(&'static str),
    #[error("unknown command: :{0}")]
    Unknown(String),
    #[error("empty command")]
    Empty,
    #[error(":{0} takes no arguments")]
    NoArgs(String),
    /// An argument that breaks the S-85 grammar (`args::bind`).
    #[error("{msg} (usage: {usage})")]
    Bind { msg: String, usage: &'static str },
}

pub fn parse(input: &str) -> Result<Vec<Action>, ExError> {
    let input = input.trim().strip_prefix(':').unwrap_or(input.trim()).trim();
    if input.is_empty() {
        return Err(ExError::Empty);
    }
    if let Some(a) = substitute(input) {
        return a.map(|a| vec![a]);
    }
    let (cmd, rest) = match input.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (input, ""),
    };
    // `:42` → row 42, as in vim.
    if cmd.bytes().all(|b| b.is_ascii_digit()) && rest.is_empty() {
        let row: usize = cmd.parse().map_err(|_| ExError::Unknown(cmd.to_string()))?;
        return Ok(vec![
            Action::GotoTop,
            Action::CursorDown { count: Some(row.saturating_sub(1)) },
        ]);
    }
    command(cmd, rest).map(|a| vec![a])
}

/// The join types matched on key columns.
pub(crate) const KEYED_JOINS: &[&str] = &["inner", "left", "full", "merge", "extend", "diff"];
/// The join types that stack rows, without keys.
pub(crate) const KEYLESS_JOINS: &[&str] = &["append", "concat"];

/// `:addcol-shell`'s optional `delay=<seconds>`, in milliseconds, and the
/// command after it.
fn shell_delay(line: &str) -> Result<(u64, &str), ExError> {
    let usage = usage_of("addcol-shell");
    let Some(rest) = line.strip_prefix("delay=") else { return Ok((0, line)) };
    let (secs, command) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let secs: f64 = secs.parse().ok().filter(|s| (0.0..=3600.0).contains(s)).ok_or_else(|| {
        ExError::Bind { msg: "delay: a number of seconds, 3600 at most".into(), usage }
    })?;
    match command.trim_start() {
        "" => Err(ExError::Usage(usage)),
        command => Ok(((secs * 1000.0).round() as u64, command)),
    }
}

/// The action of `:cmd rest`, `rest` trimmed.
fn command(cmd: &str, rest: &str) -> Result<Action, ExError> {
    use Action::*;
    let usage = ExError::Usage;
    // the rest of the line, verbatim; `usage` when there is none
    let need = |u: &'static str| if rest.is_empty() { Err(usage(u)) } else { Ok(rest.to_string()) };
    let opt = || (!rest.is_empty()).then(|| rest.to_string());
    // a file argument: stdin can't be reopened in the TUI
    let file = |p: &String, u: &'static str| if p == "-" { Err(usage(u)) } else { Ok(p.clone()) };
    Ok(match cmd {
        "q" | "quit" => PopSheet,
        "q!" => ForcePopSheet,
        "qa" => Quit,
        "qa!" | "quit!" => ForceQuit,
        // empty = null
        "edit" => EditCell { value: unquote(rest) },
        "filter" => {
            const USAGE: &str = usage_of("filter");
            let (column, pat) = first_arg(rest, USAGE)?;
            if column.is_empty() || pat.is_empty() {
                return Err(usage(USAGE));
            }
            SetFilter { column, regex: pat.to_string() }
        }
        "unfilter" | "clear-filter" => ClearFilter,
        "sort" => {
            const USAGE: &str = usage_of("sort");
            let arg = one_arg(rest, USAGE)?;
            let (descending, col) = match arg.strip_prefix('-') {
                Some(c) => (true, c),
                None => (false, arg.strip_prefix('+').unwrap_or(&arg)),
            };
            if col.is_empty() {
                return Err(usage(USAGE));
            }
            SetSort { column: col.to_string(), descending }
        }
        "unsort" | "clear-sort" => ClearSort,
        "freeze" => FreezeColumn,
        "freeze-col" => FreezeCol,
        "unfreeze" => UnfreezeAll,
        "ls" | "sheets" => OpenSheetSwitcher,
        "pivot" if rest.is_empty() => return Err(usage(usage_of("pivot"))),
        "pivot" => {
            const PIVOT: &Signature = signature_of("pivot");
            let b = args::bind(PIVOT, PIVOT_ARGS, rest)?;
            Pivot {
                index: b.list("index").to_vec(),
                on: b.one("on").unwrap_or_default().to_string(),
                values: b.one("values").unwrap_or_default().to_string(),
                agg: b.one("agg").unwrap_or("sum").to_string(),
            }
        }
        "tail" => match split_args(rest, usage_of("tail"))?.as_slice() {
            [p, more @ ..] => Tail {
                path: file(p, ":tail needs a file; stdin can't be reopened in the TUI")?,
                follow: [p].into_iter().chain(more).any(|p| p == "--follow" || p == "-f"),
            },
            [] => return Err(usage(usage_of("tail"))),
        },
        "diff" => match split_args(rest, usage_of("diff"))?.as_slice() {
            [p, more @ ..] => Diff {
                path: file(p, ":diff needs a file; stdin can't be reopened in the TUI")?,
                keys: more.first().map(|s| comma_list(s)).unwrap_or_default(),
            },
            [] => return Err(usage(usage_of("diff"))),
        },
        "melt" if rest.is_empty() => Melt,
        "unpivot" if rest.is_empty() => return Err(usage(usage_of("melt"))),
        "unpivot" | "melt" => {
            const MELT: &Signature = signature_of("melt");
            let b = args::bind(MELT, &["on"], rest)?;
            Unpivot { on: b.list("on").to_vec(), index: b.list("index").to_vec() }
        }
        "melt-regex" if rest.is_empty() => StartMeltRegexInput,
        "melt-regex" => MeltRegex { regex: rest.to_string() },
        "hide" if rest.is_empty() => HideCol,
        "hide" => HideNamed { column: one_arg(rest, usage_of("hide"))? },
        "unhide" | "unhide-cols" => UnhideAll,
        "key" => KeyCol,
        "unkey" => UnkeyAll,
        "rename" => {
            need(usage_of("rename"))?;
            RenameCol { new_name: unquote(rest) }
        }
        "jump-sheet" => match unquote(rest) {
            name if name.is_empty() => return Err(usage(usage_of(cmd))),
            name => JumpSheetNamed { name },
        },
        "rename-sheet" => match unquote(rest) {
            name if name.trim().is_empty() => return Err(usage(usage_of(cmd))),
            name => RenameSheet { name },
        },
        "type" if rest.trim_start().starts_with("customdate ") => {
            let fmt = rest.trim_start()["customdate ".len()..].trim();
            if fmt.is_empty() {
                return Err(usage(usage_of("type")));
            }
            TypeCastCustomDate { fmt: fmt.to_string() }
        }
        "type" => match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["int"] => TypeCastInt,
            ["float"] => TypeCastFloat,
            ["string" | "str"] => TypeCastString,
            ["date"] => TypeCastDate,
            ["datetime"] => TypeCastDateAs { time: true },
            ["date-only"] => TypeCastDateAs { time: false },
            ["currency"] => TypeCastCurrency,
            ["decimal"] => TypeCastDecimal,
            ["json"] => TypeCastJson,
            ["len"] => TypeCastLen,
            ["any"] => TypeAny,
            ["floatsi"] => TypeCastFloatSi,
            _ => {
                return Err(usage(usage_of("type")));
            }
        },
        // Persist current sheet. Writer picked by extension; `.csv/.tsv/.parquet/
        // .ipc/.arrow/.jsonl/.ndjson` supported. Overwrites existing files.
        "save" | "w" | "write" => {
            need(usage_of("save"))?;
            Save { path: unquote(rest) }
        }
        "save-col" | "save-col-keys" => {
            need(usage_of(cmd))?;
            SaveCols { path: unquote(rest), keys: cmd == "save-col-keys" }
        }
        "join-cols" => JoinCols,
        "save-all" => match unquote(rest) {
            p if p.is_empty() => return Err(usage(usage_of("save-all"))),
            path => SaveAll { path },
        },
        "copy-row" | "copy-selected" if !rest.is_empty() => {
            CopyFiles { selected: cmd == "copy-selected", dir: unquote(rest) }
        }
        "sysedit-selected" if !rest.is_empty() => {
            let format = rest.trim_start_matches('.').to_ascii_lowercase();
            if !crate::sheet::EDIT_FORMATS.contains(&format.as_str()) {
                return Err(usage(usage_of("sysedit-selected")));
            }
            SysEditRows { format }
        }
        "save-selected" => match unquote(rest) {
            p if p.is_empty() => return Err(usage(usage_of("save-selected"))),
            path => SaveSelected { path },
        },
        "type-customdate-selected" => {
            need(usage_of("type-customdate-selected"))?;
            TypeCustomDateSelected { fmt: rest.to_string() }
        }
        "addcol-rank-sheet" => AddColRankSheet,
        "addcol-source" => AddColSource,
        "open-syspaste" => OpenSysPaste {
            format: match unquote(rest) {
                f if f.is_empty() => "tsv".into(), // VisiData's default
                f => f,
            },
        },
        "addcol-aggregate" if rest.is_empty() => return Err(usage(usage_of(cmd))),
        "addcol-aggregate" => {
            const SIG: &Signature = signature_of("addcol-aggregate");
            let b = args::bind(SIG, &["aggs"], rest)?;
            let bad = |msg: String| ExError::Bind { msg, usage: SIG.usage };
            let list = |n: &str| (!b.list(n).is_empty()).then(|| b.list(n).to_vec());
            let order = list("order").map(|items| {
                (items.into_iter())
                    // one sign, as `:sort` takes it: `+-x` is column `-x`
                    .map(|i| {
                        let (c, desc) = match (i.strip_prefix('-'), i.strip_prefix('+')) {
                            (Some(c), _) => (c, true),
                            (_, Some(c)) => (c, false),
                            _ => (i.as_str(), false),
                        };
                        match c.is_empty() {
                            true => Err(bad("empty item in order".into())),
                            false => Ok((c.to_string(), desc)),
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            let casts = list("cast").map(|items| {
                (items.into_iter())
                    .map(|i| match i.rsplit_once(':') {
                        Some((c, t)) if !c.is_empty() => Ok((c.to_string(), t.to_string())),
                        _ => Err(bad(format!("cast {i}: <col>:int|float|str"))),
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            AddColAggregate {
                aggs: b.list("aggs").to_vec(),
                params: crate::sheet::AggParams {
                    col: b.one("col").map(String::from),
                    by: list("by"),
                    order: order.transpose()?,
                    name: b.one("name").map(String::from),
                    casts: casts.transpose()?,
                },
            }
        }
        "join-all" | "join-sheets-cols" => {
            let how = match rest {
                how if KEYED_JOINS.contains(&how) || KEYLESS_JOINS.contains(&how) => how.into(),
                "outer" => "left".into(),
                _ => return Err(usage(usage_of(cmd))),
            };
            match cmd {
                "join-all" => JoinAll { how },
                _ => JoinSheetsCols { how },
            }
        }
        "join" => {
            const USAGE: &str = usage_of("join");
            let a = split_args(rest, USAGE)?;
            let (source, keys, how) = match a.as_slice() {
                [s, k, h] => (s.clone(), comma_list(k), h.clone()),
                [s, h] if KEYLESS_JOINS.contains(&h.as_str()) => (s.clone(), Vec::new(), h.clone()),
                [s, k] => (s.clone(), comma_list(k), "inner".to_string()),
                [s] => (s.clone(), Vec::new(), "append".to_string()), // append needs no keys
                _ => return Err(usage(USAGE)),
            };
            // VisiData's name
            let how = if how == "outer" { "left".to_string() } else { how };
            let keyless = KEYLESS_JOINS.contains(&how.as_str());
            if !KEYED_JOINS.contains(&how.as_str()) && !keyless || (keys.is_empty() && !keyless) {
                return Err(usage(USAGE));
            }
            Join { source, keys, how }
        }
        "lookup" => {
            const USAGE: &str = usage_of("lookup");
            let [source, key, cols] =
                split_args(rest, USAGE)?.try_into().map_err(|_| usage(USAGE))?;
            let pair = |s: &str| match s.split_once('=') {
                Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
                None => (s.trim().to_string(), s.trim().to_string()),
            };
            let (key, their_key) = pair(&key);
            let cols: Vec<(String, String)> =
                comma_list(&cols).iter().map(|c| pair(c)).map(|(name, col)| (col, name)).collect();
            if key.is_empty()
                || their_key.is_empty()
                || cols.is_empty()
                || cols.iter().any(|(c, n)| c.is_empty() || n.is_empty())
            {
                return Err(usage(USAGE));
            }
            Lookup { source, key, their_key, cols }
        }
        "derive" => {
            const USAGE: &str = usage_of("derive");
            let (name, expr) = rest.split_once('=').ok_or(usage(USAGE))?;
            let (name, expr) = (unquote(name), expr.trim().to_string());
            if name.is_empty() || expr.is_empty() {
                return Err(usage(USAGE));
            }
            Derive { name, expr }
        }
        "sql" => Sql { query: need(usage_of("sql"))? },
        "exec-sql" => ExecSql { sql: need(usage_of("exec-sql"))? },
        "export" => {
            need(usage_of("export"))?;
            Export { path: unquote(rest) }
        }
        "setcol" => {
            need(usage_of("setcol"))?;
            SetCol { value: unquote(rest) }
        }
        "addcol-shell" => {
            let line = need(usage_of("addcol-shell"))?;
            let (delay_ms, command) = shell_delay(&line)?;
            AddColShell { command: command.to_string(), delay_ms }
        }
        "setexpr" => SetExpr { expr: need(usage_of("setexpr"))? },
        "setcell-expr" => SetCellExpr { expr: need(usage_of("setcell-expr"))? },
        "setcol-fake" => SetColFake { kind: need(usage_of("setcol-fake"))? },
        "fake-mask" => FakeMask { kind: need(usage_of("fake-mask"))? },
        "filter-expr" => SetFilterExpr { expr: opt() },
        "color" => {
            const USAGE: &str = usage_of("color");
            let (column, rest) = first_arg(rest, USAGE)?;
            let (pred, style) = rest.rsplit_once(char::is_whitespace).ok_or(usage(USAGE))?;
            Color {
                column: (column != "*").then_some(column),
                pred: pred.trim().to_string(),
                style: style.to_string(),
            }
        }
        "trust" => match rest {
            "" => Trust { arg: None },
            a @ ("view" | "off") => Trust { arg: Some(a.to_string()) },
            _ => return Err(usage(usage_of("trust"))),
        },
        "validate" => {
            let (column, pred) = first_arg(rest, usage_of("validate"))?;
            Validate { column, pred: (!pred.is_empty()).then(|| pred.to_string()) }
        }
        "scale" => {
            const USAGE: &str = usage_of("scale");
            match split_args(rest, USAGE)?.as_slice() {
                [c] => Scale { column: c.clone(), colors: None },
                [c, lo, hi] => Scale { column: c.clone(), colors: Some((lo.clone(), hi.clone())) },
                _ => return Err(usage(USAGE)),
            }
        }
        "databar" => DataBar { column: one_arg(rest, usage_of("databar"))? },
        "help" => HelpCommands,
        // vim's `:d` / `:y`; with a range, its rows (S-26 B)
        "d" | "delete" => DeleteRow,
        "y" | "yank" => CopyRow,
        // the vim profile's `"` is a register prefix; its rows sheet is here (V3)
        "dupsel" => DupSelected,
        "nocolor" => NoColor { column: (!rest.is_empty()).then(|| unquote(rest)) },
        "color-cell-from-col" | "color-row-from-col" => ColorFromCol {
            row: cmd == "color-row-from-col",
            from: match unquote(rest) {
                c if c.is_empty() => return Err(usage(usage_of(cmd))),
                c => c,
            },
        },
        "select" | "unselect" => {
            SelectExpr { expr: need(usage_of("select"))?, unselect: cmd == "unselect" }
        }
        "uniform" | "hide-uniform" => HideUniform,
        "dup" => DupSheet,
        "macros" => MacroSheet,
        "memo-cell" if !rest.is_empty() => MemoCell { name: rest.to_string() },
        "options" => OptionsSheet,
        "plan" => TogglePlanPanel,
        "sidebar" if rest.is_empty() => ToggleSidebar,
        "sidebar" => ShowSidebar {
            page: crate::action::SidebarPage::parse(rest).ok_or(usage(usage_of("sidebar")))?,
        },
        "describe" => Describe,
        "undo" => Undo,
        "redo" => Redo,
        "earlier" | "later" => {
            let n: i64 = match rest {
                "" => 1,
                n => n.parse().ok().filter(|n| *n > 0).ok_or(usage(usage_of("earlier")))?,
            };
            TimeWalk { n: if cmd == "later" { -n } else { n } }
        }
        "undotree" | "undo-tree" => OpenUndoTree,
        "open-dir-parent" => OpenDirParent,
        "go-row-number" => match rest.trim().parse() {
            Ok(n) => GoRow { n },
            Err(_) => return Err(usage(usage_of("go-row-number"))),
        },
        "select-random" | "select-around-n" | "random-rows" => {
            let n = rest.trim().parse().map_err(|_| usage(usage_of(cmd)))?;
            match cmd {
                "select-random" => SelectRandom { n },
                "random-rows" => RandomRows { n },
                _ => SelectAround { n },
            }
        }
        "addcol-bulk" | "addcol-incr-step" | "setcol-incr-step" | "addcol-window" => {
            let ask = match cmd {
                "addcol-bulk" => crate::action::NumberAsk::AddColsBulk,
                "addcol-incr-step" => crate::action::NumberAsk::AddColIncrStep,
                "addcol-window" => crate::action::NumberAsk::AddColWindow,
                _ => crate::action::NumberAsk::SetColIncrStep,
            };
            ask.action(rest).map_err(|_| usage(usage_of(cmd)))?
        }
        "addcol-aggr" => match split_args(rest, usage_of("addcol-aggr"))?.as_slice() {
            [agg, column @ ..] if column.len() <= 1 => {
                AddColAggr { agg: agg.clone(), column: column.first().cloned() }
            }
            _ => return Err(usage(usage_of("addcol-aggr"))),
        },
        "open" | "o" => match split_args(rest, usage_of("open"))?.as_slice() {
            [p, f @ ..] if p != "-" && f.len() <= 1 => {
                Open { path: p.clone(), format: f.first().cloned() }
            }
            _ => return Err(usage(":open <path> [format] (a file; not stdin)")),
        },
        "source" | "so" => match split_args(rest, usage_of("source"))?.as_slice() {
            [p] => Source { path: p.clone() },
            _ => return Err(usage(usage_of("source"))),
        },
        "select-ids" => match comma_list(rest).iter().map(|i| i.parse()).collect() {
            Ok(ids) if !Vec::is_empty(&ids) => SelectIds { ids },
            _ => return Err(usage(usage_of("select-ids"))),
        },
        "patch" => {
            const USAGE: &str = usage_of("patch");
            match split_args(rest, USAGE)?.as_slice() {
                [k, c, p] if k == "cells" => Patch { column: Some(c.clone()), path: p.clone() },
                [k, p] if k == "rows" => Patch { column: None, path: p.clone() },
                _ => return Err(usage(USAGE)),
            }
        }
        "expand" => match rest.parse() {
            Ok(depth) => ExpandCol { depth },
            Err(_) if rest.is_empty() => ExpandCol { depth: 1 },
            Err(_) => return Err(usage(usage_of("expand"))),
        },
        "contract" => match rest.parse() {
            Ok(depth) => ContractCol { depth },
            Err(_) if rest.is_empty() => ContractCol { depth: 1 },
            Err(_) => return Err(usage(usage_of("contract"))),
        },
        "hits" => Hits { needle: need(usage_of("hits"))? },
        "stats" => CopyStats,
        "bin" => {
            const USAGE: &str = usage_of("bin");
            let edges = split_args(rest, USAGE)?;
            let nums: Option<Vec<f64>> = edges.iter().map(|e| e.parse().ok()).collect();
            let ok = match (edges.as_slice(), nums) {
                ([], _) => true,
                ([n], _) => n.parse::<usize>().is_ok_and(|n| (1..=1000).contains(&n)),
                (_, Some(v)) => {
                    v.iter().all(|x| x.is_finite()) && v.windows(2).all(|w| w[0] < w[1])
                }
                _ => false,
            };
            if !ok {
                return Err(usage(USAGE));
            }
            Bin { edges }
        }
        "plot" | "line" | "map" if rest.is_empty() => return Err(usage(usage_of(cmd))),
        "plot" | "line" => {
            const PLOT: &Signature = signature_of("plot");
            const LINE: &Signature = signature_of("line");
            let b = chart_args(if cmd == "plot" { PLOT } else { LINE }, &["x", "y"], rest)?;
            let (x, ys) = (b.one("x").unwrap_or_default().to_string(), b.list("y").to_vec());
            let (by, top) =
                (b.list("by").to_vec(), b.number("top").unwrap_or(crate::sheet::TOP_GROUPS));
            match cmd {
                "plot" => Plot { x, ys, by, top },
                _ => Line { x, ys, by, top },
            }
        }
        "map" => {
            const MAP: &Signature = signature_of("map");
            let b = args::bind(MAP, &["lon", "lat"], rest)?;
            Map {
                lon: b.one("lon").unwrap_or_default().to_string(),
                lat: b.one("lat").unwrap_or_default().to_string(),
                by: b.list("by").to_vec(),
            }
        }
        "bar" if !rest.is_empty() => {
            const BAR: &Signature = signature_of("bar");
            let b = chart_args(BAR, &["x", "y"], rest)?;
            BarColumns {
                label: b.one("x").unwrap_or_default().to_string(),
                values: b.list("y").to_vec(),
                agg: b.one("agg").map(String::from),
                by: b.list("by").to_vec(),
                top: b.number("top").unwrap_or(crate::sheet::TOP_GROUPS),
            }
        }
        "addcol" => match split_args(rest, usage_of("addcol"))?.as_slice() {
            [name] => AddCol { name: name.clone() },
            _ => return Err(usage(usage_of("addcol"))),
        },
        "order" => Order { columns: split_args(rest, usage_of("order"))? },
        "width" | "widths" => match rest.parse::<u16>() {
            Ok(width) if width > 0 => SetWidth { width, all: cmd == "widths" },
            _ if cmd == "widths" => return Err(usage(usage_of("widths"))),
            _ => return Err(usage(usage_of("width"))),
        },
        "height" => match rest.parse::<u16>() {
            Ok(height) if height > 0 => SetRowHeight { height },
            _ => return Err(usage(usage_of("height"))),
        },
        c if let Some(what) = PlotArg::from_name(c) => {
            OnPlot(PlotCmd::Set { what, text: rest.to_string() })
        }
        "precision" => match rest {
            "" => SetPrecision { digits: None },
            n => match n.parse::<u8>() {
                Ok(d) if d <= 15 => SetPrecision { digits: Some(d) },
                _ => return Err(usage(usage_of("precision"))),
            },
        },
        "set" => match rest.split_once(' ') {
            _ if rest.is_empty() => return Err(usage(usage_of("set"))),
            Some((name, value)) => {
                // `""` is no text: an option back to empty
                let value = Some(value.trim()).filter(|v| *v != "\"\"").unwrap_or_default();
                SetOption { name: name.into(), value: Some(value.into()) }
            }
            None => SetOption { name: rest.into(), value: None },
        },
        "fmtstr" => SetFmtstr { fmt: rest.to_string() },
        "setcol-format-enum" => SetFormatEnum { map: rest.to_string() },
        "capture" => Capture { pattern: need(usage_of("capture"))? },
        "addcol-split" => AddColSplit { pattern: need(usage_of("addcol-split"))? },
        "note" => SetNote { text: rest.to_string() },
        "save-cmdlog" => SaveCommandLog { path: unquote(&need(usage_of("save-cmdlog"))?) },
        "mksession" => MkSession { path: (!rest.is_empty()).then(|| unquote(rest)) },
        "aggregate" => AggregateCol { names: need(usage_of("aggregate"))? },
        "cursor" => {
            const USAGE: &str = usage_of("cursor");
            let a = split_args(rest, USAGE)?;
            match a.first().and_then(|r| r.parse().ok()).filter(|r| *r > 0) {
                Some(row) if a.len() <= 2 => SetCursor { row, column: a.get(1).cloned() },
                _ => return Err(usage(USAGE)),
            }
        }
        // VisiData's `join-selected-full`, `join-sheets-all-full`
        other
            if let Some(how) = (other.strip_prefix("join-selected-"))
                .or_else(|| other.strip_prefix("join-sheets-all-"))
                && rest.is_empty() =>
        {
            return command("join-all", how);
        }
        // VisiData's `join-cols-full`
        other
            if let Some(how) = other.strip_prefix("join-cols-")
                && rest.is_empty() =>
        {
            return command("join-sheets-cols", how);
        }
        // Any named action: `:select-all`, `:dedupe_rows`.
        other => match Action::from_name(other).filter(|a| a.effect() != Effect::Input) {
            // `:cursor-down 3` = `3j`, `:slide-right 3` = `3L` (S-19 macros record
            // counts this way).
            Some(
                a @ (CursorDown { .. }
                | CursorUp { .. }
                | CursorLeft { .. }
                | CursorRight { .. }
                | SlideCol { by: -1 | 1 }),
            ) if rest.parse::<usize>().is_ok() => a.with_count(rest.parse().ok()),
            Some(_) if !rest.is_empty() => return Err(ExError::NoArgs(other.to_string())),
            Some(a) => a,
            None => return Err(ExError::Unknown(other.to_string())),
        },
    })
}

/// `s/pattern/replacement/flags` with any punctuation delimiter (S-28).
/// `\<delim>` is the delimiter itself; `\1` in the replacement is `${1}`.
fn substitute(input: &str) -> Option<Result<Action, ExError>> {
    const USAGE: &str = ":s/pattern/replacement/[g][i]";
    let rest = input.strip_prefix('s')?;
    let d = rest.chars().next().filter(|c| c.is_ascii_punctuation() && !"-_\\\"'".contains(*c))?;
    let mut parts = vec![String::new()];
    let mut chars = rest[d.len_utf8()..].chars().peekable();
    while let Some(c) = chars.next() {
        if c == d && parts.len() < 3 {
            parts.push(String::new());
            continue;
        }
        let cur = parts.last_mut()?;
        match c {
            '\\' if chars.peek() == Some(&d) => {
                cur.push(d);
                chars.next();
            }
            '\\' => {
                cur.push(c);
                cur.extend(chars.next());
            }
            c => cur.push(c),
        }
    }
    let (pattern, replacement, flags) = match parts.as_slice() {
        [p] => (p.clone(), String::new(), String::new()),
        [p, r] => (p.clone(), r.clone(), String::new()),
        [p, r, f] => (p.clone(), r.clone(), f.clone()),
        _ => return Some(Err(ExError::Usage(USAGE))),
    };
    if pattern.is_empty() || !flags.chars().all(|f| matches!(f, 'g' | 'i')) {
        return Some(Err(ExError::Usage(USAGE)));
    }
    let pattern = match flags.contains('i') {
        true => format!("(?i){pattern}"),
        false => pattern,
    };
    Some(Ok(Action::Substitute {
        pattern,
        replacement: vim_backrefs(&replacement, false),
        all: flags.contains('g'),
    }))
}

/// `\1` → `${1}`, `\\` → `\` (vim / VisiData replacements) → regex crate
/// syntax. `:s` also takes the crate's `$1` (S-28), so a `$` stays, except
/// right before `\N`; `dollar_literal` (the VisiData `*` prompt, Python's
/// `re.sub`): every `$` is literal.
pub fn vim_backrefs(r: &str, dollar_literal: bool) -> String {
    let mut out = String::new();
    let cs: Vec<char> = r.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let next = cs.get(i + 1).copied();
        match (cs[i], next) {
            ('\\', Some(n)) if n.is_ascii_digit() => {
                out.push_str(&format!("${{{n}}}"));
                i += 1;
            }
            ('\\', Some('\\')) => {
                out.push('\\');
                i += 1;
            }
            ('$', _)
                if dollar_literal
                    || (next == Some('\\') && cs.get(i + 2).is_some_and(char::is_ascii_digit)) =>
            {
                out.push_str("$$")
            }
            (c, _) => out.push(c),
        }
        i += 1;
    }
    out
}

/// Built-in ex command names (aliases included), for completion.
pub fn commands() -> impl Iterator<Item = &'static str> {
    SIGNATURES.iter().flat_map(|s| s.names.iter().copied())
}

/// Every command name `:` accepts: built-ins, then named actions (kebab-case).
pub fn command_names() -> Vec<String> {
    let actions = (Action::NAMED.iter().chain(Action::LONGNAMES))
        .filter(|(_, a)| a.effect() != Effect::Input)
        .map(|(n, _)| n.replace('_', "-"));
    commands().map(String::from).chain(actions).collect()
}

/// Shell-like split: whitespace separates, `"..."` / `'...'` group (quotes
/// removed), backslash escapes the next char outside single quotes.
pub(crate) fn split_args(s: &str, usage: &'static str) -> Result<Vec<String>, ExError> {
    let tokens = split_args_named(s, usage)?;
    Ok(tokens.into_iter().map(|(name, v)| name.map_or(v.clone(), |n| format!("{n}={v}"))).collect())
}

/// [`split_args`], with each token's parameter name split off (S-85): the
/// name is set when the raw token starts with an unquoted `[A-Za-z_]+=`, and
/// the value is the rest with its quotes removed. `"by=x"` has no name.
pub(crate) fn split_args_named(
    s: &str,
    usage: &'static str,
) -> Result<Vec<(Option<String>, String)>, ExError> {
    let mut out = Vec::new();
    let mut cur: Option<(Option<String>, String)> = None;
    let mut chars = s.char_indices();
    let mut quote: Option<char> = None;
    fn value(cur: &mut Option<(Option<String>, String)>) -> &mut String {
        &mut cur.get_or_insert_default().1
    }
    while let Some((i, c)) = chars.next() {
        if cur.is_none()
            && quote.is_none()
            && let Some(name) = arg_name(&s[i..])
        {
            cur = Some((Some(name.to_string()), String::new()));
            chars.nth(name.len() - 1); // the rest of the name, then `=`
            continue;
        }
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => value(&mut cur).push(c),
            (_, '\\') => {
                let (_, next) = chars.next().ok_or(ExError::Usage(usage))?;
                value(&mut cur).push(next);
            }
            (Some(_), c) => value(&mut cur).push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                value(&mut cur); // `""` is an empty argument
            }
            (None, c) if c.is_whitespace() => out.extend(cur.take()),
            (None, c) => value(&mut cur).push(c),
        }
    }
    if quote.is_some() {
        return Err(ExError::Usage(usage)); // unterminated quote
    }
    out.extend(cur);
    Ok(out)
}

/// The parameter name that the raw token `raw` starts with: letters and `_`,
/// then `=` (S-85). A bare token with one reads back as a named argument.
pub(crate) fn arg_name(raw: &str) -> Option<&str> {
    let end = raw.find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))?;
    (end > 0 && raw[end..].starts_with('=')).then(|| &raw[..end])
}

/// The positional parameters of `:pivot` (S-85).
pub(crate) const PIVOT_ARGS: &[&str] = &["index", "on", "values"];

/// [`args::bind`] for `:plot`, `:line` and `:bar`: `top=` needs `by=`.
fn chart_args(
    sig: &'static Signature,
    positional: &[&'static str],
    rest: &str,
) -> Result<args::Bound, ExError> {
    let b = args::bind(sig, positional, rest)?;
    if b.number("top").is_some() && b.list("by").is_empty() {
        return Err(ExError::Bind { msg: "top needs by".into(), usage: sig.usage });
    }
    Ok(b)
}

/// First quote-aware argument plus the raw, trimmed remainder (kept verbatim so
/// regexes keep their backslashes).
fn first_arg<'a>(s: &'a str, usage: &'static str) -> Result<(String, &'a str), ExError> {
    let s = s.trim_start();
    let end = match s.chars().next() {
        Some(q @ ('"' | '\'')) => closing_quote(&s[1..], q).ok_or(ExError::Usage(usage))? + 2,
        _ => s.find(char::is_whitespace).unwrap_or(s.len()),
    };
    let first = split_args(&s[..end], usage)?.pop().unwrap_or_default();
    Ok((first, s[end..].trim()))
}

/// Byte index in `s` of the quote `q` that closes an argument opened by `q`:
/// inside `"..."` a backslash escapes the next char, as in `split_args`.
fn closing_quote(s: &str, q: char) -> Option<usize> {
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' if q == '"' => {
                chars.next();
            }
            c if c == q => return Some(i),
            _ => {}
        }
    }
    None
}

/// Exactly one (possibly quoted) argument.
fn one_arg(s: &str, usage: &'static str) -> Result<String, ExError> {
    match split_args(s, usage)?.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(ExError::Usage(usage)),
    }
}

/// Whole remainder as one value: quotes stripped when it's a single quoted arg.
fn unquote(s: &str) -> String {
    match split_args(s, "") {
        Ok(a) if a.len() == 1 => a[0].clone(),
        _ => s.trim().to_string(),
    }
}

fn comma_list(s: &str) -> Vec<String> {
    s.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect()
}

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;
