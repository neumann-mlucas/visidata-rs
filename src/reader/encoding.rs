//! Text in another encoding than UTF-8 (S-98): decoded to a UTF-8 copy that
//! every text reader then reads.

use super::{OpenError, ReadOpts, SourceKind};
use encoding_rs::{DecoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use std::io::{self, Read, Write};
use std::path::Path;

/// The encoding `name` names: a WHATWG label (`latin1`, `cp1252`,
/// `shift_jis`) or one of Python's spellings of it (`latin-1`, `utf-8-sig`).
/// `latin1` is windows-1252, as in WHATWG.
pub fn encoding_named(name: &str) -> Option<&'static Encoding> {
    let name = name.trim().to_ascii_lowercase();
    let dashed = name.replace('_', "-");
    let label = match dashed.as_str() {
        "latin-1" => "latin1",
        "utf-8-sig" => "utf-8",
        "utf-16-le" => "utf-16le",
        "utf-16-be" => "utf-16be",
        _ => &dashed,
    };
    let known = |l: &str| Encoding::for_label_no_replacement(l.as_bytes());
    known(&name).or_else(|| known(label))
}

/// The encoding `path` is read in: `asked`, or the UTF-16 that the file's
/// byte order mark names. A UTF-8 file can't start with that mark.
pub fn of_file(path: &Path, asked: &'static Encoding) -> io::Result<&'static Encoding> {
    if ![UTF_8, UTF_16LE, UTF_16BE].contains(&asked) {
        return Ok(asked);
    }
    let mut head = Vec::new();
    std::fs::File::open(path)?.take(2).read_to_end(&mut head)?;
    Ok(match head[..] {
        [0xff, 0xfe] => UTF_16LE,
        [0xfe, 0xff] => UTF_16BE,
        _ => asked,
    })
}

/// The formats `encoding` applies to. HTML and GeoJSON are UTF-8, as in VisiData.
pub(super) fn applies(kind: SourceKind) -> bool {
    use SourceKind::*;
    matches!(kind, Csv | Tsv | Json | Jsonl | Jsonla | Fixed | Usv | Lsv | Yaml | Toml | Xml | Txt)
}

/// `path` as UTF-8 in a tempfile; `None` when it is read as it is. With
/// `strict` a byte that isn't in the encoding is an error, else it is `�`.
pub(super) fn decoded(
    path: &Path,
    kind: SourceKind,
    encoding: &'static Encoding,
    strict: bool,
) -> Result<Option<tempfile::NamedTempFile>, OpenError> {
    let file = std::fs::File::open(path)?;
    if encoding == UTF_8 {
        // these readers replace bad bytes themselves; the others fail on them
        let replaces = matches!(
            kind,
            SourceKind::Csv
                | SourceKind::Tsv
                | SourceKind::Fixed
                | SourceKind::Usv
                | SourceKind::Lsv
                | SourceKind::Txt
        );
        if replaces && !strict {
            return Ok(None);
        }
        match decode(&file, encoding, true, &mut io::sink()) {
            Err(OpenError::Encoding { .. }) if !strict => {}
            r => return r.map(|()| None),
        }
        io::Seek::rewind(&mut &file)?;
    }
    let mut out = io::BufWriter::new(tempfile::NamedTempFile::new()?);
    decode(file, encoding, strict, &mut out)?;
    Ok(Some(out.into_inner().map_err(|e| e.into_error())?))
}

/// Copy `r` to `out` as UTF-8, without its byte order mark.
pub(super) fn decode(
    mut r: impl Read,
    encoding: &'static Encoding,
    strict: bool,
    out: &mut impl Write,
) -> Result<(), OpenError> {
    let mut decoder = encoding.new_decoder_with_bom_removal();
    let (mut buf, mut text) = (vec![0; 1 << 16], vec![0; 1 << 17]);
    let mut line = 1;
    loop {
        let n = match r.read(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            n => n?,
        };
        let mut rest = &buf[..n];
        loop {
            let (state, read, written) =
                decoder.decode_to_utf8_without_replacement(rest, &mut text, n == 0);
            out.write_all(&text[..written])?;
            rest = &rest[read..];
            line += memchr::memchr_iter(b'\n', &text[..written]).count();
            match state {
                DecoderResult::InputEmpty => break,
                DecoderResult::OutputFull => {}
                DecoderResult::Malformed(..) if strict => {
                    return Err(OpenError::Encoding { name: encoding.name(), line });
                }
                DecoderResult::Malformed(..) => out.write_all("\u{fffd}".as_bytes())?,
            }
        }
        if n == 0 {
            return Ok(());
        }
    }
}

/// `lines` of a growing file (`:tail`) as UTF-8.
pub(super) fn decoded_lines(lines: &[u8], o: &ReadOpts) -> Result<Vec<u8>, OpenError> {
    let mut out = Vec::with_capacity(lines.len());
    decode(lines, o.encoding, o.strict, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{SHIFT_JIS, WINDOWS_1252};

    #[test]
    fn python_spellings_name_an_encoding() {
        for n in ["latin1", "latin-1", "Latin_1", "iso-8859-1", "cp1252"] {
            assert_eq!(encoding_named(n), Some(WINDOWS_1252), "{n}");
        }
        for n in ["utf-8", "UTF8", "utf_8", "utf-8-sig"] {
            assert_eq!(encoding_named(n), Some(UTF_8), "{n}");
        }
        assert_eq!(encoding_named("utf_16_be"), Some(UTF_16BE));
        assert_eq!(encoding_named("shift_jis"), Some(SHIFT_JIS));
        for n in ["", "cp437", "utf-32", "klingon"] {
            assert_eq!(encoding_named(n), None, "{n}");
        }
    }

    #[test]
    fn a_character_across_two_reads_decodes() {
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                let n = self.0.len().min(1);
                b[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let (bytes, _, _) = SHIFT_JIS.encode("日本,x\n");
        let mut out = Vec::new();
        decode(Slow(&bytes), SHIFT_JIS, true, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "日本,x\n");
    }
}
