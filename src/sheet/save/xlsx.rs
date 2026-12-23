//! `:save x.xlsx` (S-100): a worksheet per sheet, with typed cells.

use std::collections::HashSet;

use rust_xlsxwriter::{Format as CellFormat, Workbook, Worksheet, XlsxError};

use super::text::{SLICE, Texts, names};
use super::*;

/// What Excel holds. It counts the characters of a cell in UTF-16.
const MAX_ROWS: usize = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
const MAX_CELL: usize = 32_767;
const MAX_NAME: usize = 31;
/// Whole numbers past this are rounded: Excel has only floats.
const MAX_WHOLE: i128 = 1 << 53;
/// Digits of a decimal that a float always keeps.
const MAX_DIGITS: usize = 15;
/// Days from 1900 to 1970, as Excel counts them.
const UNIX_EPOCH: f64 = 25_569.0;
/// 1900-03-01: Excel's calendar has a February 29 the day before.
const FIRST_DAY: f64 = 61.0;
/// The day after 9999-12-31.
const END_DAY: f64 = 2_958_466.0;

fn failed(e: XlsxError) -> PolarsError {
    polars_err!(ComputeError: "save: {e}")
}

/// A worksheet per sheet, the columns' names in its first row.
pub(super) fn save(sheets: &[SaveSheet], w: &mut (dyn Write + Send)) -> PolarsResult<Saved> {
    let mut book = Workbook::new();
    let mut used = HashSet::new();
    let mut saved = Saved::default();
    for sheet in sheets {
        let name = unused_name(&worksheet_name(&sheet.name), Some(MAX_NAME), &mut used);
        let df = sheet.rows()?;
        check_size(&df).map_err(|e| polars_err!(ComputeError: "save: {}: {e}", sheet.name))?;
        let page = book.add_worksheet_with_constant_memory().map_err(failed)?;
        page.set_name(&name).map_err(failed)?;
        write(&df, page)?;
        saved.rows += df.height();
        if name != sheet.name {
            saved.renamed.push((sheet.name.clone(), name));
        }
    }
    book.save_to_writer(w).map_err(failed)?;
    Ok(saved)
}

/// `name` without the characters Excel refuses in a worksheet's name.
fn worksheet_name(name: &str) -> String {
    let mut name = name.replace([':', '[', ']', '*', '?', '/', '\\', '\0'], "_");
    if name.starts_with('\'') {
        name.replace_range(..1, "_");
    }
    if name.ends_with('\'') {
        name.replace_range(name.len() - 1.., "_");
    }
    if name.is_empty() { "sheet".into() } else { name }
}

fn check_size(df: &DataFrame) -> Result<(), String> {
    // the names take a row
    if df.height() >= MAX_ROWS {
        let max = MAX_ROWS - 1;
        return Err(format!("{} rows; an xlsx worksheet holds {max} and a header", df.height()));
    }
    if df.width() > MAX_COLUMNS {
        return Err(format!("{} columns; an xlsx worksheet holds {MAX_COLUMNS}", df.width()));
    }
    Ok(())
}

fn write(df: &DataFrame, page: &mut Worksheet) -> PolarsResult<()> {
    let day = CellFormat::new().set_num_format("yyyy-mm-dd");
    let second = CellFormat::new().set_num_format("yyyy-mm-dd hh:mm:ss");
    let milli = CellFormat::new().set_num_format("yyyy-mm-dd hh:mm:ss.000");
    for (col, c) in df.columns().iter().enumerate() {
        // Excel shows `####` for a date wider than its column
        let width = match c.dtype() {
            DataType::Date => 11,
            DataType::Datetime(_, None) => 23,
            _ => continue,
        };
        page.set_column_width(col as u16, width).map_err(failed)?;
    }
    for (col, name) in names(df).into_iter().enumerate() {
        write_text(page, 0, col, name, name)?;
    }
    for at in (0..df.height()).step_by(SLICE) {
        let part = df.slice(at as i64, SLICE);
        let texts = Texts::of(&part)?;
        let days = part.columns().iter().map(excel_days).collect::<PolarsResult<Vec<_>>>()?;
        for i in 0..part.height() {
            let row = (at + i + 1) as u32;
            for (col, c) in part.columns().iter().enumerate() {
                let text = texts.get(i, col);
                if text.is_empty() {
                    continue;
                }
                let at = col as u16;
                if let Some(d) = days[col].as_ref().and_then(|d| d.get(i)) {
                    let format = match c.dtype() {
                        DataType::Date => &day,
                        _ if text.trim_end_matches('0').ends_with('.') => &second,
                        _ => &milli,
                    };
                    page.write_number_with_format(row, at, d, format).map_err(failed)?;
                } else if let Some(n) = number(c.dtype(), text) {
                    page.write_number(row, at, n).map_err(failed)?;
                } else if c.dtype().is_bool() {
                    page.write_boolean(row, at, text == "true").map_err(failed)?;
                } else {
                    write_text(page, row, col, text, c.name())?;
                }
            }
        }
    }
    Ok(())
}

fn write_text(
    page: &mut Worksheet,
    row: u32,
    col: usize,
    text: &str,
    name: &str,
) -> PolarsResult<()> {
    // bytes are at least as many as UTF-16 units
    if text.len() > MAX_CELL {
        let n = text.encode_utf16().count();
        polars_ensure!(n <= MAX_CELL, ComputeError:
            "save: column {name}: a cell has {n} characters; an xlsx cell holds {MAX_CELL}");
    }
    page.write_string(row, col as u16, text).map(drop).map_err(failed)
}

/// `text`, a cell of type `dt`, as a number where Excel keeps its value.
fn number(dt: &DataType, text: &str) -> Option<f64> {
    if dt.is_integer() {
        text.parse::<i128>().ok().filter(|n| n.abs() <= MAX_WHOLE).map(|n| n as f64)
    } else if dt.is_float() {
        text.parse::<f64>().ok().filter(|f| f.is_finite())
    } else if dt.is_decimal() {
        let digits = text.chars().filter(char::is_ascii_digit).count();
        (digits <= MAX_DIGITS).then(|| text.parse().ok()).flatten()
    } else {
        None
    }
}

/// Dates and times as Excel's days; null outside its calendar. `None` for
/// other types, and for a datetime with a time zone, which Excel lacks.
fn excel_days(c: &Column) -> PolarsResult<Option<Float64Chunked>> {
    let per_day = match c.dtype() {
        DataType::Date => 1.0,
        DataType::Datetime(TimeUnit::Milliseconds, None) => 86_400e3,
        DataType::Datetime(TimeUnit::Microseconds, None) => 86_400e6,
        DataType::Datetime(TimeUnit::Nanoseconds, None) => 86_400e9,
        _ => return Ok(None),
    };
    let units = c.cast(&DataType::Int64)?.cast(&DataType::Float64)?;
    let days = units.f64()?.rechunk().into_owned();
    Ok(Some(days.apply(|v| {
        v.map(|v| v / per_day + UNIX_EPOCH).filter(|d| (FIRST_DAY..END_DAY).contains(d))
    })))
}
