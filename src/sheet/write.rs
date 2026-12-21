//! Writing a DataFrame to disk by file extension.

use super::*;
use crate::reader::GeoColumns;

/// Write a DataFrame to disk, picking the writer by file extension
/// ([`save_df`]); a `.geojson` file gets a point per row from `lon` and `lat`.
pub fn write_df_by_extension(df: &mut DataFrame, path: &std::path::Path) -> PolarsResult<()> {
    save_df(df, path, &GeoColumns::points())
}

impl Sheet {
    /// `:save` to `path`: the rows, and the columns a `.geojson` file takes
    /// its geometry from. A GeoJSON sheet's hidden geometry goes along to a
    /// `.geojson` file (S-96).
    pub fn save_parts(&self, path: &std::path::Path) -> (LazyFrame, GeoColumns) {
        let geo = self.source.geo.clone().unwrap_or_else(GeoColumns::points);
        let to_geojson = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("geojson"));
        match geo.geometry.as_ref().filter(|g| to_geojson && self.view.hidden.contains(*g)) {
            Some(g) => {
                let mut shown = self.clone();
                shown.view.hidden.remove(g);
                (shown.save_plan(), geo)
            }
            None => (self.save_plan(), geo),
        }
    }
}

/// Write a DataFrame to disk, picking the writer by file extension.
/// Supported: csv (default), tsv/tab, parquet/pq, ipc/arrow/feather, jsonl/ndjson, json,
/// geojson (its geometry from `geo`).
/// An existing file is replaced by rename from a temp file beside it, so a
/// failed save (unsupported column type, full disk) leaves it untouched. Where
/// that's not allowed the data is rendered first and then written in place, so
/// only a failure during that last write can damage the file. A rename gives
/// the file to the saver and detaches hard links.
pub fn save_df(df: &mut DataFrame, path: &std::path::Path, geo: &GeoColumns) -> PolarsResult<()> {
    // a CSV of no columns is an empty file: it would replace one with nothing
    if df.width() == 0 {
        return Err(PolarsError::NoData("save: no columns (every column is hidden)".into()));
    }
    let ext = path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase());
    let known = matches!(
        ext.as_deref(),
        None | Some(
            "csv"
                | "tsv"
                | "tab"
                | "parquet"
                | "pq"
                | "ipc"
                | "arrow"
                | "feather"
                | "jsonl"
                | "ndjson"
                | "json"
                | "geojson"
        )
    );
    if !known {
        let other = ext.unwrap_or_default();
        return Err(PolarsError::ComputeError(
            format!("save: unknown extension '.{other}'").into(),
        ));
    }
    let ext = ext.as_deref();
    let write_df = |df: &mut DataFrame, w: &mut dyn std::io::Write, ext| match ext {
        Some("geojson") => crate::reader::write_geojson(df, geo, w),
        _ => write_df(df, w, ext),
    };
    let Ok(target) = std::fs::canonicalize(path) else {
        // New file: nothing to protect, and the umask sets its mode. A dangling
        // symlink lands here too: render first, so a failure creates nothing.
        if std::fs::symlink_metadata(path).is_ok() {
            let mut rendered = Vec::new();
            write_df(df, &mut rendered, ext)?;
            return Ok(std::fs::write(path, rendered)?);
        }
        let result = write_df(df, &mut std::fs::File::create(path)?, ext);
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        return result;
    };
    // Same refusal as writing in place: a read-only file stays read-only.
    drop(std::fs::OpenOptions::new().write(true).open(&target)?);
    let dir = target.parent().unwrap_or(std::path::Path::new("."));
    let tmp = tempfile::Builder::new().prefix(".vdrs-save").tempfile_in(dir);
    let tmp = match tmp {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut rendered = Vec::new();
            write_df(df, &mut rendered, ext)?;
            std::fs::write(&target, rendered)?;
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    tmp.as_file().set_permissions(std::fs::metadata(&target)?.permissions())?;
    write_df(df, &mut tmp.as_file(), ext)?;
    match tmp.persist(&target) {
        Ok(_) => Ok(()),
        // Sticky directory: we may write the file but not replace it.
        Err(e) if e.error.kind() == std::io::ErrorKind::PermissionDenied => {
            std::fs::copy(e.file.path(), &target)?;
            Ok(())
        }
        Err(e) => Err(e.error.into()),
    }
}

pub(super) fn write_df<W: std::io::Write>(
    df: &mut DataFrame,
    file: W,
    ext: Option<&str>,
) -> PolarsResult<()> {
    if matches!(ext, None | Some("csv" | "tsv" | "tab"))
        && df.columns().iter().any(|c| nested(c.dtype()))
    {
        return write_df(&mut nested_as_json(df)?, file, ext);
    }
    if matches!(ext, None | Some("csv" | "tsv" | "tab"))
        && df.columns().iter().any(|c| c.dtype().is_float())
    {
        return write_df(&mut short_floats(df)?, file, ext);
    }
    // one column: an empty cell would be a blank line, which a reader skips;
    // Python's csv writes `""` there, so VisiData reads the row back
    let csv = |file| match df.width() {
        1 => CsvWriter::new(file).with_null_value("\"\"".into()),
        _ => CsvWriter::new(file),
    };
    match ext {
        Some("tsv" | "tab") => csv(file).with_separator(b'\t').finish(df),
        Some("parquet" | "pq") => ParquetWriter::new(file).finish(df).map(|_| ()),
        Some("ipc" | "arrow" | "feather") => IpcWriter::new(file).finish(df),
        Some(ext @ ("jsonl" | "ndjson" | "json")) => {
            let format = if ext == "json" { JsonFormat::Json } else { JsonFormat::JsonLines };
            match ENSURE_ASCII.load(std::sync::atomic::Ordering::Relaxed) {
                false => JsonWriter::new(file).with_json_format(format).finish(df),
                true => {
                    let mut text = Vec::new();
                    JsonWriter::new(&mut text).with_json_format(format).finish(df)?;
                    let mut file = file;
                    file.write_all(ascii_json(&String::from_utf8_lossy(&text)).as_bytes())?;
                    Ok(())
                }
            }
        }
        _ => csv(file).finish(df),
    }
}

/// Option `json_ensure_ascii` (S-69; VisiData's default: on).
static ENSURE_ASCII: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Set option `json_ensure_ascii` for later JSON saves.
pub fn set_json_ensure_ascii(on: bool) {
    ENSURE_ASCII.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// JSON text with every character past ASCII as `\uXXXX` (a UTF-16 pair
/// past U+FFFF), as Python's `json.dumps(ensure_ascii=True)`. Outside
/// strings JSON is ASCII, so every such character is in a string.
fn ascii_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        let mut units = [0u16; 2];
        for u in c.encode_utf16(&mut units) {
            out.push_str(&format!("\\u{u:04x}"));
        }
    }
    out
}

/// Text formats write a whole float in its shortest form, `4` not `4.0`:
/// a column read as float keeps the text of its whole numbers on a save.
fn short_floats(df: &DataFrame) -> PolarsResult<DataFrame> {
    let floats: Vec<Expr> = df
        .columns()
        .iter()
        .filter(|c| c.dtype().is_float())
        .map(|c| col(c.name().clone()).cast(DataType::String).str().strip_suffix(lit(".0")))
        .collect();
    df.clone().lazy().with_columns(floats).collect()
}

fn nested(dt: &DataType) -> bool {
    matches!(dt, DataType::List(_) | DataType::Array(..) | DataType::Struct(_))
}

/// Text formats get list/struct cells as JSON text, as VisiData's
/// `json.dumps(v, default=str, ensure_ascii=False)` (#2944; S-49).
fn nested_as_json(df: &DataFrame) -> PolarsResult<DataFrame> {
    let cols = df.columns().iter().map(|c| {
        if !nested(c.dtype()) {
            return Ok(c.clone());
        }
        let s = c.as_materialized_series();
        let text: Vec<Option<String>> =
            s.iter().map(|v| (!v.is_null()).then(|| py_json(&v))).collect();
        Ok(Column::new(c.name().clone(), text))
    });
    DataFrame::new(df.height(), cols.collect::<PolarsResult<Vec<_>>>()?)
}

/// Python's `json.dumps` spacing: `[1, 2]`, `{"k": "v"}`.
// Floats as Python's `repr`, dates and other scalars as their text, quoted
// (`default=str`).
pub(crate) fn py_json(v: &AnyValue) -> String {
    let q = |t: &str| serde_json::to_string(t).unwrap_or_default();
    let obj = |fields: &[Field], vals: &[AnyValue]| {
        let kv: Vec<String> = fields
            .iter()
            .zip(vals)
            .map(|(f, v)| format!("{}: {}", q(&f.name), py_json(v)))
            .collect();
        format!("{{{}}}", kv.join(", "))
    };
    match v {
        AnyValue::Null => "null".into(),
        AnyValue::Boolean(b) => b.to_string(),
        AnyValue::String(t) => q(t),
        AnyValue::StringOwned(t) => q(t),
        AnyValue::Float32(f) => py_float(*f as f64),
        AnyValue::Float64(f) => py_float(*f),
        AnyValue::List(s) | AnyValue::Array(s, _) => {
            let items: Vec<String> = s.iter().map(|v| py_json(&v)).collect();
            format!("[{}]", items.join(", "))
        }
        AnyValue::Struct(_, _, fields) => obj(fields, &v._iter_struct_av().collect::<Vec<_>>()),
        AnyValue::StructOwned(p) => obj(&p.1, &p.0),
        v if v.is_integer() => v.to_string(),
        v => q(&v.to_string()),
    }
}

fn py_float(f: f64) -> String {
    match f {
        f if f.is_nan() => "NaN".into(),
        f if f.is_infinite() => (if f > 0.0 { "Infinity" } else { "-Infinity" }).into(),
        // Rust's `{:?}` switches to an exponent where `repr` does; `repr`
        // signs it and pads it to 2 digits (`1e16` → `1e+16`, `1e-5` → `1e-05`)
        f => match format!("{f:?}").split_once('e') {
            Some((m, e)) => {
                let (sign, e) = e.strip_prefix('-').map_or(("+", e), |e| ("-", e));
                format!("{m}e{sign}{e:0>2}")
            }
            None => format!("{f:?}"),
        },
    }
}

#[cfg(test)]
#[test]
fn py_json_floats_as_python_repr() {
    let got: Vec<String> = [1e16, 1e15, 1e-5, 1.5e300, -2.5e-7, 5e-324, 0.5]
        .map(|f| py_json(&AnyValue::Float64(f)))
        .into();
    // json.dumps of the same floats
    assert_eq!(
        got,
        ["1e+16", "1000000000000000.0", "1e-05", "1.5e+300", "-2.5e-07", "5e-324", "0.5"]
    );
}
