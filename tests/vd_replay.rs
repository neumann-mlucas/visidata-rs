#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers fail the test by panicking; allow, not expect: clippy 1.100 treats tests/ as test code and no longer fires here"
)]
//! S-14 — Golden corpus replay harness.
//!
//! Walks `$VDRS_VISIDATA/tests/*.vd{,j,x}`, translates each cmdlog longname into a
//! sheet-level operation, materializes, and diffs the TSV against the paired
//! golden at `$VDRS_VISIDATA/tests/golden/<stem>.tsv`.
//!
//! Semantics (see S-14 §Shape):
//!   PASS         — longname-covered, output matches golden byte-for-byte post-normalize.
//!   FAIL         — longname-covered, output differs → test fails.
//!   SKIP         — a longname in the cmdlog is unimplemented → not a failure, bucketed.
//!   UNTESTABLE   — a step replay can't run (a Python payload with no SQL in `PY_SQL`, or a
//!                  longname out of scope) → not a failure, bucketed.
//!   QUARANTINED  — stem listed in `tests/vd_replay/quarantine.txt`.
//!   NO_GOLDEN    — cmdlog has no paired golden (interactive-only features, side-effects).
//!
//! The driver is sheet-level but serializes through `Sheet::view_plan`, the
//! app's own query. Key-by-key behaviour is `src/app/golden.rs`'s job.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use polars::prelude::*;
use visidata_rs::duckdb;
use visidata_rs::reader::{self, LoadedSource, SourceKind};
use visidata_rs::sheet::{Derivation, Origin, PlanStep, Sheet, SheetId, SortKey, SortOrder};
use visidata_rs::shell::{KillOnDrop, Template};

/// Raise when coverage grows; never lower without saying why. 113 to 112:
/// `invalid_unicode_sqlite` passed only because the replay ignored the
/// `encoding` option that the file sets.
const MIN_PASS: usize = 122;

#[derive(Debug, Clone, Default)]
struct CmdlogRow {
    sheet: String,
    col: String,
    /// `.vdj` `"col": 1` is a visible-column index (a string is a name).
    col_index: Option<usize>,
    row: String,
    longname: String,
    input: String,
    /// VisiData's cmdlog keystrokes column. Parsed for completeness; the harness
    /// routes on `longname` and never dispatches by keystroke.
    #[allow(dead_code)]
    keystrokes: String,
}

fn parse_vd(path: &Path) -> anyhow::Result<Vec<CmdlogRow>> {
    let text = fs::read_to_string(path)?;
    let mut rows = Vec::new();
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Ok(rows);
    };
    let cols: Vec<&str> = header.split('\t').collect();
    let idx = |name: &str| cols.iter().position(|c| *c == name);
    let (si, ci, ri, li, ii, ki) =
        (idx("sheet"), idx("col"), idx("row"), idx("longname"), idx("input"), idx("keystrokes"));
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let get = |i: Option<usize>| -> String {
            i.and_then(|j| f.get(j)).map_or("", |s| *s).to_string()
        };
        rows.push(CmdlogRow {
            sheet: get(si),
            col: get(ci),
            col_index: None,
            row: get(ri),
            longname: get(li),
            input: get(ii),
            keystrokes: get(ki),
        });
    }
    Ok(rows)
}

fn parse_vdj(path: &Path) -> anyhow::Result<Vec<CmdlogRow>> {
    let text = fs::read_to_string(path)?;
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with("#!") {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)?;
        // `row` may be a number (`"row": 1`); null / missing = "".
        let col_index = v.get("col").and_then(|c| c.as_u64()).map(|i| i as usize);
        let get = |k: &str| match v.get(k) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        rows.push(CmdlogRow {
            sheet: get("sheet"),
            col: if col_index.is_some() { String::new() } else { get("col") },
            col_index,
            row: get("row"),
            longname: get("longname"),
            input: get("input"),
            keystrokes: get("keystrokes"),
        });
    }
    Ok(rows)
}

/// VisiData's minimal `.vdx` script (`visidata/loaders/vdx.py`): one
/// `longname [input]` per line; `sheet`/`col`/`row X` lines position the next
/// command only; `option scope name value` → `set-option`; `#` comments.
/// Lines starting `{` or holding tabs are `.vdj`/`.vd` rows.
fn parse_vdx(path: &Path) -> anyhow::Result<Vec<CmdlogRow>> {
    let text = fs::read_to_string(path)?;
    let mut rows = Vec::new();
    let mut ctx = CmdlogRow::default();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('{') || line.contains('\t') {
            anyhow::bail!("embedded .vd/.vdj row: {line}");
        }
        let (longname, rest) = line.split_once(' ').unwrap_or((line, ""));
        match longname {
            "sheet" => ctx.sheet = rest.into(),
            "col" => ctx.col = rest.into(),
            "row" => ctx.row = rest.into(),
            "option" => {
                let mut p = rest.splitn(3, ' ');
                rows.push(CmdlogRow {
                    sheet: p.next().unwrap_or("global").into(),
                    row: p.next().unwrap_or("").into(),
                    longname: "set-option".into(),
                    input: p.next().unwrap_or("").into(),
                    ..Default::default()
                });
            }
            _ => rows.push(CmdlogRow {
                longname: longname.into(),
                input: rest.into(),
                ..std::mem::take(&mut ctx)
            }),
        }
    }
    Ok(rows)
}

/// A loaded sheet, its name, and driver-local column metadata.
struct SheetSlot {
    name: String,
    sheet: Sheet,
}

/// Multi-sheet replay driver (iteration 5). `loaded` grows as `open-file`
/// / `freq-col` / `pivot` / join create sheets; `current` indexes into it.
/// `meta_mode` is Some while a sheets-stack / columns-sheet meta view is active
/// — commands then target that mode (e.g. `select-row` picks a sheet by name)
/// rather than the underlying data sheet.
struct Replay {
    loaded: Vec<SheetSlot>,
    current: Option<usize>,
    /// VisiData's sheet stack (most recent last; `vd.sheets[:2]` = the last
    /// two): using a sheet moves it on top, `quit-sheet` takes it off.
    stack: Vec<usize>,
    /// Rows selected on the sheets stack: one sheet in VisiData, so they stay.
    stack_selected: Vec<String>,
    meta_mode: Option<MetaMode>,
    /// Resolution root for `open-file` paths. VisiData runs tests from the repo
    /// root, so inputs like `tests/sort-levels.tsv` resolve relative to there.
    root: PathBuf,
    next_id: SheetId,
    /// `set-option numeric_binning True`: `F` on a number bins ranges.
    numeric_binning: bool,
    /// `set-option postgres_schema s` (S-72): a bare table's schema.
    pg_schema: String,
    /// `set-option incr_base N` (S-41 E).
    incr_base: u64,
    /// `set-option filetype F`: the format later `open-file`s use (S-42 B).
    filetype: Option<SourceKind>,
    /// `set-option unfurl_empty` (S-42 C).
    unfurl_empty: bool,
    /// `set-option name_joiner` / `value_joiner` (S-46 B3).
    joiners: (String, String),
    /// `clipboard_paste_cmd`, which `open-syspaste` reads (`cat <file>` only).
    paste_cmd: Option<String>,
    /// VisiData's cursor row (slot, index), for the row commands of a `.vdx`
    /// line without a `row`: set by a numeric row, moved down by add-row.
    row_cursor: Option<(usize, usize)>,
    /// `set-option header N` for every sheet type (S-43 A).
    read: reader::ReadOpts,
    /// `.vdx` positions only the commands that need it; VisiData's cursor stays
    /// put in between. Per-sheet (col, row) fills empty fields when set.
    cursor: Option<HashMap<usize, (String, String)>>,
    /// `$VD_TESTTMP`: scratch for files a script saves and reopens.
    tmp: tempfile::TempDir,
    /// The register's cells (`copy-cell(s)`), for `paste-cell` / `setcol-clipboard`.
    clip: Option<Column>,
    /// The register's rows (`copy-row` / `copy-selected`), for `paste-*`.
    clip_rows: Option<DataFrame>,
}

enum MetaMode {
    /// VisiData `S` key — the "sheets stack" meta view listing all open sheets.
    /// `selected` holds names of sheets picked for a follow-up `join-sheets`.
    SheetsStack { selected: Vec<String> },
}

enum StepErr {
    /// `longname` not in the translator — bucket as a skip reason.
    MissingLongname(String),
    /// Translator ran but the operation failed; counts as skip-with-reason.
    Runtime(String),
    /// Longname encodes a Python expression / Python-syntax payload we can't
    /// natively evaluate in a Lua runtime, and [`PY_SQL`] has no SQL for it.
    /// A Python-compat eval layer is out of scope per direction §9.5.
    PythonExpr(String),
}

/// Longnames the replay can't run: their input is a Python expression
/// (`list(key2.strip())`, `range(1, 100)`; [`PY_SQL`] translates some) or Python itself, and vdrs
/// has no Python runtime (direction
/// §9.5; a Python subset is S-21 C, gated on evidence), or they unset VisiData
/// options. Planned features (editing/clipboard S-18, nested data S-22, column
/// aggregators S-25 P4) are not listed: they are SKIP (missing longname) until
/// they ship, so the triage shows them as real blockers.
fn is_direction_skip_longname(ln: &str) -> bool {
    matches!(
        ln,
        // (1) Python expression payloads
        "addcol-expr"
            | "setcol-expr"
            | "select-expr"
            | "unselect-expr"
            | "addcol-iter"
            | "setcol-fake" // random values from Python `faker`
            | "assert-expr"
            | "import-python"
            // Options
            | "unset-option"
    )
}

/// Python payloads of the expression longnames, as the SQL that vdrs's `=`,
/// `g=` and `z|` take, so a corpus file with one runs (S-73). The key is the
/// exact payload: one not listed stays UNTESTABLE. `{curcol}` is the cursor
/// column, quoted. The new column keeps the Python text as its name, as in
/// VisiData.
const PY_SQL: &[(&str, &str)] = &[
    ("qty*amt", "qty*amt"),
    ("Quantity > 4", "Quantity > 4"),
    ("Quantity > 1", "Quantity > 1"),
    ("episode", "episode"),
    ("Units", "Units"),
    ("Units + 1", "Units + 1"),
    ("amt*3", "amt*3"),
    ("amt*Decimal(\"1.1\")", "amt*1.1"),
    ("'$'", "'$'"),
    ("'one'", "'one'"),
    ("None", "NULL"),
    ("'Puerto Rico' in Location", "Location LIKE '%Puerto Rico%'"),
    ("'number' in Unit", "Unit LIKE '%number%'"),
    ("curcol.casefold()", "lower({curcol})"),
    ("curcol*2", "{curcol}*2"),
    ("curcol*4", "{curcol}*4"),
    ("sum(Units_window)", "array_sum(Units_window)"),
];

/// [`PY_SQL`]'s SQL for `py`, with `curcol` filled in.
fn py_sql(py: &str, curcol: &str) -> Option<String> {
    let (_, sql) = PY_SQL.iter().find(|(p, _)| *p == py)?;
    Some(sql.replace("{curcol}", &format!("\"{curcol}\"")))
}

impl Replay {
    fn new(root: PathBuf) -> Self {
        Self {
            loaded: Vec::new(),
            current: None,
            stack: Vec::new(),
            stack_selected: Vec::new(),
            meta_mode: None,
            root,
            next_id: 0,
            numeric_binning: false,
            pg_schema: "public".into(),
            incr_base: 1,
            filetype: None,
            unfurl_empty: false,
            joiners: ("_".into(), " ".into()),
            paste_cmd: None,
            row_cursor: None,
            read: reader::ReadOpts::default(),
            cursor: None,
            tmp: tempfile::tempdir().expect("scratch dir"),
            clip: None,
            clip_rows: None,
        }
    }

    /// A script path: `$VD_TESTTMP` → scratch, else relative to the repo root.
    /// A VisiData `-pg` case's URL on the test server: a URL without a host
    /// (`postgres:///vdtest/t`) takes `VDRS_PG_URL`'s user, password, host and
    /// port; a bare table gets `postgres_schema`. Without `VDRS_PG_URL` the
    /// case can't run.
    fn pg_url(&self, input: &str) -> Result<String, StepErr> {
        let server = std::env::var("VDRS_PG_URL").map_err(|_| {
            StepErr::Runtime("open-file: set VDRS_PG_URL (just test-servers)".into())
        })?;
        let auth = server.split_once("://").and_then(|(_, r)| r.split('/').next()).unwrap_or("");
        let rest = input.split_once(":///").map_or(input.to_string(), |(_, r)| r.to_string());
        let url = format!("postgres://{auth}/{rest}");
        let (db, part) = visidata_rs::pg::split_part(&url);
        Ok(match part {
            Some(p) if !p.contains('.') => format!("{db}:{}.{p}", self.pg_schema),
            Some(p) => format!("{db}:{p}"),
            None => db,
        })
    }

    fn path(&self, input: &str) -> PathBuf {
        let tmp = self.tmp.path().to_string_lossy();
        self.root.join(input.replace("$VD_TESTTMP", &tmp))
    }

    fn alloc(&mut self) -> SheetId {
        self.next_id += 1;
        self.next_id - 1
    }

    /// A file as the app opens it: a `.duckdb` file → its index.
    fn open_sheet(&mut self, loaded: LoadedSource) -> Sheet {
        let id = self.alloc();
        match loaded.kind {
            k if reader::is_index(k) => Sheet::parts_list(id, loaded, Vec::new()),
            _ => Sheet::from_source(id, loaded),
        }
    }

    /// `open-row` on a duckdb index: the row's table (`キname` or a row number).
    fn open_index_row(&mut self, row: &str) -> Result<(), StepErr> {
        self.freq_dive(Some(row), false)
    }

    /// `open-row` on a freq sheet (`row`), or `dive-selected` (`None`): the
    /// source rows with those rows' values, as `<CR>` / `g<CR>`.
    /// `except`: VisiData dive-except, the rows outside the picked bins.
    fn freq_dive(&mut self, row: Option<&str>, except: bool) -> Result<(), StepErr> {
        use StepErr::Runtime;
        let s = &self.current_slot()?.sheet;
        if let Origin::Freq { parent, columns } = s.origin.clone()
            && let [column] = columns.as_slice()
        {
            // the source rows with the cursor row's value (first column), as `<CR>`
            let vals = s
                .plan
                .clone()
                .select([nth(0).as_expr()])
                .collect()
                .map_err(|e| Runtime(e.to_string()))?;
            let vals = &vals.columns()[0];
            let rows: Vec<usize> = match row {
                // the freq sheet's row ids are its rows
                None => s.view.selected.iter().map(|r| r as usize).collect(),
                Some(row) => vec![
                    match row.strip_prefix('キ') {
                        Some(v) => (0..vals.len()).find(|&i| {
                            vals.get(i).is_ok_and(|a| a.str_value().trim_matches('"') == v)
                        }),
                        None => row.parse().ok(),
                    }
                    .ok_or_else(|| Runtime(format!("open-row: no row {row}")))?,
                ],
            };
            let mut picked = Vec::new();
            for i in rows {
                let v = vals.get(i).map_err(|e| Runtime(e.to_string()))?;
                picked.push((!v.is_null()).then(|| visidata_rs::sheet::any_text(&v)));
            }
            let p = self
                .loaded
                .iter()
                .find(|l| l.sheet.id == parent)
                .ok_or_else(|| Runtime("open-row: freq parent gone".into()))?;
            let sheet = Sheet::rows_with_values(
                &p.sheet,
                self.next_id,
                column,
                visidata_rs::sheet::DiveKey::Value,
                picked,
                except,
            );
            self.next_id += 1;
            let name = format!(
                "{}_{}",
                self.current_slot()?.name,
                row.map_or("selected", |r| r.trim_start_matches('キ'))
            );
            self.push_sheet(name, sheet);
            return Ok(());
        }
        let Some(row) = row else {
            return Err(Runtime("dive-selected: not a freq sheet".into()));
        };
        let Origin::Parts { path, kind } = s.origin.clone() else {
            // xlsx/sqlite open their first part directly; `キname` or a row
            // number on VisiData's part list names another
            let Some(path) = s.source.path.clone() else {
                return Ok(());
            };
            if !matches!(s.kind, SourceKind::Sqlite | SourceKind::Xlsx) {
                return Ok(());
            }
            let name = match (row.strip_prefix('キ'), row.parse::<usize>()) {
                (Some(n), _) => n.to_string(),
                (None, Ok(i)) => {
                    let parts =
                        reader::list_parts(&path, s.kind).map_err(|e| Runtime(e.to_string()))?;
                    let Some(n) = parts.get(i) else {
                        return Err(Runtime(format!("open-row: no row {row}")));
                    };
                    n.clone()
                }
                _ => return Ok(()),
            };
            let name = name.as_str();
            let loaded = reader::open_part_with(&path, s.kind, name, &s.source.read)
                .map_err(|e| Runtime(e.to_string()))?;
            let sheet = Sheet::from_source(self.alloc(), loaded);
            let name = format!("{}_{name}", self.current_slot()?.name); // VisiData's name
            self.push_sheet(name, sheet);
            return Ok(());
        };
        let df = s.view_plan().collect().map_err(|e| Runtime(e.to_string()))?;
        let text = |c: &str, i: usize| -> Option<String> {
            Some(df.column(c).ok()?.get(i).ok()?.get_str()?.to_string())
        };
        // a zip's rows are keyed by `directory,filename`
        let key = |i: usize| match kind {
            SourceKind::Zip => Some(format!("{},{}", text("directory", i)?, text("filename", i)?)),
            _ => text("name", i),
        };
        let i = match row.strip_prefix('キ') {
            Some(name) => (0..df.height()).find(|&i| key(i).as_deref() == Some(name)),
            None if row.is_empty() => Some(0), // the cursor row: no cursor moves here
            None => row.parse().ok(),
        }
        .ok_or_else(|| Runtime(format!("open-row: no row {row}")))?;
        if kind == SourceKind::Zip {
            let (dir, file) = (text("directory", i), text("filename", i));
            let (Some(dir), Some(file)) = (dir, file) else {
                return Err(Runtime(format!("open-row: no row {row}")));
            };
            let loaded = reader::open_part(&path, kind, &reader::member_name(&dir, &file))
                .map_err(|e| Runtime(e.to_string()))?;
            let sheet = Sheet::from_source(self.alloc(), loaded);
            let name =
                Path::new(&file).file_stem().map_or(file.clone(), |s| s.to_string_lossy().into());
            self.push_sheet(name, sheet);
            return Ok(());
        }
        let name = text("name", i).ok_or_else(|| Runtime(format!("open-row: no row {row}")))?;
        if kind == SourceKind::Html {
            let loaded =
                reader::open_part(&path, kind, &name).map_err(|e| Runtime(e.to_string()))?;
            let sheet = Sheet::from_source(self.alloc(), loaded);
            self.push_sheet(name, sheet);
            return Ok(());
        }
        let schema = text("schema_name", i).unwrap_or_else(|| "main".into());
        let loaded = reader::open_part(&path, kind, &format!("{schema}.{name}"))
            .map_err(|e| Runtime(e.to_string()))?;
        let sheet = Sheet::from_source(self.alloc(), loaded);
        self.push_sheet(name, sheet);
        Ok(())
    }

    /// Reread every open index of `db` (after `exec-sql` / `save-sheet`).
    fn refresh_index(&mut self, db: &Path) -> Result<(), StepErr> {
        let index = duckdb::index(db).map_err(StepErr::Runtime)?;
        for slot in &mut self.loaded {
            if matches!(&slot.sheet.origin, Origin::Parts { path, kind: SourceKind::Duckdb } if path == db)
            {
                slot.sheet.plan = index.clone().lazy();
            }
        }
        Ok(())
    }

    /// A row command's row where the log gives none: VisiData's cursor,
    /// clamped to the rows left (it stays put when the row under it goes).
    /// Also moves the cursor as the command does.
    fn cursor_row(&mut self, r: &CmdlogRow) -> Option<String> {
        let rowish = matches!(
            r.longname.as_str(),
            "edit-cell" | "delete-row" | "add-row" | "add-rows" | "paste-after" | "paste-before"
        );
        let cur = self.current?;
        let at = match (r.row.parse::<usize>(), self.row_cursor) {
            (Ok(i), _) => Some(i),
            (Err(_), Some((slot, i))) if rowish && r.row.is_empty() && slot == cur => {
                let n = self.loaded[cur].sheet.view_rids().map_or(0, |v| v.len());
                Some(i.min(n.saturating_sub(1)))
            }
            _ => None,
        };
        let i = at?;
        let down = matches!(r.longname.as_str(), "add-row" | "add-rows");
        self.row_cursor = Some((cur, i + usize::from(down)));
        (r.row.is_empty()).then(|| i.to_string())
    }

    fn set_current(&mut self, new: usize) {
        self.stack.retain(|&i| i != new);
        self.stack.push(new);
        self.current = Some(new);
    }

    fn current_slot(&self) -> Result<&SheetSlot, StepErr> {
        self.current
            .and_then(|i| self.loaded.get(i))
            .ok_or_else(|| StepErr::Runtime("no active sheet".into()))
    }

    fn current_slot_mut(&mut self) -> Result<&mut SheetSlot, StepErr> {
        self.current
            .and_then(|i| self.loaded.get_mut(i))
            .ok_or_else(|| StepErr::Runtime("no active sheet".into()))
    }

    fn push_sheet(&mut self, name: String, sheet: Sheet) {
        self.loaded.push(SheetSlot { name, sheet });
        self.set_current(self.loaded.len() - 1);
        self.meta_mode = None;
    }

    fn find_sheet_by_name(&self, name: &str) -> Option<usize> {
        self.loaded.iter().rposition(|s| s.name == name)
    }

    /// On a columns sheet: the commands that write to the sheets it lists
    /// (`App::columns_dispatch`). `None`: not one of them.
    fn columns_step(&mut self, r: &CmdlogRow) -> Option<Result<(), StepErr>> {
        let slot = self.current?;
        let Origin::Columns { cols } = &self.loaded[slot].sheet.origin else {
            return None;
        };
        let cols = cols.clone();
        let rt = StepErr::Runtime;
        // `キsheet,name` (`gC`), `キname`, or a row number
        let row = |key: &str| -> Result<usize, StepErr> {
            let k = key.strip_prefix('キ').unwrap_or(key);
            let sheet_of = |id: SheetId| {
                self.loaded.iter().find(|l| l.sheet.id == id).map(|l| l.name.as_str())
            };
            let hit = cols.iter().position(|(id, n)| match k.split_once(',') {
                Some((s, c)) if c == n => sheet_of(*id) == Some(s),
                _ => n == k,
            });
            hit.or_else(|| k.parse().ok().filter(|i| *i < cols.len()))
                .ok_or_else(|| rt(format!("columns sheet: no row {key}")))
        };
        let selected = || -> Vec<usize> {
            self.loaded[slot].sheet.view.selected.iter().map(|r| r as usize).collect()
        };
        let (rows, op): (Vec<usize>, &str) = match r.longname.as_str() {
            "select-row" | "unselect-row" | "stoggle-row" => {
                let i = match row(&r.row) {
                    Ok(i) => i as u64,
                    Err(e) => return Some(Err(e)),
                };
                let sel = Arc::make_mut(&mut self.loaded[slot].sheet.view.selected);
                match r.longname.as_str() {
                    "select-row" => {
                        sel.insert(i);
                    }
                    "unselect-row" => {
                        sel.remove(&i);
                    }
                    _ if !sel.remove(&i) => {
                        sel.insert(i);
                    }
                    _ => {}
                }
                return Some(Ok(()));
            }
            "sort-asc" | "sort-desc" => {
                // VisiData: the source's columns take the sorted row order
                let order = if r.longname == "sort-asc" { SortOrder::Asc } else { SortOrder::Desc };
                if let Err(e) = self.push_sort(&r.col, order, false) {
                    return Some(Err(e));
                }
                let rids = match self.loaded[slot].sheet.view_order_rids() {
                    Ok(rids) => rids,
                    Err(e) => return Some(Err(rt(e))),
                };
                for (id, c) in rids.iter().filter_map(|&i| cols.get(i as usize).cloned()) {
                    if let Some(t) = self.loaded.iter_mut().find(|l| l.sheet.id == id)
                        && !t.sheet.view.keys.contains(&c)
                    {
                        t.sheet.view.order.retain(|o| *o != c);
                        t.sheet.view.order.push(c);
                    }
                }
                return Some(Ok(()));
            }
            "select-rows" => {
                self.loaded[slot].sheet.view.selected = Arc::new((0..cols.len() as u64).collect());
                return Some(Ok(()));
            }
            // `&` on the columns sheet (S-101): the sheets of the selected
            // columns, joined on their key columns
            "join-sheets-cols" => {
                let picked: Vec<SheetId> = selected().iter().map(|&i| cols[i].0).collect();
                let selected = (self.loaded.iter())
                    .filter(|l| picked.contains(&l.sheet.id))
                    .map(|l| l.name.clone())
                    .collect();
                self.meta_mode = Some(MetaMode::SheetsStack { selected });
                return Some(self.join_sheets(&r.input, false));
            }
            // VisiData join-cols: before the cursor row's column. `s` moved
            // the cursor down from the logged row, or (no row logged, `.vd`)
            // from the last selected row.
            "join-cols" => {
                let picked: Vec<(SheetId, String)> =
                    selected().iter().map(|&i| cols[i].clone()).collect();
                let Some((id, _)) = picked.first().cloned() else {
                    return Some(Err(rt("join-cols: no rows selected".into())));
                };
                let anchor = row(&r.row).ok().or_else(|| selected().into_iter().max());
                let after = anchor.map(|i| cols[i].1.clone());
                let names: Vec<&str> = picked.iter().map(|(_, c)| c.as_str()).collect();
                let joiners = (self.joiners.0.clone(), self.joiners.1.clone());
                let Some(t) = self.loaded.iter_mut().find(|l| l.sheet.id == id) else {
                    return Some(Err(rt("columns sheet: that sheet is gone".into())));
                };
                if let Err(e) =
                    t.sheet.join_cols(&names, (&joiners.0, &joiners.1), after.as_deref())
                {
                    return Some(Err(rt(e)));
                }
                (Vec::new(), "rebuild")
            }
            "key-selected" => (selected(), "key"),
            "key-off-selected" => (selected(), "unkey"),
            "hide-selected" => (selected(), "hide"),
            l if l.starts_with("type-") && l.ends_with("-selected") => (selected(), l),
            "delete-row" => (vec![row(&r.row).ok()?], "hide"),
            "aggregate-cols" => {
                let mut rows = selected();
                if rows.is_empty() {
                    // VisiData: the source's visible non-key columns
                    rows = (0..cols.len())
                        .filter(|&i| {
                            let (id, c) = &cols[i];
                            self.loaded.iter().any(|l| {
                                l.sheet.id == *id
                                    && !l.sheet.view.hidden.contains(c)
                                    && !l.sheet.view.keys.contains(c)
                            })
                        })
                        .collect();
                }
                (rows, "aggregate")
            }
            "edit-cell"
                if matches!(
                    r.col.as_str(),
                    "name" | "width" | "type" | "aggregators" | "fmtstr"
                ) =>
            {
                (vec![row(&r.row).ok()?], "edit")
            }
            "setcol-input" if matches!(r.col.as_str(), "width" | "type") => (selected(), "edit"),
            _ => return None,
        };
        for i in rows {
            let (id, c) = cols[i].clone();
            let Some(t) = self.loaded.iter_mut().find(|l| l.sheet.id == id) else {
                return Some(Err(rt("columns sheet: that sheet is gone".into())));
            };
            let s = &mut t.sheet;
            let res = match (op, r.col.as_str()) {
                ("key", _) if !s.view.keys.contains(&c) => {
                    s.view.keys.push(c);
                    Ok(())
                }
                ("key", _) => Ok(()),
                ("unkey", _) => {
                    s.view.keys.retain(|k| *k != c);
                    Ok(())
                }
                ("hide", _) => {
                    s.view.hidden.insert(c);
                    Ok(())
                }
                ("aggregate", _) => s.add_aggregators(&c, &r.input),
                ("edit", "aggregators") => s.set_aggregators(&c, &r.input),
                ("edit", "fmtstr") => s.set_fmtstr(&c, &r.input).map(|_| ()),
                ("edit", "name") => s.rename_col(&c, &r.input),
                ("edit", "width") if r.input.trim() == "0" => {
                    s.view.hidden.insert(c);
                    Ok(())
                }
                ("edit", "width") => {
                    s.view.hidden.remove(&c);
                    Ok(())
                }
                ("edit", _) => s.cast_column(&c, &r.input),
                (l, _) => {
                    let ty = l.trim_start_matches("type-").trim_end_matches("-selected");
                    let ty = if ty == "string" { "str" } else { ty };
                    s.cast_column(&c, ty)
                }
            };
            if let Err(e) = res {
                return Some(Err(rt(e)));
            }
        }
        // rebuild from the sheets it lists, selection kept
        let mut ids: Vec<SheetId> = cols.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        let sheets: Vec<&Sheet> = ids
            .iter()
            .filter_map(|id| self.loaded.iter().find(|l| l.sheet.id == *id).map(|l| &l.sheet))
            .collect();
        let id = self.loaded[slot].sheet.id;
        let mut new = match self.loaded[slot].name == "all_columns" {
            true => Sheet::columns_all(&sheets, id),
            false => Sheet::columns_of(sheets[0], id),
        };
        new.view.selected = self.loaded[slot].sheet.view.selected.clone();
        self.loaded[slot].sheet = new;
        Some(Ok(()))
    }

    fn step(&mut self, r: &CmdlogRow) -> Result<(), StepErr> {
        use StepErr::*;
        let translated = r.longname.ends_with("-expr") && py_sql(&r.input, "").is_some();
        if is_direction_skip_longname(&r.longname) && !translated {
            return Err(PythonExpr(r.longname.clone()));
        }
        // Honor cmdlog's `sheet` field: switch current to the named sheet so
        // commands land on the right one in multi-sheet workflows. `sheets`
        // is the meta-view's own name — don't switch to it.
        if !r.sheet.is_empty()
            && r.sheet != "sheets"
            && let Some(i) = self.find_sheet_by_name(&r.sheet)
        {
            self.set_current(i);
        }
        let indexed;
        let r = match r.col_index {
            Some(i) => {
                let schema = self.current_slot()?.sheet.view_plan().collect_schema();
                let name = schema.ok().and_then(|s| s.get_at_index(i).map(|(n, _)| n.to_string()));
                // out of range (e.g. a sheet not modelled yet): the cursor column
                let name = name.unwrap_or_default();
                indexed = CmdlogRow { col: name, col_index: None, ..r.clone() };
                &indexed
            }
            None => r,
        };
        let cursored;
        let r = match self.cursor_row(r) {
            Some(row) => {
                cursored = CmdlogRow { row, ..r.clone() };
                &cursored
            }
            None => r,
        };
        // VisiData's `Date_re[0]` (a captured list's item) is vdrs's struct
        // field `Date_re.0` (S-31)
        let renamed;
        let r = match r.col.strip_suffix(']').and_then(|c| c.rsplit_once('[')) {
            Some((base, i)) if i.parse::<usize>().is_ok() => {
                let field = format!("{base}.{i}");
                let has =
                    |s: &Sheet| s.view_plan().collect_schema().is_ok_and(|s| s.contains(&field));
                match self.current_slot().is_ok_and(|s| has(&s.sheet)) {
                    true => {
                        renamed = CmdlogRow { col: field, ..r.clone() };
                        &renamed
                    }
                    false => r,
                }
            }
            _ => r,
        };
        let filled;
        // A sheet's cursor starts on its first column.
        let first_col = self.current_slot().ok().and_then(|s| {
            let schema = s.sheet.view_plan().collect_schema().ok()?;
            schema.iter_names().next().map(|n| n.to_string())
        });
        let r = match (&mut self.cursor, self.current) {
            (Some(cursor), Some(cur)) => {
                let (col, row) = cursor
                    .entry(cur)
                    .or_insert_with(|| (first_col.unwrap_or_default(), String::new()));
                let mut f = r.clone();
                for (field, pos) in [(&mut f.col, col), (&mut f.row, row)] {
                    if field.is_empty() {
                        field.clone_from(pos);
                    } else {
                        pos.clone_from(field);
                    }
                }
                filled = f;
                &filled
            }
            _ => r,
        };
        // a command on `sheets` after `gC` there: the sheets list is on top again
        if r.sheet == "sheets" && self.meta_mode.is_none() {
            self.meta_mode =
                Some(MetaMode::SheetsStack { selected: std::mem::take(&mut self.stack_selected) });
        }
        if self.meta_mode.is_none()
            && let Some(res) = self.columns_step(r)
        {
            return res;
        }
        match r.longname.as_str() {
            // S-72: VisiData's `-pg` cases, against the server `VDRS_PG_URL` names
            "open-file" if visidata_rs::pg::is_url(&r.input) => {
                let url = self.pg_url(&r.input)?;
                let loaded = reader::open_with(url.as_ref(), None, &self.read)
                    .map_err(|e| Runtime(format!("open-file {}: {e}", r.input)))?;
                let sheet = self.open_sheet(loaded);
                self.push_sheet(r.input.rsplit('/').next().unwrap_or("pg").into(), sheet);
                Ok(())
            }
            "open-file" => {
                let path = self.path(&r.input);
                let loaded = reader::open_with(path.as_os_str(), self.filetype, &self.read)
                    .map_err(|e| Runtime(format!("open-file {}: {}", path.display(), e)))?;
                // Sheet name = file stem (VisiData default); e.g. tests/data1.tsv → data1.
                let name = Path::new(&r.input)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("sheet")
                    .to_string();
                let sheet = self.open_sheet(loaded);
                self.push_sheet(name, sheet);
                Ok(())
            }
            // The app's `:save`: a table named after the sheet in a .duckdb file.
            "save-sheet" => {
                let path = self.path(&r.input);
                let slot = self.current_slot()?;
                let sheet = slot.sheet.save_parts(slot.name.clone(), &path);
                visidata_rs::sheet::save(&[sheet], &path, &Default::default()).map_err(Runtime)?;
                match duckdb::is_db(&path) {
                    true => self.refresh_index(&path),
                    false => Ok(()),
                }
            }
            // The app's `:exec-sql`: DDL refreshes the index; a query opens its rows.
            "exec-sql" if self.current_slot()?.sheet.kind == SourceKind::Postgres => {
                let s = &self.current_slot()?.sheet;
                let ((Origin::Parts { path: db, .. }, _) | (_, Some(db))) =
                    (&s.origin, &s.source.path)
                else {
                    return Err(Runtime("exec-sql: no database".into()));
                };
                let db = db.to_string_lossy().to_string();
                let df = visidata_rs::pg::exec(&db, &r.input).map_err(Runtime)?.unwrap_or_default();
                let src = LoadedSource::from_df(SourceKind::Postgres, "exec-sql".into(), None, df);
                let sheet = Sheet::from_source(self.alloc(), src);
                self.push_sheet("query".into(), sheet);
                Ok(())
            }
            "exec-sql" => {
                let s = &self.current_slot()?.sheet;
                let db = match (&s.origin, &s.source.path) {
                    (Origin::Parts { path, kind: SourceKind::Duckdb }, _) => path.clone(),
                    (_, Some(p)) if s.kind == SourceKind::Duckdb => p.clone(),
                    _ => return Err(Runtime("exec-sql: not a .duckdb sheet".into())),
                };
                let rows = duckdb::exec(&db, &r.input).map_err(Runtime)?;
                self.refresh_index(&db)?;
                // VisiData pushes a query sheet even for statements without rows
                let df = rows.unwrap_or_default();
                let src =
                    LoadedSource::from_df(SourceKind::Duckdb, "exec-sql".into(), Some(db), df);
                let sheet = Sheet::from_source(self.alloc(), src);
                self.push_sheet("query".into(), sheet);
                Ok(())
            }
            "sort-asc" => self.push_sort(&r.col, SortOrder::Asc, false),
            "sort-desc" => self.push_sort(&r.col, SortOrder::Desc, false),
            "sort-asc-add" => self.push_sort(&r.col, SortOrder::Asc, true),
            "sort-desc-add" => self.push_sort(&r.col, SortOrder::Desc, true),
            "sort-keys-asc" => self.sort_keys(SortOrder::Asc),
            "sort-keys-desc" => self.sort_keys(SortOrder::Desc),
            // S-22 nested data
            "unfurl-col" => {
                let id = self.alloc();
                let parent = self.current_slot()?;
                let name = format!("{}_{}_unfurled", parent.name, r.col);
                let u = Sheet::unfurl_from(&parent.sheet, id, &r.col, self.unfurl_empty)
                    .map_err(Runtime)?;
                self.push_sheet(name, u);
                Ok(())
            }
            "expand-col" | "expand-col-depth" => {
                let depth = match r.longname.as_str() {
                    "expand-col" => 1,
                    _ => r.input.trim().parse().map_err(|_| Runtime("depth".into()))?,
                };
                let s = &mut self.current_slot_mut()?.sheet;
                s.expand(&r.col, depth).map_err(Runtime)
            }
            "expand-cols-depth" => {
                let depth = r.input.trim().parse().map_err(|_| Runtime("depth".into()))?;
                let s = &mut self.current_slot_mut()?.sheet;
                s.expand_all(depth).map(drop).map_err(Runtime)
            }
            "contract-col" | "contract-col-depth" => {
                let depth = match r.longname.as_str() {
                    "contract-col" => 1,
                    _ => r.input.trim().parse().map_err(|_| Runtime("depth".into()))?,
                };
                let s = &mut self.current_slot_mut()?.sheet;
                s.contract(std::slice::from_ref(&r.col), depth).map(drop).map_err(Runtime)
            }
            "melt-regex" => {
                let id = self.alloc();
                let slot = self.current_slot()?;
                let name = format!("{}_melted", slot.name);
                let keys = slot.sheet.view.keys.clone();
                let new =
                    Sheet::melt_regex_from(&slot.sheet, id, &r.input, &keys).map_err(Runtime)?;
                self.push_sheet(name, new);
                Ok(())
            }
            // `z Enter` on the describe sheet (S-101): the rows a cell counts
            "dive-cell" => {
                let id = self.alloc();
                let d = &self.current_slot()?.sheet;
                let Origin::Describe { parent } = d.origin else {
                    return Err(Runtime("dive-cell on a non-describe sheet".into()));
                };
                let rt = |e: PolarsError| Runtime(e.to_string());
                let df = d.view_plan().collect().map_err(rt)?;
                let i = resolve_row(&df, &["column".to_string()], &r.row)?;
                let column =
                    df.column("column").map_err(rt)?.get(i).map(|v| av_display(&v)).map_err(rt)?;
                let slot = (self.loaded.iter())
                    .find(|s| s.sheet.id == parent)
                    .ok_or_else(|| Runtime("described sheet is gone".into()))?;
                let new =
                    Sheet::described_from(&slot.sheet, id, &column, &r.col).map_err(Runtime)?;
                self.push_sheet(new.name.clone(), new);
                Ok(())
            }
            // `zs` / `zu` on the describe sheet: rows of the described sheet
            "select-cell" | "unselect-cell" => {
                let d = &self.current_slot()?.sheet;
                let Origin::Describe { parent } = d.origin else {
                    return Err(Runtime(format!("{} on a non-describe sheet", r.longname)));
                };
                let rt = |e: PolarsError| Runtime(e.to_string());
                let df = d.view_plan().collect().map_err(rt)?;
                let i: usize = r.row.parse().unwrap_or(0);
                let column =
                    df.column("column").map_err(rt)?.get(i).map(|v| av_display(&v)).map_err(rt)?;
                let stat = df.column(&r.col).map_err(rt)?.get(i).map_err(rt)?;
                if stat.is_null() && r.col != "distinct" {
                    return Err(Runtime(format!("no {} for this column", r.col)));
                }
                let slot = (self.loaded.iter_mut())
                    .find(|s| s.sheet.id == parent)
                    .ok_or_else(|| Runtime("described sheet is gone".into()))?;
                let rids = slot.sheet.described_rids(&column, &r.col).map_err(Runtime)?;
                let sel = Arc::make_mut(&mut slot.sheet.view.selected);
                match r.longname == "select-cell" {
                    true => sel.extend(rids),
                    false => rids.iter().for_each(|x| {
                        sel.remove(x);
                    }),
                }
                Ok(())
            }
            "describe-sheet" => {
                let id = self.alloc();
                let parent = self.current_slot()?;
                let name = format!("{}_describe", parent.name);
                let d = Sheet::describe_from(&parent.sheet, id).map_err(Runtime)?;
                self.push_sheet(name, d);
                Ok(())
            }
            "freq-col" => {
                let id = self.next_id;
                self.next_id += 1;
                let parent_slot = self.current_slot()?;
                let name = format!("{}_{}_freq", parent_slot.name, r.col); // VisiData's
                let new = match self.numeric_binning {
                    true => {
                        let bins =
                            Sheet::numeric_bins(&parent_slot.sheet, &r.col, 0).map_err(Runtime)?;
                        Sheet::freq_binned(
                            &parent_slot.sheet,
                            id,
                            std::slice::from_ref(&r.col),
                            bins,
                        )
                    }
                    false => Sheet::freq_from(&parent_slot.sheet, id, &r.col),
                };
                self.push_sheet(name, new);
                Ok(())
            }
            "freq-keys" => {
                let id = self.alloc();
                let parent = self.current_slot()?;
                let keys = parent.sheet.view.keys.clone();
                if keys.is_empty() {
                    return Err(Runtime("freq-keys: no key columns".into()));
                }
                let name = format!("{}_{}_freq", parent.name, keys.join("-"));
                let new = Sheet::freq_binned(&parent.sheet, id, &keys, None);
                self.push_sheet(name, new);
                Ok(())
            }
            "transpose" => {
                let id = self.alloc();
                let parent = self.current_slot()?;
                let name = format!("{}_T", parent.name);
                let new = Sheet::transpose_from(&parent.sheet, id).map_err(Runtime)?;
                self.push_sheet(name, new);
                Ok(())
            }
            // VisiData `zEnter`: `name[rowkey].col`, the row number without keys
            "open-cell" => {
                let id = self.alloc();
                let slot = self.current_slot()?;
                let keys = slot.sheet.view.keys.clone();
                let df = (slot.sheet.view_plan().collect()).map_err(|e| Runtime(e.to_string()))?;
                let i = resolve_row(&df, &keys, &r.row)?;
                let cell = |c: &str| -> Result<AnyValue<'static>, StepErr> {
                    let column = df.column(c).map_err(|e| Runtime(e.to_string()))?;
                    column.get(i).map(|v| v.into_static()).map_err(|e| Runtime(e.to_string()))
                };
                let k = match keys.is_empty() {
                    true => i.to_string(),
                    false => (keys.iter())
                        .map(|k| cell(k).map(|v| visidata_rs::sheet::any_text(&v)))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(","),
                };
                let name = format!("{}[{k}].{}", slot.name, r.col);
                let new = Sheet::open_cell(id, name.clone(), &cell(&r.col)?).map_err(Runtime)?;
                self.push_sheet(name, new);
                Ok(())
            }
            // VisiData `W`: key columns × the current column's values
            "pivot" => self.pivot(&r.col),
            // VisiData `M` melt: unpivot all non-key columns.
            "melt" => {
                let id = self.next_id;
                self.next_id += 1;
                let (name, new) = {
                    let parent_slot = self.current_slot()?;
                    let keys = parent_slot.sheet.view.keys.clone();
                    if keys.is_empty() {
                        return Err(Runtime("melt: no key columns on parent".into()));
                    }
                    // non-key cols = all cols minus keys
                    let schema = parent_slot
                        .sheet
                        .data_plan()
                        .collect_schema()
                        .map_err(|e| Runtime(e.to_string()))?;
                    let on: Vec<String> = schema
                        .iter_names()
                        .map(|n| n.to_string())
                        .filter(|n| !keys.contains(n))
                        .collect();
                    let new = Sheet::unpivot_from(&parent_slot.sheet, id, &on, &keys);
                    (format!("{}_melted", parent_slot.name), new)
                };
                self.push_sheet(name, new);
                Ok(())
            }
            // VisiData `g"` dup-rows: new sheet copy with all rows. In replay
            // this is equivalent to pushing a sheet with the same plan.
            "dup-rows" => {
                let id = self.next_id;
                self.next_id += 1;
                let (name, new_sheet) = {
                    let parent_slot = self.current_slot()?;
                    let name = format!("{}_copy", parent_slot.name);
                    let plan = parent_slot.sheet.data_plan();
                    let origin = Origin::Copy { parent: parent_slot.sheet.id };
                    let sheet = Sheet::child(&parent_slot.sheet, id, name.clone(), plan, origin);
                    (name, sheet)
                };
                self.push_sheet(name, new_sheet);
                Ok(())
            }
            // `g"` deep copy / `g'` freeze: vdrs `:dup` (a copy of the view;
            // vdrs sheets share nothing mutable, so deep = shallow).
            "dup-rows-deep" | "freeze-sheet" => {
                let id = self.next_id;
                self.next_id += 1;
                let slot = self.current_slot()?;
                let name = format!("{}_copy", slot.name);
                let new = Sheet::copy_from(&slot.sheet, id);
                self.push_sheet(name, new);
                Ok(())
            }
            "aggregate-col" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.add_aggregators(&r.col, &r.input).map_err(Runtime)
            }
            // S-32: VisiData starts from its `{:.2f}`
            "slide-left" | "slide-right" | "slide-leftmost" | "slide-rightmost" => {
                let by = match r.longname.as_str() {
                    "slide-left" => -1,
                    "slide-right" => 1,
                    "slide-leftmost" => i64::MIN,
                    _ => i64::MAX,
                };
                let s = &mut self.current_slot_mut()?.sheet;
                s.slide_col(&r.col, by).map(|_| ()).map_err(Runtime)
            }
            "setcol-precision-more" | "setcol-precision-less" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let delta = if r.longname.ends_with("more") { 1 } else { -1 };
                s.set_precision(&r.col, None, delta, 2).map(|_| ()).map_err(Runtime)
            }
            // S-73: Python payloads translated to SQL ([`PY_SQL`])
            "addcol-expr" | "setcol-expr" | "select-expr" | "unselect-expr" => {
                let sql = py_sql(&r.input, &r.col).ok_or_else(|| PythonExpr(r.longname.clone()))?;
                let s = &mut self.current_slot_mut()?.sheet;
                match r.longname.as_str() {
                    "addcol-expr" => {
                        s.derive(&r.input, &sql).map_err(Runtime)?;
                        s.place_col(&r.input, Some(&r.col)).map_err(Runtime)
                    }
                    // batch mode: the selected rows only, none does nothing
                    "setcol-expr" if s.view.selected.is_empty() => Ok(()),
                    "setcol-expr" => s.set_expr(&r.col, &sql).map(|_| ()).map_err(Runtime),
                    ln => {
                        let rids = s.rids_where(&sql).map_err(Runtime)?;
                        let sel = Arc::make_mut(&mut s.view.selected);
                        match ln == "select-expr" {
                            true => sel.extend(rids),
                            false => rids.iter().for_each(|i| {
                                sel.remove(i);
                            }),
                        }
                        Ok(())
                    }
                }
            }
            // S-31 column builders
            "addcol-new" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.add_empty_col(&r.input).map_err(Runtime)?;
                s.place_col(&r.input, Some(&r.col)).map_err(Runtime)
            }
            // S-99. VisiData adds a `_stderr` column too; vdrs shows the first
            // error line instead (decided), so it's added here, empty.
            "addcol-shell" => {
                let (command, delay) = match serde_json::from_str::<serde_json::Value>(&r.input) {
                    Ok(v) if v.is_object() => {
                        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                        (text("command"), text("delay").parse().unwrap_or(0.0))
                    }
                    _ => (r.input.clone(), 0.0),
                };
                let s = &mut self.current_slot_mut()?.sheet;
                let t = Template::parse(&command, |c| s.has_column(c), |_| false);
                let t = t.map_err(Runtime)?;
                let rows = s.rows_as_text(&t.columns).map_err(Runtime)?;
                let (_kill, running) = KillOnDrop::new();
                let delay = std::time::Duration::from_secs_f64(delay);
                let out = running.run(&t.script, &rows.texts, delay).map_err(Runtime)?;
                let out = out.into_iter().map(Result::ok).collect();
                let name = format!("{command}_stdout");
                let name =
                    s.add_text_col_with(&name, Some(&r.col), rows.rids, out).map_err(Runtime)?;
                let err = format!("{command}_stderr");
                s.add_empty_col(&err).map_err(Runtime)?;
                s.place_col(&err, Some(&name)).map_err(Runtime)?;
                // VisiData's cursor moves onto the new column
                if let (Some(cursor), Some(cur)) = (self.cursor.as_mut(), self.current)
                    && let Some(pos) = cursor.get_mut(&cur)
                {
                    pos.0 = name;
                }
                Ok(())
            }
            "addcol-incr" => {
                let base = self.incr_base;
                let s = &mut self.current_slot_mut()?.sheet;
                let name = s.add_incr_col(base).map_err(Runtime)?;
                s.place_col(&name, Some(&r.col)).map_err(Runtime)
            }
            "addcol-incr-key" => {
                let base = self.incr_base;
                let s = &mut self.current_slot_mut()?.sheet;
                let name = s.add_incr_key_col(base).map_err(Runtime)?;
                s.place_col(&name, Some(&r.col)).map_err(Runtime)?;
                // VisiData's cursor moves onto the new column
                if let (Some(cursor), Some(cur)) = (self.cursor.as_mut(), self.current)
                    && let Some(pos) = cursor.get_mut(&cur)
                {
                    pos.0 = name;
                }
                Ok(())
            }
            "setcol-incr" => {
                let base = self.incr_base;
                let s = &mut self.current_slot_mut()?.sheet;
                if s.view.selected.is_empty() {
                    return Ok(());
                }
                s.set_incr(&r.col, base).map(|_| ()).map_err(Runtime)
            }
            "setcol-fill" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.fill_down(&r.col).map(|_| ()).map_err(Runtime)
            }
            // VisiData's default `regex_flags` is `I`
            "addcol-capture" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let p = format!("(?i){}", r.input);
                let name = s.capture(&r.col, &p).map_err(Runtime)?;
                s.place_col(&name, Some(&r.col)).map_err(Runtime)
            }
            "addcol-split" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let p = format!("(?i){}", r.input);
                let name = s.split(&r.col, &p, 0).map_err(Runtime)?;
                s.place_col(&name, Some(&r.col)).map_err(Runtime)
            }
            "setcol-format-enum" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.set_enum(&r.col, &r.input).map(drop).map_err(Runtime)
            }
            "rename-cols-row" | "rename-col-selected" | "rename-cols-selected" => {
                let all = r.longname != "rename-col-selected";
                let s = &self.current_slot()?.sheet;
                let rids: Vec<u64> = match s.view.selected.is_empty() {
                    true => vec![view_rid(s, &r.row)?],
                    false => s.view.selected.iter().collect(),
                };
                let columns: Vec<String> = match all {
                    true => s
                        .view_plan()
                        .collect_schema()
                        .map_err(|e| Runtime(e.to_string()))?
                        .iter_names()
                        .map(|n| n.to_string())
                        .collect(),
                    false => vec![r.col.clone()],
                };
                let s = &mut self.current_slot_mut()?.sheet;
                for (old, new) in s
                    .names_from_rows(&rids, &columns, r.longname != "rename-cols-row")
                    .map_err(Runtime)?
                {
                    s.rename_col(&old, &new).map_err(Runtime)?;
                }
                Ok(())
            }
            "addcol-window" => {
                let n: Vec<usize> =
                    r.input.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                let [before, after] = n[..] else {
                    return Err(Runtime(format!("window {:?}", r.input)));
                };
                let s = &mut self.current_slot_mut()?.sheet;
                s.addcol_window(&r.col, (before, after)).map(drop).map_err(Runtime)
            }
            "addcol-aggregate" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let aggs: Vec<String> = r.input.split_whitespace().map(String::from).collect();
                let params = visidata_rs::sheet::AggParams::default();
                s.addcol_aggregate(&r.col, &aggs, &params).map(drop).map_err(Runtime)
            }
            "addcol-rank-sheet" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let after = (!r.col.is_empty()).then_some(r.col.as_str());
                s.addcol_rank_sheet(after).map(drop).map_err(Runtime)
            }
            "freeze-col" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let name = s.freeze_col(&r.col).map_err(Runtime)?;
                s.place_col(&name, Some(&r.col)).map_err(Runtime)?;
                Ok(())
            }
            "setcol-freeze" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.setcol_freeze(&r.col).map(drop).map_err(Runtime)
            }
            "rename-col" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.rename_col(&r.col, &r.input).map_err(Runtime)
            }
            "hide-col" => {
                let visible = |s: &Sheet| -> Vec<String> {
                    s.view_plan()
                        .collect_schema()
                        .map(|sc| sc.iter_names().map(|n| n.to_string()).collect())
                        .unwrap_or_default()
                };
                let s = &mut self.current_slot_mut()?.sheet;
                let at = visible(s).iter().position(|c| *c == r.col);
                s.view.hidden.insert(r.col.clone());
                // VisiData's cursor keeps its screen position: the next visible
                // column (the last when it was the last); none left → stays
                let after = visible(s);
                if let (Some(at), Some(cursor), Some(cur)) =
                    (at, self.cursor.as_mut(), self.current)
                    && let Some(next) = after.get(at.min(after.len().saturating_sub(1)))
                    && let Some(pos) = cursor.get_mut(&cur)
                {
                    pos.0 = next.clone();
                }
                Ok(())
            }
            "key-col" => {
                // VisiData `!` is TOGGLE, not add. Repeated key-col on the
                // same col removes it (seen in inner-join / full-join tests).
                let visible = |s: &Sheet| -> Vec<String> {
                    s.view_plan()
                        .collect_schema()
                        .map(|sc| sc.iter_names().map(|n| n.to_string()).collect())
                        .unwrap_or_default()
                };
                let slot = self.current_slot_mut()?;
                let at = visible(&slot.sheet).iter().position(|c| *c == r.col);
                if let Some(i) = slot.sheet.view.keys.iter().position(|k| k == &r.col) {
                    slot.sheet.view.keys.remove(i);
                } else {
                    slot.sheet.view.keys.push(r.col.clone());
                }
                // VisiData's cursor keeps its screen index as keys move left
                let after = visible(&slot.sheet);
                if let (Some(at), Some(cursor), Some(cur)) =
                    (at, self.cursor.as_mut(), self.current)
                    && let Some(next) = after.get(at)
                    && let Some(pos) = cursor.get_mut(&cur)
                {
                    pos.0 = next.clone();
                }
                Ok(())
            }
            "key-col-on" => {
                let keys = &mut self.current_slot_mut()?.sheet.view.keys;
                if !keys.contains(&r.col) {
                    keys.push(r.col.clone());
                }
                Ok(())
            }
            "select-col-duplicates" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let rids = s.rids_col_duplicates(&r.col).map_err(|e| Runtime(e.to_string()))?;
                Arc::make_mut(&mut s.view.selected).extend(rids);
                Ok(())
            }
            "dedupe-rows" => {
                let id = self.next_id;
                self.next_id += 1;
                let slot = self.current_slot()?;
                let name = format!("{}_deduped", slot.name);
                let sheet = Sheet::dedupe_from(&slot.sheet, id).map_err(Runtime)?;
                self.push_sheet(name, sheet);
                Ok(())
            }
            "unkey-col" | "key-col-off" => {
                self.current_slot_mut()?.sheet.view.keys.retain(|k| k != &r.col);
                Ok(())
            }
            "type-int" => self.cast(&r.col, DataType::Int64),
            "type-len" => self.cast(&r.col, visidata_rs::sheet::LEN_CAST),
            "type-float" => self.cast(&r.col, DataType::Float64),
            "type-string" => self.cast(&r.col, DataType::String),
            "type-date" => self.cast_date(&r.col),
            "type-currency" => self.cast_currency(&r.col),
            "type-decimal" => {
                let s = &mut self.current_slot_mut()?.sheet;
                s.cast_column(&r.col, "decimal").map_err(StepErr::Runtime)
            }
            "sort-asc-change" => self.sort_change(&r.col, SortOrder::Asc),
            "sort-desc-change" => self.sort_change(&r.col, SortOrder::Desc),
            "select-rows" => self.select_all(),
            "unselect-rows" => self.unselect_all(),
            "select-row" => self.toggle_single(&r.row, true, false),
            "unselect-row" => self.toggle_single(&r.row, false, false),
            "stoggle-row" => self.toggle_single(&r.row, false, true),
            // `r`: the next row whose key columns (first visible column without
            // keys) match; moves only the row cursor
            "search-keys" => {
                let s = &self.current_slot()?.sheet;
                let rt = |e: PolarsError| Runtime(e.to_string());
                let visible: Vec<String> = (s.view_plan().collect_schema().map_err(rt)?)
                    .iter_names()
                    .map(|n| n.to_string())
                    .collect();
                let keys: Vec<String> =
                    (s.view.keys.iter()).filter(|k| visible.contains(k)).cloned().collect();
                let cols = match keys.is_empty() {
                    true => visible.into_iter().take(1).collect(),
                    false => keys,
                };
                let hits = s.search_hits(&r.input, Some(&cols)).map_err(rt)?;
                let at: u64 = r.row.parse().unwrap_or(0);
                let next = hits.iter().find(|(h, _)| *h > at).or(hits.first());
                if let (Some((row, _)), Some(cursor), Some(cur)) =
                    (next, self.cursor.as_mut(), self.current)
                    && let Some(pos) = cursor.get_mut(&cur)
                {
                    pos.1 = row.to_string();
                }
                Ok(())
            }
            "select-to-next-selected" | "select-to-prev-selected" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let rid = view_rid(s, &r.row)?;
                let rt = |e: PolarsError| Runtime(e.to_string());
                let at = s.view_rids().map_err(rt)?.iter().position(|x| *x == rid);
                let forward = r.longname == "select-to-next-selected";
                let (_, rids) = s
                    .rids_to_selected(at.unwrap_or(0) as u64, forward)
                    .map_err(rt)?
                    .ok_or_else(|| Runtime("no selected row".into()))?;
                Arc::make_mut(&mut s.view.selected).extend(rids);
                Ok(())
            }
            "select-col-regex"
            | "unselect-col-regex"
            | "select-cols-regex"
            | "unselect-cols-regex" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let cols: Vec<String> = match r.longname.ends_with("cols-regex") {
                    true => s
                        .view_plan()
                        .collect_schema()
                        .map_err(|e| Runtime(e.to_string()))?
                        .iter_names()
                        .map(|n| n.to_string())
                        .collect(),
                    false => vec![r.col.clone()],
                };
                let rids =
                    s.rids_matching_any(&cols, &r.input).map_err(|e| Runtime(e.to_string()))?;
                let sel = Arc::make_mut(&mut s.view.selected);
                match r.longname.starts_with("select") {
                    true => sel.extend(rids),
                    false => rids.iter().for_each(|i| {
                        sel.remove(i);
                    }),
                }
                Ok(())
            }
            "select-equal-cell" => self.select_equal_cell(&r.col, &r.row),
            "dup-selected" => self.dup_selected(),
            // `ge` (gang mode) sets the col for every selected row; `e` single-row.
            // Keystroke isn't on the cmdlog's `row` field, so we gang-set when there
            // IS a selection AND the row field is empty / "0" (VisiData's cursor is
            // row 0 at gang time) — otherwise single-row via `row` key.
            // `ge`: every selected row (the row field is just the cursor).
            "setcol-input" => self.setcol_input_gang(&r.col, &r.input),
            "set-cell-input" => self.setcol_input(&r.col, &r.row, &r.input),
            // Walk every column of the current sheet; hide any whose non-null
            // values are all identical (and there's >1 row). VisiData's `hide-uniform-cols`.
            "hide-uniform-cols" => self.hide_uniform_cols(),
            // `*` `g*` `gz*` (S-28): input {"before": regex, "after": replacement}
            "addcol-regex-subst" | "setcol-regex-subst" | "setcol-regex-subst-all" => {
                self.regex_subst(&r.longname, &r.col, &r.input)
            }
            // sheets-stack: enter meta mode. `select-row` henceforth picks sheet
            // names (not data rows) and `join-sheets` consumes the selection.
            // ponytail: sheets-all finds only the open sheets, not quit ones (B5)
            "sheets-stack" | "sheets-all" => {
                self.meta_mode = Some(MetaMode::SheetsStack {
                    selected: std::mem::take(&mut self.stack_selected),
                });
                Ok(())
            }
            // columns-sheet: enter a meta view listing parent sheet's columns.
            // S-25 P3: the app's columns sheet, written back as the app does
            "columns-sheet" => {
                let cur = self.current_slot()?;
                let name = format!("{}_columns", cur.name);
                let id = self.next_id;
                let s = Sheet::columns_of(&self.current_slot()?.sheet, id);
                self.next_id += 1;
                self.push_sheet(name, s);
                Ok(())
            }
            "columns-all" | "columns-selected" => {
                let names: Vec<String> = match self.meta_mode.take() {
                    Some(MetaMode::SheetsStack { selected })
                        if r.longname == "columns-selected" =>
                    {
                        self.stack_selected = selected.clone();
                        selected
                    }
                    _ => self
                        .stack
                        .iter()
                        .rev()
                        .map(|&i| self.loaded[i].name.clone())
                        .filter(|n| !n.ends_with("columns"))
                        .collect(),
                };
                let slots: Vec<usize> =
                    names.iter().filter_map(|n| self.find_sheet_by_name(n)).collect();
                let sheets: Vec<&Sheet> = slots.iter().map(|&i| &self.loaded[i].sheet).collect();
                let s = Sheet::columns_all(&sheets, self.next_id);
                self.next_id += 1;
                self.push_sheet("all_columns".into(), s);
                Ok(())
            }
            // quit-sheet: clear meta mode if any; otherwise no-op (we don't
            // model the parent sheet stack).
            // a meta view closes; a data sheet leaves the stack
            "quit-sheet" if self.meta_mode.is_some() => {
                self.meta_mode = None;
                Ok(())
            }
            "quit-sheet" => {
                if let Some(cur) = self.stack.pop() {
                    self.loaded[cur].name.insert(0, '\0'); // no longer found by name
                }
                self.current = self.stack.last().copied();
                Ok(())
            }
            // edit-cell / set-cell-input while in a meta view: no-op (we don't
            // model meta contents). Outside meta, edit-cell is a data edit.
            "edit-cell" if self.meta_mode.is_some() => Ok(()),
            "edit-cell" => self.setcol_input(&r.col, &r.row, &r.input),
            // join-sheets: consumes sheets-stack selection, builds a joined sheet
            // and makes it current. Input = jointype (append/inner/outer/full).
            // VisiData 3 renamed join-sheets → join-selected
            "join-sheets" | "join-selected" => self.join_sheets(&r.input, true),
            // `gv`
            "unhide-cols" => {
                self.current_slot_mut()?.sheet.view.hidden.clear();
                Ok(())
            }
            // join-sheets-top2: VisiData `&` on a data sheet (not meta). Joins
            // the current sheet with the previously-active one (`vd.sheets[:2]`).
            "join-sheets-top2" => self.join_top2(&r.input),
            "set-option" if r.row == "clipboard_paste_cmd" => {
                self.paste_cmd = Some(r.input.clone());
                Ok(())
            }
            // the app's `gP`: the clipboard's text in a tempfile, as `syspaste`
            "open-syspaste" => {
                let cmd = self.paste_cmd.clone().unwrap_or_default();
                let Some(file) = cmd.strip_prefix("cat ") else {
                    return Err(Runtime(format!("open-syspaste: clipboard_paste_cmd {cmd:?}")));
                };
                let text = fs::read_to_string(self.path(file.trim()))
                    .map_err(|e| Runtime(format!("open-syspaste: {e}")))?;
                let format = if r.input.is_empty() { "tsv" } else { &r.input };
                let kind = visidata_rs::plugins::builtin_format(format)
                    .ok_or_else(|| Runtime(format!("open-syspaste: filetype {format}")))?;
                let loaded =
                    reader::open_bytes(text.trim().as_bytes().to_vec(), "syspaste", Some(kind))
                        .map_err(|e| Runtime(e.to_string()))?;
                let sheet = self.open_sheet(loaded);
                self.push_sheet("syspaste".into(), sheet);
                Ok(())
            }
            "set-option" if r.row == "name_joiner" => {
                self.joiners.0 = r.input.clone();
                Ok(())
            }
            "set-option" if r.row == "value_joiner" => {
                self.joiners.1 = r.input.clone();
                Ok(())
            }
            "set-option" if r.row == "unfurl_empty" => {
                self.unfurl_empty = r.input == "True";
                Ok(())
            }
            "set-option" if r.row == "filetype" => {
                use clap::ValueEnum;
                // one vdrs doesn't know (`pandas`, `dir`): detection by extension
                self.filetype = SourceKind::from_str(&r.input, true).ok();
                Ok(())
            }
            // a sheet type's own (`SqliteSheet`) doesn't reach the files opened here
            "set-option" if r.row == "header" => {
                if matches!(r.col.as_str(), "" | "global" | "override") {
                    self.read.header =
                        r.input.parse().map_err(|_| Runtime(format!("header {}", r.input)))?;
                }
                Ok(())
            }
            "set-option"
                if r.row == "null_value"
                    && matches!(r.col.as_str(), "" | "global" | "override") =>
            {
                self.read.null_value = r.input.clone();
                Ok(())
            }
            "set-option" if r.row == "incr_base" => {
                // VisiData's is a float (`5.0`); an int base here
                self.incr_base = r.input.parse::<f64>().map_or(1, |f| f as u64);
                Ok(())
            }
            "set-option" if r.row == "postgres_schema" => {
                self.pg_schema = r.input.clone();
                Ok(())
            }
            "set-option" if r.row == "numeric_binning" => {
                self.numeric_binning = r.input == "True";
                Ok(())
            }
            "set-option" if unused_option(r) => Ok(()),
            "set-option" => Err(Runtime(format!("set-option {}", r.row))),
            "copy-row" | "copy-selected" => {
                let s = &self.current_slot()?.sheet;
                let rt = |e: PolarsError| StepErr::Runtime(e.to_string());
                let pos = if r.longname == "copy-row" {
                    let rid = view_rid(s, &r.row)?;
                    let rids = s.view_rids().map_err(rt)?;
                    Some(rids.iter().position(|&x| x == rid).unwrap_or_default() as u64)
                } else {
                    None
                };
                self.clip_rows = Some(s.copy_rows(pos, true).map_err(rt)?);
                Ok(())
            }
            "add-row" | "add-rows" | "paste-after" | "paste-before" => {
                let values = match r.longname.as_str() {
                    "paste-after" | "paste-before" => match self.clip_rows.clone() {
                        Some(v) => Some(v),
                        None => return Ok(()),
                    },
                    _ => None,
                };
                let n = match r.longname.as_str() {
                    "add-rows" => r
                        .input
                        .trim()
                        .parse()
                        .map_err(|_| StepErr::Runtime(format!("add-rows {:?}", r.input)))?,
                    _ => 1,
                };
                let s = &mut self.current_slot_mut()?.sheet;
                let anchor = match s.view_rids() {
                    Ok(rids) if !rids.is_empty() => Some(view_rid(s, &r.row)?),
                    _ => None,
                };
                let after = r.longname != "paste-before";
                s.add_rows(anchor, after, values.as_ref(), n).map(drop).map_err(StepErr::Runtime)
            }
            // `A`: VisiData's new sheet has one column, `A`.
            "open-new" => {
                let id = self.alloc();
                self.push_sheet("unnamed".into(), Sheet::open_new(id));
                Ok(())
            }
            "copy-cell" => self.clip_copy(&r.col, Some(&r.row)),
            "copy-cells" => self.clip_copy(&r.col, None),
            "cut-cell" => {
                self.clip_copy(&r.col, Some(&r.row))?;
                self.setcol_input(&r.col, &r.row, "")
            }
            "cut-cells" => {
                self.clip_copy(&r.col, None)?;
                self.setcol_input_gang(&r.col, "")
            }
            // `zd` / `gzd`: null the cell(s); the same edit as `e` with nothing.
            "delete-cell" => self.setcol_input(&r.col, &r.row, ""),
            "delete-cells" => self.setcol_input_gang(&r.col, ""),
            "delete-row" | "cut-row" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let rid = view_rid(s, &r.row)?;
                s.delete_rows(vec![rid]).map(drop).map_err(StepErr::Runtime)
            }
            "delete-selected" | "cut-selected" => {
                let s = &mut self.current_slot_mut()?.sheet;
                let rids: Vec<u64> = s.view.selected.iter().collect();
                if rids.is_empty() {
                    return Ok(());
                }
                s.delete_rows(rids).map(drop).map_err(StepErr::Runtime)
            }
            "paste-cell" => {
                let text = match self.clip.as_ref().map(|c| c.get(0)) {
                    Some(Ok(v)) if !v.is_null() => visidata_rs::sheet::any_text(&v),
                    _ => String::new(),
                };
                self.setcol_input(&r.col, &r.row, &text)
            }
            "setcol-clipboard" => {
                let Some(clip) = self.clip.clone() else {
                    return Ok(());
                };
                let s = &mut self.current_slot_mut()?.sheet;
                if s.view.selected.is_empty() {
                    return Ok(());
                }
                s.paste_cells(&r.col, &clip).map(drop).map_err(StepErr::Runtime)
            }
            // the system clipboard never changes the sheet
            "syscopy-row" | "syscopy-selected" | "syscopy-cell" | "syscopy-cells"
            | "syscopy-colname" => Ok(()),
            // Widening a column shows a hidden (width 0) one.
            // Widths don't change the data (S-61).
            "resize-cols-max" | "resize-cols-max-all" | "resize-cols-input" => Ok(()),
            // Row heights don't change the data either (S-68).
            "toggle-multiline" | "resize-height-input" | "resize-height-max" => Ok(()),
            "scroll-cells-down"
            | "scroll-cells-up"
            | "scroll-cells-bottom"
            | "scroll-cells-top"
            | "scroll-cells-left"
            | "scroll-cells-right"
            | "scroll-cells-leftmost"
            | "scroll-cells-rightmost"
            | "scroll-up"
            | "scroll-down"
            | "scroll-left"
            | "scroll-right"
            | "scroll-leftmost"
            | "scroll-rightmost" => Ok(()),
            "resize-col-max" | "resize-col-max-all" | "resize-col-input" | "resize-col-half" => {
                let col = r.col.clone();
                self.current_slot_mut()?.sheet.view.hidden.remove(&col);
                Ok(())
            }
            "jump-sheet" => {
                let i = self
                    .find_sheet_by_name(&r.input)
                    .ok_or_else(|| Runtime(format!("jump-sheet: no sheet {}", r.input)))?;
                self.set_current(i);
                Ok(())
            }
            // dive-row/open-row: a duckdb index opens the row's table. xlsx/sqlite
            // load their first part directly: no sub-sheet to enter — noop.
            // For VisiData's columns-sheet / other meta-sheet workflows, this
            // is wrong but we skip those tests elsewhere.
            // a `zEnter` sheet: the row as key/value rows
            "dive-row" | "open-row"
                if self.meta_mode.is_none()
                    && matches!(self.current_slot()?.sheet.origin, Origin::Cell) =>
            {
                let id = self.alloc();
                let slot = self.current_slot()?;
                let df = (slot.sheet.view_plan().collect()).map_err(|e| Runtime(e.to_string()))?;
                let i = resolve_row(&df, &slot.sheet.view.keys, &r.row)?;
                let new = slot.sheet.open_cell_row(id, i as u64).map_err(Runtime)?;
                let name = new.name.clone();
                self.push_sheet(name, new);
                Ok(())
            }
            "dive-row" | "open-row" if self.meta_mode.is_none() => self.open_index_row(&r.row),
            "dive-selected" => self.freq_dive(None, false),
            "dive-except" => self.freq_dive(Some(&r.row), true),
            "dive-except-selected" => self.freq_dive(None, true),
            // on the sheets stack: go to that sheet
            "dive-row" | "open-row" => {
                let name = r.row.strip_prefix('キ').unwrap_or(&r.row);
                if let Some(i) = self.find_sheet_by_name(name) {
                    if let Some(MetaMode::SheetsStack { selected }) = self.meta_mode.take() {
                        self.stack_selected = selected;
                    }
                    self.set_current(i);
                }
                Ok(())
            }
            // Row slides only move rows in VisiData's in-memory list; the
            // serializer writes sort order, so they don't change the output.
            "slide-up" | "slide-down" | "slide-top" | "slide-bottom" => Ok(()),
            // reload-sheet / reload-selected: data on disk is unchanged in replay.
            // a derived sheet is made again from its sources (`:refresh`)
            "reload-sheet" if self.current_slot()?.sheet.state.lineage.is_some() => {
                let stack: Vec<Sheet> = self.loaded.iter().map(|l| l.sheet.clone()).collect();
                let id = self.current_slot()?.sheet.id;
                let fresh = visidata_rs::sheet::refresh(id, &stack).map_err(Runtime)?;
                for s in fresh.sheets {
                    if let Some(l) = self.loaded.iter_mut().find(|l| l.sheet.id == s.id) {
                        l.sheet = s;
                    }
                }
                Ok(())
            }
            "reload-sheet" | "reload-selected" => Ok(()),
            // the app's `z Ctrl+S` on a database table, then the table read again
            "commit-sheet" => {
                let slot = self.current_slot_mut()?;
                let plan = slot.sheet.commit_plan().map_err(Runtime)?;
                visidata_rs::commit::commit(&plan).map_err(Runtime)?;
                let t = &plan.table;
                let loaded = reader::open_part_with(&t.db, t.kind, &t.part, &self.read)
                    .map_err(|e| Runtime(e.to_string()))?;
                let slot = self.current_slot_mut()?;
                let mut fresh = Sheet::from_source(slot.sheet.id, loaded);
                fresh.view = slot.sheet.view.clone();
                fresh.view.selected = Default::default();
                slot.sheet = fresh;
                Ok(())
            }
            other => Err(MissingLongname(other.to_string())),
        }
    }

    fn push_sort(&mut self, col: &str, order: SortOrder, additive: bool) -> Result<(), StepErr> {
        let s = &mut self.current_slot_mut()?.sheet;
        if !additive {
            s.view.sort.clear();
        }
        s.view.sort.push(SortKey { column: col.into(), order });
        Ok(())
    }

    fn sort_keys(&mut self, order: SortOrder) -> Result<(), StepErr> {
        let slot = self.current_slot_mut()?;
        if slot.sheet.view.keys.is_empty() {
            return Err(StepErr::Runtime("sort-keys with no key columns".into()));
        }
        slot.sheet.view.sort.clear();
        for k in &slot.sheet.view.keys {
            slot.sheet.view.sort.push(SortKey { column: k.clone(), order });
        }
        Ok(())
    }

    /// `# % ~` / `@`: a view cast, as the app does.
    fn cast(&mut self, name: &str, dtype: DataType) -> Result<(), StepErr> {
        let s = &mut self.current_slot_mut()?.sheet;
        s.set_type_cast(name.to_string(), dtype).map_err(StepErr::Runtime)
    }

    fn cast_date(&mut self, name: &str) -> Result<(), StepErr> {
        self.cast(name, DataType::Date)
    }

    /// `$`: a plan step, as the app does (edits rebuild the plan from steps).
    fn cast_currency(&mut self, name: &str) -> Result<(), StepErr> {
        let s = &mut self.current_slot_mut()?.sheet;
        visidata_rs::sheet::currency_step(s.view_plan(), name)
            .and_then(|step| s.apply_step(step))
            .map_err(|e| StepErr::Runtime(e.to_string()))
    }

    /// VisiData `z[`/`z]` (`edit_ordering`): a sort key `col` flips, or goes
    /// when its direction is the same; sort keys after it go. Otherwise `col`
    /// goes on the end. VisiData sorts its rows in place, stably: the keys
    /// that went still order ties, so they follow as tie-breakers.
    fn sort_change(&mut self, col_name: &str, order: SortOrder) -> Result<(), StepErr> {
        let sort = &mut self.current_slot_mut()?.sheet.view.sort;
        let before = sort.clone();
        match sort.iter().position(|k| k.column == col_name) {
            Some(i) => {
                let same = sort[i].order == order;
                sort.truncate(i + 1);
                match same {
                    true => drop(sort.pop()),
                    false => sort[i].order = order,
                }
            }
            None => sort.push(SortKey { column: col_name.into(), order }),
        }
        let kept: Vec<String> = sort.iter().map(|k| k.column.clone()).collect();
        sort.extend(before.into_iter().filter(|k| !kept.contains(&k.column)));
        Ok(())
    }

    fn select_all(&mut self) -> Result<(), StepErr> {
        if let Some(MetaMode::SheetsStack { selected }) = self.meta_mode.as_mut() {
            *selected = self.loaded.iter().rev().map(|s| s.name.clone()).collect();
            return Ok(());
        }
        let s = &mut self.current_slot_mut()?.sheet;
        let n = s.data_plan().collect().map_err(|e| StepErr::Runtime(e.to_string()))?.height();
        s.view.selected = Arc::new((0..n as u64).collect());
        Ok(())
    }

    fn unselect_all(&mut self) -> Result<(), StepErr> {
        self.current_slot_mut()?.sheet.view.selected = Default::default();
        Ok(())
    }

    /// Select rows whose value in `col_name` equals the value in `row_key`'s row.
    /// `row_key` is VisiData's row identifier string — may be a key-column value,
    /// an integer index, or empty. We resolve by:
    ///   1. If `row_key` parses as usize and key_cols is empty → row-index lookup.
    ///   2. Else: scan for the row where any key col string-equals row_key.
    ///   3. Else: Runtime error (test skips with a reason).
    fn select_equal_cell(&mut self, col_name: &str, row_key: &str) -> Result<(), StepErr> {
        let keys = self.current_slot()?.sheet.view.keys.clone();
        let s = &mut self.current_slot_mut()?.sheet;
        let df = s.data_plan().collect().map_err(|e| StepErr::Runtime(e.to_string()))?;
        let col = df.column(col_name).map_err(|e| StepErr::Runtime(e.to_string()))?;
        let cursor_idx: usize = if let Ok(i) = row_key.parse::<usize>() {
            if keys.is_empty() { i } else { find_by_key(&df, &keys, row_key)? }
        } else {
            find_by_key(&df, &keys, row_key)?
        };
        if cursor_idx >= col.len() {
            return Err(StepErr::Runtime(format!(
                "select-equal-cell: cursor row {cursor_idx} out of bounds"
            )));
        }
        let target = col.get(cursor_idx).map(|v| av_display(&v)).unwrap_or_default();
        for i in 0..col.len() {
            let v = col.get(i).map(|v| av_display(&v)).unwrap_or_default();
            if v == target {
                Arc::make_mut(&mut s.view.selected).insert(i as u64);
            }
        }
        Ok(())
    }

    /// VisiData select-row (`s`): mark current row. unselect-row (`u`): clear.
    /// stoggle-row (`t`): flip. `row_key` is the VisiData row identifier.
    ///
    /// In SheetsStack meta mode, `row_key` is a *sheet name* — adds/removes
    /// from the meta-mode `selected` list for a follow-up `join-sheets`.
    fn toggle_single(&mut self, row_key: &str, select: bool, toggle: bool) -> Result<(), StepErr> {
        // The sheets sheet lists the stack top first; row 0 is itself.
        let stack: Vec<String> = self.loaded.iter().rev().map(|s| s.name.clone()).collect();
        if let Some(MetaMode::SheetsStack { selected }) = self.meta_mode.as_mut() {
            let mut name = row_key.strip_prefix('キ').unwrap_or(row_key).to_string();
            if !stack.contains(&name)
                && let Ok(i) = name.parse::<usize>()
                && let Some(n) = i.checked_sub(1).and_then(|i| stack.get(i))
            {
                name = n.clone();
            }
            if toggle {
                if let Some(i) = selected.iter().position(|n| n == &name) {
                    selected.remove(i);
                } else {
                    selected.push(name);
                }
            } else if select {
                if !selected.contains(&name) {
                    selected.push(name);
                }
            } else {
                selected.retain(|n| n != &name);
            }
            return Ok(());
        }
        let keys = self.current_slot()?.sheet.view.keys.clone();
        let s = &mut self.current_slot_mut()?.sheet;
        let df = s.data_plan().collect().map_err(|e| StepErr::Runtime(e.to_string()))?;
        let idx = resolve_row(&df, &keys, row_key)?;
        let idx64 = idx as u64;
        if toggle {
            if !Arc::make_mut(&mut s.view.selected).remove(&idx64) {
                Arc::make_mut(&mut s.view.selected).insert(idx64);
            }
        } else if select {
            Arc::make_mut(&mut s.view.selected).insert(idx64);
        } else {
            Arc::make_mut(&mut s.view.selected).remove(&idx64);
        }
        Ok(())
    }

    /// VisiData `e` (edit-cell): the cell at (col, row), through `Sheet::edit_cell`.
    fn setcol_input(&mut self, col_name: &str, row_key: &str, value: &str) -> Result<(), StepErr> {
        let s = &mut self.current_slot_mut()?.sheet;
        let rid = view_rid(s, row_key)?;
        s.edit_cell(col_name, rid, value).map_err(StepErr::Runtime)?;
        for (id, r, c) in s.source_cells(rid, col_name) {
            if let Some(slot) = self.loaded.iter_mut().find(|l| l.sheet.id == id) {
                slot.sheet.edit_cell(&c, r, value).map_err(StepErr::Runtime)?;
            }
        }
        Ok(())
    }

    /// `zy` (`row` = its key) / `gzy` (selected rows, view order): `col` to the register.
    fn clip_copy(&mut self, col: &str, row: Option<&str>) -> Result<(), StepErr> {
        let rt = |e: PolarsError| StepErr::Runtime(e.to_string());
        let s = &self.current_slot()?.sheet;
        let pos = match row {
            Some(k) => {
                let rid = view_rid(s, k)?;
                let rids = s.view_rids().map_err(rt)?;
                Some(rids.iter().position(|&r| r == rid).unwrap_or_default() as u64)
            }
            None => None,
        };
        let df = s.copy_rows(pos, true).map_err(rt)?;
        self.clip = Some(df.column(col).map_err(rt)?.clone());
        Ok(())
    }

    /// VisiData `ge`: `col_name` := `value` on the selected rows (`:setcol`).
    fn setcol_input_gang(&mut self, col_name: &str, value: &str) -> Result<(), StepErr> {
        let s = &mut self.current_slot_mut()?.sheet;
        if s.view.selected.is_empty() {
            return Ok(());
        }
        s.set_col(col_name, value).map(|_| ()).map_err(StepErr::Runtime)
    }

    fn regex_subst(&mut self, ln: &str, col_name: &str, input: &str) -> Result<(), StepErr> {
        let rt = |e: String| StepErr::Runtime(e);
        let v: serde_json::Value = serde_json::from_str(input).map_err(|e| rt(e.to_string()))?;
        let get = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        // VisiData's default `regex_flags` is `I`
        let before = format!("(?i){}", get("before"));
        let after = visidata_rs::exline::vim_backrefs(&get("after"), true);
        let s = &mut self.current_slot_mut()?.sheet;
        let selected: std::sync::Arc<[u64]> = s.view.selected.iter().collect();
        match ln {
            "addcol-regex-subst" => {
                let name = format!("{col_name}_re");
                s.derive(&name, &format!("CAST(\"{col_name}\" AS VARCHAR)"))
                    .and_then(|()| s.replace(&name, &before, &after, true, None, true))
                    .and_then(|()| s.place_col(&name, Some(col_name)))
                    .map_err(rt)
            }
            _ if selected.is_empty() => Ok(()),
            "setcol-regex-subst" => {
                s.replace(col_name, &before, &after, true, Some(selected), true).map_err(rt)
            }
            _ => {
                let schema = s.view_plan().collect_schema().map_err(|e| rt(e.to_string()))?;
                let text: Vec<String> = schema
                    .iter()
                    .filter(|(_, t)| **t == polars::prelude::DataType::String)
                    .map(|(n, _)| n.to_string())
                    .collect();
                for c in text {
                    s.replace(&c, &before, &after, true, Some(selected.clone()), true)
                        .map_err(rt)?;
                }
                Ok(())
            }
        }
    }

    /// Hide every column whose non-null values are all identical, provided
    /// there's more than one row. Pure visibility op; data plan untouched.
    fn hide_uniform_cols(&mut self) -> Result<(), StepErr> {
        let slot = self.current_slot_mut()?;
        let df = slot.sheet.data_plan().collect().map_err(|e| StepErr::Runtime(e.to_string()))?;
        if df.height() <= 1 {
            return Ok(());
        }
        for name in df.get_column_names().iter().map(|s| s.to_string()).collect::<Vec<_>>() {
            let col = match df.column(&name) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let unique_count = col.unique().map(|c| c.len()).unwrap_or(usize::MAX);
            // n_unique counts null as one value; treat all-null + 1 real = 2.
            // Fast path: ≤1 distinct value means hide.
            if unique_count <= 1 {
                slot.sheet.view.hidden.insert(name);
            }
        }
        Ok(())
    }

    /// VisiData `W` with no key columns: distinct values of `col_name` as headers,
    /// counts as the single data row. First-seen order preserved.
    /// `W`: the app's pivot (key columns × `on`, the `+` aggregators).
    fn pivot(&mut self, on: &str) -> Result<(), StepErr> {
        let id = self.alloc();
        let parent = self.current_slot()?;
        let (keys, aggs) =
            (parent.sheet.view.keys.clone(), visidata_rs::sheet::freq_aggregators(&parent.sheet));
        let sheet = Sheet::pivot_current_from(&parent.sheet, id, &keys, on, &aggs)
            .map_err(StepErr::Runtime)?;
        let name = format!("pivot({on})-{}", parent.name);
        self.push_sheet(name, sheet);
        Ok(())
    }

    fn dup_selected(&mut self) -> Result<(), StepErr> {
        let (name, new_sheet) = {
            let parent_slot = self.current_slot()?;
            if parent_slot.sheet.view.selected.is_empty() {
                return Err(StepErr::Runtime("dup-selected: no rows selected".into()));
            }
            let id = self.next_id;
            let name = format!("sel-{}", parent_slot.name);
            let sheet =
                Sheet::dup_selected_from(&parent_slot.sheet, id).map_err(StepErr::Runtime)?;
            (name, sheet)
        };
        self.next_id += 1;
        self.push_sheet(name, new_sheet);
        Ok(())
    }

    /// VisiData `&` on a data sheet: join current + previous via same core as join-sheets.
    fn join_top2(&mut self, jointype: &str) -> Result<(), StepErr> {
        let cur = self.current.ok_or_else(|| StepErr::Runtime("no current".into()))?;
        let prev = self
            .stack
            .iter()
            .rev()
            .nth(1)
            .copied()
            .ok_or_else(|| StepErr::Runtime("join-sheets-top2: no previous sheet".into()))?;
        let selected = vec![self.loaded[cur].name.clone(), self.loaded[prev].name.clone()];
        self.meta_mode = Some(MetaMode::SheetsStack { selected });
        self.join_sheets(jointype, false)
    }

    /// VisiData `&` join-sheets: consumes the sheets-stack selection and builds
    /// a joined sheet.
    ///
    /// Jointype (`input` field):
    ///   - "append" / "" → vertical concat (diagonal if schemas differ)
    ///   - "inner" / "outer" / "full" / "left" → key-based join on current keys
    ///
    /// Not in sheets-stack mode → error.
    /// `from_stack`: sheets picked on the sheets stack, whose appended columns
    /// VisiData lists in reverse; `join-sheets-top2` keeps [current, previous].
    fn join_sheets(&mut self, jointype: &str, from_stack: bool) -> Result<(), StepErr> {
        let selected = match self.meta_mode.take() {
            Some(MetaMode::SheetsStack { selected }) => selected,
            _ => {
                return Err(StepErr::Runtime("join-sheets outside sheets-stack mode".into()));
            }
        };
        if selected.len() < 2 {
            return Err(StepErr::Runtime(format!(
                "join-sheets needs ≥2 sheets, got {}",
                selected.len()
            )));
        }
        let slot_idxs: Vec<usize> = selected
            .iter()
            .map(|name| {
                self.find_sheet_by_name(name)
                    .ok_or_else(|| StepErr::Runtime(format!("no sheet named '{name}'")))
            })
            .collect::<Result<_, _>>()?;
        // VisiData joins the selected rows of its sheets sheet in its order:
        // the most recently active sheet first
        let mut slot_idxs = slot_idxs;
        let selected = if from_stack {
            let recency = |i: &usize| std::cmp::Reverse(self.stack.iter().position(|s| s == i));
            let mut paired: Vec<(usize, String)> = slot_idxs.into_iter().zip(selected).collect();
            paired.sort_by_key(|(i, _)| recency(i));
            slot_idxs = paired.iter().map(|(i, _)| *i).collect();
            paired.into_iter().map(|(_, n)| n).collect()
        } else {
            selected
        };
        let jt = if jointype.is_empty() { "inner" } else { jointype };
        let result = match jt {
            "append" => {
                // VisiData tags each row with origin_sheet. Prepend an
                // `origin_sheet` lit() column before concat so each slice
                // keeps its source name.
                let plans: Vec<LazyFrame> = slot_idxs
                    .iter()
                    .map(|&i| {
                        let name = self.loaded[i].name.clone();
                        self.loaded[i]
                            .sheet
                            .data_plan()
                            .with_column(lit(name).alias("origin_sheet"))
                    })
                    .collect();
                concat(
                    &plans,
                    UnionArgs {
                        parallel: true,
                        rechunk: true,
                        to_supertypes: true,
                        diagonal: true,
                        from_partitioned_ds: false,
                        strict: false,
                        maintain_order: true,
                    },
                )
                .map_err(|e| StepErr::Runtime(e.to_string()))?
                // col_order hint set after the push below
            }
            // VisiData `concat` (#3208): rows stacked, columns paired by
            // position, names from the first sheet.
            "concat" => {
                let names = |i: usize| -> Result<Vec<String>, StepErr> {
                    let schema = self.loaded[i]
                        .sheet
                        .data_plan()
                        .collect_schema()
                        .map_err(|e| StepErr::Runtime(e.to_string()))?;
                    Ok(schema.iter_names().map(|n| n.to_string()).collect())
                };
                let first = names(slot_idxs[0])?;
                let mut plans = Vec::new();
                for &i in &slot_idxs {
                    let these = names(i)?;
                    if these.len() != first.len() {
                        return Err(StepErr::Runtime("concat: column counts differ".into()));
                    }
                    let renamed: Vec<Expr> = these
                        .iter()
                        .zip(&first)
                        .map(|(t, f)| col(t.as_str()).alias(f.as_str()))
                        .collect();
                    let origin = lit(self.loaded[i].name.clone()).alias("origin_sheet");
                    plans
                        .push(self.loaded[i].sheet.data_plan().select(renamed).with_column(origin));
                }
                let args = UnionArgs { to_supertypes: true, ..Default::default() };
                concat(&plans, args).map_err(|e| StepErr::Runtime(e.to_string()))?
            }
            // VisiData joins each sheet on its *own* key columns, pairing the
            // ith key of sheet N with the ith key of sheet N+1. Allows joining
            // sheets whose key columns have different names.
            _ => {
                let first = &self.loaded[slot_idxs[0]];
                let left_keys = first.sheet.view.keys.clone();
                if left_keys.is_empty() {
                    return Err(StepErr::Runtime(format!(
                        "join-sheets {jt}: first sheet has no key columns"
                    )));
                }
                let how = match jt {
                    "inner" => JoinType::Inner,
                    "outer" | "left" | "extend" => JoinType::Left,
                    "full" | "merge" => JoinType::Full,
                    other => {
                        return Err(StepErr::Runtime(format!(
                            "join-sheets: unsupported jointype '{other}'"
                        )));
                    }
                };
                let left_exprs: Vec<_> = left_keys.iter().map(|k| col(k.as_str())).collect();
                let mut acc = first.sheet.data_plan();
                for &i in slot_idxs.iter().skip(1) {
                    let right_keys = &self.loaded[i].sheet.view.keys;
                    if right_keys.len() < left_keys.len() {
                        return Err(StepErr::Runtime(format!(
                            "join-sheets {jt}: sheet '{}' has {} key(s), need ≥{}",
                            self.loaded[i].name,
                            right_keys.len(),
                            left_keys.len()
                        )));
                    }
                    let right_exprs: Vec<_> =
                        right_keys.iter().take(left_keys.len()).map(|k| col(k.as_str())).collect();
                    // VisiData's order, as `Sheet::join_from`: keys as first
                    // seen (left, then right-only), each key's rows together.
                    let numbered = |p: LazyFrame, keys: &[Expr], row: &str, first: &str| {
                        let min = col(row).cast(DataType::Int64).min().over(keys);
                        min.map(|m| p.with_row_index(row, None).with_column(m.alias(first)))
                            .map_err(|e| StepErr::Runtime(e.to_string()))
                    };
                    let l = numbered(acc, &left_exprs, "__vdrs_l", "__vdrs_lk")?;
                    let mut right = self.loaded[i].sheet.data_plan();
                    if jt == "extend" {
                        // VisiData names every extended column `<sheet>_<column>`
                        let names: Vec<String> = right
                            .collect_schema()
                            .map_err(|e| StepErr::Runtime(e.to_string()))?
                            .iter_names()
                            .filter(|n| !right_keys.iter().any(|k| k == n.as_str()))
                            .map(|n| n.to_string())
                            .collect();
                        let to: Vec<String> =
                            names.iter().map(|n| format!("{}_{n}", self.loaded[i].name)).collect();
                        right = right.rename(names, to, true);
                    }
                    let r = numbered(right, &right_exprs, "__vdrs_r", "__vdrs_rk")?;
                    acc = l
                        .join(
                            r,
                            left_exprs.clone(),
                            right_exprs,
                            JoinArgs {
                                maintain_order: MaintainOrderJoin::LeftRight,
                                ..JoinArgs::new(how.clone())
                                    .with_coalesce(JoinCoalesce::CoalesceColumns)
                            },
                        )
                        .sort_by_exprs(
                            [
                                col("__vdrs_lk").fill_null(col("__vdrs_rk") + lit(1i64 << 40)),
                                col("__vdrs_l"),
                                col("__vdrs_r"),
                            ],
                            SortMultipleOptions::default()
                                .with_nulls_last(true)
                                .with_maintain_order(true),
                        )
                        .drop(cols(["__vdrs_l", "__vdrs_lk", "__vdrs_r", "__vdrs_rk"]));
                    // VisiData `merge`: for each non-key col colliding with the
                    // right side (suffixed `_right` by Polars), prefer the right
                    // value, fall back to left when right is null. Then drop the
                    // `_right` variant. Keys already coalesced above.
                    if jt == "merge" {
                        let schema = acc
                            .clone()
                            .collect_schema()
                            .map_err(|e| StepErr::Runtime(e.to_string()))?;
                        let names: Vec<String> =
                            schema.iter_names().map(|n| n.to_string()).collect();
                        let right_dups: Vec<String> = names
                            .iter()
                            .filter_map(|n| n.strip_suffix("_right").map(String::from))
                            .filter(|base| names.iter().any(|n| n == base))
                            .collect();
                        if !right_dups.is_empty() {
                            let coalesce_exprs: Vec<Expr> = right_dups
                                .iter()
                                .map(|base| {
                                    let right_name = format!("{base}_right");
                                    when(col(right_name.as_str()).is_null())
                                        .then(col(base.as_str()))
                                        .otherwise(col(right_name.as_str()))
                                        .alias(base.as_str())
                                })
                                .collect();
                            let drop_cols: Vec<String> =
                                right_dups.iter().map(|b| format!("{b}_right")).collect();
                            acc = acc.with_columns(coalesce_exprs).drop(cols(drop_cols));
                        }
                    }
                }
                acc
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let joined_name = selected.join("+"); // VisiData's name
        let first = &self.loaded[slot_idxs[0]];
        // VisiData's join keeps first-sheet's keys on the result so subsequent
        // sort-keys / column-order reflect them. Inherit here.
        let inherited_keys = first.sheet.view.keys.clone();
        // a derived sheet: read-only, as in the app (S-18 D3)
        let origin = Origin::Join { left: first.sheet.id, right_name: String::new() };
        let mut joined = Sheet::child(&first.sheet, id, joined_name.clone(), result, origin);
        // two sheets on same-named keys: the app's join, whose edits write
        // back to its source rows (S-45 B)
        if let [a, b] = slot_idxs[..]
            && !matches!(jt, "append" | "concat")
            && self.loaded[a].sheet.view.keys == self.loaded[b].sheet.view.keys
        {
            let how = if jt == "outer" { "left" } else { jt };
            let keys = self.loaded[a].sheet.view.keys.clone();
            let mut j =
                Sheet::join_from(&self.loaded[a].sheet, id, &self.loaded[b].sheet, &keys, how)
                    .map_err(StepErr::Runtime)?;
            j.name = joined_name.clone();
            joined = j;
        }
        self.push_sheet(joined_name, joined);
        if let Some(slot) = self.loaded.last_mut() {
            slot.sheet.view.keys = inherited_keys;
            if jt == "append" || jt == "concat" {
                slot.sheet.view.hidden.insert("origin_sheet".into()); // width 0 (#2929)
            }
        }
        // For append: enumerate non-key cols in REVERSE selection order to
        // match VisiData output (data1's cols appear before data2's when
        // selected=[data2, data1]).
        if jt == "append" {
            let mut col_order: Vec<String> = Vec::new();
            let keys: HashSet<&str> =
                self.loaded.last().unwrap().sheet.view.keys.iter().map(String::as_str).collect();
            // the joined sheets in order (a stack's by recency, above)
            let order: Vec<usize> = slot_idxs.clone();
            for &i in &order {
                let schema = match self.loaded[i].sheet.data_plan().collect_schema() {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                for name in schema.iter_names() {
                    let n = name.to_string();
                    if !keys.contains(n.as_str()) && n != "origin_sheet" && !col_order.contains(&n)
                    {
                        col_order.push(n);
                    }
                }
            }
            // the sheet's own column order, so later slides move it (S-34)
            if let Some(slot) = self.loaded.last_mut() {
                slot.sheet.set_order(&col_order);
            }
        }
        Ok(())
    }

    fn final_frame(&self) -> Result<DataFrame, String> {
        let slot = self.current_slot().map_err(|e| match e {
            StepErr::Runtime(m) => m,
            _ => "no active sheet".into(),
        })?;
        // The app's own query: casts, filter, stable sort, hide, keys first.
        let mut df = match &slot.sheet.origin {
            Origin::Columns { cols } => self.visidata_columns(cols, slot.name == "all_columns")?,
            _ => slot.sheet.save_plan().collect().map_err(|e| e.to_string())?,
        };
        let shown: Vec<String> = df.get_column_names().into_iter().map(|s| s.to_string()).collect();
        // VisiData's join columns: keys, then `origin_sheet`, then the rest.
        let keys = slot.sheet.view.keys.iter();
        let mut order: Vec<String> = Vec::with_capacity(shown.len());
        for n in keys.chain(std::iter::once(&"origin_sheet".to_string())).chain(&shown) {
            if shown.contains(n) && !order.contains(n) {
                order.push(n.clone());
            }
        }
        if order != shown {
            df = df.select(order).map_err(|e| e.to_string())?;
        }
        // VisiData's describe types sum, mean and stdev as float: `{:.2f}`.
        if matches!(slot.sheet.origin, Origin::Describe { .. }) {
            for c in ["sum", "mean", "stdev"] {
                let Ok(s) = df.column(c).map(|s| s.as_materialized_series().clone()) else {
                    continue;
                };
                let Ok(s) = s.cast(&DataType::String) else {
                    continue;
                };
                let text: StringChunked = s
                    .str()
                    .map_err(|e| e.to_string())?
                    .iter()
                    .map(|v| {
                        v.map(|v| match v.parse::<f64>() {
                            Ok(f) => format!("{f:.2}"),
                            Err(_) => v.to_string(),
                        })
                    })
                    .collect();
                df.with_column(text.with_name(c.into()).into_column())
                    .map_err(|e| e.to_string())?;
            }
        }
        // A pivot's float aggregates (`mean`, …) are VisiData floats: `{:.2f}`.
        if matches!(slot.sheet.origin, Origin::Pivot { .. }) {
            let floats: Vec<String> = df
                .columns()
                .iter()
                .filter(|c| c.dtype().is_float())
                .map(|c| c.name().to_string())
                .collect();
            for c in floats {
                let f = df
                    .column(&c)
                    .map_err(|e| e.to_string())?
                    .f64()
                    .map_err(|e| e.to_string())?
                    .clone();
                let text: StringChunked = f.iter().map(|v| v.map(|v| format!("{v:.2}"))).collect();
                df.with_column(text.with_name(c.as_str().into()).into_column())
                    .map_err(|e| e.to_string())?;
            }
        }
        // VisiData saves display values: a column's fmtstr (S-32) rounds it.
        for (c, d) in &slot.sheet.view.precision {
            let Ok(s) = df.column(c).map(|s| s.as_materialized_series().clone()) else {
                continue;
            };
            let Ok(f) = s.f64() else { continue };
            let text: StringChunked =
                f.iter().map(|v| v.map(|v| format!("{v:.*}", *d as usize))).collect();
            df.with_column(text.with_name(c.as_str().into()).into_column())
                .map_err(|e| e.to_string())?;
        }
        // … a date column's strftime `fmtstr` writes its dates …
        for (c, fmt) in &slot.sheet.view.fmtstrs {
            let Ok(s) = df.column(c).map(|s| s.as_materialized_series().clone()) else {
                continue;
            };
            if s.dtype().is_temporal() {
                let text = s.strftime(fmt).map_err(|e| e.to_string())?;
                df.with_column(text.into_column()).map_err(|e| e.to_string())?;
            }
        }
        // … and a value map's texts (S-101).
        for (c, map) in &slot.sheet.view.enums {
            let Ok(s) = df.column(c).and_then(|s| s.cast(&DataType::String)) else {
                continue;
            };
            let map: HashMap<&str, &str> =
                map.split_whitespace().filter_map(|kv| kv.split_once('=')).collect();
            let text: StringChunked = (s.str().map_err(|e| e.to_string())?.iter())
                .map(|v| v.map(|v| map.get(v).copied().unwrap_or(v).to_string()))
                .collect();
            df.with_column(text.with_name(c.as_str().into()).into_column())
                .map_err(|e| e.to_string())?;
        }

        // VisiData saves a list as Python shows it: `[1, 2, 3]`, `['a', 'b']`.
        let lists: Vec<String> = df
            .columns()
            .iter()
            .filter(|c| matches!(c.dtype(), DataType::List(_)))
            .map(|c| c.name().to_string())
            .collect();
        for c in lists {
            let l = df
                .column(&c)
                .map_err(|e| e.to_string())?
                .list()
                .map_err(|e| e.to_string())?
                .clone();
            let text: StringChunked = l
                .amortized_iter()
                .map(|v| {
                    v.map(|s| {
                        let items: Vec<String> = s
                            .as_ref()
                            .iter()
                            .map(|a| match a {
                                AnyValue::Null => "None".into(),
                                AnyValue::String(t) => format!("'{t}'"),
                                AnyValue::StringOwned(t) => format!("'{t}'"),
                                AnyValue::Boolean(b) => if b { "True" } else { "False" }.into(),
                                a => a.to_string(),
                            })
                            .collect();
                        format!("[{}]", items.join(", "))
                    })
                })
                .collect();
            df.with_column(text.with_name(c.as_str().into()).into_column())
                .map_err(|e| e.to_string())?;
        }
        // VisiData's bools as Python prints them: `True`/`False`.
        let bools: Vec<String> = df
            .columns()
            .iter()
            .filter(|c| c.dtype() == &DataType::Boolean)
            .map(|c| c.name().to_string())
            .collect();
        for c in bools {
            let b = df
                .column(&c)
                .map_err(|e| e.to_string())?
                .bool()
                .map_err(|e| e.to_string())?
                .clone();
            let text: StringChunked =
                b.iter().map(|v| v.map(|v| if v { "True" } else { "False" })).collect();
            df.with_column(text.with_name(c.as_str().into()).into_column())
                .map_err(|e| e.to_string())?;
        }

        Ok(df)
    }
}

/// `df` as a TSV without quotes, to compare with a golden.
fn frame_tsv(df: &DataFrame) -> Result<String, String> {
    let mut buf = Vec::new();
    CsvWriter::new(&mut buf)
        .with_separator(b'\t')
        .include_header(true)
        .with_quote_style(QuoteStyle::Never)
        .finish(&mut df.clone())
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

impl Replay {
    /// A columns sheet as VisiData prints it: `width` = widest text + 2 (empty
    /// when hidden), `type` only when set, an empty `fmtstr`, `value` from the
    /// first row. vdrs measures widths on screen and always names the type.
    fn visidata_columns(&self, cols: &[(SheetId, String)], all: bool) -> Result<DataFrame, String> {
        let err = |e: PolarsError| e.to_string();
        let mut out: [Vec<Option<String>>; 8] = Default::default();
        for (id, name) in cols {
            let slot = self.loaded.iter().find(|l| l.sheet.id == *id).ok_or("sheet gone")?;
            let s = &slot.sheet;
            let v = &s.view;
            let df = s.data_plan().collect().map_err(err)?;
            let view = s.view_plan().collect().map_err(err)?;
            let texts_of = |name: &str| -> Vec<String> {
                match view.column(name).or_else(|_| df.column(name)) {
                    Ok(c) => (0..c.len())
                        .map(|i| c.get(i).map(|a| av_display(&a)).unwrap_or_default())
                        .collect(),
                    Err(_) => Vec::new(),
                }
            };
            let measure = |name: &str| {
                let width = texts_of(name).iter().map(|t| t.chars().count()).max();
                width.unwrap_or(0).max(name.chars().count()) + 2
            };
            let texts = texts_of(name);
            // `'`'s copy keeps its column's width (VisiData copies the column)
            let width = match name.strip_suffix("_frozen") {
                Some(base) if view.column(base).is_ok() => measure(base),
                _ => measure(name),
            };
            // a copy (`"`, `g"`) keeps its parent's column widths (S-38 B)
            let parent_width = match s.state.lineage.as_deref() {
                Some(l) if matches!(l.how, Derivation::Copy | Derivation::Rids(_)) => {
                    let p = l.parent.view_plan().collect().map_err(err)?;
                    p.column(name).ok().map(|c| {
                        let w = (0..c.len())
                            .map(|i| c.get(i).map(|a| av_display(&a).chars().count()).unwrap_or(0))
                            .max()
                            .unwrap_or(0);
                        w.max(name.chars().count()) + 2
                    })
                }
                _ => None,
            };
            let width = width.max(parent_width.unwrap_or(0));
            let currency = s
                .state
                .steps
                .iter()
                .any(|st| matches!(st, PlanStep::Currency { column, .. } if column == name));
            let ty =
                v.type_casts.iter().rev().find(|(c, _)| c == name).map(|(_, d)| match &d.dtype {
                    DataType::Int64 => "int",
                    DataType::Float64 => "float",
                    DataType::Date => "date",
                    _ => "str",
                });
            let ty = if currency { Some("currency") } else { ty };
            let order = v.sort.iter().position(|k| k.column == *name).map(|i| {
                let i = i as i64 + 1;
                if v.sort[i as usize - 1].order == SortOrder::Desc { -i } else { i }
            });
            let aggs: Vec<&str> =
                v.aggregators.iter().filter(|(c, _)| c == name).map(|(_, a)| a.as_str()).collect();
            let row = [
                Some(slot.name.clone()),
                Some(name.clone()),
                (!v.hidden.contains(name)).then(|| width.to_string()),
                ty.map(String::from),
                None,
                texts.first().cloned(),
                (!aggs.is_empty()).then(|| aggs.join(" ")),
                order.map(|o| o.to_string()),
            ];
            for (col, val) in out.iter_mut().zip(row) {
                col.push(val);
            }
        }
        let names =
            ["sheet", "name", "width", "type", "fmtstr", "value", "aggregators", "sortorder"];
        let columns: Vec<Column> = names
            .iter()
            .zip(out)
            .skip(if all { 0 } else { 1 })
            .map(|(n, v)| Column::new((*n).into(), v))
            .collect();
        DataFrame::new_infer_height(columns).map_err(err)
    }
}

fn av_display(av: &AnyValue) -> String {
    match av {
        AnyValue::Null => String::new(),
        AnyValue::String(s) => (*s).to_string(),
        AnyValue::StringOwned(s) => s.as_str().to_string(),
        other => other.to_string(),
    }
}

fn find_by_key(df: &DataFrame, keys: &[String], target: &str) -> Result<usize, StepErr> {
    if keys.is_empty() {
        return Err(StepErr::Runtime(format!("cannot locate row '{target}': no key columns set")));
    }
    // Phase 1.5 scope: single-key lookup via string compare. Composite keys later.
    // Cast the lookup column to String so Date/Int/Float columns match their
    // ISO/decimal cmdlog representation (`2018-07-03`, `42`, `3.14`).
    let col_s = df
        .column(keys[0].as_str())
        .map_err(|e| StepErr::Runtime(e.to_string()))?
        .cast(&DataType::String)
        .map_err(|e| StepErr::Runtime(e.to_string()))?;
    for i in 0..col_s.len() {
        let v = col_s.get(i).map(|v| av_display(&v)).unwrap_or_default();
        if v == target {
            return Ok(i);
        }
    }
    Err(StepErr::Runtime(format!("no row with {}='{target}'", keys[0])))
}

/// Row id of a cmdlog row reference, looked up in the sheet's view (casts
/// applied, so a `@` key matches `2018-07-03`): key value, else view index.
fn view_rid(s: &Sheet, target: &str) -> Result<u64, StepErr> {
    // `キ` marks a key value; a bare number is a row index, keys or not
    let keyed = target.starts_with('キ') || target.parse::<usize>().is_err();
    let target = target.strip_prefix('キ').unwrap_or(target);
    let rt = |e: PolarsError| StepErr::Runtime(e.to_string());
    // VisiData's rowname: the key values joined with `,`
    let parts: Vec<&str> = match s.view.keys.len() {
        0 | 1 => vec![target],
        n => target.splitn(n, ',').collect(),
    };
    if keyed
        && !target.is_empty()
        && parts.len() == s.view.keys.len().max(1)
        && !s.view.keys.is_empty()
    {
        let mut hit: Option<Vec<u64>> = None;
        for (k, v) in s.view.keys.iter().zip(&parts) {
            let rids = s.rids_with_values(k, &[AnyValue::String(v)]).map_err(rt)?;
            hit = Some(match hit {
                None => rids,
                Some(h) => h.into_iter().filter(|r| rids.contains(r)).collect(),
            });
        }
        if let Some(&rid) = hit.as_ref().and_then(|h| h.first()) {
            return Ok(rid);
        }
    }
    let rids = s.view_rids().map_err(rt)?;
    let i = if target.is_empty() { Some(0) } else { target.parse::<usize>().ok() };
    i.and_then(|i| rids.get(i).copied()).ok_or_else(|| {
        StepErr::Runtime(format!("cannot locate row '{target}' (keys={:?})", s.view.keys))
    })
}

/// Resolve a VisiData row identifier to a DataFrame row index.
///
/// VisiData encodes row identifiers in cmdlog with a `キ` (U+30AD) marker
/// before the key value — strip it. Why `キ`? VisiData convention; see
/// `visidata/_commands.py` row-reference encoding.
///
/// Rules after prefix-strip:
///   - empty string → row 0 (unkeyed sheets at the top of file)
///   - any string on a keyed sheet → `find_by_key`
///   - integer-looking string → row index (fallback for unkeyed sheets)
fn resolve_row(df: &DataFrame, keys: &[String], target: &str) -> Result<usize, StepErr> {
    let target = target.strip_prefix('キ').unwrap_or(target);
    if target.is_empty() {
        return Ok(0);
    }
    if !keys.is_empty()
        && let Ok(i) = find_by_key(df, keys, target)
    {
        return Ok(i);
    }
    if let Ok(i) = target.parse::<usize>()
        && i < df.height()
    {
        return Ok(i);
    }
    Err(StepErr::Runtime(format!("cannot locate row '{target}' (keys={keys:?})")))
}

fn normalize(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let lines: Vec<&str> = s.lines().map(|l| l.trim_end()).collect();
    let joined = lines.join("\n");
    let trimmed = joined.trim_end_matches('\n');
    format!("{trimmed}\n")
}

/// A `set-option` that changes nothing the replay compares: how VisiData draws,
/// asks, undoes or makes test data, a default set again, or a sheet type that
/// has the value built in. Any other option the replay does not model stops
/// the file.
fn unused_option(r: &CmdlogRow) -> bool {
    match r.row.as_str() {
        "default_width" | "confirm" | "faker_salt" | "npy_allow_pickle" | "undo" => true,
        "regex_skip" => r.input.is_empty(),
        "encoding_errors" => r.input == "replace",
        "delimiter" | "row_delimiter" => r.col == "UsvSheet",
        name => name.starts_with("disp_"),
    }
}

/// Digits that a number drops: `0012` and `+5` are text (an id, a code), so
/// `12` in their place is lost data.
fn is_text_number(s: &str) -> bool {
    let digits = s.strip_prefix('-').unwrap_or(s);
    s.starts_with('+')
        || digits.strip_prefix('0').is_some_and(|d| d.starts_with(|c: char| c.is_ascii_digit()))
}

/// Loose line equality: tab-split, each cell string-equal OR numerically equal
/// (parses as f64 on both sides, within 1e-9). Covers VisiData's trailing-zero
/// float formatting (`999.50` vs Polars `999.5`) without wholesale ignoring
/// numeric content.
fn eq_loose(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ac: Vec<&str> = a.split('\t').collect();
    let bc: Vec<&str> = b.split('\t').collect();
    if ac.len() != bc.len() {
        return false;
    }
    ac.iter().zip(bc.iter()).all(|(x, y)| {
        if x == y {
            return true;
        }
        if is_text_number(x) || is_text_number(y) {
            return false;
        }
        match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(xf), Ok(yf)) => {
                xf == yf
                    || (xf - yf).abs() <= 1e-9 * xf.abs().max(yf.abs()).max(1.0)
                    // VisiData shows a float as `%.2f` (disp_float_fmt)
                    || x.split_once('.').is_some_and(|(_, d)| d.len() == 2) && format!("{yf:.2}") == *x
            }
            _ => false,
        }
    })
}

fn tsv_eq(want: &str, got: &str) -> bool {
    let w: Vec<&str> = want.lines().collect();
    let g: Vec<&str> = got.lines().collect();
    w.len() == g.len() && w.iter().zip(g.iter()).all(|(a, b)| eq_loose(a, b))
}

/// The quarantined stems. Each line is `stem  # reason`; a line with no
/// reason panics, so every quarantined file stays explained.
fn load_quarantine(p: &Path) -> HashSet<String> {
    let Ok(text) = fs::read_to_string(p) else {
        return HashSet::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (stem, reason) = l.split_once('#').unwrap_or((l, ""));
            assert!(!reason.trim().is_empty(), "{}: `{l}` needs a `# reason`", p.display());
            stem.trim().to_string()
        })
        .collect()
}

/// Golden formats the replay compares, first found wins. VisiData saves the
/// final sheet in the golden's format; `golden_as_tsv` reads it back as TSV.
const GOLDEN_EXTS: [&str; 11] =
    ["tsv", "csv", "json", "jsonl", "jsonla", "usv", "txt", "lsv", "html", "md", "fixed"];

/// A golden as the TSV `frame_tsv` writes. CSV cells stay text; JSON rows
/// are objects whose keys, in first-seen order, are the columns (VisiData's
/// saver leaves out null cells, so a missing key is an empty cell); nested
/// values are their JSON text.
fn golden_as_tsv(path: &Path, text: String) -> Option<String> {
    let rows: Vec<Vec<String>> = match path.extension()?.to_str()? {
        // VisiData's `.txt` is a TSV, or the values of one column with no names
        "tsv" => return Some(text),
        "txt" if text.lines().next()?.contains('\t') => return Some(text),
        "txt" => return None,
        "usv" => {
            let rows = text.split('␞').map(|r| r.trim_matches('\n')).filter(|r| !r.is_empty());
            rows.map(|r| r.split('␟').map(String::from).collect()).collect()
        }
        "jsonla" => {
            let rows = text.lines().map(serde_json::from_str::<Vec<serde_json::Value>>);
            let rows = rows.collect::<Result<Vec<_>, _>>().ok()?;
            rows.iter().map(|r| r.iter().map(json_cell).collect()).collect()
        }
        "lsv" => {
            let records = text.split("\n\n").filter(|r| !r.trim().is_empty());
            let records: Vec<Vec<(&str, &str)>> =
                records.map(|r| r.lines().filter_map(|l| l.split_once(": ")).collect()).collect();
            let head = records.first()?.iter().map(|(n, _)| n.to_string()).collect();
            let body = records.iter().map(|r| r.iter().map(|(_, v)| v.to_string()).collect());
            std::iter::once(head).chain(body).collect()
        }
        "html" => {
            let cells = |row: &str| {
                let row = row.replace("<th>", "<td>");
                row.split("<td>").skip(1).map(|c| html_text(c.split("</t").next()?)).collect()
            };
            text.split("<tr>").skip(1).map(cells).collect::<Option<_>>()?
        }
        "md" => {
            let mut rows = text.lines().filter(|l| l.starts_with('|')).map(markdown_cells);
            let head = rows.next()?;
            std::iter::once(head).chain(rows.skip(1)).collect()
        }
        // the header's words start the columns; VisiData pads by characters
        "fixed" => {
            let lines: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
            let head = lines.first()?;
            let starts: Vec<usize> = (0..head.len())
                .filter(|&i| head[i] != ' ' && (i == 0 || head[i - 1] == ' '))
                .collect();
            let cut = |l: &Vec<char>| {
                let cells = starts.iter().enumerate().map(|(k, &from)| {
                    let to = starts.get(k + 1).copied().unwrap_or(l.len()).min(l.len());
                    l[from.min(to)..to].iter().collect::<String>().trim().to_string()
                });
                cells.collect()
            };
            lines.iter().map(cut).collect()
        }
        "csv" => {
            let df = CsvReadOptions::default()
                .with_infer_schema_length(Some(0))
                .into_reader_with_file_handle(std::io::Cursor::new(text.into_bytes()))
                .finish()
                .ok()?;
            let head = df.get_column_names().iter().map(|n| n.to_string()).collect();
            let body = (0..df.height()).map(|i| {
                df.columns()
                    .iter()
                    .map(|c| {
                        c.get(i)
                            .ok()
                            .and_then(|v| v.get_str().map(str::to_string))
                            .unwrap_or_default()
                    })
                    .collect()
            });
            std::iter::once(head).chain(body).collect()
        }
        ext => {
            let objs: Vec<serde_json::Map<String, serde_json::Value>> = if ext == "json" {
                serde_json::from_str(&text).ok()?
            } else {
                let lines = text.lines().filter(|l| !l.trim().is_empty());
                lines.map(serde_json::from_str).collect::<Result<_, _>>().ok()?
            };
            let mut cols: Vec<String> = Vec::new();
            for k in objs.iter().flat_map(|o| o.keys()) {
                if !cols.contains(k) {
                    cols.push(k.clone());
                }
            }
            let cell = |v: Option<&serde_json::Value>| v.map(json_cell).unwrap_or_default();
            let body = objs.iter().map(|o| cols.iter().map(|c| cell(o.get(c))).collect());
            std::iter::once(cols.clone()).chain(body).collect()
        }
    };
    Some(rows.iter().map(|r| r.join("\t") + "\n").collect())
}

fn json_cell(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// The cell text VisiData escaped with `html.escape` and `&#N;`.
fn html_text(cell: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = cell;
    while let Some((text, after)) = rest.split_once('&') {
        let (name, tail) = after.split_once(';')?;
        out.push_str(text);
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "#x27" => '\'',
            n => char::from_u32(n.strip_prefix('#')?.parse().ok()?)?,
        });
        rest = tail;
    }
    out.push_str(rest);
    Some(out)
}

fn trim_cells(tsv: &str) -> String {
    let line = |l: &str| l.split('\t').map(str::trim).collect::<Vec<_>>().join("\t") + "\n";
    tsv.lines().map(line).collect()
}

/// `:save` writes `df` in each text format that VisiData left a golden of
/// (S-100): both files hold the same cells.
fn saved_as_visidata(df: &DataFrame, corpus: &Path, stem: &str) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    for ext in ["txt", "usv", "jsonla", "lsv", "html", "md"] {
        let name = format!("{stem}.{ext}");
        let golden = corpus.join("golden").join(&name);
        let Ok(want) = fs::read_to_string(&golden) else { continue };
        let ours = dir.path().join(&name);
        visidata_rs::sheet::save_frame(df.clone(), &ours)?;
        let got = fs::read_to_string(&ours).map_err(|e| e.to_string())?;
        let read = |text| golden_as_tsv(&golden, text).map(|t| normalize(&trim_cells(&t)));
        let (Some(want), Some(got)) = (read(want), read(got)) else {
            return Err(format!("save .{ext}: unreadable"));
        };
        if !tsv_eq(&want, &got) {
            return Err(format!("save .{ext}: {}", short_diff(&want, &got)));
        }
    }
    Ok(())
}

/// The cells of a pipe table's row, without padding and escapes.
fn markdown_cells(line: &str) -> Vec<String> {
    let (mut cells, mut cell) = (Vec::new(), String::new());
    let mut chars = line.chars().skip(1);
    while let Some(c) = chars.next() {
        match c {
            '\\' => cell.extend(chars.next()),
            '|' => cells.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    cells
}

/// Why a file has no golden in `GOLDEN_EXTS`: VisiData runs `-nosave`, `-manual`,
/// `-broken` and `quit-perf` for their assertions only; the others save to
/// a format the replay doesn't compare (`.png`, `.dot`, …).
fn no_golden_reason(corpus: &Path, stem: &str) -> String {
    let mut exts: Vec<String> = fs::read_dir(corpus.join("golden"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_stem().and_then(|s| s.to_str()) == Some(stem))
        .filter_map(|p| p.extension().and_then(|x| x.to_str()).map(str::to_string))
        .collect();
    exts.sort();
    if exts.is_empty() {
        "assertion-only (no golden in VisiData)".into()
    } else {
        format!("golden is .{}", exts.join(" ."))
    }
}

fn short_diff(want: &str, got: &str) -> String {
    let w: Vec<&str> = want.lines().collect();
    let g: Vec<&str> = got.lines().collect();
    let n = w.len().max(g.len());
    let mut out = format!("rows want={} got={}", w.len(), g.len());
    let mut shown = 0;
    for i in 0..n {
        let wl = w.get(i).copied().unwrap_or("<EOF>");
        let gl = g.get(i).copied().unwrap_or("<EOF>");
        if wl != gl {
            out.push_str(&format!("\n    line {}: want={wl:?} got={gl:?}", i + 1));
            shown += 1;
            if shown >= 3 {
                out.push_str("\n    …");
                break;
            }
        }
    }
    out
}

#[test]
fn json_and_csv_goldens_read_as_tsv() {
    let json = r#"[
{"a": "x", "n": 2.0, "l": [1]},
{"a": "y"}
]"#;
    let got = golden_as_tsv(Path::new("g.json"), json.into()).unwrap();
    assert_eq!(got, "a\tn\tl\nx\t2.0\t[1]\ny\t\t\n");
    let got = golden_as_tsv(Path::new("g.jsonl"), "{\"a\": 1}\n{\"b\": null}\n".into()).unwrap();
    assert_eq!(got, "a\tb\n1\t\n\t\n");
    let got = golden_as_tsv(Path::new("g.csv"), "A,B\n\"x,y\",\n".into()).unwrap();
    assert_eq!(got, "A\tB\nx,y\t\n");
}

#[test]
fn vd_replay_corpus() {
    // `just setup` fetches the pinned checkout and the justfile points here.
    let corpus = std::env::var_os("VDRS_VISIDATA").map(|d| PathBuf::from(d).join("tests"));
    let Some(corpus) = corpus.filter(|c| c.exists()) else {
        assert!(
            std::env::var_os("VDRS_REQUIRE_TOOLS").is_none(),
            "VDRS_REQUIRE_TOOLS: no VisiData corpus at $VDRS_VISIDATA/tests; run `just setup`"
        );
        eprintln!("vd_replay: skipping — set VDRS_VISIDATA to a saulpw/visidata checkout");
        return;
    };
    let corpus = corpus.as_path();
    let root = corpus.parent().unwrap().to_path_buf();
    run_corpus(corpus, root, Path::new("tests/vd_replay"), MIN_PASS, false);
}

/// S-47: our scripts on our data, goldens written by VisiData itself
/// (`just vd-golden`). Strict: every file passes unless quarantined.
#[test]
fn vd_replay_local() {
    let dir = Path::new("tests/vd_local");
    run_corpus(dir, PathBuf::from("."), dir, 0, true);
}

/// Replay every script in `corpus` (paths in it resolve against `root`) and
/// compare with `corpus/golden`. `meta` holds `quarantine.txt` and
/// `triage.txt`. `strict`: a SKIP, UNTESTABLE or missing golden fails too.
fn run_corpus(corpus: &Path, root: PathBuf, meta: &Path, min_pass: usize, strict: bool) {
    let visidata_root = root;
    // Triage: run quarantined files too, record every file's first blocker in
    // `<meta>/triage.txt`, assert nothing (S-25 P0).
    let triage = std::env::var("VDRS_REPLAY_TRIAGE").is_ok();
    let quarantine =
        if triage { HashSet::new() } else { load_quarantine(&meta.join("quarantine.txt")) };
    let mut outcomes: BTreeMap<String, String> = BTreeMap::new();

    let mut pass = 0usize;
    let mut skip: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut fail: Vec<(String, String)> = Vec::new();
    let mut quarantined = 0usize;
    let mut no_golden = 0usize;
    let mut untestable: BTreeMap<String, usize> = BTreeMap::new();

    let mut entries: Vec<PathBuf> = fs::read_dir(corpus)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            matches!(p.extension().and_then(|x| x.to_str()), Some("vd") | Some("vdj") | Some("vdx"))
        })
        .collect();
    entries.sort();

    let mut stale: Vec<String> = Vec::new();
    for cmd_path in entries {
        let stem = cmd_path.file_stem().unwrap().to_string_lossy().into_owned();
        let outcome = replay_file(&cmd_path, &stem, corpus, &visidata_root);
        outcomes.insert(stem.clone(), outcome.line());
        // A quarantined file still runs, so a fix that makes it pass shows up.
        if quarantine.contains(&stem) {
            match outcome {
                Outcome::Pass => stale.push(stem),
                _ => quarantined += 1,
            }
            continue;
        }
        match outcome {
            Outcome::Pass => {
                pass += 1;
                if std::env::var("VDRS_REPLAY_VERBOSE").is_ok() {
                    eprintln!("PASS: {stem}");
                }
            }
            Outcome::Fail { detail, .. } => fail.push((stem, detail)),
            Outcome::Skip(bucket) => skip.entry(bucket).or_default().push(stem),
            Outcome::Untestable(ln) => *untestable.entry(ln).or_default() += 1,
            Outcome::NoGolden(_) => no_golden += 1,
        }
    }

    let total_skip: usize = skip.values().map(|v| v.len()).sum();
    let total_untestable: usize = untestable.values().sum();
    let addressable = pass + fail.len() + total_skip; // tests we COULD still unlock
    eprintln!(
        "\nvd_replay: PASS={pass}  FAIL={}  SKIP={total_skip}  UNTESTABLE={total_untestable}  QUARANTINED={quarantined}  NO_GOLDEN={no_golden}",
        fail.len()
    );
    eprintln!("addressable ceiling (PASS + FAIL + SKIP): {addressable} tests");
    if !untestable.is_empty() {
        eprintln!("untestable (Python-expression payloads, direction §9.5):");
        let mut un: Vec<_> = untestable.iter().collect();
        un.sort_by(|a, b| b.1.cmp(a.1));
        for (ln, n) in un {
            eprintln!("  {ln:40}  {n} files");
        }
    }
    eprintln!("skip buckets:");
    let mut buckets: Vec<_> = skip.iter().collect();
    buckets.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
    let verbose = std::env::var("VDRS_REPLAY_VERBOSE").is_ok();
    for (ln, files) in buckets.iter() {
        eprintln!("  {ln:40}  {} files", files.len());
        if verbose {
            for f in files.iter() {
                eprintln!("      → {f}");
            }
        }
    }
    if !fail.is_empty() {
        eprintln!("\nFAIL details:");
        for (name, msg) in &fail {
            eprintln!("  {name}:\n    {msg}");
        }
    }
    if triage {
        let mut out = String::from(
            "# S-25 P0 triage: every corpus file's first blocker, quarantine ignored.\n\
             # Regenerate: VDRS_REPLAY_TRIAGE=1 just test vd_replay\n",
        );
        for (stem, o) in &outcomes {
            let o: String = o.lines().next().unwrap_or("").chars().take(160).collect();
            out.push_str(&format!("{stem}\t{o}\n"));
        }
        let path = meta.join("triage.txt");
        fs::write(&path, out).unwrap();
        eprintln!("triage written to {}", path.display());
        return;
    }
    assert!(fail.is_empty(), "{} replay regressions", fail.len());
    assert!(
        stale.is_empty(),
        "quarantined files pass; remove them from {}: {}",
        meta.join("quarantine.txt").display(),
        stale.join(", ")
    );
    // A runtime error buckets a file as SKIP, so FAIL=0 alone can hide regressions.
    assert!(pass >= min_pass, "PASS fell to {pass}, floor {min_pass}");
    // A floor below the count hides the next drop. A Postgres server adds files.
    if min_pass > 0 && std::env::var_os("VDRS_PG_URL").is_none() {
        assert_eq!(pass, min_pass, "PASS grew: raise MIN_PASS");
    }
    if strict {
        let blocked: Vec<String> = outcomes
            .iter()
            .filter(|(s, o)| !o.starts_with("PASS") && !quarantine.contains(*s))
            .map(|(s, o)| format!("{s}: {o}"))
            .collect();
        assert!(blocked.is_empty(), "not passing:\n{}", blocked.join("\n"));
    }
}

/// One corpus file's result: the first blocker, or the golden comparison.
enum Outcome {
    Pass,
    /// `first`: the first differing line, for `triage.txt`; `detail`: the diff.
    Fail {
        first: String,
        detail: String,
    },
    /// Bucket: the missing longname, or the runtime or serialize error.
    Skip(String),
    /// The longname whose argument is a Python expression.
    Untestable(String),
    NoGolden(String),
}

impl Outcome {
    /// The `triage.txt` text.
    fn line(&self) -> String {
        match self {
            Outcome::Pass => "PASS".into(),
            Outcome::Fail { first, .. } => format!("FAIL {first}"),
            Outcome::Skip(b) => format!("SKIP {b}"),
            Outcome::Untestable(ln) => format!("UNTESTABLE {ln}"),
            Outcome::NoGolden(r) => format!("NO_GOLDEN {r}"),
        }
    }
}

/// Replay `cmd_path` (paths in it resolve against `visidata_root`) and
/// compare with its golden in `corpus/golden`.
fn replay_file(cmd_path: &Path, stem: &str, corpus: &Path, visidata_root: &Path) -> Outcome {
    let Some(golden) = GOLDEN_EXTS
        .iter()
        .map(|x| corpus.join("golden").join(format!("{stem}.{x}")))
        .find(|p| p.exists())
    else {
        return Outcome::NoGolden(no_golden_reason(corpus, stem));
    };

    let ext = cmd_path.extension().and_then(|x| x.to_str());
    let rows = match ext {
        Some("vdj") => parse_vdj(cmd_path),
        Some("vdx") => parse_vdx(cmd_path),
        _ => parse_vd(cmd_path),
    };
    let rows = match rows {
        Ok(r) => r,
        Err(e) => {
            return Outcome::Fail { first: format!("parse: {e}"), detail: format!("parse: {e}") };
        }
    };

    let mut rp = Replay::new(visidata_root.to_path_buf());
    if ext == Some("vdx") {
        rp.cursor = Some(HashMap::new());
    }
    for row in &rows {
        match rp.step(row) {
            Ok(()) => {}
            Err(StepErr::PythonExpr(ln)) => return Outcome::Untestable(ln),
            Err(StepErr::MissingLongname(ln)) => return Outcome::Skip(ln),
            Err(StepErr::Runtime(e)) => return Outcome::Skip(format!("runtime: {e}")),
        }
    }

    let (df, got) = match rp.final_frame().and_then(|df| Ok((frame_tsv(&df)?, df))) {
        Ok((s, df)) => (df, normalize(&s)),
        Err(e) => return Outcome::Skip(format!("serialize: {e}")),
    };
    // Lossy: `invalid_unicode_sqlite`'s golden holds invalid UTF-8, which the
    // sqlite reader decodes the same way.
    let Some(want_raw) = fs::read(&golden)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .and_then(|t| golden_as_tsv(&golden, t))
    else {
        return Outcome::NoGolden("unreadable".into());
    };
    let want = normalize(&want_raw);
    // a `.fixed` golden can't tell a cell's own padding from the format's
    let got = match golden.extension().is_some_and(|x| x == "fixed") {
        true => trim_cells(&got),
        false => got,
    };

    if tsv_eq(&want, &got) {
        return match saved_as_visidata(&df, corpus, stem) {
            Ok(()) => Outcome::Pass,
            Err(detail) => {
                let first = detail.lines().next().unwrap_or_default().to_string();
                Outcome::Fail { first, detail }
            }
        };
    }
    if std::env::var("VDRS_REPLAY_DUMP").is_ok_and(|d| d == stem) {
        eprintln!("--- want\n{want}\n--- got\n{got}");
    }
    let detail = short_diff(&want, &got);
    let first = detail.lines().nth(1).unwrap_or(&detail).trim().to_string();
    Outcome::Fail { first, detail }
}
