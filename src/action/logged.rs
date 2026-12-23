//! What the command log (S-103) keeps of an action.

use super::{Action, PlotCmd};

/// How the command log shows an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logged {
    /// Not in the log: it moves the cursor or the view, opens a prompt, or
    /// runs other actions, which are logged themselves.
    No,
    /// It needs no sheet: an option, a file to open.
    Global,
    /// It acts on the sheet, wherever the cursor is.
    Sheet,
    /// It reads the cursor's row or column.
    Cursor,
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

impl Action {
    /// What the command log keeps of this action. No wildcard: a new action
    /// must say. VisiData's list is `nonLogged` in its `cmdlog.py`.
    #[rustfmt::skip]
    pub fn logged(&self) -> Logged {
        use Action::*;
        match self {
            // moves, searches, scrolls and the screen
            CursorDown { .. } | CursorUp { .. } | CursorLeft { .. } | CursorRight { .. }
            | PageDown | PageUp | GotoTop | GotoBottom | GotoLeftmost | GotoRightmost
            | GoRow { .. } | PageCols { .. } | GotoSelected { .. } | NullChange { .. }
            | ValueChange { .. } | SearchCell { .. } | SearchNext | SearchPrev
            | HighlightClear | SetCursor { .. } | HalfPage { .. } | ScreenRow { .. }
            | ScrollTo { .. } | CellMotion { .. } | ScrollCells { .. }
            | ScrollCellsEnd { .. } | PanCells { .. } | PanCellsEnd { .. }
            | ScrollView { .. } | ScrollColEdge { .. } | Visual { .. } | Reselect
            | SetMark | GoMark | PlotResize { .. } | ZoomAll | ZoomCursor | Redraw
            | SplitPane { .. } | ClosePane | FocusPane | SwapPanes | Link { .. }
            | ToggleMultiline | TogglePlanPanel | ToggleSidebar | ToggleFooter
            | ToggleGraphGrid | CycleSidebar | ShowSidebar { .. } | ThemeInput
            | ThemeDefault => Logged::No,
            // sheets that are closed, reached, or list what vdrs did
            Quit | ForceQuit | PopSheet | ForcePopSheet | QuitSheetFree | UndoLastQuit
            | JumpPrev | JumpSheet { .. } | JumpSheetNamed { .. } | JumpFirst | JumpBack
            | JumpForward | Jumps | HelpCommands | ShowVersion | OpenStatuses
            | Errors { .. } | ErrorCell | OpenJobs | OpenConfig | OptionsSheet | MacroSheet
            | OpenMemos | OpenUndoTree | Validations | Handlers | Notes | Registers
            | CommandLog { .. } | SaveCommandLog { .. } | ReplayStop => Logged::No,
            // history, jobs, trust, the terminal and the system clipboard
            Undo | Redo | RedoInput { .. } | TimeWalk { .. } | CancelJobs | CancelAllJobs
            | CancelRows { .. } | Trust { .. } | Suspend | MkSession { .. } | OpenUrl
            | SysCopyRow | SysCopySelected | SysCopyCell | SysCopyCells | SysCopyColName
            | CopyStats | RegisterPrefix => Logged::No,
            // these run other actions
            ExCommand(_) | Lua(_) | LuaCommand { .. } | Macro(_) | RepeatLast
            | Source { .. } | Operator { .. } | ToggleMacroRecord | RecordMacro
            | PlayMacro | ReplayRow | ReplayAll => Logged::No,
            // prompts: the submitted action is logged
            StartGoColInput | StartGoRowInput | StartGoColRegexInput | StartMeltRegexInput
            | ExPrompt { .. } | StartWidthInput { .. } | StartHeightInput
            | SetcolPrecisionInput | StartRenameColInput | StartCustomDateInput
            | StartMemoCell | StartSelectInput { .. } | StartSelectExprInput { .. }
            | StartAddRowsInput | StartExpandDepthInput { .. }
            | StartContractDepthInput { .. } | StartAggregateInput { .. } | StartExInput
            | StartSetCellExprInput | StartEditInput | SysEditCell | SysEditSelected
            | StartSetColInput | StartSetExprInput | StartDiffInput
            | StartSearchInput { .. } | StartSearchKeysInput | StartSearchExprInput { .. }
            | StartDeriveInput | StartFilterInput | SubmitInput | CancelInput
            | InputBackspace | InputNormal | StartSubstInput { .. } | StartNoteInput
            | StartAddColInput | StartNumberInput { .. } | StartCaptureInput
            | StartSlideInput { .. } => Logged::No,
            // it shows the value
            SetOption { value: None, .. } => Logged::No,
            OnPlot(PlotCmd::Set { text, .. }) if text.is_empty() => Logged::No,

            Open { .. } | OpenNew | OpenSysPaste { .. } | SetOption { .. }
            | SaveAll { .. } => Logged::Global,

            OnPlot(_) | UnfreezeAll | Melt | MeltRegex { .. } | Transpose | Corr | Qq
            | FreqKeys | JoinCols | JoinAll { .. } | JoinSheetsCols { .. }
            | AddColRankSheet | AddColSource | TypeFloatSiSelected
            | TypeCustomDateSelected { .. } | ResizeColsMax | SetRowHeight { .. }
            | RowHeightMax | ResizeMaxAll { .. } | UnhideAll | UnkeyAll | SetFilter { .. }
            | ClearFilter | SetSort { .. } | ClearSort | OpenSheetSwitcher | OpenSheetsAll
            | Pivot { .. } | Unpivot { .. } | Diff { .. } | Tail { .. } | CommitSheet
            | SelectAll | UnselectAll | CleanNames | DupSelected | SelectDuplicateRows
            | SelectRandom { .. } | RandomRows { .. } | DedupeRows | CopySelected
            | DeleteSelected | CutSelected | OpenDirParent | OpenSibling { .. }
            | OpenColumns | OpenColumnsAll | KeySelected { .. } | TypeSelected { .. }
            | AggregateCols { .. } | Save { .. } | SaveCols { .. } | SaveSelected { .. }
            | Export { .. } | Join { .. } | Lookup { .. } | Sql { .. } | ExecSql { .. }
            | SelectExpr { .. } | SetFilterExpr { .. } | Color { .. } | Scale { .. }
            | DataBar { .. } | NoColor { .. } | Validate { .. } | HideUniform | DupSheet
            | Describe | DescribeAll | FreqSummary | SortKeys { .. } | SelectIds { .. }
            | HideNamed { .. } | Order { .. } | Plot { .. } | Line { .. } | Map { .. }
            | BarColumns { .. } | PlotNumerics | RenameSheet { .. } | GuardSheet { .. }
            | Refresh | ReloadRows | ReloadSelected | SysEditRows { .. }
            | SubmitSelected => Logged::Sheet,

            FreezeColumn | FreezeCol | SelectBefore | UnselectBefore
            | SelectToSelected { .. } | SortChange { .. } | SortAdd { .. } | SortKeysAdd { .. }
            | SelectRows { .. } | SelectEqualRow { .. } | SelectExactCell | OpenCell
            | AddColAggregate { .. } | DiveExcept { .. } | OpenCellFile | ResizeColMax
            | ResizeColHalf | SetWidth { .. } | HideCol | KeyCol | UnkeyCol
            | RenameCol { .. } | RenameColsFromRows { .. } | TypeCastInt | TypeCastFloat
            | TypeCastString | TypeCastDate | TypeCastDateAs { .. } | TypeCastCurrency
            | TypeCastDecimal | TypeCastJson | TypeCastLen | TypeAny | TypeCastFloatSi
            | TypeCastCustomDate { .. } | SortAsc | SortDesc | OpenFreqTable | SubmitRow
            | MemoCell { .. } | ToggleSelectRow | SelectRow | UnselectRow
            | SelectByRegex { .. } | SelectEqualCell | SelectEqualSelected | SelectFirst
            | AddColHistogram | AddColWindow { .. } | Bin { .. } | AddColSparkline
            | SelectColDuplicates | SelectErrors { .. } | SelectAround { .. } | CopyRow
            | CopyCell | CopyCells | SysPasteCells | SysPasteCellsSelected | PasteCell
            | PasteCells | CutCell | CutCells | DeleteCell | DeleteCells | DeleteRow
            | CutRow | AddRow | AddRows { .. } | PasteAfter | PasteBefore
            | ExpandCol { .. } | ExpandCols { .. } | ContractCol { .. }
            | ContractCols { .. } | UnfurlCol | AggregateCol { .. }
            | MemoAggregate { .. } | Derive { .. } | SetColFake { .. } | FakeMask { .. }
            | AddColShell { .. } | SetExpr { .. } | SetCellExpr { .. }
            | ColorFromCol { .. } | SetCol { .. } | EditCell { .. } | AddColAggr { .. }
            | CopyFiles { .. } | PivotCurrent | Patch { .. } | Substitute { .. }
            | SubstPrompted { .. } | Hits { .. } | SetNote { .. } | AddCol { .. }
            | AddColIncr | AddColIncrKey | SetColIncr | AddColsBulk { .. }
            | AddColIncrStep { .. } | SetColIncrStep { .. } | SetColFill | PrecisionMore
            | PrecisionLess | SetPrecision { .. } | SetFmtstr { .. }
            | SetFormatEnum { .. } | SetColFreeze | AddColSplit { .. } | SlideCol { .. }
            | Capture { .. } | PlotColumn | LineColumn | Bars => Logged::Cursor,
        }
    }
}
