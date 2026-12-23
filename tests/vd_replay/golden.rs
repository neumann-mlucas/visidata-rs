//! VisiData's goldens: how a sheet looks as VisiData saves it, and the
//! comparison. Two tests include this file: `tests/vd_replay.rs` and the app's
//! `src/app/corpus.rs`. The includer names the crate `vdrs`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use polars::prelude::*;

use super::vdrs;
use super::vdrs::sheet::{Derivation, Origin, PlanStep, Sheet, SheetId, SortOrder};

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
pub fn py_sql(py: &str, curcol: &str) -> Option<String> {
    let (_, sql) = PY_SQL.iter().find(|(p, _)| *p == py)?;
    Some(sql.replace("{curcol}", &format!("\"{curcol}\"")))
}

/// A corpus file's golden.
pub struct Golden {
    path: PathBuf,
    /// As the TSV that [`frame_tsv`] writes.
    tsv: String,
}

impl Golden {
    /// The golden of `corpus/<stem>.vd*`, or why there is none to compare.
    pub fn of(corpus: &Path, stem: &str) -> Result<Self, String> {
        let path = GOLDEN_EXTS
            .iter()
            .map(|x| corpus.join("golden").join(format!("{stem}.{x}")))
            .find(|p| p.exists())
            .ok_or_else(|| no_golden_reason(corpus, stem))?;
        // Lossy: `invalid_unicode_sqlite`'s golden holds invalid UTF-8, which
        // the sqlite reader decodes the same way.
        let tsv = fs::read(&path)
            .ok()
            .and_then(|b| golden_as_tsv(&path, String::from_utf8_lossy(&b).into_owned()))
            .ok_or("unreadable")?;
        Ok(Self { path, tsv: normalize(&tsv) })
    }

    /// `df` against the golden, then each text format `:save` writes.
    pub fn compare(&self, Shown { df, tsv }: &Shown) -> Result<(), Diff> {
        let got = normalize(tsv);
        // a `.fixed` golden can't tell a cell's own padding from the format's
        let got = match self.path.extension().is_some_and(|x| x == "fixed") {
            true => trim_cells(&got),
            false => got,
        };
        if tsv_eq(&self.tsv, &got) {
            return saved_as_visidata(df, &self.path).map_err(|detail| Diff {
                first: detail.lines().next().unwrap_or_default().to_string(),
                detail,
            });
        }
        let stem = self.path.file_stem().unwrap_or_default();
        if std::env::var_os("VDRS_REPLAY_DUMP").is_some_and(|d| d == stem) {
            eprintln!("--- want\n{}\n--- got\n{got}", self.tsv);
        }
        let detail = short_diff(&self.tsv, &got);
        let first = detail.lines().nth(1).unwrap_or(&detail).trim().to_string();
        Err(Diff { first, detail })
    }
}

/// `first`: the first differing line, for a triage file.
pub struct Diff {
    pub first: String,
    pub detail: String,
}

/// A sheet as VisiData saves it.
pub struct Shown {
    df: DataFrame,
    tsv: String,
}

/// `sheet` as VisiData saves it. `find`: a sheet and its name; `all`: a
/// columns sheet of every sheet (`gC`).
pub fn shown_frame<'a>(
    sheet: &Sheet,
    all: bool,
    find: &dyn Fn(SheetId) -> Option<(&'a str, &'a Sheet)>,
) -> Result<Shown, String> {
    // The app's own query: casts, filter, stable sort, hide, keys first.
    let mut df = match &sheet.origin {
        Origin::Columns { cols } => visidata_columns(cols, all, find)?,
        _ => sheet.save_plan().collect().map_err(|e| e.to_string())?,
    };
    let shown: Vec<String> = df.get_column_names().into_iter().map(|s| s.to_string()).collect();
    // VisiData's join columns: keys, then `origin_sheet`, then the rest.
    let keys = sheet.view.keys.iter();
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
    if matches!(sheet.origin, Origin::Describe { .. }) {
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
            df.with_column(text.with_name(c.into()).into_column()).map_err(|e| e.to_string())?;
        }
    }
    // A pivot's float aggregates (`mean`, …) are VisiData floats: `{:.2f}`.
    if matches!(sheet.origin, Origin::Pivot { .. }) {
        let floats: Vec<String> = df
            .columns()
            .iter()
            .filter(|c| c.dtype().is_float())
            .map(|c| c.name().to_string())
            .collect();
        for c in floats {
            let f =
                df.column(&c).map_err(|e| e.to_string())?.f64().map_err(|e| e.to_string())?.clone();
            let text: StringChunked = f.iter().map(|v| v.map(|v| format!("{v:.2}"))).collect();
            df.with_column(text.with_name(c.as_str().into()).into_column())
                .map_err(|e| e.to_string())?;
        }
    }
    // VisiData saves display values: a column's fmtstr (S-32) rounds it.
    for (c, d) in &sheet.view.precision {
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
    for (c, fmt) in &sheet.view.fmtstrs {
        let Ok(s) = df.column(c).map(|s| s.as_materialized_series().clone()) else {
            continue;
        };
        if s.dtype().is_temporal() {
            let text = s.strftime(fmt).map_err(|e| e.to_string())?;
            df.with_column(text.into_column()).map_err(|e| e.to_string())?;
        }
    }
    // … and a value map's texts (S-101).
    for (c, map) in &sheet.view.enums {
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

    // A time shows as `disp_date_fmt`, whose default has no time of day.
    for c in df.schema().iter_names_cloned().collect::<Vec<_>>() {
        let Ok(s) = df.column(&c).map(|s| s.as_materialized_series().clone()) else {
            continue;
        };
        if matches!(s.dtype(), DataType::Datetime(..)) {
            let text = s.strftime("%Y-%m-%d").map_err(|e| e.to_string())?;
            df.with_column(text.into_column()).map_err(|e| e.to_string())?;
        }
    }

    // VisiData saves a list as Python shows it: `[1, 2, 3]`, `['a', 'b']`.
    let lists: Vec<String> = df
        .columns()
        .iter()
        .filter(|c| matches!(c.dtype(), DataType::List(_)))
        .map(|c| c.name().to_string())
        .collect();
    for c in lists {
        let l =
            df.column(&c).map_err(|e| e.to_string())?.list().map_err(|e| e.to_string())?.clone();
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
        let b =
            df.column(&c).map_err(|e| e.to_string())?.bool().map_err(|e| e.to_string())?.clone();
        let text: StringChunked =
            b.iter().map(|v| v.map(|v| if v { "True" } else { "False" })).collect();
        df.with_column(text.with_name(c.as_str().into()).into_column())
            .map_err(|e| e.to_string())?;
    }

    let tsv = frame_tsv(&df)?;
    Ok(Shown { df, tsv })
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

/// A columns sheet as VisiData prints it: `width` = widest text + 2 (empty
/// when hidden), `type` only when set, an empty `fmtstr`, `value` from the
/// first row. vdrs measures widths on screen and always names the type.
fn visidata_columns<'a>(
    cols: &[(SheetId, String)],
    all: bool,
    find: &dyn Fn(SheetId) -> Option<(&'a str, &'a Sheet)>,
) -> Result<DataFrame, String> {
    let err = |e: PolarsError| e.to_string();
    let mut out: [Vec<Option<String>>; 8] = Default::default();
    for (id, name) in cols {
        let (sheet, s) = find(*id).ok_or("sheet gone")?;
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
        let ty = v.type_casts.iter().rev().find(|(c, _)| c == name).map(|(_, d)| match &d.dtype {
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
            Some(sheet.to_string()),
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
    let names = ["sheet", "name", "width", "type", "fmtstr", "value", "aggregators", "sortorder"];
    let columns: Vec<Column> = names
        .iter()
        .zip(out)
        .skip(if all { 0 } else { 1 })
        .map(|(n, v)| Column::new((*n).into(), v))
        .collect();
    DataFrame::new_infer_height(columns).map_err(err)
}

pub fn av_display(av: &AnyValue) -> String {
    match av {
        AnyValue::Null => String::new(),
        AnyValue::String(s) => (*s).to_string(),
        AnyValue::StringOwned(s) => s.as_str().to_string(),
        other => other.to_string(),
    }
}

fn normalize(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let lines: Vec<&str> = s.lines().map(|l| l.trim_end()).collect();
    let joined = lines.join("\n");
    let trimmed = joined.trim_end_matches('\n');
    format!("{trimmed}\n")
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
pub fn load_quarantine(p: &Path) -> HashSet<String> {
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
fn saved_as_visidata(df: &DataFrame, golden: &Path) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    for ext in ["txt", "usv", "jsonla", "lsv", "html", "md"] {
        let golden = golden.with_extension(ext);
        let Ok(want) = fs::read_to_string(&golden) else { continue };
        let ours = dir.path().join(golden.file_name().unwrap_or_default());
        vdrs::sheet::save_frame(df.clone(), &ours)?;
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
