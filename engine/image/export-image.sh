#!/usr/bin/env bash
# Sysemble engine image export (P1-e5a).
#
# Contract (frozen): docs/plan/P1-e5-workplan.md section 2.5.
#
#   export-image.sh [--ref <ref>] [--out <dir>] [--verify] [--help]
#
# Exports the pinned amd64 engine image with `docker save` and records the
# transferable OCI archive + its sha256 in a small JSON manifest:
#
#   <out>/engine-image.tar    docker save archive (OCI layout + manifest.json)
#   <out>/engine-image.json   ref, image_id, archive, sha256, size_bytes, created
#
# The archive is the "engine-image.tar" bundle resource from P1-e5: the desktop
# installs it next to the VM image and the macOS helper shares its directory
# read-only with the guest (virtiofs tag "sysemble-engine", guest path /engine).
# It is deliberately NOT baked into disk.img.
#
# --verify re-checks an existing export instead of exporting: it recomputes the
# archive sha256 (and size) and compares it with the manifest, and confirms the
# tar really is a docker/OCI save archive. It needs python3 but not Docker.
#
# The engine image contains Debian; redistributing engine-image.tar means
# redistributing Debian packages, so ship engine/image/Dockerfile and the
# matching license information with it. The archive is ~114 MiB; <out> is
# git-ignored build output and must not be committed.
#
# Requires bash 3.2+ (macOS /bin/bash). Host requirements: docker CLI + daemon
# for export, python3 for the manifest, and sha256sum or shasum for the digest.

set -euo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)

VERSION_FILE="$SCRIPT_DIR/version"
MANIFEST_NAME="engine-image.json"
ARCHIVE_NAME="engine-image.tar"

REF=""
OUT=""
VERIFY=0
EXPORT_TMP=""
START_SECONDS=$SECONDS

cleanup() {
  if [ -n "${EXPORT_TMP:-}" ]; then
    rm -f "$EXPORT_TMP" 2>/dev/null || true
    EXPORT_TMP=""
  fi
  return 0
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

note() {
  printf 'export-image: %s\n' "$*"
}

warn() {
  printf 'export-image: warning: %s\n' "$*" >&2
}

die() {
  printf 'export-image: error: %s\n' "$*" >&2
  exit 1
}

usage_error() {
  printf 'export-image: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

usage() {
  local help_version="0.1.0"
  if [ -f "$VERSION_FILE" ]; then
    help_version=$(tr -d '[:space:]' <"$VERSION_FILE" 2>/dev/null || true)
    [ -n "$help_version" ] || help_version="0.1.0"
  fi
  cat <<EOF
Usage: engine/image/export-image.sh [options]

Export the Sysemble amd64 engine image with docker save and write
<out>/$MANIFEST_NAME. --verify checks an existing export instead of exporting.

Options:
  --ref <ref>   image reference to export (default: sysemble-engine:$help_version)
  --out <dir>   output directory for $ARCHIVE_NAME and $MANIFEST_NAME
                (default: engine/image/build; git-ignored build output)
  --verify      verify <out>/$ARCHIVE_NAME and <out>/$MANIFEST_NAME: recompute
                the sha256 and confirm the docker save archive; does not export
  -h, --help    show this help and exit 0

Exit codes: 0 success, 1 export/verify failure, 2 usage error.
EOF
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --ref)
        [ "$#" -ge 2 ] || usage_error "--ref requires a value"
        REF=$2
        shift 2
        ;;
      --out)
        [ "$#" -ge 2 ] || usage_error "--out requires a directory"
        OUT=$2
        shift 2
        ;;
      --verify)
        VERIFY=1
        shift
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        usage_error "unknown argument: $1"
        ;;
    esac
  done
}

load_version() {
  local version=""
  [ -f "$VERSION_FILE" ] || die "version file not found: $VERSION_FILE"
  version=$(tr -d '[:space:]' <"$VERSION_FILE")
  [ -n "$version" ] || die "version file is empty: $VERSION_FILE"
  case "$version" in
    *[!0-9A-Za-z.+-]*) die "version file contains unsupported characters: '$version'" ;;
  esac
  printf '%s\n' "$version"
}

validate_inputs() {
  local version=""
  version=$(load_version)

  [ -n "$REF" ] || REF="sysemble-engine:$version"
  [ -n "$OUT" ] || OUT="$SCRIPT_DIR/build"

  case "$REF" in
    *[[:space:]]*) usage_error "--ref must not contain whitespace: '$REF'" ;;
    -*) usage_error "--ref must not start with '-': '$REF'" ;;
  esac

  command -v python3 >/dev/null 2>&1 ||
    die "python3 is required to write and verify $MANIFEST_NAME"
}

require_docker() {
  command -v docker >/dev/null 2>&1 ||
    die "docker CLI not found on PATH; start Docker Desktop (or install docker) and retry"
  docker info --format '{{.ServerVersion}}' >/dev/null 2>&1 ||
    die "docker daemon is not reachable; start Docker Desktop and retry"
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print $1 }'
  else
    die "no sha256 tool found (need sha256sum or shasum)"
  fi
}

resolve_out() {
  local create=$1
  local requested=$OUT

  if [ "$create" -eq 1 ]; then
    mkdir -p "$OUT" || die "cannot create output directory: $OUT"
  fi
  OUT=$(cd "$OUT" 2>/dev/null && pwd -P) ||
    die "output directory not found: $requested"
}

image_id_of() {
  docker image inspect --format '{{.Id}}' "$1" 2>/dev/null
}

image_platform_of() {
  docker image inspect --format '{{.Os}}/{{.Architecture}}' "$1" 2>/dev/null
}

write_manifest() {
  local manifest=$1
  local ref=$2
  local image_id=$3
  local archive=$4
  local digest=$5
  local size_bytes=$6
  local created=$7

  python3 - "$manifest" "$ref" "$image_id" "$archive" "$digest" \
    "$size_bytes" "$created" <<'PY'
import json
import os
import sys
import tempfile

(manifest_path, ref, image_id, archive, digest, size_bytes_text,
 created) = sys.argv[1:8]

if not ref.strip():
    raise SystemExit("ref is empty")
if not image_id.strip():
    raise SystemExit("image_id is empty")
if archive != "engine-image.tar":
    raise SystemExit("archive must be 'engine-image.tar'")
if len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
    raise SystemExit("sha256 is not 64 lowercase hex characters")
size_bytes = int(size_bytes_text)
if size_bytes <= 0:
    raise SystemExit("size_bytes must be positive")
if not created.strip():
    raise SystemExit("created is empty")

manifest = {
    "ref": ref,
    "image_id": image_id,
    "archive": archive,
    "sha256": digest,
    "size_bytes": size_bytes,
    "created": created,
}

directory = os.path.dirname(os.path.abspath(manifest_path)) or "."
fd, tmp_path = tempfile.mkstemp(
    prefix=".engine-image.", suffix=".json", dir=directory
)
try:
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2, ensure_ascii=False)
        handle.write("\n")
    os.chmod(tmp_path, 0o644)
    os.replace(tmp_path, manifest_path)
finally:
    if os.path.exists(tmp_path):
        os.unlink(tmp_path)

print("export-image: wrote manifest %s" % manifest_path)
print("export-image:   ref=%s" % ref)
print("export-image:   image_id=%s" % image_id)
print("export-image:   archive=%s (%s bytes)" % (archive, size_bytes))
print("export-image:   sha256=%s" % digest)
PY
}

export_image() {
  local image_id=""
  local platform=""
  local size_bytes=""
  local digest=""
  local created=""
  local archive_path=""
  local elapsed=0

  resolve_out 1
  require_docker

  image_id=$(image_id_of "$REF") ||
    die "image '$REF' is not present locally; build it with bash engine/image/build-image.sh"
  [ -n "$image_id" ] || die "docker image inspect returned an empty image id for '$REF'"

  platform=$(image_platform_of "$REF") ||
    die "cannot inspect the platform of '$REF'"
  [ "$platform" = "linux/amd64" ] ||
    die "image '$REF' is $platform; the engine target is fixed at linux/amd64"

  archive_path="$OUT/$ARCHIVE_NAME"
  EXPORT_TMP="$OUT/.$ARCHIVE_NAME.tmp.$$"

  note "exporting $REF (image $image_id, $platform)"
  note "archive: $archive_path"
  if ! docker save --output "$EXPORT_TMP" "$REF"; then
    die "docker save failed for '$REF'"
  fi
  chmod 0644 "$EXPORT_TMP" 2>/dev/null || true
  mv -f "$EXPORT_TMP" "$archive_path" || die "cannot rename $EXPORT_TMP to $archive_path"
  EXPORT_TMP=""

  size_bytes=$(wc -c <"$archive_path" | tr -d '[:space:]') ||
    die "cannot stat $archive_path"
  case "$size_bytes" in
    '' | *[!0-9]*) die "unexpected archive size '$size_bytes'" ;;
  esac
  [ "$size_bytes" -gt 0 ] || die "docker save wrote an empty archive"

  digest=$(sha256_file "$archive_path") || die "cannot hash $archive_path"
  [ "${#digest}" -eq 64 ] || die "sha256 of $archive_path is not 64 characters"
  created=$(date -u +%Y-%m-%dT%H:%M:%SZ) || die "cannot format the UTC timestamp"

  write_manifest "$OUT/$MANIFEST_NAME" "$REF" "$image_id" "$ARCHIVE_NAME" \
    "$digest" "$size_bytes" "$created"

  elapsed=$((SECONDS - START_SECONDS))
  note "exported $REF in ${elapsed}s"
  note "  archive:   $archive_path"
  note "  size:      $size_bytes bytes"
  note "  sha256:    $digest"
  note "  manifest:  $OUT/$MANIFEST_NAME"
  # Large-file and license notes (P1-e5): the archive is a build artifact, not
  # source. It is ~114 MiB and contains Debian packages.
  note "  size note: $((size_bytes / 1048576)) MiB archive; $OUT is git-ignored, do not commit it"
  note "  license:   engine-image.tar redistributes Debian packages; ship engine/image/Dockerfile and the package licenses with it"
}

# Parse the manifest into key<TAB>value lines. Validation happens in bash so
# every failure is one readable export-image: error line.
manifest_fields() {
  python3 - "$1" <<'PY'
import json
import sys

path = sys.argv[1]
try:
    with open(path, encoding="utf-8") as handle:
        manifest = json.load(handle)
except OSError as exc:
    print("parse_error\tcannot read manifest: %s" % exc)
    sys.exit(0)
except ValueError as exc:
    print("parse_error\tmanifest is not valid JSON: %s" % exc)
    sys.exit(0)

if not isinstance(manifest, dict):
    print("parse_error\tmanifest is not a JSON object")
    sys.exit(0)

for key in ("ref", "image_id", "archive", "sha256", "size_bytes", "created"):
    value = manifest.get(key)
    if value is None:
        value = ""
    print("%s\t%s" % (key, value))
PY
}

verify_export() {
  local manifest=""
  local archive_path=""
  local fields=""
  local m_ref="" m_image_id="" m_archive="" m_sha256="" m_size_bytes="" m_created=""
  local key="" value="" parse_error=""
  local actual_size=""
  local actual_sha=""
  local archive_listing=""

  resolve_out 0
  manifest="$OUT/$MANIFEST_NAME"
  archive_path="$OUT/$ARCHIVE_NAME"

  [ -f "$manifest" ] ||
    die "verify: manifest not found: $manifest (run export-image.sh first)"
  [ -f "$archive_path" ] ||
    die "verify: archive not found: $archive_path (run export-image.sh first)"

  fields=$(manifest_fields "$manifest") || die "verify: cannot read $manifest"
  while IFS=$'\t' read -r key value; do
    case "$key" in
      ref) m_ref=$value ;;
      image_id) m_image_id=$value ;;
      archive) m_archive=$value ;;
      sha256) m_sha256=$value ;;
      size_bytes) m_size_bytes=$value ;;
      created) m_created=$value ;;
      parse_error) parse_error=$value ;;
    esac
  done <<EOF
$fields
EOF

  [ -z "$parse_error" ] || die "verify: $parse_error"
  [ -n "$m_ref" ] || die "verify: manifest ref is empty"
  [ "$m_ref" = "$REF" ] ||
    die "verify: manifest ref '$m_ref' does not match --ref '$REF'"
  [ -n "$m_image_id" ] || die "verify: manifest image_id is empty"
  [ "$m_archive" = "$ARCHIVE_NAME" ] ||
    die "verify: manifest archive must be '$ARCHIVE_NAME', got '$m_archive'"
  [ -n "$m_created" ] || die "verify: manifest created is empty"

  case "$m_size_bytes" in
    '' | *[!0-9]*) die "verify: manifest size_bytes is not a positive integer: '$m_size_bytes'" ;;
  esac
  [ "$m_size_bytes" -gt 0 ] || die "verify: manifest size_bytes must be positive"

  actual_size=$(wc -c <"$archive_path" | tr -d '[:space:]') ||
    die "verify: cannot stat $archive_path"
  [ "$actual_size" = "$m_size_bytes" ] ||
    die "verify: archive size $actual_size does not match manifest size_bytes $m_size_bytes"

  actual_sha=$(sha256_file "$archive_path") || die "verify: cannot hash $archive_path"
  [ "${#m_sha256}" -eq 64 ] ||
    die "verify: manifest sha256 is not 64 characters ('$m_sha256')"
  case "$m_sha256" in
    *[!0-9a-f]*) die "verify: manifest sha256 is not lowercase hex ('$m_sha256')" ;;
  esac
  [ "$actual_sha" = "$m_sha256" ] ||
    die "verify: sha256 mismatch: manifest $m_sha256, archive $actual_sha"

  # A docker save archive is a tar with manifest.json (classic) or index.json
  # (OCI layout, current Docker Desktop). Reject a truncated/foreign file.
  archive_listing=$(tar -tf "$archive_path" 2>/dev/null) ||
    die "verify: $archive_path is not a readable tar archive"
  if ! printf '%s\n' "$archive_listing" |
    grep -Eq '(^|/)(manifest\.json|index\.json)$'; then
    die "verify: $archive_path is not a docker save archive (no manifest.json/index.json)"
  fi

  printf 'verify: OK  ref=%s\n' "$m_ref"
  printf 'verify: OK  image_id=%s\n' "$m_image_id"
  printf 'verify: OK  archive=%s size_bytes=%s\n' "$m_archive" "$m_size_bytes"
  printf 'verify: OK  sha256=%s (recomputed)\n' "$actual_sha"
  printf 'verify: manifest valid: %s\n' "$manifest"
}

main() {
  parse_args "$@"
  validate_inputs

  if [ "$VERIFY" -eq 1 ]; then
    verify_export
    exit 0
  fi

  export_image
  exit 0
}

main "$@"
