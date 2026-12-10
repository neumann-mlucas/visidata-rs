# S-81 Property coverage: unit oracles, generator vocabulary, VisiData as oracle

Status: **part A shipped 2026-12-09; parts B and C draft 2026-12-09**.
Depends on: S-55 (generated cases), S-56 (relations), S-57 (unit properties), S-14 (replay).

## 1. Problem

The S-55 generator finds the most bugs: `proptest-regressions/app/generated.txt`
holds 27 seeds and `relations.txt` holds 14. Its `Step` list knows about a
third of the commands. It has no join, pivot, melt, expand, unfurl, window,
bin, capture, substitute, fill or dedupe step. It reads one CSV table only.

The S-55 oracles compare vdrs with itself: the app, the Polars export and the
DuckDB export all come from vdrs code. No generated case checks vdrs against
VisiData. `vd_replay` and `vd_local` do, but only on fixed cmdlogs.

Some pure modules had no property test. Their contracts cross a module
boundary: a key label goes to a file and back, a number format must show the
same text in three engines.

## 2. Part A: unit properties (shipped)

Each property names its oracle. All of them are in `props.rs` files.

| File | Property | Oracle |
|---|---|---|
| `src/key/props.rs` | The label of any key a terminal sends parses back to that key. | `FromStr` of `Display` |
| `src/key/props.rs` | Any text parses without a panic. | none |
| `src/key/props.rs` | A binding written by hand matches the press it names. | `Key::from_event` |
| `src/lineedit/props.rs` | Insert-mode edits match a model: a char list and a cursor index. | the model |
| `src/lineedit/props.rs` | In normal mode the cursor stays on a char, and `u` undoes every change. | the start text |
| `src/numfmt/props.rs` | `NumFmt::text` parses back to the same format. | `parse` |
| `src/numfmt/props.rs` | `float` and `int` equal Python's `str.format` and `%`. | Python, one process per run |
| `src/numfmt/props.rs` | `NumFmt::sql` in DuckDB equals `float` and `int`. | DuckDB, one query per run |
| `src/sqlexpr/props.rs` | The engine rewrites only add casts and rename list functions. | sqlparser, on the text before the rewrite |
| `src/exline/props.rs` | A parsed action writes back (`to_ex`) to a line that reads the same. | `parse` |
| `src/exline/props.rs` | Every named action reads back from its ex line (exhaustive). | `parse` |

The Python and DuckDB tests build their cases with a deterministic
`TestRunner`. They send the whole batch on stdin, because argv holds 128 KB
at most. `PROPTEST_CASES` sets the batch size. A missing tool skips the test,
unless `VDRS_REQUIRE_TOOLS` is set.

### 2.1 Findings, fixed

1. `<C-F>`, `<A-F>` and every other Ctrl or Alt chord on `F` did not parse.
   `FromStr` read any name that starts with `F` as a function key. A macro
   saved on such a chord did not load again.
2. `Display` wrote `BackTab` and `Insert` without brackets. It dropped Shift
   on named keys (`<S-Left>` became `<Left>`) and on non-ASCII letters. It
   wrote Ctrl+`<` as `<C->`. `FromStr` read `<C->>` as an error.
3. `Action::Quit` wrote `quit`, and `:quit` reads as `PopSheet`. A macro
   or session that held `Quit` closed one sheet. `to_ex` now writes `qa`.
4. `Action::Melt` wrote `melt`, and `:melt` without arguments was a usage
   error. `:melt` alone now runs `Melt`, as the guide already says.
5. `FromStr` did not normalize Shift as `from_event` does. `<S-a>` read as
   `a` with Shift, but Shift+`a` arrives as `A`, so the binding never fired.
   `<S-1>` kept its Shift, but the press of a symbol drops it. Both now go
   through `Key::pressed`.
6. `%d` of a float past `i64` failed the SQL export: `NumFmt::sql` cast to
   `BIGINT`, and DuckDB refuses that cast. It now casts to `HUGEINT`, which
   holds every digit below 1.7e38, and writes `.0f` of the float past that.
7. The SQL export read text as an integer where the app reads null. DuckDB
   casts `0.0`, `7.5` (as 8), `1e15`, `1_000` and `0x10` to `BIGINT`, and
   Polars casts only `[+-]?[0-9]+`. The generator found it at 4000 cases;
   `tests/golden/type-int-text` keeps it.

### 2.2 Engine divergences

The DuckDB number-format test leaves out these cases. vdrs and Python agree
on them.

- A fixed or percent format of a value of 1e17 or more: DuckDB's `printf`
  and `format` write inexact digits after the 17th significant digit.
- `%d` of a float of 1.7e38 or more: past `HUGEINT`, the same inexact digits.

## 3. Part B: generator vocabulary (draft)

### 3.1 Steps

Add these steps to `Step` in `src/app/generated.rs`. Each step takes its
arguments from the current schema, as the S-55 steps do.

- `pivot` on a column, with `count` or `sum` (S-55 §3.2 lists it).
- `melt` (`M`) and `unpivot` on the numeric columns.
- `join` (all four kinds) with a second generated table (§3.2).
- `addcol-window` and `bin` on a numeric column (S-77).
- `capture` and `subst` on a text column.
- `fill-down` (`f`), `dedupe`, and `edit` on the cursor cell.
- `expand` and `unfurl`, only on a JSONL table (§3.2).

Before a step enters the generator, check its `:export` support in
`export.rs`. If export can't rebuild the step, the export property (S-55 §4.1)
must skip the case, and the case must say why.

### 3.2 Inputs

- A second table for joins. It shares the key column with the first table,
  with some keys on one side only.
- JSONL input with nested lists and structs, for `expand` and `unfurl`.
- SQLite input through `input.sqlite`, which the golden runner already reads.

Every new input kind must keep the type inference the same in vdrs,
`pl.scan_*` and DuckDB. If they differ, add the difference to S-55 §7.

### 3.3 Cost

Each new step adds cases that run the full `Harness`. Keep the default case
counts (24 and 12). Nightly runs the `props` modules at 1024 cases and the
`app::generated` tests at 256 (S-79). At 32 cases the slowest generated test
takes about a minute, so 1024 would take over an hour on a CI runner.

### 3.4 Seeds become golden cases

A proptest seed holds the random choices, not the case. When `table()` or
`step()` changes, a seed builds another case, and the bug it found goes
untested without a failure. Before a part B change, convert the seeds:

- `tests/golden/generated-<seed>/` holds each shrunk case of
  `proptest-regressions/app/generated.txt`, read from the seed's comment.
  The name is the first 8 hex digits of the seed.
- A case that hits an S-55 §7 engine divergence gets a `no-sql` file with
  the reason. The pools left these values out later.
- A case that shows the describe sheet's `sheet` column ends with
  `:hide sheet`, as `describe-unhide` does. That column holds the opened
  path, and a session reopens the file by its absolute path.
- The seeds of `relations.txt` stay seeds. Their comments don't name the
  relation that failed.
- The seeds of `walk.txt` stay seeds. Two of them need a 12x3 screen, and
  golden cases use one screen size.

## 4. Part C: VisiData as oracle (draft)

A nightly property writes the generated table and script as a VisiData
cmdlog. It runs VisiData in batch mode, as `just vd-golden` does. Then it
compares VisiData's TSV with the final view of vdrs.

- Use the step-to-longname table in `tests/vd_replay.rs` in reverse, from
  the vdrs step to the VisiData longname. If a step has no longname, the
  generator for this property must leave it out.
- Normalize as `vd_replay` does: number text, null text, and row order when
  the case has no sort.
- VisiData takes about 1 s to start. Run all cases in one Python process
  that replays each cmdlog in turn.
- Run it only in the `nightly` workflow, not in `just check`.
- A failure prints the case as a `tests/vd_local/` cmdlog with its input,
  ready to commit with `just vd-golden`.

Known differences between vdrs and VisiData go in a list in this spec, with
the reason for each. The property skips them.

## 5. Not in scope

- Mutation testing: S-74.
- Golden cases for xlsx, parquet, html and xml input. Add them as normal
  golden cases when a reader changes.
