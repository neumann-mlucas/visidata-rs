//! Keymap. Linear vec per layer, last declaration wins → fire or pending. See S-04.
//!
//! Defaults are baked in; `init.lua` (`vd.bind`, the vim profile) appends chords
//! over them (S-09).

use std::borrow::Cow;

use crate::action::Action;
use crate::key::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Sheet,
    Input, // search / filter text entry
}

#[derive(Debug, Clone)]
pub struct Chord {
    pub on: Vec<Key>,
    pub run: Vec<Action>,
    pub desc: Cow<'static, str>,
}

/// A default sheet binding and its row in the user guide's key list (S-80).
#[derive(Debug, Clone)]
pub struct DefaultKey {
    pub chord: Chord,
    /// The key list heading the row sits under.
    pub group: &'static str,
    /// The row's description in guide markup: `` `x` `` is code, `[x]` a key.
    /// `None`: the guide shows `chord.desc`.
    pub doc: Option<&'static str>,
}

impl DefaultKey {
    fn doc(self, doc: &'static str) -> Self {
        DefaultKey { doc: Some(doc), ..self }
    }
}

#[derive(Debug)]
pub enum Dispatch {
    Fire(Vec<Action>),
    Pending(Vec<Chord>),
    Miss,
}

#[derive(Debug, Default)]
pub struct Keymap {
    sheet: Vec<Chord>,
    input: Vec<Chord>,
}

impl Keymap {
    /// A layer's chords, in declaration order (later ones shadow earlier).
    pub fn chords(&self, layer: Layer) -> &[Chord] {
        match layer {
            Layer::Sheet => &self.sheet,
            Layer::Input => &self.input,
        }
    }

    /// Append a chord to a layer. Plugins call this via `vd.bind`; last-declaration-wins
    /// resolution means the appended chord shadows an identical default.
    pub fn append(&mut self, layer: Layer, chord: Chord) {
        match layer {
            Layer::Sheet => self.sheet.push(chord),
            Layer::Input => self.input.push(chord),
        }
    }

    /// Drop the binding of `on` that wins (the last), returning it; an
    /// earlier one (a default) wins again.
    pub fn remove_last(&mut self, layer: Layer, on: &[Key]) -> Option<Chord> {
        let v = match layer {
            Layer::Sheet => &mut self.sheet,
            Layer::Input => &mut self.input,
        };
        let i = v.iter().rposition(|c| c.on == on)?;
        Some(v.remove(i))
    }

    /// Resolve a key sequence against a layer. `pending` is what the user typed
    /// so far (empty on a fresh chord); `next` is the latest key.
    pub fn resolve(&self, layer: Layer, pending: &[Key], next: Key) -> Dispatch {
        let chords: &[Chord] = match layer {
            Layer::Sheet => &self.sheet,
            Layer::Input => &self.input,
        };
        let mut full_seq = pending.to_vec();
        full_seq.push(next);

        // Last declaration wins, also between an exact chord and longer ones it
        // prefixes: `vd.bind("sheet", "<Space> f", …)` makes `<Space>` a leader
        // even though the defaults bind `<Space>` alone.
        let is_prefix =
            |c: &Chord| c.on.len() > full_seq.len() && c.on[..full_seq.len()] == full_seq[..];
        let exact = chords.iter().rposition(|c| c.on == full_seq);
        let last_prefix = chords.iter().rposition(is_prefix);
        if let Some(i) = exact
            && last_prefix.is_none_or(|p| p < i)
        {
            return Dispatch::Fire(chords[i].run.clone());
        }
        let prefix: Vec<Chord> = chords.iter().filter(|c| is_prefix(c)).cloned().collect();
        if prefix.is_empty() { Dispatch::Miss } else { Dispatch::Pending(prefix) }
    }

    /// Baked-in default bindings: VisiData's keys (S-26 §0).
    #[expect(clippy::unwrap_used, reason = "literal key names; every test builds the defaults")]
    pub fn defaults() -> Self {
        let sheet = default_keys().into_iter().map(|k| k.chord).collect();
        let ch = |on: &str, run: Action, desc: &'static str| Chord {
            on: vec![on.parse().unwrap()],
            run: vec![run],
            desc: Cow::Borrowed(desc),
        };
        let input = vec![
            ch("<CR>", Action::SubmitInput, "submit"),
            ch("<Esc>", Action::CancelInput, "cancel"),
            ch("<BS>", Action::InputBackspace, "backspace"),
        ];
        Keymap { sheet, input }
    }
}

/// The default sheet bindings, in the user guide's order: the key list
/// (`docs/index.html`) is generated from them (S-80).
#[expect(
    clippy::unwrap_used,
    reason = "literal key names; every test builds the defaults"
)]
#[rustfmt::skip]
pub fn default_keys() -> Vec<DefaultKey> {
    use Action::*;
    use crate::action::{NumberAsk, RowSpan, SelOp};
    // `on` is space-separated key names: "g g".
    let ch = |on: &str, run: Action, desc: &'static str| DefaultKey {
        chord: Chord { on: on.split(' ').map(|k| k.parse().unwrap()).collect(), run: vec![run], desc: Cow::Borrowed(desc) },
        group: "",
        doc: None,
    };
    let group = |group: &'static str, keys: Vec<DefaultKey>| keys.into_iter().map(move |k| DefaultKey { group, ..k });
    [
        group("Move", vec![
            ch("j", CursorDown { count: None }, "down"),
            ch("k", CursorUp { count: None }, "up"),
            ch("h", CursorLeft { count: None }, "left"),
            ch("l", CursorRight { count: None }, "right"),
            ch("<Down>", CursorDown { count: None }, "down"),
            ch("<Up>", CursorUp { count: None }, "up"),
            ch("<Left>", CursorLeft { count: None }, "left"),
            ch("<Right>", CursorRight { count: None }, "right"),
            ch("<C-f>", PageDown, "page down"),
            ch("<C-b>", PageUp, "page up"),
            ch("<C-d>", PageDown, "page down"),
            ch("<C-u>", PageUp, "page up"),
            ch("<PgDn>", PageDown, "page down"),
            ch("<PgUp>", PageUp, "page up"),
            ch("g g", GotoTop, "top").doc("first row"),
            ch("G", GotoBottom, "bottom").doc("last row"),
            ch("g h", GotoLeftmost, "leftmost column"),
            ch("0", GotoLeftmost, "leftmost column"),
            ch("g l", GotoRightmost, "rightmost column"),
            ch("z c", StartGoColInput, "go to column number (0-based, negative from the end)"),
            ch("z r", StartGoRowInput, "go to row number (0-based, negative from the end)").doc("go to row number (0-based, negative from the end; VisiData's `go-row-number`)"),
            ch("<C-Left>", PageCols { right: false }, "scroll one screen of columns left").doc("scroll one screen of columns left; the cursor goes to the first one shown"),
            ch("<C-Right>", PageCols { right: true }, "scroll one screen of columns right").doc("scroll one screen of columns right; the cursor goes to the first one shown"),
            ch("c", StartGoColRegexInput, "go to the next column whose name matches a regex").doc("go to the next column whose name matches a regex (wraps)"),
            ch("<", ValueChange { forward: false }, "up the column to a different value").doc("up the column to a different value (loaded rows)"),
            ch(">", ValueChange { forward: true }, "down the column to a different value").doc("down the column to a different value (loaded rows)"),
            ch("z <", NullChange { forward: false }, "up the column to a null").doc("up the column to a null (loaded rows)"),
            ch("z >", NullChange { forward: true }, "down the column to a null").doc("down the column to a null (loaded rows)"),
            ch("{", GotoSelected { forward: false }, "go to the previous selected row"),
            ch("}", GotoSelected { forward: true }, "go to the next selected row"),
        ]),
        group("Columns & types", vec![
            ch("_", ResizeColMax, "toggle column width full/default; plot: zoom to fit").doc("toggle the column between full and default width; plot: zoom to fit"),
            ch("g _", ResizeColsMax, "every visible column to full width; all full: back to default"),
            ch("z _", StartWidthInput { all: false }, "set the column's width to N (:width)").doc("set the column's width to N (`:width`)"),
            ch("g z _", StartWidthInput { all: true }, "set every visible column's width to N (:widths)").doc("set every visible column's width to N (`:widths`)"),
            ch("z -", ResizeColHalf, "halve the column's width"),
            ch("z n", StartNoteInput, "note on this cell").doc("note on this cell (empty deletes)"),
            ch("-", HideCol, "hide current column"),
            ch("g v", UnhideAll, "unhide all columns"),
            ch("g -", HideUniform, "hide columns with one distinct value").doc("hide columns with a single value (`:uniform`)"),
            ch("!", KeyCol, "toggle current column as key").doc("toggle key column: key columns move to the left, stay on screen as the others scroll, have an italic name in their own color and a `║` after them"),
            ch("z !", UnkeyAll, "unset all keys").doc("clear key columns"),
            ch("^", StartRenameColInput, "rename current column"),
            ch("'", FreezeCol, "add a frozen copy of the current column"),
            ch(
                "z ^",
                RenameColsFromRows { all: false, overwrite: true },
                "rename current column to its cells in the selected rows (or cursor row)",
            ).doc("rename column to its cells in the selected rows (or cursor row)"),
            ch(
                "g ^",
                RenameColsFromRows { all: true, overwrite: false },
                "name unnamed columns after the selected rows (or cursor row)",
            ),
            ch(
                "g z ^",
                RenameColsFromRows { all: true, overwrite: true },
                "rename all visible columns after the selected rows (or cursor row)",
            ),
            ch("#", TypeCastInt, "type: int").doc("type: integer"),
            ch("%", TypeCastFloat, "type: float"),
            ch("~", TypeCastString, "type: string"),
            ch("@", TypeCastDate, "type: date").doc("type: date (a number reads as seconds since 1970, in UTC, as VisiData reads a timestamp)"),
            ch("$", TypeCastCurrency, "type: currency").doc("type: currency (text keeps only digits, `.` and `-`; a column of numbers stays as it is)"),
            ch("z #", TypeCastLen, "type: length (of text, list or struct)").doc("type: length of each value (`:type len`)"),
            ch("z %", TypeCastFloatSi, "type: float with SI suffixes (1.2k, 5u)").doc("type: float with SI suffixes, `1.2k` `5u` `3M` (`:type floatsi`)"),
            ch("z @", StartCustomDateInput, "type: date in a format you give").doc("type: date in a format you give (`:type customdate %d/%m/%Y`)"),
        ]),
        group("Search & filter", vec![
            ch("/", StartSearchInput { all_columns: false, backward: false }, "search current column (regex)").doc("search the current column (regex, ignores case)"),
            ch("?", StartSearchInput { all_columns: false, backward: true }, "search current column backward").doc("search the current column backward"),
            ch("g /", StartSearchInput { all_columns: true, backward: false }, "search all columns"),
            ch("g ?", StartSearchInput { all_columns: true, backward: true }, "search all columns backward"),
            ch("r", StartSearchKeysInput, "search the key columns (regex)").doc("search the key columns, keeping the cursor column"),
            ch("z /", StartSearchExprInput { backward: false }, "search by SQL predicate").doc("go to the next row where a SQL condition holds"),
            ch("z ?", StartSearchExprInput { backward: true }, "search by SQL predicate backward"),
            ch("n", SearchNext, "next match"),
            ch("N", SearchPrev, "prev match").doc("previous match"),
            ch("g z |", StartFilterInput, "filter current column by regex"),
            ch("z f", ClearFilter, "clear filter"),
        ]),
        group("Select", vec![
            ch("s", SelectRow, "select row, cursor down"),
            ch("t", ToggleSelectRow, "toggle select row, cursor down").doc("toggle row selection, cursor down"),
            ch("u", UnselectRow, "unselect row, cursor down"),
            ch("g s", SelectAll, "select all").doc("select all rows"),
            ch("z s", SelectBefore, "select rows from the top to the cursor").doc("select the rows from the top to the cursor (not the cursor row)"),
            ch("z }", SelectToSelected { forward: true }, "select rows down to the next selected row"),
            ch("z {", SelectToSelected { forward: false }, "select rows up to the previous selected row"),
            ch("z u", UnselectBefore, "unselect rows from the top to the cursor").doc("unselect the rows from the top to the cursor (not the cursor row)"),
            ch("g t", SelectRows { span: RowSpan::All, op: SelOp::Toggle }, "toggle the selection of every row"),
            ch("z t", SelectRows { span: RowSpan::Before, op: SelOp::Toggle }, "toggle rows from the top to the cursor").doc("toggle the rows from the top to the cursor (not the cursor row)"),
            ch("g z s", SelectRows { span: RowSpan::After, op: SelOp::Select }, "select rows from the cursor to the bottom").doc("select the rows from the cursor to the bottom"),
            ch("g z u", SelectRows { span: RowSpan::After, op: SelOp::Unselect }, "unselect rows from the cursor to the bottom").doc("unselect the rows from the cursor to the bottom"),
            ch("g z t", SelectRows { span: RowSpan::After, op: SelOp::Toggle }, "toggle rows from the cursor to the bottom").doc("toggle the rows from the cursor to the bottom"),
            ch("g u", UnselectAll, "unselect all").doc("clear selection"),
            ch("|", StartSelectInput { unselect: false, all: false }, "select by regex on current column"),
            ch("\\", StartSelectInput { unselect: true, all: false }, "unselect by regex on current column"),
            ch("g |", StartSelectInput { unselect: false, all: true }, "select by regex in any visible column").doc("select rows matching a regex in any visible column"),
            ch("g \\", StartSelectInput { unselect: true, all: true }, "unselect by regex in any visible column").doc("unselect rows matching a regex in any visible column"),
            ch("z |", StartSelectExprInput { unselect: false }, "select rows by SQL predicate").doc("select rows where a SQL condition holds (`:select`)"),
            ch("z \\", StartSelectExprInput { unselect: true }, "unselect rows by SQL predicate").doc("unselect rows where a SQL condition holds (`:unselect`)"),
            ch(",", SelectEqualCell, "select rows equal to this cell"),
            ch("z ,", SelectExactCell, "select rows whose typed value equals this cell's").doc("select rows whose typed value equals this cell's ([,] compares the shown text)"),
            ch("g ,", SelectEqualRow { typed: false }, "select rows showing the same text as this row in every visible column"),
            ch("g z ,", SelectEqualRow { typed: true }, "select rows equal to this row in every visible column").doc("select rows whose typed values equal this row's in every visible column"),
        ]),
        group("Copies of the sheet", vec![
            ch("\"", DupSelected, "new sheet from selected rows"),
            ch("g \"", DupSheet, "copy of this sheet"),
            ch("g '", DupSheet, "frozen copy of this sheet"),
        ]),
        group("Build columns", vec![
            ch("<A-+>", PrecisionMore, "one more decimal in this float column; a finer date format"),
            ch("<A-->", PrecisionLess, "one fewer decimal in this float column; a coarser date format"),
            ch("z a", StartAddColInput, "add an empty column"),
            ch("g z a", StartNumberInput { ask: NumberAsk::AddColsBulk }, "add N empty columns").doc("add N empty columns after the cursor (one undo step)"),
            ch("i", AddColIncr, "add a column numbering rows"),
            ch("z i", StartNumberInput { ask: NumberAsk::AddColIncrStep }, "add a column numbering rows by a step").doc("add a column numbering rows by a step: base·step, (base+1)·step, …"),
            ch("w", StartNumberInput { ask: NumberAsk::AddColWindow }, "add a column listing the values from N rows before to M after").doc("add a column listing the values from N rows before to M after (`1 1`); see `:addcol-window`"),
            ch("g i", SetColIncr, "number the selected rows"),
            ch("g z i", StartNumberInput { ask: NumberAsk::SetColIncrStep }, "number the selected rows by a step"),
            ch("f", SetColFill, "fill empty cells from above"),
            ch(";", StartCaptureInput, "add a column of regex captures"),
        ]),
        group("Sort & summarize", vec![
            ch("[", SortAsc, "sort ascending by current column"),
            ch("]", SortDesc, "sort descending by current column"),
            ch("g [", SortKeys { descending: false }, "sort ascending by the key columns").doc("sort ascending by the key columns (replaces the sort)"),
            ch("g ]", SortKeys { descending: true }, "sort descending by the key columns").doc("sort descending by the key columns (replaces the sort)"),
            ch("z [", SortChange { descending: false }, "sort ascending by this column too; a lower sort level goes").doc("change the sort on this column: add it ascending, flip it, or (already ascending) drop it; lower sort columns go"),
            ch("z ]", SortChange { descending: true }, "sort descending by this column too; a lower sort level goes").doc("change the sort on this column: add it descending, flip it, or (already descending) drop it; lower sort columns go"),
            ch("g z [", SortKeysAdd { descending: false }, "add the key columns to the sort, ascending").doc("add the key columns to the end of the sort, ascending"),
            ch("g z ]", SortKeysAdd { descending: true }, "add the key columns to the sort, descending").doc("add the key columns to the end of the sort, descending"),
            ch("M", Melt, "melt: non-key columns to variable/value rows").doc("melt: the non-key columns become variable/value rows, keys kept (`:melt`)"),
            ch("F", OpenFreqTable, "frequency table of current column"),
            ch("z F", FreqSummary, "one-row summary: all rows and the selected rows").doc("one-row summary: count, percent and aggregators over all rows (`Total`) and the selected rows (`Selected`)"),
            ch("g F", FreqKeys, "frequency table of the key columns together").doc("frequency table of all shown key columns together (a hidden key is no key, as in VisiData), each grouped by the text it shows, as [F]; [Enter] opens the rows with those key values"),
            ch("T", Transpose, "transpose: columns as rows").doc("transpose: a row per non-key column, a column per row (named by its key values, else its row number); every cell as text; up to 10,000,000 cells"),
            ch("+", StartAggregateInput { memo: false, selected: false }, "add aggregators to this column"),
            ch("z +", StartAggregateInput { memo: true, selected: false }, "aggregate this column in the status line"),
            ch("g +", StartAggregateInput { memo: false, selected: true }, "columns sheet: add aggregators to selected columns"),
            ch("I", Describe, "describe columns"),
            ch("g I", DescribeAll, "describe every sheet on the stack (sheets list: the selected)").doc("describe the columns of every sheet on the stack, a `sheet` column naming each one's sheet; on the sheets list ([S]), only the sheets selected with [s]"),
            ch("W", PivotCurrent, "pivot: key cols × current col").doc("pivot: key columns × current column"),
        ]),
        group("Columns sheet", vec![
            ch("C", OpenColumns, "open the columns sheet"),
            ch("g C", OpenColumnsAll, "open the columns of all sheets"),
            ch("g !", KeySelected { on: true }, "columns sheet: key selected columns"),
            ch("g z !", KeySelected { on: false }, "columns sheet: unkey selected columns"),
            ch("g #", TypeSelected { name: "int" }, "columns sheet: selected columns int"),
            ch("g z #", TypeSelected { name: "len" }, "columns sheet: selected columns length"),
            ch("g %", SetcolPrecisionInput, "float precision; columns sheet: selected columns float").doc("columns sheet: selected columns float; elsewhere opens `:precision ` (decimals shown for floats)"),
            ch("g ~", TypeSelected { name: "str" }, "columns sheet: selected columns text"),
            ch("g @", TypeSelected { name: "date" }, "columns sheet: selected columns date"),
            ch("g $", TypeSelected { name: "currency" }, "columns sheet: selected columns currency"),
        ]),
        group("Nested data", vec![
            ch("z <CR>", OpenCell, "open the cell's list or dict as a sheet; freq: rows outside this bin; directory: open the file as a format").doc("open the cell's list or struct (or JSON text) as a sheet: a list of objects as a table, other lists as one column, an object as `key`/`value` rows; [Enter] there opens a row as `key`/`value` rows; on a frequency table, every row except the cursor row's; on a directory sheet, `:open` the file with a format to type"),
            ch("(", ExpandCol { depth: 1 }, "expand struct or list column into a column per field or item"),
            ch("z (", StartExpandDepthInput { all: false }, "expand struct or list column N levels deep"),
            ch("g (", ExpandCols { depth: 1 }, "expand every visible struct and list column"),
            ch("g z (", StartExpandDepthInput { all: true }, "expand every visible struct and list column N levels deep"),
            ch(")", ContractCol, "fold expanded columns back into their struct"),
            ch("z M", UnfurlCol, "open a row per item of the current column's lists"),
        ]),
        group("Sheets & panes", vec![
            ch("D", StartDiffInput, "diff with file (key cols)"),
            ch("S", OpenSheetSwitcher, "list open sheets"),
            ch("g S", OpenSheetsAll, "list open sheets and the ones quit").doc("list open sheets, then the data sheets quit with [q] since the start (not sheet lists, columns, undo, macros or options sheets); [Enter] on a quit one opens it again as it was left (VisiData's `sheets-all`)"),
            ch("Z", SplitPane { vertical: false }, "split: the sheet under this one below").doc("split: the sheet under this one in a second pane"),
            ch("g Z", ClosePane, "close the split"),
            ch("<Tab>", FocusPane, "focus the other pane"),
            ch("g <Tab>", SwapPanes, "swap the panes"),
            ch("<CR>", SubmitRow, "open row: sheet list → sheet, freq → matching rows").doc("open row: sheet list → that sheet; frequency table → matching rows; worksheet/table list → that one; any other table → the row as `key`/`value` rows, one per column (VisiData open-row)"),
            ch("g <CR>", SubmitSelected, "open rows of all selected values (freq); directory: each selected file").doc("frequency table: rows of all selected values; directory sheet: each selected file"),
            ch("`", OpenDirParent, "parent directory; elsewhere the sheet's source").doc("on a directory sheet, the parent directory; on another sheet its source: the sheet it came from, or the directory of its file"),
            ch("g z <CR>", DiveExcept { selected: true }, "open rows outside the selected bins (freq)").doc("frequency table: every row except those of the selected values"),
        ]),
        group("Copy, paste & delete", vec![
            ch("y", CopyRow, "copy current row"),
            ch("g y", CopySelected, "copy selected rows"),
            ch("z y", CopyCell, "copy current cell"),
            ch("g z y", CopyCells, "copy current column of selected rows"),
            ch("a", AddRow, "add a blank row after current row"),
            ch("g a", StartAddRowsInput, "add N blank rows after current row"),
            ch("p", PasteAfter, "paste copied rows after current row"),
            ch("P", PasteBefore, "paste copied rows before current row"),
            ch("g P", ExPrompt { cmd: "open-syspaste" }, "open the clipboard as a new sheet").doc("open the clipboard's text as a new sheet `syspaste`; the prompt asks for its filetype, `tsv` first (VisiData's `open-syspaste`)"),
            ch("A", OpenNew, "new empty sheet"),
            ch("d", DeleteRow, "delete current row"),
            ch("g d", DeleteSelected, "delete selected rows"),
            ch("x", CutRow, "cut current row"),
            ch("g x", CutSelected, "cut selected rows"),
            ch("z p", PasteCell, "paste into current cell"),
            ch("g z p", PasteCells, "paste into current column of selected rows"),
            ch("z P", SysPasteCells, "paste clipboard into cells from the cursor"),
            ch("g z P", SysPasteCellsSelected, "paste clipboard into selected rows from the cursor column"),
            ch("z d", DeleteCell, "empty current cell"),
            ch("g z d", DeleteCells, "empty current column of selected rows"),
            ch("z x", CutCell, "cut current cell"),
            ch("g z x", CutCells, "cut current column of selected rows"),
            ch("Y", SysCopyRow, "copy current row to clipboard").doc("copy current row to the system clipboard (TSV with header, visible columns)"),
            ch("g Y", SysCopySelected, "copy selected rows to clipboard").doc("copy selected rows to the system clipboard"),
            ch("z Y", SysCopyCell, "copy current cell to clipboard").doc("copy current cell to the system clipboard"),
            ch("g z Y", SysCopyCells, "copy current column of selected rows to clipboard").doc("copy current column of selected rows to the system clipboard, one value per line"),
        ]),
        group("Edit & undo", vec![
            ch("e", StartEditInput, "edit current cell"),
            ch("<C-o>", SysEditCell, "edit current cell in $EDITOR").doc("edit the current cell in `$VISUAL` or `$EDITOR` (default `vi`), for long text or text with newlines; trailing newlines are trimmed, and saving it unchanged changes nothing"),
            ch("g e", StartSetColInput, "set current column of selected rows"),
            ch("g =", StartSetExprInput, "set current column of selected rows to SQL expression"),
            ch("z =", StartSetCellExprInput, "set the current cell to a SQL expression over its row"),
            ch("U", Undo, "undo"),
            ch("z U", RedoInput { undo: true }, "undo, then edit the input that made the change").doc("undo, then open the prompt that made the change with its text, to fix a typo (`:redo-input` does it after a [U])"),
            ch("R", Redo, "redo"),
        ]),
        group("Sidebar & commands", vec![
            ch("b", ToggleSidebar, "toggle sidebar"),
            ch("<C-g>", CycleSidebar, "sidebar: next page (column, cell, help, plan)").doc("sidebar: next page (column, cell, help, plan, Lua pages)"),
            ch(":", StartExInput, "ex command"),
            ch("o", ExPrompt { cmd: "open" }, "open a file (:open)").doc("open a file: the ex line with `open `"),
            ch("<C-s>", ExPrompt { cmd: "save" }, "save the sheet (:save)").doc("save: the ex line with `save `"),
            ch("g <C-s>", ExPrompt { cmd: "save-all" }, "save every sheet (:save-all)").doc("save every sheet: the ex line with `save-all `"),
            ch("&", ExPrompt { cmd: "join" }, "join with the sheet below (:join)").doc("join: the ex line with `join` and the sheet below; add keys and type"),
            ch("g &", ExPrompt { cmd: "join-all" }, "join with every sheet below (:join-all)").doc("join with every sheet below: the ex line with `join-all`; add the type"),
            ch("<Space>", StartExInput, "ex command (any command by name)").doc("ex command (run any command by name)"),
        ]),
        group("Derive & replace", vec![
            ch("=", StartDeriveInput, "new column from SQL expression").doc("new column from a SQL expression (`:derive`)"),
            ch("*", StartSubstInput { mode: crate::action::SubstMode::NewColumn }, "new column: regex replace of this one"),
            ch("g *", StartSubstInput { mode: crate::action::SubstMode::Selected }, "regex replace in selected rows"),
            ch("g z *", StartSubstInput { mode: crate::action::SubstMode::SelectedAll }, "regex replace in selected rows, all columns").doc("regex replace in selected rows, every column"),
        ]),
        group("Plot & slide", vec![
            ch(".", PlotColumn, "plot this column against the key column"),
            ch("g .", PlotNumerics, "plot the numeric columns against the key column"),
            ch("H", SlideCol { by: -1 }, "slide the column left (plot: thinner cursor box)"),
            ch("L", SlideCol { by: 1 }, "slide the column right (plot: wider cursor box)"),
            ch("g H", SlideCol { by: i64::MIN }, "slide the column to the left end of its section"),
            ch("g L", SlideCol { by: i64::MAX }, "slide the column to the right end of its section"),
            ch("z H", StartSlideInput { left: true }, "slide the column left N places"),
            ch("z L", StartSlideInput { left: false }, "slide the column right N places"),
            ch("J", PlotResize { wider: 0, taller: 1 }, "plot: taller cursor box"),
            ch("K", PlotResize { wider: 0, taller: -1 }, "plot: shorter cursor box"),
            ch("v", ToggleGraphGrid, "plot: grid lines on or off (disp_graph_grid)").doc("plot: grid lines on or off (`:graph-grid`)"),
            ch("z z", ScrollTo { at: 1 }, "scroll the cursor row to the middle; plot: zoom to the cursor box").doc("scroll the cursor row to the middle (VisiData `scroll-middle`); plot: zoom to the cursor box"),
        ]),
        group("Macros, quit & the rest", vec![
            ch("m", ToggleMacroRecord, "record macro / stop").doc("record a macro / stop and bind it"),
            ch("g m", MacroSheet, "macros sheet: d deletes, e rebinds, z Ctrl-s commits"),
            ch("z <C-s>", CommitSheet, "commit the sheet's changes (macros, options sheet, database table)").doc("commit the macros sheet's changes; on the options sheet, save to `options.lua`; on a table of a `.duckdb` or SQLite file, write its edits, added rows and deleted rows back to the table after a [y] (VisiData's `commit-sheet`; it can't be undone). Rows match by the table's primary key, as read; a table without one takes added rows only. Hidden columns and new columns aren't written. The sheet then shows the table as committed. If you edit the sheet while the commit runs, the sheet keeps your edits and [Ctrl][r] reads the table again."),
            ch("O", OptionsSheet, "options sheet: e sets, z Ctrl-s saves to options.lua"),
            ch("g O", OpenConfig, "edit init.lua in $EDITOR, then reload it").doc("edit `init.lua` in `$VISUAL` or `$EDITOR` (default `vi`), then reload it"),
            ch("<C-p>", OpenStatuses, "status messages so far").doc("the status messages so far (the last 200): time, sheet, kind, text"),
            ch("<C-e>", Errors { all: false }, "the last error"),
            ch("g <C-e>", Errors { all: true }, "every error so far"),
            ch("z <C-e>", ErrorCell, "why this cell is an error").doc("why this cell is an error: its text and the type it doesn't read as"),
            ch("<C-t>", OpenJobs, "background jobs running").doc("the background jobs running: id, sheet, job, seconds so far"),
            ch("q", PopSheet, "pop sheet / quit if last").doc("close sheet (quit on the last)"),
            ch("Q", QuitSheetFree, "quit the sheet; gU can't bring it back").doc("close sheet; [g][U] and [g][S] no longer offer it"),
            ch("g U", UndoLastQuit, "open the last sheet q closed again").doc("open the last sheet [q] closed again, as it was left"),
            ch("g q", Quit, "quit all sheets"),
            ch("<C-q>", Quit, "quit"),
            ch("<C-r>", Refresh, "refresh a derived sheet from its parent"),
            ch("z <C-r>", ReloadRows, "read the file again, keep the columns").doc("read the file again; types, widths and derived columns stay, edits to rows, the selection and the undo history go"),
            ch("z <C-h>", HelpCommands, "list the key bindings").doc("a sheet of the key bindings: key, action, description, and VisiData's menu path for it (`Column > Sort by > … > sort-asc`; empty for vdrs-only keys and keys you rebound) (`:help`)"),
            ch("z <F1>", HelpCommands, "list the key bindings"),
            ch("z <BS>", HelpCommands, "list the key bindings").doc("the same (terminals that send Backspace for Ctrl-h)"),
            ch("<C-^>", JumpPrev, "go to the previous sheet").doc("go to the previous sheet: the one under this one comes to the top; again goes back"),
            // terminals send Ctrl+^ as Ctrl+6
            ch("<C-6>", JumpPrev, "go to the previous sheet").doc("the same (what most terminals send for Ctrl-^)"),
            ch("V", Visual { block: false }, "visual: a row range").doc("visual: start a row range at the cursor; moves extend it. [s] [u] select / unselect its rows, [y] copies, [d] deletes, [x] cuts, [e] sets the column (`:'<,'> setcol`), [\"] opens them as a sheet, [:] starts `:'<,'>`; [Esc] or [V] closes it"),
            ch("<C-v>", ShowVersion, "show the version").doc("show the version (VisiData `show-version`); a cell block (rows and columns, the same verbs, and [-] hides its columns) is `:visual-block` or vim-profile [Ctrl-v]"),
            ch("z o", OpenCellFile, "open the file or URL path in the current cell").doc("open the file path in the current cell as a sheet"),
            ch("<C-z>", Suspend, "suspend to the shell").doc("suspend vdrs to the shell; `fg` brings it back"),
            ch("<C-c>", CancelJobs, "cancel this sheet's background jobs"),
            ch("g <C-c>", CancelAllJobs, "cancel all background jobs"),
            ch("<C-l>", Redraw, "redraw"),
        ]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// VisiData's menu path (ending in its longname) of the command VisiData binds
/// to `keys` (S-37 P0d). `src/menu.tsv` comes from `scripts/gen_menu.py`.
pub fn menu_path(keys: &[Key]) -> Option<&'static str> {
    include_str!("menu.tsv").lines().find_map(|l| {
        let (k, path) = l.split_once('\t')?;
        let k: Vec<Key> = k.split(' ').map(str::parse).collect::<Result<_, _>>().ok()?;
        (k == keys).then_some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_paths_name_parseable_keys() {
        for l in include_str!("menu.tsv").lines() {
            let (keys, path) = l.split_once('\t').unwrap();
            assert!(keys.split(' ').all(|k| k.parse::<Key>().is_ok()), "{l}");
            assert!(path.contains(" > "), "{l}");
        }
        assert_eq!(
            menu_path(&[key("[")]),
            Some("Column > Sort by > current column only > ascending > sort-asc")
        );
    }

    fn key(s: &str) -> Key {
        s.parse().unwrap()
    }

    #[test]
    fn fires_single_key() {
        let km = Keymap::defaults();
        let d = km.resolve(Layer::Sheet, &[], key("j"));
        assert!(matches!(d, Dispatch::Fire(_)));
    }

    #[test]
    fn chord_pends_then_fires() {
        let km = Keymap::defaults();
        let d = km.resolve(Layer::Sheet, &[], key("g"));
        assert!(matches!(d, Dispatch::Pending(_)));
        let d2 = km.resolve(Layer::Sheet, &[key("g")], key("g"));
        assert!(matches!(d2, Dispatch::Fire(v) if matches!(v[0], Action::GotoTop)));
    }

    /// The defaults sit in guide order, not in an order that picks a winner:
    /// no two share keys and none is a prefix of another (S-80).
    #[test]
    fn default_order_decides_no_binding() {
        let keys = default_keys();
        for a in &keys {
            for b in &keys {
                let (a, b) = (&a.chord.on, &b.chord.on);
                assert!(
                    std::ptr::eq(a, b) || !b.starts_with(a),
                    "{a:?} shadows or prefixes {b:?}; the guide order would decide"
                );
            }
        }
    }

    /// Each guide group is one block: a second block would print its heading twice.
    #[test]
    fn default_groups_are_blocks() {
        let keys = default_keys();
        let mut seen: Vec<&str> = Vec::new();
        for k in &keys {
            if seen.last() != Some(&k.group) {
                assert!(!seen.contains(&k.group), "group {:?} is split", k.group);
                seen.push(k.group);
            }
        }
    }

    #[test]
    fn unknown_misses() {
        let km = Keymap::defaults();
        assert!(matches!(km.resolve(Layer::Sheet, &[], key("X")), Dispatch::Miss));
    }
}
