#!/usr/bin/env bash
# Builds the web version into dist/web. Serve that folder with any static file server.
set -euo pipefail
cd "$(dirname "$0")/.."
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build" # keeps your folder names out of the app
cargo build --release --lib --target wasm32-unknown-unknown
want="$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p}' Cargo.lock)"
bg=target/tools/bin/wasm-bindgen
[ "$("$bg" --version 2>/dev/null)" = "wasm-bindgen $want" ] || cargo install wasm-bindgen-cli --version "$want" --root target/tools --locked
rm -rf dist/web; mkdir -p dist/web
"$bg" --target web --no-typescript --remove-name-section --remove-producers-section --out-dir dist/web target/wasm32-unknown-unknown/release/mecanotes.wasm
cp web/index.html web/manifest.json assets/icon.png dist/web/
if command -v wasm-opt >/dev/null; then wasm-opt -O2 -o dist/web/o.wasm dist/web/mecanotes_bg.wasm && mv dist/web/o.wasm dist/web/mecanotes_bg.wasm; fi
du -sh dist/web
