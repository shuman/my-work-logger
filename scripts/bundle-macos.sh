#!/usr/bin/env bash
set -euo pipefail

APP_NAME="My Work Logger"
BIN_NAME="my-work-logger"
BUNDLE_ID="dev.myworklogger.app"
VERSION="0.1.0"

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/$APP_NAME.app"
ICON_SRC="$ROOT_DIR/assets/app-icon.png"
INSTALL=false

if [[ "${1:-}" == "--install" ]]; then
  INSTALL=true
fi

# Ensure cargo is on PATH
if [[ -f "$HOME/.cargo/env" ]]; then
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi

echo "==> Building optimized release binary..."
cd "$ROOT_DIR"
cargo build --release

echo "==> Assembling macOS bundle at $APP_DIR..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$ROOT_DIR/target/release/$BIN_NAME" "$APP_DIR/Contents/MacOS/$BIN_NAME"
chmod +x "$APP_DIR/Contents/MacOS/$BIN_NAME"

# Build complete Retina macOS .icns from assets/app-icon.png (16..1024px)
if [[ ! -f "$ICON_SRC" ]]; then
  echo "Error: Missing $ICON_SRC" >&2
  exit 1
fi

TMP_ICON_ROOT="$(mktemp -d)"
ICONSET_DIR="$TMP_ICON_ROOT/AppIcon.iconset"
mkdir -p "$ICONSET_DIR"

sips -z 16 16     "$ICON_SRC" --out "$ICONSET_DIR/icon_16x16.png" >/dev/null
sips -z 32 32     "$ICON_SRC" --out "$ICONSET_DIR/icon_16x16@2x.png" >/dev/null
sips -z 32 32     "$ICON_SRC" --out "$ICONSET_DIR/icon_32x32.png" >/dev/null
sips -z 64 64     "$ICON_SRC" --out "$ICONSET_DIR/icon_32x32@2x.png" >/dev/null
sips -z 128 128   "$ICON_SRC" --out "$ICONSET_DIR/icon_128x128.png" >/dev/null
sips -z 256 256   "$ICON_SRC" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
sips -z 256 256   "$ICON_SRC" --out "$ICONSET_DIR/icon_256x256.png" >/dev/null
sips -z 512 512   "$ICON_SRC" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
sips -z 512 512   "$ICON_SRC" --out "$ICONSET_DIR/icon_512x512.png" >/dev/null
sips -z 1024 1024 "$ICON_SRC" --out "$ICONSET_DIR/icon_512x512@2x.png" >/dev/null

iconutil -c icns "$ICONSET_DIR" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
rm -rf "$TMP_ICON_ROOT"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>$APP_NAME</string>
  <key>CFBundleDisplayName</key>
  <string>$APP_NAME</string>
  <key>CFBundleIdentifier</key>
  <string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key>
  <string>$VERSION</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleExecutable</key>
  <string>$BIN_NAME</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

echo "==> Applying local ad-hoc code signature (no Apple Developer account required)..."
codesign --force --deep --sign - "$APP_DIR"
touch "$APP_DIR"

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$APP_DIR" >/dev/null 2>&1 || true
fi

echo "==> Built: $APP_DIR"
if [[ "$INSTALL" == true ]]; then
  echo "==> Installing to /Applications/$APP_NAME.app..."
  rm -rf "/Applications/$APP_NAME.app"
  cp -R "$APP_DIR" "/Applications/$APP_NAME.app"
  touch "/Applications/$APP_NAME.app"
  if [[ -x "$LSREG" ]]; then
    "$LSREG" -f "/Applications/$APP_NAME.app" >/dev/null 2>&1 || true
  fi
  echo "Installed! Launch \"$APP_NAME\" from Spotlight (Cmd+Space) or /Applications."
else
  echo "Tip: Run \"./scripts/bundle-macos.sh --install\" to copy into /Applications."
fi
