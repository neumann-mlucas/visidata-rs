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
}

criterion_group!(app, benches);
criterion_main!(app);
