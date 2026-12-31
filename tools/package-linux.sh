#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Linux ]] || { echo 'Build the Linux viewer on Linux.' >&2; exit 1; }
cargo build --release --locked --features desktop --bin agentic-space
out="${CARGO_TARGET_DIR:-target}"
mkdir -p "$out/steam-linux"
install -m 755 "$out/release/agentic-space" "$out/steam-linux/LatentSpace"
echo "$out/steam-linux/LatentSpace"
