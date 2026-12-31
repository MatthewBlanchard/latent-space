#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LATENT_STEAM_SDK:?Provide the Steamworks SDK root}"
tmp=$(mktemp -d)
trap 'rm -- "$tmp/fixture.so" "$tmp/shim.so"; rmdir "$tmp"' EXIT
for code in fixture shim; do
    src=tests/steam-callback.cpp
    if [[ "$code" = shim ]]; then src=viewer/steam.cpp; fi
    g++ -std=c++17 -fPIC -shared -I"$LATENT_STEAM_SDK/public" "$src" -ldl -o "$tmp/$code.so"
done
python3 - "$tmp" "$LATENT_STEAM_SDK" <<'PY'
from ctypes import CDLL, create_string_buffer, c_bool, c_size_t, c_uint32, c_void_p
from pathlib import Path
from sys import argv
from subprocess import check_output
import re
root, sdk = map(Path, argv[1:])
exports = check_output(["nm","-D",sdk/"redistributable_bin/linux64/libsteam_api.so"],text=True)
names = re.findall(r"X\((\w+)\)", Path("viewer/steam.cpp").read_text())
assert names and all(" SteamAPI_"+name+"\n" in exports for name in names)
shim = CDLL(str(root/"shim.so"))
shim.latent_init.argtypes=[c_void_p,c_size_t,c_uint32]
shim.latent_init.restype=c_bool
shim.latent_request.restype=c_bool
shim.latent_poll.argtypes=[c_void_p,c_size_t]
image=(root/"fixture.so").read_bytes()
assert shim.latent_init(image,len(image),123)
out=create_string_buffer(2560)
assert shim.latent_request() and shim.latent_poll(out,len(out))==3
assert out.raw[:3]==b"abc" and shim.latent_poll(out,len(out))==0
shim.latent_cancel()
assert shim.latent_request() and shim.latent_poll(out,len(out))<0
shim.latent_cancel()
print("PASS SDK exports, embedded loader, callback ownership, cancellation and account change")
PY
