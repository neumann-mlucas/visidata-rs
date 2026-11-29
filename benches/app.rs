//! App benches (S-62): real key path, background materialize and draw, on the
//! 1M-row tables that `just bench-data` writes. Run with `just bench`.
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

/// `$VDRS_BENCH_DATA/bench.<format>`.
fn table(format: &str) -> PathBuf {
    let dir = std::env::var_os("VDRS_BENCH_DATA")
        .expect("set VDRS_BENCH_DATA, or run the benches with `just bench`");
    let path = PathBuf::from(dir).join(format!("bench.{format}"));
    assert!(path.exists(), "{} is missing: run `just bench-data`", path.display());
    path
}

/// A fresh driver on `format`'s table after the `setup` keys.
fn open(rt: &Runtime, format: &str, setup: &str) -> Driver {
    rt.block_on(async {
        let mut d = Driver::open(table(format).as_os_str(), WIDTH, HEIGHT).await.unwrap();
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

/// Time `ks` on a fresh driver set up with `setup`. The driver drops after
/// the clock stops.
fn keys(rt: &Runtime, format: &str, setup: &str, ks: &str) -> Duration {
    let mut d = open(rt, format, setup);
    let start = Instant::now();
    rt.block_on(d.keys(ks)).unwrap();
    start.elapsed()
}

fn benches(c: &mut Criterion) {
    let rt = Runtime::new().unwrap();
    // `vdrs file` to the first full screen and the row count.
    group(c, "open_first_screen", &rt, |rt, f| {
        let start = Instant::now();
        let d = open(rt, f, "");
        let took = start.elapsed();
        assert_eq!(d.row_count(), Some(1_000_000), "bench data is not the 1M-row table");
        took
    });
    let pages = ["<C-f>"; 20].join(" ");
    let downs = ["j"; 100].join(" ");
    // `G`: jump to the last row, a window at the far end of the plan.
    group(c, "goto_bottom", &rt, |rt, f| keys(rt, f, "", "G"));
    // 20 pages down: windows slide past the loaded one.
    group(c, "page_down_20", &rt, |rt, f| keys(rt, f, "", &pages));
    // 100 `j` inside the loaded window: dispatch and draw, no Polars work.
    group(c, "cursor_down_100", &rt, |rt, f| keys(rt, f, "", &downs));
    // `[` on `amt` (float): sort 1M rows, then the first window.
    group(c, "sort_float", &rt, |rt, f| keys(rt, f, "l l l l", "["));
    // `F` on `cat` (1000 groups): the frequency sheet.
    group(c, "freq_cat", &rt, |rt, f| keys(rt, f, "l l l", "F"));
    // `|` on `name`: select rows by regex, then the selection count.
    group(c, "select_regex", &rt, |rt, f| {
        let mut d = open(rt, f, "l |");
        let start = Instant::now();
        rt.block_on(d.type_line("7$")).unwrap();
        start.elapsed()
    });
    // `g_`: every column to full width.
    group(c, "widen_all", &rt, |rt, f| keys(rt, f, "", "g _"));
}

criterion_group!(app, benches);
criterion_main!(app);
