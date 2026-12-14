# Tasks

Open work only. Done work leaves this file: git history keeps it, and the
subsystem docs in [`subsystems/`](subsystems/) describe what shipped.
`[spec?]` means a spec must land before the work starts (see [`specs/`](specs/)).
What the binary supports today: the [user guide](index.html).

Known limits and spec/code mismatches are listed under `## Open` in each
subsystem doc. They are not repeated here.

## Alpha

- [ ] S-82 — alpha finish line: daily-driver gate (workflow corpus, big-file bench) and the public-alpha list — proposed, second review round open
- [ ] S-85 — chart and reshape argument grammar: `by=` lists, `top=`, multi-index `:pivot` — draft, revised after review 2026-12-14
- [ ] S-86 — live previews for chart and reshape commands; depends on S-85 [spec?]

## Open

- [ ] S-68 — VisiData default keys still unbound: `v` `zv` `gzv` multi-line rows
- [ ] S-69 — VisiData v3.x features: IP types
- [ ] S-70 — fake data: fake test text, `docs/fixtures/demo.csv`
- [ ] S-71 — charts: job progress bar
- [ ] S-81 — property coverage: B edit, JSONL/SQLite inputs; C VisiData as oracle (nightly)
- [ ] S-24 R5 — release binaries: `release.yml` builds five targets, runs each headless, and attaches archives on a `v*` tag; first run pending
- [ ] Binary size: measure Polars feature trims ([audit](research/binary-size-crate-audit.md) §7)
- [ ] `disp_scroll_context` option: rows kept visible above and below the cursor (vim `scrolloff`, VisiData option) [spec?]
- [ ] S-64 — leader profile: `vd.option("leader", "true")`, a `<Space>` tree by noun then verb — design 2026-12-14, waits for review
- [ ] S-60 — out-of-core pivot on the Polars streaming engine; blocked on a Rust `polars` release after `py-2.1.0`
- [ ] S-74 — mutation testing with `cargo-mutants`: per-module recipe, nightly CI — deferred 2026-12-06

## Later

Each item waits for the trigger named in it.

- S-16 (rest of the S-10 Lua API, with `since`/`deprecate` versioning): when a Lua user asks.
- S-25 P6 options subset; S-25 P7 cheap formats (each a yes/no against [direction](direction.md) §7).
- S-21 C0 → C: Python expression subset.
- S-36 F named views: when someone asks to switch views of one sheet.
- S-37 P1–P3 (GUI): once a GUI is decided.
- `rust-toolchain.toml`: only when a nightly is needed.
- S-87 (one pivot engine for `:pivot`, `W` and the Lua pivot, with several values and aggregators): after S-85.
