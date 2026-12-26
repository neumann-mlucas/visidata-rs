//! CSV and TSV as a lazy scan: the layout options, the column types and ISO
//! dates, and what the read changed from Polars' plain one.

use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use polars::prelude::*;

use super::{OpenError, ReadOpts, SourceKind, csv_scan, scan, unique_headers};

/// What reading a CSV/TSV changed from Polars' plain read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CsvRead {
    /// Text cells and names lost their leading blanks (`csv_skipinitialspace`, S-48).
    pub stripped: bool,
    /// The file has blank lines, so rows with every cell empty are left out
    /// (VisiData skips blank lines, #3085; S-49).
    pub blank_lines: bool,
    /// Blank lines ending a file without other ones: its last rows, left out.
    pub trailing_blanks: u32,
    /// Option `regex_skip` (S-69) left out lines.
    pub regex_skipped: bool,
    /// Polars misreads the file's quotes, so it reads a copy with regular
    /// ones (`csv_scan::requote`).
    pub requoted: bool,
    /// A row has more fields than the header, so the read added columns.
    pub widened: bool,
}

/// `path` without the lines `re` matches (the header line too, as
/// VisiData), in a tempfile; `None` when no line matches. `re` sees a line
/// without its `\n` or `\r\n`, so `$` matches at its end.
// ponytail: reads the file once more; a quoted cell's inner line can match
pub(super) fn skip_lines(
    path: &Path,
    re: &regex::Regex,
) -> Result<Option<tempfile::NamedTempFile>, OpenError> {
    let tmp = tempfile::Builder::new().suffix(".csv").tempfile()?;
    let mut out = io::BufWriter::new(tmp);
    if !copy_unskipped(io::BufReader::new(std::fs::File::open(path)?), &mut out, re)? {
        return Ok(None);
    }
    Ok(Some(out.into_inner().map_err(|e| e.into_error())?))
}

/// Copy the lines `re` does not match; whether it matched any.
pub(super) fn copy_unskipped(
    mut r: impl io::BufRead,
    out: &mut impl Write,
    re: &regex::Regex,
) -> io::Result<bool> {
    let (mut line, mut dropped) = (Vec::new(), false);
    while r.read_until(b'\n', &mut line)? > 0 {
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        match re.is_match(&String::from_utf8_lossy(text)) {
            true => dropped = true,
            false => out.write_all(&line)?,
        }
        line.clear();
    }
    Ok(dropped)
}

/// CSVs at most this big have every row inspected for column types.
pub(super) const CSV_FULL_INFER_BYTES: u64 = 256 << 20;
/// Rows Polars infers column types from; [`csv_schema`] checks the rest
/// of a small file with [`inferred_type`].
pub(super) const CSV_INFER_ROWS: usize = 100_000;

pub(crate) fn is_date(d: &DataType) -> bool {
    matches!(d, DataType::Date | DataType::Datetime(..))
}

pub(super) fn dates_as_text(schema: &Schema) -> Schema {
    schema
        .iter()
        .map(|(n, d)| {
            let d = if is_date(d) { DataType::String } else { d.clone() };
            (n.clone(), d)
        })
        .collect()
}

/// Every value is an ISO date or datetime: `^\d{4}-\d{2}-\d{2}([T ].*)?$`
/// with ASCII digits. Bytes, not a regex: a regex took 83 ms on 1M values.
pub(super) fn all_iso(values: &StringChunked) -> bool {
    values.iter().flatten().all(|v| {
        let b = v.as_bytes();
        let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
        b.len() >= 10
            && [0, 1, 2, 3, 5, 6, 8, 9].into_iter().all(digit)
            && b[4] == b'-'
            && b[7] == b'-'
            && (b.len() == 10 || matches!(b[10], b'T' | b' '))
    })
}

/// The one strptime format of every value of `values` (checked by
/// `all_iso`): `2024-01-31`, `2024-01-31 09:30` or `2024-01-31T09:30:00`,
/// all the same shape. `None` for other shapes (fractions, time zones) and
/// mixed ones: Polars infers those. A fixed format parses in about half the
/// time of an inferred one; with `%.f` it is slower than inference.
pub(super) fn iso_format(values: &StringChunked) -> Option<&'static str> {
    let first = values.iter().flatten().next()?.as_bytes();
    let (len, sep) = (first.len(), first.get(10).copied());
    let format = match (len, sep) {
        (10, None) => "%Y-%m-%d",
        (16, Some(b' ')) => "%Y-%m-%d %H:%M",
        (16, Some(b'T')) => "%Y-%m-%dT%H:%M",
        (19, Some(b' ')) => "%Y-%m-%d %H:%M:%S",
        (19, Some(b'T')) => "%Y-%m-%dT%H:%M:%S",
        _ => return None,
    };
    // past the date `all_iso` checked: digits, `:` at 13 and 16
    let same = |v: &[u8]| {
        v.len() == len
            && v.get(10).copied() == sep
            && v.iter().enumerate().skip(11).all(|(i, b)| match i {
                13 | 16 => *b == b':',
                _ => b.is_ascii_digit(),
            })
    };
    values.iter().flatten().all(|v| same(v.as_bytes())).then_some(format)
}

/// Some value is an integer with a leading zero: `082053`, `-01`, not `0`.
fn zero_padded(values: &StringChunked) -> bool {
    values.iter().flatten().any(|v| {
        let digits = v.trim().trim_start_matches(['+', '-']);
        digits.len() > 1 && digits.starts_with('0')
    })
}

/// Some value has a non-ASCII character, as a digit from another script.
fn non_ascii(values: &StringChunked) -> bool {
    values.iter().flatten().any(|v| !v.is_ascii())
}

/// Text column `name` (checked by `all_iso`) as date type `dtype`, in
/// `format` (from [`iso_format`]) or a format Polars infers per chunk.
pub(super) fn parse_iso(name: &str, dtype: &DataType, format: Option<&str>) -> Expr {
    let strict =
        StrptimeOptions { format: format.map(Into::into), strict: true, exact: true, cache: true };
    match dtype {
        DataType::Datetime(unit, tz) => {
            col(name).str().to_datetime(Some(*unit), tz.clone(), strict, lit("raise"))
        }
        _ => col(name).str().to_date(strict),
    }
}

pub(super) fn file_is_small(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() <= CSV_FULL_INFER_BYTES)
}

/// The CSV/TSV layout a read takes from [`ReadOpts`].
#[derive(Clone, Copy)]
pub(super) struct CsvShape<'a> {
    pub sep: u8,
    pub quote: u8,
    pub header: usize,
    pub skip: usize,
    /// Every row decides the types, not only the first [`CSV_INFER_ROWS`].
    pub infer_all: bool,
    /// [`ReadOpts::as_text`].
    pub as_text: bool,
    /// Every quote is text: tsv has no quoted fields in VisiData (S-100),
    /// nor has a csv under option `csv_quoting` 3.
    pub text_quotes: bool,
    /// Options `csv_escapechar` and `csv_doublequote`: Polars has neither.
    pub escape: Option<u8>,
    pub double_quote: bool,
    /// Option `null_value`; empty: none.
    pub null: &'a str,
}

impl<'a> CsvShape<'a> {
    /// VisiData's `csv_` options are the csv loader's: not tsv.
    pub fn of(kind: SourceKind, o: &'a ReadOpts, infer_all: bool) -> Self {
        let (sep, quote) = match kind {
            SourceKind::Csv => (o.csv_delimiter, o.quote),
            _ => (o.delimiter, b'"'),
        };
        let csv = kind == SourceKind::Csv;
        Self {
            sep,
            quote,
            header: o.header,
            skip: o.skip,
            infer_all,
            as_text: o.as_text,
            text_quotes: !csv || o.text_quotes,
            escape: o.escape.filter(|_| csv),
            double_quote: !csv || o.double_quote,
            null: &o.null_value,
        }
    }

    /// Its quotes follow rules Polars doesn't have, so even a file whose
    /// quotes are regular needs [`csv_scan::requote`].
    pub fn own_quoting(self) -> bool {
        self.escape.is_some() || !self.double_quote
    }

    /// The character that quotes a field, if one does.
    pub fn quote_char(self) -> Option<u8> {
        (!self.text_quotes).then_some(self.quote)
    }

    /// Polars reads the scanned lines wrongly: irregular quotes, or a blank
    /// line where a row may hold only null values. Polars makes both a row of
    /// nulls, and only the blank line may go.
    pub fn misread(self, found: &csv_scan::Scan, skip_space: bool) -> bool {
        found.misquoted
            || (skip_space && found.spaced_quote)
            || (!self.null.is_empty() && found.any_blank())
    }

    pub fn null_values(self) -> Option<NullValues> {
        (!self.null.is_empty()).then(|| NullValues::AllColumnsSingle(self.null.into()))
    }
}

/// Some cell of the row isn't null.
pub(super) fn not_all_null() -> Expr {
    any_horizontal([all().as_expr().is_not_null()]).unwrap_or(lit(true))
}

/// The row number that drops a CSV's trailing blank lines; never shown.
const TAIL_ROW: &str = "__vdrs_tail";

/// [`scan_plain_csv`] of `path`, or of a copy with regular quotes (the
/// tempfile) if Polars misreads the ones in it.
pub(super) fn scan_csv(
    path: &Path,
    c: CsvShape,
    skip: bool,
) -> Result<(LazyFrame, CsvRead, Option<tempfile::NamedTempFile>), OpenError> {
    if !c.own_quoting()
        && let Some((lazy, read)) = scan_plain_csv(path, c, skip)?
    {
        return Ok((lazy, read, None));
    }
    let mut out = io::BufWriter::new(tempfile::Builder::new().suffix(".csv").tempfile()?);
    let file = io::BufReader::with_capacity(1 << 16, std::fs::File::open(path)?);
    csv_scan::requote(file, &mut out, c, skip)?;
    let tmp = out.into_inner().map_err(|e| e.into_error())?;
    let c = CsvShape { text_quotes: false, ..c };
    let (lazy, read) = scan_plain_csv(tmp.path(), c, skip)?
        .ok_or_else(|| polars_err!(ComputeError: "irregular quotes in {}", path.display()))?;
    Ok((lazy, CsvRead { requoted: true, ..read }, Some(tmp)))
}

/// Scan a CSV under `csv_schema`'s types. `None`: Polars misreads its quotes. With `skip` (`csv_skipinitialspace`)
/// leading blanks leave text cells and names, as Python's `skipinitialspace`.
/// A file with blank lines drops its all-empty rows, as VisiData skips blank
/// lines (a `,,` line in such a file goes too; VisiData keeps it).
// ponytail: a stripped column stays text (" 5" isn't inferred as a number);
// re-infer after stripping if typed columns with blanks matter.
fn scan_plain_csv(
    path: &Path,
    c: CsvShape,
    skip: bool,
) -> Result<Option<(LazyFrame, CsvRead)>, OpenError> {
    let (mut schema, padded, formats) = match csv_schema(path, c) {
        Ok(found) => found,
        // irregular quotes may be what Polars failed on
        Err(_) if c.misread(&csv_scan::scan_file(path, c, &[])?, skip) => return Ok(None),
        Err(e) => return Err(e),
    };
    // A big file's types come from its first rows: an integer column with a
    // leading zero further down stays text too (S-24 R4), as in a small file.
    let ints: Vec<bool> = match c.infer_all {
        true => Vec::new(),
        false => schema.iter().map(|(_, d)| d.is_integer()).collect(),
    };
    // A row longer than the header gets a text column per extra field, as
    // VisiData adds one: Polars would drop them (`truncate_ragged_lines`).
    let found = csv_scan::scan_file(path, c, &ints)?;
    if c.misread(&found, skip) {
        return Ok(None);
    }
    let widened = found.width > schema.len();
    let typed = Arc::make_mut(&mut schema);
    for (i, _) in found.zero_led.iter().enumerate().filter(|(_, z)| **z) {
        typed.set_dtype_at_index(i, DataType::String);
    }
    for i in typed.len()..found.width {
        let mut name = format!("column_{}", i + 1);
        while typed.contains(&name) {
            name.push('_');
        }
        typed.with_column(name.into(), DataType::String);
    }
    // Dates read as text, then `parse_iso`: the CSV reader's own date parser
    // takes a per-value slow path on `HH:MM:SS` values in polars 0.55, about
    // 3x the load time (pola-rs/polars#28561).
    // A plain shape gets its format, found once in the sampled rows
    // (`iso_format`): a later row of another shape fails the load.
    // ponytail: drop this once the polars CSV reader parses `%.f` patterns
    // on its fast path.
    let dates: Vec<Expr> = (schema.iter())
        .filter(|(_, d)| is_date(d))
        .map(|(n, d)| parse_iso(n, d, formats.get(&**n).copied()))
        .collect();
    let lazy = scan::csv(path, c, Some(dates_as_text(&schema)))?.with_columns(dates);
    let csv_scan::Scan { blank_lines, trailing_blanks, .. } = found;
    let lazy = match (blank_lines, trailing_blanks) {
        (true, _) => lazy.filter(not_all_null()),
        (false, 0) => lazy,
        // a row index, not `int_range(0, len())`: with a row index on top,
        // the streaming engine of polars 0.55 counted 0 rows for that (S-88)
        (false, k) => lazy
            .with_row_index(TAIL_ROW, None)
            .filter(col(TAIL_ROW).lt(len() - lit(k)))
            .drop(cols([TAIL_ROW])),
    };
    let stripped = skip && padded;
    let read = CsvRead { stripped, blank_lines, trailing_blanks, widened, ..CsvRead::default() };
    let lazy = match stripped {
        true => {
            let text: Vec<Expr> = schema
                .iter()
                .filter(|(_, d)| **d == DataType::String)
                .map(|(n, _)| col(n.clone()).str().strip_chars_start(lit(" ")))
                .collect();
            let old: Vec<String> = schema.iter_names().map(|n| n.to_string()).collect();
            let new = unique_headers(old.iter().map(|n| n.trim_start_matches(' ').to_string()));
            lazy.with_columns(text).rename(old, new, true)
        }
        false => lazy,
    };
    if c.header <= 1 {
        let lazy = if c.text_quotes { lazy } else { unescape_header(lazy)? };
        return Ok(Some((lazy, read)));
    }
    // the first `header` rows, as text, name the columns
    let head = CsvReadOptions::default()
        .with_has_header(false)
        .with_skip_rows(c.skip)
        .with_n_rows(Some(c.header))
        .with_infer_schema_length(Some(0))
        .with_parse_options(
            CsvParseOptions::default()
                .with_separator(c.sep)
                .with_quote_char(c.quote_char())
                .with_truncate_ragged_lines(true)
                .with_encoding(CsvEncoding::LossyUtf8),
        )
        .try_into_reader_with_file_path(Some(path.to_owned()))?
        .finish()?;
    let rows: Vec<Vec<String>> = (0..head.height())
        .map(|i| {
            head.columns()
                .iter()
                .map(|c| c.get(i).map(|v| any_string(&v)).unwrap_or_default())
                .collect()
        })
        .collect();
    let old: Vec<String> =
        lazy.clone().collect_schema()?.iter_names().map(|n| n.to_string()).collect();
    let new = header_names(&rows, old.len());
    Ok(Some((lazy.rename(old, new, true), read)))
}

/// Polars keeps the `""` escape of a quoted header field (`"q""t"` names
/// the column `q""t`); VisiData reads it as `q"t`.
fn unescape_header(mut lazy: LazyFrame) -> PolarsResult<LazyFrame> {
    let old: Vec<String> = (lazy.collect_schema()?.iter_names())
        .filter(|n| n.contains("\"\""))
        .map(|n| n.to_string())
        .collect();
    if old.is_empty() {
        return Ok(lazy);
    }
    let new: Vec<String> = old.iter().map(|n| n.replace("\"\"", "\"")).collect();
    Ok(lazy.rename(old, new, true))
}

/// A cell as text, null empty.
pub(super) fn any_string(v: &AnyValue) -> String {
    match v {
        AnyValue::Null => String::new(),
        AnyValue::String(s) => (*s).to_string(),
        AnyValue::StringOwned(s) => s.to_string(),
        v => v.to_string(),
    }
}

/// Column names from `rows` (the header rows): each column's cells joined,
/// as VisiData's; no rows → `column_1`, `column_2`, … (Polars' names; a
/// frame can't hold VisiData's empty names twice). Repeats made unique.
pub(crate) fn header_names(rows: &[Vec<String>], width: usize) -> Vec<String> {
    if rows.is_empty() {
        return (1..=width).map(|i| format!("column_{i}")).collect();
    }
    unique_headers((0..width).map(|j| {
        rows.iter()
            .map(|r| r.get(j).map_or("", String::as_str))
            .collect::<String>()
            .trim()
            .to_string()
    }))
}

/// [`csv_schema`]'s types, whether a cell starts with a blank, and the fixed
/// format of each date column that has one ([`iso_format`]).
type CsvSchema = (SchemaRef, bool, std::collections::HashMap<String, &'static str>);

/// Inferred column types. Only ISO dates stay dates: `7/3/2018` is ambiguous
/// and Polars would guess day-first, so other layouts stay text until `@`.
/// Integers written with a leading zero (`082053`: zip codes, ids) stay text,
/// so no digit is lost (S-24 R4). The bool: a name or text cell starts with
/// a blank (`csv_skipinitialspace` strips it; only the inferred rows count).
fn csv_schema(path: &Path, c: CsvShape) -> Result<CsvSchema, OpenError> {
    let infer_all = c.infer_all;
    let mut schema = (*scan::csv(path, c, None)?.collect_schema()?).clone();
    let mut padded = schema.iter_names().any(|n| n.starts_with(' '));
    if c.as_text {
        let text = schema.iter_names().map(|n| Field::new(n.clone(), DataType::String));
        return Ok((Arc::new(text.collect()), padded, Default::default()));
    }
    let checked: Vec<Expr> = schema
        .iter()
        .filter(|(_, d)| {
            **d == DataType::String || d.is_integer() || d.is_float() || **d == DataType::Boolean
        })
        .map(|(n, _)| col(n.clone()))
        .collect();
    let mut formats = std::collections::HashMap::new();
    if checked.is_empty() {
        return Ok((Arc::new(schema), padded, formats));
    }
    // As text: every row of a small file, else the rows inference saw.
    // Polars' date inference costs 10-40x plain inference per cell, so it
    // only names the type here: every row must be ISO and parse.
    let as_text: Schema = schema
        .iter()
        .map(|(n, d)| {
            let text = d.is_integer() || d.is_float() || *d == DataType::Boolean;
            (n.clone(), if text { DataType::String } else { d.clone() })
        })
        .collect();
    let values = scan::csv(path, c, Some(as_text))?
        .select(checked)
        .limit(if infer_all { u32::MAX } else { CSV_INFER_ROWS as u32 })
        .collect()?;
    // columns in parallel, a thread per core: the checks read every value,
    // 0.27 s of a 0.72 s open on 1M rows one column at a time (2026-12-20)
    let work: Vec<(&Column, DataType)> = (values.columns().iter())
        .map(|c| (c, schema.get(c.name()).cloned().unwrap_or(DataType::String)))
        .collect();
    let check = |part: &[(&Column, DataType)]| -> Vec<PolarsResult<ColumnCheck>> {
        part.iter().map(|(c, dtype)| check_column(c, dtype.clone(), infer_all)).collect()
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let checks: Vec<PolarsResult<ColumnCheck>> = match threads {
        1 => check(&work), // the web demo can't start a thread (S-104)
        _ => std::thread::scope(|scope| {
            let handles: Vec<_> = (work.chunks(work.len().div_ceil(threads)))
                .map(|part| scope.spawn(move || check(part)))
                .collect();
            (handles.into_iter())
                .flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        }),
    };
    for (c, check) in values.columns().iter().zip(checks) {
        let check = check?;
        padded |= check.padded;
        schema.set_dtype(c.name(), check.dtype);
        if let Some(f) = check.format {
            formats.insert(c.name().to_string(), f);
        }
    }
    Ok((Arc::new(schema), padded, formats))
}

/// What [`check_column`] found in one column's text.
struct ColumnCheck {
    /// The column's type: Polars' guess `dtype`, corrected.
    dtype: DataType,
    /// A text value starts with a space.
    padded: bool,
    /// The strptime format of a date column ([`iso_format`]).
    format: Option<&'static str>,
}

/// Check one column of `csv_schema`'s text values against `dtype`, the type
/// Polars inferred from the first rows. `small`: `values` holds every row.
fn check_column(c: &Column, dtype: DataType, small: bool) -> PolarsResult<ColumnCheck> {
    let text = c.str()?;
    // Polars inferred from the first rows: the rest of a small file
    // may change the type (a `1.5` after integers makes floats)
    let dtype = match small.then(|| inferred_type(text)).flatten() {
        Some(d) => d,
        None => dtype,
    };
    let mut check = ColumnCheck { dtype, padded: false, format: None };
    if check.dtype == DataType::Boolean {
        return Ok(check);
    }
    if check.dtype == DataType::String && text.iter().flatten().any(|v| v.starts_with(' ')) {
        check.padded = true;
    }
    // Polars guesses numbers with a Unicode `\d`, so `٣` reads as an
    // integer, then fails to parse: such a column stays text.
    if check.dtype.is_integer() || check.dtype.is_float() {
        if non_ascii(text) || (check.dtype.is_integer() && zero_padded(text)) {
            check.dtype = DataType::String;
        }
        return Ok(check);
    }
    if c.null_count() == c.len() || !all_iso(text) {
        return Ok(check);
    }
    let format = iso_format(text);
    if let Some(dtype) = iso_dtype(c, format)? {
        check.dtype = dtype;
        check.format = format;
    }
    Ok(check)
}

/// The type Polars' CSV inference gives a column of `values`, its cells as
/// text; `None` when all are null. The rules of `polars-io` 0.55
/// (`infer_field_schema`, `finish_infer_field_schema`): `true` / `false` in
/// any case is a boolean, then a float, then an integer (`Int128` past
/// `i64`), else text; integers and floats together are floats, any other mix
/// is text. Polars reads a quoted field as text; this sees its value only.
/// Its patterns take Unicode digits; these take ASCII ones, and `csv_schema`
/// makes a column with other digits text anyway.
// ponytail: inference reads all rows once as text; Polars' own whole-file
// inference took 1.1 s of a 1.4 s open on 62 MB (2026-12-20).
pub(crate) fn inferred_type(values: &StringChunked) -> Option<DataType> {
    let (mut boolean, mut int, mut big, mut float) = (false, false, false, false);
    for v in values.iter().flatten() {
        if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false") {
            boolean = true;
        } else if is_float_text(v) {
            float = true;
        } else if is_int_text(v) {
            match v.parse::<i64>() {
                Ok(_) => int = true,
                Err(_) => big = true,
            }
        } else {
            return Some(DataType::String);
        }
        if boolean && (int || big || float) {
            return Some(DataType::String);
        }
    }
    Some(match (boolean, int, big, float) {
        (false, false, false, false) => return None,
        (true, ..) => DataType::Boolean,
        (_, _, _, true) => DataType::Float64,
        (_, _, true, _) => DataType::Int128,
        _ => DataType::Int64,
    })
}

/// Polars' `INTEGER_RE`, `^-?(\d+)$`, with ASCII digits.
pub(super) fn is_int_text(v: &str) -> bool {
    let d = v.strip_prefix('-').unwrap_or(v);
    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
}

/// Polars' `FLOAT_RE`, with ASCII digits:
/// `^[-+]?((\d*\.\d+)([eE][-+]?\d+)?|inf|NaN|(\d+)[eE][-+]?\d+|\d+\.)$`.
pub(super) fn is_float_text(v: &str) -> bool {
    let v = v.strip_prefix(['-', '+']).unwrap_or(v);
    if v == "inf" || v == "NaN" {
        return true;
    }
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    // `[eE][-+]?\d+` to the end
    let exponent = |s: &str| {
        let Some(s) = s.strip_prefix(['e', 'E']) else { return false };
        let s = s.strip_prefix(['-', '+']).unwrap_or(s);
        !s.is_empty() && digits(s) == s.len()
    };
    let whole = digits(v);
    let rest = &v[whole..];
    match rest.strip_prefix('.') {
        Some(after) => {
            let frac = digits(after);
            match frac {
                0 => whole > 0 && after.is_empty(),
                _ => after[frac..].is_empty() || exponent(&after[frac..]),
            }
        }
        None => whole > 0 && exponent(rest),
    }
}

/// `text` as the date or time stamp without a zone that a csv would hold.
pub(crate) fn iso_value(text: &str) -> Option<AnyValue<'static>> {
    let c = Column::new("v".into(), [text]);
    let dtype = iso_dtype(&c, None).ok()??;
    if matches!(dtype, DataType::Datetime(_, Some(_))) {
        return None;
    }
    let df = c.into_frame().lazy().select([parse_iso("v", &dtype, None)]).collect().ok()?;
    df.columns()[0].get(0).ok().map(AnyValue::into_static)
}

/// The date type Polars gives these ISO strings, if all of them parse as it,
/// in `format` when [`iso_format`] found one.
fn iso_dtype(values: &Column, format: Option<&str>) -> PolarsResult<Option<DataType>> {
    let mut csv = String::from("v\n");
    for v in values.str()?.iter().flatten().take(100) {
        csv += &format!("\"{}\"\n", v.replace('"', "\"\""));
    }
    let parsed = CsvReadOptions::default()
        .map_parse_options(|o| o.with_try_parse_dates(true))
        .into_reader_with_file_handle(io::Cursor::new(csv.into_bytes()))
        .finish()?;
    let dtype = parsed.columns()[0].dtype().clone();
    // a fixed shape with dates and times in range parses: skip the parse,
    // which took 0.4 s of a 1.2 s open on 1M datetimes (2026-12-20)
    let in_range =
        || format.is_some() && values.str().is_ok_and(|v| v.iter().flatten().all(iso_in_range));
    let parses = is_date(&dtype)
        && (in_range()
            || values
                .clone()
                .into_frame()
                .lazy()
                .select([parse_iso(values.name(), &dtype, format)])
                .collect()
                .is_ok());
    Ok(parses.then_some(dtype))
}

/// A value of an [`iso_format`] shape names a real date and time: month
/// 1-12, a day of that month, hour < 24, minute and second < 60, year > 0.
/// Stricter than the parser (a leap second fails here), so a value that
/// passes parses.
pub(super) fn iso_in_range(v: &str) -> bool {
    let b = v.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        b.get(r)?
            .iter()
            .try_fold(0u32, |n, d| d.is_ascii_digit().then(|| n * 10 + u32::from(d - b'0')))
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else { return false };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    let clock = |r: std::ops::Range<usize>, max| b.len() < r.end || num(r).is_some_and(|n| n < max);
    y > 0 && (1..=days).contains(&d) && clock(11..13, 24) && clock(14..16, 60) && clock(17..19, 60)
}
