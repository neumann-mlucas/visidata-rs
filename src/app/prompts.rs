//! What each prompt is (S-66 §2): its label, what Tab completes, what its
//! preview shows and the help line while it is empty. One `match` with no
//! `_` arm, so a new prompt does not compile until it is described here.

use super::Prompt;
use super::complete::Context;
use crate::exline::History;

/// The preview a prompt runs while its text changes (`app/preview.rs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Preview {
    /// The usage of the typed `:` command while it doesn't parse.
    ExUsage,
    /// A background scan of the view: matches, selects, kept rows.
    Scan,
    /// The values of an expression for five rows.
    Expr,
    /// The cursor cell before and after a regex replace.
    Subst,
    /// The cursor cell's capture groups.
    Capture,
    /// The cursor moves to the first column whose name matches.
    GoCol,
    /// The cursor moves to the column of that number (`zc`).
    GoColNumber,
    /// The name is another column's already (`^`, `za`).
    NameTaken,
    /// Where the column lands (`zH`, `zL`).
    Slide,
    /// How many rows the value goes to (`ge`).
    SetCount,
    /// The typed aggregators over the column, a scan job; only names a
    /// blank has finished.
    Aggregate,
    /// How many columns the expansion makes (`z(`, `gz(`), from the schema.
    ExpandCount,
    /// Whether the file exists (`D`).
    PathExists,
    /// What the key runs now (`m`).
    MacroKey,
}

/// Which history `↑` and `↓` walk in a prompt (S-66 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryKind {
    Ex,
    Regex,
    Expr,
    Path,
    /// Cell values: kept in memory only, since they hold the data (S-66 §8).
    Value,
}

/// One history per kind.
pub(super) struct Histories {
    ex: History,
    regex: History,
    expr: History,
    path: History,
    value: History,
}

impl Histories {
    /// `:` from its old file; the others from `history/<kind>`, `Value` from none.
    pub(super) fn load() -> Self {
        let file = |k: &str| History::load_from(crate::state_path(&format!("history/{k}")));
        Histories {
            ex: History::load(),
            regex: file("regex"),
            expr: file("expr"),
            path: file("path"),
            value: History::in_memory(),
        }
    }

    pub(super) fn get(&mut self, kind: HistoryKind) -> &mut History {
        match kind {
            HistoryKind::Ex => &mut self.ex,
            HistoryKind::Regex => &mut self.regex,
            HistoryKind::Expr => &mut self.expr,
            HistoryKind::Path => &mut self.path,
            HistoryKind::Value => &mut self.value,
        }
    }

    pub(super) fn reset_cursors(&mut self) {
        for h in [&mut self.ex, &mut self.regex, &mut self.expr, &mut self.path, &mut self.value] {
            h.reset_cursor();
        }
    }
}

/// One prompt's description.
#[derive(Debug, Clone, Copy)]
pub(super) struct PromptSpec {
    pub label: &'static str,
    pub complete: Option<Context>,
    pub preview: Option<Preview>,
    /// The dim line while the prompt text is empty: what the prompt takes.
    pub help: &'static str,
    pub history: Option<HistoryKind>,
}

const fn spec(
    label: &'static str,
    complete: Option<Context>,
    preview: Option<Preview>,
    help: &'static str,
) -> PromptSpec {
    PromptSpec { label, complete, preview, help, history: None }
}

impl Prompt {
    pub(super) fn spec(self) -> PromptSpec {
        PromptSpec { history: self.history(), ..self.base_spec() }
    }

    fn base_spec(self) -> PromptSpec {
        use Context as C;
        use Preview as P;
        const SCAN: Option<Preview> = Some(P::Scan);
        match self {
            Prompt::Search { all_columns, backward } => spec(
                match (all_columns, backward) {
                    (false, false) => "/",
                    (false, true) => "?",
                    (true, false) => "g/",
                    (true, true) => "g?",
                },
                (!all_columns).then_some(C::Values { regex: true }),
                SCAN,
                match all_columns {
                    false => "regex on the current column",
                    true => "regex on every visible column",
                },
            ),
            Prompt::SearchExpr { backward } => spec(
                if backward { "searchr by expr: " } else { "search by expr: " },
                Some(C::Expr),
                SCAN,
                "SQL predicate, e.g. amt > 100",
            ),
            Prompt::SearchKeys => {
                spec("row key: ", Some(C::Values { regex: true }), None, "regex on the key columns")
            }
            Prompt::Derive => spec(
                "new column expr= ",
                Some(C::Expr),
                Some(P::Expr),
                "SQL expression, e.g. amt * 2",
            ),
            Prompt::SelectExpr { unselect } => spec(
                if unselect { "unselect by expr: " } else { "select by expr: " },
                Some(C::Expr),
                SCAN,
                "SQL predicate, e.g. amt > 100",
            ),
            Prompt::Filter => spec(
                "filter: ",
                Some(C::Values { regex: true }),
                SCAN,
                "regex on the current column; other rows go",
            ),
            Prompt::Ex => spec(":", Some(C::Ex), Some(P::ExUsage), "command name; Tab lists them"),
            Prompt::Select { unselect, all } => spec(
                match (unselect, all) {
                    (false, false) => "select: ",
                    (true, false) => "unselect: ",
                    (false, true) => "select (any column): ",
                    (true, true) => "unselect (any column): ",
                },
                (!all).then_some(C::Values { regex: true }),
                SCAN,
                match all {
                    false => "regex on the current column",
                    true => "regex on any visible column",
                },
            ),
            Prompt::Rename => spec(
                "rename: ",
                Some(C::CurrentName),
                Some(P::NameTaken),
                "new name for the current column",
            ),
            Prompt::Diff => spec(
                "diff with: ",
                Some(C::Path),
                Some(P::PathExists),
                "file to compare with, by key columns",
            ),
            Prompt::Edit => {
                spec("edit: ", Some(C::Values { regex: false }), None, "new value; empty sets null")
            }
            Prompt::SetCol => spec(
                "set selected rows to: ",
                Some(C::Values { regex: false }),
                Some(P::SetCount),
                "value for the selected rows",
            ),
            Prompt::SetExpr => spec(
                "set selected rows to expr= ",
                Some(C::Expr),
                Some(P::Expr),
                "SQL expression for the selected rows",
            ),
            Prompt::CustomDate => spec(
                "date format: ",
                None,
                None,
                "strptime format, as %d/%m/%Y; a time in it makes a datetime",
            ),
            Prompt::SetCellExpr => spec(
                "set expr= ",
                Some(C::Expr),
                Some(P::Expr),
                "SQL expression over this row, for this cell",
            ),
            Prompt::AddRows => spec("add rows: ", None, None, "number of blank rows to add"),
            Prompt::ExpandDepth { .. } => spec(
                "expand depth (0 = all the way): ",
                None,
                Some(P::ExpandCount),
                "levels to expand; 0: all the way",
            ),
            Prompt::ContractDepth { .. } => spec(
                "contract depth (0 = all the way): ",
                None,
                None,
                "levels to fold back; 0: all the way",
            ),
            Prompt::Aggregate { selected, .. } => spec(
                "choose aggregators: ",
                Some(C::Aggregators),
                // `g+` acts on the columns sheet's selected rows: nothing to show
                (!selected).then_some(P::Aggregate),
                "aggregator names, blank between; Tab lists them",
            ),
            Prompt::MacroKey => spec(
                "macro key (e.g. <F5> or g x; empty discards): ",
                None,
                Some(P::MacroKey),
                "key for the macro",
            ),
            Prompt::Subst { .. } => {
                spec("search/replace: ", None, Some(P::Subst), "regex/replacement")
            }
            Prompt::Note => spec("note (empty deletes): ", None, None, "note text for the cell"),
            Prompt::AddCol => {
                spec("column name: ", None, Some(P::NameTaken), "name of the empty column")
            }
            Prompt::GoCol => spec(
                "move to column number: ",
                None,
                Some(P::GoColNumber),
                "column number from 0; negative counts from the end",
            ),
            Prompt::Number(ask) => {
                use crate::action::NumberAsk as N;
                let (label, hint) = match ask {
                    N::AddColsBulk => ("add # columns: ", "how many empty columns"),
                    N::AddColIncrStep | N::SetColIncrStep => {
                        ("interval step: ", "a whole number; values go base·step, (base+1)·step, …")
                    }
                    N::AddColWindow => {
                        ("# rows before/after window: ", "two whole numbers, as 1 1 or 2 0")
                    }
                };
                spec(label, None, None, hint)
            }
            Prompt::GoRow => spec(
                "move to row number: ",
                None,
                None,
                "row number from 0; negative counts from the end",
            ),
            Prompt::GoColRegex => spec(
                "move to column name matching regex: ",
                Some(C::ColumnRegex),
                Some(P::GoCol),
                "regex on column names",
            ),
            Prompt::MeltRegex => spec(
                "regex to split colname: ",
                Some(C::ColumnRegex),
                None,
                "last group: value column; groups before it: Variable",
            ),
            Prompt::Slide { left } => spec(
                if left { "slide col left n=" } else { "slide col right n=" },
                None,
                Some(P::Slide),
                "places to slide",
            ),
            Prompt::Width { .. } => spec("set width= ", None, None, "width in characters"),
            Prompt::Height => spec("set height= ", None, None, "height in lines"),
            Prompt::Capture => spec(
                "capture regex: ",
                None,
                Some(P::Capture),
                "regex with groups; a new column per group",
            ),
        }
    }

    /// The history the prompt walks with `↑` `↓`.
    fn history(self) -> Option<HistoryKind> {
        use HistoryKind as H;
        match self {
            Prompt::Ex => Some(H::Ex),
            Prompt::Search { .. }
            | Prompt::SearchKeys
            | Prompt::Select { .. }
            | Prompt::Filter
            | Prompt::Capture
            | Prompt::Subst { .. }
            | Prompt::GoColRegex
            | Prompt::MeltRegex => Some(H::Regex),
            Prompt::SearchExpr { .. }
            | Prompt::Derive
            | Prompt::SelectExpr { .. }
            | Prompt::SetExpr
            | Prompt::SetCellExpr => Some(H::Expr),
            Prompt::Diff => Some(H::Path),
            Prompt::Edit | Prompt::SetCol => Some(H::Value),
            Prompt::Rename
            | Prompt::AddRows
            | Prompt::ExpandDepth { .. }
            | Prompt::ContractDepth { .. }
            | Prompt::Aggregate { .. }
            | Prompt::MacroKey
            | Prompt::Note
            | Prompt::AddCol
            | Prompt::GoCol
            | Prompt::GoRow
            | Prompt::Number(_)
            | Prompt::CustomDate
            | Prompt::Slide { .. }
            | Prompt::Width { .. }
            | Prompt::Height => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        self.spec().label
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::SubstMode;

    /// One of each prompt kind (every variant, both values of each flag).
    fn every_prompt() -> Vec<Prompt> {
        let b = [false, true];
        let mut out = vec![
            Prompt::SearchKeys,
            Prompt::Derive,
            Prompt::Filter,
            Prompt::Ex,
            Prompt::Rename,
            Prompt::Diff,
            Prompt::Edit,
            Prompt::SetCol,
            Prompt::SetExpr,
            Prompt::SetCellExpr,
            Prompt::CustomDate,
            Prompt::AddRows,
            Prompt::MacroKey,
            Prompt::Note,
            Prompt::AddCol,
            Prompt::GoCol,
            Prompt::GoRow,
            Prompt::Number(crate::action::NumberAsk::AddColsBulk),
            Prompt::Number(crate::action::NumberAsk::AddColIncrStep),
            Prompt::Number(crate::action::NumberAsk::SetColIncrStep),
            Prompt::Number(crate::action::NumberAsk::AddColWindow),
            Prompt::GoColRegex,
            Prompt::MeltRegex,
            Prompt::Capture,
            Prompt::Height,
        ];
        for x in b {
            out.push(Prompt::SearchExpr { backward: x });
            out.push(Prompt::SelectExpr { unselect: x });
            out.push(Prompt::Slide { left: x });
            out.push(Prompt::Width { all: x });
            out.push(Prompt::ExpandDepth { all: x });
            out.push(Prompt::ContractDepth { all: x });
            for y in b {
                out.push(Prompt::Search { all_columns: x, backward: y });
                out.push(Prompt::Select { unselect: x, all: y });
                out.push(Prompt::Aggregate { memo: x, selected: y });
            }
        }
        for mode in [SubstMode::NewColumn, SubstMode::Selected, SubstMode::SelectedAll] {
            out.push(Prompt::Subst { mode });
        }
        out
    }

    #[test]
    fn every_prompt_has_a_label_and_help() {
        for p in every_prompt() {
            let s = p.spec();
            assert!(!s.label.is_empty() && !s.help.is_empty(), "{p:?}");
        }
    }
}
