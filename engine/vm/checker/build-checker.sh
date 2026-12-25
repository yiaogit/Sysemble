#!/usr/bin/env bash
# Build the image of the checker machine: the second, minimal machine of a
# sealed verdict on a peer target, which holds the SSH client
# (docs/plan/MP2b-contract.md item 5; README.md here).
#
#   build-checker.sh [--base <dir>] [--guest <file>] [--out <dir>]
#   build-checker.sh --verify <dir>
#
# The image has the architecture of the host: arm64 on Apple Silicon and arm64
# Linux, amd64 on x86_64 Linux. Needs Docker (Docker Desktop on Apple Silicon;
# on Linux `docker` may be podman's), the network for the Debian packages of
# the build itself, and, built before:
#   engine/vm/image/build         the workspace image (engine/vm/image/build-image.sh)
#   target/guest/<machine>/...    the guest tool (tools/build-guest.sh)
#
# Requires bash 3.2+ and python3.
set -euo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)
BUILD_IMAGE_REF=${SYSEMBLE_VM_BUILD_IMAGE:-debian:trixie}

# Debian's name of the image's architecture, and the processor's own.
case "$(uname -s)/$(uname -m)" in
  */arm64 | */aarch64) ARCH=arm64 MACHINE=aarch64 ;;
  Linux/x86_64) ARCH=amd64 MACHINE=x86_64 ;;
  *) ARCH="" MACHINE=aarch64 ;;
esac

BASE="$REPO_ROOT/engine/vm/image/build"
GUEST="$REPO_ROOT/target/guest/$MACHINE/sysemble-guest"
OUT="$SCRIPT_DIR/build"
VERIFY=""

usage() {
  cat <<USAGE
Usage: engine/vm/checker/build-checker.sh [options]

Build the image of the checker machine of sealed verdicts on peer targets.

Options:
  --base <dir>     built workspace image (default: engine/vm/image/build)
  --guest <file>   static sysemble-guest for this host's architecture
                   (default: target/guest/$MACHINE/sysemble-guest)
  --out <dir>      where checker.img and sysemble-checker.json go
                   (default: engine/vm/checker/build)
  --verify <dir>   check an image that is there; build nothing
  -h, --help       show this help and exit 0

To use it: copy <out> to \$SYSEMBLE_HOME/images/sysemble-checker-<version>, or
name it in SYSEMBLE_CHECKER_IMAGE_DIR.

Exit codes: 0 success, 1 build or verification failure, 2 usage error.
USAGE
}
die() { printf 'build-checker: error: %s\n' "$*" >&2; exit 1; }
usage_error() { printf 'build-checker: error: %s\n' "$*" >&2; usage >&2; exit 2; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    -h | --help) usage; exit 0 ;;
    --base | --guest | --out | --verify)
      [ "$#" -ge 2 ] || usage_error "$1 requires a value"
      case "$1" in
        --base) BASE=$2 ;;
        --guest) GUEST=$2 ;;
        --out) OUT=$2 ;;
        --verify) VERIFY=$2 ;;
      esac
      shift 2
      ;;
    *) usage_error "unknown argument: $1" ;;
  esac
done

verify() { # dir
  # A Mac can only boot arm64; elsewhere an image of either kind may be checked.
  local arches="arm64 amd64"
  [ "$(uname -s)" != Darwin ] || arches=arm64
  python3 - "$1" "$(tr -d '[:space:]' <"$SCRIPT_DIR/version")" "$arches" <<'PY'
import hashlib, json, os, sys
directory, version, arches = sys.argv[1:4]
def fail(why):
    sys.exit("build-checker: error: %s: %s" % (directory, why))
try:
    with open(os.path.join(directory, "sysemble-checker.json"), encoding="utf-8") as file:
        manifest = json.load(file)
except (OSError, ValueError) as error:
    fail("sysemble-checker.json cannot be read: %s" % error)
for key, expected in (("schema", 1), ("name", "sysemble-checker"), ("version", version),
                      ("protocol", 2)):
    if manifest.get(key) != expected:
        fail("%s is %r, not %r" % (key, manifest.get(key), expected))
if manifest.get("arch") not in arches.split():
    fail("arch is %r, not %s" % (manifest.get("arch"), " or ".join(map(repr, arches.split()))))
disk = manifest.get("disk") or {}
if disk.get("path") != "checker.img":
    fail("disk.path is %r" % disk.get("path"))
path = os.path.join(directory, "checker.img")
try:
    with open(path, "rb") as file:
        head = file.read(1024)
        file.seek(0)
        digest = hashlib.sha256()
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
except OSError as error:
    fail("checker.img cannot be read: %s" % error)
if os.path.getsize(path) != disk.get("size_bytes") or os.path.getsize(path) % 512:
    fail("checker.img is %d bytes" % os.path.getsize(path))
if digest.hexdigest() != disk.get("sha256"):
    fail("checker.img is not the one the manifest names")
if head[512:520] != b"EFI PART":
    fail("checker.img has no partition table")
print("build-checker: OK sysemble-checker:%s, %s, %d bytes, sha256 %s"
      % (version, manifest["arch"], disk["size_bytes"], disk["sha256"]))
PY
}

command -v python3 >/dev/null 2>&1 || die "python3 is required"
if [ -n "$VERIFY" ]; then
  verify "$VERIFY"
  exit 0
fi

[ -n "$ARCH" ] || die "the checker is built on arm64 hosts and on x86_64 Linux; this one is $(uname -s) on $(uname -m)"
command -v docker >/dev/null 2>&1 || die "Docker is required"
docker info >/dev/null 2>&1 || die "the Docker daemon is not reachable"
[ -f "$BASE/disk.img" ] || die "no workspace image in $BASE: build it with engine/vm/image/build-image.sh"
[ -f "$GUEST" ] || die "no guest tool at $GUEST: build it with tools/build-guest.sh --arch $MACHINE"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd -P)
BASE=$(cd "$BASE" && pwd -P)
GUEST_DIR=$(cd "$(dirname "$GUEST")" && pwd -P)

docker run --rm --platform "linux/$ARCH" \
  -e SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}" \
  -v "$SCRIPT_DIR":/checker:ro \
  -v "$BASE":/base:ro \
  -v "$GUEST_DIR":/guest:ro \
  -v "$OUT":/out \
  "$BUILD_IMAGE_REF" \
  bash /checker/in-container-build.sh --base /base --guest "/guest/$(basename "$GUEST")" --out /out \
  || die "the build failed; its output is above"
verify "$OUT"
