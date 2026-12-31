#!/usr/bin/env bash
# Local TLS 1.3 relay and scoped TCP counters for tests/soak.mjs.
set -eu
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export SOAK_TLS_KEY="$root/server.key" NODE_EXTRA_CA_CERTS="$root/ca.pem"
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$SOAK_TLS_KEY" \
  -out "$NODE_EXTRA_CA_CERTS" -subj /CN=localhost \
  -addext subjectAltName=IP:127.0.0.1 -days 2 2>"$root/openssl.log" || {
    cat "$root/openssl.log" >&2
    exit 1
  }
node tests/soak.mjs "$@"
