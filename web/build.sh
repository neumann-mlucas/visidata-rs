#!/usr/bin/env bash
# Build the web demo (S-104) into target/web/demo: vdrs.js and vdrs.wasm.
# `web/build.sh check` only compiles it with `cargo check`, and writes no demo.
# It needs Emscripten (`emcc` on PATH) and the wasm32-unknown-emscripten target.
set -euo pipefail

polars=0.55.2
declare -A sha256=(
    [polars-async]=e8f484cb2db25ff605107a9f8dca8d5a47d25770cf5e04ceb75c0ef4d6bc2418
    [polars-core]=ac24a25f4c2696089bb9059e4b45338ea74833a79b9552fef066d6f2cfb3aaed
)

web=$(CDPATH='' cd -- "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
root=$(dirname "$web")
vendor=$web/vendor
out=$root/target/web/demo

command -v emcc >/dev/null || {
    echo "web/build.sh: no emcc on PATH; install emsdk: https://emscripten.org/docs/getting_started/downloads.html" >&2
    exit 1
}

# The published crates with polars.patch. The stamp skips the work when
# neither the version nor the patch changed, so cargo keeps its build.
stamp="$polars $(sha256sum <"$web/polars.patch")"
if [ "$(cat "$vendor/.stamp" 2>/dev/null || true)" != "$stamp" ]; then
    rm -rf "$vendor"
    mkdir -p "$vendor"
    for crate in "${!sha256[@]}"; do
        file=$vendor/$crate.crate
        curl -fsSL -o "$file" "https://static.crates.io/crates/$crate/$crate-$polars.crate"
        echo "${sha256[$crate]}  $file" | sha256sum --check --quiet
        tar xzf "$file" -C "$vendor"
        mv "$vendor/$crate-$polars" "$vendor/$crate"
        rm "$file"
    done
    patch --directory "$vendor" --strip 1 --fuzz 0 <"$web/polars.patch"
    echo "$stamp" >"$vendor/.stamp"
fi

target=$root/target/web/cargo
cd "$web"
if [ "${1:-}" = check ]; then
    exec cargo check --locked --target wasm32-unknown-emscripten --target-dir "$target"
fi
cargo build --locked --release --target wasm32-unknown-emscripten --target-dir "$target"

mkdir -p "$out"
built=$target/wasm32-unknown-emscripten/release
cp "$built/vdrs.js" "$built/vdrs.wasm" "$out/"
ls -l "$out"
