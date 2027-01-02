#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Linux ]] || { echo 'Build the Linux viewer on Linux.' >&2; exit 1; }
cargo build --release --locked --features desktop --bin astraorba
out="${CARGO_TARGET_DIR:-target}"
mkdir -p "$out/steam-linux"
install -m 755 "$out/release/astraorba" "$out/steam-linux/AstraOrba"
echo "$out/steam-linux/AstraOrba"
