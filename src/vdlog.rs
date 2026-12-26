//! VisiData's command logs (S-103 §5): `.vd` `.vdj` `.vdx`. vdrs reads them
//! and never writes one. Only this module knows their syntax.

use polars::prelude::{Column, DataFrame};
use std::path::Path;

/// One command of a log. An empty field is one the file leaves out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    /// Its line in the file, from 1.
    pub line: usize,
    pub sheet: String,
    /// A column's name. A `.vdj` number is its index among the visible
    /// columns; VisiData writes one only for a column without a name.
    pub col: String,
    /// A row number from 0, or [`ROW_KEY`] and the row's key values.
    pub row: String,
    pub longname: String,
    pub input: String,
    pub keystrokes: String,
    pub comment: String,
}

/// VisiData's option `rowkey_prefix`: the start of a `row` that holds key values.
pub const ROW_KEY: char = 'キ';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Tab-separated, with a header.
    Vd,
    /// JSON Lines.
    Vdj,
    /// `longname input` lines. It may also hold the lines of the other two.
    Vdx,
}

impl Format {
    pub fn of(path: &Path) -> Option<Format> {
        Self::from_ext(path.extension()?.to_str()?)
    }

    /// The format the suffix `ext` names, in lowercase as VisiData writes it.
    pub fn from_ext(ext: &str) -> Option<Format> {
        match ext {
            "vd" => Some(Format::Vd),
            "vdj" => Some(Format::Vdj),
            "vdx" => Some(Format::Vdx),
            _ => None,
        }
    }
}

/// The commands of a log, and the name of it that an error starts with.
#[derive(Debug)]
pub struct Log {
    pub name: String,
    pub steps: Vec<Step>,
}

/// The log at `path`, for `vdrs -p`. `-` is stdin, which may mix the lines of
/// the three formats. Each value replaces its `{name}`, or its `${name}` in a
/// `.vdj` file and in stdin.
pub fn read(path: &str, values: &[(String, String)]) -> Result<Log, String> {
    use std::io::{IsTerminal, Read};
    let (name, text, format) = if path == "-" {
        let mut stdin = std::io::stdin();
        if stdin.is_terminal() {
            return Err("-p - reads the log from a pipe".into());
        }
        let mut text = String::new();
        stdin.read_to_string(&mut text).map_err(|e| format!("stdin: {e}"))?;
        ("stdin".into(), text, Format::Vdx)
    } else {
        let file = Path::new(path);
        let format = match (Format::of(file), file.extension()) {
            (Some(f), _) => f,
            // as VisiData: a pipe like `/dev/fd/63` too
            (None, None) => Format::Vdx,
            (None, Some(_)) => {
                return Err(format!(
                    "{path}: -p takes a .vd, .vdj or .vdx file; -S takes a .vdrs script"
                ));
            }
        };
        let text = std::fs::read_to_string(file).map_err(|e| format!("{path}: {e}"))?;
        (file.file_name().unwrap_or_default().to_string_lossy().into_owned(), text, format)
    };
    let text = fill(&text, values, path == "-" || format == Format::Vdj);
    let steps = parse(&text, format).map_err(|e| format!("{name}:{e}"))?;
    Ok(Log { name, steps })
}

/// `text` with each `{name}` (`dollar`: `${name}`) that has a value replaced;
/// another one stays. A value goes into a JSON line as JSON text.
fn fill(text: &str, values: &[(String, String)], dollar: bool) -> String {
    if values.is_empty() {
        return text.into();
    }
    let open = if dollar { "${" } else { "{" };
    let line = |l: &str| {
        let (mut out, mut rest) = (String::new(), l);
        while let Some(i) = rest.find(open) {
            let inside = &rest[i + open.len()..];
            let value = inside.find('}').and_then(|end| {
                let value = values.iter().rev().find(|(n, _)| *n == inside[..end]);
                value.map(|(_, v)| (v, end))
            });
            let Some((v, end)) = value else {
                out.push_str(&rest[..i + open.len()]);
                rest = inside;
                continue;
            };
            out.push_str(&rest[..i]);
            match l.starts_with('{') {
                true => {
                    let quoted = serde_json::Value::from(v.as_str()).to_string();
                    out.push_str(&quoted[1..quoted.len() - 1]);
                }
                false => out.push_str(v),
            }
            rest = &inside[end + 1..];
        }
        out + rest
    };
    text.split_inclusive('\n').map(line).collect()
}

/// The columns of a log as a sheet, and of a tab-separated line in a `.vdx`
/// file, which has no header.
pub const COLUMNS: [&str; 7] =
    ["sheet", "col", "row", "longname", "input", "keystrokes", "comment"];

/// The commands of a log. An error starts with the line: `7: …`.
pub fn parse(text: &str, format: Format) -> Result<Vec<Step>, String> {
    let lines = (1..).zip(text.lines()).filter(|(_, l)| !l.is_empty() && !l.starts_with('#'));
    match format {
        Format::Vd => {
            let mut lines = lines;
            let Some((_, header)) = lines.next() else { return Ok(Vec::new()) };
            let header: Vec<&str> = header.split('\t').collect();
            Ok(lines.map(|(n, l)| from_tabs(&header, n, l)).collect())
        }
        Format::Vdj => {
            lines.filter(|(_, l)| !l.starts_with("//")).map(|(n, l)| from_json(n, l)).collect()
        }
        Format::Vdx => parse_vdx(lines),
    }
}

/// The log at `path` as a sheet: a row per command, text columns.
pub fn frame(path: &Path) -> Result<DataFrame, String> {
    let format = Format::of(path).ok_or("a log is a .vd, .vdj or .vdx file")?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let steps = parse(&text, format).map_err(|e| format!("{}:{e}", path.display()))?;
    let column = |(i, name): (usize, &&str)| {
        let cells = steps.iter().map(|s| {
            let cells =
                [&s.sheet, &s.col, &s.row, &s.longname, &s.input, &s.keystrokes, &s.comment];
            Some(cells[i].as_str()).filter(|c| !c.is_empty())
        });
        Column::new((*name).into(), cells.collect::<Vec<_>>())
    };
    let columns = COLUMNS.iter().enumerate().map(column).collect();
    DataFrame::new_infer_height(columns).map_err(|e| e.to_string())
}

fn parse_vdx<'a>(lines: impl Iterator<Item = (usize, &'a str)>) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    // `sheet` `col` `row` lines place the next command only
    let mut place = Step::default();
    for (line, l) in lines {
        let (name, rest) = l.split_once(' ').unwrap_or((l, ""));
        let step = if l.starts_with('{') {
            from_json(line, l)?
        } else if l.contains('\t') {
            if l.split('\t').zip(COLUMNS).all(|(a, b)| a == b) {
                continue;
            }
            from_tabs(&COLUMNS, line, l)
        } else {
            match name {
                "sheet" => place.sheet = rest.into(),
                "col" => place.col = rest.into(),
                "row" => place.row = rest.into(),
                "replay-reset" => place = Step::default(),
                "option" => {
                    let mut part = rest.splitn(3, ' ').map(String::from);
                    let mut part = || part.next().unwrap_or_default();
                    steps.push(Step {
                        line,
                        sheet: part(),
                        row: part(),
                        input: part(),
                        longname: "set-option".into(),
                        ..Step::default()
                    });
                }
                _ => steps.push(Step {
                    line,
                    longname: name.into(),
                    input: rest.into(),
                    ..std::mem::take(&mut place)
                }),
            }
            continue;
        };
        place = Step::default();
        steps.push(step);
    }
    Ok(steps)
}

fn from_tabs(header: &[&str], line: usize, l: &str) -> Step {
    let fields: Vec<&str> = l.split('\t').collect();
    let get = |name: &str| {
        let i = header.iter().position(|c| *c == name);
        i.and_then(|i| fields.get(i)).map_or(String::new(), |s| s.to_string())
    };
    step(line, get)
}

fn from_json(line: usize, l: &str) -> Result<Step, String> {
    use serde_json::Value;
    let v: serde_json::Map<String, Value> =
        serde_json::from_str(l).map_err(|e| format!("{line}: {e}"))?;
    Ok(step(line, |name| match v.get(name) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }))
}

/// A step from the text of each of its [`COLUMNS`].
pub fn step(line: usize, get: impl Fn(&str) -> String) -> Step {
    Step {
        line,
        sheet: get("sheet"),
        col: get("col"),
        row: get("row"),
        longname: get("longname"),
        input: get("input"),
        keystrokes: get("keystrokes"),
        comment: get("comment"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn short(steps: &[Step]) -> Vec<String> {
        let f = |s: &Step| {
            format!("{}|{}|{}|{}|{}|{}", s.line, s.sheet, s.col, s.row, s.longname, s.input)
        };
        steps.iter().map(f).collect()
    }

    #[test]
    fn the_three_formats() {
        let vd = "sheet\tcol\trow\tlongname\tinput\tkeystrokes\n\
                  \t\t\topen-file\ta.tsv\to\n\n\
                  a\tqty\t3\tedit-cell\t7\te\n\
                  a\tqty\n";
        assert_eq!(
            short(&parse(vd, Format::Vd).unwrap()),
            ["2||||open-file|a.tsv", "4|a|qty|3|edit-cell|7", "5|a|qty|||"]
        );
        let vdj = "#!vd -p\n// note\n\
                   {\"longname\": \"open-file\", \"input\": \"a.tsv\", \"sheet\": null}\n\
                   {\"sheet\": \"a\", \"col\": 1, \"row\": 3, \"longname\": \"select-row\"}\n";
        assert_eq!(
            short(&parse(vdj, Format::Vdj).unwrap()),
            ["3||||open-file|a.tsv", "4|a|1|3|select-row|"]
        );
        let vdx = "#!vd -p\nopen-file my file.tsv\nsheet a\ncol unit cost\nrow 3\nedit-cell 7\n\
                   sort-asc\noption global header 0\noption global null_value a b\n\
                   col x\n{\"longname\": \"undo\"}\nsheet\tcol\trow\tlongname\n\
                   a\tqty\t\tkey-col\nrow 5\nreplay-reset\nredo\n";
        assert_eq!(
            short(&parse(vdx, Format::Vdx).unwrap()),
            [
                "2||||open-file|my file.tsv",
                "6|a|unit cost|3|edit-cell|7",
                "7||||sort-asc|",
                "8|global||header|set-option|0",
                "9|global||null_value|set-option|a b",
                "11||||undo|",
                "13|a|qty||key-col|",
                "16||||redo|",
            ]
        );
    }

    #[test]
    fn values_fill_their_names() {
        let values = [("in".to_string(), "a \"b\".csv".to_string()), ("n".into(), "{in}".into())];
        let f = |t: &str, dollar| fill(t, &values, dollar);
        assert_eq!(
            f("open {in} {n} {x} {\nrow {n}\n", false),
            "open a \"b\".csv {in} {x} {\nrow {in}\n"
        );
        assert_eq!(
            f("{\"input\": \"${in}\", \"row\": ${n}}", true),
            r#"{"input": "a \"b\".csv", "row": {in}}"#
        );
        assert_eq!(f("open ${in} {in} $in ${é", true), "open a \"b\".csv {in} $in ${é");
        assert_eq!(fill("open {in}", &[], false), "open {in}");
    }

    #[test]
    fn a_bad_line_is_named() {
        let e = parse("{}\n{\"longname\": \n", Format::Vdj).unwrap_err();
        assert!(e.starts_with("2: "), "{e}");
        assert!(parse("[1]\n", Format::Vdj).is_err());
    }

    proptest! {
        #[test]
        fn no_text_panics(text in "([\\PC\t]{0,12}[\n\t {}\":a-z]{0,6}){0,8}") {
            for f in [Format::Vd, Format::Vdj, Format::Vdx] {
                let _ = parse(&fill(&text, &[("a".into(), "b".into())], f != Format::Vd), f);
            }
        }
    }
}
