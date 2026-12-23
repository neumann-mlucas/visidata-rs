//! The text formats Polars has no writer for (S-100). Cells are the text a
//! csv save writes; a sheet goes out in slices, so its text never sits in
//! memory as a whole. Each writer returns how many cells it had to change.

use std::io::Write;

use unicode_width::UnicodeWidthStr;

use super::*;

/// Rows turned into text at once.
pub(super) const SLICE: usize = 1 << 16;

/// The characters between fields and after rows.
#[derive(Clone, Copy)]
pub(super) struct Separators {
    field: char,
    row: char,
}

pub(super) const TSV: Separators = Separators { field: '\t', row: '\n' };
pub(super) const PSV: Separators = Separators { field: '|', row: '\n' };
pub(super) const USV: Separators = Separators { field: '␟', row: '␞' };

impl Separators {
    /// `text` as a cell of such a file.
    fn cell<'a>(self, text: &'a str, opts: &SaveOpts, replaced: &mut usize) -> Cow<'a, str> {
        let breaks = |c| c == self.field || c == self.row || (self.row == '\n' && c == '\r');
        if !text.contains(breaks) {
            return Cow::Borrowed(text);
        }
        *replaced += 1;
        let text = text.replace(self.field, &opts.safe_tab);
        Cow::Owned(match self.row {
            '\n' => one_line(&text, &opts.safe_newline).into_owned(),
            row => text.replace(row, &opts.safe_newline),
        })
    }
}

/// `text` with `to` for each line break; `\r\n` is one.
fn one_line<'a>(text: &'a str, to: &str) -> Cow<'a, str> {
    match text.contains(['\n', '\r']) {
        true => Cow::Owned(text.replace("\r\n", "\n").replace(['\n', '\r'], to)),
        false => Cow::Borrowed(text),
    }
}

/// A slice of a sheet as text: `None` is a null.
pub(super) struct Texts(Vec<StringChunked>);

impl Texts {
    pub(super) fn of(df: &DataFrame) -> PolarsResult<Texts> {
        let df = short_floats(&nested_as_json(df)?)?;
        let cols = df.columns().iter().map(|c| Ok(column_text(c)?.str()?.rechunk().into_owned()));
        cols.collect::<PolarsResult<_>>().map(Texts)
    }

    /// The cell's text; a null is empty.
    pub(super) fn get(&self, row: usize, col: usize) -> &str {
        self.0[col].get(row).unwrap_or("")
    }
}

/// `c` as the csv writer prints it, which has its own forms of a time.
pub(super) fn column_text(c: &Column) -> PolarsResult<Column> {
    let format = match c.dtype() {
        DataType::String => return Ok(c.clone()),
        DataType::Datetime(unit, zone) => {
            let fraction = match unit {
                TimeUnit::Milliseconds => "%.3f",
                TimeUnit::Microseconds => "%.6f",
                TimeUnit::Nanoseconds => "%.9f",
            };
            let zone = if zone.is_some() { "%z" } else { "" };
            format!("%FT%H:%M:%S{fraction}{zone}")
        }
        DataType::Time => "%T%.9f".into(),
        dt if dt.is_primitive_numeric()
            || dt.is_decimal()
            || dt.is_categorical()
            || dt.is_enum()
            || matches!(dt, DataType::Boolean | DataType::Date | DataType::Null) =>
        {
            return c.cast(&DataType::String);
        }
        dt => polars_bail!(ComputeError: "column {}: {dt} can't be saved as text", c.name()),
    };
    Ok(c.as_materialized_series().strftime(&format)?.into())
}

/// `f` on each slice of `df` as text, with the slice's height.
fn each_slice(
    df: &DataFrame,
    mut f: impl FnMut(&Texts, usize) -> PolarsResult<()>,
) -> PolarsResult<()> {
    for at in (0..df.height()).step_by(SLICE) {
        let part = df.slice(at as i64, SLICE);
        f(&Texts::of(&part)?, part.height())?;
    }
    Ok(())
}

pub(super) fn names(df: &DataFrame) -> Vec<&str> {
    df.columns().iter().map(|c| c.name().as_str()).collect()
}

/// The first column with `c` in its name or in a cell.
pub(super) fn column_with(df: &DataFrame, c: char) -> PolarsResult<Option<&str>> {
    let mut first = names(df).iter().position(|n| n.contains(c));
    each_slice(df, |t, height| {
        let end = first.unwrap_or(t.0.len());
        first = (0..end).find(|&col| (0..height).any(|row| t.get(row, col).contains(c))).or(first);
        Ok(())
    })?;
    Ok(first.map(|i| names(df)[i]))
}

/// Columns whose values VisiData aligns right: numbers and dates.
fn right_aligned(df: &DataFrame) -> Vec<bool> {
    let right = |dt: &DataType| {
        dt.is_primitive_numeric()
            || dt.is_decimal()
            || matches!(dt, DataType::Date | DataType::Datetime(..))
    };
    df.columns().iter().map(|c| right(c.dtype())).collect()
}

/// A header, then a row per line, with `s` between fields.
pub(super) fn separated(
    df: &DataFrame,
    s: Separators,
    opts: &SaveOpts,
    w: &mut dyn Write,
) -> PolarsResult<usize> {
    let mut replaced = 0;
    let mut line = |cells: &mut dyn Iterator<Item = &str>| -> std::io::Result<()> {
        for (i, cell) in cells.enumerate() {
            if i > 0 {
                write!(w, "{}", s.field)?;
            }
            w.write_all(s.cell(cell, opts, &mut replaced).as_bytes())?;
        }
        write!(w, "{}", s.row)
    };
    line(&mut names(df).into_iter())?;
    each_slice(df, |t, height| {
        for row in 0..height {
            line(&mut (0..t.0.len()).map(|col| t.get(row, col)))?;
        }
        Ok(())
    })?;
    Ok(replaced)
}

/// `.txt` of one column: a value per line, no header.
pub(super) fn values(df: &DataFrame, opts: &SaveOpts, w: &mut dyn Write) -> PolarsResult<usize> {
    let mut replaced = 0;
    each_slice(df, |t, height| {
        for row in 0..height {
            writeln!(w, "{}", counted_line(t.get(row, 0), opts, &mut replaced))?;
        }
        Ok(())
    })?;
    Ok(replaced)
}

/// [`one_line`] with `tsv_safe_newline`, counted when it changes the text.
fn counted_line<'a>(text: &'a str, opts: &SaveOpts, replaced: &mut usize) -> Cow<'a, str> {
    let line = one_line(text, &opts.safe_newline);
    *replaced += usize::from(matches!(line, Cow::Owned(_)));
    line
}

/// `name: value` lines, and a blank line after each row.
pub(super) fn lsv(df: &DataFrame, opts: &SaveOpts, w: &mut dyn Write) -> PolarsResult<usize> {
    let mut replaced = 0;
    let names: Vec<Cow<str>> =
        names(df).into_iter().map(|n| counted_line(n, opts, &mut replaced)).collect();
    each_slice(df, |t, height| {
        for row in 0..height {
            for (col, name) in names.iter().enumerate() {
                writeln!(w, "{name}: {}", counted_line(t.get(row, col), opts, &mut replaced))?;
            }
            writeln!(w)?;
        }
        Ok(())
    })?;
    Ok(replaced)
}

/// JSON Lines of arrays: the names, then each row's values as `.jsonl` has them.
pub(super) fn jsonla(df: &DataFrame, opts: &SaveOpts, w: &mut dyn Write) -> PolarsResult<usize> {
    let mut line = |values: Vec<&str>| {
        let text = format!("[{}]", values.join(", "));
        writeln!(w, "{}", if opts.json_ensure_ascii { ascii_json(&text) } else { text })
    };
    let head: Vec<String> =
        names(df).iter().map(|n| serde_json::Value::from(*n).to_string()).collect();
    line(head.iter().map(String::as_str).collect())?;
    for at in (0..df.height()).step_by(SLICE) {
        let part = df.slice(at as i64, SLICE);
        // each column as JSON Lines of `{"v":…}`: Polars's own number text
        let columns = part
            .columns()
            .iter()
            .map(|c| {
                let mut one = c.clone().with_name("v".into()).into_frame();
                let mut text = Vec::new();
                JsonWriter::new(&mut text)
                    .with_json_format(JsonFormat::JsonLines)
                    .finish(&mut one)?;
                String::from_utf8(text).map_err(|e| polars_err!(ComputeError: "{e}"))
            })
            .collect::<PolarsResult<Vec<String>>>()?;
        let mut columns: Vec<_> = columns.iter().map(|c| c.lines()).collect();
        for _ in 0..part.height() {
            let value = |l: &str| l.strip_prefix("{\"v\":")?.strip_suffix('}').map(str::len);
            let mut row = Vec::with_capacity(columns.len());
            for c in &mut columns {
                let l = c.next().unwrap_or_default();
                let Some(len) = value(l) else {
                    polars_bail!(ComputeError: "jsonla: unexpected JSON {l:?}");
                };
                row.push(&l[5..5 + len]);
            }
            line(row)?;
        }
    }
    Ok(0)
}

/// A pipe table. A column `x` with a column `x_href` is one column of links.
pub(super) fn markdown(df: &DataFrame, w: &mut dyn Write) -> PolarsResult<usize> {
    let names = names(df);
    let position = |n: &str| names.iter().position(|m| *m == n);
    // `x_href` belongs to `x`, unless `x` is itself the link of another
    fn is_href(name: &str, names: &[&str]) -> bool {
        name.strip_suffix("_href").is_some_and(|b| names.contains(&b) && !is_href(b, names))
    }
    let shown: Vec<(usize, Option<usize>)> = (names.iter().enumerate())
        .filter(|(_, n)| !is_href(n, &names))
        .map(|(i, n)| (i, position(&format!("{n}_href"))))
        .collect();
    let cell = |t: &Texts, row: usize, (col, href): (usize, Option<usize>)| {
        let text = markdown_text(t.get(row, col));
        match href.map(|h| t.get(row, h)).filter(|h| !h.is_empty()) {
            Some(h) => format!("[{text}]({})", markdown_href(h)),
            None => text,
        }
    };
    let heads: Vec<String> = shown.iter().map(|(i, _)| markdown_text(names[*i])).collect();
    // a rule has three dashes at least
    let mut widths: Vec<usize> = heads.iter().map(|h| h.width().max(3)).collect();
    each_slice(df, |t, height| {
        for row in 0..height {
            for (width, col) in widths.iter_mut().zip(&shown) {
                *width = (*width).max(cell(t, row, *col).width());
            }
        }
        Ok(())
    })?;
    let mut line = |cells: &mut dyn Iterator<Item = String>| -> std::io::Result<()> {
        for (cell, width) in cells.zip(&widths) {
            write!(w, "|{}", pad(&cell, *width, false))?;
        }
        writeln!(w, "|")
    };
    line(&mut heads.into_iter())?;
    let right = right_aligned(df);
    line(&mut shown.iter().zip(&widths).map(|((i, _), width)| match right[*i] {
        true => format!("{}:", "-".repeat(width - 1)),
        false => "-".repeat(*width),
    }))?;
    each_slice(df, |t, height| {
        for row in 0..height {
            line(&mut shown.iter().map(|c| cell(t, row, *c)))?;
        }
        Ok(())
    })?;
    writeln!(w)?;
    Ok(0)
}

/// `text` in a table cell: VisiData's escapes, and `|` and line breaks, which
/// would end the cell.
fn markdown_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in one_line(text, "\n").chars() {
        match c {
            '\n' => out.push_str("<br>"),
            c if "\\`*_{}[]()>#+-.!|".contains(c) => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

/// `href` as a link's target: the characters that would end it, encoded.
fn markdown_href(href: &str) -> String {
    let mut out = String::with_capacity(href.len());
    for c in href.chars() {
        match c {
            '|' | '(' | ')' | '<' | '>' | '\\' | '\0'..=' ' => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// `text` filled with spaces to `width` terminal cells.
fn pad(text: &str, width: usize, right: bool) -> String {
    let fill = " ".repeat(width.saturating_sub(text.width()));
    if right { fill + text } else { text.to_string() + &fill }
}

/// An HTML table with the sheet's name as its title and `id`; ASCII only.
pub(super) fn html(df: &DataFrame, name: &str, w: &mut dyn Write) -> PolarsResult<usize> {
    let id = html_text(name);
    writeln!(w, "<h2>{id}</h2><table id=\"{id}\">")?;
    let mut line = |tag: &str, cells: &mut dyn Iterator<Item = &str>| -> std::io::Result<()> {
        write!(w, "<tr>")?;
        for cell in cells {
            write!(w, "<{tag}>{}</{tag}>", html_text(cell))?;
        }
        writeln!(w, "</tr>")
    };
    line("th", &mut names(df).into_iter())?;
    each_slice(df, |t, height| {
        for row in 0..height {
            line("td", &mut (0..t.0.len()).map(|col| t.get(row, col)))?;
        }
        Ok(())
    })?;
    write!(w, "</table>")?;
    Ok(0)
}

/// Python's `html.escape`, and every character past ASCII as `&#N;`.
fn html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c if c.is_ascii() => out.push(c),
            c => out.push_str(&format!("&#{};", c as u32)),
        }
    }
    out
}

/// Columns as wide as their longest value, with a space after each.
pub(super) fn fixed(df: &DataFrame, opts: &SaveOpts, w: &mut dyn Write) -> PolarsResult<usize> {
    let mut replaced = 0;
    let heads: Vec<Cow<str>> =
        names(df).into_iter().map(|n| counted_line(n, opts, &mut replaced)).collect();
    let mut widths: Vec<usize> = heads.iter().map(|h| h.width()).collect();
    each_slice(df, |t, height| {
        for row in 0..height {
            for (col, width) in widths.iter_mut().enumerate() {
                *width = (*width).max(one_line(t.get(row, col), &opts.safe_newline).width());
            }
        }
        Ok(())
    })?;
    for (head, width) in heads.iter().zip(&widths) {
        write!(w, "{} ", pad(head, *width, false))?;
    }
    writeln!(w)?;
    let right = right_aligned(df);
    each_slice(df, |t, height| {
        for row in 0..height {
            for (col, width) in widths.iter().enumerate() {
                let text = counted_line(t.get(row, col), opts, &mut replaced);
                write!(w, "{} ", pad(&text, *width, right[col]))?;
            }
            writeln!(w)?;
        }
        Ok(())
    })?;
    Ok(replaced)
}
