#!/usr/bin/env bash
# A base directory for in-container-build.sh out of a distribution's kernel
# packages, for a trial where no workspace image is there. It holds what the
# build takes from a workspace image, and nothing else of one.
#
#   base-from-packages.sh <out> <package.deb>...
#
# The packages together have one kernel (boot/vmlinuz-<release>) and its
# drivers: Debian's linux-image, or Ubuntu's linux-image and linux-modules.
# Needs dpkg-deb, depmod, mke2fs and python3; no root.
set -euo pipefail
[ "$#" -ge 2 ] || { sed -n 's/^# \{0,1\}//;2,10p' "$0" >&2; exit 2; }
out=$1
shift
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/packages" "$work/disk/usr/lib"
for package in "$@"; do dpkg-deb -x "$package" "$work/packages"; done
kernel=$(find "$work/packages/boot" -name 'vmlinuz-*' | sort | tail -n 1)
[ -n "$kernel" ] || { echo "no boot/vmlinuz-* in these packages" >&2; exit 1; }
release=${kernel##*/vmlinuz-}
for modules in "$work/packages/lib/modules" "$work/packages/usr/lib/modules"; do
  [ ! -d "$modules" ] || cp -a "$modules" "$work/disk/usr/lib/"
done
# depmod looks in lib/modules.
ln -s usr/lib "$work/disk/lib"
depmod -b "$work/disk" "$release"
cp "$kernel" "$out/vmlinuz"
chmod 0644 "$out/vmlinuz"
rm -f "$out/disk.img"
truncate -s "$(($(du -sm "$work/disk" | cut -f 1) * 5 / 4 + 32))M" "$out/disk.img"
mke2fs -q -t ext4 -d "$work/disk" "$out/disk.img"
python3 - "$out" "$release" <<'PY'
import hashlib, json, os, platform, sys
out, release = sys.argv[1:3]
def sha256(name):
    with open(os.path.join(out, name), "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()
arch = {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()]
with open(os.path.join(out, "sysemble-vm.json"), "w", encoding="utf-8") as file:
    json.dump({
        "version": "0-trial",
        "arch": arch,
        "kernel": {"path": "vmlinuz", "release": release, "sha256": sha256("vmlinuz")},
        "disk": {"path": "disk.img", "sha256": sha256("disk.img")},
    }, file, indent=2)
PY
echo "$out: kernel $release"
