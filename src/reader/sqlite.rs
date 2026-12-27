//! sqlite files: a table list, one table read in batches.

use std::path::Path;

use polars::prelude::*;
use rusqlite::types::{Value, ValueRef};

use super::on_disk::{ParquetTable, Table};
use super::{OpenError, float_cell_string};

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

/// Rows held in memory at a time. A table with fewer rows stays there.
#[cfg(not(target_os = "emscripten"))]
const BATCH: usize = 100_000;
/// The web demo's disk is memory: every table reads whole.
#[cfg(target_os = "emscripten")]
const BATCH: usize = usize::MAX;

/// The narrowest type that holds a column's values, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// Only NULLs: text.
    Null,
    Integer,
    Real,
    Text,
}

impl Class {
    fn of(v: &Value) -> Self {
        match v {
            Value::Null => Class::Null,
            Value::Integer(_) => Class::Integer,
            Value::Real(_) => Class::Real,
            Value::Text(_) | Value::Blob(_) => Class::Text,
        }
    }

    fn of_all(values: &[Value]) -> Self {
        values.iter().map(Class::of).max().unwrap_or(Class::Null)
    }

    /// [`Self::of_all`] of column `c` as an SQL aggregate over the table.
    fn sql(c: &str) -> String {
        format!(
            "max(CASE typeof({}) WHEN 'null' THEN 0 WHEN 'integer' THEN 1 WHEN 'real' THEN 2 ELSE 3 END)",
            crate::duckdb::ident(c)
        )
    }

    fn from_sql(rank: Option<i64>) -> Self {
        match rank {
            None | Some(0) => Class::Null,
            Some(1) => Class::Integer,
            Some(2) => Class::Real,
            Some(_) => Class::Text,
        }
    }
}

/// Load one sqlite table (default: the first), `limit` rows at most. A column
/// whose values are all stored as integers is i64, as integers or reals f64;
/// anything else (text, blobs, a mix) stays text, so a dynamically typed table
/// loses nothing (S-24 R3). A big table goes to disk (S-110). Several tables →
/// the app shows a table list first (`list_parts`).
pub(super) fn open_sqlite_table(
    path: &Path,
    table: Option<&str>,
    limit: Option<u64>,
) -> Result<Table, OpenError> {
    read_table(path, table, limit, BATCH)
}

/// [`open_sqlite_table`] with `batch` rows in memory at a time.
pub(super) fn read_table(
    path: &Path,
    table: Option<&str>,
    limit: Option<u64>,
    batch: usize,
) -> Result<Table, OpenError> {
    let conn = sqlite_conn(path)?;
    let table = match table {
        Some(t) => t.to_string(),
        None => sqlite_first_table(path)?.ok_or_else(|| OpenError::Sqlite("no tables".into()))?,
    };
    let mut from = format!("SELECT * FROM {}", crate::duckdb::ident(&table));
    if let Some(n) = limit {
        from += &format!(" LIMIT {n}");
    }
    let interrupt = conn.get_interrupt_handle();
    crate::stop::interruptible(move || interrupt.interrupt(), || read_rows(&conn, &from, batch))
}

/// The rows of the query `from`: in memory when they fit in one batch, else
/// through a Parquet file.
fn read_rows(conn: &rusqlite::Connection, from: &str, batch: usize) -> Result<Table, OpenError> {
    // every query below sees the same rows, whatever another process writes
    let _snapshot = conn.unchecked_transaction()?;
    let mut stmt = conn.prepare(from)?;
    let names: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
    let mut classes;
    {
        let mut rows = stmt.query([])?;
        let (cols, more) = next_batch(&mut rows, names.len(), batch)?;
        classes = cols.iter().map(|c| Class::of_all(c)).collect::<Vec<_>>();
        if !more {
            return Ok((frame(&names, &cols, &classes)?.lazy(), None));
        }
        if let Some(table) = write_rows(rows, cols, &names, &mut classes, batch)? {
            return Ok(table);
        }
    }
    // The first batch types most tables. Here a later value did not fit, so
    // ask for the classes over all rows.
    classes = column_classes(conn, from, &names)?;
    // A view can give other values in each query (`random()`). Each round
    // makes one more column text, so this ends.
    loop {
        let mut rows = stmt.query([])?;
        let (cols, _) = next_batch(&mut rows, names.len(), batch)?;
        if let Some(table) = write_rows(rows, cols, &names, &mut classes, batch)? {
            return Ok(table);
        }
    }
}

/// Write the batch `cols` and the rest of `rows` to a Parquet file. `None`:
/// a value did not fit the class of its column, which is text now.
fn write_rows(
    mut rows: rusqlite::Rows,
    mut cols: Vec<Vec<Value>>,
    names: &[String],
    classes: &mut [Class],
    batch: usize,
) -> Result<Option<Table>, OpenError> {
    let empty = vec![Vec::new(); names.len()];
    let mut file = ParquetTable::new(frame(names, &empty, classes)?.schema())?;
    loop {
        let mut fits = true;
        for (class, values) in classes.iter_mut().zip(&cols) {
            if Class::of_all(values) > *class {
                *class = Class::Text;
                fits = false;
            }
        }
        if !fits {
            return Ok(None);
        }
        file.write(frame(names, &cols, classes)?)?;
        // a batch that is not full is the last one
        if cols.first().is_none_or(|c| c.len() < batch) {
            return Ok(Some(file.finish()?));
        }
        (cols, _) = next_batch(&mut rows, names.len(), batch)?;
    }
}

/// Up to `batch` rows as columns, and whether more can follow.
fn next_batch(
    rows: &mut rusqlite::Rows,
    width: usize,
    batch: usize,
) -> Result<(Vec<Vec<Value>>, bool), OpenError> {
    let mut cols: Vec<Vec<Value>> = vec![Vec::new(); width];
    if crate::stop::stopped() {
        return Err(OpenError::Sqlite("stopped".into()));
    }
    for _ in 0..batch {
        let Some(row) = rows.next()? else { return Ok((cols, false)) };
        for (i, c) in cols.iter_mut().enumerate() {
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
    Ok((cols, true))
}

/// The class of each column over every row of the query `from`.
fn column_classes(
    conn: &rusqlite::Connection,
    from: &str,
    names: &[String],
) -> Result<Vec<Class>, OpenError> {
    let ranks: Vec<String> = names.iter().map(|n| Class::sql(n)).collect();
    let sql = format!("SELECT {} FROM ({from})", ranks.join(", "));
    let classes = conn.query_row(&sql, [], |r| {
        (0..names.len()).map(|i| r.get(i).map(Class::from_sql)).collect()
    })?;
    Ok(classes)
}

fn frame(names: &[String], cols: &[Vec<Value>], classes: &[Class]) -> PolarsResult<DataFrame> {
    let columns = names.iter().zip(cols).zip(classes);
    DataFrame::new_infer_height(
        columns
            .map(|((n, values), class)| sqlite_column(n.as_str().into(), values, *class))
            .collect(),
    )
}

/// `values` as a column of `class`, which holds each of them.
fn sqlite_column(name: PlSmallStr, values: &[Value], class: Class) -> Column {
    match class {
        Class::Integer => {
            let v = values.iter().map(|v| match v {
                Value::Integer(n) => Some(*n),
                _ => None,
            });
            Column::new(name, v.collect::<Vec<_>>())
        }
        Class::Real => {
            let v = values.iter().map(|v| match v {
                Value::Integer(n) => Some(*n as f64),
                Value::Real(f) => Some(*f),
                _ => None,
            });
            Column::new(name, v.collect::<Vec<_>>())
        }
        Class::Null | Class::Text => {
            let v = values.iter().map(|v| match v {
                Value::Null => None,
                Value::Integer(n) => Some(n.to_string()),
                Value::Real(f) => Some(float_cell_string(*f)),
                Value::Text(t) => Some(t.clone()),
                Value::Blob(_) => unreachable!("read as text"),
            });
            Column::new(name, v.collect::<Vec<_>>())
        }
    }
}
