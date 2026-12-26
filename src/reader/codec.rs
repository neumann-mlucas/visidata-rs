//! Compression layers around a file (S-67 §2): `.gz`, `.zst`, `.bz2`, `.xz`.
//! This module owns the suffixes, the decoders and the encoders. A compressed file opens
//! from a tempfile with its plain bytes; the format comes from the inner
//! extension (`a.csv.zst` → csv) or `--format`.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Gzip,
    Zstd,
    Bzip2,
    Xz,
}

/// Whether the lowercase suffix `ext` names a tar, plain or compressed.
pub fn is_tar(ext: &str) -> bool {
    matches!(ext, "tar" | "tgz" | "tbz2" | "tbz" | "txz" | "tzst")
}

impl Codec {
    /// The codec a file suffix names, any case. `tgz` and its kin name a
    /// compressed tar.
    pub fn from_ext(ext: &str) -> Option<Codec> {
        match ext.to_ascii_lowercase().as_str() {
            "gz" | "tgz" => Some(Codec::Gzip),
            "zst" | "zstd" | "tzst" => Some(Codec::Zstd),
            "bz2" | "tbz2" | "tbz" => Some(Codec::Bzip2),
            "xz" | "txz" => Some(Codec::Xz),
            _ => None,
        }
    }

    /// The codec of `path`'s last suffix.
    pub fn of(path: &Path) -> Option<Codec> {
        path.extension().and_then(OsStr::to_str).and_then(Codec::from_ext)
    }

    /// The plain bytes of `inner`, decoded as a stream.
    pub fn reader<'a, R: Read + 'a>(self, inner: R) -> io::Result<Box<dyn Read + 'a>> {
        Ok(match self {
            Codec::Gzip => Box::new(flate2::read::MultiGzDecoder::new(inner)),
            Codec::Zstd => Box::new(zstd::stream::read::Decoder::new(inner)?),
            Codec::Bzip2 => Box::new(bzip2::read::MultiBzDecoder::new(inner)),
            Codec::Xz => Box::new(lzma_rust2::XzReader::new(inner, true)),
        })
    }

    /// What `f` writes, compressed into `out`.
    pub fn write<T, E: From<io::Error>>(
        self,
        out: &mut dyn Write,
        f: impl FnOnce(&mut dyn Write) -> Result<T, E>,
    ) -> Result<T, E> {
        Ok(match self {
            Codec::Gzip => {
                let mut e = flate2::write::GzEncoder::new(out, Default::default());
                let done = f(&mut e)?;
                e.finish()?;
                done
            }
            Codec::Zstd => {
                let mut e = zstd::stream::write::Encoder::new(out, 0)?;
                let done = f(&mut e)?;
                e.finish()?;
                done
            }
            Codec::Bzip2 => {
                let mut e = bzip2::write::BzEncoder::new(out, Default::default());
                let done = f(&mut e)?;
                e.finish()?;
                done
            }
            Codec::Xz => {
                let mut e = lzma_rust2::XzWriter::new(out, lzma_rust2::XzOptions::default())?;
                let done = f(&mut e)?;
                e.finish()?;
                done
            }
        })
    }

    /// The codec whose magic bytes start `buf` (stdin has no suffix).
    pub fn sniff(buf: &[u8]) -> Option<Codec> {
        if buf.starts_with(b"\x1f\x8b") {
            Some(Codec::Gzip)
        } else if buf.starts_with(b"\x28\xb5\x2f\xfd") {
            Some(Codec::Zstd)
        } else if buf.starts_with(b"BZh") {
            Some(Codec::Bzip2)
        } else if buf.starts_with(b"\xfd7zXZ\0") {
            Some(Codec::Xz)
        } else {
            None
        }
    }
}

/// Whether `path` has a compression suffix: its size says nothing about its
/// rows, and it can't be read from an offset (`:tail`).
pub fn is_compressed(path: &Path) -> bool {
    Codec::of(path).is_some()
}

/// The plain bytes of `path`, decoded by its suffix; the file as is without one.
pub fn open_plain(path: &Path) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(File::open(path)?);
    match Codec::of(path) {
        Some(c) => c.reader(file),
        None => Ok(Box::new(file)),
    }
}

/// `path` decoded to a tempfile the caller keeps alive; `None` when `path`
/// has no compression suffix. A decode error names the file.
pub fn decompress(path: &Path) -> io::Result<Option<tempfile::NamedTempFile>> {
    let Some(codec) = Codec::of(path) else {
        return Ok(None);
    };
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let mut tmp = tempfile::NamedTempFile::new()?;
    let mut r = codec.reader(BufReader::new(File::open(path).map_err(named)?)).map_err(named)?;
    io::copy(&mut r, &mut tmp).map_err(named)?;
    tmp.flush()?;
    Ok(Some(tmp))
}

/// The plain bytes of `r`, decoded as a stream when they start with a
/// codec's magic; as they are otherwise. `None`: `r` is empty.
pub fn sniffed<'a>(mut r: impl Read + 'a) -> io::Result<Option<Box<dyn Read + 'a>>> {
    let mut head = Vec::new();
    r.by_ref().take(8).read_to_end(&mut head)?;
    if head.is_empty() {
        return Ok(None);
    }
    let codec = Codec::sniff(&head);
    let all = io::Cursor::new(head).chain(r);
    Ok(Some(match codec {
        Some(c) => c.reader(BufReader::new(all))?,
        None => Box::new(all),
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `body` compressed with `codec`, for tests.
    pub(crate) fn encode(codec: Codec, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        codec.write(&mut out, |w| w.write_all(body)).unwrap();
        out
    }

    pub(crate) const ALL: [(Codec, &str); 4] =
        [(Codec::Gzip, "gz"), (Codec::Zstd, "zst"), (Codec::Bzip2, "bz2"), (Codec::Xz, "xz")];

    #[test]
    fn each_codec_round_trips_by_suffix_and_by_magic() {
        let dir = tempfile::tempdir().unwrap();
        for (codec, ext) in ALL {
            let packed = encode(codec, b"a,b\n1,2\n");
            assert_eq!(Codec::sniff(&packed), Some(codec), "{ext}");
            let mut plain = Vec::new();
            sniffed(&packed[..]).unwrap().unwrap().read_to_end(&mut plain).unwrap();
            assert_eq!(plain, b"a,b\n1,2\n", "{ext}");
            let p = dir.path().join(format!("x.csv.{ext}"));
            std::fs::write(&p, &packed).unwrap();
            let tmp = decompress(&p).unwrap().unwrap();
            assert_eq!(std::fs::read(tmp.path()).unwrap(), b"a,b\n1,2\n", "{ext}");
        }
        assert!(decompress(Path::new("x.csv")).unwrap().is_none());
    }

    #[test]
    fn a_corrupt_file_names_itself() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bad.csv.zst");
        std::fs::write(&p, b"not zstd").unwrap();
        let e = decompress(&p).unwrap_err().to_string();
        assert!(e.contains("bad.csv.zst"), "{e}");
    }
}
