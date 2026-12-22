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

/// The error when a row to delete or change is not in the table any more.
pub const MOVED: &str = "nothing committed: the table changed since it was read";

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

pub(crate) mod sqlite {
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
    pub(crate) fn values(
        df: &DataFrame,
        columns: &[String],
        i: usize,
    ) -> Result<Vec<Value>, String> {
        (columns.iter())
            .map(|c| {
                let v = df.column(c).and_then(|s| s.get(i)).map_err(|e| e.to_string())?;
                Ok(match v {
                    AnyValue::Null => Value::Null,
                    AnyValue::String(s) => Value::Text(s.into()),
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

    /// Each deleted or changed row must be one table row, else nothing is
    /// written: a row whose key another program changed is gone.
    pub(super) fn commit(t: &Table, keys: &[String], c: &Changes) -> Result<(), String> {
        let e = |e: rusqlite::Error| e.to_string();
        let mut conn = rusqlite::Connection::open(&t.db).map_err(e)?;
        let tx = conn.transaction().map_err(e)?;
        let one = |sql: &str, v: Vec<Value>| -> Result<(), String> {
            let mut stmt = tx.prepare_cached(sql).map_err(e)?;
            match stmt.execute(rusqlite::params_from_iter(v)).map_err(e)? {
                1 => Ok(()),
                0 => Err(MOVED.into()),
                n => Err(format!("a key matches {n} rows of {}; nothing committed", t.part)),
            }
        };
        let table = ident(&t.part);
        let names = |df: &DataFrame| -> Vec<String> {
            (df.get_column_names().iter()).map(|n| n.to_string()).collect()
        };
        let matched: Vec<String> = keys.iter().map(|k| format!("{} IS ?", ident(k))).collect();
        let matched = matched.join(" AND ");
        let delete = format!("DELETE FROM {table} WHERE {matched}");
        for i in 0..c.deleted.height() {
            one(&delete, values(&c.deleted, keys, i)?)?;
        }
        // only the changed cells: a BLOB, read as text, doesn't survive a
        // rewrite
        let columns = names(&c.new);
        // Rows can trade keys (1 and 2 swapped), and SQLite checks each UPDATE
        // on its own. So a row whose key another row takes gives it up first.
        let height = c.new.height();
        let mut at: Vec<Vec<Value>> =
            (0..height).map(|i| values(&c.old, keys, i)).collect::<Result<_, _>>()?;
        let mut taken = std::collections::HashSet::new();
        for (i, was) in at.iter().enumerate() {
            let now = (keys.iter().zip(was))
                .map(|(k, v)| match columns.contains(k) {
                    true => Ok(values(&c.new, std::slice::from_ref(k), i)?.remove(0)),
                    false => Ok(v.clone()),
                })
                .collect::<Result<Vec<_>, String>>()?;
            if now != *was {
                taken.insert(format!("{now:?}"));
            }
        }
        let mut parked = vec![false; height];
        if let Some(first) = keys.first() {
            let park = format!("UPDATE {table} SET {} = ? WHERE {matched}", ident(first));
            for (i, key) in at.iter_mut().enumerate() {
                if columns.contains(first) && taken.contains(&format!("{key:?}")) {
                    // an integer no row should have; every key column takes one
                    let id = Value::Integer(i64::MIN + i as i64);
                    let mut v = vec![id.clone()];
                    v.append(&mut key.clone());
                    one(&park, v)?;
                    key[0] = id;
                    parked[i] = true;
                }
            }
        }
        for (i, key) in at.into_iter().enumerate() {
            let (was, now) = (values(&c.old, &columns, i)?, values(&c.new, &columns, i)?);
            let (set, mut v): (Vec<String>, Vec<Value>) = (columns.iter().zip(was).zip(now))
                .filter(|((n, a), b)| a != b || (parked[i] && Some(*n) == keys.first()))
                .map(|((n, _), b)| (format!("{} = ?", ident(n)), b))
                .unzip();
            if set.is_empty() {
                continue;
            }
            v.extend(key);
            one(&format!("UPDATE {table} SET {} WHERE {matched}", set.join(", ")), v)?;
        }
        let added = names(&c.added);
        let quoted: Vec<String> = added.iter().map(|n| ident(n)).collect();
        let marks = vec!["?"; added.len()].join(", ");
        let sql = format!("INSERT INTO {table} ({}) VALUES ({marks})", quoted.join(", "));
        for i in 0..c.added.height() {
            one(&sql, values(&c.added, &added, i)?)?;
        }
        tx.commit().map_err(e)
    }
}
