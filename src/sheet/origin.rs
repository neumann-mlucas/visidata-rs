//! What made a sheet: `Origin`, and for derived sheets the parent snapshot and `Derivation`.

use super::*;

/// A snapshot of the parent at derivation time, so later edits to the parent
/// don't change what `:export` rebuilds.
#[derive(Clone)]
pub struct Lineage {
    pub parent: Sheet,
    pub how: Derivation,
    /// A pivot's own columns, as it made them: its computed cells are these
    /// less its keys (columns added after take edits). Empty otherwise.
    pub made: Vec<String>,
    /// A pivot's columns added with `:addcol-aggr` (S-101): the parent's
    /// column and the aggregator. `made` and `rows` hold them too.
    pub added: Vec<(String, columns::Agg)>,
    /// The derived rows before this sheet's own steps (`Sheet::step_schemas`).
    pub rows: LazyFrame,
}

impl Lineage {
    /// The sheets this one was made from, as they were: the parent first.
    pub fn sources(&self) -> impl Iterator<Item = &Sheet> {
        let others = match &self.how {
            Derivation::Join { right, .. } => std::slice::from_ref(&**right),
            Derivation::Diff { other, .. } => std::slice::from_ref(&**other),
            Derivation::Sql { others, .. } => others,
            _ => &[],
        };
        std::iter::once(&self.parent).chain(others)
    }

    /// The parent's column that the pivot column `column` aggregates; `None`
    /// for a key, a column the pivot did not make, and other sheets.
    pub fn aggregated(&self, column: &str) -> Option<String> {
        if !self.made.iter().any(|c| c == column) {
            return None;
        }
        let of = |(c, a): &&(String, columns::Agg)| columns::agg_name(c, *a) == column;
        if let Some((c, _)) = self.added.iter().find(of) {
            return Some(c.clone());
        }
        match &self.how {
            Derivation::Pivot { index, values, .. } if !index.iter().any(|k| k == column) => {
                Some(values.clone())
            }
            Derivation::PivotCount { keys, on, aggs } if !keys.iter().any(|k| k == column) => {
                let prefixes = reshape::pivot_prefixes(aggs);
                let longest = (aggs.iter().zip(&prefixes))
                    .filter(|(_, p)| column.starts_with(p.as_str()))
                    .max_by_key(|(_, p)| p.len());
                Some(longest.map_or(on, |((c, _), _)| c).clone())
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub enum Derivation {
    Copy,
    /// `F` (one column) or `gF` (the key columns, S-52). `bins`:
    /// `numeric_binning` (S-35 C1) of the one column, fixed when `F` ran.
    Freq {
        columns: Vec<String>,
        bins: Option<Binning>,
    },
    /// Rows by [`ROW_ID`] of the parent's base plan (`"`).
    Rids(super::Selection),
    /// `dedupe-rows`: as [`Self::Rids`], the rows it kept.
    Dedupe(super::Selection),
    /// Rows whose `column`'s `key`, as text, is one of `values` (freq dive;
    /// None = null). `except`: the rows whose key is none of them
    /// (`dive-except`, S-46 B).
    Values {
        column: String,
        key: DiveKey,
        values: Vec<Option<String>>,
        except: bool,
    },
    /// `others`: the `s<id>` sheets the query names.
    Sql {
        query: String,
        others: Vec<Sheet>,
    },
    Join {
        right: Box<Sheet>,
        keys: Vec<String>,
        /// `keys` as `right` names them, pair by pair (S-101).
        right_keys: Vec<String>,
        how: JoinHow,
    },
    Unpivot {
        on: Vec<String>,
        index: Vec<String>,
    },
    /// `gM`: [`super::MeltGroups`] of the parent's columns.
    MeltRegex {
        regex: String,
        index: Vec<String>,
    },
    Pivot {
        index: Vec<String>,
        on: String,
        values: String,
        agg: String,
    },
    /// `W`: row counts of `keys` × `on`, or the `aggs` (column, aggregator)
    /// per value (S-35 B).
    PivotCount {
        keys: Vec<String>,
        on: String,
        aggs: Vec<(String, columns::Agg)>,
    },
    /// `I`; `aggs`: `describe_aggrs` when it ran (S-76).
    Describe {
        aggs: Vec<columns::Agg>,
    },
    /// `T` (VisiData transpose): columns as rows.
    Transpose,
    /// `:corr` (S-76).
    Corr,
    /// `zM`: a row per item of `column` (S-22); `empty`: `unfurl_empty`.
    Unfurl {
        column: String,
        empty: bool,
    },
    /// Row diff against `other` on `keys`.
    Diff {
        other: Box<Sheet>,
        keys: Vec<String>,
    },
}

impl Derivation {
    /// The parent's columns this derivation names one by one: it reads them
    /// even when they are hidden ([`Sheet::view_plan_keeping`]). Key columns
    /// don't count: a hidden key is no key, as VisiData's `keyCols`.
    pub fn reads(&self) -> Vec<String> {
        match self {
            Derivation::Freq { columns, .. } => columns.clone(),
            Derivation::Values { column, .. } => vec![column.clone()],
            Derivation::Pivot { index, on, values, .. } => {
                index.iter().chain([on, values]).cloned().collect()
            }
            _ => Vec::new(),
        }
    }
}

/// How `F` groups a numeric column under `numeric_binning` (S-35 C1,
/// VisiData `PivotSheet.groupRows`).
#[derive(Clone, Debug, PartialEq)]
pub enum Binning {
    /// `n` equal ranges from `min`, `width` wide: a value's bin is
    /// `⌊(v − min) / width⌋`, clamped to the first and last. Every bin is a
    /// row, its row id in the freq sheet's base plan; the null bin's is `n`.
    Ranges { min: f64, width: f64, n: usize },
    /// One bin per distinct value, ascending: ints with fewer values than
    /// bins, or a single value. `hist_bins`: the `histogram_bins` that chose it.
    Values { hist_bins: usize },
}

impl Binning {
    /// Bin index of `c` (Int64; null for null and NaN), for [`Binning::Ranges`].
    /// The width is a value per row: the in-memory engine of Polars turns a
    /// division by a constant into a product with its inverse. That puts a
    /// value on an edge into the bin below, unlike DuckDB and VisiData.
    pub fn index(min: f64, width: f64, n: usize, c: &str) -> Expr {
        ((col(c).cast(DataType::Float64) - lit(min))
            / (lit(width) * col(c).is_not_null().cast(DataType::Float64)))
        .floor()
        .clip(lit(0.0), lit((n - 1) as f64))
        .cast(DataType::Int64)
    }

    /// VisiData's labels for [`Binning::Ranges`]: `lo - hi`, two decimals.
    pub fn labels(min: f64, width: f64, n: usize) -> Vec<String> {
        (0..n)
            .map(|i| {
                let lo = min + width * i as f64;
                format!("{lo:.2} - {:.2}", lo + width)
            })
            .collect()
    }

    /// SQL for the label of `column`'s bin, for [`Binning::Ranges`]; the bin
    /// is [`Binning::index`]'s: ⌊(x − min) / width⌋ within 0 … n−1, with the
    /// same width per row.
    ///
    /// A balanced CASE tree picks the label: a flat arm per bin plans in
    /// quadratic time (1000 bins took minutes), and a list of the labels is
    /// built for every row (1M rows by 1000 bins ran out of memory).
    pub fn label_sql(column: &str, min: f64, width: f64, n: usize) -> String {
        let x = bin_value(column);
        let i = format!(
            "least(greatest(floor(({x} - {}) / ({} * CAST({} IS NOT NULL AS DOUBLE))), 0), {})",
            bin_bound(min),
            bin_bound(width),
            crate::duckdb::ident(column),
            n - 1
        );
        let labels: Vec<String> =
            Self::labels(min, width, n).iter().map(|l| crate::duckdb::lit(l)).collect();
        format!("CASE WHEN {x} - {x} = 0 THEN {} END", label_tree(&i, &labels, 0))
    }

    /// SQL for the label of `column`'s range between two of `edges` (two or
    /// more, ascending). Labels have two decimals, as [`Binning::labels`], or
    /// as many as an edge needs: `:bin 0.001 0.002` keeps its edges apart.
    pub fn edge_label_sql(column: &str, edges: &[f64]) -> String {
        let x = bin_value(column);
        let places = (edges.iter())
            .map(|v| v.to_string().split_once('.').map_or(0, |(_, f)| f.len()))
            .fold(2, usize::max)
            .min(15);
        let arms: String = (edges.windows(2).enumerate())
            .map(|(k, w)| {
                let (lo, hi) = (w[0], w[1]);
                let below = if k + 2 == edges.len() { "<=" } else { "<" };
                let label = crate::duckdb::lit(&format!("{lo:.places$} - {hi:.places$}"));
                format!(
                    " WHEN {x} >= {} AND {x} {below} {} THEN {label}",
                    bin_bound(lo),
                    bin_bound(hi)
                )
            })
            .collect();
        format!("CASE{arms} END")
    }
}

/// A label of [`Binning::labels`] or `:bin`; group 1 is its lower bound.
pub(crate) const RANGE_LABEL: &str = r"^(-?[0-9]+(?:\.[0-9]+)?) - -?[0-9]+(?:\.[0-9]+)?$";

/// `column` as a number, in the SQL of `:bin`.
fn bin_value(column: &str) -> String {
    format!("TRY_CAST({} AS DOUBLE)", crate::duckdb::ident(column))
}

/// A bound in the SQL of `:bin`: `1e300` and `inf` aren't SQL literals; text
/// casts read both.
fn bin_bound(v: f64) -> String {
    format!("CAST('{v:?}' AS DOUBLE)")
}

/// SQL that picks `labels[i]` for the bin index `i` (from `first`): a CASE
/// tree that halves the range at each level, so it is ⌈log₂ n⌉ deep.
fn label_tree(i: &str, labels: &[String], first: usize) -> String {
    match labels {
        [one] => one.clone(),
        _ => {
            let (low, high) = labels.split_at(labels.len() / 2);
            let mid = first + low.len();
            format!(
                "CASE WHEN {i} < {mid} THEN {} ELSE {} END",
                label_tree(i, low, first),
                label_tree(i, high, mid)
            )
        }
    }
}

/// Whether the SQL `expr` of a derived column is what `:bin` writes
/// ([`Binning::label_sql`], [`Binning::edge_label_sql`]): the column, the
/// bounds and the count read from it give the same text again. A CASE typed by
/// hand is text, whatever its results look like. A single bin has one label,
/// so its order doesn't matter.
#[expect(clippy::unwrap_used, reason = "literal patterns")]
fn gives_range_labels(expr: &str) -> bool {
    use regex::Regex;
    use std::sync::LazyLock;
    static COLUMN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^CASE WHEN TRY_CAST\("((?:[^"]|"")*)" AS DOUBLE\) (-|>=) "#).unwrap()
    });
    static BOUND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"CAST\('([^']*)' AS DOUBLE\)").unwrap());
    static LAST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r", 0\), ([0-9]+)\)").unwrap());
    static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(RANGE_LABEL).unwrap());
    let Some(head) = COLUMN.captures(expr) else { return false };
    let column = head[1].replace("\"\"", "\"");
    // its name could read as a bound
    let rest = expr.replace(&crate::duckdb::ident(&column), "");
    let mut bounds = BOUND.captures_iter(&rest).map_while(|c| c[1].parse::<f64>().ok());
    if &head[2] == "-" {
        let (Some(min), Some(width)) = (bounds.next(), bounds.next()) else { return false };
        let last = LAST.captures(&rest).and_then(|c| c[1].parse::<usize>().ok());
        // each bin has its label in `expr`: a bigger count can't be right
        let Some(n) = last.filter(|n| *n < expr.len()).map(|n| n + 1) else { return false };
        return Binning::labels(min, width, n).iter().all(|l| LABEL.is_match(l))
            && Binning::label_sql(&column, min, width, n) == expr;
    }
    // each arm has its two edges
    let bounds: Vec<f64> = bounds.collect();
    let edges: Vec<f64> = bounds.iter().step_by(2).chain(bounds.last()).copied().collect();
    edges.len() > 1
        // no digits in `inf`: such a label has no lower or upper bound to read
        && edges.iter().all(|e| e.is_finite())
        && Binning::edge_label_sql(&column, &edges) == expr
}

impl Sheet {
    /// `column` holds range labels (`2.00 - 4.00`): the bins of `F`, a `:bin`
    /// column, or either one on a sheet made from theirs. The labels are
    /// text, and a sort orders them by lower bound.
    pub(crate) fn has_range_labels(&self, column: &str) -> bool {
        let mut column = column;
        for step in self.state.steps.iter().rev() {
            match step {
                PlanStep::Rename { old, new } if new == column => column = old,
                PlanStep::Derive { name, expr, .. } if name == column => {
                    return gives_range_labels(expr);
                }
                _ => {}
            }
        }
        let Some(l) = self.state.lineage.as_deref() else { return false };
        match &l.how {
            Derivation::Freq { columns, bins } if columns.iter().any(|c| c == column) => {
                matches!(bins, Some(Binning::Ranges { .. })) || l.parent.has_range_labels(column)
            }
            Derivation::Copy
            | Derivation::Rids(_)
            | Derivation::Dedupe(_)
            | Derivation::Values { .. } => l.parent.has_range_labels(column),
            _ => false,
        }
    }
}

/// What a freq dive compares to its picked values: what the freq sheet
/// grouped `column` by.
#[derive(Clone, Debug, PartialEq)]
pub enum DiveKey {
    Value,
    /// The text a date `fmtstr` shows (S-35 C2).
    Fmt(String),
    /// The text a number format shows (S-36 B, K3): its fmtstr.
    Num(String),
    /// The [`Binning::Ranges`] bin index.
    Bin {
        min: f64,
        width: f64,
        n: usize,
    },
}

impl DiveKey {
    /// `column`'s key, as text. `float`: the column holds floats, whose
    /// `-0.0` groups with `0.0` (as in VisiData) and so matches as `0.0`.
    pub fn expr(&self, column: &str, float: bool) -> Expr {
        let e = match self {
            // not `x + 0.0`: the optimizer drops it
            DiveKey::Value if float => {
                when(col(column).eq(lit(0.0))).then(lit(0.0)).otherwise(col(column))
            }
            DiveKey::Value => col(column),
            DiveKey::Fmt(f) => col(column).dt().strftime(f),
            DiveKey::Num(f) => match crate::numfmt::NumFmt::parse(f) {
                Ok(n) => n.text_expr(col(column)),
                Err(_) => col(column),
            },
            DiveKey::Bin { min, width, n } => Binning::index(*min, *width, *n, column),
        };
        super::text_expr(e)
    }
}

/// Row-diff flags: set on each side before the join, so a null here means the
/// row is missing on that side (null data cells can't be mistaken for it).
pub const DIFF_LEFT: &str = "__vdrs_left";
pub const DIFF_RIGHT: &str = "__vdrs_right";

/// How a plot sheet draws its bins (S-71).
#[derive(Debug, Clone, PartialEq)]
pub enum PlotStyle {
    /// `:plot`: each bin's min and max per y.
    Points,
    /// `:line`: a line through each bin's mean, a bar from its min to max.
    Line,
    /// `:map`: x is longitude, the one y latitude, over the coastlines.
    Map,
    /// `.` `g.` on a GeoJSON sheet (S-96): x is the geometry column, the
    /// shapes are in [`PlotView::shapes`].
    Shapes,
}

impl PlotStyle {
    /// The command that draws this style; it names the job and its errors.
    pub fn cmd(&self) -> &'static str {
        match self {
            Self::Points => "plot",
            Self::Line => "line",
            Self::Map | Self::Shapes => "map",
        }
    }
}

/// The part of the command log a log sheet shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogScope {
    /// The sheet and the sheets it was made from.
    Sheet,
    /// The sheet alone.
    SheetOnly,
    /// Every sheet.
    All,
}

#[derive(Debug, Clone)]
pub enum Origin {
    File,
    /// `F` or `gF`: rows of `parent` counted by `columns`.
    Freq {
        parent: SheetId,
        columns: Vec<String>,
    },
    Pivot {
        parent: SheetId,
    },
    Unpivot {
        parent: SheetId,
    },
    /// `zM` (S-22): a row per item of `parent`'s list / struct column.
    Unfurl {
        parent: SheetId,
    },
    /// `S`, the open sheets; `all`: `gS`, the quit ones too.
    SheetSwitcher {
        all: bool,
    },
    /// `:undotree` of sheet `parent`; `Enter` makes a state current there.
    UndoTree {
        parent: SheetId,
    },
    /// `C` / `gC` (S-25 P3): row `i` is column `cols[i].1` of sheet `cols[i].0`.
    /// `all`: `gC`, which lists every sheet, even if only one is open.
    Columns {
        all: bool,
        cols: Arc<[(SheetId, String)]>,
    },
    Diff {
        left: SheetId,
    },
    /// Tail of a growing file. On each tail tick the plan is rebuilt via `scan_*`.
    Tail {
        path: std::path::PathBuf,
        follow: bool,
    },
    /// `:hits` (S-28 B): a row per search hit in `parent`; `<CR>` goes there.
    Hits {
        parent: SheetId,
    },
    /// `:bar` (S-23 C2, S-71 §4): a bar per row, `label` and one bar
    /// per `values` column (more than one: grouped bars).
    Bars {
        parent: SheetId,
        label: String,
        values: Vec<String>,
        /// The `values` that hold the groups past `top`: drawn dim.
        rest: Vec<String>,
        horizontal: bool,
    },
    /// `:plot`, `:line`, `:map` (S-23 C1, S-71): `parent`'s view binned by
    /// `x`; drawn as a chart. `by`: a color per group of those columns'
    /// values, `top` groups at most (S-71 §3, S-77 §4, S-85).
    Plot {
        parent: SheetId,
        x: String,
        ys: Vec<String>,
        by: Vec<String>,
        top: u32,
        style: PlotStyle,
    },
    /// Rows selected in parent (VisiData `"`).
    Selected {
        parent: SheetId,
    },
    /// `:sql` result over `parent` (registered as `self`).
    Sql {
        parent: SheetId,
    },
    /// `I`: per-column stats of `parent`.
    Describe {
        parent: SheetId,
    },
    /// `vd.push_sheet` from a Lua binding run on `parent`.
    Lua {
        parent: SheetId,
    },
    /// A text listing vdrs made: `z<C-h>` bindings, `:jumps`.
    Listing,
    /// `gm` (S-36 E): a row per macro binding; `d`/`e` mark, `z<C-s>` commits.
    Macros,
    /// `O` (S-37 P0c): a row per option; `e` sets, `z<C-s>` saves.
    Options,
    /// `Alt+Shift+M` (S-101): a row per memo; `e` sets, `d` removes.
    Memos,
    /// `D` (S-103): the commands that ran on sheet `of`, or on all.
    CommandLog {
        of: SheetId,
        scope: LogScope,
    },
    /// `g"` / `:dup`: copy of `parent`'s view.
    Copy {
        parent: SheetId,
    },
    /// Worksheets / tables of a multi-part xlsx or sqlite file; `<CR>` opens one.
    Parts {
        path: std::path::PathBuf,
        kind: SourceKind,
    },
    /// `:join` of `left`'s view with another sheet or file.
    Join {
        left: SheetId,
    },
    /// `T` (VisiData transpose).
    Transpose {
        parent: SheetId,
    },
    /// `:corr` (S-76).
    Corr {
        parent: SheetId,
    },
    /// `:qq` (S-76): the rows sorted by a column, with its normal quantiles.
    Qq {
        parent: SheetId,
    },
    /// `zEnter` (VisiData open-cell): a cell's list or dict; `<CR>` opens a
    /// row as `key`/`value` rows.
    Cell,
}

impl Origin {
    /// Lowercase kind, as `vd.on("push")` handlers see it.
    pub fn name(&self) -> &'static str {
        match self {
            Origin::File => "file",
            Origin::Freq { .. } => "freq",
            Origin::Pivot { .. } => "pivot",
            Origin::Unpivot { .. } => "unpivot",
            Origin::Unfurl { .. } => "unfurl",
            Origin::SheetSwitcher { .. } => "sheets",
            Origin::UndoTree { .. } => "undotree",
            Origin::Columns { .. } => "columns",
            Origin::Diff { .. } => "diff",
            Origin::Tail { .. } => "tail",
            Origin::Selected { .. } => "selected",
            Origin::Hits { .. } => "hits",
            Origin::Plot { .. } => "plot",
            Origin::Bars { .. } => "bars",
            Origin::Sql { .. } => "sql",
            Origin::Describe { .. } => "describe",
            Origin::Lua { .. } => "lua",
            Origin::Listing => "list",
            Origin::Macros => "macros",
            Origin::Options => "options",
            Origin::Memos => "memos",
            Origin::CommandLog { .. } => "cmdlog",
            Origin::Copy { .. } => "copy",
            Origin::Parts { .. } => "parts",
            Origin::Join { .. } => "join",
            Origin::Transpose { .. } => "transpose",
            Origin::Corr { .. } => "corr",
            Origin::Qq { .. } => "qq",
            Origin::Cell => "cell",
        }
    }

    /// `gU` can bring the sheet back after `q`: it is not a view of vdrs's own
    /// state, which its key opens afresh.
    pub fn reopens(&self) -> bool {
        match self {
            Origin::File
            | Origin::Freq { .. }
            | Origin::Pivot { .. }
            | Origin::Unpivot { .. }
            | Origin::Unfurl { .. }
            | Origin::Diff { .. }
            | Origin::Tail { .. }
            | Origin::Hits { .. }
            | Origin::Bars { .. }
            | Origin::Plot { .. }
            | Origin::Selected { .. }
            | Origin::Sql { .. }
            | Origin::Describe { .. }
            | Origin::Lua { .. }
            | Origin::Listing
            | Origin::Copy { .. }
            | Origin::Parts { .. }
            | Origin::Join { .. }
            | Origin::Transpose { .. }
            | Origin::Corr { .. }
            | Origin::Qq { .. }
            | Origin::Cell => true,
            Origin::SheetSwitcher { .. }
            | Origin::UndoTree { .. }
            | Origin::Columns { .. }
            | Origin::Macros
            | Origin::Options
            | Origin::Memos
            | Origin::CommandLog { .. } => false,
        }
    }

    /// The sheet is about vdrs itself: a command on it edits no data, so the
    /// command log leaves it out.
    pub fn about_vdrs(&self) -> bool {
        match self {
            Origin::UndoTree { .. }
            | Origin::Listing
            | Origin::Macros
            | Origin::Options
            | Origin::Memos
            | Origin::CommandLog { .. } => true,
            Origin::File
            | Origin::Freq { .. }
            | Origin::Pivot { .. }
            | Origin::Unpivot { .. }
            | Origin::Unfurl { .. }
            | Origin::SheetSwitcher { .. }
            | Origin::Columns { .. }
            | Origin::Diff { .. }
            | Origin::Tail { .. }
            | Origin::Hits { .. }
            | Origin::Bars { .. }
            | Origin::Plot { .. }
            | Origin::Selected { .. }
            | Origin::Sql { .. }
            | Origin::Describe { .. }
            | Origin::Lua { .. }
            | Origin::Copy { .. }
            | Origin::Parts { .. }
            | Origin::Join { .. }
            | Origin::Transpose { .. }
            | Origin::Corr { .. }
            | Origin::Qq { .. }
            | Origin::Cell => false,
        }
    }

    /// The sheet takes cell edits. A derived one takes them in a copy of its
    /// rows.
    pub fn editable(&self) -> bool {
        match self {
            Origin::File
            | Origin::Pivot { .. }
            | Origin::Unpivot { .. }
            | Origin::Unfurl { .. }
            | Origin::Tail { .. }
            | Origin::Sql { .. }
            | Origin::Lua { .. }
            | Origin::Join { .. }
            | Origin::Cell => true,
            Origin::Freq { .. }
            | Origin::SheetSwitcher { .. }
            | Origin::UndoTree { .. }
            | Origin::Columns { .. }
            | Origin::Diff { .. }
            | Origin::Hits { .. }
            | Origin::Bars { .. }
            | Origin::Plot { .. }
            | Origin::Selected { .. }
            | Origin::Describe { .. }
            | Origin::Listing
            | Origin::Macros
            | Origin::Options
            | Origin::Memos
            | Origin::CommandLog { .. }
            | Origin::Copy { .. }
            | Origin::Parts { .. }
            | Origin::Transpose { .. }
            | Origin::Corr { .. }
            | Origin::Qq { .. } => false,
        }
    }

    /// The sheet this one was made from, if one.
    pub fn parent(&self) -> Option<SheetId> {
        match self {
            Origin::Freq { parent, .. }
            | Origin::Pivot { parent }
            | Origin::Unpivot { parent }
            | Origin::Unfurl { parent }
            | Origin::UndoTree { parent }
            | Origin::Hits { parent }
            | Origin::Bars { parent, .. }
            | Origin::Plot { parent, .. }
            | Origin::Selected { parent }
            | Origin::Sql { parent }
            | Origin::Describe { parent }
            | Origin::Lua { parent }
            | Origin::Copy { parent }
            | Origin::Transpose { parent }
            | Origin::Corr { parent }
            | Origin::Qq { parent } => Some(*parent),
            Origin::Diff { left, .. } | Origin::Join { left, .. } => Some(*left),
            Origin::File
            | Origin::SheetSwitcher { .. }
            | Origin::Columns { .. }
            | Origin::Tail { .. }
            | Origin::Listing
            | Origin::Macros
            | Origin::Options
            | Origin::Memos
            | Origin::CommandLog { .. }
            | Origin::Parts { .. }
            | Origin::Cell => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One origin of each kind.
    fn origins() -> Vec<Origin> {
        let parent = 1;
        let (path, kind) = (std::path::PathBuf::new(), SourceKind::Zip);
        let (label, x) = (String::new(), String::new());
        vec![
            Origin::File,
            Origin::Freq { parent, columns: Vec::new() },
            Origin::Pivot { parent },
            Origin::Unpivot { parent },
            Origin::Unfurl { parent },
            Origin::SheetSwitcher { all: false },
            Origin::UndoTree { parent },
            Origin::Columns { all: false, cols: Arc::new([]) },
            Origin::Diff { left: parent },
            Origin::Tail { path: path.clone(), follow: true },
            Origin::Hits { parent },
            Origin::Bars { parent, label, values: Vec::new(), rest: Vec::new(), horizontal: false },
            Origin::Plot {
                parent,
                x,
                ys: Vec::new(),
                by: Vec::new(),
                top: 1,
                style: PlotStyle::Line,
            },
            Origin::Selected { parent },
            Origin::Sql { parent },
            Origin::Describe { parent },
            Origin::Lua { parent },
            Origin::Listing,
            Origin::Macros,
            Origin::Options,
            Origin::Memos,
            Origin::CommandLog { of: parent, scope: LogScope::All },
            Origin::Copy { parent },
            Origin::Parts { path, kind },
            Origin::Join { left: parent },
            Origin::Transpose { parent },
            Origin::Corr { parent },
            Origin::Qq { parent },
            Origin::Cell,
        ]
    }

    #[test]
    fn classes_of_origins() {
        let named = |is: fn(&Origin) -> bool| {
            let all = origins();
            let names: Vec<&str> = all.iter().filter(|o| is(o)).map(Origin::name).collect();
            names.join(" ")
        };
        let closed_for_good = named(|o| !o.reopens());
        assert_eq!(closed_for_good, "sheets undotree columns macros options memos cmdlog");
        assert_eq!(named(Origin::about_vdrs), "undotree list macros options memos cmdlog");
        assert_eq!(named(Origin::editable), "file pivot unpivot unfurl tail sql lua join cell");
    }
}
