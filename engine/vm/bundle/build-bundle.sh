#!/usr/bin/env bash
# Build and verify the Sysemble VM payload bundle (P1-e5c).
#
# The bundle is the read-only payload that ships in
# Sysemble.app/Contents/Resources/engine-vm/, and in the package for x86_64
# Linux at /usr/lib/sysemble/Resources/engine-vm/:
#
#   sysemble-vm.json    image v2 manifest (copied from the image build dir)
#   disk.img.zst        the 12 GiB sparse root disk, compressed with zstd -19
#   vmlinuz             kernel
#   initrd.img          initramfs
#   engine-image.tar    amd64 engine OCI archive (docker save); only with an
#                       arm64 image, for a Mac's builds in the machine
#   bundle.json         frozen integrity/version manifest
#
# The compressed disk is produced with a single zstd worker so the bytes (and
# therefore the recorded sha256) are reproducible for a fixed zstd version.
# When host zstd is unavailable the script falls back to Docker alpine:3.20,
# streaming the sparse file through the container (the 12 GiB is never copied
# to a temporary uncompressed file).
#
# Usage:
#   bash engine/vm/bundle/build-bundle.sh
#   bash engine/vm/bundle/build-bundle.sh --verify engine/vm/bundle/build
#
# Exit codes: 0 success, 1 build/verification failure, 2 usage error.
set -euo pipefail

case "$0" in
  */*) SCRIPT_PATH=$0 ;;
  *) SCRIPT_PATH=./$0 ;;
esac
SCRIPT_DIR=$(cd "$(dirname "$SCRIPT_PATH")" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)

IMAGE_DIR="$REPO_ROOT/engine/vm/image/build"
ENGINE_IMAGE="$REPO_ROOT/engine/image/build/engine-image.tar"
OUT_DIR="$SCRIPT_DIR/build"
APP_MIN_VERSION="0.0.1"
VERIFY_DIR=""

BUNDLE_SCHEMA=1
MANIFEST_NAME="sysemble-vm.json"
EXPECTED_FILES="sysemble-vm.json disk.img.zst vmlinuz initrd.img engine-image.tar"

usage() {
  cat <<EOF
Usage: bash engine/vm/bundle/build-bundle.sh [options]

Build Sysemble's VM payload bundle from the P1-e5 image v2 build directory.

Options:
  --image-dir DIR        VM image directory (default: engine/vm/image/build)
  --engine-image FILE    engine OCI archive (default: engine/image/build/engine-image.tar)
  --out DIR              bundle output directory (default: engine/vm/bundle/build)
  --app-min-version VER  minimum Sysemble app version (default: 0.0.1)
  --verify DIR           verify an existing bundle instead of building one
  -h, --help             show this help and exit 0

Build writes to --out: $EXPECTED_FILES and bundle.json; without
engine-image.tar where the image is for amd64: that archive is for the builds
in the machine, which Linux has none of. bundle.json
freezes the schema, image version, app minimum version, installed disk
size/sha256, and every file's sha256/size. When the engine archive's sibling
engine-image.json exists, its ref/sha256 are recorded and cross-checked.

The disk is compressed with "zstd -19 -T1" (single-threaded, reproducible).
If zstd is not on PATH, Docker alpine:3.20 is used as a streaming fallback.

--verify recomputes every recorded sha256/size, checks the disk hash against
the VM manifest, checks vm_version, and cross-checks engine-image.json when
present. Verification failures exit 1 with a readable reason.

Exit codes: 0 success, 1 failure, 2 usage error.
EOF
}

usage_error() {
  printf 'build-bundle: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

die() {
  printf 'build-bundle: error: %s\n' "$*" >&2
  exit 1
}

abspath() {
  case "$1" in
    /*) printf '%s\n' "$1" ;;
    *) printf '%s/%s\n' "$PWD" "$1" ;;
  esac
}

file_size() {
  if stat -f %z "$1" >/dev/null 2>&1; then
    stat -f %z "$1"
  else
    stat -c %s "$1"
  fi
}

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    die "shasum or sha256sum is required"
  fi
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

require_python() {
  command -v python3 >/dev/null 2>&1 ||
    die "python3 is required (it writes and verifies bundle.json)"
}

engine_manifest_path() {
  case "$ENGINE_IMAGE" in
    *.tar) printf '%s.json\n' "${ENGINE_IMAGE%.tar}" ;;
    *) printf '%s.json\n' "$ENGINE_IMAGE" ;;
  esac
}

compress_disk() {
  src=$1
  dst=$2

  if command -v zstd >/dev/null 2>&1; then
    printf 'compressor: %s\n' "$(zstd --version 2>/dev/null | head -n 1)"
    printf 'command: zstd -19 -T1 --no-progress %s -> %s\n' "$src" "$dst"
    zstd -19 -T1 --no-progress -f "$src" -o "$dst" ||
      die "zstd failed while compressing $src"
    return
  fi

  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    printf 'compressor: host zstd not found; Docker alpine:3.20 fallback\n'
    printf 'command: docker run ... zstd -19 -T1 -c /src/%s > %s\n' \
      "$(basename "$src")" "$dst"
    # The bind mount is read-only and reads the sparse file directly; only the
    # compressed stream crosses the container boundary.
    docker run --rm \
      -e SRC_NAME="$(basename "$src")" \
      -v "$(dirname "$src"):/src:ro" \
      alpine:3.20 \
      sh -c 'apk add --no-cache zstd >/dev/null 2>&1 && exec zstd -19 -T1 --no-progress -c "/src/$SRC_NAME"' \
      >"$dst" ||
      die "Docker zstd fallback failed; install zstd on PATH (e.g. brew install zstd)"
    return
  fi

  die "zstd not found and Docker fallback unavailable; install zstd (e.g. brew install zstd)"
}

read_manifest() {
  python3 - "$1" <<'PY'
import json
import sys

try:
    with open(sys.argv[1], "r", encoding="utf-8") as handle:
        manifest = json.load(handle)
except OSError as exc:
    print(f"cannot read manifest: {exc}", file=sys.stderr)
    raise SystemExit(1)
except ValueError as exc:
    print(f"manifest is not valid JSON: {exc}", file=sys.stderr)
    raise SystemExit(1)

disk = manifest.get("disk") or {}
kernel = manifest.get("kernel") or {}
initrd = manifest.get("initrd") or {}

print(manifest.get("schema", ""))
print(manifest.get("version", ""))
print(manifest.get("name", "sysemble-vm"))
print(manifest.get("ref", ""))
print(disk.get("sha256", ""))
print(disk.get("size_bytes", ""))
print(kernel.get("sha256", ""))
print(initrd.get("sha256", ""))
print(manifest.get("arch", ""))
PY
}

read_engine_manifest() {
  python3 - "$1" <<'PY'
import json
import sys

try:
    with open(sys.argv[1], "r", encoding="utf-8") as handle:
        manifest = json.load(handle)
except OSError as exc:
    print(f"cannot read engine manifest: {exc}", file=sys.stderr)
    raise SystemExit(1)
except ValueError as exc:
    print(f"engine manifest is not valid JSON: {exc}", file=sys.stderr)
    raise SystemExit(1)

print(manifest.get("ref", ""))
print(manifest.get("sha256", ""))
print(manifest.get("size_bytes", ""))
PY
}

write_bundle_json() {
  python3 - \
    "$OUT_DIR/bundle.json.tmp" \
    "$VM_VERSION" "$VM_IMAGE_NAME" "$VM_IMAGE_REF" "$APP_MIN_VERSION" "$DISK_SIZE_BYTES" "$DISK_SHA256" \
    "$SYS_SHA256" "$SYS_SIZE" \
    "$ZST_SHA256" "$ZST_SIZE" \
    "$KERNEL_SHA256" "$KERNEL_SIZE" \
    "$INITRD_SHA256" "$INITRD_SIZE" \
    "$ENGINE_SHA256" "$ENGINE_SIZE" \
    "$ENGINE_REF" "$ENGINE_MANIFEST_SHA256" <<'PY'
import json
import sys

(
    out_path,
    vm_version,
    image_name,
    image_ref,
    app_min_version,
    disk_size_bytes,
    disk_sha256,
    sys_sha256,
    sys_size,
    zst_sha256,
    zst_size,
    kernel_sha256,
    kernel_size,
    initrd_sha256,
    initrd_size,
    engine_sha256,
    engine_size,
    engine_ref,
    engine_manifest_sha256,
) = sys.argv[1:]

document = {
    "schema": 1,
    "vm_version": vm_version,
    "image_name": image_name or "sysemble-vm",
    "image_ref": image_ref or f"sysemble-vm:{vm_version}",
    "app_min_version": app_min_version,
}
if engine_ref:
    document["engine_image_ref"] = engine_ref
if engine_manifest_sha256:
    document["engine_image_sha256"] = engine_manifest_sha256

document["installed"] = {
    "disk_size_bytes": int(disk_size_bytes),
    "disk_sha256": disk_sha256,
}
document["files"] = {
    "sysemble-vm.json": {
        "sha256": sys_sha256,
        "size_bytes": int(sys_size),
    },
    "disk.img.zst": {
        "sha256": zst_sha256,
        "size_bytes": int(zst_size),
    },
    "vmlinuz": {
        "sha256": kernel_sha256,
        "size_bytes": int(kernel_size),
    },
    "initrd.img": {
        "sha256": initrd_sha256,
        "size_bytes": int(initrd_size),
    },
}
if engine_sha256:
    document["files"]["engine-image.tar"] = {
        "sha256": engine_sha256,
        "size_bytes": int(engine_size),
    }

with open(out_path, "w", encoding="utf-8") as handle:
    json.dump(document, handle, indent=2)
    handle.write("\n")
PY
}

verify_bundle() {
  bundle_dir=$1
  require_python

  if [ ! -d "$bundle_dir" ]; then
    die "bundle directory not found: $bundle_dir"
  fi
  if [ ! -f "$bundle_dir/bundle.json" ]; then
    die "missing $bundle_dir/bundle.json (run build-bundle.sh first)"
  fi
  if [ ! -f "$bundle_dir/$MANIFEST_NAME" ]; then
    die "missing $bundle_dir/$MANIFEST_NAME"
  fi

  python3 - "$bundle_dir" "$(engine_manifest_path)" <<'PY'
import hashlib
import json
import os
import re
import sys

bundle_dir = sys.argv[1]
engine_manifest_path = sys.argv[2]
expected_files = [
    "sysemble-vm.json",
    "disk.img.zst",
    "vmlinuz",
    "initrd.img",
    "engine-image.tar",
]
sha_re = re.compile(r"^[0-9a-f]{64}$")
version_re = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
errors = []
warnings = []


def fail(message):
    errors.append(message)


def warn(message):
    warnings.append(message)


def human(size):
    value = float(size)
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if value < 1024 or unit == "TiB":
            if unit == "B":
                return f"{int(value)} {unit}"
            return f"{value:.1f} {unit}"
        value /= 1024
    return f"{size} B"


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def load_json(path, label):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as exc:
        fail(f"cannot read {label}: {exc}")
    except ValueError as exc:
        fail(f"{label} is not valid JSON: {exc}")
    return None


bundle = load_json(os.path.join(bundle_dir, "bundle.json"), "bundle.json")
if bundle is None:
    for message in errors:
        print(f"FAIL: {message}")
    raise SystemExit(1)

if bundle.get("schema") != 1:
    fail(f"bundle.json schema must be 1, got {bundle.get('schema')!r}")

vm_version = bundle.get("vm_version")
if not isinstance(vm_version, str) or not vm_version:
    fail("bundle.json vm_version must be a non-empty string")

app_min_version = bundle.get("app_min_version")
if not isinstance(app_min_version, str) or not version_re.match(app_min_version):
    fail(
        "bundle.json app_min_version must look like MAJOR.MINOR.PATCH, "
        f"got {app_min_version!r}"
    )

installed = bundle.get("installed")
if not isinstance(installed, dict):
    fail("bundle.json installed must be an object")
    installed = {}
disk_size_bytes = installed.get("disk_size_bytes")
disk_sha256 = installed.get("disk_sha256")
if not isinstance(disk_size_bytes, int) or isinstance(disk_size_bytes, bool):
    fail("bundle.json installed.disk_size_bytes must be an integer")
if not isinstance(disk_sha256, str) or not sha_re.match(disk_sha256):
    fail("bundle.json installed.disk_sha256 must be 64 lowercase hex characters")

manifest = load_json(
    os.path.join(bundle_dir, "sysemble-vm.json"), "sysemble-vm.json"
)
if manifest is None:
    manifest = {}

# There are no builds in the machine on Linux, which an amd64 image is for.
if manifest.get("arch") == "amd64":
    expected_files.remove("engine-image.tar")

manifest_disk = manifest.get("disk") or {}
manifest_disk_size = manifest_disk.get("size_bytes")
manifest_disk_sha = manifest_disk.get("sha256")

if isinstance(disk_size_bytes, int) and manifest_disk_size is not None:
    if disk_size_bytes != manifest_disk_size:
        fail(
            "installed.disk_size_bytes does not match sysemble-vm.json "
            f"disk.size_bytes ({disk_size_bytes} != {manifest_disk_size})"
        )
if isinstance(disk_sha256, str) and manifest_disk_sha:
    if disk_sha256 != manifest_disk_sha:
        fail(
            "installed.disk_sha256 does not match sysemble-vm.json "
            "disk.sha256"
        )
if vm_version != manifest.get("version"):
    fail(
        "vm_version does not match sysemble-vm.json version "
        f"({vm_version!r} != {manifest.get('version')!r})"
    )
recorded_name = bundle.get("image_name")
if recorded_name and recorded_name != manifest.get("name"):
    fail(
        "image_name does not match sysemble-vm.json name "
        f"({recorded_name!r} != {manifest.get('name')!r})"
    )
recorded_ref = bundle.get("image_ref")
if recorded_ref and recorded_ref != manifest.get("ref"):
    fail(
        "image_ref does not match sysemble-vm.json ref "
        f"({recorded_ref!r} != {manifest.get('ref')!r})"
    )

files = bundle.get("files")
if not isinstance(files, dict):
    fail("bundle.json files must be an object")
    files = {}

missing = [name for name in expected_files if name not in files]
extra = sorted(name for name in files if name not in expected_files)
if missing:
    fail(f"bundle.json files is missing: {', '.join(missing)}")
if extra:
    fail(f"bundle.json files has unexpected entries: {', '.join(extra)}")

for name in expected_files:
    metadata = files.get(name)
    if not isinstance(metadata, dict):
        if name in files:
            fail(f"bundle.json files.{name} must be an object")
        continue

    recorded_sha = metadata.get("sha256")
    recorded_size = metadata.get("size_bytes")
    if not isinstance(recorded_sha, str) or not sha_re.match(recorded_sha):
        fail(f"bundle.json files.{name}.sha256 must be 64 lowercase hex characters")
    if not isinstance(recorded_size, int) or isinstance(recorded_size, bool):
        fail(f"bundle.json files.{name}.size_bytes must be an integer")

    path = os.path.join(bundle_dir, name)
    if not os.path.isfile(path):
        fail(f"missing bundle file: {name}")
        continue

    actual_size = os.path.getsize(path)
    actual_sha = sha256_file(path)
    sha_ok = isinstance(recorded_sha, str) and bool(sha_re.match(recorded_sha))
    size_ok = isinstance(recorded_size, int) and not isinstance(recorded_size, bool)
    if sha_ok and actual_sha != recorded_sha:
        fail(
            f"{name}: sha256 mismatch (recorded {recorded_sha}, "
            f"actual {actual_sha})"
        )
    if size_ok and actual_size != recorded_size:
        fail(
            f"{name}: size mismatch (recorded {recorded_size}, "
            f"actual {actual_size})"
        )
    if sha_ok and size_ok and actual_sha == recorded_sha and actual_size == recorded_size:
        print(
            f"PASS file {name}: {recorded_size} bytes "
            f"({human(recorded_size)}), sha256 {actual_sha}"
        )

# The bundle directory is a frozen unit; refuse stray visible files so a stale
# disk.img.zst cannot silently ship next to a newer bundle.json.
for entry in sorted(os.listdir(bundle_dir)):
    if entry.startswith(".") or entry == "bundle.json":
        continue
    if entry not in expected_files:
        fail(f"unexpected file in bundle directory: {entry}")

for field, filename in (("kernel", "vmlinuz"), ("initrd", "initrd.img")):
    recorded = (manifest.get(field) or {}).get("sha256")
    bundled = (files.get(filename) or {}).get("sha256")
    if recorded and bundled and recorded != bundled:
        fail(
            f"{filename}: sha256 does not match sysemble-vm.json "
            f"{field}.sha256"
        )

engine_manifest_sha = (files.get("engine-image.tar") or {}).get("sha256")
if "engine-image.tar" not in expected_files:
    pass
elif os.path.isfile(engine_manifest_path):
    engine_manifest = load_json(engine_manifest_path, "engine-image.json")
    if engine_manifest is not None:
        source_sha = engine_manifest.get("sha256")
        source_size = engine_manifest.get("size_bytes")
        if isinstance(engine_manifest_sha, str) and source_sha != engine_manifest_sha:
            fail(
                "engine-image.tar sha256 does not match engine-image.json "
                f"({engine_manifest_sha} != {source_sha})"
            )
        recorded_engine_sha = bundle.get("engine_image_sha256")
        if recorded_engine_sha and source_sha and recorded_engine_sha != source_sha:
            fail(
                "bundle.json engine_image_sha256 does not match "
                f"engine-image.json ({recorded_engine_sha} != {source_sha})"
            )
        recorded_engine_ref = bundle.get("engine_image_ref")
        source_ref = engine_manifest.get("ref")
        if recorded_engine_ref and source_ref and recorded_engine_ref != source_ref:
            fail(
                "bundle.json engine_image_ref does not match "
                f"engine-image.json ({recorded_engine_ref!r} != {source_ref!r})"
            )
        bundled_size = (files.get("engine-image.tar") or {}).get("size_bytes")
        if source_size is not None and bundled_size != source_size:
            fail(
                "engine-image.tar size does not match engine-image.json "
                f"({bundled_size} != {source_size})"
            )
        print(
            "PASS engine-image.json: "
            f"ref {source_ref}, sha256 {source_sha}, "
            f"{source_size} bytes ({human(source_size or 0)})"
        )
else:
    warn(
        f"engine-image.json not found at {engine_manifest_path}; "
        "source archive cross-check skipped"
    )

if warnings:
    for message in warnings:
        print(f"WARN: {message}")
if errors:
    for message in errors:
        print(f"FAIL: {message}")
    print(f"verify: FAILED ({len(errors)} problem(s))")
    raise SystemExit(1)

print(
    "verify: OK "
    f"({len(expected_files)} files, vm_version {vm_version}, "
    f"app_min_version {app_min_version})"
)
PY
}

build_bundle() {
  require_python

  [ -d "$IMAGE_DIR" ] || die "image directory not found: $IMAGE_DIR"
  [ -f "$IMAGE_DIR/$MANIFEST_NAME" ] ||
    die "missing $IMAGE_DIR/$MANIFEST_NAME"
  [ -f "$IMAGE_DIR/disk.img" ] || die "missing $IMAGE_DIR/disk.img"
  [ -f "$IMAGE_DIR/vmlinuz" ] || die "missing $IMAGE_DIR/vmlinuz"
  [ -f "$IMAGE_DIR/initrd.img" ] || die "missing $IMAGE_DIR/initrd.img"

  manifest_info=$(read_manifest "$IMAGE_DIR/$MANIFEST_NAME") ||
    die "failed to parse $IMAGE_DIR/$MANIFEST_NAME"
  VM_SCHEMA=$(printf '%s\n' "$manifest_info" | sed -n '1p')
  VM_VERSION=$(printf '%s\n' "$manifest_info" | sed -n '2p')
  VM_IMAGE_NAME=$(printf '%s\n' "$manifest_info" | sed -n '3p')
  VM_IMAGE_REF=$(printf '%s\n' "$manifest_info" | sed -n '4p')
  DISK_SHA256=$(printf '%s\n' "$manifest_info" | sed -n '5p')
  DISK_SIZE_BYTES=$(printf '%s\n' "$manifest_info" | sed -n '6p')
  KERNEL_SHA256=$(printf '%s\n' "$manifest_info" | sed -n '7p')
  INITRD_SHA256=$(printf '%s\n' "$manifest_info" | sed -n '8p')
  WITH_ENGINE=1
  [ "$(printf '%s\n' "$manifest_info" | sed -n '9p')" != amd64 ] || WITH_ENGINE=0
  [ "$WITH_ENGINE" -eq 0 ] || [ -f "$ENGINE_IMAGE" ] ||
    die "missing engine archive: $ENGINE_IMAGE"

  [ "$VM_SCHEMA" = "1" ] || die "unsupported VM manifest schema: $VM_SCHEMA"
  [ -n "$VM_VERSION" ] || die "VM manifest has no version"
  [ -n "$VM_IMAGE_NAME" ] || VM_IMAGE_NAME="sysemble-vm"
  [ -n "$VM_IMAGE_REF" ] || VM_IMAGE_REF="$VM_IMAGE_NAME:$VM_VERSION"
  printf '%s' "$DISK_SHA256" | grep -Eq '^[0-9a-f]{64}$' ||
    die "VM manifest disk.sha256 is missing or invalid"
  printf '%s' "$KERNEL_SHA256" | grep -Eq '^[0-9a-f]{64}$' ||
    die "VM manifest kernel.sha256 is missing or invalid"
  printf '%s' "$INITRD_SHA256" | grep -Eq '^[0-9a-f]{64}$' ||
    die "VM manifest initrd.sha256 is missing or invalid"
  printf '%s' "$DISK_SIZE_BYTES" | grep -Eq '^[0-9]+$' ||
    die "VM manifest disk.size_bytes is missing or invalid"
  printf '%s' "$APP_MIN_VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' ||
    die "--app-min-version must look like MAJOR.MINOR.PATCH"

  actual_manifest_size=$(file_size "$IMAGE_DIR/disk.img")
  [ "$actual_manifest_size" = "$DISK_SIZE_BYTES" ] ||
    die "disk.img size ($actual_manifest_size) does not match manifest disk.size_bytes ($DISK_SIZE_BYTES)"

  actual_kernel_sha=$(sha256_file "$IMAGE_DIR/vmlinuz")
  [ "$actual_kernel_sha" = "$KERNEL_SHA256" ] ||
    die "vmlinuz sha256 does not match sysemble-vm.json (run the image build first)"
  actual_initrd_sha=$(sha256_file "$IMAGE_DIR/initrd.img")
  [ "$actual_initrd_sha" = "$INITRD_SHA256" ] ||
    die "initrd.img sha256 does not match sysemble-vm.json (run the image build first)"

  ENGINE_REF=""
  ENGINE_MANIFEST_SHA256=""
  ENGINE_MANIFEST_SIZE=""
  engine_manifest=$(engine_manifest_path)
  if [ "$WITH_ENGINE" -eq 0 ]; then
    :
  elif [ -f "$engine_manifest" ]; then
    engine_info=$(read_engine_manifest "$engine_manifest") ||
      die "failed to parse $engine_manifest"
    ENGINE_REF=$(printf '%s\n' "$engine_info" | sed -n '1p')
    ENGINE_MANIFEST_SHA256=$(printf '%s\n' "$engine_info" | sed -n '2p')
    ENGINE_MANIFEST_SIZE=$(printf '%s\n' "$engine_info" | sed -n '3p')
    printf '%s' "$ENGINE_MANIFEST_SHA256" | grep -Eq '^[0-9a-f]{64}$' ||
      die "$engine_manifest sha256 is missing or invalid"
  else
    printf 'WARN: %s not found; engine_image_ref/sha256 will not be recorded\n' \
      "$engine_manifest" >&2
  fi

  if [ "$WITH_ENGINE" -eq 1 ]; then
    actual_engine_sha=$(sha256_file "$ENGINE_IMAGE")
    actual_engine_size=$(file_size "$ENGINE_IMAGE")
  fi
  if [ -n "$ENGINE_MANIFEST_SHA256" ]; then
    [ "$actual_engine_sha" = "$ENGINE_MANIFEST_SHA256" ] ||
      die "engine archive sha256 does not match $engine_manifest (run engine/image/export-image.sh)"
    if [ -n "$ENGINE_MANIFEST_SIZE" ]; then
      [ "$actual_engine_size" = "$ENGINE_MANIFEST_SIZE" ] ||
        die "engine archive size does not match $engine_manifest"
    fi
  fi

  mkdir -p "$OUT_DIR"
  out_parent=$(cd "$OUT_DIR" && pwd -P)
  [ -n "$out_parent" ] || die "cannot resolve output directory"

  tmp_zst="$OUT_DIR/.disk.img.zst.tmp.$$"
  tmp_json="$OUT_DIR/bundle.json.tmp"
  cleanup() {
    rm -f "$tmp_zst" "$tmp_json"
  }
  trap cleanup EXIT

  # A stale bundle.json must not survive a failed rebuild and claim old hashes.
  rm -f "$OUT_DIR/bundle.json"

  printf 'bundle: %s\n' "$OUT_DIR"
  printf 'image:  %s (v%s, disk %s)\n' "$IMAGE_DIR" "$VM_VERSION" \
    "$(human_size "$DISK_SIZE_BYTES")"
  printf 'copying the manifest, the kernel and what else comes along...\n'
  cp -f "$IMAGE_DIR/$MANIFEST_NAME" "$OUT_DIR/$MANIFEST_NAME"
  cp -f "$IMAGE_DIR/vmlinuz" "$OUT_DIR/vmlinuz"
  cp -f "$IMAGE_DIR/initrd.img" "$OUT_DIR/initrd.img"
  if [ "$WITH_ENGINE" -eq 1 ]; then
    cp -f "$ENGINE_IMAGE" "$OUT_DIR/engine-image.tar"
  else
    rm -f "$OUT_DIR/engine-image.tar"
  fi

  printf 'compressing disk.img -> disk.img.zst (zstd -19, this takes 1-3 minutes)...\n'
  start=$(date +%s)
  compress_disk "$IMAGE_DIR/disk.img" "$tmp_zst"
  elapsed=$(( $(date +%s) - start ))
  [ -s "$tmp_zst" ] || die "compression produced an empty disk.img.zst"
  mv -f "$tmp_zst" "$OUT_DIR/disk.img.zst"
  chmod 644 "$OUT_DIR/disk.img.zst"

  SYS_SIZE=$(file_size "$OUT_DIR/$MANIFEST_NAME")
  KERNEL_SIZE=$(file_size "$OUT_DIR/vmlinuz")
  INITRD_SIZE=$(file_size "$OUT_DIR/initrd.img")
  ENGINE_SIZE=0
  [ "$WITH_ENGINE" -eq 0 ] || ENGINE_SIZE=$(file_size "$OUT_DIR/engine-image.tar")
  ZST_SIZE=$(file_size "$OUT_DIR/disk.img.zst")

  SYS_SHA256=$(sha256_file "$OUT_DIR/$MANIFEST_NAME")
  ZST_SHA256=$(sha256_file "$OUT_DIR/disk.img.zst")
  KERNEL_SHA256=$(sha256_file "$OUT_DIR/vmlinuz")
  INITRD_SHA256=$(sha256_file "$OUT_DIR/initrd.img")
  ENGINE_SHA256=""
  [ "$WITH_ENGINE" -eq 0 ] || ENGINE_SHA256=$(sha256_file "$OUT_DIR/engine-image.tar")

  write_bundle_json
  mv -f "$tmp_json" "$OUT_DIR/bundle.json"
  trap - EXIT

  total_size=$(( SYS_SIZE + ZST_SIZE + KERNEL_SIZE + INITRD_SIZE + ENGINE_SIZE ))
  bundle_meta_size=$(file_size "$OUT_DIR/bundle.json")
  total_size=$(( total_size + bundle_meta_size ))

  printf '\nbundle built in %ss\n' "$elapsed"
  printf '  %-20s %12s  (%s)\n' "sysemble-vm.json" "$SYS_SIZE" "$(human_size "$SYS_SIZE")"
  printf '  %-20s %12s  (%s)\n' "disk.img.zst" "$ZST_SIZE" "$(human_size "$ZST_SIZE")"
  printf '    disk.img (logical) %10s  (%s -> %.1f%%)\n' \
    "$DISK_SIZE_BYTES" "$(human_size "$DISK_SIZE_BYTES")" \
    "$(awk -v c="$ZST_SIZE" -v u="$DISK_SIZE_BYTES" 'BEGIN { printf 100 * c / u }')"
  printf '  %-20s %12s  (%s)\n' "vmlinuz" "$KERNEL_SIZE" "$(human_size "$KERNEL_SIZE")"
  printf '  %-20s %12s  (%s)\n' "initrd.img" "$INITRD_SIZE" "$(human_size "$INITRD_SIZE")"
  [ "$WITH_ENGINE" -eq 0 ] ||
    printf '  %-20s %12s  (%s)\n' "engine-image.tar" "$ENGINE_SIZE" "$(human_size "$ENGINE_SIZE")"
  printf '  %-20s %12s  (%s)\n' "bundle.json" "$bundle_meta_size" "$(human_size "$bundle_meta_size")"
  printf '  %-20s %12s  (%s)\n' "total" "$total_size" "$(human_size "$total_size")"
  printf '\nvm_version: %s\n' "$VM_VERSION"
  printf 'app_min_version: %s\n' "$APP_MIN_VERSION"
  printf 'installed.disk_size_bytes: %s\n' "$DISK_SIZE_BYTES"
  printf 'installed.disk_sha256: %s\n' "$DISK_SHA256"
  printf 'disk.img.zst sha256: %s\n' "$ZST_SHA256"
  if [ -n "$ENGINE_REF" ]; then
    printf 'engine_image_ref: %s\n' "$ENGINE_REF"
    printf 'engine_image_sha256: %s\n' "$ENGINE_MANIFEST_SHA256"
  fi
  printf '\nnext: bash engine/vm/bundle/build-bundle.sh --verify %s\n' "$OUT_DIR"
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --image-dir)
      [ "$#" -ge 2 ] || usage_error "--image-dir requires a value"
      IMAGE_DIR=$2
      shift 2
      ;;
    --engine-image)
      [ "$#" -ge 2 ] || usage_error "--engine-image requires a value"
      ENGINE_IMAGE=$2
      shift 2
      ;;
    --out)
      [ "$#" -ge 2 ] || usage_error "--out requires a value"
      OUT_DIR=$2
      shift 2
      ;;
    --app-min-version)
      [ "$#" -ge 2 ] || usage_error "--app-min-version requires a value"
      APP_MIN_VERSION=$2
      shift 2
      ;;
    --verify)
      [ "$#" -ge 2 ] || usage_error "--verify requires a value"
      VERIFY_DIR=$2
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      printf 'build-bundle: error: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

IMAGE_DIR=$(abspath "$IMAGE_DIR")
ENGINE_IMAGE=$(abspath "$ENGINE_IMAGE")
OUT_DIR=$(abspath "$OUT_DIR")

if [ -n "$VERIFY_DIR" ]; then
  VERIFY_DIR=$(abspath "$VERIFY_DIR")
  verify_bundle "$VERIFY_DIR"
  exit 0
fi

build_bundle
