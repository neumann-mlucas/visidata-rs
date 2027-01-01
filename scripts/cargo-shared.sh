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

# Lock fd 9 (flock(2)) for this script. macOS has no `flock` command, and
# `just setup` needs Python anyway. Exit 75: another run holds the lock.
lock() {
    python3 -c '
import fcntl, signal, sys
signal.signal(signal.SIGINT, signal.SIG_DFL)
try:
    fcntl.flock(9, fcntl.LOCK_EX | (fcntl.LOCK_NB if sys.argv[1] == "try" else 0))
except BlockingIOError:
    sys.exit(75)
' "$1"
}

command -v python3 >/dev/null || {
    echo "cargo-shared: no python3 on PATH; it locks the shared target" >&2
    exit 1
}
exec 9>"$target/.vdrs-lock"
code=0
lock try || code=$?
if [ "$code" = 75 ]; then
    echo "cargo-shared: waiting for the build or test run of $(cat "$target/.vdrs-root" 2>/dev/null || echo 'another checkout')" >&2
    lock wait
elif [ "$code" != 0 ]; then
    exit "$code"
fi

if [ "$(cat "$target/.vdrs-root" 2>/dev/null || true)" != "$root" ]; then
    touch "$root/src/lib.rs"
    printf '%s\n' "$root" >"$target/.vdrs-root"
fi

# cargo and the test binaries keep fd 9, so the lock holds until they exit
exec cargo "$@"
