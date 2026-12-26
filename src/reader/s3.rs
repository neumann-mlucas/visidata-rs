//! S3 sources (S-67 §5, cargo feature `s3`): `s3://bucket/key`.
//!
//! - Parquet and Arrow IPC objects, and globs of them, scan lazily through
//!   Polars: only the rows and columns a step needs travel.
//! - Other formats download to a tempfile and open as local files, so every
//!   local reading rule (blank lines, `csv_skipinitialspace`, codecs) holds.
//! - A prefix ending in `/` lists as a directory sheet: `<CR>` on a prefix
//!   lists it, on an object opens it.
//!
//! Credentials come from the AWS chain: `AWS_*` variables first, then the
//! `AWS_PROFILE` (or `default`) section of `~/.aws/credentials` and
//! `~/.aws/config`. vdrs stores no secret. Options `s3_endpoint` (MinIO, R2)
//! and `s3_anon` (unsigned requests for public buckets) are VisiData's.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// `s3://…`.
pub fn is_url(s: &str) -> bool {
    s.starts_with("s3://")
}

static ENDPOINT: RwLock<String> = RwLock::new(String::new());
static ANON: AtomicBool = AtomicBool::new(false);

/// Set options `s3_endpoint` (empty: AWS) and `s3_anon` for later S3 opens.
pub fn set_s3_options(endpoint: &str, anon: bool) {
    *ENDPOINT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = endpoint.to_string();
    ANON.store(anon, Ordering::Relaxed);
}

/// The prefix one level up: `s3://b/a/c/` → `s3://b/a/`; `None` at the bucket.
pub fn parent(url: &str) -> Option<String> {
    let rest = url.strip_prefix("s3://")?.trim_end_matches('/');
    let (up, _) = rest.rsplit_once('/')?;
    Some(format!("s3://{up}/"))
}

/// `[name]` sections of an INI file: the keys of section `want`.
fn ini_section(text: &str, want: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.trim() == want;
        } else if inside && let Some((k, v)) = line.split_once('=') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// Settings from the AWS files for `profile`: keys, token and region, in
/// object_store's names. `config` names a profile `[profile x]`, except
/// `[default]`.
pub fn profile_settings(credentials: &str, config: &str, profile: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in ini_section(credentials, profile) {
        match k.as_str() {
            "aws_access_key_id" | "aws_secret_access_key" | "aws_session_token" => out.push((k, v)),
            _ => {}
        }
    }
    let section = match profile {
        "default" => "default".to_string(),
        p => format!("profile {p}"),
    };
    for (k, v) in ini_section(config, &section) {
        if k == "region" {
            out.push(("aws_region".into(), v));
        }
    }
    out
}

/// Every setting an S3 client gets, in object_store's names.
pub fn settings() -> Vec<(String, String)> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let mut out = Vec::new();
    if env("AWS_ACCESS_KEY_ID").is_none() {
        let profile = env("AWS_PROFILE").unwrap_or_else(|| "default".into());
        let home = std::env::home_dir().unwrap_or_default();
        let read = |var: &str, file: &str| {
            let p = env(var).map_or_else(|| home.join(".aws").join(file), Into::into);
            std::fs::read_to_string(p).unwrap_or_default()
        };
        let creds = read("AWS_SHARED_CREDENTIALS_FILE", "credentials");
        let config = read("AWS_CONFIG_FILE", "config");
        out = profile_settings(&creds, &config, &profile);
    }
    if env("AWS_REGION").or_else(|| env("AWS_DEFAULT_REGION")).is_some() {
        out.retain(|(k, _)| k != "aws_region");
    }
    let endpoint = ENDPOINT.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if !endpoint.is_empty() {
        if endpoint.starts_with("http://") {
            out.push(("aws_allow_http".into(), "true".into()));
        }
        out.push(("aws_endpoint".into(), endpoint));
        if !out.iter().any(|(k, _)| k == "aws_region")
            && env("AWS_REGION").or_else(|| env("AWS_DEFAULT_REGION")).is_none()
        {
            out.push(("aws_region".into(), "us-east-1".into())); // any region for MinIO, R2
        }
    }
    if ANON.load(Ordering::Relaxed) {
        out.push(("aws_skip_signature".into(), "true".into()));
    }
    out
}

/// Whether the key (or glob) scans lazily: Parquet or Arrow IPC.
pub fn lazy_kind(url: &str) -> Option<super::SourceKind> {
    let name = url.rsplit('/').next().unwrap_or(url);
    match super::detect(std::path::Path::new(name)) {
        Ok(k @ (super::SourceKind::Parquet | super::SourceKind::Arrow))
            if !super::codec::is_compressed(std::path::Path::new(name)) =>
        {
            Some(k)
        }
        _ => None,
    }
}

#[cfg(feature = "s3")]
mod client {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use object_store::aws::{AmazonS3, AmazonS3Builder, AmazonS3ConfigKey};
    use object_store::path::Path as Key;
    use object_store::{ObjectStore, ObjectStoreExt};
    use polars::prelude::*;
    use tokio_stream::StreamExt;

    use super::super::{LoadedSource, OpenError, Parts, ReadOpts, SourceKind};

    fn err(e: impl std::fmt::Display) -> OpenError {
        OpenError::Polars(polars_err!(ComputeError: "s3: {e}"))
    }

    /// `s3://bucket/a/b` → (`s3://bucket`, `a/b`).
    fn split(url: &str) -> (String, String) {
        let rest = url.trim_start_matches("s3://");
        match rest.split_once('/') {
            Some((b, k)) => (format!("s3://{b}"), k.to_string()),
            None => (url.to_string(), String::new()),
        }
    }

    fn store(bucket: &str) -> Result<AmazonS3, OpenError> {
        let mut b = AmazonS3Builder::from_env().with_url(bucket);
        for (k, v) in super::settings() {
            let key: AmazonS3ConfigKey = k.parse().map_err(err)?;
            b = b.with_config(key, v);
        }
        b.build().map_err(err)
    }

    /// Run `fut` to its end on a runtime of its own thread: callers may be on
    /// a job thread or on `main`, inside or outside another runtime.
    fn block_on<T: Send>(fut: impl Future<Output = T> + Send) -> Result<T, OpenError> {
        std::thread::scope(|s| {
            s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(OpenError::Io)?;
                Ok(rt.block_on(fut))
            })
            .join()
            .map_err(|_| err("the S3 thread crashed"))?
        })
    }

    fn cloud_options() -> Result<polars::io::cloud::CloudOptions, OpenError> {
        let mut aws = Vec::new();
        for (k, v) in super::settings() {
            aws.push((k.parse::<AmazonS3ConfigKey>().map_err(err)?, v));
        }
        Ok(polars::io::cloud::CloudOptions::default().with_aws(aws))
    }

    /// Open `url`: a listing, a lazy scan or a downloaded object.
    pub fn open(url: &str, o: &ReadOpts) -> Result<LoadedSource, OpenError> {
        let shown = Some(PathBuf::from(url));
        if url.ends_with('/') {
            let df = list(url)?;
            return Ok(LoadedSource::from_df(SourceKind::Dir, url.into(), shown, df));
        }
        if let Some(kind) = super::lazy_kind(url) {
            let path = PlRefPath::try_from_path(Path::new(url))?;
            let lazy = match kind {
                SourceKind::Parquet => {
                    let args = ScanArgsParquet {
                        cloud_options: Some(cloud_options()?),
                        ..Default::default()
                    };
                    LazyFrame::scan_parquet(path, args)?
                }
                _ => {
                    let args = UnifiedScanArgs {
                        cloud_options: Some(cloud_options()?),
                        ..Default::default()
                    };
                    LazyFrame::scan_ipc(path, Default::default(), args)?
                }
            };
            return Ok(LoadedSource::scanned(kind, url.into(), shown, lazy));
        }
        if url.contains(['*', '?', '[']) {
            return Err(err("a glob opens Parquet or Arrow objects only"));
        }
        let (bucket, key) = split(url);
        let name = key.rsplit('/').next().unwrap_or(&key).to_string();
        let kind = super::super::detect(Path::new(&name))?;
        let s = store(&bucket)?;
        // the name keeps the inner suffix, so `.csv.gz` still decompresses
        let mut tmp = tempfile::Builder::new().suffix(&format!("-{name}")).tempfile()?;
        block_on(async {
            let mut parts = s.get(&Key::from(key.as_str())).await.map_err(err)?.into_stream();
            while let Some(part) = parts.next().await {
                tmp.write_all(&part.map_err(err)?)?;
            }
            tmp.flush().map_err(OpenError::from)
        })??;
        downloaded(tmp, kind, url, o)
    }

    /// The object at `url`, whose bytes are in `tmp`.
    pub(super) fn downloaded(
        tmp: tempfile::NamedTempFile,
        kind: SourceKind,
        url: &str,
        o: &ReadOpts,
    ) -> Result<LoadedSource, OpenError> {
        let mut loaded = super::super::open_path(tmp.path(), kind, o)?;
        loaded.display_name = url.to_string();
        // a file of parts (zip, workbook, database) opens them from the copy
        match kind.parts() {
            Parts::None => loaded.path = Some(url.into()),
            _ => loaded.copy_of = Some(url.to_string()),
        }
        loaded.keep_tempfile(tmp);
        Ok(loaded)
    }

    /// The objects and prefixes right under the prefix `url`, as directory rows.
    fn list(url: &str) -> Result<DataFrame, OpenError> {
        let (bucket, prefix) = split(url);
        let s = store(&bucket)?;
        let at = (!prefix.is_empty()).then(|| Key::from(prefix.trim_end_matches('/')));
        let res = block_on(async { s.list_with_delimiter(at.as_ref()).await })?.map_err(err)?;
        let mut rows = super::super::dir::Rows::default();
        for p in res.common_prefixes {
            let name = p.filename().unwrap_or_default().to_string();
            rows.push(".".into(), name, true, None, None, format!("{bucket}/{p}/"), None);
        }
        for o in res.objects {
            let name = o.location.filename().unwrap_or_default().to_string();
            let ms = Some(o.last_modified.timestamp_millis());
            let full = format!("{bucket}/{}", o.location);
            rows.push(".".into(), name, false, Some(o.size as i64), ms, full, None);
        }
        rows.finish()
    }
}

#[cfg(feature = "s3")]
pub use client::open;

/// Without the feature: an error that names it.
#[cfg(not(feature = "s3"))]
pub fn open(_url: &str, _o: &super::ReadOpts) -> Result<super::LoadedSource, super::OpenError> {
    Err(super::OpenError::Remote(
        "s3: this vdrs was built without it; install with --features s3".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_and_parents() {
        let creds = "[default]\naws_access_key_id = D\n[work]\naws_access_key_id = W\naws_secret_access_key = WS\n";
        let config = "[default]\nregion = eu-west-1\n[profile work]\nregion = us-west-2\n";
        let work = profile_settings(creds, config, "work");
        assert!(work.contains(&("aws_access_key_id".into(), "W".into())));
        assert!(work.contains(&("aws_region".into(), "us-west-2".into())));
        let def = profile_settings(creds, config, "default");
        assert!(def.contains(&("aws_region".into(), "eu-west-1".into())));
        assert_eq!(parent("s3://b/a/c/").as_deref(), Some("s3://b/a/"));
        assert_eq!(parent("s3://b/a/").as_deref(), Some("s3://b/"));
        assert_eq!(parent("s3://b/"), None);
        assert_eq!(lazy_kind("s3://b/p/*.parquet"), Some(super::super::SourceKind::Parquet));
        assert_eq!(lazy_kind("s3://b/x.csv"), None);
    }

    /// Against a real service only: `VDRS_S3_ENDPOINT` (MinIO) and
    /// `VDRS_S3_URL`, a prefix holding `a.csv` and `p.parquet`.
    #[test]
    fn lists_scans_and_downloads_on_a_service() {
        let (Ok(endpoint), Ok(url)) =
            (std::env::var("VDRS_S3_ENDPOINT"), std::env::var("VDRS_S3_URL"))
        else {
            eprintln!("skipped: set VDRS_S3_ENDPOINT and VDRS_S3_URL to test against S3");
            return;
        };
        set_s3_options(&endpoint, false);
        let open = |url: &str| open(url, &crate::reader::ReadOpts::default());
        let listing = open(&url).unwrap();
        assert_eq!(listing.kind, super::super::SourceKind::Dir);
        assert!(listing.lazy.collect().unwrap().height() >= 2);
        let csv = open(&format!("{url}a.csv")).unwrap();
        assert!(csv.lazy.collect().unwrap().height() > 0);
        let pq = open(&format!("{url}*.parquet")).unwrap();
        assert!(pq.lazy.collect().unwrap().height() > 0);
    }

    /// A table reads from the copy, so its source says what it is a copy of.
    #[cfg(feature = "s3")]
    #[test]
    fn a_downloaded_database_is_a_copy() {
        use crate::reader::{ReadOpts, SourceKind};
        let get = |text: &str, kind, url| {
            let tmp = tempfile::Builder::new().suffix("-x").tempfile().unwrap();
            match kind {
                SourceKind::Sqlite => {
                    rusqlite::Connection::open(tmp.path()).unwrap().execute_batch(text).unwrap();
                }
                _ => std::fs::write(tmp.path(), text).unwrap(),
            }
            client::downloaded(tmp, kind, url, &ReadOpts::default()).unwrap()
        };
        let db = get("create table t(id integer)", SourceKind::Sqlite, "s3://b/x.db");
        assert_eq!(db.copy_of.as_deref(), Some("s3://b/x.db"));
        let csv = get("a\n1\n", SourceKind::Csv, "s3://b/x.csv");
        assert_eq!((csv.copy_of, csv.path), (None, Some("s3://b/x.csv".into())));
    }

    #[test]
    fn without_the_feature_an_error_names_it() {
        if cfg!(feature = "s3") {
            return;
        }
        let e = super::super::open(std::ffi::OsStr::new("s3://b/x.parquet"), None).err().unwrap();
        assert!(e.to_string().contains("--features s3"), "{e}");
    }

    #[test]
    fn endpoint_and_anon_reach_the_client() {
        set_s3_options("http://localhost:9000", true);
        let s = settings();
        set_s3_options("", false);
        assert!(s.contains(&("aws_endpoint".into(), "http://localhost:9000".into())));
        assert!(s.contains(&("aws_allow_http".into(), "true".into())));
        assert!(s.contains(&("aws_skip_signature".into(), "true".into())));
    }
}
