//! The help text of the command panel (S-113): what a command does, its
//! arguments and examples on the columns of the sheet.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::Takes;
use crate::exline::{Arg, Signature};
use crate::keymap::{label, plain};
use crate::theme::Theme;
use crate::widget::wrap_cell;
use polars::prelude::DataType;

/// Column names a help line lists: the parameter to type next, and another.
const LISTED: usize = 30;
const LISTED_SHORT: usize = 3;

/// The columns of the sheet the command will run on.
pub(super) struct Table {
    pub columns: Vec<(String, DataType)>,
    /// The cursor column: the first number column examples take.
    pub cursor: String,
}

impl Table {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|(n, _)| n.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.names().any(|n| n == name)
    }

    /// The columns that fit `takes`, the likeliest first.
    fn fitting(&self, takes: Takes) -> Vec<&str> {
        let of = |f: &dyn Fn(&str, &DataType) -> bool| -> Vec<&str> {
            self.columns.iter().filter(|(n, d)| f(n, d)).map(|(n, _)| n.as_str()).collect()
        };
        let number = |d: &DataType| d.is_primitive_numeric();
        let starts = |n: &str, with: &[&str]| {
            let n = n.to_lowercase();
            with.iter().any(|w| n.starts_with(w))
        };
        match takes {
            Takes::Column => of(&|_, _| true),
            Takes::Label => {
                let mut labels: Vec<_> = self.columns.iter().collect();
                labels.sort_by_key(|(_, d)| match d {
                    DataType::String | DataType::Boolean => 0,
                    d if d.is_temporal() => 1,
                    d if d.is_float() => 3,
                    _ => 2,
                });
                labels.into_iter().map(|(n, _)| n.as_str()).collect()
            }
            Takes::Number => {
                let mut numbers = of(&|_, d| number(d));
                numbers.sort_by_key(|n| *n != self.cursor);
                numbers
            }
            Takes::Axis => {
                let mut axis = of(&|_, d| d.is_temporal());
                axis.extend(of(&|_, d| number(d)));
                axis
            }
            Takes::Lon => of(&|n, d| number(d) && starts(n, &["lon", "lng"])),
            Takes::Lat => of(&|n, d| number(d) && starts(n, &["lat"])),
            Takes::Aggregator | Takes::Free => Vec::new(),
        }
    }

    /// The columns that fit `takes` and aren't `used` yet, as text; `whole`:
    /// many of them.
    pub fn list(&self, takes: Takes, used: &[&str], whole: bool) -> String {
        let mut names = self.fitting(takes);
        // coordinates under another name are still numbers
        if names.is_empty() && matches!(takes, Takes::Lon | Takes::Lat) {
            names = self.fitting(Takes::Number);
        }
        names.retain(|n| !used.contains(n));
        if names.is_empty() {
            return "no column left that fits; :type converts one".into();
        }
        listed(&names, if whole { LISTED } else { LISTED_SHORT })
    }

    /// `example` with a column for each `{…}`, no column twice; `None` when
    /// the sheet lacks one.
    pub fn fill(&self, example: &str) -> Option<String> {
        let mut out = String::from(":");
        let mut used: Vec<&str> = Vec::new();
        let mut rest = example;
        while let Some((before, (slot, after))) =
            rest.split_once('{').and_then(|(b, r)| Some((b, r.split_once('}')?)))
        {
            let takes = match slot {
                "label" => Takes::Label,
                "number" => Takes::Number,
                "axis" => Takes::Axis,
                "lon" => Takes::Lon,
                "lat" => Takes::Lat,
                _ => return None,
            };
            let fits = self.fitting(takes);
            // a comma would split the name in two
            let c = fits.into_iter().find(|c| !used.contains(c) && !c.contains([',', '=']))?;
            used.push(c);
            out += before;
            out += &crate::action::quote_arg(c);
            rest = after;
        }
        Some(out + rest)
    }
}

/// `names` with commas, at most `max` of them.
fn listed(names: &[&str], max: usize) -> String {
    let more = if names.len() > max { ", …" } else { "" };
    format!("{}{more}", names[..names.len().min(max)].join(", "))
}

/// The help line of one parameter.
pub(in crate::app) struct HelpParam {
    /// As typed: `x`, or `by=`.
    pub name: String,
    pub text: String,
    /// The one to type next.
    pub next: bool,
}

/// What the panel says about a command.
pub(in crate::app) struct Help {
    pub usage: String,
    /// What the command does: the guide's text (S-80).
    pub text: String,
    pub params: Vec<HelpParam>,
    /// The sheet's columns, for a command that takes one and lists no
    /// parameters.
    pub columns: Option<String>,
    pub examples: Vec<String>,
    /// The keys that matter on the result; may be empty.
    pub then: &'static str,
}

/// What [`Help::lines`] leaves out to fit, one more thing per step.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Cut {
    Nothing,
    /// The text after its first clause.
    Text,
    Examples,
    /// All but the usage and the parameter to type next.
    Params,
}

impl Help {
    /// The help every command has: its usage, text and the sheet's columns.
    pub(super) fn of(sig: &Signature, table: &Table) -> Self {
        fn column(a: &Arg) -> bool {
            match a {
                Arg::Rest(k) => column(k),
                a => matches!(a, Arg::Column | Arg::Columns | Arg::Expr),
            }
        }
        let names: Vec<&str> = table.names().collect();
        Self {
            columns: sig.args.iter().any(column).then(|| listed(&names, LISTED)),
            ..Self::text(sig.usage.into(), &plain(sig.text))
        }
    }

    /// The help of a command known by its usage and text alone: a key's, or
    /// a Lua one (S-114).
    pub(super) fn text(usage: String, text: &str) -> Self {
        Self {
            usage,
            text: sentence(text),
            params: Vec::new(),
            columns: None,
            examples: Vec::new(),
            then: "",
        }
    }

    /// The help in `width` × `height` cells, under `error` if there is one.
    /// A small panel gets less of it.
    pub(in crate::app) fn lines(
        &self,
        error: Option<&str>,
        (width, height): (u16, u16),
        theme: &Theme,
    ) -> Vec<Line<'static>> {
        let (width, height) = (usize::from(width), usize::from(height));
        let whole = self.lines_cut(error, width, theme, Cut::Nothing, usize::MAX);
        let over = whole.len().saturating_sub(height);
        if over == 0 {
            return whole;
        }
        // with no argument lines to make room for, the text takes what is left
        let text = wrap_cell(&self.text, width).len();
        if self.params.is_empty() && text > over {
            return self.lines_cut(error, width, theme, Cut::Nothing, text - over);
        }
        ([Cut::Text, Cut::Examples].into_iter())
            .map(|c| self.lines_cut(error, width, theme, c, usize::MAX))
            .find(|l| l.len() <= height)
            .unwrap_or_else(|| self.lines_cut(error, width, theme, Cut::Params, 0))
    }

    /// The help without what `cut` names, its text in at most `text_lines`.
    fn lines_cut(
        &self,
        error: Option<&str>,
        width: usize,
        theme: &Theme,
        cut: Cut,
        text_lines: usize,
    ) -> Vec<Line<'static>> {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let text = Style::default().fg(theme.overlay_fg.into());
        let mut out: Vec<Line<'static>> = Vec::new();
        let mut block = |lines: Vec<Line<'static>>| {
            if !out.is_empty() && !lines.is_empty() && cut < Cut::Params {
                out.push(Line::default());
            }
            out.extend(lines);
        };
        let wrapped = |t: &str, style: Style| -> Vec<Line<'static>> {
            wrap_cell(t, width).into_iter().map(|l| Line::styled(l, style)).collect()
        };
        if let Some(e) = error {
            block(wrapped(e, bold.fg(theme.bool_false_fg.into())));
        }
        block(wrapped(&self.usage, bold));
        match cut {
            Cut::Nothing => {
                let mut lines = wrapped(&self.text, text);
                if lines.len() > text_lines {
                    lines.truncate(text_lines);
                    if let Some(l) = lines.last_mut() {
                        let mut words = l.to_string();
                        // room for the mark
                        while words.width() + 2 > width && words.pop().is_some() {}
                        *l = Line::styled(format!("{} …", words.trim_end()), text);
                    }
                }
                block(lines);
            }
            Cut::Text | Cut::Examples => block(wrapped(&sentence(label(&self.text)), text)),
            Cut::Params => {}
        }
        let pad = self.params.iter().map(|p| p.name.width()).max().unwrap_or(0);
        let mut params = Vec::new();
        for p in self.params.iter().filter(|p| cut < Cut::Params || p.next) {
            let (mark, style) = if p.next { ("▸", bold) } else { (" ", text) };
            // the text lines up after the names
            let indent = pad + 4;
            for (i, l) in wrap_cell(&p.text, width.saturating_sub(indent).max(1)).iter().enumerate()
            {
                let lead = match i {
                    0 => format!("{mark} {:<pad$}  ", p.name),
                    _ => " ".repeat(indent),
                };
                params.push(Line::from(vec![
                    Span::styled(lead, bold),
                    Span::styled(l.clone(), style),
                ]));
            }
        }
        block(params);
        if let Some(c) = &self.columns {
            block(wrapped(&format!("Columns: {c}"), text));
        }
        if cut < Cut::Examples && !self.examples.is_empty() {
            let mut lines = vec![Line::styled("Examples", bold)];
            let narrow = width.saturating_sub(2).max(1);
            lines.extend(
                (self.examples.iter().flat_map(|e| wrap_cell(e, narrow)))
                    .map(|l| Line::styled(format!("  {l}"), text)),
            );
            block(lines);
        }
        if cut < Cut::Examples && !self.then.is_empty() {
            block(wrapped(&format!("Then: {}", self.then), text));
        }
        out
    }
}

/// `text` as a sentence: a capital first, a full stop last.
fn sentence(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let stop = if text.ends_with(['.', ')', '!', '?']) { "" } else { "." };
    format!("{first}{}{stop}", chars.as_str())
}
