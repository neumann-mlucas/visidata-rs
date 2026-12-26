//! sqlite files: a table list, one table read eagerly.

use std::path::Path;

use polars::prelude::*;
use rusqlite::types::{Value, ValueRef};

use super::{OpenError, float_cell_string, typed};

impl From<rusqlite::Error> for OpenError {
    fn from(e: rusqlite::Error) -> Self {
        OpenError::Sqlite(e.to_string())
    }
}

fn sqlite_conn(path: &Path) -> Result<rusqlite::Connection, OpenError> {
    Ok(rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?)
}

/// User tables and views in sqlite's own creation order, as VisiData lists them.
pub(crate) fn sqlite_tables(path: &Path) -> Result<Vec<String>, OpenError> {
    let conn = sqlite_conn(path)?;
    let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY rowid")?;
    let names = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok(names)
}

/// The table a file opens on when no part is named.
pub(crate) fn sqlite_first_table(path: &Path) -> Result<Option<String>, OpenError> {
    Ok(sqlite_tables(path)?.into_iter().next())
}

/// Load one sqlite table (default: the first). A column whose values are all
/// stored as integers is i64, as integers or reals f64; anything else (text,
/// blobs, a mix) stays text, so a dynamically typed table loses nothing
/// (S-24 R3). Several tables → the app shows a table list first (`list_parts`).
pub(super) fn open_sqlite_table(path: &Path, table: Option<&str>) -> Result<DataFrame, OpenError> {
    let conn = sqlite_conn(path)?;
    let table = match table {
        Some(t) => t.to_string(),
        None => sqlite_first_table(path)?.ok_or_else(|| OpenError::Sqlite("no tables".into()))?,
    };
    let mut stmt = conn.prepare(&format!("SELECT * FROM {}", crate::duckdb::ident(&table)))?;
    let headers: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
    let width = headers.len();
    let mut cols: Vec<Vec<Value>> = (0..width).map(|_| Vec::new()).collect();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        for (i, c) in cols.iter_mut().enumerate().take(width) {
            // ValueRef tolerates non-UTF8 TEXT (lossy) where Value would fail.
            c.push(match row.get_ref(i) {
                Ok(ValueRef::Text(b)) => Value::Text(String::from_utf8_lossy(b).into_owned()),
                Ok(ValueRef::Integer(n)) => Value::Integer(n),
                Ok(ValueRef::Real(f)) => Value::Real(f),
                Ok(ValueRef::Blob(b)) => Value::Text(format!("<blob:{} bytes>", b.len())),
                Ok(ValueRef::Null) | Err(_) => Value::Null,
            });
        }
    }
    let series: Vec<Column> = headers
        .into_iter()
        .zip(cols)
        .map(|(name, data)| sqlite_column(name.into(), &data))
        .collect();
    DataFrame::new_infer_height(series).map_err(OpenError::from)
}

fn sqlite_column(name: PlSmallStr, values: &[Value]) -> Column {
    let filled = |v: &Value| !matches!(v, Value::Null);
    if let Some(v) = typed(values, filled, |v| match v {
        Value::Integer(n) => Some(Some(*n)),
        _ => None,
    }) {
        return Column::new(name, v);
    }
    if let Some(v) = typed(values, filled, |v| match v {
        Value::Integer(n) => Some(Some(*n as f64)),
        Value::Real(f) => Some(Some(*f)),
        _ => None,
    }) {
        return Column::new(name, v);
    }
    let text: Vec<Option<String>> = values
        .iter()
        .map(|v| match v {
            Value::Null => None,
            Value::Integer(n) => Some(n.to_string()),
            Value::Real(f) => Some(float_cell_string(*f)),
            Value::Text(t) => Some(t.clone()),
            Value::Blob(_) => unreachable!("read as text"),
        })
        .collect();
    Column::new(name, text)
}
