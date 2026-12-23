//! What dispatch asks of an action: undo checkpoint, rematerialize, jumplist, `.`.

use super::Action;

impl Action {
    /// True = re-materialize the window after dispatch; false = cosmetic.
    /// Paging/`G` aren't listed: their handlers re-materialize only when the window slides.
    pub fn affects_data(&self) -> bool {
        matches!(
            self,
            Action::SetFilter { .. }
                | Action::SetFilterExpr { .. }
                | Action::Color { .. }
                | Action::ColorFromCol { .. }
                | Action::NoColor { .. }
                | Action::Validate { .. }
                | Action::ClearFilter
                | Action::SortAsc
                | Action::SortDesc
                | Action::SortChange { .. }
                | Action::SortKeysAdd { .. }
                | Action::SetSort { .. }
                | Action::ClearSort
        )
    }

    /// Whether `dispatch` checkpoints before this action for `U`. Rename,
    /// `:derive` and `:setcol` are undoable too, but checkpoint themselves after
    /// validating, so a rejected command leaves no empty undo step. Selections
    /// and `:uniform` found by a job checkpoint when it lands with a change
    /// (`JobDone::Select`, `JobDone::Hide`).
    pub fn undoable(&self) -> bool {
        matches!(
            self,
            Action::HideCol
                | Action::HideNamed { .. }
                | Action::Patch { .. }
                | Action::UnhideAll
                | Action::KeyCol
                | Action::UnkeyCol
                | Action::UnkeyAll
                | Action::TypeCastInt
                | Action::TypeCastFloat
                | Action::TypeCastString
                | Action::TypeCastDate
                | Action::TypeCastDateAs { .. }
                | Action::TypeCastCurrency
                | Action::TypeCastDecimal
                | Action::TypeCastLen
                | Action::TypeAny
                | Action::FreezeColumn
                | Action::UnfreezeAll
                | Action::SetFilter { .. }
                | Action::SetFilterExpr { .. }
                | Action::Color { .. }
                | Action::ColorFromCol { .. }
                | Action::NoColor { .. }
                | Action::ClearFilter
                | Action::SortAsc
                | Action::SortDesc
                | Action::SetSort { .. }
                | Action::ClearSort
                | Action::ToggleSelectRow
                | Action::SelectRow
                | Action::UnselectRow
                | Action::UnselectAll
                | Action::SelectIds { .. }
                | Action::SortChange { .. }
                | Action::SortKeysAdd { .. }
        )
    }

    /// An edit that names rows: on a derived sheet it needs the rows copied
    /// into memory first (S-45 A), which `dispatch` does in a job (S-93 §5).
    /// A missing variant still works: its edit copies on the UI thread.
    pub fn edits_rows(&self) -> bool {
        use Action::*;
        matches!(
            self,
            EditCell { .. }
                | SetCol { .. }
                | SetExpr { .. }
                | SetCellExpr { .. }
                | SetColFake { .. }
                | SetColIncr
                | SetColIncrStep { .. }
                | SetColFill
                | Substitute { .. }
                | SubstPrompted { .. }
                | PasteCell
                | PasteCells
                | SysPasteCells
                | SysPasteCellsSelected
                | CutCell
                | CutCells
                | DeleteCell
                | DeleteCells
                | DeleteRow
                | CutRow
                | DeleteSelected
                | CutSelected
                | AddRow
                | AddRows { .. }
                | PasteAfter
                | PasteBefore
                | DedupeRows
                | RandomRows { .. }
                | SysEditRows { .. }
        )
    }

    /// A big move the jumplist remembers the place before (S-26 A7).
    pub fn is_jump(&self) -> bool {
        use Action::*;
        matches!(
            self,
            GotoTop
                | GotoBottom
                | SetCursor { .. }
                | SearchNext
                | SearchPrev
                | JumpPrev
                | JumpSheet { .. }
                | JumpSheetNamed { .. }
                | JumpFirst
                | SearchCell { .. }
                | ValueChange { .. }
                | SubmitRow
                | OpenFreqTable
                | OpenSheetSwitcher
                | OpenSheetsAll
                | GoRow { .. }
        )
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
            GoRow { .. } | SortChange { .. } | SortKeysAdd { .. } => true,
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

    /// Prompt editing actions: bindable in the input layer, not ex commands.
    pub fn is_input_layer(&self) -> bool {
        matches!(
            self,
            Action::SubmitInput
                | Action::CancelInput
                | Action::InputBackspace
                | Action::InputNormal
        )
    }
}
