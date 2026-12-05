//! The directory sheet (S-67 §4): a row per file, VisiData's `DirSheet`
//! columns. Read only: no rename, copy or delete.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use polars::prelude::*;

use super::OpenError;

/// Options `dir_depth` and `dir_hidden`. Global as `csv_skipinitialspace`.
static DEPTH: AtomicUsize = AtomicUsize::new(0);
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Set options `dir_depth` (levels of subdirectories listed; 0: none) and
/// `dir_hidden` (list names that start with `.`) for later directory opens.
pub fn set_dir_options(depth: usize, hidden: bool) {
    DEPTH.store(depth, Ordering::Relaxed);
    HIDDEN.store(hidden, Ordering::Relaxed);
}

#[derive(Default)]
struct Rows {
    dirs: Vec<String>,
    files: Vec<String>,
    exts: Vec<String>,
    sizes: Vec<Option<i64>>,
    times: Vec<Option<i64>>,
    abspaths: Vec<String>,
    modes: Vec<Option<String>>,
}

/// A row per entry of `root`, down `dir_depth` levels. `directory` is relative
/// to `root` (`.` at the top, `sub/` below), as the archive index. A directory
/// has `ext` `/`. Newest first, then by name (VisiData's order).
pub(super) fn index(root: &Path) -> Result<DataFrame, OpenError> {
    let mut rows = Rows::default();
    let abs = std::path::absolute(root)?;
    walk(&abs, Path::new(""), DEPTH.load(Ordering::Relaxed), &mut rows)?;
    let times = Column::new("modtime".into(), rows.times)
        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))?;
    let df = DataFrame::new_infer_height(vec![
        Column::new("directory".into(), rows.dirs),
        Column::new("filename".into(), rows.files),
        Column::new("ext".into(), rows.exts),
        Column::new("size".into(), rows.sizes),
        times,
        Column::new("abspath".into(), rows.abspaths),
        Column::new("mode".into(), rows.modes),
    ])?;
    let by = SortMultipleOptions::default()
        .with_order_descending_multi([true, false])
        .with_nulls_last(true);
    Ok(df.sort(["modtime", "filename"], by)?)
}

fn walk(dir: &Path, rel: &Path, depth: usize, out: &mut Rows) -> Result<(), OpenError> {
    let hidden = HIDDEN.load(Ordering::Relaxed);
    let named =
        |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", dir.display()));
    for entry in std::fs::read_dir(dir).map_err(named)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            continue;
        }
        // a link to a directory lists as the directory; a broken link still lists
        let meta = std::fs::metadata(entry.path()).or_else(|_| entry.metadata()).ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        out.dirs.push(match rel.as_os_str().is_empty() {
            true => ".".into(),
            false => format!("{}/", rel.display()),
        });
        out.exts.push(match is_dir {
            true => "/".into(),
            false => Path::new(&name)
                .extension()
                .map_or_else(String::new, |x| x.to_string_lossy().into_owned()),
        });
        out.sizes.push(meta.as_ref().map(|m| m.len() as i64));
        out.times.push(meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| {
            let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(d.as_millis() as i64)
        }));
        out.abspaths.push(entry.path().display().to_string());
        out.modes.push(meta.as_ref().map(mode));
        out.files.push(name.clone());
        if is_dir && depth > 0 {
            walk(&entry.path(), &rel.join(&name), depth - 1, out)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode(m: &std::fs::Metadata) -> String {
    use std::os::unix::fs::PermissionsExt;
    format!("{:o}", m.permissions().mode())
}

#[cfg(not(unix))]
fn mode(m: &std::fs::Metadata) -> String {
    if m.permissions().readonly() { "r".into() } else { "rw".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(df: &DataFrame, c: &str) -> Vec<String> {
        let c = df.column(c).unwrap().cast(&DataType::String).unwrap();
        c.str().unwrap().iter().map(|v| v.unwrap_or("").to_string()).collect()
    }

    #[test]
    fn lists_to_the_depth_and_hides_dot_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sub/deeper")).unwrap();
        std::fs::write(d.path().join("a.csv"), "x\n1\n").unwrap();
        std::fs::write(d.path().join(".hidden"), "").unwrap();
        std::fs::write(d.path().join("sub/b.tsv"), "y\n").unwrap();
        std::fs::write(d.path().join("sub/deeper/c.json"), "[]").unwrap();
        let names = |depth, hidden| {
            set_dir_options(depth, hidden);
            let mut v = col(&index(d.path()).unwrap(), "filename");
            v.sort();
            v
        };
        assert_eq!(names(0, false), ["a.csv", "sub"]);
        assert_eq!(names(0, true), [".hidden", "a.csv", "sub"]);
        assert_eq!(names(1, false), ["a.csv", "b.tsv", "deeper", "sub"]);
        assert_eq!(names(5, false), ["a.csv", "b.tsv", "c.json", "deeper", "sub"]);
        let df = index(d.path()).unwrap();
        set_dir_options(0, false);
        let row = col(&df, "filename").iter().position(|f| f == "c.json").unwrap();
        assert_eq!(col(&df, "directory")[row], "sub/deeper/");
        assert_eq!(col(&df, "ext")[row], "json");
        let sub = col(&df, "filename").iter().position(|f| f == "sub").unwrap();
        assert_eq!(col(&df, "ext")[sub], "/");
        assert!(col(&df, "abspath")[row].ends_with("c.json"));
        let shown = ["directory", "filename", "ext", "size", "modtime", "abspath", "mode"];
        assert_eq!(df.get_column_names(), shown);
    }
}
