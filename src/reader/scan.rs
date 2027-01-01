//! How a file becomes a [`LazyFrame`]. A lazy scan needs the Polars streaming
//! engine, so the web demo (S-104) reads the file into memory instead.

use std::num::NonZeroUsize;
use std::path::Path;

use polars::prelude::*;

use super::{CSV_INFER_ROWS, CsvShape};

#[cfg(not(target_os = "emscripten"))]
use lazy as imp;
#[cfg(target_os = "emscripten")]
use memory as imp;

/// Scan a CSV with reader settings that keep real-world files open: ragged
/// rows are padded or cut, and bad UTF-8 is replaced. `schema`: `None` infers
/// it from the first [`CSV_INFER_ROWS`] rows.
// ponytail: past CSV_FULL_INFER_BYTES a late type change still fails at
// materialize; a per-column retry as text would lift that.
pub(super) fn csv(path: &Path, c: CsvShape, schema: Option<Schema>) -> PolarsResult<LazyFrame> {
    // with a schema, 0 rows: or each new plan infers again
    let infer = if schema.is_some() { 0 } else { CSV_INFER_ROWS };
    let skip = c.skip + if c.header > 1 { c.header } else { 0 };
    imp::csv(path, c, skip, infer, schema.map(SchemaRef::new))
}

pub(super) fn parquet(path: &Path) -> PolarsResult<LazyFrame> {
    imp::parquet(path)
}

/// Scan every file that `glob` names as one table.
pub(super) fn parquet_glob(glob: &Path) -> PolarsResult<LazyFrame> {
    imp::parquet_glob(glob)
}

pub(super) fn ipc(path: &Path) -> PolarsResult<LazyFrame> {
    imp::ipc(path)
}

/// Scan JSON Lines; the first `infer` rows name the columns (`None`: all).
pub(super) fn jsonl(path: &Path, infer: Option<NonZeroUsize>) -> PolarsResult<LazyFrame> {
    imp::jsonl(path, infer)
}

#[cfg(not(target_os = "emscripten"))]
mod lazy {
    use super::*;

    /// Polars scans take its own path type; a non-UTF-8 path is an error there.
    fn pl_path(p: &Path) -> PolarsResult<PlRefPath> {
        PlRefPath::try_from_path(p)
    }

    /// The file itself, held open, not its path: a save replaces the file by
    /// rename, and every plan on this scan still reads the old rows (#40).
    #[cfg(unix)]
    fn source(path: &Path) -> PolarsResult<ScanSources> {
        let file = std::fs::File::open(path)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{e}: {}", path.display())))?;
        Ok(ScanSources::Files([file].into()))
    }

    /// Windows can't replace a file that is open, so a save would fall back
    /// to a write in place.
    #[cfg(not(unix))]
    fn source(path: &Path) -> PolarsResult<ScanSources> {
        Ok(ScanSources::Paths([pl_path(path)?].into_iter().collect()))
    }

    /// [`source`] for a format whose `key=value` folders are columns (Hive
    /// partitions). Polars reads them from the path, so such a file keeps it.
    fn partitioned(path: &Path) -> PolarsResult<(ScanSources, HiveOptions)> {
        let folders = path.parent().into_iter().flat_map(Path::components);
        if folders.into_iter().any(|c| c.as_os_str().to_string_lossy().contains('=')) {
            let by_path = ScanSources::Paths([pl_path(path)?].into_iter().collect());
            return Ok((by_path, HiveOptions::new_enabled()));
        }
        Ok((source(path)?, HiveOptions::new_disabled()))
    }

    pub fn csv(
        path: &Path,
        c: CsvShape,
        skip: usize,
        infer: usize,
        schema: Option<SchemaRef>,
    ) -> PolarsResult<LazyFrame> {
        LazyCsvReader::new_with_sources(source(path)?)
            .with_has_header(c.header == 1)
            .with_skip_rows(skip)
            .with_separator(c.sep)
            .with_quote_char(c.quote_char())
            .with_null_values(c.null_values())
            .with_infer_schema_length(Some(infer))
            .with_truncate_ragged_lines(true)
            .with_encoding(CsvEncoding::LossyUtf8)
            .with_schema(schema)
            .finish()
    }

    pub fn parquet(path: &Path) -> PolarsResult<LazyFrame> {
        let (source, hive_options) = partitioned(path)?;
        let args = ScanArgsParquet { hive_options, ..Default::default() };
        LazyFrame::scan_parquet_sources(source, args)
    }

    /// By path: a folder can hold more files than a process may keep open.
    pub fn parquet_glob(glob: &Path) -> PolarsResult<LazyFrame> {
        LazyFrame::scan_parquet(pl_path(glob)?, ScanArgsParquet::default())
    }

    pub fn ipc(path: &Path) -> PolarsResult<LazyFrame> {
        let (source, hive_options) = partitioned(path)?;
        let args = UnifiedScanArgs { hive_options, ..Default::default() };
        LazyFrame::scan_ipc_sources(source, Default::default(), args)
    }

    pub fn jsonl(path: &Path, infer: Option<NonZeroUsize>) -> PolarsResult<LazyFrame> {
        LazyJsonLineReader::new_with_sources(source(path)?).with_infer_schema_length(infer).finish()
    }
}

#[cfg(target_os = "emscripten")]
mod memory {
    use std::fs::File;

    use super::*;

    pub fn csv(
        path: &Path,
        c: CsvShape,
        skip: usize,
        infer: usize,
        schema: Option<SchemaRef>,
    ) -> PolarsResult<LazyFrame> {
        let parse = CsvParseOptions::default()
            .with_separator(c.sep)
            .with_quote_char(c.quote_char())
            .with_null_values(c.null_values())
            .with_truncate_ragged_lines(true)
            .with_encoding(CsvEncoding::LossyUtf8);
        let df = CsvReadOptions::default()
            .with_has_header(c.header == 1)
            .with_skip_rows(skip)
            .with_infer_schema_length(Some(infer))
            .with_schema(schema)
            .with_parse_options(parse)
            .try_into_reader_with_file_path(Some(path.to_owned()))?
            .finish()?;
        Ok(df.lazy())
    }

    pub fn parquet(path: &Path) -> PolarsResult<LazyFrame> {
        Ok(ParquetReader::new(File::open(path)?).finish()?.lazy())
    }

    pub fn parquet_glob(_: &Path) -> PolarsResult<LazyFrame> {
        polars_bail!(ComputeError: "a folder of Parquet files needs the streaming engine")
    }

    pub fn ipc(path: &Path) -> PolarsResult<LazyFrame> {
        Ok(IpcReader::new(File::open(path)?).finish()?.lazy())
    }

    pub fn jsonl(path: &Path, infer: Option<NonZeroUsize>) -> PolarsResult<LazyFrame> {
        let r = JsonReader::new(File::open(path)?).with_json_format(JsonFormat::JsonLines);
        Ok(r.infer_schema_len(infer).finish()?.lazy())
    }
}
