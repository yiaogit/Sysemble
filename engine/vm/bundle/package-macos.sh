#!/usr/bin/env bash
# Assemble, ad-hoc sign, and verify Sysemble.app on macOS (P1-e5c).
#
# This script deliberately does not use tauri-cli or its bundler. The P1-e5
# app is a manual assembly of the already-built desktop binary plus the VM
# helper and the engine-vm payload bundle:
#
#   Sysemble.app/Contents/
#     Info.plist
#     MacOS/sysemble                  cargo release binary (copied as "sysemble")
#     Helpers/sysemble-vm             VZ helper (virtualization entitlement)
#     Resources/engine-vm/            everything from build-bundle.sh
#
# Nested code is signed inside-out: the helper first (with --options runtime,
# --timestamp and the virtualization entitlement), then the app bundle. --deep
# is never used for signing; it only appears in verification. Ad-hoc identity
# ("-") is the default, so the app is not notarized and Gatekeeper blocks it on
# other Macs until the user right-click Opens it or removes quarantine.
#
# Usage:
#   bash engine/vm/bundle/package-macos.sh --build
#   bash engine/vm/bundle/package-macos.sh --verify engine/vm/bundle/dist/Sysemble.app
#
# Exit codes: 0 success, 1 packaging/verification failure, 2 usage error.
set -euo pipefail

case "$0" in
  */*) SCRIPT_PATH=$0 ;;
  *) SCRIPT_PATH=./$0 ;;
esac
SCRIPT_DIR=$(cd "$(dirname "$SCRIPT_PATH")" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)

TAURI_DIR="$REPO_ROOT/apps/desktop/src-tauri"
TAURI_CONF="$TAURI_DIR/tauri.conf.json"
CARGO_TOML="$TAURI_DIR/Cargo.toml"
HELPER="$REPO_ROOT/engine/vm/macos/.build/release/sysemble-vm"
ENTITLEMENTS="$REPO_ROOT/engine/vm/macos/sysemble-vm.entitlements"
BUNDLE_DIR="$SCRIPT_DIR/build"
OUT_DIR="$SCRIPT_DIR/dist"
IDENTITY="${SYSEMBLE_CODESIGN_IDENTITY:--}"
DO_BUILD=0
VERIFY_APP=""

APP_NAME="Sysemble.app"
APP_EXECUTABLE="sysemble"
BUNDLE_IDENTIFIER="tech.sysemble.desktop"
MIN_MACOS="13.0"
EXPECTED_BUNDLE_FILES="sysemble-vm.json disk.img.zst vmlinuz initrd.img engine-image.tar bundle.json"

usage() {
  cat <<EOF
Usage: bash engine/vm/bundle/package-macos.sh [options]

Assemble Sysemble.app from the desktop release binary, the signed sysemble-vm
helper, and the VM payload bundle produced by build-bundle.sh.

Options:
  --bundle DIR           VM payload bundle (default: engine/vm/bundle/build)
  --out DIR              output directory (default: engine/vm/bundle/dist)
  --identity IDENTITY    codesign identity (default: \$SYSEMBLE_CODESIGN_IDENTITY
                         or "-" for ad-hoc)
  --build                run cargo build --release for apps/desktop/src-tauri
  --verify APP           verify an existing Sysemble.app instead of building
  -h, --help             show this help and exit 0

Signing: the helper is signed first with
  --entitlements engine/vm/macos/sysemble-vm.entitlements
  --options runtime --timestamp
then the app bundle is signed with --options runtime --timestamp. With the
ad-hoc identity ("-") a rejected --timestamp is retried without it and the
downgrade is reported. --deep is never used to sign; only to verify.

The output is not notarized. A locally built app runs on this Mac; an app
copied from another Mac needs right-click Open or
  xattr -dr com.apple.quarantine Sysemble.app
and will still be blocked by Gatekeeper until a Developer ID + notarization
are available. See engine/vm/bundle/README.md.

Exit codes: 0 success, 1 failure, 2 usage error.
EOF
}

usage_error() {
  printf 'package-macos: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

die() {
  printf 'package-macos: error: %s\n' "$*" >&2
  exit 1
}

note() {
  printf 'package-macos: %s\n' "$*" >&2
}

abspath() {
  case "$1" in
    /*) printf '%s\n' "$1" ;;
    *) printf '%s/%s\n' "$PWD" "$1" ;;
  esac
}

human_size() {
  awk -v bytes="$1" 'BEGIN {
    split("B KiB MiB GiB TiB", units, " ")
    value = bytes + 0
    index_ = 1
    while (value >= 1024 && index_ < 5) {
      value = value / 1024
      index_++
    }
    if (index_ == 1) {
      printf "%d %s", value, units[index_]
    } else {
      printf "%.1f %s", value, units[index_]
    }
  }'
}

# The repository builds its desktop crate in its own Cargo workspace. Keep the
# toolchain self-contained when the caller has not exported CARGO_HOME/
# RUSTUP_HOME (agents and CI use <repo>/.tools).
ensure_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    CARGO_BIN=$(command -v cargo)
    return
  fi

  # This checkout normally lives inside a workspace whose shared toolchain is
  # in <workspace>/.tools (the repo itself may also carry one). Prefer an
  # explicitly configured CARGO_HOME first.
  for tools in "$REPO_ROOT/.tools" "$REPO_ROOT/../.tools"; do
    if [ -x "$tools/cargo/bin/cargo" ]; then
      tools=$(cd "$tools" && pwd -P)
      export CARGO_HOME="$tools/cargo"
      if [ -d "$tools/rustup" ]; then
        export RUSTUP_HOME="$tools/rustup"
      fi
      PATH="$CARGO_HOME/bin:$PATH"
      export PATH
      CARGO_BIN="$CARGO_HOME/bin/cargo"
      note "using workspace toolchain: $CARGO_BIN"
      return
    fi
  done

  if [ -n "${CARGO_HOME:-}" ] && [ -x "$CARGO_HOME/bin/cargo" ]; then
    PATH="$CARGO_HOME/bin:$PATH"
    export PATH
    CARGO_BIN="$CARGO_HOME/bin/cargo"
    note "using CARGO_HOME toolchain: $CARGO_BIN"
    return
  fi
  if [ -n "${HOME:-}" ] && [ -x "$HOME/.cargo/bin/cargo" ]; then
    export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
    if [ -d "$HOME/.rustup" ]; then
      export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
    fi
    PATH="$CARGO_HOME/bin:$PATH"
    export PATH
    CARGO_BIN="$CARGO_HOME/bin/cargo"
    note "using user toolchain: $CARGO_BIN"
    return
  fi

  die "cargo not found; install the Rust toolchain or run with --build from a configured shell"
}

cargo_bin_name() {
  package_name=$(
    awk '
      /^\[package\]/ { in_package = 1; next }
      /^\[/ { in_package = 0 }
      in_package && /^[[:space:]]*name[[:space:]]*=/ {
        value = $0
        sub(/^[^=]*=[[:space:]]*"/, "", value)
        sub(/".*$/, "", value)
        print value
        exit
      }
    ' "$CARGO_TOML"
  )
  bin_name=$(
    awk '
      /^\[\[bin\]\]/ { in_bin = 1; next }
      /^\[/ { in_bin = 0 }
      in_bin && /^[[:space:]]*name[[:space:]]*=/ {
        value = $0
        sub(/^[^=]*=[[:space:]]*"/, "", value)
        sub(/".*$/, "", value)
        print value
        exit
      }
    ' "$CARGO_TOML"
  )
  if [ -n "$bin_name" ]; then
    printf '%s\n' "$bin_name"
  else
    printf '%s\n' "$package_name"
  fi
}

app_version() {
  version=""
  if command -v plutil >/dev/null 2>&1 && [ -f "$TAURI_CONF" ]; then
    version=$(plutil -extract version raw "$TAURI_CONF" 2>/dev/null || true)
  fi
  if [ -z "$version" ]; then
    version=$(
      awk '
        /^\[package\]/ { in_package = 1; next }
        /^\[/ { in_package = 0 }
        in_package && /^[[:space:]]*version[[:space:]]*=/ {
          value = $0
          sub(/^[^=]*=[[:space:]]*"/, "", value)
          sub(/".*$/, "", value)
          print value
          exit
        }
      ' "$CARGO_TOML"
    )
  fi
  [ -n "$version" ] || die "cannot determine app version from $TAURI_CONF"
  printf '%s\n' "$version"
}

version_at_least() {
  python3 - "$1" "$2" <<'PY'
import re
import sys

def parse(value):
    match = re.match(r"^([0-9]+)\.([0-9]+)\.([0-9]+)$", value)
    if not match:
        return None
    return tuple(int(part) for part in match.groups())

current = parse(sys.argv[1])
minimum = parse(sys.argv[2])
if current is None or minimum is None:
    raise SystemExit(2)
raise SystemExit(0 if current >= minimum else 1)
PY
}

write_info_plist() {
  plist=$1
  version=$2
  cat >"$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Sysemble</string>
  <key>CFBundleExecutable</key>
  <string>$APP_EXECUTABLE</string>
  <key>CFBundleIdentifier</key>
  <string>$BUNDLE_IDENTIFIER</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Sysemble</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleSignature</key>
  <string>????</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>$MIN_MACOS</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF
}

# Sign one code object. Ad-hoc signing may reject --timestamp on some macOS
# releases; in that case retry once without it and report the downgrade.
# Developer ID identities never silently drop the timestamp.
sign_code() {
  target=$1
  shift
  log="$CODESIGN_LOG"
  if codesign --force --sign "$IDENTITY" --options runtime --timestamp "$@" "$target" 2>"$log"; then
    if [ -s "$log" ]; then
      sed 's/^/codesign: /' "$log" >&2
    fi
    return 0
  fi
  if [ "$IDENTITY" = "-" ]; then
    note "ad-hoc signing rejected --timestamp; retrying without it (expected for ad-hoc)"
    sed 's/^/codesign: /' "$log" >&2
    codesign --force --sign "$IDENTITY" --options runtime "$@" "$target"
    return
  fi
  sed 's/^/codesign: /' "$log" >&2
  die "codesign failed for $target with identity $IDENTITY"
}

build_app() {
  [ -d "$BUNDLE_DIR" ] || die "bundle directory not found: $BUNDLE_DIR"
  [ -f "$BUNDLE_DIR/bundle.json" ] ||
    die "missing $BUNDLE_DIR/bundle.json; run build-bundle.sh first"
  for name in $EXPECTED_BUNDLE_FILES; do
    [ -f "$BUNDLE_DIR/$name" ] ||
      die "bundle is incomplete: missing $BUNDLE_DIR/$name"
  done

  note "verifying source bundle: $BUNDLE_DIR"
  bash "$SCRIPT_DIR/build-bundle.sh" --verify "$BUNDLE_DIR"

  APP_VERSION=$(app_version)
  min_version=$(python3 - "$BUNDLE_DIR/bundle.json" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as handle:
    print(json.load(handle).get("app_min_version", ""))
PY
)
  if [ -n "$min_version" ]; then
    if version_at_least "$APP_VERSION" "$min_version"; then
      :
    else
      rc=$?
      if [ "$rc" -eq 1 ]; then
        die "app version $APP_VERSION is older than bundle app_min_version $min_version"
      fi
      die "cannot compare app version $APP_VERSION with app_min_version $min_version"
    fi
  fi

  if [ "$DO_BUILD" -eq 1 ]; then
    ensure_cargo
    note "cargo build --release --manifest-path $CARGO_TOML"
    "$CARGO_BIN" build --release --manifest-path "$CARGO_TOML"
  fi

  CARGO_BIN_NAME=$(cargo_bin_name)
  [ -n "$CARGO_BIN_NAME" ] || die "cannot determine cargo binary name from $CARGO_TOML"
  MAIN_BINARY="$TAURI_DIR/target/release/$CARGO_BIN_NAME"
  [ -x "$MAIN_BINARY" ] ||
    die "missing desktop binary: $MAIN_BINARY (run with --build)"
  [ -x "$HELPER" ] ||
    die "missing helper: $HELPER (build it with engine/vm/macos/build.sh)"
  [ -f "$ENTITLEMENTS" ] ||
    die "missing helper entitlements: $ENTITLEMENTS"

  mkdir -p "$OUT_DIR"
  TMP_PARENT="$OUT_DIR/.package-tmp.$$"
  TMP_DIR="$TMP_PARENT/$APP_NAME"
  CODESIGN_LOG="$TMP_PARENT/codesign.log"
  FINAL_APP="$OUT_DIR/$APP_NAME"
  trap 'rm -rf "$TMP_PARENT"' EXIT
  rm -rf "$TMP_PARENT"
  mkdir -p "$TMP_DIR/Contents/MacOS" \
    "$TMP_DIR/Contents/Helpers" \
    "$TMP_DIR/Contents/Resources/engine-vm"

  note "main binary: $MAIN_BINARY ($(basename "$CARGO_BIN_NAME") -> $APP_EXECUTABLE)"
  cp -f "$MAIN_BINARY" "$TMP_DIR/Contents/MacOS/$APP_EXECUTABLE"
  chmod 755 "$TMP_DIR/Contents/MacOS/$APP_EXECUTABLE"

  note "helper: $HELPER"
  cp -f "$HELPER" "$TMP_DIR/Contents/Helpers/sysemble-vm"
  chmod 755 "$TMP_DIR/Contents/Helpers/sysemble-vm"

  note "resources: $BUNDLE_DIR -> Contents/Resources/engine-vm"
  cp -p "$BUNDLE_DIR"/* "$TMP_DIR/Contents/Resources/engine-vm/"
  write_info_plist "$TMP_DIR/Contents/Info.plist" "$APP_VERSION"

  # Resource forks / quarantine xattrs copied from build products would make
  # the signature fail strict verification. They carry no data we need.
  if command -v xattr >/dev/null 2>&1; then
    xattr -cr "$TMP_DIR" 2>/dev/null || true
  fi

  note "signing helper (identity: $IDENTITY)"
  sign_code "$TMP_DIR/Contents/Helpers/sysemble-vm" \
    --entitlements "$ENTITLEMENTS"

  note "signing app bundle (identity: $IDENTITY)"
  sign_code "$TMP_DIR"

  if [ -e "$FINAL_APP" ]; then
    old_app="$OUT_DIR/.Sysemble.app.old.$$"
    rm -rf "$old_app"
    mv "$FINAL_APP" "$old_app"
    if ! mv "$TMP_DIR" "$FINAL_APP"; then
      mv "$old_app" "$FINAL_APP"
      die "could not move assembled app into place"
    fi
    rm -rf "$old_app"
  else
    mv "$TMP_DIR" "$FINAL_APP"
  fi
  rm -rf "$TMP_PARENT"
  trap - EXIT

  app_bytes=$(du -sk "$FINAL_APP" | awk '{print $1 * 1024}')
  main_bytes=$(stat -f %z "$FINAL_APP/Contents/MacOS/$APP_EXECUTABLE" 2>/dev/null ||
    stat -c %s "$FINAL_APP/Contents/MacOS/$APP_EXECUTABLE")
  helper_bytes=$(stat -f %z "$FINAL_APP/Contents/Helpers/sysemble-vm" 2>/dev/null ||
    stat -c %s "$FINAL_APP/Contents/Helpers/sysemble-vm")

  printf '\napp: %s\n' "$FINAL_APP"
  printf '  version: %s (%s)\n' "$APP_VERSION" "$BUNDLE_IDENTIFIER"
  printf '  %-32s %12s  (%s)\n' "Contents/MacOS/$APP_EXECUTABLE" "$main_bytes" "$(human_size "$main_bytes")"
  printf '  %-32s %12s  (%s)\n' "Contents/Helpers/sysemble-vm" "$helper_bytes" "$(human_size "$helper_bytes")"
  printf '  %-32s %12s  (%s)\n' "total (du -sk)" "$app_bytes" "$(human_size "$app_bytes")"
  printf '  identity: %s\n' "$IDENTITY"
  if [ "$IDENTITY" = "-" ]; then
    printf '  signing: ad-hoc; NOT notarized (Gatekeeper blocks other Macs)\n'
  else
    printf '  signing: %s; notarization is a separate step\n' "$IDENTITY"
  fi
  printf '\nnext: bash engine/vm/bundle/package-macos.sh --verify %s\n' "$FINAL_APP"
}

verify_app() {
  app=$1
  [ -d "$app" ] || die "app bundle not found: $app"
  [ -f "$app/Contents/Info.plist" ] || die "missing $app/Contents/Info.plist"
  [ -x "$app/Contents/MacOS/$APP_EXECUTABLE" ] ||
    die "missing executable: $app/Contents/MacOS/$APP_EXECUTABLE"
  [ -x "$app/Contents/Helpers/sysemble-vm" ] ||
    die "missing executable: $app/Contents/Helpers/sysemble-vm"

  executable=$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$executable" = "$APP_EXECUTABLE" ] ||
    die "CFBundleExecutable is '$executable', expected '$APP_EXECUTABLE'"
  identifier=$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$identifier" = "$BUNDLE_IDENTIFIER" ] ||
    die "CFBundleIdentifier is '$identifier', expected '$BUNDLE_IDENTIFIER'"
  minimum=$(plutil -extract LSMinimumSystemVersion raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$minimum" = "$MIN_MACOS" ] ||
    die "LSMinimumSystemVersion is '$minimum', expected '$MIN_MACOS'"
  high_res=$(plutil -extract NSHighResolutionCapable raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$high_res" = "true" ] ||
    die "NSHighResolutionCapable is '$high_res', expected true"
  if plutil -lint "$app/Contents/Info.plist" >/dev/null 2>&1; then
    printf 'PASS Info.plist: %s %s (min macOS %s)\n' "$identifier" \
      "$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist" 2>/dev/null || echo '?')" "$minimum"
  else
    die "Info.plist is not a valid property list"
  fi

  printf '\n== codesign --verify --deep --strict ==\n'
  if ! codesign --verify --deep --strict --verbose=2 "$app"; then
    die "codesign verification failed for $app"
  fi
  printf 'PASS codesign --verify --deep --strict\n'

  printf '\n== codesign details ==\n'
  codesign -dv --verbose=4 "$app" 2>&1 | sed -n '1,12p' || true

  printf '\n== helper entitlement ==\n'
  helper_entitlements=$(codesign -d --entitlements - "$app/Contents/Helpers/sysemble-vm" 2>&1 || true)
  case "$helper_entitlements" in
    *com.apple.security.virtualization*)
      printf '%s\n' "$helper_entitlements" | sed -n '1,20p'
      printf 'PASS helper has com.apple.security.virtualization\n'
      ;;
    *)
      printf '%s\n' "$helper_entitlements" >&2
      die "helper signature does not contain com.apple.security.virtualization"
      ;;
  esac

  printf '\n== bundle payload ==\n'
  resource_dir="$app/Contents/Resources/engine-vm"
  [ -d "$resource_dir" ] || die "missing $resource_dir"
  for name in $EXPECTED_BUNDLE_FILES; do
    [ -f "$resource_dir/$name" ] || die "missing resource: engine-vm/$name"
  done
  bash "$SCRIPT_DIR/build-bundle.sh" --verify "$resource_dir"

  printf '\n== binaries ==\n'
  main_file=$(file "$app/Contents/MacOS/$APP_EXECUTABLE")
  helper_file=$(file "$app/Contents/Helpers/sysemble-vm")
  printf 'main:   %s\n' "$main_file"
  printf 'helper: %s\n' "$helper_file"
  case "$main_file" in
    *Mach-O*) ;;
    *) die "Contents/MacOS/$APP_EXECUTABLE is not a Mach-O executable" ;;
  esac
  case "$helper_file" in
    *Mach-O*) ;;
    *) die "Contents/Helpers/sysemble-vm is not a Mach-O executable" ;;
  esac

  printf '\n== Gatekeeper ==\n'
  spctl_log="$TMP_DIR/spctl.$$.log"
  mkdir -p "$TMP_DIR"
  if spctl --assess --type execute --verbose=4 "$app" >"$spctl_log" 2>&1; then
    printf 'PASS spctl --assess --type execute\n'
  else
    printf 'WARN spctl rejected the app (expected for ad-hoc / not notarized):\n'
    sed 's/^/spctl: /' "$spctl_log" >&2
  fi

  app_bytes=$(du -sk "$app" | awk '{print $1 * 1024}')
  printf '\napp: %s (%s)\n' "$app" "$(human_size "$app_bytes")"
  printf 'payload: %s\n' "$(du -sh "$resource_dir" | awk '{print $1}')"
  printf 'verify: OK\n'
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --bundle)
      [ "$#" -ge 2 ] || usage_error "--bundle requires a value"
      BUNDLE_DIR=$2
      shift 2
      ;;
    --out)
      [ "$#" -ge 2 ] || usage_error "--out requires a value"
      OUT_DIR=$2
      shift 2
      ;;
    --identity)
      [ "$#" -ge 2 ] || usage_error "--identity requires a value"
      IDENTITY=$2
      shift 2
      ;;
    --build)
      DO_BUILD=1
      shift
      ;;
    --verify)
      [ "$#" -ge 2 ] || usage_error "--verify requires a value"
      VERIFY_APP=$2
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      printf 'package-macos: error: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

BUNDLE_DIR=$(abspath "$BUNDLE_DIR")
OUT_DIR=$(abspath "$OUT_DIR")

if [ -n "$VERIFY_APP" ]; then
  VERIFY_APP=$(abspath "$VERIFY_APP")
  TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-app-verify.XXXXXX")
  trap 'rm -rf "$TMP_DIR"' EXIT
  verify_app "$VERIFY_APP"
  exit 0
fi

build_app
