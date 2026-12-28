# visidata-rs (vdrs)

VisiData-compatible terminal data explorer: Polars + Ratatui + mlua.

## Commands

- `just setup` once: it fetches the pinned VisiData checkout and a Python venv with polars, and checks the DuckDB CLI.
- `just check`: fmt check, clippy `-D warnings`, `cargo deny` (`deny.toml`), full nextest run, and the Postgres and S3 unit tests with `--all-features` (`just test-features`). CI runs it. Agents run it only as the final check before a PR. A missing corpus or tool fails it, as in CI.
- `just test <filter>` for a narrow run first.
- `just test-servers` runs the Postgres and S3 tests against Docker containers (S-72). `just check` and CI skip them. A change to `src/pg*` or `src/reader/s3.rs` needs it.
- `just check-fast` while iterating: lint and every test except the slow ones (`slow` in the justfile), proptest at 16 cases. It is the done-gate for agents: done = exit 0. Run it before a commit. Never run `just check` locally while iterating: two parallel runs overload the machine.
- `just` builds into `~/.cache/vdrs/target`, shared by the checkout and its worktrees (`CARGO_TARGET_DIR` in the justfile). Plain `cargo` builds into `./target`. Dev profile keeps line tables only. `cargo clean` there when it grows.
- Every `just` recipe that builds runs cargo through `scripts/cargo-shared.sh`. It holds a lock, so one build or test run uses the shared target at a time; a second run waits and says whose run it waits for. If another checkout built last, it touches `src/lib.rs`, so this crate builds again from your sources. Without it, a worktree can run tests on another branch's binary. Use `just`, not plain `cargo` with that `CARGO_TARGET_DIR`.
- `prek run --files <changed>` before committing (`prek install` once). Test data under `tests/golden/`, `tests/vd_replay/`, `tests/vd_local/`, `benches/vd/` and `docs/fixtures/` is byte-exact, so the hooks skip it.
- `UPDATE_GOLDEN=1` rewrites `tests/golden/` cases. Review the diff before committing.
- A new `tests/golden/<case>/` folder needs a line in `cases!` (`src/app/golden.rs`). If it has none, `golden_cases_are_listed` fails and prints the line.
- The justfile sets `VDRS_VISIDATA` (VisiData checkout, default `~/.cache/vdrs/visidata`), `VDRS_PYTHON` (Python with polars, for exported scripts) and `VDRS_REQUIRE_TOOLS=1`. Set the first two yourself to use other ones.
- `just bench-smoke` runs every bench once, each in its own process, and fails above 2 GB peak memory (S-79). The `nightly` workflow runs it.
- `just bench-big` runs the S-82 big-file gate on a 10M-row CSV and prints the results table (S-83). Run it by hand on an idle machine; it takes minutes. It writes a memory timeline per step (S-88).
- `just demo-gifs [name]` records the README GIFs in `docs/screens/` from the real program (`scripts/demo_gifs.py`). No test checks them. Record them again when a change alters a screen they show.
- `just web-build` compiles vdrs to WebAssembly for the guide's "Try it" buttons, and `just web-check` compares each recorded workflow screen with it (S-104, [web](docs/subsystems/web.md)). It needs `emcc`. The `pages` workflow runs both and publishes `docs/`. `just web-compiles` only runs `cargo check` for the browser; CI runs it.
- A change to `Cargo.toml` may need the same change in `web/Cargo.lock`: run `cargo update --workspace` in `web/`. A Polars update needs the steps in [web](docs/subsystems/web.md).
- `just profile <name> [target]` records one bench under `samply`, for CPU time. `just profile <step> big` records a `bench-big` step (S-88).
- Property tests (proptest, S-57) live in `props.rs` files. `PROPTEST_CASES=<n>` changes the case count, and `PROPTEST_RNG_SEED=<n>` the cases: the justfile fixes it at 0, and nightly uses its run id. Commit the seeds proptest writes to `proptest-regressions/`.

## Rules

- Default keys are VisiData's. Check `$VDRS_VISIDATA/visidata/**/*.py`
  (`addCommand`/`bindkey`) before binding one. Vim/TUI meanings go only in
  the opt-in `vd.option("keymap", "vim")` profile.
- A new spec has a `Scope:` line (S-82). A feature joins the daily-driver alpha only if a corpus workflow needs it.
- A feature starts as a spec in `docs/specs/S-NN-*.md`. Status is tracked in `docs/tasks.md`. When it ships, move its content into the owning `docs/subsystems/*.md` (S-NN in a heading) and delete the spec (git keeps it).
- UI changes get a `Harness` test (`src/app/scenario.rs`; tests by topic in
  `src/app/scenario/*.rs`): real key path, real background materialize. Unit
  tests alone don't cover the UI.
- Tests never touch the user's state or clipboard (`cfg!(test)` guards in
  `state_path` in `src/lib.rs`, `paste_cmd_for`).
- A VisiData log that stops passing fails `src/app/corpus.rs`. A line in
  `tests/vd_replay/quarantine.txt` needs a `# reason`.

## Docs

- The user guide has two pages: `docs/index.html` and `docs/workflows.html` (the
  `docs-wf-*` recordings). They share `docs/guide.css` and `docs/guide.js`.
  Tests read both pages through `guide::HTML` (`src/guide.rs`):
  `action/tests.rs` `user_guide_lists_every_action_name`
  (`<code>name</code>` per `Action::NAMED`), `exline/tests.rs`
  `user_guide_commands_exist` (every `data-ex` parses, including the
  three hand-written rows after the generated ex rows) and
  `user_guide_examples_parse` (every concrete `<code>:cmd</code>` parses).
  `plugins/tests.rs` also loads its Lua blocks.
- Screens between `<!-- golden:docs-* -->` and `<!-- /golden -->` come from
  `tests/golden/docs-*` via `UPDATE_GOLDEN=1`. Never hand-edit them.
- Tables between `<!-- generated:<name> -->` and `<!-- /generated -->` come
  from the code (`src/guide.rs`, S-80). The key list comes from
  `keymap::default_keys`, the vim table from `plugins::VIM_KEYS`, the ex
  table from `exline::SIGNATURES`.
  `UPDATE_GOLDEN=1 just test golden_guide_screens` rewrites them. Never
  hand-edit them.
- A user-visible change updates the guide prose and the owning `docs/subsystems/*.md` in the same commit.

## Adding a command

1. Spec, plus a line in `docs/tasks.md`.
2. Check `$VDRS_VISIDATA` `addCommand`/`bindkey` for its key and longname.
3. `src/action.rs`: `Action` variant. The compiler then asks for its facts
   (`src/action/kind.rs`, `logged.rs`). `src/action/ex.rs`: a `NAMED` entry
   (no arguments) or a `to_ex` arm. `src/action/tests.rs`: a case in
   `to_ex_round_trips_through_the_ex_parser`.
4. Handle it in `App::route` (`src/app/actions.rs`): a one-line arm, a
   longer body as a method in the topic file under `src/app/actions/`.
5. `keymap::default_keys` entry in its guide group. Its text is the guide's
   description; the part before the first `;`, `(` or sentence end is the
   popup label. `exline::command` arm. If it has an ex row, a
   `SIGNATURES` entry (`src/exline/signatures.rs`): its text is the ex
   table's description, and its label is the completion note.
6. `Harness` test in `src/app/scenario/<topic>.rs`.
7. Guide: prose; `UPDATE_GOLDEN=1` renders the key list and ex rows.
   The owning `docs/subsystems/*.md`.
8. `NAMES` in `src/app/replay.rs`: translate the longname if it differs from the ex
   name. Remove the lines of `tests/vd_replay/quarantine.txt` that now pass.
9. `just check-fast`.
