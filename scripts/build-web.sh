#!/usr/bin/env bash
# Makes the page of `flatline web` in target/page. The next `cargo build -p flatline` puts it in the binary.
# Needs only Rust: Rune is pinned in Cargo.toml, and what else is needed stays in target/.
set -euo pipefail
cd "$(dirname "$0")/.."
page=target/page
wasm=target/wasm32-unknown-unknown/web/flatline_web.wasm

rustup target add wasm32-unknown-unknown

# The tool must have the version of the library in Cargo.lock.
version=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;}' Cargo.lock)
bindgen=$(command -v wasm-bindgen || true)
if [[ -z $bindgen || $("$bindgen" --version) != "wasm-bindgen $version" ]]; then
    bindgen=target/tools/bin/wasm-bindgen
    if [[ ! -x $bindgen || $("$bindgen" --version) != "wasm-bindgen $version" ]]; then
        cargo install wasm-bindgen-cli --version "$version" --locked --root target/tools
    fi
fi

# Messages in the page don't have to say where this Mac keeps its files.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/flatline"
cargo rustc -p flatline-web --lib --crate-type cdylib --target wasm32-unknown-unknown --profile web --locked

rm -rf "$page.new"
"$bindgen" --target web --no-typescript --remove-name-section --out-dir "$page.new" --out-name app "$wasm"
cp crates/web/page/* "$page.new"
rm -rf "$page"
mv "$page.new" "$page"
echo "$page: $(du -sh "$page" | cut -f1), of which $(du -h "$page/app_bg.wasm" | cut -f1) is app_bg.wasm"
