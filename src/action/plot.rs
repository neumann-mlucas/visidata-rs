//! The commands that only a plot sheet has (S-102).

/// One command of a plot sheet. The commands it shares with other sheets
/// (`go-leftmost`, `reload-sheet`) are ordinary actions with a second
/// meaning in `App::plot_command`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlotCmd {
    /// `zh` `zl` `zj` `zk`: the cursor box by that many screen cells.
    Nudge { right: i8, up: i8 },
    /// `gH` `gL` `gJ` `gK`: the box's sides, halved (-1) or doubled (1).
    ScaleBox { wide: i8, tall: i8 },
}
