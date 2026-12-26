#!/usr/bin/env bash
# Put together the tree of the Linux package (design 0037 §6.4). The packages
# for the distributions are made from this tree and add nothing to it.
#
#   usr/lib/sysemble/
#     bin/Sysemble                    desktop app; also draws machines' windows
#     Helpers/sysemble                command line (release build)
#     Helpers/sysemble-vm             the Linux helper
#     Helpers/sysemble-verify         checks exported evidence; needs none of
#                                     the others
#     Resources/sysemble-guest        guest tool delivered into workspaces
#     Resources/skills/sysemble/SKILL.md
#     Resources/baselines/<name>/     baselines, by name (M4 contract Q8)
#     Resources/engine-vm/            the payload of build-bundle.sh
#     Resources/images/<name>-<version>/   the checker and the reader, the two
#                                     machines of the runtime's own (own-images.sh)
#   usr/bin/sysemble, sysemble-verify links to these two in Helpers
#   usr/share/applications/tech.sysemble.desktop.desktop
#   usr/share/icons/hicolor/512x512/apps/tech.sysemble.desktop.png
#   usr/share/polkit-1/actions/tech.sysemble.desktop.policy
#                                   what the system asks the user to confirm
#
# The app and the command line find each other by where they are in the tree,
# so it works from any place, installed or not.
#
# Exit codes: 0 success, 1 packaging/verification failure, 2 usage error.
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)
TAURI_DIR="$REPO_ROOT/apps/desktop/src-tauri"
DESKTOP_BINARY="${CARGO_TARGET_DIR:-$TAURI_DIR/target}/release/sysemble-desktop"
CLI_BINARY="${CARGO_TARGET_DIR:-$REPO_ROOT/target}/release/sysemble"
VERIFIER="${CARGO_TARGET_DIR:-$REPO_ROOT/target}/release/sysemble-verify"
HELPER="${CARGO_TARGET_DIR:-$REPO_ROOT/engine/vm/linux/target}/release/sysemble-vm"
GUEST="$REPO_ROOT/target/guest/x86_64/sysemble-guest"
BUNDLE_DIR="$SCRIPT_DIR/build"
OUT="$REPO_ROOT/apps/desktop/dist/linux"
DO_BUILD=0
WITH_BUNDLE=1
VERIFY=""
APP_ID=tech.sysemble.desktop

usage() {
  cat <<TEXT
Usage: bash engine/vm/bundle/package-linux.sh [options]

Put together the tree of the Linux package: the desktop app, the command line,
the helper, sysemble-verify, sysemble-guest, the entry skill, the baselines, the
payload of build-bundle.sh, and the images of the checker and the reader.

Options:
  --build            build the four release binaries first
  --bundle DIR       payload (default: engine/vm/bundle/build)
  --without-bundle   no payload, and neither checker nor reader: the app then
                     takes the images that are in its home already. For
                     development, not for a package
  --desktop FILE     the desktop app's binary, when it was built elsewhere
  --out DIR          where the tree goes (default: apps/desktop/dist/linux);
                     must not exist, or be a tree this script made
  --verify DIR       check a tree instead
  -h, --help         show this help and exit 0

Exit codes: 0 success, 1 failure, 2 usage error.
TEXT
}
usage_error() { printf 'package-linux: error: %s\n' "$*" >&2; usage >&2; exit 2; }
die() { printf 'package-linux: error: %s\n' "$*" >&2; exit 1; }
note() { printf 'package-linux: %s\n' "$*" >&2; }
value() { [ $# -ge 2 ] && [ -n "$2" ] || usage_error "$1 needs a value"; printf '%s\n' "$2"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --build) DO_BUILD=1; shift ;;
    --bundle) BUNDLE_DIR=$(value "$@") || exit 2; shift 2 ;;
    --without-bundle) WITH_BUNDLE=0; shift ;;
    --desktop) DESKTOP_BINARY=$(value "$@") || exit 2; shift 2 ;;
    --out) OUT=$(value "$@") || exit 2; shift 2 ;;
    --verify) VERIFY=$(value "$@") || exit 2; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) usage_error "unknown option: $1" ;;
  esac
done

desktop_entry() {
  cat <<TEXT
[Desktop Entry]
Type=Application
Name=Sysemble
Comment=Machines for building and testing Linux systems
Comment[zh_CN]=用来构建和测试 Linux 系统的机器
Comment[es]=Máquinas para construir y probar sistemas Linux
Exec=/usr/lib/sysemble/bin/Sysemble
Icon=$APP_ID
Terminal=false
Categories=Development;
StartupWMClass=$APP_ID
TEXT
}

# Everything the tree must have, and nothing that it must not.
verify() {
  local root=$1 lib=$1/usr/lib/sysemble problems=0 file version
  wrong() { printf 'package-linux: wrong: %s\n' "$*" >&2; problems=$((problems + 1)); }
  for file in bin/Sysemble Helpers/sysemble Helpers/sysemble-vm Helpers/sysemble-verify Resources/sysemble-guest; do
    [ -f "$lib/$file" ] && [ -x "$lib/$file" ] || { wrong "$file is not a program"; continue; }
    [ "$(od -An -tx1 -j0 -N4 "$lib/$file" | tr -d ' \n')" = 7f454c46 ] || { wrong "$file is not an ELF file"; continue; }
    # 0x3e: x86_64, in the machine field of the header.
    [ "$(od -An -tu2 -j18 -N2 "$lib/$file" | tr -d ' ')" = 62 ] || wrong "$file is not for x86_64"
  done
  for file in Resources/skills/sysemble/SKILL.md Resources/baselines/minimal/baseline.yaml; do
    [ -s "$lib/$file" ] || wrong "$file is missing"
  done
  version=$("$lib/Helpers/sysemble" --version 2>/dev/null) || wrong "the command line does not run"
  version=${version%%$'\n'*}
  "$lib/Helpers/sysemble-vm" --help >/dev/null 2>&1 || wrong "the helper does not run"
  "$lib/Helpers/sysemble-verify" --help >/dev/null 2>&1 || wrong "the verifier does not run"
  # Without its two descriptors this way to start says so and ends at once: the
  # app's libraries are there, and no window comes up.
  "$lib/bin/Sysemble" --machine-window >/dev/null 2>&1 && file=0 || file=$?
  [ "$file" -eq 2 ] || wrong "the app does not run here (exit $file): $("$lib/bin/Sysemble" --machine-window 2>&1 | head -n 1)"
  for file in sysemble sysemble-verify; do
    [ "$(readlink "$root/usr/bin/$file")" = "../lib/sysemble/Helpers/$file" ] || wrong "usr/bin/$file is not the link to the program"
  done
  [ "$(cat "$root/usr/share/applications/$APP_ID.desktop" 2>/dev/null)" = "$(desktop_entry)" ] || wrong "the desktop entry is another one"
  [ -s "$root/usr/share/icons/hicolor/512x512/apps/$APP_ID.png" ] || wrong "the icon is missing"
  cmp -s "$TAURI_DIR/linux/$APP_ID.policy" "$root/usr/share/polkit-1/actions/$APP_ID.policy" || wrong "the policy file for polkit is another one"
  if [ -d "$lib/Resources/engine-vm" ]; then
    bash "$SCRIPT_DIR/build-bundle.sh" --verify "$lib/Resources/engine-vm" >&2 || wrong "the payload is not whole"
    bash "$SCRIPT_DIR/own-images.sh" --verify "$lib/Resources" amd64 || wrong "the checker or the reader is missing, or another one"
  else
    note "no payload in this tree"
  fi
  while IFS= read -r file; do
    wrong "nobody but its owner may write to $file"
  done < <(find "$root" ! -type l -perm /022)
  while IFS= read -r file; do
    wrong "a link that leads nowhere: $file"
  done < <(find "$root" -xtype l)
  [ "$problems" -eq 0 ] || die "$problems problem(s) in $root"
  note "the tree is whole: $version, $(du -sh "$root" | cut -f1)"
}

if [ -n "$VERIFY" ]; then
  [ -d "$VERIFY/usr/lib/sysemble" ] || die "no tree in $VERIFY"
  verify "$(cd "$VERIFY" && pwd -P)"
  exit 0
fi

[ "$(uname -s)" = Linux ] || die "this package is put together on Linux"
if [ "$DO_BUILD" -eq 1 ]; then
  note "cargo build --release: the app, the command line, the verifier, the helper"
  cargo build --release --locked --manifest-path "$TAURI_DIR/Cargo.toml"
  cargo build --release --locked --manifest-path "$REPO_ROOT/Cargo.toml" -p sysemble-cli -p sysemble-verify
  cargo build --release --locked --manifest-path "$REPO_ROOT/engine/vm/linux/Cargo.toml"
fi
for program in "$DESKTOP_BINARY" "$CLI_BINARY" "$VERIFIER" "$HELPER"; do
  [ -x "$program" ] || die "missing $program (run with --build)"
done
[ -x "$GUEST" ] || die "missing guest tool: $GUEST (build it with tools/build-guest.sh)"
if [ "$WITH_BUNDLE" -eq 1 ]; then
  bash "$SCRIPT_DIR/build-bundle.sh" --verify "$BUNDLE_DIR" >&2 || die "the payload in $BUNDLE_DIR is not whole (run build-bundle.sh)"
  want=$(sed -n 's/^pub const DEFAULT_IMAGE_REF: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/crates/sysemble-runtime/src/lib.rs")
  have=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("image_ref", ""))' "$BUNDLE_DIR/bundle.json")
  [ "$want" = "$have" ] || die "the payload carries ${have:-no image} but the runtime's default image is $want"
fi
if [ -e "$OUT" ]; then
  [ -d "$OUT/usr/lib/sysemble" ] && [ "$(ls "$OUT")" = usr ] || die "$OUT is there and is no tree of this script's"
fi

mkdir -p "$(dirname "$OUT")"
NEW=$(mktemp -d "$(dirname "$OUT")/.package-linux.XXXXXX")
trap 'rm -rf "$NEW"' EXIT
chmod 755 "$NEW"
umask 022
lib=$NEW/usr/lib/sysemble
install -D -m 755 "$DESKTOP_BINARY" "$lib/bin/Sysemble"
install -D -m 755 "$CLI_BINARY" "$lib/Helpers/sysemble"
install -D -m 755 "$HELPER" "$lib/Helpers/sysemble-vm"
install -D -m 755 "$VERIFIER" "$lib/Helpers/sysemble-verify"
install -D -m 755 "$GUEST" "$lib/Resources/sysemble-guest"
install -D -m 644 "$REPO_ROOT/skills/sysemble/SKILL.md" "$lib/Resources/skills/sysemble/SKILL.md"
cp -R "$REPO_ROOT/apps/desktop/baselines" "$lib/Resources/baselines"
if [ "$WITH_BUNDLE" -eq 1 ]; then
  mkdir -p "$lib/Resources/engine-vm"
  cp --reflink=auto "$BUNDLE_DIR"/* "$lib/Resources/engine-vm/"
  bash "$SCRIPT_DIR/own-images.sh" --put "$lib/Resources" amd64
fi
mkdir -p "$NEW/usr/bin" "$NEW/usr/share/applications"
for program in sysemble sysemble-verify; do
  ln -s "../lib/sysemble/Helpers/$program" "$NEW/usr/bin/$program"
done
desktop_entry > "$NEW/usr/share/applications/$APP_ID.desktop"
install -D -m 644 "$TAURI_DIR/icons/icon.png" "$NEW/usr/share/icons/hicolor/512x512/apps/$APP_ID.png"
install -D -m 644 "$TAURI_DIR/linux/$APP_ID.policy" "$NEW/usr/share/polkit-1/actions/$APP_ID.policy"
chmod -R u=rwX,go=rX "$NEW"
verify "$NEW"

OLD=""
if [ -e "$OUT" ]; then
  OLD=$(mktemp -d "$(dirname "$OUT")/.package-linux-old.XXXXXX")
  mv "$OUT" "$OLD/"
fi
mv "$NEW" "$OUT"
trap - EXIT
[ -z "$OLD" ] || rm -rf "$OLD"
note "made $OUT"
