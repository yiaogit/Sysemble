#!/bin/sh
# M2-8 spike 01: what the workspace offers for showing a qcow2 as a block device.
# Changes nothing except loading the nbd module.
. "$(dirname "$0")/lib.sh"
{
echo "== kernel"; uname -r
echo "== nbd before"; if [ -d /sys/module/nbd ]; then echo loaded; else echo "not loaded"; fi
echo "== modprobe nbd max_part=16"; modprobe nbd max_part=16; echo "exit=$?"
echo "== nbd after"
echo "max_part=$(cat /sys/module/nbd/parameters/max_part 2>&1)"
echo "nbds_max=$(cat /sys/module/nbd/parameters/nbds_max 2>&1)"
ls /dev/nbd* 2>&1 | head -20
echo "== programs"
for c in qemu-nbd qemu-img qemu-io qemu-storage-daemon lsblk blkid losetup partx sfdisk mount umount sha256sum cp lvm vgs mdadm udevadm findmnt dmesg; do
  p=$(command -v "$c" 2>/dev/null || true)
  if [ -n "$p" ]; then echo "yes $c $p"; else echo "no  $c"; fi
done
echo "== versions"; qemu-nbd --version | head -1; qemu-img --version | head -1
echo "== where the state directory lives"; df -T /var/tmp; df -B1 /var/tmp | tail -1
echo "== filesystems the kernel knows now"; tr '\n' ' ' < /proc/filesystems; echo
echo "== modules it could load"
for m in ext4 xfs btrfs vfat f2fs squashfs; do
  if modprobe -n "$m" 2>/dev/null; then echo "yes $m"; else echo "no  $m"; fi
done
echo "== cpus and memory"; nproc; grep -E 'MemTotal|MemAvailable' /proc/meminfo
} > "$O/01-facts.out" 2>&1
echo "01 done: $O/01-facts.out"
