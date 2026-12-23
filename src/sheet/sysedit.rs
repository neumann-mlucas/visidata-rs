//! `:sysedit-selected` (S-101): rows written to a file for `$EDITOR`, and the
//! cells the user changed there.

use std::path::Path;

use super::save::{SaveOpts, SaveSheet, save};
use super::*;
use crate::reader::{GeoColumns, ReadOpts};

/// The formats an editor can change and vdrs can read back cell by cell.
pub const EDIT_FORMATS: &[&str] = &["tsv", "csv", "psv", "json", "jsonl"];

/// Rows of a sheet in a file, as they were before the user edits it.
pub struct RowsFile {
    /// The file; it goes when this is dropped.
    pub path: tempfile::TempPath,
    format: String,
    rids: Vec<u64>,
    columns: Vec<String>,
    /// The file read back before the edit. A format can't hold every value
    /// (a tab in a tsv), so the edited file is compared with this, not with
    /// the sheet.
    before: Texts,
}

/// The cells of a file as text, a column at a time, by the names it has.
struct Texts {
    rows: usize,
    columns: Vec<(String, Vec<Option<String>>)>,
}

/// A column's changed cells: its name, their row ids and new texts.
type Changed = (String, Vec<u64>, Vec<Option<String>>);

impl RowsFile {
    /// The cells that differ from the file as it was written. A column the
    /// user removed is unchanged.
    fn changed(&self) -> Result<Vec<Changed>, String> {
        let now = read(&self.path, &self.format)?;
        if now.rows != self.before.rows {
            return Err(format!(
                "the file has {} rows, not {}; nothing changed",
                now.rows, self.before.rows
            ));
        }
        let mut out = Vec::new();
        for (column, (name, old)) in self.columns.iter().zip(&self.before.columns) {
            let Some((_, new)) = now.columns.iter().find(|(n, _)| n == name) else {
                continue;
            };
            let cells = self.rids.iter().zip(old.iter().zip(new));
            let (rids, texts): (Vec<u64>, Vec<_>) = cells
                .filter(|(_, (old, new))| old != new)
                .map(|(rid, (_, new))| (*rid, new.clone()))
                .unzip();
            if !rids.is_empty() {
                out.push((column.clone(), rids, texts));
            }
        }
        Ok(out)
    }
}

impl Sheet {
    /// The visible columns of the selected rows in the view, in view order,
    /// in a temporary file of `format` (one of [`EDIT_FORMATS`]).
    pub fn rows_file(&self, format: &str, opts: &SaveOpts) -> Result<RowsFile, String> {
        let err = |e: PolarsError| e.to_string();
        let df = self.view_plan_rid(true).filter(self.is_selected()).collect().map_err(err)?;
        if df.height() == 0 {
            return Err("no selected rows in the view".into());
        }
        let rids = rid_values(&df).map_err(err)?;
        let df = df.drop(ROW_ID).map_err(err)?;
        let columns: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
        let path = tempfile::Builder::new()
            .prefix("vdrs-rows-")
            .suffix(&format!(".{format}"))
            .tempfile()
            .map_err(|e| e.to_string())?
            .into_temp_path();
        // an editor opens UTF-8, whatever `save_encoding` says
        let opts = SaveOpts { encoding: SaveOpts::default().encoding, ..opts.clone() };
        let sheet = SaveSheet { name: "rows".into(), plan: df.lazy(), geo: GeoColumns::points() };
        save(&[sheet], &path, &opts)?;
        let before = read(&path, format)?;
        if before.rows != rids.len() || before.columns.len() != columns.len() {
            return Err(format!("a .{format} can't hold these rows; use jsonl"));
        }
        Ok(RowsFile { path, format: format.into(), rids, columns, before })
    }

    /// Set the cells the user changed in `file`, as one undo step, and count
    /// them. An error changes nothing.
    pub fn apply_rows_file(&mut self, file: &RowsFile) -> Result<usize, String> {
        let changed = file.changed()?;
        if changed.is_empty() {
            return Ok(0);
        }
        let before = self.snapshot();
        let done = self.make_editable().and_then(|()| {
            changed.into_iter().try_fold(0, |n, (column, rids, texts)| {
                let vals = self.edit_values(&column, &texts)?;
                Ok(n + self.insert_cells(&column, rids, vals)?)
            })
        });
        match done {
            Ok(_) => self.push_undo(before),
            Err(_) => self.restore(before),
        }
        done
    }
}

/// Read the cells of `path` as text. Types would change it: one `x` in a
/// column of numbers turns `1.0` into text, and one edited id can lose the
/// zeros of all the others. An empty cell is null, as for `e`.
fn read(path: &Path, format: &str) -> Result<Texts, String> {
    if matches!(format, "json" | "jsonl") {
        return read_json(path).map_err(|e| format!("the edited file: {e}"));
    }
    let o = ReadOpts { as_text: true, ..ReadOpts::default() };
    let source = crate::reader::open_with(path.as_os_str(), None, &o).map_err(|e| e.to_string())?;
    let df = source.lazy.collect().map_err(|e| e.to_string())?;
    let columns = df.columns().iter().map(|c| {
        let cells = c.str()?.iter().map(|v| v.filter(|t| !t.is_empty()).map(String::from));
        Ok((c.name().to_string(), cells.collect()))
    });
    let columns = columns.collect::<PolarsResult<_>>().map_err(|e| e.to_string())?;
    Ok(Texts { rows: df.height(), columns })
}

/// The objects of a JSON array, or one after another.
fn read_json(path: &Path) -> Result<Texts, String> {
    use serde_json::Value;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let values: Result<Vec<Value>, _> =
        serde_json::Deserializer::from_str(&text).into_iter().collect();
    let values = match values.map_err(|e| e.to_string())? {
        mut one if matches!(one.as_slice(), [Value::Array(_)]) => match one.remove(0) {
            Value::Array(rows) => rows,
            _ => unreachable!("matched above"),
        },
        rows => rows,
    };
    let mut columns: Vec<(String, Vec<Option<String>>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let rows = values.len();
    for (i, row) in values.into_iter().enumerate() {
        let Value::Object(row) = row else {
            return Err(format!("row {} is not an object", i + 1));
        };
        for (name, v) in row {
            let c = *at.entry(name.clone()).or_insert_with(|| {
                columns.push((name, vec![None; rows]));
                columns.len() - 1
            });
            columns[c].1[i] = match v {
                Value::Null => None,
                Value::String(s) => Some(s).filter(|s| !s.is_empty()),
                v => Some(v.to_string()),
            };
        }
    }
    Ok(Texts { rows, columns })
}
