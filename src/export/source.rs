//! Where an exported script starts: reading the source file as the sheet did.

use super::*;

impl Script {
    /// An empty source (`A`'s new sheet) with its columns.
    pub(super) fn empty_source(&mut self, s: &Sheet) -> Result<String, String> {
        let schema = s.source.lazy.clone().collect_schema().map_err(|e| e.to_string())?;
        Ok(match self.lang {
            Lang::Py => {
                let cols: Vec<String> =
                    schema.iter().map(|(n, d)| format!("{}: {}", py_str(n), py_dtype(d))).collect();
                format!("pl.DataFrame(schema={{{}}}).lazy()", cols.join(", "))
            }
            Lang::Sql => {
                let cols: Vec<String> = schema
                    .iter()
                    .map(|(n, d)| format!("CAST(NULL AS {}) AS {}", sql_dtype(d), q_ident(n)))
                    .collect();
                format!("SELECT {} WHERE false", cols.join(", "))
            }
        })
    }

    /// File sheets: the read expression / query.
    pub(super) fn source(&mut self, s: &Sheet) -> Result<String, String> {
        if !matches!(s.origin, Origin::File | Origin::Tail { .. }) {
            return Err(format!("export: can't rebuild {:?}", s.name));
        }
        let empty = || s.source.lazy.clone().limit(1).collect().is_ok_and(|d| d.height() == 0);
        if s.source.path.is_none() && empty() {
            return self.empty_source(s); // `A`: rows come from its steps
        }
        let path = s.source.path.as_deref().ok_or(match s.source.via_loader {
            true => "export: rows came from a Lua loader; :save them and export the file",
            false => "export: sheet has no source file (stdin?)",
        })?;
        let shown = path.display().to_string();
        if s.source.csv.widened {
            return Err(format!(
                "export: a row of {shown} has more fields than its header; :save the sheet and export that file"
            ));
        }
        if s.source.csv.regex_skipped {
            return Err(format!(
                "export: option regex_skip left out lines of {shown}; the script would read them"
            ));
        }
        // `CsvRead` says what these two did to the file: refused above, or repeated
        let mut read = s.source.read.changed(s.source.kind);
        read.retain(|(n, _)| !matches!(*n, "regex_skip" | "csv_skipinitialspace"));
        // a copy that a load option asked for is refused below, by its name
        if s.source.csv.requoted && read.is_empty() {
            return Err(format!(
                "export: {shown} has irregular quotes, which the script would misread; :save the sheet and export that file"
            ));
        }
        // `book.xlsx:Sheet2` / `app.db:users` opened one part of the file
        let part = s.source.display_name.strip_prefix(&format!("{shown}:"));
        let kind = s.kind;
        let table = match (kind, part) {
            (SourceKind::Sqlite, None) => crate::reader::sqlite_tables(path)
                .map_err(|e| e.to_string())?
                .into_iter()
                .next()
                .ok_or("export: no tables in the sqlite file")?,
            _ => part.unwrap_or_default().to_string(),
        };
        if kind == SourceKind::Xlsx && s.source.read.xlsx_meta {
            return Err(
                "export: read with xlsx_meta_columns; exports can't read cell colours".into()
            );
        }
        if s.source.read.header != 1 {
            return Err(format!(
                "export: read with header {}; exports read the first row as names",
                s.source.read.header
            ));
        }
        // Polars and DuckDB read gzip and zstd themselves, not bzip2 or xz.
        use crate::reader::codec::Codec;
        if let Some(c @ (Codec::Bzip2 | Codec::Xz)) = Codec::of(path) {
            return Err(format!("export: Polars and DuckDB can't read {c:?} files"));
        }
        if let Some((name, v)) = read.first() {
            return Err(format!("export: read with {name} {v}; exports read with the defaults"));
        }
        match self.lang {
            Lang::Py => {
                let p = py_str(&shown);
                let gz = crate::reader::codec::is_compressed(path);
                Ok(match (kind, gz) {
                    (SourceKind::Csv | SourceKind::Tsv, false) => {
                        format!("pl.scan_csv({p}{}){}", py_csv_args(s)?, py_strip(s))
                    }
                    (SourceKind::Csv | SourceKind::Tsv, true) => {
                        format!("pl.read_csv({p}{}).lazy(){}", py_csv_args(s)?, py_strip(s))
                    }
                    (SourceKind::Parquet, _) => format!("pl.scan_parquet({p})"),
                    (SourceKind::Arrow, _) => format!("pl.scan_ipc({p})"),
                    (SourceKind::Jsonl, _) => {
                        format!("pl.scan_ndjson({p}, infer_schema_length=None)")
                    }
                    (SourceKind::Json, _) => format!("pl.read_json({p}).lazy()"),
                    (SourceKind::Xlsx, _) => {
                        let read = match part {
                            Some(sh) => format!("pl.read_excel({p}, sheet_name={})", py_str(sh)),
                            None => format!("pl.read_excel({p})"),
                        };
                        format!("{read}.lazy().select([{}])", source_casts(s, true)?)
                    }
                    (SourceKind::Sqlite, _) => {
                        self.need("import sqlite3");
                        format!(
                            "pl.read_database({}, sqlite3.connect({p})).lazy().select([{}])",
                            py_str(&format!("SELECT * FROM {}", q_ident(&table))),
                            source_casts(s, true)?
                        )
                    }
                    (SourceKind::Duckdb, _) => {
                        self.need("import duckdb");
                        format!(
                            "duckdb.connect({p}, read_only=True).sql({}).pl().lazy()",
                            py_str(&format!("FROM {}", duckdb_table(part)?))
                        )
                    }
                    (SourceKind::Stdin, _) => {
                        return Err("export: stdin can't be re-read".into());
                    }
                    (
                        k @ (SourceKind::Fixed
                        | SourceKind::Usv
                        | SourceKind::Psv
                        | SourceKind::Lsv
                        | SourceKind::Jsonla
                        | SourceKind::Yaml
                        | SourceKind::GeoJson
                        | SourceKind::Toml
                        | SourceKind::Html
                        | SourceKind::Zip
                        | SourceKind::Dir
                        | SourceKind::Postgres
                        | SourceKind::Xml
                        | SourceKind::Msgpack
                        | SourceKind::Txt
                        | SourceKind::VdLog),
                        _,
                    ) => return Err(format!("export: Polars has no {k:?} reader")),
                })
            }
            Lang::Sql => {
                let p = q_str(&shown);
                Ok(match kind {
                    SourceKind::Csv | SourceKind::Tsv => {
                        // Polars' names, and only the header's columns:
                        // null_padding can add more.
                        let schema = csv_columns(s)?;
                        // SQL has no blank identifiers; such a column becomes `column<i>`.
                        let names: Vec<String> = schema
                            .iter_names()
                            .enumerate()
                            .map(|(i, n)| match n.as_str() {
                                "" => format!("column{i}"),
                                n => n.to_string(),
                            })
                            .collect();
                        let mut folded: Vec<String> =
                            names.iter().map(|n| n.to_lowercase()).collect();
                        folded.sort();
                        if let Some(d) = folded.windows(2).find(|w| w[0] == w[1]) {
                            return Err(format!(
                                "export: DuckDB can't hold columns differing only by case: {:?}",
                                d[0]
                            ));
                        }
                        let quoted: Vec<String> = names.iter().map(|n| q_str(n)).collect();
                        // csv_skipinitialspace (S-48): text cells without leading blanks
                        let cols: Vec<String> = names
                            .iter()
                            .zip(schema.iter_values())
                            .map(|(n, d)| match s.source.csv.stripped && *d == DataType::String {
                                true => format!("ltrim({c}, ' ') AS {c}", c = q_ident(n)),
                                false => q_ident(n),
                            })
                            .collect();
                        // blank lines' all-empty rows left out (S-49)
                        let blank = match s.source.csv.blank_lines {
                            true => format!(
                                " WHERE NOT ({})",
                                names
                                    .iter()
                                    .map(|n| format!("{} IS NULL", q_ident(n)))
                                    .collect::<Vec<_>>()
                                    .join(" AND ")
                            ),
                            false => String::new(),
                        };
                        format!(
                            "SELECT {} FROM read_csv_auto({p}, names = [{}]{}){blank}",
                            cols.join(", "),
                            quoted.join(", "),
                            sql_csv_args(s)?
                        )
                    }
                    SourceKind::Parquet => format!("SELECT * FROM read_parquet({p})"),
                    SourceKind::Jsonl | SourceKind::Json => {
                        format!("SELECT * FROM read_json_auto({p}{})", sql_json_args(s)?)
                    }
                    SourceKind::Sqlite => format!(
                        "SELECT {} FROM sqlite_scan({p}, {})",
                        source_casts(s, false)?,
                        q_str(&table)
                    ),
                    SourceKind::Xlsx => {
                        self.need("INSTALL excel;\nLOAD excel;");
                        let from = match part {
                            Some(sh) => format!("read_xlsx({p}, sheet = {})", q_str(sh)),
                            None => format!("read_xlsx({p})"),
                        };
                        format!("SELECT {} FROM {from}", source_casts(s, false)?)
                    }
                    SourceKind::Arrow => {
                        self.need("INSTALL nanoarrow FROM community;\nLOAD nanoarrow;");
                        format!("SELECT * FROM read_arrow({p})")
                    }
                    SourceKind::Duckdb => {
                        let db = q_ident(&shown);
                        self.need(&format!("ATTACH IF NOT EXISTS {p} AS {db} (READ_ONLY);"));
                        format!("SELECT * FROM {db}.{}", duckdb_table(part)?)
                    }
                    SourceKind::Stdin => return Err("export: stdin can't be re-read".into()),
                    k @ (SourceKind::Fixed
                    | SourceKind::Usv
                    | SourceKind::Psv
                    | SourceKind::Lsv
                    | SourceKind::Jsonla
                    | SourceKind::Yaml
                    | SourceKind::GeoJson
                    | SourceKind::Toml
                    | SourceKind::Html
                    | SourceKind::Zip
                    | SourceKind::Dir
                    | SourceKind::Postgres
                    | SourceKind::Xml
                    | SourceKind::Msgpack
                    | SourceKind::Txt
                    | SourceKind::VdLog) => {
                        return Err(format!("export: DuckDB has no {k:?} reader"));
                    }
                })
            }
        }
    }
}
