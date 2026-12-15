# Tasks

Open work only. Done work leaves this file: git history keeps it, and the
subsystem docs in [`subsystems/`](subsystems/) describe what shipped.
`[spec?]` means a spec must land before the work starts (see [`specs/`](specs/)).
What the binary supports today: the [user guide](index.html).

Known limits and spec/code mismatches are listed under `## Open` in each
subsystem doc. They are not repeated here.

## Alpha (S-82)

A feature joins the daily-driver alpha only if a corpus workflow needs it.
Every new spec has a `Scope:` line ([S-82](specs/S-82-alpha-finish-line.md) §4).

### Daily-driver

- [ ] Big-file gate: set each limit from the 2026-12-15 results, in a dated S-82 entry (G1–G4 pass at the starting limits)
- [ ] Corpus test: `corpus_errors` and its tests in `src/app/golden.rs` (S-82 Phase 2, item 8)
- [ ] S-84 — finance fixtures: Treasury yields, OpenML quotes if licensed, synthetic prices [spec?]
- [ ] W-01 `docs-wf-returns` — daily return per ticker
- [ ] W-02 `docs-wf-volatility` — rolling standard deviation of returns per ticker
- [ ] W-03 `docs-wf-drawdown` — running maximum of close per ticker; needs a running-max aggregator [spec?]
- [ ] W-04 `docs-wf-var` — 5th percentile of returns; needs a `p5` aggregator [spec?]
- [ ] W-05 `docs-wf-corr` — correlation matrix of returns; needs an exportable `:corr` [spec?]
- [ ] W-06 `docs-wf-beta` — covariance with `INDEX` over its variance; needs covariance [spec?]
- [ ] W-07 `docs-wf-yields` — daily changes and rolling volatility per Treasury maturity
- [ ] Corpus freeze: each of W-01 to W-07 has a corpus case or a recorded drop; the date goes in S-82 "Corpus"

### Public alpha

Required:

- [ ] S-16 — rest of the Lua data API (`vd.frame`, pop sheet, sandbox) with `since`/`deprecate` versioning [spec?]
- [ ] S-86 — live previews for chart and reshape commands [spec?]

Candidates (a later design decides):

- [ ] S-24 R5 — release binaries: `release.yml` builds five targets, runs each headless, and attaches archives on a `v*` tag; first run pending
- [ ] A benchmark against VisiData (needs a batch mode, S-82 Open Questions)
- [ ] No unexplained replay quarantine
- [ ] README for the new positioning, after the benchmark numbers exist

## Post-alpha

- [ ] S-68 — VisiData default keys still unbound: `v` `zv` `gzv` multi-line rows
- [ ] S-69 — VisiData v3.x features: IP types
- [ ] S-70 — fake data: fake test text, `docs/fixtures/demo.csv`
- [ ] S-71 — charts: job progress bar
- [ ] S-81 — property coverage: B edit, JSONL/SQLite inputs; C VisiData as oracle (nightly)
- [ ] Binary size: measure Polars feature trims ([audit](research/binary-size-crate-audit.md) §7)
- [ ] `disp_scroll_context` option: rows kept visible above and below the cursor (vim `scrolloff`, VisiData option) [spec?]
- [ ] S-87 — one pivot engine for `:pivot`, `W` and the Lua pivot, with several values and aggregators [spec?]
- [ ] S-60 — out-of-core pivot on the Polars streaming engine; blocked on a Rust `polars` release after `py-2.1.0`
- [ ] S-74 — mutation testing with `cargo-mutants`: per-module recipe, nightly CI — deferred 2026-12-06

Each item below waits for the trigger named in it.

- S-25 P6 options subset; S-25 P7 cheap formats (each a yes/no against [direction](direction.md) §7).
- S-21 C0 → C: Python expression subset.
- S-36 F named views: when someone asks to switch views of one sheet.
- S-37 P1–P3 (GUI): once a GUI is decided.
- `rust-toolchain.toml`: only when a nightly is needed.
