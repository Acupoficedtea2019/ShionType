#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Checking prerequisites (Node.js, Rust, Xcode CLI tools)..."
command -v node >/dev/null 2>&1 || { echo "Please install Node.js first."; exit 1; }
command -v cargo >/dev/null 2>&1 || { echo "Please install Rust (rustup) first."; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "Installing Xcode Command Line Tools..."; xcode-select --install; exit 1; }

ARCH="$(uname -m)"
if [ "$ARCH" = "arm64" ]; then
  TARGET="aarch64-apple-darwin"
else
  TARGET="x86_64-apple-darwin"
fi

echo "==> Adding Rust target: $TARGET"
rustup target add "$TARGET"

echo "==> Installing npm dependencies..."
npm ci

echo "==> Building frontend (dist/)..."
npm run build

echo "==> Running Rust unit tests..."
cargo test --release --manifest-path src-tauri/Cargo.toml --target "$TARGET"

echo "==> Building macOS .app and .dmg..."
npm run tauri build -- --target "$TARGET" --bundles dmg

DMG_PATH="$(find src-tauri/target/"$TARGET"/release/bundle/dmg -maxdepth 1 -name '*.dmg' | head -n 1)"
echo ""
echo "==> Done! macOS DMG ready at:"
echo "    $DMG_PATH"
echo "    Double-click to drag ShionType into Applications."
echo "    (If unsigned warning appears on first launch, right-click Open -> Open, or run:"
echo "     xattr -cr /Applications/ShionType.app)"
