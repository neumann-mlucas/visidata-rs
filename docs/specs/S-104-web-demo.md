# S-104: Web demo

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-24
* **Scope:** public alpha, documentation only

--------------------------------------------------------------------------------

## Overview

Each recording on `docs/workflows.html` gets a "Try it" button. The button
replaces the recorded screen with a live vdrs that runs in the browser. The
reader runs the recorded steps one by one, or types other keys.

The live vdrs is the real app, compiled to WebAssembly. It is not a copy of
the app in JavaScript.

## The Problem

* The reader can only watch the workflows. To try a key, the reader must
  install vdrs and clone the repository for the fixtures.
* A recording shows one path. The reader cannot ask "what if I press this?"

## Goals

* A reader tries every workflow with no install.
* The page loads as fast as before. The browser downloads the demo only after
  a click.
* The demo cannot differ from the app: a check replays every recording in the
  WebAssembly build and compares each screen.
* The native binary keeps its behavior and its speed.

## Non-goals

* A full web version of vdrs: no upload of files, no Lua config, no saved
  state, no mouse.
* Threads in the browser. GitHub Pages cannot send the headers that
  `SharedArrayBuffer` needs.
* The Polars streaming engine in the browser. It needs threads.

## 1. The build

The target is `wasm32-unknown-emscripten`. Emscripten gives a C library (Lua,
SQLite), a file system in memory and C++ style unwinding.

`web/` is a separate Cargo workspace with its own lock file. It holds the
exported functions, the Polars patch and the build script. The main crate
forbids `unsafe` code; the exports need it, so they live in `web/`.

### 1.1 Polars patch

Two Polars crates request Tokio features that Tokio rejects on this target:

| Crate | Change |
|---|---|
| `polars-core` | Tokio features `net` and `rt-multi-thread` become `rt` |
| `polars-async` | The same, and a runtime with one thread |

The repository holds the change as `web/polars.patch`. The build script
downloads the exact published crates, checks their SHA-256 sums and applies
the patch. `web/Cargo.toml` points `[patch.crates-io]` at the result. There is
no fork, and the native build does not use the patch.

When vdrs moves to a new Polars version, the patch may fail to apply. The
build script then stops with an error.

### 1.2 Main crate

The code selects by `target_os = "emscripten"`, not by a feature: a reader of
the code sees that the native build never takes that path.

* The Polars file formats are native dependencies of the `polars` crate. Its
  format features turn on the streaming engine. The web build takes the same
  formats from `polars-io` and `polars-lazy`.
* `reader/scan.rs` owns how a file becomes a `LazyFrame`. Native: a lazy scan.
  Web: a read into memory.
* A background job runs in place on the web. The screen freezes for that time.
* The terminal code (`app/term.rs`, `crossterm`) is native only.

## 2. The interface

The worker calls three functions. Each one returns the screen as the HTML that
the guide uses for its recordings.

| Function | Does |
|---|---|
| `demo_open(path, rows)` | Open a fixture on a new screen of 100 columns |
| `demo_keys(keys)` | Press key tokens, separated by spaces |
| `demo_type(text)` | Type text into the open prompt |

`demo_open` drops the app that was open. If vdrs quits, the function returns an
empty string, and the page opens the file again.

## 3. The page

* The golden test writes the script of each step into the page
  (`data-script`), and the files that a recording reads (`data-files`). The
  demo reads them there, so its steps are the tested ones.
* `docs/demo.js` runs on the page and `docs/demo-worker.js` in a Web Worker.
  All recordings share one worker.
* The page adds the buttons only if `demo/vdrs.wasm` exists. A local copy of
  the docs has no demo and shows no button.
* While the live screen has the focus, vdrs gets every key except `Shift-Tab`,
  which leaves the screen, and the keys with `Meta`. The browser keeps the
  keys that it does not let a page take, such as `Ctrl-W`.

## 4. Publishing

The WebAssembly file is about 43 MB (11 MB compressed). Git must not hold it.
A `pages` workflow builds it and publishes `docs/` with `demo/` in it.

* GitHub Pages must change from "deploy from a branch" to "GitHub Actions".
  The owner changes this setting once.
* The workflow caches the build under a hash of its sources. A change to the
  docs only publishes in a minute.

## 5. Checks

* `just web-build` builds `target/web/demo`.
* `just web-check` replays every recording of `docs/workflows.html` in Node and
  compares each screen with the page. The `pages` workflow runs it before it
  publishes.
* The native tests cover the shared code.

## Alternatives

* **A copy of the app in JavaScript:** small, but it drifts from the app.
* **A server that runs vdrs:** full speed, but it costs money and needs a
  sandbox.
* **Commit the WebAssembly file:** each release adds 43 MB to the repository.
* **Fork Polars:** a fork needs a merge for each Polars version. The patch is
  about 60 lines. If Polars accepts the change, the patch goes away.
