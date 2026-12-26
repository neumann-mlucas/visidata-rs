//! Reading a source from bytes: stdin, gzip, and format sniffing.

use super::*;

pub(super) fn open_stdin(
    format_override: Option<SourceKind>,
    o: &ReadOpts,
) -> Result<LoadedSource, OpenError> {
    open_stream(io::stdin().lock(), "<stdin>", format_override, o)?.ok_or(OpenError::EmptyStdin)
}

/// `buf` (compressed or not) as a source named `name`, in a tempfile: stdin, or
/// the clipboard's text (`gP`, S-46 B6). `format`: `None` sniffs it.
pub fn open_bytes(
    buf: Vec<u8>,
    name: &str,
    format: Option<SourceKind>,
    o: &ReadOpts,
) -> Result<LoadedSource, OpenError> {
    finish(open_stream(&buf[..], name, format, o)?.ok_or(OpenError::EmptyStdin)?, o)
}

/// [`open_bytes`] of what `r` gives, copied to the tempfile as it arrives, so
/// a big pipe never sits in memory. `None`: `r` is empty.
pub(super) fn open_stream(
    r: impl Read,
    name: &str,
    format: Option<SourceKind>,
    o: &ReadOpts,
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
            let kind = sniff_format(&head);
            let encoding = encoding::of_file(tmp.path(), o.encoding)?;
            if encoding::applies(kind) && !encoding.is_ascii_compatible() {
                let mut text = Vec::new();
                encoding::decode(&head[..], encoding, false, &mut text)?;
                head = text;
            }
            sniff_format(&head)
        }
    };
    let mut loaded = open_path(tmp.path(), kind, o)?;
    (loaded.display_name, loaded.path) = (name.to_string(), None);
    loaded._tempfile.get_or_insert(tmp);
    Ok(Some(loaded))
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
