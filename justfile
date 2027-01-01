# Test tools and builds live in the user cache, not next to the checkout, so
# the checkout and every worktree find the same ones. `just setup` fills it.
cache := cache_directory() / "vdrs"
visidata_rev := "5f67ff8af28c59a8f7429e396601606f2ac8dd47"
# Golden cases compare against these; CI installs the same DuckDB.
polars_version := "2.1.0"
export VDRS_VISIDATA := env("VDRS_VISIDATA", cache / "visidata")
export VDRS_PYTHON := env("VDRS_PYTHON", cache / "venv/bin/python")
export CARGO_TARGET_DIR := env("CARGO_TARGET_DIR", cache / "target")
# Every recipe that builds goes through it: one run at a time in the shared
# target, and a rebuild of this crate when another checkout built last.
cargo := quote(justfile_directory() / "scripts/cargo-shared.sh")
export VDRS_BENCH_DATA := env("VDRS_BENCH_DATA", cache / "bench")
export VDRS_BENCH_BIG := env("VDRS_BENCH_BIG", cache / "bench-big")
# The macOS default is a long path behind a symlink: it cuts status lines short,
# and a session names the real path. The tests expect neither.
export TMPDIR := if os() == "macos" { "/private/tmp" } else { env("TMPDIR", "/tmp") }
# A missing corpus, DuckDB CLI or polars fails the tests instead of skipping them.
export VDRS_REQUIRE_TOOLS := "1"
# Property tests draw the same cases in every run, so a red push is about that
# push. Nightly sets its run id as the seed and searches new cases.
export PROPTEST_RNG_SEED := env("PROPTEST_RNG_SEED", "0")

default:
    @just --list --unsorted

# Fetch the pinned VisiData checkout and a Python venv with polars; check duckdb.
# Rerun-safe. A VDRS_VISIDATA or VDRS_PYTHON you set yourself is only checked.
[group('setup')]
[doc('Fetch the pinned VisiData checkout and polars venv; check duckdb. Rerun-safe')]
setup:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$VDRS_VISIDATA" = "{{cache}}/visidata" ]; then
        if [ "$(git -C "$VDRS_VISIDATA" rev-parse HEAD 2>/dev/null)" != "{{visidata_rev}}" ]; then
            rm -rf "$VDRS_VISIDATA"
            git init -q "$VDRS_VISIDATA"
            git -C "$VDRS_VISIDATA" fetch -q --depth 1 https://github.com/saulpw/visidata {{visidata_rev}}
            git -C "$VDRS_VISIDATA" checkout -q FETCH_HEAD
        fi
    elif [ ! -d "$VDRS_VISIDATA/tests" ]; then
        echo "setup: VDRS_VISIDATA=$VDRS_VISIDATA has no tests/ folder" >&2
        exit 1
    fi
    if [ "$VDRS_PYTHON" = "{{cache}}/venv/bin/python" ]; then
        if ! "$VDRS_PYTHON" -c "import polars; assert polars.__version__ == '{{polars_version}}'" 2>/dev/null; then
            python3 -m venv "{{cache}}/venv"
            "{{cache}}/venv/bin/pip" install -q --disable-pip-version-check "polars=={{polars_version}}"
        fi
    elif ! "$VDRS_PYTHON" -c "import polars" 2>/dev/null; then
        echo "setup: VDRS_PYTHON=$VDRS_PYTHON can't import polars" >&2
        exit 1
    fi
    if ! duckdb --version >/dev/null 2>&1; then
        echo "setup: install the DuckDB CLI on PATH: https://duckdb.org/docs/installation" >&2
        exit 1
    fi
    echo "setup: VisiData {{visidata_rev}} at $VDRS_VISIDATA, polars in $VDRS_PYTHON, $(duckdb --version)"

[group('setup')]
[doc('Debug build')]
build:
    {{cargo}} build --locked

# no doctests in the crate, so nextest covers everything; with the fake
# generators (S-70), which are off in a plain build
[positional-arguments]
[group('test')]
[doc('nextest with the fake generators; ARGS go to nextest')]
test *ARGS:
    {{cargo}} nextest run --locked --features fake "$@"

[group('test')]
[doc('rustfmt check and clippy -D warnings, with and without the opt-in features')]
lint:
    cargo fmt --all -- --check
    # with and without the opt-in features (postgres, s3, fake): neither build may rot
    {{cargo}} clippy --locked --no-deps --all-targets --features bench -- -D warnings
    {{cargo}} clippy --locked --no-deps --all-targets --all-features -- -D warnings

# Advisories, licenses, sources (deny.toml). It fetches the RustSec database.
[group('test')]
[doc('cargo deny: advisories, licenses, sources (deny.toml)')]
deny:
    cargo deny --locked check

# The Postgres and S3 unit tests compile only with their features. Tests
# that need a live server skip here (S-72: `just test-servers`).
[group('test')]
[doc('Postgres and S3 unit tests, which compile only with their features')]
test-features:
    {{cargo}} nextest run --locked --all-features -E 'test(/^pg::|^reader::s3::/)'

# Full gate for CI and the final check before a PR
[group('test')]
[doc('Full gate for CI and the final check before a PR')]
check *ARGS: lint deny (test ARGS) test-features

# Tests left out of `check-fast`: goldens, generated scripts, the monkey, the
# replay corpus, a DuckDB scenario, and a test on a 270 MB CSV.
slow := "test(/^app::(corpus|golden|generated|monkey)::/) | test(=app::scenario::edit::sql_describe_pivot_uniform_copy) | test(=app::scenario::files::late_bad_row_fails_the_load_not_the_first_screen)"

# Lint, then tests without the slow ones and with 16 proptest cases.
# Agent done-gate: run it while iterating and before a commit
[group('test')]
[doc('Agent done-gate: lint, then every test but the slow ones, 16 proptest cases')]
check-fast: lint
    PROPTEST_CASES=16 {{cargo}} nextest run --locked --features fake -E 'not ({{slow}})'

# Write the bench tables (S-62) to VDRS_BENCH_DATA with DuckDB: `bench`
# (1M rows) and `wide` (10k rows, 300 columns of 1 to 7 digits).
# Values come from hash(id), so every run writes the same rows. Rerun-safe.
# Why: numbers from two days compare only on the same data.
[group('bench')]
[doc('Write the 1M-row bench and 10k x 300 wide tables (CSV, Parquet). Rerun-safe')]
bench-data:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "$VDRS_BENCH_DATA"
    for ext in csv parquet; do
        out=$VDRS_BENCH_DATA/bench.$ext
        [ -s "$out" ] && continue
        just _bench-table "$out" 1000000
    done
    cols=$(seq 1 300 | sed 's/.*/hash(i * &) % pow(10, & % 7 + 1)::UBIGINT AS c&/' | paste -sd,)
    for ext in csv parquet; do
        out=$VDRS_BENCH_DATA/wide.$ext
        [ -s "$out" ] && continue
        duckdb -c "COPY (SELECT $cols FROM range(1, 10001) t(i) ORDER BY i) TO '$out'"
        echo "bench-data: $out"
    done

# Build the bench targets TARGETS (app, core, big) and print their executables.
[positional-arguments]
_bench-exe +TARGETS:
    #!/usr/bin/env bash
    set -euo pipefail
    args=()
    for t in "$@"; do args+=(--bench "$t"); done
    {{cargo}} bench --locked --features bench "${args[@]}" --no-run --message-format=json \
        | jq -r 'select(.executable != null and .target.kind == ["bench"]) | .executable'

# The 10M-row CSV (about 0.7 GB) of the big-file gate, written once.
_bench-big-data:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "$VDRS_BENCH_BIG"
    [ -s "$VDRS_BENCH_BIG/bench.csv" ] || just _bench-table "$VDRS_BENCH_BIG/bench.csv" 10000000

_need-samply:
    @command -v samply >/dev/null || { echo "install samply: cargo install --locked samply" >&2; exit 1; }

# The `bench` table with ROWS rows, written to OUT (format from its extension).
_bench-table OUT ROWS:
    @duckdb -c "COPY ( \
        SELECT i AS id, 'name_' || i AS name, i % 7 AS grp, \
            'cat_' || hash(i) % 1000 AS cat, \
            round((hash(i * 31) % 1000000) / 100.0, 2) AS amt, \
            TIMESTAMP '2020-01-01' + to_seconds((hash(i * 17) % 157680000)::BIGINT) AS ts, \
            hash(i * 7) % 2 = 0 AS flag \
        FROM range(1, {{ROWS}} + 1) t(i) ORDER BY i \
    ) TO '{{OUT}}'"
    @echo "bench table: {{OUT}}"

# Why: shows whether a code change made one operation faster or slower.
# Criterion benches: benches/core.rs (library paths, 100k rows) and
# benches/app.rs (key path on the 1M-row tables, S-62). ARGS go to criterion:
# a name filter, or `--save-baseline a`, then `--baseline a` to compare runs.
# Run on an idle machine: other load moves the numbers.
[positional-arguments]
[group('bench')]
[doc('Criterion benches (app, core); ARGS go to criterion. Idle machine')]
bench *ARGS: bench-data
    {{cargo}} bench --locked --features bench --bench app --bench core -- "$@"

# Why: the only bench gate in CI. A shared runner is too noisy for timings, but a
# memory blow-up (a melt took 7.3 GB once) shows on any machine.
# Every bench once (criterion `--test`), each in its own process: fails on a
# panic or when a bench's peak memory passes MAX_MB (S-79). No timings.
[group('bench')]
[doc('Every bench once; fails on a panic or a peak over MAX_MB. No timings')]
bench-smoke MAX_MB="2048": bench-data
    #!/usr/bin/env bash
    set -euo pipefail
    python3 scripts/bench_smoke.py {{MAX_MB}} $(just _bench-exe app core)

# Why: checks the claim that vdrs is faster than VisiData, start and save
# included, and that both write the same rows. Run it before a release.
# vdrs against VisiData: the benches/vd workflows in batch mode on the 1M-row
# bench table (`bench-data`). Run on an idle machine; it takes minutes.
[group('bench')]
[doc('vdrs against VisiData on the benches/vd workflows. Idle machine, minutes')]
bench-vd RUNS="3": bench-data
    #!/usr/bin/env bash
    set -euo pipefail
    # the bench profile, as bench-big: release without LTO, and its build is cached
    {{cargo}} build --locked --profile bench --bin vdrs
    python3 scripts/bench_vd.py "$CARGO_TARGET_DIR/release/vdrs" "$VDRS_BENCH_DATA/bench.csv" benches/vd {{RUNS}}

# Why: a picture of the real program, that anyone can record again after a UI change.
# Record the GIFs of the README into docs/screens (scripts/demo_gifs.py): NAMES,
# or all. Needs uv and fontconfig. Run it on an idle machine: the GIFs play in real time.
[positional-arguments]
[group('goldens')]
[doc('Record the README GIFs with the bench-profile build; needs uv. Idle machine')]
demo-gifs *NAMES:
    #!/usr/bin/env bash
    set -euo pipefail
    {{cargo}} build --locked --profile bench --bin vdrs
    uv run scripts/demo_gifs.py "$CARGO_TARGET_DIR/release/vdrs" docs/screens "$@"

# Why: the pass or fail limits for files up to 1 GiB, in time and memory. One
# process per step, because criterion cannot give the peak memory of a step.
# The big-file gate of S-82 (S-83): write the 10M-row CSV (about 0.7 GB) to
# VDRS_BENCH_BIG once, run each gate step twice in its own process, and print
# the results table for S-82. Refuses to run on a busy machine. Needs 16 GB. Takes minutes.
[group('bench')]
[doc('S-82 big-file gate on a 10M-row CSV; needs 16 GB and an idle machine')]
bench-big: _bench-big-data
    python3 scripts/bench_big.py "$(just _bench-exe big)" "$VDRS_BENCH_BIG/bench.csv"

# Why: `bench` and `bench-big` say what is slow; this shows where the time goes.
# Not in the timed runs, so the profiler costs them nothing.
# Record NAME in bench target TARGET under samply, a sampling CPU profiler
# (cargo install --locked samply). For `app` and `core`, NAME filters the
# criterion benches. For `big`, it is a bench-big step on the 10M-row CSV (S-88).
[group('bench')]
[doc('Profile a bench under samply: `profile freq_cat`, or `profile sort big` for a bench-big step')]
profile NAME TARGET="app": _need-samply
    #!/usr/bin/env bash
    set -euo pipefail
    if [ {{quote(TARGET)}} = big ]; then
        just _bench-big-data
        exec samply record "$(just _bench-exe big)" {{quote(NAME)}} "$VDRS_BENCH_BIG/bench.csv"
    fi
    just bench-data
    exec samply record "$(just _bench-exe {{quote(TARGET)}})" --bench --profile-time 10 {{quote(NAME)}}

# Line coverage of the test run (cargo install cargo-llvm-cov), HTML report.
# Set VDRS_PYTHON to cover the Python export too. Without rustup's
# llvm-tools, the system's llvm-cov/llvm-profdata stand in.
[group('coverage')]
[doc('Line coverage of the test run, HTML report (cargo-llvm-cov)')]
cov *ARGS: (_llvm-cov "--html" ARGS)

# CI coverage gate: fails when line coverage falls below MIN percent, with a
# per-file summary. It counts product code: test files are left out, but not
# the `mod tests` blocks inside product files. Servers stay off, so the Postgres and S3 tests that need
# one skip (S-72). It leaves out `bench`: that feature sends state to a temp
# dir, which breaks the pty tests that read XDG_STATE_HOME.
COV_TESTS := '/(tests|props|scenario|golden|generated|monkey)(\.rs$|/)|/tests/'

[group('coverage')]
[doc('CI coverage gate: fails below MIN percent line coverage')]
cov-gate MIN: (_llvm-cov "--features" "postgres,s3,fake" "--ignore-filename-regex" quote(COV_TESTS) "--fail-under-lines" MIN)

_llvm-cov *ARGS:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! rustup component list --installed 2>/dev/null | grep -q llvm-tools; then
        export LLVM_COV=${LLVM_COV:-$(command -v llvm-cov)} LLVM_PROFDATA=${LLVM_PROFDATA:-$(command -v llvm-profdata)}
    fi
    {{cargo}} llvm-cov nextest --locked {{ARGS}}

# Start the Postgres and S3 test servers in Docker (S-72). Rerun-safe.
[group('servers')]
[doc('Start the Postgres and S3 test servers in Docker. Rerun-safe')]
servers:
    scripts/servers.sh up

# Remove the test server containers.
[group('servers')]
[doc('Remove the test server containers')]
servers-down:
    scripts/servers.sh down

# `just check` and CI skip the tests that need a live server (S-72).
# Run them against fresh containers; needs Docker.
[group('servers')]
[doc('Postgres, S3 and replay tests against fresh containers; needs Docker')]
test-servers:
    #!/usr/bin/env bash
    set -euo pipefail
    scripts/servers.sh up
    trap 'scripts/servers.sh down' EXIT
    eval "$(scripts/servers.sh env)"
    {{cargo}} nextest run --all-features -E 'test(/^pg::|^reader::s3::|^app::corpus::/)'

# Write tests/vd_local goldens by running each script (or the named ones) in
# VisiData, from the $VDRS_VISIDATA checkout. Review the diff before committing.
[group('goldens')]
[doc('Write tests/vd_local goldens with VisiData; review the diff')]
vd-golden *NAMES:
    #!/usr/bin/env bash
    set -euo pipefail
    vd=$VDRS_VISIDATA
    names=({{NAMES}})
    if [ ${#names[@]} -eq 0 ]; then
        for f in tests/vd_local/*.vd tests/vd_local/*.vdj tests/vd_local/*.vdx; do
            [ -e "$f" ] && names+=("$(basename "${f%.*}")")
        done
    fi
    mkdir -p tests/vd_local/golden
    VD_TESTTMP=$(mktemp -d)
    export VD_TESTTMP NO_COLOR=1
    trap 'rm -rf "$VD_TESTTMP"' EXIT
    for n in "${names[@]}"; do
        f=$(ls tests/vd_local/"$n".vd* | head -1)
        out=$(PYTHONPATH=$vd python3 -m visidata --config $vd/tests/.visidatarc \
            --visidata-dir $vd/tests/.visidata --batch -p "$f" -o "tests/vd_local/golden/$n.tsv" 2>&1) || true
        if grep -q "replay aborted" <<<"$out" || [ ! -s "tests/vd_local/golden/$n.tsv" ]; then
            echo "FAILED $n: $out" >&2
            rm -f "tests/vd_local/golden/$n.tsv"
        else
            echo "golden: $n"
        fi
    done

# Write tests/vd_local/savers with VisiData's savers; review the diff
[group('goldens')]
vd-savers:
    #!/usr/bin/env bash
    set -euo pipefail
    cd tests/vd_local/savers
    for ext in psv usv txt lsv jsonla md html fixed; do
        PYTHONPATH=$VDRS_VISIDATA $VDRS_PYTHON -m visidata --config /dev/null \
            --visidata-dir "$(mktemp -d)" --batch a.csv -o "a.$ext"
    done

# Build vdrs for the browser into target/web/demo (S-104). It needs emsdk's
# `emcc` on PATH and `rustup target add wasm32-unknown-emscripten`. The first
# build takes many minutes.
[group('web demo')]
[doc('Build the web demo into target/web/demo; needs emcc')]
web-build:
    web/build.sh

# `cargo check` of the same sources: about 2 minutes from nothing
[group('web demo')]
[doc('Check that vdrs compiles for the browser; needs emcc')]
web-compiles:
    web/build.sh check

# Replay each recording of docs/workflows.html in that build
[group('web demo')]
[doc('Compare each recorded screen of the guide with the web demo; needs node')]
web-check:
    node web/check.mjs

# The guide with the demo, as published: target/web/site
[group('web demo')]
[doc('Assemble the site into target/web/site: docs/ and the web demo')]
web-site:
    rm -rf target/web/site
    cp -r docs target/web/site
    cp -r target/web/demo target/web/site/demo
