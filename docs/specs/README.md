# Specs

One spec per subsystem. Written just-in-time *before* the matching phase starts, not up front — specs rot, late-bind to reality.

File naming: `S-NN-slug.md`.

| ID | Title | Phase | Status |
|---|---|---|---|
| S-00 | Direction & scope | — | approved → see `../direction.md` |
| S-01 | Core data model: Sheet, Column, DataFrame binding | 0 | **shipped** → [`S-01-core-data-model.md`](S-01-core-data-model.md) |
| S-02 | Ratatui app loop & Model/Update/View shape | 0 | **shipped** → [`S-02-app-loop.md`](S-02-app-loop.md) |
| S-03 | Reader interface | 0 | **shipped + extended** (JSON arrays, Parquet directories, multi-part xlsx/sqlite + `file:part`, gzip; Lua loaders via `plugins::open`) → [`S-03-reader-interface.md`](S-03-reader-interface.md) |
| S-04 | Keybinding model & prefix maps | 0 | **shipped** (Lua `vd.bind()` instead of planned TOML; default-key policy S-26 §0) → [`S-04-keybindings.md`](S-04-keybindings.md) |
| S-05 | Type-system adapter over Polars dtypes | 1 | cut (superseded by S-13 #3 Type coercion chunk; shipped as `TypeCast*` Actions) |
| S-06 | Ex-line grammar | 1 | **shipped as ad-hoc parser** in `src/exline.rs` — no formal grammar spec; commands (list in `exline::parse`) incl. `:derive`/`:sql`/`:join`; quote-aware args |
| S-07 | Pivot / melt UX + LazyFrame construction | 2 | shipped — `:pivot` / `:unpivot` / `W` (Lua aggregators run in the background); live preview while typing `:pivot` |
| S-08 | Plan panel: display, optimize, export | 2 | **shipped** — `:plan` / sidebar plan page (`b`, `<C-g>`) shows the optimized plan; `:export` writes Polars `.py` / DuckDB `.sql` |
| S-09 | mlua plugin system: shapes, sandbox, errors | 3 | **keymap, loader, aggregator, renderer shapes + hot-reload shipped** → [`S-09-plugin-system.md`](S-09-plugin-system.md) |
| S-10 | Lua API surface + versioning (`since` / `deprecate`) | 3 | shipped (bind functions, `vd.sheet`, `vd.toast`, `vd.push_sheet`, `vd.command`, `vd.option`, `vd.on`, `vd.exec`, styled renderers); `vd.api_version` removed until beta; `since`/`deprecate` registry + `vd.frame` not started → [`S-10-lua-api.md`](S-10-lua-api.md) |
| S-11 | Streaming source abstraction | 4 | `trait Source` landed as S-39 B (2026-11-26): `:tail` of CSV/JSONL and Lua `poll`; Parquet dirs and gzip still reopen |
| S-12 | Frame diff | 5 | **shipped** — `:diff` and `D` (prompt; key columns as keys) |
| S-13 | Tier 1 feature target (daily-driver parity for upstream golden corpus) | 1.5 | **closed** (iter 14 — honest classification replaced the "~160 PASS" target) → [`S-13-tier1-feature-target.md`](S-13-tier1-feature-target.md) |
| S-14 | Golden corpus replay harness | 1.5 | **landed and stable** (`MIN_PASS` 102 since S-53, pr2400 quarantined; ceiling 194; triage mode + honest quarantine since S-25 P0; `.vdx` scripts since 2026-11-07). its driver-only ops are now also in the binary (`:join`, `:uniform`, `:setcol`, `W`, `g"`, `,`) → [`S-14-corpus-replay-harness.md`](S-14-corpus-replay-harness.md) |
| S-15 | **Feature inventory** — what the binary actually ships, plus what it doesn't (§10 cut, §10.1 not yet) | cross-cutting | **landed 2026-10-16**, updated per shipped feature → [`S-15-feature-inventory.md`](S-15-feature-inventory.md) |
| S-18 | Cell/row editing + clipboard (Day-1 must-have) | — | **shipped 2026-11-09** (A–G) → [`S-18-editing-clipboard.md`](S-18-editing-clipboard.md) |
| S-19 | Macros | — | **shipped 2026-11-10** → [`S-19-macros.md`](S-19-macros.md) |
| S-20 | Undo tree | — | **shipped 2026-11-09** → [`S-20-undo-tree.md`](S-20-undo-tree.md) |
| S-21 | Expression columns + selection (`=`, `g=`, `z/`, `:select`), Python subset gated | — | **A, B shipped 2026-11-08**; C (Python subset) evidence-gated → [`S-21-expressions.md`](S-21-expressions.md) |
| S-22 | Nested data: expand structs `(`, unfurl lists `zM` | — | **shipped 2026-11-09** (A/B/C: expand/contract, unfurl sheet, `:type json`) → [`S-22-nested-data.md`](S-22-nested-data.md) |
| S-23 | Layout: sidebar, split panes, plots | — | **A shipped 2026-11-08, B and C1–C4 2026-11-10** (C5 only if asked) → [`S-23-layout-sidebar-splits-plots.md`](S-23-layout-sidebar-splits-plots.md) |
| S-24 | Hardening: module layout, window invariants, typed readers, release binaries | — | **R1–R4 shipped**; R5 release binaries evidence-gated → [`S-24-hardening-refactor.md`](S-24-hardening-refactor.md) |
| S-25 | Corpus coverage plan (29 → ~90 PASS), columns sheet, column aggregators | 1.5 | **P0–P4 done 2026-11-09** (replay PASS=50 then; P5 rides other specs, P6/P7 evidence-gated) → [`S-25-corpus-coverage.md`](S-25-corpus-coverage.md) |
| S-26 | Vim grammar (ranges, visual, opt-in vim profile) + TUI conventions | — | **shipped 2026-11-10** → [`S-26-vim-grammar-tui-conventions.md`](S-26-vim-grammar-tui-conventions.md) |
| S-27 | Conditional formatting (`:color`, `:scale`, data bars, Lua styles) | — | **shipped 2026-11-10** (A, B, C) → [`S-27-conditional-formatting.md`](S-27-conditional-formatting.md) |
| S-28 | `:s` substitute on a column, search-hit sheet | — | **shipped 2026-11-10** (A, B) → [`S-28-substitute-search-hits.md`](S-28-substitute-search-hits.md) |
| S-29 | Sessions (ex-script `.vdrs`), Lua event hooks (`vd.on`, `vd.exec`) | — | **shipped 2026-11-10** (A–D) → [`S-29-sessions-lua-hooks.md`](S-29-sessions-lua-hooks.md) |
| S-30 | Live derived sheets (`:refresh`, `:link`), cell notes, selection stats | — | **shipped 2026-11-10** (A, B, C) → [`S-30-linked-sheets-notes-selection-stats.md`](S-30-linked-sheets-notes-selection-stats.md) |
| S-31 | Column builders (`za` `i` `gi` `f` `;`), inherited column attributes | — | **shipped 2026-11-12** → [`S-31-column-builders-inherited-attrs.md`](S-31-column-builders-inherited-attrs.md) |
| S-32 | Float precision (`Alt++` / `Alt+-`, `disp_float_fmt`) | — | **shipped 2026-11-12** → [`S-32-float-precision.md`](S-32-float-precision.md) |
| S-33 | Edits that scan run in the background (was S-24 R6) | — | **shipped 2026-11-13** → [`S-33-background-edits.md`](S-33-background-edits.md) |
| S-34 | Column order: `H` `L` `gH` `gL`, sorting the columns sheet | S-25 P3, S-31 | **shipped 2026-11-12** → [`S-34-column-order.md`](S-34-column-order.md) |
| S-35 | New columns at the cursor, `W` with aggregators, numeric binning, `fmtstr` | S-34 | **shipped 2026-11-13** → [`S-35-columns-pivot-binning.md`](S-35-columns-pivot-binning.md) |
| S-36 | Excel gaps: number formats, macros sheet `gm`, totals footer, `:lookup`, `:validate`, named views | S-35 C2, S-19, S-25 P4 | **A–E shipped 2026-11-15**, F (named views) evidence-gated → [`S-36-excel-gaps.md`](S-36-excel-gaps.md) |
| S-37 | Native GUI (egui): options registry + `O`, command catalog, core/frontend split, toolbar, settings, plots | S-36 B | **P0 shipped** (P0c/P0d 2026-11-15, P0a/P0b 2026-11-25); P1+ gated on a GUI decision → [`S-37-native-gui.md`](S-37-native-gui.md) |
| S-38 | `:set` data options, copies keep widths, `@` keeps the time, xlsx colour columns | S-35 C1/C2, S-31 | **A–C shipped 2026-11-14**, D 2026-11-27 → [`S-38-set-widths-dates-xlsx.md`](S-38-set-widths-dates-xlsx.md) |
| S-39 | Sources that aren't files: Lua loaders return rows, then `trait Source` | S-10, S-18 B | **A shipped 2026-11-15, B 2026-11-26** → [`S-39-sources.md`](S-39-sources.md) |
| S-40 | Lua config: `vd.augroup` + event options, project `.vdrs.lua` (trust, merge), multi-sheet loaders by name, Lua status line / title bar, Lua sidebar pages | S-29, S-39 A, S-37 P0c | **shipped 2026-11-15** (A–G) → [`S-40-lua-config-extensions.md`](S-40-lua-config-extensions.md) |
| S-41 | VisiData commands the replay corpus is blocked on: regex select over columns, select-to-next-selected, search-keys, freeze-col, addcol-incr-key, describe select-cell | S-25 P0 | **shipped 2026-11-15** (A–C, E, F; D deferred) → [`S-41-replay-parity-commands.md`](S-41-replay-parity-commands.md) |
| S-42 | Readers and aggregators the replay corpus is blocked on: JSONL comments, fixed width, usv, lsv, jsonla, yaml, toml, html, zip; percentile aggregators, `unfurl_empty` | S-03, S-25 P4 | **shipped 2026-11-16** (A–D) → [`S-42-readers-aggregators.md`](S-42-readers-aggregators.md) |
| S-43 | `header` option, `z^` `g^` `gz^` rename columns from rows | S-03, S-42 B | **shipped 2026-11-16** → [`S-43-header-option.md`](S-43-header-option.md) |
| S-44 | JSON Lines error rows (`#ERR`) | S-42 A | **shipped 2026-11-16** → [`S-44-error-rows.md`](S-44-error-rows.md) |
| S-45 | Edits on derived sheets, join write-back | S-18, S-30 A | **shipped 2026-11-16** → [`S-45-derived-edits.md`](S-45-derived-edits.md) |
| S-46 | More VisiData commands (`'`, `gF`, `z<CR>`, …) | S-25, S-34, S-35 | **A shipped 2026-11-16, B shipped 2026-11-23** → [`S-46-more-commands.md`](S-46-more-commands.md) |
| S-47 | Local replay corpus (`tests/vd_local`) | S-14 | **shipped 2026-11-16** → [`S-47-local-replay-corpus.md`](S-47-local-replay-corpus.md) |
| S-48 | Option `csv_skipinitialspace` | S-43, S-47 | **shipped 2026-11-16** → [`S-48-csv-skipinitialspace.md`](S-48-csv-skipinitialspace.md) |
| S-49 | CSV blank lines; nested cells save as JSON | S-47 | **shipped 2026-11-16** → [`S-49-csv-blank-lines-nested-save.md`](S-49-csv-blank-lines-nested-save.md) |
| S-50 | VisiData default keys: `o` `Ctrl+S` `&` `M` `{` `}` `<` `>` `z<` `z>` `c` `g[` `g]` | S-26 | **shipped 2026-11-16** → [`S-50-visidata-default-keys.md`](S-50-visidata-default-keys.md) |
| S-51 | `T` transpose, `gF` freq-keys, `zEnter` open-cell, `g&` join-all | S-50 | **shipped 2026-11-17** → [`S-51-transpose-freqkeys-opencell-joinall.md`](S-51-transpose-freqkeys-opencell-joinall.md) |
| S-52 | One freq derivation for `F` and `gF` | S-51 | **shipped 2026-11-17** → [`S-52-one-freq-derivation.md`](S-52-one-freq-derivation.md) |
| S-53 | Replay blockers (keyed columns sheet, rename onto hidden), XML and msgpack readers, list expansion | S-52 | **shipped 2026-11-19** → [`S-53-replay-blockers-xml-msgpack.md`](S-53-replay-blockers-xml-msgpack.md) |
| S-54 | Title bar crumbs, VisiData status line (last command on the right), `ctx.last` | S-40 D | **shipped 2026-11-19** → [`S-54-bars.md`](S-54-bars.md) |
| S-55 | Generated golden cases: proptest tables and ex scripts against the export, session and metamorphic oracles | S-08, S-29 C | **shipped 2026-11-22** → [`S-55-generated-golden-cases.md`](S-55-generated-golden-cases.md) |
| S-56 | Metamorphic relations: two vdrs code paths to one answer, on S-55 tables | S-55 | **shipped 2026-11-22** → [`S-56-metamorphic-relations.md`](S-56-metamorphic-relations.md) |
| S-57 | Ex round trip and layout properties (proptest) | S-19, S-29 C | **shipped 2026-11-22** → [`S-57-ex-roundtrip-layout-properties.md`](S-57-ex-roundtrip-layout-properties.md) |
| S-58 | Undo model and random-walk property | S-20, S-55 | **shipped 2026-11-22** → [`S-58-undo-model-and-walks.md`](S-58-undo-model-and-walks.md) |
| S-59 | Bar layout: `vd.titlebar(false)`, both built-in bars in every `ctx`, `disp_header_rule` | S-40 D, S-54 | **shipped 2026-11-24** → [`S-59-bar-layout.md`](S-59-bar-layout.md) |
| S-61 | Column widths: `g_`, `z_`, `gz_`, `z-`, full width capped at the screen | S-38 B, S-57 | **shipped 2026-11-26** → [`S-61-column-widths.md`](S-61-column-widths.md) |
| S-62 | Performance baseline: app benches on 1M rows, bench data, `just profile` | S-01, S-02 | **shipped 2026-11-29** → [`S-62-perf-baseline.md`](S-62-perf-baseline.md) |
| S-63 | Hints, completion, prompt previews: grouped which-key, hint line, did-you-mean, argument completion, live previews | S-04, S-37 P0d | **shipped 2026-11-30** → [`S-63-hints-completion-previews.md`](S-63-hints-completion-previews.md) |
| S-66 | One description per prompt and command: completion, help line, preview, history; Lua `vd.command` options | S-63, S-18 D6 | **shipped 2026-12-03** → [`S-66-prompt-help.md`](S-66-prompt-help.md) |
| S-65 | Command line options (`--name value`, `+col:row`, piped stdin, `-N`, `-c`), 13 more options, options sheet `Enter`/`d`/toggle | S-37 P0c, S-18 D6 | **§2, §3.1 built 2026-12-04, merged 2026-12-08**; open: §3.2 display options, §4 options sheet → [`S-65-cli-options.md`](S-65-cli-options.md) |
| S-64 | Leader profile (`<Space>` menu of plain letters) and tidy vdrs-own default chords | S-04, S-26, S-63 | draft → [`S-64-leader-profile.md`](S-64-leader-profile.md) |
| S-67 | Compression (zst, bz2, xz), tar archives, directory sheet, S3, Postgres | S-42 D, S-09, S-39 B, S-65 | **built 2026-12-04**, servers tested by S-72 → [`S-67-remote-archives-directory.md`](S-67-remote-archives-directory.md) |
| S-68 | VisiData default keys vdrs leaves unbound: `zr`, `z[`, `g,`, `gt`, `w`, `z%`, `zF`, `Ctrl+P`, `Ctrl+T`, `v` multi-line rows | S-04, S-26, S-65 | **mostly built 2026-12-05**, `w` built in S-77; open: `zZ`, `v`, `zv`, `gzv` → [`S-68-missing-visidata-keys.md`](S-68-missing-visidata-keys.md) |
| S-69 | VisiData v3.x features: `zU` redo-input, `name=expr`, search highlight, decimal, URL and IP types, sparkline, color from column, `setcol-fake` | S-27, S-36 B, S-65, S-66 | **partly built 2026-12-05**; §7 open → [`S-69-visidata-v3-features.md`](S-69-visidata-v3-features.md) |
| S-70 | Fake data: `fake` crate behind a feature, `setcol-fake`, `:fake-mask`, `vd.fake`, test and demo data | S-69, S-16, S-57 | **partly built 2026-12-05** → [`S-70-fake-data.md`](S-70-fake-data.md) |
| S-71 | Charts: `:line`, `:map lon lat [group]`, `:bar label value…`, progress bar for jobs | S-23 C, S-68 | **§2–§4 shipped 2026-12-04**, §5 open → [`S-71-charts.md`](S-71-charts.md) |
| S-72 | Server tests: `just test-servers` (Postgres, RustFS in Docker), VisiData's `postgres://h/db/table` and `postgres_schema`, its `-pg` replay cases | S-67, S-26 | **built 2026-12-06** → [`S-72-server-tests.md`](S-72-server-tests.md) |
| S-73 | Replay: VisiData's Python expression payloads as SQL (`PY_SQL` in `vd_replay`) | S-21, S-26 | **built 2026-12-06** → [`S-73-replay-expressions-as-sql.md`](S-73-replay-expressions-as-sql.md) |
| S-74 | Mutation testing: `cargo-mutants` per module, nightly CI | S-57 | **deferred 2026-12-06** → [`S-74-mutation-testing.md`](S-74-mutation-testing.md) |
| S-76 | Statistics: `skew`, `kurtosis`, `outliers` aggregators, `describe_aggrs`, `:corr`, `:qq` | S-25, S-23 C, S-27 B | **built 2026-12-07** → [`S-76-statistics.md`](S-76-statistics.md) |
| S-77 | Bins, windows, running totals, plot groups: `:bin`, `w`, `cumsum`/`delta`, `by=`; `:hist` removed | S-35 C1, S-46 B4, S-23 C, S-71 | **built 2026-12-08** → [`S-77-bins-windows-groups.md`](S-77-bins-windows-groups.md) |
| S-80 | Generated reference tables in the guide: key list, vim table, Ex table from the Rust sources | S-15, S-26 D, S-68 | **phases 1–2 built 2026-12-10** → [`S-80-generated-reference-tables.md`](S-80-generated-reference-tables.md) |
| S-81 | Property coverage: unit oracles (keys, line editor, number formats vs Python and DuckDB, SQL rewrites, ex round trip), generator vocabulary, VisiData as oracle | S-55, S-56, S-57, S-14 | **A shipped 2026-12-09**; B steps on one table shipped 2026-12-10; B inputs, C draft → [`S-81-property-coverage.md`](S-81-property-coverage.md) |
| S-79 | Nightly CI: server tests, bench smoke run with a memory cap, timings, release build | S-62, S-72 | **draft 2026-12-08** → [`S-79-nightly-ci.md`](S-79-nightly-ci.md) |
| S-78 | `Ctrl+O` sysedit-cell; `gI` on the sheets list describes the selected sheets | S-18 C, S-68 | **built 2026-12-08** → [`S-78-sysedit-describe-selected.md`](S-78-sysedit-describe-selected.md) |
| S-75 | Key columns pinned and marked, archive members through Lua loaders, text files, row view, plot grid, data bars from 0 | S-27 B, S-40 C, S-42 D, S-71 | **built 2026-12-07** → [`S-75-user-feedback-gaps.md`](S-75-user-feedback-gaps.md) |
| S-60 | Out-of-core pivot on the Polars streaming engine | S-01 | **blocked** on a Rust `polars` release with the 2.1/2.2 engine → [`S-60-out-of-core-pivot.md`](S-60-out-of-core-pivot.md) |

**Not drafted yet** (draft only when the work starts):

| ID | Title | Phase | Trigger |
|---|---|---|---|
| S-16 | Rest of the Lua data/app API (`vd.frame`, pop sheet, sandbox) + `since`/`deprecate` registry | 3 | first plugin that needs data access from Lua (`vd.toast`, `vd.sheet`, function bindings, `vd.push_sheet` shipped 2026-11-05) |
| S-17 | Pivot setup sheet (beyond the `:pivot` live preview shipped 2026-11-05) | 2 | the preview proves too little |

Writing order constraint: don't draft S-05+ until the matching phase actually starts — reality edits specs for free when written late. S-13/S-14 drafted post-Phase 0 to pin Tier 1 scope + test strategy. S-15 drafted post-Phase 1.5 as the authoritative "what's shipped" reference — update it when a user-visible surface changes.
