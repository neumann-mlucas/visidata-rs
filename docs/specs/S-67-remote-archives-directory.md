# S-67 — Compression, archives, the directory sheet, S3 and Postgres

Status: **built 2026-12-04** on branch `feat/sources`; §8 decisions made 2026-12-04 (decision 2: design A).
Postgres and S3 run against Docker servers with `just test-servers` (S-72, 2026-12-06). `just check` skips them: without `VDRS_PG_URL` / `VDRS_S3_ENDPOINT` they skip.
Depends on: S-42 D (zip members index), S-09 (DuckDB index sheet, `src/duckdb.rs`),
S-39 B (`trait Source`), S-65 (command line; no file and a terminal).

## 1. Why

The user named these readers a must for the future (2026-12-04): Postgres, S3,
zstd and other archives. A directory sheet is wanted too.

What vdrs reads today (S-15 §2):

- One gzip layer (`.gz`), decompressed to a tempfile.
- A zip archive as a members index; `<CR>` extracts a member and opens it.
  The zip crate builds with `deflate` only.
- A directory as one Parquet dataset (`open_parquet_dir`).
- No network source.

VisiData reads all of these: `.zst` `.bz2` `.xz`, tar archives
(`loaders/archive.py`), a directory sheet (`shell.py` `DirSheet`), S3
(`loaders/s3.py`) and Postgres (`loaders/postgres.py`).

## 2. Compression layers

| Suffix | Crate | Note |
|---|---|---|
| `.gz` | `flate2` | as today |
| `.zst`, `.zstd` | `zstd` | already in the build through `polars-arrow` (Parquet and IPC compression) |
| `.bz2` | `bzip2` | |
| `.xz` | `lzma-rust2` | pure Rust; the zip crate's `xz` feature uses it too |

- One function owns the codecs: `decompress(path) -> Option<NamedTempFile>`. It
  replaces `decompress_gz`. `detect` reads the format from the inner extension
  (`a.csv.zst` → csv), as for `.gz` today.
- If the extension is missing or wrong, `--format` names the inner format, as today.
- The tempfile lives as long as the source. `<C-r>` decompresses again.
- Parquet and Arrow files compress inside the format. This section is for text
  formats and archives.

## 3. Archives

### 3.1 Tar

- `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`, `.tar.bz2`/`.tbz2`, `.tar.xz`/`.txz`.
  The `tar` crate reads the archive through the §2 decoder as a stream.
- The members index has the zip index columns: `directory filename ext size
  date_time`, plus VisiData's `type` (file, directory, symbolic link).
  Tar has no per-member compressed size, so `compressed_size` is left out.
- `<CR>` and `file:member` extract the member to a tempfile and open it by its
  extension, as zip does (`reader/archive.rs`).
- A tar stream has no central directory. The index reads the whole archive once.
  `<CR>` reads it again up to the member.

### 3.2 Zip

- Turn on the zip crate features `zstd`, `bzip2` and `xz`. Members packed with
  those methods then open. Today they fail with an unsupported-method error.
- A zip or tar member that is itself an archive opens as a members index.

### 3.3 Out

- 7z and rar: rare for data files, and each needs a large dependency. Add one
  when a user asks.

## 4. The directory sheet

### 4.1 What VisiData does (`visidata/shell.py`)

- Columns: `directory filename abspath ext size modtime owner group mode
  filetype preview`. Only the first six show by default.
- Options: `dir_depth` (0: no recursion), `dir_hidden` (false).
- Keys on the sheet: `<CR>` open the file (a directory opens as a directory
  sheet), `g<CR>` open the selected files, `` ` `` parent directory, `zEnter`
  open with a filetype prompt, `y`/`gy` copy files, `Ctrl+O` open in `$EDITOR`.
- Edits to `filename` and deleted rows rename and delete files on commit.

### 4.2 What vdrs adds

| Part | Behavior |
|---|---|
| Columns | `directory filename ext size modtime`, then `abspath` and `mode` hidden. A directory has `ext` `/`, as VisiData. |
| Options | `dir_depth`, `dir_hidden`: VisiData's names and defaults. |
| `<CR>` | Opens the file by its extension. A directory opens as a directory sheet. An archive opens as its index. |
| `g<CR>` | Opens each selected file as a sheet. |
| `` ` `` | Opens the parent directory. On another sheet it opens the sheet's source (VisiData `open-source`): the sheet it came from, or its file's directory. |
| `zEnter` | Opens the file with a format prompt (`-f` values, Lua loaders). This is VisiData's meaning on a directory sheet. It overrides the vdrs `zEnter` (open cell) only on this sheet. |
| `<C-r>` | Lists the directory again. |
| Read | `std::fs::read_dir`, recursive to `dir_depth`, in a background job as other loads. |

- No file changes: no copy, rename or delete. Source files are read-only
  (direction §9 item 8). A later spec can add them behind `commit`.
- `vdrs dir/` and `:open dir/` open the directory sheet.
- With S-65, `vdrs` with no file and a terminal opens the directory sheet of `.`,
  as VisiData. S-65 §2.2 says "Error, as today"; this spec changes that row.

### 4.3 The Parquet dataset conflict

Today a directory opens as one Parquet dataset. Decided (§8): a directory always
opens the directory sheet.
`-f parquet dir/` and `:open -f parquet dir/` keep the dataset. On the directory
sheet, `<CR>` on a directory opens its directory sheet. `zEnter` with `parquet`
opens it as a dataset.

## 5. S3

### 5.1 Reading

- Polars feature `aws` scans `s3://bucket/key` lazily for Parquet and Arrow
  IPC (`object_store`). The plan stays lazy, so a large Parquet object loads
  only the rows on screen and the columns a step needs.
- Other formats, CSV and NDJSON included, download to a tempfile first, then
  open as local files. Built 2026-12-04: the CSV reader's local passes (blank
  lines, `csv_skipinitialspace`) read the file, so a lazy remote CSV scan would
  read differently from a local one.
- Globs: `s3://bucket/prefix/*.parquet` opens as one dataset, as Polars scans it
  (VisiData `s3_glob`, default on).
- A prefix that ends with `/` opens a listing sheet with the §4.2 columns. `<CR>`
  on a prefix row lists that prefix. `<CR>` on an object opens it.

### 5.2 Credentials and options

- Credentials come from the AWS chain: environment variables, `~/.aws/config`
  and `~/.aws/credentials` profiles (`AWS_PROFILE`). vdrs stores no secret.
- Option `s3_endpoint` (VisiData's name): an S3-compatible service such as
  MinIO or Cloudflare R2. Default empty: AWS.
- Option `s3_anon` (VisiData's): unsigned requests for public buckets.
- Not added: `s3_version_aware`. Add it when a user asks.

### 5.3 Cost and scope

- The HTTP client and TLS are already in every build: Polars' lazy engine turns
  on its `cloud` feature (`docs/research/binary-size-crate-audit.md` §3). The
  `aws` feature adds request signing and the credential chain. S3 goes behind the cargo
  feature `s3`, off by default (§8 decision 3): the base binary stays small.
  `cargo install --features s3` turns it on. Without the feature, an `s3://` path
  gives an error that names the feature.
- `gs://`, `az://` and `https://` come from the same Polars code with the `gcp`,
  `azure` and `http` features. They are out of this spec. Each one is a feature
  flag and a test when a user asks.
- Write: out. `:save s3://…` is an error that names the reason.
- `:tail` on an S3 object: out.

## 6. Postgres

### 6.1 The surface

- `vdrs postgres://user@host:5432/db` (also `postgresql://`) opens an index of
  the tables and views, as the DuckDB index: `name schema_name table_type rows
  cols keys`. `rows` is the planner estimate (`pg_class.reltuples`), so the
  index stays fast on big tables.
- `<CR>` and `url:schema.table` open one table, typed.
- `:exec-sql` runs SQL on the server. The last query's rows open as a sheet, as
  for DuckDB.
- Option `max_rows` (S-65 §3.1) limits the rows a table loads. The title bar
  shows that the sheet is cut.
- Write: out. `:save` writes local files only. A later spec can add `commit`.

### 6.2 Two designs

**A. The `postgres` crate.** Native Rust. It sends `COPY (SELECT …) TO STDOUT
(FORMAT csv)` and reads the stream with the Polars CSV reader. Column types come
from the catalog and cast after the read. TLS uses `postgres-native-tls` or
`tokio-postgres-rustls`. Cost: 3–4 days. Every Postgres type needs a mapping
(numeric, timestamptz, arrays, json, uuid, enums).

**B. The `duckdb` program with its `postgres` extension.** It runs
`ATTACH '<url>' AS pg (TYPE postgres, READ_ONLY)` and `COPY pg.schema.table TO
'<tempfile>.parquet'`. This is the `src/duckdb.rs` pipeline: same index, same
`:exec-sql`, typed Parquet. Cost: 1–2 days. It needs the `duckdb` program and
downloads the extension on first use (network once).

| | A: `postgres` crate | B: `duckdb` program |
|---|---|---|
| Runs without other programs | yes | needs `duckdb` and its extension (one download) |
| Base binary | grows, behind the `postgres` feature | no growth |
| Types | vdrs maps each Postgres type | DuckDB maps them |
| Large tables | streams; `max_rows` and paging with a server-side cursor | whole result through a Parquet tempfile |
| Cancel a query (`Ctrl+C`) | `cancel_token` | kill the process |
| Errors | Postgres error codes | text from the `duckdb` program |
| Later write-back (`commit`) | direct | through DuckDB `ATTACH` |
| Other databases | one crate each (MySQL: `mysql`) | DuckDB's `mysql` extension, same code |
| Cost | 3–4 days | 1–2 days |

**Decision (§8, leaning): A**, behind the cargo feature `postgres`, off by default.
It works offline and with no other program, streams large tables and cancels
cleanly. The type map (§6.4) is the main cost. B stays the fallback: the URL
format is the same, so the change is internal.

### 6.4 Type map (design A)

`COPY (SELECT …) TO STDOUT (FORMAT csv)` streams the rows into the Polars CSV
reader with a schema from `pg_attribute`. Types:

| Postgres | Polars |
|---|---|
| `smallint`, `integer`, `bigint` | `Int16`, `Int32`, `Int64` |
| `real`, `double precision` | `Float32`, `Float64` |
| `numeric(p,s)` | `Decimal(p,s)`; no precision: `Float64` |
| `boolean` | `Boolean` (`t`/`f`) |
| `date`, `timestamp`, `timestamptz` | `Date`, `Datetime(us)`, `Datetime(us, UTC)` |
| `text`, `varchar`, `char`, `uuid`, `enum`, `inet`, `interval`, other | `String` |
| `json`, `jsonb` | `String`; `:type json` (S-22) expands it |
| arrays | `String` (Postgres text form); a later step parses them to `List` |

TLS: `tokio-postgres-rustls`. `sslmode` (URL, else `PGSSLMODE`) works as in
libpq: `prefer` (default) and `require` don't check the certificate;
`verify-ca` and `verify-full` check chain and host name against the system's
certificates. `tokio` and `rustls` are already in the binary
(audit §3), so the feature adds the Postgres protocol code only.
`postgres-native-tls` would link the system OpenSSL instead.

### 6.3 Secrets

- A password in the URL shows in the title bar, the sheets list, `:mksession`
  files and history. vdrs removes it everywhere it shows or saves a URL:
  `postgres://user:***@host/db`.
- The guide tells users to put the password in `PGPASSWORD` or `~/.pgpass`.
  The `postgres` crate is not libpq and reads neither. vdrs reads `PGPASSWORD`,
  `PGUSER`, `PGHOST`, `PGPORT`, `PGDATABASE` and `~/.pgpass` itself, as libpq does.
- Tests never connect to a real server. They run against a Postgres in a
  container only when `VDRS_PG_URL` is set, and skip with a message otherwise.

## 7. Guide and S-15

- Guide: a "Sources" section with compression, archives, the directory sheet,
  S3 and Postgres, and the secrets note of §6.3.
- `data-keys` rows for the directory sheet keys.
- S-15 §2: rows for each reader; §10 Readers out-of-scope line updated.
- `docs/visidata-parity.md` §2.2 Readers: remove the rows this spec covers.

## 8. Decisions for the user

1. Directory: the directory sheet always; `-f parquet dir/` keeps the dataset.
   Decided 2026-12-04.
2. Postgres: design A (§6.2). Confirmed 2026-12-04.
3. S3 and Postgres each behind a cargo feature, off by default. Decided
   2026-12-04: keep the base binary small.
4. Order: local sources (compression, archives, directory sheet), then Postgres,
   then S3. Decided 2026-12-04.

## 9. Plan

1. §2 codecs: `decompress` for gz, zst, bz2, xz. — verify: a golden case per
   codec (`a.csv.zst` and others) gives the same rows as the plain file.
2. §3 tar index and members; zip features. — verify: reader tests for each tar
   compression; a zstd-packed zip member opens; a zip inside a tar opens.
3. §4 directory sheet, options, keys; S-65 no-file row. — verify: Harness test:
   open a temp directory, `<CR>` a CSV, `q`, `` ` ``, `zEnter` with `parquet`.
4. §6 Postgres, design A, feature `postgres`. Measure the binary size with
   and without the feature. — verify: tests against a container only when
   `VDRS_PG_URL` is set; a password never shows in the title bar or a session
   file (unit test, no server); `just check` without the feature still passes.
5. §5 S3, feature `s3`. Measure the binary size first. — verify: tests against
   a local MinIO only when `VDRS_S3_ENDPOINT` is set; a glob opens as one
   dataset; a prefix lists.
6. §7 guide and S-15. — verify: `just check`.

Estimates: steps 1–2, 1.5–2 days; step 3, 1.5–2 days; step 4, 3–4 days;
step 5, 2–3 days.

CI builds and tests with `--all-features` and with no features, so code behind a
feature does not rot.

Measured on 2026-12-05 (`cargo build --release`, Linux x86-64): the release binary is
92,788,032 bytes without features and 93,539,904 bytes with `postgres`. The feature
adds 0.75 MB. The `s3` size was not measured.
