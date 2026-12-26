//! The Postgres client (feature `postgres`): connect, catalog, `COPY`, SQL.

use std::io::Seek;

use polars::prelude::*;
use postgres::config::Host;
use postgres::{Client, Config, SimpleQueryMessage};

use super::{ColType, col_type, copy_sql, pgpass_lookup, read_copy, recall};

fn err(e: impl std::fmt::Display) -> String {
    format!("postgres: {e}")
}

/// Connect to the database `shown` names (a redacted URL is looked up).
/// What the URL leaves out comes from `PG*` variables and `~/.pgpass`.
fn connect(shown: &str) -> Result<Client, String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let (url, verify) = ssl_verify(&recall(shown), env("PGSSLMODE").as_deref());
    let mut cfg: Config = url.parse().map_err(err)?;
    if cfg.get_user().is_none()
        && let Some(u) = env("PGUSER").or_else(|| env("USER")).or_else(|| env("USERNAME"))
    {
        cfg.user(&u);
    }
    if cfg.get_hosts().is_empty() {
        cfg.host(&env("PGHOST").unwrap_or_else(|| "localhost".into()));
    }
    if cfg.get_ports().is_empty()
        && let Some(p) = env("PGPORT").and_then(|p| p.parse().ok())
    {
        cfg.port(p);
    }
    let user = cfg.get_user().unwrap_or_default().to_string();
    if cfg.get_dbname().is_none() {
        cfg.dbname(&env("PGDATABASE").unwrap_or_else(|| user.clone()));
    }
    if cfg.get_password().is_none() {
        let host = match cfg.get_hosts().first() {
            Some(Host::Tcp(h)) => h.clone(),
            #[cfg(unix)]
            Some(Host::Unix(p)) => p.display().to_string(),
            None => "localhost".into(),
        };
        let port = cfg.get_ports().first().copied().unwrap_or(5432).to_string();
        let db = cfg.get_dbname().unwrap_or_default().to_string();
        let file = env("PGPASSFILE")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".pgpass")));
        let from_file = || {
            let text = std::fs::read_to_string(file?).ok()?;
            pgpass_lookup(&text, &host, &port, &db, &user)
        };
        if let Some(pw) = env("PGPASSWORD").or_else(from_file) {
            cfg.password(pw);
        }
    }
    if cfg.get_connect_timeout().is_none() {
        cfg.connect_timeout(std::time::Duration::from_secs(10));
    }
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls = match verify {
        // no system certificates: TLS still runs, but no server certificate verifies
        true => match tokio_postgres_rustls::MakeRustlsConnect::with_native_certs() {
            Ok((tls, _)) => tls,
            Err(_) => tokio_postgres_rustls::MakeRustlsConnect::new(
                rustls::ClientConfig::builder()
                    .with_root_certificates(rustls::RootCertStore::empty())
                    .with_no_client_auth(),
            ),
        },
        false => tokio_postgres_rustls::MakeRustlsConnect::new(
            rustls::ClientConfig::builder()
                .dangerous()
                .with_custom_certificate_verifier(std::sync::Arc::new(NoVerify(provider)))
                .with_no_client_auth(),
        ),
    };
    cfg.connect(tls).map_err(|e| {
        // the cause (an unknown issuer, a wrong host name) is in the source chain
        let mut e: (String, Option<&dyn std::error::Error>) =
            (err(&e), std::error::Error::source(&e));
        while let Some(cause) = e.1 {
            e = (format!("{}: {cause}", e.0), cause.source());
        }
        let e = e.0;
        match verify && e.contains("certificate") {
            true => format!(
                "{e} (sslmode=verify-full: the server's certificate doesn't verify \
                 against the system's certificate authorities; install its CA)"
            ),
            false => e,
        }
    })
}

/// libpq's `sslmode` (from the URL, else `PGSSLMODE`): `disable`, `prefer`
/// (the default; `allow` too) and `require` as `psql`, which encrypts without checking
/// the server's certificate. `verify-ca` and `verify-full` check it (both
/// as `verify-full`: the chain and the host name). Returns the URL for
/// tokio-postgres, which knows only the first three, and whether to check.
fn ssl_verify(url: &str, env_mode: Option<&str>) -> (String, bool) {
    let in_url = url
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("sslmode=")));
    let mode = in_url.or(env_mode).unwrap_or("prefer");
    if mode == "allow" {
        let url = match in_url {
            Some(m) => url.replacen(&format!("sslmode={m}"), "sslmode=prefer", 1),
            None => with_param(url, "sslmode=prefer"),
        };
        return (url, false);
    }
    if !matches!(mode, "verify-ca" | "verify-full") {
        return match (in_url, env_mode) {
            (None, Some(m)) => (with_param(url, &format!("sslmode={m}")), false),
            _ => (url.to_string(), false),
        };
    }
    let url = match in_url {
        Some(m) => url.replacen(&format!("sslmode={m}"), "sslmode=require", 1),
        None => with_param(url, "sslmode=require"),
    };
    (url, true)
}

fn with_param(url: &str, kv: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{kv}")
}

/// `sslmode=prefer` / `require`: any certificate, as libpq. The handshake
/// signatures are still checked, so the server holds the certificate's key.
#[derive(Debug)]
struct NoVerify(std::sync::Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            msg,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            msg,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Tables and views, as the DuckDB index: `name schema_name table_type rows
/// cols keys`. `rows` is the planner's estimate (`pg_class.reltuples`).
pub fn index(shown: &str) -> Result<DataFrame, String> {
    const SQL: &str = "SELECT c.relname::text, n.nspname::text, \
        CASE c.relkind WHEN 'v' THEN 'VIEW' WHEN 'm' THEN 'MATERIALIZED VIEW' \
          WHEN 'f' THEN 'FOREIGN TABLE' ELSE 'BASE TABLE' END, \
        GREATEST(c.reltuples, 0)::bigint, \
        (SELECT count(*) FROM pg_attribute a WHERE a.attrelid = c.oid \
          AND a.attnum > 0 AND NOT a.attisdropped)::bigint, \
        COALESCE((SELECT cardinality(i.indkey::int2[]) FROM pg_index i \
          WHERE i.indrelid = c.oid AND i.indisprimary LIMIT 1), 0)::bigint \
        FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
        WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') \
          AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
          AND n.nspname NOT LIKE 'pg_toast%' \
        ORDER BY 2, 1";
    let rows = connect(shown)?.query(SQL, &[]).map_err(err)?;
    let text = |i: usize| -> Vec<String> { rows.iter().map(|r| r.get(i)).collect() };
    let num = |i: usize| -> Vec<i64> { rows.iter().map(|r| r.get(i)).collect() };
    DataFrame::new_infer_height(vec![
        Column::new("name".into(), text(0)),
        Column::new("schema_name".into(), text(1)),
        Column::new("table_type".into(), text(2)),
        Column::new("rows".into(), num(3)),
        Column::new("cols".into(), num(4)),
        Column::new("keys".into(), num(5)),
    ])
    .map_err(err)
}

/// `schema.table` (no dot: a table in `schema`) read whole, typed by the catalog.
pub fn open_table(shown: &str, part: &str, schema: &str) -> Result<DataFrame, String> {
    let (schema, table) = super::schema_table(part, schema);
    let mut c = connect(shown)?;
    let rel = format!("{}.{}", super::ident(schema), super::ident(table));
    let cols: Vec<(String, ColType)> = c
        .query(
            "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod) FROM pg_attribute a \
             WHERE a.attrelid = to_regclass($1) AND a.attnum > 0 AND NOT a.attisdropped \
             ORDER BY a.attnum",
            &[&rel],
        )
        .map_err(err)?
        .iter()
        .map(|r| (r.get::<_, String>(0), col_type(r.get(1))))
        .collect();
    if cols.is_empty() {
        return Err(format!("postgres: no table {part}"));
    }
    let mut tmp = tempfile::tempfile().map_err(err)?;
    let mut rows = c.copy_out(&copy_sql(schema, table, &cols)).map_err(err)?;
    std::io::copy(&mut rows, &mut tmp).map_err(err)?;
    tmp.rewind().map_err(err)?;
    read_copy(tmp, &cols).map_err(err)
}

/// `:exec-sql`: run `sql` on the server; the last statement's rows, as text,
/// when it returned any columns.
pub fn exec(shown: &str, sql: &str) -> Result<Option<DataFrame>, String> {
    let msgs = connect(shown)?.simple_query(sql).map_err(err)?;
    // the last statement's column names and its rows, as text
    type Rows = Vec<Vec<Option<String>>>;
    let (mut current, mut last): (Option<(Vec<String>, Rows)>, _) = (None, None);
    for m in msgs {
        match m {
            SimpleQueryMessage::RowDescription(cols) => {
                let names = cols.iter().map(|c| c.name().to_string()).collect();
                current = Some((names, Vec::new()));
            }
            SimpleQueryMessage::Row(r) => {
                if let Some((_, rows)) = &mut current {
                    rows.push((0..r.len()).map(|i| r.get(i).map(String::from)).collect());
                }
            }
            // a statement ends: its rows, or none (`DELETE`), are the last
            SimpleQueryMessage::CommandComplete(_) => last = current.take(),
            _ => {}
        }
    }
    let Some((names, rows)) = last else { return Ok(None) };
    let cols = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let v: Vec<Option<String>> = rows.iter().map(|r| r[i].clone()).collect();
            Column::new(n.as_str().into(), v)
        })
        .collect();
    DataFrame::new_infer_height(cols).map(Some).map_err(err)
}

/// Against a real server only: `VDRS_PG_URL=postgres://user:pw@host:port/db`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sslmode_as_libpq() {
        let u = "postgres://h/db";
        assert_eq!(ssl_verify(u, None), (u.to_string(), false));
        assert_eq!(ssl_verify(u, Some("verify-full")), (format!("{u}?sslmode=require"), true));
        assert_eq!(ssl_verify(u, Some("disable")), (format!("{u}?sslmode=disable"), false));
        let v = "postgres://h/db?connect_timeout=3&sslmode=verify-ca";
        assert!(ssl_verify(v, Some("disable")).1);
        assert!(ssl_verify(v, None).0.ends_with("&sslmode=require"));
        let r = "postgres://h/db?sslmode=require";
        assert_eq!(ssl_verify(r, Some("verify-full")), (r.to_string(), false));
        // libpq's `allow` (tokio-postgres doesn't know it) connects as `prefer`
        assert_eq!(ssl_verify(u, Some("allow")), (format!("{u}?sslmode=prefer"), false));
        let a = "postgres://h/db?sslmode=allow";
        assert_eq!(ssl_verify(a, None), ("postgres://h/db?sslmode=prefer".into(), false));
        assert!(ssl_verify(a, None).0.parse::<Config>().is_ok());
    }

    fn server() -> Option<String> {
        let url = std::env::var("VDRS_PG_URL").ok().filter(|u| !u.is_empty());
        if url.is_none() {
            eprintln!("skipped: set VDRS_PG_URL to test against a Postgres server");
        }
        url
    }

    #[test]
    fn index_tables_and_exec_on_a_server() {
        let Some(url) = server() else { return };
        let shown = super::super::remember(&url);
        exec(
            &shown,
            "DROP SCHEMA IF EXISTS vdrs_t CASCADE; CREATE SCHEMA vdrs_t; \
             CREATE TABLE vdrs_t.orders (id integer PRIMARY KEY, amt numeric(10,2), \
               ok boolean, day date, at timestamptz, note text, tags text[], \
               made timestamp(6)); \
             INSERT INTO vdrs_t.orders VALUES \
               (1, 12.50, true, '2024-01-02', '2024-01-02 03:04:05+02', 'a,\"b\"', '{x,y}', '2024-01-02 03:04:05.5'), \
               (2, NULL, false, NULL, NULL, NULL, NULL, NULL); \
             CREATE VIEW vdrs_t.v AS SELECT id FROM vdrs_t.orders;",
        )
        .unwrap();
        let idx = index(&shown).unwrap();
        let names: Vec<String> =
            idx.column("name").unwrap().str().unwrap().iter().flatten().map(String::from).collect();
        assert!(names.contains(&"orders".into()) && names.contains(&"v".into()), "{idx}");
        let df = open_table(&shown, "vdrs_t.orders", "public").unwrap();
        assert_eq!(df.shape(), (2, 8));
        let types: Vec<String> = df.dtypes().iter().map(|d| d.to_string()).collect();
        assert_eq!(types[0], "i32");
        assert!(types[1].starts_with("decimal"), "{types:?}");
        assert!(types[4].contains("UTC"), "{types:?}");
        assert!(types[7].starts_with("datetime"), "{types:?}");
        let at = df.column("at").unwrap().get(0).unwrap().to_string();
        assert!(at.starts_with("2024-01-02 01:04:05"), "{at}");
        assert_eq!(df.column("note").unwrap().str().unwrap().get(0), Some("a,\"b\""));
        // VisiData's form: the table after the database, in `postgres_schema`
        let via_path = format!("{url}/orders");
        let read = crate::reader::ReadOpts {
            postgres_schema: "vdrs_t".into(),
            ..crate::reader::ReadOpts::default()
        };
        let opened = crate::reader::open_with(via_path.as_ref(), None, &read);
        let opened = opened.unwrap().lazy.collect().unwrap();
        assert_eq!(opened.shape(), (2, 8));
        let rows = exec(&shown, "SELECT 1 AS one; SELECT 'x' AS a, 2 AS b").unwrap().unwrap();
        assert_eq!(rows.get_column_names(), ["a", "b"]);
        assert!(exec(&shown, "DROP SCHEMA vdrs_t CASCADE").unwrap().is_none());
    }
}
