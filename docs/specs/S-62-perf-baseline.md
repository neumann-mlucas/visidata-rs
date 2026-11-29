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
- **`Driver`** is the public face for benches: `open`, `keys`, `type_line`, `row_count`,
  `depth`. It compiles under `cfg(test)` and the non-default `bench` feature only.
- **`state_path`** returns a temp dir under the `bench` feature, as under `cfg(test)`. A
  bench that types an ex line does not write the user's history.

## 3. Benches

`benches/app.rs`, criterion, 10 samples. Each bench runs on the CSV and on the Parquet
table, on a 200 x 50 screen. `benches/core.rs` (criterion, 100k rows) times library paths
without the app: open and collect, plan, render, parse, export.

| Bench | Setup | Timed keys |
|---|---|---|
| `open_first_screen` | none | open to the first screen and the row count |
| `goto_bottom` | open | `G` |
| `page_down_20` | open | `<C-f>` x 20 |
| `cursor_down_100` | open | `j` x 100 (no Polars work) |
| `sort_float` | cursor on `amt` | `[` |
| `freq_cat` | cursor on `cat` | `F` |
| `select_regex` | `|` on `name` | `7$` Enter |
| `widen_all` | open | `g_` |

**Independent iterations.** Each iteration opens its own `Driver`. No window, count or
width from one iteration reaches the next. The tokio runtime is the only shared state.

## 4. Bench data

`just bench-data` writes `bench.csv` and `bench.parquet` to `VDRS_BENCH_DATA`
(default `~/.cache/vdrs/bench`) with the DuckDB CLI. The tables are not committed.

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

| Bench | CSV | CSV interval | Parquet | Parquet interval |
|---|---|---|---|---|
| `open_first_screen` | 4.508 s | 4.01–5.07 s | 7.283 ms | 6.99–7.86 ms |
| `goto_bottom` | 3.582 ms | 3.28–4.06 ms | 3.435 ms | 3.21–3.67 ms |
| `page_down_20` | 32.98 ms | 29.8–36.3 ms | 25.34 ms | 24.7–26.1 ms |
| `cursor_down_100` | 123.1 ms | 117–130 ms | 106.7 ms | 98–116 ms |
| `sort_float` | 102.4 ms | 95–111 ms | 168.3 ms | 147–190 ms |
| `freq_cat` | 58.98 ms | 56.4–61.3 ms | 73.19 ms | 71.2–76.0 ms |
| `select_regex` | 118.1 ms | 116–120 ms | 81.41 ms | 78.4–85.1 ms |
| `widen_all` | 7.688 ms | 7.42–7.96 ms | 5.527 ms | 5.45–5.67 ms |

`benches/core.rs`, 100k rows:

| Bench | Time | Interval |
|---|---|---|
| `open_csv_collect_window` | 147.3 ms | 144–151 ms |
| `parse_chunk_csv` | 129.7 ms | 126–133 ms |
| `window_sort_filter_derive` | 31.95 ms | 31.5–32.4 ms |
| `count_plan` | 19.62 ms | 19.4–19.9 ms |
| `build_plan_only` | 52.68 µs | 51.4–54.1 µs |
| `render_sheet_200x60` | 1.225 ms | 1.20–1.25 ms |
| `refresh_widths` | 5.946 ns | 5.85–6.05 ns |
| `exline_parse` | 3.835 µs | 3.65–4.05 µs |
| `action_to_ex_named` | 78.02 µs | 77.2–79.2 µs |
| `keymap_defaults` | 29.33 µs | 29.3–29.4 µs |
| `keymap_resolve` | 28.41 µs | 27.8–29.2 µs |
| `export_python` | 10.14 µs | 9.94–10.4 µs |
| `export_sql` | 376.6 µs | 369–386 µs |
| `session_script` | 113.2 µs | 111–116 µs |

A laptop CPU changes its clock under load. Treat a change under 10% as noise on this machine.
A first run with divan at `47a0cf6`, before the refactor, gave other numbers (for example
`sort_float` 634 ms on CSV). The harness and the code both changed since, so that run is not
a reference.

## 7. Out of scope

- A 10M-row table and a bigger-than-memory table: add them when a bench on 1M rows stops
  showing the difference.
- Benches in CI: shared runners are too noisy for timing gates.
- hyperfine on the `vdrs` binary: `open_first_screen` covers the open path without a terminal.
