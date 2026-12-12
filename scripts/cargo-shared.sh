#!/usr/bin/env bash
# Run cargo in the target dir that the checkout and every worktree share
# (CARGO_TARGET_DIR in the justfile). Usage: cargo-shared.sh <cargo args>
#
# Every worktree builds visidata_rs with the same artifact hash. Cargo checks
# the current worktree's file times, so a binary that another worktree built
# later can look up to date here, and the tests then run the other branch's
# code. This script fixes both ways that happen:
#   - A lock: one build or test run at a time, so no run replaces the binaries
#     of another run in the middle of it.
#   - When the last build came from another checkout, it touches src/lib.rs.
#     Only this crate builds again; the dependencies stay shared.
set -euo pipefail

target=${CARGO_TARGET_DIR:?cargo-shared: CARGO_TARGET_DIR is unset}
root=$(CDPATH='' cd -- "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
mkdir -p "$target"

exec 9>"$target/.vdrs-lock"
if ! flock -n 9; then
    echo "cargo-shared: waiting for the build or test run of $(cat "$target/.vdrs-root" 2>/dev/null || echo 'another checkout')" >&2
    flock 9
fi

if [ "$(cat "$target/.vdrs-root" 2>/dev/null || true)" != "$root" ]; then
    touch "$root/src/lib.rs"
    printf '%s\n' "$root" >"$target/.vdrs-root"
fi

# cargo and the test binaries keep fd 9, so the lock holds until they exit
exec cargo "$@"
