# Specs

A spec is a design for one feature, written before the work starts. File
naming: `S-NN-slug.md`. IDs never repeat. From S-82 on, each spec has a
`Scope:` line (S-82 §4).

When a spec ships, its content moves into the subsystem doc that owns it, and
the spec file is deleted. Shipped specs S-01 to S-81 (deleted 2026-12-12) are
at [commit 1811512](https://github.com/neumann-mlucas/visidata-rs/tree/1811512/docs/specs/archive).
Code comments cite spec IDs. Each
subsystem doc has the cited ID in a heading, so `rg S-NN docs/subsystems`
finds the current text.

## Subsystem docs (current state)

| Doc | Covers | Specs |
|---|---|---|
| [core](../subsystems/core.md) | data model, app loop, undo, jobs, derived sheets | S-01 S-02 S-20 S-30 S-33 S-45 S-52 S-91 S-101 S-103 |
| [readers](../subsystems/readers.md) | readers, sources, archives, S3, Postgres | S-03 S-11 S-39 S-42 S-43 S-44 S-48 S-49 S-53 S-67 S-98 S-100 S-101 |
| [keys](../subsystems/keys.md) | keymap, vim profile, VisiData keys, macros | S-04 S-19 S-26 S-31 S-34 S-41 S-46 S-50 S-51 S-61 S-64 S-68 S-78 S-101 S-103 |
| [prompts](../subsystems/prompts.md) | ex-line, hints, completion, CLI options, preview panel | S-06 S-28 S-63 S-65 S-66 S-86 S-103 |
| [analysis](../subsystems/analysis.md) | editing, expressions, pivot, nested data, statistics | S-07 S-12 S-18 S-21 S-22 S-35 S-36 S-69 S-70 S-76 S-77 S-85 S-88 S-89 S-90 S-94 S-99 S-101 |
| [display](../subsystems/display.md) | layout, formatting, bars, charts, GUI groundwork | S-23 S-27 S-32 S-37 S-38 S-54 S-59 S-71 S-75 S-85 S-86 S-102 |
| [lua](../subsystems/lua.md) | plugins, Lua API, sessions, config | S-09 S-10 S-16 S-29 S-40 S-97 |
| [export](../subsystems/export.md) | plan panel, Polars and DuckDB export | S-08 S-92 |
| [testing](../subsystems/testing.md) | replay, golden, properties, server tests, CI | S-13 S-14 S-25 S-47 S-55 S-56 S-57 S-58 S-72 S-73 S-74 S-79 S-80 S-81 S-84 S-103 |
| [perf](../subsystems/perf.md) | benches, memory model, hardening | S-24 S-60 S-62 S-83 S-88 |
| [web](../subsystems/web.md) | the guide's live demo: WebAssembly build, page, publishing | S-104 |

## Live specs

| ID | Title | Status |
|---|---|---|
| S-60 | [Out-of-core pivot](S-60-out-of-core-pivot.md) | blocked on a Rust `polars` release |
| S-74 | [Mutation testing](S-74-mutation-testing.md) | deferred |
| S-82 | [Alpha finish line](S-82-alpha-finish-line.md) | approved |
| S-93 | [Out-of-core inventory](S-93-out-of-core-inventory.md) | §3 (`W`), §4, §5 shipped; rest proposed |
| S-95 | [Agent socket](S-95-agent-socket.md) | proposed |
| S-105 | [Typed joins and aggregators](S-105-typed-joins-and-aggregators.md) | proposed |
| S-106 | [One store for options](S-106-one-store-for-options.md) | phase 1 (§1–§3) shipped; phase 2 proposed |
| S-107 | [State groups in App](S-107-app-state-groups.md) | proposed |
| S-108 | [Command facts in one place](S-108-command-facts-in-one-place.md) | proposed |

## Not drafted

- S-16: rest of the Lua data API (`vd.frame`, pop sheet, sandbox) and the
  `since`/`deprecate` registry. Required for the public alpha (S-82).
- S-87: one pivot engine for `:pivot`, `W` and the Lua pivot. S-85 has shipped,
  so it can start.

S-05 and S-17 were cut. S-15 (feature inventory) was deleted on 2026-12-13: the
user guide and the subsystem docs record what ships. S-00 is [direction.md](../direction.md).
