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

No open item. The big-file gate limits were set on 2026-12-19 (S-82).

### Public alpha

Required:

- [ ] S-16 — rest of the Lua data API (`vd.frame`, pop sheet, sandbox) with `since`/`deprecate` versioning [spec?]

Candidates (a later design decides):

- [x] S-104 — web demo: every workflow recording runs live in the browser ([web](subsystems/web.md))
- [ ] S-104 — offer the Polars patch upstream, so that `web/polars.patch` can go away
- [x] S-24 R5 — release binaries: a `v*` tag builds five targets and publishes them as a GitHub prerelease ([perf](subsystems/perf.md))

## Post-alpha

- [ ] S-69 — VisiData v3.x features: IP types
- [ ] S-70 — fake data: fake test text, `docs/fixtures/demo.csv`
- [ ] S-71 — charts: job progress bar
- [ ] S-81 — property coverage: B edit, JSONL/SQLite inputs; C VisiData as oracle (nightly)
- [ ] Binary size: measure Polars feature trims ([audit](research/binary-size-crate-audit.md) §7)
- [ ] S-87 — one pivot engine for `:pivot`, `W` and the Lua pivot, with several values and aggregators [spec?]
- [ ] S-93 — out-of-core inventory: columnar cache for a CSV over 1 GiB, cap from free memory, streaming collect for `I`, tempfile readers [proposed]
- [ ] S-95 — agent socket: `--listen`, JSON-RPC `exec`/`state`/`rows`, `:ask` to a waiting agent [proposed]
- [ ] S-60 — out-of-core pivot on the Polars streaming engine; blocked on a Rust `polars` release after `py-2.1.0` (the bump plan in `perf.md` also re-measures the CSV load and checks for a native GeoJSON reader)
- [ ] S-74 — mutation testing with `cargo-mutants`: per-module recipe, nightly CI — deferred 2026-12-06
- [ ] CSV dates with fractions or a zone: go back to the Polars CSV date parser once it parses `%.f` on its fast path (`scan_csv` ponytail)
- [ ] ISO dates on load: decide after the Polars bump whether ISO columns stay text until `@`, as in VisiData. Text skips the date parse (about 1.0 s of the 10M-row load, 2026-12-19); charts, date formats and time windows would need `@` first, and goldens and `vd_replay` would change [spec?]

### Parity with VisiData 3.5.1 (decision 15)

Gaps, sizes and reasons: [parity report](research/2026-12-22-visidata-parity.md) §4 and §5.

- [x] S-98 — text data options: `encoding`, `null_value`, CSV quoting, stdin options ([readers](subsystems/readers.md))
- [ ] Batch mode fails a save that takes over 120 s (`driver::SETTLE`) and leaves a partial file
- [x] S-100 — savers: eight text formats, `xlsx`, `sqlite`, `zip`, compressed saves, several sheets in one file, save options, the `psv` reader, and quotes in a TSV as text ([readers](subsystems/readers.md))
- [x] S-101 — row, column, sheet-stack and special-sheet commands, `sysedit-selected` and memos: report §4.3 and §4.4 ([keys](subsystems/keys.md), [analysis](subsystems/analysis.md), [core](subsystems/core.md), [readers](subsystems/readers.md))
- [ ] Slide rows, and the commit of a rename or delete on a directory sheet (left out of S-101) [spec?]
- [x] S-102 — plot commands: cursor steps, axis ranges, source rows in view, reference lines, hidden series, `plot_colors`; report §4.5 ([display](subsystems/display.md))
- [x] S-103 — command log sheet and replay of VisiData logs, no `.vdj` save (decision 16) ([core](subsystems/core.md))
- [ ] Delete the sheet-level driver `tests/vd_replay.rs` once the app test also passes `append` (slide rows) and `issue3103` (S-103)
- [x] S-99 — shell column: `z;`, a column from a command per row; the way out of SQL (decision 18) ([analysis](subsystems/analysis.md))
- [ ] `:addcol-pipe`: one process for a whole column, if `z;` is too slow on big sheets (S-99) [spec?]
- [ ] Missing formats: a Polars reader where Polars has one, else a Lua loader (decision 17) [spec?]
- [ ] HTTP reader [spec?]
- [ ] Types, themes, menus, mouse [spec?]
- [ ] Replay corpus: move `visidata_rev` to v3.5.1, regenerate the triage, accept the `diff` join in the driver

Each item below waits for the trigger named in it.

- S-25 P6 options subset; S-25 P7 cheap formats (each a yes/no against [direction](direction.md) §7).
- S-36 F named views: when someone asks to switch views of one sheet.
- S-37 P1–P3 (GUI): once a GUI is decided.
- `rust-toolchain.toml`: only when a nightly is needed.
