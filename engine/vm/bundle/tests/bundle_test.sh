#!/usr/bin/env bash
# Tests for the Sysemble VM payload bundle and manual .app packaging scripts
# (P1-e5c). Static checks run everywhere; the default mode also builds the real
# bundle (zstd-compressing the 12 GiB sparse disk) and verifies it.
#
#   bash engine/vm/bundle/tests/bundle_test.sh
#   bash engine/vm/bundle/tests/bundle_test.sh --skip-build   # verify only
#
# The real section checks the exact file set, bundle.json's frozen fields,
# every recorded sha256/size, and the decompressed disk sha256 by streaming
# zstd output through the hash tool (no 12 GiB temporary file is written).
#
# Requires bash 3.2+ (macOS /bin/bash); no bash 4 features.
set -u
set -o pipefail

case "$0" in
  */*) TEST_PATH=$0 ;;
  *) TEST_PATH=./$0 ;;
esac
TEST_DIR=$(cd "$(dirname "$TEST_PATH")" && pwd -P)
BUNDLE_SCRIPT_DIR=$(cd "$TEST_DIR/.." && pwd -P)
REPO_ROOT=$(cd "$BUNDLE_SCRIPT_DIR/../../.." && pwd -P)

BUILD="$BUNDLE_SCRIPT_DIR/build-bundle.sh"
PACKAGE="$BUNDLE_SCRIPT_DIR/package-macos.sh"
BUNDLE="$BUNDLE_SCRIPT_DIR/build"
IMAGE_DIR="$REPO_ROOT/engine/vm/image/build"
MANIFEST="$IMAGE_DIR/sysemble-vm.json"
ENGINE_JSON="$REPO_ROOT/engine/image/build/engine-image.json"
GITIGNORE="$BUNDLE_SCRIPT_DIR/.gitignore"

SKIP_BUILD=0
PASS_COUNT=0
FAIL_COUNT=0
SKIP_COUNT=0

usage() {
  cat <<'EOF'
Usage: bash engine/vm/bundle/tests/bundle_test.sh [options]

Runs static checks for build-bundle.sh/package-macos.sh, then builds the real
bundle from engine/vm/image/build and verifies it.

Options:
  --skip-build   do not rebuild; only verify the existing engine/vm/bundle/build
  -h, --help     show this help and exit 0

Exit codes: 0 all checks passed, 1 at least one check failed, 2 usage error.
EOF
}

pass() {
  PASS_COUNT=$((PASS_COUNT + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf 'FAIL: %s\n' "$1"
  if [ "$#" -ge 2 ] && [ -n "$2" ]; then
    printf '      %s\n' "$2"
  fi
}

skip() {
  SKIP_COUNT=$((SKIP_COUNT + 1))
  printf 'SKIP: %s\n' "$1"
}

die_usage() {
  printf 'bundle-test: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die_usage "unknown option: $1"
      ;;
  esac
done

TMP=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-bundle-test.XXXXXX") || {
  echo "bundle-test: error: mktemp failed" >&2
  exit 1
}
trap 'rm -rf "$TMP"' EXIT

expect_exit() {
  description=$1
  expected=$2
  shift 2
  log="$TMP/expect-exit.log"
  "$@" >"$log" 2>&1
  actual=$?
  if [ "$actual" -eq "$expected" ]; then
    pass "$description (exit $actual)"
  else
    fail "$description" "expected exit $expected, got $actual; output: $(tail -n 3 "$log" | tr '\n' ' ')"
  fi
}

expect_output() {
  description=$1
  needle=$2
  shift 2
  log="$TMP/expect-output.log"
  "$@" >"$log" 2>&1
  if grep -q -- "$needle" "$log"; then
    pass "$description"
  else
    fail "$description" "output did not contain '$needle'"
  fi
}

printable_size() {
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
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

# Stream the compressed disk through zstd and hash the output. Supports the
# same Docker fallback as build-bundle.sh when the host has no zstd.
decompress_sha256() {
  archive=$1
  if command -v zstd >/dev/null 2>&1; then
    zstd -dc --no-progress "$archive" | shasum -a 256 | awk '{print $1}'
    return
  fi
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    docker run --rm \
      -e SRC_NAME="$(basename "$archive")" \
      -v "$(dirname "$archive"):/src:ro" \
      alpine:3.20 \
      sh -c 'apk add --no-cache zstd >/dev/null 2>&1 && exec zstd -dc --no-progress "/src/$SRC_NAME"' \
      | shasum -a 256 | awk '{print $1}'
    return
  fi
  return 2
}

decompressed_size() {
  archive=$1
  if command -v zstd >/dev/null 2>&1; then
    zstd -lv "$archive" 2>&1 |
      sed -n 's/^Decompressed Size: .* (\([0-9][0-9]*\) B)$/\1/p' |
      head -n 1
    return
  fi
  return 2
}

echo "== static checks =="

if bash -n "$BUILD"; then
  pass "build-bundle.sh passes bash -n"
else
  fail "build-bundle.sh passes bash -n"
fi
if bash -n "$PACKAGE"; then
  pass "package-macos.sh passes bash -n"
else
  fail "package-macos.sh passes bash -n"
fi
if bash -n "$TEST_PATH"; then
  pass "bundle_test.sh passes bash -n"
else
  fail "bundle_test.sh passes bash -n"
fi

if [ -x "$BUILD" ]; then
  pass "build-bundle.sh is executable"
else
  fail "build-bundle.sh is executable"
fi
if [ -x "$PACKAGE" ]; then
  pass "package-macos.sh is executable"
else
  fail "package-macos.sh is executable"
fi

expect_exit "build-bundle.sh --help exits 0" 0 bash "$BUILD" --help
expect_output "build-bundle.sh help documents --image-dir" "--image-dir" bash "$BUILD" --help
expect_output "build-bundle.sh help documents --verify" "--verify" bash "$BUILD" --help
expect_exit "build-bundle.sh rejects unknown options" 2 bash "$BUILD" --bogus
expect_exit "build-bundle.sh --verify requires a value" 2 bash "$BUILD" --verify
expect_exit "build-bundle.sh --verify rejects a missing directory" 1 bash "$BUILD" --verify "$TMP/does-not-exist"

mkdir -p "$TMP/empty-bundle"
expect_exit "build-bundle.sh --verify rejects a directory without bundle.json" 1 \
  bash "$BUILD" --verify "$TMP/empty-bundle"
expect_output "missing bundle.json produces a readable error" "bundle.json" \
  bash "$BUILD" --verify "$TMP/empty-bundle"

mkdir -p "$TMP/fake-bundle"
cp "$MANIFEST" "$TMP/fake-bundle/sysemble-vm.json"
printf '{}\n' >"$TMP/fake-bundle/bundle.json"
expect_exit "build-bundle.sh --verify rejects an empty bundle.json" 1 \
  bash "$BUILD" --verify "$TMP/fake-bundle"
expect_output "invalid bundle.json reports the schema problem" "schema" \
  bash "$BUILD" --verify "$TMP/fake-bundle"

printf '{"schema":1,"vm_version":"0.0.0","app_min_version":"0.0.1","installed":{"disk_size_bytes":1,"disk_sha256":"%s"},"files":{}}\n' \
  "$(printf '0%.0s' $(seq 1 64))" >"$TMP/fake-bundle/bundle.json"
expect_exit "build-bundle.sh --verify rejects files {}" 1 \
  bash "$BUILD" --verify "$TMP/fake-bundle"
expect_output "missing files are named in the error" "missing" \
  bash "$BUILD" --verify "$TMP/fake-bundle"

expect_exit "package-macos.sh --help exits 0" 0 bash "$PACKAGE" --help
expect_output "package-macos.sh help documents --identity" "--identity" bash "$PACKAGE" --help
expect_exit "package-macos.sh rejects unknown options" 2 bash "$PACKAGE" --bogus
expect_exit "package-macos.sh --verify requires a value" 2 bash "$PACKAGE" --verify
expect_exit "package-macos.sh --verify rejects a missing app" 1 \
  bash "$PACKAGE" --verify "$TMP/Missing.app"

# The bundle is a separate build product: it must carry the image the runtime
# asks for by default, or the packaged app does not work. These run the check
# itself on stand-in bundles.
WANT_REF=$(sed -n 's/^pub const DEFAULT_IMAGE_REF: &str = "\(.*\)";$/\1/p' \
  "$REPO_ROOT/crates/sysemble-runtime/src/lib.rs" | head -n 1)
if [ -n "$WANT_REF" ]; then
  pass "the runtime's default image can be read from its source ($WANT_REF)"
else
  fail "the runtime's default image can be read from its source" "no DEFAULT_IMAGE_REF line"
fi
mkdir -p "$TMP/ref-same" "$TMP/ref-version-only" "$TMP/ref-other" "$TMP/ref-none"
printf '{"schema":1,"vm_version":"%s","image_ref":"%s"}\n' "${WANT_REF#sysemble-vm:}" "$WANT_REF" \
  >"$TMP/ref-same/bundle.json"
printf '{"schema":1,"vm_version":"%s"}\n' "${WANT_REF#sysemble-vm:}" >"$TMP/ref-version-only/bundle.json"
printf '{"schema":1,"vm_version":"0.0.0","image_ref":"sysemble-vm:0.0.0"}\n' >"$TMP/ref-other/bundle.json"
expect_exit "package-macos.sh --check-bundle accepts a bundle with the runtime's default image" 0 \
  bash "$PACKAGE" --bundle "$TMP/ref-same" --check-bundle
expect_exit "package-macos.sh --check-bundle accepts a bundle that only gives the version" 0 \
  bash "$PACKAGE" --bundle "$TMP/ref-version-only" --check-bundle
expect_exit "package-macos.sh --check-bundle refuses a bundle with another image" 1 \
  bash "$PACKAGE" --bundle "$TMP/ref-other" --check-bundle
expect_output "the refusal names the bundle's image" "carries sysemble-vm:0.0.0" \
  bash "$PACKAGE" --bundle "$TMP/ref-other" --check-bundle
expect_output "the refusal names the runtime's default image" "default image is $WANT_REF" \
  bash "$PACKAGE" --bundle "$TMP/ref-other" --check-bundle
expect_exit "package-macos.sh --check-bundle refuses a bundle without bundle.json" 1 \
  bash "$PACKAGE" --bundle "$TMP/ref-none" --check-bundle
# The same on the way that assembles the app (no --check-bundle): the stand-in
# bundles have nothing but bundle.json, so a run that gets past the image check
# stops at "bundle is incomplete", and one that does not names the two images.
expect_exit "assembling refuses a bundle with another image" 1 \
  bash "$PACKAGE" --bundle "$TMP/ref-other" --out "$TMP/no-app"
expect_output "assembling refuses it for the image, before anything else" "carries sysemble-vm:0.0.0" \
  bash "$PACKAGE" --bundle "$TMP/ref-other" --out "$TMP/no-app"
expect_output "assembling gets past the image check with the runtime's default image" \
  "is the runtime's default image" bash "$PACKAGE" --bundle "$TMP/ref-same" --out "$TMP/no-app"
expect_output "and then stops at the stand-in's missing files" "bundle is incomplete" \
  bash "$PACKAGE" --bundle "$TMP/ref-same" --out "$TMP/no-app"
if [ ! -e "$TMP/no-app" ]; then
  pass "none of these runs made an app"
else
  fail "none of these runs made an app" "$TMP/no-app exists"
fi

# A checkout where nothing has been built with --release yet: --build builds it,
# and only without --build is it missing. A stand-in repository whose cargo says
# that it was called and stops there.
CLEAN="$TMP/clean"
mkdir -p "$CLEAN/engine/vm/bundle/build" "$CLEAN/engine/vm/macos/.build/release" "$CLEAN/bin" \
  "$CLEAN/crates/sysemble-runtime/src" "$CLEAN/target/guest/aarch64" "$CLEAN/skills/sysemble" \
  "$CLEAN/apps/desktop/baselines/minimal" "$CLEAN/apps/desktop/src-tauri"
cp "$PACKAGE" "$CLEAN/engine/vm/bundle/package-macos.sh"
cp "$REPO_ROOT/crates/sysemble-runtime/src/lib.rs" "$CLEAN/crates/sysemble-runtime/src/lib.rs"
printf '#!/bin/sh\nexit 0\n' >"$CLEAN/engine/vm/bundle/build-bundle.sh"
for name in $(sed -n 's/^EXPECTED_BUNDLE_FILES="\(.*\)"$/\1/p' "$PACKAGE"); do
  : >"$CLEAN/engine/vm/bundle/build/$name"
done
cp "$TMP/ref-same/bundle.json" "$CLEAN/engine/vm/bundle/build/bundle.json"
printf '[package]\nversion = "9.9.9"\n' >"$CLEAN/apps/desktop/src-tauri/Cargo.toml"
printf '{"version": "9.9.9"}\n' >"$CLEAN/apps/desktop/src-tauri/tauri.conf.json"
: >"$CLEAN/skills/sysemble/SKILL.md"
: >"$CLEAN/apps/desktop/baselines/minimal/baseline.yaml"
: >"$CLEAN/engine/vm/macos/sysemble-vm.entitlements"
printf '#!/bin/sh\necho "the stand-in cargo was called: $*"\nexit 1\n' >"$CLEAN/bin/cargo"
printf '#!/bin/sh\n' | tee "$CLEAN/target/guest/aarch64/sysemble-guest" \
  >"$CLEAN/engine/vm/macos/.build/release/sysemble-vm"
chmod +x "$CLEAN/bin/cargo" "$CLEAN/target/guest/aarch64/sysemble-guest" \
  "$CLEAN/engine/vm/macos/.build/release/sysemble-vm"
expect_output "--build on a fresh checkout goes on to cargo" "the stand-in cargo was called: build --release" \
  env PATH="$CLEAN/bin:$PATH" bash "$CLEAN/engine/vm/bundle/package-macos.sh" --build --out "$TMP/no-app"
expect_output "without --build a fresh checkout has no desktop binary" "missing desktop binary" \
  env PATH="$CLEAN/bin:$PATH" bash "$CLEAN/engine/vm/bundle/package-macos.sh" --out "$TMP/no-app"

# The checker and the reader: an app without them works until somebody asks for a
# sealed verdict or a look at a disk, so a package has to have both, and the ones
# its runtime uses. With stand-ins that only have what is checked.
OWN="$BUNDLE_SCRIPT_DIR/own-images.sh"
stand_in() { # Resources kind arch [more of the manifest]
  python3 - "$1" "$2" "$3" "${4:-}" "$(tr -d '[:space:]' <"$REPO_ROOT/engine/vm/$2/version")" <<'PY'
import hashlib
import json
import os
import sys

resources, kind, arch, more, version = sys.argv[1:6]
there = os.path.join(resources, "images", "sysemble-%s-%s" % (kind, version))
os.makedirs(there, exist_ok=True)
disk = (b"\0" * 512 + b"EFI PART").ljust(4096, b"\0")
with open(os.path.join(there, kind + ".img"), "wb") as file:
    file.write(disk)
manifest = {
    "schema": 1, "name": "sysemble-" + kind, "version": version,
    "protocol": {"checker": 2, "reader": 1}[kind], "arch": arch, "filesystems": ["ext4"],
    "disk": {"path": kind + ".img", "size_bytes": len(disk), "sha256": hashlib.sha256(disk).hexdigest()},
}
manifest.update(json.loads(more or "{}"))
with open(os.path.join(there, "sysemble-%s.json" % kind), "w") as file:
    json.dump(manifest, file)
PY
}
expect_exit "own-images.sh without words says how it is used" 2 bash "$OWN"
expect_exit "own-images.sh refuses a directory that is not there" 1 \
  bash "$OWN" --verify "$TMP/does-not-exist" arm64
mkdir -p "$TMP/own"
stand_in "$TMP/own" checker arm64
expect_exit "own-images.sh refuses an app without the reader" 1 bash "$OWN" --verify "$TMP/own" arm64
expect_output "and says which one is missing" "of the reader that this version uses" \
  bash "$OWN" --verify "$TMP/own" arm64
stand_in "$TMP/own" reader arm64
expect_exit "own-images.sh accepts the two of this version" 0 bash "$OWN" --verify "$TMP/own" arm64
expect_exit "own-images.sh refuses them for another processor" 1 bash "$OWN" --verify "$TMP/own" amd64
stand_in "$TMP/own" reader arm64 '{"openscap": "1.4.6", "content": {"name": "x", "version": "1"}}'
expect_output "own-images.sh refuses a reader with OpenSCAP in a package" "packages are made without" \
  bash "$OWN" --verify "$TMP/own" arm64
stand_in "$TMP/own" reader arm64 '{"version": "0.0.1"}'
expect_exit "own-images.sh refuses a reader of another version" 1 bash "$OWN" --verify "$TMP/own" arm64

if grep -q '^/build/$' "$GITIGNORE" 2>/dev/null && grep -q '^/dist/$' "$GITIGNORE" 2>/dev/null; then
  pass ".gitignore ignores bundle build/ and dist/"
else
  fail ".gitignore ignores bundle build/ and dist/"
fi

if grep -q 'zstd -19' "$BUILD" && grep -q 'alpine:3.20' "$BUILD"; then
  pass "build-bundle.sh has zstd -19 and the Docker streaming fallback"
else
  fail "build-bundle.sh has zstd -19 and the Docker streaming fallback"
fi
if grep -q -- '--options runtime' "$PACKAGE" &&
  grep -q -- '--entitlements' "$PACKAGE" &&
  ! grep -q 'codesign --force.*--deep' "$PACKAGE"; then
  pass "package-macos.sh signs with runtime/entitlements and never --deep"
else
  fail "package-macos.sh signs with runtime/entitlements and never --deep"
fi

# Which files a payload has goes by what its image is for: the engine archive is
# for the builds in the machine, which only a Mac has. On stand-in images.
if command -v zstd >/dev/null 2>&1; then
  for arch in amd64 arm64; do
    mkdir -p "$TMP/image-$arch"
    printf 'kernel\n' >"$TMP/image-$arch/vmlinuz"
    printf 'initrd\n' >"$TMP/image-$arch/initrd.img"
    dd if=/dev/zero of="$TMP/image-$arch/disk.img" bs=4096 count=1 2>/dev/null
    printf '{"schema":1,"name":"sysemble-vm","version":"0.0.0","ref":"sysemble-vm:0.0.0","arch":"%s","kernel":{"sha256":"%s"},"initrd":{"sha256":"%s"},"disk":{"sha256":"%s","size_bytes":4096}}\n' \
      "$arch" "$(sha256_file "$TMP/image-$arch/vmlinuz")" "$(sha256_file "$TMP/image-$arch/initrd.img")" \
      "$(sha256_file "$TMP/image-$arch/disk.img")" >"$TMP/image-$arch/sysemble-vm.json"
  done
  printf 'engine\n' >"$TMP/engine-image.tar"
  expect_exit "an amd64 payload is made without the engine archive" 0 \
    bash "$BUILD" --image-dir "$TMP/image-amd64" --engine-image "$TMP/no-archive.tar" --out "$TMP/payload-amd64"
  expect_exit "and is whole without it" 0 bash "$BUILD" --verify "$TMP/payload-amd64"
  if [ ! -e "$TMP/payload-amd64/engine-image.tar" ] && ! grep -q engine "$TMP/payload-amd64/bundle.json"; then
    pass "nothing in it speaks of the engine"
  else
    fail "nothing in it speaks of the engine" "$(cat "$TMP/payload-amd64/bundle.json")"
  fi
  cp "$TMP/engine-image.tar" "$TMP/payload-amd64/"
  expect_exit "one that lies there all the same is refused" 1 bash "$BUILD" --verify "$TMP/payload-amd64"
  expect_exit "an arm64 payload is not made without it" 1 \
    bash "$BUILD" --image-dir "$TMP/image-arm64" --engine-image "$TMP/no-archive.tar" --out "$TMP/payload-arm64"
  expect_exit "an arm64 payload is made with it" 0 \
    bash "$BUILD" --image-dir "$TMP/image-arm64" --engine-image "$TMP/engine-image.tar" --out "$TMP/payload-arm64"
  expect_exit "and is whole with it" 0 \
    bash "$BUILD" --engine-image "$TMP/engine-image.tar" --verify "$TMP/payload-arm64"
  rm -f "$TMP/payload-arm64/engine-image.tar"
  expect_exit "and not without it" 1 \
    bash "$BUILD" --engine-image "$TMP/engine-image.tar" --verify "$TMP/payload-arm64"
else
  skip "payloads of stand-in images (no zstd)"
fi

echo
echo "== real bundle =="

if [ "$SKIP_BUILD" -eq 0 ]; then
  echo "building bundle (zstd -19 over the 12 GiB sparse disk, 1-3 minutes)..."
  start=$(date +%s)
  if bash "$BUILD" >"$TMP/build.log" 2>&1; then
    elapsed=$(( $(date +%s) - start ))
    pass "build-bundle.sh builds the bundle in ${elapsed}s"
    sed -n '/bundle built/,$p' "$TMP/build.log"
  else
    elapsed=$(( $(date +%s) - start ))
    fail "build-bundle.sh builds the bundle (${elapsed}s)" "$(tail -n 5 "$TMP/build.log" | tr '\n' ' ')"
    echo "--- build log ---" >&2
    tail -n 40 "$TMP/build.log" >&2
  fi
else
  echo "skipping build (--skip-build)"
fi

if [ -f "$BUNDLE/bundle.json" ]; then
  pass "bundle.json exists"
else
  fail "bundle.json exists" "run without --skip-build first"
fi

if [ -f "$BUNDLE/bundle.json" ]; then
  if bash "$BUILD" --verify "$BUNDLE" >"$TMP/verify.log" 2>&1; then
    pass "build-bundle.sh --verify passes"
    sed -n '/PASS file/p;/PASS engine-image.json/p;/WARN/p;/verify:/p' "$TMP/verify.log"
  else
    fail "build-bundle.sh --verify passes" "$(tail -n 5 "$TMP/verify.log" | tr '\n' ' ')"
    tail -n 40 "$TMP/verify.log" >&2
  fi

  expected_set="bundle.json disk.img.zst engine-image.tar initrd.img sysemble-vm.json vmlinuz"
  if grep -q '"arch": *"amd64"' "$BUNDLE/sysemble-vm.json"; then
    expected_set="bundle.json disk.img.zst initrd.img sysemble-vm.json vmlinuz"
  fi
  actual_set=$(
    cd "$BUNDLE" &&
      find . -maxdepth 1 -type f ! -name '.*' -print |
      sed 's|^\./||' | sort | tr '\n' ' ' | sed 's/ $//'
  )
  if [ "$actual_set" = "$expected_set" ]; then
    pass "bundle directory has exactly the frozen file set"
  else
    fail "bundle directory has exactly the frozen file set" "got: $actual_set"
  fi

  if python3 - "$BUNDLE" "$MANIFEST" "$ENGINE_JSON" <<'PY'
import hashlib
import json
import os
import re
import sys

bundle_dir, manifest_path, engine_json_path = sys.argv[1:4]
with open(os.path.join(bundle_dir, "bundle.json"), "r", encoding="utf-8") as handle:
    bundle = json.load(handle)
with open(manifest_path, "r", encoding="utf-8") as handle:
    manifest = json.load(handle)

expected = [
    "sysemble-vm.json",
    "disk.img.zst",
    "vmlinuz",
    "initrd.img",
    "engine-image.tar",
]
if manifest.get("arch") == "amd64":
    expected.remove("engine-image.tar")
sha_re = re.compile(r"^[0-9a-f]{64}$")


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


assert bundle["schema"] == 1, "schema"
assert bundle["vm_version"] == manifest["version"], "vm_version"
assert re.match(r"^[0-9]+\.[0-9]+\.[0-9]+$", bundle["app_min_version"]), "app_min_version"
assert bundle["installed"]["disk_sha256"] == manifest["disk"]["sha256"], "installed.disk_sha256"
assert bundle["installed"]["disk_size_bytes"] == manifest["disk"]["size_bytes"], "installed.disk_size_bytes"
assert set(bundle["files"]) == set(expected), "files set"
for name in expected:
    meta = bundle["files"][name]
    assert sha_re.match(meta["sha256"]), f"{name} sha shape"
    path = os.path.join(bundle_dir, name)
    assert os.path.getsize(path) == meta["size_bytes"], f"{name} size"
    assert sha256(path) == meta["sha256"], f"{name} sha"
if "engine-image.tar" in expected and os.path.isfile(engine_json_path):
    with open(engine_json_path, "r", encoding="utf-8") as handle:
        engine = json.load(handle)
    assert bundle.get("engine_image_ref") == engine.get("ref"), "engine_image_ref"
    assert bundle.get("engine_image_sha256") == engine.get("sha256"), "engine_image_sha256"
    assert bundle["files"]["engine-image.tar"]["sha256"] == engine.get("sha256"), "engine tar sha"
print(
    f"schema={bundle['schema']} vm_version={bundle['vm_version']} "
    f"app_min_version={bundle['app_min_version']} "
    f"disk={bundle['installed']['disk_size_bytes']} "
    f"files={len(bundle['files'])}"
)
PY
  then
    pass "bundle.json matches the frozen schema, manifest, and actual files"
  else
    fail "bundle.json matches the frozen schema, manifest, and actual files"
  fi
fi

if [ -f "$BUNDLE/disk.img.zst" ] && [ -f "$BUNDLE/bundle.json" ]; then
  compressed=$(file_size "$BUNDLE/disk.img.zst")
  logical=$(python3 - "$BUNDLE/bundle.json" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as handle:
    print(json.load(handle)["installed"]["disk_size_bytes"])
PY
)
  printf 'sizes: disk.img %s (%s) -> disk.img.zst %s (%s), %.1f%%\n' \
    "$logical" "$(printable_size "$logical")" \
    "$compressed" "$(printable_size "$compressed")" \
    "$(awk -v c="$compressed" -v u="$logical" 'BEGIN { printf 100 * c / u }')"

  if command -v zstd >/dev/null 2>&1 || { command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; }; then
    echo "streaming zstd -dc | shasum -a 256 (12 GiB decompressed, no temp file)..."
    start=$(date +%s)
    decompressed_sha=$(decompress_sha256 "$BUNDLE/disk.img.zst" 2>"$TMP/decompress.err")
    rc=$?
    elapsed=$(( $(date +%s) - start ))
    if [ "$rc" -ne 0 ]; then
      fail "disk.img.zst decompresses" "decompressor failed: $(tail -n 3 "$TMP/decompress.err" | tr '\n' ' ')"
    else
      pass "disk.img.zst decompresses in ${elapsed}s"
      expected_sha=$(python3 - "$BUNDLE/bundle.json" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as handle:
    print(json.load(handle)["installed"]["disk_sha256"])
PY
)
      if [ "$decompressed_sha" = "$expected_sha" ]; then
        pass "decompressed disk sha256 matches installed.disk_sha256 ($decompressed_sha)"
      else
        fail "decompressed disk sha256 matches installed.disk_sha256" \
          "expected $expected_sha, got $decompressed_sha"
      fi
    fi

    actual_size=$(decompressed_size "$BUNDLE/disk.img.zst")
    if [ -n "$actual_size" ] && [ "$actual_size" = "$logical" ]; then
      pass "decompressed disk size is $actual_size bytes"
    elif [ -z "$actual_size" ]; then
      skip "decompressed disk size (zstd -lv unavailable)"
    else
      fail "decompressed disk size is $logical bytes" "got $actual_size"
    fi
  else
    skip "streaming disk sha256 (neither zstd nor Docker available)"
  fi
fi

if [ -f "$ENGINE_JSON" ] && [ -f "$BUNDLE/engine-image.tar" ]; then
  engine_sha=$(python3 - "$ENGINE_JSON" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as handle:
    print(json.load(handle)["sha256"])
PY
)
  tar_sha=$(sha256_file "$BUNDLE/engine-image.tar")
  if [ "$engine_sha" = "$tar_sha" ]; then
    pass "engine-image.tar sha256 matches engine-image.json"
  else
    fail "engine-image.tar sha256 matches engine-image.json" \
      "expected $engine_sha, got $tar_sha"
  fi
fi

echo
echo "== summary =="
printf '%d passed, %d failed, %d skipped\n' "$PASS_COUNT" "$FAIL_COUNT" "$SKIP_COUNT"
if [ "$FAIL_COUNT" -ne 0 ]; then
  exit 1
fi
exit 0
