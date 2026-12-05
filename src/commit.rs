//! `z Ctrl+S` (VisiData commit-sheet, S-46 B8): a DuckDB or SQLite table's
//! edits, added rows and deleted rows written back to the table, matched by
//! its primary key.

use std::path::PathBuf;

use polars::prelude::*;

use crate::reader::SourceKind;

/// A table in a database file: `part` as the file's part list names it
/// (`schema.table` in DuckDB).
#[derive(Debug, Clone)]
pub struct Table {
    pub db: PathBuf,
    pub kind: SourceKind,
    pub part: String,
}

/// What `Sheet::commit_plan` hands a job: the rows as read and as they are
/// now, both with their row ids, still lazy.
pub struct CommitPlan {
    pub table: Table,
    pub before: LazyFrame,
    pub now: LazyFrame,
    pub deleted: Vec<u64>,
    /// The table's columns the sheet shows: the only ones written.
    pub columns: Vec<String>,
}

/// Rows to change, each frame without row ids. `deleted` and `old` hold the
/// rows as read (every table column); `new` and `added`, [`CommitPlan::columns`].
/// `old` and `new` pair up by position.
pub struct Changes {
    pub deleted: DataFrame,
    pub old: DataFrame,
    pub new: DataFrame,
    pub added: DataFrame,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        [&self.deleted, &self.new, &self.added].iter().all(|d| d.height() == 0)
    }
}

/// Write `plan`'s changes to its table in one transaction. The note says what
/// changed. A table without a primary key takes only added rows.
// ponytail: VisiData matches SQLite rows by rowid; vdrs needs a primary key
// in SQLite too. Read the rowid with the rows if keyless tables matter
pub fn commit(plan: &CommitPlan) -> Result<String, String> {
    let c = plan.changes().map_err(|e| e.to_string())?;
    if c.is_empty() {
        return Err("no changes to commit".into());
    }
    let t = &plan.table;
    let keys = match t.kind {
        SourceKind::Duckdb => crate::duckdb::primary_key(&t.db, &t.part)?,
        _ => sqlite::primary_key(t)?,
    };
    if keys.is_empty() && (c.deleted.height() > 0 || c.new.height() > 0) {
        return Err("cannot modify rows in tables without primary key".into());
    }
    match t.kind {
        SourceKind::Duckdb => crate::duckdb::commit(&t.db, &t.part, &keys, &c)?,
        _ => sqlite::commit(t, &keys, &c)?,
    }
    Ok(format!(
        "committed {} changed, {} added, {} deleted rows to {}",
        c.new.height(),
        c.added.height(),
        c.deleted.height(),
        t.part
    ))
}

mod sqlite {
    use rusqlite::types::Value;

    use super::*;
    use crate::duckdb::ident;

    pub(super) fn primary_key(t: &Table) -> Result<Vec<String>, String> {
        let conn = rusqlite::Connection::open(&t.db).map_err(|e| e.to_string())?;
        let mut stmt = (conn.prepare(&format!("PRAGMA table_info({})", ident(&t.part))))
            .map_err(|e| e.to_string())?;
        let mut keys: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(5)?, r.get::<_, String>(1)?)))
            .and_then(Iterator::collect)
            .map_err(|e| e.to_string())?;
        keys.retain(|(pk, _)| *pk > 0);
        keys.sort();
        Ok(keys.into_iter().map(|(_, n)| n).collect())
    }

    /// Row `i` of `df`'s `columns` as SQLite values.
    fn values(df: &DataFrame, columns: &[String], i: usize) -> Result<Vec<Value>, String> {
        (columns.iter())
            .map(|c| {
                let v = df.column(c).and_then(|s| s.get(i)).map_err(|e| e.to_string())?;
                Ok(match v {
                    AnyValue::Null => Value::Null,
                    AnyValue::Boolean(b) => Value::Integer(b.into()),
                    // SQLite integers are 64-bit signed: refuse, never write NULL
                    v if v.dtype().is_integer() => match v.extract::<i64>() {
                        Some(n) => Value::Integer(n),
                        None => return Err(format!("{c}: {v} doesn't fit a SQLite integer")),
                    },
                    v if v.dtype().is_float() => match v.extract::<f64>() {
                        Some(f) => Value::Real(f),
                        None => return Err(format!("{c}: {v} isn't a SQLite real")),
                    },
                    v => Value::Text(crate::sheet::any_text(&v)),
                })
            })
            .collect()
    }

    /// A `u64` past `i64::MAX` fails the commit instead of writing NULL.
    #[cfg(test)]
    #[test]
    fn values_refuse_integers_sqlite_cannot_hold() {
        let df = df!("n" => [1u64, u64::MAX]).unwrap();
        let cols = ["n".to_string()];
        assert_eq!(values(&df, &cols, 0), Ok(vec![Value::Integer(1)]));
        let e = values(&df, &cols, 1).unwrap_err();
        assert!(e.contains("doesn't fit a SQLite integer"), "{e}");
    }

    pub(super) fn commit(t: &Table, keys: &[String], c: &Changes) -> Result<(), String> {
        let e = |e: rusqlite::Error| e.to_string();
        let mut conn = rusqlite::Connection::open(&t.db).map_err(e)?;
        let tx = conn.transaction().map_err(e)?;
        // `sql` once per row of the frames; its parameters: each frame's columns
        let run = |sql: &str, params: &[(&DataFrame, &[String])]| -> Result<(), String> {
            let rows = params.first().map_or(0, |(df, _)| df.height());
            if rows == 0 {
                return Ok(());
            }
            let mut stmt = tx.prepare(sql).map_err(e)?;
            for i in 0..rows {
                let mut v = Vec::new();
                for (df, cs) in params {
                    v.extend(values(df, cs, i)?);
                }
                stmt.execute(rusqlite::params_from_iter(v)).map_err(e)?;
            }
            Ok(())
        };
        let table = ident(&t.part);
        let names = |df: &DataFrame| -> Vec<String> {
            (df.get_column_names().iter()).map(|n| n.to_string()).collect()
        };
        let matched: Vec<String> = keys.iter().map(|k| format!("{} IS ?", ident(k))).collect();
        let matched = matched.join(" AND ");
        run(&format!("DELETE FROM {table} WHERE {matched}"), &[(&c.deleted, keys)])?;
        // only the changed cells: SQLite rows read as text (a BLOB, a null
        // text cell) don't survive a rewrite
        let columns = names(&c.new);
        for i in 0..c.new.height() {
            let (was, now) = (values(&c.old, &columns, i)?, values(&c.new, &columns, i)?);
            let (set, mut v): (Vec<String>, Vec<Value>) = (columns.iter().zip(was).zip(now))
                .filter(|((_, a), b)| a != b)
                .map(|((n, _), b)| (format!("{} = ?", ident(n)), b))
                .unzip();
            if set.is_empty() {
                continue;
            }
            v.extend(values(&c.old, keys, i)?);
            let sql = format!("UPDATE {table} SET {} WHERE {matched}", set.join(", "));
            (tx.prepare_cached(&sql))
                .and_then(|mut st| st.execute(rusqlite::params_from_iter(v)))
                .map_err(e)?;
        }
        let added = names(&c.added);
        let quoted: Vec<String> = added.iter().map(|n| ident(n)).collect();
        let marks = vec!["?"; added.len()].join(", ");
        let sql = format!("INSERT INTO {table} ({}) VALUES ({marks})", quoted.join(", "));
        run(&sql, &[(&c.added, &added)])?;
        tx.commit().map_err(e)
    }
}
