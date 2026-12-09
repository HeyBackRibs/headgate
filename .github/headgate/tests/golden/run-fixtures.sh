#!/usr/bin/env bash
set -euo pipefail
SD="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SD/../../../.." && pwd)"
BIN="${HEADGATECTL_BIN:-$ROOT/tools/headgatectl/target/release/headgatectl}"
if [ ! -x "$BIN" ]; then
  cargo build --release --manifest-path "$ROOT/tools/headgatectl/Cargo.toml"
else
  for f in "$ROOT"/tools/headgatectl/Cargo.toml "$ROOT"/tools/headgatectl/src/*.rs; do
    [ "$f" -nt "$BIN" ] && { cargo build --release --manifest-path "$ROOT/tools/headgatectl/Cargo.toml"; break; }
  done
fi
exec "$BIN" parity --fixtures "$SD/fixtures"
