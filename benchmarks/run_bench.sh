#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

CMD="${1:-serve}"
if [ "$#" -gt 0 ]; then
  shift
fi

echo "[shion_bench] Building release shion_bench binary..."
cargo build --release --manifest-path "src-tauri/Cargo.toml" --bin shion_bench

BIN_PATH="$REPO_ROOT/src-tauri/target/release/shion_bench"
if [ "$CMD" = "serve" ]; then
  exec "$BIN_PATH" serve --open "$@"
else
  exec "$BIN_PATH" "$CMD" "$@"
fi
