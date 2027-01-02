//! Keymap. Linear vec per layer, last declaration wins → fire or pending. See S-04.
//!
//! Defaults are baked in; `init.lua` (`vd.bind`, the vim profile) appends chords
//! over them (S-09).

use std::borrow::Cow;

use crate::action::Action;
use crate::key::Key;
use crate::sheet::LogScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Sheet,
    Input, // search / filter text entry
}

#[derive(Debug, Clone)]
pub struct Chord {
    pub on: Vec<Key>,
    pub run: Vec<Action>,
    /// What the chord does. Screens short of room show its [`label`].
    pub desc: Cow<'static, str>,
}

/// The short form of a key or ex command description: the part before the
/// first `;`, `(` or sentence end. The which-key popup and the hint line show it.
pub fn label(desc: &str) -> &str {
    let clause = desc.split([';', '(']).next().unwrap_or(desc);
    clause.split(". ").next().unwrap_or(clause).trim()
}

/// `text` without its markup (S-80): `` `x` `` and `[x]` become `x`.
pub fn plain(text: &str) -> Cow<'_, str> {
    let parts = spans(text);
    match parts.as_slice() {
        [] => Cow::Borrowed(""),
        [Span::Text(t)] => Cow::Borrowed(t),
        _ => parts
            .into_iter()
            .map(|(Span::Text(s) | Span::Code(s) | Span::Key(s))| s)
            .collect::<String>()
            .into(),
    }
}

/// A piece of a default key's text (S-80): `` `x` `` is code, `[x]` a key.
#[derive(Debug, PartialEq)]
pub enum Span<'a> {
    Text(&'a str),
    Code(&'a str),
    Key(&'a str),
}

/// `text` split into its markup pieces. An unclosed `` ` `` or `[` is text.
pub fn spans(text: &str) -> Vec<Span<'_>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(['`', '[']) {
        let code = rest[i..].starts_with('`');
        let Some(len) = rest[i + 1..].find(if code { '`' } else { ']' }) else { break };
        if i > 0 {
            out.push(Span::Text(&rest[..i]));
        }
        let inner = &rest[i + 1..i + 1 + len];
        out.push(if code { Span::Code(inner) } else { Span::Key(inner) });
        rest = &rest[i + 2 + len..];
    }
    if !rest.is_empty() {
        out.push(Span::Text(rest));
    }
    out
}

/// A default sheet binding and its row in the user guide's key list (S-80).
#[derive(Debug, Clone)]
pub struct DefaultKey {
    /// The binding; its `desc` is `text` without the markup.
    pub chord: Chord,
    /// The key list heading the row sits under.
    pub group: &'static str,
    /// The description with its markup (see [`spans`]), as the guide shows it.
    pub text: &'static str,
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

    /// Drop every binding of `on`, defaults too: the keys do nothing
    /// (`vd.unbind`).
    pub fn remove_all(&mut self, layer: Layer, on: &[Key]) {
        match layer {
            Layer::Sheet => self.sheet.retain(|c| c.on != on),
            Layer::Input => self.input.retain(|c| c.on != on),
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
            ch("<C-c>", Action::CancelInput, "cancel"),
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
    use crate::action::{NumberAsk, PlotCmd, RowSpan, SelOp};
    // `on` is space-separated key names: "g g".
    let ch = |on: &str, run: Action, text: &'static str| {
        let desc = plain(text);
        DefaultKey { chord: Chord { on: on.split(' ').map(|k| k.parse().unwrap()).collect(), run: vec![run], desc }, group: "", text }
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
            ch("<C-f>", PageDown, "page down; plot: one view height down"),
            ch("<C-b>", PageUp, "page up; plot: one view height up"),
            ch("<C-u>", PageUp, "page up"),
            ch("<PgDn>", PageDown, "page down"),
            ch("<PgUp>", PageUp, "page up"),
            ch("g g", GotoTop, "first row"),
            ch("G", GotoBottom, "last row"),
            ch("g k", GotoTop, "first row; plot: cursor box to the top edge of the view"),
            ch("g j", GotoBottom, "last row; plot: cursor box to the bottom edge of the view"),
            ch("g <Up>", GotoTop, "first row"),
            ch("g <Down>", GotoBottom, "last row"),
            ch("<Home>", GotoTop, "first row"),
            ch("<End>", GotoBottom, "last row"),
            ch("g h", GotoLeftmost, "leftmost column; plot: cursor box to the left edge of the view"),
            ch("0", GotoLeftmost, "leftmost column"),
            ch("g <Left>", GotoLeftmost, "leftmost column"),
            ch("g l", GotoRightmost, "rightmost column; plot: cursor box to the right edge of the view"),
            ch("g <Right>", GotoRightmost, "rightmost column"),
            ch("z c", StartGoColInput, "go to column number (0-based, negative from the end)"),
            ch("z r", StartGoRowInput, "go to row number (0-based, negative from the end; VisiData's `go-row-number`)"),
            ch("<C-Left>", PageCols { right: false }, "scroll one screen of columns left; the cursor goes to the first one shown"),
            ch("<C-Right>", PageCols { right: true }, "scroll one screen of columns right; the cursor goes to the first one shown"),
            ch("z <Up>", ScrollView { down: -1, right: 0 }, "scroll the view and the cursor up by `scroll_incr` rows"),
            ch("z <Down>", ScrollView { down: 1, right: 0 }, "scroll the view and the cursor down by `scroll_incr` rows"),
            ch("z <Left>", ScrollView { down: 0, right: -1 }, "scroll the view and the cursor left by `scroll_incr` columns"),
            ch("z <Right>", ScrollView { down: 0, right: 1 }, "scroll the view and the cursor right by `scroll_incr` columns"),
            ch("c", StartGoColRegexInput, "go to the next column whose name matches a regex (wraps)"),
            ch("<", ValueChange { forward: false }, "up the column to a different value (loaded rows)"),
            ch(">", ValueChange { forward: true }, "down the column to a different value (loaded rows)"),
            ch("z <", NullChange { forward: false }, "up the column to a null (loaded rows)"),
            ch("z >", NullChange { forward: true }, "down the column to a null (loaded rows)"),
            ch("{", GotoSelected { forward: false }, "go to the previous selected row"),
            ch("}", GotoSelected { forward: true }, "go to the next selected row"),
        ]),
        group("Columns & types", vec![
            ch("_", ResizeColMax, "toggle the column between full and default width; plot: zoom to fit"),
            ch("g _", ResizeColsMax, "every visible column to full width; all full: back to default; plot: fit the y axis to the points in view"),
            ch("z _", StartWidthInput { all: false }, "set the column's width to N (`:width`); plot: the length of an x unit in y units (`:set-aspect`)"),
            ch("g z _", StartWidthInput { all: true }, "set every visible column's width to N (`:widths`)"),
            ch("z -", ResizeColHalf, "halve the column's width"),
            ch("v", ToggleMultiline, "toggle multi-line rows: the cursor row wraps its cells over 4 lines (`:height`); plot: axis labels and legend on or off"),
            ch("z v", StartHeightInput, "set the cursor row's height to N lines (`:height`)"),
            ch("g z v", RowHeightMax, "the cursor row's height to show its cells whole"),
            ch("z j", ScrollCells { down: true }, "scroll the column's tall cells down a line; plot: cursor box down by one cell"),
            ch("z k", ScrollCells { down: false }, "scroll the column's tall cells up a line; plot: cursor box up by one cell"),
            ch("g z j", ScrollCellsEnd { bottom: true }, "scroll the column's tall cells to their last lines"),
            ch("g z k", ScrollCellsEnd { bottom: false }, "scroll the column's tall cells to their first line"),
            ch("z h", PanCells { right: false }, "scroll the column's cells left; plot: cursor box left by one cell"),
            ch("z l", PanCells { right: true }, "scroll the column's cells right; plot: cursor box right by one cell"),
            ch("g z h", PanCellsEnd { right: false }, "scroll the column's cells to their start"),
            ch("g z l", PanCellsEnd { right: true }, "scroll the column's cells to their end"),
            ch("z n", StartNoteInput, "note on this cell (empty deletes)"),
            ch("-", HideCol, "hide current column"),
            ch("g v", UnhideAll, "unhide all columns"),
            ch("g -", HideUniform, "hide columns with a single value (`:uniform`)"),
            ch("!", KeyCol, "toggle key column (key columns move to the left, stay on screen as the others scroll, have an italic name in their own color and a `║` after them)"),
            ch("z !", UnkeyCol, "unset the current key column (`:unkey` unsets them all)"),
            ch("^", StartRenameColInput, "rename current column"),
            ch("'", FreezeCol, "add a frozen copy of the current column"),
            ch("z '", SetColFreeze, "replace the current column with a frozen copy; the original is hidden"),
            ch(
                "z ^",
                RenameColsFromRows { all: false, overwrite: true },
                "rename column to its cells in the selected rows (or cursor row)",
            ),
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
            ch("#", TypeCastInt, "type: integer"),
            ch("%", TypeCastFloat, "type: float"),
            ch("~", TypeCastString, "type: string"),
            ch("@", TypeCastDate, "type: date (a number reads as seconds since 1970, in UTC, as VisiData reads a timestamp)"),
            ch("$", TypeCastCurrency, "type: currency (text keeps only digits, `.` and `-`; a column of numbers stays as it is)"),
            ch("z #", TypeCastLen, "type: length (of each text, list or struct; `:type len`)"),
            ch("z %", TypeCastFloatSi, "type: float with SI suffixes (`1.2k` `5u` `3M`; `:type floatsi`)"),
            ch("z @", StartCustomDateInput, "type: date in a format you give (`:type customdate %d/%m/%Y`)"),
            ch("z ~", TypeAny, "type: as it was read (drops the type you gave; `:type any`)"),
        ]),
        group("Search & filter", vec![
            ch("/", StartSearchInput { all_columns: false, backward: false }, "search the current column (regex, ignores case)"),
            ch("?", StartSearchInput { all_columns: false, backward: true }, "search the current column backward"),
            ch("g /", StartSearchInput { all_columns: true, backward: false }, "search all columns"),
            ch("g ?", StartSearchInput { all_columns: true, backward: true }, "search all columns backward"),
            ch("r", StartSearchKeysInput, "search the key columns, keeping the cursor column"),
            ch("z /", StartSearchExprInput { backward: false }, "go to the next row where a SQL condition holds"),
            ch("z ?", StartSearchExprInput { backward: true }, "search by SQL predicate backward"),
            ch("n", SearchNext, "next match"),
            ch("N", SearchPrev, "previous match"),
            ch("g z |", StartFilterInput, "filter current column by regex (ignoring case, as `|`)"),
            ch("z f", ClearFilter, "clear filter"),
        ]),
        group("Select", vec![
            ch("s", SelectRow, "select row, cursor down; plot: the rows in the cursor box"),
            ch("t", ToggleSelectRow, "toggle row selection, cursor down; plot: of the rows in the cursor box"),
            ch("u", UnselectRow, "unselect row, cursor down; plot: the rows in the cursor box"),
            ch("g s", SelectAll, "select all rows; plot: the rows in view"),
            ch("z s", SelectBefore, "select the rows from the top to the cursor (not the cursor row)"),
            ch("z }", SelectToSelected { forward: true }, "select rows down to the next selected row"),
            ch("z {", SelectToSelected { forward: false }, "select rows up to the previous selected row"),
            ch("z u", UnselectBefore, "unselect the rows from the top to the cursor (not the cursor row)"),
            ch("g t", SelectRows { span: RowSpan::All, op: SelOp::Toggle }, "toggle the selection of every row; plot: of the rows in view"),
            ch("z t", SelectRows { span: RowSpan::Before, op: SelOp::Toggle }, "toggle the rows from the top to the cursor (not the cursor row)"),
            ch("g z s", SelectRows { span: RowSpan::After, op: SelOp::Select }, "select the rows from the cursor to the bottom"),
            ch("g z u", SelectRows { span: RowSpan::After, op: SelOp::Unselect }, "unselect the rows from the cursor to the bottom"),
            ch("g z t", SelectRows { span: RowSpan::After, op: SelOp::Toggle }, "toggle the rows from the cursor to the bottom"),
            ch("g u", UnselectAll, "clear selection; plot: unselect the rows in view"),
            ch("|", StartSelectInput { unselect: false, all: false }, "select by regex on current column"),
            ch("\\", StartSelectInput { unselect: true, all: false }, "unselect by regex on current column"),
            ch("g |", StartSelectInput { unselect: false, all: true }, "select rows matching a regex in any visible column"),
            ch("g \\", StartSelectInput { unselect: true, all: true }, "unselect rows matching a regex in any visible column"),
            ch("z |", StartSelectExprInput { unselect: false }, "select rows where a SQL condition holds (`:select`)"),
            ch("z \\", StartSelectExprInput { unselect: true }, "unselect rows where a SQL condition holds (`:unselect`)"),
            ch(",", SelectEqualCell, "select rows equal to this cell"),
            ch("z ,", SelectExactCell, "select rows whose typed value equals this cell's ([,] compares the shown text)"),
            ch("g ,", SelectEqualRow { typed: false }, "select rows showing the same text as this row in every visible column"),
            ch("g z ,", SelectEqualRow { typed: true }, "select rows whose typed values equal this row's in every visible column"),
        ]),
        group("Copies of the sheet", vec![
            ch("\"", DupSelected, "new sheet from selected rows"),
            ch("g \"", DupSheet, "copy of this sheet"),
            ch("z \"", DupSelected, "new sheet from selected rows"),
            ch("g z \"", DupSheet, "copy of this sheet"),
            ch("g '", DupSheet, "frozen copy of this sheet"),
        ]),
        group("Build columns", vec![
            ch("<A-+>", PrecisionMore, "one more decimal in this float column; a finer date format"),
            ch("<A-->", PrecisionLess, "one fewer decimal in this float column; a coarser date format"),
            ch("z a", StartAddColInput, "add an empty column"),
            ch("g z a", StartNumberInput { ask: NumberAsk::AddColsBulk }, "add N empty columns after the cursor (one undo step)"),
            ch("i", AddColIncr, "add a column numbering rows"),
            ch("z i", StartNumberInput { ask: NumberAsk::AddColIncrStep }, "add a column numbering rows by a step (base·step, (base+1)·step, …)"),
            ch("w", StartNumberInput { ask: NumberAsk::AddColWindow }, "add a column listing the values from N rows before to M after (`1 1`); see `:addcol-window`"),
            ch("g i", SetColIncr, "number the selected rows"),
            ch("g z i", StartNumberInput { ask: NumberAsk::SetColIncrStep }, "number the selected rows by a step"),
            ch("f", SetColFill, "fill empty cells from above"),
            ch(";", StartCaptureInput, "add a column of regex captures"),
            ch("z ;", ExPrompt { cmd: "addcol-shell" }, "add a column from a shell command, one run per row; see `:addcol-shell`"),
        ]),
        group("Sort & summarize", vec![
            ch("[", SortAsc, "sort ascending by current column (replaces the sort)"),
            ch("]", SortDesc, "sort descending by current column (replaces the sort)"),
            ch("g [", SortKeys { descending: false }, "sort ascending by the key columns (replaces the sort)"),
            ch("g ]", SortKeys { descending: true }, "sort descending by the key columns (replaces the sort)"),
            ch("z [", SortChange { descending: false }, "sort ascending by this column too (adds it, flips it if descending, drops it if already ascending; lower sort columns go)"),
            ch("z ]", SortChange { descending: true }, "sort descending by this column too (adds it, flips it if ascending, drops it if already descending; lower sort columns go)"),
            ch("g z [", SortKeysAdd { descending: false }, "add the key columns to the sort, ascending (at its end)"),
            ch("g z ]", SortKeysAdd { descending: true }, "add the key columns to the sort, descending (at its end)"),
            ch("M", Melt, "melt: the non-key columns become variable/value rows, keys kept (`:melt`)"),
            ch("g M", StartMeltRegexInput, "melt by a regex on the column names: its last group names the value column (`:melt-regex`)"),
            ch("F", OpenFreqTable, "frequency table of current column"),
            ch("z F", FreqSummary, "one-row summary: count, percent and aggregators over all rows (`Total`) and the selected rows (`Selected`)"),
            ch("g F", FreqKeys, "frequency table of all shown key columns together (a hidden key is no key, as in VisiData), each grouped by the text it shows, as [F]; [Enter] opens the rows with those key values"),
            ch("T", Transpose, "transpose: a row per non-key column, a column per row (named by its key values, else its row number); every cell as text; up to 10,000,000 cells"),
            ch("+", StartAggregateInput { memo: false, selected: false }, "add aggregators to this column"),
            ch("z +", StartAggregateInput { memo: true, selected: false }, "aggregate this column in the status line"),
            ch("g +", StartAggregateInput { memo: false, selected: true }, "columns sheet: add aggregators to selected columns"),
            ch("I", Describe, "describe columns"),
            ch("g I", DescribeAll, "describe every sheet on the stack (its columns, a `sheet` column naming each one's sheet); on the sheets list ([S]), only the sheets selected with [s]"),
            ch("W", PivotCurrent, "pivot: key columns × current column"),
        ]),
        group("Columns sheet", vec![
            ch("C", OpenColumns, "open the columns sheet"),
            ch("g C", OpenColumnsAll, "open the columns of all sheets; on the sheets list, of the selected ones"),
            ch("g !", KeySelected { on: true }, "columns sheet: key selected columns"),
            ch("g z !", KeySelected { on: false }, "columns sheet: unkey selected columns"),
            ch("g #", TypeSelected { name: "int" }, "columns sheet: selected columns int"),
            ch("g z #", TypeSelected { name: "len" }, "columns sheet: selected columns length"),
            ch("g %", SetcolPrecisionInput, "float precision (`:precision `, decimals shown for floats); on the columns sheet, type the selected columns float"),
            ch("g ~", TypeSelected { name: "str" }, "columns sheet: selected columns text"),
            ch("g z ~", TypeSelected { name: "" }, "columns sheet: selected columns as they were read"),
            ch("g @", TypeSelected { name: "date" }, "columns sheet: selected columns date"),
            ch("g $", TypeSelected { name: "currency" }, "columns sheet: selected columns currency"),
            ch("g z @", ExPrompt { cmd: "type-customdate-selected" }, "columns sheet: selected columns date in a format you give"),
            ch("g z %", TypeFloatSiSelected, "columns sheet: selected columns float, reading SI suffixes"),
        ]),
        group("Nested data", vec![
            ch("z <CR>", OpenCell, "open the cell's list or struct (or JSON text) as a sheet: a list of objects as a table, other lists as one column, an object as `key`/`value` rows; [Enter] there opens a row as `key`/`value` rows; on a frequency table, every row except the cursor row's; on a describe sheet, the rows behind the statistic, those that [zs] selects; on a directory sheet, `:open` the file with a format to type"),
            ch("(", ExpandCol { depth: 1 }, "expand struct or list column into a column per field or item"),
            ch("z (", StartExpandDepthInput { all: false }, "expand struct or list column N levels deep"),
            ch("g (", ExpandCols { depth: 1 }, "expand every visible struct and list column"),
            ch("g z (", StartExpandDepthInput { all: true }, "expand every visible struct and list column N levels deep"),
            ch(")", ContractCol { depth: 1 }, "fold expanded columns back into their struct"),
            ch("z )", StartContractDepthInput { all: false }, "fold expanded columns back N levels (`:contract`)"),
            ch("g )", ContractCols { depth: 1 }, "fold every expanded column back into its struct"),
            ch("g z )", StartContractDepthInput { all: true }, "fold every expanded column back N levels"),
            ch("z M", UnfurlCol, "open a row per item of the current column's lists"),
        ]),
        group("Sheets & panes", vec![
            ch("S", OpenSheetSwitcher, "list open sheets"),
            ch("g S", OpenSheetsAll, "list open sheets and the ones quit (the data sheets quit with [q] since the start, not sheet lists, columns, undo, macros or options sheets); [Enter] on a quit one opens it again as it was left (VisiData's `sheets-all`)"),
            ch("Z", SplitPane { vertical: false }, "split: the sheet under this one in a second pane"),
            ch("g Z", ClosePane, "close the split"),
            ch("z Z", ExPrompt { cmd: "set disp_splitwin_pct" }, "split size in percent; the ex line with `set disp_splitwin_pct `, the second pane's share (VisiData's `splitwin-input`)"),
            ch("<Tab>", FocusPane, "focus the other pane"),
            ch("g <Tab>", SwapPanes, "swap the panes"),
            ch("<CR>", SubmitRow, "open row (sheet list → that sheet; frequency table, bar chart → matching rows; worksheet/table list → that one; any other table → the row as `key`/`value` rows, one per column; VisiData open-row)"),
            ch("g <CR>", SubmitSelected, "open the rows of all selected values (frequency table); directory sheet: each selected file; plot: the rows in view"),
            ch("`", OpenDirParent, "parent directory (on a directory sheet); on another sheet its source: the sheet it came from, or the directory of its file"),
            ch("g z <CR>", DiveExcept { selected: true }, "open every row except those of the selected values (frequency table)"),
        ]),
        group("Copy, paste & delete", vec![
            ch("y", CopyRow, "copy current row; on a directory sheet, copy the file into a directory you give; plot: set the y range (`:resize-y-input`)"),
            ch("g y", CopySelected, "copy selected rows; on a directory sheet, their files into a directory you give; plot: draw horizontal lines at y values (`:draw-refline-y`)"),
            ch("z y", CopyCell, "copy current cell; plot: remove horizontal lines (`:erase-refline-y`)"),
            ch("g z y", CopyCells, "copy current column of selected rows; plot: remove every horizontal line"),
            ch("a", AddRow, "add a blank row after current row"),
            ch("g a", StartAddRowsInput, "add N blank rows after current row"),
            ch("p", PasteAfter, "paste copied rows after current row"),
            ch("P", PasteBefore, "paste copied rows before current row"),
            ch("g P", ExPrompt { cmd: "open-syspaste" }, "open the clipboard's text as a new sheet (named `syspaste`); the prompt asks for its filetype, `tsv` first (VisiData's `open-syspaste`)"),
            ch("A", OpenNew, "new empty sheet"),
            ch("d", DeleteRow, "delete current row; plot: the source rows in the cursor box"),
            ch("g d", DeleteSelected, "delete selected rows; plot: the source rows in view"),
            ch("x", CutRow, "cut current row; command log: run the row's command (`:replay-row`); plot: set the x range (`:resize-x-input`)"),
            ch("g x", CutSelected, "cut selected rows; command log: run every row's command (`:replay-all`); plot: draw vertical lines at x values (`:draw-refline-x`)"),
            ch("z p", PasteCell, "paste into current cell"),
            ch("g z p", PasteCells, "paste into current column of selected rows"),
            ch("z P", SysPasteCells, "paste clipboard into cells from the cursor"),
            ch("g z P", SysPasteCellsSelected, "paste clipboard into selected rows from the cursor column"),
            ch("z d", DeleteCell, "empty current cell"),
            ch("g z d", DeleteCells, "empty current column of selected rows"),
            ch("<Del>", DeleteCell, "empty current cell"),
            ch("g <Del>", DeleteCells, "empty current column of selected rows"),
            ch("z x", CutCell, "cut current cell; plot: remove vertical lines (`:erase-refline-x`)"),
            ch("g z x", CutCells, "cut current column of selected rows; plot: remove every vertical line"),
            ch("Y", SysCopyRow, "copy current row to the system clipboard (TSV with header, visible columns)"),
            ch("g Y", SysCopySelected, "copy selected rows to the system clipboard"),
            ch("z Y", SysCopyCell, "copy current cell to the system clipboard"),
            ch("g z Y", SysCopyCells, "copy current column of selected rows to the system clipboard (one value per line)"),
        ]),
        group("Edit & undo", vec![
            ch("e", StartEditInput, "edit current cell"),
            ch("<C-o>", SysEditCell, "edit the current cell in `$VISUAL` or `$EDITOR` (default `vi`), for long text or text with newlines; trailing newlines are trimmed, and saving it unchanged changes nothing. On a directory sheet: open the file in it"),
            ch("g <C-o>", SysEditSelected, "edit the selected rows in `$EDITOR`, in a format you give (`tsv`, `csv`, `psv`, `json` or `jsonl`); on a directory sheet, open each selected file in it"),
            ch("g e", StartSetColInput, "set current column of selected rows"),
            ch("g =", StartSetExprInput, "set current column of selected rows to SQL expression"),
            ch("z =", StartSetCellExprInput, "set the current cell to a SQL expression over its row"),
            ch("U", Undo, "undo"),
            ch("z U", RedoInput { undo: true }, "undo, then edit the input that made the change (the prompt opens with its text, to fix a typo; `:redo-input` does it after a [U])"),
            ch("R", Redo, "redo"),
        ]),
        group("Sidebar & commands", vec![
            ch("b", ToggleSidebar, "toggle sidebar"),
            ch("<C-g>", CycleSidebar, "sidebar: next page (column, cell, help, plan, Lua pages)"),
            ch(":", StartExInput, "ex command"),
            ch("o", ExPrompt { cmd: "open" }, "open a file (the ex line with `open `)"),
            ch("<C-s>", ExPrompt { cmd: "save" }, "save the sheet (the ex line with `save `)"),
            ch("g <C-s>", ExPrompt { cmd: "save-all" }, "save every sheet (the ex line with `save-all `)"),
            ch("&", ExPrompt { cmd: "join" }, "join with the sheet below (the ex line with `join`; add keys and type)"),
            ch("g &", ExPrompt { cmd: "join-all" }, "join with every sheet below (the ex line with `join-all`; add the type)"),
            ch("<Space>", StartExInput, "ex command (run any command by name)"),
        ]),
        group("Derive & replace", vec![
            ch("=", StartDeriveInput, "new column from a SQL expression (`:derive`)"),
            ch("*", StartSubstInput { mode: crate::action::SubstMode::NewColumn }, "new column: regex replace of this one"),
            ch("g *", StartSubstInput { mode: crate::action::SubstMode::Selected }, "regex replace in selected rows"),
            ch("g z *", StartSubstInput { mode: crate::action::SubstMode::SelectedAll }, "regex replace in selected rows, every column"),
        ]),
        group("Plot & slide", vec![
            ch(".", PlotColumn, "plot this column against the key column"),
            ch("g .", PlotNumerics, "plot the numeric columns against the key column; columns sheet: the selected columns of its sheet"),
            ch("H", SlideCol { by: -1 }, "slide the column left (plot: thinner cursor box)"),
            ch("L", SlideCol { by: 1 }, "slide the column right (plot: wider cursor box)"),
            ch("g H", SlideCol { by: i64::MIN }, "slide the column to the left end of its section; plot: halve the cursor box's width"),
            ch("g L", SlideCol { by: i64::MAX }, "slide the column to the right end of its section; plot: double the cursor box's width"),
            ch("z H", StartSlideInput { left: true }, "slide the column left N places"),
            ch("z L", StartSlideInput { left: false }, "slide the column right N places"),
            ch("<S-Left>", SlideCol { by: -1 }, "slide the column left"),
            ch("<S-Right>", SlideCol { by: 1 }, "slide the column right"),
            ch("g <S-Left>", SlideCol { by: i64::MIN }, "slide the column to the left end of its section"),
            ch("g <S-Right>", SlideCol { by: i64::MAX }, "slide the column to the right end of its section"),
            ch("J", PlotResize { wider: 0, taller: 1 }, "plot: taller cursor box"),
            ch("K", PlotResize { wider: 0, taller: -1 }, "plot: shorter cursor box"),
            ch("g J", OnPlot(PlotCmd::ScaleBox { wide: 0, tall: -1 }), "plot: halve the cursor box's height"),
            ch("g K", OnPlot(PlotCmd::ScaleBox { wide: 0, tall: 1 }), "plot: double the cursor box's height"),
            ch("z z", ScrollTo { at: 1 }, "scroll the cursor row to the middle (VisiData `scroll-middle`); plot: zoom to the cursor box"),
        ]),
        group("Macros, quit & the rest", vec![
            ch("m", ToggleMacroRecord, "record a macro / stop and bind it"),
            ch("D", CommandLog { scope: LogScope::Sheet }, "the command log of this sheet: a row per command that ran on it and on the sheets it was made from, as an ex line (VisiData's `cmdlog-sheet`). [Ctrl-r] reads the log again"),
            ch("z D", CommandLog { scope: LogScope::SheetOnly }, "the command log of this sheet alone (`cmdlog-sheet-only`)"),
            ch("g D", CommandLog { scope: LogScope::All }, "the command log of every sheet since the start (`cmdlog-all`)"),
            ch("<C-d>", ExPrompt { cmd: "save-cmdlog" }, "save the command log as an ex script; see `:save-cmdlog`"),
            ch("<C-k>", ReplayStop, "stop a replay, a script or a macro: the steps that have not run are dropped (`replay-stop`)"),
            ch("g m", MacroSheet, "macros sheet: d deletes, e rebinds, z Ctrl-s commits"),
            ch("z <C-s>", CommitSheet, "commit the sheet's changes (macros sheet; options sheet: save to `options.lua`; a table of a `.duckdb` or SQLite file: write its edits, added rows and deleted rows back to the table after a [y], as VisiData's `commit-sheet`; it can't be undone). Rows match by the table's primary key, as read; a table without one takes added rows only. If another program deleted a row or changed its key since, nothing is written. Hidden columns and new columns aren't written. A database inside an archive is refused: extract it first. The sheet then shows the table as committed. If you edit the sheet while the commit runs, the sheet keeps your edits and [Ctrl-r] reads the table again."),
            ch("O", OptionsSheet, "options sheet: e or Enter sets, a bool flips; d resets to the default; z Ctrl-s saves to options.lua"),
            ch("g O", OpenConfig, "edit `init.lua` in `$VISUAL` or `$EDITOR` (default `vi`), then reload it"),
            ch("<C-p>", OpenStatuses, "the status messages so far (the last 200): time, sheet, kind, text"),
            ch("<C-e>", Errors { all: false }, "the last error"),
            ch("g <C-e>", Errors { all: true }, "every error so far"),
            ch("z <C-e>", ErrorCell, "why this cell is an error: its text and the type it doesn't read as"),
            ch("<C-t>", OpenJobs, "the background jobs running: id, sheet, job, seconds so far"),
            ch("q", PopSheet, "close sheet (quit on the last)"),
            ch("Q", QuitSheetFree, "close sheet for good ([g][U] and [g][S] no longer offer it)"),
            ch("g U", UndoLastQuit, "open the last sheet [q] closed again, as it was left"),
            ch("g q", Quit, "quit all sheets"),
            ch("<C-q>", Quit, "quit"),
            ch("<C-r>", Refresh, "refresh: a sheet read from a file is read again (as [z][Ctrl-r]), a derived sheet is made again from its parent; plot: bin the source's rows again and keep the view"),
            ch("z <C-r>", ReloadRows, "read the file again (types, widths and derived columns stay; edits to rows, the selection and the undo history go; with unsaved edits it asks first)"),
            ch("g <C-r>", ReloadSelected, "sheets list: read the files of the selected sheets again, or of all if none is selected"),
            ch("z <C-h>", HelpCommands, "list the key bindings (`:help`): a sheet of key, action, description, and VisiData's menu path for each (`Column > Sort by > … > sort-asc`; empty for vdrs-only keys and keys you rebound)"),
            ch("z <F1>", HelpCommands, "list the key bindings"),
            ch("<F1>", HelpCommands, "list the key bindings"),
            ch("<C-h>", HelpCommands, "list the key bindings"),
            ch("<BS>", HelpCommands, "list the key bindings (terminals that send Backspace for Ctrl-h)"),
            ch("z <BS>", HelpCommands, "list the key bindings (terminals that send Backspace for Ctrl-h)"),
            ch("<C-^>", JumpPrev, "go to the previous sheet (the one under this one comes to the top; again goes back)"),
            // terminals send Ctrl+^ as Ctrl+6
            ch("<C-6>", JumpPrev, "go to the previous sheet (what most terminals send for Ctrl-^)"),
            ch("g <C-^>", JumpFirst, "go to the first sheet (the bottom of the stack comes to the top)"),
            ch("g <C-6>", JumpFirst, "go to the first sheet (what most terminals send for Ctrl-^)"),
            ch("<A-m>", StartMemoCell, "store the current cell's value under a name (a memo), which SQL expressions read"),
            ch("<A-S-m>", OpenMemos, "the memos sheet: [e] changes a name or a value, [d] removes a memo"),
            ch("<A-1>", JumpSheet { n: 1 }, "go to sheet 1, by the number the sheets list ([S]) shows: its place in the order the sheets were opened"),
            ch("<A-2>", JumpSheet { n: 2 }, "go to sheet 2"),
            ch("<A-3>", JumpSheet { n: 3 }, "go to sheet 3"),
            ch("<A-4>", JumpSheet { n: 4 }, "go to sheet 4"),
            ch("<A-5>", JumpSheet { n: 5 }, "go to sheet 5"),
            ch("<A-6>", JumpSheet { n: 6 }, "go to sheet 6"),
            ch("<A-7>", JumpSheet { n: 7 }, "go to sheet 7"),
            ch("<A-8>", JumpSheet { n: 8 }, "go to sheet 8"),
            ch("<A-9>", JumpSheet { n: 9 }, "go to sheet 9"),
            ch("<A-0>", JumpSheet { n: 10 }, "go to sheet 10"),
            ch("g >", OpenSibling { next: true }, "open the next file or table in place of this one (from the directory sheet or table list this one was opened from)"),
            ch("g <", OpenSibling { next: false }, "open the previous file or table in place of this one"),
            ch("V", Visual { block: false }, "visual: start a row range at the cursor; moves extend it. [s] [u] select / unselect its rows, [y] copies, [d] deletes, [x] cuts, [e] sets the column (`:'<,'> setcol`), [\"] opens them as a sheet, [:] starts `:'<,'>`; [Esc] or [V] closes it"),
            ch("<C-v>", ShowVersion, "show the version (VisiData `show-version`); a cell block (rows and columns, the same verbs, and [-] hides its columns) is `:visual-block` or vim-profile [Ctrl-v]"),
            ch("z o", OpenCellFile, "open the file path in the current cell as a sheet"),
            ch("<C-z>", Suspend, "suspend vdrs to the shell; `fg` brings it back"),
            ch("<C-c>", CancelJobs, "cancel this sheet's background jobs"),
            ch("g <C-c>", CancelAllJobs, "cancel all background jobs"),
            ch("z <C-c>", CancelRows { selected: false }, "sheets list: cancel the background jobs of the cursor row's sheet"),
            ch("g z <C-c>", CancelRows { selected: true }, "sheets list: cancel the background jobs of the selected sheets"),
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
