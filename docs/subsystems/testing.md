# Testing

vdrs tests itself in layers. Each layer has its own oracle. Two layers compare vdrs
with VisiData. The others compare two vdrs code paths, the app with its own exports,
or a pure function with a model. This document describes each layer: what it guards,
where it lives, how it runs, and the decisions in force. The commands and the
done-gates are in [AGENTS.md, Commands](../../AGENTS.md#commands). This document does
not repeat them.

Source specs: [S-13](../specs/archive/S-13-tier1-feature-target.md),
[S-14](../specs/archive/S-14-corpus-replay-harness.md),
[S-25](../specs/archive/S-25-corpus-coverage.md),
[S-47](../specs/archive/S-47-local-replay-corpus.md),
[S-55](../specs/archive/S-55-generated-golden-cases.md),
[S-56](../specs/archive/S-56-metamorphic-relations.md),
[S-57](../specs/archive/S-57-ex-roundtrip-layout-properties.md),
[S-58](../specs/archive/S-58-undo-model-and-walks.md),
[S-72](../specs/archive/S-72-server-tests.md),
[S-73](../specs/archive/S-73-replay-expressions-as-sql.md),
[S-74](../specs/S-74-mutation-testing.md), [S-79](../specs/archive/S-79-nightly-ci.md),
[S-80](../specs/archive/S-80-generated-reference-tables.md),
[S-81](../specs/archive/S-81-property-coverage.md).

## Oracles

Every test names its oracle. No test compares output with a stored copy of earlier
vdrs output, except golden files that a person reviewed.

- VisiData: its corpus goldens (`vd_replay`) and goldens that VisiData writes for our
  scripts (`vd_local`).
- The exports: the Polars script and the DuckDB script must rebuild the view.
- The session: a save and a replay must rebuild the view.
- A second vdrs path: two commands that must give the same answer (relations).
- A model: the undo tree, the line editor, number formats in Python and DuckDB.
- Health: no panic, the view collects, the cursor stays in bounds.

## VisiData parity

### Tier 1 parity target (S-13)

S-13 is closed. It picked the first commands to build by their count in VisiData's
test corpus. Decision in force: the replay corpus measures parity, but it is not the
product goal. Many corpus files chain into a Python payload or an option that vdrs
does not ship. The feature inventory (S-15) records what vdrs ships.

Superseded: the "~160 runnable goldens" estimate, see the replay counts below.

### Replay harness (S-14)

`tests/vd_replay.rs` replays VisiData's own corpus through vdrs and compares the
final sheet with VisiData's golden.

- Corpus: `$VDRS_VISIDATA/tests/*.vd`, `*.vdj` and `*.vdx`. `just setup` fetches the
  checkout at the `visidata_rev` that the justfile pins. A version bump is a
  conscious change: new goldens can bring new longnames.
- Golden: `$VDRS_VISIDATA/tests/golden/<stem>` with the first extension of
  `GOLDEN_EXTS` (`tsv`, `csv`, `json`, `jsonl`). `golden_as_tsv` reads each one as
  TSV. A JSON key is a column in first-seen order. A missing key is an empty cell.
- Driver: `Replay::step` translates each cmdlog longname into a sheet-level
  operation. It does not go through `App::route`. It serializes through
  `Sheet::view_plan`, the app's own query. Key-by-key behavior is the job of the
  golden cases and the `Harness` tests.
- A `.vdx` file is VisiData's short script. Its `col`, `row` and `sheet` lines move
  a cursor that the driver keeps per sheet.
- Compare: `normalize` trims line ends. `tsv_eq` compares line by line with
  `eq_loose`. A cell matches if both texts parse as the same number within 1e-9, or
  if the golden is `%.2f` of the vdrs value (VisiData's `disp_float_fmt`).
- VisiData itself never runs in this test. The test needs only the checkout.

Each file gets one outcome:

- PASS: every step ran and the output matches the golden.
- FAIL: every step ran and the output differs. The test fails.
- SKIP: the first blocker is a longname without a translation, a runtime error or a
  serialize error. The bucket name is the blocker.
- UNTESTABLE: the payload is Python, random or `unset-option`
  (`is_direction_skip_longname`), and `PY_SQL` has no translation (S-73).
- QUARANTINED: the stem is in `tests/vd_replay/quarantine.txt`.
- NO_GOLDEN: the corpus has no golden in a compared format. `no_golden_reason`
  names why: assertion-only upstream, or another format.

Gates in `run_corpus`:

1. FAIL must be zero.
2. PASS must be at least `MIN_PASS`, which is **113**. A runtime error moves a file to
   SKIP, so FAIL=0 alone can hide a regression.
3. Raise `MIN_PASS` in the commit that raises PASS. Never lower it without a reason.

A drop in PASS above `MIN_PASS` stays green. Read the `vd_replay:` summary line and
the `addressable ceiling (PASS + FAIL + SKIP)` line in the test output.

Quarantine rules:

- A stem enters the quarantine only if it runs to the end and FAILs.
- Each line holds `stem  # reason`. Headings group the stems by the fix they need.
- Every other blocker stays visible as SKIP or UNTESTABLE.

Triage:

- `VDRS_REPLAY_TRIAGE=1` ignores the quarantine and asserts nothing.
- It writes each file's outcome and first blocker to `tests/vd_replay/triage.txt`.
- The file is checked in, so a blocker shift shows in the review diff.
- Regenerate it in each commit that changes the counts:
  `VDRS_REPLAY_TRIAGE=1 just test -E 'binary(vd_replay)'`.
- `VDRS_REPLAY_VERBOSE=1` lists each file per bucket.
- `VDRS_REPLAY_DUMP=<stem>` prints the wanted and the actual TSV of one file.

### Corpus coverage plan (S-25)

S-25 grew the replay from its first triage. Phases P0 to P4 are done: triage mode,
an honest quarantine, translated longnames, the describe sheet, correctness fixes,
the columns sheet `C` and the column aggregators `+`.

Decisions in force:

- `aggregate-col`, `addcol-*`, `setcol-*` and `type-*` take a name or a regex, not
  Python. They count as SKIP until the feature ships, never as UNTESTABLE.
- Same-named columns stay out: a Polars frame forbids them (`issue3178`,
  `issue3208-duplicates`, `prefer-visible-col`, `curcol`).
- Malformed JSON lines stay out. vdrs refuses the file with Polars' error and drops
  no row in silence.
- Joins stay read-only (S-18), so `edit-join*` stays SKIP.

Open phases are in [Open](#open).

### Python expressions as SQL (S-73)

vdrs has no Python runtime (direction §9.5). `PY_SQL` in `tests/vd_replay.rs` maps an
exact Python payload to the SQL that `=`, `g=` and `z|` take.

- The key is the exact payload text. The replay does not parse Python.
- A payload not in the table stays UNTESTABLE. The replay never guesses.
- `{curcol}` in the SQL is the quoted cursor column (`py_sql`).
- `addcol-expr` names the new column with the Python text, as VisiData does.
- `setcol-expr` changes the selected rows only. With no selection, it does nothing.

Left out on purpose: `list(key2.strip())` (no SQL form), `Quantity.foo` (tests a
Python error), date arithmetic in `date_add`, and `f"feature_{name}"` in
`bulk-rename-cols`.

## Local replay corpus (S-47)

`tests/vd_local/` holds our own cmdlogs on our own data. VisiData writes the golden.
`vd_replay_local` in `tests/vd_replay.rs` replays them with the same driver.

- `tests/vd_local/*.vd`: cmdlog scripts with all seven columns. An empty `sheet`
  means the current sheet.
- `tests/vd_local/data/`: fixtures. Paths are relative to the repository root.
- `tests/vd_local/golden/<name>.tsv`: VisiData's output. `just vd-golden [names]`
  runs each script in VisiData batch mode from `$VDRS_VISIDATA` and writes it.
  Review the diff before a commit.
- `tests/vd_local/quarantine.txt`: known divergences, one reason each.
- Strict mode: every case not quarantined must PASS. There is no `MIN_PASS` floor.
- `VDRS_REPLAY_TRIAGE=1` writes `tests/vd_local/triage.txt`.

The cases cover nulls, typed casts, save formatting, joins, melt, pivot edits,
aggregators and the `header` option.

## Golden cases

`src/app/golden.rs` runs each folder in `tests/golden/<case>/` through the real
`Harness`.

- Input: `input.csv`, `input.jsonl` or `input.sqlite`. A `docs-*` case opens a file
  from `docs/fixtures` on a 100x10 screen.
- `script`: one step per line. `> text` types text and Enter into the prompt.
  `>> text` types it without Enter. Other lines are keys. `{dir}` is the case folder.
- `expected.tsv` holds the final view. `expected.screen` holds the final screen.
- Optional flags: `no-export`, `no-sql`, `ordered`, `export-py` and `init.lua`.
  The module comment of `src/app/golden.rs` defines each one.

Each case is two tests from the `cases!` macro: `case::<name>` and `session::<name>`.

- `case::<name>` compares the view and the screen. Then it runs the exported
  Polars script (`VDRS_PYTHON`) and DuckDB script, and both must print the view
  (`golden::roundtrip`).
- `session::<name>` saves a session, replays it on a fresh `Harness` and compares
  (`golden::restore`).
- A missing tool skips the export step, unless `VDRS_REQUIRE_TOOLS` is set. The
  justfile sets it.
- `golden_cases_are_listed` fails when a folder has no `cases!` line. It prints the
  line to add.
- `UPDATE_GOLDEN=1` rewrites the expected files. Review the diff.
- `tests/pty.rs` types each `docs-*` script into the real binary on a pseudo-terminal.
  The screen must reach `expected.screen`.

### Generated golden cases (S-55)

`src/app/generated.rs` generates a small table and a short script with proptest. It
runs them through the `Harness` and checks three properties without an expected file:

1. `generated_scripts_keep_the_app_healthy` (§4.4): after each step the view
   collects and the cursor stays in it (`health`).
2. `generated_scripts_restore_from_sessions` (§4.2): a session replay rebuilds the
   view.
3. `generated_scripts_export_their_view` (§4.1): the Polars and DuckDB scripts give
   the same rows, or the export refuses with an `export:` reason.

Generators:

- `table()`: 0 to 30 rows, 1 to 6 columns plus a unique `id`. Kinds are int, float,
  text, bool and date. `pool` holds the edge values. Column names include spaces,
  quotes, Unicode and SQL keywords.
- The test writes the CSV itself. Type inference is part of the test: vdrs,
  `pl.scan_csv` and DuckDB must agree (`py_csv_args`, `sql_csv_args`).
- `script()`: one to six `Step`s. Each step takes its arguments from the current
  schema. `pred()` builds typed SQL predicates.
- A failure prints the shrunk case as a golden case folder.

Engine limits that the pools avoid, because Polars and DuckDB differ:

- Integers stay under 230: DuckDB raises on `i64` overflow, and Polars wraps.
- Floats avoid 1e300 and values near 1e10. The compare reads `-0.0` as `0`.
- No unsigned columns. A decimal literal becomes `CAST(… AS DOUBLE)`.

Seeds:

- Proptest writes failing seeds to `proptest-regressions/`. Commit them.
- A seed holds random choices, not the case. If `table()` or `step()` changes, the
  seed builds another case.
- So convert each seed of `proptest-regressions/app/generated.txt` to
  `tests/golden/generated-<first 8 hex digits>/` before a generator change.
- A case that hits an engine limit gets a `no-sql` file with the reason.

### Generator vocabulary (S-81 part B)

`Step` covers filter, sort, derive, select, setcol, rename, type, hide, freq,
describe, pivot, melt, unpivot, bin, window, capture, subst, fill-down, dedupe, join,
dupsel, undo, redo and pop. `join` reads `right.csv`, a second table with `id` and 1
to 3 columns. A golden case reads it as `{dir}/right.csv`.

The export property skips these cases, with the reason in the code:

- a view with a list or struct column, because CSV has no text for it;
- the DuckDB script of a view with a column named `''` (a null pivot value);
- an export refusal that names its reason.

Rule: before a step enters the generator, check its `:export` support.

## Metamorphic relations (S-56)

`src/app/generated/relations.rs` runs a generated prefix, then two vdrs code paths
that must give the same answer. A relation enters only if both sides use different
vdrs code and a plausible vdrs bug breaks it. A relation that tests only one Polars
call is rejected.

The test names carry the relation numbers (`rel_01_…` to `rel_22_23_…`):

- Selection: `|` then `"` equals `:filter` (1). `:select` then `"` equals
  `:filter-expr` (2). `gs` then `"` equals `g"` (3).
- Sort: sort then unsort restores the order (4). A sort keeps every row (5).
- Freq: counts sum to the view, and each dive opens `count` rows (6, 7). Freq equals
  a SQL `GROUP BY` (8).
- Aggregates: describe equals the footer (9). Pivot cells sum to the column (10).
- Reshape: unpivot then pivot restores (11).
- Columns: view changes keep values (14). A rename round trip restores (15). A
  derive copy equals its source (16).
- Edits: an edit then `U` restores (17). `gd` drops exactly the selected rows (18).
  `y` then `p` adds one equal row (19).
- Sources: save then open restores (20). `SELECT * FROM self` equals the view (21).
  A self diff is empty and a self join keeps the row count (22, 23).

Decisions in force:

- If a relation fails on a VisiData-compatible behavior, fix the relation.
- Relation 19 skips a sheet where a `:derive` replaced a column or an `:s` changed
  every row. A pasted row goes under each step again.
- Relation 20 checks only the row count of an empty `.jsonl` save.
- Relations 12 and 13 are not built. See [Open](#open).

## Property tests

Property tests live in `props.rs` files next to their module. `PROPTEST_CASES` sets
the case count. Commit the seeds that proptest writes to `proptest-regressions/`. The
prek hooks skip that folder.

### Ex round trip and layout (S-57)

`src/action/props.rs` checks `Action::to_ex` against `exline::parse`:

1. If `a.to_ex()` is `Some(line)`, `exline::parse(line)` gives `[a]`.
2. If every text field is a plain word, `to_ex` gives `Some`. This stops a fix that
   returns `None` for everything.
3. `split_args(quote_arg(s))` is `[s]` for any `s`.

Decision: `to_ex` returns `None` for a value that ex syntax cannot spell. Examples are
empty text, text with spaces at its ends, a newline, `*` in `:color`, and a
substitute pattern that ends in a lone `\`. `to_ex_round_trips_through_the_ex_parser`
in `src/action/tests.rs` keeps the fixed cases.

`src/widget/props.rs` checks the layout for widths up to `u16::MAX`:

1. `take_width` returns the longest prefix that fits.
2. `visible_columns` places frozen columns, then scrolled columns, each after the
   last plus `CELL_PAD`.
3. `column_at` agrees with `visible_columns`.
4. `clamp_view` keeps the cursor on screen and is idempotent.
5. `SheetWidget` renders any cell text in any area without a panic, and stays inside
   its area.

### Unit oracles (S-81 part A)

- `src/key/props.rs`: a key's label parses back to that key. A hand-written binding
  matches the press it names (`Key::from_event`).
- `src/lineedit/props.rs`: the prompt editor matches a model of a char list and a
  cursor. In normal mode, `u` undoes every change.
- `src/numfmt/props.rs`: `NumFmt::float` and `int` equal Python's `str.format` and
  `%`. `NumFmt::sql` in DuckDB equals them too.
- `src/sqlexpr/props.rs`: the engine rewrites only add casts and rename list
  functions.
- `src/exline/props.rs`: a parsed line writes back to a line that reads the same.
  Every named action reads back from its ex line.

The Python and DuckDB oracles build a deterministic batch and send it on stdin in one
process. A missing tool skips the test, unless `VDRS_REQUIRE_TOOLS` is set. The
DuckDB test leaves out values of 1e17 or more, where DuckDB prints inexact digits.

## Undo model and random walks (S-58)

`src/app/generated/undo.rs`, `undo_and_redo_follow_the_model`:

- A walk holds up to 12 operations: an S-55 step, a cell edit, `U` or `R`.
- The model records each undo state (`Sheet::undo_mark`), what the sheet showed there
  (`Shown`: rows, selection and view settings), its parent and its redo child.
- A new state must have a new id. `U` must return to the parent and show what the
  parent showed. `R` must return to the redo child. A command without a new state
  must change nothing that `Shown` holds.
- The cursor and the window are not part of `Shown`.
- A command that opens or closes a sheet ends the walk, because undo is per sheet.

`src/app/generated/walk.rs`, `random_walks_keep_the_app_healthy`:

- A walk is 1 to 25 presses of default chords. `unsafe_chord` removes each chord that
  saves, writes or quits. A prompt answer follows each press.
- The input is an S-55 table or a `probe::FILES` edge-case file, on a 100x12 or 12x3
  terminal.
- After the walk, the app must pass `health`.

The ignored probes in `src/app/scenario/probe.rs` stay: `probe_every_chord` presses
every chord once, which a random walk does not promise. `src/app/monkey.rs` runs
seeded random keys and is in the `slow` set.

Decision: a derived sheet reads each hidden column that it names one by one (freq,
dive, `:pivot` columns). A hidden key is no key, as in VisiData's `keyCols`
(`Derivation::reads`).

## Harness scenario tests

`Harness` in `src/app/scenario.rs` drives the real app in process: real keymap,
dispatch, background Polars jobs and a `TestBackend` render.

- Tests sit by topic in `src/app/scenario/*.rs`.
- Entry points: `Harness::new`, `with_source`, `keys`, `ex`, `prompt`, `type_`,
  `paste`, `screen`. `csv_text` and `flat_text` serialize a sheet.
- Every UI change needs a `Harness` test. A unit test alone does not cover the key
  path or the background load.
- Tests never touch the user's state or clipboard (`cfg!(test)` guards).

## Server tests (S-72)

The Postgres and S3 tests need a live server. Without one, they print `skipped:` and
pass.

- `just test-servers` starts both containers, runs the server tests and the replay,
  and removes the containers. `scripts/servers.sh` does the work and needs Docker.
- `vdrs-pg` runs `postgres:17` with TLS on port 55432. VisiData's
  `dev/setup-postgres.sh` builds the `vdtest` database inside the container.
- `vdrs-s3` runs `rustfs/rustfs` on port 59000, with bucket `vdrs` and files under
  `t/`.
- `scripts/servers.sh env` exports `VDRS_PG_URL`, `VDRS_S3_ENDPOINT`, `VDRS_S3_URL`,
  `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`.
- `just check` runs the Postgres and S3 unit tests through `just test-features`, which
  compiles them with `--all-features`. The live parts skip there.
- A change to `src/pg*` or `src/reader/s3.rs` needs `just test-servers`.

In the replay, a `postgres://` URL without a host takes the user, password, host and
port of `VDRS_PG_URL`. Without `VDRS_PG_URL`, the `-pg` cases stay SKIP. So the triage
file and `MIN_PASS` do not depend on a server. `exec-sql` on a Postgres sheet runs on
the server. `postgres-tables-pg` stays quarantined: vdrs's index has the DuckDB index
columns, not VisiData's.

## Generated reference tables in the guide (S-80)

`docs/index.html` holds three tables that the code generates. `src/guide.rs` renders
each block between `<!-- generated:<name> -->` and `<!-- /generated -->`.

- `keys`: from `keymap::default_keys()`. Each `DefaultKey` has a `chord`, a `group`
  and a `text` with markup.
- `vim`: from `plugins::VIM_KEYS`. It also shows the default key each entry replaces.
- `ex`: from `exline::SIGNATURES`, one row per signature.

Decisions in force:

- Rust stays the source of the defaults. The compiler checks each `Action` and its
  arguments, and a Lua file is checked only when it loads.
- Each key and ex command has one description. `keymap::label` cuts its short form
  at the first `;`, `(` or sentence end. So write each text so that its label works
  alone.
- The markup is small: `` `x` `` becomes code and `[x]` becomes a key. The generator
  escapes all other text.
- One test writes the guide (`golden_guide_screens`), so parallel tests cannot lose a
  write. `guide_tables_are_current` fails on a stale table.

Guide checks that stay:

- `user_guide_lists_every_action_name` in `src/action/tests.rs`.
- `user_guide_commands_exist` and `user_guide_examples_parse` in
  `src/exline/tests.rs`. They cover the three hand-written rows after the ex block.
- `listed_commands_exist` and `every_parsed_command_has_a_signature` check the ex
  table in both directions.

## CI

The `ci` workflow (`.github/workflows/ci.yml`) runs `just setup` and `just check` on
each push. Its `coverage` job runs `just cov-gate` and fails below `COV_FLOOR`. Raise
the floor when coverage grows. Never lower it to pass.

### Nightly CI (S-79)

`.github/workflows/nightly.yml` runs what `ci` leaves out, each day at 04:17 UTC and
on `workflow_dispatch`.

- `tests`: `just check`, the `::props::` tests at 1024 cases, the `app::generated`
  tests at 256 cases, then `just test-servers`.
- `bench`: `just bench-smoke 2048`, then `just bench --noplot` as a record. A timing
  never fails the run, because shared runners vary by 10 % to 20 %.
- `build`: a locked release build, uploaded as an artifact. No GitHub release.

`just bench-smoke MAX_MB` runs each bench once in its own process
(`scripts/bench_smoke.py`). It fails if a bench exits non-zero or its peak memory
passes `MAX_MB`. One process per bench gives each bench its own peak.

### Mutation testing (S-74)

Deferred. `cargo-mutants` found about 7,800 mutants in the crate. A full run takes
days, because each mutant reruns the suite. The plan is a per-module recipe with a
nextest filter, run nightly, one matrix job per module. See [Open](#open).

## Open

- S-25 §2 P5: the replay files that wait for S-18, S-21 C and S-22 features.
- S-25 §2 P6, §5: the options subset (`numeric_binning`, display formats, CSV
  options). Evidence-gated.
- S-25 §2 P7: more formats, each a yes or no against direction §7.
- S-73 §2: `date_add` (date arithmetic) and `bulk-rename-cols` (`g=` on the columns
  sheet) stay UNTESTABLE.
- S-72 §5: Postgres in the `ci` workflow, and a VisiData-shaped Postgres index.
- S-56 §3.4: relations 12 (expand then contract) and 13 (unfurl length). They need a
  generator with struct and list columns.
- S-56 §6: VisiData's row rule for empty and null lists in `zM`; whether describe and
  the footer give the same mean for integers; one shared selection for relations 1
  to 3.
- S-81 §3.1: the `edit` step on the cursor cell; `expand` and `unfurl` steps.
- S-81 §3.2: JSONL input with nested values, and SQLite input.
- S-81 §3.5: a pasted row goes under each step again, so a replacing `:derive` or an
  `:s` changes it twice. VisiData edits it once.
- S-81 §4 (part C): VisiData as oracle. A nightly property writes the generated case
  as a cmdlog, runs VisiData in one process, and compares. Not built.
- S-80 §7: the ex table has no group headings. `SIGNATURES` has its groups only as
  comments.
- S-74 §3: `.cargo/mutants.toml`, `just mutants FILE` and a nightly job. None exists.
- S-79 §5: a trend chart of the bench timings, mutation testing in the nightly run,
  and builds for macOS and aarch64.

Spec and code mismatches:

- `docs/specs/README.md` lists S-79 as "draft 2026-12-08". The workflow exists, and
  `docs/tasks.md` marks it built and green.
- `docs/specs/README.md` gives `MIN_PASS` 102 for S-14. `tests/vd_replay.rs` has 113.
- S-15 (testing section) says the replay needs `../visidata` beside the checkout and
  runs with `cargo test`. The code reads `$VDRS_VISIDATA`, which `just setup` fills.
- The regenerate line in `triage.txt` and in `run_corpus` says
  `cargo test --test vd_replay`. Plain `cargo` does not set `VDRS_VISIDATA`, so the
  corpus test skips unless the variable is set by hand.
- The module comment of `tests/vd_replay.rs` lists five outcomes and leaves out
  UNTESTABLE.
- S-80 §4 and §5 name `Keymap::defaults().sheet` with `group` and `doc` on `Chord`.
  The code uses `keymap::default_keys()` and `DefaultKey { chord, group, text }`.
  `Chord` has no `group` or `doc`.
- S-55 §4.2 names `golden_cases_round_trip_through_sessions`. No such test exists.
  The `session::<case>` tests of `cases!` and `golden::restore` do that work.
- S-58 §2 names a mutation check (`U` pressed twice for one `Op::Undo` fails). No code
  keeps it. It was a one-time manual check.
- S-81 §3.4: 14 of the 41 seeds in `proptest-regressions/app/generated.txt` have no
  `tests/golden/generated-<seed>/` case. Not verified whether they came after the
  last generator change.
