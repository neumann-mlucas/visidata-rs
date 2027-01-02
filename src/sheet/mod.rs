//! Sheet = Source + LazyFrame plan + View + materialized `window`. See S-01.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use polars::prelude::*;

use crate::reader::{LoadedSource, SourceKind};

mod builders;
pub use builders::{AggParams, RowTexts, counting};
mod cast;
pub(crate) mod columns;
mod commit;
mod derive;
mod diff;
mod edit;
mod join;
mod lookup;
mod meta;
mod nested;
mod order;
pub(crate) use order::column_names;
mod origin;
mod plan;
mod plot;
#[cfg(test)]
mod props;
mod refresh;
mod reshape;
mod rows;
mod save;
mod selection;
mod shapes;
mod stack;
mod step;
mod sysedit;
mod tail;
#[cfg(test)]
mod tests;
mod undo;
mod validate;
mod view;
mod view_order;
pub(crate) use save::py_json;

pub use cast::*;
pub use columns::{AddcolAgg, Agg, FooterRow, freq_aggregators};
pub use join::JoinHow;
pub(crate) use join::{JL, JLK, JOIN_RIGHT_KEYS, JR, JRK, JoinCol, JoinShape, with_keys};
pub(crate) use lookup::{LOOKUP_KEY, LOOKUP_KEY_RE, LOOKUP_VALUE};
pub use nested::{UNFURL_ROW, Unfurl, unfurl_kind};
pub use origin::*;
pub use plot::{
    LineSeries, MAP_COUNT, MapGroup, PlotAxis, PlotView, QQ_FIT, QQ_X, TOP_GROUPS, axis_arg,
    axis_exact, axis_num, axis_text, axis_value, group_name, map_points, normal_quantile,
    plot_columns, plot_lines, plot_points, rest_series,
};
pub use refresh::{Above, Refreshed, refresh, refresh_all};
pub(crate) use reshape::{MELT_ROW, MELT_VAL, MELT_VAR, MeltGroups, pivot_prefixes};
pub use save::{
    Format, SaveFormat, SaveOpts, SaveSheet, Saved, safe_text, save, save_frame, unused_name,
};
pub use selection::Selection;
pub use shapes::{GEO_MAX, Shape, Shapes};
pub use stack::Sheets;
pub(crate) use step::decimal_step;
pub use step::{ADDED_RID, LookupLink, POS, PlanStep, capture_fields, currency_step, list_index};
pub use sysedit::{EDIT_FORMATS, RowsFile};
pub use undo::{Snapshot, UndoTree};
pub use validate::Validation;
pub use view::*;

pub type SheetId = u32;

/// The id of a sheet a command read from a file and never opened, as `:join`'s
/// right side. No open sheet has it, so a search by id finds none.
pub const NOT_OPEN: SheetId = SheetId::MAX;

#[derive(Clone)]
pub struct Sheet {
    pub id: SheetId,
    pub name: String,
    pub kind: SourceKind,
    pub source: Arc<LoadedSource>, // keeps tempfile anchor alive across derived sheets
    pub plan: LazyFrame,
    pub view: View,
    // The window and its bookkeeping change only through the methods under
    // "Window" below (S-24 R2): a stale result can't land, a plan change recounts.
    window: Option<DataFrame>, // None until first materialize lands
    revision: u64,
    pub origin: Origin,
    /// Bookkeeping that isn't part of what the sheet shows.
    pub state: SheetState,
}

/// A sheet's part in the stack (S-101): reading its file again keeps it.
#[derive(Debug, Clone, Default)]
pub struct OnStack {
    /// The list sheet this one was opened from, and its row there: a path of
    /// a directory sheet, or a table's name ([`Sheet::entries`]).
    pub entry: Option<(SheetId, String)>,
    /// `:guard-sheet`.
    pub guarded: bool,
    /// `:rename-sheet` named it, so a session must too.
    pub renamed: bool,
}

/// Per-sheet bookkeeping. `Default` so derived-sheet constructors stay short.
#[derive(Default, Clone)]
pub struct SheetState {
    /// B23: the sorted view's row ids, for the next window.
    view_order: view_order::ViewOrder,
    /// Changed while another sheet was on top (`C` writes): materialize
    /// when it is back on top.
    pub stale: bool,
    /// `+row` / `+col:row` from the command line (S-65): the cursor goes
    /// there once the sheet's first rows land.
    pub start_at: Option<String>,
    /// `revision` of the last materialize result applied (Ok or Err).
    loaded_rev: u64,
    /// A row count for the current `count_key` is in flight.
    counting: bool,
    /// Bumped by every [`Sheet::invalidate`]: part of the count key, so a
    /// count started before an edit (`d`, `a`, `U` …) can't land after it.
    count_gen: u64,
    /// Which rows were loaded: a new number each time they are read, never
    /// used again. [`Sheet::plan_key`] needs it, as a plan's text is the same
    /// for a file that changed. A derived sheet has 0: its lineage says more.
    source_id: u64,
    /// [`ROW_ID`] of each row of `window`, split off when the window lands.
    window_rids: Vec<u64>,
    /// Per `:color` rule, on each window row (S-27): the style text it
    /// paints with, empty where it doesn't hold. A fixed style rule (not
    /// `@<column>`) and a `:validate` mark hold as `"="`.
    window_fmt: Vec<Vec<String>>,
    /// Per cast column, on each window row: whether its cast failed (a
    /// value before it, null after). The table shows `#ERR` there.
    window_errs: Vec<(String, Vec<bool>)>,
    /// Edits baked into `plan`, in order — replayed by `:export`.
    pub steps: Vec<PlanStep>,
    /// Undo history of [`undo::Snapshot`]s, a tree (S-20).
    pub undo: UndoTree,
    /// A live sheet's source (S-39 B): a CSV/TSV/JSONL `:tail`, a Lua `poll`.
    pub tail: Option<crate::source::Live>,
    /// `:tail`: size + mtime at the last refresh; unchanged means nothing to do.
    pub tail_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// Derived sheets: the parent as it was + how this was made (`:export`).
    pub lineage: Option<Arc<Lineage>>,
    /// Column widths of `window`, and what they were measured for.
    pub widths: Vec<u16>,
    pub widths_key: Option<(u64, usize, usize, bool)>,
    pub widths_view: String,
    /// A copy's columns are at least as wide as its parent's were, as
    /// VisiData's copies share the column objects (S-38 B).
    pub width_floor: HashMap<String, u16>,
    /// `memory_plan` has had its one chance.
    pub load_tried: bool,
    /// The base edits rebuild on: the source read into memory by
    /// `memory_plan`, or the rows that a derived sheet's first edit copied.
    pub memory_base: Option<LazyFrame>,
    /// The plan and steps of a derived sheet before its first edit copied its
    /// rows into `memory_base`. Undo of that edit brings them back.
    uncopied: Option<Arc<(LazyFrame, Vec<PlanStep>)>>,
    /// A derived sheet's rows, collected by a job for its first edit (S-93
    /// §5), with the `count_key` they were collected at.
    copy: Option<(String, DataFrame)>,
    /// A one-row count of `plan`'s rows that is cheaper than counting them
    /// (S-88: a melt sums its columns' non-null counts). `count_plan` uses it
    /// only while no step, filter or `:filter-expr` changes the rows.
    pub count_shortcut: Option<LazyFrame>,
    /// An edited join's source rows, for writing its edits back (S-45 B).
    pub join_sources: Option<Arc<join::JoinSources>>,
    /// Edit steps as of the last `:save` (quit guard, S-26 A1).
    pub saved_edits: Vec<PlanStep>,
    /// What the stack keeps about this sheet, also when its data is read again.
    pub on_stack: OnStack,
    /// `:link`: refresh when this becomes active and its parent changed.
    pub linked: bool,
    /// Plot sheets: what's in view and the cursor box (S-23 C3).
    pub plot: Option<PlotView>,
    /// Bar sheets: each bar's size, set by `+` `-`; `None` fits them (S-86 §5).
    pub bar_width: Option<u16>,
    /// `validation` option is `warn` (S-36 D): failing edits land, with a note.
    pub validation_warn: bool,
    /// What a warn-mode check found, for the app to show.
    pub validation_note: Option<String>,
}

pub const DEFAULT_WINDOW_ROWS: u32 = 1024;
/// `v` (S-68): the cursor row's height in lines, VisiData's `default_height`.
pub const DEFAULT_ROW_HEIGHT: u16 = 4;
/// Most cells a copy (`y`) or a transpose (`T`) holds in memory at once.
// ponytail: fixed cap; raise on demand.
pub const MAX_CELLS: usize = 10_000_000;

/// Most empty rows one `a`/`ga` adds (B17): a huge count can't exhaust memory.
pub const MAX_NEW_ROWS: usize = 1_000_000;

/// Most empty columns one `gza`/`:addcol-bulk` adds (B17).
pub const MAX_NEW_COLS: usize = 1_000;
/// CSVs at most this big move into RAM after opening.
// ponytail: fixed cap, no look at free memory; `/proc/meminfo` or a setting if
// it ever pushes a small machine into swap.
const CSV_MEMORY_BYTES: u64 = 1 << 30;

/// `e` as text, `#ERR` on an error row of a sheet that has some.
fn err_text(e: Expr) -> Expr {
    when(col(crate::reader::ERR_COL).is_not_null()).then(lit("#ERR")).otherwise(text_expr(e))
}

/// Stable row identity: the row's position in the sheet's base `plan`. Sorting,
/// filtering and casts don't change it, so selections key on it.
pub const ROW_ID: &str = "__vdrs_rid";

/// How the names of vdrs's own columns start: [`ROW_ID`] and temporary ones.
const RESERVED: &str = "__vdrs_";

/// Refuses a name that a column of the user can't have.
pub fn check_column_name(name: &str) -> Result<(), String> {
    match name.starts_with(RESERVED) {
        true => Err(format!("names starting with {RESERVED} are reserved")),
        false => Ok(()),
    }
}

/// The new values in a [`PlanStep::SetCells`] patch, beside [`ROW_ID`].
pub(crate) const PATCH_VAL: &str = "__vdrs_v";

/// A new [`SheetState::source_id`].
fn next_source_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `data/x.csv` → `x.csv`, for the other side in a join/diff title: the
/// title has little room and the path was just typed.
fn file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

impl Sheet {
    pub fn from_source(id: SheetId, loaded: LoadedSource) -> Self {
        Self::from_shared(id, Arc::new(loaded))
    }

    /// [`Self::from_source`] of a source other sheets may share (a loader's part).
    pub fn from_shared(id: SheetId, loaded: Arc<LoadedSource>) -> Self {
        let name = loaded.display_name.clone();
        let kind = loaded.kind;
        let plan = with_rids(loaded.lazy.clone());
        let mut view = View::default();
        view.hidden.extend(loaded.geo.as_ref().and_then(|g| g.geometry.clone()));
        Self {
            id,
            name,
            kind,
            state: SheetState {
                tail: loaded.live.clone(),
                source_id: next_source_id(),
                ..Default::default()
            },
            source: loaded,
            plan,
            view,
            window: None,
            revision: 0,
            origin: Origin::File,
        }
    }

    /// A list sheet's `rows`, listed again. `U` can't bring the old list back.
    pub fn set_listing(&mut self, rows: DataFrame) {
        self.plan = rows.lazy();
        self.state.source_id = next_source_id();
        self.state.undo = UndoTree::default();
        self.invalidate(Reason::Plan);
    }

    /// A sheet derived from `parent` with a fresh view.
    pub fn child(
        parent: &Sheet,
        id: SheetId,
        name: String,
        plan: LazyFrame,
        origin: Origin,
    ) -> Self {
        Sheet {
            id,
            name,
            kind: parent.kind,
            source: parent.source.clone(),
            plan,
            view: View::default(),
            window: None,
            revision: 0,
            state: Default::default(),
            origin,
        }
    }

    /// Already-computed rows, so the sheet draws before its first materialize.
    fn with_window(mut self, df: DataFrame) -> Self {
        self.window = Some(df);
        self
    }

    // ---- Window (S-24 R2) ----

    /// The materialized rows on screen; `None` before the first lands.
    pub fn window(&self) -> Option<&DataFrame> {
        self.window.as_ref()
    }

    /// `column`'s value on the cursor row of the window.
    pub fn cursor_value(&self, column: &str) -> Option<AnyValue<'_>> {
        self.window()?.column(column).ok()?.get(self.view.row_cursor).ok()
    }

    /// [`ROW_ID`] of each `window` row (empty for pre-built windows).
    pub fn window_rids(&self) -> &[u64] {
        &self.state.window_rids
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What a scan of the view read (S-33 D1): its result still fits while
    /// the stamp compares equal. Edits, undo, filters, casts, sort and the
    /// selection change it; scrolling doesn't.
    pub fn scan_stamp(&self) -> ScanStamp {
        ScanStamp {
            key: format!("{}|{:?}", self.count_key(), self.view.sort),
            selected: self.view.selected.clone(),
        }
    }

    /// The revision `window` was made for.
    pub fn loaded_revision(&self) -> u64 {
        self.state.loaded_rev
    }

    /// The latest materialize (or its error) has landed.
    pub fn is_loaded(&self) -> bool {
        self.state.loaded_rev == self.revision
    }

    pub fn is_counting(&self) -> bool {
        self.state.counting
    }

    /// Rows in the filtered view, once counted.
    pub fn row_count(&self) -> Option<u64> {
        self.view.total_rows
    }

    /// Show `df` as is (previews, tests): no row ids, counts as loaded.
    pub fn set_window(&mut self, df: DataFrame) {
        self.window = Some(df);
        self.state.window_rids.clear();
        self.state.loaded_rev = self.revision;
    }

    /// A materialize starts: results of older revisions won't land.
    pub fn begin_window(&mut self) -> u64 {
        self.revision = self.revision.wrapping_add(1);
        self.revision
    }

    /// Bumped by every [`Sheet::invalidate`]: a job's row ids read at an
    /// older value may number rows that changed since (a reload renumbers).
    pub fn count_gen(&self) -> u64 {
        self.state.count_gen
    }

    /// The rows may differ: recount. `Plan`: the plan was replaced under the
    /// view, so the window goes too and in-flight results are dropped.
    pub fn invalidate(&mut self, why: Reason) {
        self.view.count_key = None;
        self.state.count_gen += 1;
        if why == Reason::Plan {
            self.window = None;
            self.begin_window();
        }
    }

    /// A materialize of revision `rev` finished. Applied only if `rev` is
    /// current; its [`ROW_ID`] column is split off into `window_rids`.
    pub fn land_window(&mut self, rev: u64, df: DataFrame) -> bool {
        if rev != self.revision {
            return false;
        }
        self.state.loaded_rev = rev;
        let (rids, mut df) = match rid_values(&df) {
            Ok(r) => (r, df.drop(ROW_ID).unwrap_or(df)),
            Err(_) => (Vec::new(), df), // pre-built windows carry no ids
        };
        let fmt: Vec<String> = (0..self.view.formats.len() + self.view.validations.len())
            .map(|i| format!("{FMT_PREFIX}{i}"))
            .collect();
        self.state.window_fmt = fmt
            .iter()
            .map(|n| {
                let Ok(c) = df.column(n) else { return Vec::new() };
                let text = |v: Option<&str>| v.unwrap_or_default().to_string();
                match (c.bool(), c.str()) {
                    (Ok(b), _) => {
                        b.iter().map(|v| text(v.unwrap_or(false).then_some("="))).collect()
                    }
                    (_, Ok(s)) => s.iter().map(text).collect(),
                    _ => Vec::new(),
                }
            })
            .collect();
        df = df.drop_many(fmt.iter().map(String::as_str));
        let errs: Vec<String> = self.view.type_casts.iter().map(|(n, _)| err_col(n)).collect();
        self.state.window_errs = (self.view.type_casts.iter().zip(&errs))
            .filter_map(|((n, _), e)| {
                let b = df.column(e).ok()?.bool().ok()?;
                Some((n.clone(), b.iter().map(|v| v.unwrap_or(false)).collect()))
            })
            .collect();
        df = df.drop_many(errs.iter().map(String::as_str));
        // Polars 0.44 returns every scan column when only the row index
        // is selected, i.e. when all columns are hidden.
        self.window = Some(df.drop_many(self.view.hidden.iter().map(String::as_str)));
        self.state.window_rids = rids;
        true
    }

    /// A materialize of revision `rev` failed; `false` if it was stale.
    pub fn land_error(&mut self, rev: u64) -> bool {
        let current = rev == self.revision;
        if current {
            self.state.loaded_rev = rev;
        }
        current
    }

    /// The count key to count for, if the row count is stale; marks it in flight.
    pub fn start_count(&mut self) -> Option<String> {
        let key = self.count_key();
        if self.view.count_key.as_ref() == Some(&key) {
            return None;
        }
        self.view.count_key = Some(key.clone());
        self.view.total_rows = None;
        self.state.counting = true;
        Some(key)
    }

    /// A count for `key` finished (`None` = failed); `false` if it was stale.
    pub fn land_count(&mut self, key: &str, total: Option<u64>) -> bool {
        if self.view.count_key.as_deref() != Some(key) {
            return false;
        }
        self.state.counting = false;
        self.view.total_rows = total;
        true
    }

    /// Record how `self` was derived from `parent` (snapshot without history).
    pub fn derived(mut self, parent: &Sheet, how: Derivation) -> Self {
        let mut p = parent.clone();
        p.window = None;
        p.state.undo = UndoTree::default();
        let made = match &how {
            Derivation::Pivot { .. } | Derivation::PivotCount { .. } => (self.plan.clone())
                .collect_schema()
                .map(|s| s.iter_names().map(|n| n.to_string()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        self.state.lineage = Some(Arc::new(Lineage {
            parent: p,
            how,
            made,
            added: Vec::new(),
            rows: self.plan.clone(),
        }));
        self
    }

    /// A CSV can't seek, so deep windows and sorts rescan it. This plan reads
    /// the source into memory; `None` when that doesn't apply. Edited sheets
    /// stay on disk, and so do compressed files, whose size says nothing.
    pub fn memory_plan(&self) -> Option<LazyFrame> {
        let path = self.source.path.as_ref()?;
        let plain_csv = matches!(self.kind, SourceKind::Csv | SourceKind::Tsv)
            && matches!(self.origin, Origin::File)
            && !crate::reader::codec::is_compressed(path);
        let unedited = self.state.steps.is_empty()
            && self.state.tail.is_none()
            && self.state.tail_stamp.is_none();
        let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= CSV_MEMORY_BYTES);
        (plain_csv && unedited && small).then(|| self.source.lazy.clone())
    }

    /// Build the lazy query for the current `window`: `view_plan` + slice.
    pub fn window_plan(&self) -> LazyFrame {
        self.view_plan().slice(self.view.window_offset as i64, self.view.window_rows)
    }

    /// `window_plan` plus a [`ROW_ID`] column (split off by the app
    /// into `state.window_rids` when the window lands).
    pub fn window_plan_with_rids(&self) -> LazyFrame {
        self.view_plan_fmt(true, true, &[])
            .slice(self.view.window_offset as i64, self.view.window_rows)
    }

    /// Min and max of numeric `column` over the whole view (`:scale`).
    pub fn column_range(&self, column: &str) -> Result<[f64; 2], String> {
        let lf = self.view_plan();
        let dtype = lf
            .clone()
            .collect_schema()
            .map_err(|e| e.to_string())?
            .get(column)
            .cloned()
            .ok_or_else(|| format!("no column: {column}"))?;
        if !dtype.is_primitive_numeric() {
            return Err(format!("{column} is not numeric ({dtype})"));
        }
        let c = || col(column).cast(DataType::Float64);
        let df = lf
            .select([c().min().alias("lo"), c().max().alias("hi")])
            .collect()
            .map_err(|e| e.to_string())?;
        let get = |n: &str| df.column(n).ok()?.f64().ok()?.get(0);
        match (get("lo"), get("hi")) {
            (Some(lo), Some(hi)) => Ok([lo, hi]),
            _ => Err(format!("{column} has no numbers")),
        }
    }

    /// Whether the view has error rows (S-44 A): a boolean [`ERR_COL`].
    pub fn has_error_rows(&self) -> bool {
        let schema = self.view_plan().collect_schema();
        schema.is_ok_and(|s| s.get(crate::reader::ERR_COL) == Some(&DataType::Boolean))
    }

    /// `e` as text, `#ERR` on an error row; `e` itself without error rows.
    /// Freq and pivot keys (S-44 A).
    pub fn err_key(&self, e: Expr) -> Expr {
        match self.has_error_rows() {
            true => err_text(e),
            false => e,
        }
    }

    /// The sheet with its plan collected once. For results whose row order
    /// Polars doesn't fix (joins, GROUP BY): row ids are positions, so a
    /// re-collect in another order would move selections.
    // ponytail: holds the whole result in memory; fine for joins/aggregates.
    // Sink to a parquet tempfile and scan it if a result outgrows memory.
    pub fn collected(mut self) -> Result<Self, String> {
        self.plan = self.plan.collect().map_err(|e| e.to_string())?.lazy();
        Ok(self)
    }

    /// `view_plan` to write out: on a sheet with error rows every cell is
    /// text and an error row's cells are `#ERR` (S-44 A).
    pub fn save_plan(&self) -> LazyFrame {
        let lf = self.view_plan();
        if !self.has_error_rows() {
            return lf;
        }
        let Ok(schema) = lf.clone().collect_schema() else {
            return lf;
        };
        lf.select(
            schema
                .iter_names()
                .map(|n| err_text(col(n.as_str())).alias(n.as_str()))
                .collect::<Vec<_>>(),
        )
    }

    /// Whether the cast of `column` failed on window row `r` (B13).
    pub fn cast_failed(&self, column: &str, r: usize) -> bool {
        let errs = self.state.window_errs.iter().find(|(n, _)| n == column);
        errs.and_then(|(_, v)| v.get(r)).copied().unwrap_or(false)
    }

    /// The style text rule `i` paints window row `r` with (`"="`: the rule's
    /// own style); `None` where it doesn't hold.
    pub fn format_style(&self, i: usize, r: usize) -> Option<&str> {
        let s = self.state.window_fmt.get(i)?.get(r)?;
        (!s.is_empty()).then_some(s.as_str())
    }

    /// Full (unsliced) query for what the user sees. Applies, in order:
    /// type_casts → filter → sort → visible-column projection.
    pub fn view_plan(&self) -> LazyFrame {
        self.view_plan_rid(false)
    }

    /// `column`'s type in the view, `None` when it isn't there (or the plan
    /// has no schema).
    pub fn view_dtype(&self, column: &str) -> Option<DataType> {
        self.view_plan().collect_schema().ok()?.get(column).cloned()
    }

    /// Column order: `first`, then the rest of the old order; empty `first`
    /// is back to plan order. Whether it changed.
    pub fn set_order(&mut self, first: &[String]) -> bool {
        let mut order = first.to_vec();
        if !first.is_empty() {
            let rest = self.view.order.iter().filter(|c| !first.contains(c));
            order.extend(rest.cloned());
        }
        if order == self.view.order {
            return false;
        }
        self.view.order = order;
        self.state.widths_key = None;
        true
    }

    /// Measure column widths afresh, not only widening as within one view.
    pub fn reset_widths(&mut self) {
        self.state.widths_key = None;
        self.state.widths_view.clear();
    }

    /// `:derive name = <sql expr>` on the base plan. Validated against the schema.
    pub fn derive(&mut self, name: &str, expr: &str) -> Result<(), String> {
        check_column_name(name)?;
        let step = PlanStep::Derive {
            name: name.to_string(),
            expr: expr.to_string(),
            replaces: self.has_column(name),
        };
        let have = self.plan.clone().collect_schema().map_err(|e| e.to_string())?;
        let why = |e: PolarsError| crate::sqlexpr::explain(expr, &e);
        crate::sqlexpr::parse_on(expr, &have).map(drop).map_err(why)?;
        let plan = step.apply(self.plan.clone()).map_err(why)?;
        plan.clone().collect_schema().map_err(why)?;
        // the schema passes some type errors (`upper` of a bool) that only
        // evaluation raises; they show on no rows too, and no rows read
        // nothing (the UI thread mustn't scan)
        let empty = DataFrame::empty_with_schema(&have).lazy();
        (step.apply(empty).and_then(|p| p.collect())).map_err(why)?;
        let old = std::mem::replace(&mut self.plan, plan);
        let holds = self.filter_expr_holds();
        let plan = std::mem::replace(&mut self.plan, old);
        holds?;
        self.checkpoint();
        self.plan = plan;
        self.state.steps.push(step);
        self.invalidate(Reason::Rows); // a filter on `name` may match differently now
        Ok(())
    }

    /// Whether the sheet's rows come straight from a file that can be read
    /// again: not from standard input, and not derived from another sheet.
    pub fn rereads_file(&self) -> bool {
        matches!(self.origin, Origin::File)
            && self.state.lineage.is_none()
            && self.source.path.is_some()
            && self.source.display_name != "-"
    }

    /// `# % ~ @`: show `name` as `dt` (a view cast; the base plan is untouched).
    /// A date `fmtstr` outlives only a cast to another date type.
    /// A list or struct column takes only the length type ([`step::refuse_nested`]).
    pub fn set_type_cast(&mut self, name: String, dt: DataType) -> Result<(), String> {
        if dt != LEN_CAST {
            let base = self.plan.clone().collect_schema().map_err(|e| e.to_string())?;
            step::refuse_nested(&base, &name).map_err(|e| e.to_string())?;
        }
        self.set_cast(name, dt.into())
    }

    /// [`Sheet::set_type_cast`] with the cast's text parse.
    fn set_cast(&mut self, name: String, cast: TypeCast) -> Result<(), String> {
        let before = (self.view.type_casts.clone(), self.view.column_formats.clone());
        if !crate::reader::is_date(&cast.dtype) {
            self.view.drop_fmtstr(&name);
        }
        match self.view.type_casts.iter_mut().find(|(c, _)| *c == name) {
            Some(entry) => entry.1 = cast,
            None => self.view.type_casts.push((name, cast)),
        }
        // unchanged when the cast would break the `:filter-expr`
        self.filter_expr_holds().inspect_err(|_| {
            (self.view.type_casts, self.view.column_formats) = before;
        })
    }

    /// `z%` / `z@` (S-68): cast text column `name` as `parse` reads it: a float,
    /// or a date (a datetime when the format holds a time), shown in that format.
    pub fn set_text_parse(&mut self, name: String, parse: TextParse) -> Result<(), String> {
        let base = self.plan.clone().collect_schema().map_err(|e| e.to_string())?;
        if base.get(&name) != Some(&DataType::String) {
            return Err(format!("{name} isn't text"));
        }
        let dt = match &parse {
            TextParse::Si => DataType::Float64,
            TextParse::Date(f) if fmt_has_time(f) => {
                DataType::Datetime(TimeUnit::Microseconds, None)
            }
            TextParse::Date(_) => DataType::Date,
        };
        let fmt = match &parse {
            TextParse::Date(f) => Some(f.clone()),
            TextParse::Si => None,
        };
        self.undo_step(|s| {
            s.set_cast(name.clone(), TypeCast { dtype: dt, parse: Some(parse) })?;
            match fmt {
                Some(f) => s.set_fmtstr(&name, &f).map(drop),
                None => Ok(()),
            }
        })
    }
}

/// `column` equals one of `values`, compared as text (how freq groups print);
/// a null value matches nulls.
fn values_predicate(column: &str, values: &[AnyValue]) -> Expr {
    let text: Vec<String> = values.iter().filter(|v| !v.is_null()).map(any_text).collect();
    let mut pred =
        text_expr(col(column)).is_in(lit(Series::new("v".into(), &text)).implode(false), false);
    if values.iter().any(AnyValue::is_null) {
        pred = pred.or(col(column).is_null());
    }
    pred
}

/// Eager pivot (Polars dropped `pivot_stable`): `on` values become columns in
/// first-seen order; `agg` reduces `element()`. A missing index×on pair is
/// null, not the aggregate of nothing (`sum` would say 0).
pub fn pivot_df(
    df: &DataFrame,
    on: &str,
    index: &[String],
    values: &str,
    agg: Expr,
) -> PolarsResult<DataFrame> {
    let on_columns = df.select([on])?.unique_stable(None, UniqueKeepStrategy::First, None)?;
    df.clone()
        .lazy()
        .pivot(
            cols([on]),
            Arc::new(on_columns),
            cols(index.iter().map(String::as_str)),
            cols([values]),
            when(len().gt(lit(0))).then(agg).otherwise(lit(NULL)),
            true,
            "_".into(),
            Default::default(),
        )
        .collect()
}

/// Names of a freq sheet's count, percent and histogram columns; prefixed
/// when a grouped column already uses one.
pub fn freq_stat_names(columns: &[String]) -> (&'static str, &'static str, &'static str) {
    if (columns.iter()).any(|c| ["count", "percent", "histogram"].contains(&c.as_str())) {
        ("freq_count", "freq_percent", "freq_histogram")
    } else {
        ("count", "percent", "histogram")
    }
}

/// Describe's statistic columns after `sheet`, `column`, `type`; the
/// `describe_aggrs` aggregators follow them.
pub const DESCRIBE_STATS: [&str; 8] =
    ["errors", "nulls", "distinct", "mode", "min", "max", "sum", "median"];

/// VisiData's `describe_aggrs` default.
pub const DESCRIBE_AGGRS: &str = "mean stdev";

/// Describe's per-column cast-failure flag (`Sheet::sorted_plan_with`).
pub fn err_col(column: &str) -> String {
    format!("\u{1f}err:{column}")
}

impl Sheet {
    /// `column`'s strftime `fmtstr` (S-35 C2), else `%Y-%m-%d` for a
    /// datetime `@` made (S-38 C). `None` once the column's type can't show
    /// it (a later cast or `$` step, a time format on a date).
    pub fn date_fmt(&self, column: &str) -> Option<&str> {
        let f = date_fmt_of(&self.view, column)?;
        match self.view_dtype(column)? {
            DataType::Datetime(..) => Some(f),
            DataType::Date => {
                let d = Series::new("".into(), [0i32]).cast(&DataType::Date).ok()?;
                d.date().ok()?.strftime(f).ok().map(|_| f)
            }
            _ => None,
        }
    }
}

/// `column` of `parent`'s view holds numbers `numeric_binning` can bin.
pub fn is_number_column(parent: &Sheet, column: &str) -> bool {
    parent.view_dtype(column).is_some_and(|d| d.is_primitive_numeric())
}

/// VisiData leaves a numeric (or date) freq table in first-seen order and
/// sorts the rest by count, desc (`freqtbl.py`, `numeric_binning` off); `gF`
/// over several columns sorts.
pub fn freq_keeps_order(parent: &Sheet, columns: &[String]) -> bool {
    let [column] = columns else { return false };
    let schema = parent.view_plan_keeping(false, columns).collect_schema();
    (schema.ok().and_then(|s| s.get(column).cloned()))
        .is_some_and(|d| d.is_numeric() || d.is_temporal())
}

/// Bar length of the most frequent value (VisiData: twice its default column
/// width, less 2); others scale down by count, rounding down.
pub const HISTOGRAM_WIDTH: usize = 38;

/// Row `r`'s `keys` values as text: what a note on that row keys on.
pub fn key_text(df: &DataFrame, keys: &[String], r: usize) -> Vec<String> {
    keys.iter()
        .map(|k| {
            df.column(k).ok().and_then(|c| c.get(r).ok()).map_or_else(String::new, |v| any_text(&v))
        })
        .collect()
}

/// [`Sheet::num_fmt`] from the view alone, whatever the column's type.
pub fn num_fmt_of(view: &View, column: &str) -> Option<crate::numfmt::NumFmt> {
    match view.fmtstr_of(column).map(crate::numfmt::NumFmt::parse) {
        Some(Ok(f)) => Some(f),
        Some(Err(_)) => None, // a date's strftime
        None => view.precision_of(column).map(crate::numfmt::NumFmt::fixed),
    }
}

/// [`Sheet::date_fmt`] from the view alone (the widget draws from it).
pub fn date_fmt_of<'a>(view: &'a View, column: &str) -> Option<&'a str> {
    match (view.fmtstr_of(column), view.cast_of(column)) {
        (Some(f), _) => Some(f),
        (None, Some(TypeCast { dtype: DataType::Datetime(..), .. })) => Some("%Y-%m-%d"),
        _ => None,
    }
}

/// The distinct non-null values of `column` in `lf` as text (as
/// [`any_text`] prints them), most frequent first, ties by value; at most
/// `limit` (S-66 §4: value completion).
pub fn top_values(lf: LazyFrame, column: &str, limit: u32) -> PolarsResult<Vec<String>> {
    Ok(top_counts(lf, column, limit)?.into_iter().map(|(v, _)| v).collect())
}

/// [`top_values`], each with its rows.
pub fn top_counts(lf: LazyFrame, column: &str, limit: u32) -> PolarsResult<Vec<(String, u64)>> {
    const N: &str = "__vdrs_n";
    let df = lf
        .select([text_expr(col(column))])
        .filter(col(column).is_not_null())
        .group_by([col(column)])
        .agg([len().cast(DataType::UInt64).alias(N)])
        .sort_by_exprs(
            [col(N), col(column)],
            SortMultipleOptions::default().with_order_descending_multi([true, false]),
        )
        .limit(limit)
        .collect()?;
    let values = df.column(column)?.str()?.iter().zip(df.column(N)?.u64()?.iter());
    Ok(values.filter_map(|(v, n)| Some((v?.to_string(), n?))).collect())
}

/// A cell to match by: its typed value, or the text the sheet shows for it
/// (`None`: a null) with the column's float `digits`.
#[derive(Clone, Debug)]
pub enum CellKey {
    Typed(AnyValue<'static>),
    Shown { text: Option<String>, digits: Option<u8> },
}

/// A value as `cast(String)` prints it: the text `values_predicate` compares.
/// (`AnyValue`'s `Display` rounds floats and shortens datetimes.) A list or
/// struct, which has no cast, as the JSON text `:save` writes: exact, so two
/// lists that differ never read the same.
pub fn any_text(v: &AnyValue) -> String {
    if v.dtype().is_nested() {
        return py_json(v);
    }
    let cast = Series::from_any_values("v".into(), std::slice::from_ref(v), true)
        .and_then(|s| s.cast(&DataType::String));
    let text = cast.ok().and_then(|s| s.str().ok()?.get(0).map(String::from));
    text.unwrap_or_else(|| v.to_string())
}

/// `e` as text, each value as [`any_text`] writes it: Polars can't cast a
/// list or a struct to text, so a nested value gets its display text.
pub fn text_expr(e: Expr) -> Expr {
    e.map(
        |c| text_expr_series(c.as_materialized_series()),
        |_, field| Ok(Field::new(field.name().clone(), DataType::String)),
    )
}

/// [`text_expr`] of one series.
fn text_expr_series(s: &Series) -> PolarsResult<Column> {
    if !s.dtype().is_nested() {
        return Ok(s.cast(&DataType::String)?.into_column());
    }
    let out: StringChunked = s.iter().map(|v| (!v.is_null()).then(|| any_text(&v))).collect();
    Ok(out.with_name(s.name().clone()).into_column())
}

/// Run `lf` on the Polars streaming engine. It splits even a one-chunk
/// frame across threads, and its slice stops a scan early; the in-memory
/// engine can't push a slice past the row index, so it parses a whole CSV
/// for one window. The web demo has only the in-memory engine (S-104).
pub(crate) fn collect_streaming(lf: LazyFrame) -> PolarsResult<DataFrame> {
    #[cfg(target_os = "emscripten")]
    return lf.collect();
    #[cfg(not(target_os = "emscripten"))]
    Ok(lf.collect_with_engine(Engine::Streaming)?.unwrap_single())
}

/// A source sheet's base with its row ids: a source row's id is its
/// position in the source (S-18 §2.3). Every step carries the column; the
/// view drops it.
pub(super) fn with_rids(lf: LazyFrame) -> LazyFrame {
    with_rids_from(lf, 0)
}

/// [`with_rids`] counting from `first`: a live source's first kept row.
pub(super) fn with_rids_from(lf: LazyFrame, first: u64) -> LazyFrame {
    let rid = col(ROW_ID).cast(DataType::UInt64);
    let rid = if first == 0 { rid } else { rid + lit(first) };
    lf.with_row_index(ROW_ID, None).with_column(rid)
}

/// `c`'s values as text, null as `None`.
pub(crate) fn column_texts(c: &Column) -> PolarsResult<Vec<Option<String>>> {
    let c = c.cast(&DataType::String)?;
    Ok(c.str()?.iter().map(|v| v.map(String::from)).collect())
}

/// `1234567` as `1,234,567`.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A stat for the status line: digits grouped, at most 2 decimals.
pub fn stat_num(v: f64) -> String {
    fixed_num(v, 2)
}

/// `v` with digits grouped and at most `decimals` decimals.
pub(crate) fn fixed_num(v: f64, decimals: usize) -> String {
    // past u64 (and NaN, ±inf) the digits can't be grouped: `-1e30`
    if !v.is_finite() || v.abs() >= u64::MAX as f64 {
        return format!("{v:e}");
    }
    let scale = 10f64.powi(decimals as i32);
    let r = (v * scale).round() / scale;
    let int = grouped(r.trunc().abs() as u64);
    let sign = if r < 0.0 { "-" } else { "" };
    let frac = format!("{:.decimals$}", r.fract().abs());
    match frac.trim_end_matches('0').trim_end_matches('.') {
        "0" | "" => format!("{sign}{int}"),
        f => format!("{sign}{int}{}", &f[1..]),
    }
}

/// The row's [`ROW_ID`] is one of `rids`.
pub(crate) fn rid_in(rids: &[u64]) -> Expr {
    let ids = lit(Series::new("ids".into(), rids)).implode(false);
    col(ROW_ID).cast(DataType::UInt64).is_in(ids, false)
}

impl Sheet {
    /// The row is selected.
    pub(crate) fn is_selected(&self) -> Expr {
        rid_in(&self.view.selected.iter().collect::<Vec<_>>())
    }
}

/// The [`ROW_ID`] column of `df` as u64s.
pub fn rid_values(df: &DataFrame) -> PolarsResult<Vec<u64>> {
    let c = df.column(ROW_ID)?.cast(&DataType::UInt64)?;
    Ok(c.u64()?.into_no_null_iter().collect())
}

/// What [`Sheet::invalidate`] drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Rows may differ (an edit, a derive, a filter): the count.
    Rows,
    /// The plan was replaced from outside: the count and the window.
    Plan,
}

/// [`Sheet::scan_stamp`]. The selection compares by pointer: any change to
/// it while a job holds a copy makes a new set (`Arc::make_mut`).
#[derive(Clone)]
pub struct ScanStamp {
    key: String,
    selected: Arc<Selection>,
}

impl PartialEq for ScanStamp {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && Arc::ptr_eq(&self.selected, &other.selected)
    }
}

/// 1 → `A`, 26 → `Z`, 27 → `AA` (VisiData `colname_letters`).
fn colname_letters(mut n: u32) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}
