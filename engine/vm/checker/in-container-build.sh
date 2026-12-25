#!/usr/bin/env bash
# Build the image of the checker machine. Runs as root in Linux, arm64 or
# x86_64 (a debian:trixie container; see build-checker.sh). The image has the
# architecture of the machine it is built on.
#
#   in-container-build.sh --base <dir> --guest <sysemble-guest> --out <dir>
#
# --base is a built workspace image directory (engine/vm/image/build):
# the kernel is its vmlinuz; the kernel's modules, `ssh` and the libraries
# `ssh` needs are read out of its disk.img. So the checker runs the same
# kernel and the same SSH client as a workspace. Only the static busybox, the
# EFI stub and the tools of this build come from Debian, over the network.
#
# Result: <out>/checker.img, a raw disk with one EFI system partition holding
# EFI/BOOT/BOOTAA64.EFI, on x86_64 BOOTX64.EFI (kernel, initial memory disk
# and command line in one file), and <out>/sysemble-checker.json.
set -Eeuo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)

BASE="" GUEST="" OUT=""
# Drivers the machine needs. Whatever the kernel has built in is skipped.
DRIVERS="virtio_pci virtio_blk virtio_console virtio_net virtio_rng"
CMDLINE="console=hvc0 quiet loglevel=4 ipv6.disable=1 rdinit=/init"
PROTOCOL=2

log() { printf 'checker-image: %s\n' "$*"; }
die() { printf 'checker-image: error: %s\n' "$*" >&2; exit 1; }
trap 'die "unexpected failure at line $LINENO: $BASH_COMMAND"' ERR

while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || die "$1 needs a value"
  case "$1" in
    --base) BASE=$2 ;;
    --guest) GUEST=$2 ;;
    --out) OUT=$2 ;;
    *) die "unknown argument: $1" ;;
  esac
  shift 2
done
VERSION=$(tr -d '[:space:]' <"$SCRIPT_DIR/version")
[ "$(id -u)" -eq 0 ] || die "must run as root"
# The architecture as Debian calls it, the directory of its libraries, the
# loader a program of it names, the stub that makes an EFI program of a
# kernel, and the name firmware looks for that program under.
case "$(uname -m)" in
  aarch64 | arm64)
    ARCH=arm64 TRIPLET=aarch64-linux-gnu LOADER=/lib/ld-linux-aarch64.so.1
    STUB=linuxaa64.efi.stub EFI_NAME=BOOTAA64.EFI
    ;;
  x86_64)
    ARCH=amd64 TRIPLET=x86_64-linux-gnu LOADER=/lib64/ld-linux-x86-64.so.2
    STUB=linuxx64.efi.stub EFI_NAME=BOOTX64.EFI
    ;;
  *) die "arm64 and x86_64 only" ;;
esac
LIBDIR=/usr/lib/$TRIPLET
for file in "$BASE/disk.img" "$BASE/vmlinuz" "$BASE/sysemble-vm.json" "$GUEST"; do
  [ -f "$file" ] || die "not there: $file"
done
[ -d "$OUT" ] && [ -w "$OUT" ] || die "--out is not a writable directory: $OUT"

export DEBIAN_FRONTEND=noninteractive
log "installing the tools of the build"
apt-get update >/dev/null || die "apt-get update failed (network required)"
apt-get install -y --no-install-recommends busybox-static systemd-boot-efi \
  systemd-ukify binutils cpio gzip xz-utils zstd dosfstools mtools fdisk \
  e2fsprogs python3 >/dev/null || die "apt-get install failed (network required)"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
ROOT="$WORK/root"
FROM="$WORK/from"
mkdir -p "$ROOT" "$FROM"
# The same inputs give the same image; everything below goes by this.
EPOCH=${SOURCE_DATE_EPOCH:-0}
export SOURCE_DATE_EPOCH=$EPOCH

# The base is what its manifest says it is.
python3 - "$BASE" "$ARCH" >"$WORK/base" <<'PY'
import hashlib, json, os, sys
base = sys.argv[1]
manifest = json.load(open(os.path.join(base, "sysemble-vm.json"), encoding="utf-8"))
if manifest.get("arch") != sys.argv[2]:
    sys.exit("the base image is %s, and this machine %s" % (manifest.get("arch"), sys.argv[2]))
for part in ("kernel", "disk"):
    digest = hashlib.sha256()
    with open(os.path.join(base, manifest[part]["path"]), "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    if digest.hexdigest() != manifest[part]["sha256"]:
        sys.exit("the base image's %s is not the one its manifest names" % part)
print(manifest["kernel"]["release"], manifest["version"], manifest["disk"]["sha256"])
PY
read -r RELEASE BASE_VERSION BASE_SHA <"$WORK/base"
log "base image $BASE_VERSION, kernel $RELEASE"

# Read out of the disk without mounting it.
fetch() { # path-in-the-image directory
  debugfs -R "rdump $1 $2" "$BASE/disk.img" >/dev/null 2>"$WORK/debugfs.err" || true
  [ -e "$2/${1##*/}" ] || die "$1 is not in the base image: $(tail -n 1 "$WORK/debugfs.err")"
}
fetch /usr/bin/ssh "$FROM"
fetch "$LIBDIR" "$FROM"
fetch "/usr/lib/modules/$RELEASE" "$FROM"
LIBS="$FROM/${LIBDIR##*/}"
MODULES="$FROM/$RELEASE"

log "user space"
mkdir -p "$ROOT"/{bin,dev,etc,modules,proc,root,run,sys,tmp,usr/bin,"${LIBDIR#/}"}
ln -s usr/lib "$ROOT/lib"
install -m 0755 "$SCRIPT_DIR/init" "$ROOT/init"
install -m 0755 "$(command -v busybox)" "$ROOT/bin/busybox"
# (No `grep -q` behind a pipe here: it ends early, and with `pipefail` the
# other end's broken pipe would be the answer.)
file_is_static() { ! readelf -l "$1" | grep INTERP >/dev/null; }
file_is_static "$ROOT/bin/busybox" || die "busybox is not static"
file_is_static "$GUEST" || die "$GUEST is not static (build it with tools/build-guest.sh)"
# The askpass script of the tool is `#!/bin/sh` and runs `cat`.
ln -s busybox "$ROOT/bin/sh"
ln -s busybox "$ROOT/bin/cat"
install -m 0755 "$GUEST" "$ROOT/bin/sysemble-guest"
install -m 0755 "$FROM/ssh" "$ROOT/usr/bin/ssh"
printf 'root:x:0:0:root:/root:/bin/sh\n' >"$ROOT/etc/passwd"
printf 'root:x:0:\n' >"$ROOT/etc/group"
printf 'passwd: files\ngroup: files\nhosts: files\n' >"$ROOT/etc/nsswitch.conf"

# The libraries `ssh` names, and those they name.
needed_of() { readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\].*/\1/p'; }
queue=$(needed_of "$ROOT/usr/bin/ssh")
while [ -n "$queue" ]; do
  next=""
  for name in $queue; do
    [ -e "$ROOT$LIBDIR/$name" ] && continue
    [ -e "$LIBS/$name" ] || die "the library $name is not in the base image"
    # -L: the file itself under the name it is asked for by.
    cp -L "$LIBS/$name" "$ROOT$LIBDIR/$name"
    next="$next $(needed_of "$LIBS/$name")"
  done
  queue=${next# }
  [ -n "${queue// /}" ] || queue=""
done
INTERPRETER=$(readelf -l "$ROOT/usr/bin/ssh" | sed -n 's/.*interpreter: \(.*\)\]/\1/p')
[ "$INTERPRETER" = "$LOADER" ] || die "unexpected loader: $INTERPRETER"
LOADER_NAME=${LOADER##*/}
[ -e "$ROOT$LIBDIR/$LOADER_NAME" ] || cp -L "$LIBS/$LOADER_NAME" "$ROOT$LIBDIR/"
if [ "${LOADER%/*}" = /lib64 ]; then
  mkdir "$ROOT/usr/lib64"
  ln -s usr/lib64 "$ROOT/lib64"
  ln -s "../lib/$TRIPLET/$LOADER_NAME" "$ROOT/usr/lib64/$LOADER_NAME"
else
  ln -s "$TRIPLET/$LOADER_NAME" "$ROOT/usr/lib/$LOADER_NAME"
fi
# ssh does nothing without /dev/null; the machine makes its own /dev. Podman
# without root lets nobody make a device, and an empty file does here.
mknod -m 0666 "$ROOT/dev/null" c 1 3 2>/dev/null || : >"$ROOT/dev/null"
chroot "$ROOT" /usr/bin/ssh -V 2>"$WORK/ssh-version" || die "ssh does not run on what was put with it: $(cat "$WORK/ssh-version")"
SSH_VERSION=$(cat "$WORK/ssh-version")
log "$SSH_VERSION"
# Without its options it says what they are and ends with a usage error.
(chroot "$ROOT" /bin/sysemble-guest target checker >"$WORK/usage" 2>&1) || true
grep -q -e --payload "$WORK/usage" \
  || die "$GUEST has no \`target checker\`: build it from this source"

rm "$ROOT/dev/null"

log "drivers"
: >"$ROOT/modules/list"
take_module() { # name
  local path dependency dependencies
  if grep -q "/${1//_/[-_]}\.ko$" "$MODULES/modules.builtin"; then return 0; fi
  path=$(sed -n "s#^\([^:]*/${1//_/[-_]}\.ko[.a-z]*\):.*#\1#p" "$MODULES/modules.dep" | head -n 1)
  [ -n "$path" ] || die "the kernel has no driver $1"
  dependencies=$(sed -n "s#^$path: *##p" "$MODULES/modules.dep")
  # modules.dep lists the ones to be loaded first last.
  for dependency in $(printf '%s\n' $dependencies | tac) "$path"; do
    local name=${dependency##*/}
    name=${name%%.ko*}.ko
    [ -e "$ROOT/modules/$name" ] && continue
    case "$dependency" in
      *.xz) xz -dc "$MODULES/$dependency" >"$ROOT/modules/$name" ;;
      *.zst) zstd -qdc "$MODULES/$dependency" >"$ROOT/modules/$name" ;;
      *.gz) gzip -dc "$MODULES/$dependency" >"$ROOT/modules/$name" ;;
      *) cp "$MODULES/$dependency" "$ROOT/modules/$name" ;;
    esac
    printf '%s\n' "$name" >>"$ROOT/modules/list"
  done
}
for driver in $DRIVERS; do take_module "$driver"; done
log "drivers: $(tr '\n' ' ' <"$ROOT/modules/list")"

log "initial memory disk, kernel image, disk"
find "$ROOT" -exec touch -h -d "@$EPOCH" {} +
(cd "$ROOT" && find . -print0 | LC_ALL=C sort -z \
  | cpio --null -o -H newc --reproducible --owner=0:0 --quiet) | gzip -n -9 >"$WORK/initrd"
printf 'ID=sysemble-checker\nVERSION_ID=%s\n' "$VERSION" >"$WORK/os-release"
UKIFY=$(command -v ukify || echo /usr/lib/systemd/ukify)
"$UKIFY" build --linux="$BASE/vmlinuz" --initrd="$WORK/initrd" \
  --cmdline="$CMDLINE" --os-release="@$WORK/os-release" --uname="$RELEASE" \
  --stub="/usr/lib/systemd/boot/efi/$STUB" --output="$WORK/$EFI_NAME" >/dev/null

# A partition with a quarter and 4 MiB to spare, from the first MiB on, and a
# MiB behind it for the second partition table.
MIB=1048576
SIZE=$(stat -c %s "$WORK/$EFI_NAME")
PART_MIB=$(((SIZE + SIZE / 4) / MIB + 5))
[ "$PART_MIB" -ge 40 ] || PART_MIB=40
truncate -s "${PART_MIB}M" "$WORK/esp"
mkfs.vfat --invariant -F 32 -n CHECKER "$WORK/esp" >/dev/null
touch -d "@$EPOCH" "$WORK/$EFI_NAME"
mmd -i "$WORK/esp" ::/EFI ::/EFI/BOOT
mcopy -m -i "$WORK/esp" "$WORK/$EFI_NAME" "::/EFI/BOOT/$EFI_NAME"
truncate -s "$((PART_MIB + 2))M" "$WORK/disk"
sfdisk --quiet "$WORK/disk" <<SFDISK
label: gpt
label-id: 5C4EC4E2-0001-4000-8000-000000000001
first-lba: 2048
start=2048, size=$((PART_MIB * 2048)), type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=5C4EC4E2-0002-4000-8000-000000000002, name=checker
SFDISK
dd if="$WORK/esp" of="$WORK/disk" bs=1M seek=1 conv=notrunc status=none

# Both under other names first: a build that is stopped leaves no half image.
cp "$WORK/disk" "$OUT/.checker.img.tmp"
python3 - "$OUT/.checker.img.tmp" "$OUT/.manifest.tmp" "$VERSION" "$PROTOCOL" "$RELEASE" \
  "$BASE_VERSION" "$BASE_SHA" "$SSH_VERSION" "$GUEST" "$ROOT" "$CMDLINE" "$ARCH" <<'PY'
import hashlib, json, os, sys
(disk, manifest, version, protocol, release, base_version, base_sha, ssh, guest, root,
 cmdline, arch) = sys.argv[1:13]
def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()
contents = []
for top, _, names in os.walk(root):
    for name in names:
        path = os.path.join(top, name)
        if os.path.isfile(path) and not os.path.islink(path):
            contents.append("/" + os.path.relpath(path, root))
with open(manifest, "w", encoding="utf-8") as file:
    json.dump({
        "schema": 1,
        "name": "sysemble-checker",
        "version": version,
        "protocol": int(protocol),
        "arch": arch,
        "disk": {
            "path": "checker.img",
            "size_bytes": os.path.getsize(disk),
            "sha256": sha256(disk),
        },
        "kernel": release,
        "cmdline": cmdline,
        "base": {"version": base_version, "disk_sha256": base_sha},
        "ssh": ssh.strip(),
        "guest_tool_sha256": sha256(guest),
        "contents": sorted(contents),
    }, file, indent=2)
    file.write("\n")
PY
mv "$OUT/.checker.img.tmp" "$OUT/checker.img"
mv "$OUT/.manifest.tmp" "$OUT/sysemble-checker.json"
log "checker.img: $(stat -c %s "$OUT/checker.img") bytes"
