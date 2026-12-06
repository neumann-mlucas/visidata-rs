# S-72 — Server tests: Postgres and S3 in containers, VisiData's Postgres cases

Status: **built 2026-12-06**.
Depends on: S-67 §5–§6 (S3, Postgres), S-26 (`vd_replay`).

## 1. Why

The Postgres and S3 readers have tests that need a live server. They skip without one,
so a change to either reader is tested only by hand. VisiData's corpus also has five
Postgres cases (`tests/postgres-*-pg.vdx`) that `vd_replay` skips for the same reason.

This spec adds one command that starts the servers and runs those tests. It also adds
the VisiData URL form and option that the five cases use.

## 2. `just servers`

Three recipes:

- `just servers` starts two containers and loads their test data. It is rerun-safe: it
  removes the old containers first.
  - `vdrs-pg`: `postgres:17` with TLS on (the image's self-signed certificate), on port
    55432.
  - `vdrs-s3`: `rustfs/rustfs`, an S3-compatible server, on port 59000. MinIO publishes
    no free images since 2025.
- `just test-servers` runs `just servers`, then the tests that need a server, then
  `just servers-down`. The tests get the server addresses as environment variables.
- `just servers-down` removes both containers.

The recipes call `scripts/servers.sh`. It needs Docker and permission to use it. If
Docker is missing or not running, the script stops with that message.

Test data:

- Postgres: VisiData's own `dev/setup-postgres.sh` from `$VDRS_VISIDATA` makes the
  `vdtest` database. It runs inside the container, so the host needs no `psql`.
- S3: bucket `vdrs` with `t/a.csv` and `t/p.parquet`, uploaded with the
  `amazon/aws-cli` image.

The environment variables:

| Variable | Value | Read by |
|---|---|---|
| `VDRS_PG_URL` | `postgres://postgres:vdrs-test@localhost:55432/postgres` | `src/pg` tests, `vd_replay` |
| `VDRS_S3_ENDPOINT`, `VDRS_S3_URL` | `http://localhost:59000`, `s3://vdrs/t/` | `src/reader/s3.rs` tests |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | the RustFS keys | the S3 client |

`just check` doesn't start servers. CI is unchanged: without the variables, the server
tests skip as they do now.

## 3. VisiData's Postgres URL form

VisiData opens a table with `postgres://host/db/table`. vdrs uses
`postgres://host/db:schema.table`. vdrs reads both:

- `postgres://…/db/table`: table `table` in the schema that option `postgres_schema`
  names.
- `postgres://…/db:table`: the same.
- `postgres://…/db:schema.table`: as now. The option doesn't apply.

Option `postgres_schema` (default `public`, as VisiData) is new. The index of tables
doesn't change: it lists every schema but the system ones.

## 4. `vd_replay`

- `open-file` passes a `postgres://` URL through, without the corpus path in front.
- A URL without a host (`postgres:///vdtest`) takes the user, password, host and port of
  `VDRS_PG_URL`. Without `VDRS_PG_URL` the case stays SKIP, so the triage file and
  `MIN_PASS` don't depend on a server.
- `exec-sql` on a Postgres sheet runs the SQL on the server (`pg::exec`).

Expected results for the five cases:

| Case | Expected |
|---|---|
| `postgres-open-table-pg` | PASS |
| `postgres-exec-sql-pg` | PASS |
| `postgres-quoted-pg` | PASS, with §3's option |
| `postgres-tables-pg` | FAIL, quarantined: VisiData's index has `name rows cols keys source`; vdrs's has `name schema_name table_type rows cols keys`, as its DuckDB index |
| `postgres-readonly-pg` | SKIP, as every `allow-error` case |

## 5. Not in this spec

- Postgres in CI. A service container in the workflow would run §4 on every push. It
  adds about a minute per run.
- A VisiData-shaped Postgres index. §4 keeps vdrs's index, which matches its DuckDB one.

## 6. Steps

1. `scripts/servers.sh` and the three recipes. — verify: `just test-servers` passes,
   and the live tests print no `skipped:` line.
2. §3 URL form and option. — verify: unit tests for the URL split; a live test opens
   `…/postgres/orders`.
3. §4 replay. — verify: with `VDRS_PG_URL`, three cases pass; without it, `just check`
   reports the same counts as before.
4. Guide (Databases & S3, Options), S-15, `docs/tasks.md`. — verify: `just check`.
