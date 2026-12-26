//! What the user sees of a sheet: cursor, sort, filter, hidden columns, formats.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

/// What the user sees — cursor, scroll, column order. Mutating view is cheap
/// and never triggers a re-materialize.
#[derive(Debug, Clone)]
pub struct View {
    pub row_cursor: usize, // row index within `window`
    pub col_cursor: usize, // column index within `visible`
    pub row_offset: usize, // first visible row of `window`
    pub col_offset: usize, // first non-frozen visible column
    pub frozen_left: usize,
    pub window_offset: u64, // offset into `plan` that `window` starts at
    pub window_rows: u32,
    pub search: Option<SearchState>,
    pub filter: Option<FilterState>,
    /// `:filter-expr`: keep rows where this SQL predicate holds (S-21 B).
    pub filter_expr: Option<String>,
    pub sort: Vec<SortKey>,
    /// Selected rows by [`ROW_ID`]; survive sort and filter. Shared: every
    /// undo snapshot and job clones the view; only a selection change copies.
    pub selected: Arc<super::Selection>,
    /// Hidden columns — projected out at window_plan time.
    pub hidden: BTreeSet<String>,
    /// Key columns (VisiData `!`). Reordered to the front of the visible output.
    pub keys: Vec<String>,
    /// Pending type casts, applied before serialize. Last-write-wins per column.
    pub type_casts: Vec<(String, TypeCast)>,
    /// `+` (S-25 P4): (column, aggregator name), in the order added.
    pub aggregators: Vec<(String, columns::Agg)>,
    /// How a column's values read, for display and `F` groups. Sorted by
    /// column, so sessions and comparisons don't depend on the order set.
    pub column_formats: BTreeMap<String, ColumnFormat>,
    /// Widths set by `_`, `g_`, `z_`, `z-` (S-61): they win over the
    /// measured width and the floor, so they can also narrow a column. Here,
    /// not in `SheetState`, so `U` takes them back.
    pub width_set: HashMap<String, u16>,
    /// `v` `zv` `gzv` (S-68): lines the cursor row takes; its cells wrap.
    /// Other rows keep one line (VisiData `disp_multiline_focus`).
    pub row_height: u16,
    /// `zj` `zk` `gzj` `gzk` (S-68, VisiData `voffset`): lines a column's
    /// tall cells start down; `usize::MAX` shows their last lines.
    pub cell_scroll: HashMap<String, usize>,
    /// `zh` `zl` `gzh` `gzl` (S-101, VisiData `hoffset`): columns of text a
    /// column's one-line cells start in; `usize::MAX` shows their end.
    pub cell_pan: HashMap<String, usize>,
    /// `H` `L` `gH` `gL`, `:order` (S-34): non-key columns in display order;
    /// columns not named here follow in plan order.
    pub order: Vec<String>,
    /// Letters handed to unnamed new columns so far (VisiData `colname_ctr`):
    /// the next is `A` + this. In the view so undo puts it back.
    pub colname_ctr: u32,
    /// Row count of the filtered view; `None` while counting or after a failed count.
    pub(super) total_rows: Option<u64>,
    /// `Sheet::count_key` that `total_rows` belongs to (or is being counted for).
    /// `None` forces a recount on the next materialize.
    pub(super) count_key: Option<String>,
    /// `G` pending: put the cursor on the last data row once window + count land.
    pub jump_bottom: bool,
    /// `:color` rules (S-27), applied in order (the last one wins).
    pub formats: Vec<FormatRule>,
    /// `:scale` / `:databar` rules (S-27 B), painted over the `:color` ones.
    pub scales: Vec<ScaleRule>,
    /// `:validate` rules (S-36 D), one per column.
    pub validations: Vec<Validation>,
}

/// A column's display format. It has one: a new one replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnFormat {
    /// `Alt++` / `Alt+-`, `:precision` (S-32): decimals a float column shows.
    Precision(u8),
    /// `fmtstr`: a date or datetime column's strftime format (S-35 C2), or a
    /// number column's format (S-36 B, `numfmt`).
    Fmtstr(String),
    /// `:setcol-format-enum` (S-101): `value=text …`.
    Enum(String),
}

impl std::fmt::Display for ColumnFormat {
    /// As the columns sheet's `fmtstr` shows it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Precision(d) => write!(f, "%.{d}f"),
            Self::Fmtstr(text) | Self::Enum(text) => f.write_str(text),
        }
    }
}

/// The `(value, text)` pairs of a [`ColumnFormat::Enum`].
pub fn enum_pairs(map: &str) -> impl Iterator<Item = (&str, &str)> {
    map.split_whitespace().filter_map(|kv| kv.split_once('='))
}

/// `:scale` / `:databar` on `column`; `range` is its min/max when the rule
/// was made (values outside it clamp).
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleRule {
    pub column: String,
    /// `Some((low, high))`: a color scale; `None`: a data bar.
    pub colors: Option<(String, String)>,
    pub range: [f64; 2],
}

/// `:color <col|*> <pred> <style>` (S-27 A): paint the cell of `column`
/// (`None`: the whole row) where the SQL predicate holds. Display only.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatRule {
    pub column: Option<String>,
    pub pred: String,
    /// As typed (`red`, `bg=yellow,bold`); `theme::parse_style` reads it.
    /// `@<column>` (S-69): each row's style is the text of its cell there.
    pub style: String,
}

impl FormatRule {
    /// The column a `@<column>` style reads each row's style from.
    pub fn style_column(&self) -> Option<&str> {
        self.style.strip_prefix('@')
    }
}

/// Window columns carrying each `:color` rule's predicate; split off on landing.
pub(super) const FMT_PREFIX: &str = "__vdrs_fmt_";

impl Default for View {
    fn default() -> Self {
        Self {
            row_cursor: 0,
            col_cursor: 0,
            row_offset: 0,
            col_offset: 0,
            frozen_left: 0,
            window_offset: 0,
            window_rows: DEFAULT_WINDOW_ROWS,
            search: None,
            filter: None,
            filter_expr: None,
            sort: Vec::new(),
            selected: Default::default(),
            hidden: BTreeSet::new(),
            keys: Vec::new(),
            type_casts: Vec::new(),
            aggregators: Vec::new(),
            column_formats: BTreeMap::new(),
            width_set: HashMap::new(),
            row_height: 1,
            cell_scroll: HashMap::new(),
            cell_pan: HashMap::new(),
            order: Vec::new(),
            colname_ctr: 0,
            total_rows: None,
            count_key: None,
            jump_bottom: false,
            formats: Vec::new(),
            scales: Vec::new(),
            validations: Vec::new(),
        }
    }
}

/// A view cast of one column: its type, and for `z%` `z@` how it reads a
/// text column. One value, so a copy of the cast can't drop the parse.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeCast {
    pub dtype: DataType,
    pub parse: Option<TextParse>,
}

impl From<DataType> for TypeCast {
    fn from(dtype: DataType) -> Self {
        Self { dtype, parse: None }
    }
}

/// How a view cast reads a text column, beyond the cast's own rules (S-68).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextParse {
    /// `z%` (VisiData floatsi): a number with an SI suffix, `1.2k` `5u` `3M`.
    Si,
    /// `z@` (VisiData customdate): a strptime format, as `%d/%m/%Y`.
    Date(String),
}

impl View {
    /// The type cast of `column`; the last entry wins.
    pub fn cast_of(&self, column: &str) -> Option<&TypeCast> {
        self.type_casts.iter().rev().find(|(c, _)| c == column).map(|(_, t)| t)
    }

    /// The `fmtstr` of `column`, when that is its format.
    pub fn fmtstr_of(&self, column: &str) -> Option<&str> {
        match self.column_formats.get(column) {
            Some(ColumnFormat::Fmtstr(f)) => Some(f),
            _ => None,
        }
    }

    /// The decimals of `column`, when those are its format.
    pub fn precision_of(&self, column: &str) -> Option<u8> {
        match self.column_formats.get(column) {
            Some(ColumnFormat::Precision(d)) => Some(*d),
            _ => None,
        }
    }

    /// Drops the `fmtstr` of `column`: its new type can't show it.
    pub(super) fn drop_fmtstr(&mut self, column: &str) {
        if self.fmtstr_of(column).is_some() {
            self.column_formats.remove(column);
        }
    }

    /// Moves the state of column `old` to `new`. The SQL texts keep the old
    /// name: `Sheet::rename_col` refuses a column that one reads. An error
    /// here for a new field asks: does it name a column?
    pub(super) fn rename_column(&mut self, old: &str, new: &str) {
        let View {
            // the cursor, the window and its count: positions, not names
            row_cursor: _,
            col_cursor: _,
            row_offset: _,
            col_offset: _,
            frozen_left: _,
            window_offset: _,
            window_rows: _,
            total_rows: _,
            count_key: _,
            jump_bottom: _,
            // about every column, or rows
            search: _,
            selected: _,
            row_height: _,
            colname_ctr: _,
            // read by `rename_col`, which refuses
            filter_expr: _,
            filter,
            sort,
            hidden,
            keys,
            type_casts,
            aggregators,
            column_formats,
            width_set,
            cell_scroll,
            cell_pan,
            order,
            formats,
            scales,
            validations,
        } = self;
        fn rename<T>(m: &mut HashMap<String, T>, old: &str, new: &str) {
            if let Some(x) = m.remove(old) {
                m.insert(new.to_string(), x);
            }
        }
        rename(width_set, old, new);
        rename(cell_scroll, old, new);
        rename(cell_pan, old, new);
        if let Some(f) = column_formats.remove(old) {
            column_formats.insert(new.to_string(), f);
        }
        if hidden.remove(old) {
            hidden.insert(new.to_string());
        }
        for f in formats.iter_mut().filter(|f| f.style_column() == Some(old)) {
            f.style = format!("@{new}");
        }
        let names = (keys.iter_mut())
            .chain(type_casts.iter_mut().map(|(c, _)| c))
            .chain(aggregators.iter_mut().map(|(c, _)| c))
            .chain(order.iter_mut())
            .chain(filter.as_mut().map(|f| &mut f.column))
            .chain(sort.iter_mut().map(|k| &mut k.column))
            .chain(formats.iter_mut().filter_map(|f| f.column.as_mut()))
            .chain(scales.iter_mut().map(|f| &mut f.column))
            .chain(validations.iter_mut().map(|f| &mut f.column));
        for c in names.filter(|c| *c == old) {
            *c = new.to_string();
        }
    }

    /// Drops the state of each column that `has` rejects, and each filter and
    /// rule that reads one.
    pub(super) fn retain_columns(&mut self, has: impl Fn(&str) -> bool) {
        let View {
            // the cursor, the window and its count: positions, not names
            row_cursor: _,
            col_cursor: _,
            row_offset: _,
            col_offset: _,
            frozen_left: _,
            window_offset: _,
            window_rows: _,
            total_rows: _,
            count_key: _,
            jump_bottom: _,
            // about every column, or rows
            search: _,
            selected: _,
            row_height: _,
            colname_ctr: _,
            filter,
            filter_expr,
            sort,
            hidden,
            keys,
            type_casts,
            aggregators,
            column_formats,
            width_set,
            cell_scroll,
            cell_pan,
            order,
            formats,
            scales,
            validations,
        } = self;
        let reads_kept = |pred: &str| {
            crate::sqlexpr::parse(pred)
                .is_ok_and(|e| e.meta().root_names().iter().all(|n| has(n.as_str())))
        };
        filter.take_if(|f| !has(&f.column));
        filter_expr.take_if(|p| !reads_kept(p));
        hidden.retain(|c| has(c));
        sort.retain(|k| has(&k.column));
        keys.retain(|c| has(c));
        type_casts.retain(|(c, _)| has(c));
        aggregators.retain(|(c, _)| has(c));
        column_formats.retain(|c, _| has(c));
        width_set.retain(|c, _| has(c));
        cell_scroll.retain(|c, _| has(c));
        cell_pan.retain(|c, _| has(c));
        order.retain(|c| has(c));
        formats.retain(|f| {
            f.column.as_deref().is_none_or(&has)
                && f.style_column().is_none_or(&has)
                && reads_kept(&f.pred)
        });
        scales.retain(|r| has(&r.column));
        validations.retain(|r| has(&r.column) && reads_kept(&r.pred));
    }

    /// Gives column `to`, a copy, the type, aggregators, format and
    /// set width of `from`.
    pub(super) fn copy_column(&mut self, from: &str, to: &str) {
        fn copy<T: Clone>(l: &mut Vec<(String, T)>, from: &str, to: &str) {
            let found: Vec<T> =
                l.iter().filter(|(c, _)| c == from).map(|(_, x)| x.clone()).collect();
            l.extend(found.into_iter().map(|x| (to.to_string(), x)));
        }
        let View {
            // the cursor, the window and its count: positions, not names
            row_cursor: _,
            col_cursor: _,
            row_offset: _,
            col_offset: _,
            frozen_left: _,
            window_offset: _,
            window_rows: _,
            total_rows: _,
            count_key: _,
            jump_bottom: _,
            // about every column, or rows
            search: _,
            selected: _,
            row_height: _,
            colname_ctr: _,
            // which rows show and in what order: the original decides
            filter: _,
            filter_expr: _,
            sort: _,
            // a copy is a shown, plain column in its own place
            hidden: _,
            keys: _,
            order: _,
            // rules the user made for the original; its cells' scroll
            formats: _,
            scales: _,
            validations: _,
            cell_scroll: _,
            cell_pan: _,
            width_set,
            type_casts,
            aggregators,
            column_formats,
        } = self;
        copy(type_casts, from, to);
        copy(aggregators, from, to);
        if let Some(f) = column_formats.get(from).cloned() {
            column_formats.insert(to.to_string(), f);
        }
        if let Some(&w) = width_set.get(from) {
            width_set.insert(to.to_string(), w);
        }
    }

    /// Back to the first row: the rows or their order changed.
    pub fn to_top(&mut self) {
        (self.window_offset, self.row_cursor, self.row_offset) = (0, 0, 0);
    }

    /// Columns pinned at the left of `n` shown ones: the shown key columns
    /// (VisiData's), or more after `zs` freezes them.
    pub fn pinned(&self, n: usize) -> usize {
        self.frozen_left.max(self.shown_keys()).min(n)
    }

    /// Key columns on screen: they lead the shown columns (`view_plan`).
    pub fn shown_keys(&self) -> usize {
        self.keys.iter().filter(|k| !self.hidden.contains(*k)).count()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchState {
    /// Regex (case-insensitive), or a SQL predicate when `expr`.
    pub pattern: String,
    /// `g/` / `g?`: every visible column; else the cursor column at each `n`.
    pub all_columns: bool,
    /// `?` / `z?`: `n` walks up, `N` down.
    pub backward: bool,
    /// `z/` / `z?`: `pattern` is a SQL predicate (S-21).
    pub expr: bool,
    /// `r` (S-41 C): the key columns (the first visible column without
    /// keys); the cursor column stays.
    pub keys: bool,
    /// highlight-clear (S-69): `n` still searches, no cell marks matches.
    pub unmarked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilterState {
    pub column: String,
    pub regex: String,
}

impl FilterState {
    /// The pattern every engine runs: `regex` ignoring case, as `|` selects
    /// (VisiData's `regex_flags` default `I`). Polars, Python Polars and
    /// DuckDB (RE2) all read the `(?i)` flag.
    pub fn pattern(&self) -> String {
        format!("(?i){}", self.regex)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    pub fn of(descending: bool) -> Self {
        if descending { Self::Desc } else { Self::Asc }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SortKey {
    pub column: String,
    pub order: SortOrder,
}
