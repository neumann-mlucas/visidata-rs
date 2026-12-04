//! Zip and tar archives (S-42 D, S-67 §3): the list of members, VisiData's
//! columns; `<CR>` opens one through the reader for its extension.
//! A tar may sit in a compression layer (`.tar.gz`, `.tgz`, `.tar.zst`, …);
//! it is read as a stream through that layer. Zip and tar are told apart by
//! their first bytes, so a member's own suffix never decides.

use std::io::{Read, Write};
use std::path::Path;

use polars::prelude::*;

use super::codec;
use super::{LoadedSource, OpenError};

fn bad(e: impl std::fmt::Display) -> OpenError {
    OpenError::Polars(polars_err!(ComputeError: "archive: {e}"))
}

fn archive(path: &Path) -> Result<::zip::ZipArchive<std::fs::File>, OpenError> {
    ::zip::ZipArchive::new(std::fs::File::open(path)?).map_err(bad)
}

/// A zip starts with `PK`; everything else is read as a tar.
fn is_zip(path: &Path) -> Result<bool, OpenError> {
    if codec::is_compressed(path) {
        return Ok(false); // a zip has no outer compression layer
    }
    let mut magic = [0u8; 2];
    let n = std::fs::File::open(path)?.read(&mut magic)?;
    Ok(n == 2 && &magic == b"PK")
}

fn tar(path: &Path) -> Result<::tar::Archive<Box<dyn Read>>, OpenError> {
    Ok(::tar::Archive::new(codec::open_plain(path)?))
}

/// `a/b.csv` → (`a/`, `b.csv`); a top-level member's directory is `.`,
/// as VisiData's.
fn split(name: &str) -> (String, String) {
    let name = name.trim_end_matches('/');
    match name.rsplit_once('/') {
        Some((dir, file)) => (format!("{dir}/"), file.to_string()),
        None => (".".into(), name.to_string()),
    }
}

/// One row per member: `directory filename ext size compressed_size date_time`
/// for a zip; `directory filename ext size date_time type` for a tar.
pub(super) fn index(path: &Path) -> Result<DataFrame, OpenError> {
    if !is_zip(path)? {
        return tar_index(path);
    }
    let mut zip = archive(path)?;
    let n = zip.len();
    let (mut dirs, mut files, mut exts) = (Vec::new(), Vec::new(), Vec::new());
    let (mut sizes, mut packed, mut times) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let f = zip.by_index(i).map_err(bad)?;
        let name = f.name().map_err(bad)?.to_string();
        let (dir, file) = split(&name);
        let ext = match f.is_dir() {
            true => "/".to_string(),
            false => Path::new(&file)
                .extension()
                .map_or_else(String::new, |e| e.to_string_lossy().into_owned()),
        };
        dirs.push(dir);
        files.push(file);
        exts.push(ext);
        sizes.push(f.size() as i64);
        packed.push(f.compressed_size() as i64);
        times.push(f.last_modified().map(|t| {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                t.year(),
                t.month(),
                t.day(),
                t.hour(),
                t.minute(),
                t.second()
            )
        }));
    }
    DataFrame::new_infer_height(vec![
        Column::new("directory".into(), dirs),
        Column::new("filename".into(), files),
        Column::new("ext".into(), exts),
        Column::new("size".into(), sizes),
        Column::new("compressed_size".into(), packed),
        Column::new("date_time".into(), times),
    ])
    .map_err(OpenError::from)
}

/// A tar's members in archive order. `type`: VisiData's `file`,
/// `directory`, `link` (symbolic or hard) or `other`.
fn tar_index(path: &Path) -> Result<DataFrame, OpenError> {
    let mut ar = tar(path)?;
    let (mut dirs, mut files, mut exts) = (Vec::new(), Vec::new(), Vec::new());
    let (mut sizes, mut times, mut types) = (Vec::new(), Vec::new(), Vec::new());
    for e in ar.entries().map_err(bad)? {
        let e = e.map_err(bad)?;
        let name = e.path().map_err(bad)?.to_string_lossy().into_owned();
        let name = name.strip_prefix("./").unwrap_or(&name).to_string();
        if name.is_empty() {
            continue; // the `./` entry of `tar -C dir .`
        }
        let t = e.header().entry_type();
        let (dir, file) = split(&name);
        exts.push(match t.is_dir() {
            true => "/".to_string(),
            false => Path::new(&file)
                .extension()
                .map_or_else(String::new, |x| x.to_string_lossy().into_owned()),
        });
        dirs.push(dir);
        files.push(file);
        sizes.push(e.size() as i64);
        times.push(e.header().mtime().ok().map(|s| s as i64 * 1000));
        types.push(match t {
            _ if t.is_dir() => "directory",
            _ if t.is_symlink() || t.is_hard_link() => "link",
            _ if t.is_file() => "file",
            _ => "other",
        });
    }
    let times = Column::new("date_time".into(), times)
        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))?;
    DataFrame::new_infer_height(vec![
        Column::new("directory".into(), dirs),
        Column::new("filename".into(), files),
        Column::new("ext".into(), exts),
        Column::new("size".into(), sizes),
        times,
        Column::new("type".into(), types),
    ])
    .map_err(OpenError::from)
}

/// Copy the member's bytes into `out`. A tar is read from the start up to the
/// member: it has no central directory.
fn copy_member(path: &Path, member: &str, out: &mut impl Write) -> Result<(), OpenError> {
    if is_zip(path)? {
        let mut zip = archive(path)?;
        let mut f = zip.by_name(member).map_err(bad)?;
        std::io::copy(&mut f, out)?;
        return Ok(());
    }
    let mut ar = tar(path)?;
    for e in ar.entries().map_err(bad)? {
        let mut e = e.map_err(bad)?;
        let name = e.path().map_err(bad)?.to_string_lossy().into_owned();
        if name.strip_prefix("./").unwrap_or(&name) == member {
            std::io::copy(&mut e, out)?;
            return Ok(());
        }
    }
    Err(bad(format!("{member}: no such member")))
}

/// The member at index row (`directory`, `filename`), opened by its
/// extension from a tempfile the source keeps alive. A member that is
/// itself an archive opens as its members index.
/// `member` of the archive at `path`, copied to a tempfile with the
/// member's extension. Only that extension reaches the filesystem.
pub fn extract_member(path: &Path, member: &str) -> Result<tempfile::NamedTempFile, OpenError> {
    let ext = Path::new(member)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut tmp = tempfile::Builder::new().suffix(&ext).tempfile()?;
    copy_member(path, member, &mut tmp)?;
    tmp.flush()?;
    Ok(tmp)
}

pub(super) fn open_member(
    path: &Path,
    member: &str,
    o: &super::ReadOpts,
) -> Result<LoadedSource, OpenError> {
    let tmp = extract_member(path, member)?;
    let kind = super::detect(Path::new(member))?;
    let mut loaded = super::open_path(tmp.path(), kind, o)?;
    loaded.display_name = format!("{}:{member}", path.display());
    // A nested archive's `<CR>` reads its members from the tempfile.
    if kind != super::SourceKind::Zip {
        loaded.path = Some(path.to_owned());
    }
    // a .gz member or a JSONL with comments already copied it to its own tempfile
    if loaded._tempfile.is_none() {
        loaded._tempfile = Some(tmp);
    }
    Ok(loaded)
}

/// The member a list row names: `directory` + `filename` (`.` is the top).
pub fn member_name(directory: &str, filename: &str) -> String {
    match directory {
        "." | "" => filename.to_string(),
        d => format!("{d}{filename}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_list_and_open() {
        let mut t = tempfile::Builder::new().suffix(".zip").tempfile().unwrap();
        {
            let mut z = ::zip::ZipWriter::new(&mut t);
            z.start_file("d/a.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x,y\n1,2\n").unwrap();
            z.start_file("top.csv", ::zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"z\n3\n").unwrap();
            z.finish().unwrap();
        }
        let df = index(t.path()).unwrap();
        let col = |c: &str| -> Vec<String> {
            let c = df.column(c).unwrap();
            c.str().unwrap().iter().map(|v| v.unwrap_or("").to_string()).collect()
        };
        assert_eq!(col("directory"), ["d/", "."]);
        assert_eq!(col("filename"), ["a.csv", "top.csv"]);
        assert_eq!(member_name("d/", "a.csv"), "d/a.csv");
        let m = open_member(t.path(), "d/a.csv", &crate::reader::ReadOpts::default()).unwrap();
        assert_eq!(m.lazy.collect().unwrap().shape(), (1, 2));
    }
}
