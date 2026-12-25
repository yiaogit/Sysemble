#!/usr/bin/env bash
# Sysemble VM image build (P1-e3a) - runs as root inside Linux, arm64 or x86_64.
# The image has the architecture of the machine it is built on.
#
# Invoked by engine/vm/image/build-image.sh, either inside a privileged
# debian:trixie container (macOS via Docker Desktop, Linux via docker) or
# directly on an arm64 Linux host as root (CI: sudo). It produces the frozen
# image directory of docs/plan/P1-e3-workplan.md section 2.1:
#
#   <out>/disk.img           raw ext4, 12 GiB sparse, label sysemble-engine
#   <out>/vmlinuz            guest kernel (arm64 Image, or bzImage on amd64)
#   <out>/initrd.img         guest initramfs
#   <out>/sysemble-vm.json   manifest (schema 1; v3 adds the dev/env section)
#
# v3 (P2-a1, slimmed by M0-1) adds the env-mode guest: openssh-server, git and
# sudo, sysemble-bootstrap.service (oneshot, env mode only), the ssh.service env
# condition and no SSH host keys (they are generated on first boot). There is
# deliberately no language toolchain (no build-essential/rustc/cargo): the env
# guest is an SSH target, not a compiler box. Build mode (sysemble-vm-agent) is
# unchanged.
#
# 0.4.0 (M1-3) adds the workstation-within-the-workstation tools: QEMU for
# x86_64 and aarch64 (TCG, no GUI frontend), both UEFI firmware sets, qemu-utils
# (qemu-img/qemu-nbd), the filesystem/partition tools and nftables/socat. The
# manifest grows a `tools` section (QEMU versions + firmware paths) and the
# `dev` section advertises runner mode and static addressing. The env bootstrap
# learns the `net` control file (K6) and the `sysemble.runner=1` outbound rule
# (K9); build mode is unchanged.
#
# 0.5.0 (design 0024) adds the workspace desktop: an X server and a small
# XFCE, started by sysemble-desktop.service for the env user only when the
# kernel command line carries `sysemble.display=1` (never in a runner). The
# manifest's `dev` section says `display: true`. Without the token the image
# behaves as 0.4.1 did: no module loaded, nothing started.
#
#   in-container-build.sh --out <dir> [--ref <name>] [--rootfs-dir <dir>]
#
# Why the rootfs is NOT built under --out (important on macOS):
#   build-image.sh bind-mounts <out> into the container. On Docker Desktop for
#   Mac that bind mount is APFS, which is case-insensitive by default. Debian
#   packages contain paths that differ only by case (PAM.7.gz vs pam.7.gz); a
#   symlink whose target collapses onto its own name fails with ELOOP/EEXIST.
#   P1-e2 hit this when the builder wrote a rootfs straight into a bind-mounted
#   host directory (engine/runtime/container-entry.sh). The rootfs therefore
#   stays in the container/host's own case-sensitive filesystem and only the
#   top-level artifacts (disk.img, vmlinuz, initrd.img, manifest) cross the
#   bind mount. mke2fs -d copies the tree into the ext4 image.
#
# Requires bash 3.2+ (macOS host / Linux). No bash 4-only constructs.

set -Eeuo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)

VERSION_FILE="$SCRIPT_DIR/version"
GUEST_DIR="$REPO_ROOT/engine/vm/guest"
MANIFEST_NAME="sysemble-vm.json"
DISK_SIZE="12G"
DISK_LABEL="sysemble-engine"
# P1-e5a v2: podman + binfmt-support + file are baked in so the engine-in-VM
# guest script can load and run the amd64 engine image through Rosetta without
# an apt install at build time. The engine image itself is NOT in the disk (the
# helper shares engine-image.tar read-only at /engine).
#
# P2-a1 v3: openssh-server and git give the env-mode guest sshd and a VCS
# client; sudo (M0-1) gives the env user passwordless sudo through the
# bootstrap's /etc/sudoers.d/90-sysemble. The v3-preview toolchain packages
# (build-essential, rustc, cargo) are deliberately gone: M0-1 C2 forbids any
# language toolchain in the base image. iproute2 (ip/ss), procps (pgrep) and
# util-linux (mountpoint) are already in the frozen list above.
#
# 0.4.0 (M1-3): the guest is also a test-workstation. QEMU (x86_64 + aarch64,
# TCG only, no GUI) and both UEFI firmware sets let it boot foreign systems;
# qemu-utils gives qemu-img/qemu-nbd; the mkfs/partition tools let it read and
# build disk images. `seabios` is a hard dependency of qemu-system-x86, so it
# is not listed explicitly; mmdebstrap runs with Recommends disabled (the
# explicit aptopt pins it), which keeps qemu-system-gui, X11/GTK/SDL and the
# OpenGL/sPICE modules out of the image. `python3-minimal` is not added here:
# it was already pulled in by the pre-existing mmdebstrap dependency in 0.3.0
# and build mode continues to need mmdebstrap (M1-3 report notes this).
# 0.5.0 (design 0024): the workspace can have a desktop. The X server with the
# kernel's own display driver (no 3D), the input driver, the wrapper that lets
# a service start it, and a small XFCE: session, window manager, desktop,
# panel, terminal. Recommends stay disabled, so nothing else comes along; no
# display manager. The list is the one measured in S30
# (docs/experiments/2026-12-11-s30-desktop-image.md) without its measuring
# tools. Nothing of it runs unless the kernel command line carries
# `sysemble.display=1` (sysemble-desktop.service).
DESKTOP_INCLUDE="xserver-xorg-core,xserver-xorg-input-libinput,xserver-xorg-legacy,xinit,dbus-x11,fonts-dejavu-core,xfce4-session,xfwm4,xfdesktop4,xfce4-panel,xfce4-terminal"
GUEST_INCLUDE="systemd-sysv,systemd,udev,kmod,initramfs-tools,linux-image-arm64,systemd-resolved,ca-certificates,mmdebstrap,debian-archive-keyring,curl,jq,rsync,procps,iproute2,netbase,util-linux,bash,coreutils,tar,gzip,zstd,e2fsprogs,podman,binfmt-support,file,openssh-server,git,sudo,qemu-system-x86,qemu-system-arm,qemu-utils,ovmf,qemu-efi-aarch64,dosfstools,mtools,xfsprogs,btrfs-progs,squashfs-tools,erofs-utils,gdisk,parted,fdisk,kpartx,nftables,iputils-ping,iputils-arping,socat"
# Debian's name of the guest architecture; resolve_arch() sets it, and on amd64
# swaps the kernel package. Every other package is the same on both.
GUEST_ARCH=""
AGENT_UNIT="sysemble-vm-agent.service"
BOOTSTRAP_UNIT="sysemble-bootstrap.service"
BOOTSTRAP_SCRIPT="sysemble-bootstrap"
DESKTOP_UNIT="sysemble-desktop.service"
DESKTOP_SCRIPT="sysemble-desktop"
DESKTOP_SESSION="sysemble-desktop-session"
SSH_SERVICE_DROPIN="ssh-service-sysemble.conf"
WORKDIR_PROFILE="sysemble-workdir.sh"

# 0.4.0 (M1-3) UEFI firmware shipped by ovmf and qemu-efi-aarch64. The paths are
# resolved against the rootfs (first existing candidate wins) and recorded in
# the manifest; resolve_firmware() fails the build when none exists.
FIRMWARE_X86_CODE=""
FIRMWARE_X86_VARS=""
FIRMWARE_ARM_CODE=""
FIRMWARE_ARM_VARS=""

OUT=""
REF=""
ROOTFS_DIR="/build/rootfs"
VERSION=""
BUILD_START_SECONDS=$SECONDS

log() {
  printf 'vm-image: %s\n' "$*"
}


die() {
  printf 'vm-image: error: %s\n' "$*" >&2
  exit 1
}

usage_error() {
  printf 'vm-image: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

on_err() {
  printf 'vm-image: error: unexpected command failure (status %s) at line %s: %s\n' \
    "$1" "$2" "$3" >&2
  exit 1
}
trap 'on_err "$?" "$LINENO" "$BASH_COMMAND"' ERR

usage() {
  cat <<EOF
Usage: engine/vm/image/in-container-build.sh --out <dir> [options]

Runs as root in Linux (inside the build container or on the host itself)
and writes the VM image plus its manifest.

Options:
  --out <dir>          output directory (default: /out; mounted at <out> on the
                       host by build-image.sh)
  --ref <name>         label recorded in the manifest (default:
                       sysemble-vm:<version>)
  --rootfs-dir <dir>   case-sensitive working directory for the mmdebstrap
                       rootfs (default: /build/rootfs). It must NOT be inside
                       --out: APFS bind mounts on macOS are case-insensitive and
                       break Debian rootfs extraction.
  -h, --help           show this help and exit 0

Environment:
  SOURCE_DATE_EPOCH    optional UTC epoch recorded as "created"

Exit codes: 0 success, 1 build failure, 2 usage error.
EOF
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --out)
        [ "$#" -ge 2 ] || usage_error "--out requires a value"
        OUT=$2
        shift 2
        ;;
      --ref)
        [ "$#" -ge 2 ] || usage_error "--ref requires a value"
        REF=$2
        shift 2
        ;;
      --rootfs-dir)
        [ "$#" -ge 2 ] || usage_error "--rootfs-dir requires a value"
        ROOTFS_DIR=$2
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

load_version() {
  [ -f "$VERSION_FILE" ] || die "version file not found: $VERSION_FILE"
  VERSION=$(tr -d '[:space:]' <"$VERSION_FILE")
  [ -n "$VERSION" ] || die "version file is empty: $VERSION_FILE"
}

validate() {
  load_version

  [ -n "$OUT" ] || OUT=/out
  [ -n "$REF" ] || REF="sysemble-vm:$VERSION"

  case "$OUT" in
    /*) ;;
    *) usage_error "--out must be an absolute path, got '$OUT'" ;;
  esac
  case "$ROOTFS_DIR" in
    /*) ;;
    *) usage_error "--rootfs-dir must be an absolute path, got '$ROOTFS_DIR'" ;;
  esac

  OUT=$(cd "$OUT" 2>/dev/null && pwd -P) ||
    die "output directory not found: $OUT (build-image.sh creates it and bind-mounts it)"
  [ -w "$OUT" ] || die "output directory is not writable: $OUT"

  case "$ROOTFS_DIR" in
    "$OUT" | "$OUT"/*)
      usage_error "refusing --rootfs-dir '$ROOTFS_DIR': it is inside --out, which is a case-insensitive APFS bind mount on macOS; keep the rootfs in the case-sensitive filesystem"
      ;;
  esac

  [ -f "$GUEST_DIR/sysemble-vm-agent" ] ||
    die "guest agent not found: $GUEST_DIR/sysemble-vm-agent"
  [ -f "$GUEST_DIR/$AGENT_UNIT" ] ||
    die "guest unit not found: $GUEST_DIR/$AGENT_UNIT"
  [ -f "$GUEST_DIR/$BOOTSTRAP_SCRIPT" ] ||
    die "env bootstrap not found: $GUEST_DIR/$BOOTSTRAP_SCRIPT"
  [ -f "$GUEST_DIR/$BOOTSTRAP_UNIT" ] ||
    die "env bootstrap unit not found: $GUEST_DIR/$BOOTSTRAP_UNIT"
  [ -f "$GUEST_DIR/$SSH_SERVICE_DROPIN" ] ||
    die "ssh.service drop-in not found: $GUEST_DIR/$SSH_SERVICE_DROPIN"
  [ -f "$GUEST_DIR/$WORKDIR_PROFILE" ] ||
    die "login workdir profile not found: $GUEST_DIR/$WORKDIR_PROFILE"
  [ -f "$GUEST_DIR/virtiofs.conf" ] ||
    die "modules-load drop-in not found: $GUEST_DIR/virtiofs.conf"
  [ -f "$GUEST_DIR/20-wired.network" ] ||
    die "network config not found: $GUEST_DIR/20-wired.network"

  case "$REF" in
    *[[:space:]]*) usage_error "--ref must not contain whitespace: '$REF'" ;;
    -*) usage_error "--ref must not start with '-': '$REF'" ;;
  esac
}

require_root() {
  [ "$(id -u)" -eq 0 ] ||
    die "must run as root (build-image.sh --engine native uses sudo; docker needs --privileged)"
}

resolve_arch() {
  local machine=""
  machine=$(uname -m)
  case "$machine" in
    aarch64 | arm64) GUEST_ARCH=arm64 ;;
    x86_64)
      # build-image.sh lets this through on x86_64 Linux hosts only.
      GUEST_ARCH=amd64
      GUEST_INCLUDE=${GUEST_INCLUDE/linux-image-arm64/linux-image-amd64}
      ;;
    *) die "the VM image is arm64-only on Apple Silicon and amd64 on x86_64 Linux; this machine reports '$machine'" ;;
  esac
  log "guest architecture: $GUEST_ARCH"
}

# pick_rootfs_file <candidate>... -- first candidate that exists in the rootfs.
pick_rootfs_file() {
  local candidate=""
  for candidate in "$@"; do
    if [ -f "$ROOTFS_DIR$candidate" ]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

# Resolve the four UEFI firmware files against the built rootfs. Debian trixie
# ships OVMF_CODE_4M.fd/OVMF_VARS_4M.fd and AAVMF_CODE.no-secboot.fd/
# AAVMF_VARS.fd; the older 2 MiB OVMF names and the qemu-efi-aarch64 paths are
# kept as fallbacks so the build keeps working if the packaging moves again.
resolve_firmware() {
  FIRMWARE_X86_CODE=$(pick_rootfs_file \
    /usr/share/OVMF/OVMF_CODE_4M.fd \
    /usr/share/OVMF/OVMF_CODE.fd \
    /usr/share/ovmf/OVMF.fd) ||
    die "x86_64 UEFI firmware not found in the rootfs (ovmf is missing)"
  FIRMWARE_X86_VARS=$(pick_rootfs_file \
    /usr/share/OVMF/OVMF_VARS_4M.fd \
    /usr/share/OVMF/OVMF_VARS.fd) ||
    die "x86_64 UEFI variable store not found in the rootfs (ovmf is missing)"
  FIRMWARE_ARM_CODE=$(pick_rootfs_file \
    /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd \
    /usr/share/AAVMF/AAVMF_CODE.fd \
    /usr/share/qemu-efi-aarch64/QEMU_EFI.fd) ||
    die "aarch64 UEFI firmware not found in the rootfs (qemu-efi-aarch64 is missing)"
  FIRMWARE_ARM_VARS=$(pick_rootfs_file \
    /usr/share/AAVMF/AAVMF_VARS.fd \
    /usr/share/qemu-efi-aarch64/QEMU_VARS.fd) ||
    die "aarch64 UEFI variable store not found in the rootfs (qemu-efi-aarch64 is missing)"
  log "firmware: x86_64=$FIRMWARE_X86_CODE + $FIRMWARE_X86_VARS"
  log "firmware: aarch64=$FIRMWARE_ARM_CODE + $FIRMWARE_ARM_VARS"
}

install_build_deps() {
  export DEBIAN_FRONTEND=noninteractive
  log "installing build dependencies (mmdebstrap, e2fsprogs, systemd for systemctl --root)"
  if ! apt-get update; then
    die "apt-get update failed in the build environment (network required)"
  fi
  if ! apt-get install -y --no-install-recommends \
    ca-certificates \
    coreutils \
    debian-archive-keyring \
    e2fsprogs \
    file \
    gzip \
    mmdebstrap \
    python3 \
    systemd \
    tar \
    util-linux; then
    die "apt-get install failed in the build environment (network required)"
  fi
  # Only clean the apt lists in the disposable container. A native build runs
  # this as root on the host, where deleting /var/lib/apt/lists would slow down
  # the user's next apt call. The native path already installs packages, which
  # is why the README recommends an ephemeral runner/host for it.
  if [ -f /.dockerenv ]; then
    rm -rf /var/lib/apt/lists/*
  fi
}

prepare_rootfs() {
  log "stage 1/5: mmdebstrap --variant=minbase --include=<guest list + desktop list> trixie $ROOTFS_DIR"
  rm -rf "$ROOTFS_DIR" || die "cannot clear $ROOTFS_DIR"
  mkdir -p "$ROOTFS_DIR" || die "cannot create $ROOTFS_DIR"
  # mmdebstrap does not install Recommends by default; pin it explicitly so a
  # future default change cannot drag in qemu-system-gui/X11/GTK/SDL (0.4.0)
  # or reintroduce python3-minimal through a new recommendation.
  if ! mmdebstrap --variant=minbase \
    --aptopt='Apt::Install-Recommends "false"' \
    --include="$GUEST_INCLUDE,$DESKTOP_INCLUDE" trixie "$ROOTFS_DIR"; then
    die "mmdebstrap failed to build the trixie $GUEST_ARCH rootfs"
  fi
  [ -f "$ROOTFS_DIR/etc/os-release" ] ||
    die "mmdebstrap reported success but $ROOTFS_DIR/etc/os-release is missing"
}

copy_guest_files() {
  log "stage 2/5: installing the guest agent, env bootstrap, desktop, units, modules-load, network and login-profile files"
  install -D -m 0755 "$GUEST_DIR/sysemble-vm-agent" \
    "$ROOTFS_DIR/usr/local/sbin/sysemble-vm-agent" ||
    die "cannot install the guest agent"
  install -D -m 0644 "$GUEST_DIR/$AGENT_UNIT" \
    "$ROOTFS_DIR/etc/systemd/system/$AGENT_UNIT" ||
    die "cannot install $AGENT_UNIT"
  install -D -m 0755 "$GUEST_DIR/$BOOTSTRAP_SCRIPT" \
    "$ROOTFS_DIR/usr/local/sbin/$BOOTSTRAP_SCRIPT" ||
    die "cannot install the env bootstrap"
  install -D -m 0644 "$GUEST_DIR/$BOOTSTRAP_UNIT" \
    "$ROOTFS_DIR/etc/systemd/system/$BOOTSTRAP_UNIT" ||
    die "cannot install $BOOTSTRAP_UNIT"
  install -D -m 0644 "$GUEST_DIR/$SSH_SERVICE_DROPIN" \
    "$ROOTFS_DIR/etc/systemd/system/ssh.service.d/sysemble-env.conf" ||
    die "cannot install the ssh.service drop-in"
  install -D -m 0644 "$GUEST_DIR/$WORKDIR_PROFILE" \
    "$ROOTFS_DIR/etc/profile.d/$WORKDIR_PROFILE" ||
    die "cannot install /etc/profile.d/$WORKDIR_PROFILE"
  install -D -m 0644 "$GUEST_DIR/virtiofs.conf" \
    "$ROOTFS_DIR/etc/modules-load.d/virtiofs.conf" ||
    die "cannot install the virtiofs modules-load drop-in"
  install -D -m 0644 "$GUEST_DIR/20-wired.network" \
    "$ROOTFS_DIR/etc/systemd/network/20-wired.network" ||
    die "cannot install 20-wired.network"
  # 0.5.0 (design 0024): the workspace desktop.
  install -D -m 0644 "$GUEST_DIR/$DESKTOP_UNIT" \
    "$ROOTFS_DIR/etc/systemd/system/$DESKTOP_UNIT" ||
    die "cannot install $DESKTOP_UNIT"
  install -D -m 0755 "$GUEST_DIR/$DESKTOP_SCRIPT" \
    "$ROOTFS_DIR/usr/local/sbin/$DESKTOP_SCRIPT" ||
    die "cannot install the desktop starter"
  install -D -m 0755 "$GUEST_DIR/$DESKTOP_SESSION" \
    "$ROOTFS_DIR/usr/local/bin/$DESKTOP_SESSION" ||
    die "cannot install the desktop session script"
  install -D -m 0644 "$GUEST_DIR/Xwrapper.config" \
    "$ROOTFS_DIR/etc/X11/Xwrapper.config" ||
    die "cannot install /etc/X11/Xwrapper.config"
}

configure_guest() {
  log "stage 3/5: enabling units and configuring DNS/hostname"
  if ! systemctl --root="$ROOTFS_DIR" enable \
    "$AGENT_UNIT" "$BOOTSTRAP_UNIT" "$DESKTOP_UNIT" systemd-networkd.service systemd-resolved.service; then
    die "systemctl --root could not enable the guest units"
  fi
  # Optional but very useful when debugging boot from the virtio console: a
  # login prompt on hvc0. It does not affect the job protocol.
  systemctl --root="$ROOTFS_DIR" enable serial-getty@hvc0.service ||
    die "systemctl --root could not enable serial-getty@hvc0.service"

  # P2-a1 v3: sshd must not start in build mode and must not be socket
  # activated in env mode (the bootstrap starts ssh.service itself after the
  # config and host keys exist). Masking ssh.socket makes that deterministic;
  # ssh.service is not enabled, only the bootstrap starts it in env mode.
  systemctl --root="$ROOTFS_DIR" mask ssh.socket ||
    die "systemctl --root could not mask ssh.socket"
  systemctl --root="$ROOTFS_DIR" disable ssh.service >/dev/null 2>&1 || true

  # The image must not ship SSH host keys: every clone would otherwise share
  # the same host key. openssh-server's postinst may have generated them, so
  # delete them explicitly; sysemble-bootstrap runs `ssh-keygen -A` on first
  # boot and the generated keys stay on the clone's disk.
  rm -f "$ROOTFS_DIR"/etc/ssh/ssh_host_* ||
    die "cannot remove the pre-generated SSH host keys"

  # systemd-resolved owns DNS at boot; DHCP from systemd-networkd feeds it.
  # Keep a copy of whatever mmdebstrap left behind and point resolv.conf at the
  # resolved stub. FallbackDNS covers a DHCP server that hands out no DNS.
  local resolv="$ROOTFS_DIR/etc/resolv.conf"
  if [ -f "$resolv" ] && [ ! -L "$resolv" ]; then
    cp -a "$resolv" "$ROOTFS_DIR/etc/resolv.conf.sysemble-backup" ||
      die "cannot back up the rootfs resolv.conf"
  fi
  rm -f "$resolv" || die "cannot replace $resolv"
  ln -s ../run/systemd/resolve/stub-resolv.conf "$resolv" ||
    die "cannot symlink $resolv to the resolved stub"

  mkdir -p "$ROOTFS_DIR/etc/systemd/resolved.conf.d" ||
    die "cannot create resolved.conf.d"
  cat >"$ROOTFS_DIR/etc/systemd/resolved.conf.d/10-sysemble-fallback.conf" <<'EOF'
# Sysemble engine VM: DHCP DNS first, public resolver as fallback.
[Resolve]
FallbackDNS=1.1.1.1
EOF

  printf 'sysemble-vm\n' >"$ROOTFS_DIR/etc/hostname" ||
    die "cannot write /etc/hostname"

  # A pre-set machine-id keeps systemd-firstboot from asking questions on the
  # serial console during first boot.
  if [ ! -s "$ROOTFS_DIR/etc/machine-id" ]; then
    od -An -N16 -tx1 /dev/urandom | tr -d ' \n' >"$ROOTFS_DIR/etc/machine-id" ||
      die "cannot create /etc/machine-id"
  fi
}

build_disk() {
  log "stage 4/5: creating sparse $DISK_SIZE ext4 $OUT/disk.img (label $DISK_LABEL)"
  rm -f "$OUT/disk.img" || die "cannot remove the previous $OUT/disk.img"
  truncate -s "$DISK_SIZE" "$OUT/disk.img" || die "cannot create $OUT/disk.img"
  if ! mke2fs -t ext4 -F -L "$DISK_LABEL" -d "$ROOTFS_DIR" "$OUT/disk.img"; then
    die "mke2fs could not populate $OUT/disk.img from $ROOTFS_DIR"
  fi
}

disk_cat() {
  debugfs -R "cat $1" "$OUT/disk.img" 2>/dev/null
}

disk_stat() {
  debugfs -R "stat $1" "$OUT/disk.img" 2>/dev/null
}

disk_ls() {
  debugfs -R "ls -l $1" "$OUT/disk.img" 2>/dev/null
}

# True when <path> does not exist in the image (debugfs prints nothing for a
# missing inode: the lookup error goes to stderr and is discarded).
disk_absent() {
  local value=""
  value=$(disk_stat "$1") || true
  [ -z "$value" ]
}

# True when <path> exists as a regular file or a symlink. Symlinks are accepted
# because Debian installs some of the 0.4.0 tools through an alias
# (e.g. /usr/sbin/mkfs.vfat).
disk_present() {
  local value=""
  value=$(disk_stat "$1") || true
  case "$value" in
    *"Type:"*) return 0 ;;
    *) return 1 ;;
  esac
}

# Read the image back through ext4 so the manifest describes a disk that really
# contains the guest files (mmdebstrap/systemctl errors are caught here).
verify_disk() {
  local value=""

  # /etc/os-release is a symlink on Debian; debugfs cat does not follow it, so
  # read the regular /etc/debian_version instead.
  value=$(disk_cat /etc/debian_version) || true
  case "$value" in
    13*) log "diskcheck: OK /etc/debian_version is Debian trixie ($value)" ;;
    *) die "diskcheck failed: /etc/debian_version does not look like Debian trixie" ;;
  esac

  value=$(disk_cat /usr/local/sbin/sysemble-vm-agent) || true
  case "$value" in
    *"sysemble-vm-agent:"*) log "diskcheck: OK /usr/local/sbin/sysemble-vm-agent" ;;
    *) die "diskcheck failed: the guest agent is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat "/etc/systemd/system/multi-user.target.wants/$AGENT_UNIT") || true
  case "$value" in
    *"$AGENT_UNIT"*) log "diskcheck: OK $AGENT_UNIT is enabled" ;;
    *) die "diskcheck failed: $AGENT_UNIT is not enabled in $OUT/disk.img" ;;
  esac

  # v2 guest tools: the engine-in-VM path needs podman, update-binfmts and
  # file before it can load/run the amd64 engine image.
  value=$(disk_stat /usr/bin/podman) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/bin/podman (podman is preinstalled)" ;;
    *) die "diskcheck failed: podman is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat /usr/sbin/update-binfmts) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/sbin/update-binfmts (binfmt-support is preinstalled)" ;;
    *) die "diskcheck failed: binfmt-support (update-binfmts) is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat /usr/bin/file) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/bin/file (file is preinstalled)" ;;
    *) die "diskcheck failed: file is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_cat /etc/systemd/network/20-wired.network) || true
  case "$value" in
    *"DHCP=yes"*) log "diskcheck: OK /etc/systemd/network/20-wired.network" ;;
    *) die "diskcheck failed: 20-wired.network is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_cat /etc/modules-load.d/virtiofs.conf) || true
  case "$value" in
    *"virtiofs"*) log "diskcheck: OK /etc/modules-load.d/virtiofs.conf" ;;
    *) die "diskcheck failed: virtiofs.conf is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat /etc/resolv.conf) || true
  case "$value" in
    *"stub-resolv.conf"*) log "diskcheck: OK /etc/resolv.conf points at the resolved stub" ;;
    *) die "diskcheck failed: /etc/resolv.conf is not the resolved stub symlink" ;;
  esac

  # ---- P2-a1 v3: env mode (bootstrap + sshd + env user) --------------------
  value=$(disk_cat /usr/local/sbin/sysemble-bootstrap) || true
  case "$value" in
    *"sysemble-bootstrap:"*) log "diskcheck: OK /usr/local/sbin/sysemble-bootstrap" ;;
    *) die "diskcheck failed: the env bootstrap is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat "/etc/systemd/system/multi-user.target.wants/$BOOTSTRAP_UNIT") || true
  case "$value" in
    *"$BOOTSTRAP_UNIT"*) log "diskcheck: OK $BOOTSTRAP_UNIT is enabled" ;;
    *) die "diskcheck failed: $BOOTSTRAP_UNIT is not enabled in $OUT/disk.img" ;;
  esac

  value=$(disk_cat "/etc/systemd/system/$BOOTSTRAP_UNIT") || true
  case "$value" in
    *"ConditionKernelCommandLine=sysemble.mode=env"*)
      log "diskcheck: OK $BOOTSTRAP_UNIT runs only with sysemble.mode=env" ;;
    *) die "diskcheck failed: $BOOTSTRAP_UNIT is missing ConditionKernelCommandLine=sysemble.mode=env" ;;
  esac

  value=$(disk_cat "/etc/systemd/system/$AGENT_UNIT") || true
  case "$value" in
    *"ConditionKernelCommandLine=!sysemble.mode=env"*)
      log "diskcheck: OK $AGENT_UNIT is skipped in env mode" ;;
    *) die "diskcheck failed: $AGENT_UNIT is missing ConditionKernelCommandLine=!sysemble.mode=env" ;;
  esac

  value=$(disk_cat /etc/systemd/system/ssh.service.d/sysemble-env.conf) || true
  case "$value" in
    *"ConditionKernelCommandLine=sysemble.mode=env"*)
      log "diskcheck: OK ssh.service starts only in env mode" ;;
    *) die "diskcheck failed: the ssh.service env condition drop-in is missing" ;;
  esac

  # v3 must ship no SSH host keys (every clone would share the same key).
  value=$(disk_ls /etc/ssh) || true
  case "$value" in
    "")
      die "diskcheck failed: cannot list /etc/ssh in $OUT/disk.img" ;;
    *ssh_host_*)
      die "diskcheck failed: /etc/ssh contains ssh_host_* host keys (they must be generated on first boot)" ;;
    *) log "diskcheck: OK /etc/ssh ships no ssh_host_* keys" ;;
  esac

  value=$(disk_stat /usr/sbin/sshd) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/sbin/sshd (openssh-server is preinstalled)" ;;
    *) die "diskcheck failed: /usr/sbin/sshd is missing from $OUT/disk.img" ;;
  esac

  # ---- M0-1: slim env base (git/sshd/sudo in, no compiler toolchain) -------
  value=$(disk_stat /usr/bin/git) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/bin/git (git is preinstalled)" ;;
    *) die "diskcheck failed: /usr/bin/git is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat /usr/bin/sudo) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/bin/sudo (sudo is preinstalled)" ;;
    *) die "diskcheck failed: /usr/bin/sudo is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat /usr/sbin/visudo) || true
  case "$value" in
    *"Type: regular"*) log "diskcheck: OK /usr/sbin/visudo (sudo is preinstalled)" ;;
    *) die "diskcheck failed: /usr/sbin/visudo is missing from $OUT/disk.img" ;;
  esac

  # The contract removes the language toolchain from the base image: no rustc,
  # cargo or C compiler may sneak back in through a dependency.
  local tool=""
  for tool in rustc cargo cc gcc; do
    if disk_absent "/usr/bin/$tool"; then
      log "diskcheck: OK /usr/bin/$tool is not installed"
    else
      die "diskcheck failed: /usr/bin/$tool must not be in $OUT/disk.img (M0-1 slim base)"
    fi
  done

  # ---- M0-1 C4: interactive login directory --------------------------------
  value=$(disk_cat "/etc/profile.d/$WORKDIR_PROFILE") || true
  case "$value" in
    *"mountpoint -q /work"*)
      log "diskcheck: OK /etc/profile.d/$WORKDIR_PROFILE" ;;
    *) die "diskcheck failed: /etc/profile.d/$WORKDIR_PROFILE is missing from $OUT/disk.img" ;;
  esac

  value=$(disk_stat "/etc/profile.d/$WORKDIR_PROFILE") || true
  case "$value" in
    *"Mode:"*"0644"*) log "diskcheck: OK /etc/profile.d/$WORKDIR_PROFILE is 0644" ;;
    *) die "diskcheck failed: /etc/profile.d/$WORKDIR_PROFILE is not mode 0644" ;;
  esac

  # ---- 0.4.0 (M1-3): QEMU, UEFI firmware and disk tooling ------------------
  local tool_path=""
  for tool_path in \
    /usr/bin/qemu-system-x86_64 \
    /usr/bin/qemu-system-aarch64 \
    /usr/bin/qemu-img \
    /usr/bin/qemu-nbd \
    /usr/sbin/mkfs.vfat \
    /usr/sbin/mkfs.xfs \
    /usr/sbin/mkfs.btrfs \
    /usr/bin/mkfs.erofs \
    /usr/bin/unsquashfs \
    /usr/sbin/sgdisk \
    /usr/sbin/parted \
    /usr/sbin/fdisk \
    /usr/sbin/kpartx \
    /usr/sbin/nft \
    /usr/bin/socat \
    /usr/bin/mcopy \
    /usr/bin/ping \
    /usr/bin/arping; do
    if disk_present "$tool_path"; then
      log "diskcheck: OK $tool_path (M1-3 tool set)"
    else
      die "diskcheck failed: $tool_path is missing from $OUT/disk.img (M1-3 tool set)"
    fi
  done

  local firmware_path=""
  for firmware_path in "$FIRMWARE_X86_CODE" "$FIRMWARE_X86_VARS" "$FIRMWARE_ARM_CODE" "$FIRMWARE_ARM_VARS"; do
    if disk_present "$firmware_path"; then
      log "diskcheck: OK $firmware_path (UEFI firmware)"
    else
      die "diskcheck failed: UEFI firmware file $firmware_path is missing from $OUT/disk.img"
    fi
  done

  # No graphical QEMU frontend may come in through Recommends (mmdebstrap
  # runs with Recommends disabled). Since 0.5.0 the image has X11 and GTK for
  # the workspace desktop, so the check names what must still stay out: the
  # emulator's own windows, SDL, and a display manager. Inspect the guest dpkg
  # database, not just the binaries.
  local gui_packages=""
  gui_packages=$(chroot "$ROOTFS_DIR" dpkg-query -W -f='${Package}\n' 2>/dev/null |
    grep -E '^(qemu-system-gui|qemu-system-modules-spice|libsdl|lightdm|gdm3|sddm|xdm|slim|lxdm|nodm)' || true)
  if [ -n "$gui_packages" ]; then
    die "diskcheck failed: a graphical QEMU frontend or a display manager leaked into the image: $(printf '%s' "$gui_packages" | tr '\n' ' ')"
  fi
  log "diskcheck: OK no qemu-system-gui/SDL packages and no display manager"

  # ---- 0.5.0 (design 0024): the workspace desktop ---------------------------
  value=$(disk_cat "/etc/systemd/system/$DESKTOP_UNIT") || true
  case "$value" in
    *"ConditionKernelCommandLine=sysemble.display=1"*) ;;
    *) die "diskcheck failed: $DESKTOP_UNIT is missing ConditionKernelCommandLine=sysemble.display=1" ;;
  esac
  case "$value" in
    *"ConditionKernelCommandLine=!sysemble.runner=1"*) ;;
    *) die "diskcheck failed: $DESKTOP_UNIT is missing ConditionKernelCommandLine=!sysemble.runner=1" ;;
  esac
  # A directive line, not the word in a comment.
  if printf '%s\n' "$value" | grep -q '^[[:space:]]*Conflicts='; then
    die "diskcheck failed: $DESKTOP_UNIT must not carry Conflicts= (it would act without the display token)"
  fi
  log "diskcheck: OK $DESKTOP_UNIT runs only with sysemble.display=1, never in a runner"

  value=$(disk_stat "/etc/systemd/system/multi-user.target.wants/$DESKTOP_UNIT") || true
  case "$value" in
    *"$DESKTOP_UNIT"*) log "diskcheck: OK $DESKTOP_UNIT is enabled" ;;
    *) die "diskcheck failed: $DESKTOP_UNIT is not enabled in $OUT/disk.img" ;;
  esac

  value=$(disk_cat "/usr/local/sbin/$DESKTOP_SCRIPT") || true
  case "$value" in
    *"sysemble-desktop:"*) log "diskcheck: OK /usr/local/sbin/$DESKTOP_SCRIPT" ;;
    *) die "diskcheck failed: the desktop starter is missing from $OUT/disk.img" ;;
  esac
  value=$(disk_cat "/usr/local/bin/$DESKTOP_SESSION") || true
  case "$value" in
    *"startxfce4"*) log "diskcheck: OK /usr/local/bin/$DESKTOP_SESSION" ;;
    *) die "diskcheck failed: the desktop session script is missing from $OUT/disk.img" ;;
  esac
  value=$(disk_cat /etc/X11/Xwrapper.config) || true
  case "$value" in
    *"allowed_users=anybody"*) log "diskcheck: OK /etc/X11/Xwrapper.config lets a service start the X server" ;;
    *) die "diskcheck failed: /etc/X11/Xwrapper.config is not the one from the guest directory" ;;
  esac

  local desktop_path=""
  for desktop_path in /usr/lib/xorg/Xorg /usr/bin/startx /usr/bin/startxfce4 \
    /usr/bin/xfce4-session /usr/bin/xfwm4 /usr/bin/xfdesktop /usr/bin/xfce4-panel \
    /usr/bin/xfce4-terminal /usr/bin/setpriv /etc/xdg/xfce4/panel/default.xml; do
    if disk_present "$desktop_path"; then
      log "diskcheck: OK $desktop_path"
    else
      die "diskcheck failed: $desktop_path is missing from $OUT/disk.img"
    fi
  done

  # Nothing of the desktop may load or start on a boot without the token: no
  # display or input module in the unconditional list.
  value=$(chroot "$ROOTFS_DIR" sh -c 'cat /etc/modules-load.d/*.conf /etc/modules 2>/dev/null' || true)
  case "$value" in
    *virtio_gpu* | *usbhid* | *evdev*)
      die "diskcheck failed: a display or input module is loaded unconditionally (modules-load.d)" ;;
    *) log "diskcheck: OK no display or input module in modules-load.d" ;;
  esac
}

export_kernel() {
  local kernel_path=""
  local initrd_path=""
  local release=""
  local kernel_type=""
  local initrd_type=""
  local initrd_size=""

  log "stage 5/5: exporting the guest kernel and initramfs"
  if ! kernel_path=$(ls -1 "$ROOTFS_DIR"/boot/vmlinuz-* 2>/dev/null | sort -V | tail -n 1); then
    kernel_path=""
  fi
  [ -n "$kernel_path" ] ||
    die "no /boot/vmlinuz-* in the rootfs: linux-image-$GUEST_ARCH is missing or the kernel postinst failed"

  release=${kernel_path##*/vmlinuz-}
  [ -n "$release" ] || die "cannot derive the kernel release from '$kernel_path'"
  initrd_path="$ROOTFS_DIR/boot/initrd.img-$release"

  if [ ! -f "$initrd_path" ]; then
    log "initramfs for $release is missing; running update-initramfs in the rootfs"
    chroot "$ROOTFS_DIR" update-initramfs -c -k "$release" ||
      die "update-initramfs failed and no initramfs exists for $release"
  fi
  [ -f "$initrd_path" ] || die "no initramfs found for kernel $release"

  cp -f "$kernel_path" "$OUT/vmlinuz" || die "cannot copy $kernel_path"
  cp -f "$initrd_path" "$OUT/initrd.img" || die "cannot copy $initrd_path"
  # Readable by whoever checks the artifacts afterwards (a native build runs
  # under sudo and is verified as another user), whatever mode the files had
  # in the guest's /boot.
  chmod 0644 "$OUT/vmlinuz" "$OUT/initrd.img" || die "cannot make the exported kernel and initramfs readable"

  kernel_type=$(file -b "$OUT/vmlinuz" || true)
  case "$GUEST_ARCH:$kernel_type" in
    arm64:*ARM64* | arm64:*aarch64*) log "kernel: $release ($kernel_type)" ;;
    amd64:*x86*bzImage*) log "kernel: $release ($kernel_type)" ;;
    *) die "the guest kernel is not a kernel image for $GUEST_ARCH (file: $kernel_type)" ;;
  esac

  initrd_type=$(file -b "$OUT/initrd.img" || true)
  initrd_size=$(stat -c %s "$OUT/initrd.img" || true)
  [ -n "$initrd_size" ] && [ "$initrd_size" -gt 1048576 ] ||
    die "initrd.img is suspiciously small (${initrd_size:-0} bytes)"
  case "$initrd_type" in
    *gzip* | *Zstandard* | *XZ* | *LZ4*)
      log "initrd: $initrd_type, $initrd_size bytes"
      ;;
    *cpio*)
      # Debian initramfs-tools concatenates an uncompressed newc cpio (for
      # already-compressed *.zst/*.xz members) with the compressed main cpio;
      # file(1) only describes the first member. The cpio trailer proves the
      # first member is complete and the kernel's initramfs unpacker handles
      # the concatenation.
      if grep -aq 'TRAILER!!!' "$OUT/initrd.img"; then
        log "initrd: concatenated cpio image ($initrd_type, $initrd_size bytes)"
      else
        die "the guest initramfs has no cpio trailer (file: $initrd_type)"
      fi
      ;;
    *)
      die "the guest initramfs is not a recognised cpio image (file: $initrd_type)"
      ;;
  esac

  KERNEL_RELEASE=$release
}

# artifact_sha256 <name> -- the sha256 of $OUT/<name>, read back through the
# output directory so the manifest describes what the caller will find there.
# On Docker Desktop the output directory is a bind mount shared with the host;
# a read of a file that was just rewritten has been seen to fail there once
# with "Permission denied" (0.5.0 build, 2026-12-12) although the reads just
# before it succeeded. The read is tried three times; every failure is logged
# with what the file looks like at that moment, so a cause can be found.
artifact_sha256() {
  local name=$1
  local attempt=1
  local digest=""
  while [ "$attempt" -le 3 ]; do
    if digest=$(sha256sum "$OUT/$name" 2>/dev/null | cut -d ' ' -f 1) && [ "${#digest}" -eq 64 ]; then
      printf '%s\n' "$digest"
      return 0
    fi
    log "sha256sum $OUT/$name failed (attempt $attempt of 3): $(ls -ln "$OUT/$name" 2>&1) as $(id -u):$(id -g)" >&2
    attempt=$((attempt + 1))
    sleep 2
  done
  return 1
}

write_manifest() {
  local kernel_sha=""
  local initrd_sha=""
  local disk_sha=""
  local packages=""
  local mmdebstrap_line=""
  local mmdebstrap_version=""
  local epoch=""
  local qemu_x86_version=""
  local qemu_arm_version=""
  local qemu_img_version=""

  log "collecting manifest evidence"
  kernel_sha=$(artifact_sha256 vmlinuz) || die "sha256sum vmlinuz failed"
  initrd_sha=$(artifact_sha256 initrd.img) || die "sha256sum initrd.img failed"
  disk_sha=$(artifact_sha256 disk.img) || die "sha256sum disk.img failed"

  # 0.4.0 (M1-3): the QEMU versions and the firmware paths travel in the
  # manifest so the host can show/probe the guest tool set without mounting the
  # disk. Measure the binaries inside the rootfs, not the build host.
  qemu_x86_version=$(chroot "$ROOTFS_DIR" qemu-system-x86_64 --version 2>/dev/null |
    sed -n '1s/^QEMU emulator version \([^ ]*\).*/\1/p') || qemu_x86_version=""
  qemu_arm_version=$(chroot "$ROOTFS_DIR" qemu-system-aarch64 --version 2>/dev/null |
    sed -n '1s/^QEMU emulator version \([^ ]*\).*/\1/p') || qemu_arm_version=""
  qemu_img_version=$(chroot "$ROOTFS_DIR" qemu-img --version 2>/dev/null |
    sed -n '1s/^qemu-img version \([^ ]*\).*/\1/p') || qemu_img_version=""
  [ -n "$qemu_x86_version" ] || die "cannot read the qemu-system-x86_64 version from the rootfs"
  [ -n "$qemu_arm_version" ] || die "cannot read the qemu-system-aarch64 version from the rootfs"
  [ -n "$qemu_img_version" ] || die "cannot read the qemu-img version from the rootfs"

  packages=$(chroot "$ROOTFS_DIR" dpkg-query -W | wc -l | tr -d '[:space:]') ||
    die "cannot count the guest dpkg packages"
  case "$packages" in
    '' | *[!0-9]*) die "unexpected guest package count '$packages'" ;;
  esac
  [ "$packages" -gt 0 ] || die "the guest dpkg database is empty"

  # M0-1 C2: the base image has git, sshd and sudo; no language toolchain is
  # measured or recorded anymore (dev.toolchain is gone from the manifest).
  mmdebstrap_line=$(mmdebstrap --version 2>&1) || mmdebstrap_line=""
  mmdebstrap_line=${mmdebstrap_line%%$'\n'*}
  mmdebstrap_version=${mmdebstrap_line##* }
  [ -n "$mmdebstrap_version" ] || die "cannot read the mmdebstrap version"

  if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
    epoch=$SOURCE_DATE_EPOCH
  else
    epoch=$(date -u +%s) || die "cannot read the current UTC time"
  fi
  case "$epoch" in
    '' | *[!0-9]*) die "SOURCE_DATE_EPOCH must be a positive integer, got '$epoch'" ;;
  esac

  python3 - "$OUT" "$MANIFEST_NAME" "$VERSION" "$REF" "$KERNEL_RELEASE" \
    "$kernel_sha" "$initrd_sha" "$disk_sha" "$packages" "$mmdebstrap_version" \
    "$epoch" "$qemu_x86_version" "$qemu_arm_version" "$qemu_img_version" \
    "$FIRMWARE_X86_CODE" "$FIRMWARE_X86_VARS" "$FIRMWARE_ARM_CODE" \
    "$FIRMWARE_ARM_VARS" "$GUEST_ARCH" <<'PY'
import datetime
import json
import os
import sys
import tempfile

(out, manifest_name, version, ref, kernel_release, kernel_sha, initrd_sha,
 disk_sha, packages, mmdebstrap_version, epoch, qemu_x86_version,
 qemu_arm_version, qemu_img_version, firmware_x86_code, firmware_x86_vars,
 firmware_arm_code, firmware_arm_vars, guest_arch) = sys.argv[1:20]

manifest_path = os.path.join(out, manifest_name)
disk_size = os.path.getsize(os.path.join(out, "disk.img"))
if disk_size <= 0:
    raise SystemExit("disk.img is empty")
if not kernel_release.strip():
    raise SystemExit("kernel release is empty")
if len(kernel_sha) != 64 or len(initrd_sha) != 64 or len(disk_sha) != 64:
    raise SystemExit("sha256 digests are not 64 characters")

created = datetime.datetime.fromtimestamp(
    int(epoch), datetime.timezone.utc
).strftime("%Y-%m-%dT%H:%M:%SZ")

manifest = {
    "schema": 1,
    "name": "sysemble-vm",
    "version": version,
    "ref": ref,
    "arch": guest_arch,
    "kernel": {
        "path": "vmlinuz",
        "release": kernel_release,
        "sha256": kernel_sha,
    },
    "initrd": {
        "path": "initrd.img",
        "sha256": initrd_sha,
    },
    "disk": {
        "path": "disk.img",
        "sha256": disk_sha,
        "size_bytes": disk_size,
    },
    "guest": {
        "agent_unit": "sysemble-vm-agent.service",
        "minimal_build": "engine/vm/guest/minimal-build.sh",
        "engine_build": "engine/vm/guest/engine-build.sh",
        "build_mode": "engine-in-vm",
    },
    "dev": {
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
    },
    "tools": {
        "qemu-system-x86_64": qemu_x86_version,
        "qemu-system-aarch64": qemu_arm_version,
        "qemu-img": qemu_img_version,
        "firmware": {
            "x86_64": {
                "code": firmware_x86_code,
                "vars": firmware_x86_vars,
            },
            "aarch64": {
                "code": firmware_arm_code,
                "vars": firmware_arm_vars,
            },
        },
    },
    "engine": {
        "image": "sysemble-engine:0.1.0",
        "archive": "engine-image.tar",
    },
    "packages": int(packages),
    "mmdebstrap": mmdebstrap_version,
    "created": created,
}

fd, tmp_path = tempfile.mkstemp(
    prefix=".sysemble-vm.", suffix=".json", dir=out
)
try:
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2, ensure_ascii=False)
        handle.write("\n")
    # mkstemp creates 0600. A native build runs under sudo, so the host-side
    # verification (and the CI artifact upload) runs as another user: the
    # manifest must be world-readable like the kernel/initrd/disk artifacts.
    os.chmod(tmp_path, 0o644)
    os.replace(tmp_path, manifest_path)
finally:
    if os.path.exists(tmp_path):
        os.unlink(tmp_path)

print("vm-image: manifest %s" % manifest_path)
print("vm-image:   version=%s arch=%s" % (version, guest_arch))
print("vm-image:   kernel=%s (%s)" % (kernel_release, kernel_sha[:12]))
print("vm-image:   initrd=%s" % initrd_sha[:12])
print("vm-image:   disk=%s bytes, sha256=%s" % (disk_size, disk_sha[:12]))
print("vm-image:   packages=%s mmdebstrap=%s" % (packages, mmdebstrap_version))
print("vm-image:   guest.build_mode=engine-in-vm engine.image=sysemble-engine:0.1.0")
print("vm-image:   dev.modes=env dev.bootstrap_unit=sysemble-bootstrap.service dev.sudo=true")
print("vm-image:   dev.runner=true dev.net_static=true dev.norepo=true dev.egress=true dev.rules_version=2 dev.display=true")
print("vm-image:   tools.qemu-system-x86_64=%s tools.qemu-system-aarch64=%s tools.qemu-img=%s"
      % (qemu_x86_version, qemu_arm_version, qemu_img_version))
print("vm-image:   tools.firmware.x86_64=%s + %s" % (firmware_x86_code, firmware_x86_vars))
print("vm-image:   tools.firmware.aarch64=%s + %s" % (firmware_arm_code, firmware_arm_vars))
PY
  log "manifest written: $OUT/$MANIFEST_NAME"
}

summary() {
  local elapsed=$((SECONDS - BUILD_START_SECONDS))
  local disk_allocated=""

  disk_allocated=$(du -k "$OUT/disk.img" | cut -f 1) || disk_allocated=""
  log "artifacts in $OUT:"
  ls -lh "$OUT/disk.img" "$OUT/vmlinuz" "$OUT/initrd.img" "$OUT/$MANIFEST_NAME" || true
  log "disk.img logical=$(stat -c %s "$OUT/disk.img") bytes allocated=$(( ${disk_allocated:-0} * 1024 )) bytes (sparse)"
  log "tools: qemu-system-x86_64 qemu-system-aarch64 qemu-img qemu-nbd, x86_64 + aarch64 UEFI firmware"
  log "elapsed ${elapsed}s"
  printf 'VM-IMAGE: complete\n'
}

main() {
  parse_args "$@"
  validate
  require_root
  resolve_arch
  install_build_deps
  prepare_rootfs
  resolve_firmware
  copy_guest_files
  configure_guest
  build_disk
  verify_disk
  export_kernel
  write_manifest
  summary
  exit 0
}

main "$@"
