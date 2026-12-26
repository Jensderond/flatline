#!/usr/bin/env bash
# Draws the images of README.md again, in docs/. All data in them is made up: crates/ui/examples/demo.
set -euo pipefail
cd "$(dirname "$0")/.."
drawings=$(mktemp -d)
trap 'rm -rf "$drawings"' EXIT

# A release build has no --snap.
cargo build --locked -p flatline-ui --example demo

# draw <name> <state> [key...]: presses the keys once the line is drawn, and draws the window with nothing under the mouse.
draw() {
    local name=$1 state=$2 script='{"t":1.2,"type":"move","x":-5,"y":-5}' key
    shift 2
    for key in "$@"; do script+=",{\"t\":1.3,\"type\":\"key\",\"name\":\"$key\"}"; done
    echo "[$script]" > "$drawings/$name.json"
    if [[ -n $state ]]; then export STATE=$state; else unset STATE; fi
    target/debug/examples/demo --size 1200x780 --scale 2 --at 2.2 --script "$drawings/$name.json" \
        --snap "$drawings/$name.png"
    swift scripts/window-frame.swift "$drawings/$name.png" "docs/$name.png"
}

# The icon without the empty edge that a Mac icon has.
sed 's/viewBox="0 0 1024 1024"/viewBox="100 100 824 824"/' assets/icon/icon.svg > docs/logo.svg
draw findings ''
draw compare fixed d
draw trace '' Enter
ls -l docs
