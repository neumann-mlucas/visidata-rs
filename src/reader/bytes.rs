//! Reading a source from bytes: stdin, gzip, and format sniffing.

use super::*;

pub(super) fn open_stdin(format_override: Option<SourceKind>) -> Result<LoadedSource, OpenError> {
    // csvlens-style: drain stdin to a tempfile, then scan it.
    let mut buf = Vec::new();
    io::stdin().read_to_end(&mut buf)?;
    if buf.is_empty() {
        return Err(OpenError::EmptyStdin);
    }
    open_bytes(buf, "<stdin>", format_override)
}

/// `buf` (gzip or not) as a source named `name`, in a tempfile: stdin, or
/// the clipboard's text (`gP`, S-46 B6). `format`: `None` sniffs it.
pub fn open_bytes(
    buf: Vec<u8>,
    name: &str,
    format: Option<SourceKind>,
) -> Result<LoadedSource, OpenError> {
    let mut tmp = tempfile::NamedTempFile::new()?;
    let buf = gunzip_if_gz(buf)?;
    tmp.write_all(&buf)?;
    tmp.flush()?;
    let kind = match format {
        Some(k) => k,
        None => sniff_format(&buf),
    };
    let (lazy, kind, csv) = scan(tmp.path(), kind, 1)?;
    Ok(LoadedSource {
        csv,
        _tempfile: Some(tmp),
        ..LoadedSource::scanned(kind, name.to_string(), None, lazy)
    })
}

/// Gzip (`\x1f\x8b`) stdin is decompressed, then sniffed as its content.
pub(super) fn gunzip_if_gz(buf: Vec<u8>) -> io::Result<Vec<u8>> {
    if !buf.starts_with(b"\x1f\x8b") {
        return Ok(buf);
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&buf[..]).read_to_end(&mut out)?;
    Ok(out)
}

/// Dumb header-byte sniff: the magic of a binary format read here, otherwise
/// JSON's first byte or tabs-vs-commas on the first line.
/// ponytail: any zip is taken for xlsx (the only zip format read); swap to
/// the `infer` crate when another one is supported.
pub(super) fn sniff_format(buf: &[u8]) -> SourceKind {
    let magic: [(&[u8], SourceKind); 4] = [
        (b"PAR1", SourceKind::Parquet),
        (b"ARROW1", SourceKind::Arrow),
        (b"PK\x03\x04", SourceKind::Xlsx),
        (b"SQLite format 3\0", SourceKind::Sqlite),
    ];
    if let Some((_, k)) = magic.iter().find(|(m, _)| buf.starts_with(m)) {
        return *k;
    }
    let first = buf.split(|b| *b == b'\n').next().unwrap_or(&[]);
    let trimmed = first.strip_prefix(b"\xef\xbb\xbf").unwrap_or(first);
    match trimmed.first() {
        Some(b'[') => return SourceKind::Json,
        Some(b'{') => return SourceKind::Jsonl,
        _ => {}
    }
    let tabs = trimmed.iter().filter(|b| **b == b'\t').count();
    let commas = trimmed.iter().filter(|b| **b == b',').count();
    if tabs > commas { SourceKind::Tsv } else { SourceKind::Csv }
}
