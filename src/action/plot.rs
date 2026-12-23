//! The commands that only a plot sheet has (S-102).

use super::{Action, RowSpan, SelOp};
use crate::sheet::PlotAxis;

/// One command of a plot sheet. The commands it shares with other sheets
/// (`go-leftmost`, `reload-sheet`) are ordinary actions with a second
/// meaning in `App::plot_command`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlotCmd {
    /// `zh` `zl` `zj` `zk`: the cursor box by that many screen cells.
    Nudge { right: i8, up: i8 },
    /// `gH` `gL` `gJ` `gK`: the box's sides, halved (-1) or doubled (1).
    ScaleBox { wide: i8, tall: i8 },
    /// `g_`: the y range of the points in the x range in view.
    FitY,
    /// `v`: the axis labels and the legend shown or hidden.
    Labels,
    /// `1` … `9`: hide or show that series of the legend, counted from 1.
    Toggle(u8),
    /// Act on the source sheet's rows: those with a point in the cursor box,
    /// or `visible`, anywhere in the view.
    Rows { what: PlotRows, visible: bool },
    /// `gzx` `gzy`: remove every reference line at a value of that axis.
    EraseLines(PlotAxis),
    /// A command that takes `text` typed on the ex line. Without text it
    /// opens the line with a suggestion.
    Set { what: PlotArg, text: String },
}

/// What a [`PlotCmd::Rows`] does with the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotRows {
    Select(SelOp),
    /// Open them as a sheet.
    Open,
    /// Delete them from the source sheet.
    Delete,
}

impl PlotRows {
    /// The command on the rows in the box.
    pub const fn in_box(self) -> Action {
        Action::OnPlot(PlotCmd::Rows { what: self, visible: false })
    }

    /// The command on the rows in view.
    pub const fn in_view(self) -> Action {
        Action::OnPlot(PlotCmd::Rows { what: self, visible: true })
    }
}

/// What a [`PlotCmd::Set`] sets, from its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotArg {
    /// `x`: the x range.
    RangeX,
    /// `y`: the y range.
    RangeY,
    /// `z_`: how many y units are as long as one x unit.
    Aspect,
    /// `gx` `gy`: reference lines at one or more values of that axis.
    DrawLines(PlotAxis),
    /// `zx` `zy`: remove the lines at these values.
    EraseLinesAt(PlotAxis),
}

impl PlotArg {
    pub const ALL: [(PlotArg, &'static str); 7] = [
        (PlotArg::RangeX, "resize-x-input"),
        (PlotArg::RangeY, "resize-y-input"),
        (PlotArg::Aspect, "set-aspect"),
        (PlotArg::DrawLines(PlotAxis::X), "draw-refline-x"),
        (PlotArg::DrawLines(PlotAxis::Y), "draw-refline-y"),
        (PlotArg::EraseLinesAt(PlotAxis::X), "erase-refline-x"),
        (PlotArg::EraseLinesAt(PlotAxis::Y), "erase-refline-y"),
    ];

    /// The command's name, as typed after `:`.
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(a, _)| *a == self).map_or("", |(_, n)| n)
    }

    /// The command `name`, with `_` as good as `-`.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.replace('_', "-");
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(a, _)| *a)
    }

    /// The command without its text: it asks for it.
    pub const fn ask(self) -> Action {
        Action::OnPlot(PlotCmd::Set { what: self, text: String::new() })
    }
}

impl Action {
    /// The plot command that a table command's key runs on a plot, as
    /// VisiData's canvas binds it. `None`: no command of its own.
    pub fn on_plot(&self) -> Option<Action> {
        Some(match self {
            Action::PanCells { right } => {
                Action::OnPlot(PlotCmd::Nudge { right: if *right { 1 } else { -1 }, up: 0 })
            }
            Action::ScrollCells { down } => {
                Action::OnPlot(PlotCmd::Nudge { right: 0, up: if *down { -1 } else { 1 } })
            }
            Action::SlideCol { by: i64::MIN } => {
                Action::OnPlot(PlotCmd::ScaleBox { wide: -1, tall: 0 })
            }
            Action::SlideCol { by: i64::MAX } => {
                Action::OnPlot(PlotCmd::ScaleBox { wide: 1, tall: 0 })
            }
            Action::SelectRow => PlotRows::Select(SelOp::Select).in_box(),
            Action::ToggleSelectRow => PlotRows::Select(SelOp::Toggle).in_box(),
            Action::UnselectRow => PlotRows::Select(SelOp::Unselect).in_box(),
            Action::SubmitRow => PlotRows::Open.in_box(),
            Action::DeleteRow => PlotRows::Delete.in_box(),
            Action::SelectAll => PlotRows::Select(SelOp::Select).in_view(),
            Action::SelectRows { span: RowSpan::All, op } => PlotRows::Select(*op).in_view(),
            Action::UnselectAll => PlotRows::Select(SelOp::Unselect).in_view(),
            Action::SubmitSelected => PlotRows::Open.in_view(),
            Action::DeleteSelected => PlotRows::Delete.in_view(),
            Action::CutRow => PlotArg::RangeX.ask(),
            Action::CopyRow => PlotArg::RangeY.ask(),
            Action::CutSelected => PlotArg::DrawLines(PlotAxis::X).ask(),
            Action::CopySelected => PlotArg::DrawLines(PlotAxis::Y).ask(),
            Action::CutCell => PlotArg::EraseLinesAt(PlotAxis::X).ask(),
            Action::CopyCell => PlotArg::EraseLinesAt(PlotAxis::Y).ask(),
            Action::CutCells => Action::OnPlot(PlotCmd::EraseLines(PlotAxis::X)),
            Action::CopyCells => Action::OnPlot(PlotCmd::EraseLines(PlotAxis::Y)),
            Action::StartWidthInput { all: false } => PlotArg::Aspect.ask(),
            Action::ResizeColsMax => Action::OnPlot(PlotCmd::FitY),
            Action::ToggleMultiline => Action::OnPlot(PlotCmd::Labels),
            _ => return None,
        })
    }
}
