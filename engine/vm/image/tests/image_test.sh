#!/usr/bin/env bash
# Sysemble VM image tests (P1-e3a/P1-e5a v2, P2-a1 v3, 0.4.0 M1-3).
#
# Static (default; no docker, no build artifacts, no network):
#   - engine/vm/image/version is the frozen 0.5.0
#   - build-image.sh / in-container-build.sh / tests/image_test.sh and the
#     guest scripts pass `bash -n`; the executable ones are +x
#   - the guest unit matches the frozen contract (Type=simple, ExecStart,
#     WantedBy, After, Restart=no), the modules-load and networkd files exist
#     and have the required keys
#   - the guest agent implements the file protocol (virtiofs mounts with a
#     120 s retry, ready/job.sh/log/done, sync, no poweroff) and the optional
#     Rosetta share: /mnt/rosetta, update-binfmts with the x86-64 magic/mask,
#     POCF credentials/preserve/fix-binary, an enabled assertion, warnings only
#   - the agent is build-mode only: ConditionKernelCommandLine=!sysemble.mode=env
#   - in-container-build.sh carries the env bootstrap, unit, sshd drop-in and
#     the /etc/profile.d/sysemble-workdir.sh login profile, enables the
#     bootstrap, masks ssh.socket, deletes the SSH host keys, writes the v3
#     manifest dev section (dev.sudo=true, runner/net_static, no dev.toolchain),
#     the 0.4.0 tools section, and diskchecks the slim base (git/sshd/sudo/
#     visudo present, rustc/cargo/cc/gcc absent) plus QEMU/UEFI/disk tools
#     and the absence of GUI/X11/GTK/SDL packages
#   - the sysemble-bootstrap.service contract: Type=oneshot, RemainAfterExit,
#     ExecStart, After/Wants network-online + networkd, and
#     ConditionKernelCommandLine=sysemble.mode=env
#   - sysemble-bootstrap implements the env protocol: control/repo tags,
#     atomic marker writes, uid_gid validation, user/group creation, sshd
#     config (no SetEnv, PerSourcePenalties off), ssh-keygen -A, ip.txt,
#     sshd -t, --no-block start, ready/failed, the SKIP/CONTROL_DIR hooks, the
#     0.4.0 `net` static-address path (K6), the runner nftables rule (K9) and
#     K5's sysemble.norepo=1 (/work optional, no outbound rule)
#   - no vsock anywhere and no persistent sysemble process design
#   - minimal-build.sh carries the frozen guest package list and the four
#     stages, rejects /work and /export as --out, and prints VM-BUILD lines
#   - engine-build.sh (v2 engine-in-VM) validates Rosetta/binfmt, loads the
#     archive, runs the frozen amd64 container command, asserts x86_64 and the
#     qcow2 sha, cleans up, and prints VM-ENGINE-BUILD: complete
#   - the amd64 image of an x86_64 Linux host (design 0037): platform, kernel
#     package, --verify accepts arm64 and amd64 and refuses anything else
#   - build-image.sh --help, unknown arguments (exit 2), bad --engine (exit 2),
#     and --verify failures (exit 1 with a readable message)
#   - in-container-build.sh builds the rootfs outside --out, mke2fs -d, sparse
#     12 GiB disk, systemctl --root, guest install paths, debugfs checks, and
#     the v3/0.4.0 guest package list (podman, binfmt-support, file,
#     openssh-server, git, sudo, QEMU, UEFI firmware, disk tools, nftables;
#     no build-essential/rustc/cargo, no GUI frontend)
#   - README and ci-snippet expose the frozen contract (arm64-only, 12 GiB,
#     ubuntu-24.04-arm, 45 min, no disk.img upload) and the v3 env mode
#
# --docker (requires a built image; works for docker *and* native builds):
#   - the four artifacts exist, build-image.sh --verify passes
#   - manifest schema/name/version/arch/kernel release/package count are valid
#   - manifest guest.build_mode=engine-in-vm, guest.engine_build and
#     engine.image/archive match the frozen v2 contract
#   - manifest dev section: modes=["env"], cmdline, bootstrap_unit, repo/control
#     tags, ssh.port=22, ssh.user=dev, sudo=true, runner/net_static/norepo, no
#     dev.toolchain; manifest tools: QEMU versions + UEFI firmware paths
#   - sha256 of kernel/initrd/disk match the manifest and the actual file sizes
#   - disk.img is ext4 with label sysemble-engine and is sparse
#   - manifest arch, vmlinuz's magic and file(1) agree with this host: an arm64
#     Image, or an x86 bzImage on x86_64 Linux
#   - initrd.img is a compressed cpio (gzip/zstd/xz)
#   - the guest files are in the disk: debugfs when available (or a debugfs
#     container when Docker answers), otherwise the diskcheck lines from
#     build-image.log (in-container-build.sh reads the image back with debugfs
#     during the build)
#   - the disk has git/sshd/sudo/visudo, the login profile, qemu-system-*,
#     qemu-img/qemu-nbd, mkfs.{vfat,xfs,btrfs,erofs}, unsquashfs, sgdisk,
#     parted/fdisk/kpartx, nft, socat and both UEFI firmware sets; no
#     rustc/cargo/cc/gcc, no GUI/X11/GTK/SDL packages, no ssh_host_* keys
#
# --smoke (Docker + network): runs tests/bootstrap_smoke.sh, which installs
#   openssh-server and sudo in debian:trixie, runs sysemble-bootstrap against a
#   temp control dir (skip mount/systemctl), asserts the user/keys/sshd config/
#   sudoers/ready markers, verifies idempotency (second boot), an SSH login, the
#   PerSourcePenalties-off burst-then-login test, the C4 login-directory
#   behavior, the failure paths (uid/gid conflict, bad uid_gid, failed
#   visudo), static `net` (valid/invalid/removed, K6) and runner mode
#   (nft -c -f + loaded drop rule + no-repo boot, K9) and K5 norepo
#   (sysemble.norepo=1 only: skip /work, no nft table).
#
# Each check prints PASS/FAIL/SKIP; the suite exits non-zero if any check fails.
#
# Requires bash 3.2+ (macOS /bin/bash). Do not use bash 4 features.

set -u

case "$0" in
  */*) TEST_DIR=${0%/*} ;;
  *) TEST_DIR=. ;;
esac
TEST_DIR=$(cd "$TEST_DIR" && pwd -P)
IMAGE_DIR=$(cd "$TEST_DIR/.." && pwd -P)
REPO_ROOT=$(cd "$IMAGE_DIR/../../.." && pwd -P)
GUEST_DIR="$REPO_ROOT/engine/vm/guest"

VERSION_FILE="$IMAGE_DIR/version"
BUILD_IMAGE="$IMAGE_DIR/build-image.sh"
IN_CONTAINER="$IMAGE_DIR/in-container-build.sh"
MANIFEST_NAME="sysemble-vm.json"
README="$IMAGE_DIR/README.md"
CI_SNIPPET="$IMAGE_DIR/ci-snippet.yml"

AGENT="$GUEST_DIR/sysemble-vm-agent"
AGENT_UNIT="sysemble-vm-agent.service"
AGENT_UNIT_FILE="$GUEST_DIR/$AGENT_UNIT"
BOOTSTRAP="$GUEST_DIR/sysemble-bootstrap"
BOOTSTRAP_UNIT="sysemble-bootstrap.service"
BOOTSTRAP_UNIT_FILE="$GUEST_DIR/$BOOTSTRAP_UNIT"
SSH_DROPIN="$GUEST_DIR/ssh-service-sysemble.conf"
WORKDIR_PROFILE="$GUEST_DIR/sysemble-workdir.sh"
SMOKE_SCRIPT="$TEST_DIR/bootstrap_smoke.sh"
MODULES_FILE="$GUEST_DIR/virtiofs.conf"
NETWORK_FILE="$GUEST_DIR/20-wired.network"
MINIMAL_BUILD="$GUEST_DIR/minimal-build.sh"
ENGINE_BUILD="$GUEST_DIR/engine-build.sh"
GUEST_README="$GUEST_DIR/README.md"

VERSION="0.5.0"
if [ -f "$VERSION_FILE" ]; then
  VERSION=$(tr -d '[:space:]' <"$VERSION_FILE" 2>/dev/null || true)
  [ -n "$VERSION" ] || VERSION="0.5.0"
fi

# The architecture a built image must have on this host (--docker): amd64 on
# x86_64 Linux (design 0037), arm64 everywhere else.
case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) IMAGE_ARCH=amd64 ;;
  *) IMAGE_ARCH=arm64 ;;
esac
BUILD_DIR="$IMAGE_DIR/build"
MANIFEST="$BUILD_DIR/$MANIFEST_NAME"

EXPECTED_INCLUDE="systemd-sysv,systemd,udev,kmod,initramfs-tools,linux-image-arm64,systemd-resolved,ca-certificates,mmdebstrap,debian-archive-keyring,curl,jq,rsync,procps,iproute2,netbase,util-linux,bash,coreutils,tar,gzip,zstd,e2fsprogs"
# v2 image: the engine-in-VM guest needs podman, binfmt-support and file.
# v3 image (M0-1): env mode adds openssh-server, git and sudo; no toolchain.
EXPECTED_IN_CONTAINER_INCLUDE="$EXPECTED_INCLUDE,podman,binfmt-support,file,openssh-server,git,sudo,qemu-system-x86,qemu-system-arm,qemu-utils,ovmf,qemu-efi-aarch64,dosfstools,mtools,xfsprogs,btrfs-progs,squashfs-tools,erofs-utils,gdisk,parted,fdisk,kpartx,nftables,iputils-ping,iputils-arping,socat"
DISK_LOGICAL_SIZE=12884901888

DOCKER_MODE=0
SMOKE_MODE=0
PASS_COUNT=0
FAIL_COUNT=0
SKIP_COUNT=0

usage() {
  cat <<EOF
Usage: engine/vm/image/tests/image_test.sh [options]

Run the Sysemble VM image checks. Without options only the static checks run
(no docker, no build artifacts needed). --docker additionally checks a built
image directory (the flag name is historical: it works for docker and native
builds alike). --smoke additionally runs the env-mode bootstrap container
smoke test (Docker + network required).

Options:
  --docker               also check a built image directory
  --smoke                also run tests/bootstrap_smoke.sh in debian:trixie
  --manifest-dir <dir>   directory holding $MANIFEST_NAME and the artifacts
                         (default: engine/vm/image/build)
  -h, --help             show this help and exit 0

Environment:
  SYSEMBLE_VM_IMAGE_DIR  same as --manifest-dir

Exit codes: 0 all checks passed, 1 at least one check failed, 2 usage error.
EOF
}

usage_error() {
  printf 'image-test: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

parse_args() {
  if [ -n "${SYSEMBLE_VM_IMAGE_DIR:-}" ]; then
    BUILD_DIR=$SYSEMBLE_VM_IMAGE_DIR
  fi

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --docker)
        DOCKER_MODE=1
        shift
        ;;
      --smoke)
        SMOKE_MODE=1
        shift
        ;;
      --manifest-dir)
        [ "$#" -ge 2 ] || usage_error "--manifest-dir requires a directory"
        BUILD_DIR=$2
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

  MANIFEST="$BUILD_DIR/$MANIFEST_NAME"
}

# ---------------------------------------------------------------------------
# Report helpers
# ---------------------------------------------------------------------------

pass() {
  PASS_COUNT=$((PASS_COUNT + 1))
  printf 'PASS  %s\n' "$1"
}

fail() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf 'FAIL  %s\n' "$1"
  if [ "$#" -gt 1 ] && [ -n "$2" ]; then
    printf '      %s\n' "$2"
  fi
}

skip() {
  SKIP_COUNT=$((SKIP_COUNT + 1))
  printf 'SKIP  %s\n' "$1"
}

check_eq() {
  if [ "$2" = "$3" ]; then
    pass "$1"
  else
    fail "$1" "expected [$2], got [$3]"
  fi
}

check_contains() {
  case "$3" in
    *"$2"*) pass "$1" ;;
    *) fail "$1" "[$2] not found in output" ;;
  esac
}

check_file_contains() {
  local label=$1
  local needle=$2
  local file=$3
  if [ ! -f "$file" ]; then
    fail "$label" "missing file: $file"
    return
  fi
  if grep -Fq -- "$needle" "$file"; then
    pass "$label"
  else
    fail "$label" "missing [$needle] in $file"
  fi
}

check_file_missing() {
  local label=$1
  local needle=$2
  local file=$3
  if [ ! -f "$file" ]; then
    fail "$label" "missing file: $file"
    return
  fi
  if grep -Fq -- "$needle" "$file"; then
    fail "$label" "found forbidden [$needle] in $file"
  else
    pass "$label"
  fi
}

is_executable() {
  [ -f "$1" ] && [ -x "$1" ]
}

# ---------------------------------------------------------------------------
# Static checks
# ---------------------------------------------------------------------------

static_version() {
  if [ ! -f "$VERSION_FILE" ]; then
    fail "version file exists" "missing $VERSION_FILE"
    return
  fi
  pass "version file exists"
  check_eq "version file is exactly 0.5.0" "0.5.0" "$(tr -d '[:space:]' <"$VERSION_FILE")"
  check_eq "version file has one line" "1" "$(wc -l <"$VERSION_FILE" | tr -d '[:space:]')"
}

static_scripts() {
  local script=""
  for script in "$BUILD_IMAGE" "$IN_CONTAINER" "$TEST_DIR/image_test.sh" "$AGENT" "$BOOTSTRAP" "$WORKDIR_PROFILE" "$SMOKE_SCRIPT" "$MINIMAL_BUILD" "$ENGINE_BUILD"; do
    if [ ! -f "$script" ]; then
      fail "bash -n $(basename "$script")" "missing $script"
      continue
    fi
    if bash -n "$script" 2>/dev/null; then
      pass "bash -n $(basename "$script")"
    else
      fail "bash -n $(basename "$script")" "syntax error (run: bash -n $script)"
    fi
  done

  local executable=""
  for executable in "$BUILD_IMAGE" "$IN_CONTAINER" "$AGENT" "$BOOTSTRAP" "$SMOKE_SCRIPT" "$MINIMAL_BUILD" "$ENGINE_BUILD"; do
    if is_executable "$executable"; then
      pass "$(basename "$executable") is executable"
    else
      fail "$(basename "$executable") is executable" "chmod +x $executable"
    fi
  done
}

static_guest_unit() {
  if [ ! -f "$AGENT_UNIT_FILE" ]; then
    fail "sysemble-vm-agent.service exists" "missing $AGENT_UNIT_FILE"
    return
  fi
  pass "sysemble-vm-agent.service exists"
  check_file_contains "unit is Type=simple" "Type=simple" "$AGENT_UNIT_FILE"
  check_file_contains "unit ExecStart is /usr/local/sbin/sysemble-vm-agent" \
    "ExecStart=/usr/local/sbin/sysemble-vm-agent" "$AGENT_UNIT_FILE"
  check_file_contains "unit is WantedBy=multi-user.target" \
    "WantedBy=multi-user.target" "$AGENT_UNIT_FILE"
  check_file_contains "unit runs After=systemd-modules-load.service" \
    "After=systemd-modules-load.service" "$AGENT_UNIT_FILE"
  check_file_contains "unit has Restart=no" "Restart=no" "$AGENT_UNIT_FILE"
  # P2-a1 v3: the agent must not run in env mode.
  check_file_contains "agent unit is skipped in env mode" \
    "ConditionKernelCommandLine=!sysemble.mode=env" "$AGENT_UNIT_FILE"
}

static_bootstrap_unit() {
  if [ ! -f "$BOOTSTRAP_UNIT_FILE" ]; then
    fail "sysemble-bootstrap.service exists" "missing $BOOTSTRAP_UNIT_FILE"
    return
  fi
  pass "sysemble-bootstrap.service exists"
  check_file_contains "bootstrap unit is Type=oneshot" "Type=oneshot" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit has RemainAfterExit=yes" \
    "RemainAfterExit=yes" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit ExecStart is /usr/local/sbin/sysemble-bootstrap" \
    "ExecStart=/usr/local/sbin/sysemble-bootstrap" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit is WantedBy=multi-user.target" \
    "WantedBy=multi-user.target" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit runs After=network-online.target" \
    "network-online.target" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit runs After=systemd-networkd.service" \
    "systemd-networkd.service" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit is enabled only for sysemble.mode=env" \
    "ConditionKernelCommandLine=sysemble.mode=env" "$BOOTSTRAP_UNIT_FILE"
  check_file_contains "bootstrap unit logs to the console" \
    "StandardOutput=journal+console" "$BOOTSTRAP_UNIT_FILE"
}

# 0.5.0 (design 0024): the workspace desktop. The unit is the whole switch:
# without `sysemble.display=1` nothing of the desktop runs or loads.
static_desktop() {
  local unit="$GUEST_DIR/sysemble-desktop.service"
  local starter="$GUEST_DIR/sysemble-desktop"
  local session="$GUEST_DIR/sysemble-desktop-session"
  local wrapper="$GUEST_DIR/Xwrapper.config"
  local file=""
  for file in "$unit" "$starter" "$session" "$wrapper"; do
    if [ ! -f "$file" ]; then
      fail "desktop guest file exists" "missing $file"
      return
    fi
  done
  pass "desktop guest files exist"
  check_file_contains "desktop unit runs only with sysemble.display=1" \
    "ConditionKernelCommandLine=sysemble.display=1" "$unit"
  check_file_contains "desktop unit runs only in env mode" \
    "ConditionKernelCommandLine=sysemble.mode=env" "$unit"
  check_file_contains "desktop unit never runs in a runner" \
    "ConditionKernelCommandLine=!sysemble.runner=1" "$unit"
  check_file_contains "desktop unit needs the bootstrap" \
    "Requires=sysemble-bootstrap.service" "$unit"
  check_file_contains "desktop unit comes after the bootstrap" \
    "After=sysemble-bootstrap.service" "$unit"
  check_file_contains "desktop unit loads the display and input modules itself, tolerantly" \
    "ExecStartPre=-/usr/sbin/modprobe -a virtio_gpu hid hid_generic usbhid evdev" "$unit"
  check_file_contains "desktop unit starts the starter" \
    "ExecStart=/usr/local/sbin/sysemble-desktop" "$unit"
  check_file_contains "desktop unit takes the seventh virtual terminal" \
    "TTYPath=/dev/tty7" "$unit"
  check_file_contains "desktop unit is WantedBy=multi-user.target" \
    "WantedBy=multi-user.target" "$unit"
  # A Conflicts= would stop the login prompt even on a boot without the token.
  if grep -q '^Conflicts=' "$unit"; then
    fail "desktop unit has no Conflicts=" "found a Conflicts= line in $unit"
  else
    pass "desktop unit has no Conflicts="
  fi
  check_file_contains "desktop starter reads the env user from the control file" \
    "/run/sysemble/uid_gid" "$starter"
  check_file_contains "desktop starter drops to the env user" \
    'setpriv --reuid="$uid" --regid="$gid" --init-groups' "$starter"
  check_file_contains "desktop starter starts X on the seventh terminal without a listener and never blanks" \
    "-- :0 vt7 -keeptty -nolisten tcp -s 0 -dpms" "$starter"
  check_file_contains "desktop starter refuses root, a leading dash and odd characters as the env user" \
    "'' | root | [!a-z_]* | *[!a-z0-9_-]*) fail" "$starter"
  check_file_contains "desktop starter takes only the user the control file's uid and gid name" \
    '[ "$uid" = "$want_uid" ] && [ "$gid" = "$want_gid" ]' "$starter"
  # Run the starter's checks against control files that must be refused: it
  # has to stop before it reaches anything that needs root.
  local starter_dir=""
  starter_dir=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-desktop-starter.XXXXXX") || {
    fail "desktop starter control-file checks" "mktemp failed"
    return
  }
  local bad="" bad_out=""
  for bad in '0:0:root' '1000:1000:-x' '1000:1000:Dev' '1000:1000:a b' '1000:1000:dev:extra' '1000:1000:' ''; do
    printf '%s\n' "$bad" >"$starter_dir/uid_gid"
    if bad_out=$(SYSEMBLE_DESKTOP_CONTROL_FILE="$starter_dir/uid_gid" sh "$starter" 2>&1); then
      fail "desktop starter refuses control file [$bad]" "it went on: $bad_out"
    else
      case "$bad_out" in
        *"sysemble-desktop: no env user"* | *"sysemble-desktop: "*"more than three fields"*)
          pass "desktop starter refuses control file [$bad]" ;;
        *) fail "desktop starter refuses control file [$bad]" "unexpected: $bad_out" ;;
      esac
    fi
  done
  # A name that exists here but with another uid than the file says.
  printf '4294967000:4294967000:%s\n' "$(id -un)" >"$starter_dir/uid_gid"
  bad_out=$(SYSEMBLE_DESKTOP_CONTROL_FILE="$starter_dir/uid_gid" sh "$starter" 2>&1) || true
  case "$(id -un):$bad_out" in
    root:*) skip "desktop starter refuses a uid that is not the user's (running as root: the name is refused first)" ;;
    *", not the 4294967000:4294967000 of "* | *"sysemble-desktop: no env user"*)
      pass "desktop starter refuses a uid that is not the user's" ;;
    *) fail "desktop starter refuses a uid that is not the user's" "unexpected: $bad_out" ;;
  esac
  rm -f "$starter_dir/uid_gid"
  rmdir "$starter_dir" 2>/dev/null || true
  check_file_contains "desktop session gives the panel its default configuration" \
    "/etc/xdg/xfce4/panel/default.xml" "$session"
  check_file_contains "desktop session ends in the XFCE session" "exec startxfce4" "$session"
  check_file_contains "Xwrapper lets a service start the X server" \
    "allowed_users=anybody" "$wrapper"
  check_file_contains "Xwrapper keeps root rights for the X server" \
    "needs_root_rights=yes" "$wrapper"
  if sh -n "$starter" 2>/dev/null && sh -n "$session" 2>/dev/null; then
    pass "desktop scripts parse as sh"
  else
    fail "desktop scripts parse as sh" "sh -n failed"
  fi
  # No display or input module in the unconditional list.
  if grep -R -q -E 'virtio_gpu|usbhid|evdev' "$GUEST_DIR"/*.conf 2>/dev/null; then
    fail "no display or input module in a modules-load file" "found one in $GUEST_DIR/*.conf"
  else
    pass "no display or input module in a modules-load file"
  fi
}

static_env_bootstrap() {
  if [ ! -f "$BOOTSTRAP" ]; then
    fail "sysemble-bootstrap exists" "missing $BOOTSTRAP"
    return
  fi
  pass "sysemble-bootstrap exists"

  # Mode detection / mounts (contract 2.1, 2.2).
  check_file_contains "bootstrap condition is the env cmdline token" \
    "sysemble.mode=env" "$BOOTSTRAP"
  check_file_contains "bootstrap uses the sysemble-control tag" \
    'CONTROL_TAG="${SYSEMBLE_BOOTSTRAP_CONTROL_TAG:-sysemble-control}"' "$BOOTSTRAP"
  check_file_contains "bootstrap uses the sysemble-repo tag" \
    'REPO_TAG="${SYSEMBLE_BOOTSTRAP_REPO_TAG:-sysemble-repo}"' "$BOOTSTRAP"
  check_file_contains "bootstrap mounts virtiofs with retry" "mount -t virtiofs" "$BOOTSTRAP"
  check_file_contains "bootstrap retries mounts for 120s" 'MOUNT_TIMEOUT_SECONDS="${SYSEMBLE_BOOTSTRAP_MOUNT_TIMEOUT_SECONDS:-120}"' "$BOOTSTRAP"
  check_file_contains "bootstrap mounts the control dir at /run/sysemble" \
    'CONTROL_DIR="${SYSEMBLE_BOOTSTRAP_CONTROL_DIR:-/run/sysemble}"' "$BOOTSTRAP"
  check_file_contains "bootstrap mounts the repo at /work" \
    'WORK_DIR="${SYSEMBLE_BOOTSTRAP_WORK_DIR:-/work}"' "$BOOTSTRAP"

  # Test hooks (contract 3.2).
  check_file_contains "bootstrap supports SKIP_MOUNT" \
    "SYSEMBLE_BOOTSTRAP_SKIP_MOUNT" "$BOOTSTRAP"
  check_file_contains "bootstrap supports SKIP_SYSTEMCTL" \
    "SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL" "$BOOTSTRAP"
  check_file_contains "bootstrap supports CONTROL_DIR override" \
    "SYSEMBLE_BOOTSTRAP_CONTROL_DIR" "$BOOTSTRAP"

  # Control protocol (contract 2.3, 2.4).
  check_file_contains "bootstrap reads uid_gid" 'uid_gid"' "$BOOTSTRAP"
  check_file_contains "bootstrap reads authorized_keys" \
    'authorized_keys"' "$BOOTSTRAP"
  check_file_contains "bootstrap clears stale markers" "clear_markers" "$BOOTSTRAP"
  check_file_contains "bootstrap writes markers atomically (tmp + rename)" \
    'tmp="$CONTROL_DIR/.$1.tmp"' "$BOOTSTRAP"
  check_file_contains "bootstrap writes host_ed25519.pub" "host_ed25519.pub" "$BOOTSTRAP"
  check_file_contains "bootstrap writes ip.txt" "ip.txt" "$BOOTSTRAP"
  check_file_contains "bootstrap writes bootstrap.log" "bootstrap.log" "$BOOTSTRAP"
  check_file_contains "bootstrap writes ready" '"$timestamp ready"' "$BOOTSTRAP"
  check_file_contains "bootstrap writes failed" 'write_marker failed' "$BOOTSTRAP"
  check_file_contains "bootstrap logs with the sysemble-bootstrap prefix" \
    "sysemble-bootstrap:" "$BOOTSTRAP"
  check_file_contains "bootstrap waits up to 60s for the guest IPv4" \
    'IP_WAIT_SECONDS="${SYSEMBLE_BOOTSTRAP_IP_WAIT_SECONDS:-60}"' "$BOOTSTRAP"
  check_file_contains "bootstrap matches en* interfaces by default" \
    'IP_PATTERN="${SYSEMBLE_BOOTSTRAP_IP_PATTERN:-en*}"' "$BOOTSTRAP"
  check_file_contains "bootstrap reads the global scope address" \
    "addr show scope global" "$BOOTSTRAP"

  # M1-3 K6: the `net` control file and the static systemd-networkd config.
  check_file_contains "bootstrap looks for the net control file" \
    'net_file="$CONTROL_DIR/net"' "$BOOTSTRAP"
  check_file_contains "bootstrap validates the net control file" \
    "read_net_config" "$BOOTSTRAP"
  check_file_contains "bootstrap rejects duplicate net keys" \
    "duplicate address=" "$BOOTSTRAP"
  check_file_contains "bootstrap rejects unknown net keys" \
    "unknown key on line" "$BOOTSTRAP"
  check_file_contains "bootstrap rejects a missing net key" \
    "missing address=" "$BOOTSTRAP"
  check_file_contains "bootstrap requires a prefix length" \
    "must carry a prefix length" "$BOOTSTRAP"
  check_file_contains "bootstrap validates the IPv4 address" \
    "is not a valid IPv4 address" "$BOOTSTRAP"
  check_file_contains "bootstrap checks the gateway subnet" \
    "is not in the same subnet" "$BOOTSTRAP"
  check_file_contains "bootstrap writes a dedicated static .network file" \
    '10-sysemble-static.network' "$BOOTSTRAP"
  check_file_contains "static config sets Address=" 'Address=$NET_IP/$NET_PREFIX' "$BOOTSTRAP"
  check_file_contains "static config sets Gateway=" 'Gateway=$NET_GATEWAY' "$BOOTSTRAP"
  check_file_contains "static config sets DNS=" 'DNS=$NET_DNS' "$BOOTSTRAP"
  check_file_contains "static config disables DHCP" "DHCP=no" "$BOOTSTRAP"
  check_file_contains "static config disables IPv6 RAs" "IPv6AcceptRA=no" "$BOOTSTRAP"
  check_file_contains "static config disables link-local addresses" \
    "LinkLocalAddressing=no" "$BOOTSTRAP"
  check_file_contains "bootstrap waits for the static address" \
    "wait_static_address" "$BOOTSTRAP"
  check_file_contains "bootstrap can skip networkd in tests" \
    "SYSEMBLE_BOOTSTRAP_NETWORK_APPLY" "$BOOTSTRAP"
  check_file_contains "bootstrap removes the previous static config" \
    "remove_static_network_config" "$BOOTSTRAP"
  check_file_contains "bootstrap defaults to the volatile networkd dir" \
    'NETWORK_DIR="${SYSEMBLE_BOOTSTRAP_NETWORK_DIR:-/run/systemd/network}"' "$BOOTSTRAP"

  # M1-3 K9: the sysemble.runner=1 token, /work skip and the nftables rule.
  check_file_contains "bootstrap reads sysemble.runner=1" \
    "sysemble.runner=1" "$BOOTSTRAP"
  check_file_contains "bootstrap sets RUNNER_MODE" \
    "RUNNER_MODE=1" "$BOOTSTRAP"
  # M1-3b K5: --no-repo appends sysemble.norepo=1; it skips /work but must not
  # add any outbound rule.
  check_file_contains "bootstrap reads sysemble.norepo=1" \
    "sysemble.norepo=1" "$BOOTSTRAP"
  check_file_contains "bootstrap sets NOREPO_MODE" \
    "NOREPO_MODE=1" "$BOOTSTRAP"
  check_file_contains "norepo mode makes the repo optional" \
    "repo_is_optional" "$BOOTSTRAP"
  check_file_contains "norepo mode logs the skipped repo share" \
    "norepo mode: skipping the repo share" "$BOOTSTRAP"
  check_file_contains "norepo alone still adds no outbound rule" \
    'is_set "$RUNNER_MODE" || return 0' "$BOOTSTRAP"
  check_file_contains "bootstrap skips the repo share in runner mode" \
    "skipping the repo share" "$BOOTSTRAP"
  check_file_contains "bootstrap can skip only the control mount in tests" \
    "SYSEMBLE_BOOTSTRAP_SKIP_CONTROL_MOUNT" "$BOOTSTRAP"
  check_file_contains "runner rule uses the inet family" \
    "table inet sysemble_runner" "$BOOTSTRAP"
  check_file_contains "runner rule has an input chain" "chain input" "$BOOTSTRAP"
  check_file_contains "runner input accepts only host:22" \
    'ip saddr %s tcp dport 22 accept' "$BOOTSTRAP"
  check_file_contains "runner output accepts established host replies" \
    'ip daddr %s ct state established,related accept' "$BOOTSTRAP"
  check_file_missing "runner no longer accepts the whole subnet" \
    "RUNNER_SUBNET" "$BOOTSTRAP"
  check_file_contains "runner rule drops everything else" \
    "counter drop" "$BOOTSTRAP"
  check_file_contains "bootstrap loads the runner ruleset" "nft -f" "$BOOTSTRAP"
  check_file_contains "bootstrap syntax-checks the runner ruleset" "nft -c -f" "$BOOTSTRAP"
  check_file_contains "bootstrap does nothing without the runner token" \
    'is_set "$RUNNER_MODE" || return 0' "$BOOTSTRAP"

  # M1-3c K14/K16: sysemble.egress=off, host-gateway-only egress, DNS drop,
  # strict fallback when the host gateway is unknown, and no nft call without
  # either token.
  check_file_contains "bootstrap reads sysemble.egress=off" \
    "sysemble.egress=off" "$BOOTSTRAP"
  check_file_contains "bootstrap sets EGRESS_OFF" "EGRESS_OFF=1" "$BOOTSTRAP"
  check_file_contains "egress rule uses its own inet table" \
    "table inet sysemble_egress" "$BOOTSTRAP"
  check_file_contains "egress drops UDP DNS to the host" \
    'udp dport 53 drop' "$BOOTSTRAP"
  check_file_contains "egress drops TCP DNS to the host" \
    'tcp dport 53 drop' "$BOOTSTRAP"
  check_file_contains "egress accepts the host gateway" \
    'ip daddr %s accept' "$BOOTSTRAP"
  check_file_contains "egress leaves loopback alone" \
    'oifname "lo" accept' "$BOOTSTRAP"
  check_file_contains "egress strict fallback exists" \
    "loaded strict loopback-only rules" "$BOOTSTRAP"
  check_file_contains "host gateway comes from the static net file" \
    "NET_GATEWAY" "$BOOTSTRAP"
  check_file_contains "host gateway comes from the default route" \
    "route show default" "$BOOTSTRAP"
  check_file_contains "no token loads no nft rules" \
    "no egress restriction requested" "$BOOTSTRAP"
  local rule_line="" sshd_line=""
  rule_line=$(grep -n '^  configure_firewall$' "$BOOTSTRAP" | head -n 1 | cut -d: -f1)
  sshd_line=$(grep -n '^  start_sshd$' "$BOOTSTRAP" | head -n 1 | cut -d: -f1)
  if [ -n "$rule_line" ] && [ -n "$sshd_line" ] && [ "$rule_line" -lt "$sshd_line" ]; then
    pass "firewall rules are applied before sshd starts"
  else
    fail "firewall rules are applied before sshd starts" \
      "configure_firewall=$rule_line start_sshd=$sshd_line"
  fi
  check_file_contains "static address is broadcast after configuration" \
    "broadcast_static_address" "$BOOTSTRAP"
  check_file_contains "broadcast uses gratuitous ARP" \
    '"$arping" -U -c 1' "$BOOTSTRAP"
  check_file_contains "broadcast failure is only a warning" \
    "static-address broadcast failed (ignored)" "$BOOTSTRAP"

  # User creation (contract 2.6).
  check_file_contains "bootstrap rejects uid 0" "uid must be non-zero" "$BOOTSTRAP"
  check_file_contains "bootstrap rejects gid 0" "gid must be non-zero" "$BOOTSTRAP"
  check_file_contains "bootstrap validates the user regex" \
    "a-z_][a-z0-9_-]" "$BOOTSTRAP"
  check_file_contains "bootstrap rejects root" "must not be root" "$BOOTSTRAP"
  check_file_contains "bootstrap reuses an existing gid as primary group" \
    "reused as primary group" "$BOOTSTRAP"
  check_file_contains "bootstrap fails on a uid owned by another user" \
    "is already used by user" "$BOOTSTRAP"
  check_file_contains "bootstrap is idempotent for a matching user" \
    "idempotent" "$BOOTSTRAP"
  check_file_contains "bootstrap installs authorized_keys with mode 0600" \
    "chmod 0600" "$BOOTSTRAP"
  check_file_contains "bootstrap installs .ssh with mode 0700" \
    "chmod 0700" "$BOOTSTRAP"
  check_file_contains "bootstrap creates the user with useradd" \
    'useradd -u "$uid" -g "$gid" -m' "$BOOTSTRAP"
  if grep -Eq 'useradd[^#]*[[:space:]]-o([[:space:]]|$)' "$BOOTSTRAP"; then
    fail "bootstrap never aliases a uid with useradd -o" \
      "found useradd -o in $BOOTSTRAP"
  else
    pass "bootstrap never aliases a uid with useradd -o"
  fi

  # sshd (contract 2.5, 2.7).
  check_file_contains "bootstrap writes sshd_config.d/sysemble.conf" \
    'SSHD_CONF_DIR="/etc/ssh/sshd_config.d"' "$BOOTSTRAP"
  check_file_contains "bootstrap allows the dev user" 'AllowUsers $user' "$BOOTSTRAP"
  check_file_contains "bootstrap disables password auth" \
    "PasswordAuthentication no" "$BOOTSTRAP"
  check_file_contains "bootstrap disables kbd-interactive auth" \
    "KbdInteractiveAuthentication no" "$BOOTSTRAP"
  check_file_contains "bootstrap disables root login" "PermitRootLogin no" "$BOOTSTRAP"
  check_file_contains "bootstrap enables pubkey auth" "PubkeyAuthentication yes" "$BOOTSTRAP"
  check_file_contains "bootstrap pins sshd to port 22" "Port 22" "$BOOTSTRAP"
  # C3.2: CARGO_TARGET_DIR is gone from the generated sshd config.
  check_file_missing "bootstrap no longer writes a SetEnv line" \
    "SetEnv" "$BOOTSTRAP"
  # M0-1b: the only sshd client is the host gateway, so per-source penalties
  # (OpenSSH 10 default) must be off. Pin the line to the sshd config heredoc
  # (immediately after "Port 22"), not just anywhere in the bootstrap script.
  if grep -A1 '^Port 22$' "$BOOTSTRAP" 2>/dev/null | grep -qx 'PerSourcePenalties no'; then
    pass "bootstrap writes PerSourcePenalties no into the sshd config"
  else
    fail "bootstrap writes PerSourcePenalties no into the sshd config" \
      "the line after 'Port 22' is missing"
  fi

  # C3.1: passwordless sudo drop-in, validated with visudo before it is used.
  check_file_contains "bootstrap writes /etc/sudoers.d/90-sysemble" \
    'SUDOERS_FILE="$SUDOERS_DIR/90-sysemble"' "$BOOTSTRAP"
  check_file_contains "bootstrap grants the user NOPASSWD sudo" \
    "ALL=(ALL) NOPASSWD:ALL" "$BOOTSTRAP"
  check_file_contains "bootstrap installs the drop-in with mode 0440" \
    "chmod 0440" "$BOOTSTRAP"
  check_file_contains "bootstrap validates the drop-in with visudo -cf" \
    '"$visudo" -cf' "$BOOTSTRAP"
  check_file_contains "bootstrap fails the boot when visudo rejects the drop-in" \
    'visudo -cf $tmp failed' "$BOOTSTRAP"
  # C3.3: the uid/gid conflict message carries the exact English sentence.
  check_file_contains "bootstrap tells the user to recreate the cloned disk" \
    "delete this environment's cloned disk and run env up again" "$BOOTSTRAP"

  check_file_contains "bootstrap generates host keys with ssh-keygen -A" \
    'ssh_keygen" -A' "$BOOTSTRAP"
  check_file_contains "bootstrap validates with sshd -t" 'sshd" -t' "$BOOTSTRAP"
  check_file_contains "bootstrap starts sshd asynchronously (--no-block)" \
    "systemctl --no-block start ssh.service" "$BOOTSTRAP"
  check_file_contains "bootstrap waits up to 30s for port 22" \
    'SSHD_WAIT_SECONDS="${SYSEMBLE_BOOTSTRAP_SSHD_WAIT_SECONDS:-30}"' "$BOOTSTRAP"
  check_file_contains "bootstrap checks :22 with ss -ltn" "ss -ltn" "$BOOTSTRAP"

  # No persistent process / no vsock (contract 2.8, acceptance 5).
  check_file_contains "bootstrap exits without a daemon loop" "exit 0" "$BOOTSTRAP"
  if grep -Eqi 'vsock|virtio-serial|vhost-vsock' "$BOOTSTRAP"; then
    fail "bootstrap has no vsock" "found a vsock reference in $BOOTSTRAP"
  else
    pass "bootstrap has no vsock"
  fi

  # The ssh.service drop-in keeps sshd out of build mode.
  if [ ! -f "$SSH_DROPIN" ]; then
    fail "ssh.service env drop-in exists" "missing $SSH_DROPIN"
  else
    pass "ssh.service env drop-in exists"
    check_file_contains "ssh.service starts only in env mode" \
      "ConditionKernelCommandLine=sysemble.mode=env" "$SSH_DROPIN"
  fi
}

static_guest_config() {
  if [ ! -f "$MODULES_FILE" ]; then
    fail "virtiofs.conf exists" "missing $MODULES_FILE"
  else
    pass "virtiofs.conf exists"
    check_eq "virtiofs.conf loads exactly virtiofs" "virtiofs" \
      "$(tr -d '[:space:]' <"$MODULES_FILE")"
  fi

  if [ ! -f "$NETWORK_FILE" ]; then
    fail "20-wired.network exists" "missing $NETWORK_FILE"
    return
  fi
  pass "20-wired.network exists"
  check_file_contains "network matches en* interfaces" "Name=en*" "$NETWORK_FILE"
  check_file_contains "network uses DHCP" "DHCP=yes" "$NETWORK_FILE"
}

static_workdir_profile() {
  if [ ! -f "$WORKDIR_PROFILE" ]; then
    fail "sysemble-workdir.sh exists" "missing $WORKDIR_PROFILE"
    return
  fi
  pass "sysemble-workdir.sh exists"

  # C4: interactive shell + /work is a mount point -> cd /work, else no-op.
  check_file_contains "workdir profile reads the interactive shell flag" \
    'case $- in' "$WORKDIR_PROFILE"
  check_file_contains "workdir profile leaves non-interactive shells alone" \
    "return 0" "$WORKDIR_PROFILE"
  check_file_contains "workdir profile requires /work to be a mount point" \
    "mountpoint -q /work" "$WORKDIR_PROFILE"
  check_file_contains "workdir profile changes to /work" "cd /work" "$WORKDIR_PROFILE"

  # The image build must install it as a sourced, non-executable 0644 file.
  check_file_contains "in-container installs the login profile" \
    'install -D -m 0644 "$GUEST_DIR/$WORKDIR_PROFILE"' "$IN_CONTAINER"
  check_file_contains "in-container installs the login profile at /etc/profile.d" \
    '$ROOTFS_DIR/etc/profile.d/$WORKDIR_PROFILE' "$IN_CONTAINER"
  check_file_contains "in-container diskchecks the login profile" \
    "diskcheck: OK /etc/profile.d/\$WORKDIR_PROFILE" "$IN_CONTAINER"
}

static_guest_agent() {
  if [ ! -f "$AGENT" ]; then
    fail "guest agent exists" "missing $AGENT"
    return
  fi
  pass "guest agent exists"
  check_file_contains "agent mounts virtiofs" "mount -t virtiofs" "$AGENT"
  check_file_contains "agent uses the sysemble-repo tag" "TAG_REPO=\"sysemble-repo\"" "$AGENT"
  check_file_contains "agent uses the sysemble-out tag" 'TAG_OUT="sysemble-out"' "$AGENT"
  check_file_contains "agent retries mounts for 120s" "MOUNT_TIMEOUT_SECONDS=120" "$AGENT"
  check_file_contains "agent writes the ready marker" "ready" "$AGENT"
  check_file_contains "agent polls job.sh" "job.sh" "$AGENT"
  check_file_contains "agent writes log" "job_log" "$AGENT"
  check_file_contains "agent writes done" "done_file" "$AGENT"
  check_file_contains "agent syncs before exiting" "sync" "$AGENT"
  check_file_contains "agent logs with the sysemble-vm-agent prefix" \
    "sysemble-vm-agent:" "$AGENT"

  # P1-e5a v2: optional Rosetta share, binfmt registration, ready must survive
  # a missing share or a failed registration.
  check_file_contains "agent uses the rosetta tag" 'TAG_ROSETTA="rosetta"' "$AGENT"
  check_file_contains "agent mounts the rosetta share" "mount -t virtiofs" "$AGENT"
  check_file_contains "agent mounts rosetta at /mnt/rosetta" 'ROSETTA_MOUNT="/mnt/rosetta"' "$AGENT"
  check_file_contains "agent registers the rosetta interpreter with update-binfmts" \
    'update-binfmts --install rosetta' "$AGENT"
  check_file_contains "agent uses the x86-64 ELF binfmt magic" \
    '\x7fELF\x02\x01\x01' "$AGENT"
  check_file_contains "agent uses the x86-64 ELF binfmt mask" \
    '\xff\xff\xff\xff\xff\xfe' "$AGENT"
  check_file_contains "agent registers POCF binfmt flags" \
    "--credentials yes --preserve yes --fix-binary yes" "$AGENT"
  check_file_contains "agent asserts the rosetta binfmt entry is enabled" \
    "grep -qx 'enabled'" "$AGENT"
  check_file_contains "agent checks the binfmt_misc entry path" \
    "/proc/sys/fs/binfmt_misc/rosetta" "$AGENT"
  check_file_contains "agent only warns when Rosetta setup fails" \
    "minimal arm64 builds are unaffected" "$AGENT"
  check_file_contains "agent calls the rosetta setup before ready" "setup_rosetta" "$AGENT"

  if grep -Eq '^[[:space:]]*(poweroff|reboot|shutdown)([[:space:]]|$)' "$AGENT"; then
    fail "agent never powers the VM off" "found a poweroff/reboot command in $AGENT"
  else
    pass "agent never powers the VM off"
  fi
}

static_minimal_build() {
  if [ ! -f "$MINIMAL_BUILD" ]; then
    fail "minimal-build.sh exists" "missing $MINIMAL_BUILD"
    return
  fi
  pass "minimal-build.sh exists"

  local include=""
  include=$(sed -n 's/^GUEST_INCLUDE="\(.*\)"$/\1/p' "$MINIMAL_BUILD" | head -n 1)
  check_eq "guest package list matches the frozen contract" "$EXPECTED_INCLUDE" "$include"

  check_file_contains "minimal-build uses the read-only builder" \
    "/work/builders/debian/build.sh" "$MINIMAL_BUILD"
  check_file_contains "minimal-build runs the builder with --dry-run" "--dry-run" "$MINIMAL_BUILD"
  check_file_contains "minimal-build uses mmdebstrap --variant=minbase" "--variant=minbase" "$MINIMAL_BUILD"
  check_file_contains "minimal-build bootstraps trixie" "trixie" "$MINIMAL_BUILD"
  check_file_contains "minimal-build exports rootfs.tar.gz" "rootfs.tar.gz" "$MINIMAL_BUILD"
  check_file_contains "minimal-build runs sha256sum" "sha256sum" "$MINIMAL_BUILD"
  check_file_contains "minimal-build writes artifact-vm.json" "artifact-vm.json" "$MINIMAL_BUILD"
  check_file_contains "minimal-build records builder_dry_run=pass" "pass" "$MINIMAL_BUILD"
  check_file_contains "minimal-build prints VM-BUILD: complete" \
    "VM-BUILD: complete" "$MINIMAL_BUILD"
  check_file_contains "minimal-build prints VM-BUILD: failed" \
    "VM-BUILD: failed" "$MINIMAL_BUILD"
  check_file_contains "minimal-build rejects the /export share as --out" "/export/*" "$MINIMAL_BUILD"
  check_file_contains "minimal-build rejects the /work share as --out" "/work/*" "$MINIMAL_BUILD"
  check_file_contains "minimal-build records the arm64 arch" '"arm64"' "$MINIMAL_BUILD"
}

static_engine_build() {
  if [ ! -f "$ENGINE_BUILD" ]; then
    fail "engine-build.sh exists" "missing $ENGINE_BUILD"
    return
  fi
  pass "engine-build.sh exists"

  check_file_contains "engine-build accepts --plan" "--plan)" "$ENGINE_BUILD"
  check_file_contains "engine-build accepts --out" "--out)" "$ENGINE_BUILD"
  check_file_contains "engine-build accepts --export" "--export)" "$ENGINE_BUILD"
  check_file_contains "engine-build accepts --engine-image" "--engine-image)" "$ENGINE_BUILD"
  check_file_contains "engine-build pins the engine image" \
    'ENGINE_IMAGE="sysemble-engine:0.1.0"' "$ENGINE_BUILD"
  check_file_contains "engine-build mounts the engine share tag" \
    'TAG_ENGINE="sysemble-engine"' "$ENGINE_BUILD"
  check_file_contains "engine-build mounts the share at /engine" \
    'ENGINE_MOUNT="/engine"' "$ENGINE_BUILD"
  check_file_contains "engine-build requires the rosetta mount" 'ROSETTA_MOUNT="/mnt/rosetta"' "$ENGINE_BUILD"
  check_file_contains "engine-build checks the binfmt entry is enabled" \
    "grep -qx 'enabled'" "$ENGINE_BUILD"
  check_file_contains "engine-build checks the binfmt_misc path" \
    "/proc/sys/fs/binfmt_misc/rosetta" "$ENGINE_BUILD"
  check_file_contains "engine-build skips a load when the image exists" \
    "podman image exists" "$ENGINE_BUILD"
  check_file_contains "engine-build loads the archive" "podman load -i" "$ENGINE_BUILD"
  check_file_contains "engine-build runs podman with --rm" "podman run --rm" "$ENGINE_BUILD"
  check_file_contains "engine-build passes --privileged" "--privileged" "$ENGINE_BUILD"
  check_file_contains "engine-build uses host networking" "--network host" "$ENGINE_BUILD"
  check_file_contains "engine-build forces the amd64 platform" "--platform linux/amd64" "$ENGINE_BUILD"
  check_file_contains "engine-build mounts the repo read-only" "-v /work:/work:ro" "$ENGINE_BUILD"
  check_file_contains "engine-build mounts the export share" "-v /export:/export" "$ENGINE_BUILD"
  check_file_contains "engine-build calls the frozen container entry point" \
    "/work/engine/runtime/container-entry.sh" "$ENGINE_BUILD"
  check_file_contains "engine-build runs the entry point in execute mode" "--mode execute" "$ENGINE_BUILD"
  check_file_contains "engine-build asserts the x86_64 artifact arch" '"x86_64"' "$ENGINE_BUILD"
  check_file_contains "engine-build recomputes the qcow2 sha256" "sha256sum" "$ENGINE_BUILD"
  check_file_contains "engine-build removes the container" "podman rm -f" "$ENGINE_BUILD"
  check_file_contains "engine-build kills the netavark helper" "pkill -f netavark" "$ENGINE_BUILD"
  check_file_contains "engine-build prints VM-ENGINE-BUILD: complete" \
    "VM-ENGINE-BUILD: complete" "$ENGINE_BUILD"
  check_file_contains "engine-build prints VM-ENGINE-BUILD: failed" \
    "VM-ENGINE-BUILD: failed" "$ENGINE_BUILD"

  local help_output=""
  local help_rc=0
  help_output=$("$ENGINE_BUILD" --help 2>&1)
  help_rc=$?
  check_eq "engine-build.sh --help exits 0" "0" "$help_rc"
  check_contains "engine-build.sh --help documents --engine-image" "--engine-image" "$help_output"
  check_contains "engine-build.sh --help documents /export/plan.json" "/export/plan.json" "$help_output"
}

# write_verify_fixture <dir> <version> <dev key to leave out, or "">
# A manifest for the three small files already in <dir>, shaped like the one
# in-container-build.sh writes.
write_verify_fixture() {
  python3 - "$1" "$2" "$3" "$MANIFEST_NAME" "${4:-arm64}" <<'PY'
import hashlib
import json
import os
import sys

directory, version, leave_out, name, arch = sys.argv[1:6]


def digest(path):
    with open(os.path.join(directory, path), "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


dev = {
    "modes": ["env"],
    "cmdline": "sysemble.mode=env",
    "bootstrap_unit": "sysemble-bootstrap.service",
    "repo_tag": "sysemble-repo",
    "control_tag": "sysemble-control",
    "ssh": {"port": 22, "user": "dev"},
    "sudo": True,
    "runner": True,
    "net_static": True,
    "norepo": True,
    "egress": True,
    "rules_version": 2,
    "display": True,
}
if leave_out:
    del dev[leave_out]
manifest = {
    "schema": 1,
    "name": "sysemble-vm",
    "version": version,
    "ref": "sysemble-vm:" + version,
    "arch": arch,
    "kernel": {"path": "vmlinuz", "release": "6.12.0-" + arch, "sha256": digest("vmlinuz")},
    "initrd": {"path": "initrd.img", "sha256": digest("initrd.img")},
    "disk": {
        "path": "disk.img",
        "sha256": digest("disk.img"),
        "size_bytes": os.path.getsize(os.path.join(directory, "disk.img")),
    },
    "guest": {
        "agent_unit": "sysemble-vm-agent.service",
        "minimal_build": "engine/vm/guest/minimal-build.sh",
        "engine_build": "engine/vm/guest/engine-build.sh",
        "build_mode": "engine-in-vm",
    },
    "dev": dev,
    "tools": {
        "qemu-system-x86_64": "10.0.0",
        "qemu-system-aarch64": "10.0.0",
        "qemu-img": "10.0.0",
        "firmware": {
            "x86_64": {"code": "/usr/share/OVMF/OVMF_CODE_4M.fd", "vars": "/usr/share/OVMF/OVMF_VARS_4M.fd"},
            "aarch64": {"code": "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd", "vars": "/usr/share/AAVMF/AAVMF_VARS.fd"},
        },
    },
    "engine": {"image": "sysemble-engine:0.1.0", "archive": "engine-image.tar"},
    "packages": 464,
    "mmdebstrap": "1.5.7",
    "created": "2026-12-12T00:00:00Z",
}
with open(os.path.join(directory, name), "w", encoding="utf-8") as handle:
    json.dump(manifest, handle, indent=2)
    handle.write("\n")
PY
}

static_build_cli() {
  local help_output=""
  local help_rc=0
  help_output=$("$BUILD_IMAGE" --help 2>&1)
  help_rc=$?
  check_eq "build-image.sh --help exits 0" "0" "$help_rc"
  check_contains "build-image.sh --help documents --ref" "--ref" "$help_output"
  check_contains "build-image.sh --help documents --out" "--out" "$help_output"
  check_contains "build-image.sh --help documents --engine" "--engine" "$help_output"
  check_contains "build-image.sh --help documents --no-cache" "--no-cache" "$help_output"
  check_contains "build-image.sh --help documents --verify" "--verify" "$help_output"
  check_contains "build-image.sh --help shows the default ref" "sysemble-vm:$VERSION" "$help_output"

  local bogus_rc=0
  "$BUILD_IMAGE" --definitely-not-a-flag >/dev/null 2>&1
  bogus_rc=$?
  check_eq "build-image.sh unknown argument exits 2" "2" "$bogus_rc"

  local engine_rc=0
  "$BUILD_IMAGE" --engine definitely-not-an-engine >/dev/null 2>&1
  engine_rc=$?
  check_eq "build-image.sh invalid --engine exits 2" "2" "$engine_rc"

  local verify_output=""
  local verify_rc=0
  verify_output=$("$BUILD_IMAGE" --verify /nonexistent 2>&1)
  verify_rc=$?
  check_eq "build-image.sh --verify /nonexistent exits 1" "1" "$verify_rc"
  check_contains "build-image.sh --verify failure is readable" \
    "manifest directory not found" "$verify_output"

  # --verify run for real on a small stand-in image directory: it accepts a
  # manifest that says everything the image must say, and refuses the same
  # manifest with one capability taken away. (The checks further down only
  # look for the refusal's wording in the script; this one runs it.)
  local fixture=""
  if ! command -v python3 >/dev/null 2>&1; then
    skip "build-image.sh --verify on a stand-in image (python3 not available)"
  elif ! fixture=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-verify-fixture.XXXXXX"); then
    fail "build-image.sh --verify on a stand-in image" "mktemp failed"
  else
    printf 'kernel' >"$fixture/vmlinuz"
    printf 'initrd' >"$fixture/initrd.img"
    printf 'disk' >"$fixture/disk.img"
    write_verify_fixture "$fixture" "$VERSION" ""
    verify_output=$("$BUILD_IMAGE" --verify "$fixture" 2>&1)
    verify_rc=$?
    if [ "$verify_rc" -eq 0 ]; then
      pass "build-image.sh --verify accepts a complete stand-in manifest"
      local missing="" wording=""
      for missing in display runner egress sudo; do
        write_verify_fixture "$fixture" "$VERSION" "$missing"
        verify_output=$("$BUILD_IMAGE" --verify "$fixture" 2>&1)
        verify_rc=$?
        wording="manifest dev.$missing must be true"
        if [ "$verify_rc" -ne 0 ] && printf '%s' "$verify_output" | grep -Fq "$wording"; then
          pass "build-image.sh --verify refuses a manifest without dev.$missing"
        else
          fail "build-image.sh --verify refuses a manifest without dev.$missing" \
            "exit $verify_rc: $(printf '%s' "$verify_output" | tail -n 2 | tr '\n' ' ')"
        fi
      done
      # Design 0037: amd64 is the image of an x86_64 Linux host. A Mac cannot
      # boot it, so --verify refuses it there.
      write_verify_fixture "$fixture" "$VERSION" "" amd64
      verify_output=$("$BUILD_IMAGE" --verify "$fixture" 2>&1)
      verify_rc=$?
      if [ "$(uname -s)" = "Darwin" ]; then
        if [ "$verify_rc" -ne 0 ] && printf '%s' "$verify_output" | grep -Fq "manifest arch must be 'arm64'"; then
          pass "build-image.sh --verify refuses an amd64 image on macOS"
        else
          fail "build-image.sh --verify refuses an amd64 image on macOS" "exit $verify_rc"
        fi
      else
        check_eq "build-image.sh --verify accepts an amd64 image on Linux" "0" "$verify_rc"
        check_contains "build-image.sh --verify reports the amd64 arch" "arch=amd64" "$verify_output"
      fi
      write_verify_fixture "$fixture" "$VERSION" "" riscv64
      verify_output=$("$BUILD_IMAGE" --verify "$fixture" 2>&1)
      verify_rc=$?
      check_eq "build-image.sh --verify refuses another arch" "1" "$verify_rc"
      check_contains "build-image.sh --verify names the wrong arch" "manifest arch must be" "$verify_output"
    else
      fail "build-image.sh --verify accepts a complete stand-in manifest" \
        "exit $verify_rc: $(printf '%s' "$verify_output" | tail -n 3 | tr '\n' ' ')"
    fi
    rm -f "$fixture/vmlinuz" "$fixture/initrd.img" "$fixture/disk.img" "$fixture/$MANIFEST_NAME"
    rmdir "$fixture" 2>/dev/null || true
  fi

  check_file_contains "build-image.sh pins --platform linux/arm64" \
    "--platform linux/arm64" "$BUILD_IMAGE"
  check_file_contains "build-image.sh runs in-container-build.sh" \
    "in-container-build.sh" "$BUILD_IMAGE"
  check_file_contains "build-image.sh uses --privileged" "--privileged" "$BUILD_IMAGE"
  check_file_contains "build-image.sh mounts the repo read-only at /src" ":/src:ro" "$BUILD_IMAGE"
  check_file_contains "build-image.sh mounts the output at /out" ":/out" "$BUILD_IMAGE"
  check_file_contains "build-image.sh enforces the arm64 host" "arm64-only" "$BUILD_IMAGE"
  check_file_contains "build-image.sh builds amd64 on x86_64 Linux" \
    "--platform linux/amd64" "$BUILD_IMAGE"
  check_file_contains "build-image.sh recognises podman's docker command" \
    "{{.Version.Version}}" "$BUILD_IMAGE"
  check_file_contains "build-image.sh selects native on Linux without docker" \
    "ENGINE=native" "$BUILD_IMAGE"
  # M0-1 C2: --verify checks the new dev contract.
  check_file_contains "build-image.sh verify requires dev.sudo" \
    "manifest dev.sudo must be true" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify rejects dev.toolchain" \
    "manifest dev must not contain dev.toolchain" "$BUILD_IMAGE"
  # M1-3 0.4.0: --verify checks runner/net_static and the tools section.
  check_file_contains "build-image.sh verify requires dev.runner" \
    "manifest dev.runner must be true" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires dev.net_static" \
    "manifest dev.net_static must be true" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires dev.norepo" \
    "manifest dev.norepo must be true" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires dev.egress" \
    "manifest dev.egress must be true" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires rules_version 2" \
    "manifest dev.rules_version must be 2" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires the tools section" \
    "manifest tools is not an object" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify requires tools.firmware" \
    "manifest tools.firmware is not an object" "$BUILD_IMAGE"
  check_file_contains "build-image.sh verify checks the qemu versions" \
    'for tool in ("qemu-system-x86_64", "qemu-system-aarch64", "qemu-img")' "$BUILD_IMAGE"
}

static_in_container() {
  if [ ! -f "$IN_CONTAINER" ]; then
    fail "in-container-build.sh exists" "missing $IN_CONTAINER"
    return
  fi
  pass "in-container-build.sh exists"
  check_file_contains "in-container uses the guest package list plus the desktop list" \
    '--include="$GUEST_INCLUDE,$DESKTOP_INCLUDE" trixie "$ROOTFS_DIR"' "$IN_CONTAINER"
  # 0.5.0 (design 0024): the desktop list is the one measured in S30, without
  # its measuring tools, and without a display manager.
  check_eq "in-container desktop package list is the frozen 0.5.0 one" \
    "xserver-xorg-core,xserver-xorg-input-libinput,xserver-xorg-legacy,xinit,dbus-x11,fonts-dejavu-core,xfce4-session,xfwm4,xfdesktop4,xfce4-panel,xfce4-terminal" \
    "$(sed -n 's/^DESKTOP_INCLUDE="\(.*\)"$/\1/p' "$IN_CONTAINER" | head -n 1)"
  check_eq "in-container guest package list matches the frozen v3 contract" \
    "$EXPECTED_IN_CONTAINER_INCLUDE" \
    "$(sed -n 's/^GUEST_INCLUDE="\(.*\)"$/\1/p' "$IN_CONTAINER" | head -n 1)"
  check_file_contains "in-container builds a 12G sparse disk" 'DISK_SIZE="12G"' "$IN_CONTAINER"
  check_file_contains "in-container truncates the disk image" 'truncate -s "$DISK_SIZE"' "$IN_CONTAINER"
  check_file_contains "in-container formats the ext4 image with a label" \
    'mke2fs -t ext4 -F -L "$DISK_LABEL"' "$IN_CONTAINER"
  check_file_contains "in-container populates the image from the rootfs" \
    '-d "$ROOTFS_DIR"' "$IN_CONTAINER"
  check_file_contains "in-container enables units offline" "systemctl --root" "$IN_CONTAINER"
  check_file_contains "in-container installs the agent binary" \
    "/usr/local/sbin/sysemble-vm-agent" "$IN_CONTAINER"
  check_file_contains "in-container installs the agent unit" \
    '/etc/systemd/system/$AGENT_UNIT' "$IN_CONTAINER"
  check_file_contains "in-container installs the modules-load file" \
    "/etc/modules-load.d/virtiofs.conf" "$IN_CONTAINER"
  check_file_contains "in-container installs the networkd file" \
    "/etc/systemd/network/20-wired.network" "$IN_CONTAINER"
  check_file_contains "in-container handles resolv.conf" "stub-resolv.conf" "$IN_CONTAINER"
  check_file_contains "in-container writes the manifest" "$MANIFEST_NAME" "$IN_CONTAINER"
  check_file_contains "in-container counts guest packages with chroot dpkg-query" \
    'chroot "$ROOTFS_DIR" dpkg-query -W' "$IN_CONTAINER"
  check_file_contains "in-container reads the disk back with debugfs" "debugfs" "$IN_CONTAINER"
  check_file_contains "in-container keeps the rootfs outside --out" \
    "refusing --rootfs-dir" "$IN_CONTAINER"
  check_file_contains "in-container requires root" "must run as root" "$IN_CONTAINER"
  check_file_contains "in-container rejects non-arm64 hosts" "arm64-only" "$IN_CONTAINER"
  check_file_contains "in-container installs the amd64 kernel on x86_64" \
    'GUEST_INCLUDE=${GUEST_INCLUDE/linux-image-arm64/linux-image-amd64}' "$IN_CONTAINER"

  # P2-a1 v3: env-mode install and configuration.
  check_file_contains "in-container installs the env bootstrap binary" \
    "/usr/local/sbin/sysemble-bootstrap" "$IN_CONTAINER"
  check_file_contains "in-container installs the env bootstrap unit" \
    '/etc/systemd/system/$BOOTSTRAP_UNIT' "$IN_CONTAINER"
  check_file_contains "in-container installs the ssh.service env drop-in" \
    "/etc/systemd/system/ssh.service.d/sysemble-env.conf" "$IN_CONTAINER"
  check_file_contains "in-container enables the env bootstrap" \
    '"$AGENT_UNIT" "$BOOTSTRAP_UNIT"' "$IN_CONTAINER"
  check_file_contains "in-container masks ssh.socket" \
    "mask ssh.socket" "$IN_CONTAINER"
  check_file_contains "in-container removes the SSH host keys" \
    'rm -f "$ROOTFS_DIR"/etc/ssh/ssh_host_*' "$IN_CONTAINER"
  # M0-1 C2: the slim base no longer measures or records a toolchain.
  check_file_missing "in-container no longer measures rustc" \
    'chroot "$ROOTFS_DIR" rustc --version' "$IN_CONTAINER"
  check_file_missing "in-container no longer measures cargo" \
    'chroot "$ROOTFS_DIR" cargo --version' "$IN_CONTAINER"
  check_file_contains "in-container writes the dev manifest section" \
    '"modes": ["env"]' "$IN_CONTAINER"
  check_file_contains "in-container writes the dev cmdline token" \
    '"cmdline": "sysemble.mode=env"' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.bootstrap_unit" \
    '"bootstrap_unit": "sysemble-bootstrap.service"' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.repo_tag" \
    '"repo_tag": "sysemble-repo"' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.control_tag" \
    '"control_tag": "sysemble-control"' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.ssh port/user" \
    '"ssh": {"port": 22, "user": "dev"}' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.sudo=true" \
    '"sudo": True' "$IN_CONTAINER"
  check_file_missing "in-container writes no dev.toolchain" \
    '"toolchain":' "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires the bootstrap to be enabled" \
    '$BOOTSTRAP_UNIT is enabled' "$IN_CONTAINER"
  check_file_contains "in-container diskcheck rejects ssh_host_* keys" \
    "ships no ssh_host_* keys" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires sshd" \
    "/usr/sbin/sshd is missing" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires git" \
    "/usr/bin/git is missing" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires sudo" \
    "/usr/bin/sudo is missing" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires visudo" \
    "/usr/sbin/visudo is missing" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck rejects the compiler toolchain" \
    "must not be in \$OUT/disk.img (M0-1 slim base)" "$IN_CONTAINER"
  check_file_contains "in-container diskcheck requires the login profile" \
    "/etc/profile.d/\$WORKDIR_PROFILE is missing" "$IN_CONTAINER"

  # M1-3 0.4.0: QEMU, firmware, disk tooling and the two new dev capabilities.
  check_file_contains "in-container disables apt Recommends" \
    'Apt::Install-Recommends "false"' "$IN_CONTAINER"
  check_file_contains "in-container installs qemu-system-x86" \
    "qemu-system-x86" "$IN_CONTAINER"
  check_file_contains "in-container installs qemu-system-arm" \
    "qemu-system-arm" "$IN_CONTAINER"
  check_file_contains "in-container installs qemu-utils" \
    "qemu-utils" "$IN_CONTAINER"
  check_file_contains "in-container installs ovmf" "ovmf" "$IN_CONTAINER"
  check_file_contains "in-container installs qemu-efi-aarch64" \
    "qemu-efi-aarch64" "$IN_CONTAINER"
  check_file_contains "in-container installs the filesystem tools" \
    "dosfstools,mtools,xfsprogs,btrfs-progs,squashfs-tools,erofs-utils" "$IN_CONTAINER"
  check_file_contains "in-container installs the partition tools" \
    "gdisk,parted,fdisk,kpartx" "$IN_CONTAINER"
  check_file_contains "in-container installs nftables/socat/ping" \
    "nftables,iputils-ping,iputils-arping,socat" "$IN_CONTAINER"
  check_file_contains "in-container resolves the UEFI firmware paths" \
    "resolve_firmware" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks qemu-system-x86_64" \
    "/usr/bin/qemu-system-x86_64" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks qemu-system-aarch64" \
    "/usr/bin/qemu-system-aarch64" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks qemu-img/qemu-nbd" \
    "/usr/bin/qemu-img" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks qemu-nbd" \
    "/usr/bin/qemu-nbd" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks nft" "/usr/sbin/nft" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks socat" "/usr/bin/socat" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks the UEFI firmware files" \
    "UEFI firmware file" "$IN_CONTAINER"
  check_file_contains "in-container rejects QEMU frontend packages and display managers" \
    "no qemu-system-gui/SDL packages and no display manager" "$IN_CONTAINER"
  check_file_contains "in-container installs the desktop unit" \
    '/etc/systemd/system/$DESKTOP_UNIT' "$IN_CONTAINER"
  check_file_contains "in-container enables the desktop unit" \
    '"$AGENT_UNIT" "$BOOTSTRAP_UNIT" "$DESKTOP_UNIT"' "$IN_CONTAINER"
  check_file_contains "in-container installs the desktop starter" \
    '/usr/local/sbin/$DESKTOP_SCRIPT' "$IN_CONTAINER"
  check_file_contains "in-container installs the desktop session script" \
    '/usr/local/bin/$DESKTOP_SESSION' "$IN_CONTAINER"
  check_file_contains "in-container installs Xwrapper.config" \
    "/etc/X11/Xwrapper.config" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks the desktop unit's display condition" \
    "runs only with sysemble.display=1, never in a runner" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks that no display module loads unconditionally" \
    "no display or input module in modules-load.d" "$IN_CONTAINER"
  check_file_contains "in-container writes dev.display" '"display": True' "$IN_CONTAINER"
  check_file_contains "build-image.sh verify requires dev.display" \
    "manifest dev.display must be true" "$BUILD_IMAGE"
  check_file_contains "in-container writes tools.qemu-system-x86_64" \
    '"qemu-system-x86_64": qemu_x86_version' "$IN_CONTAINER"
  check_file_contains "in-container writes tools.qemu-system-aarch64" \
    '"qemu-system-aarch64": qemu_arm_version' "$IN_CONTAINER"
  check_file_contains "in-container writes tools.qemu-img" \
    '"qemu-img": qemu_img_version' "$IN_CONTAINER"
  check_file_contains "in-container writes tools.firmware.x86_64" \
    '"x86_64": {' "$IN_CONTAINER"
  check_file_contains "in-container writes tools.firmware.aarch64" \
    '"aarch64": {' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.runner=true" \
    '"runner": True' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.net_static=true" \
    '"net_static": True' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.norepo=true" \
    '"norepo": True' "$IN_CONTAINER"
  check_file_contains "in-container installs iputils-arping" \
    "iputils-arping" "$IN_CONTAINER"
  check_file_contains "in-container diskchecks arping" \
    "/usr/bin/arping" "$IN_CONTAINER"
  check_file_contains "in-container writes dev.egress=true" \
    '"egress": True' "$IN_CONTAINER"
  check_file_contains "in-container writes dev.rules_version=2" \
    '"rules_version": 2' "$IN_CONTAINER"
}

static_docs_and_ci() {
  if [ -f "$README" ]; then
    pass "README.md exists"
  else
    fail "README.md exists" "missing $README"
  fi
  check_file_contains "README.md documents arm64-only" "arm64-only" "$README"
  check_file_contains "README.md documents the 12 GiB sparse disk" "12 GiB" "$README"
  check_file_contains "README.md documents the engine-in-VM mode" "engine-in-vm" "$README"
  check_file_contains "README.md documents --verify" "--verify" "$README"
  check_file_contains "README.md documents --engine" "--engine" "$README"
  check_file_contains "README.md documents the v3 env mode" "env mode" "$README"
  check_file_contains "README.md documents the env bootstrap" "sysemble-bootstrap" "$README"
  check_file_contains "README.md documents the dev manifest section" '"dev"' "$README"
  check_file_contains "README.md documents dev.sudo" '"sudo": true' "$README"
  check_file_contains "README.md documents the login profile" "sysemble-workdir.sh" "$README"
  check_file_contains "README.md documents --smoke" "--smoke" "$README"
  # M1-3 0.4.0: tools, static net and runner mode.
  check_file_contains "README.md documents version 0.5.0" "0.5.0" "$README"
  check_file_contains "README.md documents the tools manifest section" '"tools"' "$README"
  check_file_contains "README.md documents qemu-system-x86_64" \
    "qemu-system-x86_64" "$README"
  check_file_contains "README.md documents dev.runner" '"runner": true' "$README"
  check_file_contains "README.md documents dev.net_static" '"net_static": true' "$README"
  check_file_contains "README.md documents the net control file" "net" "$README"
  check_file_contains "README.md documents sysemble.runner=1" \
    "sysemble.runner=1" "$README"
  check_file_contains "README.md documents sysemble.norepo=1" \
    "sysemble.norepo=1" "$README"
  check_file_contains "README.md documents dev.norepo" '"norepo": true' "$README"
  check_file_contains "README.md documents dev.egress" '"egress": true' "$README"
  check_file_contains "README.md documents dev.rules_version" '"rules_version": 2' "$README"
  check_file_contains "README.md documents sysemble.egress=off" \
    "sysemble.egress=off" "$README"
  check_file_contains "README.md documents the gratuitous ARP broadcast" \
    "gratuitous ARP" "$README"

  if [ -f "$GUEST_README" ]; then
    pass "guest README.md exists"
  else
    fail "guest README.md exists" "missing $GUEST_README"
  fi
  check_file_contains "guest README documents the job protocol" "job.sh" "$GUEST_README"
  check_file_contains "guest README documents minimal-build.sh" "minimal-build.sh" "$GUEST_README"
  check_file_contains "guest README documents engine-build.sh" "engine-build.sh" "$GUEST_README"
  check_file_contains "guest README documents the env bootstrap" "sysemble-bootstrap" "$GUEST_README"
  check_file_contains "guest README documents uid_gid" "uid_gid" "$GUEST_README"
  check_file_contains "guest README documents the ready marker" "ready" "$GUEST_README"
  check_file_contains "guest README documents the control virtiofs tag" "sysemble-control" "$GUEST_README"
  check_file_contains "guest README documents the login directory" "sysemble-workdir.sh" "$GUEST_README"
  check_file_contains "guest README documents the sudoers drop-in" "90-sysemble" "$GUEST_README"
  check_file_contains "guest README documents PerSourcePenalties" \
    "PerSourcePenalties no" "$GUEST_README"
  # M1-3 0.4.0: static net, runner mode and the tool set.
  check_file_contains "guest README documents the net control file" \
    "address=" "$GUEST_README"
  check_file_contains "guest README documents the static .network file" \
    "10-sysemble-static.network" "$GUEST_README"
  check_file_contains "guest README documents sysemble.runner=1" \
    "sysemble.runner=1" "$GUEST_README"
  check_file_contains "guest README documents the nftables rule" \
    "nftables" "$GUEST_README"
  check_file_contains "guest README documents qemu-system-x86_64" \
    "qemu-system-x86_64" "$GUEST_README"
  check_file_contains "guest README documents sysemble.egress=off" \
    "sysemble.egress=off" "$GUEST_README"
  check_file_contains "guest README documents the runner host-only rule" \
    "host:22" "$GUEST_README"
  check_file_contains "guest README documents the ARP broadcast" \
    "gratuitous ARP" "$GUEST_README"
  check_file_contains "guest README documents arping" "arping" "$GUEST_README"

  if [ ! -f "$CI_SNIPPET" ]; then
    fail "ci-snippet.yml exists" "missing $CI_SNIPPET"
    return
  fi
  pass "ci-snippet.yml exists"
  check_file_contains "ci-snippet defines vm-image" "vm-image:" "$CI_SNIPPET"
  check_file_contains "ci-snippet uses the arm64 runner" \
    "runs-on: ubuntu-24.04-arm" "$CI_SNIPPET"
  check_file_contains "ci-snippet sets a 45 minute timeout" "timeout-minutes: 45" "$CI_SNIPPET"
  check_file_contains "ci-snippet uploads the manifest" "engine/vm/image/build/sysemble-vm.json" "$CI_SNIPPET"
  check_file_contains "ci-snippet uploads the kernel" "engine/vm/image/build/vmlinuz" "$CI_SNIPPET"
  check_file_contains "ci-snippet uploads the initrd" "engine/vm/image/build/initrd.img" "$CI_SNIPPET"
  check_file_missing "ci-snippet never uploads the 12 GiB disk.img" "disk.img" "$CI_SNIPPET"
}

static_smoke_script() {
  if [ ! -f "$SMOKE_SCRIPT" ]; then
    fail "bootstrap_smoke.sh exists" "missing $SMOKE_SCRIPT"
    return
  fi
  pass "bootstrap_smoke.sh exists"
  check_file_contains "smoke uses debian:trixie" "debian:trixie" "$SMOKE_SCRIPT"
  check_file_contains "smoke runs the bootstrap" "sysemble-bootstrap" "$SMOKE_SCRIPT"
  check_file_contains "smoke skips the virtiofs mounts" "SYSEMBLE_BOOTSTRAP_SKIP_MOUNT" "$SMOKE_SCRIPT"
  check_file_contains "smoke skips systemctl" "SYSEMBLE_BOOTSTRAP_SKIP_SYSTEMCTL" "$SMOKE_SCRIPT"
  check_file_contains "smoke uses the 501:20:dev identity" "501:20:dev" "$SMOKE_SCRIPT"
  check_file_contains "smoke asserts the dev uid" "id -u dev" "$SMOKE_SCRIPT"
  check_file_contains "smoke asserts ready" "ready" "$SMOKE_SCRIPT"
  check_file_contains "smoke asserts idempotency" "idempotent" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers the uid conflict" "already used by user" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers 0:0:root" "0:0:root" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers the malformed uid_gid" "abc" "$SMOKE_SCRIPT"
  check_file_contains "smoke logs in over SSH" "ssh -i" "$SMOKE_SCRIPT"
  # M0-1 C3.1/C3.3 and C4.
  check_file_contains "smoke asserts the sudoers drop-in" "90-sysemble" "$SMOKE_SCRIPT"
  check_file_contains "smoke asserts NOPASSWD sudo" "NOPASSWD:ALL" "$SMOKE_SCRIPT"
  check_file_contains "smoke runs sudo -n as the user" "sudo -n true" "$SMOKE_SCRIPT"
  check_file_contains "smoke simulates a visudo failure" "fakebin" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the uid/gid conflict sentence" \
    "delete this environment's cloned disk and run env up again" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the C4 login directory" "bash -lic pwd" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks that CARGO_TARGET_DIR is gone" \
    "CARGO_TARGET_DIR" "$SMOKE_SCRIPT"
  # M0-1b: the smoke asserts the config line, the effective sshd -T value and
  # the 20-connection no-auth burst followed by a key login.
  check_file_contains "smoke asserts PerSourcePenalties no" \
    "PerSourcePenalties no" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the effective persourcepenalties value" \
    "persourcepenalties no" "$SMOKE_SCRIPT"
  check_file_contains "smoke runs the no-auth connection burst" \
    "/dev/tcp/" "$SMOKE_SCRIPT"
  check_file_contains "smoke reports SMOKE-PASS" "SMOKE-PASS" "$SMOKE_SCRIPT"
  check_file_contains "smoke reports SMOKE-FAIL" "SMOKE-FAIL" "$SMOKE_SCRIPT"
  # M1-3: static net (K6) and runner mode (K9).
  check_file_contains "smoke installs nftables" "nftables" "$SMOKE_SCRIPT"
  check_file_contains "smoke writes the net control file" \
    '$CONTROL/net' "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the static .network file" \
    "10-sysemble-static.network" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the static ip.txt" \
    "ip.txt is the static address" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks invalid net files" "run_invalid_net" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the gateway subnet rule" \
    "gateway outside the subnet" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the runner nft ruleset" \
    "runner ruleset passes nft -c -f" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the runner drop rule" \
    "counter drop" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers sysemble.norepo=1" \
    "sysemble.norepo=1" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks norepo skips the repo" \
    "norepo without a repo share" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks norepo loads no outbound rule" \
    "norepo loaded no outbound rule" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks norepo leaves /work unmounted" \
    "norepo leaves /work as a plain directory" "$SMOKE_SCRIPT"
  check_file_contains "smoke installs iputils-arping" "iputils-arping" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers egress=off" "scenario 17" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers egress=off+norepo" "scenario 18" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers unknown host gateway strict rules" \
    "unknown host" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers nft load failure" \
    "failing nft exits non-zero" "$SMOKE_SCRIPT"
  check_file_contains "smoke covers nft -f load failure" \
    "failing nft -f exits non-zero" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks the static-address broadcast" \
    "static net broadcasts the configured address" "$SMOKE_SCRIPT"
  check_file_contains "smoke checks no repo share in runner mode" \
    "runner without a repo share does not wait" "$SMOKE_SCRIPT"
  check_file_contains "smoke uses the control-mount skip hook" \
    "SKIP_CONTROL_MOUNT" "$SMOKE_SCRIPT"
}

# ---------------------------------------------------------------------------
# Artifact checks (--docker / built image directory)
# ---------------------------------------------------------------------------

require_python() {
  command -v python3 >/dev/null 2>&1 ||
    { fail "python3 is available for artifact checks" "python3 not found on PATH"; return 1; }
  return 0
}

artifact_files() {
  if [ ! -d "$BUILD_DIR" ]; then
    fail "image directory exists" "missing $BUILD_DIR; run: bash engine/vm/image/build-image.sh --out $BUILD_DIR"
    return 1
  fi
  pass "image directory exists ($BUILD_DIR)"

  local file=""
  local missing=0
  for file in disk.img vmlinuz initrd.img "$MANIFEST_NAME"; do
    if [ -f "$BUILD_DIR/$file" ]; then
      pass "$file exists"
    else
      fail "$file exists" "missing $BUILD_DIR/$file"
      missing=1
    fi
  done
  [ "$missing" -eq 0 ] || return 1
  return 0
}

artifact_verify() {
  local output=""
  local rc=0
  output=$("$BUILD_IMAGE" --verify "$BUILD_DIR" 2>&1)
  rc=$?
  if [ "$rc" -eq 0 ]; then
    pass "build-image.sh --verify $BUILD_DIR exits 0"
  else
    fail "build-image.sh --verify $BUILD_DIR exits 0" "$output"
    return
  fi
  printf '%s\n' "$output" | sed 's/^/      /'
  check_contains "verify reports a valid manifest" "manifest valid" "$output"
}

# Emits key<TAB>value lines; a malformed manifest becomes parse_error.
manifest_fields() {
  python3 - "$MANIFEST" <<'PY'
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


def emit(key, value):
    if value is None:
        value = ""
    print("%s\t%s" % (key, value))


kernel = manifest.get("kernel") if isinstance(manifest.get("kernel"), dict) else {}
initrd = manifest.get("initrd") if isinstance(manifest.get("initrd"), dict) else {}
disk = manifest.get("disk") if isinstance(manifest.get("disk"), dict) else {}
guest = manifest.get("guest") if isinstance(manifest.get("guest"), dict) else {}
engine = manifest.get("engine") if isinstance(manifest.get("engine"), dict) else {}
dev = manifest.get("dev") if isinstance(manifest.get("dev"), dict) else {}
dev_ssh = dev.get("ssh") if isinstance(dev.get("ssh"), dict) else {}
tools = manifest.get("tools") if isinstance(manifest.get("tools"), dict) else {}
firmware = tools.get("firmware") if isinstance(tools.get("firmware"), dict) else {}
fw_x86 = firmware.get("x86_64") if isinstance(firmware.get("x86_64"), dict) else {}
fw_arm = firmware.get("aarch64") if isinstance(firmware.get("aarch64"), dict) else {}
dev_modes = dev.get("modes")
if isinstance(dev_modes, list):
    dev_modes = ",".join(str(item) for item in dev_modes)

emit("schema", manifest.get("schema"))
emit("name", manifest.get("name"))
emit("version", manifest.get("version"))
emit("ref", manifest.get("ref"))
emit("arch", manifest.get("arch"))
emit("kernel_path", kernel.get("path"))
emit("kernel_release", kernel.get("release"))
emit("kernel_sha256", kernel.get("sha256"))
emit("initrd_path", initrd.get("path"))
emit("initrd_sha256", initrd.get("sha256"))
emit("disk_path", disk.get("path"))
emit("disk_sha256", disk.get("sha256"))
emit("disk_size_bytes", disk.get("size_bytes"))
emit("agent_unit", guest.get("agent_unit"))
emit("minimal_build", guest.get("minimal_build"))
emit("engine_build", guest.get("engine_build"))
emit("build_mode", guest.get("build_mode"))
emit("engine_image", engine.get("image"))
emit("engine_archive", engine.get("archive"))
emit("dev_modes", dev_modes)
emit("dev_cmdline", dev.get("cmdline"))
emit("dev_bootstrap_unit", dev.get("bootstrap_unit"))
emit("dev_repo_tag", dev.get("repo_tag"))
emit("dev_control_tag", dev.get("control_tag"))
emit("dev_ssh_port", dev_ssh.get("port"))
emit("dev_ssh_user", dev_ssh.get("user"))
emit("dev_sudo", "true" if dev.get("sudo") is True else "false")
emit("dev_has_toolchain", "true" if "toolchain" in dev else "false")
emit("dev_runner", "true" if dev.get("runner") is True else "false")
emit("dev_net_static", "true" if dev.get("net_static") is True else "false")
emit("dev_norepo", "true" if dev.get("norepo") is True else "false")
emit("dev_egress", "true" if dev.get("egress") is True else "false")
emit("dev_rules_version", dev.get("rules_version"))
emit("dev_display", "true" if dev.get("display") is True else "false")
emit("tool_qemu_system_x86_64", tools.get("qemu-system-x86_64"))
emit("tool_qemu_system_aarch64", tools.get("qemu-system-aarch64"))
emit("tool_qemu_img", tools.get("qemu-img"))
emit("firmware_x86_code", fw_x86.get("code"))
emit("firmware_x86_vars", fw_x86.get("vars"))
emit("firmware_arm_code", fw_arm.get("code"))
emit("firmware_arm_vars", fw_arm.get("vars"))
emit("packages", manifest.get("packages"))
emit("mmdebstrap", manifest.get("mmdebstrap"))
emit("created", manifest.get("created"))
PY
}

artifact_manifest() {
  if [ ! -f "$MANIFEST" ]; then
    fail "manifest exists" "missing $MANIFEST"
    return
  fi
  pass "manifest exists"

  local fields=""
  fields=$(manifest_fields)
  local schema="" name="" version="" m_ref="" arch=""
  local kernel_path="" kernel_release="" kernel_sha256=""
  local initrd_path="" initrd_sha256=""
  local disk_path="" disk_sha256="" disk_size_bytes=""
  local agent_unit="" minimal_build="" packages="" mmdebstrap="" created=""
  local engine_build="" build_mode="" engine_image="" engine_archive=""
  local dev_modes="" dev_cmdline="" dev_bootstrap_unit="" dev_repo_tag=""
  local dev_control_tag="" dev_ssh_port="" dev_ssh_user=""
  local dev_sudo="" dev_has_toolchain="" dev_runner="" dev_net_static=""
  local dev_norepo="" dev_egress="" dev_rules_version="" dev_display=""
  local tool_qemu_x86="" tool_qemu_arm="" tool_qemu_img=""
  local firmware_x86_code="" firmware_x86_vars=""
  local firmware_arm_code="" firmware_arm_vars=""
  local key="" value="" parse_error=""
  while IFS=$'\t' read -r key value; do
    case "$key" in
      schema) schema=$value ;;
      name) name=$value ;;
      version) version=$value ;;
      ref) m_ref=$value ;;
      arch) arch=$value ;;
      kernel_path) kernel_path=$value ;;
      kernel_release) kernel_release=$value ;;
      kernel_sha256) kernel_sha256=$value ;;
      initrd_path) initrd_path=$value ;;
      initrd_sha256) initrd_sha256=$value ;;
      disk_path) disk_path=$value ;;
      disk_sha256) disk_sha256=$value ;;
      disk_size_bytes) disk_size_bytes=$value ;;
      agent_unit) agent_unit=$value ;;
      minimal_build) minimal_build=$value ;;
      engine_build) engine_build=$value ;;
      build_mode) build_mode=$value ;;
      engine_image) engine_image=$value ;;
      engine_archive) engine_archive=$value ;;
      dev_modes) dev_modes=$value ;;
      dev_cmdline) dev_cmdline=$value ;;
      dev_bootstrap_unit) dev_bootstrap_unit=$value ;;
      dev_repo_tag) dev_repo_tag=$value ;;
      dev_control_tag) dev_control_tag=$value ;;
      dev_ssh_port) dev_ssh_port=$value ;;
      dev_ssh_user) dev_ssh_user=$value ;;
      dev_sudo) dev_sudo=$value ;;
      dev_has_toolchain) dev_has_toolchain=$value ;;
      dev_runner) dev_runner=$value ;;
      dev_net_static) dev_net_static=$value ;;
      dev_norepo) dev_norepo=$value ;;
      dev_egress) dev_egress=$value ;;
      dev_rules_version) dev_rules_version=$value ;;
      dev_display) dev_display=$value ;;
      tool_qemu_system_x86_64) tool_qemu_x86=$value ;;
      tool_qemu_system_aarch64) tool_qemu_arm=$value ;;
      tool_qemu_img) tool_qemu_img=$value ;;
      firmware_x86_code) firmware_x86_code=$value ;;
      firmware_x86_vars) firmware_x86_vars=$value ;;
      firmware_arm_code) firmware_arm_code=$value ;;
      firmware_arm_vars) firmware_arm_vars=$value ;;
      packages) packages=$value ;;
      mmdebstrap) mmdebstrap=$value ;;
      created) created=$value ;;
      parse_error) parse_error=$value ;;
    esac
  done <<EOF
$fields
EOF

  [ -z "$parse_error" ] || { fail "manifest is valid JSON" "$parse_error"; return; }
  pass "manifest is valid JSON"

  check_eq "manifest schema is 1" "1" "$schema"
  check_eq "manifest name is sysemble-vm" "sysemble-vm" "$name"
  check_eq "manifest version matches the version file" "$VERSION" "$version"
  check_eq "manifest arch is $IMAGE_ARCH" "$IMAGE_ARCH" "$arch"
  if [ -n "$kernel_release" ]; then
    pass "manifest kernel.release is non-empty ($kernel_release)"
  else
    fail "manifest kernel.release is non-empty" "empty kernel release"
  fi
  check_eq "manifest kernel.path is vmlinuz" "vmlinuz" "$kernel_path"
  check_eq "manifest initrd.path is initrd.img" "initrd.img" "$initrd_path"
  check_eq "manifest disk.path is disk.img" "disk.img" "$disk_path"
  check_eq "manifest disk.size_bytes is the 12 GiB logical size" \
    "$DISK_LOGICAL_SIZE" "$disk_size_bytes"
  check_eq "manifest guest.agent_unit is sysemble-vm-agent.service" \
    "sysemble-vm-agent.service" "$agent_unit"
  check_eq "manifest guest.minimal_build is the guest script" \
    "engine/vm/guest/minimal-build.sh" "$minimal_build"
  check_eq "manifest guest.engine_build is the engine-in-VM script" \
    "engine/vm/guest/engine-build.sh" "$engine_build"
  check_eq "manifest guest.build_mode is engine-in-vm" \
    "engine-in-vm" "$build_mode"
  check_eq "manifest engine.image is sysemble-engine:0.1.0" \
    "sysemble-engine:0.1.0" "$engine_image"
  check_eq "manifest engine.archive is engine-image.tar" \
    "engine-image.tar" "$engine_archive"

  # P2-a1 v3: the env-mode dev section.
  check_eq "manifest dev.modes is env" "env" "$dev_modes"
  check_eq "manifest dev.cmdline is sysemble.mode=env" \
    "sysemble.mode=env" "$dev_cmdline"
  check_eq "manifest dev.bootstrap_unit is sysemble-bootstrap.service" \
    "sysemble-bootstrap.service" "$dev_bootstrap_unit"
  check_eq "manifest dev.repo_tag is sysemble-repo" \
    "sysemble-repo" "$dev_repo_tag"
  check_eq "manifest dev.control_tag is sysemble-control" \
    "sysemble-control" "$dev_control_tag"
  check_eq "manifest dev.ssh.port is 22" "22" "$dev_ssh_port"
  check_eq "manifest dev.ssh.user is dev" "dev" "$dev_ssh_user"
  # M0-1 C2: dev.sudo replaces the dev.toolchain block.
  check_eq "manifest dev.sudo is true" "true" "$dev_sudo"
  check_eq "manifest has no dev.toolchain" "false" "$dev_has_toolchain"
  # M1-3 0.4.0: runner mode, static addressing, QEMU tools and firmware paths.
  check_eq "manifest dev.runner is true" "true" "$dev_runner"
  check_eq "manifest dev.net_static is true" "true" "$dev_net_static"
  check_eq "manifest dev.norepo is true" "true" "$dev_norepo"
  check_eq "manifest dev.egress is true" "true" "$dev_egress"
  check_eq "manifest dev.rules_version is 2" "2" "$dev_rules_version"
  # 0.5.0 (design 0024): the image has a desktop.
  check_eq "manifest dev.display is true" "true" "$dev_display"
  for tool_label in x86_64 aarch64 img; do
    case "$tool_label" in
      x86_64) tool_value=$tool_qemu_x86 ;;
      aarch64) tool_value=$tool_qemu_arm ;;
      img) tool_value=$tool_qemu_img ;;
    esac
    case "$tool_value" in
      [0-9]*.[0-9]*) pass "manifest tools.$tool_label is a QEMU version ($tool_value)" ;;
      *) fail "manifest tools.$tool_label is a QEMU version" "got [$tool_value]" ;;
    esac
  done
  for firmware_label in x86_code x86_vars arm_code arm_vars; do
    case "$firmware_label" in
      x86_code) firmware_value=$firmware_x86_code ;;
      x86_vars) firmware_value=$firmware_x86_vars ;;
      arm_code) firmware_value=$firmware_arm_code ;;
      arm_vars) firmware_value=$firmware_arm_vars ;;
    esac
    case "$firmware_value" in
      /usr/share/*.fd) pass "manifest firmware.$firmware_label is an absolute .fd path ($firmware_value)" ;;
      *) fail "manifest firmware.$firmware_label is an absolute .fd path" "got [$firmware_value]" ;;
    esac
  done
  if [ -n "$packages" ] && [ "$packages" -gt 0 ] 2>/dev/null; then
    pass "manifest packages is a positive integer ($packages)"
  else
    fail "manifest packages is a positive integer" "got [$packages]"
  fi
  if [ -n "$mmdebstrap" ]; then
    pass "manifest mmdebstrap is non-empty ($mmdebstrap)"
  else
    fail "manifest mmdebstrap is non-empty" "empty mmdebstrap version"
  fi
  case "$created" in
    [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]Z)
      pass "manifest created is a UTC timestamp ($created)" ;;
    *) fail "manifest created is a UTC timestamp" "got [$created]" ;;
  esac

  # Host-side stat of the disk must match the manifest.
  local actual_size=""
  actual_size=$(wc -c <"$BUILD_DIR/disk.img" | tr -d '[:space:]')
  check_eq "disk.img file size matches disk.size_bytes" "$disk_size_bytes" "$actual_size"

  # Recompute every digest once (the disk is 12 GiB, so do it in one pass set).
  local sha_output=""
  local sha_rc=0
  sha_output=$(python3 - "$BUILD_DIR" "$kernel_sha256" "$initrd_sha256" "$disk_sha256" <<'PY'
import hashlib
import os
import sys

directory, expected_kernel, expected_initrd, expected_disk = sys.argv[1:5]


def digest(path):
    value = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


for name, expected in (("vmlinuz", expected_kernel),
                       ("initrd.img", expected_initrd),
                       ("disk.img", expected_disk)):
    actual = digest(os.path.join(directory, name))
    print("%s %s %s" % (name, "OK" if actual == expected else "MISMATCH", actual))
    if actual != expected:
        sys.exit(1)
PY
)
  sha_rc=$?
  if [ "$sha_rc" -eq 0 ]; then
    pass "manifest sha256 matches vmlinuz, initrd.img and disk.img"
  else
    fail "manifest sha256 matches vmlinuz, initrd.img and disk.img" "$sha_output"
  fi
  printf '%s\n' "$sha_output" | sed 's/^/      /'
}

artifact_magic() {
  if [ ! -f "$BUILD_DIR/disk.img" ] || [ ! -f "$BUILD_DIR/vmlinuz" ] || [ ! -f "$BUILD_DIR/initrd.img" ]; then
    skip "binary magic checks (artifacts missing)"
    return
  fi

  local facts=""
  facts=$(python3 - "$BUILD_DIR/disk.img" "$BUILD_DIR/vmlinuz" "$BUILD_DIR/initrd.img" <<'PY'
import sys

disk_path, kernel_path, initrd_path = sys.argv[1:4]

with open(disk_path, "rb") as handle:
    handle.seek(0x438)
    disk_magic = handle.read(2).hex()
    handle.seek(0x478)
    label = handle.read(16).split(b"\x00")[0].decode("ascii", "replace")

with open(kernel_path, "rb") as handle:
    handle.seek(0x38)
    kernel_magic = handle.read(4).hex()
    handle.seek(0x202)
    bzimage_magic = handle.read(4).hex()

with open(initrd_path, "rb") as handle:
    initrd_magic = handle.read(4).hex()

print("disk_magic=%s" % disk_magic)
print("disk_label=%s" % label)
print("kernel_magic=%s" % kernel_magic)
print("bzimage_magic=%s" % bzimage_magic)
print("initrd_magic=%s" % initrd_magic)
PY
)
  local disk_magic="" disk_label="" kernel_magic="" bzimage_magic="" initrd_magic=""
  local key="" value=""
  while IFS='=' read -r key value; do
    case "$key" in
      disk_magic) disk_magic=$value ;;
      disk_label) disk_label=$value ;;
      kernel_magic) kernel_magic=$value ;;
      bzimage_magic) bzimage_magic=$value ;;
      initrd_magic) initrd_magic=$value ;;
    esac
  done <<EOF
$facts
EOF

  check_eq "disk.img has the ext4 superblock magic (0x53ef)" "53ef" "$disk_magic"
  check_eq "disk.img is labelled sysemble-engine" "sysemble-engine" "$disk_label"
  if [ "$IMAGE_ARCH" = "arm64" ]; then
    # arm64 Image magic 0x644d5241 at offset 0x38, little-endian -> "ARMd".
    check_eq "vmlinuz has the arm64 Image magic (ARMd)" "41524d64" "$kernel_magic"
  else
    # The x86 boot protocol's header magic at offset 0x202.
    check_eq "vmlinuz has the x86 boot header magic (HdrS)" "48647253" "$bzimage_magic"
  fi
  case "$initrd_magic" in
    1f8b | 28b52ffd | fd377a58 | 04224d18)
      pass "initrd.img starts with a compressed cpio stream ($initrd_magic)" ;;
    30373037)
      # Debian initramfs-tools concatenates an uncompressed newc cpio (for
      # already-compressed *.zst/*.xz members) with the compressed main cpio;
      # file(1) and the first magic only describe the first member.
      if grep -aq 'TRAILER!!!' "$BUILD_DIR/initrd.img"; then
        pass "initrd.img is a concatenated cpio image (uncompressed member first)"
      else
        fail "initrd.img is a concatenated cpio image" "no cpio trailer found"
      fi
      ;;
    *) fail "initrd.img is a compressed or concatenated cpio" "unexpected magic [$initrd_magic]" ;;
  esac

  if command -v file >/dev/null 2>&1; then
    local kernel_type=""
    kernel_type=$(file -b "$BUILD_DIR/vmlinuz" 2>/dev/null || true)
    case "$IMAGE_ARCH:$kernel_type" in
      arm64:*ARM64* | arm64:*aarch64* | arm64:*arm64* | amd64:*x86*bzImage*)
        pass "file(1) identifies the kernel as $IMAGE_ARCH ($kernel_type)" ;;
      *:) skip "file(1) kernel identification (empty output)" ;;
      *) fail "file(1) identifies the kernel as $IMAGE_ARCH" "file says [$kernel_type]" ;;
    esac
  else
    skip "file(1) kernel identification (file not installed)"
  fi
}

artifact_sparse() {
  if [ ! -f "$BUILD_DIR/disk.img" ]; then
    skip "disk.img sparse check (missing)"
    return
  fi
  local allocated_kb=""
  local logical=""
  allocated_kb=$(du -k "$BUILD_DIR/disk.img" | cut -f 1 | tr -d '[:space:]')
  logical=$(wc -c <"$BUILD_DIR/disk.img" | tr -d '[:space:]')
  case "$allocated_kb" in
    '' | *[!0-9]*) fail "disk.img is sparse" "du -k returned '$allocated_kb'"; return ;;
  esac
  if [ "$allocated_kb" -gt 0 ] && [ "$((allocated_kb * 1024))" -lt "$((logical / 2))" ]; then
    pass "disk.img is sparse (allocated $((allocated_kb / 1024)) MiB vs logical $((logical / 1048576)) MiB)"
  else
    fail "disk.img is sparse" "allocated ${allocated_kb} KiB vs logical ${logical} bytes"
  fi
}

# ---------------------------------------------------------------------------
# Guest disk probe (debugfs): local binary, else a throwaway debugfs container
# ---------------------------------------------------------------------------

# Writes a POSIX-sh probe into $1. The probe takes the ext4 image as $1 and
# prints "PRESENT <path> OK|FAIL", "ABSENT <path> OK|FAIL", "MODE <path> <mode>"
# and a few named lines.
write_disk_probe() {
  cat >"$1" <<'PROBE_EOF'
#!/bin/sh
# Guest disk probe for engine/vm/image/tests/image_test.sh.
img=$1

stat_of() { debugfs -R "stat $1" "$img" 2>/dev/null; }

if debugfs -R "ls -l /" "$img" 2>/dev/null | grep -q 'etc'; then
  echo "ROOT OK"
else
  echo "ROOT FAIL"
fi

case "$(debugfs -R "cat /usr/local/sbin/sysemble-vm-agent" "$img" 2>/dev/null)" in
  *"sysemble-vm-agent:"*) echo "AGENT OK" ;;
  *) echo "AGENT FAIL" ;;
esac

wants=$(debugfs -R "ls -l /etc/systemd/system/multi-user.target.wants" "$img" 2>/dev/null)
for unit in sysemble-vm-agent.service sysemble-bootstrap.service; do
  case "$wants" in
    *"$unit"*) echo "WANTS $unit OK" ;;
    *) echo "WANTS $unit FAIL" ;;
  esac
done

case "$(debugfs -R "cat /usr/local/sbin/sysemble-bootstrap" "$img" 2>/dev/null)" in
  *"sysemble-bootstrap:"*) echo "BOOTSTRAP OK" ;;
  *) echo "BOOTSTRAP FAIL" ;;
esac

case "$(debugfs -R "ls -l /etc/ssh" "$img" 2>/dev/null)" in
  "" | *ssh_host_*) echo "NOHOSTKEYS FAIL" ;;
  *) echo "NOHOSTKEYS OK" ;;
esac

for p in /usr/bin/git /usr/sbin/sshd /usr/bin/sudo /usr/sbin/visudo \
         /etc/profile.d/sysemble-workdir.sh \
         /usr/bin/qemu-system-x86_64 /usr/bin/qemu-system-aarch64 \
         /usr/bin/qemu-img /usr/bin/qemu-nbd /usr/sbin/mkfs.vfat \
         /usr/sbin/mkfs.xfs /usr/sbin/mkfs.btrfs /usr/bin/mkfs.erofs \
         /usr/bin/unsquashfs /usr/sbin/sgdisk /usr/sbin/parted \
         /usr/sbin/fdisk /usr/sbin/kpartx /usr/sbin/nft /usr/bin/socat \
         /usr/bin/mcopy /usr/bin/ping /usr/bin/arping; do
  if stat_of "$p" | grep -q 'Type:'; then
    echo "PRESENT $p OK"
  else
    echo "PRESENT $p FAIL"
  fi
done

for p in /usr/bin/rustc /usr/bin/cargo /usr/bin/cc /usr/bin/gcc; do
  if stat_of "$p" | grep -q 'Type:'; then
    echo "ABSENT $p FAIL"
  else
    echo "ABSENT $p OK"
  fi
done

# 0.4.0 UEFI firmware (paths are also in the manifest; the probe reads the
# guest files themselves).
for p in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd \
         /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd \
         /usr/share/AAVMF/AAVMF_VARS.fd; do
  if stat_of "$p" | grep -q 'Type:'; then
    echo "FIRMWARE $p OK"
  else
    echo "FIRMWARE $p FAIL"
  fi
done

# No QEMU GUI frontend, no SDL, no display manager (since 0.5.0 the image has
# X11 and GTK for the workspace desktop). The guest dpkg database is the source
# of truth (a binary may be missing while the library is installed).
if debugfs -R "cat /var/lib/dpkg/status" "$img" 2>/dev/null |
  grep -Eq '^Package: (qemu-system-gui|qemu-system-modules-spice|libsdl|lightdm|gdm3|sddm|xdm|slim|lxdm|nodm)'; then
  echo "NOGUI FAIL"
else
  echo "NOGUI OK"
fi

# 0.5.0 (design 0024): the workspace desktop is in the image and is switched by
# the kernel command line alone.
unit=$(debugfs -R "cat /etc/systemd/system/sysemble-desktop.service" "$img" 2>/dev/null)
case "$unit" in
  *"ConditionKernelCommandLine=sysemble.display=1"*"ConditionKernelCommandLine=!sysemble.runner=1"*)
    # A directive line, not the word in a comment.
    if printf '%s\n' "$unit" | grep -q '^[[:space:]]*Conflicts='; then
      echo "DESKTOPUNIT FAIL"
    else
      echo "DESKTOPUNIT OK"
    fi ;;
  *) echo "DESKTOPUNIT FAIL" ;;
esac
if stat_of /etc/systemd/system/multi-user.target.wants/sysemble-desktop.service | grep -q 'Type:'; then
  echo "DESKTOPENABLED OK"
else
  echo "DESKTOPENABLED FAIL"
fi
for p in /usr/local/sbin/sysemble-desktop /usr/local/bin/sysemble-desktop-session \
         /usr/lib/xorg/Xorg /usr/bin/startx /usr/bin/startxfce4 /usr/bin/xfce4-terminal \
         /etc/X11/Xwrapper.config /etc/xdg/xfce4/panel/default.xml; do
  if stat_of "$p" | grep -q 'Type:'; then
    echo "DESKTOP $p OK"
  else
    echo "DESKTOP $p FAIL"
  fi
done
modules=$(debugfs -R "cat /etc/modules" "$img" 2>/dev/null)
for f in $(debugfs -R "ls -p /etc/modules-load.d" "$img" 2>/dev/null | awk -F/ '$6 ~ /\.conf$/ {print $6}'); do
  modules="$modules
$(debugfs -R "cat /etc/modules-load.d/$f" "$img" 2>/dev/null)"
done
case "$modules" in
  *virtio_gpu* | *usbhid* | *evdev*) echo "DESKTOPMODULES FAIL" ;;
  # virtiofs is always there: seeing it proves the files were read.
  *virtiofs*) echo "DESKTOPMODULES OK" ;;
  *) echo "DESKTOPMODULES UNREAD" ;;
esac

mode=$(stat_of /etc/profile.d/sysemble-workdir.sh |
  sed -n 's/.*Mode: *\([0-7][0-7][0-7]*\).*/\1/p' | head -n 1)
echo "MODE /etc/profile.d/sysemble-workdir.sh ${mode:-missing}"

case "$(debugfs -R "cat /etc/profile.d/sysemble-workdir.sh" "$img" 2>/dev/null)" in
  *"mountpoint -q /work"*) echo "PROFILE OK" ;;
  *) echo "PROFILE FAIL" ;;
esac
PROBE_EOF
}

# Runs the probe against $BUILD_DIR/disk.img. Sets DISK_PROBE_OUTPUT and returns
# non-zero when neither a local debugfs nor Docker can provide one.
DISK_PROBE_OUTPUT=""
run_disk_probe() {
  local probe_script=""
  local output=""

  DISK_PROBE_OUTPUT=""
  probe_script=$(mktemp "${TMPDIR:-/tmp}/sysemble-disk-probe.XXXXXX") || return 1
  write_disk_probe "$probe_script"

  if command -v debugfs >/dev/null 2>&1; then
    output=$(sh "$probe_script" "$BUILD_DIR/disk.img" 2>/dev/null) || output=""
  elif command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    # debian:trixie has no debugfs; e2fsprogs is one small apt install. When the
    # network is unavailable this fails and the caller falls back to the build
    # log's diskcheck lines.
    output=$(docker run --rm --platform "linux/$IMAGE_ARCH" \
      -v "$BUILD_DIR":/out:ro \
      -v "$probe_script":/probe.sh:ro \
      debian:trixie sh -c \
      'apt-get update -qq >/dev/null 2>&1 && apt-get install -y -qq e2fsprogs >/dev/null 2>&1 && sh /probe.sh /out/disk.img' \
      2>/dev/null) || output=""
  fi
  rm -f "$probe_script" 2>/dev/null || true
  DISK_PROBE_OUTPUT=$output
  [ -n "$DISK_PROBE_OUTPUT" ]
}

check_probe_line() { # label exact-line
  if printf '%s\n' "$DISK_PROBE_OUTPUT" | grep -Fxq -- "$2"; then
    pass "$1"
  else
    fail "$1" "disk probe did not report [$2]"
  fi
}

artifact_guest_install() {
  if [ ! -f "$BUILD_DIR/disk.img" ]; then
    skip "guest install checks (disk.img missing)"
    return
  fi

  if run_disk_probe; then
    pass "debugfs inspected the built disk.img"
    check_probe_line "disk.img root directory is readable" "ROOT OK"
    check_probe_line "debugfs finds the guest agent in disk.img" "AGENT OK"
    check_probe_line "debugfs confirms sysemble-vm-agent.service is enabled" \
      "WANTS sysemble-vm-agent.service OK"
    check_probe_line "debugfs confirms sysemble-bootstrap.service is enabled" \
      "WANTS sysemble-bootstrap.service OK"
    check_probe_line "debugfs finds the env bootstrap in disk.img" "BOOTSTRAP OK"
    check_probe_line "debugfs confirms disk.img ships no SSH host keys" "NOHOSTKEYS OK"
    # M0-1 C2: present/absent guest tools, straight from the built disk.
    check_probe_line "disk.img has git" "PRESENT /usr/bin/git OK"
    check_probe_line "disk.img has sshd" "PRESENT /usr/sbin/sshd OK"
    check_probe_line "disk.img has sudo" "PRESENT /usr/bin/sudo OK"
    check_probe_line "disk.img has visudo" "PRESENT /usr/sbin/visudo OK"
    check_probe_line "disk.img has no rustc" "ABSENT /usr/bin/rustc OK"
    check_probe_line "disk.img has no cargo" "ABSENT /usr/bin/cargo OK"
    check_probe_line "disk.img has no cc" "ABSENT /usr/bin/cc OK"
    check_probe_line "disk.img has no gcc" "ABSENT /usr/bin/gcc OK"
    # M1-3 0.4.0: QEMU, UEFI, filesystem/partition/network tools.
    for tool in /usr/bin/qemu-system-x86_64 /usr/bin/qemu-system-aarch64 \
                /usr/bin/qemu-img /usr/bin/qemu-nbd /usr/sbin/mkfs.vfat \
                /usr/sbin/mkfs.xfs /usr/sbin/mkfs.btrfs /usr/bin/mkfs.erofs \
                /usr/bin/unsquashfs /usr/sbin/sgdisk /usr/sbin/parted \
                /usr/sbin/fdisk /usr/sbin/kpartx /usr/sbin/nft /usr/bin/socat \
                /usr/bin/mcopy /usr/bin/ping /usr/bin/arping; do
      check_probe_line "disk.img has $tool" "PRESENT $tool OK"
    done
    for firmware in /usr/share/OVMF/OVMF_CODE_4M.fd \
                    /usr/share/OVMF/OVMF_VARS_4M.fd \
                    /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd \
                    /usr/share/AAVMF/AAVMF_VARS.fd; do
      check_probe_line "disk.img has UEFI firmware $firmware" \
        "FIRMWARE $firmware OK"
    done
    check_probe_line "disk.img has no QEMU GUI/SDL packages and no display manager" "NOGUI OK"
    check_probe_line "disk.img desktop unit is switched by sysemble.display=1 and never runs in a runner" "DESKTOPUNIT OK"
    check_probe_line "disk.img desktop unit is enabled" "DESKTOPENABLED OK"
    local desktop_file=""
    for desktop_file in /usr/local/sbin/sysemble-desktop /usr/local/bin/sysemble-desktop-session \
      /usr/lib/xorg/Xorg /usr/bin/startx /usr/bin/startxfce4 /usr/bin/xfce4-terminal \
      /etc/X11/Xwrapper.config /etc/xdg/xfce4/panel/default.xml; do
      check_probe_line "disk.img has $desktop_file" "DESKTOP $desktop_file OK"
    done
    check_probe_line "disk.img loads no display or input module unconditionally" "DESKTOPMODULES OK"
    # M0-1 C4: the login profile is installed 0644 and cd's to /work.
    check_probe_line "disk.img has /etc/profile.d/sysemble-workdir.sh" \
      "PRESENT /etc/profile.d/sysemble-workdir.sh OK"
    check_probe_line "the login profile is mode 0644" \
      "MODE /etc/profile.d/sysemble-workdir.sh 0644"
    check_probe_line "the login profile cd's to /work when it is a mount point" \
      "PROFILE OK"
    return
  fi

  # No local debugfs (macOS) and no usable Docker: use the diskcheck lines that
  # in-container-build.sh records while reading the finished disk back.
  if [ -f "$BUILD_DIR/build-image.log" ] &&
    [ "$(grep -c 'vm-image: diskcheck: OK' "$BUILD_DIR/build-image.log" 2>/dev/null | tr -d '[:space:]')" -ge 10 ]; then
    pass "build log records the debugfs guest checks (no local debugfs or Docker)"
    skip "direct debugfs disk probe (debugfs not available)"
  else
    skip "guest install checks (no debugfs and no diskcheck lines)"
  fi
}

artifact_build_log() {
  if [ -f "$BUILD_DIR/build-image.log" ]; then
    pass "build-image.log exists"
  else
    fail "build-image.log exists" "missing $BUILD_DIR/build-image.log"
    return
  fi
  check_file_contains "build log records VM-IMAGE: complete" "VM-IMAGE: complete" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the guest diskcheck lines" "diskcheck: OK" "$BUILD_DIR/build-image.log"
  # P2-a1 v3 diskchecks.
  check_file_contains "build log records the bootstrap diskcheck" \
    "sysemble-bootstrap.service is enabled" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the no-host-keys diskcheck" \
    "ships no ssh_host_* keys" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the sshd diskcheck" \
    "/usr/sbin/sshd" "$BUILD_DIR/build-image.log"
  # M0-1 diskchecks: git/sshd/sudo/visudo in, rustc/cargo/cc/gcc out, profile in.
  check_file_contains "build log records the git diskcheck" \
    "/usr/bin/git" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the sudo diskcheck" \
    "/usr/bin/sudo" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the visudo diskcheck" \
    "/usr/sbin/visudo" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the absent rustc diskcheck" \
    "/usr/bin/rustc is not installed" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the absent cargo diskcheck" \
    "/usr/bin/cargo is not installed" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the absent cc diskcheck" \
    "/usr/bin/cc is not installed" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the absent gcc diskcheck" \
    "/usr/bin/gcc is not installed" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the login-profile diskcheck" \
    "/etc/profile.d/sysemble-workdir.sh" "$BUILD_DIR/build-image.log"
  # M1-3 0.4.0 diskchecks.
  check_file_contains "build log records the qemu-system-x86_64 diskcheck" \
    "/usr/bin/qemu-system-x86_64 (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the qemu-system-aarch64 diskcheck" \
    "/usr/bin/qemu-system-aarch64 (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the qemu-img/qemu-nbd diskchecks" \
    "/usr/bin/qemu-nbd (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the mkfs.vfat diskcheck" \
    "/usr/sbin/mkfs.vfat (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the nft diskcheck" \
    "/usr/sbin/nft (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the UEFI firmware diskchecks" \
    "(UEFI firmware)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the no-GUI diskcheck" \
    "no qemu-system-gui/SDL packages and no display manager" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the desktop unit diskcheck" \
    "sysemble-desktop.service runs only with sysemble.display=1, never in a runner" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the modules-load diskcheck" \
    "no display or input module in modules-load.d" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records dev.display" \
    "dev.display=true" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the arping diskcheck" \
    "/usr/bin/arping (M1-3 tool set)" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records dev.egress" \
    "dev.egress=true" "$BUILD_DIR/build-image.log"
  check_file_contains "build log records the tools manifest section" \
    "tools.qemu-system-x86_64=" "$BUILD_DIR/build-image.log"
}

run_artifact_checks() {
  printf -- '----------------------------------------------------------------\n'
  if ! require_python; then
    return
  fi
  if ! artifact_files; then
    return
  fi
  artifact_verify
  artifact_manifest
  artifact_magic
  artifact_sparse
  artifact_guest_install
  artifact_build_log
}

# ---------------------------------------------------------------------------
# Container smoke (--smoke): tests/bootstrap_smoke.sh
# ---------------------------------------------------------------------------

run_smoke_checks() {
  printf -- '----------------------------------------------------------------\n'
  if [ ! -f "$SMOKE_SCRIPT" ]; then
    fail "bootstrap_smoke.sh exists" "missing $SMOKE_SCRIPT"
    return
  fi
  if ! command -v docker >/dev/null 2>&1; then
    fail "docker is available for the bootstrap smoke test" \
      "docker CLI not found on PATH"
    return
  fi
  if ! docker info >/dev/null 2>&1; then
    fail "docker daemon is reachable for the bootstrap smoke test" \
      "start Docker Desktop and retry"
    return
  fi
  local output=""
  local rc=0
  output=$("$SMOKE_SCRIPT" 2>&1)
  rc=$?
  printf '%s\n' "$output"
  if [ "$rc" -eq 0 ]; then
    pass "bootstrap_smoke.sh exits 0"
  else
    fail "bootstrap_smoke.sh exits 0" "see the smoke output above"
  fi
  local smoke_passes=""
  smoke_passes=$(printf '%s\n' "$output" | grep -c 'SMOKE-PASS' 2>/dev/null || true)
  if [ "${smoke_passes:-0}" -ge 10 ] 2>/dev/null; then
    pass "bootstrap_smoke.sh reported $smoke_passes assertions"
  else
    fail "bootstrap_smoke.sh reported at least 10 assertions" "got ${smoke_passes:-0}"
  fi
  if printf '%s\n' "$output" | grep -q 'SMOKE-FAIL'; then
    fail "bootstrap_smoke.sh reported no SMOKE-FAIL lines"
  else
    pass "bootstrap_smoke.sh reported no SMOKE-FAIL lines"
  fi
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

parse_args "$@"

printf 'VM image tests (build dir: %s)\n' "$BUILD_DIR"
printf -- '----------------------------------------------------------------\n'

static_version
static_scripts
static_guest_unit
static_bootstrap_unit
static_desktop
static_guest_config
static_workdir_profile
static_guest_agent
static_env_bootstrap
static_minimal_build
static_engine_build
static_build_cli
static_in_container
static_docs_and_ci
static_smoke_script

if [ "$DOCKER_MODE" -eq 1 ]; then
  run_artifact_checks
else
  skip "built image checks (pass --docker to run them)"
fi

if [ "$SMOKE_MODE" -eq 1 ]; then
  run_smoke_checks
else
  skip "bootstrap container smoke test (pass --smoke to run it)"
fi

printf -- '----------------------------------------------------------------\n'
printf 'Summary: %d passed, %d failed' "$PASS_COUNT" "$FAIL_COUNT"
if [ "$SKIP_COUNT" -gt 0 ]; then
  printf ', %d skipped' "$SKIP_COUNT"
fi
printf '\n'

if [ "$FAIL_COUNT" -ne 0 ] || [ "$PASS_COUNT" -eq 0 ]; then
  exit 1
fi
exit 0
