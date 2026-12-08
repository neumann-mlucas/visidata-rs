# S-62 — Performance baseline: app benches, bench data, profiling

Status: **shipped 2026-11-29**.
Depends on: S-01 (window over a lazy plan), S-02 (app loop).

## 1. Why

vdrs has no benches. S-01 and S-02 left speed questions open (window size, scroll on a
big CSV). Without numbers, an optimization can't show that it helps or that it doesn't hurt.
This spec adds benches that time the real key path, a fixed bench table, and a profile recipe.

## 2. What a bench times

A bench must time vdrs, not only Polars. A `collect()` of `Sheet::window_plan` skips
dispatch, background jobs, the row count, widths and drawing. So every bench drives the app
the way a `Harness` test does: keys in, background materialize, draw into a `TestBackend`.

- **`app::driver`** holds that loop. `Harness::pump` and `Harness::keys` call it, so tests
  and benches share one code path.
- **`Driver`** is the public face for benches: `open`, `keys`, `type_line`, `type_text`,
  `row_count`, `depth`. It compiles under `cfg(test)` and the non-default `bench` feature only.
- **`state_path`** returns a temp dir under the `bench` feature, as under `cfg(test)`. A
  bench that types an ex line does not write the user's history.

## 3. Benches

`benches/app.rs`, criterion, 10 samples. Each bench runs on the CSV and on the Parquet
table, on a 200 x 50 screen. `benches/core.rs` (criterion, 100k rows) times library paths
without the app: open and collect, plan, render, parse, export. Its `open_csv_1m_infer`
opens the 1M-row CSV of §4 (`reader::open`, mostly type inference), and
`render_sheet_unicode_200x60` draws CJK and combining characters, past the ASCII fast path.

| Bench | Setup | Timed keys |
|---|---|---|
| `open_first_screen` | none | open until idle: first screen, row count, load into memory |
| `goto_bottom` | open | `G` |
| `page_down_20` | open | `<C-f>` x 20 |
| `cursor_down_100` | open | `j` x 100 (no Polars work) |
| `sort_float` | cursor on `amt` | `[` |
| `freq_cat` | cursor on `cat` | `F` |
| `select_regex` | `|` on `name` | `7$` Enter |
| `widen_all` | open | `g_` |
| `load_memory` | open to the first screen | wait for the load into memory |
| `search_next_10` | cursor on `name` | `/` `7$` Enter, `n` x 10 |
| `wide_cols` | open `wide` | `gl` `gh` `g_` |
| `melt_two_cols` | `:melt amt,grp -- id` typed | Enter (2M rows) |
| `melt_wide` | `wide` table open | `M` (300 columns, 3M rows) |
| `pivot_cat_by_grp` | `:pivot cat grp amt sum` typed | Enter (1000 rows by 7 columns) |
| `describe` | open | `I` |
| `describe_all_aggrs` | `:set describe_aggrs mean stdev skew kurtosis outliers`, `:describe` typed | Enter |
| `corr` | `:corr` typed | Enter |
| `qq_amt` | cursor on `amt`, `:qq` typed | Enter |
| `bin_amt` | cursor on `amt`, `:bin` typed | Enter (1000 ranges) |
| `window_amt` | cursor on `amt`, `:addcol-window 2 2` typed | Enter |
| `cumsum_amt` | cursor on `amt`, `:addcol-aggregate cumsum` typed | Enter |
| `session_replay` | a session that sorts, derives and filters the table; `:source` typed | Enter |

The reshape and statistics rows (added 2026-12-08) type their ex line outside the clock, so
the prompt's live previews are not timed. Each peaked at 0.43–0.57 GB in one `--test` run.
`bin_amt` found a bug on its first run: `:bin` built a list of every label for each row and
ran out of memory at 1M rows.

**Independent iterations.** Each iteration opens its own `Driver`. No window, count or
width from one iteration reaches the next. The tokio runtime is the only shared state.

## 4. Bench data

`just bench-data` writes `bench` and `wide`, each as `.csv` and `.parquet`, to
`VDRS_BENCH_DATA` (default `~/.cache/vdrs/bench`) with the DuckDB CLI. The tables are not
committed. `wide` has 10,000 rows of 300 int columns `c1`…`c300` of 1 to 7 digits.

- 1,000,000 rows: `id`, `name`, `grp` (7 groups), `cat` (1000 groups), `amt` (float),
  `ts` (timestamp), `flag` (bool).
- Values come from DuckDB's `hash(id)`, so a run writes the same rows. A DuckDB upgrade may
  change `hash`. If it does, delete the tables and record a new baseline.
- `open_first_screen` asserts the row count, so a wrong table fails the run.

## 5. Recipes

- `just bench [args]`: the bench profile build, then both bench targets. The args go to
  criterion: a name filter, or `--save-baseline a`, then `--baseline a` to compare runs.
  The bench profile is release without LTO (`lto = false`, 16 codegen units) plus line
  tables, because the LTO link of Polars ran out of memory on a 16 GB machine. Its numbers
  compare bench runs with each other. They are not the speed of the shipped binary.
- `just profile <filter> [target]`: one bench target (default `app`) under `samply`. If `samply` is missing, the
  recipe says how to install it.
- `just lint` builds with `--features bench`, so the benches and `Driver` can't rot.

## 6. Baseline

Recorded on 2026-11-29 at `62caf90` (master after the refactor) on an Intel i5-8350U laptop
(4 cores, 8 threads, 16 GB), bench profile. Criterion estimate of 10 samples, with its
confidence interval.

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
| `parse_chunk_csv` | 129.7 ms | 126–133 ms | 162.4 ms (−1%) |
| `window_sort_filter_derive` | 31.95 ms | 31.5–32.4 ms | 29.53 ms (+4%) |
| `count_plan` | 19.62 ms | 19.4–19.9 ms | 21.38 ms (+1%) |
| `build_plan_only` | 52.68 µs | 51.4–54.1 µs | 39.0 µs (+4%) |
| `render_sheet_200x60` | 1.225 ms | 1.20–1.25 ms | 739.2 µs (−32%) |
| `refresh_widths` | 5.946 ns | 5.85–6.05 ns | ≈6 ns (+2%) |
| `exline_parse` | 3.835 µs | 3.65–4.05 µs | 3.1 µs (−2%) |
| `action_to_ex_named` | 78.02 µs | 77.2–79.2 µs | 108.1 µs (+2%) |
| `keymap_defaults` | 29.33 µs | 29.3–29.4 µs | 43.3 µs (−1%) |
| `keymap_resolve` | 28.41 µs | 27.8–29.2 µs | 30.0 µs (±0%) |
| `export_python` | 10.14 µs | 9.94–10.4 µs | 10.6 µs (−2%) |
| `export_sql` | 376.6 µs | 369–386 µs | 456.6 µs (±0%) |
| `session_script` | 113.2 µs | 111–116 µs | 105.3 µs (−1%) |

A laptop CPU changes its clock under load. Treat a change under 10% as noise on this machine.

The "after" columns come from the hot-path pass of 2026-11-30 (§6.1). Each is the best of two
runs, with the change against master in the same session: master and branch ran in turn, with
the `performance` CPU governor and no browser open. Compare an "after" value only with its own
change, not with the baseline columns, which ran under other conditions.

### 6.1 Hot-path pass (2026-11-30)

- **Streaming engine.** Windows, the load into memory, the regex select and the selection stats
  collect on the Polars streaming engine (`sheet::collect_streaming`). The in-memory engine of
  Polars 0.55 can't push a slice past the row index, so each window of a CSV parsed the whole
  file. The streaming engine also sorts and scans a one-chunk frame on all threads.
- **Drawing.** `paint_run` paints printable ASCII a cell per byte, without the grapheme split
  of `set_stringn`. The sheet's buffer is copied back row by row instead of `Buffer::merge`.
- **Behaviour.** A CSV window no longer reads past its last row. A bad row further down fails
  the load into memory, not the first window. Past `CSV_MEMORY_BYTES` it fails the window that
  reaches it. `streaming_reads_every_csv_fixture_as_in_memory` checks that both engines read
  every CSV and TSV fixture the same.
- **Open.** `open_first_screen` on CSV still spends most of its time in the full-file type
  inference of `csv_schema` (0.8–1.9 s) and the load into memory. A faster inference changes
  the types a file gets, so it needs its own spec.
- **Tried and dropped.** Streaming for the `csv_schema` text pass and its ISO check (slower), and
  for the row count (no change). A `paint_cell` without its padding string (−8% to −12%).
A first run with divan at `47a0cf6`, before the refactor, gave other numbers (for example
`sort_float` 634 ms on CSV). The harness and the code both changed since, so that run is not
a reference.

### 6.2 Added benches (2026-11-30)

First values, one run on the branch after §6.1, `performance` governor. `load_memory` on
Parquet only waits for idle: `memory_plan` loads only plain CSV and TSV files.

| Bench | CSV | Parquet |
|---|---|---|
| `load_memory` | 1.291 s | 1.328 ms |
| `search_next_10` | 309.6 ms | 328.0 ms |
| `wide_cols` | 73.29 ms | 60.64 ms |
| `open_csv_1m_infer` (core) | 2.487 s | |
| `render_sheet_unicode_200x60` (core) | 825.2 µs | |

## 7. Out of scope

- A 10M-row table and a bigger-than-memory table: add them when a bench on 1M rows stops
  showing the difference.
- Benches in CI: shared runners are too noisy for timing gates.
- hyperfine on the `vdrs` binary: `open_first_screen` covers the open path without a terminal.
