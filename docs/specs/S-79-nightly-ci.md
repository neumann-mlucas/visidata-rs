# S-79 — Nightly CI: server tests, bench smoke run, timings, release build

Status: **built 2026-12-08**; all three jobs green on GitHub since 2026-12-09 (manual run, then the schedule).
Depends on: S-62 (benches), S-72 (server tests), S-57 (property tests).

## 1. Why

- The `ci` workflow runs on every push. It skips work that is slow or needs Docker.
- The server tests (`just test-servers`) run only when a developer remembers.
- The benches run only by hand. A bench that panics or runs out of memory goes unseen.
  The `:bin` out-of-memory bug (10 GB at 1M rows) reached master that way.
- Nothing runs against a new stable toolchain or a new advisory until the next push.

## 2. Workflow `nightly`

`.github/workflows/nightly.yml` runs at 04:17 UTC each day and on `workflow_dispatch`.
It has three jobs. Each job runs on `ubuntu-latest` (4 vCPU, 16 GB on a public repository).

| Job | Steps | Fails the run |
|---|---|---|
| `tests` | `just check`; property tests with `PROPTEST_CASES=1024`; `just test-servers` | yes |
| `bench` | `just bench-smoke 2048`; then `just bench --noplot` | smoke: yes; timings: no |
| `build` | `cargo build --locked --release`; upload `vdrs` | yes |

- `CARGO_BUILD_JOBS=4`: the bench and release links of Polars need the memory.
  On the 15 GB development machine, 8 jobs ran out of memory and 2 jobs held.
- The timings step writes a table of medians to the job summary.
  It uploads each bench's `estimates.json` as artifact `criterion-<run>`, kept 90 days.
- The release binary is artifact `vdrs-linux-x86_64-<sha>`, kept 14 days.
  The workflow publishes no GitHub release.

## 3. `just bench-smoke MAX_MB`

- The recipe builds both bench targets and runs `scripts/bench_smoke.py`.
- The script lists each target's benches and runs each one alone: `--bench --test --exact <name>`.
  Criterion's `--test` runs a bench once and records no timing.
- The script reads each run's peak resident memory from `wait4`.
- It prints one line per bench: status, name, peak MB, exit code.
- It exits 1 if a bench exits non-zero or its peak passes `MAX_MB`.
- One process per bench gives each bench its own peak. A shared process reports only the largest.
- Measured peaks: 58–215 MB for `core`, 0.43–0.57 GB for `app` (2026-12-08).
  The 2048 MB cap leaves room for growth and catches a bug of the `:bin` kind.

## 4. Limits

- Shared runners vary by 10–20 % or more between runs. The timings show large changes only.
  No step fails on a timing. A timing gate needs a dedicated machine.
- GitHub turns off scheduled workflows in a public repository after 60 days without activity.
  A push turns them on again.
- Actions minutes on standard runners are free for public repositories.

## 5. Not built

- A trend chart over nights (for example from the `criterion-*` artifacts).
- Mutation testing (S-74) as a nightly job.
- Builds for other targets (macOS, aarch64).

## 6. Checks

- `actionlint` and `zizmor` pass on `nightly.yml`.
- `just bench-smoke` passes locally (`melt_wide` included).
- First `workflow_dispatch` run on GitHub: all three jobs pass. Not done yet: it needs a push.
