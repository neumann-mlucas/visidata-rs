//! `:mksession` (S-29 C): the sheet stack as an ex script `:source` replays.
//!
//! One block per sheet, bottom first. A file sheet starts with `open`; a sheet
//! derived from the one below it starts with the command that derived it, run
//! on that sheet. Then its edits (plan steps), then its view: casts,
//! aggregators, filters, sort, hidden and key columns, column order, frozen columns,
//! selection, cursor. What has no ex form is a `#` comment saying so.

use std::path::{Path, PathBuf};

use polars::prelude::{DataType, TimeUnit};

use crate::action::Action;
use crate::sheet::{Derivation, Origin, PlanStep, Sheet, SortOrder};

/// Selections bigger than this are saved as a comment with their size.
// ponytail: ids inline in the script; a sidecar file if bigger ones matter.
const MAX_SELECTED: usize = 100_000;

/// How a session file starts. `:source` puts the options its `set` lines
/// change back after a file with this line; a script of the user's keeps them.
pub const HEADER: &str = "# vdrs session";

/// Where `:mksession` writes without a path: `$XDG_STATE_HOME/vdrs/session.vdrs`
/// (a temp dir under `cfg!(test)`).
pub fn default_path() -> PathBuf {
    crate::state_path("session.vdrs")
}

/// `p` absolute, so a session replays from any directory.
fn abs(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).display().to_string()
}

/// [`abs`] of a path or of the file in a loader's `file:part`.
fn abs_part(p: &str) -> String {
    match p.rsplit_once(':') {
        Some((file, part)) if !Path::new(p).exists() && Path::new(file).is_file() => {
            format!("{}:{part}", abs(Path::new(file)))
        }
        _ => abs(Path::new(p)),
    }
}

/// A line that starts a sheet: its file, and whether it's a `tail`.
pub fn root(line: &str) -> Option<(String, bool)> {
    let line = line.trim().trim_start_matches(':');
    match crate::exline::parse(line).ok()?.as_slice() {
        [Action::Open { path, .. }] => Some((path.clone(), false)),
        [Action::Tail { path, .. }] => Some((path.clone(), true)),
        _ => None,
    }
}

/// The file `vdrs -S` starts on: the first sheet's, when it's an `open`.
pub fn first_root(text: &str) -> Result<String, &'static str> {
    match text.lines().find_map(root) {
        Some((path, false)) => Ok(path),
        Some((_, true)) => Err("the first sheet is a tail: :source the session instead"),
        None => Err("no :open line, nothing to restore"),
    }
}

/// The options set before the first sheet's file: it was read with them.
pub fn first_options(text: &str) -> Vec<(String, String)> {
    let steps = text.lines().take_while(|l| root(l).is_none());
    steps
        .filter_map(|l| match crate::exline::parse(l.trim().trim_start_matches(':')).as_deref() {
            Ok([Action::SetOption { name, value: Some(v) }]) => Some((name.clone(), v.clone())),
            _ => None,
        })
        .collect()
}

/// Write the session for `sheets` (bottom first) to `path`; pasted cells and
/// added rows go to parquet files in `<path>.d/`.
pub fn save<'a>(sheets: impl Iterator<Item = &'a Sheet>, path: &Path) -> std::io::Result<()> {
    crate::write_atomic(path, script(sheets, Some(&data_dir(path))).as_bytes())
}

/// Where the session at `path` keeps its parquet files.
fn data_dir(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.d", path.display()))
}

/// Move the session at `path`, with its data, to `<path>.old`, so the save
/// on quit doesn't lose the one before it.
pub fn keep_old(path: &Path) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(()); // none yet
    };
    let old = PathBuf::from(format!("{}.old", path.display()));
    let (data, old_data) = (data_dir(path), data_dir(&old));
    if old_data.exists() {
        std::fs::remove_dir_all(&old_data)?;
    }
    if data.exists() {
        std::fs::rename(&data, &old_data)?;
    }
    // its `patch` lines name the data by path
    let dir = |d: &Path| format!("{}/", d.display());
    crate::write_atomic(&old, text.replace(&dir(&data), &dir(&old_data)).as_bytes())
}

/// The ex script for a stack of sheets, bottom first. `data`: where step
/// data goes (`None`: those steps are comments).
pub fn script<'a>(sheets: impl Iterator<Item = &'a Sheet>, data: Option<&Path>) -> String {
    let mut out = format!("{HEADER}: :source this file, or vdrs -S <file>\n");
    // the previous sheet, when its block was written (derived ones chain on it)
    let mut below: Option<&Sheet> = None;
    for (i, s) in sheets.enumerate() {
        out.push('\n');
        let mut b = Block { lines: Vec::new(), data: data.map(|d| (d.to_path_buf(), i)) };
        let started = match (&s.state.lineage, below) {
            // its first edit copied its rows into memory and dropped its
            // steps (S-45 A): its derivation replays without them
            (Some(_), _) if s.state.memory_base.is_some() => {
                b.note("an edited sheet made from another sheet; :save it and open the file");
                false
            }
            (Some(l), Some(f)) if dived_from(l, f) => b.dive(l),
            // the parent as it was: `dedupe_rows` gives these rows again. Else
            // they replay by row id, as `"` does.
            (Some(l), Some(p))
                if matches!(l.how, Derivation::Dedupe(_))
                    && l.parent.id == p.id
                    && same_state(&l.parent, p) =>
            {
                b.ex(Action::DedupeRows);
                true
            }
            (Some(l), Some(p)) if l.parent.id == p.id => {
                if !same_state(&l.parent, p) {
                    b.note(&format!(
                        "{} changed after this sheet was made from it; replay uses it as it is now",
                        p.name
                    ));
                }
                let started = b.derivation(&l.how, &l.parent);
                for (source, agg) in &l.added {
                    let column =
                        l.made.iter().find(|c| l.aggregated(c).as_ref() == Some(source)).cloned();
                    b.ex(Action::AddColAggr { agg: agg.clone(), column });
                }
                started
            }
            _ => b.root(s),
        };
        if !started {
            out += &b.lines.join("\n");
            out.push('\n');
            below = None;
            continue;
        }
        // a derived sheet starts with its own hidden columns (describe's
        // `sheet` and `type`), a GeoJSON file with its geometry (S-96): show
        // them before a step, cast or aggregator moves the cursor to one;
        // `view` hides the saved ones again
        if s.state.lineage.is_some() || s.source.geo.is_some() {
            b.ex(Action::UnhideAll);
        }
        b.steps(s);
        b.view(s);
        if s.state.on_stack.renamed {
            b.ex(Action::RenameSheet { name: s.name.clone() });
        }
        if s.state.on_stack.guarded {
            b.ex(Action::GuardSheet { on: true });
        }
        out += &b.lines.join("\n");
        out.push('\n');
        below = Some(s);
    }
    out
}

/// The parent's plan and view as the child saw them.
fn same_state(then: &Sheet, now: &Sheet) -> bool {
    let (a, b) = (&then.view, &now.view);
    then.state.steps == now.state.steps
        && a.sort == b.sort
        && a.filter == b.filter
        && a.filter_expr == b.filter_expr
        && a.type_casts == b.type_casts
        && a.hidden == b.hidden
        && a.keys == b.keys
        && a.order == b.order
        && a.fmtstrs == b.fmtstrs
        && a.enums == b.enums
}

/// A freq dive (`<CR>` on a frequency row) whose freq sheet is `below`.
fn dived_from(l: &crate::sheet::Lineage, below: &Sheet) -> bool {
    let (Derivation::Values { column, .. }, Some(fl)) = (&l.how, &below.state.lineage) else {
        return false;
    };
    matches!(&fl.how, Derivation::Freq { columns, .. } if columns == std::slice::from_ref(column))
        && fl.parent.id == l.parent.id
}

struct Block {
    lines: Vec<String>,
    /// Folder for step data, and this sheet's index in the stack.
    data: Option<(PathBuf, usize)>,
}

impl Block {
    /// The freq sheet's rows holding `values` selected, then dived into.
    fn dive(&mut self, l: &crate::sheet::Lineage) -> bool {
        let Derivation::Values { column, key, values, except } = &l.how else {
            return false;
        };
        let dive = match except {
            true => Action::DiveExcept { selected: true },
            false => Action::SubmitSelected,
        };
        if let crate::sheet::DiveKey::Bin { n, .. } = key {
            // a bin's row id is its index (labels may repeat); the null bin's is `n`
            let n = *n as u64;
            self.select(
                values.iter().map(|v| v.as_deref().and_then(|i| i.parse().ok()).unwrap_or(n)),
            );
            self.ex(dive);
            return true;
        }
        let c = crate::duckdb::ident(column);
        let texts: Vec<String> = values.iter().flatten().map(|v| crate::duckdb::lit(v)).collect();
        let mut terms = Vec::new();
        if !texts.is_empty() {
            terms.push(format!("CAST({c} AS VARCHAR) IN ({})", texts.join(", ")));
        }
        if values.iter().any(Option::is_none) {
            terms.push(format!("{c} IS NULL"));
        }
        self.ex(Action::UnselectAll);
        self.ex(Action::SelectExpr { expr: terms.join(" OR "), unselect: false });
        self.ex(dive);
        true
    }

    /// `df` to `<data>/<sheet>-<n>.parquet`; its path, or why not.
    fn sidecar(&mut self, n: usize, df: &polars::prelude::DataFrame) -> Result<String, String> {
        let Some((dir, sheet)) = &self.data else {
            return Err("no session file".into());
        };
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{sheet}-{n}.parquet"));
        crate::sheet::save_frame(df.clone(), &path)?;
        Ok(path.display().to_string())
    }

    fn ex(&mut self, a: Action) {
        match a.to_ex() {
            Some(ex) => self.lines.push(ex),
            None => self.note(&format!("{a:?} has no ex form")),
        }
    }

    fn note(&mut self, why: &str) {
        self.lines.push(format!("# not saved: {why}"));
    }

    fn col(&mut self, name: &str) {
        self.ex(Action::SetCursor { row: 1, column: Some(name.to_string()) });
    }

    fn select(&mut self, ids: impl Iterator<Item = u64>) {
        self.ex(Action::UnselectAll);
        let ids: Vec<u64> = ids.collect();
        if !ids.is_empty() {
            self.ex(Action::SelectIds { ids });
        }
    }

    /// A sheet read from a file; false: it can't be reopened.
    fn root(&mut self, s: &Sheet) -> bool {
        // a Lua loader runs again on the file the user opened, not on what it wrote
        let path = match s.source.via_loader {
            true => Some(abs_part(&s.source.display_name)),
            false => s.source.path.as_deref().map(abs),
        };
        match (&s.origin, path) {
            (Origin::File | Origin::Parts { .. }, Some(path)) => {
                // the load options it was read with (S-43 A, S-65 §3.1), and
                // its colour columns (S-38 D); defaults again after
                let mut read = s.source.read.changed();
                if s.source.xlsx_meta {
                    read.push(("xlsx_meta_columns", "true".into()));
                }
                let set = |name: &str, v: &str| Action::SetOption {
                    name: name.into(),
                    value: Some(v.into()),
                };
                for (name, v) in &read {
                    self.ex(set(name, v));
                }
                self.ex(Action::Open { path, format: None });
                for (name, _) in &read {
                    let default = crate::options::find(name).map_or("", |o| o.default);
                    self.ex(set(name, default));
                }
                true
            }
            (Origin::Tail { path, follow }, _) => {
                self.ex(Action::Tail { path: abs(path), follow: *follow });
                true
            }
            (o, _) => {
                self.note(&format!(
                    "{} ({} sheet, not made from the sheet above)",
                    s.name,
                    o.name()
                ));
                false
            }
        }
    }

    /// The command that made a sheet from the one above; false: none.
    fn derivation(&mut self, how: &Derivation, parent: &Sheet) -> bool {
        let file = |s: &Sheet| match (&s.origin, &s.source.path) {
            (Origin::File, Some(p)) if s.state.steps.is_empty() => Some(abs(p)),
            _ => None,
        };
        match how {
            Derivation::Copy => self.ex(Action::DupSheet),
            // the parent's keys, as `W` (ponytail: keys changed since `gF` regroup)
            Derivation::Freq { columns, .. } if columns.len() > 1 => self.ex(Action::FreqKeys),
            Derivation::Freq { columns, bins } => {
                let column = columns.first().map_or("", String::as_str);
                // the options this `F` ran under (S-38 A): a number column bins or not
                let set =
                    |name: &str, v: String| Action::SetOption { name: name.into(), value: Some(v) };
                match bins {
                    Some(b) => {
                        self.ex(set("numeric_binning", "true".into()));
                        let hist_bins = match b {
                            crate::sheet::Binning::Ranges { n, .. } => n,
                            crate::sheet::Binning::Values { hist_bins } => hist_bins,
                        };
                        self.ex(set("histogram_bins", hist_bins.to_string()));
                    }
                    None if crate::sheet::is_number_column(parent, column) => {
                        self.ex(set("numeric_binning", "false".into()))
                    }
                    None => {}
                }
                self.col(column);
                self.ex(Action::OpenFreqTable);
            }
            Derivation::Rids(ids) | Derivation::Dedupe(ids) => {
                self.select(ids.iter());
                self.ex(Action::DupSelected);
            }
            Derivation::Sql { query, others } if others.is_empty() => {
                self.ex(Action::Sql { query: query.clone() })
            }
            Derivation::Join { right, keys, right_keys, how }
                if file(right).is_some() && right_keys == keys =>
            {
                self.ex(Action::Join {
                    source: file(right).unwrap_or_default(),
                    keys: keys.clone(),
                    how: how.clone(),
                })
            }
            Derivation::MeltRegex { regex, .. } => {
                self.ex(Action::MeltRegex { regex: regex.clone() })
            }
            Derivation::Unpivot { on, index } => {
                self.ex(Action::Unpivot { on: on.clone(), index: index.clone() })
            }
            Derivation::Pivot { index, on, values, agg } => self.ex(Action::Pivot {
                index: index.clone(),
                on: on.clone(),
                values: values.clone(),
                agg: agg.clone(),
            }),
            Derivation::PivotCount { on, .. } => {
                self.col(on);
                self.ex(Action::PivotCurrent);
            }
            Derivation::Describe { aggs } => {
                // the option this `I` ran under (S-76)
                self.ex(Action::SetOption {
                    name: "describe_aggrs".into(),
                    value: Some(aggs.join(" ")),
                });
                self.ex(Action::Describe);
            }
            Derivation::Transpose => self.ex(Action::Transpose),
            Derivation::Corr => self.ex(Action::Corr),
            Derivation::Unfurl { column, empty } => {
                // the option this `zM` ran under (S-42 C)
                self.ex(Action::SetOption {
                    name: "unfurl_empty".into(),
                    value: Some(empty.to_string()),
                });
                self.col(column);
                self.ex(Action::UnfurlCol);
            }
            Derivation::Diff { other, keys } if file(other).is_some() => {
                self.ex(Action::Diff { path: file(other).unwrap_or_default(), keys: keys.clone() })
            }
            Derivation::Values { .. } => {
                // a dive right above its freq sheet is saved (`Block::dive`);
                // ponytail: one whose freq sheet was closed isn't; save its value
                // filter as a plain filter if someone needs that back
                self.note("a sheet opened from a frequency row (<CR>)");
                return false;
            }
            _ => {
                self.note("a sheet made from another sheet or an edited file");
                return false;
            }
        }
        true
    }

    fn steps(&mut self, s: &Sheet) {
        for (n, step) in s.state.steps.iter().enumerate() {
            match step {
                PlanStep::Rename { old, new } => {
                    self.col(old);
                    self.ex(Action::RenameCol { new_name: new.clone() });
                }
                PlanStep::Currency { column, .. } => {
                    self.col(column);
                    self.ex(Action::TypeCastCurrency);
                }
                PlanStep::Decimal { column, .. } => {
                    self.col(column);
                    self.ex(Action::TypeCastDecimal);
                }
                PlanStep::Derive { name, expr, .. } => {
                    self.ex(Action::Derive { name: name.clone(), expr: expr.clone() })
                }
                PlanStep::Json { column, .. } => {
                    self.col(column);
                    self.ex(Action::TypeCastJson);
                }
                // an edit of no rows (an empty filter): replayed without a
                // selection it would change every row
                PlanStep::SetCol { rids, .. }
                | PlanStep::SetExpr { rids, .. }
                | PlanStep::Replace { rids: Some(rids), .. }
                | PlanStep::DeleteRows { rids }
                    if rids.is_empty() => {}
                PlanStep::SetCol { column, value, rids, .. } => {
                    self.select(rids.iter().copied());
                    self.col(column);
                    self.ex(Action::SetCol { value: value.clone().unwrap_or_default() });
                }
                PlanStep::SetExpr { column, expr, rids, .. } => {
                    self.select(rids.iter().copied());
                    self.col(column);
                    self.ex(Action::SetExpr { expr: expr.clone() });
                }
                PlanStep::Replace { column, pattern, replacement, all, rids } => {
                    self.select(rids.iter().flat_map(|r| r.iter().copied()));
                    self.col(column);
                    self.ex(Action::Substitute {
                        pattern: pattern.clone(),
                        replacement: replacement.clone(),
                        all: *all,
                    });
                }
                PlanStep::DeleteRows { rids } => {
                    self.select(rids.iter().copied());
                    self.ex(Action::DeleteSelected);
                }
                PlanStep::SetCells { column, patch } => match self.sidecar(n, patch) {
                    Ok(path) => self.ex(Action::Patch { column: Some(column.clone()), path }),
                    Err(e) => self.note(&format!("{} cells in {column} ({e})", patch.height())),
                },
                // ponytail: restored as a snapshot; the live link (A4) is lost. Replay
                // `:lookup` on the source sheet when it's still open, if anyone misses the link
                PlanStep::Lookup { name, key, table, .. } => match self.sidecar(n, table) {
                    Ok(path) => self.ex(Action::Lookup {
                        source: path,
                        key: key.clone(),
                        their_key: "__k".into(),
                        cols: vec![("__v".into(), name.clone())],
                    }),
                    Err(e) => self.note(&format!("lookup {name} ({e})")),
                },
                PlanStep::AddRows { rows } => match self.sidecar(n, rows) {
                    Ok(path) => self.ex(Action::Patch { column: None, path }),
                    Err(e) => self.note(&format!("{} added rows ({e})", rows.height())),
                },
                PlanStep::Capture { column, pattern, .. } => {
                    self.col(column);
                    self.ex(Action::Capture { pattern: pattern.clone() });
                }
                PlanStep::Split { column, pattern, max, .. } => {
                    self.ex(Action::SetOption {
                        name: "regex_maxsplit".into(),
                        value: Some(max.to_string()),
                    });
                    self.col(column);
                    self.ex(Action::AddColSplit { pattern: pattern.clone() });
                }
                PlanStep::GroupAgg { agg, col, by, order, casts, name } => {
                    use crate::sheet::columns::AGG_CASTS;
                    let name_of = |dt| AGG_CASTS.iter().find(|(_, t)| t == dt).map(|(n, _)| *n);
                    let casts: Vec<(String, String)> = (casts.iter())
                        .filter_map(|(c, dt)| Some((c.clone(), name_of(dt)?.to_string())))
                        .collect();
                    // the explicit form: the replay reads nothing from the sheet
                    self.ex(Action::AddColAggregate {
                        aggs: vec![agg.clone()],
                        params: crate::sheet::AggParams {
                            col: Some(col.clone()),
                            by: (!by.is_empty()).then(|| by.clone()),
                            order: (!order.is_empty()).then(|| order.clone()),
                            name: Some(name.clone()),
                            casts: (!casts.is_empty()).then_some(casts),
                        },
                    });
                }
                PlanStep::Expand { column, fields, .. } => {
                    self.col(column);
                    let depth = fields.iter().map(|(p, _)| p.len()).max().unwrap_or(1);
                    self.ex(Action::ExpandCol { depth });
                }
            }
        }
    }

    fn view(&mut self, s: &Sheet) {
        let v = &s.view;
        for (column, type_cast) in &v.type_casts {
            let dtype = &type_cast.dtype;
            let cast = match &type_cast.parse {
                Some(crate::sheet::TextParse::Si) => Some(Action::TypeCastFloatSi),
                Some(crate::sheet::TextParse::Date(f)) => {
                    Some(Action::TypeCastCustomDate { fmt: f.clone() })
                }
                None => None,
            };
            if let Some(cast) = cast {
                self.col(column);
                self.ex(cast);
                continue;
            }
            let cast = match dtype {
                DataType::Int64 => Action::TypeCastInt,
                DataType::Float64 => Action::TypeCastFloat,
                DataType::String => Action::TypeCastString,
                // the type picked, not picked again from the replay's rows
                DataType::Date => Action::TypeCastDateAs { time: false },
                DataType::Datetime(TimeUnit::Microseconds, None) => {
                    Action::TypeCastDateAs { time: true }
                }
                // the loaded datetime type: `@` keeps it
                DataType::Datetime(..) => Action::TypeCastDate,
                dt if *dt == crate::sheet::LEN_CAST => Action::TypeCastLen,
                other => {
                    self.note(&format!("{column} as {other}"));
                    continue;
                }
            };
            self.col(column);
            self.ex(cast);
        }
        for (column, agg) in &v.aggregators {
            self.col(column);
            self.ex(Action::AggregateCol { names: agg.clone() });
        }
        for (column, d) in &v.precision {
            self.col(column);
            self.ex(Action::SetPrecision { digits: Some(*d) });
        }
        for (column, fmt) in &v.fmtstrs {
            self.col(column);
            self.ex(Action::SetFmtstr { fmt: fmt.clone() });
        }
        for (column, map) in &v.enums {
            self.col(column);
            self.ex(Action::SetFormatEnum { map: map.clone() });
        }
        if let Some(f) = &v.filter {
            self.ex(Action::SetFilter { column: f.column.clone(), regex: f.regex.clone() });
        }
        if let Some(e) = &v.filter_expr {
            self.ex(Action::SetFilterExpr { expr: Some(e.clone()) });
        }
        for r in &v.validations {
            self.ex(Action::Validate { column: r.column.clone(), pred: Some(r.pred.clone()) });
        }
        for f in &v.formats {
            self.ex(Action::Color {
                column: f.column.clone(),
                pred: f.pred.clone(),
                style: f.style.clone(),
            });
        }
        // the range is computed again when the session loads
        for r in &v.scales {
            let column = r.column.clone();
            self.ex(match &r.colors {
                Some(c) => Action::Scale { column, colors: Some(c.clone()) },
                None => Action::DataBar { column },
            });
        }
        for k in &v.sort {
            self.ex(Action::SetSort {
                column: k.column.clone(),
                descending: k.order == SortOrder::Desc,
            });
        }
        // `key_col` toggles, and a derived sheet starts with its own keys
        // (freq, pivot): clear them, then set the saved ones.
        if !v.keys.is_empty() || s.state.lineage.is_some() {
            self.ex(Action::UnkeyAll);
        }
        for k in &v.keys {
            self.col(k);
            self.ex(Action::KeyCol);
        }
        // replayed steps place new columns at the replay's cursor: say where
        // each goes (`:order` keeps unnamed columns where they are)
        if !v.order.is_empty() || !s.state.steps.is_empty() {
            let columns = match v.order.is_empty() {
                true => Vec::new(),
                false => s.display_order(),
            };
            self.ex(Action::Order { columns });
        }
        for h in &v.hidden {
            self.ex(Action::HideNamed { column: h.clone() });
        }
        let visible: Vec<String> = s
            .view_plan()
            .collect_schema()
            .map(|sc| sc.iter_names().map(|n| n.to_string()).collect())
            .unwrap_or_default();
        if let Some(c) = v.frozen_left.checked_sub(1).and_then(|i| visible.get(i)) {
            self.col(c);
            self.ex(Action::FreezeColumn);
        }
        if v.selected.len() > MAX_SELECTED {
            self.note(&format!("{} selected rows (over {MAX_SELECTED})", v.selected.len()));
        } else if !v.selected.is_empty() || !s.state.steps.is_empty() {
            self.select(v.selected.iter());
        }
        self.ex(Action::SetCursor {
            row: v.window_offset + v.row_cursor as u64 + 1,
            column: visible.get(v.col_cursor).cloned(),
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn first_root_is_the_first_sheet_line() {
        use super::first_root;
        assert_eq!(
            first_root("# s\nset header 0\n:open /a.csv\n:set skip 1\n:tail /b.log\n"),
            Ok("/a.csv".into())
        );
        assert_eq!(
            super::first_options("# s\nset header 0\n:open /a.csv\n:set skip 1\n"),
            [("header".to_string(), "0".to_string())]
        );
        assert!(first_root(":tail /b.log\n:open /a.csv\n").is_err());
        assert!(first_root(":sort -x\n").is_err());
    }
}
