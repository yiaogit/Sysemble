#!/usr/bin/env bash
# Build the image of the disk reader. Runs as root in Linux, arm64 or x86_64
# (a debian:trixie container; see build-reader.sh). The image has the
# architecture of the machine it is built on.
#
#   in-container-build.sh --base <dir> --guest <sysemble-guest> --out <dir>
#                         [--with-openscap --downloads <dir>]
#
# --base is a built workspace image directory (engine/vm/image/build): the
# kernel is its vmlinuz, the drivers are read out of its disk.img. So the
# reader knows the file systems a workspace knows. The static busybox, the EFI
# stub and the tools of this build come from Debian, over the network; with
# --with-openscap the script beside this one adds OpenSCAP and its rules.
#
# Result: <out>/reader.img, a raw disk with an EFI system partition (kernel,
# initial memory disk and command line in one file) and a read-only root, and
# <out>/sysemble-reader.json.
set -Eeuo pipefail

case "$0" in
  */*) SCRIPT_DIR=${0%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
SCRIPT_DIR=$(cd "$SCRIPT_DIR" && pwd -P)

BASE="" GUEST="" OUT="" DOWNLOADS="" OPENSCAP=""
# What the machine cannot do without, and the file systems it looks at. One
# the kernel does not have is left out; the manifest says which are there.
DRIVERS="virtio_pci virtio_blk virtio_console"
FILESYSTEMS="ext4 vfat squashfs erofs xfs btrfs f2fs"
# For the names on a vfat, and for the copy the rules are examined on.
HELPERS="nls_cp437 nls_ascii nls_iso8859_1 nls_utf8 overlay"
# After a panic the machine starts again, finds an answer there and ends.
CMDLINE="console=hvc0 quiet loglevel=4 panic=1 rdinit=/init"
PROTOCOL=1

log() { printf 'reader-image: %s\n' "$*"; }
die() { printf 'reader-image: error: %s\n' "$*" >&2; exit 1; }
trap 'die "unexpected failure at line $LINENO: $BASH_COMMAND"' ERR

while [ "$#" -gt 0 ]; do
  if [ "$1" = --with-openscap ]; then OPENSCAP=yes; shift; continue; fi
  [ "$#" -ge 2 ] || die "$1 needs a value"
  case "$1" in
    --base) BASE=$2 ;;
    --guest) GUEST=$2 ;;
    --out) OUT=$2 ;;
    --downloads) DOWNLOADS=$2 ;;
    *) die "unknown argument: $1" ;;
  esac
  shift 2
done
VERSION=$(tr -d '[:space:]' <"$SCRIPT_DIR/version")
[ "$(id -u)" -eq 0 ] || die "must run as root"
# The architecture as Debian calls it, the stub that makes an EFI program of a
# kernel, and the name firmware looks for that program under.
case "$(uname -m)" in
  aarch64 | arm64) ARCH=arm64 STUB=linuxaa64.efi.stub EFI_NAME=BOOTAA64.EFI ;;
  x86_64) ARCH=amd64 STUB=linuxx64.efi.stub EFI_NAME=BOOTX64.EFI ;;
  *) die "arm64 and x86_64 only" ;;
esac
for file in "$BASE/disk.img" "$BASE/vmlinuz" "$BASE/sysemble-vm.json" "$GUEST"; do
  [ -f "$file" ] || die "not there: $file"
done
[ -w "$OUT/." ] || die "--out is not a writable directory: $OUT"
[ -z "$OPENSCAP" ] || [ -d "$DOWNLOADS" ] || die "--with-openscap needs --downloads, a directory"

export DEBIAN_FRONTEND=noninteractive
log "installing the tools of the build"
apt-get update >/dev/null || die "apt-get update failed (network required)"
apt-get install -y --no-install-recommends busybox-static systemd-boot-efi \
  systemd-ukify binutils cpio gzip xz-utils zstd dosfstools mtools fdisk \
  e2fsprogs squashfs-tools python3 >/dev/null || die "apt-get install failed (network required)"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
START="$WORK/start" # the initial memory disk
ROOT="$WORK/root"   # the second partition
FROM="$WORK/from"
mkdir -p "$START"/{bin,dev,modules,proc,root,sys} "$ROOT"/{bin,dev,etc,proc,run,sys,tmp,usr} "$FROM"
# The same inputs give the same image; everything below goes by this.
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"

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
debugfs -R "rdump /usr/lib/modules/$RELEASE $FROM" "$BASE/disk.img" >/dev/null 2>"$WORK/debugfs.err" || true
MODULES="$FROM/$RELEASE"
[ -f "$MODULES/modules.dep" ] || die "the drivers are not in the base image: $(tail -n 1 "$WORK/debugfs.err")"

log "drivers"
# shellcheck disable=SC2086 # lists of words
python3 "$SCRIPT_DIR/drivers.py" "$MODULES" $DRIVERS $FILESYSTEMS $HELPERS >"$WORK/drivers"
has() { ! grep -q "^missing $1\$" "$WORK/drivers"; }
for driver in $DRIVERS; do has "$driver" || die "the kernel has no driver $driver"; done
READS=""
for driver in $FILESYSTEMS; do
  if has "$driver"; then READS="$READS $driver"; else log "the kernel has no $driver: it is left out"; fi
done
has overlay || die "the kernel has no overlay file system: no rule could be examined"
: >"$START/modules/list"
sed -n 's/^load //p' "$WORK/drivers" | while read -r path; do
  name=${path##*/}
  name=${name%%.ko*}.ko
  case "$path" in
    *.xz) xz -dc "$MODULES/$path" ;;
    *.zst) zstd -qdc "$MODULES/$path" ;;
    *.gz) gzip -dc "$MODULES/$path" ;;
    *) cat "$MODULES/$path" ;;
  esac >"$START/modules/$name"
  printf '%s\n' "$name" >>"$START/modules/list"
done
log "it reads:$READS; loaded at its start: $(tr '\n' ' ' <"$START/modules/list")"

log "user space"
# (No `grep -q` behind a pipe here: it ends early, and with `pipefail` the
# other end's broken pipe would be the answer.)
file_is_static() { ! readelf -l "$1" | grep INTERP >/dev/null; }
BUSYBOX=$(command -v busybox)
file_is_static "$BUSYBOX" || die "busybox is not static"
file_is_static "$GUEST" || die "$GUEST is not static (build it with tools/build-guest.sh)"
install -m 0755 "$BUSYBOX" "$START/bin/busybox"
install -m 0755 "$SCRIPT_DIR/init" "$START/init"
install -m 0755 "$BUSYBOX" "$ROOT/bin/busybox"
install -m 0755 "$GUEST" "$ROOT/bin/sysemble-guest"
printf 'root:x:0:0:root:/:/bin/false\n' >"$ROOT/etc/passwd"
printf 'root:x:0:\n' >"$ROOT/etc/group"
printf 'passwd: files\ngroup: files\nshadow: files\n' >"$ROOT/etc/nsswitch.conf"
ln -s /proc/self/mounts "$ROOT/etc/mtab"
# Without its options it says what they are and ends with a usage error.
(chroot "$ROOT" /bin/sysemble-guest disk read >"$WORK/usage" 2>&1) || true
grep -q -e --judged "$WORK/usage" || die "$GUEST has no \`disk read\`: build it from this source"

: >"$WORK/openscap.json"
if [ -n "$OPENSCAP" ]; then
  bash "$SCRIPT_DIR/add-openscap.sh" --root "$ROOT" --downloads "$DOWNLOADS" \
    --work "$WORK" --describe "$WORK/openscap.json" || die "OpenSCAP could not be added"
fi

log "its root"
if has squashfs; then
  ROOT_FILESYSTEM=squashfs
  # Its times come from SOURCE_DATE_EPOCH.
  mksquashfs "$ROOT" "$WORK/root.fs" -comp zstd -all-root -no-xattrs -noappend \
    -no-progress -quiet >/dev/null
else
  ROOT_FILESYSTEM=ext4
  find "$ROOT" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
  truncate -s "$(($(du -sm "$ROOT" | cut -f 1) * 5 / 4 + 8))M" "$WORK/root.fs"
  mke2fs -q -t ext4 -O ^has_journal -U 5C4EC4E3-0004-4000-8000-000000000004 \
    -E hash_seed=5C4EC4E3-0005-4000-8000-000000000005,root_owner=0:0 -d "$ROOT" "$WORK/root.fs"
fi
printf '%s\n' "$ROOT_FILESYSTEM" >"$START/root-filesystem"

log "initial memory disk, kernel image, disk"
find "$START" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
(cd "$START" && find . -print0 | LC_ALL=C sort -z \
  | cpio --null -o -H newc --reproducible --owner=0:0 --quiet) | gzip -n -9 >"$WORK/initrd"
printf 'ID=sysemble-reader\nVERSION_ID=%s\n' "$VERSION" >"$WORK/os-release"
UKIFY=$(command -v ukify || echo /usr/lib/systemd/ukify)
"$UKIFY" build --linux="$BASE/vmlinuz" --initrd="$WORK/initrd" \
  --cmdline="$CMDLINE" --os-release="@$WORK/os-release" --uname="$RELEASE" \
  --stub="/usr/lib/systemd/boot/efi/$STUB" --output="$WORK/$EFI_NAME" >/dev/null

# The first partition with a quarter and 4 MiB to spare, from the first MiB
# on, the root behind it, and a MiB for the second partition table.
MIB=1048576
SIZE=$(stat -c %s "$WORK/$EFI_NAME")
ESP_MIB=$(((SIZE + SIZE / 4) / MIB + 5))
[ "$ESP_MIB" -ge 40 ] || ESP_MIB=40
ROOT_MIB=$((($(stat -c %s "$WORK/root.fs") + MIB - 1) / MIB))
truncate -s "${ESP_MIB}M" "$WORK/esp"
mkfs.vfat --invariant -F 32 -n READER "$WORK/esp" >/dev/null
touch -d "@$SOURCE_DATE_EPOCH" "$WORK/$EFI_NAME"
mmd -i "$WORK/esp" ::/EFI ::/EFI/BOOT
mcopy -m -i "$WORK/esp" "$WORK/$EFI_NAME" "::/EFI/BOOT/$EFI_NAME"
truncate -s "$((ESP_MIB + ROOT_MIB + 2))M" "$WORK/disk"
sfdisk --quiet "$WORK/disk" <<SFDISK
label: gpt
label-id: 5C4EC4E3-0001-4000-8000-000000000001
first-lba: 2048
start=2048, size=$((ESP_MIB * 2048)), type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=5C4EC4E3-0002-4000-8000-000000000002, name=reader
start=$(((ESP_MIB + 1) * 2048)), size=$((ROOT_MIB * 2048)), type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=5C4EC4E3-0003-4000-8000-000000000003, name=root
SFDISK
dd if="$WORK/esp" of="$WORK/disk" bs=1M seek=1 conv=notrunc status=none
dd if="$WORK/root.fs" of="$WORK/disk" bs=1M seek=$((ESP_MIB + 1)) conv=notrunc status=none

# Both under other names first: a build that is stopped leaves no half image.
cp "$WORK/disk" "$OUT/.reader.img.tmp"
python3 - "$OUT/.reader.img.tmp" "$OUT/.manifest.tmp" "$VERSION" "$PROTOCOL" "$RELEASE" \
  "$BASE_VERSION" "$BASE_SHA" "$READS" "$GUEST" "$ROOT" "$CMDLINE" "$ARCH" "$WORK/openscap.json" <<'PY'
import hashlib, json, os, sys
(disk, manifest, version, protocol, release, base_version, base_sha, reads, guest, root,
 cmdline, arch, openscap) = sys.argv[1:14]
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
out = {
    "schema": 1,
    "name": "sysemble-reader",
    "version": version,
    "protocol": int(protocol),
    "arch": arch,
    "disk": {
        "path": "reader.img",
        "size_bytes": os.path.getsize(disk),
        "sha256": sha256(disk),
    },
    "kernel": release,
    "cmdline": cmdline,
    "base": {"version": base_version, "disk_sha256": base_sha},
    "guest_tool_sha256": sha256(guest),
    "filesystems": reads.split(),
}
# `openscap` and `content`, or neither.
if os.path.getsize(openscap):
    out.update(json.load(open(openscap, encoding="utf-8")))
out["contents"] = sorted(contents)
with open(manifest, "w", encoding="utf-8") as file:
    json.dump(out, file, indent=2)
    file.write("\n")
PY
mv "$OUT/.reader.img.tmp" "$OUT/reader.img"
mv "$OUT/.manifest.tmp" "$OUT/sysemble-reader.json"
log "reader.img: $(stat -c %s "$OUT/reader.img") bytes (kernel and start $SIZE, root $(stat -c %s "$WORK/root.fs"))"
