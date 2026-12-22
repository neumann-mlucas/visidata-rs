//! Big-file gate steps (S-83, gates G1 to G3 of S-82). One step per process,
//! so the runner reads the peak memory of each step from its process.
//! `just bench-big` writes the 10M-row CSV and runs every step through
//! `scripts/bench_big.py`.
//!
//! Usage: `big <step> <csv>`. The last line of stdout is the time of the
//! timed part in milliseconds. A step that needs the load into memory panics
//! with the reason if the load did not land.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{HEIGHT, WIDTH, check, open, timed};
use tokio::runtime::Runtime;
use visidata_rs::app::driver::Driver;

const STEPS: [&str; 8] =
    ["first_screen", "load", "freq", "sort", "pivot", "melt", "search", "search_all"];

/// The open, untimed, with `setup` keys; panics if the source is not in memory.
fn open_in_memory(rt: &Runtime, csv: &Path, setup: &str) -> Driver {
    let d = open(rt, csv, setup);
    d.in_memory().unwrap_or_else(|e| panic!("{}: {e}", csv.display()));
    d
}

/// Time `step` on `csv`. The keys match the S-62 benches.
fn run(rt: &Runtime, step: &str, csv: &Path) -> Duration {
    let path = csv.as_os_str();
    match step {
        "first_screen" => {
            let start = Instant::now();
            let _d = rt.block_on(Driver::open_first_frame(path, WIDTH, HEIGHT)).unwrap();
            start.elapsed()
        }
        "load" => {
            let start = Instant::now();
            let d = rt.block_on(Driver::open(path, WIDTH, HEIGHT)).unwrap();
            let took = start.elapsed();
            d.in_memory().unwrap_or_else(|e| panic!("{}: {e}", csv.display()));
            took
        }
        // `freq_cat`: `F` on `cat` (1000 groups)
        "freq" => {
            let mut d = open_in_memory(rt, csv, "l l l");
            let took = timed(rt, &mut d, "F");
            pushed(&d, step);
            took
        }
        // `sort_float`: `[` on `amt`
        "sort" => timed(rt, &mut open_in_memory(rt, csv, "l l l l"), "["),
        // `pivot_cat_by_grp`
        "pivot" => ex(rt, csv, "pivot cat grp amt agg=sum"),
        // `melt_two_cols`
        "melt" => ex(rt, csv, "melt amt,grp index=id"),
        // `/zzz` on `name`, `g/zzz` on every column: no match, so each scan
        // reads every row
        "search" => search(rt, csv, "/"),
        "search_all" => search(rt, csv, "g /"),
        _ => unreachable!("step checked in main"),
    }
}

/// Time the ex `line` from the first typed character to idle after Enter.
/// The live preview computes the result while the user types, so the clock
/// covers it; Enter alone would only reuse the preview.
fn ex(rt: &Runtime, csv: &Path, line: &str) -> Duration {
    let mut d = open_in_memory(rt, csv, ":");
    let start = Instant::now();
    rt.block_on(async {
        d.type_text(line).await.unwrap();
        d.keys("<CR>").await.unwrap();
    });
    let took = start.elapsed();
    pushed(&d, line);
    took
}

/// Time the search `prompt` keys and `zzz`, from the prompt key to idle after
/// Enter. The clock covers the preview scans while typing, as for `ex`.
fn search(rt: &Runtime, csv: &Path, prompt: &str) -> Duration {
    let mut d = open_in_memory(rt, csv, "l");
    let start = Instant::now();
    rt.block_on(async {
        d.keys(prompt).await.unwrap();
        d.type_line("zzz").await.unwrap();
    });
    let took = start.elapsed();
    check(&d);
    took
}

/// Panics unless `what` pushed its sheet: a rejected command is fast, not a pass.
fn pushed(d: &Driver, what: &str) {
    assert_eq!(d.depth(), 2, "{what} pushed no sheet: the command failed");
}

fn main() {
    // `cargo bench` adds `--bench`; the runner calls the binary without it.
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--bench").collect();
    let [step, csv] = args.as_slice() else {
        eprintln!("usage: big <step> <csv>; steps: {}", STEPS.join(" "));
        std::process::exit(2);
    };
    if !STEPS.contains(&step.as_str()) {
        eprintln!("big: unknown step {step:?}; steps: {}", STEPS.join(" "));
        std::process::exit(2);
    }
    let rt = Runtime::new().unwrap();
    let took = run(&rt, step, Path::new(csv));
    println!("{}", took.as_millis());
    // The load into memory may still run after `first_screen`: don't wait for it.
    std::process::exit(0);
}
