# Testing

vdrs tests itself in layers. Each layer has its own oracle. Two layers compare vdrs
with VisiData. The others compare two vdrs code paths, the app with its own exports,
or a pure function with a model. This document describes each layer: what it guards,
where it lives, how it runs, and the decisions in force. The commands and the
done-gates are in [AGENTS.md, Commands](../../AGENTS.md#commands). This document does
not repeat them.

Source specs: S-13,
S-14,
S-25,
S-47,
S-55,
S-56,
S-57,
S-58,
S-72,
S-73,
[S-74](../specs/S-74-mutation-testing.md), S-79,
S-80,
S-81.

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
does not ship. The user guide records what vdrs ships.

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
  if the golden is `%.2f` of the vdrs value (VisiData's `disp_float_fmt`). Text with
  a leading zero or a `+` never matches a number: `0012` is not `12`.
- Options: `Replay::step` models the options that a compared file depends on.
  `unused_option` lists the ones that change nothing here. Any other `set-option`
  is a runtime error, so its file is a SKIP, not a false PASS.
- VisiData itself never runs in this test. The test needs only the checkout.

Each file gets one outcome:

- PASS: every step ran and the output matches the golden.
- FAIL: every step ran and the output differs. The test fails.
- SKIP: the first blocker is a longname without a translation, a runtime error or a
  serialize error. The bucket name is the blocker.
- UNTESTABLE: the payload is Python, random or `unset-option`
  (`is_direction_skip_longname`), and `PY_SQL` has no translation (S-73).
- QUARANTINED: the stem is in `tests/vd_replay/quarantine.txt`. The file still
  runs, but its FAIL or SKIP does not count.
- NO_GOLDEN: the corpus has no golden in a compared format. `no_golden_reason`
  names why: assertion-only upstream, or another format.

Gates in `run_corpus`:

1. FAIL must be zero.
2. PASS must equal `MIN_PASS`, which is **122**. A runtime error moves a file to
   SKIP, so FAIL=0 alone can hide a regression.
3. Raise `MIN_PASS` in the commit that raises PASS. Never lower it without a reason.
4. A quarantined file must not PASS. If it passes, the test names it; remove its line.
5. A quarantine line with no `# reason` fails the test.

A PASS count above `MIN_PASS` fails too, so the floor cannot fall behind and hide the
next drop. With `VDRS_PG_URL` the count is higher, and only the floor applies.

Quarantine rules:

- A stem enters the quarantine only if it runs to the end and FAILs.
- Each line holds `stem  # reason`. Headings group the stems by the fix they need.
- Gates 4 and 5 keep the quarantine explained: no stale stem, no stem without a
  reason. The same gates apply to `tests/vd_local/quarantine.txt`.
- Every other blocker stays visible as SKIP or UNTESTABLE.

Triage:

- `VDRS_REPLAY_TRIAGE=1` ignores the quarantine and asserts nothing.
- It writes each file's outcome and first blocker to `tests/vd_replay/triage.txt`.
- The file is checked in, so a blocker shift shows in the review diff.
- Regenerate it in each commit that changes the counts:
  `VDRS_REPLAY_TRIAGE=1 just test -E 'binary(vd_replay)'`.
- `VDRS_REPLAY_VERBOSE=1` lists each file per bucket.
- `VDRS_REPLAY_DUMP=<stem>` prints the wanted and the actual TSV of one file.

### Replay through the app (S-103)

`src/app/corpus.rs` runs the same logs through a `Harness`, as `:source file.vdj` does.
It finds the bugs that the sheet-level driver cannot see. It shares the goldens, the
compare and `PY_SQL` with the driver (`tests/vd_replay/golden.rs`).

- Each file with a golden must PASS or have a line in `tests/vd_replay/app_quarantine.txt`.
- A line has a `# reason`. A listed file that passes fails the test, and so does a
  listed file that is not in the corpus.
- A step that opens a URL stops the file. The test never uses the network.
- `UNUSED_OPTIONS` lists the options that change nothing in a golden. Any other
  unknown option stops the file. In the app itself such an option is a warning.
- `VDRS_REPLAY_FILE=<stem>` runs one file, `VDRS_REPLAY_VERBOSE=1` prints the details,
  and `VDRS_REPLAY_OUT=<path>` writes the outcome of each file.
- The test is in the justfile's `slow` list, so `just check-fast` skips it.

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
- Optional flags: `no-export`, `no-sql`, `ordered`, `export-py`, `init.lua` and `corpus`.
- `corpus` (S-82): the case is in the daily-driver workflow corpus. Its first line is the workflow ID (`W-NN`). `corpus_errors` (`src/app/golden.rs`) fails a corpus case with `no-export`, a case outside `docs-wf-*`, a missing or malformed ID, and an ID that two cases share. Its tests run in `just check`, not in `just check-fast`.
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

### Finance fixtures (S-84)

The finance workflows W-01 to W-07 of the daily-driver corpus (S-82) read two
files in `docs/fixtures/`. `docs/fixtures/SOURCE.md` gives the origin and
license of each.

- `treasury.csv`: US Treasury daily par yield curve rates, 2023 and 2024, as
  published. It keeps the real shapes: US dates (`MM/DD/YYYY`), newest first,
  and column names with spaces (`1 Mo` … `30 Yr`). 500 rows. Public domain.
- `quotes.csv`: synthetic `date,ticker,close`, long format, 2,003 rows. DuckDB
  `hash()` gives the normal values. `INDEX` returns have mean 0.0003 and
  standard deviation 0.010. A stock's return is `beta × INDEX return + noise`:
  - `AAA`: beta 1.2, noise 0.008.
  - `BBB`: beta 0.6, noise 0.006.
  - `CCC`: beta 1.0, noise 0.015.
- `quotes.csv` has two real-data gaps. US market holidays have no rows, and
  `CCC` has no rows from 2024-03-11 to 2024-03-15.
- A beta estimate on `quotes.csv` is correct if it is within 3 standard errors
  of the true beta: `3 × noise / (0.010 × √n)`. The committed file gives 1.151,
  0.553 and 1.129.
- Rejected: OpenML "5-years-historical-stock-quotes" (dataset 43497). It names
  no original source, and S-82 fails an unknown upstream.

| ID | Case | Fixture | Computation | Key columns |
|---|---|---|---|---|
| W-01 | `docs-wf-returns` | `quotes.csv` | daily return: `close` over the previous `close`, minus 1 | `ticker` |
| W-02 | `docs-wf-volatility` | `quotes.csv` | 20-row rolling standard deviation of returns | `ticker` |
| W-03 | `docs-wf-drawdown` | `quotes.csv` | running max of `close`, then `close / max - 1` | `ticker` |
| W-04 | `docs-wf-var` | `quotes.csv` | 5th percentile of returns | `ticker` |
| W-05 | `docs-wf-corr` | `quotes.csv` | correlation matrix of returns, pivoted per ticker | `date` |
| W-06 | `docs-wf-beta` | `quotes.csv` | covariance with `INDEX` over the variance of `INDEX` | `ticker` |
| W-07 | `docs-wf-yields` | `treasury.csv` | daily change, then 20-row rolling standard deviation | maturity |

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

The guide has two pages: `docs/index.html`, and `docs/workflows.html` with the `docs-wf-*`
recordings. Both use `docs/guide.css` and `docs/guide.js`. `guide::PAGES` lists the pages.
Tests read the guide from `guide::HTML`, which joins them, so a page can move content.

`docs/index.html` holds four tables that the code generates. `src/guide.rs` renders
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
the floor when coverage grows. Never lower it to pass. The gate counts product code:
`COV_TESTS` in the justfile leaves out the test files.

### Nightly CI (S-79)

`.github/workflows/nightly.yml` runs what `ci` leaves out, each day at 04:17 UTC and
on `workflow_dispatch`.

- `tests`: `just check`, the `::props::` tests at 1024 cases, the `app::generated`
  tests at 256 cases, then `just test-servers`.
- `bench`: `just bench-smoke 2048`, then `just bench --noplot` as a record. A timing
  never fails the run, because shared runners vary by 10 % to 20 %.
- `report`: runs only when `tests` or `bench` fails. It opens an issue with the
  `nightly` label, or comments on the open one. Nightly failed for 9 days before
  anyone saw it (2026-12-20).
- No workflow runs the tests on macOS or Windows. The release workflow only builds those
  targets and starts each binary.
- The release workflow's own schedule builds and runs every target, so nightly
  has no build job.
- `.github/actions/setup` holds the setup that every job shares: the toolchain,
  the build cache, the cargo tools and the DuckDB CLI. Each job runs
  `actions/checkout` first.

`just bench-smoke MAX_MB` runs each bench once in its own process
(`scripts/bench_smoke.py`). It fails if a bench exits non-zero, if a command in a
bench fails, or if its peak memory passes `MAX_MB`. One process per bench gives each bench its own peak.

### Mutation testing (S-74)

Deferred. `cargo-mutants` found about 7,800 mutants in the crate. A full run takes
days, because each mutant reruns the suite. The plan is a per-module recipe with a
nextest filter, run nightly, one matrix job per module. See [Open](#open).

## Open

- Golden export check: DuckDB writes a null inside a list as `NULL`, and vdrs
  writes `null`. A case with a list column that holds a null fails its SQL
  export check, although the values match (found 2026-12-15 with
  `:addcol-aggregate window:19:0`).
- S-25 P5: the replay files that wait for S-18 and S-22 features.
- S-25 P6: the options subset (`numeric_binning`, display formats, CSV options). Evidence-gated.
- S-25 P7: more formats, each a yes or no against direction §7.
- S-73: `date_add` (date arithmetic) and `bulk-rename-cols` (`g=` on the columns
  sheet) stay UNTESTABLE.
- S-72: Postgres in the `ci` workflow, and a VisiData-shaped Postgres index.
- S-56: relations 12 (expand then contract) and 13 (unfurl length). They need a
  generator with struct and list columns.
- S-56: VisiData's row rule for empty and null lists in `zM`; whether describe and
  the footer give the same mean for integers; one shared selection for relations 1
  to 3.
- S-81: the `edit` step on the cursor cell; `expand` and `unfurl` steps.
- S-81: JSONL input with nested values, and SQLite input.
- S-81: a pasted row goes under each step again, so a replacing `:derive` or an
  `:s` changes it twice. VisiData edits it once.
- S-81 C: VisiData as oracle. A nightly property writes the generated case
  as a cmdlog, runs VisiData in one process, and compares. Not built.
- S-81: 14 of the 41 seeds in `proptest-regressions/app/generated.txt` have no
  `tests/golden/generated-<seed>/` case. Not verified whether they came after the
  last generator change.
- S-80: the ex table has no group headings. `SIGNATURES` has its groups only as
  comments.
- S-74: `.cargo/mutants.toml`, `just mutants FILE` and a nightly job. None exists.
- S-79: a trend chart of the bench timings, mutation testing in the nightly run,
  and builds for macOS and aarch64.
