#!/bin/sh
# Builds the lab's engine room: the real smriti-core and the lab's world, compiled to
# WebAssembly, with the JavaScript glue written by wasm-bindgen into lab/pkg.
#
#   sh lab/build-engine.sh
#
# Needs rustup and cargo. wasm-bindgen-cli is installed at the version the crate pins, into
# $WASM_BINDGEN_ROOT (default: ~/.cargo) if it is not there yet.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
version=0.2.130
root=${WASM_BINDGEN_ROOT:-$HOME/.cargo}
rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
if ! "$root/bin/wasm-bindgen" --version 2>/dev/null | grep -q "$version"; then
  cargo install --locked --quiet wasm-bindgen-cli --version "$version" --root "$root"
fi
cargo build --release --locked --target wasm32-unknown-unknown --manifest-path "$here/engine/Cargo.toml"
"$root/bin/wasm-bindgen" --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$here/pkg" --out-name smriti_lab \
  "$here/engine/target/wasm32-unknown-unknown/release/smriti_lab.wasm"
ls -l "$here/pkg"
