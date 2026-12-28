//! `:export path.py|path.sql` — the current view as a script that rebuilds it
//! from the source files: Python (Polars) or SQL (DuckDB dialect).
//!
//! Per sheet, in `Sheet::view_plan` order: source (a file, or a derivation of
//! the parent snapshot in `state.lineage`) → plan steps (rename, currency,
//! derive, setcol) → type casts → filter → sort → visible columns. Each sheet
//! in the lineage becomes one Python variable / SQL CTE (`t1`, `t2`, …).
//! A sheet that can't be exported gets an `Err` starting with `export:`. The
//! cases are listed in `docs/subsystems/export.md`.

mod derived;
mod join;
mod python;
mod source;
mod sql;

use join::Join;
use python::*;
use sql::*;
use std::path::Path;

use polars::prelude::{DataFrame, DataType};

use crate::duckdb::{ident as q_ident, lit as q_str};
use crate::reader::SourceKind;
use crate::sheet::RANGE_LABEL;
use crate::sheet::columns::{Agg, agg_name};
use crate::sheet::{
    Binning, DATE_LAYOUTS, DATE_TIME_PART, DIFF_LEFT, DIFF_RIGHT, Derivation, DiveKey,
    HISTOGRAM_WIDTH, JoinHow, Lineage, Origin, PlanStep, Sheet, SortOrder, TIME_OF_DAY, err_col,
    freq_keeps_order, freq_stat_names, pivot_prefixes,
};
use crate::sheet::{
    JL, JLK, JOIN_RIGHT_KEYS, JR, JRK, JoinCol, JoinShape, LOOKUP_KEY, LOOKUP_VALUE, MELT_ROW,
    MELT_VAL, MELT_VAR,
};

/// Script for `sheet`, language picked by `path`'s extension.
pub fn script_for(sheet: &Sheet, path: &Path) -> Result<String, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "py" => to_python(sheet),
        "sql" => to_sql(sheet),
        _ => Err(format!("export: use a .py or .sql path, not {:?}", path.display().to_string())),
    }
}

pub fn to_python(sheet: &Sheet) -> Result<String, String> {
    let mut sc = Script::new(Lang::Py);
    sc.need("import polars as pl");
    let v = sc.view(sheet, false)?;
    let mut out = sc.head;
    out.push(String::new());
    out.extend(sc.defs);
    out.push(String::new());
    out.push(format!("print({v}.collect())"));
    Ok(out.join("\n") + "\n")
}

pub fn to_sql(sheet: &Sheet) -> Result<String, String> {
    // DuckDB has no SELECT of no columns
    if sheet.view_plan().collect_schema().is_ok_and(|s| s.is_empty()) {
        return Err("export: every column is hidden; nothing left to export".into());
    }
    let mut sc = Script::new(Lang::Sql);
    let q = sc.view_query(sheet, false, false, &[])?;
    if q.contains(sql::FLOAT_TEXT) || sc.defs.iter().any(|d| d.contains(sql::FLOAT_TEXT)) {
        sc.need(&sql::sql_float_text());
    }
    // Row ids, first-seen order and running totals all read the scan's order
    // through `row_number() OVER ()`; a `.duckdbrc` that turns this off would
    // shuffle them, so the script says it.
    let head: String = std::iter::once("SET preserve_insertion_order = true;".to_string())
        .chain(sc.head.iter().cloned())
        .map(|l| l + "\n")
        .collect();
    // DuckDB 2.0: a PIVOT that reads its columns from the data can't see CTEs
    // and can't live in a view, so those scripts materialize each step.
    const PIVOT: &str = "(PIVOT (";
    let body = if q.contains(PIVOT) || sc.defs.iter().any(|d| d.contains(PIVOT)) {
        sc.defs.iter().map(|d| format!("CREATE OR REPLACE TEMP TABLE {d};\n")).collect()
    } else {
        format!("WITH\n{}\n", sc.defs.join(",\n"))
    };
    Ok(format!("{head}{body}{q};\n"))
}

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Py,
    Sql,
}

/// Python: `defs` are statements; SQL: `defs` are CTEs. `head`: imports /
/// extension loads the sources need.
struct Script {
    lang: Lang,
    head: Vec<String>,
    defs: Vec<String>,
    n: usize,
}

impl Script {
    fn new(lang: Lang) -> Self {
        Script { lang, head: Vec::new(), defs: Vec::new(), n: 0 }
    }

    /// Name `expr` (a Polars expression / a SQL query) and return the name.
    fn bind(&mut self, expr: String) -> String {
        self.n += 1;
        let name = format!("t{}", self.n);
        self.defs.push(match self.lang {
            Lang::Py => format!("{name} = {expr}"),
            Lang::Sql => format!("{name} AS (\n  {}\n)", expr.replace('\n', "\n  ")),
        });
        name
    }

    fn need(&mut self, line: &str) {
        if !self.head.iter().any(|l| l == line) {
            self.head.push(line.to_string());
        }
    }

    /// Python: append `name = <stmt>` lines that rework `name` in place.
    fn py(&mut self, line: String) {
        self.defs.push(line);
    }

    /// The sheet's view as a named table. `rid` adds `__rid`: row ids of the
    /// base plan (what selections hold).
    fn view(&mut self, s: &Sheet, rid: bool) -> Result<String, String> {
        self.view_with(s, rid, false, &[])
    }

    /// `errs`: cast columns also carry `err_col(c)`, true where the cast failed.
    /// `keep`: hidden columns to keep ([`Sheet::view_plan_keeping`]).
    fn view_with(
        &mut self,
        s: &Sheet,
        rid: bool,
        errs: bool,
        keep: &[String],
    ) -> Result<String, String> {
        match self.lang {
            Lang::Py => self.py_view(s, rid, errs, keep),
            Lang::Sql => {
                let q = self.view_query(s, rid, errs, keep)?;
                Ok(self.bind(q))
            }
        }
    }

    /// Source + plan steps, named.
    fn base(&mut self, s: &Sheet) -> Result<String, String> {
        let src = match &s.state.lineage {
            // its first edit copied its rows into memory (S-45 A)
            Some(_) if s.state.memory_base.is_some() => {
                return Err(format!(
                    "export: {:?} was edited; :save it and export the file",
                    s.name
                ));
            }
            Some(l) => self.derive(l)?,
            None => self.source(s)?,
        };
        match self.lang {
            Lang::Py => {
                let t = self.bind(src);
                if carries_rid(s) {
                    self.py(format!(
                        "{t} = {t}.with_row_index(\"__rid\").with_columns(pl.col(\"__rid\").cast(pl.UInt64))"
                    ));
                }
                let added = added_rows(s);
                if !added.is_empty() {
                    let frames: Vec<String> = added
                        .iter()
                        .map(|(ids, pos, cols)| {
                            let mut data = vec![
                                format!("\"__rid\": pl.Series({ids:?}, dtype=pl.UInt64)"),
                                format!("\"__pos\": pl.Series({pos:?}, dtype=pl.Float64)"),
                            ];
                            let mut conv = Vec::new();
                            for (name, dtype, texts) in cols {
                                let vals: Vec<String> = texts
                                    .iter()
                                    .map(|v| v.as_deref().map_or("None".into(), py_str))
                                    .collect();
                                data.push(format!(
                                    "{}: pl.Series([{}], dtype=pl.Utf8)",
                                    py_str(name),
                                    vals.join(", ")
                                ));
                                let c = format!("pl.col({})", py_str(name));
                                conv.push(format!(
                                    "{}.alias({})",
                                    py_from_text(&c, dtype),
                                    py_str(name)
                                ));
                            }
                            let conv = if conv.is_empty() {
                                String::new()
                            } else {
                                format!(".with_columns({})", conv.join(", "))
                            };
                            format!("pl.DataFrame({{{}}}).lazy(){conv}", data.join(", "))
                        })
                        .collect();
                    self.py(format!(
                        "{t} = pl.concat([{t}.with_columns(pl.col(\"__rid\").cast(pl.Float64).alias(\"__pos\")), {}], how=\"diagonal_relaxed\")\
                         .sort(\"__pos\", maintain_order=True).drop(\"__pos\")",
                        frames.join(", ")
                    ));
                }
                let deleted = s.deleted_rids();
                if !deleted.is_empty() {
                    self.py(format!("{t} = {t}.filter(~pl.col(\"__rid\").is_in({deleted:?}))"));
                }
                for step in steps(s) {
                    let line = py_step(&t, step);
                    self.py(line);
                }
                Ok(t)
            }
            Lang::Sql => {
                let mut q = src;
                if carries_rid(s) {
                    q = format!(
                        "SELECT *, CAST(row_number() OVER () - 1 AS UBIGINT) AS __rid FROM ({q})"
                    );
                }
                let mut unions = Vec::new();
                for (ids, pos, cols) in added_rows(s) {
                    let names: Vec<String> = ["__rid".to_string(), "__pos".into()]
                        .into_iter()
                        .chain(cols.iter().map(|(n, _, _)| q_ident(n)))
                        .collect();
                    let rows: Vec<String> = (0..ids.len())
                        .map(|i| {
                            let vals: Vec<String> = [
                                format!("CAST({} AS UBIGINT)", ids[i]),
                                format!("CAST({:?} AS DOUBLE)", pos[i]),
                            ]
                            .into_iter()
                            .chain(cols.iter().map(|(_, dt, texts)| {
                                let v = texts[i].as_deref().map_or("NULL".into(), q_str);
                                format!("TRY_CAST({v} AS {})", sql_dtype(dt))
                            }))
                            .collect();
                            format!("({})", vals.join(", "))
                        })
                        .collect();
                    unions.push(format!(
                        " UNION ALL BY NAME SELECT * FROM (VALUES {}) AS __a({})",
                        rows.join(", "),
                        names.join(", ")
                    ));
                }
                if !unions.is_empty() {
                    q = format!(
                        "SELECT * EXCLUDE (__pos) FROM (SELECT *, CAST(__rid AS DOUBLE) AS __pos FROM ({q}){} ORDER BY __pos)",
                        unions.concat()
                    );
                }
                let deleted = s.deleted_rids();
                if !deleted.is_empty() {
                    let ids: Vec<String> = deleted.iter().map(u64::to_string).collect();
                    q = format!("SELECT * FROM ({q}) WHERE __rid NOT IN ({})", ids.join(", "));
                }
                let schemas = s.step_schemas().map_err(|e| e.to_string())?;
                for (step, schema) in s.state.steps.iter().zip(&schemas) {
                    if !matches!(step, PlanStep::DeleteRows { .. } | PlanStep::AddRows { .. }) {
                        q = sql_step(q, step, schema);
                    }
                }
                Ok(self.bind(q))
            }
        }
    }
}

fn columns(s: &Sheet) -> Result<Vec<(String, DataType)>, String> {
    let schema = s.view_plan().collect_schema().map_err(|e| e.to_string())?;
    Ok(schema.iter().map(|(n, d)| (n.to_string(), d.clone())).collect())
}

/// The steps that rebuild the base. Added rows join the source first, and
/// deleted rows leave before the steps run, as in `Sheet::rebuild_plan`.
fn steps(s: &Sheet) -> impl Iterator<Item = &PlanStep> {
    s.state
        .steps
        .iter()
        .filter(|s| !matches!(s, PlanStep::DeleteRows { .. } | PlanStep::AddRows { .. }))
}

/// Edits address rows by id, so their scripts carry `__rid` from the source
/// on (`Sheet` row ids: source positions, then added rows').
fn carries_rid(s: &Sheet) -> bool {
    s.state.steps.iter().any(PlanStep::is_edit)
}

/// One `AddRows` step: ids, positions, (base column, type, value texts).
type Added = (Vec<u64>, Vec<f64>, Vec<(String, DataType, Vec<Option<String>>)>);

/// `AddRows` rows: (id, position, column → value texts), base column names.
fn added_rows(s: &Sheet) -> Vec<Added> {
    let mut out = Vec::new();
    for step in &s.state.steps {
        let PlanStep::AddRows { rows } = step else {
            continue;
        };
        let ids = crate::sheet::rid_values(rows).unwrap_or_default();
        let pos: Vec<f64> = rows
            .column(crate::sheet::POS)
            .ok()
            .and_then(|c| c.f64().ok().map(|a| a.into_no_null_iter().collect()))
            .unwrap_or_default();
        let cols = rows
            .columns()
            .iter()
            .filter(|c| c.name() != crate::sheet::ROW_ID && c.name() != crate::sheet::POS)
            .map(|c| {
                let texts = crate::sheet::column_texts(c).unwrap_or_default();
                (c.name().to_string(), c.dtype().clone(), texts)
            })
            .collect();
        out.push((ids, pos, cols));
    }
    out
}

/// The app's Polars replaces a pattern with no ASCII punctuation as plain
/// text, and inserts the replacement as is: `$1` stays `$1`. Python Polars
/// and DuckDB expand it, so the exports say it.
fn literal_replace(pattern: &str) -> bool {
    !pattern.chars().any(|c| c.is_ascii_punctuation())
}

/// A Rust-regex replacement (`$1`, `${1}`, `$name`, `$$`) in RE2 syntax
/// (`\\1`) for `pattern`. Rust inserts nothing for a group the pattern doesn't
/// have; RE2 refuses it, so it is left out. A `$` before no name is a `$`.
fn re2_replacement(pattern: &str, r: &str) -> String {
    let re = regex::Regex::new(pattern).ok();
    let group = |name: &str| {
        let re = re.as_ref()?;
        match name.parse::<usize>() {
            Ok(n) => (n < re.captures_len()).then_some(n),
            Err(_) => re.capture_names().position(|n| n == Some(name)),
        }
    };
    let mut out = String::new();
    let mut rest = r;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => out.push_str("\\\\"),
            '$' if rest.starts_with('$') => {
                rest = &rest[1..];
                out.push('$');
            }
            '$' => {
                let word = |s: &str| {
                    s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(s.len())
                };
                let (name, len) = match rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
                    Some((name, _)) => (name, name.len() + 2),
                    None => (&rest[..word(rest)], word(rest)),
                };
                if len == 0 {
                    out.push('$');
                } else if let Some(n) = group(name) {
                    out += &format!("\\{n}");
                }
                rest = &rest[len..];
            }
            c => out.push(c),
        }
    }
    out
}

/// A Rust regex for DuckDB's RE2, where `\w`, `\d` and `\s` know only ASCII:
/// they become Unicode classes. RE2 has no Unicode `\b`, and can't negate a
/// class inside `[…]`: `\b`, `\B` and a `\W` or `\S` in brackets stay ASCII.
fn re2_pattern(p: &str) -> String {
    const WORD: &str = "\\p{L}\\p{M}\\p{Nd}\\p{Nl}\\p{Pc}\\x{200c}\\x{200d}";
    const SPACE: &str = "\\t\\n\\v\\f\\r\\x{85}\\p{Z}";
    let mut out = String::new();
    let mut in_class = false;
    let mut it = p.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            in_class = match c {
                '[' => true,
                ']' => false,
                _ => in_class,
            };
            out.push(c);
            continue;
        }
        match (it.next(), in_class) {
            (Some('d'), _) => out += "\\p{Nd}",
            (Some('D'), _) => out += "\\P{Nd}",
            (Some('w'), true) => out += WORD,
            (Some('s'), true) => out += SPACE,
            (Some('w'), false) => out += &format!("[{WORD}]"),
            (Some('s'), false) => out += &format!("[{SPACE}]"),
            (Some('W'), false) => out += &format!("[^{WORD}]"),
            (Some('S'), false) => out += &format!("[^{SPACE}]"),
            (next, _) => {
                out.push('\\');
                out.extend(next);
            }
        }
    }
    out
}

/// A `Lookup` table as key texts and value texts (null = None).
fn lookup_lists(table: &DataFrame) -> (Vec<String>, Vec<Option<String>>, DataType) {
    let texts = |c: &str| table.column(c).and_then(crate::sheet::column_texts).unwrap_or_default();
    let keys = texts(LOOKUP_KEY).into_iter().map(Option::unwrap_or_default).collect();
    let dtype = table.column(LOOKUP_VALUE).map_or(DataType::String, |c| c.dtype().clone());
    (keys, texts(LOOKUP_VALUE), dtype)
}

/// A `SetCells` patch as row ids and value texts (null = None).
fn patch_lists(patch: &DataFrame) -> (Vec<u64>, Vec<Option<String>>) {
    let rids = crate::sheet::rid_values(patch).unwrap_or_default();
    let vals = patch.column(crate::sheet::PATCH_VAL);
    let vals = vals.and_then(crate::sheet::column_texts).unwrap_or_default();
    (rids, vals)
}

/// `c`'s type in `s`'s typed view, hidden columns too.
fn typed_type(s: &Sheet, c: &str) -> DataType {
    let schema = s.sorted_plan_with(false, false).collect_schema();
    schema.ok().and_then(|s| s.get(c).cloned()).unwrap_or(DataType::String)
}

/// `c`'s type in `s`'s base plan (before the view's casts).
fn src_type(s: &Sheet, c: &str) -> Option<DataType> {
    s.plan.clone().collect_schema().ok()?.get(c).cloned()
}

/// A CSV's columns as vdrs read them. A tail's can change after opening; its
/// rows know them.
fn csv_columns(s: &Sheet) -> Result<std::sync::Arc<polars::prelude::Schema>, String> {
    match &s.state.tail {
        Some(live) => Ok(live.lock().rows().map_err(|e| e.to_string())?.schema().clone()),
        None => s.source.lazy.clone().collect_schema().map_err(|e| e.to_string()),
    }
}

/// xlsx / sqlite columns as vdrs typed them (S-24 R3): numbers, booleans and
/// dates when every cell agreed, else text. A blank xlsx text cell is empty; a
/// SQLite NULL stays null.
fn source_casts(s: &Sheet, py: bool) -> Result<String, String> {
    let schema = s.source.lazy.clone().collect_schema().map_err(|e| e.to_string())?;
    let blanks = s.source.kind == SourceKind::Xlsx;
    let casts: Vec<String> = schema
        .iter()
        .map(|(n, d)| match (py, d) {
            (true, DataType::String) if blanks => {
                format!("pl.col({c}).cast(pl.Utf8).fill_null(\"\").alias({c})", c = py_str(n))
            }
            (true, d) => format!("pl.col({c}).cast({}).alias({c})", py_dtype(d), c = py_str(n)),
            (false, DataType::String) if blanks => {
                format!("coalesce(CAST({c} AS VARCHAR), '') AS {c}", c = q_ident(n))
            }
            (false, d) => format!("CAST({c} AS {}) AS {c}", sql_dtype(d), c = q_ident(n)),
        })
        .collect();
    Ok(casts.join(", "))
}

/// CSV columns whose type a script must name: dates (only ISO loads as one)
/// and text (`082053` stays text; `reader::csv`).
fn csv_dates(s: &Sheet) -> Result<Vec<(String, DataType)>, String> {
    Ok(csv_columns(s)?
        .iter()
        .filter(|(_, d)| crate::reader::is_date(d) || **d == DataType::String)
        .map(|(n, d)| (n.to_string(), d.clone()))
        .collect())
}

/// The same type as DuckDB `from_json`'s structure (JSON text).
fn json_structure(dt: &DataType) -> String {
    let text = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
                c => out.push(c),
            }
        }
        out + "\""
    };
    match dt {
        DataType::Struct(fs) => {
            let fs: Vec<String> = fs
                .iter()
                .map(|f| format!("{}: {}", text(&f.name), json_structure(f.dtype())))
                .collect();
            format!("{{{}}}", fs.join(", "))
        }
        DataType::List(inner) => format!("[{}]", json_structure(inner)),
        DataType::Null => text("VARCHAR"),
        d => text(&sql_dtype(d)),
    }
}

/// The projection `view_plan_keeping` applies, or None when it's "all
/// columns, as is".
fn visible_columns(sheet: &Sheet, keep: &[String]) -> Result<Option<Vec<String>>, String> {
    let v = &sheet.view;
    if v.hidden.is_empty() && v.keys.is_empty() && v.order.is_empty() {
        return Ok(None);
    }
    let names = |mut p: polars::prelude::LazyFrame| {
        crate::sheet::column_names(&mut p).map_err(|e| e.to_string())
    };
    let shown = names(sheet.view_plan_keeping(false, keep))?;
    // keys already first, nothing hidden: no select
    Ok((shown != names(sheet.plan.clone())?).then_some(shown))
}

/// `schema.table` of a duckdb part as SQL; an `:exec-sql` result has no table.
fn duckdb_table(part: Option<&str>) -> Result<String, String> {
    let part = part.ok_or("export: an :exec-sql result can't be re-read")?;
    let (schema, table) = part.split_once('.').unwrap_or(("main", part));
    Ok(format!("{}.{}", q_ident(schema), q_ident(table)))
}

/// A number fmtstr a sheet kept; it parsed when set.
fn num_fmt(f: &str) -> Result<crate::numfmt::NumFmt, String> {
    crate::numfmt::NumFmt::parse(f)
}

#[cfg(test)]
mod tests;
