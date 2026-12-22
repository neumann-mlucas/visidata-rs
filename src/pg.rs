//! Postgres sources (S-67 §6, design A): `postgres://user@host/db` opens an
//! index of the tables and views; `url:schema.table` (or `<CR>`) one table,
//! streamed with `COPY … TO STDOUT (FORMAT csv)` into the Polars CSV reader
//! and cast by the catalog's types. Read only.
//!
//! A password never leaves this module: sources, titles, sessions and history
//! carry the URL with `***` in its place ([`redact`]); the full URL stays in a
//! process-wide map for reconnects. Without the URL's password vdrs reads
//! `PGPASSWORD` or `~/.pgpass`, and `PGUSER` `PGHOST` `PGPORT` `PGDATABASE`
//! fill what the URL leaves out, as libpq does.
//!
//! The client is compiled only with the cargo feature `postgres`; without it
//! every open is an error that names the feature.

use std::collections::HashMap;
use std::sync::Mutex;

use polars::prelude::*;

/// `postgres://…` or `postgresql://…`.
pub fn is_url(s: &str) -> bool {
    s.starts_with("postgres://") || s.starts_with("postgresql://")
}

/// `url` split into the database URL and the table part, in either form:
/// `postgres://h/db:public.users` (after the last `:` past the host) or
/// VisiData's `postgres://h/db/users` (after the database). A `?query` stays
/// on the database URL.
pub fn split_part(url: &str) -> (String, Option<&str>) {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    let path_at = base.find("://").map_or(0, |i| i + 3);
    let path_at = base[path_at..].find('/').map_or(base.len(), |i| path_at + i);
    let path = &base[path_at..];
    let (db, part) = match (path.rfind(':'), path.get(1..).and_then(|p| p.find('/'))) {
        (Some(i), _) => (&base[..path_at + i], Some(&path[i + 1..])),
        (None, Some(j)) => (&base[..path_at + 1 + j], Some(&path[j + 2..])),
        (None, None) => (base, None),
    };
    let part = part.filter(|p| !p.is_empty());
    (query.map_or_else(|| db.to_string(), |q| format!("{db}?{q}")), part)
}

/// Option `postgres_schema` (VisiData's): the schema of a table named without one.
static SCHEMA: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// Set option `postgres_schema`; empty: `public`.
pub fn set_schema(schema: &str) {
    *SCHEMA.write().unwrap_or_else(std::sync::PoisonError::into_inner) = schema.to_string();
}

/// `part` as (schema, table): `schema.table`, or a bare table in
/// `postgres_schema`.
pub fn schema_table(part: &str) -> (String, &str) {
    if let Some((s, t)) = part.split_once('.') {
        return (s.to_string(), t);
    }
    let s = SCHEMA.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    (if s.is_empty() { "public".to_string() } else { s.clone() }, part)
}

/// Where a URL's password sits: the byte range after `user:` and before `@`.
fn password_span(url: &str) -> Option<std::ops::Range<usize>> {
    let start = url.find("://")? + 3;
    let auth_end = start + url[start..].find('/').unwrap_or(url.len() - start);
    let at = start + url[start..auth_end].rfind('@')?;
    let colon = start + url[start..at].find(':')?;
    Some(colon + 1..at)
}

/// `url` with its password as `***`, in `user:pw@` or a `password=` query
/// parameter (libpq takes both); as it is when it has none.
pub fn redact(url: &str) -> String {
    let url = match password_span(url) {
        Some(r) if !r.is_empty() => format!("{}***{}", &url[..r.start], &url[r.end..]),
        _ => url.to_string(),
    };
    let Some((base, query)) = url.split_once('?') else { return url };
    let params: Vec<String> = query
        .split('&')
        .map(|kv| match kv.strip_prefix("password=") {
            Some(pw) if !pw.is_empty() => "password=***".to_string(),
            _ => kv.to_string(),
        })
        .collect();
    format!("{base}?{}", params.join("&"))
}

/// `text` with the password of every Postgres URL in it as `***` (history lines).
pub fn redact_all(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("postgres") {
        let (before, from) = rest.split_at(i);
        out.push_str(before);
        let end = from.find(char::is_whitespace).unwrap_or(from.len());
        let word = &from[..end];
        out.push_str(&if is_url(word) { redact(word) } else { word.to_string() });
        rest = &from[end..];
    }
    out.push_str(rest);
    out
}

/// Full URLs by their redacted form, for reconnects in this process.
static SECRETS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Keep `url`'s password for this process; returns the redacted URL that
/// sources and titles carry.
pub fn remember(url: &str) -> String {
    let shown = redact(url);
    if shown != url {
        let mut m = SECRETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.get_or_insert_with(HashMap::new).insert(shown.clone(), url.to_string());
    }
    shown
}

/// The URL to connect with: the remembered full one. A redacted URL this
/// process didn't open (a session from an earlier run) loses its `***`, so
/// `PGPASSWORD` or `~/.pgpass` gives the password, not the text `***`.
#[cfg_attr(not(feature = "postgres"), allow(dead_code))]
fn recall(shown: &str) -> String {
    let m = SECRETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(url) = m.as_ref().and_then(|m| m.get(shown)) {
        return url.clone();
    }
    let url = match password_span(shown) {
        Some(r) if &shown[r.clone()] == "***" => {
            format!("{}{}", &shown[..r.start - 1], &shown[r.end..])
        }
        _ => shown.to_string(),
    };
    let Some((base, query)) = url.split_once('?') else { return url };
    let params: Vec<&str> = query.split('&').filter(|kv| *kv != "password=***").collect();
    match params.is_empty() {
        true => base.to_string(),
        false => format!("{base}?{}", params.join("&")),
    }
}

/// The password `~/.pgpass` gives (`host:port:db:user:password`, `*` matches
/// anything, `\:` and `\\` escape), as libpq reads it: the first match wins.
pub fn pgpass_lookup(text: &str, host: &str, port: &str, db: &str, user: &str) -> Option<String> {
    for line in text.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut fields = Vec::new();
        let (mut cur, mut esc) = (String::new(), false);
        for c in line.chars() {
            match (esc, c) {
                (true, c) => {
                    cur.push(c);
                    esc = false;
                }
                (false, '\\') => esc = true,
                (false, ':') if fields.len() < 4 => fields.push(std::mem::take(&mut cur)),
                (false, c) => cur.push(c),
            }
        }
        fields.push(cur);
        let [h, p, d, u, pw] = fields.as_slice() else { continue };
        let ok = |f: &str, v: &str| f == "*" || f == v;
        if ok(h, host) && ok(p, port) && ok(d, db) && ok(u, user) {
            return Some(pw.clone());
        }
    }
    None
}

/// How a column of catalog type `pg` (`format_type`) reads: the Polars type,
/// and the SQL that selects it as text in the form the cast expects.
#[derive(Debug, Clone, PartialEq)]
pub enum ColType {
    Int(DataType),
    Float(DataType),
    /// `numeric(p,s)`.
    Decimal(usize, usize),
    Bool,
    Date,
    /// `timestamp` (`tz` false) or `timestamptz` (read in UTC).
    Datetime {
        tz: bool,
    },
    Text,
}

/// The Polars side of each Postgres type (S-67 §6.4).
pub fn col_type(pg: &str) -> ColType {
    // the name without its `(…)`: `timestamp(6) without time zone` puts it inside
    let base = match (pg.find('('), pg.find(')')) {
        (Some(i), Some(j)) if i < j => format!("{}{}", &pg[..i], &pg[j + 1..]),
        _ => pg.to_string(),
    };
    match base.trim() {
        "smallint" => ColType::Int(DataType::Int16),
        "integer" => ColType::Int(DataType::Int32),
        "bigint" => ColType::Int(DataType::Int64),
        "real" => ColType::Float(DataType::Float32),
        "double precision" => ColType::Float(DataType::Float64),
        "numeric" => {
            let args = pg.split_once('(').map(|(_, a)| a.trim_end_matches(')'));
            let ps: Vec<usize> = args
                .into_iter()
                .flat_map(|a| a.split(','))
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            match ps.as_slice() {
                [p, s] => ColType::Decimal(*p, *s),
                [p] => ColType::Decimal(*p, 0),
                _ => ColType::Float(DataType::Float64),
            }
        }
        "boolean" => ColType::Bool,
        "date" => ColType::Date,
        "timestamp without time zone" => ColType::Datetime { tz: false },
        "timestamp with time zone" => ColType::Datetime { tz: true },
        _ => ColType::Text,
    }
}

/// `"x"` as a Postgres identifier.
pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The select-list item for column `name` of type `t`: timestamps as ISO text
/// in UTC, so one parse format fits every server setting.
fn select_item(name: &str, t: &ColType) -> String {
    let c = ident(name);
    match t {
        ColType::Datetime { tz: true } => {
            format!("to_char({c} AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US') AS {c}")
        }
        ColType::Datetime { tz: false } => {
            format!("to_char({c}, 'YYYY-MM-DD\"T\"HH24:MI:SS.US') AS {c}")
        }
        _ => c,
    }
}

/// `COPY` text for `columns` of `schema.table`.
pub fn copy_sql(schema: &str, table: &str, columns: &[(String, ColType)]) -> String {
    let items: Vec<String> = columns.iter().map(|(n, t)| select_item(n, t)).collect();
    let list = if items.is_empty() { "*".into() } else { items.join(", ") };
    format!(
        "COPY (SELECT {list} FROM {}.{}) TO STDOUT (FORMAT csv, HEADER true)",
        ident(schema),
        ident(table)
    )
}

/// CSV bytes from `COPY`, every column read as text, then cast by `columns`.
pub fn read_copy(
    csv: impl polars::io::mmap::MmapBytesReader,
    columns: &[(String, ColType)],
) -> PolarsResult<DataFrame> {
    let schema: Schema =
        columns.iter().map(|(n, _)| Field::new(n.as_str().into(), DataType::String)).collect();
    let df = CsvReadOptions::default()
        .with_has_header(true)
        .with_schema(Some(Arc::new(schema)))
        .into_reader_with_file_handle(csv)
        .finish()?;
    let casts: Vec<Expr> = columns
        .iter()
        .map(|(n, t)| {
            let c = col(n.as_str());
            match t {
                ColType::Int(d) | ColType::Float(d) => c.strict_cast(d.clone()),
                ColType::Decimal(p, s) => c.strict_cast(DataType::Decimal(*p, *s)),
                ColType::Bool => c.eq(lit("t")),
                // `infinity`, `-infinity` and BC dates have no Polars value: null
                ColType::Date => c.str().to_date(StrptimeOptions {
                    format: Some("%Y-%m-%d".into()),
                    strict: false,
                    ..Default::default()
                }),
                ColType::Datetime { tz } => {
                    let d = c.str().to_datetime(
                        Some(TimeUnit::Microseconds),
                        None,
                        StrptimeOptions {
                            format: Some("%Y-%m-%dT%H:%M:%S%.f".into()),
                            strict: false,
                            ..Default::default()
                        },
                        lit("raise"),
                    );
                    match tz {
                        true => d.dt().replace_time_zone(
                            Some(TimeZone::UTC),
                            lit("raise"),
                            NonExistent::Raise,
                        ),
                        false => d,
                    }
                }
                ColType::Text => c,
            }
            .alias(n.as_str())
        })
        .collect();
    match df.clone().lazy().with_columns(casts.clone()).collect() {
        Ok(df) => Ok(df),
        // a numeric too wide for Polars' decimal: read those as floats
        Err(_) => {
            let floats: Vec<Expr> = columns
                .iter()
                .zip(casts)
                .map(|((n, t), e)| match t {
                    ColType::Decimal(..) => col(n.as_str()).strict_cast(DataType::Float64),
                    _ => e,
                })
                .collect();
            df.lazy().with_columns(floats).collect()
        }
    }
}

#[cfg(feature = "postgres")]
mod client;
#[cfg(feature = "postgres")]
pub use client::{exec, index, open_table};

#[cfg(not(feature = "postgres"))]
mod client {
    use polars::prelude::*;

    const OFF: &str = "postgres: this vdrs was built without it; install with --features postgres";

    pub fn index(_url: &str) -> Result<DataFrame, String> {
        Err(OFF.into())
    }

    pub fn open_table(_url: &str, _part: &str) -> Result<DataFrame, String> {
        Err(OFF.into())
    }

    pub fn exec(_url: &str, _sql: &str) -> Result<Option<DataFrame>, String> {
        Err(OFF.into())
    }
}
#[cfg(not(feature = "postgres"))]
pub use client::{exec, index, open_table};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_never_show() {
        let url = "postgres://ann:s3cr:t@db.example:5432/shop?sslmode=require";
        assert_eq!(redact(url), "postgres://ann:***@db.example:5432/shop?sslmode=require");
        assert_eq!(redact("postgres://ann@h/db"), "postgres://ann@h/db");
        assert_eq!(redact("postgresql://h/db"), "postgresql://h/db");
        let line = format!("open {url} x");
        assert_eq!(redact_all(&line), format!("open {} x", redact(url)));
        assert_eq!(redact_all("sort postgres_col"), "sort postgres_col");
        // libpq takes the password as a query parameter too
        let q = "postgres://ann@h/db?sslmode=require&password=s3cr&x=1";
        assert_eq!(redact(q), "postgres://ann@h/db?sslmode=require&password=***&x=1");
        assert_eq!(recall(&remember(q)), q);
        assert_eq!(redact("postgres://h/db?password="), "postgres://h/db?password=");
        // a redacted URL from an earlier run: no password, so PGPASSWORD or .pgpass
        assert_eq!(recall("postgres://bob:***@h/db"), "postgres://bob@h/db");
        assert_eq!(recall("postgres://h/db?password=***&x=1"), "postgres://h/db?x=1");
        assert_eq!(recall("postgres://h/db?password=***"), "postgres://h/db");
        assert_eq!(recall("postgres://bob@h/db"), "postgres://bob@h/db");
        let shown = remember(url);
        assert!(!shown.contains("s3cr"));
        assert_eq!(recall(&shown), url);
    }

    #[test]
    fn parts_split_after_the_path() {
        let split = |u| {
            let (db, part) = split_part(u);
            (db, part.map(String::from))
        };
        let db = |u: &str, p: Option<&str>| (u.to_string(), p.map(String::from));
        assert_eq!(split("postgres://u@h:5432/db"), db("postgres://u@h:5432/db", None));
        assert_eq!(
            split("postgres://u:p@h:5432/db:public.users"),
            db("postgres://u:p@h:5432/db", Some("public.users"))
        );
        assert_eq!(split("postgres://h"), db("postgres://h", None));
        // VisiData's form; a host-less URL; a query stays on the database
        assert_eq!(split("postgres://h/db/users"), db("postgres://h/db", Some("users")));
        assert_eq!(split("postgres:///vdtest/we\"ird"), db("postgres:///vdtest", Some("we\"ird")));
        assert_eq!(
            split("postgres://h/db/users?sslmode=require"),
            db("postgres://h/db?sslmode=require", Some("users"))
        );
        assert_eq!(split("postgres://h/db/"), db("postgres://h/db", None));
        assert_eq!(
            split("postgres://h/db?sslmode=disable"),
            db("postgres://h/db?sslmode=disable", None)
        );
    }

    #[test]
    fn pgpass_first_match_wins_with_wildcards_and_escapes() {
        let text = "# comment\nother:*:*:*:no\n*:5432:shop:ann:pa\\:ss\n*:*:*:*:any\n";
        assert_eq!(pgpass_lookup(text, "h", "5432", "shop", "ann").as_deref(), Some("pa:ss"));
        assert_eq!(pgpass_lookup(text, "h", "5433", "shop", "ann").as_deref(), Some("any"));
        assert_eq!(pgpass_lookup("", "h", "1", "d", "u"), None);
    }

    #[test]
    fn copy_csv_casts_by_catalog_type() {
        let cols: Vec<(String, ColType)> = [
            ("id", "integer"),
            ("amt", "numeric(10,2)"),
            ("ok", "boolean"),
            ("day", "date"),
            ("at", "timestamp with time zone"),
            ("tags", "text[]"),
        ]
        .iter()
        .map(|(n, t)| (n.to_string(), col_type(t)))
        .collect();
        let csv = "id,amt,ok,day,at,tags\n1,12.50,t,2024-01-02,2024-01-02T03:04:05.000006,\"{a,b}\"\n2,,f,,,\n";
        let df = read_copy(std::io::Cursor::new(csv), &cols).unwrap();
        let types: Vec<String> = df.dtypes().iter().map(|d| d.to_string()).collect();
        assert_eq!(types[0], "i32");
        assert!(types[1].starts_with("decimal"), "{types:?}");
        assert_eq!(types[2], "bool");
        assert_eq!(types[3], "date");
        assert!(types[4].contains("UTC"), "{types:?}");
        assert_eq!(types[5], "str");
        assert_eq!(df.column("ok").unwrap().bool().unwrap().get(1), Some(false));
        // `infinity` (a common "no end" value) reads as null, not an error
        let inf = "id,amt,ok,day,at,tags\n1,,t,infinity,-infinity,\n";
        let df = read_copy(std::io::Cursor::new(inf), &cols).unwrap();
        assert_eq!(df.column("day").unwrap().null_count(), 1);
        let sql = copy_sql("public", "t", &cols);
        assert!(sql.contains("to_char(\"at\" AT TIME ZONE 'UTC'"), "{sql}");
        assert_eq!(col_type("numeric"), ColType::Float(DataType::Float64));
    }

    #[test]
    fn a_precision_on_a_timestamp_keeps_its_type() {
        // `format_type` puts the precision inside the name (Rails 7 makes these)
        assert_eq!(col_type("timestamp(6) without time zone"), ColType::Datetime { tz: false });
        assert_eq!(col_type("timestamp(3) with time zone"), ColType::Datetime { tz: true });
        assert_eq!(col_type("numeric(10,2)"), ColType::Decimal(10, 2));
        assert_eq!(col_type("character varying(20)"), ColType::Text);
    }
}
