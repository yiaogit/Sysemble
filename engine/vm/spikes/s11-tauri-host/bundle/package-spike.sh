#!/bin/bash
# Assemble a minimal S11Spike.app by hand (no tauri-cli, no bundler), the same
# way engine/vm/bundle/package-macos.sh assembles Sysemble.app.
#
#   bash bundle/package-spike.sh [--build] [--out DIR]
#
# Contents:
#   S11Spike.app/Contents/Info.plist
#   S11Spike.app/Contents/MacOS/S11Spike    (cargo release binary)
#
# Output defaults to /tmp/sysemble-spike-s11/S11Spike.app so nothing lands in
# the repository. Codesigns ad-hoc.
set -euo pipefail

HERE=$(cd "$(dirname "$0")/.." && pwd -P)
OUT_DIR=${S11_OUT_DIR:-/tmp/sysemble-spike-s11}
APP="$OUT_DIR/S11Spike.app"
BINARY_NAME=S11Spike
BUILD=0

while [ $# -gt 0 ]; do
  case "$1" in
    --build) BUILD=1; shift ;;
    --out) OUT_DIR=$2; APP="$OUT_DIR/S11Spike.app"; shift 2 ;;
    *) echo "usage: package-spike.sh [--build] [--out DIR]" >&2; exit 2 ;;
  esac
done

if [ "$BUILD" = "1" ]; then
  ( cd "$HERE" && cargo build --release )
fi

BINARY="$CARGO_TARGET_DIR/release/s11-spike"
if [ ! -x "$BINARY" ]; then
  echo "package-spike: missing $BINARY (run with --build)" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp "$BINARY" "$APP/Contents/MacOS/$BINARY_NAME"
chmod +x "$APP/Contents/MacOS/$BINARY_NAME"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>S11Spike</string>
  <key>CFBundleExecutable</key>
  <string>S11Spike</string>
  <key>CFBundleIdentifier</key>
  <string>tech.sysemble.spike.s11</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>S11Spike</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.0.1</string>
  <key>CFBundleVersion</key>
  <string>0.0.1</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
PLIST

plutil -lint "$APP/Contents/Info.plist" >/dev/null
codesign --force --sign - "$APP" >/dev/null 2>&1 || {
  echo "package-spike: codesign (ad-hoc) failed" >&2
  exit 1
}
echo "$APP"
