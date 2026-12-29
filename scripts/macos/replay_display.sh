#!/usr/bin/env bash
# Build the presentation probe separately from the shipping app.
set -euo pipefail

if [[ $# != 2 || ! -f "$1" || -e "$2" || -L "$2" ]]; then
    echo "Usage: $0 <existing.replay> <new.csv>" >&2
    exit 2
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
source_dir="$root/tools/xtask/src/replay/metal"
out="$target/release/display-replay"
mkdir -p "$out"
cargo rustc --manifest-path "$root/Cargo.toml" --target-dir "$target" \
    --locked --release -p xtask --lib --crate-type staticlib
xcrun swiftc -swift-version 6 -O -parse-as-library -module-name Stellar \
    -import-objc-header "$source_dir/Display.h" "$source_dir/Display.swift" \
    "$target/release/libxtask.a" -framework AppKit -framework Metal \
    -framework QuartzCore -framework Security -framework SystemConfiguration \
    -lbsm -lc++ -o "$out/Stellar"
exec "$out/Stellar" "$1" "$2"
