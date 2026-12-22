//! Helpers that `benches/app.rs` (S-62) and `benches/big.rs` (S-83) share.
//! A folder module, so Cargo does not take it for a bench target.

use std::path::Path;
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use visidata_rs::app::driver::Driver;

pub const WIDTH: u16 = 200;
pub const HEIGHT: u16 = 50;

/// A driver on `path` after the `setup` keys, once the app is idle.
pub fn open(rt: &Runtime, path: &Path, setup: &str) -> Driver {
    rt.block_on(async {
        let mut d = Driver::open(path.as_os_str(), WIDTH, HEIGHT).await.unwrap();
        d.keys(setup).await.unwrap();
        check(&d);
        d
    })
}

/// Panics if a command on `d` failed: a rejected command is fast, not a pass.
pub fn check(d: &Driver) {
    assert_eq!(d.error(), None, "a command failed");
}

/// Time the keys `ks`, until the app is idle again.
pub fn timed(rt: &Runtime, d: &mut Driver, ks: &str) -> Duration {
    let start = Instant::now();
    rt.block_on(d.keys(ks)).unwrap();
    let took = start.elapsed();
    check(d);
    took
}
