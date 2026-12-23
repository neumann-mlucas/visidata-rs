//! `:save x.sqlite` (S-100): each sheet as a table of the file.

use super::*;
use crate::commit::sqlite::values;
use crate::duckdb::ident;

/// Write each sheet as a table, in one transaction: on a failure the file is
/// as it was. A table of the sheet's name is replaced; the others stay.
pub(super) fn save(sheets: &[SaveSheet], db: &Path) -> Result<usize, String> {
    let new = !db.exists();
    let done = write(sheets, db);
    if done.is_err() && new {
        let _ = std::fs::remove_file(db);
    }
    done
}

fn write(sheets: &[SaveSheet], db: &Path) -> Result<usize, String> {
    let e = |e: rusqlite::Error| format!("save: {e}");
    let mut conn = rusqlite::Connection::open(db).map_err(e)?;
    // on, DROP TABLE would delete the rows that refer to the old table's
    conn.pragma_update(None, "foreign_keys", false).map_err(e)?;
    let tx = conn.transaction().map_err(e)?;
    let mut rows = 0;
    for sheet in sheets {
        let mut df = sheet.rows().map_err(|e| e.to_string())?;
        df.rechunk_mut();
        let table = ident(&sheet.name);
        let columns: Vec<String> =
            df.columns().iter().map(|c| format!("{} {}", ident(c.name()), declared(c))).collect();
        tx.execute(&format!("DROP TABLE IF EXISTS {table}"), []).map_err(e)?;
        tx.execute(&format!("CREATE TABLE {table} ({})", columns.join(", ")), []).map_err(e)?;
        let marks = vec!["?"; df.width()].join(", ");
        let mut insert = tx.prepare(&format!("INSERT INTO {table} VALUES ({marks})")).map_err(e)?;
        let names: Vec<String> = df.columns().iter().map(|c| c.name().to_string()).collect();
        for i in 0..df.height() {
            let row = values(&df, &names, i).map_err(|e| format!("save: {e}"))?;
            insert.execute(rusqlite::params_from_iter(row)).map_err(e)?;
        }
        rows += df.height();
    }
    tx.commit().map_err(e)?;
    Ok(rows)
}

/// The declared type of `c`, as VisiData's. SQLite would turn the text of a
/// decimal in a `REAL` column into a float, so it is `TEXT`.
fn declared(c: &Column) -> &'static str {
    match c.dtype() {
        dt if dt.is_integer() || dt.is_bool() => "INTEGER",
        dt if dt.is_float() => "REAL",
        DataType::Date | DataType::Datetime(..) => "DATE",
        _ => "TEXT",
    }
}
