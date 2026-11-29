//! xlsx / ods worksheets, read eagerly through calamine.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use calamine::{Data, Reader, open_workbook_auto};
use polars::prelude::*;

use super::{OpenError, float_cell_string, header_names, typed};

impl From<calamine::Error> for OpenError {
    fn from(e: calamine::Error) -> Self {
        OpenError::Xlsx(e.to_string())
    }
}

/// Read a worksheet (default: the first) into an eager DataFrame. A column
/// whose cells are all whole numbers is i64, all numbers f64, all booleans
/// bool, all dates datetime; anything mixed stays text (S-24 R3).
pub(super) fn open_xlsx(
    path: &Path,
    sheet: Option<&str>,
    header: usize,
) -> Result<DataFrame, OpenError> {
    let mut wb = open_workbook_auto(path)?;
    let name = match sheet {
        Some(s) => s.to_string(),
        None => wb
            .sheet_names()
            .first()
            .cloned()
            .ok_or_else(|| OpenError::Xlsx("empty workbook".into()))?,
    };
    let range = wb.worksheet_range(&name)?;
    let styles = match xlsx_meta() {
        true => Some(wb.worksheet_style(&name)?),
        false => None,
    };
    let width = range.width();
    if range.height() == 0 || width == 0 {
        return Ok(DataFrame::default());
    }
    let mut rows = range.rows();
    // Preserve empty header names as empty strings (matches VisiData); don't
    // auto-generate col{i} — that pollutes diffs against xlsx goldens where
    // merged cells legitimately produce blank headers.
    let head: Vec<Vec<String>> =
        rows.by_ref().take(header).map(|r| r.iter().map(cell_string).collect()).collect();
    let headers = header_names(&head, width);
    let mut cols: Vec<Vec<&Data>> = vec![Vec::new(); width];
    for row in rows {
        for (ci, col) in cols.iter_mut().enumerate() {
            col.push(row.get(ci).unwrap_or(&Data::Empty)); // short rows: empty
        }
    }
    // styles are keyed by worksheet position; the range may start past A1
    let (row0, col0) = range.start().unwrap_or((0, 0));
    let row0 = row0 + header as u32;
    let mut series = Vec::with_capacity(width);
    for (ci, (name, cells)) in headers.into_iter().zip(cols).enumerate() {
        series.push(xlsx_column(name.as_str().into(), &cells));
        if let Some(styles) = &styles {
            let at = |ri: usize| styles.get((row0 + ri as u32, col0 + ci as u32));
            let argb = |c: calamine::Color| format!("{:08X}", c.to_argb());
            let font: Vec<Option<String>> =
                (0..cells.len()).map(|ri| at(ri)?.font.as_ref()?.color.map(argb)).collect();
            let fill: Vec<Option<String>> = (0..cells.len())
                .map(|ri| {
                    let fill = at(ri)?.fill.as_ref().filter(|f| f.is_visible())?;
                    fill.get_color().map(argb)
                })
                .collect();
            series.push(Column::new(format!("{name}_fontColor").into(), font));
            series.push(Column::new(format!("{name}_fillColor").into(), fill));
        }
    }
    DataFrame::new_infer_height(series).map_err(OpenError::from)
}

/// Option `xlsx_meta_columns` (S-38 D). Global as `csv_skipinitialspace`.
static XLSX_META: AtomicBool = AtomicBool::new(false);

/// Set option `xlsx_meta_columns` for later xlsx opens.
pub fn set_xlsx_meta(on: bool) {
    XLSX_META.store(on, Ordering::Relaxed);
}

pub(super) fn xlsx_meta() -> bool {
    XLSX_META.load(Ordering::Relaxed)
}

/// One worksheet column, typed when every non-empty cell agrees.
pub(super) fn xlsx_column(name: PlSmallStr, cells: &[&Data]) -> Column {
    let filled = |c: &&Data| !matches!(c, Data::Empty);
    let whole = |f: f64| f.fract() == 0.0 && f.abs() < 1e15;
    if let Some(v) = typed(cells, filled, |c| match c {
        Data::Int(i) => Some(Some(*i)),
        Data::Float(f) if whole(*f) => Some(Some(*f as i64)),
        _ => None,
    }) {
        return Column::new(name, v);
    }
    if let Some(v) = typed(cells, filled, |c| match c {
        Data::Int(i) => Some(Some(*i as f64)),
        Data::Float(f) => Some(Some(*f)),
        _ => None,
    }) {
        return Column::new(name, v);
    }
    if let Some(v) = typed(cells, filled, |c| match c {
        Data::Bool(b) => Some(Some(*b)),
        _ => None,
    }) {
        return Column::new(name, v);
    }
    if let Some(v) = typed(cells, filled, |c| match c {
        Data::DateTime(d) if d.is_datetime() => {
            Some(d.as_datetime().map(|t| t.and_utc().timestamp_millis()))
        }
        _ => None,
    }) {
        let ms = Column::new(name, v);
        return ms.cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).unwrap_or(ms);
    }
    Column::new(name, cells.iter().map(|c| cell_string(c)).collect::<Vec<_>>())
}

/// An Excel date as text, as VisiData shows a datetime.
fn excel_text(d: &calamine::ExcelDateTime) -> String {
    let (y, mo, da, h, mi, s, ms) = d.to_ymd_hms_milli();
    let mut t = format!("{y:04}-{mo:02}-{da:02} {h:02}:{mi:02}:{s:02}");
    if ms > 0 {
        t += &format!(".{ms:03}");
    }
    t
}

fn cell_string(c: &Data) -> String {
    match c {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Float(f) => float_cell_string(*f),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) if dt.is_datetime() => excel_text(dt),
        Data::DateTime(dt) => dt.to_string(),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#ERR {e:?}"),
    }
}
