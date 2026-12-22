//! Reading a source from bytes: stdin, gzip, and format sniffing.

use super::*;

pub(super) fn open_stdin(format_override: Option<SourceKind>) -> Result<LoadedSource, OpenError> {
    open_stream(io::stdin().lock(), "<stdin>", format_override)?.ok_or(OpenError::EmptyStdin)
}

/// `buf` (compressed or not) as a source named `name`, in a tempfile: stdin, or
/// the clipboard's text (`gP`, S-46 B6). `format`: `None` sniffs it.
pub fn open_bytes(
    buf: Vec<u8>,
    name: &str,
    format: Option<SourceKind>,
) -> Result<LoadedSource, OpenError> {
    open_stream(&buf[..], name, format)?.ok_or(OpenError::EmptyStdin)
}

/// [`open_bytes`] of what `r` gives, copied to the tempfile as it arrives, so
/// a big pipe never sits in memory. `None`: `r` is empty.
fn open_stream(
    r: impl Read,
    name: &str,
    format: Option<SourceKind>,
) -> Result<Option<LoadedSource>, OpenError> {
    let Some(mut plain) = super::codec::sniffed(r)? else { return Ok(None) };
    let mut tmp = tempfile::NamedTempFile::new()?;
    io::copy(&mut plain, &mut tmp)?;
    tmp.flush()?;
    let kind = match format {
        Some(k) => k,
        None => {
            let mut head = Vec::new();
            std::fs::File::open(tmp.path())?.take(1 << 16).read_to_end(&mut head)?;
            sniff_format(&head)
        }
    };
    let (lazy, kind, csv, requoted) = scan(tmp.path(), kind, &super::ReadOpts::default())?;
    Ok(Some(LoadedSource {
        csv,
        _tempfile: requoted.or(Some(tmp)),
        ..LoadedSource::scanned(kind, name.to_string(), None, lazy)
    }))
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
