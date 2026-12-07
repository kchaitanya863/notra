#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
DIST_DIR="$REPO_ROOT/dist"
APP_NAME="Notra.app"
APP_BUNDLE="$DIST_DIR/$APP_NAME"

UNIVERSAL=false
INSTALL_APP=false
INSTALL_CLI=false
OPEN_APP=false
CREATE_DMG=true

usage() {
  cat <<'EOF'
Usage: ./macos/build_macos.sh [options]

Builds a native macOS Notra.app bundle (AppKit + WKWebView + embedded notra-server + notra CLI/MCP).

Options:
  --universal     Build a universal binary (Apple Silicon arm64 + Intel x86_64)
  --install       Copy Notra.app to /Applications/Notra.app
  --install-cli   Symlink bundled `notra` CLI/MCP binary into ~/.local/bin/notra
  --open          Launch Notra.app after building
  --no-dmg        Skip creating the distributable .dmg disk image
  -h, --help      Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --universal)
      UNIVERSAL=true
      shift
      ;;
    --install)
      INSTALL_APP=true
      shift
      ;;
    --install-cli)
      INSTALL_CLI=true
      shift
      ;;
    --open)
      OPEN_APP=true
      shift
      ;;
    --no-dmg)
      CREATE_DMG=false
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: macOS builds must be run on macOS (Darwin)." >&2
  exit 1
fi

for cmd in cargo rustc swift swiftc xcrun iconutil codesign; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Error: required tool '$cmd' not found." >&2
    if [[ "$cmd" == "swift" || "$cmd" == "swiftc" || "$cmd" == "xcrun" || "$cmd" == "iconutil" ]]; then
      echo "Install Xcode Command Line Tools with: xcode-select --install" >&2
    elif [[ "$cmd" == "cargo" || "$cmd" == "rustc" ]]; then
      echo "Install Rust with: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    fi
    exit 1
  fi
done

if [[ "$CREATE_DMG" == true ]] && ! command -v hdiutil >/dev/null 2>&1; then
  echo "Error: required tool 'hdiutil' not found." >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET="13.0"
SDK_PATH="$(xcrun --show-sdk-path)"
HOST_ARCH="$(uname -m)"

TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/notra-macos-build.XXXXXX")"
cleanup() {
  rm -rf "$TMP_WORK"
}
trap cleanup EXIT

cd "$REPO_ROOT"

if [[ "$UNIVERSAL" == true ]]; then
  for cmd in rustup lipo; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
      echo "Error: '$cmd' is required for --universal builds." >&2
      exit 1
    fi
  done

  echo "==> Ensuring Rust targets (aarch64-apple-darwin, x86_64-apple-darwin)..."
  rustup target add aarch64-apple-darwin x86_64-apple-darwin

  echo "==> Building notra-server + notra CLI (arm64 + x86_64 release)..."
  cargo build --release -p notra-server -p notra-cli --target aarch64-apple-darwin
  cargo build --release -p notra-server -p notra-cli --target x86_64-apple-darwin

  SERVER_BIN="$TMP_WORK/notra-server"
  lipo -create \
    "$REPO_ROOT/target/aarch64-apple-darwin/release/notra-server" \
    "$REPO_ROOT/target/x86_64-apple-darwin/release/notra-server" \
    -output "$SERVER_BIN"

  CLI_BIN="$TMP_WORK/notra"
  lipo -create \
    "$REPO_ROOT/target/aarch64-apple-darwin/release/notra" \
    "$REPO_ROOT/target/x86_64-apple-darwin/release/notra" \
    -output "$CLI_BIN"

  echo "==> Compiling Notra Swift launcher (arm64 + x86_64)..."
  swiftc -O -swift-version 5 \
    -sdk "$SDK_PATH" \
    -target arm64-apple-macos13.0 \
    -framework Cocoa -framework WebKit \
    "$SCRIPT_DIR/main.swift" \
    -o "$TMP_WORK/Notra-arm64"

  swiftc -O -swift-version 5 \
    -sdk "$SDK_PATH" \
    -target x86_64-apple-macos13.0 \
    -framework Cocoa -framework WebKit \
    "$SCRIPT_DIR/main.swift" \
    -o "$TMP_WORK/Notra-x86_64"

  LAUNCHER_BIN="$TMP_WORK/Notra"
  lipo -create \
    "$TMP_WORK/Notra-arm64" \
    "$TMP_WORK/Notra-x86_64" \
    -output "$LAUNCHER_BIN"

  ARCH_LABEL="universal"
else
  if [[ "$HOST_ARCH" == "arm64" ]]; then
    SWIFT_TARGET="arm64-apple-macos13.0"
  elif [[ "$HOST_ARCH" == "x86_64" ]]; then
    SWIFT_TARGET="x86_64-apple-macos13.0"
  else
    echo "Error: unsupported macOS architecture '$HOST_ARCH'." >&2
    exit 1
  fi

  echo "==> Building notra-server + notra CLI ($HOST_ARCH release)..."
  cargo build --release -p notra-server -p notra-cli
  SERVER_BIN="$REPO_ROOT/target/release/notra-server"
  CLI_BIN="$REPO_ROOT/target/release/notra"

  echo "==> Compiling Notra Swift launcher ($SWIFT_TARGET)..."
  LAUNCHER_BIN="$TMP_WORK/Notra"
  swiftc -O -swift-version 5 \
    -sdk "$SDK_PATH" \
    -target "$SWIFT_TARGET" \
    -framework Cocoa -framework WebKit \
    "$SCRIPT_DIR/main.swift" \
    -o "$LAUNCHER_BIN"

  ARCH_LABEL="$HOST_ARCH"
fi

echo "==> Generating macOS AppIcon.icns..."
ICONSET_DIR="$TMP_WORK/AppIcon.iconset"
ICNS_PATH="$TMP_WORK/AppIcon.icns"
swift "$SCRIPT_DIR/generate_icon.swift" "$ICONSET_DIR"
iconutil -c icns "$ICONSET_DIR" -o "$ICNS_PATH"

echo "==> Assembling $APP_BUNDLE..."
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$LAUNCHER_BIN" "$APP_BUNDLE/Contents/MacOS/Notra"
cp "$SERVER_BIN" "$APP_BUNDLE/Contents/MacOS/notra-server"
cp "$CLI_BIN" "$APP_BUNDLE/Contents/MacOS/notra"
chmod +x \
  "$APP_BUNDLE/Contents/MacOS/Notra" \
  "$APP_BUNDLE/Contents/MacOS/notra-server" \
  "$APP_BUNDLE/Contents/MacOS/notra"

cp "$SCRIPT_DIR/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
printf 'APPL????' > "$APP_BUNDLE/Contents/PkgInfo"

cp -R "$REPO_ROOT/web" "$APP_BUNDLE/Contents/Resources/web"
cp "$ICNS_PATH" "$APP_BUNDLE/Contents/Resources/AppIcon.icns"

echo "==> Ad-hoc code signing $APP_NAME..."
codesign --force --deep --sign - "$APP_BUNDLE"

DMG_PATH="$DIST_DIR/Notra-macOS-$ARCH_LABEL.dmg"
if [[ "$CREATE_DMG" == true ]]; then
  echo "==> Creating DMG image at $DMG_PATH..."
  DMG_STAGE="$TMP_WORK/dmg_stage"
  mkdir -p "$DMG_STAGE"
  cp -R "$APP_BUNDLE" "$DMG_STAGE/$APP_NAME"
  ln -s /Applications "$DMG_STAGE/Applications"
  rm -f "$DMG_PATH"
  hdiutil create \
    -volname "Notra" \
    -srcfolder "$DMG_STAGE" \
    -ov \
    -format UDZO \
    "$DMG_PATH" >/dev/null
fi

FINAL_APP="$APP_BUNDLE"
if [[ "$INSTALL_APP" == true ]]; then
  echo "==> Installing $APP_NAME to /Applications/$APP_NAME..."
  rm -rf "/Applications/$APP_NAME"
  cp -R "$APP_BUNDLE" "/Applications/$APP_NAME"
  FINAL_APP="/Applications/$APP_NAME"
fi

if [[ "$INSTALL_CLI" == true ]]; then
  LOCAL_BIN="$HOME/.local/bin"
  mkdir -p "$LOCAL_BIN"
  ln -sf "$FINAL_APP/Contents/MacOS/notra" "$LOCAL_BIN/notra"
  echo "==> Installed CLI/MCP symlink at $LOCAL_BIN/notra"
  case ":$PATH:" in
    *":$LOCAL_BIN:"*) ;;
    *)
      echo "Note: add $LOCAL_BIN to your PATH (e.g. export PATH=\"\$HOME/.local/bin:\$PATH\")."
      ;;
  esac
fi

echo ""
echo "Build complete:"
echo "  App bundle: $FINAL_APP"
echo "  CLI / MCP:  $FINAL_APP/Contents/MacOS/notra"
if [[ "$CREATE_DMG" == true ]]; then
  echo "  Disk image: $DMG_PATH"
fi

if [[ "$OPEN_APP" == true ]]; then
  echo "==> Launching $FINAL_APP..."
  open "$FINAL_APP"
fi
