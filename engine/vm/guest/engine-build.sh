#!/usr/bin/env bash
# Sysemble engine-in-VM guest build (P1-e5a).
#
# Contract (frozen): docs/plan/P1-e5-workplan.md sections 2.1 and 2.4.
#
#   engine-build.sh --plan <plan.json> --out <container-local dir> \
#                   --export <dir> --engine-image <archive.tar>
#
# Runs as root inside the Debian trixie arm64 guest, started by the job the
# macOS host writes to /export/.sysemble-vm/job.sh:
#
#   bash /work/engine/vm/guest/engine-build.sh \
#     --plan /export/plan.json --out /out --export /export \
#     --engine-image /engine/engine-image.tar
#
# The v2 guest image ships podman, binfmt-support and file. The x86_64 engine
# image is not baked into disk.img: the host helper shares the archive's
# directory read-only as virtiofs tag "sysemble-engine" at /engine, so the
# archive is /engine/<basename>.
#
# Stages (P1-e5 workplan section 2.4):
#   1. mount the helper's read-only virtiofs tag sysemble-engine at /engine
#   2. assert /mnt/rosetta and the enabled binfmt_misc entry (the v2 agent
#      registers the x86-64 interpreter at boot when the VM is started with
#      --rosetta); fail early with an actionable message otherwise
#   3. podman image exists sysemble-engine:0.1.0 || podman load -i <archive>
#   4. podman run --rm --privileged --network host --platform linux/amd64
#      -v /work:/work:ro -v /export:/export <image> \
#      bash /work/engine/runtime/container-entry.sh \
#      --plan <plan> --out <out> --export <export> --mode execute
#   5. assert artifact.json.arch=x86_64 and that its disk.qcow2 sha256 matches
#      the exported file
#   6. clean up (podman rm -f, pkill netavark) and print the single line
#      "VM-ENGINE-BUILD: complete"
#
# Every failure prints "VM-ENGINE-BUILD: failed: <reason>" and exits non-zero
# (2 for usage errors). The agent captures the full output in
# /export/.sysemble-vm/log.
#
# --out is a *container-local* path (normally /out): like the frozen
# container-entry contract it must stay on the container's case-sensitive
# filesystem, not on the case-insensitive /work or /export APFS shares. --plan
# and --export are shared with the container at the same path, so they must be
# under /export (the only writable host share the container mounts).
#
# Requires bash 3.2+ (guest trixie ships bash 5; no bash 4-only constructs).

set -Eeuo pipefail

ENGINE_IMAGE="sysemble-engine:0.1.0"
ENGINE_CTR="sysemble-engine-build"
CONTAINER_ENTRY="/work/engine/runtime/container-entry.sh"
TAG_ENGINE="sysemble-engine"
ENGINE_MOUNT="/engine"
ROSETTA_MOUNT="/mnt/rosetta"
ROSETTA_BIN="$ROSETTA_MOUNT/rosetta"
BINFMT_MISC_DIR="/proc/sys/fs/binfmt_misc"
ROSETTA_ENTRY="/proc/sys/fs/binfmt_misc/rosetta"

PLAN=""
OUT=""
EXPORT=""
ENGINE_IMAGE_TAR=""
BUILD_RC=""

usage() {
  cat <<'EOF'
Usage: engine/vm/guest/engine-build.sh --plan <plan.json> --out <dir> \
         --export <dir> --engine-image <engine-image.tar>

Runs the frozen amd64 engine image inside the arm64 guest with podman and
Rosetta (P1-e5 engine-in-VM), then exports artifact.json, disk.img and
disk.qcow2 to --export.

Options:
  --plan <file>          plan.json from the host (usually /export/plan.json)
  --out <dir>            container-local build directory (normally /out; must
                         not be under /work or /export, which are APFS shares)
  --export <dir>         writable virtiofs export directory (/export or a
                         subdirectory of it; the container mounts /export)
  --engine-image <tar>   engine image archive shared at /engine by the helper
                         (usually /engine/engine-image.tar)
  -h, --help             show this help and exit 0

Exit codes: 0 success (prints "VM-ENGINE-BUILD: complete"), 1 build failure,
2 usage error. Failures print "VM-ENGINE-BUILD: failed: <reason>".
EOF
}

log() {
  printf 'engine-build: %s\n' "$*"
}

fail() {
  printf 'VM-ENGINE-BUILD: failed: %s\n' "$*" >&2
  exit 1
}

usage_error() {
  printf 'VM-ENGINE-BUILD: failed: %s\n' "$*" >&2
  usage >&2
  exit 2
}

cleanup() {
  # --rm already removes a container that was actually started, but a named
  # container can survive an interrupt or a podman daemon hiccup; remove it
  # explicitly. The trixie podman package starts a `netavark firewalld-reload`
  # helper that outlives `podman rm` (P1-e6b); kill it so the guest reports no
  # leftover processes.
  podman rm -f "$ENGINE_CTR" >/dev/null 2>&1 || true
  pkill -f netavark >/dev/null 2>&1 || true
}

on_err() {
  printf 'VM-ENGINE-BUILD: failed: unexpected command failure (status %s) at line %s: %s\n' \
    "$1" "$2" "$3" >&2
  exit 1
}

trap cleanup EXIT
trap 'on_err "$?" "$LINENO" "$BASH_COMMAND"' ERR

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --plan)
        [ "$#" -ge 2 ] || usage_error "--plan requires a value"
        PLAN=$2
        shift 2
        ;;
      --out)
        [ "$#" -ge 2 ] || usage_error "--out requires a directory"
        OUT=$2
        shift 2
        ;;
      --export)
        [ "$#" -ge 2 ] || usage_error "--export requires a directory"
        EXPORT=$2
        shift 2
        ;;
      --engine-image)
        [ "$#" -ge 2 ] || usage_error "--engine-image requires an archive"
        ENGINE_IMAGE_TAR=$2
        shift 2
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

# realpath -m is GNU coreutils (present in trixie); the fallback keeps the
# literal path when it is missing.
normalize_path() {
  if command -v realpath >/dev/null 2>&1; then
    realpath -m "$1"
  else
    printf '%s\n' "$1"
  fi
}

validate() {
  [ "$(id -u)" -eq 0 ] || fail "this script must run as root in the guest"

  [ -n "$PLAN" ] || usage_error "--plan is required"
  [ -n "$OUT" ] || usage_error "--out is required"
  [ -n "$EXPORT" ] || usage_error "--export is required"
  [ -n "$ENGINE_IMAGE_TAR" ] || usage_error "--engine-image is required"

  case "$PLAN" in
    /export/*) ;;
    *)
      usage_error "--plan must be under /export (the container mounts /export at the same path), got '$PLAN'"
      ;;
  esac
  [ -f "$PLAN" ] ||
    fail "plan file not found: $PLAN (the macOS host copies it to --out before boot)"
  [ -s "$PLAN" ] || fail "plan file is empty: $PLAN"

  case "$EXPORT" in
    /export | /export/*) ;;
    *)
      usage_error "--export must be /export or a subdirectory of it (the container mounts /export), got '$EXPORT'"
      ;;
  esac
  [ -d "$EXPORT" ] || fail "export directory not found: $EXPORT (is the sysemble-out virtiofs share mounted?)"
  [ -w "$EXPORT" ] || fail "export directory is not writable: $EXPORT"

  case "$OUT" in
    /*) ;;
    *) usage_error "--out must be an absolute container-local path, got '$OUT'" ;;
  esac
  OUT=$(normalize_path "$OUT") || fail "cannot normalize --out '$OUT'"
  case "$OUT" in
    / | /work | /work/* | /export | /export/* | /proc | /proc/* | /sys | /sys/* | /dev | /dev/*)
      usage_error "refusing --out '$OUT': the container-local build must stay on the case-sensitive filesystem, not on the /work or /export APFS shares"
      ;;
  esac

  case "$ENGINE_IMAGE_TAR" in
    /*) ;;
    *) usage_error "--engine-image must be an absolute path, got '$ENGINE_IMAGE_TAR'" ;;
  esac
  mount_engine_share
  [ -f "$ENGINE_IMAGE_TAR" ] ||
    fail "engine image archive not found: $ENGINE_IMAGE_TAR (start the helper with --engine-image <tar> so /engine is mounted)"
  [ -s "$ENGINE_IMAGE_TAR" ] || fail "engine image archive is empty: $ENGINE_IMAGE_TAR"
  [ -r "$ENGINE_IMAGE_TAR" ] || fail "engine image archive is not readable: $ENGINE_IMAGE_TAR"

  command -v podman >/dev/null 2>&1 ||
    fail "podman not found: this is not a v2 guest image (run engine/vm/image/build-image.sh)"
  command -v jq >/dev/null 2>&1 || fail "jq not found: the image is missing the frozen guest package list"
  command -v sha256sum >/dev/null 2>&1 || fail "sha256sum not found: coreutils is missing from the image"
  [ -f "$CONTAINER_ENTRY" ] ||
    fail "$CONTAINER_ENTRY not found (is the read-only sysemble-repo share mounted on /work?)"
}

# Mount the helper's read-only engine share (tag sysemble-engine). The agent
# mounts /work and /export (and optionally rosetta); /engine exists only when
# the host ran `sysemble-vm run --engine-image <tar>`, so this script owns it.
mount_engine_share() {
  local error=""

  log "stage 1/6: mount the engine image share at $ENGINE_MOUNT"
  mkdir -p "$ENGINE_MOUNT" || fail "cannot create $ENGINE_MOUNT"
  if mountpoint -q "$ENGINE_MOUNT" 2>/dev/null; then
    log "$ENGINE_MOUNT is already mounted"
    return 0
  fi
  if ! error=$(mount -t virtiofs "$TAG_ENGINE" "$ENGINE_MOUNT" 2>&1); then
    fail "cannot mount virtiofs tag '$TAG_ENGINE' on $ENGINE_MOUNT: ${error:-mount failed}; start the helper with --engine-image <tar>"
  fi
  log "mounted virtiofs tag $TAG_ENGINE on $ENGINE_MOUNT"
}

check_rosetta() {
  log "stage 2/6: validate the Rosetta share and binfmt_misc entry"
  mountpoint -q "$ROSETTA_MOUNT" ||
    fail "$ROSETTA_MOUNT is not mounted: start the VM with --rosetta (the v2 agent mounts the share and registers the interpreter at boot)"
  [ -x "$ROSETTA_BIN" ] ||
    fail "$ROSETTA_BIN is missing or not executable; the host's Rosetta share is not usable"
  [ -d "$BINFMT_MISC_DIR" ] ||
    fail "binfmt_misc is not mounted at $BINFMT_MISC_DIR; the v2 guest agent registers Rosetta at boot"
  [ -e "$ROSETTA_ENTRY" ] ||
    fail "the binfmt_misc entry 'rosetta' is not registered; start the VM with --rosetta and check the guest agent log"
  if ! grep -qx 'enabled' "$ROSETTA_ENTRY"; then
    fail "the binfmt_misc entry 'rosetta' is not enabled: $(tr '\n' ' ' <"$ROSETTA_ENTRY" 2>/dev/null || true)"
  fi
  log "rosetta binfmt enabled (flags: $(awk '/^flags:/ { print $2 }' "$ROSETTA_ENTRY" 2>/dev/null || printf 'unknown'))"
}

load_engine_image() {
  local arch=""
  local tar_size=""

  log "stage 3/6: make $ENGINE_IMAGE available to podman"
  tar_size=$(stat -c %s "$ENGINE_IMAGE_TAR") || fail "cannot stat $ENGINE_IMAGE_TAR"
  log "engine archive: $ENGINE_IMAGE_TAR ($tar_size bytes)"

  if podman image exists "$ENGINE_IMAGE"; then
    log "podman already has $ENGINE_IMAGE; skipping podman load"
  else
    log "podman load -i $ENGINE_IMAGE_TAR"
    podman load -i "$ENGINE_IMAGE_TAR" || fail "podman load failed for $ENGINE_IMAGE_TAR"
  fi

  arch=$(podman image inspect "$ENGINE_IMAGE" --format '{{.Architecture}}') ||
    fail "podman cannot inspect image $ENGINE_IMAGE after load"
  [ "$arch" = "amd64" ] ||
    fail "engine image architecture is '$arch', expected amd64 (Rosetta needs the linux/amd64 image)"
  log "engine image: $ENGINE_IMAGE (architecture $arch)"
}

run_engine() {
  local start_seconds=$SECONDS

  log "stage 4/6: podman run the frozen container-entry.sh (mode execute)"
  log "plan=$PLAN out=$OUT export=$EXPORT"

  # A stale container would make the named run fail.
  podman rm -f "$ENGINE_CTR" >/dev/null 2>&1 || true

  set +e
  podman run --rm \
    --name "$ENGINE_CTR" \
    --privileged \
    --network host \
    --platform linux/amd64 \
    -v /work:/work:ro \
    -v /export:/export \
    "$ENGINE_IMAGE" \
    bash "$CONTAINER_ENTRY" \
    --plan "$PLAN" --out "$OUT" --export "$EXPORT" --mode execute
  BUILD_RC=$?
  set -e

  log "podman run took $((SECONDS - start_seconds))s, rc=$BUILD_RC"
  [ "$BUILD_RC" -eq 0 ] ||
    fail "podman run failed with rc=$BUILD_RC (see the build output above and /export/.sysemble-vm/log)"
}

validate_artifact() {
  local artifact="$EXPORT/artifact.json"
  local arch=""
  local sha_artifact=""
  local sha_actual=""

  log "stage 5/6: validate artifact.json and the exported qcow2"
  [ -s "$artifact" ] || fail "artifact.json was not exported to $EXPORT"
  [ -s "$EXPORT/disk.qcow2" ] || fail "disk.qcow2 was not exported to $EXPORT"
  [ -s "$EXPORT/disk.img" ] || fail "disk.img was not exported to $EXPORT"

  arch=$(jq -r '.arch // empty' "$artifact") || fail "cannot read .arch from $artifact"
  [ "$arch" = "x86_64" ] ||
    fail "artifact.json arch is '$arch', expected x86_64 (the amd64 engine did not run under Rosetta)"
  log "artifact arch: $arch"

  sha_artifact=$(jq -r '.images[]? | select(.path == "disk.qcow2") | .sha256' "$artifact") ||
    fail "cannot read the disk.qcow2 sha256 from $artifact"
  [ "${#sha_artifact}" -eq 64 ] ||
    fail "artifact.json has no 64-character disk.qcow2 sha256 ('$sha_artifact')"
  case "$sha_artifact" in
    *[!0-9a-f]*) fail "artifact.json disk.qcow2 sha256 is not lowercase hex ('$sha_artifact')" ;;
  esac

  log "recomputing disk.qcow2 sha256 on the guest"
  sha_actual=$(sha256sum "$EXPORT/disk.qcow2" | awk '{ print $1 }') ||
    fail "sha256sum failed for $EXPORT/disk.qcow2"
  [ "$sha_actual" = "$sha_artifact" ] ||
    fail "disk.qcow2 sha256 mismatch: artifact=$sha_artifact actual=$sha_actual"
  log "disk.qcow2 sha256 matches artifact.json: $sha_actual"
}

cleanup_stage() {
  log "stage 6/6: clean up the container and the podman netavark helper"
  podman rm -f "$ENGINE_CTR" >/dev/null 2>&1 || true
  pkill -f netavark >/dev/null 2>&1 || true
  podman ps -a || true
}

main() {
  parse_args "$@"
  validate
  check_rosetta
  load_engine_image
  run_engine
  validate_artifact
  cleanup_stage
  log "engine image $ENGINE_IMAGE, plan $PLAN, export $EXPORT"
  printf 'VM-ENGINE-BUILD: complete\n'
  exit 0
}

main "$@"
