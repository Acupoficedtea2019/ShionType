#!/usr/bin/env bash
set -euo pipefail

TARGET="${1:-aarch64-apple-darwin}"
WORK_DIR="${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
cd "$WORK_DIR"

VERSION="$(node -p "require('./package.json').version")"
if [ "$TARGET" = "aarch64-apple-darwin" ]; then
  ARCH_LABEL="aarch64"
else
  ARCH_LABEL="x64"
fi

APP_PATH="src-tauri/target/${TARGET}/release/bundle/macos/ShionType.app"
DMG_DIR="src-tauri/target/${TARGET}/release/bundle/dmg"
DMG_PATH="${DMG_DIR}/ShionType_${VERSION}_${ARCH_LABEL}.dmg"
ENTITLEMENTS="src-tauri/entitlements.plist"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/shiontype-dmg-stage.XXXXXX")"
KEYCHAIN_NAME="shion-build-$$.keychain-db"
KEYCHAIN_CREATED=0

cleanup() {
  rm -rf "$STAGE_DIR"
  if [ "$KEYCHAIN_CREATED" -eq 1 ]; then
    security delete-keychain "$KEYCHAIN_NAME" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

if [ ! -d "$APP_PATH" ]; then
  echo "error: built .app bundle not found at $APP_PATH" >&2
  exit 1
fi

mkdir -p "$DMG_DIR"
rm -f "$DMG_DIR"/*.dmg

echo "==> Stripping extended attributes from $APP_PATH..."
xattr -cr "$APP_PATH"

INFO_PLIST="$APP_PATH/Contents/Info.plist"
if [ -f "$INFO_PLIST" ]; then
  echo "==> Verifying Info.plist privacy usage descriptions..."
  if ! /usr/libexec/PlistBuddy -c "Print :NSMicrophoneUsageDescription" "$INFO_PLIST" >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Add :NSMicrophoneUsageDescription string 'ShionType needs microphone access for offline speech-to-text transcription. / ShionType 需要使用麦克风采集语音并完全在本地进行语音转文字。'" "$INFO_PLIST"
  fi
  if ! /usr/libexec/PlistBuddy -c "Print :NSAppleEventsUsageDescription" "$INFO_PLIST" >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Add :NSAppleEventsUsageDescription string 'ShionType needs Accessibility access to insert transcribed text into your active app. / ShionType 需要通过辅助功能向目标应用输入框自动输入整理后的文字。'" "$INFO_PLIST"
  fi
  echo "    NSMicrophoneUsageDescription: $(/usr/libexec/PlistBuddy -c 'Print :NSMicrophoneUsageDescription' "$INFO_PLIST" 2>/dev/null || echo 'MISSING')"
  echo "    NSAppleEventsUsageDescription: $(/usr/libexec/PlistBuddy -c 'Print :NSAppleEventsUsageDescription' "$INFO_PLIST" 2>/dev/null || echo 'MISSING')"
else
  echo "warning: Info.plist not found at $INFO_PLIST" >&2
fi

sign_nested_macho() {
  local identity="$1"
  local use_runtime="$2"

  # Sign nested dylibs/so/frameworks first, deepest paths first (portable BSD awk)
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    if [[ "$f" == *.dylib ]] || [[ "$f" == *.so ]] || file "$f" | grep -q "Mach-O"; then
      if [ "$use_runtime" = "1" ]; then
        codesign --force --options runtime --timestamp --sign "$identity" "$f"
      else
        codesign --force --sign "$identity" "$f"
      fi
    fi
  done < <(find "$APP_PATH/Contents" \( -path "*/Frameworks/*" -o -path "*/Resources/*" -o -path "*/Helpers/*" -o -path "*/PlugIns/*" \) -type f | awk '{print length($0) "\t" $0}' | sort -rn | cut -f2-)

  # Sign inner executables in Contents/MacOS other than the main binary
  local main_bin
  main_bin="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP_PATH/Contents/Info.plist" 2>/dev/null || echo 'shion-type')"
  while IFS= read -r -d '' bin; do
    if [ "$(basename "$bin")" != "$main_bin" ]; then
      if [ "$use_runtime" = "1" ]; then
        codesign --force --options runtime --timestamp --sign "$identity" "$bin"
      else
        codesign --force --sign "$identity" "$bin"
      fi
    fi
  done < <(find "$APP_PATH/Contents/MacOS" -maxdepth 1 -type f -print0)
}

SIGNING_MODE="adhoc"
if [ -n "${APPLE_CERTIFICATE:-}" ] && [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
  echo "==> Track 1: Developer ID certificate detected; configuring temporary keychain..."
  CERT_P12="$STAGE_DIR/cert.p12"
  echo "$APPLE_CERTIFICATE" | base64 --decode > "$CERT_P12"
  KC_PASS="$(uuidgen)"
  security create-keychain -p "$KC_PASS" "$KEYCHAIN_NAME"
  KEYCHAIN_CREATED=1
  security set-keychain-settings -lut 21600 "$KEYCHAIN_NAME"
  security unlock-keychain -p "$KC_PASS" "$KEYCHAIN_NAME"
  security import "$CERT_P12" -k "$KEYCHAIN_NAME" -P "${APPLE_CERTIFICATE_PASSWORD:-}" -T /usr/bin/codesign -T /usr/bin/security
  security list-keychains -d user -s "$KEYCHAIN_NAME" login.keychain-db || true
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$KC_PASS" "$KEYCHAIN_NAME"
  rm -f "$CERT_P12"

  sign_nested_macho "$APPLE_SIGNING_IDENTITY" "1"
  xattr -cr "$APP_PATH"
  codesign --force --options runtime --timestamp --entitlements "$ENTITLEMENTS" --sign "$APPLE_SIGNING_IDENTITY" "$APP_PATH"
  SIGNING_MODE="developer_id"
else
  echo "==> Track 2: No Apple Developer ID Secrets set; running strict deep Ad-hoc re-signing..."
  sign_nested_macho "-" "0"
  xattr -cr "$APP_PATH"
  codesign --force --deep --sign - --entitlements "$ENTITLEMENTS" "$APP_PATH"
fi

echo "==> Verifying .app code signature strictly..."
codesign --verify --deep --strict --verbose=2 "$APP_PATH"
codesign -dv --verbose=2 "$APP_PATH" 2>&1 || true

echo "==> Staging DMG contents..."
cp -R "$APP_PATH" "$STAGE_DIR/ShionType.app"
ln -s /Applications "$STAGE_DIR/Applications"

if [ "$SIGNING_MODE" = "adhoc" ]; then
  cat > "$STAGE_DIR/首次打开指引-macOS.txt" <<'EOF'
ShionType macOS 安装与首次打开说明
========================================

1. 请将左侧 ShionType.app 拖拽到右侧 Applications（应用程序）文件夹中安装。
2. 由于本开源社区构建尚未购买 Apple Developer 付费公证证书（当前使用严格深度 Ad-hoc 签名），
   macOS Sequoia / Tahoe (15 ~ 27) 从浏览器下载后会自动附加 com.apple.quarantine 隔离标记，
   双击可能提示“已损坏 / 无法验证开发者”。

解决方法（只需执行一次）：
打开「终端 Terminal」，粘贴并回车执行以下命令后重新打开 ShionType：

  xattr -cr /Applications/ShionType.app

----------------------------------------
First Launch Guide (English)
1. Drag ShionType.app into Applications.
2. This open-source community build is deeply Ad-hoc signed without paid Apple notarization.
   If macOS Gatekeeper warns that the app is damaged/unverified, run once in Terminal:

  xattr -cr /Applications/ShionType.app
EOF
fi

echo "==> Creating compressed UDZO DMG at $DMG_PATH..."
hdiutil create \
  -volname "ShionType" \
  -srcfolder "$STAGE_DIR" \
  -ov \
  -format UDZO \
  -imagekey zlib-level=9 \
  "$DMG_PATH"

if [ "$SIGNING_MODE" = "developer_id" ]; then
  codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG_PATH"
  if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
    echo "==> Submitting DMG for Apple notarization..."
    xcrun notarytool submit "$DMG_PATH" \
      --apple-id "$APPLE_ID" \
      --password "$APPLE_PASSWORD" \
      --team-id "$APPLE_TEAM_ID" \
      --wait
    echo "==> Stapling notarization ticket to DMG..."
    xcrun stapler staple "$DMG_PATH"
    SIGNING_MODE="notarized"
  fi
fi

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### macOS Packaging Summary (v${VERSION}, ${TARGET})"
    echo "- Signing mode: \`${SIGNING_MODE}\`"
    echo "- Artifact: \`$(basename "$DMG_PATH")\`"
    if [ "$SIGNING_MODE" = "adhoc" ]; then
      echo "- Gatekeeper note (macOS 15–27): Bundle passed strict \`codesign --verify --deep --strict\`. Users on downloaded community builds should run \`xattr -cr /Applications/ShionType.app\` once after dragging to \`/Applications\`."
    fi
  } >> "$GITHUB_STEP_SUMMARY"
fi

echo "==> DMG ready ($SIGNING_MODE): $DMG_PATH"
