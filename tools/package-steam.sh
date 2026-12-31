#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LATENT_STEAM_SDK:?Set the Steamworks SDK root containing public/steam and redistributable_bin}"
: "${LATENT_STEAM_APP_ID:?Set the Steam AppID}"
: "${LATENT_STEAM_URL:?Set the official wss endpoint}"
[[ "$(uname -sm)" == 'Linux x86_64' ]]
[[ "$LATENT_STEAM_APP_ID" =~ ^[1-9][0-9]{0,9}$ && "$LATENT_STEAM_APP_ID" -le 4294967295 ]]
[[ "$LATENT_STEAM_URL" =~ ^wss://[a-zA-Z0-9.-]+(:[0-9]+)?/ws$ ]]
export LATENT_STEAM_SDK="$(realpath "$LATENT_STEAM_SDK")"
test -s "$LATENT_STEAM_SDK/redistributable_bin/linux64/libsteam_api.so"
unset LATENT_STEAM_PUBLISHER_KEY
cargo build --release --locked --features steam-client --bin agentic-space
out="${CARGO_TARGET_DIR:-target}"
install -Dm755 "$out/release/agentic-space" "$out/steam-depot/LatentSpace"
echo "$out/steam-depot/LatentSpace"
