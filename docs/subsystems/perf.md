# Performance and hardening

vdrs keeps the UI responsive on big tables. It reads a window of rows from a lazy
Polars plan, loads small CSV files into memory in the background, and runs heavy
work off the UI thread. This doc covers the module layout, the window
invariants, typed readers, release binaries, the benches and the memory model.

Source specs: S-24,
[S-60](../specs/S-60-out-of-core-pivot.md),
S-62, S-83, S-88.

## Module layout (S-24 R1)

- `src/app.rs` keeps the app loop. Render code is in `src/app/render.rs`. Tests are in
  `src/app/tests.rs` and `src/app/scenario.rs`, with topic files under `src/app/scenario/`.
- `src/sheet/mod.rs` holds `Sheet`, `Sheets` and the plan helpers. Topic files sit next
  to it: `view.rs`, `derive.rs`, `reshape.rs`, `join.rs`, `diff.rs`, `tail.rs`, `step.rs`
  and others.
- Rule for a split: move code only. Do not rename. Use `pub(crate)` only where a move
  needs it.

## Window invariants (S-24 R2)

The window is the slice of rows on screen. A background materialize computes it. A
result that lands late must not replace a newer one.

These fields are private to the `sheet` module: `Sheet.window`, `Sheet.revision`,
`SheetState.loaded_rev`, `counting`, `window_rids` (`src/sheet/mod.rs`), and
`View.total_rows`, `count_key` (`src/sheet/view.rs`). Callers use these methods:

| Method | Contract |
|---|---|
| `Sheet::window()`, `window_rids()` | Read the landed rows and their `ROW_ID` values. |
| `Sheet::revision()`, `loaded_revision()`, `is_loaded()` | `is_loaded` is true when the latest materialize (or its error) landed. |
| `Sheet::begin_window()` | A materialize starts. It bumps `revision` and returns it. |
| `Sheet::land_window(rev, df)` | Applies `df` only if `rev` is current. It splits `ROW_ID` off into `window_rids`. |
| `Sheet::land_error(rev)` | Marks a failed materialize as landed, only if `rev` is current. |
| `Sheet::start_count()`, `land_count(key, total)` | A count lands only if its key is still current. |
| `Sheet::set_window(df)` | Shows pre-built rows (previews, tests): no row ids, counts as loaded. |
| `Sheet::invalidate(Reason)` | `Reason::Rows` drops the count. `Reason::Plan` also drops the window and in-flight results. |
| `Sheet::row_count()`, `is_counting()` | Read the row count of the filtered view. |

Decisions in force:

- `view.window_offset` (`src/sheet/view.rs`) stays public. Only cursor navigation
  writes it, and a materialize follows every write. A setter would enforce nothing.
- This is not a general encapsulation pass. Only fields whose consistency is a
  correctness rule go behind methods. Every other caller would pay the cost.
- `Sheet::derived` drops the parent's `window` and undo tree. `LazyFrame` clones share
  the plan, so lineage does not copy the parent's data.
- Scans larger than the window run as jobs. S-33
  owns that rule (it replaced S-24 R6).

## Typed readers (S-24 R3, R4)

### xlsx and sqlite (R3)

- `reader::xlsx::xlsx_column` types a worksheet column when every non-empty cell
  agrees. Whole numbers become i64, as VisiData shows integral floats as integers.
  Numbers become f64, booleans become bool, and dates become `datetime[ms]`. A mixed
  column stays text.
- `reader::sqlite::open_sqlite_table` types by storage class, not declared affinity.
  All-integer columns become i64, integer or real columns become f64, anything else
  stays text. A messy table loses nothing. A blob reads as `<blob:N bytes>`.
- Exports cast to these types.
- Tests: `xlsx_columns_take_the_type_their_cells_agree_on` and
  `sqlite_columns_typed_only_when_every_value_agrees` in `src/reader/tests.rs`, and
  golden `sqlite-typed`. The golden checks the Python export only, because tests do
  not download the DuckDB sqlite extension.
- No xlsx golden exists. Nothing in the repo writes xlsx, and the test Python lacks
  fastexcel.

### CSV inference (R4)

`csv_schema` (`src/reader/csv.rs`) fixes the types Polars infers:

- An integer column with a zero-padded value (`082053`, `-01`) stays text.
  `zero_padded` checks the same rows that inference saw. Golden: `zero-padded-ids`.
- A number column with non-ASCII digits stays text.
- Only ISO dates become dates. Other layouts stay text, because a wrong guess for
  `01/02` is worse than text. The lenient `@` converts the rest by hand.
- Files up to `CSV_FULL_INFER_BYTES` (256 MiB) take their types from every row.
  Bigger files infer from the first `CSV_INFER_ROWS` (100,000) rows.
- Polars infers from the first `CSV_INFER_ROWS` rows only. For a small file,
  `csv_schema` then reads every row as text, and `inferred_type` gives each
  column the type that Polars' whole-file inference would give.
  - `inferred_type` copies Polars' rules (`polars-io` 0.55 `infer_field_schema`,
    `finish_infer_field_schema`). One difference: Polars reads a quoted number as
    text, but `inferred_type` sees only the value.
  - Reason: Polars' own whole-file inference took 1.1 s of a 1.4 s open on the
    62 MB bench table (2026-12-20). The text read and the checks take about 0.5 s.
    `reader::tests::csv_types_come_from_every_row` tests a type change past the
    first rows.
- `check_column` checks one column. `csv_schema` runs the columns in parallel,
  one thread per core (`std::thread::scope`). One column at a time, the checks
  took 0.27 s of a 0.72 s open on 1M rows (2026-12-20).
- A date column is checked with bytes: `all_iso` for the ISO shape, then
  `iso_in_range` for real dates and times. Only when a value fails these checks
  does `iso_dtype` parse every value. The parse took 0.4 s on 1M datetimes.
- Exported scripts name every text column's type, so DuckDB and Polars do not infer
  again.

## Release binaries (S-24 R5)

A `v*` tag runs `.github/workflows/release.yml`, which publishes a GitHub prerelease.
A daily run builds the same targets without a release.

- Targets: `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` on native
  runners, `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`.
- Each job runs `vdrs --version` and `vdrs --headless docs/fixtures/orders.csv`, then
  archives the binary with `README.md` and `LICENSE`, and writes a SHA256 file.
- The archive is `.tar.xz` on Linux and macOS, and `.zip` on Windows. For v0.2.1 on
  x86_64 Linux, `.tar.xz` takes 22 MB and `.tar.gz` 32 MB.
- Before the tag, the version bump needs `UPDATE_GOLDEN=1 just test the_api_level`,
  which records the API of the agent socket ([prompts](prompts.md#agent-socket-s-95-s-112))
  and of Lua ([lua](lua.md#versioning-s-16)). `just check` fails without it.
- For v0.1.0, `tests/api/*.json` already name version 0.1.0 but list no API, so level 1 stays
  open while the API changes. Before that tag, set their `version` to `0.0.0` and run the
  command above. Then remove this item.
- A `v*` tag creates a GitHub prerelease. The daily schedule builds and tests every
  target without a release, so a broken target shows before the first tag.

Decisions in force:

- A hand-written matrix, not `cargo-dist`. Every action stays pinned by SHA, and
  zizmor checks the file.
- Linux targets use `gnu` on native x86_64 and arm64 runners, not `musl`. Polars and
  the vendored Lua then need no cross toolchain.
- No build cache. A cache that another run wrote must not reach a release binary.
- `CARGO_BUILD_JOBS` is 4, because the release link of Polars needs the runner's memory.
- No distro packages.
- The README install section changes with the first tag. Until then it documents
  `cargo install` from source (about 45 minutes).

## Benches and profiling (S-62)

### What a bench times

A bench times vdrs, not only Polars. It drives the app as a `Harness` test does: keys
in, background materialize, draw into a `TestBackend`.

- `app::driver` (`src/app/driver.rs`) holds that loop. `Harness` uses it too, so tests
  and benches share one code path.
- `Driver` is the bench interface: `open`, `open_screen`, `open_first_frame`,
  `settle`, `keys`, `type_line`, `type_text`, `row_count`, `depth`, `in_memory`. It compiles under `cfg(test)` and the non-default `bench`
  feature only.
- `state_path` (`src/lib.rs`) returns a per-process temp dir under the `bench` feature.
  A bench that types an ex line does not write the user's history.
- Each iteration opens its own `Driver`. No window, count or width reaches the next
  iteration. The tokio runtime is the only shared state.

### Bench targets

- `benches/app.rs`: criterion, 10 samples, a 200 x 50 screen. Each bench runs on the
  CSV and on the Parquet table. Benches: `open_first_screen`, `goto_bottom`,
  `page_down_20`, `cursor_down_100`, `sort_float`, `freq_cat`, `select_regex`,
  `widen_all`, `load_memory`, `search_next_10`, `wide_cols`, `melt_two_cols`,
  `melt_wide`, `pivot_cat_by_grp`, `describe`, `describe_all_aggrs`, `corr`, `qq_amt`,
  `bin_amt`, `window_amt`, `cumsum_amt`, `session_replay`.
- Reshape and statistics benches type their ex line outside the clock. The prompt's
  live previews are not timed.
- `benches/core.rs`: criterion, 100k rows, library paths without the app (open,
  plan, render, export). `open_csv_1m_infer` opens the 1M-row CSV.
  `render_sheet_unicode_200x60` draws CJK and combining characters.
- `bench_formats` in `benches/core.rs` (S-96): `open_jsonl_collect_window` opens the
  100k-row table as JSON Lines. Group `geojson` (10 samples) opens 100,000 point
  features and 1,000 polygons of 1,000 vertices, and `map_geojson_polygons` parses
  the polygons into map shapes. First run, 2026-12-20: JSON Lines 0.12 s, points
  0.52 s, polygons 0.58 s, polygon map 0.29 s. The big-file gate stays CSV only: a
  GeoJSON file reads whole.
- `bench_sqlite` (S-110): `open_sqlite_1m` (10 samples) opens the same table with 1M rows from a SQLite database,
  through the tempfile, and collects the first window.
- `open_first_screen` asserts the row count, so a wrong table fails the run.
- `benches/common/mod.rs` holds the helpers that `app.rs` and `big.rs` share:
  `open` (a `&Path` and setup keys) and `timed`. The folder form keeps
  Cargo from taking it for a bench target.

### Bench data

`just bench-data` writes `bench` and `wide` as `.csv` and `.parquet` to
`VDRS_BENCH_DATA` (default `~/.cache/vdrs/bench`) with the DuckDB CLI. It skips a file
that exists. The tables are not committed.

- `bench`: 1,000,000 rows of `id`, `name`, `grp` (7 groups), `cat` (1000 groups),
  `amt` (float), `ts` (timestamp), `flag` (bool).
- `wide`: 10,000 rows of 300 int columns `c1`…`c300`, 1 to 7 digits each.
- Values come from DuckDB `hash(id)`, so every run writes the same rows. A DuckDB
  upgrade can change `hash`. If it does, delete the tables and record a new baseline.

### Commands

- `just bench [args]` builds the bench profile and runs both targets. Criterion takes
  the args: a name filter, or `--save-baseline a` and then `--baseline a`.
- `just profile <name> [target]` records the matching benches of one target (default
  `app`) under `samply`. If `samply` is missing, the recipe prints the install command.
- `just bench-smoke [MAX_MB]` runs every bench once (`--test --exact`), each in its own
  process. `run_peak` in `scripts/bench_common.py` reads peak memory from `os.wait4`. It fails on a
  panic, a command that fails in a bench, or a peak above `MAX_MB` (default 2048). The `nightly` workflow runs it
  (S-79).
- `just lint` runs clippy with `--features bench`, so the benches and `Driver` cannot rot.

Decisions in force:

- The bench profile (`Cargo.toml`) is release with `lto = false` and 16 codegen units.
  The LTO link of Polars ran out of memory on a 16 GB machine. Bench numbers compare
  bench runs. They are not the speed of the shipped binary.
- CI runs no timing gates. Shared runners are too noisy. Nightly fails on memory only, and
  reports the timings next to those of the previous run
  ([testing](testing.md#nightly-ci-s-79)).
- No 10M-row or bigger-than-memory table in `just bench-data`. `just bench-big` writes
  its own 10M-row table (S-83).

### Big-file gate (S-83, S-88)

`just bench-big` measures the big-file gate of
[S-82](../specs/S-82-alpha-finish-line.md) (G1 to G4). The author runs it by hand on
an idle 16 GB machine and commits the table to S-82's "Big-file results". CI does
not run it.

- Data: `$VDRS_BENCH_BIG/bench.csv` (default `~/.cache/vdrs/bench-big`), the
  `bench` table at 10M rows, about 0.7 GB. The private recipe `_bench-table` writes
  both sizes from one query. The recipe skips a file that exists.
- `benches/big.rs` is a plain binary, not criterion: `big <step> <csv>` runs one
  step and prints its time in milliseconds as the last line of stdout. One step per
  process, so the peak memory of a process is the peak of its step.
- Steps, with the keys of the S-62 benches:

| Step | Gate | Untimed setup | Timed part |
|---|---|---|---|
| `first_screen` | G1 | none | `Driver::open_first_frame` |
| `load` | G2 | none | `Driver::open` (open until idle) |
| `freq` | G3 | open, `l l l` | `F` (`freq_cat`) |
| `sort` | G3 | open, `l l l l` | `[` (`sort_float`) |
| `pivot` | G3 | open, `:` | type `pivot cat grp amt agg=sum`, Enter (`pivot_cat_by_grp`) |
| `melt` | G3 | open, `:` | type `melt amt,grp index=id`, Enter (`melt_two_cols`) |
| `search` | G3 | open, `l` | `/`, type `zzz`, Enter: no match, every `name` cell read |
| `search_all` | G3 | open, `l` | `g/`, type `zzz`, Enter: every cell read |

- The clock of `pivot`, `melt`, `search` and `search_all` covers the typing. The live preview computes the
  result while the user types, and Enter reuses it. The S-62 benches type outside
  the clock, so they time Enter only.
- `Driver::open_first_frame` returns when the first window is drawn. The row count
  and the load into memory may still run.
- Every step except `first_screen` calls `Driver::in_memory` after the open. If the
  source sheet has no `memory_base`, the step panics with the reason: no memory
  plan, or the load failed (with the last toast).
- `scripts/bench_big.py` runs each step twice and keeps the faster run. It prints a
  header line (date, commit, CPU, RAM, file size, build profile) and a Markdown
  table: one row per step, plus a G4 row with the highest heap peak against 2× the
  file size. It exits 1 if a step or a gate item fails.
- Memory (S-88): while a run goes, the script samples `/proc/<pid>/status` every
  20 ms. G4 uses the heap peak (`RssAnon`). The total peak (`ru_maxrss` from
  `os.wait4`) also counts file-backed pages, and the memory-mapped CSV is up to
  840 MiB of them. The kernel can drop those pages, so they do not count against
  G4. The table shows both peaks, so a heap peak shorter than a sample still shows
  in the total.
- The script writes the timeline of each step's faster run to
  `$VDRS_BENCH_BIG/runs/<date>-<commit>/<step>.csv` (`ms`, `vm_rss`, `rss_anon`,
  `rss_file`, in MiB). Compare two runs by their folders.
- `just profile <step> big` records one step under `samply`, a sampling CPU
  profiler, on the 10M-row CSV. It runs outside the timed runs, so the profiler
  costs no gate time. A heap profile by call stack needs `heaptrack`, which the
  repo does not use yet.
- Before the first step, the script refuses a busy machine: CPU use above 10% over
  3 s, or less than 4 GiB memory available. It reads `/proc/stat`, not the load
  average, because the load average still shows the bench build for minutes.
- The limits are constants in the script. A limit changes only through a dated
  entry in S-82.
- Rejected: criterion (one process for every iteration, so no peak per step), and
  timing the binary in a pty (idle is not visible from outside).

### VisiData comparison (`just bench-vd`)

`just bench-vd [RUNS]` times vdrs against VisiData on the same workflows. Run it
on an idle machine; `scripts/bench_vd.py` refuses a busy one.

- Each workflow is a pair in `benches/vd/`: `NAME.vd` (a VisiData cmdlog) and
  `NAME.vdrs` (a vdrs session) that do the same steps. The workflows are `save`,
  `sort`, `freq`, `filter`, `melt` and `pivot`.
- Both tools run in batch mode with `-N` on the 1M-row `bench.csv` of
  `just bench-data`: `vd -b -p NAME.vd -o out.csv` and
  `vdrs -b -S NAME.vdrs -o out.csv` ([prompts](prompts.md)). The time includes
  the process start, the load and the save.
- VisiData reads CSV as text. Its `sort` and `filter` scripts make `amt` a float
  first, so both tools sort and compute numbers.
- hyperfine gives the mean of RUNS runs (default 3) after one warmup. One more run
  per tool gives the peak memory (`wait4`) and the output.
- Both outputs must hold the same rows. `cell` in the script lists the format
  differences that do not count (VisiData writes `9999.20`, vdrs `9999.2`). Tied rows
  may come in any order.
- Two more rows use a pty of 200 by 50: the time until the first row shows, and 20
  `Ctrl+F` on the loaded table until the last draw.
- vdrs is built with the `bench` profile, as `bench-big`. Its first build compiles
  Polars and needs several GB of memory.

First run, 2026-12-20, commit 874c400, VisiData 5f67ff8, Intel i5-8350U, 15 GiB RAM,
1,000,000 rows, mean of 3 runs:

| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |
|---|---|---|---|---|---|---|
| filter | 1.93 s | 10.90 s | 5.6x | 287 MiB | 606 MiB | 111,294 |
| freq | 1.85 s | 13.66 s | 7.4x | 317 MiB | 530 MiB | 1,000 |
| save | 2.81 s | 22.46 s | 8.0x | 290 MiB | 515 MiB | 1,000,000 |
| sort | 2.92 s | 33.68 s | 11.5x | 325 MiB | 725 MiB | 1,000,000 |

After the CSV inference change (`csv_schema` above), same machine, 2026-12-20,
commit 6ee5885:

| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |
|---|---|---|---|---|---|---|
| filter | 1.41 s | 13.62 s | 9.6x | 275 MiB | 601 MiB | 111,294 |
| freq | 1.34 s | 16.43 s | 12.3x | 286 MiB | 526 MiB | 1,000 |
| save | 1.60 s | 23.68 s | 14.8x | 270 MiB | 514 MiB | 1,000,000 |
| sort | 1.76 s | 35.09 s | 19.9x | 277 MiB | 724 MiB | 1,000,000 |

The target is 10x on every batch workflow, not on the first screen. Most of what is left is Polars 0.55's
CSV parse: 0.37 s to read the table as text, where py-polars 2.1 takes 0.09 s.
The Polars bump plan below re-measures it. These numbers use the `bench`
profile. The shipped `release` profile (thin LTO, one codegen unit) gives the
same times within noise (2026-12-20, commit 9ba79dc): filter 1.49 s (9.3x),
freq 1.40 s (11.9x), save 1.69 s (14.3x), sort 1.81 s (20.2x). So the
`bench` profile is a fair stand-in. After a change to vdrs only, it rebuilt
in about 3 minutes; the `release` build took 30 minutes.

After parallel column checks and the early load into memory in batch mode
(2026-12-20, commit f67c1ad, `bench` profile):

| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |
|---|---|---|---|---|---|---|
| filter | 1.23 s | 13.52 s | 11.0x | 298 MiB | 600 MiB | 111,294 |
| freq | 1.16 s | 16.52 s | 14.3x | 303 MiB | 525 MiB | 1,000 |
| save | 1.41 s | 23.87 s | 17.0x | 295 MiB | 514 MiB | 1,000,000 |
| sort | 1.53 s | 36.47 s | 23.9x | 322 MiB | 724 MiB | 1,000,000 |

Absolute times vary up to 40% between runs on this laptop, for both tools.
Compare two vdrs builds in one `hyperfine` run, not across tables. In one
run, the filter workflow took 1.45 s before this change and 1.21 s after.

With `melt`, `pivot`, the two screen rows and the comparison of content
(2026-12-22, code of commit 2a3684f, `bench` profile):

| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |
|---|---|---|---|---|---|---|
| filter | 0.88 s | 12.82 s | 14.6x | 304 MiB | 601 MiB | 111,294 |
| freq | 1.10 s | 15.58 s | 14.1x | 290 MiB | 526 MiB | 1,000 |
| melt | 1.53 s | 28.08 s | 18.3x | 392 MiB | 966 MiB | 2,000,000 |
| pivot | 1.14 s | 16.83 s | 14.8x | 274 MiB | 541 MiB | 1,000 |
| save | 1.23 s | 22.33 s | 18.2x | 325 MiB | 514 MiB | 1,000,000 |
| sort | 1.57 s | 34.44 s | 21.9x | 340 MiB | 725 MiB | 1,000,000 |
| first screen | 0.65 s | 3.73 s | 5.7x | – | – | – |
| scroll 20 pages | 0.01 s | 0.57 s | 87.0x | – | – | – |

A run one hour earlier gave the same ratios within 10%, except `filter`: 1.29 s, 10.0x.
The vdrs scroll time is too short for an exact ratio.

For the README (2026-12-28, commit bfb5481, `bench` profile). `README.md` and the guide's Speed section show
these numbers; change them together:

| Workflow | vdrs | VisiData | VisiData / vdrs | vdrs peak | VisiData peak | Rows |
|---|---|---|---|---|---|---|
| filter | 1.27 s | 13.26 s | 10.4x | 305 MiB | 605 MiB | 111,294 |
| freq | 1.19 s | 15.90 s | 13.4x | 310 MiB | 530 MiB | 1,000 |
| melt | 1.55 s | 28.37 s | 18.3x | 433 MiB | 966 MiB | 2,000,000 |
| pivot | 1.18 s | 17.09 s | 14.5x | 325 MiB | 541 MiB | 1,000 |
| save | 1.29 s | 22.58 s | 17.5x | 291 MiB | 514 MiB | 1,000,000 |
| sort | 1.63 s | 35.23 s | 21.6x | 327 MiB | 724 MiB | 1,000,000 |
| first screen | 0.67 s | 3.53 s | 5.3x | – | – | – |
| scroll 20 pages | 0.01 s | 0.56 s | 83.7x | – | – | – |

Where the filter workflow spends its time (2026-12-20, before this change):
open 0.72 s, first window 0.17 s, load into memory 0.30 s, the three steps
0.13 s, save 0.03 s. The load into memory parses the CSV a second time,
with types; reusing `csv_schema`'s text read for it is the next step.

### Baseline (2026-11-29)

Recorded at `62caf90` on an Intel i5-8350U laptop (4 cores, 8 threads, 16 GB), bench
profile. Criterion estimate of 10 samples. A laptop CPU changes its clock under load,
so treat a change under 10% as noise on this machine.

The "after" columns come from the hot-path pass of 2026-11-30. Each is the best of two
runs against master in the same session, with the `performance` governor. Compare an
"after" value only with its own change, not with the baseline columns.

`benches/app.rs`, 1M rows:

| Bench | CSV | CSV interval | Parquet | Parquet interval | CSV after | Parquet after |
|---|---|---|---|---|---|---|
| `open_first_screen` | 4.508 s | 4.01–5.07 s | 7.283 ms | 6.99–7.86 ms | 4.038 s (−16%) | 9.41 ms (−7%) |
| `goto_bottom` | 3.582 ms | 3.28–4.06 ms | 3.435 ms | 3.21–3.67 ms | 4.04 ms (−11%) | 4.20 ms (−5%) |
| `page_down_20` | 32.98 ms | 29.8–36.3 ms | 25.34 ms | 24.7–26.1 ms | 29.13 ms (−25%) | 22.26 ms (−24%) |
| `cursor_down_100` | 123.1 ms | 117–130 ms | 106.7 ms | 98–116 ms | 125.3 ms (−24%) | 97.79 ms (−25%) |
| `sort_float` | 102.4 ms | 95–111 ms | 168.3 ms | 147–190 ms | 24.32 ms (−84%) | 48.51 ms (−72%) |
| `freq_cat` | 58.98 ms | 56.4–61.3 ms | 73.19 ms | 71.2–76.0 ms | 46.91 ms (−10%) | 47.37 ms (−22%) |
| `select_regex` | 118.1 ms | 116–120 ms | 81.41 ms | 78.4–85.1 ms | 51.91 ms (−51%) | 66.23 ms (−12%) |
| `widen_all` | 7.688 ms | 7.42–7.96 ms | 5.527 ms | 5.45–5.67 ms | 5.25 ms (−22%) | 4.16 ms (−19%) |

`benches/core.rs`, 100k rows:

| Bench | Time | Interval | After |
|---|---|---|---|
| `open_csv_collect_window` | 147.3 ms | 144–151 ms | 186.3 ms (±0%) |
| `parse_chunk_csv` (now `tail_poll_csv`, not measured again) | 129.7 ms | 126–133 ms | 162.4 ms (−1%) |
| `window_sort_filter_derive` | 31.95 ms | 31.5–32.4 ms | 29.53 ms (+4%) |
| `count_plan` | 19.62 ms | 19.4–19.9 ms | 21.38 ms (+1%) |
| `render_sheet_200x60` | 1.225 ms | 1.20–1.25 ms | 739.2 µs (−32%) |
| `export_python` | 10.14 µs | 9.94–10.4 µs | 10.6 µs (−2%) |
| `export_sql` | 376.6 µs | 369–386 µs | 456.6 µs (±0%) |
| `session_script` | 113.2 µs | 111–116 µs | 105.3 µs (−1%) |

First values of benches added on 2026-11-30, one run after the hot-path pass:

| Bench | CSV | Parquet |
|---|---|---|
| `load_memory` | 1.291 s | 1.328 ms |
| `search_next_10` | 309.6 ms | 328.0 ms |
| `wide_cols` | 73.29 ms | 60.64 ms |
| `open_csv_1m_infer` (core) | 2.487 s | |
| `render_sheet_unicode_200x60` (core) | 825.2 µs | |

`load_memory` on Parquet only waits for idle, because `memory_plan` loads only CSV and
TSV. The reshape and statistics benches (added 2026-12-08) peaked at 0.43–0.57 GB in
one `--test` run. They have no committed timings.

## Memory model (S-62, S-88, S-110)

- **Window.** The screen shows a slice of the view plan: `Sheet::window_plan` and
  `window_plan_with_rids` (`src/sheet/mod.rs`). `app::jobs` collects it in the
  background.
- **Streaming engine.** `sheet::collect_streaming` runs a plan on the Polars streaming
  engine. Windows, the load into memory, the regex select, selection stats, the
  `W` group-by and `"` (filtered by row id first) use it.
  Reason: the in-memory engine of Polars 0.55 cannot push a slice past the row index,
  so each CSV window parsed the whole file.
- **Load into memory.** `Sheet::memory_plan` returns the source plan for a plain,
  unedited, uncompressed CSV or TSV file of at most `CSV_MEMORY_BYTES` (1 GiB).
  `app::jobs` collects it after the first screen, and edits rebuild on that frame.
  The cap is fixed. It does not read free memory.
- **One read (S-88).** While the active sheet's load into memory is still to run or
  runs (`App::load_pending`), its row count waits. When the load ends, the count runs
  on the loaded frame, so the CSV is read once. The row count shows later than the
  first screen. A failed or cancelled load lets the count read the file.
- **Lazy scan.** Every other source stays a lazy scan. A bigger CSV reads only the rows
  on screen, and each sort, `F` and pivot parses the whole file again.
- **Errors.** A CSV window does not read past its last row. A bad row further down
  fails the load into memory, not the first window. Past `CSV_MEMORY_BYTES` it fails
  the window that reaches it. `streaming_reads_every_csv_fixture_as_in_memory`
  (`src/sheet/tests.rs`) checks that both engines read every CSV and TSV fixture the
  same.
- **Drawing.** `widget::paint_run` paints printable ASCII one cell per byte, without
  the grapheme split of `set_stringn`. The sheet's buffer is copied back row by row,
  not with `Buffer::merge`.
- **Open cost.** `open_first_screen` on CSV spends most of its time in `csv_schema`
  type inference and the load into memory. A faster inference changes the types a
  file gets, so it needs its own spec.
- **Tried and dropped.** Streaming for the `csv_schema` text pass and its ISO check
  was slower. A `paint_cell` without its padding string gave −8% to −12% and was
  dropped.
- **Row count on the streaming engine (S-88).** The count job collects with
  `collect_streaming`. On a file scan the time did not change. On a derived sheet,
  the in-memory engine built every row before it counted them: on the 20M-row melt
  of the 10M-row CSV, the streaming count brought the heap peak from 3509 MiB to
  2478 MiB.
- **Melt's text cast streams (2026-12-19).** A melt of columns of different types
  makes them text. `text_expr` is a `map` over whole columns, so Polars made all
  10M rows of each melted column text before the window's slice. A flat column now
  takes a native `cast(String)`, the same text; only a list or struct keeps
  `text_expr`. Bench `melt`: heap peak 988–1010 MiB to 885–907 MiB, 0.45 s to
  0.28 s. The other `text_expr` callers (`rows.rs` search, `mod.rs` filters) may
  pay the same cost on a big sheet. Measured on the 10M-row CSV, a native cast
  gave `/` −11% and made a dive from `F` slower, so they keep `text_expr`.
- **Search on the streaming engine (2026-12-19).** `search_hits` (`/`, `g/`, `n`)
  collected on the in-memory engine, which held every searched column as text at
  once. With `collect_streaming`: `g/zzz` 20–22 s and 2.4 GB heap to 11.5 s and no
  heap growth; `/zzz` 1.8 s to 0.75 s. One `g/` scan of the 7 columns takes about
  2.4 s (the datetime column 1.2 s). The prompt preview scans again after each
  key, and `Enter` scans once more.
- **Load parts (2026-12-19).** On the 10M-row CSV: the schema check, blank-line scan
  and first window take about 0.5 s; the Polars 0.55 CSV scan about 2.5 s; the `ts`
  parse about 1.0 s, 0.45 s with a fixed format (`iso_format`). Python Polars 2.1
  scans the same file in 0.9 s. Tried and dropped: `-C target-cpu=native` (no
  change), reading without `truncate_ragged_lines` and `LossyUtf8` (no change on
  warm runs; a cold first run had suggested +0.45 s).
- **Saves (S-100, 2026-12-22).** `vdrs -b bench.csv -o out.<format>` on the 1M-row table, total peak
  (`ru_maxrss`) of a debug build: csv 392 MiB, md 373 MiB, sqlite 394 MiB, zip of a tsv 401 MiB, parquet 413 MiB. So
  the text writers and the zip add nothing to the frame. xlsx had 304 MiB on the first 500,000 rows. Its 1M-row run
  passed the 120 s limit that batch mode had then, at 384 MiB. No optimized build was measured.
- **SQL reads on disk (S-110, 2026-12-27).** Five columns, optimized build, tempfile on an NVMe disk. The peak is
  `VmHWM` after the open. "In memory" is the reader before S-110 for SQLite, and `read_copy_file` with no limit for
  Postgres. The Postgres rows time only the CSV read and the casts, not the server or the network.

  | Table | Open, in memory | Open, on disk | Peak, in memory | Peak, on disk |
  |---|---|---|---|---|
  | SQLite, 1M rows | 0.9 s | 1.2 s | 310 MB | 114–127 MB |
  | SQLite, 10M rows | 10–12 s | 13–16 s | 2914 MB | 143–148 MB |
  | `COPY` file, 64 MiB | 0.2 s | 0.4–0.6 s | 195 MB | 194–198 MB |
  | `COPY` file, 128 MiB | 0.4 s | 0.7 s | 372 MB | 260–271 MB |
  | `COPY` file, 439 MiB (10M rows) | 1.1–1.3 s | 2.3–2.5 s | 1216 MB | 573–589 MB |

  At 64 MiB the disk saves no memory, so the limit is there. A sort of the 10M rows took 0.28 s on disk against
  0.16 s (SQLite), and 0.43–0.51 s against 0.36 s (Postgres). The first window took under 20 ms.
- **SQLite types from the first batch (S-110).** A `typeof()` query before each write made the 10M-row open 22 s. The
  first batch types most tables, so the query now runs only when a later value does not fit.
- **Pivot pre-aggregation, tried and dropped (2026-12-19).** A `group_by` of index
  × on over the lazy plan, then a pivot of the small result, raised the bench pivot's
  heap from about 1000 MiB to 1500 MiB: it groups by the `cat` text, which `pivot_from`
  casts to a categorical first (S-89). A plain `sum` there also adds floats in another
  order than the rows', so totals differ from VisiData's in the last digit. The
  collect in `pivot_from` shares the in-memory buffers; only the categorical copy is
  new.

## Out-of-core pivot (S-60)

Status: blocked. A pivot is a group-by. The Rust `polars` 0.55.2 cannot spill a
group-by to disk. Python Polars 2.1 spills the streaming group-by (pola-rs/polars#29911),
and 2.2 spills joins. Python releases do not publish Rust crates. The fix is the Polars
streaming engine, not a DuckDB backend.

Where vdrs pivots in memory now:

- `Sheet::pivot_from` (`src/sheet/reshape.rs`) collects the parent's needed columns,
  every index column among them, into a `DataFrame` before it pivots.
- `sheet::pivot_df` (`src/sheet/mod.rs`) finds the `on` values with an eager
  `unique_stable`, then runs `lazy().pivot(…).collect()` on the in-memory engine.
- `lua_pivot` (`src/app/input.rs`) and the `:pivot` live preview stay eager. Every
  panel preview (S-86) reads the first `PREVIEW_ROWS` (10,000) rows.
- The result sheet keeps its window in memory (`with_window(out)`). A pivot result is
  small next to its input.

Plan, when crates.io has a `polars` release after `py-2.1.0` that contains #29911:

1. Bump `polars` and fix the API breaks. — verify: `just check` exits 0.
2. Find the `on` values on the lazy plan with the streaming engine. — verify: pivot
   goldens keep their column order.
3. Run the pivot on the parent's lazy plan and collect it with the streaming engine.
   Keep `when(len() > 0)`, so a missing index × on pair stays null. — verify: pivot
   unit tests, goldens and the pivot files of the VisiData replay pass.
4. Pivot a parquet file larger than the test process's memory limit. — verify: the
   pivot finishes and spill files appear.
5. Measure the CSV load again (2026-12-19: the Polars 0.55 scan took about 2.5 s of
   the 10M-row load; Python Polars 2.1 scans the file in 0.9 s). Time the scan with
   dates as text, and the reader's own date parser (`try_parse_dates`). If the reader
   parses `HH:MM:SS` and `%.f` on its fast path, drop the read of dates as text
   (`dates_as_text`, `parse_iso`). — verify: `just bench-big` G2 is not slower, and
   `csv_dates_match_the_polars_date_parser` passes.
6. Check the release for a native GeoJSON reader (expected in 0.56 or 0.57, not
   checked). If it exists, read GeoJSON with it in place of `reader/geojson.rs`
   ([readers](readers.md), S-96). — verify: the `geojson-*` golden cases and the
   `scenario::geojson` tests pass.
7. Update `direction.md` §8 and §9.3, `docs/subsystems/perf.md` and `tasks.md`.

A git dependency on a `py-*` tag is the fallback. Use it only if a user hits the wall
first: it builds slower and blocks a crates.io release of vdrs. `F` and `:join` gain
from the same engine. Each gets its own item when a user hits that wall.

## Open

- S-60 out-of-core pivot: blocked on a Rust `polars` release. Open questions are in
  [S-60](../specs/S-60-out-of-core-pivot.md) §6.
- S-62: no bigger-than-memory bench. `just bench-big` (S-83) covers 10M rows in
  memory. No test covers the lazy-scan path above `CSV_MEMORY_BYTES`.
- S-62: faster CSV type inference needs its own spec.
