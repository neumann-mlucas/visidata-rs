//! Action enum. See S-02. Phase 0 slice.

mod about;
mod ex;
mod kind;
mod logged;
mod plot;

pub(crate) use ex::quote_arg;
pub use kind::Effect;
pub use logged::Logged;
pub use plot::{PlotArg, PlotCmd, PlotRows};

use crate::sheet::JoinHow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    // cursor / scroll — cosmetic
    CursorDown {
        count: Option<usize>,
    },
    CursorUp {
        count: Option<usize>,
    },
    CursorLeft {
        count: Option<usize>,
    },
    CursorRight {
        count: Option<usize>,
    },
    PageDown,
    PageUp,
    GotoTop,
    GotoBottom,
    GotoLeftmost,
    GotoRightmost,
    FreezeColumn,
    /// `'` (VisiData `freeze-col`, S-46 A): a `<col>_frozen` copy of the
    /// current column after it, with its type, aggregators and format.
    FreezeCol,
    UnfreezeAll,
    /// `zs` (VisiData select-before): select rows from the top to the cursor.
    SelectBefore,
    /// `zu` (VisiData unselect-before): unselect rows from the top to the cursor.
    UnselectBefore,
    /// `z}` / `z{` (VisiData select-to-next/prev-selected): select from the
    /// cursor to the next (previous) selected row.
    SelectToSelected {
        forward: bool,
    },
    /// `zc` (VisiData go-col-number): prompt for a column number.
    StartGoColInput,
    /// `zr` (VisiData go-row-number): prompt for a row number.
    StartGoRowInput,
    /// `:go-row-number n`: cursor to view row `n`, 0-based; negative counts
    /// from the end.
    GoRow {
        n: i64,
    },
    /// VisiData sort-asc-add / sort-desc-add, `[` / `]` in the vim profile: add
    /// the cursor column to the sort, or set its direction where it is.
    SortAdd {
        descending: bool,
    },
    /// `z[` / `z]` (VisiData sort-asc-change / sort-desc-change): add the
    /// cursor column to the sort, flip it, or (same direction) drop it; sort
    /// columns after it go.
    SortChange {
        descending: bool,
    },
    /// `gz[` / `gz]` (VisiData sort-keys-asc-add / -desc-add): append the key
    /// columns to the sort.
    SortKeysAdd {
        descending: bool,
    },
    /// `gt` `zt` `gzs` `gzu` `gzt` (VisiData stoggle-rows, stoggle-before,
    /// select-after, unselect-after, stoggle-after).
    SelectRows {
        span: RowSpan,
        op: SelOp,
    },
    /// `g,` / `gz,` (VisiData select-equal-row / select-exact-row): rows equal
    /// to the cursor row in every visible column; shown text, or typed values.
    SelectEqualRow {
        typed: bool,
    },
    /// `z,` (VisiData select-exact-cell): rows whose typed value in the cursor
    /// column equals the cursor cell's (`,` compares text).
    SelectExactCell,
    /// `Ctrl+Left` / `Ctrl+Right` (VisiData go-left-page / go-right-page):
    /// one screen of columns.
    PageCols {
        right: bool,
    },
    /// `Q` (VisiData quit-sheet-free): `q`, and the sheet is not kept for `gU`.
    QuitSheetFree,
    /// `gU` (VisiData undo-last-quit): the last sheet `q` closed, back on top.
    UndoLastQuit,
    /// `c` (VisiData go-col-regex): prompt for a regex, go to the next column
    /// whose name matches.
    StartGoColRegexInput,
    /// `{` / `}` (VisiData go-prev/next-selected): cursor to the previous
    /// (next) selected row.
    GotoSelected {
        forward: bool,
    },
    /// `z<` / `z>` (VisiData go-prev/next-null): up (down) the column to a null.
    NullChange {
        forward: bool,
    },
    /// `g[` / `g]` (VisiData sort-keys-asc/desc): sort by the key columns,
    /// replacing the sort.
    SortKeys {
        descending: bool,
    },
    /// `M` (VisiData melt): unpivot the non-key columns, keys kept.
    Melt,
    /// `gM` (VisiData melt-regex): ask for the regex of a [`Self::MeltRegex`].
    StartMeltRegexInput,
    /// Unpivot the non-key columns whose name matches `regex`: the capture
    /// groups split the name into the melt's variables and its value column.
    MeltRegex {
        regex: String,
    },
    /// `T` (VisiData transpose): columns as rows (`Sheet::transpose_from`).
    Transpose,
    /// `:corr` (S-76): correlation matrix of the numeric columns.
    Corr,
    /// `:qq` (S-76): normal QQ plot of the cursor column.
    Qq,
    /// `gF` (VisiData freq-keys): freq over all key columns together.
    FreqKeys,
    /// `zEnter` (VisiData open-cell): the cursor cell's list or dict as a sheet.
    /// On a freq sheet it is [`Action::DiveExcept`], as VisiData binds it there.
    OpenCell,
    /// `:join-cols` on a columns sheet (VisiData join-cols, S-46 B3): a new
    /// text column joining the selected columns' values.
    JoinCols,
    /// `:addcol-aggregate <aggs> [col=…] [by=…] [order=…] [name=…] [cast=…]`
    /// (VisiData addcol-aggregate, S-46 B4, S-94): a column per aggregator.
    /// Without `col=`, of the cursor column, within the key groups, in the
    /// sheet's sort.
    AddColAggregate {
        aggs: Vec<String>,
        params: crate::sheet::AggParams,
    },
    /// `:addcol-rank-sheet` (VisiData addcol-rank-sheet, S-46 B4): the rank
    /// of each row's key values.
    AddColRankSheet,
    /// `:addcol-source` (VisiData addcol-source, S-69): the cursor column,
    /// an expression column (`=`), added to the sheet this one was made from.
    AddColSource,
    /// `zEnter` / `gzEnter` on a freq sheet (VisiData dive-except,
    /// dive-except-selected): the source rows outside the cursor row's
    /// (selected rows') bins.
    DiveExcept {
        selected: bool,
    },
    /// `g&` / `:join-all <how>` (VisiData join-sheets-all): this sheet joined
    /// with every other sheet on the stack, top down, on its key columns.
    JoinAll {
        how: JoinHow,
    },
    /// `&` on the columns sheet (VisiData join-sheets-cols, S-101): join the
    /// sheets of the selected columns, with those columns as the join keys.
    JoinSheetsCols {
        how: JoinHow,
    },
    /// `gz%` on the columns sheet: [`Self::TypeCastFloatSi`] of each selected column.
    TypeFloatSiSelected,
    /// `gz@` on the columns sheet: [`Self::TypeCastCustomDate`] of each selected column.
    TypeCustomDateSelected {
        fmt: String,
    },
    /// `o` / `Ctrl+S` / `&` (VisiData open-file, save-sheet, join-sheets-top2):
    /// the ex prompt holding `cmd ` (`join` adds the sheet below).
    ExPrompt {
        cmd: &'static str,
    },
    /// `zo` (VisiData open-cell-file): open the path in the cursor cell.
    OpenCellFile,
    /// VisiData open-url (S-69): `$BROWSER` with the cursor cell's text.
    OpenUrl,
    /// VisiData highlight-clear (S-69): stop marking the last search's matches.
    HighlightClear,
    /// `_` (VisiData resize-col-max): toggle the column between full and default width.
    ResizeColMax,
    /// `g_` (VisiData resize-cols-max, S-61): every visible column to full
    /// width; when all are full already, back to default.
    ResizeColsMax,
    /// `z-` (VisiData resize-col-half, S-61): halve the column's width.
    ResizeColHalf,
    /// `:width N` / `:widths N` (VisiData resize-col-input / resize-cols-input,
    /// S-61): the current column's width, or (`all`) every visible column's.
    SetWidth {
        width: u16,
        all: bool,
    },
    /// `z_` / `gz_`: prompt for the width.
    StartWidthInput {
        all: bool,
    },
    /// `v` (VisiData toggle-multiline, S-68): the cursor row's height between
    /// one line and `DEFAULT_ROW_HEIGHT`; on a plot, the grid lines.
    ToggleMultiline,
    /// `:height N` (VisiData resize-height-input, S-68): the cursor row's height in lines.
    SetRowHeight {
        height: u16,
    },
    /// `zv`: prompt for the row height.
    StartHeightInput,
    /// `gzv` (VisiData resize-height-max, S-68): the height that shows every
    /// cell of the cursor row whole.
    RowHeightMax,
    /// `zj` `zk` (VisiData scroll-cells-down/up, S-68): the cursor column's
    /// tall cells one line further down or back up.
    ScrollCells {
        down: bool,
    },
    /// `gzj` `gzk` (VisiData scroll-cells-bottom/top, S-68): the cursor
    /// column's tall cells show their last lines, or their first.
    ScrollCellsEnd {
        bottom: bool,
    },
    /// `zh` `zl` (VisiData scroll-cells-left/right, S-101): the cursor
    /// column's cells scroll sideways by its width less 2.
    PanCells {
        right: bool,
    },
    /// `gzh` `gzl` (VisiData scroll-cells-leftmost/rightmost, S-101): the
    /// cursor column's cells show their start, or their end.
    PanCellsEnd {
        right: bool,
    },
    /// `z` and an arrow (VisiData scroll-up …, S-101): the view and the cursor
    /// move `scroll_incr` rows or columns; `down` and `right` are -1, 0 or 1.
    ScrollView {
        down: i8,
        right: i8,
    },
    /// VisiData scroll-leftmost/rightmost (S-101): the view scrolls until the
    /// cursor column is at its left or right edge.
    ScrollColEdge {
        right: bool,
    },
    /// VisiData resize-col-max-all / resize-cols-max-all (S-101): as `_` and
    /// `g_`, by the longest value of all rows.
    ResizeMaxAll {
        all: bool,
    },
    /// `^V` (VisiData show-version).
    ShowVersion,
    /// `g%` (VisiData setcol-precision-input): prompt for float precision;
    /// on the columns sheet, type-float-selected.
    SetcolPrecisionInput,
    HideCol,
    UnhideAll,
    KeyCol, // toggle on current column
    /// `z!`: the current column is no longer a key.
    UnkeyCol,
    UnkeyAll,
    StartRenameColInput,
    RenameCol {
        new_name: String,
    },
    /// `z^` / `g^` / `gz^` (S-43 A): name columns after the selected rows'
    /// (else the cursor row's) cells. `all`: every visible column, else the
    /// cursor's; `overwrite`: named ones too, else only `column_<n>` / empty.
    RenameColsFromRows {
        all: bool,
        overwrite: bool,
    },
    TypeCastInt,
    TypeCastFloat,
    TypeCastString,
    TypeCastDate,
    /// `:type datetime` / `:type date-only`: `@`'s cast, its type named
    /// rather than picked from the rows shown (sessions).
    TypeCastDateAs {
        time: bool,
    },
    TypeCastCurrency,
    /// VisiData type-decimal (S-69): exact decimal; `(12.34)` reads as -12.34.
    TypeCastDecimal,
    /// `:type json` (S-22 C): decode JSON text into lists / structs.
    TypeCastJson,
    /// `z#` / `:type len` (VisiData type-len, S-46 B2): show each value's
    /// length, a view cast as `#`.
    TypeCastLen,
    /// `z~`: drop the current column's type; it shows as it was read.
    TypeAny,
    /// `z%` / `:type floatsi` (VisiData type-floatsi, S-68): text with SI
    /// suffixes (`1.2k`, `5u`) as floats.
    TypeCastFloatSi,
    /// `z@` (VisiData type-customdate, S-68): prompt for a date format.
    StartCustomDateInput,
    /// `:type customdate <fmt>`: text parsed with strptime format `fmt`, shown in it.
    TypeCastCustomDate {
        fmt: String,
    },

    // search / filter / sort
    SearchNext,
    SearchPrev,
    SetFilter {
        column: String,
        regex: String,
    },
    ClearFilter,
    SortAsc,
    SortDesc,
    SetSort {
        column: String,
        descending: bool,
    },
    ClearSort,

    // derived sheets
    OpenFreqTable,
    OpenSheetSwitcher,
    /// `gS` (VisiData sheets-all, S-46 B5): the sheet list plus the sheets
    /// quit since the start.
    OpenSheetsAll,
    /// `:pivot <index,…> <on> <values> [agg=<agg>]` (S-85: several index
    /// columns).
    Pivot {
        index: Vec<String>,
        on: String,
        values: String,
        agg: String,
    },
    Unpivot {
        on: Vec<String>,
        index: Vec<String>,
    },
    Diff {
        path: String,
        keys: Vec<String>,
    },
    Tail {
        path: String,
        follow: bool,
    },
    SubmitRow,
    /// `g<CR>`: like `SubmitRow` for every selected row (freq dive).
    SubmitSelected,

    // sidebar (S-23 A)
    /// `:plan`, `P`: the sidebar's plan page → optimized plan → closed.
    TogglePlanPanel,
    /// `b`: open the sidebar on its last page, or close it.
    ToggleSidebar,
    /// `:footer` (S-36 C): the aggregator rows on or off (`disp_footer`).
    ToggleFooter,
    /// `:graph-grid` on a plot: grid lines on or off (`disp_graph_grid`).
    ToggleGraphGrid,
    /// `gm` (S-36 E): the macros sheet.
    MacroSheet,
    /// `z<C-s>`: commit a sheet's pending changes (the macros and options sheets').
    CommitSheet,
    /// `O` (S-37 P0c): the options sheet.
    OptionsSheet,
    /// `Alt+M`: ask for the name of [`Action::MemoCell`].
    StartMemoCell,
    /// `:memo-cell <name>` (VisiData memo-cell, S-101): store the cursor
    /// cell's typed value; SQL expressions read it by that name.
    MemoCell {
        name: String,
    },
    /// `Alt+Shift+M` / `:open-memos` (VisiData open-memos, S-101).
    OpenMemos,
    /// `D` `zD` `gD` (S-103): the commands that ran, as a sheet.
    CommandLog {
        scope: crate::sheet::LogScope,
    },
    /// `:save-cmdlog <path>` (`<C-d>`, S-103): the log as an ex script.
    SaveCommandLog {
        path: String,
    },
    /// `x` on a command log: run the cursor row's command.
    ReplayRow,
    /// `gx` on a command log: run every row.
    ReplayAll,
    /// `<C-k>`: drop the steps of a replay that have not run.
    ReplayStop,
    /// `theme-input`: `:set theme ` with the colorschemes listed.
    ThemeInput,
    /// `theme-default`: option `theme` back to `dark`.
    ThemeDefault,
    /// `Ctrl+G`: next page (column → cell → help → plan), opening it.
    CycleSidebar,
    /// `:sidebar <page>`.
    ShowSidebar {
        page: SidebarPage,
    },

    // selection (VisiData style)
    ToggleSelectRow,
    SelectRow,
    UnselectRow,
    SelectAll,
    UnselectAll,
    /// `|` `\` `g|` `g\`: rows whose cursor column (`all`: any visible
    /// column) matches `regex`, selected or (`unselect`) unselected.
    SelectByRegex {
        regex: String,
        unselect: bool,
        all: bool,
    },
    StartSelectInput {
        unselect: bool,
        all: bool,
    },
    SelectEqualCell, // `,` → rows whose current column equals the cursor cell
    /// VisiData select-equal-selected (S-69): rows whose current column holds
    /// a value of a selected row.
    SelectEqualSelected,
    /// VisiData select-first (S-69), on a freq sheet: select the parent's
    /// first row of each bin.
    SelectFirst,
    /// VisiData clean-names (S-69): every visible column name as an
    /// identifier (`First Name` → `First_Name`), one undo step.
    CleanNames,
    /// VisiData addcol-histogram (S-69): a column of `■` bars as long as the
    /// current column's value, as a derived column.
    AddColHistogram,
    /// `w`, `:addcol-window <before> <after>` (VisiData addcol-window,
    /// S-77 §2): a column listing the current column's values around each row.
    AddColWindow {
        before: usize,
        after: usize,
    },
    /// `:bin [n | edge…]` (S-77 §1): a column `<col>_bin` naming each row's
    /// range of the current column, the ranges `F` counts with
    /// `numeric_binning`. `edges` as typed: none, `histogram_bins` ranges;
    /// one, that many; more, these edges (ascending numbers).
    Bin {
        edges: Vec<String>,
    },
    /// VisiData addcol-sparkline (S-69): a column with a `▁▂▃▄▅▆▇` sparkline
    /// over each row's numeric visible non-key columns.
    AddColSparkline,
    DupSelected, // `"` → new sheet with selected rows only
    /// `:select` / `:unselect` / `z|` / `z\`: rows where a SQL predicate holds (S-21).
    SelectExpr {
        expr: String,
        unselect: bool,
    },
    /// `z|` / `z\` → prompt for a predicate.
    StartSelectExprInput {
        unselect: bool,
    },
    /// Rows whose current-column value already occurred above, in view order.
    SelectColDuplicates,
    /// Rows that repeat an earlier row, by keys or all visible columns.
    SelectDuplicateRows,
    /// Rows whose cast failed: in the current column, or any visible one.
    SelectErrors {
        all: bool,
    },
    /// `n` random view rows; selected ones stay selected.
    SelectRandom {
        n: usize,
    },
    /// The `n` view rows before and after each selected row.
    SelectAround {
        n: usize,
    },
    /// New sheet of `n` random view rows.
    RandomRows {
        n: usize,
    },
    /// New sheet keeping each key's first row (all columns when no keys).
    DedupeRows,
    /// `y` `gy` `zy` `gzy` (S-18 A): copy the cursor row / selected rows /
    /// cursor cell / current column of selected rows to the register.
    CopyRow,
    CopySelected,
    CopyCell,
    CopyCells,
    /// `Y` `gY` `zY` `gzY` (S-18 B): the same, as text to the system clipboard.
    SysCopyRow,
    SysCopySelected,
    SysCopyCell,
    SysCopyCells,
    /// VisiData syscopy-colname (S-101): the column's name to the system clipboard.
    SysCopyColName,
    /// `zP` `gzP` (S-18 G): the system clipboard's text (or the last
    /// terminal paste) into cells from the cursor / into selected rows,
    /// columns from the cursor rightwards.
    SysPasteCells,
    SysPasteCellsSelected,
    /// `zp` `gzp` (S-18 D): the copied cell into the cursor cell / the copied
    /// cells into the current column of selected rows (repeated to fill).
    PasteCell,
    PasteCells,
    /// `zx` `gzx`: copy the cursor cell / selected rows' cells, then null them.
    CutCell,
    CutCells,
    /// `zd` `gzd`: null the cursor cell / the current column of selected rows.
    DeleteCell,
    DeleteCells,
    /// `d` `gd` `x` `gx` (S-18 E): delete the cursor row / selected rows;
    /// `x` `gx` copy them to the register first.
    DeleteRow,
    DeleteSelected,
    CutRow,
    CutSelected,
    /// `a` `ga` (S-18 F): blank rows after the cursor row; `ga` asks how many.
    AddRow,
    StartAddRowsInput,
    AddRows {
        count: usize,
    },
    /// `p` `P`: the copied rows (`y` `gy`) after / before the cursor row.
    PasteAfter,
    PasteBefore,
    /// `A`: a new empty sheet with one column, `A`.
    OpenNew,
    /// `:earlier n` / `:later n` (S-20): `n` undo states back (`n < 0`: on)
    /// in the order they were made, across branches.
    TimeWalk {
        n: i64,
    },
    /// `:undotree`: a sheet of the current sheet's undo states.
    OpenUndoTree,
    /// `` ` `` (S-67 §4): the directory sheet of the active sheet's directory's parent.
    OpenDirParent,
    /// `(` `z(` (S-22): struct column → a column per field, `depth` levels.
    ExpandCol {
        depth: usize,
    },
    /// `z(` `gz(` (`all`): ask how many levels.
    StartExpandDepthInput {
        all: bool,
    },
    /// `g(` `gz(`: every visible struct column, `depth` levels.
    ExpandCols {
        depth: usize,
    },
    /// `)` `z)`: fold expanded columns back into their struct, `depth` levels
    /// (0: all the way).
    ContractCol {
        depth: usize,
    },
    /// `z)` `gz)` (`all`): ask how many levels.
    StartContractDepthInput {
        all: bool,
    },
    /// `g)` `gz)`: every expanded column, `depth` levels.
    ContractCols {
        depth: usize,
    },
    /// `zM`: a sheet with a row per item of the current column.
    UnfurlCol,
    /// `C` / `gC` (S-25 P3): the columns sheet of this sheet / of all sheets.
    OpenColumns,
    OpenColumnsAll,
    /// Columns sheet `g!` / `gz!`: key / unkey the selected rows' columns.
    KeySelected {
        on: bool,
    },
    /// Columns sheet `g#` `g%` `g~` `g@` `g$`: type the selected rows' columns
    /// (`g%` elsewhere: the `:precision` prompt).
    TypeSelected {
        name: &'static str,
    },
    /// `+` `z+` (`memo`) / columns sheet `g+` (`selected`) (S-25 P4): ask
    /// for aggregator names.
    StartAggregateInput {
        memo: bool,
        selected: bool,
    },
    /// `+`: add aggregators (space-separated) to the current column.
    AggregateCol {
        names: String,
    },
    /// Columns sheet `g+`: to the selected rows' columns; none selected:
    /// every visible non-key column.
    AggregateCols {
        names: String,
    },
    /// `z+`: their values over the selected rows (all when none), in the status line.
    MemoAggregate {
        names: String,
    },

    // ex-line
    StartExInput,
    ExCommand(String), // raw command text, parsed at dispatch
    /// `vd.bind(layer, keys, function() … end)`: index of the Lua callback.
    Lua(usize),
    /// `:name args` for a `vd.command`: its callback and the argument text.
    LuaCommand {
        id: usize,
        args: String,
    },

    // persist current sheet to disk; extension decides writer
    Save {
        path: String,
    },
    /// `:save-col` / `:save-col-keys` (S-101): the cursor column, with the key
    /// columns before it or alone.
    SaveCols {
        path: String,
        keys: bool,
    },
    /// View as a reproducible Polars (.py) or DuckDB SQL (.sql) script.
    Export {
        path: String,
    },

    // data shaping
    Join {
        source: String,
        keys: Vec<String>,
        how: JoinHow,
    },
    Derive {
        name: String,
        expr: String,
    },
    /// `:lookup` (S-36 A): columns of `source` (a sheet or file) matched by
    /// `key` = their `their_key`; `cols`: (their column, new name).
    Lookup {
        source: String,
        key: String,
        their_key: String,
        cols: Vec<(String, String)>,
    },
    Sql {
        query: String,
    },
    /// `:exec-sql`: statements run in the active sheet's `.duckdb` file.
    ExecSql {
        sql: String,
    },
    /// VisiData setcol-fake (S-70): the selected rows of the current column
    /// := fake values of `kind`; equal values get equal fakes.
    SetColFake {
        kind: String,
    },
    /// `:fake-mask` (S-70): every row of the current column := a fake of
    /// `kind` that only the value, the column and `fake_seed` decide.
    FakeMask {
        kind: String,
    },
    /// `:addcol-shell` (VisiData addcol-shell, S-99): a column of the
    /// command's output per row. Commands start `delay_ms` apart.
    AddColShell {
        command: String,
        delay_ms: u64,
    },
    /// `:setexpr`, `g=`: current column := SQL expression, selected rows.
    SetExpr {
        expr: String,
    },
    /// `z=` (VisiData setcell-expr, S-68): prompt for an expression for the cursor cell.
    StartSetCellExprInput,
    /// `:setcell-expr`: the cursor cell := SQL expression over its row.
    SetCellExpr {
        expr: String,
    },
    /// `:filter-expr`: keep rows where the predicate holds; `None` clears.
    SetFilterExpr {
        expr: Option<String>,
    },
    /// `:color <col|*> <pred> <style>` (S-27 A): paint cells (or rows, `None`)
    /// where the predicate holds. A style `@<column>` takes each row's style
    /// from that column's cell (S-69).
    Color {
        column: Option<String>,
        pred: String,
        style: String,
    },
    /// `:scale <col> [low high]` (S-27 B): cell background from `low` (the
    /// column's min) to `high` (its max).
    Scale {
        column: String,
        colors: Option<(String, String)>,
    },
    /// `:databar <col>`: a bar under each cell, its length the value's share
    /// of the column's range.
    DataBar {
        column: String,
    },
    /// `:color-cell-from-col <col>`, `:color-row-from-col <col>` (VisiData's,
    /// S-69): the cursor column's cells, or the rows, styled by `from`'s cell.
    ColorFromCol {
        row: bool,
        from: String,
    },
    /// `:nocolor [col|*]`: drop the rules on a column (`*`: row rules); none: all.
    NoColor {
        column: Option<String>,
    },
    /// `:validate <col> [pred]` (S-36 D): edits of `column` must keep `pred`;
    /// none clears it.
    Validate {
        column: String,
        pred: Option<String>,
    },
    /// `:validations`: list the `:validate` rules.
    Validations,
    /// `:handlers` (S-40 A): a sheet of the `vd.on` handlers.
    Handlers,
    /// `:trust [view|off]` (S-40 B): run the project's `.vdrs.lua` from now
    /// on, show it, or stop trusting it.
    Trust {
        arg: Option<String>,
    },
    SetCol {
        value: String,
    },
    /// `e` / `:edit <value>`: the cursor cell := value (empty = null) (S-18 C).
    EditCell {
        value: String,
    },
    /// `e`: prompt prefilled with the cursor cell.
    StartEditInput,
    /// `Ctrl+O` (VisiData sysedit-cell, S-78 §1): the cursor cell in
    /// `$EDITOR`; a changed text becomes an [`Action::EditCell`].
    SysEditCell,
    /// VisiData addcol-aggr (S-101): on a pivot sheet, a column per aggregator
    /// in `agg` (names split by blanks) of the source of `column` (`None`:
    /// the current one).
    AddColAggr {
        agg: String,
        column: Option<String>,
    },
    /// `gCtrl+O`: on a directory sheet, the selected files in `$EDITOR` one
    /// after another (VisiData sysopen-rows, S-101). Elsewhere, ask for the
    /// format of [`Action::SysEditRows`].
    SysEditSelected,
    /// `:sysedit-selected <format>` (S-101): the selected rows in `$EDITOR`,
    /// as a file of `format` (one of [`crate::sheet::EDIT_FORMATS`]); the
    /// cells changed there are set.
    SysEditRows {
        format: String,
    },
    /// `y` / `gy` on a directory sheet (VisiData copy-row / copy-selected,
    /// S-101): copy the cursor row's file, or the selected ones, into `dir`.
    CopyFiles {
        selected: bool,
        dir: String,
    },
    /// `ge`: prompt for `:setcol` (current column, selected rows).
    StartSetColInput,
    StartSetExprInput,
    HideUniform,
    DupSheet,
    Describe,
    /// `Ctrl+P` (VisiData open-statuses, S-68): the status messages so far.
    OpenStatuses,
    /// `Ctrl+E` / `gCtrl+E` (VisiData error-recent / errors-all): the last
    /// error, or every error so far.
    Errors {
        all: bool,
    },
    /// `zCtrl+E` (VisiData error-cell): why the cursor cell is an error.
    ErrorCell,
    /// `Ctrl+T` (VisiData threads-all): the background jobs running.
    OpenJobs,
    /// `gO` (VisiData open-config): `init.lua` in `$EDITOR`, then reloaded.
    OpenConfig,
    /// `gI` (VisiData describe-all, S-68): `I` of every sheet on the stack, in one sheet;
    /// on the sheets list, of the selected sheets (describe-selected, S-78 §2).
    DescribeAll,
    /// `zF` (VisiData freq-summary, S-68): one row for all rows, one for the selected.
    FreqSummary,
    PivotCurrent,
    StartDiffInput,
    Undo,
    /// `zU` (VisiData undo-redo-input, S-69; `undo`) / redo-input: undo the
    /// last change (`undo`), then open the prompt that made it with its text.
    RedoInput {
        undo: bool,
    },
    Redo,

    // input modes
    /// `/` `?` (cursor column) and `g/` `g?` (all columns), as VisiData.
    StartSearchInput {
        all_columns: bool,
        backward: bool,
    },
    /// `r` (VisiData search-keys): regex over the key columns.
    StartSearchKeysInput,
    /// `z/` / `z?`: search by SQL predicate.
    StartSearchExprInput {
        backward: bool,
    },
    /// `=`: new column from a SQL expression.
    StartDeriveInput,
    StartFilterInput,
    SubmitInput,
    CancelInput,
    InputBackspace,
    /// Vim profile `Esc` in a prompt: line-editor normal mode (S-26 E).
    InputNormal,

    // sheet stack
    PopSheet,
    /// `:q!`: pop without the unsaved-edits question.
    ForcePopSheet,

    // meta
    Quit,
    /// `:qa!` / `:quit!`: quit without the unsaved-edits question.
    ForceQuit,
    /// `<C-c>`: drop the active sheet's background jobs (VisiData cancel-sheet).
    CancelJobs,
    /// `g<C-c>`: drop every background job (VisiData cancel-all).
    CancelAllJobs,
    RepeatLast,
    Redraw,
    /// `:open <path>` (S-29): a file as a new sheet, as on the command line.
    /// `:open path [format]`: `format`, a built-in kind or a Lua loader's
    /// name (S-40 C2).
    Open {
        path: String,
        format: Option<String>,
    },
    /// `g Ctrl+S` / `:save-all <path>` (VisiData save-all, S-46 B7): every
    /// sheet on the stack, to a directory (`path/`) or one `.duckdb` file.
    SaveAll {
        path: String,
    },
    /// `gCtrl+S` on the sheets list (VisiData save-selected, S-101).
    SaveSelected {
        path: String,
    },
    /// `gCtrl+R` on the sheets list (VisiData reload-selected, S-101): the
    /// selected sheets, or all if none is selected.
    ReloadSelected,
    /// `gzCtrl+C` / `zCtrl+C` on the sheets list (VisiData cancel-rows /
    /// cancel-row, S-101): the jobs of the selected sheets, or the cursor row's.
    CancelRows {
        selected: bool,
    },
    /// `gP` / `:open-syspaste [filetype]` (VisiData open-syspaste, S-46 B6):
    /// the clipboard's text as a new sheet `syspaste` of that filetype.
    OpenSysPaste {
        format: String,
    },
    /// `:cursor <row> [column]`: row counts from 1 in the view.
    SetCursor {
        row: u64,
        column: Option<String>,
    },
    /// `:source <path>`: run an ex script (a session), a line per step.
    Source {
        path: String,
    },
    /// `:select-ids 3,7`: select rows by id (sessions, S-29 C).
    SelectIds {
        ids: Vec<u64>,
    },
    /// `:hide <column>`: hide a column by name (already hidden: nothing).
    HideNamed {
        column: String,
    },
    /// `:patch cells <column> <file>` / `:patch rows <file>` (sessions):
    /// pasted cells or added rows, saved by `:mksession` as parquet.
    Patch {
        column: Option<String>,
        path: String,
    },
    /// `:s/pattern/replacement/[g][i]` (S-28): the current column of the
    /// selected rows (none: of the view), Rust regex replacement (`$1`).
    Substitute {
        pattern: String,
        replacement: String,
        all: bool,
    },
    /// `*` `g*` `gz*`: prompt for `search/replace`.
    StartSubstInput {
        mode: SubstMode,
    },
    /// What the `*` prompt answers: replace every match, VisiData style.
    SubstPrompted {
        pattern: String,
        replacement: String,
        mode: SubstMode,
    },
    /// `:hits <text>` (S-28 B): a sheet of the active sheet's search hits.
    Hits {
        needle: String,
    },
    /// `:stats` (S-30 C): the selection's status-line stats to the clipboard, as TSV.
    CopyStats,
    /// `zn` (S-30 B): prompt for the cursor cell's note, the old one filled in.
    StartNoteInput,
    /// `:note <text>`: the cursor cell's note; empty deletes it.
    SetNote {
        text: String,
    },
    /// `:notes`: a sheet of this file's notes; `Enter` jumps to the cell.
    Notes,
    /// `za` (S-31): prompt for an empty column's name.
    StartAddColInput,
    /// `:addcol <name>`: an empty text column.
    AddCol {
        name: String,
    },
    /// `i`: a new column numbering the view's rows 1…n.
    AddColIncr,
    /// `:addcol-incr-key` (S-41 E): `i`, restarting at each change of the
    /// key columns' values.
    AddColIncrKey,
    /// `gi`: the current column of the selected rows := 1…k.
    SetColIncr,
    /// `gza` `zi` `gzi` (S-68): prompt for the number the command takes.
    StartNumberInput {
        ask: NumberAsk,
    },
    /// `gza` (VisiData addcol-bulk): `n` empty columns after the cursor, one undo step.
    AddColsBulk {
        n: usize,
    },
    /// `zi` (VisiData addcol-incr-step): `i` with values base·step, (base+1)·step, …
    AddColIncrStep {
        step: i64,
    },
    /// `gzi` (VisiData setcol-incr-step): `gi` with values base·step, (base+1)·step, …
    SetColIncrStep {
        step: i64,
    },
    /// `f`: fill the current column's empty cells from above.
    SetColFill,
    /// `;`: prompt for a regex with capture groups.
    StartCaptureInput,
    /// `Alt++` / `Alt+-` (S-32): one more / fewer decimal in this float column.
    PrecisionMore,
    PrecisionLess,
    /// `:precision [N]`: N decimals in this float column; none clears.
    SetPrecision {
        digits: Option<u8>,
    },
    /// `:fmtstr [fmt]` (S-35 C2): the current column's `fmtstr`, as the
    /// columns sheet sets it; none clears.
    SetFmtstr {
        fmt: String,
    },
    /// `:setcol-format-enum k=v …` (S-101): the text each value shows as;
    /// none clears.
    SetFormatEnum {
        map: String,
    },
    /// `z'` (VisiData setcol-freeze, S-101): a frozen copy takes the column's
    /// place; the original is hidden.
    SetColFreeze,
    /// `:addcol-split` (S-101): the column's text split at a regex, as a list.
    AddColSplit {
        pattern: String,
    },
    /// `:set name [value]` (S-38 A): a data option for this run; no value
    /// shows it.
    SetOption {
        name: String,
        value: Option<String>,
    },
    /// `H` `L` `gH` `gL` (S-34): move the current column `by` places in its
    /// section; `i64::MIN` / `MAX`: to its first / last place.
    SlideCol {
        by: i64,
    },
    /// `zH` / `zL`: prompt for how many places to slide.
    StartSlideInput {
        left: bool,
    },
    /// `:order col…` (S-34): these columns first, in this order; the rest
    /// follow as they are.
    Order {
        columns: Vec<String>,
    },
    /// `:capture <regex>`: a struct column `<col>_re` of the groups.
    Capture {
        pattern: String,
    },
    /// `:plot <x> <y,…> [by=<col,…>] [top=<n>]` (S-23 C1, S-77 §4, S-85): a
    /// plot sheet of the view; with `by`, a series per group, `top` at most.
    Plot {
        x: String,
        ys: Vec<String>,
        by: Vec<String>,
        top: u32,
    },
    /// `:line <x> <y,…> [by=<col,…>] [top=<n>]` (S-71 §2): a line plot.
    Line {
        x: String,
        ys: Vec<String>,
        by: Vec<String>,
        top: u32,
    },
    /// `:map <lon> <lat> [by=<col,…>]` (S-71 §3): points over the world map.
    Map {
        lon: String,
        lat: String,
        by: Vec<String>,
    },
    /// `:bar <x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]` (S-71 §4,
    /// S-77 §4): a bar per row, or per label with `agg`; grouped with more
    /// values or `by` columns.
    BarColumns {
        label: String,
        values: Vec<String>,
        agg: Option<String>,
        by: Vec<String>,
        top: u32,
    },
    /// `:bar`: the frequency table as bars.
    Bars,
    /// On a plot (S-23 C3): `H` `L` `J` `K` make the cursor box thinner,
    /// wider, taller, shorter by a character cell.
    PlotResize {
        wider: i8,
        taller: i8,
    },
    /// A command that only a plot has (S-102).
    OnPlot(PlotCmd),
    /// `_`: zoom to fit everything.
    ZoomAll,
    /// `zz`: zoom to the cursor box.
    ZoomCursor,
    /// `.` (VisiData plot-column): the cursor column against the numeric key column.
    PlotColumn,
    /// `:line-column` (S-64, leader `p l`): `.`'s columns as a line plot.
    LineColumn,
    /// `g.` (plot-numerics): every visible numeric non-key column against it.
    PlotNumerics,
    /// `Z` / `:split`, `:vsplit` (S-23 B): a second pane with the sheet under this one.
    SplitPane {
        vertical: bool,
    },
    /// `gZ`: back to one pane.
    ClosePane,
    /// `Tab`: focus the other pane.
    FocusPane,
    /// `gTab`: swap the panes on screen.
    SwapPanes,
    /// `<C-r>` / `:refresh` (S-30 A): rebuild a derived sheet from its parent's current view.
    Refresh,
    /// `zCtrl+R` (VisiData reload-rows, S-69): read the file again; the
    /// columns stay (types, widths, derived columns), edits to rows go.
    ReloadRows,
    /// `z<C-h>` / `:help` (S-26 A5): a sheet of the bindings.
    HelpCommands,
    /// `<C-^>`: the sheet under this one comes to the top (VisiData `jump-prev`).
    JumpPrev,
    /// `<A-1>` … `<A-0>`: the open sheet with this number (S-101), its place
    /// in opening order.
    JumpSheet {
        n: usize,
    },
    /// `:jump-sheet`: the open sheet with this name.
    JumpSheetNamed {
        name: String,
    },
    /// `g<C-^>`: the bottom sheet of the stack comes to the top.
    JumpFirst,
    /// `g>` `g<`: this sheet gives way to the next or previous file or table
    /// of the list it was opened from.
    OpenSibling {
        next: bool,
    },
    /// `:rename-sheet`.
    RenameSheet {
        name: String,
    },
    /// `:guard-sheet`: closing this sheet asks first, also without edits.
    GuardSheet {
        on: bool,
    },
    /// `<C-z>`: suspend to the shell (unix).
    Suspend,
    /// Back / forward in the jumplist (S-26 A7; vim profile `<C-o>` / `<C-i>`).
    JumpBack,
    JumpForward,
    /// `:jumps`: the jumplist as a sheet.
    Jumps,
    /// `V` / `:visual-block` (vim `<C-v>`, S-26 C): start (or end) a visual row range / cell block.
    Visual {
        block: bool,
    },
    /// `:reselect` (vim profile `gv`): the last visual range again.
    Reselect,
    /// Vim profile motions (S-26 D). `<C-d>` / `<C-u>`: half a screen.
    HalfPage {
        down: bool,
    },
    /// `H` `M` `L`: the cursor to the screen's top / middle / bottom row (0, 1, 2).
    ScreenRow {
        at: u8,
    },
    /// `zt` `zz` `zb`: scroll so the cursor row is at the top / middle / bottom.
    ScrollTo {
        at: u8,
    },
    /// `w` `b` `e`: the next / previous / last non-empty cell of the row (1, -1, 2).
    CellMotion {
        to: i8,
    },
    /// `}` `{`: the next / previous row whose value in this column differs.
    ValueChange {
        forward: bool,
    },
    /// Vim profile `d` `y` `c` (S-26 D3): wait for a motion or text object,
    /// then delete (cut) / copy / set its rows or cells. `count` multiplies.
    Operator {
        op: char,
        count: Option<usize>,
    },
    /// Vim profile `"`: the next key names the register of the next yank,
    /// cut or paste (S-26 D2).
    RegisterPrefix,
    /// Vim profile `m{a-z}` / `'{a-z}`: set / go to a mark (S-26 D4).
    SetMark,
    GoMark,
    /// Vim profile `q{a-z}` / `@{a-z}` `@@`: record / play a macro in a
    /// register (S-26 D4, S-19 machinery); `q` again stops.
    RecordMacro,
    PlayMacro,
    /// `:registers`: the registers as a sheet.
    Registers,
    /// `*` `#`: search this column for the cursor cell's value.
    SearchCell {
        backward: bool,
    },
    /// `:link` / `:unlink`: refresh on activation when the parent changed.
    Link {
        on: bool,
    },
    /// `:mksession [path]`: write the sheet stack as an ex script.
    MkSession {
        path: Option<String>,
    },
    /// `m` (S-19): start recording a macro; again: stop and ask for its key.
    ToggleMacroRecord,
    /// A macro's steps, played one at a time once background jobs finish.
    Macro(Vec<Action>),
}

/// What a [`Action::StartNumberInput`] prompt asks for, and the command it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberAsk {
    AddColsBulk,
    AddColIncrStep,
    SetColIncrStep,
    /// `w` (S-77 §2): rows before and after, `1 1`.
    AddColWindow,
}

impl NumberAsk {
    /// The command for the number typed, or why the text isn't one.
    pub fn action(self, text: &str) -> Result<Action, String> {
        let t = text.trim();
        let bad = || format!("{t:?} isn't a whole number");
        Ok(match self {
            NumberAsk::AddColsBulk => Action::AddColsBulk { n: t.parse().map_err(|_| bad())? },
            NumberAsk::AddColIncrStep => {
                Action::AddColIncrStep { step: t.parse().map_err(|_| bad())? }
            }
            NumberAsk::SetColIncrStep => {
                Action::SetColIncrStep { step: t.parse().map_err(|_| bad())? }
            }
            NumberAsk::AddColWindow => {
                let n = |s: &str| s.parse::<usize>().ok().filter(|n| *n <= 1000);
                match t.split_whitespace().collect::<Vec<_>>().as_slice() {
                    [b, a] => match (n(b), n(a)) {
                        (Some(before), Some(after)) => Action::AddColWindow { before, after },
                        _ => return Err(format!("{t:?}: rows before and after, 0–1000")),
                    },
                    _ => return Err(format!("{t:?}: two numbers, rows before and after")),
                }
            }
        })
    }
}

/// The rows a selection command covers, in view order (S-68).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowSpan {
    All,
    /// From the top to the row above the cursor.
    Before,
    /// From the cursor row to the bottom.
    After,
}

/// What a selection command does to each row it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelOp {
    Select,
    Unselect,
    Toggle,
}

impl SelOp {
    /// The past tense, for the toast.
    pub fn done(self) -> &'static str {
        match self {
            SelOp::Select => "selected",
            SelOp::Unselect => "unselected",
            SelOp::Toggle => "toggled",
        }
    }
}

/// Where `*` / `g*` / `gz*` replace (VisiData `addcol-regex-subst`,
/// `setcol-regex-subst`, `setcol-regex-subst-all`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubstMode {
    /// A new column `<col>_re`.
    NewColumn,
    /// The current column of the selected rows.
    Selected,
    /// Every visible text column of the selected rows.
    SelectedAll,
}

/// What the sidebar shows (S-23 A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarPage {
    /// Stats of the cursor column (one row of `I`).
    Column,
    /// The cursor cell's full value, wrapped.
    Cell,
    /// The sheet layer's key bindings.
    Help,
    /// The query plan; `PlanOpt` after the optimizer.
    Plan,
    PlanOpt,
    /// A `vd.register_page` page (S-40 E), by name.
    Lua(String),
}

impl SidebarPage {
    pub fn name(&self) -> &str {
        match self {
            Self::Lua(name) => name,
            Self::Column => "column",
            Self::Cell => "cell",
            Self::Help => "help",
            Self::Plan => "plan",
            Self::PlanOpt => "plan-opt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "column" => Self::Column,
            "cell" => Self::Cell,
            "help" => Self::Help,
            "plan" => Self::Plan,
            "plan-opt" | "optimized" => Self::PlanOpt,
            "" => return None,
            // a Lua page: checked when it opens, as pages come and go with init.lua
            name => Self::Lua(name.to_string()),
        })
    }

    /// `Ctrl+G` order: the built-in pages, then `lua` (registration order).
    pub fn next(&self, lua: &[String]) -> Self {
        let pos = |n: &String| lua.iter().position(|l| l == n);
        match self {
            Self::Column => Self::Cell,
            Self::Cell => Self::Help,
            Self::Help => Self::Plan,
            Self::Plan | Self::PlanOpt => lua.first().cloned().map_or(Self::Column, Self::Lua),
            Self::Lua(n) => {
                pos(n).and_then(|i| lua.get(i + 1)).cloned().map_or(Self::Column, Self::Lua)
            }
        }
    }
}

#[cfg(test)]
mod props;

#[cfg(test)]
mod tests;
