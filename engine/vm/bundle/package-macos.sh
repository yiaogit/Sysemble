#!/usr/bin/env bash
# Assemble, ad-hoc sign, and verify the self-contained Sysemble.app (M1-13).
#
# The app layout is:
#
#   Sysemble.app/Contents/
#     Info.plist
#     MacOS/Sysemble                 Tauri desktop binary (CFBundleExecutable)
#     Helpers/sysemble               command line (release build)
#     Helpers/sysemble-verify        checks exported evidence, by itself
#     Helpers/sysemble-vm            VZ helper with the virtualization entitlement
#     Resources/sysemble-guest       guest tool delivered into workspaces
#     Resources/skills/sysemble/SKILL.md
#     Resources/baselines/<name>/    baselines, by name (M4 contract Q8)
#     Resources/engine-vm/           bundle.json + kernel + initrd + disk.img.zst
#                                    + sysemble-vm.json + engine-image.tar
#     Resources/images/<name>-<version>/   the checker and the reader, the two
#                                    machines of the runtime's own (own-images.sh)
#
# Nested code is signed inside-out: the three programs first (the helper
# with the virtualization entitlement and hardened runtime), then the app
# bundle. `--deep` is only used for verification, never for signing.
#
# Usage:
#   bash engine/vm/bundle/package-macos.sh --build
#   bash engine/vm/bundle/package-macos.sh --verify apps/desktop/dist/Sysemble.app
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
DESKTOP_BINARY="$TAURI_DIR/target/release/sysemble-desktop"
CLI_BINARY="$REPO_ROOT/target/release/sysemble"
VERIFIER="$REPO_ROOT/target/release/sysemble-verify"
HELPER="$REPO_ROOT/engine/vm/macos/.build/release/sysemble-vm"
GUEST="$REPO_ROOT/target/guest/aarch64/sysemble-guest"
ENTITLEMENTS="$REPO_ROOT/engine/vm/macos/sysemble-vm.entitlements"
SKILL="$REPO_ROOT/skills/sysemble/SKILL.md"
BASELINES="$REPO_ROOT/apps/desktop/baselines"
BUNDLE_DIR="$SCRIPT_DIR/build"
RUNTIME_LIB="$REPO_ROOT/crates/sysemble-runtime/src/lib.rs"
OUT_DIR="$REPO_ROOT/apps/desktop/dist"
IDENTITY="${SYSEMBLE_CODESIGN_IDENTITY:--}"
DO_BUILD=0
CHECK_BUNDLE_ONLY=0
VERIFY_APP=""

APP_NAME="Sysemble.app"
APP_EXECUTABLE="Sysemble"
CLI_EXECUTABLE="sysemble"
BUNDLE_IDENTIFIER="tech.sysemble.desktop"
MIN_MACOS="14.0"
EXPECTED_BUNDLE_FILES="sysemble-vm.json disk.img.zst vmlinuz initrd.img engine-image.tar bundle.json"

usage() {
  cat <<EOF
Usage: bash engine/vm/bundle/package-macos.sh [options]

Assemble Sysemble.app from the desktop + command-line release binaries, the
signed sysemble-vm helper, sysemble-guest, the entry skill, the VM payload
bundle produced by build-bundle.sh, and the images of the checker and the
reader (engine/vm/checker/build-checker.sh, engine/vm/reader/build-reader.sh).

Options:
  --bundle DIR           VM payload bundle (default: engine/vm/bundle/build)
  --out DIR              output directory (default: apps/desktop/dist)
  --identity IDENTITY    codesign identity (default: \$SYSEMBLE_CODESIGN_IDENTITY
                         or "-" for ad-hoc)
  --build                build the desktop and command-line release binaries
  --verify APP           verify an existing Sysemble.app instead of building
  --check-bundle         only check that the bundle carries the image the
                         runtime uses by default, then exit (0 it does, 1 not)
  -h, --help             show this help and exit 0

Signing: the command line and helper are signed first; the helper receives
  --entitlements engine/vm/macos/sysemble-vm.entitlements
  --options runtime --timestamp
then the app bundle is signed. With the ad-hoc identity ("-") a rejected
--timestamp is retried without it and the downgrade is reported. --deep is
never used to sign; only to verify. The app is not notarized; a copied app is
quarantined by Gatekeeper until the user right-click Opens it.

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

ensure_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    CARGO_BIN=$(command -v cargo)
    return
  fi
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
  die "cargo not found; run with --build from a configured shell"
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
  <key>NSLocalNetworkUsageDescription</key>
  <string>Sysemble connects to the virtual machines that it runs on this Mac, to open a port of theirs for you. 用来连接这台 Mac 上由它运行的虚拟机，为你打开它们的端口。</string>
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

# What is about to be built (--build) is asked for only once it has been: on a
# fresh checkout it is not there before.
check_inputs() { # [before-build]
  [ -d "$BUNDLE_DIR" ] || die "bundle directory not found: $BUNDLE_DIR"
  for name in $EXPECTED_BUNDLE_FILES; do
    [ -f "$BUNDLE_DIR/$name" ] ||
      die "bundle is incomplete: missing $BUNDLE_DIR/$name (run build-bundle.sh)"
  done
  if [ "${1:-}" != before-build ]; then
    [ -x "$DESKTOP_BINARY" ] ||
      die "missing desktop binary: $DESKTOP_BINARY (run with --build)"
    [ -x "$CLI_BINARY" ] ||
      die "missing command line: $CLI_BINARY (run with --build, or cargo build --release -p sysemble-cli)"
    [ -x "$VERIFIER" ] ||
      die "missing verifier: $VERIFIER (run with --build, or cargo build --release -p sysemble-verify)"
  fi
  [ -x "$HELPER" ] ||
    die "missing helper: $HELPER (build it with engine/vm/macos/build.sh)"
  [ -x "$GUEST" ] ||
    die "missing guest tool: $GUEST (build it with tools/build-guest.sh)"
  [ -f "$SKILL" ] || die "missing entry skill: $SKILL"
  [ -f "$BASELINES/minimal/baseline.yaml" ] || die "missing baselines: $BASELINES"
  [ -f "$ENTITLEMENTS" ] || die "missing helper entitlements: $ENTITLEMENTS"
}

# The image named in the runtime's source as its default.
default_image_ref() {
  sed -n 's/^pub const DEFAULT_IMAGE_REF: &str = "\(.*\)";$/\1/p' "$RUNTIME_LIB" 2>/dev/null | head -n 1
}

# The image a bundle carries, from its bundle.json.
bundle_image_ref() {
  python3 - "$1/bundle.json" <<'PY'
import json
import sys
try:
    with open(sys.argv[1], "r", encoding="utf-8") as handle:
        bundle = json.load(handle)
except (OSError, ValueError):
    sys.exit(0)
ref = bundle.get("image_ref")
if not ref and bundle.get("vm_version"):
    ref = "sysemble-vm:%s" % bundle["vm_version"]
print(ref or "")
PY
}

# An app whose bundle carries another image than the one the runtime asks for
# by default builds and signs without complaint and then does not work: the
# bundle is a separate build product and is easy to leave behind when the
# image version moves. Refuse here.
check_bundle_matches_runtime() {
  want=$(default_image_ref)
  [ -n "$want" ] || die "cannot read DEFAULT_IMAGE_REF from $RUNTIME_LIB"
  have=$(bundle_image_ref "$BUNDLE_DIR")
  [ -n "$have" ] || die "cannot read the image of the bundle from $BUNDLE_DIR/bundle.json"
  [ "$have" = "$want" ] ||
    die "the bundle in $BUNDLE_DIR carries $have but the runtime's default image is $want: rebuild the bundle with engine/vm/bundle/build-bundle.sh"
  note "bundle image $have is the runtime's default image"
}

build_binaries() {
  ensure_cargo
  note "cargo build --release for the desktop app"
  "$CARGO_BIN" build --release --manifest-path "$CARGO_TOML"
  note "cargo build --release -p sysemble-cli -p sysemble-verify"
  "$CARGO_BIN" build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p sysemble-cli -p sysemble-verify
}

build_app() {
  # First of all: the cheapest check, and the one whose failure is the least
  # visible afterwards.
  check_bundle_matches_runtime
  if [ "$DO_BUILD" -eq 1 ]; then
    check_inputs before-build
  else
    check_inputs
  fi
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
    build_binaries
  fi
  check_inputs

  mkdir -p "$OUT_DIR"
  TMP_PARENT="$OUT_DIR/.package-tmp.$$"
  TMP_DIR="$TMP_PARENT/$APP_NAME"
  CODESIGN_LOG="$TMP_PARENT/codesign.log"
  FINAL_APP="$OUT_DIR/$APP_NAME"
  trap 'rm -rf "$TMP_PARENT"' EXIT
  rm -rf "$TMP_PARENT"
  mkdir -p "$TMP_DIR/Contents/MacOS" \
    "$TMP_DIR/Contents/Helpers" \
    "$TMP_DIR/Contents/Resources/engine-vm" \
    "$TMP_DIR/Contents/Resources/skills/sysemble"

  note "desktop: $DESKTOP_BINARY -> Contents/MacOS/$APP_EXECUTABLE"
  cp -f "$DESKTOP_BINARY" "$TMP_DIR/Contents/MacOS/$APP_EXECUTABLE"
  chmod 755 "$TMP_DIR/Contents/MacOS/$APP_EXECUTABLE"

  note "command line: $CLI_BINARY -> Contents/Helpers/$CLI_EXECUTABLE"
  cp -f "$CLI_BINARY" "$TMP_DIR/Contents/Helpers/$CLI_EXECUTABLE"
  chmod 755 "$TMP_DIR/Contents/Helpers/$CLI_EXECUTABLE"

  note "verifier: $VERIFIER -> Contents/Helpers/sysemble-verify"
  cp -f "$VERIFIER" "$TMP_DIR/Contents/Helpers/sysemble-verify"
  chmod 755 "$TMP_DIR/Contents/Helpers/sysemble-verify"

  note "helper: $HELPER -> Contents/Helpers/sysemble-vm"
  cp -f "$HELPER" "$TMP_DIR/Contents/Helpers/sysemble-vm"
  chmod 755 "$TMP_DIR/Contents/Helpers/sysemble-vm"

  note "guest tool: $GUEST -> Contents/Resources/sysemble-guest"
  cp -f "$GUEST" "$TMP_DIR/Contents/Resources/sysemble-guest"
  chmod 755 "$TMP_DIR/Contents/Resources/sysemble-guest"

  note "entry skill: $SKILL -> Contents/Resources/skills/sysemble/SKILL.md"
  cp -f "$SKILL" "$TMP_DIR/Contents/Resources/skills/sysemble/SKILL.md"

  # Baselines are referred to by name only (M4 contract Q8 item 1).
  note "baselines: $BASELINES -> Contents/Resources/baselines"
  cp -R "$BASELINES" "$TMP_DIR/Contents/Resources/baselines"

  note "payload: $BUNDLE_DIR -> Contents/Resources/engine-vm"
  cp -p "$BUNDLE_DIR"/* "$TMP_DIR/Contents/Resources/engine-vm/"

  note "checker and reader: engine/vm/{checker,reader}/build -> Contents/Resources/images"
  bash "$SCRIPT_DIR/own-images.sh" --put "$TMP_DIR/Contents/Resources" arm64
  write_info_plist "$TMP_DIR/Contents/Info.plist" "$APP_VERSION"

  if command -v xattr >/dev/null 2>&1; then
    xattr -cr "$TMP_DIR" 2>/dev/null || true
  fi

  note "signing command line (identity: $IDENTITY)"
  sign_code "$TMP_DIR/Contents/Helpers/$CLI_EXECUTABLE"
  note "signing verifier (identity: $IDENTITY)"
  sign_code "$TMP_DIR/Contents/Helpers/sysemble-verify"
  note "signing helper (identity: $IDENTITY)"
  sign_code "$TMP_DIR/Contents/Helpers/sysemble-vm" --entitlements "$ENTITLEMENTS"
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

  report_app "$FINAL_APP" "$APP_VERSION"
}

report_app() {
  app=$1
  version=$2
  app_bytes=$(du -sk "$app" | awk '{print $1 * 1024}')
  printf '\napp: %s\n' "$app"
  printf '  version: %s (%s, min macOS %s)\n' "$version" "$BUNDLE_IDENTIFIER" "$MIN_MACOS"
  for component in \
      "Contents/MacOS/$APP_EXECUTABLE" \
      "Contents/Helpers/$CLI_EXECUTABLE" \
      "Contents/Helpers/sysemble-verify" \
      "Contents/Helpers/sysemble-vm" \
      "Contents/Resources/sysemble-guest" \
      "Contents/Resources/engine-vm/disk.img.zst"; do
    path="$app/$component"
    if [ -f "$path" ]; then
      bytes=$(stat -f %z "$path" 2>/dev/null || stat -c %s "$path")
      printf '  %-40s %12s  (%s)\n' "$component" "$bytes" "$(human_size "$bytes")"
    fi
  done
  printf '  %-40s %12s  (%s)\n' "total (du -sk)" "$app_bytes" "$(human_size "$app_bytes")"
  printf '  identity: %s\n' "$IDENTITY"
  if [ "$IDENTITY" = "-" ]; then
    printf '  signing: ad-hoc; NOT notarized (Gatekeeper blocks other Macs)\n'
  fi
  printf '\nnext: bash engine/vm/bundle/package-macos.sh --verify %s\n' "$app"
}

verify_app() {
  app=$1
  [ -d "$app" ] || die "app bundle not found: $app"
  [ -f "$app/Contents/Info.plist" ] || die "missing $app/Contents/Info.plist"
  for component in \
      "Contents/MacOS/$APP_EXECUTABLE" \
      "Contents/Helpers/$CLI_EXECUTABLE" \
      "Contents/Helpers/sysemble-verify" \
      "Contents/Helpers/sysemble-vm" \
      "Contents/Resources/sysemble-guest" \
      "Contents/Resources/skills/sysemble/SKILL.md"; do
    [ -e "$app/$component" ] || die "missing $component"
  done
  [ -x "$app/Contents/MacOS/$APP_EXECUTABLE" ] || die "desktop binary is not executable"
  [ -x "$app/Contents/Helpers/$CLI_EXECUTABLE" ] || die "command line is not executable"
  [ -x "$app/Contents/Helpers/sysemble-verify" ] || die "verifier is not executable"
  [ -x "$app/Contents/Helpers/sysemble-vm" ] || die "helper is not executable"
  [ -x "$app/Contents/Resources/sysemble-guest" ] || die "guest tool is not executable"

  executable=$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$executable" = "$APP_EXECUTABLE" ] ||
    die "CFBundleExecutable is '$executable', expected '$APP_EXECUTABLE'"
  identifier=$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$identifier" = "$BUNDLE_IDENTIFIER" ] ||
    die "CFBundleIdentifier is '$identifier', expected '$BUNDLE_IDENTIFIER'"
  minimum=$(plutil -extract LSMinimumSystemVersion raw "$app/Contents/Info.plist" 2>/dev/null || true)
  [ "$minimum" = "$MIN_MACOS" ] ||
    die "LSMinimumSystemVersion is '$minimum', expected '$MIN_MACOS'"
  # macOS asks the user before an app reaches the guests; this is what it says.
  plutil -extract NSLocalNetworkUsageDescription raw "$app/Contents/Info.plist" >/dev/null 2>&1 ||
    die "Info.plist does not say why the local network is needed"
  plutil -lint "$app/Contents/Info.plist" >/dev/null || die "Info.plist is not valid"

  printf '\n== codesign --verify --deep --strict ==\n'
  codesign --verify --deep --strict --verbose=2 "$app" ||
    die "codesign verification failed for $app"
  printf 'PASS codesign --verify --deep --strict\n'

  printf '\n== helper entitlement ==\n'
  helper_entitlements=$(codesign -d --entitlements - "$app/Contents/Helpers/sysemble-vm" 2>&1 || true)
  case "$helper_entitlements" in
    *com.apple.security.virtualization*)
      printf 'PASS helper has com.apple.security.virtualization\n'
      ;;
    *)
      printf '%s\n' "$helper_entitlements" >&2
      die "helper signature does not contain com.apple.security.virtualization"
      ;;
  esac

  printf '\n== payload ==\n'
  resource_dir="$app/Contents/Resources/engine-vm"
  for name in $EXPECTED_BUNDLE_FILES; do
    [ -f "$resource_dir/$name" ] || die "missing resource: engine-vm/$name"
  done
  bash "$SCRIPT_DIR/build-bundle.sh" --verify "$resource_dir"

  printf '\n== checker and reader ==\n'
  bash "$SCRIPT_DIR/own-images.sh" --verify "$app/Contents/Resources" arm64 ||
    die "without the checker and the reader no verdict is sealed off and no disk is looked at"
  printf 'PASS the images of the checker and the reader are the ones this version uses\n'

  printf '\n== command line and helper ==\n'
  cli_output=$("$app/Contents/Helpers/$CLI_EXECUTABLE" version 2>&1) ||
    die "bundled command line cannot run"
  # sed reads to EOF, so the writer never sees SIGPIPE under pipefail.
  printf '%s\n' "$cli_output" | sed -n '1,2p'
  skill_output=$("$app/Contents/Helpers/$CLI_EXECUTABLE" skill 2>&1) ||
    die "bundled command line cannot print the skill guide"
  # sed reads to EOF as well: the guide is longer than a pipe holds, and
  # head would stop reading and leave printf to die of SIGPIPE.
  first_line=$(printf '%s\n' "$skill_output" | sed -n '1p')
  last_line=$(printf '%s\n' "$skill_output" | tail -n 1)
  case "$first_line" in
    "sysemble skill v"*) ;;
    *) die "skill guide first line is '$first_line'" ;;
  esac
  [ "$last_line" = "<!-- sysemble-skill-end -->" ] ||
    die "skill guide last line is '$last_line'"
  printf 'PASS skill guide markers\n'

  "$app/Contents/Helpers/sysemble-verify" --help >/dev/null 2>&1 ||
    die "bundled verifier cannot run"
  printf 'PASS the verifier runs\n'

  probe=$("$app/Contents/Helpers/sysemble-vm" probe --json 2>&1) ||
    die "bundled helper probe failed: $probe"
  printf '%s\n' "$probe" >"$TMP_DIR/probe.json"
  python3 - "$TMP_DIR/probe.json" <<'PY'
import json
import sys

value = json.load(open(sys.argv[1], encoding="utf-8"))
if value.get("supported") is not True:
    raise SystemExit(f"supported is not true: {value!r}")
if value.get("entitled") is not True:
    raise SystemExit(f"entitled is not true: {value!r}")
print(
    "probe: supported=true entitled=true arch=%s macos=%s"
    % (value.get("arch"), value.get("macos"))
)
PY
  printf 'PASS helper probe: supported=true, entitled=true\n'

  app_bytes=$(du -sk "$app" | awk '{print $1 * 1024}')
  payload_bytes=$(du -sk "$resource_dir" | awk '{print $1 * 1024}')
  printf '\napp: %s (%s)\n' "$app" "$(human_size "$app_bytes")"
  printf 'payload: %s (%s)\n' "$resource_dir" "$(human_size "$payload_bytes")"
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
    --check-bundle)
      CHECK_BUNDLE_ONLY=1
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

if [ "$CHECK_BUNDLE_ONLY" -eq 1 ]; then
  check_bundle_matches_runtime
  exit 0
fi

if [ -n "$VERIFY_APP" ]; then
  VERIFY_APP=$(abspath "$VERIFY_APP")
  TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-app-verify.XXXXXX")
  trap 'rm -rf "$TMP_DIR"' EXIT
  verify_app "$VERIFY_APP"
  exit 0
fi

build_app
