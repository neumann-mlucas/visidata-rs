//! What dispatch asks of an action: undo checkpoint, rematerialize, jumplist, `.`.

use super::{Action, PlotCmd};

/// What `dispatch` does around an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Nothing more. An action that can refuse its input is here even if it
    /// edits: it makes its own checkpoint once the input is good, so a refused
    /// one leaves no empty undo step (rename, `:derive`, `:setcol`). A job's
    /// change makes its checkpoint when it lands (`JobDone::Select`,
    /// `JobDone::Hide`). Paging and `G` load a window only when it slides.
    Plain,
    /// A checkpoint before it, for `U`.
    Checkpoint,
    /// A checkpoint before it, and a new window after it.
    Query,
    /// A new window after it.
    Reload,
    /// It edits rows it names: a derived sheet's are copied into memory first
    /// (S-45 A), in a job (S-93 §5). It makes its own checkpoint.
    EditRows,
    /// A big move: the jumplist keeps the place before it (S-26 A7).
    Jump,
    /// It edits the prompt: bindable in the input layer, not an ex command.
    Input,
}

impl Action {
    /// What `dispatch` does around this action. No wildcard: a new action must
    /// say.
    #[rustfmt::skip]
    pub fn effect(&self) -> Effect {
        use Action::*;
        match self {
            FreezeColumn | HideCol | HideNamed { .. } | KeyCol | Patch { .. } | SelectIds { .. }
            | SelectRow | ToggleSelectRow | TypeAny | TypeCastCurrency | TypeCastDate
            | TypeCastDateAs { .. } | TypeCastDecimal | TypeCastFloat | TypeCastInt | TypeCastLen
            | TypeCastString | UnfreezeAll | UnhideAll | UnkeyAll | UnkeyCol | UnselectAll
            | UnselectRow => Effect::Checkpoint,
            ClearFilter | ClearSort | Color { .. } | ColorFromCol { .. } | NoColor { .. }
            | SetFilter { .. } | SetFilterExpr { .. } | SetSort { .. } | SortAdd { .. } | SortAsc
            | SortChange { .. } | SortDesc | SortKeysAdd { .. } => Effect::Query,
            Validate { .. } => Effect::Reload,
            AddRow | AddRows { .. } | CutCell | CutCells | CutRow | CutSelected | DedupeRows
            | DeleteCell | DeleteCells | DeleteRow | DeleteSelected | EditCell { .. }
            | PasteAfter | PasteBefore | PasteCell | PasteCells | RandomRows { .. }
            | SetCellExpr { .. } | SetCol { .. } | SetColFake { .. } | SetColFill | SetColIncr
            | SetColIncrStep { .. } | SetExpr { .. } | SubstPrompted { .. } | Substitute { .. }
            | SysEditRows { .. } | SysPasteCells | SysPasteCellsSelected => Effect::EditRows,
            GoRow { .. } | GotoBottom | GotoTop | JumpFirst | JumpPrev | JumpSheet { .. }
            | JumpSheetNamed { .. } | OpenFreqTable | OpenSheetSwitcher | OpenSheetsAll
            | SearchCell { .. } | SearchNext | SearchPrev | SetCursor { .. } | SubmitRow
            | ValueChange { .. } => Effect::Jump,
            CancelInput | InputBackspace | InputNormal | SubmitInput => Effect::Input,
            AddCol { .. } | AddColAggr { .. } | AddColAggregate { .. } | AddColHistogram
            | AddColIncr | AddColIncrKey | AddColIncrStep { .. } | AddColRankSheet
            | AddColShell { .. } | AddColSource | AddColSparkline | AddColSplit { .. }
            | AddColWindow { .. } | AddColsBulk { .. } | AggregateCol { .. }
            | AggregateCols { .. } | BarColumns { .. } | Bars | Bin { .. } | CancelAllJobs
            | CancelJobs | CancelRows { .. } | Capture { .. } | CellMotion { .. } | CleanNames
            | ClosePane | CommandLog { .. } | CommitSheet | ContractCol { .. }
            | ContractCols { .. } | CopyCell | CopyCells | CopyFiles { .. } | CopyRow
            | CopySelected | CopyStats | Corr | CursorDown { .. } | CursorLeft { .. }
            | CursorRight { .. } | CursorUp { .. } | CycleSidebar | DataBar { .. }
            | Derive { .. } | Describe | DescribeAll | Diff { .. } | DiveExcept { .. }
            | DupSelected | DupSheet | ErrorCell | Errors { .. } | ExCommand(_) | ExPrompt { .. }
            | ExecSql { .. } | ExpandCol { .. } | ExpandCols { .. } | Export { .. }
            | FakeMask { .. } | FocusPane | ForcePopSheet | ForceQuit | FreezeCol | FreqKeys
            | FreqSummary | GoMark | GotoLeftmost | GotoRightmost | GotoSelected { .. }
            | GuardSheet { .. } | HalfPage { .. } | Handlers | HelpCommands | HideUniform
            | HighlightClear | Hits { .. } | Join { .. } | JoinAll { .. } | JoinCols
            | JoinSheetsCols { .. } | JumpBack | JumpForward | Jumps | KeySelected { .. }
            | Line { .. } | LineColumn | Link { .. } | Lookup { .. } | Lua(_) | LuaCommand { .. }
            | Macro(_) | MacroSheet | Map { .. } | Melt | MeltRegex { .. } | MemoAggregate { .. }
            | MemoCell { .. } | MkSession { .. } | Notes | NullChange { .. } | OnPlot(_)
            | Open { .. } | OpenCell | OpenCellFile | OpenColumns | OpenColumnsAll | OpenConfig
            | OpenDirParent | OpenJobs | OpenMemos | OpenNew | OpenSibling { .. } | OpenStatuses
            | OpenSysPaste { .. } | OpenUndoTree | OpenUrl | Operator { .. } | OptionsSheet
            | Order { .. } | PageCols { .. } | PageDown | PageUp | PanCells { .. }
            | PanCellsEnd { .. } | Pivot { .. } | PivotCurrent | PlayMacro | Plot { .. }
            | PlotColumn | PlotNumerics | PlotResize { .. } | PopSheet | PrecisionLess
            | PrecisionMore | Qq | Quit | QuitSheetFree | RecordMacro | Redo | RedoInput { .. }
            | Redraw | Refresh | RegisterPrefix | Registers | ReloadRows | ReloadSelected
            | RenameCol { .. } | RenameColsFromRows { .. } | RenameSheet { .. } | RepeatLast
            | ReplayAll | ReplayRow | ReplayStop | Reselect | ResizeColHalf | ResizeColMax
            | ResizeColsMax | ResizeMaxAll { .. } | RowHeightMax | Save { .. } | SaveAll { .. }
            | SaveCols { .. } | SaveCommandLog { .. } | SaveSelected { .. } | Scale { .. }
            | ScreenRow { .. } | ScrollCells { .. } | ScrollCellsEnd { .. }
            | ScrollColEdge { .. } | ScrollTo { .. } | ScrollView { .. } | SelectAll
            | SelectAround { .. } | SelectBefore | SelectByRegex { .. } | SelectColDuplicates
            | SelectDuplicateRows | SelectEqualCell | SelectEqualRow { .. } | SelectEqualSelected
            | SelectErrors { .. } | SelectExactCell | SelectExpr { .. } | SelectFirst
            | SelectRandom { .. } | SelectRows { .. } | SelectToSelected { .. } | SetColFreeze
            | SetFmtstr { .. } | SetFormatEnum { .. } | SetMark | SetNote { .. }
            | SetOption { .. } | SetPrecision { .. } | SetRowHeight { .. } | SetWidth { .. }
            | SetcolPrecisionInput | ShowSidebar { .. } | ShowVersion | SlideCol { .. }
            | SortKeys { .. } | Source { .. } | SplitPane { .. } | Sql { .. } | StartAddColInput
            | StartAddRowsInput | StartAggregateInput { .. } | StartCaptureInput
            | StartContractDepthInput { .. } | StartCustomDateInput | StartDeriveInput
            | StartDiffInput | StartEditInput | StartExInput | StartExpandDepthInput { .. }
            | StartFilterInput | StartGoColInput | StartGoColRegexInput | StartGoRowInput
            | StartHeightInput | StartMeltRegexInput | StartMemoCell | StartNoteInput
            | StartNumberInput { .. } | StartRenameColInput | StartSearchExprInput { .. }
            | StartSearchInput { .. } | StartSearchKeysInput | StartSelectExprInput { .. }
            | StartSelectInput { .. } | StartSetCellExprInput | StartSetColInput
            | StartSetExprInput | StartSlideInput { .. } | StartSubstInput { .. }
            | StartWidthInput { .. } | SubmitSelected | Suspend | SwapPanes | SysCopyCell
            | SysCopyCells | SysCopyColName | SysCopyRow | SysCopySelected | SysEditCell
            | SysEditSelected | Tail { .. } | ThemeDefault | ThemeInput | TimeWalk { .. }
            | ToggleFooter | ToggleGraphGrid | ToggleMacroRecord | ToggleMultiline
            | TogglePlanPanel | ToggleSidebar | Transpose | Trust { .. }
            | TypeCastCustomDate { .. } | TypeCastFloatSi | TypeCastJson
            | TypeCustomDateSelected { .. } | TypeFloatSiSelected | TypeSelected { .. } | Undo
            | UndoLastQuit | UnfurlCol | Unpivot { .. } | UnselectBefore | Validations
            | Visual { .. } | ZoomAll | ZoomCursor => Effect::Plain,
        }
    }

    /// `dispatch` loads the window again after it.
    pub fn affects_data(&self) -> bool {
        matches!(self.effect(), Effect::Query | Effect::Reload)
    }

    /// `dispatch` makes a checkpoint before it.
    pub fn undoable(&self) -> bool {
        matches!(self.effect(), Effect::Checkpoint | Effect::Query)
    }

    /// Whether `.` should repeat this action. No wildcard: a new action must
    /// say. Prompts stay out: what `.` repeats is the submitted result.
    pub fn repeatable(&self) -> bool {
        use Action::*;
        match self {
            Quit
            | ForceQuit
            | ForcePopSheet
            | CancelJobs
            | CancelAllJobs
            | CancelRows { .. }
            | PopSheet
            | Redraw
            | RepeatLast
            | Save { .. }
            | SaveCols { .. }
            | Export { .. }
            | ExecSql { .. }
            | Undo
            | RedoInput { .. }
            | Redo
            | TimeWalk { .. }
            | OpenUndoTree
            | OpenDirParent
            | ToggleMacroRecord => false,
            Macro(_) => true,
            Open { .. } | SetCursor { .. } | Source { .. } | SelectIds { .. } => true,
            OpenSysPaste { .. } | SaveAll { .. } | SaveSelected { .. } => true,
            CopyFiles { .. } | MemoCell { .. } => true,
            MkSession { .. }
            | SaveCommandLog { .. }
            | ReplayRow
            | ReplayAll
            | ReplayStop
            | CopyStats
            | Refresh
            | ReloadRows
            | ReloadSelected
            | OpenUrl
            | HighlightClear
            | Link { .. } => false,
            HelpCommands | JumpPrev | Suspend => false,
            JumpSheet { .. } | JumpSheetNamed { .. } | JumpFirst | GuardSheet { .. } => false,
            OpenSibling { .. } | RenameSheet { .. } => true,
            JumpBack | JumpForward | Jumps => false,
            Visual { .. } | Reselect => false,
            HalfPage { .. } | ScreenRow { .. } | ScrollTo { .. } | CellMotion { .. } => true,
            ValueChange { .. } | SearchCell { .. } => true,
            RegisterPrefix | Registers | Operator { .. } => false,
            SetMark | GoMark | RecordMacro | PlayMacro => false,
            SplitPane { .. } | ClosePane | FocusPane | SwapPanes => false,
            Plot { .. } | PlotColumn | PlotNumerics | LineColumn | Bars => true,
            Line { .. } | Map { .. } | BarColumns { .. } => true,
            // without its text the command only asks for it
            OnPlot(PlotCmd::Set { text, .. }) => !text.is_empty(),
            OnPlot(_) => true,
            PlotResize { .. } | ZoomAll | ZoomCursor => false,
            SelectBefore | UnselectBefore | OpenCellFile | ResizeColMax => true,
            ResizeColsMax | ResizeColHalf | SetWidth { .. } => true,
            StartWidthInput { .. } => false,
            ToggleMultiline | SetRowHeight { .. } | RowHeightMax => true,
            ScrollCells { .. } | ScrollCellsEnd { .. } => true,
            PanCells { .. } | PanCellsEnd { .. } | ScrollView { .. } => true,
            ScrollColEdge { .. } | ResizeMaxAll { .. } => true,
            SetColFreeze | AddColSplit { .. } => true,
            StartHeightInput => false,
            SelectToSelected { .. } => true,
            GotoSelected { .. } | NullChange { .. } | SortKeys { .. } | Melt => true,
            Transpose | JoinAll { .. } | FreqKeys | OpenCell | DiveExcept { .. } => true,
            Corr | Qq => true,
            JoinSheetsCols { .. } | JoinCols | AddColAggregate { .. } | AddColRankSheet => true,
            AddColSource => true,
            StartGoColRegexInput | StartMeltRegexInput | ExPrompt { .. } => false,
            StartGoColInput | ShowVersion | SetcolPrecisionInput => false,
            StartGoRowInput | QuitSheetFree | UndoLastQuit | StartNumberInput { .. } => false,
            StartCustomDateInput => false,
            TypeCastFloatSi | TypeCastCustomDate { .. } => true,
            TypeFloatSiSelected | TypeCustomDateSelected { .. } => true,
            AddColsBulk { .. } | AddColIncrStep { .. } | SetColIncrStep { .. } => true,
            AddColWindow { .. } | AddColAggr { .. } => true,
            GoRow { .. } | SortChange { .. } | SortAdd { .. } | SortKeysAdd { .. } => true,
            SelectRows { .. } | SelectEqualRow { .. } | SelectExactCell | PageCols { .. } => true,
            HideNamed { .. } | Patch { .. } => true,
            Substitute { .. } | SubstPrompted { .. } | Hits { .. } => true,
            StartSubstInput { .. } | StartNoteInput | Notes => false,
            SetNote { .. } | Color { .. } | NoColor { .. } | Validate { .. } => true,
            ColorFromCol { .. } => true,
            Validations | Handlers | Trust { .. } => false,
            StartAddColInput | StartCaptureInput => false,
            AddCol { .. }
            | AddColShell { .. }
            | AddColIncr
            | AddColIncrKey
            | SetColIncr
            | SetColFill
            | Capture { .. } => true,
            PrecisionMore | PrecisionLess | SetPrecision { .. } | SetFmtstr { .. } => false,
            SetFormatEnum { .. } => false,
            SetOption { .. }
            | ToggleFooter
            | ToggleGraphGrid
            | MacroSheet
            | CommitSheet
            | OptionsSheet
            | StartMemoCell
            | OpenMemos
            | CommandLog { .. }
            | ThemeInput
            | ThemeDefault => false,
            SlideCol { .. } | Order { .. } => true,
            StartSlideInput { .. } => false,
            Scale { .. } | DataBar { .. } => true,
            OpenSheetSwitcher | OpenSheetsAll => false,
            StartSearchInput { .. }
            | StartSearchKeysInput
            | StartSearchExprInput { .. }
            | StartDeriveInput
            | StartSelectExprInput { .. }
            | StartFilterInput
            | StartExInput
            | StartSelectInput { .. }
            | StartDiffInput
            | StartRenameColInput
            | StartEditInput
            | SysEditCell
            | SysEditSelected
            | SysEditRows { .. }
            | StartSetColInput
            | StartSetExprInput
            | StartSetCellExprInput
            | StartAddRowsInput
            | StartExpandDepthInput { .. }
            | StartContractDepthInput { .. }
            | StartAggregateInput { .. } => false,
            SubmitInput | CancelInput | InputBackspace | InputNormal => false,
            CursorDown { .. }
            | CursorUp { .. }
            | CursorLeft { .. }
            | CursorRight { .. }
            | PageDown
            | PageUp
            | GotoTop
            | GotoBottom
            | GotoLeftmost
            | GotoRightmost => true,
            FreezeColumn
            | FreezeCol
            | UnfreezeAll
            | HideCol
            | UnhideAll
            | KeyCol
            | UnkeyCol
            | UnkeyAll
            | RenameCol { .. }
            | RenameColsFromRows { .. }
            | CleanNames
            | AddColHistogram
            | Bin { .. }
            | AddColSparkline => true,
            TypeCastInt | TypeCastFloat | TypeCastString | TypeCastDate | TypeCastCurrency
            | TypeCastDecimal => true,
            TypeCastDateAs { .. } => true,
            TypeCastJson | TypeCastLen | TypeAny => true,
            SearchNext | SearchPrev | SetFilter { .. } | ClearFilter => true,
            SortAsc | SortDesc | SetSort { .. } | ClearSort => true,
            MeltRegex { .. } => true,
            OpenFreqTable | Pivot { .. } | Unpivot { .. } | Diff { .. } | Tail { .. } => true,
            SubmitRow | SubmitSelected | TogglePlanPanel => true,
            ToggleSidebar | CycleSidebar | ShowSidebar { .. } => true,
            ToggleSelectRow
            | SelectRow
            | UnselectRow
            | SelectAll
            | UnselectAll
            | SelectByRegex { .. }
            | SelectExpr { .. }
            | SelectEqualCell
            | SelectEqualSelected
            | SelectFirst
            | SelectColDuplicates
            | SelectDuplicateRows
            | SelectErrors { .. }
            | SelectRandom { .. }
            | SelectAround { .. }
            | RandomRows { .. }
            | DupSelected => true,
            ExCommand(_)
            | Lua(_)
            | LuaCommand { .. }
            | Join { .. }
            | Lookup { .. }
            | Derive { .. }
            | Sql { .. }
            | SetCol { .. }
            | SetExpr { .. }
            | SetCellExpr { .. }
            | SetColFake { .. }
            | FakeMask { .. }
            | SetFilterExpr { .. }
            | EditCell { .. } => true,
            HideUniform | DupSheet | Describe | PivotCurrent | DedupeRows => true,
            DescribeAll | FreqSummary => true,
            OpenStatuses | Errors { .. } | ErrorCell | OpenJobs | OpenConfig => false,
            CopyRow | CopySelected | CopyCell | CopyCells => true,
            SysCopyRow | SysCopySelected | SysCopyCell | SysCopyCells => true,
            SysCopyColName => true,
            SysPasteCells | SysPasteCellsSelected => true,
            PasteCell | PasteCells | CutCell | CutCells | DeleteCell | DeleteCells => true,
            DeleteRow | DeleteSelected | CutRow | CutSelected => true,
            AddRow | AddRows { .. } | PasteAfter | PasteBefore | OpenNew => true,
            ExpandCol { .. }
            | ExpandCols { .. }
            | ContractCol { .. }
            | ContractCols { .. }
            | UnfurlCol => true,
            OpenColumns | OpenColumnsAll | KeySelected { .. } | TypeSelected { .. } => true,
            AggregateCol { .. } | AggregateCols { .. } | MemoAggregate { .. } => true,
        }
    }

    /// Whether a plot lets this command through to its usual meaning (S-102):
    /// one that leaves the sheet's rows and columns alone. A plot refuses the
    /// rest, unless it gives one a meaning of its own (`App::plot_command`).
    /// No wildcard: a new action must say.
    #[rustfmt::skip]
    pub fn allowed_on_plot(&self) -> bool {
        use Action::*;
        match self {
            Quit | ForceQuit | PopSheet | ForcePopSheet | QuitSheetFree | UndoLastQuit
            | CancelJobs | CancelAllJobs | CancelRows { .. } | Redraw | Suspend | RepeatLast
            | Undo | Redo | TimeWalk { .. } | OpenUndoTree | Macro(_) | ToggleMacroRecord
            | RecordMacro | PlayMacro | MacroSheet | Lua(_) | LuaCommand { .. } | ExCommand(_)
            | ExPrompt { .. } | StartExInput | Save { .. } | SaveAll { .. } | Export { .. }
            | ExecSql { .. } | MkSession { .. } | Open { .. } | OpenNew | OpenSysPaste { .. }
            | OpenDirParent | OpenSibling { .. } | Source { .. } | SetCursor { .. } | Refresh
            | HighlightClear | HelpCommands | ShowVersion | JumpPrev | JumpSheet { .. }
            | JumpSheetNamed { .. } | JumpFirst | JumpBack | JumpForward | Jumps
            | RenameSheet { .. } | GuardSheet { .. } | GoMark | Registers | SplitPane { .. }
            | ClosePane | FocusPane | SwapPanes | SetOption { .. } | ToggleFooter
            | ToggleGraphGrid | ToggleMultiline | OptionsSheet | OpenMemos | ThemeInput
            | CommandLog { .. } | SaveCommandLog { .. } | ReplayRow | ReplayAll | ReplayStop
            | ThemeDefault | CycleSidebar | ToggleSidebar | ShowSidebar { .. }
            | TogglePlanPanel | OpenSheetSwitcher | OpenSheetsAll | OpenColumnsAll | DupSheet
            | OpenStatuses | Errors { .. } | OpenJobs | OpenConfig | Handlers | Trust { .. }
            | SubmitInput | CancelInput | InputBackspace | InputNormal => true,
            AddCol { .. } | AddColAggr { .. } | AddColAggregate { .. } | AddColHistogram
            | AddColIncr | AddColIncrKey | AddColIncrStep { .. } | AddColRankSheet
            | AddColShell { .. } | AddColSource | AddColSparkline | AddColSplit { .. }
            | AddColWindow { .. } | AddColsBulk { .. } | AddRow | AddRows { .. }
            | AggregateCol { .. } | AggregateCols { .. } | BarColumns { .. } | Bars
            | Bin { .. } | Capture { .. } | CellMotion { .. } | CleanNames | ClearFilter
            | ClearSort | Color { .. } | ColorFromCol { .. } | CommitSheet
            | ContractCol { .. } | ContractCols { .. } | CopyCell | CopyCells
            | CopyFiles { .. } | CopyRow | CopySelected | CopyStats | Corr | CursorDown { .. }
            | CursorLeft { .. } | CursorRight { .. } | CursorUp { .. } | CutCell | CutCells
            | CutRow | CutSelected | DataBar { .. } | DedupeRows | DeleteCell | DeleteCells
            | DeleteRow | DeleteSelected | Derive { .. } | Describe | DescribeAll
            | Diff { .. } | DiveExcept { .. } | DupSelected | EditCell { .. } | ErrorCell
            | ExpandCol { .. } | ExpandCols { .. } | FakeMask { .. } | FreezeCol
            | FreezeColumn | FreqKeys | FreqSummary | GoRow { .. } | GotoBottom | GotoLeftmost
            | GotoRightmost | GotoSelected { .. } | GotoTop | HalfPage { .. } | HideCol
            | HideNamed { .. } | HideUniform | Hits { .. } | Join { .. } | JoinAll { .. }
            | JoinCols | JoinSheetsCols { .. } | KeyCol | KeySelected { .. } | Line { .. }
            | LineColumn | Link { .. } | Lookup { .. } | Map { .. } | Melt | MeltRegex { .. }
            | MemoAggregate { .. } | MemoCell { .. } | NoColor { .. } | Notes
            | NullChange { .. } | OnPlot(_) | OpenCell | OpenCellFile | OpenColumns | OpenFreqTable
            | OpenUrl | Operator { .. } | Order { .. } | PageCols { .. } | PageDown | PageUp
            | PanCells { .. } | PanCellsEnd { .. } | PasteAfter | PasteBefore | PasteCell
            | PasteCells | Patch { .. } | Pivot { .. } | PivotCurrent | Plot { .. }
            | PlotColumn | PlotNumerics | PlotResize { .. } | PrecisionLess | PrecisionMore
            | Qq | RandomRows { .. } | RedoInput { .. } | RegisterPrefix | ReloadRows
            | ReloadSelected | RenameCol { .. } | RenameColsFromRows { .. } | Reselect
            | ResizeColHalf | ResizeColMax | ResizeColsMax | ResizeMaxAll { .. }
            | RowHeightMax | SaveCols { .. } | SaveSelected { .. } | Scale { .. }
            | ScreenRow { .. } | ScrollCells { .. } | ScrollCellsEnd { .. }
            | ScrollColEdge { .. } | ScrollTo { .. } | ScrollView { .. } | SearchCell { .. }
            | SearchNext | SearchPrev | SelectAll | SelectAround { .. } | SelectBefore
            | SelectByRegex { .. } | SelectColDuplicates | SelectDuplicateRows
            | SelectEqualCell | SelectEqualRow { .. } | SelectEqualSelected
            | SelectErrors { .. } | SelectExactCell | SelectExpr { .. } | SelectFirst
            | SelectIds { .. } | SelectRandom { .. } | SelectRow | SelectRows { .. }
            | SelectToSelected { .. } | SetCellExpr { .. } | SetCol { .. } | SetColFake { .. }
            | SetColFill | SetColFreeze | SetColIncr | SetColIncrStep { .. } | SetExpr { .. }
            | SetFilter { .. } | SetFilterExpr { .. } | SetFmtstr { .. }
            | SetFormatEnum { .. } | SetMark | SetNote { .. } | SetPrecision { .. }
            | SetRowHeight { .. } | SetSort { .. } | SetWidth { .. } | SetcolPrecisionInput
            | SlideCol { .. } | SortAsc | SortChange { .. } | SortDesc | SortKeys { .. }
            | SortAdd { .. } | SortKeysAdd { .. } | Sql { .. } | StartAddColInput | StartAddRowsInput
            | StartAggregateInput { .. } | StartCaptureInput | StartContractDepthInput { .. }
            | StartCustomDateInput | StartDeriveInput | StartDiffInput | StartEditInput
            | StartExpandDepthInput { .. } | StartFilterInput | StartGoColInput
            | StartGoColRegexInput | StartGoRowInput | StartHeightInput | StartMeltRegexInput
            | StartMemoCell | StartNoteInput | StartNumberInput { .. } | StartRenameColInput
            | StartSearchExprInput { .. } | StartSearchInput { .. } | StartSearchKeysInput
            | StartSelectExprInput { .. } | StartSelectInput { .. } | StartSetCellExprInput
            | StartSetColInput | StartSetExprInput | StartSlideInput { .. }
            | StartSubstInput { .. } | StartWidthInput { .. } | SubmitRow | SubmitSelected
            | SubstPrompted { .. } | Substitute { .. } | SysCopyCell | SysCopyCells
            | SysCopyColName | SysCopyRow | SysCopySelected | SysEditCell | SysEditRows { .. }
            | SysEditSelected | SysPasteCells | SysPasteCellsSelected | Tail { .. }
            | ToggleSelectRow | Transpose | TypeAny | TypeCastCurrency
            | TypeCastCustomDate { .. } | TypeCastDate | TypeCastDateAs { .. }
            | TypeCastDecimal | TypeCastFloat | TypeCastFloatSi | TypeCastInt | TypeCastJson
            | TypeCastLen | TypeCastString | TypeCustomDateSelected { .. }
            | TypeFloatSiSelected | TypeSelected { .. } | UnfreezeAll | UnfurlCol | UnhideAll
            | UnkeyAll | UnkeyCol | Unpivot { .. } | UnselectAll | UnselectBefore
            | UnselectRow | Validate { .. } | Validations | ValueChange { .. } | Visual { .. }
            | ZoomAll | ZoomCursor => false,
        }
    }
}
