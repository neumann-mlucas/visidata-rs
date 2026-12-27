//! A database table too big for memory: a Parquet tempfile, written in
//! batches, then scanned (S-110).

use std::fs::File;
use std::sync::Arc;

use polars::io::parquet::write::BatchedWriter;
use polars::prelude::*;
use tempfile::NamedTempFile;

/// A table's rows and, when they are on disk, the file to keep with them.
pub type Table = (LazyFrame, Option<NamedTempFile>);

pub struct ParquetTable {
    tmp: NamedTempFile,
    writer: BatchedWriter<File>,
}

impl ParquetTable {
    pub fn new(schema: &Schema) -> PolarsResult<Self> {
        let tmp = tempfile()?;
        let writer = ParquetWriter::new(tmp.reopen()?).batched(schema)?;
        Ok(Self { tmp, writer })
    }

    /// The next rows, with the columns of the schema.
    pub fn write(&mut self, mut rows: DataFrame) -> PolarsResult<()> {
        rows.align_chunks_par();
        self.writer.write_batch(&rows)
    }

    pub fn finish(self) -> PolarsResult<Table> {
        self.writer.finish()?;
        Ok((scan(&self.tmp)?, Some(self.tmp)))
    }
}

/// Run `rows` on the streaming engine into a Parquet file.
pub fn write(rows: LazyFrame) -> PolarsResult<Table> {
    let tmp = tempfile()?;
    let target = SinkTarget::Path(PlRefPath::try_from_path(tmp.path())?);
    let format = FileWriteFormat::Parquet(Arc::new(ParquetWriteOptions::default()));
    let sink = rows.sink(SinkDestination::File { target }, format, UnifiedSinkArgs::default())?;
    crate::sheet::collect_streaming(sink)?;
    Ok((scan(&tmp)?, Some(tmp)))
}

fn tempfile() -> std::io::Result<NamedTempFile> {
    tempfile::Builder::new().prefix("vdrs-table").suffix(".parquet").tempfile()
}

/// The rows of the Parquet file `tmp`; keep it alive as long as the plan.
pub fn scan(tmp: &NamedTempFile) -> PolarsResult<LazyFrame> {
    let path = PlRefPath::try_from_path(tmp.path())?;
    LazyFrame::scan_parquet(path, ScanArgsParquet::default())
}
