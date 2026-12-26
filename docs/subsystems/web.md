# Web demo

Each recording on `docs/workflows.html` has a "Try it" button. It replaces the
recorded screen with vdrs itself, compiled to WebAssembly. The reader runs the
recorded steps, or types other keys. This doc covers the build, the exports, the
page and the publishing.

Source spec: S-104.

## Build (S-104)

- The target is `wasm32-unknown-emscripten`. Emscripten gives a C library (Lua,
  SQLite), a file system in memory and unwinding.
- `web/` is a separate Cargo workspace with its own lock file. It holds the
  exports, the Polars patch and `build.sh`. The main crate forbids `unsafe`
  code, and the exports need it.
- `just web-build` writes `target/web/demo`: `vdrs.js` and `vdrs.wasm`. It needs
  `emcc` on PATH and the Rust target. `.github/actions/emsdk` pins the emsdk version.
- The browser has one thread. GitHub Pages cannot send the headers that
  `SharedArrayBuffer` needs. So the demo has no Polars streaming engine.

### Polars patch

Two Polars crates request Tokio features that Tokio rejects on this target:

| Crate | Change |
|---|---|
| `polars-core` | Tokio features `net` and `rt-multi-thread` become `rt` |
| `polars-async` | The same, and a runtime with one thread |

`web/build.sh` downloads the published crates, checks their SHA-256 sums and
applies `web/polars.patch`. `web/Cargo.toml` points `[patch.crates-io]` at the
result, `web/vendor/`. There is no fork, and the native build does not use the
patch.

When vdrs moves to a new Polars version:

1. Set the version and the two sums in `web/build.sh`. `Cargo.lock` has the sums.
2. Run `cargo update` in `web/` for the crates that changed.
3. If the patch does not apply, make it again.
4. Run `just web-build` and `just web-check`.

### Main crate

The code selects by `target_os = "emscripten"`, not by a feature. So the native
build never takes that path.

- `Cargo.toml` adds the Polars file formats to the `polars` crate for native
  targets only. These features turn on the streaming engine. The web build takes
  the same formats from `polars-io` and `polars-lazy`.
- `src/reader/scan.rs` owns how a file becomes a `LazyFrame`. Native: a lazy
  scan. Web: a read into memory.
- `off_thread` in `src/app/jobs.rs` runs a background job in place on the web.
  The screen freezes for that time.
- The terminal code (`src/app/term.rs`, `crossterm`) is native only.

## Exports (S-104)

`web/src/main.rs` wraps `app::driver::Driver`, which the benches and the
scenario tests use too. Each function returns the screen as the HTML of the
guide's recordings (`src/app/screen_html.rs`).

| Function | Does |
|---|---|
| `demo_open(path, rows)` | Open a file on a new screen of 100 columns; drop the old app |
| `demo_keys(keys)` | Press key tokens, separated by spaces |
| `demo_type(text)` | Type text into the open prompt |

The reply is an empty string after vdrs quit, and `!` with a message after an
error.

## Page (S-104)

- The golden test writes the script of each step (`data-script`) and the files a
  recording reads (`data-files`) into the page. So the demo runs the tested steps.
- `docs/demo.js` runs on the page. `docs/demo-worker.js` runs in one Web Worker
  that all recordings share. The browser downloads the demo after the first click.
- The step buttons of the recording also move the live screen. Each jump opens the
  file again and replays the steps up to it. So the result does not depend on the
  keys that the reader typed.
- The buttons appear only if `demo/vdrs.wasm` exists next to the page.
- The live screen gets every key except `Shift-Tab`, which leaves it, and keys
  with Meta. The browser keeps some keys for itself, such as `Ctrl-W`.
- If the app crashes, the page shows the error. The next step starts a new worker.

## Checks (S-104)

- `just web-compiles` runs `cargo check` for the target. The `ci` workflow runs it on each push and pull request.
- `just web-check` replays each recording in Node through `docs/demo-worker.js` and
  compares each screen with the page.
- To see the page with the demo, run `just web-site`, then
  `python3 -m http.server -d target/web/site`.

## Publishing (S-104)

`.github/workflows/pages.yml` builds the demo, runs `just web-check` and publishes
`docs/` with `demo/` in it. Git does not hold the build. The workflow caches the
build under a hash of its sources, so a change to the docs alone publishes fast.
The repository setting "Pages > Source" must be "GitHub Actions".

## Open

- No Lua config, no upload of files, no saved state and no mouse in the demo.
- A command that starts a program (`!`, `$EDITOR`, the clipboard) fails there.
