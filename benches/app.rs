//! App benches (S-62): real key path, background materialize and draw, on the
//! tables that `just bench-data` writes: `bench` (1M rows, 7 columns) and
//! `wide` (10k rows, 300 columns). Run with `just bench`.
//!
//! Every iteration opens its own `Driver`, so no window, count or width that one
//! iteration computed reaches the next. Setup (open, cursor moves) runs outside
//! the timed part, except in `open_first_screen`, where the open is the timed part.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use tokio::runtime::Runtime;
use visidata_rs::app::driver::Driver;

/// Both formats: CSV re-scans text per window, Parquet reads columns.
const FORMATS: [&str; 2] = ["csv", "parquet"];
const WIDTH: u16 = 200;
const HEIGHT: u16 = 50;

/// `$VDRS_BENCH_DATA/<name>.<format>`.
fn table(name: &str, format: &str) -> PathBuf {
    let dir = std::env::var_os("VDRS_BENCH_DATA")
        .expect("set VDRS_BENCH_DATA, or run the benches with `just bench`");
    let path = PathBuf::from(dir).join(format!("{name}.{format}"));
    assert!(path.exists(), "{} is missing: run `just bench-data`", path.display());
    path
}

/// A fresh driver on table `name` in `format` after the `setup` keys.
fn open(rt: &Runtime, name: &str, format: &str, setup: &str) -> Driver {
    rt.block_on(async {
        let mut d = Driver::open(table(name, format).as_os_str(), WIDTH, HEIGHT).await.unwrap();
        d.keys(setup).await.unwrap();
        d
    })
}

/// One group per bench, one case per format; `bench` returns the time of one
/// iteration. A CSV iteration can take seconds, so 10 samples and a minimal warm-up.
fn group(c: &mut Criterion, name: &str, rt: &Runtime, bench: impl Fn(&Runtime, &str) -> Duration) {
    let mut g = c.benchmark_group(name);
    g.sample_size(10).warm_up_time(Duration::from_millis(1));
    for format in FORMATS {
        g.bench_with_input(BenchmarkId::from_parameter(format), format, |b, f| {
            b.iter_custom(|iters| (0..iters).map(|_| bench(rt, f)).sum());
        });
    }
    g.finish();
}

/// Time `ks` on a fresh driver on `name`, set up with `setup`. The driver
/// drops after the clock stops.
fn keys(rt: &Runtime, name: &str, format: &str, setup: &str, ks: &str) -> Duration {
    let mut d = open(rt, name, format, setup);
    let start = Instant::now();
    rt.block_on(d.keys(ks)).unwrap();
    start.elapsed()
}

/// Time the ex command `line` on a fresh driver on `bench`, set up with
/// `setup`: the line is typed outside the clock (its live previews run
/// there), and the clock covers Enter until the app is idle again.
fn ex(rt: &Runtime, format: &str, setup: &[&str], line: &str) -> Duration {
    let mut d = open(rt, "bench", format, "");
    rt.block_on(async {
        for s in setup {
            match s.strip_prefix(':') {
                Some(cmd) => {
                    d.keys(":").await.unwrap();
                    d.type_line(cmd).await.unwrap();
                }
                None => d.keys(s).await.unwrap(),
            }
        }
        d.keys(":").await.unwrap();
        d.type_text(line).await.unwrap();
    });
    let start = Instant::now();
    rt.block_on(d.keys("<CR>")).unwrap();
    start.elapsed()
}

/// Reshapes and statistics on the 1M-row table: each pushes a sheet or adds
/// a column over every row. `amt` is the fifth column (`l l l l`).
fn reshape_benches(c: &mut Criterion, rt: &Runtime) {
    // `:melt`: 2 columns of 1M rows into 2M (variable, value) rows
    group(c, "melt_two_cols", rt, |rt, f| ex(rt, f, &[], "melt amt,grp -- id"));
    // `M` on `wide`: 300 columns of 10k rows into 3M (variable, value) rows
    group(c, "melt_wide", rt, |rt, f| keys(rt, "wide", f, "", "M"));
    // `:pivot`: 1000 `cat` rows by 7 `grp` columns, `amt` summed
    group(c, "pivot_cat_by_grp", rt, |rt, f| ex(rt, f, &[], "pivot cat grp amt sum"));
    // `I` with `describe_aggrs` at its default (mean stdev), then with all five
    group(c, "describe", rt, |rt, f| keys(rt, "bench", f, "", "I"));
    let all = ":set describe_aggrs mean stdev skew kurtosis outliers";
    group(c, "describe_all_aggrs", rt, |rt, f| ex(rt, f, &[all], "describe"));
    // `:corr`: every pair of the numeric columns
    group(c, "corr", rt, |rt, f| ex(rt, f, &[], "corr"));
    // `:qq` of `amt`: sort, normal quantiles, the fit, then the plot
    group(c, "qq_amt", rt, |rt, f| ex(rt, f, &["l l l l"], "qq"));
    // `:bin` of `amt`: √1M = 1000 ranges, as `F` with numeric_binning
    group(c, "bin_amt", rt, |rt, f| ex(rt, f, &["l l l l"], "bin"));
    // `w` with 2 rows each side: a list column over 1M rows
    group(c, "window_amt", rt, |rt, f| ex(rt, f, &["l l l l"], "addcol-window 2 2"));
    // `cumsum`: the running total of `amt` in row order
    group(c, "cumsum_amt", rt, |rt, f| ex(rt, f, &["l l l l"], "addcol-aggregate cumsum"));
}

/// `:source` of a session that opens the 1M-row table, sorts, derives and
/// filters it (S-29): the replay until its view is up.
fn session_bench(c: &mut Criterion, rt: &Runtime) {
    let dir = tempfile::tempdir().unwrap();
    for format in FORMATS {
        let mut d = open(rt, "bench", format, "l l l l [");
        let path = dir.path().join(format!("{format}.vdrs"));
        rt.block_on(async {
            for line in ["derive amt2 = amt * 2", "filter-expr grp <> 3"] {
                d.keys(":").await.unwrap();
                d.type_line(line).await.unwrap();
            }
            d.keys(":").await.unwrap();
            d.type_line(&format!("mksession {}", path.display())).await.unwrap();
        });
        assert!(path.exists(), "mksession wrote no {}", path.display());
    }
    group(c, "session_replay", rt, |rt, f| {
        let path = dir.path().join(format!("{f}.vdrs"));
        ex(rt, f, &[], &format!("source {}", path.display()))
    });
}

fn benches(c: &mut Criterion) {
    let rt = Runtime::new().unwrap();
    // `vdrs file` to the first full screen and the row count.
    group(c, "open_first_screen", &rt, |rt, f| {
        let start = Instant::now();
        let d = open(rt, "bench", f, "");
        let took = start.elapsed();
        assert_eq!(d.row_count(), Some(1_000_000), "bench data is not the 1M-row table");
        took
    });
    let pages = ["<C-f>"; 20].join(" ");
    let downs = ["j"; 100].join(" ");
    // `G`: jump to the last row, a window at the far end of the plan.
    group(c, "goto_bottom", &rt, |rt, f| keys(rt, "bench", f, "", "G"));
    // 20 pages down: windows slide past the loaded one.
    group(c, "page_down_20", &rt, |rt, f| keys(rt, "bench", f, "", &pages));
    // 100 `j` inside the loaded window: dispatch and draw, no Polars work.
    group(c, "cursor_down_100", &rt, |rt, f| keys(rt, "bench", f, "", &downs));
    // `[` on `amt` (float): sort 1M rows, then the first window.
    group(c, "sort_float", &rt, |rt, f| keys(rt, "bench", f, "l l l l", "["));
    // `F` on `cat` (1000 groups): the frequency sheet.
    group(c, "freq_cat", &rt, |rt, f| keys(rt, "bench", f, "l l l", "F"));
    // `|` on `name`: select rows by regex, then the selection count.
    group(c, "select_regex", &rt, |rt, f| {
        let mut d = open(rt, "bench", f, "l |");
        let start = Instant::now();
        rt.block_on(d.type_line("7$")).unwrap();
        start.elapsed()
    });
    // `g_`: every column to full width.
    group(c, "widen_all", &rt, |rt, f| keys(rt, "bench", f, "", "g _"));
    // From the first screen until the load into memory lands (it starts
    // with the first window, so part of it runs before the clock starts).
    group(c, "load_memory", &rt, |rt, f| {
        let path = table("bench", f);
        let mut d = rt.block_on(Driver::open_screen(path.as_os_str(), WIDTH, HEIGHT)).unwrap();
        let start = Instant::now();
        rt.block_on(d.settle()).unwrap();
        start.elapsed()
    });
    // `/7$` on `name`, then 10 `n`: regex search over 1M rows.
    group(c, "search_next_10", &rt, |rt, f| {
        let mut d = open(rt, "bench", f, "l");
        let start = Instant::now();
        rt.block_on(async {
            d.keys("/").await.unwrap();
            d.type_line("7$").await.unwrap();
            d.keys(&["n"; 10].join(" ")).await.unwrap();
        });
        start.elapsed()
    });
    // 300 columns: `gl` to the last, `gh` back, `g_` every column to full width.
    group(c, "wide_cols", &rt, |rt, f| keys(rt, "wide", f, "", "g l g h g _"));
    reshape_benches(c, &rt);
    session_bench(c, &rt);
}

criterion_group!(app, benches);
criterion_main!(app);
