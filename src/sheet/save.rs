//! Saving sheets to a file (S-100): the formats, picked by extension, and
//! the replacement of the file.

mod sqlite;
mod text;
mod xlsx;

use std::borrow::Cow;
use std::io::Write;
use std::path::Path;

use super::*;
use crate::reader::codec::{Codec, is_tar};
use crate::reader::{GeoColumns, TextEncoding};

/// A format `:save` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Tsv,
    Psv,
    Usv,
    Txt,
    Lsv,
    Jsonla,
    Md,
    Html,
    Fixed,
    Json,
    Jsonl,
    GeoJson,
    Parquet,
    Arrow,
    Duckdb,
    Sqlite,
    Xlsx,
    /// A file per sheet, in the format of option `save_filetype`.
    Zip,
}

impl Format {
    /// The format an extension names, in lower case.
    pub fn from_ext(ext: &str) -> Option<Format> {
        Some(match ext {
            "csv" => Format::Csv,
            "tsv" | "tab" => Format::Tsv,
            "psv" => Format::Psv,
            "usv" => Format::Usv,
            "txt" => Format::Txt,
            "lsv" => Format::Lsv,
            "jsonla" => Format::Jsonla,
            "md" => Format::Md,
            "html" | "htm" => Format::Html,
            "fixed" => Format::Fixed,
            "json" => Format::Json,
            "jsonl" | "ndjson" => Format::Jsonl,
            "geojson" => Format::GeoJson,
            "parquet" | "pq" => Format::Parquet,
            "ipc" | "arrow" | "feather" => Format::Arrow,
            "duckdb" | "ddb" => Format::Duckdb,
            "sqlite" | "sqlite3" | "db" => Format::Sqlite,
            "xlsx" => Format::Xlsx,
            "zip" => Format::Zip,
            _ => return None,
        })
    }

    /// Text in option `save_encoding`. HTML writes ASCII, and GeoJSON is
    /// UTF-8 by its standard.
    fn takes_encoding(self) -> bool {
        self.is_text() && !matches!(self, Format::Html | Format::GeoJson)
    }

    /// Text: it can go through a compressor.
    fn is_text(self) -> bool {
        !matches!(self, Format::Parquet | Format::Arrow) && self.is_one_sheet_file()
    }

    /// A stream of bytes that a compressor or a `.zip` can take: not a
    /// workbook, a database or a zip.
    pub fn is_one_sheet_file(self) -> bool {
        !matches!(self, Format::Duckdb | Format::Sqlite | Format::Xlsx | Format::Zip)
    }

    /// One file holds several sheets.
    pub fn holds_many(self) -> bool {
        !self.is_one_sheet_file()
            || matches!(self, Format::Md | Format::Html | Format::Fixed | Format::Json)
    }
}

/// What a path's extensions ask for: `x.csv.gz` is a csv through gzip. A
/// name without extension is a csv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveFormat {
    pub format: Format,
    pub codec: Option<Codec>,
}

impl SaveFormat {
    pub fn of(path: &Path) -> Result<SaveFormat, String> {
        let ext = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
        let last = ext(path);
        let codec = match last.as_deref() {
            Some(e) if !is_tar(e) => Codec::from_ext(e),
            _ => None,
        };
        let inner = match codec {
            Some(_) => path.file_stem().and_then(|s| ext(Path::new(s))),
            None => last.clone(),
        };
        let format = match &inner {
            None => Format::Csv,
            Some(e) => {
                Format::from_ext(e).ok_or_else(|| format!("save: unknown extension '.{e}'"))?
            }
        };
        if codec.is_some() && !format.is_text() {
            let (inner, last) = (inner.unwrap_or_default(), last.unwrap_or_default());
            return Err(format!("save: only text formats go into .{last}, not .{inner}"));
        }
        Ok(SaveFormat { format, codec })
    }
}

/// The options a save writes with (S-100). Defaults as in `options::OPTIONS`.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveOpts {
    /// `save_filetype`: the format where the target names none.
    pub filetype: String,
    /// `save_encoding`.
    pub encoding: TextEncoding,
    /// `json_indent`: spaces per level in `.json`; `None`: one line.
    pub json_indent: Option<usize>,
    /// `json_sort_keys`, for `.json`.
    pub json_sort_keys: bool,
    /// `json_ensure_ascii`.
    pub json_ensure_ascii: bool,
    /// `tsv_safe_tab` and `tsv_safe_newline`: what a cell's own separators
    /// and line breaks become.
    pub safe_tab: String,
    pub safe_newline: String,
}

impl Default for SaveOpts {
    fn default() -> SaveOpts {
        crate::options::Options::default().save_opts()
    }
}

/// The text `value` of option `tsv_safe_tab` or `tsv_safe_newline` stands
/// for: `\xNN` is that ASCII character. `None` for a bad escape, and for text
/// with a character that would itself end a field or a row.
pub fn safe_text(value: &str) -> Option<String> {
    let mut parts = value.split("\\x");
    let mut text = parts.next()?.to_string();
    for part in parts {
        let code = u8::from_str_radix(part.get(..2)?, 16).ok().filter(u8::is_ascii)?;
        text.push(code.into());
        text.push_str(&part[2..]);
    }
    (!text.contains(['\t', '\n', '\r', '|', '␟', '␞'])).then_some(text)
}

/// One sheet of a save.
pub struct SaveSheet {
    /// The name of its table, where the format has names.
    pub name: String,
    pub plan: LazyFrame,
    /// The columns a `.geojson` file takes its geometry from.
    pub geo: GeoColumns,
}

impl SaveSheet {
    /// Its rows. A file of no columns is empty: it would replace one with nothing.
    fn rows(&self) -> PolarsResult<DataFrame> {
        let df = self.plan.clone().collect()?;
        match df.width() {
            0 => Err(PolarsError::NoData("save: no columns (every column is hidden)".into())),
            _ => Ok(df),
        }
    }
}

/// What a save wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub rows: usize,
    /// Cells whose separators or line breaks the format can't hold.
    pub replaced: usize,
    /// Sheets whose name the format can't hold, with the name they got.
    pub renamed: Vec<(String, String)>,
}

impl Saved {
    /// Count what another save of the same command wrote.
    pub fn add(&mut self, other: Saved) {
        self.rows += other.rows;
        self.replaced += other.replaced;
        self.renamed.extend(other.renamed);
    }

    /// The end of the save's note: the cells and the names it changed.
    pub fn note(&self) -> String {
        let mut note = match self.replaced {
            0 => String::new(),
            1 => " (1 cell had separators or line breaks replaced)".into(),
            n => format!(" ({n} cells had separators or line breaks replaced)"),
        };
        if !self.renamed.is_empty() {
            let names: Vec<_> =
                self.renamed.iter().map(|(from, to)| format!("{from} is {to}")).collect();
            note += &format!(" (Excel can't hold these names: {})", names.join(", "));
        }
        note
    }
}

/// `base`, or `base_2`, `base_3`, … if `used` has it. Names compare without
/// case, as DuckDB, Excel and some file systems do. `max`: the most UTF-16
/// units of a name; a longer one is cut.
pub fn unused_name(
    base: &str,
    max: Option<usize>,
    used: &mut std::collections::HashSet<String>,
) -> String {
    let named = |suffix: String| {
        let mut room = max.unwrap_or(usize::MAX) - suffix.len();
        let fits = |c: &char| {
            let fits = c.len_utf16() <= room;
            room = if fits { room - c.len_utf16() } else { 0 };
            fits
        };
        base.chars().take_while(fits).collect::<String>() + &suffix
    };
    let mut name = named(String::new());
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = named(format!("_{n}"));
        n += 1;
    }
    name
}

/// Save `sheets` to `path` with `opts`, in the format its extension names. A failure
/// leaves the file that was there as it was.
pub fn save(sheets: &[SaveSheet], path: &Path, opts: &SaveOpts) -> Result<Saved, String> {
    let SaveFormat { format, codec } = SaveFormat::of(path)?;
    if sheets.len() != 1 && !format.holds_many() {
        return Err(format!("save: {} sheets can't go in one file", sheets.len()));
    }
    if format == Format::Sqlite {
        return Ok(Saved { rows: sqlite::save(sheets, path)?, ..Saved::default() });
    }
    if format == Format::Duckdb {
        let mut rows = 0;
        for s in sheets {
            let mut df = s.rows().map_err(|e| e.to_string())?;
            crate::duckdb::save(&mut df, path, &s.name)?;
            rows += df.height();
        }
        return Ok(Saved { rows, ..Saved::default() });
    }
    let write = |file: &mut (dyn Write + Send)| {
        let mut out = std::io::BufWriter::with_capacity(1 << 16, file);
        let saved = match codec {
            _ if format == Format::Xlsx => xlsx::save(sheets, &mut out)?,
            _ if format == Format::Zip => write_zip(sheets, opts, &mut out)?,
            None => write_sheets(sheets, format, opts, &mut out)?,
            Some(c) => c.write(&mut out, |w| write_sheets(sheets, format, opts, w))?,
        };
        out.flush()?;
        Ok(saved)
    };
    replace_file(path, write).map_err(|e| e.to_string())
}

/// [`save`] a frame with the default options; a `.geojson` file gets a point per row from `lon` and `lat`.
pub fn save_frame(df: DataFrame, path: &Path) -> Result<(), String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let sheet = SaveSheet { name, plan: df.lazy(), geo: GeoColumns::points() };
    save(&[sheet], path, &SaveOpts::default()).map(drop)
}

impl Sheet {
    /// What `:save` to `path` writes, under `name`. A GeoJSON sheet's hidden
    /// geometry goes along to a `.geojson` file (S-96).
    pub fn save_parts(&self, name: String, path: &Path) -> SaveSheet {
        let geo = self.source.geo.clone().unwrap_or_else(GeoColumns::points);
        let to_geojson = SaveFormat::of(path).is_ok_and(|f| f.format == Format::GeoJson);
        let plan = match geo.geometry.as_ref().filter(|_| to_geojson) {
            Some(g) if self.view.hidden.contains(g) => {
                let mut shown = self.clone();
                shown.view.hidden.remove(g);
                shown.save_plan()
            }
            _ => self.save_plan(),
        };
        SaveSheet { name, plan, geo }
    }
}

/// Give `path` the bytes `write` writes.
/// An existing file is replaced by rename from a temp file beside it, so a
/// failed save (unsupported column type, full disk) leaves it untouched. Where
/// that's not allowed the data is rendered first and then written in place, so
/// only a failure during that last write can damage the file. A rename gives
/// the file to the saver and detaches hard links.
fn replace_file<T>(
    path: &Path,
    write: impl Fn(&mut (dyn Write + Send)) -> PolarsResult<T>,
) -> PolarsResult<T> {
    // the system's message names no file
    let named =
        |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let Ok(target) = std::fs::canonicalize(path) else {
        // New file: nothing to protect, and the umask sets its mode. A dangling
        // symlink lands here too: render first, so a failure creates nothing.
        if std::fs::symlink_metadata(path).is_ok() {
            let mut rendered = Vec::new();
            let done = write(&mut rendered)?;
            std::fs::write(path, rendered)?;
            return Ok(done);
        }
        let result = write(&mut std::fs::File::create(path).map_err(named)?);
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        return result;
    };
    // Same refusal as writing in place: a read-only file stays read-only.
    drop(std::fs::OpenOptions::new().write(true).open(&target).map_err(named)?);
    let dir = target.parent().unwrap_or(Path::new("."));
    let tmp = tempfile::Builder::new().prefix(".vdrs-save").tempfile_in(dir);
    let tmp = match tmp {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut rendered = Vec::new();
            let done = write(&mut rendered)?;
            std::fs::write(&target, rendered)?;
            return Ok(done);
        }
        Err(e) => return Err(named(e).into()),
    };
    tmp.as_file().set_permissions(std::fs::metadata(&target)?.permissions())?;
    let done = write(&mut tmp.as_file())?;
    match tmp.persist(&target) {
        Ok(_) => Ok(done),
        // Sticky directory: we may write the file but not replace it.
        Err(e) if e.error.kind() == std::io::ErrorKind::PermissionDenied => {
            std::fs::copy(e.file.path(), &target)?;
            Ok(done)
        }
        Err(e) => Err(e.error.into()),
    }
}

/// `sheets` one after another as `format`, in the encoding of `opts` where
/// the format takes one.
fn write_sheets(
    sheets: &[SaveSheet],
    format: Format,
    opts: &SaveOpts,
    w: &mut dyn Write,
) -> PolarsResult<Saved> {
    let write = |w: &mut dyn Write| match (format, sheets) {
        (Format::Json, [_, _, ..]) => write_json_object(sheets, opts, w),
        _ => {
            let mut saved = Saved::default();
            for s in sheets {
                match format {
                    Format::Md if sheets.len() > 1 => write!(w, "# {}\n\n", s.name)?,
                    Format::Fixed if sheets.len() > 1 => write!(w, "{}\n\n", s.name)?,
                    _ => {}
                }
                let df = s.rows()?;
                let rows = df.height();
                let replaced = write_format(df, s, format, opts, w)?;
                saved.add(Saved { rows, replaced, ..Saved::default() });
            }
            Ok(saved)
        }
    };
    if !format.takes_encoding() || opts.encoding == TextEncoding::default() {
        return write(w);
    }
    let mut out = opts.encoding.writer(w)?;
    let mut buffered = std::io::BufWriter::with_capacity(1 << 16, &mut out);
    let done = write(&mut buffered).and_then(|saved| Ok(buffered.flush().map(|()| saved)?));
    drop(buffered);
    match done {
        Ok(saved) => {
            out.finish()?;
            Ok(saved)
        }
        Err(e) => {
            let Some(c) = out.unmappable() else { return Err(e) };
            let mut column = String::new();
            for s in sheets {
                if let Some(n) = text::column_with(&s.rows()?, c)? {
                    column = format!("column {n}: ");
                    break;
                }
            }
            polars_bail!(ComputeError: "save: {column}{c:?} is not in {}", opts.encoding.name())
        }
    }
}

/// `.json` of several sheets: an object from each name to its rows.
fn write_json_object(
    sheets: &[SaveSheet],
    opts: &SaveOpts,
    w: &mut dyn Write,
) -> PolarsResult<Saved> {
    let mut order: Vec<&SaveSheet> = sheets.iter().collect();
    if opts.json_sort_keys {
        order.sort_by(|a, b| a.name.cmp(&b.name));
    }
    let mut saved = Saved::default();
    let mut text = String::from("{");
    for (i, s) in order.into_iter().enumerate() {
        let df = s.rows()?;
        saved.rows += df.height();
        if i > 0 {
            text.push(',');
        }
        text += &format!("{}:{}", serde_json::Value::from(&*s.name), json_text(&df, opts)?.trim());
    }
    text += "}\n";
    write_json(&text, opts, w)?;
    Ok(saved)
}

/// A zip with a file per sheet, `<name>.<save_filetype>`. It goes to `w` as
/// a stream: sizes follow the data of each file.
fn write_zip(
    sheets: &[SaveSheet],
    opts: &SaveOpts,
    w: &mut (dyn Write + Send),
) -> PolarsResult<Saved> {
    let format = Format::from_ext(&opts.filetype).unwrap_or(Format::Tsv);
    if !format.is_one_sheet_file() {
        polars_bail!(ComputeError: "save: a .zip can't hold .{} files; set save_filetype to a text format or parquet", opts.filetype);
    }
    let failed = |e: ::zip::result::ZipError| polars_err!(ComputeError: "save: {e}");
    let mut zip = ::zip::ZipWriter::new_stream(w);
    let mut saved = Saved::default();
    for s in sheets {
        let name = format!("{}.{}", s.name.replace('/', "_"), opts.filetype);
        // the size is not known yet, and a zip needs a flag for 4 GiB or more
        let options = ::zip::write::SimpleFileOptions::default().large_file(true);
        zip.start_file(name, options).map_err(failed)?;
        saved.add(write_sheets(std::slice::from_ref(s), format, opts, &mut zip)?);
    }
    zip.finish().map_err(failed)?;
    Ok(saved)
}

/// `df`, the rows of `sheet`, as `format`; how many cells it had to change.
fn write_format(
    mut df: DataFrame,
    sheet: &SaveSheet,
    format: Format,
    opts: &SaveOpts,
    w: &mut dyn Write,
) -> PolarsResult<usize> {
    Ok(match format {
        Format::GeoJson => {
            crate::reader::write_geojson(&df, &sheet.geo, w)?;
            0
        }
        Format::Csv | Format::Json | Format::Jsonl | Format::Parquet | Format::Arrow => {
            write_df(&mut df, w, format, opts)?;
            0
        }
        Format::Psv => text::separated(&df, text::PSV, opts, w)?,
        Format::Usv => text::separated(&df, text::USV, opts, w)?,
        Format::Txt if df.width() == 1 => text::values(&df, opts, w)?,
        Format::Tsv | Format::Txt => text::separated(&df, text::TSV, opts, w)?,
        Format::Lsv => text::lsv(&df, opts, w)?,
        Format::Jsonla => text::jsonla(&df, opts, w)?,
        Format::Md => text::markdown(&df, w)?,
        Format::Html => text::html(&df, &sheet.name, w)?,
        Format::Fixed => text::fixed(&df, opts, w)?,
        Format::Duckdb | Format::Sqlite | Format::Xlsx | Format::Zip => {
            unreachable!("`save` writes these")
        }
    })
}

/// `df` by a Polars writer; `format` is one that has it.
pub(super) fn write_df<W: Write>(
    df: &mut DataFrame,
    mut file: W,
    format: Format,
    opts: &SaveOpts,
) -> PolarsResult<()> {
    if format == Format::Csv {
        if df.columns().iter().any(|c| nested(c.dtype())) {
            return write_df(&mut nested_as_json(df)?, file, format, opts);
        }
        if df.columns().iter().any(|c| c.dtype().is_float()) {
            return write_df(&mut short_floats(df)?, file, format, opts);
        }
        // Polars's csv writer drops the zone: the time would read as another
        let zoned = |c: &Column| matches!(c.dtype(), DataType::Datetime(_, Some(_)));
        if df.columns().iter().any(zoned) {
            let text = |c: &Column| if zoned(c) { text::column_text(c) } else { Ok(c.clone()) };
            let columns = df.columns().iter().map(text).collect::<PolarsResult<_>>()?;
            return write_df(&mut DataFrame::new(df.height(), columns)?, file, format, opts);
        }
    }
    // one column: an empty cell would be a blank line, which a reader skips;
    // Python's csv writes `""` there, so VisiData reads the row back
    let csv = |file| {
        let w = CsvWriter::new(file)
            .with_datetime_format(Some(text::DATETIME.into()))
            .with_time_format(Some(text::TIME.into()));
        match df.width() {
            1 => w.with_null_value("\"\"".into()),
            _ => w,
        }
    };
    match format {
        Format::Parquet => ParquetWriter::new(file).finish(df).map(|_| ()),
        Format::Arrow => IpcWriter::new(file).finish(df),
        Format::Jsonl if !opts.json_ensure_ascii => {
            JsonWriter::new(file).with_json_format(JsonFormat::JsonLines).finish(df)
        }
        Format::Jsonl => {
            let mut text = Vec::new();
            JsonWriter::new(&mut text).with_json_format(JsonFormat::JsonLines).finish(df)?;
            file.write_all(ascii_json(&String::from_utf8_lossy(&text)).as_bytes())?;
            Ok(())
        }
        Format::Json => write_json(&json_text(df, opts)?, opts, &mut file),
        _ => csv(file).finish(df),
    }
}

/// `df` as a JSON array of objects, with the key order of `opts`.
fn json_text(df: &DataFrame, opts: &SaveOpts) -> PolarsResult<String> {
    let mut text = Vec::new();
    let mut df = if opts.json_sort_keys { sorted_keys(df)? } else { df.clone() };
    JsonWriter::new(&mut text).with_json_format(JsonFormat::Json).finish(&mut df)?;
    String::from_utf8(text).map_err(|e| polars_err!(ComputeError: "{e}"))
}

/// The JSON `text` with the escapes and the indent of `opts`.
fn write_json(text: &str, opts: &SaveOpts, w: &mut dyn Write) -> PolarsResult<()> {
    let text = match opts.json_ensure_ascii {
        true => Cow::Owned(ascii_json(text)),
        false => Cow::Borrowed(text),
    };
    match opts.json_indent {
        None => w.write_all(text.as_bytes())?,
        Some(n) => indented(&text, n, w)?,
    }
    Ok(())
}

/// `df` with its columns, and the fields of its structs, in order of name.
fn sorted_keys(df: &DataFrame) -> PolarsResult<DataFrame> {
    fn sorted(dt: &DataType) -> DataType {
        match dt {
            DataType::List(inner) => DataType::List(Box::new(sorted(inner))),
            DataType::Array(inner, n) => DataType::Array(Box::new(sorted(inner)), *n),
            DataType::Struct(fields) => {
                let mut fields: Vec<Field> =
                    fields.iter().map(|f| Field::new(f.name.clone(), sorted(&f.dtype))).collect();
                fields.sort_by(|a, b| a.name.cmp(&b.name));
                DataType::Struct(fields)
            }
            dt => dt.clone(),
        }
    }
    let mut columns = df.columns().to_vec();
    columns.sort_by(|a, b| a.name().cmp(b.name()));
    for c in columns.iter_mut().filter(|c| nested(c.dtype())) {
        *c = c.cast(&sorted(c.dtype()))?;
    }
    DataFrame::new(df.height(), columns)
}

/// The JSON `text`, which has no blanks between its tokens, with a line per
/// value and `n` spaces per level, as Python's `json.dumps(indent=n)`.
fn indented(text: &str, n: usize, w: &mut dyn Write) -> std::io::Result<()> {
    let (mut level, mut quoted, mut escaped) = (0usize, false, false);
    let mut chars = text.trim_end().chars().peekable();
    let line = |w: &mut dyn Write, level: usize| write!(w, "\n{:1$}", "", level * n);
    while let Some(c) = chars.next() {
        if quoted {
            quoted = c != '"' || escaped;
            escaped = c == '\\' && !escaped;
            write!(w, "{c}")?;
            continue;
        }
        match c {
            '[' | '{' => {
                write!(w, "{c}")?;
                match chars.next_if(|c| matches!(c, ']' | '}')) {
                    Some(end) => write!(w, "{end}")?,
                    None => {
                        level += 1;
                        line(w, level)?;
                    }
                }
            }
            ']' | '}' => {
                level -= 1;
                line(w, level)?;
                write!(w, "{c}")?;
            }
            ',' => {
                write!(w, ",")?;
                line(w, level)?;
            }
            ':' => write!(w, ": ")?,
            c if c.is_ascii_whitespace() => {}
            c => {
                quoted = c == '"';
                write!(w, "{c}")?;
            }
        }
    }
    writeln!(w)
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
